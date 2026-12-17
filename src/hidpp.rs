//! HID++ 2.0: the protocol Logitech devices speak on their vendor HID collection.
//! Pure functions only (build requests, recognise replies, decode payloads), so they can be tested
//! with bytes captured from the real devices.

/// Software id put in every request; replies carry it back, device events carry 0.
pub const SWID: u8 = 0x0A;
pub const REPORT_SHORT: u8 = 0x10;
pub const REPORT_LONG: u8 = 0x11;
pub const LONG_LEN: usize = 20;
/// Device index used for a device connected directly (Bluetooth), not through a receiver.
pub const DIRECT: u8 = 0xFF;

/// Feature ids (what the device can do). Each device maps them to its own feature index.
pub mod feature {
    pub const DEVICE_NAME: u16 = 0x0005;
    pub const BATTERY_STATUS: u16 = 0x1000;
    pub const UNIFIED_BATTERY: u16 = 0x1004;
    pub const HOSTS_INFO: u16 = 0x1815;
    pub const BACKLIGHT2: u16 = 0x1982;
    pub const WIRELESS_STATUS: u16 = 0x1D4B;
    pub const EXTENDED_DPI: u16 = 0x2202;
    pub const FN_INVERSION: u16 = 0x40A3;
    pub const DISABLE_KEYS: u16 = 0x4521;
    pub const EXTENDED_REPORT_RATE: u16 = 0x8061;
    pub const ONBOARD_PROFILES: u16 = 0x8100;
}

