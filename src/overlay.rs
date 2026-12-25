//! Text and sensor values drawn over the picture.

use std::sync::OnceLock;

use ab_glyph::{Font, FontVec, PxScale, ScaleFont, point};
use image::{RgbImage, Rgba, RgbaImage};
use serde::{Deserialize, Serialize};

use crate::media::transform::Rotation;
use crate::sensors::{Sensor, Sensors};

const MAX_OVERLAYS: usize = 16;
const MAX_CHARS: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    Left,
    #[default]
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overlay {
    /// Shown before the value, or alone without a sensor.
    pub text: String,
    pub sensor: Option<Sensor>,
    pub show_unit: bool,
    pub decimals: u8,
    /// Anchor as a fraction of the visible display: 0,0 is the top left corner.
    /// `y` is the middle of the text, `x` its middle or edge, depending on `align`.
    pub x: f64,
    pub y: f64,
    pub align: Align,
    /// Font size in display pixels.
    pub size: f64,
    pub color: [u8; 3],
    pub bold: bool,
    pub outline: bool,
    pub shadow: bool,
    pub background: [u8; 3],
    /// 0 to 100 percent.
    pub background_opacity: u8,
}

impl Default for Overlay {
    fn default() -> Self {
        Self {
            text: String::new(),
            sensor: None,
            show_unit: true,
            decimals: 0,
            x: 0.5,
            y: 0.5,
            align: Align::Center,
            size: 40.0,
            color: [255; 3],
            bold: true,
            outline: true,
            shadow: false,
            background: [0; 3],
            background_opacity: 0,
        }
    }
}

impl Overlay {
    fn content(&self, read: impl Fn(Sensor) -> Option<f32>) -> String {
        let mut out: String = self.text.chars().take(MAX_CHARS).collect();
        if let Some(sensor) = self.sensor {
            if !out.is_empty() {
                out.push(' ');
            }
            match read(sensor) {
                Some(value) => {
                    out += &format!("{value:.*}", usize::from(self.decimals.min(2)));
                    if self.show_unit {
                        out += sensor.unit();
                    }
                }
                None => out += "N/A",
            }
        }
        out
    }
}

/// All overlays of one display, drawn once and redrawn only when a value or the
/// layout changes.
#[derive(Default)]
pub struct Layer {
    overlays: Vec<Overlay>,
    contents: Vec<String>,
    size: (u32, u32),
    orientation: Rotation,
    /// Turned like the frames for the hardware.
    pixels: Option<RgbaImage>,
    version: u64,
}

impl Layer {
    pub fn set(&mut self, mut overlays: Vec<Overlay>) {
        overlays.truncate(MAX_OVERLAYS);
        if overlays != self.overlays {
            self.overlays = overlays;
            self.contents.clear();
            self.version += 1;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.overlays.is_empty()
    }

    /// Changes whenever the layer looks different.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// `size` is the display as the viewer sees it.
    pub fn update(&mut self, sensors: &Sensors, size: (u32, u32), orientation: Rotation) {
        if self.is_empty() {
            self.pixels = None;
            return;
        }
        let contents: Vec<_> = self
            .overlays
            .iter()
            .map(|o| o.content(|s| sensors.read(s)))
            .collect();
        if contents == self.contents && size == self.size && orientation == self.orientation {
            return;
        }
        let mut pixels = RgbaImage::new(size.0, size.1);
        for (overlay, content) in self.overlays.iter().zip(&contents) {
            draw(&mut pixels, overlay, content);
        }
        self.pixels = Some(match orientation {
            Rotation::R0 => pixels,
            Rotation::R90 => image::imageops::rotate90(&pixels),
            Rotation::R180 => image::imageops::rotate180(&pixels),
            Rotation::R270 => image::imageops::rotate270(&pixels),
        });
        (self.contents, self.size, self.orientation) = (contents, size, orientation);
        self.version += 1;
    }

    pub fn blend_onto(&self, picture: &mut RgbImage) {
        let Some(pixels) = &self.pixels else {
            return;
        };
        if pixels.dimensions() != picture.dimensions() {
            return;
        }
        let layer = pixels.as_raw().as_chunks::<4>().0;
        for (target, source) in picture.as_chunks_mut::<3>().0.iter_mut().zip(layer) {
            let alpha = u32::from(source[3]);
            if alpha != 0 {
                for (t, s) in target.iter_mut().zip(source) {
                    let mixed = u32::from(*s) * alpha + u32::from(*t) * (255 - alpha);
                    *t = ((mixed + 127) / 255) as u8;
                }
            }
        }
    }
}

/// Segoe UI from Windows; loaded on first use.
fn font(bold: bool) -> Option<&'static FontVec> {
    static FONTS: [OnceLock<Option<FontVec>>; 2] = [OnceLock::new(), OnceLock::new()];
    let load = || {
        let windows = std::env::var_os("WINDIR")?;
        let name = if bold { "segoeuib.ttf" } else { "segoeui.ttf" };
        let path = std::path::Path::new(&windows).join("Fonts").join(name);
        let font = std::fs::read(path).ok().map(FontVec::try_from_vec);
        if !matches!(font, Some(Ok(_))) {
            log::error!("cannot load the font {name}");
        }
        font?.ok()
    };
    FONTS[usize::from(bold)].get_or_init(load).as_ref()
}

