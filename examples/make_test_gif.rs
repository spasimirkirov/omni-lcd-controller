//! Writes an animated GIF for playback tests:
//! `cargo run --release --example make_test_gif -- out.gif [width height frames delay_ms]`

use image::codecs::gif::{GifEncoder, Repeat};
use image::{Delay, DynamicImage, Frame};
use omni_lcd::patterns;

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let path = args.next().unwrap_or("test.gif".into());
    let mut number = |default: u32| args.next().map_or(Ok(default), |a| a.parse());
    let (width, height) = (number(480)?, number(480)?);
    let (frames, delay) = (number(60)?, number(40)?);

    let font = patterns::load_font();
    let mut encoder = GifEncoder::new_with_speed(std::fs::File::create(path)?, 20);
    encoder.set_repeat(Repeat::Infinite)?;
    for index in 0..u64::from(frames) {
        let picture = patterns::animation_frame(width, height, index, false, font.as_ref());
        encoder.encode_frame(Frame::from_parts(
            DynamicImage::from(picture).into_rgba8(),
            0,
            0,
            Delay::from_numer_denom_ms(delay, 1),
        ))?;
    }
    Ok(())
}
