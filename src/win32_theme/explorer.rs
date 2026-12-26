use super::bitmap::round_corners;
use super::*;

fn set_class_dividers(batch: &mut Batch, cls: &str, divider_val: u8) {
    if let Some(mut t) = batch.open(cls) {
        for s in 0..=16 {
            t.edit(1, s, TMT_DIBDATA, |bits, w, _| {
                for row in bits.chunks_exact_mut(w * 4) {
                    row[w * 4 - 4..].copy_from_slice(&[divider_val, divider_val, divider_val, 255]);
                }
            });
        }
    }
}

pub(super) fn restore_header_dividers(batch: &mut Batch, apps_dark: bool) {
    if apps_dark {
        set_class_dividers(batch, "DarkMode_ItemsView::Header", 0x63);
        set_class_dividers(batch, "DarkMode_Header", 0x63);
    }
    let divider = if apps_dark { 0x63 } else { 0xE5 };
    set_class_dividers(batch, "ItemsView::Header", divider);
    set_class_dividers(batch, "Header", divider);
}

fn recolor_light_explorer_classes(batch: &mut Batch, base_accent: Rgb) {
    if let Some(mut t) = batch.open("Explorer::TreeView") {
        for i in 1..=6 {
            for j in 1..=16 {
                let radius = if i == 1 || i == 6 { 8.0 } else { 0.0 };
                t.modify_style_light_pargb(i, j, TMT_DIBDATA, base_accent, radius);
            }
        }
    }

    if let Some(mut t) = batch.open("Explorer::ListView") {
        for i in [1, 6] {
            for j in 1..=16 {
                t.modify_style_light_pargb(i, j, TMT_DIBDATA, base_accent, 8.0);
            }
        }
    }

    if let Some(mut t) = batch.open("ItemsView") {
        for i in [1, 3, 6] {
            for j in 0..=16 {
                let radius = if i == 1 || i == 6 { 8.0 } else { 0.0 };
                t.modify_style_light_pargb(i, j, TMT_DIBDATA, base_accent, radius);
            }
        }
    }

    if let Some(mut t) = batch.open("ItemsView::ListView") {
        for i in [1, 6] {
            for j in 1..=16 {
                t.modify_style_light_pargb(i, j, TMT_DIBDATA, base_accent, 8.0);
            }
        }
    }
}

fn recolor_explorer_classes(batch: &mut Batch, accent_h: f64) {
    if let Some(mut t) = batch.open("Explorer::TreeView") {
        for i in 1..=6 {
            for j in 1..=16 {
                let tint_fill = i == 1 || i == 6;
                let radius = if tint_fill { 8.0 } else { 0.0 };
                t.modify_style_ext(i, j, TMT_DIBDATA, accent_h, tint_fill, radius);
            }
        }
        for j in 1..=7 {
            for k in 1..=7 {
                t.modify_style(4, j, k, accent_h);
            }
        }
    }

    if let Some(mut t) = batch.open("Explorer::ListView") {
        for i in 1..=10 {
            for j in 1..=16 {
                let tint_fill = i == 1 || i == 6;
                let radius = if tint_fill { 8.0 } else { 0.0 };
                t.modify_style_ext(i, j, TMT_DIBDATA, accent_h, tint_fill, radius);
            }
        }
        for i in 8..=9 {
            for j in 1..=7 {
                for k in 1..=7 {
                    t.modify_style(i, j, k, accent_h);
                }
            }
        }
    }

    if let Some(mut t) = batch.open("ItemsView") {
        for i in 1..=10 {
            for j in 0..=16 {
                let radius = if i == 1 || i == 6 { 8.0 } else { 0.0 };
                t.modify_style_ext(i, j, TMT_DIBDATA, accent_h, true, radius);
            }
        }
    }

    if let Some(mut t) = batch.open("ItemsView::ListView") {
        for i in 1..=16 {
            for j in 1..=16 {
                let tint_fill = i == 1 || i == 6;
                let radius = if tint_fill { 8.0 } else { 0.0 };
                t.modify_style_ext(i, j, TMT_DIBDATA, accent_h, tint_fill, radius);
            }
        }
        for i in 8..=9 {
            for j in 1..=7 {
                for k in 1..=7 {
                    t.modify_style(i, j, k, accent_h);
                }
            }
        }
    }

    if let Some(mut t) = batch.open("ListView") {
        for i in 8..=9 {
            for j in 1..=7 {
                for k in 1..=7 {
                    t.modify_style(i, j, k, accent_h);
                }
            }
        }
    }
}

pub(super) fn modify_explorer(batch: &mut Batch, accent_h: f64, apps_dark: bool) {
    if !apps_dark {
        let base_accent = crate::color::Hsv {
            h: accent_h,
            s: 1.0,
            v: 0.83,
        }
        .to_rgb();
        recolor_light_explorer_classes(batch, base_accent);
        return;
    }
    recolor_explorer_classes(batch, accent_h);

    let dark_classes = [
        "DarkMode_Explorer::ListView",
        "DarkMode_ItemsView::ListView",
        "DarkMode::ListView",
        "DarkMode_Explorer::TreeView",
        "DarkMode::TreeView",
    ];

    for cls in dark_classes {
        if let Some(mut t) = batch.open(cls) {
            for i in 1..=16 {
                for j in 1..=16 {
                    let tint_fill = i == 1 || i == 6;
                    let radius = if tint_fill { 8.0 } else { 0.0 };
                    t.modify_style_ext(i, j, TMT_DIBDATA, accent_h, tint_fill, radius);
                }
            }
            for i in 8..=9 {
                for j in 1..=7 {
                    for k in 1..=7 {
                        t.modify_style(i, j, k, accent_h);
                    }
                }
            }
        }
    }
}

pub(super) fn recolor_desktop_listview(batch: &mut Batch, accent_h: f64) {
    if let Some(mut t) = batch.open("Desktop::ListView") {
        let base_accent = crate::color::Hsv {
            h: accent_h,
            s: 1.0,
            v: 0.85,
        }
        .to_rgb();

        for j in 0..=9 {
            t.edit(1, j, TMT_DIBDATA, |bits, w, h| {
                // User specification:
                // State 2 (hot): 30% opacity (76), with border
                // State 3 (selected): 45% opacity (115), NO border
                // State 6 (hot selected): 70% opacity (178), NO border
                // State 5 (unfocused): 20% opacity (51), NO border
                let (fill_a, has_border) = match j {
                    2 => (76u8, true),   // 30%
                    3 => (115u8, false), // 45%
                    6 => (178u8, false), // 70%
                    5 => (51u8, false),  // 20%
                    _ => (115u8, false),
                };

                for y in 0..h {
                    for x in 0..w {
                        let is_border = y == 0 || y == h - 1 || x == 0 || x == w - 1;
                        let idx = (y * w + x) * 4;
                        let a = if is_border && has_border {
                            255u8
                        } else {
                            fill_a
                        };
                        bits[idx] = ((base_accent.b as u32 * a as u32) / 255) as u8;
                        bits[idx + 1] = ((base_accent.g as u32 * a as u32) / 255) as u8;
                        bits[idx + 2] = ((base_accent.r as u32 * a as u32) / 255) as u8;
                        bits[idx + 3] = a;
                    }
                }

                round_corners(bits, w, h, 8.0);
            });
        }
    }
}
