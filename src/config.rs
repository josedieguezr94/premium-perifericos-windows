//! Settings chosen in the menu that the devices forget (the mouse when it powers off, the
//! disabled keys when the keyboard reconnects), so the app applies them again.
//! Stored per device name in %APPDATA%\PremiumPerifericos\ajustes.txt.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::hidpp::{KEY_CAPS_LOCK, KEY_INSERT, KEY_WINDOWS};

pub const DPI_CHOICES: [u16; 8] = [400, 800, 1000, 1200, 1600, 2000, 2400, 3200];
pub(crate) const KNOWN_KEYS: u8 = KEY_CAPS_LOCK | KEY_INSERT | KEY_WINDOWS;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceConfig {
    pub dpi: Option<u16>,
    /// Report rate index (125 << index Hz).
    pub rate: Option<u8>,
    /// Bit mask of disabled keys.
    pub disabled_keys: Option<u8>,
}

impl DeviceConfig {
    fn is_empty(&self) -> bool {
        *self == DeviceConfig::default()
    }
}

#[derive(Debug, Clone, Default)]
pub struct Config {
    // Parsed configurations are in-memory until associated with a file by load().
    file: Option<PathBuf>,
    read_error: Option<io::ErrorKind>,
    devices: BTreeMap<String, DeviceConfig>,
}

fn path() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("PremiumPerifericos").join("ajustes.txt")
}

// Keep the old file in place until the complete replacement is ready on the same volume.
fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temp = path.with_extension(format!("txt.{}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&temp)?;
    let written = file.write_all(text.as_bytes()).and_then(|_| file.sync_all());
    drop(file);
    let result = written.and_then(|_| fs::rename(&temp, path));
    if result.is_err() {
        // Only remove the temporary file we created above.
        let _ = fs::remove_file(temp);
    }
    result
}

impl Config {
    pub fn load() -> Config {
        Self::load_from(path())
    }

    pub(crate) fn load_from(path: PathBuf) -> Config {
        let mut config = match fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Self::default(),
            Err(e) => {
                crate::log!("No se pudieron leer los ajustes: {e}");
                Self { read_error: Some(e.kind()), ..Self::default() }
            }
        };
        config.file = Some(path);
        config
    }

    pub fn device(&self, name: &str) -> DeviceConfig {
        self.devices.get(name).cloned().unwrap_or_default()
    }

    /// Only publish the new preferences once the replacement succeeds.
    pub fn update(&mut self, name: &str, change: impl FnOnce(&mut DeviceConfig)) -> io::Result<()> {
        if let Some(kind) = self.read_error {
            return Err(io::Error::from(kind));
        }
        let mut next = self.clone();
        let device = next.devices.entry(name.to_owned()).or_default();
        change(device);
        if device.is_empty() {
            next.devices.remove(name);
        }
        if let Some(file) = &next.file {
            write_atomic(file, &next.render())?;
        }
        *self = next;
        Ok(())
    }

    pub fn parse(text: &str) -> Config {
        let mut config = Config::default();
        let mut current: Option<String> = None;
        for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') {
                current = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')).filter(|n| !n.trim().is_empty()).map(str::to_owned);
                continue;
            }
            let (Some(name), Some((key, value))) = (current.as_ref(), line.split_once('=')) else { continue };
            let d = config.devices.entry(name.clone()).or_default();
            let value = value.trim();
            match key.trim() {
                "dpi" => d.dpi = value.parse().ok().filter(|v| DPI_CHOICES.contains(v)),
                "frecuencia" => d.rate = value.parse().ok().filter(|&v| v < 8),
                "teclas_desactivadas" => d.disabled_keys = value.parse().ok().filter(|&v| v & !KNOWN_KEYS == 0),
                _ => {}
            }
        }
        config.devices.retain(|_, d| !d.is_empty());
        config
    }

    pub fn render(&self) -> String {
        let mut out = String::from(
            "# Premium Periféricos: ajustes elegidos en el menú que la app vuelve a aplicar.\r\n\
             # frecuencia = índice (0 = 125 Hz, 3 = 1000 Hz, 6 = 8000 Hz).\r\n",
        );
        for (name, d) in &self.devices {
            out.push_str(&format!("\r\n[{name}]\r\n"));
            if let Some(v) = d.dpi {
                out.push_str(&format!("dpi={v}\r\n"));
            }
            if let Some(v) = d.rate {
                out.push_str(&format!("frecuencia={v}\r\n"));
            }
            if let Some(v) = d.disabled_keys {
                out.push_str(&format!("teclas_desactivadas={v}\r\n"));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut c = Config::default();
        c.devices.insert("PRO X SUPERLIGHT 2c".into(), DeviceConfig { dpi: Some(1600), rate: Some(4), disabled_keys: None });
        c.devices.insert("MX Keys Mini".into(), DeviceConfig { dpi: None, rate: None, disabled_keys: Some(16) });
        let back = Config::parse(&c.render());
        assert_eq!(back.device("PRO X SUPERLIGHT 2c"), DeviceConfig { dpi: Some(1600), rate: Some(4), disabled_keys: None });
        assert_eq!(back.device("MX Keys Mini").disabled_keys, Some(16));
        assert_eq!(back.device("Otro"), DeviceConfig::default());
    }

    #[test]
    fn ignores_junk() {
        let c = Config::parse("dpi=5\n[Mouse]\ndpi=abc\nfrecuencia=3\nnada\n[Vacío]\n");
        assert_eq!(c.device("Mouse"), DeviceConfig { dpi: None, rate: Some(3), disabled_keys: None });
        assert!(!c.devices.contains_key("Vacío"));
    }

    #[test]
    fn rejects_out_of_menu_values_and_incomplete_sections() {
        let c = Config::parse("\u{feff}[Uno]\ndpi=800\n[Dos\ndpi=1600\n[Tres]\ndpi=65535\nfrecuencia=8\nteclas_desactivadas=255\n");
        assert_eq!(c.device("Uno").dpi, Some(800));
        assert!(c.device("Tres").is_empty());
        assert_eq!(c.devices.len(), 1);
    }

    #[test]
    fn failed_replacement_preserves_file_and_memory() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join(format!("config-test-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let p = root.join("ajustes.txt");
        let mut c = Config::load_from(p.clone());
        c.update("Mouse", |d| d.dpi = Some(800)).unwrap();
        c.update("Mouse", |d| d.dpi = Some(1200)).unwrap();
        let lock = fs::OpenOptions::new().read(true).share_mode(1).open(&p).unwrap();
        assert!(c.update("Mouse", |d| d.dpi = Some(1600)).is_err());
        drop(lock);
        assert_eq!(c.device("Mouse").dpi, Some(1200));
        assert_eq!(Config::load_from(p.clone()).device("Mouse").dpi, Some(1200));
        fs::write(&p, [0xff, 0x80]).unwrap();
        assert!(Config::load_from(p.clone()).update("Mouse", |d| d.rate = Some(2)).is_err());
        assert_eq!(fs::read(&p).unwrap(), [0xff, 0x80]);
        fs::remove_file(p).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
