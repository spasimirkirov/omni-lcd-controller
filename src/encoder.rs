//! JPEG encoding for the LCDs.

use image::RgbImage;
use jpeg_encoder::{ColorType, Encoder, EncodingError, SamplingFactor};

/// Baseline JPEG with 4:4:4 chroma; other subsampling is reported to corrupt
/// streamed pictures.
pub fn encode_jpeg(image: &RgbImage, quality: u8) -> Result<Vec<u8>, EncodingError> {
    let mut out = Vec::with_capacity(32 * 1024);
    let mut encoder = Encoder::new(&mut out, quality.clamp(1, 100));
    encoder.set_sampling_factor(SamplingFactor::R_4_4_4);
    encoder.encode(
        image.as_raw(),
        image.width() as u16,
        image.height() as u16,
        ColorType::Rgb,
    )?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_baseline_444_with_the_right_size() {
        let jpeg = encode_jpeg(&RgbImage::new(480, 128), 85).unwrap();
        assert!(jpeg.starts_with(&[0xFF, 0xD8]) && jpeg.ends_with(&[0xFF, 0xD9]));
        // SOF0: marker, length(2), precision, height(2), width(2), components, then
        // id/sampling/table for each component.
        let sof = jpeg.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
        assert_eq!(&jpeg[sof + 5..sof + 9], &[0, 128, 1, 224]);
        assert_eq!(jpeg[sof + 9], 3);
        for component in 0..3 {
            assert_eq!(jpeg[sof + 11 + component * 3], 0x11);
        }
    }
}
