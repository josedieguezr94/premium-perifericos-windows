//! Small text log in %LOCALAPPDATA%\PremiumPerifericos\registro.txt, to see later what the
//! devices answered (connections, errors, settings applied).

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

const MAX_BYTES: u64 = 512 * 1024;

pub fn dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("PremiumPerifericos")
}

fn path() -> PathBuf {
    dir().join("registro.txt")
}

/// Starts a fresh file when the old one got big.
pub fn init() {
    let _ = fs::create_dir_all(dir());
    if fs::metadata(path()).map(|m| m.len() > MAX_BYTES).unwrap_or(false) {
        let _ = fs::rename(path(), dir().join("registro-anterior.txt"));
    }
}

pub fn write(message: &str) {
    if cfg!(test) {
        eprintln!("{message}");
        return;
    }
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let line = format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}  {}\r\n", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, message);
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path()) {
        let _ = f.write_all(line.as_bytes());
    }
    #[cfg(debug_assertions)]
    eprint!("{line}");
}

#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => { $crate::log::write(&format!($($arg)*)) };
}
