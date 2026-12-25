//! Places a source picture on a display-sized canvas.

use image::imageops::{self, FilterType};
use image::{Rgb, RgbImage, RgbaImage};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scaling {
    /// Whole picture visible, bars where the aspect ratio differs.
    #[default]
    Fit,
    /// Covers the display and crops the overflow evenly.
    Fill,
    /// Covers the display, ignoring the aspect ratio.
    Stretch,
    /// Original pixels, centred, cropped if larger than the display.
    CenterCrop,
    /// `scale` 1.0 just covers the display, like `Fill`; `x`/`y` move the
    /// picture's centre away from the display's centre, in display pixels.
    Manual { scale: f64, x: f64, y: f64 },
}

/// Clockwise rotation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Rotation {
    #[default]
    R0,
    R90,
    R180,
    R270,
}

/// Rotation is applied first, then the flips, then scaling.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Transform {
    pub scaling: Scaling,
    /// Which part stays visible, or where the picture sits between bars:
    /// -1 is left or top, 0 the middle, 1 right or bottom.
    pub align_x: f64,
    pub align_y: f64,
    pub rotation: Rotation,
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
    pub background: [u8; 3],
}

impl Rotation {
    /// Whether width and height trade places.
    pub fn swaps_axes(self) -> bool {
        matches!(self, Self::R90 | Self::R270)
    }

    pub fn inverse(self) -> Self {
        match self {
            Self::R90 => Self::R270,
            Self::R270 => Self::R90,
            other => other,
        }
    }

    pub fn apply(self, mut picture: RgbImage) -> RgbImage {
        match self {
            Self::R0 => picture,
            Self::R90 => imageops::rotate90(&picture),
            Self::R180 => {
                imageops::rotate180_in_place(&mut picture);
                picture
            }
            Self::R270 => imageops::rotate270(&picture),
        }
    }
}

impl Transform {
    pub fn apply(&self, source: &RgbaImage, width: u32, height: u32) -> RgbImage {
        // Flattening before scaling keeps hidden colours of transparent pixels
        // from bleeding into the edges.
        let mut picture = self.rotation.apply(flatten(source, self.background));
        if self.flip_horizontal {
            imageops::flip_horizontal_in_place(&mut picture);
        }
        if self.flip_vertical {
            imageops::flip_vertical_in_place(&mut picture);
        }

        let (sw, sh) = (f64::from(picture.width()), f64::from(picture.height()));
        let (w, h) = (f64::from(width), f64::from(height));
        let (ratio_x, ratio_y) = (w / sw, h / sh);
        let (scale_x, scale_y, dx, dy) = match self.scaling {
            Scaling::Fit => (ratio_x.min(ratio_y), ratio_x.min(ratio_y), 0.0, 0.0),
            Scaling::Fill => (ratio_x.max(ratio_y), ratio_x.max(ratio_y), 0.0, 0.0),
            Scaling::Stretch => (ratio_x, ratio_y, 0.0, 0.0),
            Scaling::CenterCrop => (1.0, 1.0, 0.0, 0.0),
            Scaling::Manual { scale, x, y } => {
                let scale = if scale.is_finite() { scale } else { 1.0 };
                let scale = scale.clamp(0.01, 100.0);
                let scale = scale * ratio_x.max(ratio_y);
                (scale, scale, x, y)
            }
        };
        let aligned = |align: f64, free: f64| align.clamp(-1.0, 1.0) * free / 2.0;
        let dx = dx + aligned(self.align_x, w - sw * scale_x);
        let dy = dy + aligned(self.align_y, h - sh * scale_y);
        let horizontal = visible(picture.width(), width, scale_x, dx);
        let vertical = visible(picture.height(), height, scale_y, dy);

        let mut canvas = RgbImage::from_pixel(width, height, Rgb(self.background));
        let (Some(x), Some(y)) = (horizontal, vertical) else {
            return canvas;
        };
        let crop = imageops::crop_imm(&picture, x.source, y.source, x.source_len, y.source_len);
        if (x.source_len, y.source_len) == (x.target_len, y.target_len) {
            imageops::replace(&mut canvas, &*crop, x.target, y.target);
        } else {
            let scaled = imageops::resize(&*crop, x.target_len, y.target_len, FilterType::Triangle);
            imageops::replace(&mut canvas, &scaled, x.target, y.target);
        }
        canvas
    }
}

struct Span {
    source: u32,
    source_len: u32,
    target: i64,
    target_len: u32,
}

/// The part of one axis that ends up on the display. Cropping before scaling
/// bounds the work at high zoom levels.
fn visible(source: u32, target: u32, scale: f64, offset: f64) -> Option<Span> {
    let (source, target) = (f64::from(source), f64::from(target));
    let left = (target - source * scale) / 2.0 + offset;
    // The epsilon stops rounding noise from pulling in an extra pixel.
    let first = (-left / scale + 1e-6).max(0.0).floor();
    let last = ((target - left) / scale - 1e-6).min(source).ceil();
    if first >= last {
        return None;
    }
    let start = (left + first * scale).round();
    let end = (left + last * scale).round();
    Some(Span {
        source: first as u32,
        source_len: (last - first) as u32,
        target: start as i64,
        target_len: (end - start).max(1.0) as u32,
    })
}

