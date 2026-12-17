//! Windows side: the tray icon, the panel, the menu and the messages that tie them to the
//! device thread. Everything here runs on the UI thread.

use std::cell::RefCell;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::core::{w, BOOL, PCSTR, PCWSTR};
use windows::Win32::Devices::HumanInterfaceDevice::HidD_GetHidGuid;
use windows::Win32::Foundation::{HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateBitmap, CreateDIBSection, DeleteObject, EndPaint, GetMonitorInfoW, InvalidateRect, MonitorFromRect, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::Registry::{RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, GetSystemMetricsForDpi, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconGetRect, Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_INFO, NIIF_RESPECT_QUIET_TIME,
    NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NOTIFYICONDATAW, NOTIFYICONIDENTIFIER, NOTIFYICON_VERSION_4,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::devices::{self, Command, DeviceView, Shared, WM_DEVICES, WM_NOTICE};
use crate::menu::{self, Action};
use crate::paint::{self, Gauge};
use crate::theme::{self, Theme};
use crate::{log, panel};

#[cfg(test)]
mod preview;

pub const MAIN_CLASS: PCWSTR = w!("PremiumPerifericos.Oculta");
const PANEL_CLASS: PCWSTR = w!("PremiumPerifericos.Panel");
const WM_TRAY: u32 = WM_APP + 10;
/// Sent by a second copy of the app: show the panel (wParam 0) or the menu (wParam 1).
pub const WM_SHOW: u32 = WM_APP + 11;
const TRAY_ID: u32 = 1;
const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const RUN_VALUE: PCWSTR = w!("PremiumPerifericos");

struct App {
    hwnd: HWND,
    panel: HWND,
    shared: Arc<Shared>,
    theme: Theme,
    icon: Option<HICON>,
    panel_dpi: u32,
    panel_size: (i32, i32),
    hidden_at: Instant,
    taskbar_created: u32,
    worker: Option<JoinHandle<bool>>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Short access to the state. Never call anything that sends messages to our windows inside
/// (ShowWindow, SetWindowPos, TrackPopupMenu...): the window procedure would need the state too.
fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

fn devices_now() -> Vec<DeviceView> {
    with(|a| a.shared.devices.lock().unwrap().clone()).unwrap_or_default()
}

pub fn run() -> bool {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None).map(|m| m.into()).unwrap_or_default();
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(main_proc),
            hInstance: instance,
            lpszClassName: MAIN_CLASS,
            ..Default::default()
        });
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(panel_proc),
            hInstance: instance,
            hCursor: cursor,
            lpszClassName: PANEL_CLASS,
            ..Default::default()
        });
        let title = w!("Premium Periféricos");
        let Ok(hwnd) = CreateWindowExW(WS_EX_TOOLWINDOW, MAIN_CLASS, title, WS_POPUP, 0, 0, 0, 0, None, None, Some(instance), None) else {
            log!("No se pudo crear la ventana principal");
            return false;
        };
        let Ok(panel) =
            CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, PANEL_CLASS, title, WS_POPUP, 0, 0, 10, 10, None, None, Some(instance), None)
        else {
            log!("No se pudo crear el panel");
            return false;
        };
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(panel, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as *const _, 4);

        let shared = Shared::new();
        shared.set_window(hwnd);
        let worker = devices::start(shared.clone());
        let theme = theme::current();
        APP.with(|a| {
            *a.borrow_mut() = Some(App {
                hwnd,
                panel,
                shared,
                theme,
                icon: None,
                panel_dpi: 96,
                panel_size: (0, 0),
                hidden_at: Instant::now() - Duration::from_secs(10),
                taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
                worker: Some(worker),
            })
        });
        apply_theme();
        watch_hid(hwnd);
        update_tray(true);

        let mut msg = MSG::default();
        loop {
            match GetMessageW(&mut msg, None, 0, 0).0 {
                -1 => {
                    quit();
                    return false;
                }
                0 => return msg.wParam.0 == 0,
                _ => {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    }
}

/// WM_DEVICECHANGE when any HID device comes or goes (the keyboard reconnecting, the receiver).
unsafe fn watch_hid(hwnd: HWND) {
    let filter = DEV_BROADCAST_DEVICEINTERFACE_W {
        dbcc_size: std::mem::size_of::<DEV_BROADCAST_DEVICEINTERFACE_W>() as u32,
        dbcc_devicetype: DBT_DEVTYP_DEVICEINTERFACE.0,
        dbcc_classguid: HidD_GetHidGuid(),
        ..Default::default()
    };
    if let Err(e) = RegisterDeviceNotificationW(HANDLE(hwnd.0), &filter as *const _ as *const _, DEVICE_NOTIFY_WINDOW_HANDLE) {
        log!("No se pudo escuchar cambios de dispositivos: {e}");
    }
}

/// Light/dark for menus and the panel border, following Windows.
unsafe fn apply_theme() {
    let Some((hwnd, panel, dark)) = with(|a| {
        a.theme = theme::current();
        (a.hwnd, a.panel, a.theme.dark)
    }) else {
        return;
    };
    let dark_flag = BOOL::from(dark);
    let _ = DwmSetWindowAttribute(panel, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark_flag as *const _ as *const _, 4);
    // Undocumented uxtheme exports (by ordinal) that Explorer and Notepad use for dark menus.
    if let Ok(ux) = LoadLibraryW(w!("uxtheme.dll")) {
        if let Some(f) = GetProcAddress(ux, PCSTR(135 as *const u8)) {
            let set_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            set_mode(if dark { 2 } else { 3 });
        }
        if let Some(f) = GetProcAddress(ux, PCSTR(133 as *const u8)) {
            let allow: unsafe extern "system" fn(HWND, BOOL) -> BOOL = std::mem::transmute(f);
            let _ = allow(hwnd, dark_flag);
        }
        if let Some(f) = GetProcAddress(ux, PCSTR(136 as *const u8)) {
            let flush: unsafe extern "system" fn() = std::mem::transmute(f);
            flush();
        }
    }
}

fn wide_into(dst: &mut [u16], s: &str) {
    let n = dst.len() - 1;
    for (d, c) in dst.iter_mut().zip(s.encode_utf16().take(n).chain(std::iter::repeat(0))) {
        *d = c;
    }
}

unsafe fn make_icon(canvas: &paint::Canvas) -> Option<HICON> {
    let (w, h) = (canvas.w as i32, canvas.h as i32);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    let color = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
    let pixels = canvas.bgra_straight();
    std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());
    let mask_bytes = vec![0u8; (((w + 15) / 16) * 2 * h) as usize];
    let mask = CreateBitmap(w, h, 1, 1, Some(mask_bytes.as_ptr() as *const _));
    let icon = CreateIconIndirect(&ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color }).ok();
    let _ = DeleteObject(color.into());
    let _ = DeleteObject(mask.into());
    icon
}

