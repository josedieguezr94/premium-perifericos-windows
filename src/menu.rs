//! Right-click menu: the settings of each device, start with Windows, quit.

use windows::core::PWSTR;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, GetMenuItemCount, InsertMenuItemW, HMENU, MENUITEMINFOW, MFS_CHECKED, MFS_DISABLED, MFT_RADIOCHECK,
    MFT_STRING, MF_SEPARATOR, MIIM_FTYPE, MIIM_ID, MIIM_STATE, MIIM_STRING, MIIM_SUBMENU,
};

use crate::devices::{Change, DeviceView, Kind, Light};
use crate::hidpp::{self, Charging};
use crate::panel;

#[derive(Debug, Clone)]
pub enum Action {
    Set(u32, Change),
    Autostart(bool),
    Quit,
}

use crate::config::DPI_CHOICES;

#[derive(Default)]
struct Item {
    checked: bool,
    radio: bool,
    disabled: bool,
}

struct Builder {
    actions: Vec<Action>,
}

impl Builder {
    unsafe fn add(&mut self, menu: HMENU, label: &str, action: Option<Action>, item: Item, submenu: Option<HMENU>) {
        let mut wide: Vec<u16> = label.encode_utf16().chain(Some(0)).collect();
        let id = match action {
            Some(a) => {
                self.actions.push(a);
                self.actions.len() as u32
            }
            None => 0,
        };
        let mut state = Default::default();
        if item.checked {
            state |= MFS_CHECKED;
        }
        if item.disabled {
            state |= MFS_DISABLED;
        }
        let mut info = MENUITEMINFOW {
            cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_ID | MIIM_STRING | MIIM_FTYPE | MIIM_STATE,
            fType: if item.radio { MFT_STRING | MFT_RADIOCHECK } else { MFT_STRING },
            fState: state,
            wID: id,
            dwTypeData: PWSTR(wide.as_mut_ptr()),
            ..Default::default()
        };
        if let Some(s) = submenu {
            info.fMask |= MIIM_SUBMENU;
            info.hSubMenu = s;
        }
        let at = GetMenuItemCount(Some(menu)).max(0) as u32;
        let _ = InsertMenuItemW(menu, at, true, &info);
    }

    unsafe fn separator(&self, menu: HMENU) {
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
    }
}

fn header(d: &DeviceView) -> String {
    if !d.online {
        return format!("{} · desconectado", d.name);
    }
    match d.battery {
        Some(b) if b.charging != Charging::No => format!("{} · {} % ({})", d.name, b.percent, b.charging.label()),
        Some(b) => format!("{} · {} %", d.name, b.percent),
        None => d.name.clone(),
    }
}

/// Builds the menu. The returned actions are indexed by command id - 1.
pub unsafe fn build(devices: &[DeviceView], autostart: bool) -> windows::core::Result<(HMENU, Vec<Action>)> {
    let menu = CreatePopupMenu()?;
    let mut b = Builder { actions: Vec::new() };
    for d in devices {
        // A title, not an option (only one item per menu can be bold, so it goes in grey).
        b.add(menu, &header(d), None, Item { disabled: true, ..Default::default() }, None);
        match d.kind {
            Kind::Keyboard => keyboard(&mut b, menu, d)?,
            Kind::Mouse => mouse(&mut b, menu, d)?,
            Kind::Other => {}
        }
        b.separator(menu);
    }
    if devices.is_empty() {
        b.add(menu, "No encuentro el teclado ni el mouse", None, Item { disabled: true, ..Default::default() }, None);
        b.separator(menu);
    }
    b.add(menu, "Iniciar con Windows", Some(Action::Autostart(!autostart)), Item { checked: autostart, ..Default::default() }, None);
    b.add(menu, "Salir", Some(Action::Quit), Item::default(), None);
    Ok((menu, b.actions))
}

