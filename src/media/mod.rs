//! Turns media files into display-ready JPEG frames.

pub mod transform;

use std::fs::File;
use std::io::{BufReader, Cursor};
use std::path::{Path, PathBuf};
use std::time::Duration;

use image::codecs::gif::GifDecoder;
use image::codecs::webp::WebPDecoder;
use image::{
    AnimationDecoder, DynamicImage, Frames, ImageDecoder, ImageFormat, ImageReader, Limits,
    RgbImage, RgbaImage,
};

use crate::devices::{DisplayCapabilities, EncodedFrame};
use crate::encoder;
use transform::{Rotation, Scaling, Transform};

/// Default limit for the encoded frames kept in memory per display.
pub const DEFAULT_CACHE_BYTES: usize = 16 * 1024 * 1024;

/// Decoder memory limit, so a hostile or huge file cannot exhaust memory.
const MAX_DECODER_BYTES: u64 = 256 * 1024 * 1024;

/// Browsers play GIF delays of 0-10 ms at 100 ms; files rely on it.
const FALLBACK_DELAY: Duration = Duration::from_millis(100);

#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    #[error("cannot read the file: {0}")]
    Io(#[from] std::io::Error),
    #[error("cannot decode the file: {0}")]
    Decode(#[from] image::ImageError),
    #[error("cannot encode a frame: {0}")]
    Encode(#[from] jpeg_encoder::EncodingError),
    #[error("unsupported file type; use PNG, JPEG, BMP, GIF or WebP")]
    Unsupported,
    #[error("the file contains no pictures")]
    Empty,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderOptions {
    /// How the picture must be turned so that it looks upright on a display that
    /// is mounted sideways or upside down.
    pub orientation: Rotation,
    pub transform: Transform,
    pub quality: u8,
    pub cache_bytes: usize,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            orientation: Rotation::default(),
            transform: Transform::default(),
            quality: 85,
            cache_bytes: DEFAULT_CACHE_BYTES,
        }
    }
}

#[derive(Debug, Clone)]
pub struct MediaFrame {
    /// `None` when the caller did not want this frame and no work was done for it.
    pub image: Option<EncodedFrame>,
    pub delay: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cache {
    /// First pass: every frame is encoded and kept.
    Filling,
    /// All frames are in memory; the file is no longer needed.
    Complete,
    /// Over the memory limit: decode again on every pass.
    Off,
}

/// Reads one file frame by frame. The first pass decodes while playing; later
/// passes reuse the encoded frames if they fit in the memory limit.
pub struct MediaReader {
    path: Option<PathBuf>,
    options: RenderOptions,
    capabilities: DisplayCapabilities,
    decoder: Option<Frames<'static>>,
    cache: Cache,
    frames: Vec<(EncodedFrame, Duration)>,
    cached_bytes: usize,
    /// Index of the next frame in the current pass.
    next: usize,
}

impl MediaReader {
    /// Without a file there is a single frame in the background colour.
    pub fn open(
        path: Option<&Path>,
        options: RenderOptions,
        capabilities: DisplayCapabilities,
    ) -> Result<Self, MediaError> {
        let mut reader = Self {
            path: path.map(Path::to_owned),
            options,
            capabilities,
            decoder: None,
            cache: Cache::Filling,
            frames: Vec::new(),
            cached_bytes: 0,
            next: 0,
        };
        match open_source(path)? {
            Source::Animation(frames) => reader.decoder = Some(frames),
            Source::Still(picture) => {
                let frame = reader.encode(&picture)?;
                reader.cached_bytes = frame.jpeg.len();
                reader.frames.push((frame, FALLBACK_DELAY));
                reader.cache = Cache::Complete;
            }
        }
        Ok(reader)
    }

    /// The next frame of this pass, or `None` at its end. `wanted` gets the
    /// frame's delay; returning `false` allows skipping the scaling and encoding.
    pub fn next_frame(
        &mut self,
        wanted: impl FnOnce(Duration) -> bool,
    ) -> Result<Option<MediaFrame>, MediaError> {
        if self.cache == Cache::Complete {
            let frame = self.frames.get(self.next).map(|(image, delay)| MediaFrame {
                image: Some(image.clone()),
                delay: *delay,
            });
            self.next += usize::from(frame.is_some());
            return Ok(frame);
        }
        let decoded = match self.decoder.as_mut().and_then(Iterator::next) {
            Some(Ok(frame)) => frame,
            // Truncated files are common; play what is there.
            Some(Err(_)) if self.next > 0 => return Ok(self.end_pass()),
            Some(Err(e)) => return Err(e.into()),
            None if self.next == 0 => return Err(MediaError::Empty),
            None => return Ok(self.end_pass()),
        };
        let (numerator, denominator) = decoded.delay().numer_denom_ms();
        let mut delay =
            Duration::from_secs_f64(f64::from(numerator) / f64::from(denominator.max(1)) / 1e3);
        if delay <= Duration::from_millis(10) {
            delay = FALLBACK_DELAY;
        }
        self.next += 1;
        if self.cache == Cache::Off && !wanted(delay) {
            return Ok(Some(MediaFrame { image: None, delay }));
        }

        let mut image = self.encode(decoded.buffer())?;
        if self.cache == Cache::Filling {
            // Identical neighbours share one buffer.
            match self.frames.last() {
                Some((last, _)) if last.jpeg == image.jpeg => image = last.clone(),
                _ => self.cached_bytes += image.jpeg.len(),
            }
            if self.cached_bytes > self.options.cache_bytes {
                self.cache = Cache::Off;
                self.frames = Vec::new();
                self.cached_bytes = 0;
            } else {
                self.frames.push((image.clone(), delay));
            }
        }
        Ok(Some(MediaFrame {
            image: Some(image),
            delay,
        }))
    }

    /// Starts another pass.
    pub fn rewind(&mut self) -> Result<(), MediaError> {
        if self.cache != Cache::Complete {
            // An unfinished first pass starts over.
            self.frames.clear();
            self.cached_bytes = 0;
            self.decoder = match open_source(self.path.as_deref())? {
                Source::Animation(frames) => Some(frames),
                Source::Still(_) => return Err(MediaError::Unsupported),
            };
        }
        self.next = 0;
        Ok(())
    }

    /// Frames produced so far in this pass; the total once the pass has ended.
    pub fn position(&self) -> usize {
        self.next
    }

    pub fn cached_bytes(&self) -> usize {
        self.cached_bytes
    }

    pub fn fully_cached(&self) -> bool {
        self.cache == Cache::Complete
    }

    fn end_pass(&mut self) -> Option<MediaFrame> {
        self.decoder = None;
        if self.cache == Cache::Filling {
            self.cache = Cache::Complete;
            self.frames.shrink_to_fit();
        }
        None
    }

    fn encode(&self, picture: &RgbaImage) -> Result<EncodedFrame, MediaError> {
        let caps = &self.capabilities;
        let (width, height) = caps.visible_size(self.options.orientation);
        let upright = self.options.transform.apply(picture, width, height);
        let canvas = self.options.orientation.apply(upright);
        encode_within(&canvas, self.options.quality, caps.max_frame_bytes)
    }
}

/// Lowers the quality of very detailed pictures that exceed what the display
/// accepts.
pub fn encode_within(
    canvas: &RgbImage,
    quality: u8,
    max_bytes: usize,
) -> Result<EncodedFrame, MediaError> {
    let mut quality = quality.clamp(1, 100);
    loop {
        let jpeg = encoder::encode_jpeg(canvas, quality)?;
        if jpeg.len() <= max_bytes || quality <= 10 {
            return Ok(EncodedFrame { jpeg: jpeg.into() });
        }
        quality = quality.saturating_sub(10).max(10);
    }
}

/// Turns one picture from another program into a frame. It is always decoded and
/// encoded again, so damaged data never reaches the hardware.
pub fn encode_picture(
    bytes: &[u8],
    orientation: Rotation,
    caps: DisplayCapabilities,
) -> Result<EncodedFrame, MediaError> {
    const MAX_SIDE: u32 = 4096;
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    if !matches!(
        reader.format(),
        Some(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP)
    ) {
        return Err(MediaError::Unsupported);
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_DECODER_BYTES);
    reader.limits(limits);
    let picture = reader.decode()?.into_rgba8();
    let (width, height) = caps.visible_size(orientation);
    let transform = Transform {
        scaling: Scaling::Fill,
        ..Transform::default()
    };
    let canvas = orientation.apply(transform.apply(&picture, width, height));
    encode_within(&canvas, 85, caps.max_frame_bytes)
}

enum Source {
    Still(RgbaImage),
    Animation(Frames<'static>),
}

fn open_source(path: Option<&Path>) -> Result<Source, MediaError> {
    let Some(path) = path else {
        return Ok(Source::Still(RgbaImage::new(1, 1)));
    };
    let reader = ImageReader::open(path)?.with_guessed_format()?;
    let format = reader.format().ok_or(MediaError::Unsupported)?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_DECODER_BYTES);
    match format {
        ImageFormat::Gif => {
            let mut decoder = GifDecoder::new(reader.into_inner())?;
            decoder.set_limits(limits)?;
            Ok(Source::Animation(decoder.into_frames()))
        }
        ImageFormat::WebP => {
            let mut decoder = WebPDecoder::new(reader.into_inner())?;
            decoder.set_limits(limits)?;
            if decoder.has_animation() {
                Ok(Source::Animation(decoder.into_frames()))
            } else {
                still(decoder)
            }
        }
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Bmp => {
            let mut reader: ImageReader<BufReader<File>> = reader;
            reader.limits(limits);
            still(reader.into_decoder()?)
        }
        _ => Err(MediaError::Unsupported),
    }
}

/// Decodes a still picture and applies its EXIF orientation.
fn still(mut decoder: impl ImageDecoder) -> Result<Source, MediaError> {
    let orientation = decoder.orientation()?;
    let mut picture = DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(orientation);
    Ok(Source::Still(picture.into_rgba8()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::devices::DisplayShape;
    use gif::DisposalMethod;

    pub(crate) const CAPS: DisplayCapabilities = DisplayCapabilities {
        width: 32,
        height: 16,
        shape: DisplayShape::Rectangle,
        brightness: false,
        coolant: false,
        max_frame_bytes: 100_000,
    };

    /// A file removed when the test ends.
    pub(crate) struct TempFile(pub PathBuf);

    impl TempFile {
        pub(crate) fn new(name: &str, bytes: &[u8]) -> Self {
            let name = format!("omni-lcd-test-{}-{name}", std::process::id());
            let path = std::env::temp_dir().join(name);
            std::fs::write(&path, bytes).unwrap();
            Self(path)
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// Full-size frames of one palette index each, delays in 1/100 s.
    /// Palette: 0 red, 1 green, 2 blue, 3 transparent.
    pub(crate) fn gif(frames: &[(u8, u16)]) -> Vec<u8> {
        let frames: Vec<_> = frames
            .iter()
            .map(|&(color, delay)| (color, delay, (0, 32), DisposalMethod::Keep))
            .collect();
        gif_parts(&frames)
    }

    /// Like `gif`, with the horizontal range and the disposal method of each frame.
    fn gif_parts(frames: &[(u8, u16, (u16, u16), DisposalMethod)]) -> Vec<u8> {
        let palette = [255, 0, 0, 0, 255, 0, 0, 0, 255, 9, 9, 9];
        let mut out = Vec::new();
        let mut encoder = gif::Encoder::new(&mut out, 32, 16, &palette).unwrap();
        for &(color, delay, (left, width), dispose) in frames {
            encoder
                .write_frame(&gif::Frame {
                    delay,
                    dispose,
                    left,
                    width,
                    height: 16,
                    transparent: Some(3),
                    buffer: vec![color; usize::from(width) * 16].into(),
                    ..Default::default()
                })
                .unwrap();
        }
        drop(encoder);
        out
    }

    fn open(file: &TempFile, options: RenderOptions) -> MediaReader {
        MediaReader::open(Some(&file.0), options, CAPS).unwrap()
    }

    fn pass(reader: &mut MediaReader) -> Vec<MediaFrame> {
        std::iter::from_fn(|| reader.next_frame(|_| true).unwrap()).collect()
    }

    /// Dominant colour at the left and right edge: 'r', 'g', 'b' or '.'.
    fn colors(frame: &MediaFrame) -> String {
        let jpeg = &frame.image.as_ref().unwrap().jpeg;
        let picture = image::load_from_memory(jpeg).unwrap().to_rgb8();
        [4, 27]
            .map(|x| match picture.get_pixel(x, 8).0 {
                [200..=255, _, _] => 'r',
                [_, 200..=255, _] => 'g',
                [_, _, 200..=255] => 'b',
                _ => '.',
            })
            .iter()
            .collect()
    }

    #[test]
    fn delays_are_kept_and_tiny_ones_replaced() {
        let file = TempFile::new("delays.gif", &gif(&[(0, 5), (1, 0), (2, 1), (0, 2)]));
        let mut reader = open(&file, RenderOptions::default());
        let delays: Vec<_> = pass(&mut reader)
            .iter()
            .map(|f| f.delay.as_millis())
            .collect();
        assert_eq!(delays, [50, 100, 100, 20]);
    }

    #[test]
    fn disposal_and_transparency() {
        use DisposalMethod::{Background, Keep, Previous};
        let left = (0, 16);
        let right = (16, 16);
        let file = TempFile::new(
            "disposal.gif",
            &gif_parts(&[
                (0, 5, (0, 32), Keep),
                (1, 5, left, Previous),
                (2, 5, right, Background),
                (3, 5, (0, 32), Keep),
            ]),
        );
        let frames = pass(&mut open(&file, RenderOptions::default()));
        let seen: Vec<_> = frames.iter().map(colors).collect();
        assert_eq!(seen, ["rr", "gr", "rb", "r."]);
    }

    #[test]
    fn later_passes_need_no_file() {
        let bytes = gif(&[(0, 5), (0, 5), (1, 5)]);
        let file = TempFile::new("cached.gif", &bytes);
        let mut reader = open(&file, RenderOptions::default());
        let first = pass(&mut reader);
        assert!(reader.fully_cached());
        drop(file);
        reader.rewind().unwrap();
        let second = pass(&mut reader);
        assert_eq!((first.len(), second.len()), (3, 3));
        // Identical frames are stored once.
        let jpeg = |i: usize| &second[i].image.as_ref().unwrap().jpeg;
        assert!(std::sync::Arc::ptr_eq(jpeg(0), jpeg(1)));
        assert_eq!(reader.cached_bytes(), jpeg(0).len() + jpeg(2).len());
    }

    #[test]
    fn over_the_limit_nothing_is_kept_and_frames_can_be_skipped() {
        let file = TempFile::new("limit.gif", &gif(&[(0, 5), (1, 5), (2, 5)]));
        let options = RenderOptions {
            cache_bytes: 1,
            ..Default::default()
        };
        let mut reader = open(&file, options);
        assert_eq!(pass(&mut reader).len(), 3);
        assert!(!reader.fully_cached());
        assert_eq!(reader.cached_bytes(), 0);
        reader.rewind().unwrap();
        assert!(
            reader
                .next_frame(|_| false)
                .unwrap()
                .unwrap()
                .image
                .is_none()
        );
        // Skipped frames still take part in compositing.
        assert_eq!(colors(&reader.next_frame(|_| true).unwrap().unwrap()), "gg");
    }

    #[test]
    fn truncated_and_invalid_files() {
        let bytes = gif(&[(0, 5), (1, 5), (2, 5)]);
        let file = TempFile::new("truncated.gif", &bytes[..bytes.len() - 20]);
        let frames = pass(&mut open(&file, RenderOptions::default()));
        assert!((1..=3).contains(&frames.len()));
        for (name, bytes) in [("junk.gif", &b"not an image"[..]), ("empty.png", b"")] {
            let file = TempFile::new(name, bytes);
            assert!(MediaReader::open(Some(&file.0), RenderOptions::default(), CAPS).is_err());
        }
    }

    #[test]
    fn stills_have_one_frame_in_every_format() {
        for format in [
            ImageFormat::Png,
            ImageFormat::Jpeg,
            ImageFormat::Bmp,
            ImageFormat::WebP,
        ] {
            let picture = image::RgbImage::from_pixel(64, 32, image::Rgb([255, 0, 0]));
            let mut bytes = std::io::Cursor::new(Vec::new());
            picture.write_to(&mut bytes, format).unwrap();
            // The content decides, not the extension.
            let file = TempFile::new(&format!("{format:?}.bin"), bytes.get_ref());
            let mut reader = open(&file, RenderOptions::default());
            let frames = pass(&mut reader);
            assert_eq!(frames.len(), 1, "{format:?}");
            assert_eq!(colors(&frames[0]), "rr", "{format:?}");
        }
    }

    #[test]
    fn sideways_display_gets_a_portrait_picture_turned_to_its_native_size() {
        // Seen upright: red top half, green bottom half, on a 16x32 display.
        let picture = image::RgbImage::from_fn(16, 32, |_, y| {
            image::Rgb(if y < 16 { [255, 0, 0] } else { [0, 255, 0] })
        });
        let mut bytes = std::io::Cursor::new(Vec::new());
        picture.write_to(&mut bytes, ImageFormat::Png).unwrap();
        let file = TempFile::new("sideways.png", bytes.get_ref());
        for (orientation, expected) in [(Rotation::R90, "gr"), (Rotation::R270, "rg")] {
            let options = RenderOptions {
                orientation,
                ..Default::default()
            };
            let frame = &pass(&mut open(&file, options))[0];
            assert_eq!(colors(frame), expected);
        }
    }

    #[test]
    fn oversized_frames_get_a_lower_quality() {
        let noise = image::RgbImage::from_fn(32, 16, |x, y| {
            image::Rgb([(x * 97 + y * 31) as u8, (x * 53) as u8, (y * 211) as u8])
        });
        let mut bytes = std::io::Cursor::new(Vec::new());
        noise.write_to(&mut bytes, ImageFormat::Png).unwrap();
        let file = TempFile::new("noise.png", bytes.get_ref());
        let options = RenderOptions {
            quality: 100,
            ..Default::default()
        };
        let size = |max_frame_bytes| {
            let caps = DisplayCapabilities {
                max_frame_bytes,
                ..CAPS
            };
            let mut reader = MediaReader::open(Some(&file.0), options, caps).unwrap();
            pass(&mut reader)[0].image.as_ref().unwrap().jpeg.len()
        };
        let full = size(100_000);
        assert!(size(full - 1) < full);
    }
}