fn tray_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: TRAY_ID, ..Default::default() }
}

/// Draws the icon for the current batteries and puts it (or replaces it) in the tray.
unsafe fn update_tray(add: bool) {
    let devices = devices_now();
    let Some((hwnd, theme, old)) = with(|a| (a.hwnd, a.theme, a.icon)) else { return };
    let size = GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForWindow(hwnd)).max(16) as usize;
    let (outline, low, charging) = theme.icon_colors();
    let gauges: Vec<Gauge> = devices
        .iter()
        .map(|d| {
            let b = d.battery.filter(|_| d.online);
            let fill = match b {
                Some(b) if b.charging.powered() => charging,
                Some(_) if panel::battery_warning(d) => low,
                _ => outline,
            };
            Gauge { level: b.map(|b| b.percent), fill, dim: !d.online }
        })
        .collect();
    let icon = make_icon(&paint::tray_icon(size, &gauges, outline));

    let mut nid = tray_data(hwnd);
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = icon.unwrap_or_default();
    wide_into(&mut nid.szTip, &menu::tooltip(&devices));
    let mut ok = !add && Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool();
    if !ok {
        ok = Shell_NotifyIconW(NIM_ADD, &nid).as_bool();
        nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &nid);
    }
    if !ok {
        log!("No se pudo poner el ícono en la barra de tareas");
    }
    with(|a| a.icon = icon);
    if let Some(old) = old {
        let _ = DestroyIcon(old);
    }
}

