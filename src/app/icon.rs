//! The application icon, drawn in code.

pub const SIZE: u32 = 64;

/// RGBA pixels: a dark tile with a cyan display ring and one lit pixel.
pub fn pixels() -> Vec<u8> {
    let mut out = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    let coverage = |distance: f32| (0.5 - distance).clamp(0.0, 1.0);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (px, py) = (x as f32 + 0.5 - 32.0, y as f32 + 0.5 - 32.0);
            let (qx, qy) = ((px.abs() - 18.0).max(0.0), (py.abs() - 18.0).max(0.0));
            let tile = coverage(qx.hypot(qy) - 13.0);
            let ring = coverage((px.hypot(py) - 20.0).abs() - 3.0);
            let dot = coverage(px.abs().max(py.abs()) - 7.0);
            let accent = ring.max(dot);
            for (dark, light) in [(24.0, 34.0), (27.0, 211.0), (33.0, 238.0)] {
                out.push((dark + (light - dark) * accent) as u8);
            }
            out.push((tile * 255.0) as u8);
        }
    }
    out
}
