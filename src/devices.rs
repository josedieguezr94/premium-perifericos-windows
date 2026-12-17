//! Device thread: finds the keyboard and mouse, keeps their battery and settings up to date and
//! applies changes from the menu. It sleeps until a device sends something, the UI asks for
//! something, or the periodic check is due (every 5 minutes).

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WAIT_TIMEOUT, WPARAM};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

mod mouse;

use crate::config::{Config, KNOWN_KEYS};
use crate::hid::{self, Channel, Port};
use crate::hidpp::{self, feature as F, Backlight, Battery, Charging, Dpi, Reply};
use crate::log;

/// Posted to the UI window when the device list changed.
pub const WM_DEVICES: u32 = WM_APP + 1;
/// Posted to the UI window when there is a notice to show.
pub const WM_NOTICE: u32 = WM_APP + 2;

const REFRESH_EVERY: Duration = Duration::from_secs(5 * 60);
const REPLY_TIMEOUT: Duration = Duration::from_millis(1500);
// A receiver can announce one wake-up via 0x41 and several 0x1D4B reports.
const RECONNECT_BURST: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Keyboard,
    Mouse,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    Bluetooth,
    Receiver,
}

impl Link {
    fn name(self) -> &'static str {
        match self {
            Self::Bluetooth => "Bluetooth",
            Self::Receiver => "receptor USB",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Light {
    Off,
    Auto,
    /// Fixed level, 0-based.
    Fixed(u8),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct KeyboardView {
    pub light: Option<Light>,
    pub light_levels: u8,
    pub light_auto: bool,
    pub light_manual: bool,
    /// true: F1-F12 do volume, brightness... (Fn for F1-F12). None: not supported.
    pub fn_media: Option<bool>,
    pub disable_supported: u8,
    pub disabled: u8,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MouseView {
    pub dpi: Option<u16>,
    /// Supported report rates (bit i = 125 << i Hz).
    pub rates: u16,
    pub rate: Option<u8>,
    /// The app took control (host mode): DPI and rate come from the app, not the mouse's profile.
    pub controlled: bool,
    pub can_control: bool,
}

#[derive(Debug, Clone)]
pub struct DeviceView {
    pub id: u32,
    pub name: String,
    pub kind: Kind,
    pub link: Link,
    pub online: bool,
    pub battery: Option<Battery>,
    pub battery_at: Option<Instant>,
    pub keyboard: Option<KeyboardView>,
    pub mouse: Option<MouseView>,
}

#[derive(Debug, Clone)]
pub enum Change {
    Light(Light),
    FnMedia(bool),
    DisabledKeys(u8),
    Dpi(u16),
    Rate(u8),
    /// Give control back to the mouse's own profile.
    MouseOwnSettings,
}

#[derive(Debug)]
pub enum Command {
    /// Re-read batteries and settings now (panel opened).
    Refresh,
    /// HID devices arrived or left.
    Rescan,
    Set {
        device: u32,
        change: Change,
    },
    Quit,
}

pub struct Notice {
    pub title: String,
    pub text: String,
    pub warning: bool,
}

pub struct Shared {
    pub devices: Mutex<Vec<DeviceView>>,
    pub notices: Mutex<Vec<Notice>>,
    commands: Mutex<VecDeque<Command>>,
    wake: SendHandle,
    window: AtomicIsize,
}

struct SendHandle(HANDLE);
unsafe impl Send for SendHandle {}
unsafe impl Sync for SendHandle {}

impl Drop for SendHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

impl Shared {
    pub fn new() -> Arc<Shared> {
        let wake = unsafe { CreateEventW(None, false, false, PCWSTR::null()).expect("evento") };
        Arc::new(Shared {
            devices: Mutex::new(Vec::new()),
            notices: Mutex::new(Vec::new()),
            commands: Mutex::new(VecDeque::new()),
            wake: SendHandle(wake),
            window: AtomicIsize::new(0),
        })
    }

    pub fn set_window(&self, hwnd: HWND) {
        self.window.store(hwnd.0 as isize, Ordering::SeqCst);
    }

    pub fn send(&self, command: Command) {
        self.commands.lock().unwrap().push_back(command);
        unsafe {
            let _ = SetEvent(self.wake.0);
        }
    }

    fn post(&self, message: u32) {
        let w = self.window.load(Ordering::SeqCst);
        if w != 0 {
            unsafe {
                let _ = PostMessageW(Some(HWND(w as *mut _)), message, WPARAM(0), LPARAM(0));
            }
        }
    }
}

pub fn start(shared: Arc<Shared>) -> std::thread::JoinHandle<bool> {
    std::thread::Builder::new()
        .name("dispositivos".into())
        .spawn(move || Worker::new(shared, Config::load()).run())
        .expect("hilo de dispositivos")
}

struct Transport {
    group: String,
    link: Link,
    long: Port,
    short: Option<Port>,
}

struct Device {
    id: u32,
    transport: Option<u32>,
    index: u8,
    name: String,
    kind: Kind,
    link: Link,
    /// Feature id -> index (0 = not supported). Asked once per connection.
    features: HashMap<u16, u8>,
    online: bool,
    battery: Option<Battery>,
    battery_at: Option<Instant>,
    keyboard: Option<KeyboardView>,
    backlight: Option<Backlight>,
    host: u8,
    mouse: Option<MouseView>,
    /// Sensitivity and rate of the mouse's own profile, read before taking control.
    base: Option<(Dpi, u8)>,
    needs_setup: bool,
    last_reconnect: Option<Instant>,
    /// 0: no alert shown, 1: "low" shown, 2: "almost empty" shown (reset when charging).
    alert: u8,
}

impl Device {
    fn disconnected(&mut self) {
        self.online = false;
        self.needs_setup = false;
        self.last_reconnect = None;
    }

    fn reconnected(&mut self, now: Instant) {
        // Keep the first timestamp so a stream of events cannot extend the window.
        if self.online && self.last_reconnect.is_some_and(|t| now.saturating_duration_since(t) < RECONNECT_BURST) {
            return;
        }
        self.last_reconnect = Some(now);
        self.online = true;
        self.needs_setup = true;
        log!("{}: se reconectó", self.name);
    }
}

#[derive(Debug)]
enum CallError {
    Device(u8),
    Unreachable,
    Timeout,
    Io,
    Unsupported,
    Save(std::io::Error),
    ExternalControl,
    Verification,
    Recovery,
}

impl CallError {
    fn describe(&self) -> String {
        match self {
            CallError::Device(c) => format!("el dispositivo respondió «{}» (código {c})", hidpp::error_name(*c)),
            CallError::Unreachable => "no está conectado o está en reposo".into(),
            CallError::Timeout => "no respondió".into(),
            CallError::Io => "se desconectó".into(),
            CallError::ExternalControl => "ya está bajo el control de otro programa".into(),
            CallError::Verification => "no confirmó los valores esperados".into(),
            CallError::Recovery => "no pudo recuperar sus ajustes anteriores. Revisa el registro".into(),
            CallError::Save(e) => format!("no se pudieron guardar los ajustes ({e})"),
            CallError::Unsupported => "no tiene esa función".into(),
        }
    }

    fn offline(&self) -> bool {
        matches!(self, CallError::Unreachable | CallError::Timeout | CallError::Io)
    }
}

type Answer = Result<[u8; 16], CallError>;

#[cfg(test)]
mod tests;

#[cfg(test)]
type MockCall = Box<dyn FnMut(u8, u8, &[u8]) -> Answer>;

struct Worker {
    #[cfg(test)]
    mock_call: Option<MockCall>,
    shared: Arc<Shared>,
    transports: HashMap<u32, Transport>,
    devices: Vec<Device>,
    next_id: u32,
    reports: VecDeque<(u32, Vec<u8>)>,
    config: Config,
    next_refresh: Instant,
    rescan_at: Option<Instant>,
}

impl Worker {
    fn new(shared: Arc<Shared>, config: Config) -> Worker {
        Worker {
            shared,
            transports: HashMap::new(),
            devices: Vec::new(),
            next_id: 1,
            reports: VecDeque::new(),
            config,
            #[cfg(test)]
            mock_call: None,
            next_refresh: Instant::now() + REFRESH_EVERY,
            rescan_at: None,
        }
    }

    fn run(mut self) -> bool {
        self.rescan();
        self.publish();
        loop {
            let commands: Vec<Command> = self.shared.commands.lock().unwrap().drain(..).collect();
            for command in commands {
                match command {
                    Command::Quit => return self.quit(),
                    Command::Refresh => self.refresh(true),
                    Command::Rescan => self.rescan_at = Some(Instant::now() + Duration::from_millis(1500)),
                    Command::Set { device, change } => self.apply(device, change),
                }
                self.publish();
            }

            let now = Instant::now();
            if self.rescan_at.is_some_and(|t| t <= now) {
                self.rescan_at = None;
                self.rescan();
                self.publish();
            } else if now >= self.next_refresh {
                self.next_refresh = now + REFRESH_EVERY;
                self.refresh(false);
                self.publish();
            }
            // Discovery and synchronous calls can queue more events. Finish pending
            // setup before sleeping, even if no other HID report arrives.
            self.process_reports();
            self.setup_pending();
            if self.reports.is_empty() {
                self.wait();
            }
        }
    }

    /// Sleeps until a report arrives, a command comes or a timer is due.
    fn wait(&mut self) {
        let mut handles = vec![self.shared.wake.0];
        let mut owners = vec![(0u32, false)];
        for (&id, t) in &self.transports {
            handles.push(t.long.event);
            owners.push((id, false));
            if let Some(s) = &t.short {
                handles.push(s.event);
                owners.push((id, true));
            }
        }
        let now = Instant::now();
        let mut until = self.next_refresh;
        if let Some(r) = self.rescan_at {
            until = until.min(r);
        }
        let ms = until.saturating_duration_since(now).as_millis().min(u32::MAX as u128) as u32;
        let w = unsafe { WaitForMultipleObjects(&handles, false, ms) };
        if w == WAIT_TIMEOUT {
            return;
        }
        let i = w.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
        if i == 0 || i >= handles.len() {
            return;
        }
        let (id, short) = owners[i];
        self.read_port(id, short);
    }

    fn read_port(&mut self, id: u32, short: bool) -> Option<Vec<u8>> {
        let t = self.transports.get_mut(&id)?;
        let port = if short { t.short.as_mut()? } else { &mut t.long };
        match port.take() {
            Ok(report) => {
                self.reports.push_back((id, report.clone()));
                Some(report)
            }
            Err(e) => {
                log!("Se perdió la conexión por {} ({e})", t.link.name());
                self.drop_transport(id);
                self.rescan_at = Some(Instant::now() + Duration::from_millis(1500));
                self.publish();
                None
            }
        }
    }

    fn drop_transport(&mut self, id: u32) {
        self.transports.remove(&id);
        for d in self.devices.iter_mut().filter(|d| d.transport == Some(id)) {
            d.transport = None;
            d.disconnected();
        }
    }

    /// Sends a request and waits for its reply. Other reports that arrive meanwhile are queued.
    fn call(&mut self, transport: u32, device: u8, feature_index: u8, function: u8, params: &[u8]) -> Answer {
        #[cfg(test)]
        if let Some(call) = &mut self.mock_call {
            return call(feature_index, function, params);
        }
        let request = hidpp::request(device, feature_index, function, params);
        {
            let Some(t) = self.transports.get_mut(&transport) else { return Err(CallError::Io) };
            if let Err(e) = t.long.write(&request) {
                log!("No se pudo enviar por {} ({e})", t.link.name());
                return Err(CallError::Timeout);
            }
        }
        let deadline = Instant::now() + REPLY_TIMEOUT;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(CallError::Timeout);
            }
            let (handles, short_present) = {
                let Some(t) = self.transports.get(&transport) else { return Err(CallError::Io) };
                let mut h = vec![t.long.event];
                if let Some(s) = &t.short {
                    h.push(s.event);
                }
                let n = h.len();
                (h, n > 1)
            };
            let w = unsafe { WaitForMultipleObjects(&handles, false, remaining.as_millis() as u32) };
            if w == WAIT_TIMEOUT {
                return Err(CallError::Timeout);
            }
            let i = w.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
            let short = i == 1 && short_present;
            let Some(report) = self.read_port(transport, short) else { return Err(CallError::Io) };
            if let Some(reply) = hidpp::match_reply(&report, device, feature_index, function) {
                // It was queued by read_port; it is a reply, not an event.
                self.reports.pop_back();
                return match reply {
                    Reply::Ok(p) => Ok(p),
                    Reply::Error(c) => Err(CallError::Device(c)),
                    Reply::Unreachable => Err(CallError::Unreachable),
                };
            }
        }
    }

    fn feature(&mut self, d: usize, id: u16) -> Option<u8> {
        if let Some(&i) = self.devices[d].features.get(&id) {
            return (i != 0).then_some(i);
        }
        let (t, index) = (self.devices[d].transport?, self.devices[d].index);
        match self.call(t, index, 0, 0, &[(id >> 8) as u8, id as u8]) {
            Ok(p) => {
                self.devices[d].features.insert(id, p[0]);
                (p[0] != 0).then_some(p[0])
            }
            Err(_) => None,
        }
    }

    /// Calls a function of a feature on device `d`.
    fn dcall(&mut self, d: usize, feature_id: u16, function: u8, params: &[u8]) -> Answer {
        let Some(t) = self.devices[d].transport else { return Err(CallError::Io) };
        let Some(index) = self.feature(d, feature_id) else {
            return Err(if self.devices[d].features.contains_key(&feature_id) { CallError::Unsupported } else { CallError::Timeout });
        };
        let answer = self.call(t, self.devices[d].index, index, function, params);
        if let Err(e) = &answer {
            if e.offline() && self.devices[d].online {
                log!("{}: {}", self.devices[d].name, e.describe());
                self.devices[d].disconnected();
            }
        }
        answer
    }

    /// Opens collections that appeared and identifies the devices behind them.
    fn rescan(&mut self) {
        let found = hid::find();
        let present: Vec<&str> = found.iter().map(|c| c.group.as_str()).collect();
        let gone: Vec<u32> = self.transports.iter().filter(|(_, t)| !present.contains(&t.group.as_str())).map(|(&id, _)| id).collect();
        for id in gone {
            log!("Conexión retirada: {}", self.transports[&id].link.name());
            self.drop_transport(id);
        }

        let mut groups: Vec<&str> = found.iter().map(|c| c.group.as_str()).collect();
        groups.sort();
        groups.dedup();
        for group in groups {
            if self.transports.values().any(|t| t.group == group) {
                continue;
            }
            let of = |ch: Channel| found.iter().find(|c| c.group == group && c.channel == ch);
            let (long, short, link) = if let Some(c) = of(Channel::Bluetooth) {
                (c, None, Link::Bluetooth)
            } else if let Some(c) = of(Channel::ReceiverLong) {
                (c, of(Channel::ReceiverShort), Link::Receiver)
            } else {
                continue;
            };
            let Some(long_port) = Port::open(&long.path) else {
                log!("No se pudo abrir el canal de {}", link.name());
                continue;
            };
            let short_port = short.and_then(|c| Port::open(&c.path));
            let id = self.next_id;
            self.next_id += 1;
            log!("Conectado: {}", link.name());
            self.transports.insert(id, Transport { group: group.to_string(), link, long: long_port, short: short_port });
        }
        // Collections where nobody answered yet (device asleep when it was opened).
        let empty: Vec<(u32, Link)> = self
            .transports
            .iter()
            .filter(|(id, _)| !self.devices.iter().any(|d| d.transport == Some(**id)))
            .map(|(&id, t)| (id, t.link))
            .collect();
        for (t, link) in empty {
            match link {
                Link::Bluetooth => {
                    self.identify(t, hidpp::DIRECT);
                }
                Link::Receiver => {
                    for index in 1..=6 {
                        self.identify(t, index);
                    }
                }
            }
        }
    }

    /// Asks who is at `index` of a transport; adds or reconnects the device.
    fn identify(&mut self, t: u32, index: u8) -> Option<usize> {
        let ping = self.call(t, index, 0, 1, &[0, 0, 0xAA]).ok()?;
        let link = self.transports.get(&t)?.link;
        let name_index = self.call(t, index, 0, 0, &F::DEVICE_NAME.to_be_bytes()).ok()?[0];
        let mut name = String::new();
        let mut kind = Kind::Other;
        if name_index != 0 {
            let len = self.call(t, index, name_index, 0, &[]).ok()?[0] as usize;
            while name.len() < len {
                let Ok(chunk) = self.call(t, index, name_index, 1, &[name.len() as u8]) else { break };
                let before = name.len();
                for &b in chunk.iter().take_while(|b| **b != 0) {
                    if name.len() < len {
                        name.push(b as char);
                    }
                }
                if name.len() == before {
                    break;
                }
            }
            if let Ok(p) = self.call(t, index, name_index, 2, &[]) {
                kind = match p[0] {
                    0 => Kind::Keyboard,
                    3..=5 => Kind::Mouse,
                    _ => Kind::Other,
                };
            }
        }
        if name.is_empty() {
            name = format!("Dispositivo {index}");
        }
        log!("Encontrado: {name} (HID++ {}.{}, {}, índice {index})", ping[0], ping[1], link.name());

        let d = match self.devices.iter().position(|d| d.name == name && d.link == link) {
            Some(d) => d,
            None => {
                self.devices.push(Device {
                    id: self.next_id,
                    transport: None,
                    index,
                    name: name.clone(),
                    kind,
                    link,
                    features: HashMap::new(),
                    online: false,
                    battery: None,
                    battery_at: None,
                    keyboard: None,
                    backlight: None,
                    host: 0xFF,
                    mouse: None,
                    base: None,
                    needs_setup: true,
                    last_reconnect: None,
                    alert: 0,
                });
                self.next_id += 1;
                self.devices.len() - 1
            }
        };
        let dev = &mut self.devices[d];
        dev.transport = Some(t);
        dev.index = index;
        dev.features.clear();
        dev.online = true;
        dev.needs_setup = true;
        dev.last_reconnect = None;
        Some(d)
    }

    fn setup_pending(&mut self) {
        let mut changed = false;
        for d in 0..self.devices.len() {
            if self.devices[d].needs_setup && self.devices[d].transport.is_some() {
                self.setup(d);
                changed = true;
            }
        }
        if changed {
            self.publish();
        }
    }

    /// After (re)connecting: read everything and apply what the device forgets.
    fn setup(&mut self, d: usize) {
        self.devices[d].needs_setup = false;
        self.devices[d].features.clear();
        self.read_battery(d);
        if !self.devices[d].online {
            return;
        }
        // This feature sends events but has no getter in the settings UI.
        self.feature(d, F::WIRELESS_STATUS);
        match self.devices[d].kind {
            Kind::Keyboard => {
                self.read_keyboard(d);
                self.reapply_keyboard(d);
            }
            Kind::Mouse => {
                self.sync_mouse(d);
            }
            Kind::Other => {}
        }
    }

    fn refresh(&mut self, settings: bool) {
        // A connected receiver must not prevent a missing Bluetooth device from returning.
        self.rescan();
        for d in 0..self.devices.len() {
            if self.devices[d].transport.is_none() || self.devices[d].needs_setup {
                continue;
            }
            let was_online = self.devices[d].online;
            self.read_battery(d);
            if !self.devices[d].online {
                continue;
            }
            if !was_online {
                self.devices[d].reconnected(Instant::now());
                continue;
            }
            match self.devices[d].kind {
                Kind::Keyboard if settings => self.read_keyboard(d),
                Kind::Mouse => {
                    // The mouse drops the app's settings when it powers off: check and re-apply.
                    let cfg = self.config.device(&self.devices[d].name);
                    if settings || cfg.dpi.is_some() || cfg.rate.is_some() {
                        self.sync_mouse(d);
                    }
                }
                _ => {}
            }
        }
    }

    fn read_battery(&mut self, d: usize) {
        let battery = match self.dcall(d, F::UNIFIED_BATTERY, 1, &[]) {
            Ok(p) => Some(hidpp::decode_unified_battery(&p)),
            Err(CallError::Unsupported) => self.dcall(d, F::BATTERY_STATUS, 0, &[]).ok().map(|p| hidpp::decode_battery_status(&p)),
            Err(_) => None,
        };
        if let Some(b) = battery {
            self.set_battery(d, b);
        }
    }

    fn set_battery(&mut self, d: usize, b: Battery) {
        let dev = &mut self.devices[d];
        if dev.battery != Some(b) {
            log!("{}: batería {} % ({})", dev.name, b.percent, b.charging.label());
        }
        dev.online = true;
        dev.battery = Some(b);
        dev.battery_at = Some(Instant::now());
        self.check_alert(d);
    }

    fn check_alert(&mut self, d: usize) {
        let dev = &mut self.devices[d];
        let Some(b) = dev.battery else { return };
        if b.charging == Charging::Error {
            return;
        }
        if b.charging.powered() || b.percent > 20 {
            dev.alert = 0;
            return;
        }
        let (title, text) = if b.percent <= 5 && dev.alert < 2 {
            dev.alert = 2;
            ("Batería casi agotada", format!("{} está al {} %. Cárgalo pronto o se va a apagar.", dev.name, b.percent))
        } else if b.percent <= 15 && dev.alert < 1 {
            dev.alert = 1;
            ("Batería baja", format!("{} está al {} %. Conviene cargarlo.", dev.name, b.percent))
        } else {
            return;
        };
        self.notice(title, &text, true);
    }

    fn notice(&self, title: &str, text: &str, warning: bool) {
        log!("Aviso: {title}: {text}");
        self.shared.notices.lock().unwrap().push(Notice { title: title.into(), text: text.into(), warning });
        self.shared.post(WM_NOTICE);
    }

    fn read_keyboard(&mut self, d: usize) {
        let mut view = KeyboardView::default();
        if let Ok(p) = self.dcall(d, F::BACKLIGHT2, 0, &[]) {
            let b = Backlight::decode(&p);
            view.light = Some(if !b.enabled {
                Light::Off
            } else if b.mode() == hidpp::BACKLIGHT_MANUAL {
                Light::Fixed(b.level)
            } else {
                Light::Auto
            });
            view.light_auto = b.supports_auto();
            view.light_manual = b.supports_manual();
            view.light_levels = self.dcall(d, F::BACKLIGHT2, 2, &[]).map(|p| p[0]).unwrap_or(0);
            self.devices[d].backlight = Some(b);
        }
        if let Ok(p) = self.dcall(d, F::HOSTS_INFO, 0, &[]) {
            self.devices[d].host = p[3];
        }
        let host = self.devices[d].host;
        if let Ok(p) = self.dcall(d, F::FN_INVERSION, 0, &[host]) {
            view.fn_media = Some(p[1] != 0);
        }
        if let Ok(p) = self.dcall(d, F::DISABLE_KEYS, 0, &[]) {
            if let Ok(current) = self.dcall(d, F::DISABLE_KEYS, 1, &[]) {
                view.disable_supported = p[0] & KNOWN_KEYS;
                view.disabled = current[0];
            }
        }
        self.devices[d].keyboard = Some(view);
    }

    fn reapply_keyboard(&mut self, d: usize) {
        let Some(mask) = self.config.device(&self.devices[d].name).disabled_keys else { return };
        let Some(view) = self.devices[d].keyboard.clone() else { return };
        let mask = (view.disabled & !view.disable_supported) | (mask & view.disable_supported);
        if view.disable_supported != 0 && view.disabled != mask {
            log!("{}: vuelvo a desactivar teclas ({mask:#04x})", self.devices[d].name);
            match self.write_disabled(d, mask) {
                Ok(()) => {
                    if let Some(k) = self.devices[d].keyboard.as_mut() {
                        k.disabled = mask;
                    }
                }
                Err(e) => log!("{}: no se pudieron reaplicar las teclas: {}", self.devices[d].name, e.describe()),
            }
        }
    }

    fn write_disabled(&mut self, d: usize, mask: u8) -> Result<(), CallError> {
        self.dcall(d, F::DISABLE_KEYS, 2, &[mask])?;
        if self.dcall(d, F::DISABLE_KEYS, 1, &[])?[0] != mask {
            return Err(CallError::Verification);
        }
        Ok(())
    }

    fn change_disabled(&mut self, d: usize, mask: u8) -> Result<(), CallError> {
        let view = self.devices[d].keyboard.as_ref().ok_or(CallError::Unsupported)?;
        let toggled = (mask ^ view.disabled) & view.disable_supported;
        if toggled.count_ones() != 1 {
            return Err(CallError::Unsupported);
        }
        // The menu can stay open while another setting changes. Preserve every other bit.
        let before = self.dcall(d, F::DISABLE_KEYS, 1, &[])?[0];
        let desired = (before & !toggled) | (mask & toggled);
        let saved = desired & KNOWN_KEYS;
        let result = self.write_disabled(d, desired).and_then(|()| {
            self.config.update(&self.devices[d].name, |c| c.disabled_keys = (saved != 0).then_some(saved)).map_err(CallError::Save)
        });
        if let Err(error) = result {
            if self.write_disabled(d, before).is_err() {
                log!("Falló el cambio de teclas ({}) y su recuperación", error.describe());
                return Err(CallError::Recovery);
            }
            return Err(error);
        }
        Ok(())
    }

    fn apply(&mut self, id: u32, change: Change) {
        let Some(d) = self.devices.iter().position(|d| d.id == id) else { return };
        let name = self.devices[d].name.clone();
        let what = match change {
            Change::Light(_) => "la luz del teclado",
            Change::FnMedia(_) => "las teclas F1–F12",
            Change::DisabledKeys(_) => "las teclas desactivadas",
            Change::Dpi(_) => "la sensibilidad",
            Change::Rate(_) => "la frecuencia",
            Change::MouseOwnSettings => "la configuración del mouse",
        };
        log!("{name}: cambiar {what}");
        let result = match change {
            Change::Light(light) => self.set_light(d, light),
            Change::FnMedia(media) => {
                let host = self.devices[d].host;
                self.dcall(d, F::FN_INVERSION, 1, &[host, media as u8]).map(|_| ())
            }
            Change::DisabledKeys(mask) => self.change_disabled(d, mask),
            Change::Dpi(_) | Change::Rate(_) | Change::MouseOwnSettings => self.change_mouse(d, &change),
        };
        if let Err(e) = result {
            log!("{name}: no se pudo: {}", e.describe());
            self.notice(&format!("No se pudo cambiar {what}"), &format!("{name} {}.", e.describe()), false);
        }
        match self.devices[d].kind {
            Kind::Keyboard => self.read_keyboard(d),
            Kind::Mouse => {
                let _ = self.read_mouse(d);
            }
            Kind::Other => {}
        }
    }

    fn set_light(&mut self, d: usize, light: Light) -> Result<(), CallError> {
        let b = Backlight::decode(&self.dcall(d, F::BACKLIGHT2, 0, &[])?);
        let params = match light {
            Light::Off => b.encode(false, b.mode(), b.level),
            Light::Auto => b.encode(true, hidpp::BACKLIGHT_AUTO, 0),
            Light::Fixed(level) => b.encode(true, hidpp::BACKLIGHT_MANUAL, level),
        };
        self.dcall(d, F::BACKLIGHT2, 1, &params).map(|_| ())
    }

    fn process_reports(&mut self) {
        while let Some((t, report)) = self.reports.pop_front() {
            self.handle_report(t, &report);
        }
    }

    fn handle_report(&mut self, t: u32, report: &[u8]) {
        if let Some((index, online)) = hidpp::parse_connection(report) {
            match self.devices.iter().position(|d| d.transport == Some(t) && d.index == index) {
                Some(d) if online => self.devices[d].reconnected(Instant::now()),
                Some(d) => {
                    if self.devices[d].online {
                        log!("{}: se desconectó", self.devices[d].name);
                    }
                    self.devices[d].disconnected();
                    self.publish();
                }
                None if online => {
                    self.identify(t, index);
                }
                None => {}
            }
            return;
        }
        let Some(event) = hidpp::parse_event(report) else { return };
        let Some(d) = self.devices.iter().position(|d| d.transport == Some(t) && d.index == event.device) else {
            // A device that was asleep when the app started.
            let known_slot = match self.transports.get(&t).map(|tr| tr.link) {
                Some(Link::Receiver) => (1..=6).contains(&event.device),
                Some(Link::Bluetooth) => event.device == hidpp::DIRECT,
                None => false,
            };
            if known_slot {
                self.identify(t, event.device);
            }
            return;
        };
        let is = |w: &Worker, id: u16| w.devices[d].features.get(&id).is_some_and(|&i| i != 0 && i == event.feature_index);
        if !self.devices[d].online || is(self, F::WIRELESS_STATUS) {
            self.devices[d].reconnected(Instant::now());
        }
        if is(self, F::UNIFIED_BATTERY) && event.function == 0 {
            self.set_battery(d, hidpp::decode_unified_battery(&event.params));
            self.publish();
        } else if is(self, F::BATTERY_STATUS) && event.function == 0 {
            self.set_battery(d, hidpp::decode_battery_status(&event.params));
            self.publish();
        } else if is(self, F::FN_INVERSION) || is(self, F::BACKLIGHT2) || is(self, F::DISABLE_KEYS) {
            self.read_keyboard(d);
            self.publish();
        }
    }

    fn publish(&self) {
        let mut views: Vec<DeviceView> = self
            .devices
            .iter()
            .map(|d| DeviceView {
                id: d.id,
                name: d.name.clone(),
                kind: d.kind,
                link: d.link,
                online: d.online && d.transport.is_some(),
                battery: d.battery,
                battery_at: d.battery_at,
                keyboard: d.keyboard.clone(),
                mouse: d.mouse.clone(),
            })
            .collect();
        views.sort_by_key(|v| match v.kind {
            Kind::Keyboard => 0,
            Kind::Mouse => 1,
            Kind::Other => 2,
        });
        *self.shared.devices.lock().unwrap() = views;
        self.shared.post(WM_DEVICES);
    }

    /// Gives the mouse its own profile back, so it works the same without the app.
    fn quit(&mut self) -> bool {
        let mut clean = true;
        for d in 0..self.devices.len() {
            if self.devices[d].base.is_some() {
                match self.restore_mouse(d) {
                    Ok(()) => log!("{}: perfil interno confirmado al salir", self.devices[d].name),
                    Err(e) => {
                        clean = false;
                        log!("{}: no se pudo confirmar el perfil al salir: {}", self.devices[d].name, e.describe());
                    }
                }
            }
        }
        log!("Fin");
        clean
    }
}
