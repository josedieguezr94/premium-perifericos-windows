//! Premium Periféricos: Logitech keyboard and mouse battery levels and settings in the Windows tray.
#![windows_subsystem = "windows"]

mod app;
mod config;
mod devices;
mod hid;
mod hidpp;
#[macro_use]
mod log;
mod menu;
mod paint;
mod panel;
mod theme;

use std::process::ExitCode;
use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, LPARAM, WPARAM};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW};

#[derive(Debug, PartialEq)]
enum Action {
    Launch,
    Notify(usize),
    Ignore,
}

fn action(argument: Option<&str>, running: bool) -> Action {
    match (argument, running) {
        (None, false) => Action::Launch,
        (None, true) => Action::Notify(0),
        (Some("--menu"), true) => Action::Notify(1),
        (Some("--cerrar-menu"), true) => Action::Notify(2),
        (Some("--salir"), true) => Action::Notify(3),
        _ => Action::Ignore,
    }
}

fn main() -> ExitCode {
    let argument = std::env::args_os().nth(1);
    unsafe {
        let Ok(mutex) = CreateMutexW(None, false, w!("Local\\PremiumPerifericos.Instancia")) else {
            return ExitCode::FAILURE;
        };
        let running = GetLastError() == ERROR_ALREADY_EXISTS;
        let ok = match action(argument.as_ref().map(|s| s.to_str().unwrap_or_default()), running) {
            Action::Launch => {
                log::init();
                log!("Inicio, versión {}", env!("CARGO_PKG_VERSION"));
                app::run()
            }
            Action::Notify(what) => {
                FindWindowW(app::MAIN_CLASS, None).and_then(|hwnd| PostMessageW(Some(hwnd), app::WM_SHOW, WPARAM(what), LPARAM(0))).is_ok()
            }
            Action::Ignore => true,
        };
        let _ = CloseHandle(mutex);
        if ok {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_commands_never_launch_a_new_instance() {
        assert_eq!(action(None, false), Action::Launch);
        assert_eq!(action(None, true), Action::Notify(0));
        for (arg, code) in [("--menu", 1), ("--cerrar-menu", 2), ("--salir", 3)] {
            assert_eq!(action(Some(arg), false), Action::Ignore);
            assert_eq!(action(Some(arg), true), Action::Notify(code));
        }
        assert_eq!(action(Some("--desconocido"), true), Action::Ignore);
    }
}
