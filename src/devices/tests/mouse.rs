use super::*;
use std::cell::RefCell;
use std::rc::Rc;

const PROFILE: Dpi = Dpi { x: 1200, y: 1000, lift_off: 2 };

struct Mouse {
    host: bool,
    dpi: Dpi,
    rate: u8,
    writes: usize,
    fail_rate: bool,
    ignore_dpi: bool,
    lose_host_reply: bool,
    refuse_restore: bool,
}

impl Mouse {
    fn power_cycle(&mut self) {
        self.host = false;
        self.dpi = PROFILE;
        self.rate = 3;
    }

    fn call(&mut self, index: u8, function: u8, params: &[u8]) -> Answer {
        let mut reply = [0u8; 16];
        match (index, function, params) {
            (0, 0, [0x81, 0]) => reply[0] = 10,
            (0, 0, [0x22, 2]) => reply[0] = 11,
            (0, 0, [0x80, 0x61]) => reply[0] = 12,
            (0, 0, [0x10, 4]) => reply[0] = 7,
            (0, 0, [0x1d, 0x4b]) => reply[0] = 13,
            (7, 1, []) => reply[0] = 55,
            (10, 2, []) => reply[0] = if self.host { 2 } else { 1 },
            (11, 5, [0]) => {
                reply[1..3].copy_from_slice(&self.dpi.x.to_be_bytes());
                reply[5..7].copy_from_slice(&self.dpi.y.to_be_bytes());
                reply[9] = self.dpi.lift_off;
            }
            (12, 1, []) => reply[1] = 0x7f,
            (12, 2, [0]) => reply[0] = 3,
            (12, 2, [1]) => reply[0] = self.rate,
            (10, 1, [2]) => {
                self.writes += 1;
                self.host = true;
                self.dpi = Dpi { x: 800, y: 800, lift_off: 1 };
                self.rate = 1;
                if self.lose_host_reply {
                    return Err(CallError::Timeout);
                }
            }
            (10, 1, [1]) => {
                self.writes += 1;
                if !self.refuse_restore {
                    self.power_cycle();
                }
            }
            (11, 6, [0, xh, xl, yh, yl, lift]) if self.host => {
                self.writes += 1;
                if !self.ignore_dpi {
                    self.dpi = Dpi { x: u16::from_be_bytes([*xh, *xl]), y: u16::from_be_bytes([*yh, *yl]), lift_off: *lift };
                }
            }
            (12, 3, [rate]) if self.host => {
                self.writes += 1;
                if std::mem::take(&mut self.fail_rate) {
                    return Err(CallError::Device(5));
                }
                self.rate = *rate;
            }
            _ => panic!("unexpected mouse command {index} {function} {params:?}"),
        }
        Ok(reply)
    }
}

fn mouse() -> (Worker, Rc<RefCell<Mouse>>) {
    let mut w = simulated_device();
    let m = Rc::new(RefCell::new(Mouse {
        host: false,
        dpi: PROFILE,
        rate: 3,
        writes: 0,
        fail_rate: false,
        ignore_dpi: false,
        lose_host_reply: false,
        refuse_restore: false,
    }));
    let device = m.clone();
    w.mock_call = Some(Box::new(move |index, function, params| device.borrow_mut().call(index, function, params)));
    w.devices[0].kind = Kind::Mouse;
    w.setup_pending();
    assert_eq!(m.borrow().writes, 0);
    (w, m)
}

#[test]
fn receiver_frequency_is_independent_of_the_direct_connection() {
    let (mut w, m) = mouse();
    m.borrow_mut().rate = 2;
    w.read_mouse(0).unwrap();
    assert_eq!(w.devices[0].mouse.as_ref().unwrap().rate, Some(2));
    w.devices[0].link = Link::Bluetooth;
    w.read_mouse(0).unwrap();
    assert_eq!(w.devices[0].mouse.as_ref().unwrap().rate, Some(3));
    assert_eq!(m.borrow().writes, 0);
}

