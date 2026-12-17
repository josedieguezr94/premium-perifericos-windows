//! Light or dark, following Windows (taskbar and apps can differ), and the accent color.

use windows::core::w;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD};

use crate::paint::Rgb;

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub taskbar_dark: bool,
    pub background: Rgb,
    pub text: Rgb,
    pub secondary: Rgb,
    pub tile: Rgb,
    pub track: Rgb,
    pub divider: Rgb,
    pub accent: Rgb,
    pub low: Rgb,
    pub charging: Rgb,
}

fn dword(name: windows::core::PCWSTR) -> Option<u32> {
    let mut v = 0u32;
    let mut size = 4u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            name,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    r.is_ok().then_some(v)
}

/// Accent palette: 8 colors from lightest to darkest; Windows uses a lighter one on dark backgrounds.
fn accent(dark: bool) -> Rgb {
    let mut data = [0u8; 32];
    let mut size = 32u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent"),
            w!("AccentPalette"),
            RRF_RT_REG_BINARY,
            None,
            Some(data.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
    };
    if r.is_ok() && size >= 32 {
        let i = if dark { 1 } else { 4 } * 4;
        Rgb(data[i], data[i + 1], data[i + 2])
    } else if dark {
        Rgb(0x4C, 0xC2, 0xFF)
    } else {
        Rgb(0x00, 0x5F, 0xB8)
    }
}

pub fn current() -> Theme {
    let dark = dword(w!("AppsUseLightTheme")) == Some(0);
    let taskbar_dark = dword(w!("SystemUsesLightTheme")) != Some(1);
    if dark {
        Theme {
            dark,
            taskbar_dark,
            background: Rgb(0x2B, 0x2B, 0x2B),
            text: Rgb(0xFF, 0xFF, 0xFF),
            secondary: Rgb(0xC5, 0xC5, 0xC5),
            tile: Rgb(0x3A, 0x3A, 0x3A),
            track: Rgb(0x48, 0x48, 0x48),
            divider: Rgb(0x3D, 0x3D, 0x3D),
            accent: accent(true),
            low: Rgb(0xFF, 0x99, 0xA4),
            charging: Rgb(0x6C, 0xCB, 0x5F),
        }
    } else {
        Theme {
            dark,
            taskbar_dark,
            background: Rgb(0xF9, 0xF9, 0xF9),
            text: Rgb(0x1B, 0x1B, 0x1B),
            secondary: Rgb(0x5D, 0x5D, 0x5D),
            tile: Rgb(0xEA, 0xEA, 0xEA),
            track: Rgb(0xD6, 0xD6, 0xD6),
            divider: Rgb(0xE5, 0xE5, 0xE5),
            accent: accent(false),
            low: Rgb(0xC4, 0x2B, 0x1C),
            charging: Rgb(0x0F, 0x7B, 0x0F),
        }
    }
}

impl Theme {
    /// Colors for the tray icon, which sits on the taskbar (its own light/dark setting).
    pub fn icon_colors(&self) -> (Rgb, Rgb, Rgb) {
        if self.taskbar_dark {
            (Rgb(0xFF, 0xFF, 0xFF), Rgb(0xFF, 0x6B, 0x6B), Rgb(0x6C, 0xCB, 0x5F))
        } else {
            (Rgb(0x1B, 0x1B, 0x1B), Rgb(0xC4, 0x2B, 0x1C), Rgb(0x0F, 0x7B, 0x0F))
        }
    }
}