fn flatten(source: &RgbaImage, background: [u8; 3]) -> RgbImage {
    let mut out = Vec::with_capacity(source.as_raw().len() / 4 * 3);
    for pixel in source.as_raw().as_chunks::<4>().0 {
        let alpha = u32::from(pixel[3]);
        if alpha == 255 {
            out.extend_from_slice(&pixel[..3]);
        } else {
            for (value, back) in pixel[..3].iter().zip(background) {
                let mixed = u32::from(*value) * alpha + u32::from(back) * (255 - alpha);
                out.push(((mixed + 127) / 255) as u8);
            }
        }
    }
    RgbImage::from_raw(source.width(), source.height(), out).expect("three bytes per pixel")
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    const RED: Rgb<u8> = Rgb([255, 0, 0]);
    const GREEN: Rgb<u8> = Rgb([0, 255, 0]);
    const BACK: Rgb<u8> = Rgb([1, 2, 3]);

    /// Left half red, right half green.
    fn halves(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, _| {
            if x < w / 2 {
                Rgba([255, 0, 0, 255])
            } else {
                Rgba([0, 255, 0, 255])
            }
        })
    }

    fn with(scaling: Scaling) -> Transform {
        Transform {
            scaling,
            background: BACK.0,
            ..Default::default()
        }
    }

    #[test]
    fn fit_adds_bars_and_fill_crops() {
        let fit = with(Scaling::Fit).apply(&halves(100, 100), 480, 128);
        assert_eq!(fit.get_pixel(0, 64), &BACK);
        assert_eq!(fit.get_pixel(180, 64), &RED);
        assert_eq!(fit.get_pixel(300, 64), &GREEN);

        let fill = with(Scaling::Fill).apply(&halves(100, 100), 480, 128);
        assert_eq!(fill.get_pixel(0, 0), &RED);
        assert_eq!(fill.get_pixel(479, 127), &GREEN);
    }

    #[test]
    fn alignment_picks_the_visible_part_or_the_side() {
        let t = |scaling, align_x| Transform {
            align_x,
            ..with(scaling)
        };
        // Overflow: only one half is visible.
        let left = t(Scaling::CenterCrop, -1.0).apply(&halves(1000, 128), 480, 128);
        assert!(left.pixels().all(|p| p == &RED));
        let right = t(Scaling::CenterCrop, 1.0).apply(&halves(1000, 128), 480, 128);
        assert!(right.pixels().all(|p| p == &GREEN));
        // Bars: the picture moves to the side.
        let left = t(Scaling::Fit, -1.0).apply(&halves(100, 100), 480, 128);
        assert_eq!(left.get_pixel(0, 64), &RED);
        assert_eq!(left.get_pixel(129, 64), &BACK);
        let right = t(Scaling::Fit, 1.0).apply(&halves(100, 100), 480, 128);
        assert_eq!(right.get_pixel(479, 64), &GREEN);
    }

    #[test]
    fn stretch_covers_everything() {
        let out = with(Scaling::Stretch).apply(&halves(10, 300), 480, 128);
        assert!(out.pixels().all(|p| p != &BACK));
    }

    #[test]
    fn center_crop_keeps_pixels() {
        let small = with(Scaling::CenterCrop).apply(&halves(20, 20), 480, 128);
        assert_eq!(small.get_pixel(229, 64), &BACK);
        assert_eq!(small.get_pixel(230, 64), &RED);
        assert_eq!(small.get_pixel(249, 64), &GREEN);
        assert_eq!(small.get_pixel(250, 64), &BACK);
        let large = with(Scaling::CenterCrop).apply(&halves(1000, 1000), 480, 128);
        assert_eq!(large.get_pixel(239, 0), &RED);
        assert_eq!(large.get_pixel(240, 0), &GREEN);
    }

    #[test]
    fn manual_position_moves_and_may_leave_the_display() {
        let manual = |scale, x, y| with(Scaling::Manual { scale, x, y });
        let out = manual(2.0 / 24.0, 100.0, 0.0).apply(&halves(20, 20), 480, 128);
        assert_eq!(out.get_pixel(319, 64), &BACK);
        assert_eq!(out.get_pixel(321, 64), &RED);
        assert_eq!(out.get_pixel(358, 64), &GREEN);
        let gone = manual(1.0, 9999.0, 0.0).apply(&halves(20, 20), 480, 128);
        assert!(gone.pixels().all(|p| p == &BACK));
        for scale in [0.0, 1e9, f64::NAN] {
            let out = manual(scale, 0.0, 0.0).apply(&halves(20, 20), 480, 128);
            assert_eq!(out.dimensions(), (480, 128));
        }
    }

    #[test]
    fn rotation_is_clockwise_and_flips_follow_it() {
        let turned = |rotation, flip_vertical| {
            let t = Transform {
                rotation,
                flip_vertical,
                ..with(Scaling::Stretch)
            };
            *t.apply(&halves(100, 100), 100, 100).get_pixel(50, 5)
        };
        // Clockwise: the left (red) half moves to the top.
        assert_eq!(turned(Rotation::R90, false), RED);
        assert_eq!(turned(Rotation::R270, false), GREEN);
        assert_eq!(turned(Rotation::R90, true), GREEN);
        let t = Transform {
            rotation: Rotation::R180,
            ..with(Scaling::Stretch)
        };
        assert_eq!(t.apply(&halves(9, 9), 9, 9).get_pixel(0, 0), &GREEN);
        let t = Transform {
            flip_horizontal: true,
            ..with(Scaling::Stretch)
        };
        assert_eq!(t.apply(&halves(10, 10), 10, 10).get_pixel(0, 0), &GREEN);
    }

    #[test]
    fn transparency_blends_with_the_background() {
        let source = RgbaImage::from_fn(2, 1, |x, _| Rgba([255, 255, 255, [0, 128][x as usize]]));
        let out = Transform::default().apply(&source, 2, 1);
        assert_eq!(out.get_pixel(0, 0), &Rgb([0, 0, 0]));
        assert_eq!(out.get_pixel(1, 0), &Rgb([128, 128, 128]));
    }
}
