use std::collections::HashMap;
use std::sync::Mutex;

use windows_sys::Win32::Graphics::Gdi::{
    BITMAP, COLOR_ACTIVECAPTION, COLOR_GRADIENTACTIVECAPTION, COLOR_HIGHLIGHT, COLOR_HOTLIGHT,
    COLOR_MENUHILIGHT, GetBitmapBits, GetObjectW, GetSysColor, HBITMAP, SetBitmapBits,
    SetSysColors,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::UI::Controls::{CloseThemeData, GetThemeBitmap, HTHEME, OpenThemeData};

use crate::color::{Rgb, encode_wide};
use crate::system::WindowsVersion;

const GBF_DIRECT: u32 = 1;
const TMT_DIBDATA: i32 = 2;

const SYS_ELEMENTS: [u32; 5] = [
    COLOR_ACTIVECAPTION as u32,
    COLOR_GRADIENTACTIVECAPTION as u32,
    COLOR_HIGHLIGHT as u32,
    COLOR_HOTLIGHT as u32,
    COLOR_MENUHILIGHT as u32,
];

type Colors = [u32; SYS_ELEMENTS.len()];
static SYSTEM_COLORS: Mutex<Option<(Colors, Colors)>> = Mutex::new(None);

pub fn modify_sys_colors(accent_h: f64) {
    let mut new_colors = [0u32; SYS_ELEMENTS.len()];

    let current_colors = SYS_ELEMENTS.map(|el| unsafe { GetSysColor(el as i32) });
    for (i, current) in current_colors.into_iter().enumerate() {
        let rgb = Rgb::from_colorref(current);
        let mut hsv = rgb.to_hsv();
        hsv.h = accent_h;
        let recolored = hsv.to_rgb();
        new_colors[i] = recolored.to_colorref();
    }

    let mut saved = SYSTEM_COLORS.lock().unwrap();
    let original = original_colors(*saved, current_colors);
    *saved = Some((original, new_colors));
    drop(saved);
    if current_colors != new_colors {
        unsafe {
            SetSysColors(
                SYS_ELEMENTS.len() as i32,
                SYS_ELEMENTS.as_ptr() as *const i32,
                new_colors.as_ptr(),
            );
        }
    }
}

// Keep changes made by Windows while the daemon was running.
fn original_colors(saved: Option<(Colors, Colors)>, current: Colors) -> Colors {
    let Some((original, applied)) = saved else {
        return current;
    };
    std::array::from_fn(|i| {
        if current[i] == applied[i] {
            original[i]
        } else {
            current[i]
        }
    })
}

// A separate "revert" process cannot access the daemon's in-memory snapshot.
pub fn revert_user_colors() {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    if crate::theme::high_contrast() {
        return;
    }
    let names = [
        "ActiveTitle",
        "GradientActiveTitle",
        "Hilight",
        "HotTrackingColor",
        "MenuHilight",
    ];
    let mut colors = SYS_ELEMENTS.map(|el| unsafe { GetSysColor(el as i32) });
    for (color, name) in colors.iter_mut().zip(names) {
        let mut data = [0u16; 32];
        let mut size = size_of_val(&data) as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                encode_wide(r"Control Panel\Colors").as_ptr(),
                encode_wide(name).as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                data.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if status == 0 {
            let value = String::from_utf16_lossy(&data);
            let mut values = value
                .trim_end_matches('\0')
                .split_whitespace()
                .map(str::parse::<u8>);
            if let (Some(Ok(r)), Some(Ok(g)), Some(Ok(b)), None) =
                (values.next(), values.next(), values.next(), values.next())
            {
                *color = Rgb::new(r, g, b).to_colorref();
            }
        }
    }
    unsafe {
        SetSysColors(
            SYS_ELEMENTS.len() as i32,
            SYS_ELEMENTS.as_ptr().cast(),
            colors.as_ptr(),
        );
    }
}

pub fn suspend_for_high_contrast() {
    *SYSTEM_COLORS.lock().unwrap() = None;
    // Restores only bitmaps that still match the handles we had modified.
    restore_cached_bitmaps();
}

pub fn restore_sys_colors() {
    if crate::theme::high_contrast() {
        suspend_for_high_contrast();
        return;
    }
    let saved = SYSTEM_COLORS.lock().unwrap().take();
    if saved.is_some() {
        let current = SYS_ELEMENTS.map(|el| unsafe { GetSysColor(el as i32) });
        let original = original_colors(saved, current);
        unsafe {
            SetSysColors(
                SYS_ELEMENTS.len() as i32,
                SYS_ELEMENTS.as_ptr().cast(),
                original.as_ptr(),
            );
        }
    }
    restore_cached_bitmaps();
}

fn set_preferred_app_mode(mode: i32) {
    unsafe {
        let uxtheme = GetModuleHandleW(encode_wide("uxtheme.dll").as_ptr());
        if !uxtheme.is_null()
            && let Some(proc) = GetProcAddress(uxtheme, 135 as *const u8)
        {
            let func: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(proc);
            func(mode);
        }
    }
}

fn flush_menu_themes() {
    unsafe {
        let uxtheme = GetModuleHandleW(encode_wide("uxtheme.dll").as_ptr());
        if !uxtheme.is_null()
            && let Some(proc) = GetProcAddress(uxtheme, 136 as *const u8)
        {
            let func: unsafe extern "system" fn() -> i32 = std::mem::transmute(proc);
            func();
        }
    }
}

fn init_dark_mode() {
    set_preferred_app_mode(1); // AllowDark
    flush_menu_themes();
}

type BitmapKey = (String, i32, i32, i32);
type PristineBitmapMap = HashMap<BitmapKey, (usize, Vec<u8>)>;

static PRISTINE_THEME_BITMAPS: Mutex<Option<PristineBitmapMap>> = Mutex::new(None);

pub fn invalidate_bitmap_cache() {
    *PRISTINE_THEME_BITMAPS.lock().unwrap() = None;
}

fn capture_and_save_pristine(
    class_name: &str,
    part_id: i32,
    state_id: i32,
    prop_id: i32,
    hbm: HBITMAP,
) {
    let key = (class_name.to_string(), part_id, state_id, prop_id);
    let mut guard = PRISTINE_THEME_BITMAPS.lock().unwrap();
    let map = guard.get_or_insert_with(HashMap::new);
    if map
        .get(&key)
        .is_some_and(|(handle, _)| *handle == hbm as usize)
    {
        return;
    }

    unsafe {
        let mut bm: BITMAP = std::mem::zeroed();
        if GetObjectW(
            hbm as *mut _,
            std::mem::size_of::<BITMAP>() as i32,
            &mut bm as *mut _ as *mut _,
        ) != 0
            && bm.bmBitsPixel == 32
            && bm.bmWidth > 0
            && bm.bmHeight > 0
        {
            let size = (bm.bmWidth * bm.bmHeight * 4) as usize;
            let mut orig = vec![0u8; size];
            if GetBitmapBits(hbm, size as i32, orig.as_mut_ptr() as *mut _) == size as i32 {
                map.insert(key, (hbm as usize, orig));
            }
        }
    }
}

struct ThemeSession {
    theme: HTHEME,
    class_name: String,
}

impl ThemeSession {
    fn new(class_name: &str) -> Option<Self> {
        let wide = encode_wide(class_name);
        let theme = unsafe { OpenThemeData(std::ptr::null_mut(), wide.as_ptr()) };
        if theme == 0 {
            None
        } else {
            Some(Self {
                theme,
                class_name: class_name.to_string(),
            })
        }
    }

    fn modify_style(&self, part_id: i32, state_id: i32, prop_id: i32, accent_h: f64) -> bool {
        self.modify_style_ext(part_id, state_id, prop_id, accent_h, false, 0.0)
    }

    fn modify_style_rounded(
        &self,
        part_id: i32,
        state_id: i32,
        prop_id: i32,
        accent_h: f64,
        radius: f32,
    ) -> bool {
        self.modify_style_ext(part_id, state_id, prop_id, accent_h, false, radius)
    }

    fn modify_style_ext(
        &self,
        part_id: i32,
        state_id: i32,
        prop_id: i32,
        accent_h: f64,
        tint_gray_fill: bool,
        radius: f32,
    ) -> bool {
        let mut hbm: HBITMAP = std::ptr::null_mut();
        let hr =
            unsafe { GetThemeBitmap(self.theme, part_id, state_id, prop_id, GBF_DIRECT, &mut hbm) };
        if hr != 0 || hbm.is_null() {
            return false;
        }
        capture_and_save_pristine(&self.class_name, part_id, state_id, prop_id, hbm);
        iterate_bitmap(hbm, accent_h, tint_gray_fill, radius)
    }

    fn modify_style_light_pargb(
        &self,
        part_id: i32,
        state_id: i32,
        prop_id: i32,
        base_accent: Rgb,
        radius: f32,
    ) -> bool {
        let mut hbm: HBITMAP = std::ptr::null_mut();
        let hr =
            unsafe { GetThemeBitmap(self.theme, part_id, state_id, prop_id, GBF_DIRECT, &mut hbm) };
        if hr != 0 || hbm.is_null() {
            return false;
        }
        capture_and_save_pristine(&self.class_name, part_id, state_id, prop_id, hbm);
        iterate_light_pargb_bitmap(hbm, base_accent, radius)
    }
}

impl Drop for ThemeSession {
    fn drop(&mut self) {
        if self.theme != 0 {
            unsafe {
                CloseThemeData(self.theme);
            }
            self.theme = 0;
        }
    }
}

pub fn modify_styles(
    accent_h: f64,
    win_ver: WindowsVersion,
    colorize_menus: bool,
    colorize_progress_bar: bool,
    colorize_explorer_selection: bool,
    colorize_desktop_selection: bool,
    apps_dark: bool,
) {
    init_dark_mode();
    if colorize_menus {
        modify_controls(accent_h, win_ver);
    }
    if colorize_desktop_selection {
        recolor_desktop_listview(accent_h);
    }
    if colorize_progress_bar {
        modify_progress(accent_h);
    }
    if colorize_explorer_selection {
        modify_explorer(accent_h, apps_dark);
        restore_header_dividers(apps_dark);
    }
}

fn restore_cached_bitmaps() {
    let Some(cache) = PRISTINE_THEME_BITMAPS.lock().unwrap().take() else {
        return;
    };
    for ((class, part, state, prop), (handle, bits)) in cache {
        let Some(session) = ThemeSession::new(&class) else {
            continue;
        };
        let mut bitmap = std::ptr::null_mut();
        unsafe {
            if GetThemeBitmap(session.theme, part, state, prop, GBF_DIRECT, &mut bitmap) == 0
                && bitmap as usize == handle
            {
                SetBitmapBits(bitmap, bits.len() as u32, bits.as_ptr().cast());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserve_windows_palette_changes_on_exit() {
        let saved = Some(([1; 5], [2; 5]));
        assert_eq!(original_colors(saved, [2, 3, 2, 4, 2]), [1, 3, 1, 4, 1]);
    }

    #[test]
    #[ignore = "modifies live desktop theme bitmaps"]
    fn test_inspect_desktop_theme_bitmaps() {
        recolor_desktop_listview(22.0);

        if let Some(t) = ThemeSession::new("Desktop::ListView") {
            for j in [2, 3, 5, 6] {
                let mut hbm: HBITMAP = std::ptr::null_mut();
                let hr =
                    unsafe { GetThemeBitmap(t.theme, 1, j, TMT_DIBDATA, GBF_DIRECT, &mut hbm) };
                if hr == 0 && !hbm.is_null() {
                    unsafe {
                        let mut bm: BITMAP = std::mem::zeroed();
                        GetObjectW(
                            hbm as *mut _,
                            std::mem::size_of::<BITMAP>() as i32,
                            &mut bm as *mut _ as *mut _,
                        );
                        let w = bm.bmWidth as usize;
                        let h = bm.bmHeight as usize;
                        let mut bits = vec![0u8; w * h * 4];
                        GetBitmapBits(hbm, bits.len() as i32, bits.as_mut_ptr() as *mut _);

                        let border_idx = 3 * 4;
                        let fill_idx = ((3 * w + 3) * 4) as usize;
                        println!(
                            "Desktop::ListView state {}: border alpha={}, fill alpha={}",
                            j,
                            bits[border_idx + 3],
                            bits[fill_idx + 3]
                        );
                        match j {
                            2 => {
                                assert_eq!(bits[border_idx + 3], 255);
                                assert_eq!(bits[fill_idx + 3], 76);
                            }
                            3 => {
                                assert_eq!(bits[border_idx + 3], 115);
                                assert_eq!(bits[fill_idx + 3], 115);
                            }
                            6 => {
                                assert_eq!(bits[border_idx + 3], 178);
                                assert_eq!(bits[fill_idx + 3], 178);
                            }
                            5 => {
                                assert_eq!(bits[border_idx + 3], 51);
                                assert_eq!(bits[fill_idx + 3], 51);
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }
}
mod controls;
use controls::{modify_controls, modify_progress};
mod explorer;
use explorer::{modify_explorer, recolor_desktop_listview, restore_header_dividers};
mod bitmap;
use bitmap::{iterate_bitmap, iterate_light_pargb_bitmap};