/// Coverage values of a line of text, with free space around it.
struct Mask {
    width: i32,
    height: i32,
    margin: i32,
    values: Vec<f32>,
}

impl Mask {
    fn new(font: &FontVec, size: f32, text: &str, margin: i32) -> Self {
        // Converts the usual font size (em) to the line height ab_glyph expects.
        let em = font.units_per_em().unwrap_or(1000.0);
        let font = font.as_scaled(PxScale::from(size * font.height_unscaled() / em));
        let mut glyphs = Vec::new();
        let (mut x, mut previous) = (0.0, None);
        for c in text.chars() {
            let id = font.glyph_id(c);
            if let Some(previous) = previous {
                x += font.kern(previous, id);
            }
            glyphs.push(id.with_scale_and_position(font.scale(), point(x, font.ascent())));
            x += font.h_advance(id);
            previous = Some(id);
        }
        let mut mask = Self {
            width: x.ceil() as i32 + 2 * margin,
            height: font.height().ceil() as i32 + 2 * margin,
            margin,
            values: Vec::new(),
        };
        mask.values = vec![0.0; (mask.width * mask.height) as usize];
        for outlined in glyphs.into_iter().filter_map(|g| font.outline_glyph(g)) {
            let bounds = outlined.px_bounds();
            let (left, top) = (bounds.min.x as i32 + margin, bounds.min.y as i32 + margin);
            outlined.draw(|x, y, coverage| {
                let (x, y) = (left + x as i32, top + y as i32);
                if (0..mask.width).contains(&x) && (0..mask.height).contains(&y) {
                    let value = &mut mask.values[(y * mask.width + x) as usize];
                    *value = value.max(coverage.min(1.0));
                }
            });
        }
        mask
    }

    /// The text made thicker by `radius` pixels in every direction.
    fn grown(&self, radius: f32) -> Self {
        let reach = radius.ceil() as i32;
        let mut offsets = Vec::new();
        for y in -reach..=reach {
            for x in -reach..=reach {
                let weight = (radius + 0.5 - (x as f32).hypot(y as f32)).clamp(0.0, 1.0);
                if weight > 0.0 {
                    offsets.push((x, y, weight));
                }
            }
        }
        let mut values = vec![0f32; self.values.len()];
        for y in 0..self.height {
            for x in 0..self.width {
                let value = self.values[(y * self.width + x) as usize];
                if value == 0.0 {
                    continue;
                }
                for (dx, dy, weight) in &offsets {
                    let (x, y) = (x + dx, y + dy);
                    if (0..self.width).contains(&x) && (0..self.height).contains(&y) {
                        let target = &mut values[(y * self.width + x) as usize];
                        *target = target.max(value * weight);
                    }
                }
            }
        }
        Self { values, ..*self }
    }

    fn paint(&self, canvas: &mut RgbaImage, left: i32, top: i32, color: [u8; 3], opacity: f32) {
        for (index, value) in self.values.iter().enumerate() {
            let (x, y) = (index as i32 % self.width, index as i32 / self.width);
            put(canvas, left + x, top + y, color, value * opacity);
        }
    }
}

fn draw(canvas: &mut RgbaImage, overlay: &Overlay, content: &str) {
    let Some(font) = font(overlay.bold) else {
        return;
    };
    if content.is_empty() {
        return;
    }
    let size = overlay.size.clamp(6.0, 300.0) as f32;
    let outline = if overlay.outline {
        (size / 16.0).max(1.0)
    } else {
        0.0
    };
    let margin = outline.ceil() as i32 + 1;
    let mask = Mask::new(font, size, content, margin);

    let text_width = mask.width - 2 * margin;
    let anchor = (overlay.x.clamp(-1.0, 2.0) * f64::from(canvas.width())).round() as i32;
    let middle = (overlay.y.clamp(-1.0, 2.0) * f64::from(canvas.height())).round() as i32;
    let left = match overlay.align {
        Align::Left => anchor,
        Align::Center => anchor - text_width / 2,
        Align::Right => anchor - text_width,
    } - mask.margin;
    let top = middle - mask.height / 2;

    if overlay.background_opacity > 0 {
        let opacity = f32::from(overlay.background_opacity.min(100)) / 100.0;
        let pad = (size / 5.0) as i32;
        for y in top + margin..top + mask.height - margin {
            for x in left + margin - pad..left + mask.width - margin + pad {
                put(canvas, x, y, overlay.background, opacity);
            }
        }
    }
    if overlay.shadow {
        let offset = (size / 14.0).max(1.0) as i32;
        mask.paint(canvas, left + offset, top + offset, [0; 3], 0.6);
    }
    if overlay.outline {
        mask.grown(outline).paint(canvas, left, top, [0; 3], 1.0);
    }
    mask.paint(canvas, left, top, overlay.color, 1.0);
}

