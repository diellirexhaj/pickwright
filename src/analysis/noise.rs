//! Grain, measured where the photo is smooth.

use super::{Gray, percentile};
use image::RgbImage;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct Noise {
    /// Spread of the brightness at full size, in levels out of 255.
    pub luma: f32,
    /// Spread of the colour, measured at 1600 pixels, where blotches show.
    pub chroma: f32,
}

pub fn measure(gray: &Gray, medium: &RgbImage) -> Noise {
    let (w, h) = (medium.width() as usize, medium.height() as usize);
    let raw = medium.as_raw();
    let plane = |f: fn(f32, f32, f32) -> f32| -> Vec<u8> {
        raw.as_chunks::<3>()
            .0
            .iter()
            .map(|p| f(p[0] as f32, p[1] as f32, p[2] as f32).clamp(0.0, 255.0) as u8)
            .collect()
    };
    let cb = Gray { w, h, px: plane(|r, g, b| 128.0 - 0.169 * r - 0.331 * g + 0.5 * b) };
    let cr = Gray { w, h, px: plane(|r, g, b| 128.0 + 0.5 * r - 0.419 * g - 0.081 * b) };
    Noise { luma: spread(gray, true), chroma: spread(&cb, false).max(spread(&cr, false)) }
}

/// Immerkaer's method (1996): a filter that ignores edges and slopes and keeps only grain.
/// It is applied per part, and the smoothest parts decide, so that grass and hair do not count.
fn spread(g: &Gray, skip_clipped: bool) -> f32 {
    const T: usize = 24;
    if g.w < T + 2 || g.h < T + 2 {
        return 0.0;
    }
    // A few thousand parts are plenty, also in a photo of 60 megapixels.
    let step = ((g.w * g.h) as f32 / 4000.0).sqrt().max(T as f32) as usize;
    let mut found = Vec::new();
    for y0 in (1..g.h - T - 1).step_by(step) {
        for x0 in (1..g.w - T - 1).step_by(step) {
            let (mut sum, mut grain) = (0u32, 0u32);
            for y in y0..y0 + T {
                let row = |dy: usize| &g.px[(y + dy - 1) * g.w + x0 - 1..(y + dy - 1) * g.w + x0 + T + 1];
                let (a, b, c) = (row(0), row(1), row(2));
                for x in 1..=T {
                    let v = |r: &[u8], i: usize| r[i] as i32;
                    let n = v(a, x - 1) - 2 * v(a, x) + v(a, x + 1) - 2 * v(b, x - 1) + 4 * v(b, x)
                        - 2 * v(b, x + 1)
                        + v(c, x - 1)
                        - 2 * v(c, x)
                        + v(c, x + 1);
                    grain += n.unsigned_abs();
                    sum += b[x] as u32;
                }
            }
            let count = (T * T) as f32;
            let mean = sum as f32 / count;
            if skip_clipped && !(12.0..=242.0).contains(&mean) {
                continue;
            }
            found.push(grain as f32 / count * (std::f32::consts::FRAC_PI_2).sqrt() / 6.0);
        }
    }
    percentile(&mut found, 0.2)
}
