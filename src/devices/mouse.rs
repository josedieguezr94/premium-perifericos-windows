//! Only a transition from onboard mode initiated here gives us ownership of host mode.
//! Read back both settings before committing a choice. Never write a flash profile.

use super::{CallError, Change, Dpi, MouseView, Worker, F};
use crate::config::{DeviceConfig, DPI_CHOICES};
use crate::{hidpp, log};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct State {
    host: bool,
    dpi: Dpi,
    rate: u8,
}

impl Worker {
    fn host_mode(&mut self, d: usize) -> Result<bool, CallError> {
        match self.dcall(d, F::ONBOARD_PROFILES, 2, &[])?[0] {
            1 => Ok(false),
            2 => Ok(true),
            _ => Err(CallError::Verification),
        }
    }

    fn mouse_state(&mut self, d: usize) -> Result<State, CallError> {
        let host = self.host_mode(d)?;
        let dpi = Dpi::decode(&self.dcall(d, F::EXTENDED_DPI, 5, &[0])?);
        // 0x8061 reads a specific connection (0 = direct, 1 = gaming wireless).
        // The setter, by contrast, always targets the active connection.
        let connection = u8::from(self.devices[d].link == super::Link::Receiver);
        let rate = self.dcall(d, F::EXTENDED_REPORT_RATE, 2, &[connection])?[0];
        if dpi.x == 0 || dpi.y == 0 || rate >= 8 {
            return Err(CallError::Verification);
        }
        Ok(State { host, dpi, rate })
    }

    pub(super) fn read_mouse(&mut self, d: usize) -> Result<State, CallError> {
        self.devices[d].mouse = Some(MouseView::default());
        let state = self.mouse_state(d)?;
        if !state.host {
            // A power cycle drops host mode. Take a fresh snapshot next time.
            self.devices[d].base = None;
        }
        let rates = hidpp::rate_list(&self.dcall(d, F::EXTENDED_REPORT_RATE, 1, &[])?);
        let controlled = state.host && self.devices[d].base.is_some();
        self.devices[d].mouse = Some(MouseView {
            controlled,
            can_control: (!state.host || controlled) && rates & (1 << state.rate) != 0,
            dpi: Some(state.dpi.x),
            rate: Some(state.rate),
            rates,
        });
        Ok(state)
    }

    pub(super) fn sync_mouse(&mut self, d: usize) {
        let Ok(before) = self.read_mouse(d) else { return };
        let cfg = self.config.device(&self.devices[d].name);
        if cfg.dpi.is_none() && cfg.rate.is_none() {
            return;
        }
        if let Err(e) = self.update_mouse(d, before, cfg, false) {
            log!("{}: no se pudieron reaplicar los ajustes: {}", self.devices[d].name, e.describe());
            let _ = self.read_mouse(d);
        }
    }

    pub(super) fn change_mouse(&mut self, d: usize, change: &Change) -> Result<(), CallError> {
        let mut cfg = self.config.device(&self.devices[d].name);
        match *change {
            Change::Dpi(dpi) => cfg.dpi = Some(dpi),
            Change::Rate(rate) => cfg.rate = Some(rate),
            Change::MouseOwnSettings => {
                cfg.dpi = None;
                cfg.rate = None;
            }
            _ => return Err(CallError::Unsupported),
        }
        let before = self.read_mouse(d)?;
        self.update_mouse(d, before, cfg, true)
    }

    fn update_mouse(&mut self, d: usize, before: State, cfg: DeviceConfig, save: bool) -> Result<(), CallError> {
        let base = if before.host { self.devices[d].base.ok_or(CallError::ExternalControl)? } else { (before.dpi, before.rate) };
        let view = self.devices[d].mouse.as_ref().ok_or(CallError::Unsupported)?;
        let rate = cfg.rate.unwrap_or(base.1);
        if cfg.dpi.is_some_and(|v| !DPI_CHOICES.contains(&v)) || rate >= 8 || view.rates & (1 << rate) == 0 {
            return Err(CallError::Unsupported);
        }
        let dpi = cfg.dpi.map_or(base.0, |v| Dpi { x: v, y: v, ..base.0 });
        let desired = State { host: cfg.dpi.is_some() || cfg.rate.is_some(), dpi, rate };
        let name = self.devices[d].name.clone();
        let result: Result<(), CallError> = (|| {
            if desired != before {
                if !save {
                    log!("{name}: vuelvo a aplicar {} DPI y {} Hz", dpi.x, hidpp::rate_hz(rate));
                }
                self.write_mouse_state(d, desired, base)?;
            }
            if save {
                self.config.update(&name, |c| *c = cfg).map_err(CallError::Save)?;
            }
            Ok(())
        })();
        if let Err(error) = result {
            if desired != before {
                if let Err(recovery) = self.write_mouse_state(d, before, base) {
                    log!("{name}: falló el cambio ({}) y la recuperación ({})", error.describe(), recovery.describe());
                    return Err(CallError::Recovery);
                }
            }
            return Err(error);
        }
        if !save && desired != before {
            // write_mouse_state already verified the actual values.
            if let Some(view) = &mut self.devices[d].mouse {
                view.controlled = desired.host;
                view.dpi = Some(dpi.x);
                view.rate = Some(rate);
            }
        }
        Ok(())
    }

    fn write_mouse_state(&mut self, d: usize, target: State, base: (Dpi, u8)) -> Result<(), CallError> {
        if !target.host {
            return self.restore_mouse(d);
        }
        if !self.host_mode(d)? {
            // A timeout can also mean that the device switched but the reply was lost.
            self.devices[d].base = Some(base);
            self.dcall(d, F::ONBOARD_PROFILES, 1, &[2])?;
            if !self.host_mode(d)? {
                return Err(CallError::Verification);
            }
        } else if self.devices[d].base.is_none() {
            return Err(CallError::ExternalControl);
        }
        self.dcall(d, F::EXTENDED_DPI, 6, &target.dpi.encode())?;
        self.dcall(d, F::EXTENDED_REPORT_RATE, 3, &[target.rate])?;
        if self.mouse_state(d)? != target {
            return Err(CallError::Verification);
        }
        Ok(())
    }

    pub(super) fn restore_mouse(&mut self, d: usize) -> Result<(), CallError> {
        if self.devices[d].base.is_none() {
            return Ok(());
        }
        if self.host_mode(d)? {
            self.dcall(d, F::ONBOARD_PROFILES, 1, &[1])?;
            if self.host_mode(d)? {
                return Err(CallError::Verification);
            }
        }
        self.devices[d].base = None;
        Ok(())
    }
}
