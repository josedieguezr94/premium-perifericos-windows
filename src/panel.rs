//! The small window that opens with a click on the icon: each device with its battery.

use std::time::Duration;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW, SelectObject, SetBkMode, SetTextColor,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DIB_RGB_COLORS, DRAW_TEXT_FORMAT,
    DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, HDC, HFONT, OUT_DEFAULT_PRECIS, SRCCOPY,
    TRANSPARENT,
};

use crate::devices::{DeviceView, Kind, Link};
use crate::hidpp::Charging;
use crate::paint::{Canvas, Rgb};
use crate::theme::Theme;

// Layout in 96-DPI pixels.
const PAD: f32 = 16.0;
const WIDTH: f32 = 340.0;
const HEADER: f32 = 20.0;
const HEADER_GAP: f32 = 14.0;
const ROW: f32 = 52.0;
const ROW_GAP: f32 = 12.0;
const TILE: f32 = 40.0;
const FOOTER_GAP: f32 = 14.0;
const FOOTER: f32 = 18.0;
const FOOTER_TOP: f32 = 10.0;

pub fn size(devices: usize, dpi: u32) -> (i32, i32) {
    let k = dpi as f32 / 96.0;
    let rows = devices.max(1) as f32;
    let h = PAD + HEADER + HEADER_GAP + rows * ROW + (rows - 1.0) * ROW_GAP + FOOTER_GAP + 1.0 + FOOTER_TOP + FOOTER + PAD;
    ((WIDTH * k).round() as i32, (h * k).round() as i32)
}

pub fn kind_name(d: &DeviceView) -> &'static str {
    match d.kind {
        Kind::Keyboard => "Teclado",
        Kind::Mouse => "Mouse",
        Kind::Other => "Dispositivo",
    }
}

pub fn ago(d: Duration) -> String {
    let m = d.as_secs() / 60;
    match m {
        0 => "recién".into(),
        1..=59 => format!("hace {m} min"),
        60..=2879 => format!("hace {} h", m / 60),
        _ => format!("hace {} días", m / 1440),
    }
}

pub fn battery_warning(d: &DeviceView) -> bool {
    d.battery.is_some_and(|b| b.charging == Charging::Error || (b.percent <= 15 && !b.charging.powered()))
}

pub fn percent_text(d: &DeviceView) -> String {
    d.battery.map(|b| format!("{} %", b.percent)).unwrap_or_else(|| "—".into())
}

pub fn status_text(d: &DeviceView) -> String {
    let link = match d.link {
        Link::Bluetooth => "Bluetooth",
        Link::Receiver => "Receptor USB",
    };
    if !d.online {
        return match d.battery_at {
            Some(t) => format!("Desconectado o en reposo · dato {}", ago(t.elapsed())),
            None => "Desconectado o en reposo".into(),
        };
    }
    match d.battery.map(|b| b.charging) {
        Some(c) if c != Charging::No => format!("{link} · {}", c.label()),
        _ if battery_warning(d) => format!("{link} · batería baja, conviene cargarlo"),
        _ => link.into(),
    }
}

fn colorref(c: Rgb) -> windows::Win32::Foundation::COLORREF {
    windows::Win32::Foundation::COLORREF(c.0 as u32 | (c.1 as u32) << 8 | (c.2 as u32) << 16)
}

unsafe fn font(px: f32, weight: i32, face: PCWSTR) -> HFONT {
    CreateFontW(
        -(px.round() as i32),
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        DEFAULT_CHARSET,
        OUT_DEFAULT_PRECIS,
        CLIP_DEFAULT_PRECIS,
        CLEARTYPE_QUALITY,
        0,
        face,
    )
}

