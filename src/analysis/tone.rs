//! Brightness: how it is spread, and what is lost at both ends.

use super::Gray;
use image::RgbImage;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Tone {
    /// Counts for red, green, blue and brightness in 128 steps, scaled to at most 1000.
    pub hist: [Vec<u16>; 4],
    /// Share of pixels where all three colours are at the top: white without any detail.
    pub blown: f32,
    /// Share where at least one colour is at the top.
    pub clipped: f32,
    /// Share that is plain black.
    pub crushed: f32,
    /// Where most of the lost white and lost black is, 0..1.
    pub blown_at: (f32, f32),
    pub crushed_at: (f32, f32),
    pub mean: f32,
    /// Brightness below which 1, 5, 50, 95 and 99 % of the pixels lie, 0..255.
    pub p1: f32,
    pub p5: f32,
    pub p50: f32,
    pub p95: f32,
    pub p99: f32,
    /// 0 is clear air, 1 is thick mist: how far the darkest colour in each place is from black.
    pub haze: f32,
}

pub fn measure(img: &RgbImage, gray: &Gray, small: &RgbImage) -> Tone {
    let step = if img.width() as u64 * img.height() as u64 > 6_000_000 { 2 } else { 1 };
    let (w, h) = (gray.w, gray.h);
    let raw = img.as_raw();
    let mut count = [[0u32; 256]; 4];
    let mut n = 0u32;
    let mut clipped = 0u32;
    // Lost areas per ninth of the photo, to be able to say where they are.
    let (mut white, mut black) = ([0u32; 9], [0u32; 9]);
    for y in (0..h).step_by(step) {
        let row = &raw[y * w * 3..(y + 1) * w * 3];
        for x in (0..w).step_by(step) {
            let p = [row[x * 3], row[x * 3 + 1], row[x * 3 + 2]];
            for c in 0..3 {
                count[c][p[c] as usize] += 1;
            }
            count[3][gray.px[y * w + x] as usize] += 1;
            n += 1;
            let cell = y * 3 / h * 3 + x * 3 / w;
            let (lo, hi) = (p[0].min(p[1]).min(p[2]), p[0].max(p[1]).max(p[2]));
            if hi >= 254 {
                clipped += 1;
                if lo >= 252 {
                    white[cell] += 1;
                }
            }
            if hi <= 3 {
                black[cell] += 1;
            }
        }
    }
    let n = n.max(1) as f32;
    let at = |cells: &[u32; 9]| {
        let i = (0..9).max_by_key(|i| cells[*i]).unwrap_or(4);
        ((i % 3) as f32 / 3.0 + 1.0 / 6.0, (i / 3) as f32 / 3.0 + 1.0 / 6.0)
    };
    let below = |share: f32| {
        let mut sum = 0.0;
        count[3]
            .iter()
            .position(|c| {
                sum += *c as f32;
                sum >= share * n
            })
            .unwrap_or(255) as f32
    };
    let hist = std::array::from_fn(|c| {
        let pairs: Vec<u32> = count[c].as_chunks::<2>().0.iter().map(|p| p[0] + p[1]).collect();
        // The two ends are left out of the scale: a blown sky would flatten all the rest.
        let top = pairs[1..127].iter().max().copied().unwrap_or(1).max(1);
        pairs.iter().map(|v| (*v as u64 * 1000 / top as u64).min(1000) as u16).collect()
    });
    Tone {
        hist,
        blown: white.iter().sum::<u32>() as f32 / n,
        clipped: clipped as f32 / n,
        crushed: black.iter().sum::<u32>() as f32 / n,
        blown_at: at(&white),
        crushed_at: at(&black),
        mean: count[3].iter().enumerate().map(|(i, c)| i as f32 * *c as f32).sum::<f32>() / n,
        p1: below(0.01),
        p5: below(0.05),
        p50: below(0.50),
        p95: below(0.95),
        p99: below(0.99),
        haze: haze(small),
    }
}

/// Dark channel (He, Sun and Tang, 2009): in clear air almost every place holds something that
/// is dark in at least one colour. Mist lifts that floor.
fn haze(small: &RgbImage) -> f32 {
    const T: u32 = 12;
    let (w, h) = small.dimensions();
    let mut floors = Vec::new();
    for y0 in (0..h).step_by(T as usize) {
        for x0 in (0..w).step_by(T as usize) {
            let mut low = 255u8;
            for y in y0..(y0 + T).min(h) {
                for x in x0..(x0 + T).min(w) {
                    let p = small.get_pixel(x, y).0;
                    low = low.min(p[0]).min(p[1]).min(p[2]);
                }
            }
            floors.push(low as f32);
        }
    }
    super::percentile(&mut floors, 0.25) / 255.0
}