/// A long request: `[0x11, device, feature index, function << 4 | swid, params...]`.
pub fn request(device: u8, feature_index: u8, function: u8, params: &[u8]) -> [u8; LONG_LEN] {
    let mut r = [0u8; LONG_LEN];
    r[0] = REPORT_LONG;
    r[1] = device;
    r[2] = feature_index;
    r[3] = (function << 4) | SWID;
    let n = params.len().min(LONG_LEN - 4);
    r[4..4 + n].copy_from_slice(&params[..n]);
    r
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reply {
    Ok([u8; 16]),
    /// HID++ 2.0 error from the device (5 = not allowed now, 2 = invalid argument, ...).
    Error(u8),
    /// HID++ 1.0 error from the receiver: the device is asleep, off or not paired there.
    Unreachable,
}

/// Recognises the reply to a request sent with `request(device, feature_index, function, ..)`.
/// Returns None for anything else (events, replies to other requests).
pub fn match_reply(report: &[u8], device: u8, feature_index: u8, function: u8) -> Option<Reply> {
    // Missing bytes must never be interpreted as zero-valued settings.
    let tag = (function << 4) | SWID;
    match report {
        [REPORT_LONG, d, f, t, rest @ ..] if *d == device && *f == feature_index && *t == tag => {
            Some(Reply::Ok(rest.get(..16)?.try_into().ok()?))
        }
        [REPORT_LONG, d, 0xFF, f, t, code, ..] if report.len() >= LONG_LEN && *d == device && *f == feature_index && *t == tag => {
            Some(Reply::Error(*code))
        }
        [REPORT_SHORT, d, 0x8F, f, t, _, _, ..] if *d == device && *f == feature_index && *t == tag => Some(Reply::Unreachable),
        _ => None,
    }
}

/// Something the device sent on its own (software id 0): battery changes, reconnections...
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Event {
    pub device: u8,
    pub feature_index: u8,
    pub function: u8,
    pub params: [u8; 16],
}

pub fn parse_event(report: &[u8]) -> Option<Event> {
    match report {
        [REPORT_LONG, d, f, t, rest @ ..] if *f != 0xFF && t & 0x0F == 0 => {
            let params = rest.get(..16)?.try_into().ok()?;
            Some(Event { device: *d, feature_index: *f, function: t >> 4, params })
        }
        _ => None,
    }
}

/// Receiver notification 0x41 (a paired device connected or disconnected): (device, online).
pub fn parse_connection(report: &[u8]) -> Option<(u8, bool)> {
    match report {
        [REPORT_SHORT, d @ 1..=6, 0x41, _, flags, _, _, ..] => Some((*d, flags & 0x40 == 0)),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Charging {
    No,
    Yes,
    Full,
    Error,
}

impl Charging {
    pub fn powered(self) -> bool {
        matches!(self, Self::Yes | Self::Full)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::No => "sin cargar",
            Self::Yes => "cargando",
            Self::Full => "carga completa",
            Self::Error => "problema al cargar",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub charging: Charging,
}

/// 0x1004 get_status (function 1) and its event (function 0): [percent, level, charging, external power].
pub fn decode_unified_battery(p: &[u8]) -> Battery {
    let percent = if p[0] != 0 {
        p[0].min(100)
    } else {
        // Devices without a percentage report a coarse level only.
        match p[1] {
            8 => 100,
            4 => 50,
            2 => 20,
            1 => 5,
            _ => 0,
        }
    };
    let charging = match p[2] {
        0 => Charging::No,
        1 | 2 => Charging::Yes,
        3 => Charging::Full,
        _ => Charging::Error,
    };
    Battery { percent, charging }
}

/// 0x1000 (older devices), function 0 and its event: [percent, next level, status].
pub fn decode_battery_status(p: &[u8]) -> Battery {
    let charging = match p[2] {
        0 => Charging::No,
        1 | 2 | 4 => Charging::Yes,
        3 => Charging::Full,
        _ => Charging::Error,
    };
    Battery { percent: p[0].min(100), charging }
}

/// Keyboard backlight (0x1982), as read with function 0.
/// Durations are in 5-second units, little endian (as the device sends them).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Backlight {
    pub enabled: bool,
    pub options: u8,
    pub supported: u8,
    pub level: u8,
    pub hands_out: u16,
    pub hands_in: u16,
    pub powered: u16,
}

pub const BACKLIGHT_AUTO: u8 = 1;
pub const BACKLIGHT_MANUAL: u8 = 3;

impl Backlight {
    pub fn decode(p: &[u8]) -> Backlight {
        let le = |i: usize| u16::from_le_bytes([p[i], p[i + 1]]);
        Backlight { enabled: p[0] != 0, options: p[1], supported: p[2], level: p[5], hands_out: le(6), hands_in: le(8), powered: le(10) }
    }

    /// 1 = automatic (light and proximity sensors), 3 = manual (fixed level).
    pub fn mode(&self) -> u8 {
        (self.options >> 3) & 0x03
    }

    pub fn supports_auto(&self) -> bool {
        self.supported & 0x08 != 0
    }

    pub fn supports_manual(&self) -> bool {
        self.supported & 0x20 != 0
    }

    /// Parameters for function 1 (set). Keeps the durations and the other option bits.
    pub fn encode(&self, enabled: bool, mode: u8, level: u8) -> [u8; 10] {
        let options = (self.options & 0x07) | ((mode & 0x03) << 3);
        let level = if mode == BACKLIGHT_MANUAL { level } else { 0 };
        let o = self.hands_out.to_le_bytes();
        let i = self.hands_in.to_le_bytes();
        let w = self.powered.to_le_bytes();
        [enabled as u8, options, 0xFF, level, o[0], o[1], i[0], i[1], w[0], w[1]]
    }
}

/// Keys that 0x4521 can disable (bit mask).
pub const KEY_CAPS_LOCK: u8 = 0x01;
pub const KEY_INSERT: u8 = 0x08;
pub const KEY_WINDOWS: u8 = 0x10;

/// Mouse sensitivity from 0x2202 function 5: [sensor, x(2, BE), default x, y, default y, lift-off].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dpi {
    pub x: u16,
    pub y: u16,
    pub lift_off: u8,
}

impl Dpi {
    pub fn decode(p: &[u8]) -> Dpi {
        let be = |i: usize| u16::from_be_bytes([p[i], p[i + 1]]);
        let x = if be(1) != 0 { be(1) } else { be(3) };
        let y = if be(5) != 0 { be(5) } else { be(7) };
        Dpi { x, y: if y != 0 { y } else { x }, lift_off: p[9] }
    }

    /// Keep independent axes when changing just the report rate or rolling back.
    pub fn encode(self) -> [u8; 6] {
        let [xh, xl] = self.x.to_be_bytes();
        let [yh, yl] = self.y.to_be_bytes();
        [0, xh, xl, yh, yl, self.lift_off]
    }
}

/// 0x8061 report rates: bit i of the list = 125 << i Hz is supported; the current one is an index.
pub fn rate_hz(index: u8) -> u32 {
    125u32 << index.min(7)
}

pub fn rate_list(p: &[u8]) -> u16 {
    u16::from_be_bytes([p[0], p[1]])
}

/// HID++ 2.0 error codes, for the log and messages.
pub fn error_name(code: u8) -> &'static str {
    match code {
        1 => "desconocido",
        2 => "argumento no válido",
        3 => "fuera de rango",
        4 => "error de hardware",
        5 => "no permitido ahora",
        6 => "función no existe",
        7 => "comando no existe",
        8 => "ocupado",
        9 => "no soportado",
        _ => "error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(s: &str) -> Vec<u8> {
        s.split_whitespace().map(|b| u8::from_str_radix(b, 16).unwrap()).collect()
    }

    #[test]
    fn builds_requests() {
        let r = request(DIRECT, 0x00, 1, &[0, 0, 0xAA]);
        assert_eq!(&r[..7], &[0x11, 0xFF, 0x00, 0x1A, 0, 0, 0xAA]);
        assert_eq!(r.len(), 20);
    }

    #[test]
    fn matches_replies_errors_and_ignores_others() {
        let ok = bytes("11 01 07 1A 1E 02 01 01 00 00 00 00 00 00 00 00 00 00 00 00");
        match match_reply(&ok, 1, 7, 1) {
            Some(Reply::Ok(p)) => assert_eq!(&p[..4], &[0x1E, 2, 1, 1]),
            other => panic!("{other:?}"),
        }
        assert_eq!(match_reply(&ok, 1, 7, 2), None);
        assert_eq!(match_reply(&ok, 2, 7, 1), None);
        let err = bytes("11 01 FF 0B 6A 05 00 00 00 00 00 00 00 00 00 00 00 00 00 00");
        assert_eq!(match_reply(&err, 1, 0x0B, 6), Some(Reply::Error(5)));
        let asleep = bytes("10 02 8F 00 1A 09 00");
        assert_eq!(match_reply(&asleep, 2, 0, 1), Some(Reply::Unreachable));
        // A battery event is not a reply.
        let event = bytes("11 01 07 00 1E 02 00 00 00 00 00 00 00 00 00 00 00 00 00 00");
        assert_eq!(match_reply(&event, 1, 7, 0), None);
    }

    #[test]
    fn incomplete_reports_do_not_confirm_changes_or_generate_events() {
        assert_eq!(match_reply(&[0x11, 1, 7, 0x1a], 1, 7, 1), None);
        assert_eq!(parse_event(&[0x11, 1, 7, 0]), None);
        assert_eq!(parse_connection(&[0x10, 1, 0x41, 4, 0xe1]), None);
        assert_eq!(parse_connection(&[0x10, 0xff, 0x41, 4, 0xa1, 0, 0]), None);
    }

    #[test]
    fn parses_events_and_connections() {
        let event = bytes("11 FF 06 00 1D 04 00 00 00 00 00 00 00 00 00 00 00 00 00 00");
        let e = parse_event(&event).unwrap();
        assert_eq!((e.device, e.feature_index, e.function, e.params[0]), (0xFF, 6, 0, 0x1D));
        let reply = bytes("11 FF 06 1A 1D 04 00 00 00 00 00 00 00 00 00 00 00 00 00 00");
        assert_eq!(parse_event(&reply), None);
        assert_eq!(parse_connection(&bytes("10 01 41 04 A1 9D 40")), Some((1, true)));
        assert_eq!(parse_connection(&bytes("10 01 41 04 E1 9D 40")), Some((1, false)));
    }

    #[test]
    fn decodes_batteries_read_from_the_real_devices() {
        // MX Keys Mini: 30 %, level "low", discharging.
        let k = decode_unified_battery(&bytes("1E 02 00 00"));
        assert_eq!(k, Battery { percent: 30, charging: Charging::No });
        // PRO X SUPERLIGHT 2c: 8 %, critical, charging on cable.
        let m = decode_unified_battery(&bytes("08 01 01 01"));
        assert_eq!(m, Battery { percent: 8, charging: Charging::Yes });
        assert_eq!(decode_unified_battery(&bytes("00 08 03 01")).percent, 100);
        assert_eq!(decode_unified_battery(&bytes("64 08 03 01")).charging, Charging::Full);
        assert_eq!(decode_battery_status(&bytes("32 14 00")), Battery { percent: 50, charging: Charging::No });
    }

    #[test]
    fn decodes_and_encodes_the_keyboard_backlight() {
        // Real reply: enabled, automatic, level 2, 60 s delays (12 × 5 s).
        let b = Backlight::decode(&bytes("01 0D 3D 01 00 02 0C 00 0C 00 0C 00 00 00 00 00"));
        assert!(b.enabled);
        assert_eq!(b.mode(), BACKLIGHT_AUTO);
        assert_eq!((b.level, b.hands_out, b.hands_in, b.powered), (2, 12, 12, 12));
        assert!(b.supports_auto() && b.supports_manual());
        assert_eq!(b.encode(true, BACKLIGHT_MANUAL, 5), [1, 0x1D, 0xFF, 5, 12, 0, 12, 0, 12, 0]);
        assert_eq!(b.encode(true, BACKLIGHT_AUTO, 5), [1, 0x0D, 0xFF, 0, 12, 0, 12, 0, 12, 0]);
        assert_eq!(b.encode(false, BACKLIGHT_AUTO, 0)[0], 0);
    }

    #[test]
    fn decodes_and_encodes_dpi() {
        // Real reply from the mouse: 1200 DPI, lift-off 2.
        let d = Dpi::decode(&bytes("00 04 B0 04 B0 04 B0 04 B0 02 00 00 00 00 00 00"));
        assert_eq!(d, Dpi { x: 1200, y: 1200, lift_off: 2 });
        assert_eq!(Dpi { x: 1600, y: 1600, lift_off: 2 }.encode(), [0, 0x06, 0x40, 0x06, 0x40, 2]);
        // Current value 0 means "default".
        assert_eq!(Dpi::decode(&bytes("00 00 00 03 20 00 00 03 20 01")).x, 800);
    }

    #[test]
    fn report_rates() {
        assert_eq!(rate_list(&bytes("00 7F")), 0x7F);
        assert_eq!(rate_hz(0), 125);
        assert_eq!(rate_hz(3), 1000);
        assert_eq!(rate_hz(6), 8000);
    }
}
