use std::collections::HashMap;
use std::io;
mod recovery;
use recovery::Batch;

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
fn recolored(current_colors: Colors, accent_h: f64) -> Colors {
    let mut new_colors = [0; SYS_ELEMENTS.len()];
    for (i, current) in current_colors.into_iter().enumerate() {
        let rgb = Rgb::from_colorref(current);
        let mut hsv = rgb.to_hsv();
        hsv.h = accent_h;
        let recolored = hsv.to_rgb();
        new_colors[i] = recolored.to_colorref();
    }

    new_colors
}

// Fallback for legacy installations without a Win32 snapshot.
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

struct ThemeSession<'a> {
    theme: HTHEME,
    class_name: String,
    batch: &'a mut Batch,
}

impl Batch {
    fn open(&mut self, class_name: &str) -> Option<ThemeSession<'_>> {
        let theme =
            unsafe { OpenThemeData(std::ptr::null_mut(), encode_wide(class_name).as_ptr()) };
        (theme != 0).then(|| ThemeSession {
            theme,
            class_name: class_name.to_owned(),
            batch: self,
        })
    }
}
impl ThemeSession<'_> {
    fn modify_style(&mut self, part_id: i32, state_id: i32, prop_id: i32, accent_h: f64) {
        self.modify_style_ext(part_id, state_id, prop_id, accent_h, false, 0.0)
    }

    fn modify_style_rounded(
        &mut self,
        part_id: i32,
        state_id: i32,
        prop_id: i32,
        accent_h: f64,
        radius: f32,
    ) {
        self.modify_style_ext(part_id, state_id, prop_id, accent_h, false, radius)
    }

    fn modify_style_ext(
        &mut self,
        part_id: i32,
        state_id: i32,
        prop_id: i32,
        accent_h: f64,
        tint_gray_fill: bool,
        radius: f32,
    ) {
        self.edit(part_id, state_id, prop_id, |bits, w, h| {
            iterate_bitmap(bits, w, h, accent_h, tint_gray_fill, radius)
        });
    }

    fn modify_style_light_pargb(
        &mut self,
        part_id: i32,
        state_id: i32,
        prop_id: i32,
        base_accent: Rgb,
        radius: f32,
    ) {
        self.edit(part_id, state_id, prop_id, |bits, w, h| {
            iterate_light_pargb_bitmap(bits, w, h, base_accent, radius)
        });
    }
}

impl Drop for ThemeSession<'_> {
    fn drop(&mut self) {
        if self.theme != 0 {
            unsafe {
                CloseThemeData(self.theme);
            }
            self.theme = 0;
        }
    }
}

fn visit_all_styles(batch: &mut Batch, hue: f64, win_ver: WindowsVersion) {
    modify_controls(batch, hue, win_ver);
    recolor_desktop_listview(batch, hue);
    modify_progress(batch, hue);
    for dark in [false, true] {
        modify_explorer(batch, hue, dark);
        restore_header_dividers(batch, dark);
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
) -> io::Result<()> {
    init_dark_mode();
    let mut batch = Batch::load()?;
    if batch.needs_capture() {
        // Capture every supported class/feature before the first write, even if a toggle is off.
        batch.capture_only(true);
        visit_all_styles(&mut batch, accent_h, win_ver);
        batch.capture_only(false);
    }
    if colorize_menus {
        batch.colors(accent_h);
        modify_controls(&mut batch, accent_h, win_ver);
    }
    if colorize_desktop_selection {
        recolor_desktop_listview(&mut batch, accent_h);
    }
    if colorize_progress_bar {
        modify_progress(&mut batch, accent_h);
    }
    if colorize_explorer_selection {
        modify_explorer(&mut batch, accent_h, apps_dark);
        restore_header_dividers(&mut batch, apps_dark);
    }
    batch.commit()
}
pub use recovery::{restore, restore_defaults};
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "modifies live desktop theme bitmaps"]
    fn test_inspect_desktop_theme_bitmaps() {
        let mut batch = Batch::load().unwrap();
        recolor_desktop_listview(&mut batch, 22.0);
        batch.commit().unwrap();

        if let Some(t) = batch.open("Desktop::ListView") {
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
