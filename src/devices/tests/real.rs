//! Manual diagnostics. Never load saved preferences or allow real I/O in the default suite.
use super::*;
use windows::core::{w, Owned};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Threading::CreateMutexW;

fn reserve_session() -> Owned<HANDLE> {
    unsafe {
        let mutex = Owned::new(CreateMutexW(None, false, w!("Local\\PremiumPerifericos.Instancia")).unwrap());
        assert_ne!(GetLastError(), ERROR_ALREADY_EXISTS, "Cierra la app con --salir antes de probar el hardware");
        mutex
    }
}

fn connected() -> Worker {
    let mut w = Worker::new(Shared::new(), Config::default());
    w.rescan();
    w.process_reports();
    w.setup_pending();
    for dev in &w.devices {
        eprintln!(
            "{} online={} battery={:?} keyboard={:?} host={} backlight={:?} mouse={:?}",
            dev.name, dev.online, dev.battery, dev.keyboard, dev.host, dev.backlight, dev.mouse
        );
    }
    w
}

#[test]
#[ignore = "requires explicit access to the user's HID devices"]
fn inspect_devices() {
    if std::env::var("PP_HID").as_deref() != Ok("leer") {
        return;
    }
    let _session = reserve_session();
    let w = connected();
    assert!(w.devices.iter().any(|d| d.online && d.battery.is_some()));
    assert!(w.devices.iter().all(|d| d.base.is_none()));
}

fn keyboard(w: &Worker) -> usize {
    let mut matches =
        w.devices.iter().enumerate().filter(|(_, d)| {
            d.name == "MX Keys Mini" && d.kind == Kind::Keyboard && d.link == Link::Bluetooth && d.online && d.host != 0xff
        });
    let (d, _) = matches.next().expect("MX Keys Mini unavailable");
    assert!(matches.next().is_none());
    d
}

#[test]
#[ignore = "temporary MX Keys Mini change, requires explicit consent and PP_HID"]
fn keyboard_round_trip() {
    let mode = std::env::var("PP_HID").unwrap_or_default();
    if !matches!(mode.as_str(), "probar-luz" | "probar-fn") {
        return;
    }
    let _session = reserve_session();
    let mut w = connected();
    let d = keyboard(&w);
    let dev = &w.devices[d];
    let (id, host) = (dev.id, dev.host);
    let original = dev.keyboard.clone().unwrap();
    let backlight = dev.backlight.unwrap();
    let (temporary, restore) = if mode == "probar-luz" {
        assert_eq!(original.light, Some(Light::Auto));
        assert!(original.light_auto && backlight.mode() == hidpp::BACKLIGHT_AUTO);
        (Change::Light(Light::Off), Change::Light(Light::Auto))
    } else {
        let media = original.fn_media.unwrap();
        (Change::FnMedia(!media), Change::FnMedia(media))
    };

    // Do not assert or exit between the two commands. Even a missed reply needs a restore.
    w.apply(id, temporary);
    let during = w.devices[d].keyboard.clone();
    std::thread::sleep(Duration::from_millis(300));
    w.devices[d].host = host;
    w.apply(id, restore.clone());
    if w.devices[d].keyboard.as_ref() != Some(&original) {
        std::thread::sleep(Duration::from_millis(500));
        w.devices[d].host = host;
        w.apply(id, restore);
    }
    eprintln!("during={during:?}, restored={:?}, backlight={:?}", w.devices[d].keyboard, w.devices[d].backlight);
    assert_eq!(w.devices[d].keyboard.as_ref(), Some(&original));
    assert_eq!(w.devices[d].host, host);
    let after = w.devices[d].backlight.unwrap();
    assert_eq!(
        (after.options, after.hands_out, after.hands_in, after.powered),
        (backlight.options, backlight.hands_out, backlight.hands_in, backlight.powered)
    );
    let during = during.unwrap();
    if mode == "probar-luz" {
        assert_eq!(during.light, Some(Light::Off));
    } else {
        assert_eq!(during.fn_media, original.fn_media.map(|v| !v));
    }
    assert!(w.shared.notices.lock().unwrap().is_empty());
}
