//! How sharp a photo is, where, and what kind of blur it has.
//!
//! Counting contrast does not work: a sharp photo of fog has less of it than a blurred one of
//! a fence. So the width of the edges is measured instead. Each part of the photo is blurred a
//! little more by a known amount. A sharp edge loses a lot of steepness by that, an edge that
//! was soft already hardly changes, and from the ratio follows how wide the edge was
//! (Zhuo and Sim, "Defocus map estimation from a single image", 2011).

use super::{Gray, gauss, percentile};
use serde::{Deserialize, Serialize};

/// The extra blur, in pixels.
const EXTRA: f32 = 2.0;
/// Reading a slope between neighbouring pixels widens an edge itself by this much (squared).
const OWN: f32 = 0.40;
/// Wider edges than this cannot be told apart any more.
pub const WIDEST: f32 = 8.0;
const BINS: usize = 8;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Blur {
    /// Edge blur in the sharpest part of the photo, in pixels of the full size. 0.5 is crisp.
    pub best: f32,
    /// The same for the photo as a whole.
    pub typical: f32,
    /// Where the sharpest part is, 0..1.
    pub focus: (f32, f32),
    /// Share of the measured parts that are about as sharp as the best one.
    pub in_focus: f32,
    pub motion: Option<Motion>,
    pub cols: usize,
    pub rows: usize,
    /// Per part: blur in tenths of a pixel, 255 where there are no edges to measure.
    pub map: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Motion {
    /// Direction of the movement in degrees: 0 is sideways, 90 is up and down.
    pub angle: f32,
    /// Length of the smear in pixels of the full size.
    pub length: f32,
    /// Blur of the edges that lie across the movement. Those along it can stay crisp.
    pub blur: f32,
}

impl Blur {
    /// What the eye sees: a smeared photo is not sharp, even if the edges along the smear are.
    pub fn seen(&self) -> f32 {
        self.motion.map_or(self.best, |m| m.blur.max(self.best))
    }
}

#[derive(Default)]
struct Scratch {
    src: Vec<f32>,
    tmp: Vec<f32>,
    soft: Vec<f32>,
    widths: Vec<f32>,
    by_angle: [Vec<f32>; BINS],
}

impl Scratch {
    /// Collects the width of every clear edge in one rectangle.
    fn collect(&mut self, g: &Gray, x0: usize, y0: usize, x1: usize, y1: usize, noise: f32) {
        self.widths.clear();
        let pad = 7;
        let (ax, ay) = (x0.saturating_sub(pad), y0.saturating_sub(pad));
        let (bx, by) = ((x1 + pad).min(g.w), (y1 + pad).min(g.h));
        let (w, h) = (bx - ax, by - ay);
        if w < 16 || h < 16 {
            return;
        }
        let (mut lo, mut hi) = (255u8, 0u8);
        self.src.clear();
        for y in ay..by {
            for &p in &g.px[y * g.w + ax..y * g.w + bx] {
                lo = lo.min(p);
                hi = hi.max(p);
                self.src.push(p as f32);
            }
        }
        // Weak edges are mostly noise and JPEG blocks.
        let need = 2.2 + noise * 1.2;
        if ((hi - lo) as f32) < need * 5.0 {
            return;
        }
        gauss(&self.src, w, h, EXTRA, &mut self.tmp, &mut self.soft);
        let slope = |v: &[f32], i: usize| ((v[i + 1] - v[i - 1]) * 0.5, (v[i + w] - v[i - w]) * 0.5);
        let steep = |i: usize| {
            let (gx, gy) = slope(&self.soft, i);
            gx * gx + gy * gy
        };
        let (fx, tx) = ((x0 - ax).max(2), (x1 - ax).min(w - 2));
        let (fy, ty) = ((y0 - ay).max(2), (y1 - ay).min(h - 2));
        for y in fy..ty {
            for x in fx..tx {
                let i = y * w + x;
                let (gx, gy) = slope(&self.soft, i);
                let m = gx * gx + gy * gy;
                if m < need * need {
                    continue;
                }
                // Only the middle line of the edge counts.
                let step = if gx.abs() > gy.abs() { 1 } else { w };
                if m < steep(i - step) || m <= steep(i + step) {
                    continue;
                }
                // Blown and black areas cut an edge off and make it look sharper than it is.
                if self.src[i - step] >= 254.0 || self.src[i + step] >= 254.0 {
                    continue;
                }
                let (hx, hy) = slope(&self.src, i);
                // Only the slope across the edge, so that noise along it does not count.
                let len = m.sqrt();
                let sharp = (hx * gx + hy * gy) / len;
                let ratio2 = (sharp / len).powi(2);
                let width = if sharp <= 0.0 || ratio2 <= 1.0 + 1e-3 {
                    WIDEST
                } else {
                    (EXTRA * EXTRA / (ratio2 - 1.0) - OWN).max(0.04).sqrt().min(WIDEST)
                };
                self.widths.push(width);
                let bin = (gy.atan2(gx).rem_euclid(std::f32::consts::PI) / std::f32::consts::PI * BINS as f32
                    + 0.5) as usize
                    % BINS;
                self.by_angle[bin].push(width);
            }
        }
    }
}

/// Edge blur inside one area, or nothing when it has too few edges.
pub fn of_area(g: &Gray, x0: usize, y0: usize, x1: usize, y1: usize, noise: f32) -> Option<f32> {
    let mut s = Scratch::default();
    s.collect(g, x0, y0, x1.min(g.w), y1.min(g.h), noise);
    (s.widths.len() >= 24).then(|| percentile(&mut s.widths, 0.35))
}

pub fn measure(g: &Gray, noise: f32) -> Blur {
    let mut out = edges(g, noise);
    if out.map.iter().any(|m| *m != 255) {
        out.motion = match shake(g, noise) {
            Some(m) => proven(g, m, noise),
            // Edges along the movement stay crisp. When none is, the focus was missed.
            None if out.best < 1.5 => wiped(g, noise),
            None => None,
        };
    }
    out
}

fn edges(g: &Gray, noise: f32) -> Blur {
    let tile = g.w.max(g.h).div_ceil(40).max(32);
    let (cols, rows) = (g.w.div_ceil(tile), g.h.div_ceil(tile));
    let mut s = Scratch::default();
    let mut map = vec![255u8; cols * rows];
    let mut parts: Vec<(f32, usize, usize)> = Vec::new();
    for r in 0..rows {
        for c in 0..cols {
            let (x0, y0) = (c * tile, r * tile);
            s.collect(g, x0, y0, (x0 + tile).min(g.w), (y0 + tile).min(g.h), noise);
            if s.widths.len() < (tile / 3).max(14) {
                continue;
            }
            let width = percentile(&mut s.widths, 0.4);
            map[r * cols + c] = (width * 10.0).round().min(254.0) as u8;
            parts.push((width, c, r));
        }
    }
    let mut out =
        Blur { best: WIDEST, typical: WIDEST, focus: (0.5, 0.5), cols, rows, map, ..Default::default() };
    if parts.is_empty() {
        // Nothing but smooth surfaces: either an empty wall or a photo without any focus.
        return out;
    }
    parts.sort_by(|a, b| a.0.total_cmp(&b.0));
    // One sharp part can be a speck of dust or a printed logo, so the best few decide.
    let top = (parts.len() / 12).clamp(1, 40).max(3.min(parts.len()));
    out.best = parts[..top].iter().map(|p| p.0).sum::<f32>() / top as f32;
    out.typical = parts[parts.len() / 2].0;
    if out.best > 2.2 && g.w.min(g.h) >= 700 {
        // Very wide edges get lost at full size. In a copy of half the size they are half as wide.
        let small = edges(&half(g), noise / 2.0);
        if small.best < WIDEST {
            out.best = out.best.max(small.best * 2.0);
            out.typical = out.typical.max(small.typical * 2.0);
        }
    }
    let near = parts[..top].iter().map(|p| p.0).sum::<f32>() / top as f32 * 1.35 + 0.15;
    let sharp: Vec<_> = parts.iter().filter(|p| p.0 <= near).collect();
    out.in_focus = sharp.len() as f32 / parts.len() as f32;
    // The place where most of the sharp parts are, and not their average, which can be between them.
    let crowd = |c: usize, r: usize| {
        sharp
            .iter()
            .filter(|p| p.1.abs_diff(c) <= 2 && p.2.abs_diff(r) <= 2)
            .map(|p| 1.0 / (p.0 + 0.3))
            .sum::<f32>()
    };
    if let Some(p) = sharp.iter().max_by(|a, b| crowd(a.1, a.2).total_cmp(&crowd(b.1, b.2))) {
        let middle = |i: usize, size: usize| ((i as f32 + 0.5) * tile as f32 / size as f32).min(1.0);
        out.focus = (middle(p.1, g.w), middle(p.2, g.h));
    }
    out
}

/// Looks for a shake in smaller and smaller copies, the smallest first. A long smear wipes out
/// the edges across it at full size, but in a small copy it is short and easy to read.
pub fn shake(g: &Gray, noise: f32) -> Option<Motion> {
    if g.w.min(g.h) >= 700
        && let Some(m) = shake(&half(g), noise / 2.0)
    {
        return Some(Motion { angle: m.angle, length: m.length * 2.0, blur: m.blur * 2.0 });
    }
    let tile = g.w.max(g.h).div_ceil(40).max(32);
    let mut s = Scratch::default();
    let mut parts = Vec::new();
    for y in (0..g.h).step_by(tile) {
        for x in (0..g.w).step_by(tile) {
            s.by_angle.iter_mut().for_each(Vec::clear);
            s.collect(g, x, y, (x + tile).min(g.w), (y + tile).min(g.h), noise);
            let part: Part = std::array::from_fn(|i| {
                let v = &mut s.by_angle[i];
                (v.len() >= (tile / 8).max(8)).then(|| percentile(v, 0.4))
            });
            parts.push(part);
        }
    }
    motion(&parts)
}

/// A shake wipes out fine detail along its direction and leaves it across. Missed focus takes both,
/// and what lies in one direction by nature, such as lines of print, does so at every size.
/// So the detail along is compared with the detail across, from full size down to small copies.
fn proven(g: &Gray, m: Motion, noise: f32) -> Option<Motion> {
    let shares = shares(g, m.angle, noise);
    if shares.len() < 3 || shares[0] > shares[1].max(shares[2]) * 0.8 {
        return None;
    }
    let length = m.length.max(long_smear(&shares));
    Some(Motion { length, blur: m.blur.max(length / 12f32.sqrt()).min(WIDEST), ..m })
}

/// A long smear can leave no edge across it at all, so that there is no width to read. What is
/// left then has almost no detail in one direction, and it comes back step by step in small copies.
fn wiped(g: &Gray, noise: f32) -> Option<Motion> {
    let need = (2.2 + noise).powi(2);
    let (mut xx, mut yy, mut xy) = (0.0f64, 0.0f64, 0.0f64);
    slopes(g, need, |gx, gy| {
        xx += (gx * gx) as f64;
        yy += (gy * gy) as f64;
        xy += (gx * gy) as f64;
    });
    let angle = ((2.0 * xy).atan2(xx - yy) / 2.0).to_degrees() as f32 + 90.0;
    let angle = angle.rem_euclid(180.0);
    let shares = shares(g, angle, noise);
    if shares.len() < 4 || shares[0] > 0.1 || shares[1] < shares[0] * 1.15 || shares[2] < shares[0] * 1.8 {
        return None;
    }
    let length = long_smear(&shares).max(10.0);
    Some(Motion { angle, length, blur: (length / 12f32.sqrt()).min(WIDEST) })
}

/// Every slope steeper than the noise.
fn slopes(g: &Gray, need: f32, mut each: impl FnMut(f32, f32)) {
    // In a large photo every other row says enough.
    for y in (1..g.h - 1).step_by(if g.h > 2000 { 2 } else { 1 }) {
        for x in 1..g.w - 1 {
            let gx = (g.at(x + 1, y) as f32 - g.at(x - 1, y) as f32) * 0.5;
            let gy = (g.at(x, y + 1) as f32 - g.at(x, y - 1) as f32) * 0.5;
            if gx * gx + gy * gy > need {
                each(gx, gy);
            }
        }
    }
}

/// Detail along a direction as a share of the detail across it: at full size, at half, and so on.
fn shares(g: &Gray, angle: f32, mut noise: f32) -> Vec<f32> {
    let (sin, cos) = angle.to_radians().sin_cos();
    let mut shares = Vec::new();
    let mut small = None::<Gray>;
    loop {
        let g = small.as_ref().unwrap_or(g);
        if g.w.min(g.h) < 40 {
            return shares;
        }
        let (mut along, mut across) = (1.0f64, 1.0f64);
        slopes(g, (2.2 + noise).powi(2), |gx, gy| {
            along += (gx * cos + gy * sin).powi(2) as f64;
            across += (gy * cos - gx * sin).powi(2) as f64;
        });
        shares.push((along / across) as f32);
        noise /= 2.0;
        small = Some(half(g));
    }
}

/// The size at which half of the usual detail is back tells how long the smear is. Zero for a
/// short one, which the edges show better.
fn long_smear(shares: &[f32]) -> f32 {
    let usual = shares.iter().copied().fold(0.0, f32::max);
    let Some(back) = shares.iter().position(|s| *s >= usual * 0.5).filter(|b| *b > 0) else { return 0.0 };
    let (a, b) = (shares[back - 1], shares[back]);
    let level = (back - 1) as f32 + (usual * 0.5 - a) / (b - a).max(1e-6);
    if level > 0.7 { 6.5 * level.exp2() } else { 0.0 }
}

/// Edge width in one part of the photo, for each direction of edges.
type Part = [Option<f32>; BINS];

/// A shake smears only the edges that lie across its direction. Missed focus softens all alike.
/// For each direction of edges this looks at the sharpest places of the photo. A blurred
/// background therefore does not count, as long as the same direction is sharp somewhere else.
fn motion(parts: &[Part]) -> Option<Motion> {
    let mut lists: [Vec<f32>; BINS] = std::array::from_fn(|i| parts.iter().filter_map(|p| p[i]).collect());
    let total: usize = lists.iter().map(Vec::len).sum();
    let need = (total / 40).max(5);
    let width = lists.each_mut().map(|v| (v.len() >= need).then(|| percentile(v, 0.15)));
    let (bin, wide) =
        width.iter().enumerate().filter_map(|(i, w)| w.map(|w| (i, w))).max_by(|a, b| a.1.total_cmp(&b.1))?;
    let crisp = |w: &Part| (3..=5).filter_map(|k| w[(bin + k) % BINS]).min_by(f32::total_cmp);
    let across = crisp(&width)?;
    if wide < 1.7 || wide < across * 1.55 {
        return None;
    }
    // A shake shows in every part of the photo. A few soft folds that happen to run one way do not.
    let both: Vec<bool> = parts.iter().filter_map(|p| Some(p[bin]? > crisp(p)? * 1.25)).collect();
    if both.len() < 4 || both.iter().filter(|b| **b).count() * 10 < both.len() * 7 {
        return None;
    }
    // A smear in one direction widens an edge by the cosine of the angle between them. Squared,
    // that is a wave over all directions, and its crest is the direction of the movement.
    let step = std::f32::consts::PI / BINS as f32;
    let (mut angle, mut smear) = (bin as f32 * step, wide * wide - across * across);
    if width.iter().all(Option::is_some) {
        let wave = |f: fn(f32) -> f32| -> f32 {
            width.iter().flatten().enumerate().map(|(i, w)| w * w * f(2.0 * i as f32 * step)).sum()
        };
        let (c, s) = (wave(f32::cos), wave(f32::sin));
        angle = s.atan2(c) / 2.0;
        smear = c.hypot(s) * 4.0 / BINS as f32;
    }
    let angle = angle.to_degrees().rem_euclid(180.0);
    Some(Motion { angle, length: smear_length(smear), blur: wide })
}

/// The width was read as if the edge were a soft one. A smear is an even ramp instead, and from
/// the same loss of steepness follows its length: the share that stays is erf(length / 4√2).
fn smear_length(width2: f32) -> f32 {
    let kept = (1.0 + EXTRA * EXTRA / (width2 + OWN)).sqrt().recip().min(0.999);
    // Winitzki's approximation of the inverse error function.
    let l = (1.0 - kept * kept).ln();
    let t = 2.0 / (std::f32::consts::PI * 0.147) + l / 2.0;
    let inverse = ((t * t - l / 0.147).sqrt() - t).sqrt();
    2.0 * EXTRA * std::f32::consts::SQRT_2 * inverse
}

fn half(g: &Gray) -> Gray {
    let (w, h) = (g.w / 2, g.h / 2);
    let px = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x * 2, y * 2)))
        .map(|(x, y)| {
            let sum =
                g.at(x, y) as u16 + g.at(x + 1, y) as u16 + g.at(x, y + 1) as u16 + g.at(x + 1, y + 1) as u16;
            ((sum + 2) / 4) as u8
        })
        .collect();
    Gray { w, h, px }
}
