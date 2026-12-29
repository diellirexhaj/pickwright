//! Finds a crooked horizon or crooked walls.

use super::Gray;
use serde::{Deserialize, Serialize};

const REACH: f32 = 10.0;
const STEP: f32 = 0.2;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Tilt {
    /// Turn the photo by this many degrees, clockwise, to make it straight.
    pub degrees: f32,
    /// 0..1
    pub sure: f32,
}

pub fn measure(g: &Gray) -> Option<Tilt> {
    let (w, h) = (g.w, g.h);
    if w < 200 || h < 200 {
        return None;
    }
    // Every clear edge pixel that is close to level, or close to upright: position and angle.
    let (mut level, mut upright) = (Vec::new(), Vec::new());
    for y in 2..h - 2 {
        for x in 2..w - 2 {
            // Sobel
            let p = |dx: isize, dy: isize| {
                g.px[((y as isize + dy) * w as isize + x as isize + dx) as usize] as f32
            };
            let gx = p(1, -1) + 2.0 * p(1, 0) + p(1, 1) - p(-1, -1) - 2.0 * p(-1, 0) - p(-1, 1);
            let gy = p(-1, 1) + 2.0 * p(0, 1) + p(1, 1) - p(-1, -1) - 2.0 * p(0, -1) - p(1, -1);
            if gx * gx + gy * gy < 90.0 * 90.0 {
                continue;
            }
            let (cx, cy) = (x as f32 - w as f32 / 2.0, y as f32 - h as f32 / 2.0);
            // How far the edge leans clockwise from level or from upright.
            let lean = (-gx / gy).atan().to_degrees();
            if gy.abs() > gx.abs() && lean.abs() < REACH + 4.0 {
                level.push((cx, cy, lean));
            }
            let lean = (gy / gx).atan().to_degrees();
            if gx.abs() > gy.abs() && lean.abs() < REACH + 4.0 {
                upright.push((-cy, cx, lean));
            }
        }
    }
    let diagonal = (w as f32).hypot(h as f32);
    let level = lines(&level, diagonal, w as f32);
    let upright = lines(&upright, diagonal, h as f32);
    let (lean, sure) = match (level, upright) {
        (Some(a), Some(b)) if (a.0 - b.0).abs() < 1.0 => {
            ((a.0 * a.1 + b.0 * b.1) / (a.1 + b.1), (a.1 + b.1 * 0.7).min(1.0))
        }
        // Something seen from a corner has lines that lean in every direction, and nothing to straighten.
        (Some(a), Some(b)) if a.0.abs() > 3.0 && b.1 > 0.3 => (a.0, a.1 * b.1.min(a.1) * 0.3),
        // Looking up at a building bends the uprights, so what is level has the say.
        (Some(a), _) => (a.0, a.1 * 0.85),
        (None, Some(b)) => (b.0, b.1 * 0.6),
        (None, None) => return None,
    };
    (sure > 0.25).then_some(Tilt { degrees: -lean, sure })
}

/// Turns the edge pixels by every angle and looks where they fall into the fewest, fullest rows:
/// that is the angle at which lines lie level. Gives the lean and how clear it is.
fn lines(edges: &[(f32, f32, f32)], diagonal: f32, long: f32) -> Option<(f32, f32)> {
    if edges.len() < 400 {
        return None;
    }
    let thin = edges.len().div_ceil(60_000);
    let bins = (diagonal / 1.5) as usize + 4;
    let steps = (2.0 * REACH / STEP) as usize + 1;
    let mut rows = vec![0u16; bins];
    let mut score = vec![0.0f32; steps];
    let mut longest = vec![0u16; steps];
    for (i, s) in score.iter_mut().enumerate() {
        let angle = -REACH + i as f32 * STEP;
        let (sin, cos) = angle.to_radians().sin_cos();
        rows.fill(0);
        for (x, y, lean) in edges.iter().step_by(thin) {
            if (lean - angle).abs() < 3.5 {
                let r = ((y * cos - x * sin + diagonal / 2.0) / 1.5) as usize;
                rows[r.min(bins - 1)] += 1;
            }
        }
        *s = rows.iter().map(|v| (*v as f32).powi(2)).sum();
        longest[i] = rows.iter().copied().max().unwrap_or(0);
    }
    let top = (0..steps).max_by(|a, b| score[*a].total_cmp(&score[*b]))?;
    if top == 0 || top == steps - 1 {
        return None;
    }
    let usual = super::percentile(&mut score.clone(), 0.5).max(1.0);
    let clear = score[top] / usual;
    // A line should run through a good part of the photo, not just be the edge of a cup.
    let run = longest[top] as f32 * thin as f32 / long;
    if clear < 1.6 || run < 0.22 {
        return None;
    }
    let (l, m, r) = (score[top - 1], score[top], score[top + 1]);
    let shift = if l + r < 2.0 * m { 0.5 * (l - r) / (l - 2.0 * m + r) } else { 0.0 };
    let sure = ((clear - 1.4) / 2.5).clamp(0.0, 1.0) * (run / 0.45).clamp(0.4, 1.0);
    Some((-REACH + (top as f32 + shift) * STEP, sure))
}
