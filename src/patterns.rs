//! Original, programmatically generated test pictures.

use ab_glyph::{Font, FontVec, PxScale, ScaleFont};
use image::{Rgb, RgbImage};

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Pattern {
    Red,
    Green,
    Blue,
    White,
    Black,
    Gradient,
    Checkerboard,
    Orientation,
    Identify,
}

impl Pattern {
    pub const ALL: [Self; 9] = [
        Self::Red,
        Self::Green,
        Self::Blue,
        Self::White,
        Self::Black,
        Self::Gradient,
        Self::Checkerboard,
        Self::Orientation,
        Self::Identify,
    ];
}

/// Test tooling uses a font that ships with Windows; the application itself
/// will bundle one.
pub fn load_font() -> Option<FontVec> {
    let windows = std::env::var_os("WINDIR")?;
    let data = std::fs::read(std::path::Path::new(&windows).join(r"Fonts\segoeuib.ttf")).ok()?;
    FontVec::try_from_vec(data).ok()
}

pub fn render(pattern: Pattern, w: u32, h: u32, label: &str, font: Option<&FontVec>) -> RgbImage {
    let solid = |c| RgbImage::from_pixel(w, h, Rgb(c));
    match pattern {
        Pattern::Red => solid([255, 0, 0]),
        Pattern::Green => solid([0, 255, 0]),
        Pattern::Blue => solid([0, 0, 255]),
        Pattern::White => solid([255; 3]),
        Pattern::Black => solid([0; 3]),
        Pattern::Gradient => RgbImage::from_fn(w, h, |x, y| {
            let level = (x * 255 / (w - 1)) as u8;
            Rgb(match y * 4 / h {
                0 => [level, 0, 0],
                1 => [0, level, 0],
                2 => [0, 0, level],
                _ => [level; 3],
            })
        }),
        Pattern::Checkerboard => RgbImage::from_fn(w, h, |x, y| {
            Rgb(if (x / 16 + y / 16) % 2 == 0 {
                [255; 3]
            } else {
                [0; 3]
            })
        }),
        Pattern::Orientation => orientation(w, h, font),
        Pattern::Identify => {
            let mut img = solid([18, 22, 28]);
            let size = h as f32 / 5.0;
            text(&mut img, font, "Omni LCD", size, 0.38, [0, 210, 255]);
            text(&mut img, font, label, size * 0.55, 0.65, [255; 3]);
            img
        }
    }
}

/// Edge bars red=top, green=right, blue=bottom, yellow=left, plus an upright label.
fn orientation(w: u32, h: u32, font: Option<&FontVec>) -> RgbImage {
    let bar = h / 8;
    let mut img = RgbImage::from_fn(w, h, |x, y| {
        Rgb(if y < bar {
            [255, 0, 0]
        } else if y >= h - bar {
            [0, 0, 255]
        } else if x >= w - bar {
            [0, 255, 0]
        } else if x < bar {
            [255, 255, 0]
        } else {
            [30, 30, 30]
        })
    });
    text(&mut img, font, "UP", h as f32 / 3.0, 0.5, [255; 3]);
    img
}

/// One animation frame: a moving square and a frame counter. `complex` adds
/// noise, which produces much larger JPEGs.
pub fn animation_frame(
    w: u32,
    h: u32,
    frame: u64,
    complex: bool,
    font: Option<&FontVec>,
) -> RgbImage {
    let mut img = if complex {
        let mut state = (frame as u32).wrapping_mul(0x9E37_79B9) | 1;
        let mut img = RgbImage::new(w, h);
        // 4x4 blocks: detailed, but still within the packet limit.
        let cols = w.div_ceil(4);
        let blocks: Vec<[u8; 3]> = (0..cols * h.div_ceil(4))
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                let [r, g, b, _] = state.to_le_bytes();
                [r / 2, g / 2, b / 2]
            })
            .collect();
        for (x, y, p) in img.enumerate_pixels_mut() {
            *p = Rgb(blocks[(y / 4 * cols + x / 4) as usize]);
        }
        img
    } else {
        RgbImage::from_pixel(w, h, Rgb([18, 22, 28]))
    };

    let side = h / 5;
    let travel = u64::from(w - side);
    let step = frame * 6 % (2 * travel);
    let left = step.min(2 * travel - step) as u32;
    for y in h / 2 - side / 2..h / 2 + side / 2 {
        for x in left..left + side {
            img.put_pixel(x, y, Rgb([0, 210, 255]));
        }
    }
    text(
        &mut img,
        font,
        &frame.to_string(),
        h as f32 / 5.0,
        0.78,
        [255; 3],
    );
    img
}

/// Draws horizontally centred text with its middle at `centre_y * height`.
fn text(
    img: &mut RgbImage,
    font: Option<&FontVec>,
    s: &str,
    size: f32,
    centre_y: f32,
    color: [u8; 3],
) {
    let Some(font) = font else { return };
    let font = font.as_scaled(PxScale::from(size));
    let width: f32 = s
        .chars()
        .map(|c| font.h_advance(font.scaled_glyph(c).id))
        .sum();
    let mut x = (img.width() as f32 - width) / 2.0;
    let baseline = img.height() as f32 * centre_y + (font.ascent() + font.descent()) / 2.0;
    for c in s.chars() {
        let mut glyph = font.scaled_glyph(c);
        glyph.position = ab_glyph::point(x, baseline);
        x += font.h_advance(glyph.id);
        let Some(outline) = font.font.outline_glyph(glyph) else {
            continue;
        };
        let origin = outline.px_bounds().min;
        outline.draw(|gx, gy, coverage| {
            let (px, py) = (origin.x as i32 + gx as i32, origin.y as i32 + gy as i32);
            if px < 0 || py < 0 || px >= img.width() as i32 || py >= img.height() as i32 {
                return;
            }
            let pixel = img.get_pixel_mut(px as u32, py as u32);
            let a = coverage.clamp(0.0, 1.0);
            for (dst, src) in pixel.0.iter_mut().zip(color) {
                *dst = (f32::from(*dst) * (1.0 - a) + f32::from(src) * a) as u8;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::thermaltake::protocol::MAX_JPEG_LEN;

    #[test]
    fn everything_renders_and_fits_the_protocol() {
        let font = load_font();
        for (w, h) in [(480, 480), (480, 128)] {
            let mut images: Vec<_> = Pattern::ALL
                .iter()
                .map(|p| render(*p, w, h, "test", font.as_ref()))
                .collect();
            // Frame numbers around the bounce points must stay in bounds.
            for frame in [0, 63, 64, 65, 128, 1000] {
                images.push(animation_frame(w, h, frame, true, font.as_ref()));
                images.push(animation_frame(w, h, frame, false, font.as_ref()));
            }
            for img in images {
                assert_eq!(img.dimensions(), (w, h));
                let jpeg = crate::encoder::encode_jpeg(&img, 85).unwrap();
                assert!(jpeg.len() <= MAX_JPEG_LEN, "{} bytes", jpeg.len());
            }
        }
    }
}