unsafe fn show_notices() {
    let Some((hwnd, notices)) = with(|a| (a.hwnd, std::mem::take(&mut *a.shared.notices.lock().unwrap()))) else { return };
    for n in notices {
        let mut nid = tray_data(hwnd);
        nid.uFlags = NIF_INFO;
        nid.dwInfoFlags = (if n.warning { NIIF_WARNING } else { NIIF_INFO }) | NIIF_RESPECT_QUIET_TIME;
        wide_into(&mut nid.szInfoTitle, &n.title);
        wide_into(&mut nid.szInfo, &n.text);
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

/// Where the tray icon is (or the mouse pointer, if Windows does not say).
unsafe fn icon_rect(hwnd: HWND) -> RECT {
    let id =
        NOTIFYICONIDENTIFIER { cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32, hWnd: hwnd, uID: TRAY_ID, ..Default::default() };
    Shell_NotifyIconGetRect(&id).unwrap_or_else(|_| {
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        RECT { left: p.x, top: p.y, right: p.x + 1, bottom: p.y + 1 }
    })
}

unsafe fn place_panel(show: bool) {
    let devices = devices_now();
    let Some((hwnd, panel)) = with(|a| (a.hwnd, a.panel)) else { return };
    let icon = icon_rect(hwnd);
    let monitor = MonitorFromRect(&icon, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(monitor, &mut info);
    let work = info.rcWork;
    let (mut dpi, mut dpi_y) = (96u32, 96u32);
    let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
    let (w, h) = panel::size(devices.len(), dpi);
    let margin = (12 * dpi / 96) as i32;
    let center = (icon.left + icon.right) / 2;
    let x = (center - w / 2).clamp(work.left + margin, (work.right - w - margin).max(work.left + margin));
    let y = if icon.top >= work.bottom - 2 {
        work.bottom - h - margin
    } else if icon.bottom <= work.top + 2 {
        work.top + margin
    } else {
        (icon.top - h - margin).clamp(work.top + margin, (work.bottom - h - margin).max(work.top + margin))
    };
    with(|a| {
        a.panel_dpi = dpi;
        a.panel_size = (w, h);
    });
    let flags = if show { SWP_SHOWWINDOW } else { SWP_NOACTIVATE };
    let _ = SetWindowPos(panel, Some(HWND_TOPMOST), x, y, w, h, flags);
    if show {
        let _ = SetForegroundWindow(panel);
    }
    let _ = InvalidateRect(Some(panel), None, false);
}

unsafe fn show_panel() {
    with(|a| a.shared.send(Command::Refresh));
    place_panel(true);
}

unsafe fn hide_panel() {
    let Some(panel) = with(|a| {
        a.hidden_at = Instant::now();
        a.panel
    }) else {
        return;
    };
    let _ = ShowWindow(panel, SW_HIDE);
}

unsafe fn toggle_panel() {
    let Some((panel, hidden_at)) = with(|a| (a.panel, a.hidden_at)) else { return };
    if IsWindowVisible(panel).as_bool() {
        hide_panel();
    } else if hidden_at.elapsed() > Duration::from_millis(300) {
        // (A click on the icon first closes the panel by taking the focus; don't reopen it.)
        show_panel();
    }
}

fn exe_path() -> String {
    std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default()
}

fn autostart_enabled() -> bool {
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut size))
    };
    if r.is_err() {
        return false;
    }
    let value = String::from_utf16_lossy(&buf[..(size as usize / 2).saturating_sub(1)]);
    value.trim_matches('"').eq_ignore_ascii_case(&exe_path())
}

fn set_autostart(on: bool) {
    unsafe {
        let r = if on {
            let value: Vec<u16> = format!("\"{}\"", exe_path()).encode_utf16().chain(Some(0)).collect();
            RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE, REG_SZ.0, Some(value.as_ptr() as *const _), (value.len() * 2) as u32)
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE)
        };
        log!("Iniciar con Windows: {on} ({r:?})");
    }
}

