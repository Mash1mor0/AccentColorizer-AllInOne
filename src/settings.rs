use std::{env, fs, io, path::PathBuf};

use crate::{color::Rgb, listener::AppConfig};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Settings {
    pub(crate) config: AppConfig,
    pub(crate) hex: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            config: AppConfig::default(),
            hex: "#0078D4".into(),
        }
    }
}

impl Settings {
    pub(crate) fn from_fields(bits: u8, custom: bool, hex: &str) -> Option<Self> {
        if bits & !0x3f != 0 {
            return None;
        }
        let color = Rgb::from_hex(hex).map(|c| c.to_hex());
        if custom && color.is_none() {
            return None;
        }
        let hex = color.unwrap_or_else(|| "#0078D4".into());
        Some(Self {
            config: AppConfig {
                colorize_menus: bits & 1 != 0,
                colorize_progress_bar: bits & 2 != 0,
                colorize_explorer_selection: bits & 4 != 0,
                colorize_desktop_selection: bits & 8 != 0,
                colorize_e11_svg: bits & 16 != 0,
                restart_explorer: bits & 32 != 0,
                custom_accent_hex: custom.then(|| hex.clone()),
            },
            hex,
        })
    }

    pub(crate) fn pack(&self) -> String {
        let c = &self.config;
        let bits = u8::from(c.colorize_menus)
            | u8::from(c.colorize_progress_bar) << 1
            | u8::from(c.colorize_explorer_selection) << 2
            | u8::from(c.colorize_desktop_selection) << 3
            | u8::from(c.colorize_e11_svg) << 4
            | u8::from(c.restart_explorer) << 5;
        format!(
            "{bits:02x}.{}.{hex}",
            u8::from(c.custom_accent_hex.is_some()),
            hex = &self.hex[1..]
        )
    }

    pub(crate) fn unpack(data: &str) -> Option<Self> {
        let mut parts = data.split('.');
        let mask = parts.next()?;
        if mask.len() != 2 || !mask.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let bits = u8::from_str_radix(mask, 16).ok()?;
        let custom = match parts.next()? {
            "0" => false,
            "1" => true,
            _ => return None,
        };
        let hex = parts.next()?;
        if parts.next().is_some() || hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        Self::from_fields(bits, custom, hex)
    }

    pub(crate) fn load() -> io::Result<Self> {
        let path = profile_path()?;
        match fs::read_to_string(path) {
            Ok(data) => {
                Self::unpack(data.trim()).ok_or_else(|| io::Error::other("Invalid settings file"))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    pub(crate) fn save(&self) -> io::Result<()> {
        write_profile(&profile_path()?, self.pack().as_bytes())
    }
}

pub(crate) fn write_profile(path: &std::path::Path, data: &[u8]) -> io::Result<()> {
    use std::io::Write;
    fs::create_dir_all(
        path.parent()
            .ok_or_else(|| io::Error::other("Missing settings folder"))?,
    )?;
    let staged = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&staged)?;
    let result = file.write_all(data).and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| fs::rename(&staged, path));
    if result.is_err() {
        let _ = fs::remove_file(staged);
    }
    result
}

pub(crate) fn profile_path() -> io::Result<PathBuf> {
    env::var_os("LOCALAPPDATA")
        .map(|p| PathBuf::from(p).join("AccentColorizer").join("settings.v1"))
        .ok_or_else(|| io::Error::other("Windows did not provide LocalAppData"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_format_round_trips_all_switches_and_the_preview_color() {
        for bits in 0..=63 {
            for custom in [false, true] {
                let config = Settings::from_fields(bits, custom, "#abc123").unwrap();
                assert_eq!(Settings::unpack(&config.pack()), Some(config));
            }
        }
        assert!(!Settings::default().config.colorize_e11_svg);
    }
    #[test]
    fn rejects_invalid_payloads() {
        for s in [
            "ff.0.ffffff",
            "01.2.ffffff",
            "01.1.z12345",
            "01.1.ffffff.extra",
            "--apply",
            "",
        ] {
            assert!(Settings::unpack(s).is_none(), "{s}");
        }
        assert!(Settings::from_fields(0, true, "wrong").is_none());
    }
}