#[test]
fn changes_are_verified_reapplied_after_power_cycle_and_restored_on_quit() {
    let (mut w, m) = mouse();
    w.apply(2, Change::Rate(5));
    assert_eq!(m.borrow().dpi, PROFILE);
    w.apply(2, Change::Dpi(1600));
    assert_eq!(w.config.device("Prueba").dpi, Some(1600));
    assert_eq!(w.config.device("Prueba").rate, Some(5));
    m.borrow_mut().power_cycle();
    w.handle_report(1, &event(13));
    w.setup_pending();
    assert_eq!(m.borrow().dpi, Dpi { x: 1600, y: 1600, lift_off: 2 });
    assert_eq!(m.borrow().rate, 5);
    let written = m.borrow().writes;
    w.sync_mouse(0);
    assert_eq!(m.borrow().writes, written);
    assert!(w.quit());
    assert!(!m.borrow().host);
    assert_eq!(m.borrow().dpi, PROFILE);
    assert_eq!(w.config.device("Prueba").rate, Some(5));
}

#[test]
fn invalid_settings_and_external_host_mode_never_trigger_writes() {
    let (mut w, m) = mouse();
    for change in [Change::Rate(7), Change::Rate(255), Change::Dpi(0)] {
        assert!(w.change_mouse(0, &change).is_err());
    }
    m.borrow_mut().host = true;
    w.sync_mouse(0);
    assert!(!w.devices[0].mouse.as_ref().unwrap().can_control);
    assert!(matches!(w.change_mouse(0, &Change::Dpi(800)), Err(CallError::ExternalControl)));
    assert!(w.quit());
    assert_eq!(m.borrow().writes, 0);
}

#[test]
fn partial_failure_restores_previous_host_settings_and_preferences() {
    let (mut w, m) = mouse();
    w.apply(2, Change::Rate(5));
    let saved = w.config.device("Prueba");
    m.borrow_mut().fail_rate = true;
    w.apply(2, Change::Dpi(2400));
    assert_eq!(w.shared.notices.lock().unwrap().len(), 1);
    assert_eq!(w.config.device("Prueba"), saved);
    assert!(m.borrow().host);
    assert_eq!(m.borrow().dpi, PROFILE);
    assert_eq!(m.borrow().rate, 5);
}

#[test]
fn lost_reply_or_failed_readback_restores_onboard_mode_without_saving() {
    for lost in [false, true] {
        let (mut w, m) = mouse();
        m.borrow_mut().lose_host_reply = lost;
        m.borrow_mut().ignore_dpi = !lost;
        assert!(w.change_mouse(0, &Change::Dpi(1600)).is_err());
        assert!(!m.borrow().host);
        assert!(w.devices[0].base.is_none());
        assert!(w.config.device("Prueba").dpi.is_none());
    }
}

#[test]
fn failed_save_undoes_the_change() {
    let (mut w, m) = mouse();
    // A directory cannot be loaded as a settings file.
    w.config = Config::load_from(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target"));
    assert!(matches!(w.change_mouse(0, &Change::Rate(4)), Err(CallError::Save(_))));
    assert!(!m.borrow().host);
    assert!(w.config.device("Prueba").rate.is_none());
}

#[test]
fn cannot_forget_preferences_until_the_mouse_confirms_restoration() {
    let (mut w, m) = mouse();
    w.apply(2, Change::Dpi(1600));
    m.borrow_mut().refuse_restore = true;
    assert!(w.change_mouse(0, &Change::MouseOwnSettings).is_err());
    assert_eq!(w.config.device("Prueba").dpi, Some(1600));
    assert!(w.devices[0].base.is_some());
    m.borrow_mut().refuse_restore = false;
    w.change_mouse(0, &Change::MouseOwnSettings).unwrap();
    assert!(w.config.device("Prueba").dpi.is_none());
    assert!(!m.borrow().host);
    assert!(w.devices[0].base.is_none());
}

#[test]
fn failed_profile_restore_is_reported_even_if_the_mouse_was_marked_offline() {
    let (mut w, m) = mouse();
    w.apply(2, Change::Dpi(800));
    w.devices[0].online = false;
    m.borrow_mut().refuse_restore = true;
    assert!(!w.quit());
    assert!(w.devices[0].base.is_some());
    assert!(m.borrow().host);
}
