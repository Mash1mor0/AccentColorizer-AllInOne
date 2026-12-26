use super::*;

pub(super) fn round_corners(bits: &mut [u8], w: usize, h: usize, radius: f32) {
    if radius <= 0.5 || w < 2 || h < 2 {
        return;
    }

    // Special case for 9-slice ListView/TreeView/Desktop selection assets (margins 3, 3, 3, 3)
    if w == 7 && h >= 7 {
        let b_idx = 3 * 4;
        let border_pixel = [
            bits[b_idx],
            bits[b_idx + 1],
            bits[b_idx + 2],
            bits[b_idx + 3],
        ];

        let f_y = (h / 2).min(3);
        let f_idx = (f_y * w + 3) * 4;
        let fill_pixel = [
            bits[f_idx],
            bits[f_idx + 1],
            bits[f_idx + 2],
            bits[f_idx + 3],
        ];

        let border = if border_pixel[3] > 0 {
            border_pixel
        } else {
            fill_pixel
        };

        for is_top in [true, false] {
            for is_left in [true, false] {
                for cy in 0..3 {
                    let y = if is_top { cy } else { h - 1 - cy };
                    for cx in 0..3 {
                        let x = if is_left { cx } else { w - 1 - cx };
                        let idx = (y * w + x) * 4;
                        if cx + cy < 2 {
                            bits[idx] = 0;
                            bits[idx + 1] = 0;
                            bits[idx + 2] = 0;
                            bits[idx + 3] = 0;
                        } else if cx + cy == 2 {
                            bits[idx] = border[0];
                            bits[idx + 1] = border[1];
                            bits[idx + 2] = border[2];
                            bits[idx + 3] = border[3];
                        } else {
                            bits[idx] = fill_pixel[0];
                            bits[idx + 1] = fill_pixel[1];
                            bits[idx + 2] = fill_pixel[2];
                            bits[idx + 3] = fill_pixel[3];
                        }
                    }
                }
            }
        }
        return;
    }

    let max_r = ((w as f32 / 2.0) - 0.5).min((h as f32 / 2.0) - 0.5);
    let radius = radius.min(max_r);
    if radius <= 0.5 {
        return;
    }

    let r_sq = radius * radius;
    let r_inner = (radius - 1.0).max(0.0);
    let r_inner_sq = r_inner * r_inner;

    for y in 0..h {
        let is_top = (y as f32) < radius;
        let is_bottom = (y as f32) >= (h as f32 - radius);
        if !is_top && !is_bottom {
            continue;
        }

        let cy = if is_top { radius } else { h as f32 - radius };
        let dy = (y as f32 + 0.5) - cy;
        let dy_sq = dy * dy;

        for x in 0..w {
            let is_left = (x as f32) < radius;
            let is_right = (x as f32) >= (w as f32 - radius);
            if !is_left && !is_right {
                continue;
            }

            let cx = if is_left { radius } else { w as f32 - radius };
            let dx = (x as f32 + 0.5) - cx;
            let d_sq = dx * dx + dy_sq;

            let idx = (y * w + x) * 4;

            if d_sq > r_sq {
                // Outside corner: fully transparent
                bits[idx] = 0;
                bits[idx + 1] = 0;
                bits[idx + 2] = 0;
                bits[idx + 3] = 0;
            } else if d_sq > r_inner_sq {
                // Anti-aliased transition edge
                let d = d_sq.sqrt();
                let factor = (radius - d).clamp(0.0, 1.0);
                let old_a = bits[idx + 3] as f32;
                let new_a = (old_a * factor).round() as u8;
                bits[idx + 3] = new_a;
                bits[idx] = ((bits[idx] as f32) * factor).round() as u8;
                bits[idx + 1] = ((bits[idx + 1] as f32) * factor).round() as u8;
                bits[idx + 2] = ((bits[idx + 2] as f32) * factor).round() as u8;
            }
        }
    }
}

