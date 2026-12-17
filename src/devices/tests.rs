use super::*;

mod mouse;
mod real;

fn event(feature_index: u8) -> [u8; hidpp::LONG_LEN] {
    let mut report = [0; hidpp::LONG_LEN];
    report[..3].copy_from_slice(&[hidpp::REPORT_LONG, 1, feature_index]);
    report
}

fn simulated_device() -> Worker {
    let mut worker = Worker::new(Shared::new(), Config::default());
    worker.devices.push(Device {
        id: 2,
        transport: Some(1),
        index: 1,
        name: "Prueba".into(),
        kind: Kind::Other,
        link: Link::Receiver,
        features: HashMap::new(),
        online: true,
        battery: None,
        battery_at: None,
        keyboard: None,
        backlight: None,
        host: 0xff,
        mouse: None,
        base: None,
        needs_setup: true,
        last_reconnect: None,
        alert: 0,
    });
    worker.mock_call = Some(Box::new(|index, function, params| {
        let mut reply = [0u8; 16];
        reply[0] = match (index, function, params) {
            (0, 0, [0x10, 0x04]) => 7,
            (0, 0, [0x1d, 0x4b]) => 13,
            (7, 1, []) => 42,
            _ => panic!("unexpected call {index} {function} {params:?}"),
        };
        Ok(reply)
    }));
    worker
}

#[test]
fn discovery_populates_the_view_and_registers_wireless_events_before_sleep() {
    let mut w = simulated_device();
    w.setup_pending();
    assert_eq!(w.shared.devices.lock().unwrap()[0].battery.unwrap().percent, 42);
    w.handle_report(1, &event(12));
    assert!(!w.devices[0].needs_setup);
    w.handle_report(1, &event(13));
    assert!(w.devices[0].needs_setup);
    w.setup_pending();
    assert!(!w.devices[0].needs_setup);
}

#[test]
fn one_setup_for_a_burst_even_across_separate_waits() {
    let mut w = simulated_device();
    w.setup_pending();
    w.handle_report(1, &[0x10, 1, 0x41, 4, 0xe1, 0, 0]);
    w.handle_report(1, &[0x10, 1, 0x41, 4, 0xa1, 0, 0]);
    let first = w.devices[0].last_reconnect.unwrap();
    w.setup_pending();
    w.handle_report(1, &event(13));
    w.handle_report(1, &event(13));
    assert!(!w.devices[0].needs_setup);
    assert_eq!(w.devices[0].last_reconnect, Some(first));
    let mut battery = event(7);
    battery[4] = 66;
    w.handle_report(1, &battery);
    assert_eq!(w.devices[0].battery.unwrap().percent, 66);
    w.handle_report(1, &[0x10, 1, 0x41, 4, 0xe1, 0, 0]);
    w.handle_report(1, &event(13));
    assert!(w.devices[0].needs_setup);
}

#[test]
fn reconnect_window_expires_and_does_not_hide_retry_after_error() {
    let mut w = simulated_device();
    let d = &mut w.devices[0];
    let start = Instant::now();
    d.reconnected(start);
    d.needs_setup = false;
    d.reconnected(start + RECONNECT_BURST - Duration::from_millis(1));
    assert!(!d.needs_setup);
    d.reconnected(start + RECONNECT_BURST);
    assert!(d.needs_setup);
    d.disconnected();
    d.reconnected(start + RECONNECT_BURST);
    assert!(d.needs_setup && d.online);
}

#[test]
fn disconnect_cancels_queued_setup_and_reconnect_reloads_features() {
    let mut w = simulated_device();
    w.handle_report(1, &[0x10, 1, 0x41, 4, 0xe1, 0, 0]);
    w.setup_pending();
    assert!(!w.devices[0].online);
    assert!(w.devices[0].battery.is_none());
    w.devices[0].features.insert(F::UNIFIED_BATTERY, 55);
    w.handle_report(1, &[0x10, 1, 0x41, 4, 0xa1, 0, 0]);
    w.setup_pending();
    assert!(w.devices[0].online);
    assert_eq!(w.devices[0].features[&F::UNIFIED_BATTERY], 7);
}

#[test]
fn alerts_are_sent_once_per_threshold_until_rearmed() {
    let mut w = simulated_device();
    for percent in [20, 15, 14, 6, 5, 5, 15, 20, 15] {
        w.set_battery(0, Battery { percent, charging: Charging::No });
    }
    assert_eq!(w.shared.notices.lock().unwrap().len(), 2);
    w.set_battery(0, Battery { percent: 10, charging: Charging::Yes });
    w.set_battery(0, Battery { percent: 10, charging: Charging::No });
    assert_eq!(w.shared.notices.lock().unwrap().len(), 3);
}

#[test]
fn keyboard_changes_keep_unrelated_bits_and_undo_failed_saves() {
    use std::cell::Cell;
    use std::rc::Rc;
    let mut w = simulated_device();
    w.devices[0].keyboard = Some(KeyboardView { disable_supported: KNOWN_KEYS, ..Default::default() });
    w.devices[0].features.insert(F::DISABLE_KEYS, 9);
    let actual = Rc::new(Cell::new(0x80));
    let keys = actual.clone();
    w.mock_call = Some(Box::new(move |index, function, params| {
        let mut reply = [0; 16];
        match (index, function, params) {
            (9, 1, []) => reply[0] = keys.get(),
            (9, 2, [mask]) => keys.set(*mask),
            _ => panic!("unexpected keyboard request"),
        }
        Ok(reply)
    }));
    w.change_disabled(0, hidpp::KEY_WINDOWS).unwrap();
    assert_eq!(actual.get(), 0x90);
    assert_eq!(w.config.device("Prueba").disabled_keys, Some(hidpp::KEY_WINDOWS));
    w.config = Config::load_from(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target"));
    assert!(matches!(w.change_disabled(0, hidpp::KEY_INSERT), Err(CallError::Save(_))));
    assert_eq!(actual.get(), 0x90);
}