unsafe fn keyboard(b: &mut Builder, menu: HMENU, d: &DeviceView) -> windows::core::Result<()> {
    let Some(k) = &d.keyboard else { return Ok(()) };
    let off = !d.online;
    let set = |c: Change| Some(Action::Set(d.id, c));

    if let Some(light) = k.light {
        let sub = CreatePopupMenu()?;
        if k.light_auto {
            b.add(
                sub,
                "Automática (se enciende al acercar las manos)",
                set(Change::Light(Light::Auto)),
                Item { radio: true, checked: light == Light::Auto, ..Default::default() },
                None,
            );
        }
        if k.light_manual && k.light_levels > 1 {
            let levels = CreatePopupMenu()?;
            for level in 0..k.light_levels {
                let label = match level {
                    0 => "Nivel 1 (mínimo)".to_string(),
                    l if l + 1 == k.light_levels => format!("Nivel {} (máximo)", l + 1),
                    l => format!("Nivel {}", l + 1),
                };
                b.add(
                    levels,
                    &label,
                    set(Change::Light(Light::Fixed(level))),
                    Item { radio: true, checked: light == Light::Fixed(level), ..Default::default() },
                    None,
                );
            }
            b.add(sub, "Fija", None, Item { radio: true, checked: matches!(light, Light::Fixed(_)), ..Default::default() }, Some(levels));
        }
        b.add(
            sub,
            "Apagada",
            set(Change::Light(Light::Off)),
            Item { radio: true, checked: light == Light::Off, ..Default::default() },
            None,
        );
        b.add(menu, "Luz del teclado", None, Item { disabled: off, ..Default::default() }, Some(sub));
    }

    if let Some(media) = k.fn_media {
        let sub = CreatePopupMenu()?;
        b.add(
            sub,
            "Volumen, brillo y otras funciones (F1–F12 con Fn)",
            set(Change::FnMedia(true)),
            Item { radio: true, checked: media, ..Default::default() },
            None,
        );
        b.add(
            sub,
            "F1–F12 normales (las funciones con Fn)",
            set(Change::FnMedia(false)),
            Item { radio: true, checked: !media, ..Default::default() },
            None,
        );
        b.add(menu, "Teclas F1–F12", None, Item { disabled: off, ..Default::default() }, Some(sub));
    }

    if k.disable_supported != 0 {
        let sub = CreatePopupMenu()?;
        for (bit, label) in [(hidpp::KEY_CAPS_LOCK, "Bloq Mayús"), (hidpp::KEY_INSERT, "Insert"), (hidpp::KEY_WINDOWS, "Windows")] {
            if k.disable_supported & bit != 0 {
                let on = k.disabled & bit != 0;
                b.add(sub, label, set(Change::DisabledKeys(k.disabled ^ bit)), Item { checked: on, ..Default::default() }, None);
            }
        }
        b.add(menu, "Desactivar teclas", None, Item { disabled: off, ..Default::default() }, Some(sub));
    }
    Ok(())
}

unsafe fn mouse(b: &mut Builder, menu: HMENU, d: &DeviceView) -> windows::core::Result<()> {
    let Some(m) = &d.mouse else { return Ok(()) };
    let off = !d.online || !m.can_control;
    let set = |c: Change| Some(Action::Set(d.id, c));

    if let Some(current) = m.dpi {
        let sub = CreatePopupMenu()?;
        let mut choices: Vec<u16> = DPI_CHOICES.to_vec();
        if !choices.contains(&current) {
            choices.push(current);
            choices.sort();
        }
        for dpi in choices {
            b.add(
                sub,
                &format!("{dpi} DPI"),
                set(Change::Dpi(dpi)),
                Item { radio: true, checked: dpi == current, disabled: !DPI_CHOICES.contains(&dpi) },
                None,
            );
        }
        b.add(menu, &format!("Sensibilidad: {current} DPI"), None, Item { disabled: off, ..Default::default() }, Some(sub));
    }

    if let Some(current) = m.rate {
        let sub = CreatePopupMenu()?;
        b.add(sub, "Más alta: responde más rápido y gasta más batería", None, Item { disabled: true, ..Default::default() }, None);
        b.separator(sub);
        for i in 0..8u8 {
            if m.rates & (1 << i) != 0 {
                b.add(
                    sub,
                    &format!("{} Hz", hidpp::rate_hz(i)),
                    set(Change::Rate(i)),
                    Item { radio: true, checked: i == current, ..Default::default() },
                    None,
                );
            }
        }
        b.add(menu, &format!("Frecuencia: {} Hz", hidpp::rate_hz(current)), None, Item { disabled: off, ..Default::default() }, Some(sub));
    }

    if m.controlled {
        b.add(
            menu,
            "Volver a la configuración guardada en el mouse",
            set(Change::MouseOwnSettings),
            Item { disabled: !d.online, ..Default::default() },
            None,
        );
    }
    Ok(())
}

