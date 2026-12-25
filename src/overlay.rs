//! Sensor values drawn over the picture, in ready-made arrangements.

use std::sync::OnceLock;

use ab_glyph::{Font, FontVec, PxScale, ScaleFont, point};
use image::{GrayImage, ImageBuffer, Luma, RgbImage, Rgba, RgbaImage};
use serde::{Deserialize, Serialize};

use crate::devices::DisplayShape;
use crate::media::transform::Rotation;
use crate::sensors::{Sensor, Sensors};

/// How the display is divided, always as the viewer sees it. Sections count from
/// the top, then from the left; those of `Cross` go clockwise from the top.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    #[default]
    Off,
    Whole,
    Rows2,
    Rows3,
    Rows4,
    Columns2,
    Columns3,
    Columns4,
    Grid,
    /// Split along `/`.
    DiagonalUp,
    /// Split along `\`.
    DiagonalDown,
    /// Split along both diagonals.
    Cross,
}

impl Layout {
    fn sections(self) -> usize {
        match self {
            Self::Off => 0,
            Self::Whole => 1,
            Self::Rows2 | Self::Columns2 | Self::DiagonalUp | Self::DiagonalDown => 2,
            Self::Rows3 | Self::Columns3 => 3,
            Self::Rows4 | Self::Columns4 | Self::Grid | Self::Cross => 4,
        }
    }