unsafe fn text(hdc: HDC, s: &str, r: (f32, f32, f32, f32), f: HFONT, c: Rgb, format: DRAW_TEXT_FORMAT) {
    let mut wide: Vec<u16> = s.encode_utf16().collect();
    let mut rect = RECT { left: r.0.round() as i32, top: r.1.round() as i32, right: r.2.round() as i32, bottom: r.3.round() as i32 };
    let old = SelectObject(hdc, f.into());
    SetTextColor(hdc, colorref(c));
    DrawTextW(hdc, &mut wide, &mut rect, format | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
    SelectObject(hdc, old);
}

pub unsafe fn paint(hdc: HDC, width: i32, height: i32, dpi: u32, theme: &Theme, devices: &[DeviceView]) {
    let k = dpi as f32 / 96.0;
    let (w, h) = (width.max(1) as usize, height.max(1) as usize);
    let right = width as f32 - PAD * k;
    let text_x = (PAD + TILE + 12.0) * k;

    // Shapes first (anti-aliased), then text on top with ClearType.
    let mut canvas = Canvas::new(w, h);
    canvas.fill(theme.background);
    let row_y = |i: usize| (PAD + HEADER + HEADER_GAP) * k + i as f32 * (ROW + ROW_GAP) * k;
    for (i, d) in devices.iter().enumerate() {
        let y = row_y(i);
        canvas.round_rect((PAD * k, y + (ROW - TILE) / 2.0 * k, TILE * k, TILE * k), 8.0 * k, theme.tile, 1.0);
        let bar_y = y + 26.0 * k;
        let bar_w = right - text_x;
        canvas.round_rect((text_x, bar_y, bar_w, 6.0 * k), 3.0 * k, theme.track, 1.0);
        if let Some(b) = d.battery {
            let fill = if !d.online {
                theme.secondary
            } else if b.charging.powered() {
                theme.charging
            } else if battery_warning(d) {
                theme.low
            } else {
                theme.accent
            };
            let fw = (bar_w * b.percent.min(100) as f32 / 100.0).max(if b.percent > 0 { 6.0 * k } else { 0.0 });
            canvas.round_rect((text_x, bar_y, fw, 6.0 * k), 3.0 * k, fill, if d.online { 1.0 } else { 0.6 });
        }
    }
    let rows = devices.len().max(1);
    let footer_y = row_y(rows) - ROW_GAP * k + FOOTER_GAP * k;
    canvas.round_rect((PAD * k, footer_y, width as f32 - 2.0 * PAD * k, k.max(1.0)), 0.0, theme.divider, 1.0);

    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: -(h as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mem = CreateCompatibleDC(Some(hdc));
    let mut bits = std::ptr::null_mut();
    let Ok(bitmap) = CreateDIBSection(Some(mem), &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
        let _ = DeleteDC(mem);
        return;
    };
    let pixels = canvas.bgra_premultiplied();
    std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());
    let old_bitmap = SelectObject(mem, bitmap.into());
    SetBkMode(mem, TRANSPARENT);

    let face = w!("Segoe UI Variable Text");
    let title = font(15.0 * k, 600, w!("Segoe UI Variable Display"));
    let bold = font(14.0 * k, 600, face);
    let small = font(12.0 * k, 400, face);
    let icons = font(20.0 * k, 400, w!("Segoe Fluent Icons"));

    text(mem, "Periféricos", (PAD * k, PAD * k, right, (PAD + HEADER) * k), title, theme.text, DT_LEFT);
    if devices.is_empty() {
        let y = row_y(0);
        text(mem, "No encuentro el teclado ni el mouse.", (PAD * k, y, right, y + 26.0 * k), bold, theme.text, DT_LEFT);
        text(
            mem,
            "Revisa que estén encendidos y conectados.",
            (PAD * k, y + 26.0 * k, right, y + ROW * k),
            small,
            theme.secondary,
            DT_LEFT,
        );
    }
    for (i, d) in devices.iter().enumerate() {
        let y = row_y(i);
        let glyph = match d.kind {
            Kind::Keyboard => "\u{E765}",
            Kind::Mouse => "\u{E962}",
            Kind::Other => "\u{E772}",
        };
        let tile_y = y + (ROW - TILE) / 2.0 * k;
        text(
            mem,
            glyph,
            (PAD * k, tile_y, (PAD + TILE) * k, tile_y + TILE * k),
            icons,
            if d.online { theme.text } else { theme.secondary },
            DT_CENTER,
        );
        let pct_w = 64.0 * k;
        text(
            mem,
            &d.name,
            (text_x, y, right - pct_w, y + 22.0 * k),
            bold,
            if d.online { theme.text } else { theme.secondary },
            DT_LEFT | DT_END_ELLIPSIS,
        );
        let pct_color = if !d.online {
            theme.secondary
        } else if battery_warning(d) {
            theme.low
        } else {
            theme.text
        };
        text(mem, &percent_text(d), (right - pct_w, y, right, y + 22.0 * k), bold, pct_color, DT_RIGHT);
        text(mem, &status_text(d), (text_x, y + 34.0 * k, right, y + ROW * k), small, theme.secondary, DT_LEFT | DT_END_ELLIPSIS);
    }
    let fy = footer_y + (1.0 + FOOTER_TOP) * k;
    text(mem, "Clic derecho en el ícono para los ajustes", (PAD * k, fy, right, fy + FOOTER * k), small, theme.secondary, DT_LEFT);

    let _ = BitBlt(hdc, 0, 0, width, height, Some(mem), 0, 0, SRCCOPY);
    SelectObject(mem, old_bitmap);
    for f in [title, bold, small, icons] {
        let _ = DeleteObject(f.into());
    }
    let _ = DeleteObject(bitmap.into());
    let _ = DeleteDC(mem);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hidpp::Battery;
    use std::time::Instant;

    fn device(online: bool, percent: u8, charging: Charging) -> DeviceView {
        DeviceView {
            id: 1,
            name: "PRO X SUPERLIGHT 2c".into(),
            kind: Kind::Mouse,
            link: Link::Receiver,
            online,
            battery: Some(Battery { percent, charging }),
            battery_at: Some(Instant::now()),
            keyboard: None,
            mouse: None,
        }
    }

    #[test]
    fn status_lines() {
        let error = device(true, 80, Charging::Error);
        assert!(battery_warning(&error));
        assert!(!Charging::Error.powered());
        assert_eq!(status_text(&error), "Receptor USB · problema al cargar");
        assert_eq!(status_text(&device(true, 8, Charging::Yes)), "Receptor USB · cargando");
        assert_eq!(status_text(&device(true, 12, Charging::No)), "Receptor USB · batería baja, conviene cargarlo");
        assert_eq!(status_text(&device(true, 60, Charging::No)), "Receptor USB");
        assert_eq!(status_text(&device(false, 60, Charging::No)), "Desconectado o en reposo · dato recién");
        assert_eq!(percent_text(&device(true, 30, Charging::No)), "30 %");
    }

    #[test]
    fn ages() {
        assert_eq!(ago(Duration::from_secs(30)), "recién");
        assert_eq!(ago(Duration::from_secs(5 * 60)), "hace 5 min");
        assert_eq!(ago(Duration::from_secs(3 * 3600)), "hace 3 h");
        assert_eq!(ago(Duration::from_secs(3 * 86400)), "hace 3 días");
    }

    #[test]
    fn panel_grows_with_devices() {
        let (w1, h1) = size(1, 96);
        let (_, h2) = size(2, 96);
        assert_eq!(w1, 340);
        assert_eq!(h2 - h1, (ROW + ROW_GAP) as i32);
        assert_eq!(size(2, 168).0, 595);
    }
}
