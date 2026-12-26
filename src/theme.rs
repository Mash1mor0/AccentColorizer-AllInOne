use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SystemParametersInfoW};

use crate::color::{Rgb, encode_wide, get_current_dark_system_accent, get_current_system_accent};

pub const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub apps_dark: bool,
    pub system_dark: bool,
    pub high_contrast: bool,
    pub light: Rgb,
    pub dark: Rgb,
}

impl Theme {
    pub fn read(custom: Option<&str>) -> Self {
        let accent = custom.and_then(Rgb::from_hex);
        Self {
            apps_dark: uses_dark_mode("AppsUseLightTheme"),
            system_dark: uses_dark_mode("SystemUsesLightTheme"),
            high_contrast: high_contrast(),
            light: accent.unwrap_or_else(get_current_system_accent),
            dark: accent.unwrap_or_else(get_current_dark_system_accent),
        }
    }

    pub fn palette(self) -> (Rgb, Rgb) {
        (self.light, self.dark)
    }
}

fn uses_dark_mode(value: &str) -> bool {
    let mut light = 1u32;
    let mut size = size_of::<u32>() as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            encode_wide(PERSONALIZE).as_ptr(),
            encode_wide(value).as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut light).cast(),
            &mut size,
        )
    };
    result == 0 && light == 0
}

pub fn high_contrast() -> bool {
    let mut state: HIGHCONTRASTW = unsafe { std::mem::zeroed() };
    state.cbSize = size_of::<HIGHCONTRASTW>() as u32;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            state.cbSize,
            (&raw mut state).cast(),
            0,
        )
    };
    ok != 0 && state.dwFlags & HCF_HIGHCONTRASTON != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_windows_theme_without_writing() {
        let active = Theme::read(None);
        println!("Current theme: {active:?}");
        let custom = Theme::read(Some("#1256ab"));
        assert_eq!(custom.light, Rgb::new(18, 86, 171));
        assert_eq!(custom.dark, custom.light);
    }
}
