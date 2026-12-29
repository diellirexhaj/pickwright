//! Small dark round spots in smooth areas, as dust on the sensor makes them.
//! One photo cannot tell dust from a bird: `pick::sensor_dust` compares the whole shoot.

use super::{Gray, gauss};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Spot {
    /// 0..1 in the photo as shown.
    pub x: f32,
    pub y: f32,
    /// How much darker than its surroundings, in levels.
    pub depth: f32,
}

pub fn find(g: &Gray) -> Vec<Spot> {
    const RING: isize = 13;
    let (w, h) = (g.w, g.h);
    if w < 300 || h < 300 {
        return vec![];
    }
    let src: Vec<f32> = g.px.iter().map(|p| *p as f32).collect();
    let (mut tmp, mut fine, mut wide) = (Vec::new(), Vec::new(), Vec::new());
    gauss(&src, w, h, 1.8, &mut tmp, &mut fine);
    gauss(&src, w, h, 6.0, &mut tmp, &mut wide);
    let mut found = Vec::new();
    let r = 2 * RING as usize + 3;
    for y in r..h - r {
        for x in r..w - r {
            let i = y * w + x;
            let d = wide[i] - fine[i];
            if d < 2.2 || wide[i] < 80.0 {
                continue;
            }
            let v = fine[i];
            if v > fine[i - 1] || v >= fine[i + 1] || v > fine[i - w] || v >= fine[i + w] {
                continue;
            }
            // All around it must be equally bright and smooth, and brighter than the spot.
            let ring = |far: f32| {
                let v: [f32; 16] = std::array::from_fn(|k| {
                    let a = k as f32 * std::f32::consts::TAU / 16.0;
                    let (dx, dy) = ((a.cos() * far).round() as isize, (a.sin() * far).round() as isize);
                    fine[((y as isize + dy) * w as isize + x as isize + dx) as usize]
                });
                let mean = v.iter().sum::<f32>() / 16.0;
                (mean, v.iter().map(|p| (p - mean).abs()).fold(0.0, f32::max))
            };
            let (mean, spread) = ring(RING as f32);
            let depth = mean - v;
            if depth < 4.0 || spread > 1.5 + depth * 0.22 {
                continue;
            }
            // A full stop has more print next to it. Dust shows in skies and walls.
            if [1.5, 2.0].iter().any(|k| ring(RING as f32 * k).1 > 3.0 + depth * 0.3) {
                continue;
            }
            found.push(Spot { x: x as f32 / w as f32, y: y as f32 / h as f32, depth });
            if found.len() > 40 {
                // That is a pattern, not dust.
                return vec![];
            }
        }
    }
    found
}