    /// The section at a point and the distance in pixels to the next one.
    fn locate(self, x: f32, y: f32, width: f32, height: f32) -> (usize, f32) {
        let count = self.sections();
        let strip = |position: f32, length: f32| {
            let part = length / count as f32;
            let index = ((position / part).max(0.0) as usize).min(count - 1);
            let start = index as f32 * part;
            let before = if index > 0 {
                position - start
            } else {
                f32::MAX
            };
            let after = if index + 1 < count {
                start + part - position
            } else {
                f32::MAX
            };
            (index, before.min(after))
        };
        // Signed distances to the lines / and \.
        let length = width.hypot(height);
        let up = (x * height + y * width - width * height) / length;
        let down = (x * height - y * width) / length;
        match self {
            Self::Off | Self::Whole => (0, f32::MAX),
            Self::Rows2 | Self::Rows3 | Self::Rows4 => strip(y, height),
            Self::Columns2 | Self::Columns3 | Self::Columns4 => strip(x, width),
            Self::Grid => {
                let (dx, dy) = (x - width / 2.0, y - height / 2.0);
                let index = usize::from(dy >= 0.0) * 2 + usize::from(dx >= 0.0);
                (index, dx.abs().min(dy.abs()))
            }
            Self::DiagonalUp => (usize::from(up >= 0.0), up.abs()),
            Self::DiagonalDown => (usize::from(down < 0.0), down.abs()),
            Self::Cross => {
                let index = match (down >= 0.0, up >= 0.0) {
                    (true, false) => 0,
                    (true, true) => 1,
                    (false, true) => 2,
                    (false, false) => 3,
                };
                (index, up.abs().min(down.abs()))
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    #[default]
    Number,
    Bar,
    Ring,
}

/// What is behind the values of a section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backing {
    #[default]
    Clear,
    Color,
}

/// What the values are made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Material {
    #[default]
    Solid,
    /// Tinted, frosted glass: the picture shows through the letters, blurred.
    Acrylic,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Section {
    /// `None` leaves the section empty.
    pub sensor: Option<Sensor>,
    pub color: [u8; 3],
}

impl Default for Section {
    fn default() -> Self {
        Self {
            sensor: None,
            color: [255; 3],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overlay {
    pub layout: Layout,
    pub style: Style,
    /// Percent of the largest size at which everything fits.
    pub size: u8,
    pub material: Material,
    /// Percent: 100 hides the picture behind the values.
    pub opacity: u8,
    pub backing: Backing,
    pub backing_color: [u8; 3],
    /// Percent: 0 shows the picture, 100 only the color.
    pub backing_opacity: u8,
    pub sections: Vec<Section>,
}

impl Default for Overlay {
    fn default() -> Self {
        Self {
            layout: Layout::Off,
            style: Style::Number,
            size: 85,
            material: Material::Solid,
            opacity: 100,
            backing: Backing::Clear,
            backing_color: [0; 3],
            backing_opacity: 40,
            sections: Vec::new(),
        }
    }
}

impl Overlay {
    /// Whether there is anything to draw.
    pub fn is_empty(&self) -> bool {
        self.used().next().is_none()
    }

    fn used(&self) -> impl Iterator<Item = (usize, Sensor, [u8; 3])> {
        let sections = self.sections.iter().take(self.layout.sections());
        sections
            .enumerate()
            .filter_map(|(i, s)| Some((i, s.sensor?, s.color)))
    }
}

/// What is known about a sensor for drawing: its name, the widest usual number,
/// decimals, and the end of its scale.
fn traits(sensor: Sensor) -> (&'static str, &'static str, usize, Option<f32>) {
    match sensor {
        Sensor::CpuLoad => ("CPU", "100", 0, Some(100.0)),
        Sensor::CpuTemperature => ("CPU", "00", 0, Some(100.0)),
        Sensor::CoolantTemperature => ("WATER", "00", 0, Some(70.0)),
        Sensor::GpuTemperature => ("GPU", "00", 0, Some(100.0)),
        Sensor::GpuLoad => ("GPU", "100", 0, Some(100.0)),
        Sensor::GpuMemory => ("VRAM", "00.0", 1, None),
        Sensor::GpuPower => ("GPU", "000", 0, None),
        Sensor::MemoryUsed => ("RAM", "00.0", 1, None),
    }
}

/// One value, ready to draw.
#[derive(Debug, Clone, PartialEq)]
struct Reading {
    number: String,
    /// Filled part of the scale in percent; `None` if the end is not known.
    percent: Option<u8>,
}

impl Reading {
    fn new(sensor: Sensor, sensors: &Sensors) -> Self {
        let (_, _, decimals, end) = traits(sensor);
        let end = match sensor {
            Sensor::GpuMemory => sensors.hardware().gpu_memory_total,
            Sensor::MemoryUsed => sensors.hardware().memory_total,
            _ => end,
        };
        let value = sensors.read(sensor);
        Self {
            number: value.map_or("N/A".into(), |v| format!("{v:.decimals$}")),
            percent: end
                .filter(|end| *end > 0.0)
                .map(|end| (value.unwrap_or(0.0) / end * 100.0).clamp(0.0, 100.0) as u8),
        }
    }
}

/// The drawn values of one display, redrawn only when one of them or the
/// arrangement changes.
#[derive(Default)]
pub struct Layer {
    overlay: Overlay,
    readings: Vec<Reading>,
    size: (u32, u32),
    orientation: Rotation,
    /// Turned like the frames for the hardware.
    pixels: Option<RgbaImage>,
    /// Where the picture is blurred, turned the same way.
    glass: Option<GrayImage>,
    version: u64,
}

impl Layer {
    pub fn set(&mut self, overlay: Overlay) {
        if overlay != self.overlay {
            self.overlay = overlay;
            self.pixels = None;
            self.version += 1;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.overlay.is_empty()
    }

    /// Changes whenever the layer looks different.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// `size` is the display as the viewer sees it.
    pub fn update(
        &mut self,
        sensors: &Sensors,
        size: (u32, u32),
        shape: DisplayShape,
        orientation: Rotation,
    ) {
        let readings: Vec<_> = self
            .overlay
            .used()
            .map(|(_, sensor, _)| Reading::new(sensor, sensors))
            .collect();
        let same = readings == self.readings && size == self.size;
        if same && orientation == self.orientation && self.pixels.is_some() {
            return;
        }
        let (pixels, glass) = draw(size, shape, &self.overlay, &readings);
        self.glass = glass.map(|mask| turn(mask, orientation));
        self.pixels = Some(turn(pixels, orientation));
        (self.readings, self.size, self.orientation) = (readings, size, orientation);
        self.version += 1;
    }

    pub fn blend_onto(&self, picture: &mut RgbImage) {
        let Some(pixels) = &self.pixels else {
            return;
        };
        if pixels.dimensions() != picture.dimensions() {
            return;
        }
        if let Some(mask) = &self.glass {
            blur(picture, mask);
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

fn turn<P: image::Pixel + 'static>(
    pixels: ImageBuffer<P, Vec<P::Subpixel>>,
    orientation: Rotation,
) -> ImageBuffer<P, Vec<P::Subpixel>> {
    match orientation {
        Rotation::R0 => pixels,
        Rotation::R90 => image::imageops::rotate90(&pixels),
        Rotation::R180 => image::imageops::rotate180(&pixels),
        Rotation::R270 => image::imageops::rotate270(&pixels),
    }
}

/// Blurs the masked part. Runs for every frame, so it averages blocks, smooths those,
/// and enlarges the small result again.
fn blur(picture: &mut RgbImage, mask: &GrayImage) {
    const BLOCK: u32 = 8;
    if mask.dimensions() != picture.dimensions() {
        return;
    }
    let (width, height) = picture.dimensions();
    let (columns, rows) = (width.div_ceil(BLOCK), height.div_ceil(BLOCK));
    let (w, h) = (columns as usize, rows as usize);
    let mut sums = vec![[0u32; 4]; w * h];
    for (y, row) in picture.rows().enumerate() {
        for (x, pixel) in row.enumerate() {
            let sum = &mut sums[y / BLOCK as usize * w + x / BLOCK as usize];
            for (s, v) in sum.iter_mut().zip(pixel.0) {
                *s += u32::from(v);
            }
            sum[3] += 1;
        }
    }
    // One more binary digit than a byte needs keeps slow gradients smooth.
    let mut small: Vec<[u32; 3]> = sums
        .iter()
        .map(|[r, g, b, n]| [r * 16 / n, g * 16 / n, b * 16 / n])
        .collect();
    for _ in 0..2 {
        let old = small.clone();
        for y in 0..h {
            for x in 0..w {
                let (left, right) = (x.saturating_sub(1), (x + 1).min(w - 1));
                let (up, down) = (y.saturating_sub(1), (y + 1).min(h - 1));
                small[y * w + x] = std::array::from_fn(|c| {
                    let line =
                        |y: usize| old[y * w + left][c] + old[y * w + x][c] + old[y * w + right][c];
                    (line(up) + line(y) + line(down)) / 9
                });
            }
        }
    }
    // For a pixel: the block before it, the one after it, and the part of the latter in
    // sixteenths, counted between the middles of the blocks.
    let between = |at: usize, count: usize| {
        let half = BLOCK as usize / 2;
        let position = (2 * at + 1).saturating_sub(2 * half);
        let block = (position / (2 * BLOCK as usize)).min(count - 1);
        let part = (position % (2 * BLOCK as usize)) as u32;
        (block, (block + 1).min(count - 1), part)
    };
    let across: Vec<_> = (0..width as usize).map(|x| between(x, w)).collect();
    let width = width as usize;
    let lines = picture.as_mut().chunks_exact_mut(width * 3);
    for (y, (line, cover)) in lines.zip(mask.as_raw().chunks_exact(width)).enumerate() {
        let (up, down, below) = between(y, h);
        for (x, pixel) in line.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let cover = u32::from(cover[x]);
            if cover == 0 {
                continue;
            }
            let (left, right, after) = across[x];
            for (c, value) in pixel.iter_mut().enumerate() {
                let mix = |row: usize| {
                    small[row * w + left][c] * (16 - after) + small[row * w + right][c] * after
                };
                let smooth = (mix(up) * (16 - below) + mix(down) * below) / 4096;
                *value = ((smooth * cover + u32::from(*value) * (255 - cover)) / 255) as u8;
            }
        }
    }
}

/// How much of a pixel belongs to the background of a section: 0 to 1. A narrow gap
/// between the sections shows the picture.
fn backed(overlay: &Overlay, (width, height): (u32, u32), x: u32, y: u32) -> f32 {
    const GAP: f32 = 2.0;
    let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
    let (index, distance) = overlay.layout.locate(x, y, width as f32, height as f32);
    if overlay.used().any(|(used, ..)| used == index) {
        (distance - GAP + 0.5).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Segoe UI from Windows; loaded on first use.
fn font() -> Option<&'static FontVec> {
    static FONT: OnceLock<Option<FontVec>> = OnceLock::new();
    let load = || {
        let windows = std::env::var_os("WINDIR")?;
        let name = "segoeuib.ttf";
        let path = std::path::Path::new(&windows).join("Fonts").join(name);
        let font = std::fs::read(path).ok().map(FontVec::try_from_vec);
        if !matches!(font, Some(Ok(_))) {
            log::error!("cannot load the font {name}");
        }
        font?.ok()
    };
    FONT.get_or_init(load).as_ref()
}

/// Coverage values of a line of text, with free space around it.
struct Mask {
    width: i32,
    height: i32,
    margin: i32,
    /// From the top of the mask to the line the letters stand on.
    baseline: i32,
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
            baseline: font.ascent().round() as i32 + margin,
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

    /// The outer edge of the letters, `radius` pixels wide.
    fn rim(&self, radius: f32) -> Self {
        let outside = Self {
            values: self.values.iter().map(|v| 1.0 - v).collect(),
            ..*self
        };
        let mut rim = outside.grown(radius);
        for (value, own) in rim.values.iter_mut().zip(&self.values) {
            *value *= own;
        }
        rim
    }

    /// Every value with its place on the display.
    fn points(&self, left: i32, top: i32) -> impl Iterator<Item = (i32, i32, f32)> {
        self.values.iter().enumerate().map(move |(index, value)| {
            let (x, y) = (index as i32 % self.width, index as i32 / self.width);
            (left + x, top + y, *value)
        })
    }
}

/// The free area of one section.
struct Area {
    layout: Layout,
    index: usize,
    round: bool,
    width: f32,
    height: f32,
    padding: f32,
}

impl Area {
    fn contains(&self, x: f32, y: f32) -> bool {
        let (index, distance) = self.layout.locate(x, y, self.width, self.height);
        let edge = if self.round {
            self.width / 2.0 - (x - self.width / 2.0).hypot(y - self.height / 2.0)
        } else {
            x.min(y).min(self.width - x).min(self.height - y)
        };
        index == self.index && distance >= self.padding && edge >= self.padding
    }

    /// Whether a block fits around a point. All areas are convex, so checking its
    /// outline is enough.
    fn fits(&self, block: &Block, size: f32, x: f32, y: f32) -> bool {
        let (w, h) = (block.width * size / 2.0, block.height * size / 2.0);
        if block.round {
            return (0..16).all(|i| {
                let (sin, cos) = (i as f32 * std::f32::consts::TAU / 16.0).sin_cos();
                self.contains(x + w * cos, y + h * sin)
            });
        }
        [(-w, -h), (w, -h), (-w, h), (w, h)]
            .iter()
            .all(|(dx, dy)| self.contains(x + dx, y + dy))
    }

    /// Evenly spread points that belong to the area.
    fn points(&self) -> impl Iterator<Item = (f32, f32)> {
        const STEPS: usize = 48;
        (0..=STEPS * STEPS + 2 * STEPS)
            .map(|i| {
                let at = |i: usize| i as f32 / STEPS as f32;
                (
                    at(i % (STEPS + 1)) * self.width,
                    at(i / (STEPS + 1)) * self.height,
                )
            })
            .filter(|(x, y)| self.contains(*x, *y))
    }

    fn largest(&self, block: &Block) -> f32 {
        let mut best = 0.0;
        for (x, y) in self.points() {
            if !self.fits(block, best + 0.5, x, y) {
                continue;
            }
            let (mut low, mut high) = (best + 0.5, self.height.max(self.width));
            while high - low > 0.25 {
                let middle = f32::midpoint(low, high);
                if self.fits(block, middle, x, y) {
                    low = middle;
                } else {
                    high = middle;
                }
            }
            best = low;
        }
        best
    }

    /// The place closest to the middle of the area where the block fits.
    fn place(&self, block: &Block, size: f32) -> Option<(f32, f32)> {
        let (mut sum, mut count) = ((0.0, 0.0), 0.0);
        for (x, y) in self.points() {
            sum = (sum.0 + x, sum.1 + y);
            count += 1.0;
        }
        let middle = (sum.0 / count, sum.1 / count);
        if self.fits(block, size, middle.0, middle.1) {
            return Some(middle);
        }
        let away = |(x, y): &(f32, f32)| (x - middle.0).hypot(y - middle.1);
        self.points()
            .filter(|(x, y)| self.fits(block, size, *x, *y))
            .min_by(|a, b| away(a).total_cmp(&away(b)))
    }
}

// Sizes as parts of the font size of the number.
const LABEL: f32 = 0.42;
const SIDE_LABEL: f32 = 0.6;
const UNIT: f32 = 0.5;
/// Height of digits and capital letters.
const CAPITAL: f32 = 0.72;
const GAP: f32 = 0.2;
const BAR: f32 = 0.16;
const BAR_WIDTH: f32 = 2.4;
const RING: f32 = 0.2;
/// Smallest useful font size in pixels.
const READABLE: f32 = 20.0;

/// A name with its number, measured with the font size 1. The space is reserved for the
/// widest usual number, so nothing jumps when the value changes.
struct Block {
    /// The name stands left of the number instead of above it.
    side: bool,
    bar: bool,
    round: bool,
    width: f32,
    height: f32,
}

impl Block {
    fn new(font: &FontVec, sensor: Sensor, style: Style, side: bool) -> Self {
        let (label, widest, ..) = traits(sensor);
        // Without a known scale there is nothing to fill.
        let scale = sensor != Sensor::GpuPower;
        let number = text_width(font, widest) + text_width(font, sensor.unit().trim()) * UNIT;
        let mut block = Self {
            side,
            bar: style == Style::Bar && scale,
            round: style == Style::Ring && scale,
            width: number.max(text_width(font, label) * LABEL),
            height: CAPITAL * (1.0 + LABEL) + GAP,
        };
        if side {
            block.width = number + GAP + text_width(font, label) * SIDE_LABEL;
            block.height = CAPITAL;
        }
        if block.bar {
            block.width = block.width.max(BAR_WIDTH);
            block.height += GAP + BAR;
        }
        if block.round {
            let side = block.width.hypot(block.height) + 2.0 * RING;
            (block.width, block.height) = (side, side);
        }
        block
    }
}

/// Width of a text with the font size 1.
fn text_width(font: &FontVec, text: &str) -> f32 {
    let em = font.units_per_em().unwrap_or(1000.0);
    text.chars()
        .map(|c| font.h_advance_unscaled(font.glyph_id(c)) / em)
        .sum()
}

/// The values while they are drawn, without what is behind them.
struct Ink {
    pixels: RgbaImage,
    /// Where the picture shows through as frosted glass; `None` for solid values.
    glass: Option<GrayImage>,
}

impl Ink {
    /// How much of the color covers the glass.
    const TINT: f32 = 0.6;

    fn new((width, height): (u32, u32), material: Material) -> Self {
        Self {
            pixels: RgbaImage::new(width, height),
            glass: (material == Material::Acrylic).then(|| GrayImage::new(width, height)),
        }
    }

    fn fill(&mut self, x: i32, y: i32, color: [u8; 3], coverage: f32) {
        let Some(glass) = &mut self.glass else {
            put(&mut self.pixels, x, y, color, coverage);
            return;
        };
        // Frosted glass scatters light, so it is brighter than its color.
        let bright = color.map(|c| c / 5 * 4 + 51);
        put(&mut self.pixels, x, y, bright, coverage * Self::TINT);
        if x >= 0
            && y >= 0
            && let Some(Luma([value])) = glass.get_pixel_mut_checked(x as u32, y as u32)
        {
            *value = (*value).max((coverage * 255.0) as u8);
        }
    }

    /// Writes with a dark outline, so the text stays readable on any picture.
    fn write(
        &mut self,
        font: &FontVec,
        text: &str,
        size: f32,
        left: f32,
        baseline: f32,
        color: [u8; 3],
    ) {
        if text.is_empty() {
            return;
        }
        let outline = (size / 18.0).max(1.0);
        let mask = Mask::new(font, size, text, outline.ceil() as i32 + 1);
        let left = left.round() as i32 - mask.margin;
        let top = baseline.round() as i32 - mask.baseline;
        let grown = mask.grown(outline);
        if self.glass.is_none() {
            for (x, y, value) in grown.points(left, top) {
                put(&mut self.pixels, x, y, [0; 3], value * 0.85);
            }
            for (x, y, value) in mask.points(left, top) {
                self.fill(x, y, color, value);
            }
            return;
        }
        // The outline must not darken the glass, so it stays outside the letters.
        for ((x, y, value), own) in grown.points(left, top).zip(&mask.values) {
            put(&mut self.pixels, x, y, [0; 3], value * (1.0 - own) * 0.5);
        }
        for (x, y, value) in mask.points(left, top) {
            self.fill(x, y, color, value);
        }
        let light = color.map(|c| c / 2 + 128);
        for (x, y, value) in mask.rim((size / 40.0).max(0.6)).points(left, top) {
            put(&mut self.pixels, x, y, light, value * 0.6);
        }
    }

    /// Paints a dark track and its filled part. `shape` returns the distances of a
    /// point to both; negative means inside.
    fn gauge(&mut self, color: [u8; 3], filled: bool, shape: impl Fn(f32, f32) -> (f32, f32)) {
        for y in 0..self.pixels.height() as i32 {
            for x in 0..self.pixels.width() as i32 {
                let (track, fill) = shape(x as f32 + 0.5, y as f32 + 0.5);
                let fill = if filled {
                    (0.5 - fill).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                // Glass has no track behind it.
                let behind = if self.glass.is_some() {
                    1.0 - fill
                } else {
                    1.0
                };
                let (edge, inside) = ((1.5 - track).clamp(0.0, 1.0), (0.5 - track).clamp(0.0, 1.0));
                put(&mut self.pixels, x, y, [0; 3], edge * 0.6 * behind);
                put(&mut self.pixels, x, y, [255; 3], inside * 0.2 * behind);
                if fill > 0.0 {
                    self.fill(x, y, color, fill);
                }
            }
        }
    }

    /// Puts the values over their background and returns where the picture is blurred.
    fn finish(self, canvas: &mut RgbaImage, opacity: f32) -> Option<GrayImage> {
        for (x, y, pixel) in self.pixels.enumerate_pixels() {
            let [r, g, b, alpha] = pixel.0;
            let cover = f32::from(alpha) / 255.0 * opacity;
            put(canvas, x as i32, y as i32, [r, g, b], cover);
        }
        self.glass.map(|mut glass| {
            for Luma([value]) in glass.pixels_mut() {
                *value = (f32::from(*value) * opacity) as u8;
            }
            glass
        })
    }
}

/// Draws everything, and returns also where the picture is blurred.
fn draw(
    dimensions: (u32, u32),
    shape: DisplayShape,
    overlay: &Overlay,
    readings: &[Reading],
) -> (RgbaImage, Option<GrayImage>) {
    let mut canvas = RgbaImage::new(dimensions.0, dimensions.1);
    let Some(font) = font() else {
        return (canvas, None);
    };
    let (width, height) = (dimensions.0 as f32, dimensions.1 as f32);
    let used: Vec<_> = overlay
        .used()
        .map(|(index, sensor, color)| {
            let area = Area {
                layout: overlay.layout,
                index,
                round: shape == DisplayShape::Circle,
                width,
                height,
                padding: width.min(height) * 0.04,
            };
            (area, sensor, color)
        })
        .collect();

    let mut style = overlay.style;
    let (largest, blocks) = loop {
        let above = arrange(font, &used, style, false);
        let beside = arrange(font, &used, style, true);
        let best = match style != Style::Ring && beside.0 > above.0 {
            true => beside,
            false => above,
        };
        // In narrow sections a simpler style leaves more space for the number.
        style = match style {
            Style::Ring if best.0 < READABLE => Style::Bar,
            Style::Bar if best.0 < READABLE => Style::Number,
            _ => break best,
        };
    };
    let size = (largest * f32::from(overlay.size.clamp(20, 100)) / 100.0)
        .max(6.0)
        .min(largest);

    if overlay.backing == Backing::Clear {
        divide(&mut canvas, overlay.layout);
    } else {
        let opacity = f32::from(overlay.backing_opacity.min(100)) / 100.0;
        for y in 0..dimensions.1 {
            for x in 0..dimensions.0 {
                let cover = backed(overlay, dimensions, x, y) * opacity;
                put(
                    &mut canvas,
                    x as i32,
                    y as i32,
                    overlay.backing_color,
                    cover,
                );
            }
        }
    }
    let mut ink = Ink::new(dimensions, overlay.material);
    for (((area, sensor, color), block), reading) in used.iter().zip(&blocks).zip(readings) {
        if let Some(middle) = area.place(block, size) {
            draw_block(
                &mut ink,
                font,
                block,
                size,
                middle,
                (*sensor, *color),
                reading,
            );
        }
    }
    let glass = ink.finish(&mut canvas, f32::from(overlay.opacity.min(100)) / 100.0);
    (canvas, glass)
}

/// Measures all sections in one arrangement. They share one size, and also the size of
/// their gauges, so the display looks even.
fn arrange(
    font: &FontVec,
    used: &[(Area, Sensor, [u8; 3])],
    style: Style,
    side: bool,
) -> (f32, Vec<Block>) {
    let mut blocks: Vec<_> = used
        .iter()
        .map(|(_, sensor, _)| Block::new(font, *sensor, style, side))
        .collect();
    let gauge = |b: &Block| if b.bar || b.round { b.width } else { 0.0 };
    let widest = blocks.iter().map(gauge).fold(0.0, f32::max);
    for block in &mut blocks {
        if block.bar || block.round {
            block.width = widest;
        }
        if block.round {
            block.height = widest;
        }
    }
    let sizes = used.iter().zip(&blocks).map(|((a, ..), b)| a.largest(b));
    (sizes.fold(f32::MAX, f32::min), blocks)
}

/// Thin lines between the sections.
fn divide(canvas: &mut RgbaImage, layout: Layout) {
    let (width, height) = canvas.dimensions();
    let thickness = (width.min(height) as f32 / 320.0).max(0.5);
    for (x, y, pixel) in canvas.enumerate_pixels_mut() {
        let (_, distance) =
            layout.locate(x as f32 + 0.5, y as f32 + 0.5, width as f32, height as f32);
        let coverage = (thickness + 0.5 - distance).clamp(0.0, 1.0);
        if coverage > 0.0 {
            *pixel = Rgba([255, 255, 255, (coverage * 110.0) as u8]);
        }
    }
}

fn draw_block(
    ink: &mut Ink,
    font: &FontVec,
    block: &Block,
    size: f32,
    (x, y): (f32, f32),
    (sensor, color): (Sensor, [u8; 3]),
    reading: &Reading,
) {
    const WHITE: [u8; 3] = [255; 3];
    let part = reading.percent.map_or(0.0, |p| f32::from(p) / 100.0);
    let (label, ..) = traits(sensor);
    let unit = if reading.number == "N/A" {
        ""
    } else {
        sensor.unit().trim()
    };
    let number = text_width(font, &reading.number) * size;
    let value = number + text_width(font, unit) * UNIT * size;

    // Heights of the text alone.
    let mut text = CAPITAL * size;
    if !block.side {
        text += (CAPITAL * LABEL + GAP) * size;
    }
    let bar = if block.bar { (GAP + BAR) * size } else { 0.0 };
    let top = y - (text + bar) / 2.0;
    let baseline = top + text;
    let left = if block.side {
        let label_width = text_width(font, label) * SIDE_LABEL * size;
        let left = x - (label_width + GAP * size + value) / 2.0;
        ink.write(font, label, SIDE_LABEL * size, left, baseline, WHITE);
        left + label_width + GAP * size
    } else {
        let label_width = text_width(font, label) * LABEL * size;
        let line = top + CAPITAL * LABEL * size;
        ink.write(
            font,
            label,
            LABEL * size,
            x - label_width / 2.0,
            line,
            WHITE,
        );
        x - value / 2.0
    };
    ink.write(font, &reading.number, size, left, baseline, color);
    ink.write(font, unit, UNIT * size, left + number, baseline, color);

    if block.bar {
        let half = BAR * size / 2.0;
        let line = baseline + GAP * size + half;
        let reach = block.width * size / 2.0 - half;
        // Distance to a line with round ends.
        let distance = |px: f32, py: f32, from: f32, to: f32| {
            (px - px.clamp(from, to)).hypot(py - line) - half
        };
        let end = x - reach + 2.0 * reach * part;
        ink.gauge(color, part > 0.0, |px, py| {
            (
                distance(px, py, x - reach, x + reach),
                distance(px, py, x - reach, end),
            )
        });
    }
    if block.round {
        // Three quarters of a circle, open at the bottom.
        const HALF: f32 = std::f32::consts::PI * 0.75;
        let thickness = RING * size / 4.0;
        let radius = block.width * size / 2.0 - thickness;
        let arc = |px: f32, py: f32, to: f32| {
            let (dx, dy) = (px - x, py - y);
            // 0 points up, positive is clockwise.
            let angle = dx.atan2(-dy).clamp(-HALF, to);
            let (sin, cos) = angle.sin_cos();
            // Beyond an end, the nearer end counts.
            let near = |a: f32| (dx - radius * a.sin()).hypot(dy + radius * a.cos());
            let direct = (dx - radius * sin).hypot(dy + radius * cos);
            direct.min(near(-HALF)).min(near(to)) - thickness
        };
        ink.gauge(color, part > 0.0, |px, py| {
            (arc(px, py, HALF), arc(px, py, HALF * (2.0 * part - 1.0)))
        });
    }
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
    use image::Rgb;

    const LAYOUTS: [Layout; 11] = [
        Layout::Whole,
        Layout::Rows2,
        Layout::Rows3,
        Layout::Rows4,
        Layout::Columns2,
        Layout::Columns3,
        Layout::Columns4,
        Layout::Grid,
        Layout::DiagonalUp,
        Layout::DiagonalDown,
        Layout::Cross,
    ];
    const DISPLAYS: [(u32, u32, DisplayShape); 3] = [
        (480, 480, DisplayShape::Circle),
        (480, 128, DisplayShape::Rectangle),
        (128, 480, DisplayShape::Rectangle),
    ];

    fn overlay(layout: Layout, style: Style) -> Overlay {
        let section = |sensor, color| Section {
            sensor: Some(sensor),
            color,
        };
        Overlay {
            layout,
            style,
            size: 100,
            sections: vec![
                section(Sensor::GpuTemperature, [255, 0, 0]),
                section(Sensor::CpuLoad, [0, 255, 0]),
                section(Sensor::MemoryUsed, [0, 0, 255]),
                section(Sensor::CoolantTemperature, [255, 255, 0]),
            ],
            ..Overlay::default()
        }
    }

    fn readings(overlay: &Overlay) -> Vec<Reading> {
        let reading = |(_, sensor, _)| Reading {
            number: traits(sensor).1.replace('0', "8"),
            percent: Some(60),
        };
        overlay.used().map(reading).collect()
    }

    #[test]
    fn every_value_stays_in_its_section() {
        for (width, height, shape) in DISPLAYS {
            for layout in LAYOUTS {
                // Too narrow to read; the page does not offer these.
                if width < 200 && matches!(layout, Layout::Columns3 | Layout::Columns4) {
                    continue;
                }
                for style in [Style::Number, Style::Bar, Style::Ring] {
                    let all = overlay(layout, style);
                    for index in 0..layout.sections() {
                        let mut one = all.clone();
                        for (i, section) in one.sections.iter_mut().enumerate() {
                            section.sensor = section.sensor.filter(|_| i == index);
                        }
                        let (canvas, _) = draw((width, height), shape, &one, &readings(&one));
                        let color = one.sections[index].color;
                        let mut seen = 0;
                        for (x, y, p) in canvas.enumerate_pixels() {
                            if p[3] < 255 || p.0[..3] != color {
                                continue;
                            }
                            seen += 1;
                            let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
                            let (w, h) = (width as f32, height as f32);
                            let place = layout.locate(x, y, w, h).0;
                            assert_eq!(place, index, "{layout:?} {style:?} {width}x{height}");
                            if shape == DisplayShape::Circle {
                                assert!((x - w / 2.0).hypot(y - h / 2.0) < w / 2.0);
                            }
                        }
                        assert!(seen > 20, "{layout:?} {style:?} {width}x{height} {index}");
                    }
                }
            }
        }
    }

    #[test]
    fn size_changes_the_text() {
        let count = |size| {
            let mut o = overlay(Layout::Whole, Style::Number);
            o.size = size;
            let (canvas, _) = draw((480, 480), DisplayShape::Circle, &o, &readings(&o));
            canvas.pixels().filter(|p| p[3] > 200).count()
        };
        assert!(count(100) > 3 * count(50));
    }

    #[test]
    fn layer_redraws_only_on_change_and_follows_the_mounting() {
        let sensors = Sensors::start().unwrap();
        let mut layer = Layer::default();
        assert!(layer.is_empty());
        let mut o = overlay(Layout::Rows2, Style::Number);
        o.sections[0].sensor = Some(Sensor::CoolantTemperature);
        o.sections[1].sensor = None;
        layer.set(o);
        let update = |layer: &mut Layer| {
            layer.update(&sensors, (480, 480), DisplayShape::Circle, Rotation::R180);
            layer.version()
        };
        let version = update(&mut layer);
        assert_eq!(update(&mut layer), version);
        sensors.publish(Sensor::CoolantTemperature, 31.0);
        assert_ne!(update(&mut layer), version);
        // The upper section for the viewer is the lower half of the hardware.
        let mut picture = RgbImage::new(480, 480);
        layer.blend_onto(&mut picture);
        let red = |rows: std::ops::Range<u32>| {
            rows.flat_map(|y| (0..480).map(move |x| (x, y)))
                .any(|(x, y)| picture.get_pixel(x, y).0 == [255, 0, 0])
        };
        assert!(red(245..480) && !red(0..235));
    }

    #[test]
    fn backgrounds_cover_their_sections_only() {
        let sensors = Sensors::start().unwrap();
        let show = |backing, opacity| {
            let mut layer = Layer::default();
            let mut o = overlay(Layout::Rows2, Style::Number);
            o.sections[0].sensor = None;
            (o.backing, o.backing_color, o.backing_opacity) = (backing, [200, 0, 0], opacity);
            layer.set(o);
            layer.update(&sensors, (480, 480), DisplayShape::Circle, Rotation::R0);
            let mut picture = RgbImage::from_pixel(480, 480, Rgb([255; 3]));
            layer.blend_onto(&mut picture);
            assert_eq!(picture.get_pixel(101, 100).0, [255; 3], "{backing:?}");
            picture.get_pixel(101, 460).0
        };
        assert_eq!(show(Backing::Clear, 100), [255; 3]);
        assert_eq!(show(Backing::Color, 100), [200, 0, 0]);
        assert_eq!(show(Backing::Color, 0), [255; 3]);
    }

    /// Fine stripes, which turn grey when blurred.
    fn stripes() -> RgbImage {
        RgbImage::from_fn(480, 480, |x, _| Rgb([(x % 2 * 255) as u8; 3]))
    }

    fn on_stripes(material: Material, opacity: u8) -> RgbImage {
        let mut o = overlay(Layout::Whole, Style::Bar);
        (o.material, o.opacity) = (material, opacity);
        o.sections[0].color = [255, 0, 0];
        let (pixels, glass) = draw((480, 480), DisplayShape::Circle, &o, &readings(&o));
        let mut picture = stripes();
        let layer = Layer {
            pixels: Some(pixels),
            glass,
            ..Layer::default()
        };
        layer.blend_onto(&mut picture);
        picture
    }

    #[test]
    fn acrylic_values_blur_only_what_is_behind_them() {
        let picture = on_stripes(Material::Acrylic, 100);
        let (mut glass, mut same) = (0, 0);
        for (p, old) in picture.pixels().zip(stripes().pixels()) {
            // The red tint over the grey of the blurred stripes.
            glass += usize::from((198..=210).contains(&p[0]) && (76..=88).contains(&p[1]));
            same += usize::from(p == old);
        }
        assert!(glass > 3000, "{glass}");
        assert!(same > 480 * 480 / 2, "{same}");
    }

    #[test]
    fn values_can_be_transparent() {
        for material in [Material::Solid, Material::Acrylic] {
            assert_eq!(on_stripes(material, 0), stripes(), "{material:?}");
        }
        let half = on_stripes(Material::Solid, 50);
        // Red over the black and the white stripes, half of it.
        for color in [[128, 0, 0], [255, 127, 127]] {
            let close = |p: &&Rgb<u8>| p.0.iter().zip(color).all(|(a, b)| a.abs_diff(b) <= 1);
            assert!(half.pixels().filter(close).count() > 1000, "{color:?}");
        }
    }

    #[test]
    fn blurring_keeps_even_areas() {
        for (width, height) in [(480, 480), (480, 128), (130, 61), (3, 3)] {
            let color = Rgb([255, 90, 7]);
            let mut picture = RgbImage::from_pixel(width, height, color);
            blur(
                &mut picture,
                &GrayImage::from_pixel(width, height, Luma([255])),
            );
            assert!(picture.pixels().all(|p| *p == color), "{width}x{height}");
        }
    }

    /// Writes all arrangements to a folder, to look at them:
    /// `OMNI_LCD_SAMPLES=folder cargo test samples -- --ignored`
    #[test]
    #[ignore = "writes pictures"]
    fn samples() {
        let folder = std::path::PathBuf::from(std::env::var_os("OMNI_LCD_SAMPLES").unwrap());
        for (width, height, shape) in DISPLAYS {
            for style in [Style::Number, Style::Bar, Style::Ring] {
                let mut sheet =
                    RgbImage::from_pixel((width + 8) * 4, (height + 8) * 3, Rgb([60; 3]));
                for (i, layout) in LAYOUTS.into_iter().enumerate() {
                    let mut o = overlay(layout, style);
                    o.size = 85;
                    if i % 2 == 1 {
                        o.material = Material::Acrylic;
                    }
                    let (canvas, glass) = draw((width, height), shape, &o, &readings(&o));
                    let mut picture = RgbImage::from_fn(width, height, |x, y| {
                        let check = (x / 24 + y / 24) % 2 == 0;
                        Rgb(if check { [70, 40, 90] } else { [30, 150, 170] })
                    });
                    Layer {
                        pixels: Some(canvas),
                        glass,
                        ..Layer::default()
                    }
                    .blend_onto(&mut picture);
                    let (x, y) = (i as u32 % 4 * (width + 8), i as u32 / 4 * (height + 8));
                    image::imageops::replace(&mut sheet, &picture, x.into(), y.into());
                }
                sheet
                    .save(folder.join(format!("{width}x{height}-{style:?}.png")))
                    .unwrap();
            }
        }
    }
}
