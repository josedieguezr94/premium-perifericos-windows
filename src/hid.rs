//! Windows HID access: find the Logitech vendor collections and read/write reports with
//! overlapped I/O, so one thread can wait on every device at once without polling.

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_List_SizeW, CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CR_SUCCESS,
};
use windows::Win32::Devices::HumanInterfaceDevice::{
    HidD_FreePreparsedData, HidD_GetHidGuid, HidD_GetPreparsedData, HidP_GetCaps, HIDP_CAPS, PHIDP_PREPARSED_DATA,
};
use windows::Win32::Foundation::{CloseHandle, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

/// What kind of HID++ channel a collection is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    /// Receiver, 7-byte reports (HID++ 1.0 notifications and errors).
    ReceiverShort,
    /// Receiver, 20-byte reports (HID++ 2.0 to the paired devices).
    ReceiverLong,
    /// Device connected by Bluetooth, 20-byte reports.
    Bluetooth,
}

#[derive(Debug, Clone)]
pub struct Collection {
    pub path: String,
    pub channel: Channel,
    /// Collections of the same receiver interface share this (path up to "&col").
    pub group: String,
}

/// Lists the Logitech HID++ collections present now.
pub fn find() -> Vec<Collection> {
    let mut out = Vec::new();
    for path in interface_paths() {
        let lower = path.to_lowercase();
        if !(lower.contains("vid_046d") || lower.contains("vid&02046d")) {
            continue;
        }
        let Some(caps) = caps(&path) else { continue };
        let channel = match (caps.UsagePage, caps.Usage) {
            (0xFF00, 0x0001) => Channel::ReceiverShort,
            (0xFF00, 0x0002) => Channel::ReceiverLong,
            (0xFF43, 0x0202) => Channel::Bluetooth,
            _ => continue,
        };
        let group = match lower.find("&col") {
            Some(i) => lower[..i].to_string(),
            None => lower.clone(),
        };
        out.push(Collection { path, channel, group });
    }
    out
}

fn interface_paths() -> Vec<String> {
    unsafe {
        let guid = HidD_GetHidGuid();
        let mut len = 0u32;
        if CM_Get_Device_Interface_List_SizeW(&mut len, &guid, PCWSTR::null(), CM_GET_DEVICE_INTERFACE_LIST_PRESENT) != CR_SUCCESS {
            return Vec::new();
        }
        let mut buf = vec![0u16; len as usize];
        if CM_Get_Device_Interface_ListW(&guid, PCWSTR::null(), &mut buf, CM_GET_DEVICE_INTERFACE_LIST_PRESENT) != CR_SUCCESS {
            return Vec::new();
        }
        buf.split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
    }
}

fn open(path: &str, access: u32) -> Option<HANDLE> {
    unsafe {
        CreateFileW(&HSTRING::from(path), access, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAG_OVERLAPPED, None).ok()
    }
}

fn caps(path: &str) -> Option<HIDP_CAPS> {
    let handle = open(path, 0)?;
    let caps = caps_of(handle);
    unsafe {
        let _ = CloseHandle(handle);
    }
    caps
}

fn caps_of(handle: HANDLE) -> Option<HIDP_CAPS> {
    unsafe {
        let mut data = PHIDP_PREPARSED_DATA::default();
        if !HidD_GetPreparsedData(handle, &mut data) {
            return None;
        }
        let mut caps = HIDP_CAPS::default();
        let ok = HidP_GetCaps(data, &mut caps).is_ok();
        let _ = HidD_FreePreparsedData(data);
        ok.then_some(caps)
    }
}

/// An open collection with one read always in flight. `event` becomes signaled when a report arrives.
pub struct Port {
    file: HANDLE,
    pub event: HANDLE,
    write_event: HANDLE,
    overlapped: Box<OVERLAPPED>,
    buffer: Box<[u8; 64]>,
    in_len: usize,
    out_len: usize,
}

// The handles are only used from the device thread; they are plain kernel handles.
unsafe impl Send for Port {}

impl Port {
    pub fn open(path: &str) -> Option<Port> {
        let file = open(path, GENERIC_READ.0 | GENERIC_WRITE.0)?;
        let Some(caps) = caps_of(file) else {
            unsafe {
                let _ = CloseHandle(file);
            }
            return None;
        };
        unsafe {
            let event = CreateEventW(None, true, false, PCWSTR::null()).ok()?;
            let write_event = CreateEventW(None, true, false, PCWSTR::null()).ok()?;
            let mut port = Port {
                file,
                event,
                write_event,
                overlapped: Box::new(OVERLAPPED { hEvent: event, ..Default::default() }),
                buffer: Box::new([0u8; 64]),
                in_len: (caps.InputReportByteLength as usize).min(64),
                out_len: caps.OutputReportByteLength as usize,
            };
            port.start_read().ok()?;
            Some(port)
        }
    }

    fn start_read(&mut self) -> windows::core::Result<()> {
        unsafe {
            *self.overlapped = OVERLAPPED { hEvent: self.event, ..Default::default() };
            match ReadFile(self.file, Some(&mut self.buffer[..self.in_len]), None, Some(&mut *self.overlapped)) {
                Ok(()) => Ok(()),
                Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => Ok(()),
                Err(e) => Err(e),
            }
        }
    }

    /// Call when `event` is signaled: returns the report and starts the next read.
    /// Err means the device is gone and the port should be dropped.
    pub fn take(&mut self) -> windows::core::Result<Vec<u8>> {
        unsafe {
            let mut n = 0u32;
            GetOverlappedResult(self.file, &*self.overlapped, &mut n, false)?;
            let report = self.buffer[..n as usize].to_vec();
            self.start_read()?;
            Ok(report)
        }
    }

    pub fn write(&mut self, data: &[u8]) -> windows::core::Result<()> {
        let mut buf = vec![0u8; self.out_len.max(data.len())];
        buf[..data.len()].copy_from_slice(data);
        buf.truncate(self.out_len);
        unsafe {
            let mut ov = OVERLAPPED { hEvent: self.write_event, ..Default::default() };
            match WriteFile(self.file, Some(&buf), None, Some(&mut ov)) {
                Ok(()) => {}
                Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {}
                Err(e) => return Err(e),
            }
            if WaitForSingleObject(self.write_event, 2000) != WAIT_OBJECT_0 {
                let _ = CancelIoEx(self.file, Some(&ov));
            }
            let mut n = 0u32;
            // Waits for the cancel to finish too, so `ov` is not freed while in use.
            GetOverlappedResult(self.file, &ov, &mut n, true)
        }
    }
}

impl Drop for Port {
    fn drop(&mut self) {
        unsafe {
            let _ = CancelIoEx(self.file, None);
            let mut n = 0u32;
            let _ = GetOverlappedResult(self.file, &*self.overlapped, &mut n, true);
            let _ = CloseHandle(self.file);
            let _ = CloseHandle(self.event);
            let _ = CloseHandle(self.write_event);
        }
    }
}