/// Text for the icon's tooltip (Windows cuts it at 127 characters).
pub fn tooltip(devices: &[DeviceView]) -> String {
    if devices.is_empty() {
        return "Premium Periféricos\nNo encuentro el teclado ni el mouse".into();
    }
    let lines: Vec<String> = devices
        .iter()
        .map(|d| {
            let state = if !d.online {
                "desconectado".to_string()
            } else {
                match d.battery {
                    Some(b) if b.charging != Charging::No => format!("{} %, {}", b.percent, b.charging.label()),
                    Some(b) => format!("{} %", b.percent),
                    None => "sin dato".into(),
                }
            };
            format!("{}: {state}", panel::kind_name(d))
        })
        .collect();
    let mut s = lines.join("\n");
    if s.chars().count() > 127 {
        s = s.chars().take(127).collect();
    }
    s
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::devices::{KeyboardView, Link, MouseView};
    use crate::hidpp::Battery;
    use windows::Win32::UI::WindowsAndMessaging::{DestroyMenu, GetMenuStringW, GetSubMenu, MF_BYPOSITION};

    pub(crate) fn devices() -> Vec<DeviceView> {
        let keyboard = KeyboardView {
            light: Some(Light::Auto),
            light_levels: 8,
            light_auto: true,
            light_manual: true,
            fn_media: Some(true),
            disable_supported: 0x19,
            disabled: 0,
        };
        let mouse = MouseView { dpi: Some(1200), rates: 0x7F, rate: Some(3), controlled: false, can_control: true };
        vec![
            DeviceView {
                id: 1,
                name: "MX Keys Mini".into(),
                kind: Kind::Keyboard,
                link: Link::Bluetooth,
                online: true,
                battery: Some(Battery { percent: 30, charging: Charging::No }),
                battery_at: None,
                keyboard: Some(keyboard),
                mouse: None,
            },
            DeviceView {
                id: 2,
                name: "PRO X SUPERLIGHT 2c".into(),
                kind: Kind::Mouse,
                link: Link::Receiver,
                online: true,
                battery: Some(Battery { percent: 69, charging: Charging::Yes }),
                battery_at: None,
                keyboard: None,
                mouse: Some(mouse),
            },
        ]
    }

    unsafe fn texts(menu: HMENU) -> Vec<String> {
        (0..GetMenuItemCount(Some(menu)).max(0) as u32)
            .map(|i| {
                let mut buf = [0u16; 128];
                let n = GetMenuStringW(menu, i, Some(&mut buf), MF_BYPOSITION);
                String::from_utf16_lossy(&buf[..n.max(0) as usize])
            })
            .collect()
    }

    #[test]
    fn every_device_gets_its_title_and_options() {
        unsafe {
            let (menu, actions) = build(&devices(), true).unwrap();
            let t = texts(menu);
            assert_eq!(
                t,
                [
                    "MX Keys Mini · 30 %",
                    "Luz del teclado",
                    "Teclas F1–F12",
                    "Desactivar teclas",
                    "",
                    "PRO X SUPERLIGHT 2c · 69 % (cargando)",
                    "Sensibilidad: 1200 DPI",
                    "Frecuencia: 1000 Hz",
                    "",
                    "Iniciar con Windows",
                    "Salir",
                ]
            );
            // Disabled keys offered: the ones the keyboard supports (0x19 = Caps Lock, Insert, Windows).
            assert_eq!(texts(GetSubMenu(menu, 3)), ["Bloq Mayús", "Insert", "Windows"]);
            assert_eq!(texts(GetSubMenu(menu, 7)).len(), 2 + 7);
            assert!(matches!(actions.last(), Some(Action::Quit)));
            let _ = DestroyMenu(menu);
        }
    }

    #[test]
    fn charging_problems_are_visible_in_both_tray_texts() {
        let mut devices = devices();
        devices[1].battery.as_mut().unwrap().charging = Charging::Error;
        assert!(header(&devices[1]).contains("problema al cargar"));
        assert!(tooltip(&devices).contains("problema al cargar"));
        devices[1].online = false;
        assert!(!tooltip(&devices).contains("problema al cargar"));
    }

    #[test]
    fn tooltip_is_short() {
        assert_eq!(tooltip(&devices()), "Teclado: 30 %\nMouse: 69 %, cargando");
    }
}
