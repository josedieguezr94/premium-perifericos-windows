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

// The test has no window to receive WM_DEVICECHANGE, so rediscover a lost
// Bluetooth interface here. The receiver stays open and uses its normal events.
fn wait_for_power_cycle(w: &mut Worker, d: usize) -> bool {
    let limit = Instant::now() + Duration::from_secs(360);
    let mut next_probe = Instant::now() + Duration::from_secs(2);
    let mut disconnected = false;
    let mut returned = None;
    eprintln!("LISTO: apaga {} por 6 segundos y vuelve a encenderlo.", w.devices[d].name);
    while Instant::now() < limit {
        w.next_refresh = Instant::now() + Duration::from_millis(400);
        if w.reports.is_empty() {
            w.wait();
        }
        w.process_reports();
        if !w.devices[d].online {
            if !disconnected {
                eprintln!("Desconexión confirmada");
            }
            disconnected = true;
            returned = None;
        }
        w.setup_pending();
        let now = Instant::now();
        if w.rescan_at.is_some_and(|deadline| deadline <= now) {
            w.rescan_at = None;
            next_probe = now;
        }
        if now >= next_probe {
            next_probe = now + Duration::from_secs(1);
            if w.devices[d].transport.is_none() {
                w.rescan();
                w.setup_pending();
            } else if !disconnected {
                w.read_battery(d);
            }
        }
        if disconnected && w.devices[d].online {
            let since = *returned.get_or_insert(now);
            if now.duration_since(since) >= Duration::from_secs(3) {
                return true;
            }
        }
    }
    false
}

#[test]
#[ignore = "requires a physical MX Keys Mini power cycle and explicit permission"]
fn keyboard_power_cycle() {
    if std::env::var("PP_HID").as_deref() != Ok("ciclo-teclado") {
        return;
    }
    let _session = reserve_session();
    let mut w = connected();
    let d = keyboard(&w);
    let initial = w.devices[d].keyboard.clone().unwrap();
    let light = w.devices[d].backlight.unwrap();
    let host = w.devices[d].host;
    let id = w.devices[d].id;
    assert_eq!(initial.light, Some(Light::Auto));
    assert!(initial.light_auto && light.mode() == hidpp::BACKLIGHT_AUTO);
    let media = initial.fn_media.unwrap();
    let mut temporary = initial.clone();
    temporary.light = Some(Light::Off);
    temporary.fn_media = Some(!media);
    w.apply(id, Change::Light(Light::Off));
    w.apply(id, Change::FnMedia(!media));
    let applied = w.devices[d].keyboard.as_ref() == Some(&temporary);
    eprintln!("Valores temporales: {:?}", w.devices[d].keyboard);
    let cycled = applied && wait_for_power_cycle(&mut w, d);
    w.read_keyboard(d);
    let after = w.devices[d].keyboard.clone();
    eprintln!("Después del ciclo: {after:?}");
    for _ in 0..2 {
        w.devices[d].host = host;
        w.apply(id, Change::FnMedia(media));
        w.apply(id, Change::Light(Light::Auto));
        if w.devices[d].keyboard.as_ref() == Some(&initial) {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
        w.rescan();
    }
    eprintln!("Restaurado: {:?}, {:?}", w.devices[d].keyboard, w.devices[d].backlight);
    assert_eq!(w.devices[d].keyboard.as_ref(), Some(&initial));
    assert_eq!(w.devices[d].host, host);
    let restored = w.devices[d].backlight.unwrap();
    assert_eq!(
        (restored.options, restored.hands_out, restored.hands_in, restored.powered),
        (light.options, light.hands_out, light.hands_in, light.powered)
    );
    assert!(cycled);
    assert_eq!(after, Some(temporary));
    assert!(w.shared.notices.lock().unwrap().iter().all(|notice| notice.warning));
}

#[test]
#[ignore = "requires a physical PRO X SUPERLIGHT 2c power cycle and explicit permission"]
fn mouse_power_cycle() {
    if std::env::var("PP_HID").as_deref() != Ok("ciclo-mouse") {
        return;
    }
    let _session = reserve_session();
    let mut w = connected();
    let mut matches = w
        .devices
        .iter()
        .enumerate()
        .filter(|(_, dev)| dev.online && dev.kind == Kind::Mouse && dev.link == Link::Receiver && dev.name == "PRO X SUPERLIGHT 2c");
    let d = matches.next().expect("Mouse unavailable").0;
    assert!(matches.next().is_none());
    let before = w.read_mouse(d).unwrap();
    let initial = w.devices[d].mouse.clone().unwrap();
    assert!(!initial.controlled && initial.can_control && w.devices[d].base.is_none());
    let dpi = if initial.dpi == Some(1000) { 1200 } else { 1000 };
    let rate = if initial.rate == Some(2) { 3 } else { 2 };
    assert_ne!(initial.rates & (1 << rate), 0);
    eprintln!("Perfil original: {before:?}");
    let result = (|| -> Result<bool, CallError> {
        w.change_mouse(d, &Change::Dpi(dpi))?;
        w.change_mouse(d, &Change::Rate(rate))?;
        let target = w.read_mouse(d)?;
        eprintln!("Valores temporales: {target:?}");
        if !wait_for_power_cycle(&mut w, d) {
            return Ok(false);
        }
        let after = w.read_mouse(d)?;
        eprintln!("Después del ciclo: {after:?}");
        Ok(after == target && w.devices[d].base.is_some())
    })();
    // Quit must run even after a rejected command or a lost reply.
    eprintln!("Resultado del ciclo: {result:?}");
    let clean = w.quit();
    std::thread::sleep(Duration::from_millis(500));
    let restored = w.read_mouse(d);
    eprintln!("Lectura tras la salida: {restored:?}");
    assert!(clean);
    assert_eq!(restored.unwrap(), before);
    assert_eq!(w.devices[d].mouse.as_ref(), Some(&initial));
    assert!(result.unwrap());
}