unsafe fn show_menu(x: i32, y: i32) {
    let devices = devices_now();
    let Some(hwnd) = with(|a| a.hwnd) else { return };
    let Ok((menu, actions)) = menu::build(&devices, autostart_enabled()) else { return };
    let _ = SetForegroundWindow(hwnd);
    let flags = TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_RIGHTALIGN;
    let chosen = TrackPopupMenuEx(menu, flags.0, x, y, hwnd, None).0 as usize;
    let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
    let _ = DestroyMenu(menu);
    let Some(action) = chosen.checked_sub(1).and_then(|i| actions.get(i)).cloned() else { return };
    match action {
        Action::Set(device, change) => {
            with(|a| a.shared.send(Command::Set { device, change }));
        }
        Action::Autostart(on) => set_autostart(on),
        Action::Quit => quit(),
    }
}

unsafe fn quit() {
    if let Some(hwnd) = with(|a| a.hwnd) {
        let _ = DestroyWindow(hwnd);
    }
}

/// WM_DESTROY also covers a normal WM_CLOSE. The installer waits for this process's exit code.
unsafe fn shutdown(hwnd: HWND) {
    let worker = with(|a| {
        a.shared.send(Command::Quit);
        a.worker.take()
    })
    .flatten();
    let clean = worker.is_some_and(|w| w.join().unwrap_or(false));
    let _ = Shell_NotifyIconW(NIM_DELETE, &tray_data(hwnd));
    PostQuitMessage(i32::from(!clean));
}

fn loword(v: usize) -> u32 {
    (v & 0xFFFF) as u32
}

fn signed_xy(v: usize) -> (i32, i32) {
    ((v & 0xFFFF) as u16 as i16 as i32, ((v >> 16) & 0xFFFF) as u16 as i16 as i32)
}

unsafe extern "system" fn main_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TRAY => {
            match loword(lparam.0 as usize) {
                // NIN_SELECT / NIN_KEYSELECT: left click or Enter on the icon.
                0x400 | 0x401 => toggle_panel(),
                WM_CONTEXTMENU => {
                    let (x, y) = signed_xy(wparam.0);
                    hide_panel();
                    show_menu(x, y);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_DEVICES => {
            update_tray(false);
            if let Some(panel) = with(|a| a.panel) {
                if IsWindowVisible(panel).as_bool() {
                    let n = devices_now().len();
                    let (dpi, size) = with(|a| (a.panel_dpi, a.panel_size)).unwrap_or((96, (0, 0)));
                    if panel::size(n, dpi) != size {
                        place_panel(false);
                    } else {
                        let _ = InvalidateRect(Some(panel), None, false);
                    }
                }
            }
            LRESULT(0)
        }
        WM_NOTICE => {
            show_notices();
            LRESULT(0)
        }
        WM_SHOW => {
            match wparam.0 {
                1 => {
                    let r = icon_rect(hwnd);
                    show_menu(r.right, r.top);
                }
                2 => {
                    let _ = EndMenu();
                }
                3 => quit(),
                _ => show_panel(),
            }
            LRESULT(0)
        }
        WM_DEVICECHANGE => {
            // DBT_DEVICEARRIVAL / DBT_DEVICEREMOVECOMPLETE
            if wparam.0 == 0x8000 || wparam.0 == 0x8004 {
                with(|a| a.shared.send(Command::Rescan));
            }
            LRESULT(1)
        }
        WM_SETTINGCHANGE => {
            // Light/dark or accent may have changed ("ImmersiveColorSet"); redrawing is cheap.
            apply_theme();
            update_tray(false);
            if let Some(panel) = with(|a| a.panel) {
                let _ = InvalidateRect(Some(panel), None, false);
            }
            LRESULT(0)
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE => {
            update_tray(false);
            LRESULT(0)
        }
        WM_ENDSESSION => {
            if wparam.0 != 0 {
                quit();
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            shutdown(hwnd);
            LRESULT(0)
        }
        _ => {
            if with(|a| a.taskbar_created).is_some_and(|m| m == msg && m != 0) {
                // Explorer restarted: the icon must be added again.
                update_tray(true);
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
    }
}

unsafe extern "system" fn panel_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let devices = devices_now();
            if let Some((dpi, theme)) = with(|a| (a.panel_dpi, a.theme)) {
                panel::paint(hdc, rc.right - rc.left, rc.bottom - rc.top, dpi, &theme, &devices);
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_ACTIVATE => {
            if loword(wparam.0) == WA_INACTIVE {
                hide_panel();
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 == VK_ESCAPE.0 as usize => {
            hide_panel();
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            hide_panel();
            show_menu(p.x, p.y);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
