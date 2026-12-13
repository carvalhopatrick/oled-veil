use std::ffi::c_void;
use std::mem::size_of;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};

#[derive(Debug, Clone, PartialEq)]
pub enum CutoutShape {
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    },
    Circle {
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeatherEdge {
    Bottom,
    Right,
    Left,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DibShape {
    FeatheredStrip {
        width: i32,
        height: i32,
        feather_px: i32,
        edge: FeatherEdge,
        exclude_left_px: i32,
        exclude_right_px: i32,
    },
    Ellipse {
        width: i32,
        height: i32,
    },
    InvertedCutouts {
        width: i32,
        height: i32,
        cutouts: Vec<CutoutShape>,
    },
}

impl DibShape {
    pub fn dimensions(&self) -> (i32, i32) {
        match self {
            DibShape::FeatheredStrip { width, height, .. } => (*width, *height),
            DibShape::Ellipse { width, height } => (*width, *height),
            DibShape::InvertedCutouts { width, height, .. } => (*width, *height),
        }
    }
}

/// Premultiplied top-down 32-bit BGRA DIB cached in a memory DC.
/// Re-rasterized only when geometry changes; fades only update SourceConstantAlpha.
pub struct CachedDib {
    pub hdc: HDC,
    hbitmap: HBITMAP,
    old_obj: HGDIOBJ,
    pub width: i32,
    pub height: i32,
    pub shape: DibShape,
}

impl CachedDib {
    pub fn new(shape: DibShape) -> Option<Self> {
        let (w, h) = shape.dimensions();
        if w <= 0 || h <= 0 {
            return None;
        }
        unsafe {
            let hdc = CreateCompatibleDC(HDC::default());
            if hdc.is_invalid() {
                return None;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let hbitmap = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            if bits.is_null() {
                let _ = DeleteObject(hbitmap);
                let _ = DeleteDC(hdc);
                return None;
            }
            let old_obj = SelectObject(hdc, hbitmap);
            let pixel_slice = std::slice::from_raw_parts_mut(bits as *mut u32, (w * h) as usize);
            rasterize_into(&shape, pixel_slice);

            Some(Self {
                hdc,
                hbitmap,
                old_obj,
                width: w,
                height: h,
                shape,
            })
        }
    }
}

impl Drop for CachedDib {
    fn drop(&mut self) {
        unsafe {
            if !self.hdc.is_invalid() {
                SelectObject(self.hdc, self.old_obj);
                let _ = DeleteObject(self.hbitmap);
                let _ = DeleteDC(self.hdc);
            }
        }
    }
}

/// Converts a 0..=255 alpha value into a premultiplied black BGRA pixel (`0xAA_00_00_00`).
#[inline]
pub fn black_premul_pixel(alpha: u8) -> u32 {
    (alpha as u32) << 24
}

pub fn rasterize_into(shape: &DibShape, pixels: &mut [u32]) {
    match shape {
        DibShape::FeatheredStrip {
            width,
            height,
            feather_px,
            edge,
            exclude_left_px,
            exclude_right_px,
        } => rasterize_feathered_strip(
            *width,
            *height,
            *feather_px,
            *edge,
            *exclude_left_px,
            *exclude_right_px,
            pixels,
        ),
        DibShape::Ellipse { width, height } => rasterize_ellipse(*width, *height, pixels),
        DibShape::InvertedCutouts {
            width,
            height,
            cutouts,
        } => rasterize_inverted_cutouts(*width, *height, cutouts, pixels),
    }
}

#[inline]
fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn rasterize_feathered_strip(
    width: i32,
    height: i32,
    feather_px: i32,
    edge: FeatherEdge,
    exclude_left_px: i32,
    exclude_right_px: i32,
    pixels: &mut [u32],
) {
    let w = width.max(0) as usize;
    let h = height.max(0) as usize;
    if w == 0 || h == 0 || pixels.len() < w * h {
        return;
    }

    match edge {
        FeatherEdge::Bottom => {
            let feather = feather_px.clamp(0, height);
            let solid_rows = (height - feather).max(0);
            let ex_l = exclude_left_px.max(0);
            let ex_r = exclude_right_px.max(0);

            for y in 0..h {
                let yi = y as i32;
                let row_start = y * w;
                if yi < solid_rows || feather <= 0 {
                    pixels[row_start..row_start + w].fill(black_premul_pixel(255));
                } else {
                    let t_y = ((yi - solid_rows) as f32 + 0.5) / (feather as f32);
                    let s_y = 1.0 - smoothstep(t_y);
                    if ex_l == 0 && ex_r == 0 {
                        let alpha = (s_y * 255.0).round().clamp(0.0, 255.0) as u8;
                        pixels[row_start..row_start + w].fill(black_premul_pixel(alpha));
                    } else {
                        for x in 0..w {
                            let xi = x as i32;
                            let mut mask = 1.0f32;
                            if ex_l > 0 {
                                if xi < ex_l {
                                    mask = 0.0;
                                } else if xi < ex_l + feather {
                                    let tx = ((xi - ex_l) as f32 + 0.5) / (feather as f32);
                                    mask = mask.min(smoothstep(tx));
                                }
                            }
                            if ex_r > 0 {
                                let right_start = width - ex_r;
                                if xi >= right_start {
                                    mask = 0.0;
                                } else if xi >= right_start - feather {
                                    let tx = ((right_start - xi) as f32 - 0.5) / (feather as f32);
                                    mask = mask.min(smoothstep(tx));
                                }
                            }
                            let alpha = (s_y * mask * 255.0).round().clamp(0.0, 255.0) as u8;
                            pixels[row_start + x] = black_premul_pixel(alpha);
                        }
                    }
                }
            }
        }
        FeatherEdge::Right => {
            let feather = feather_px.clamp(0, width);
            let solid_cols = (width - feather).max(0);
            let mut row = vec![0u32; w];
            for (x, slot) in row.iter_mut().enumerate() {
                let xi = x as i32;
                let alpha = if xi < solid_cols || feather <= 0 {
                    255u8
                } else {
                    let t = ((xi - solid_cols) as f32 + 0.5) / (feather as f32);
                    let s = 1.0 - smoothstep(t);
                    (s * 255.0).round().clamp(0.0, 255.0) as u8
                };
                *slot = black_premul_pixel(alpha);
            }
            for y in 0..h {
                let row_start = y * w;
                pixels[row_start..row_start + w].copy_from_slice(&row);
            }
        }
        FeatherEdge::Left => {
            let feather = feather_px.clamp(0, width);
            let solid_start = feather;
            let mut row = vec![0u32; w];
            for (x, slot) in row.iter_mut().enumerate() {
                let xi = x as i32;
                let alpha = if xi >= solid_start || feather <= 0 {
                    255u8
                } else {
                    let t = (xi as f32 + 0.5) / (feather as f32);
                    let s = smoothstep(t);
                    (s * 255.0).round().clamp(0.0, 255.0) as u8
                };
                *slot = black_premul_pixel(alpha);
            }
            for y in 0..h {
                let row_start = y * w;
                pixels[row_start..row_start + w].copy_from_slice(&row);
            }
        }
    }
}

pub fn rasterize_ellipse(width: i32, height: i32, pixels: &mut [u32]) {
    let w = width.max(0) as usize;
    let h = height.max(0) as usize;
    if w == 0 || h == 0 || pixels.len() < w * h {
        return;
    }
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    let rx = (w as f32 * 0.5 - 0.5).max(0.5);
    let ry = (h as f32 * 0.5 - 0.5).max(0.5);
    let min_r = rx.min(ry);

    for y in 0..h {
        let dy = (y as f32 + 0.5 - cy) / ry;
        let row_start = y * w;
        for x in 0..w {
            let dx = (x as f32 + 0.5 - cx) / rx;
            let dist = (dx * dx + dy * dy).sqrt();
            // Approximate pixel-space signed distance
            let px_dist = (dist - 1.0) * min_r;
            let coverage = (0.5 - px_dist).clamp(0.0, 1.0);
            let alpha = (coverage * 255.0).round() as u8;
            pixels[row_start + x] = black_premul_pixel(alpha);
        }
    }
}

pub fn rasterize_inverted_cutouts(
    width: i32,
    height: i32,
    cutouts: &[CutoutShape],
    pixels: &mut [u32],
) {
    let w = width.max(0) as usize;
    let h = height.max(0) as usize;
    if w == 0 || h == 0 || pixels.len() < w * h {
        return;
    }

    for y in 0..h {
        let py = y as f32 + 0.5;
        let row_start = y * w;
        for x in 0..w {
            let px = x as f32 + 0.5;
            let mut max_cut_cov = 0.0f32;
            for c in cutouts {
                let cov = match c {
                    CutoutShape::Rect { x, y, w, h } => {
                        if px >= *x && px <= *x + *w && py >= *y && py <= *y + *h {
                            1.0
                        } else {
                            0.0
                        }
                    }
                    CutoutShape::Circle { cx, cy, rx, ry } => {
                        let rx = rx.max(0.5);
                        let ry = ry.max(0.5);
                        let dx = (px - *cx) / rx;
                        let dy = (py - *cy) / ry;
                        let dist = (dx * dx + dy * dy).sqrt();
                        let px_dist = (dist - 1.0) * rx.min(ry);
                        (0.5 - px_dist).clamp(0.0, 1.0)
                    }
                };
                if cov > max_cut_cov {
                    max_cut_cov = cov;
                }
                if max_cut_cov >= 1.0 {
                    break;
                }
            }
            let alpha = ((1.0 - max_cut_cov) * 255.0).round().clamp(0.0, 255.0) as u8;
            pixels[row_start + x] = black_premul_pixel(alpha);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feathered_strip_is_premultiplied_black_and_monotonic() {
        let mut buf = vec![0u32; 4 * 20];
        rasterize_feathered_strip(4, 20, 10, FeatherEdge::Bottom, 0, 0, &mut buf);
        // Top rows solid 255
        assert_eq!(buf[0] >> 24, 255);
        assert_eq!(buf[0] & 0x00FF_FFFF, 0);
        // Feather rows monotonically decrease
        let mut prev_a = 255u32;
        for y in 10..20 {
            let a = buf[y * 4] >> 24;
            assert!(a <= prev_a);
            assert_eq!(buf[y * 4] & 0x00FF_FFFF, 0);
            prev_a = a;
        }
        assert!(prev_a < 30);

        // Right-edge feather for left sidebar: solid left, monotonically decreasing right
        let mut rbuf = vec![0u32; 20 * 4];
        rasterize_feathered_strip(20, 4, 10, FeatherEdge::Right, 0, 0, &mut rbuf);
        assert_eq!(rbuf[0] >> 24, 255);
        assert_eq!(rbuf[9] >> 24, 255);
        let mut prev_r = 255u32;
        for x in 10..20 {
            let a = rbuf[x] >> 24;
            assert!(a <= prev_r);
            prev_r = a;
        }
        assert!(prev_r < 30);

        // Left-edge feather for right sidebar: monotonically increasing left, solid right
        let mut lbuf = vec![0u32; 20 * 4];
        rasterize_feathered_strip(20, 4, 10, FeatherEdge::Left, 0, 0, &mut lbuf);
        assert!((lbuf[0] >> 24) < 30);
        let mut prev_l = 0u32;
        for x in 0..10 {
            let a = lbuf[x] >> 24;
            assert!(a >= prev_l);
            prev_l = a;
        }
        assert_eq!(lbuf[10] >> 24, 255);
        assert_eq!(lbuf[19] >> 24, 255);
    }

    #[test]
    fn ellipse_center_opaque_and_corners_transparent() {
        let mut buf = vec![0u32; 20 * 20];
        rasterize_ellipse(20, 20, &mut buf);
        assert_eq!(buf[0] >> 24, 0);
        assert_eq!(buf[10 * 20 + 10] >> 24, 255);
    }

    #[test]
    fn inverted_cutouts_punch_union_holes() {
        let cutouts = vec![
            CutoutShape::Rect {
                x: 2.0,
                y: 2.0,
                w: 4.0,
                h: 4.0,
            },
            CutoutShape::Circle {
                cx: 15.0,
                cy: 15.0,
                rx: 3.0,
                ry: 3.0,
            },
        ];
        let mut buf = vec![0u32; 20 * 20];
        rasterize_inverted_cutouts(20, 20, &cutouts, &mut buf);
        // Outside cutouts -> opaque black
        assert_eq!(buf[0] >> 24, 255);
        // Inside rect cutout -> transparent
        assert_eq!(buf[4 * 20 + 4] >> 24, 0);
        // Inside circle cutout -> transparent
        assert_eq!(buf[15 * 20 + 15] >> 24, 0);
    }
}