/// Puts a colour over a pixel that may itself be transparent.
fn put(canvas: &mut RgbaImage, x: i32, y: i32, color: [u8; 3], opacity: f32) {
    if opacity <= 0.0 || x < 0 || y < 0 {
        return;
    }
    let Some(pixel) = canvas.get_pixel_mut_checked(x as u32, y as u32) else {
        return;
    };
    let below = f32::from(pixel[3]) / 255.0 * (1.0 - opacity);
    let alpha = opacity + below;
    let mix = |new: u8, old: u8| {
        ((f32::from(new) * opacity + f32::from(old) * below) / alpha).round() as u8
    };
    *pixel = Rgba([
        mix(color[0], pixel[0]),
        mix(color[1], pixel[1]),
        mix(color[2], pixel[2]),
        (alpha * 255.0).round() as u8,
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overlay() -> Overlay {
        Overlay {
            text: "GPU".into(),
            color: [255, 0, 0],
            outline: false,
            ..Default::default()
        }
    }

    /// The box around all visible pixels: left, top, right, bottom.
    fn bounds(canvas: &RgbaImage) -> Option<[u32; 4]> {
        let visible = canvas.enumerate_pixels().filter(|(_, _, p)| p[3] > 0);
        visible.fold(None, |b, (x, y, _)| {
            let [l, t, r, d] = b.unwrap_or([x, y, x, y]);
            Some([l.min(x), t.min(y), r.max(x), d.max(y)])
        })
    }

    #[test]
    fn content_formats_values() {
        let mut o = Overlay {
            sensor: Some(Sensor::GpuTemperature),
            ..overlay()
        };
        assert_eq!(o.content(|_| Some(54.6)), "GPU 55°C");
        assert_eq!(o.content(|_| None), "GPU N/A");
        o.text.clear();
        (o.show_unit, o.decimals) = (false, 1);
        assert_eq!(o.content(|_| Some(54.61)), "54.6");
        assert_eq!(overlay().content(|_| None), "GPU");
    }

    #[test]
    fn position_alignment_and_size() {
        let place = |change: fn(&mut Overlay)| {
            let mut canvas = RgbaImage::new(480, 128);
            let mut o = overlay();
            change(&mut o);
            draw(&mut canvas, &o, "GPU");
            bounds(&canvas)
        };
        let [l, t, r, b] = place(|_| {}).unwrap();
        assert!((l + r).abs_diff(480) < 8 && (t + b).abs_diff(128) < 16);
        let left = place(|o| (o.x, o.align) = (0.0, Align::Left)).unwrap();
        assert!(left[0] < 8);
        let right = place(|o| (o.x, o.align) = (1.0, Align::Right)).unwrap();
        assert!(right[2] > 470);
        let large = place(|o| o.size = 80.0).unwrap();
        assert!(large[2] - large[0] > (r - l) * 19 / 10);
        assert_eq!(place(|o| o.x = 2.0), None);
    }

    #[test]
    fn layer_redraws_only_on_change_and_follows_the_mounting() {
        let sensors = Sensors::start().unwrap();
        let mut layer = Layer::default();
        layer.set(vec![Overlay {
            y: 0.2,
            sensor: Some(Sensor::CoolantTemperature),
            ..overlay()
        }]);
        layer.update(&sensors, (480, 480), Rotation::R180);
        let version = layer.version();
        layer.update(&sensors, (480, 480), Rotation::R180);
        assert_eq!(layer.version(), version);
        sensors.publish(Sensor::CoolantTemperature, 31.0);
        layer.update(&sensors, (480, 480), Rotation::R180);
        assert_ne!(layer.version(), version);
        // Near the top for the viewer means near the bottom of the hardware.
        let mut picture = RgbImage::new(480, 480);
        layer.blend_onto(&mut picture);
        let red = |rows: std::ops::Range<u32>| {
            rows.flat_map(|y| (0..480).map(move |x| (x, y)))
                .any(|(x, y)| picture.get_pixel(x, y)[0] > 200)
        };
        assert!(red(360..408) && !red(0..240));
    }
}