pub(super) fn iterate_bitmap(
    hbm: HBITMAP,
    accent_h: f64,
    tint_gray_fill: bool,
    radius: f32,
) -> bool {
    if hbm.is_null() {
        return false;
    }

    unsafe {
        let mut bm: BITMAP = std::mem::zeroed();
        let ret = GetObjectW(
            hbm as *mut _,
            std::mem::size_of::<BITMAP>() as i32,
            &mut bm as *mut _ as *mut _,
        );
        if ret == 0 || bm.bmBitsPixel != 32 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
            return false;
        }

        let size = (bm.bmWidth as usize) * (bm.bmHeight as usize) * 4;
        let mut bits = vec![0u8; size];
        if GetBitmapBits(hbm, size as i32, bits.as_mut_ptr() as *mut _) == 0 {
            return false;
        }

        let base_accent_rgb = crate::color::Hsv {
            h: accent_h,
            s: 1.0,
            v: 0.85,
        }
        .to_rgb();

        for chunk in bits.as_chunks_mut::<4>().0 {
            let b = chunk[0];
            let g = chunk[1];
            let r = chunk[2];
            let a = chunk[3];

            if a == 0 {
                continue;
            }

            let rgb = Rgb::new(r, g, b);
            let mut hsv = rgb.to_hsv();

            if hsv.s > 0.05 {
                // Colored pixel (e.g. blue borders, colored checkmarks/arrows) -> shift hue to accent
                hsv.h = accent_h;
                let new_rgb = hsv.to_rgb();
                // Ensure premultiplied alpha: RGB cannot exceed Alpha in 32-bit PARGB bitmaps
                chunk[0] = new_rgb.b.min(a);
                chunk[1] = new_rgb.g.min(a);
                chunk[2] = new_rgb.r.min(a);
            } else if tint_gray_fill {
                if hsv.v > 0.15 {
                    // Dark Mode neutral gray / white in selection or focus outline -> apply accent!
                    hsv.h = accent_h;
                    if hsv.v >= 0.40 {
                        // Border / focus rectangle outline: vibrant accent!
                        hsv.s = 0.75;
                    } else {
                        // Interior fill: subtle tint
                        hsv.s = 0.35;
                    }
                    let new_rgb = hsv.to_rgb();
                    chunk[0] = new_rgb.b.min(a);
                    chunk[1] = new_rgb.g.min(a);
                    chunk[2] = new_rgb.r.min(a);
                } else {
                    // Light Mode translucent black/dark pixels (unfocused selection, focus rectangle):
                    // Premultiply base accent RGB by pixel alpha!
                    chunk[0] = ((base_accent_rgb.b as u32 * a as u32) / 255) as u8;
                    chunk[1] = ((base_accent_rgb.g as u32 * a as u32) / 255) as u8;
                    chunk[2] = ((base_accent_rgb.r as u32 * a as u32) / 255) as u8;
                }
            }
        }

        if radius > 0.5 {
            round_corners(&mut bits, bm.bmWidth as usize, bm.bmHeight as usize, radius);
        }

        SetBitmapBits(hbm, size as u32, bits.as_ptr() as *const _);
        true
    }
}

pub(super) fn iterate_light_pargb_bitmap(hbm: HBITMAP, base_accent: Rgb, radius: f32) -> bool {
    if hbm.is_null() {
        return false;
    }

    unsafe {
        let mut bm: BITMAP = std::mem::zeroed();
        let ret = GetObjectW(
            hbm as *mut _,
            std::mem::size_of::<BITMAP>() as i32,
            &mut bm as *mut _ as *mut _,
        );
        if ret == 0 || bm.bmBitsPixel != 32 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
            return false;
        }

        let size = (bm.bmWidth as usize) * (bm.bmHeight as usize) * 4;
        let mut bits = vec![0u8; size];
        if GetBitmapBits(hbm, size as i32, bits.as_mut_ptr() as *mut _) == 0 {
            return false;
        }

        for chunk in bits.as_chunks_mut::<4>().0 {
            let a = chunk[3];
            if a > 0 {
                chunk[0] = ((base_accent.b as u32 * a as u32) / 255) as u8;
                chunk[1] = ((base_accent.g as u32 * a as u32) / 255) as u8;
                chunk[2] = ((base_accent.r as u32 * a as u32) / 255) as u8;
            }
        }

        if radius > 0.5 {
            round_corners(&mut bits, bm.bmWidth as usize, bm.bmHeight as usize, radius);
        }

        SetBitmapBits(hbm, size as u32, bits.as_ptr() as *const _);
        true
    }
}
