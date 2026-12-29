//! Colour casts, purple edges, and the main colours of a photo.

use super::Gray;
use image::RgbImage;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Color {
    /// Tint of what should be grey, in OKLab: a is green to magenta, b is blue to yellow.
    pub cast: (f32, f32),
    /// Share of the photo that is close enough to grey to judge it by.
    pub grey_share: f32,
    /// How much each channel must be multiplied to make those greys neutral.
    pub gains: [f32; 3],
    /// Average strength of the colours, 0 is black and white.
    pub strength: f32,
    /// Share of pixels with a very strong colour.
    pub loud: f32,
    /// Share of the strong edges that have a purple or green seam.
    pub fringe: f32,
    pub palette: Vec<[u8; 3]>,
}

pub fn linear(v: u8) -> f32 {
    static TABLE: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        std::array::from_fn(|i| {
            let c = i as f32 / 255.0;
            if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        })
    })[v as usize]
}

/// Björn Ottosson's OKLab: steps of the same size look equally large to the eye.
pub fn oklab(p: [u8; 3]) -> [f32; 3] {
    let [r, g, b] = p.map(linear);
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

pub fn measure(img: &RgbImage, gray: &Gray, small: &RgbImage) -> Color {
    let labs: Vec<([u8; 3], [f32; 3])> = small.pixels().map(|p| (p.0, oklab(p.0))).collect();
    let n = labs.len().max(1) as f32;
    let (mut a, mut b, mut weight, mut count) = (0.0, 0.0, 0.0, 0);
    let mut sums = [0.0f32; 3];
    let (mut strength, mut loud) = (0.0, 0);
    for (p, lab) in &labs {
        let chroma = lab[1].hypot(lab[2]);
        strength += chroma;
        loud += usize::from(chroma > 0.22);
        if chroma < 0.075 && (0.35..0.96).contains(&lab[0]) {
            // The greyer, the more it says about the light.
            let w = 1.0 - chroma / 0.09;
            a += lab[1] * w;
            b += lab[2] * w;
            weight += w;
            count += 1;
            for c in 0..3 {
                sums[c] += linear(p[c]) * w;
            }
        }
    }
    let (cast, gains) = if weight > 0.0 {
        let mean = sums.iter().sum::<f32>() / 3.0;
        ((a / weight, b / weight), sums.map(|s| if s > 0.0 { (mean / s).clamp(0.5, 2.0) } else { 1.0 }))
    } else {
        ((0.0, 0.0), [1.0; 3])
    };
    // A black and white photo has no cast to correct.
    let strength = strength / n;
    Color {
        cast: if strength < 0.004 { (0.0, 0.0) } else { cast },
        grey_share: count as f32 / n,
        gains,
        strength,
        loud: loud as f32 / n,
        fringe: fringe(img, gray),
        palette: palette(&labs),
    }
}

/// Looks along strong edges for a thin seam of purple or green that neither side has.
fn fringe(img: &RgbImage, g: &Gray) -> f32 {
    let (w, h) = (g.w, g.h);
    if w < 64 || h < 64 {
        return 0.0;
    }
    let raw = img.as_raw();
    let px = |x: usize, y: usize| {
        let i = (y * w + x) * 3;
        [raw[i] as i32, raw[i + 1] as i32, raw[i + 2] as i32]
    };
    let purple = |p: [i32; 3]| p[2] - p[1] > 34 && p[0] - p[1] > 14;
    let green = |p: [i32; 3]| p[1] - p[0] > 40 && p[1] - p[2] > 40;
    let (mut edges, mut seams) = (0u32, 0u32);
    let step = (h / 900).max(1);
    for y in (12..h - 12).step_by(step) {
        for x in 12..w - 12 {
            let slope = g.at(x + 2, y) as i32 - g.at(x - 2, y) as i32;
            if slope.abs() < 110 {
                continue;
            }
            edges += 1;
            for seam in [purple, green] {
                let hit = (x - 3..=x + 3).any(|x| seam(px(x, y)));
                if hit && !seam(px(x - 11, y)) && !seam(px(x + 11, y)) {
                    seams += 1;
                    break;
                }
            }
        }
    }
    if edges < 150 { 0.0 } else { seams as f32 / edges as f32 }
}

/// Five main colours, by k-means in OKLab, most common first.
fn palette(labs: &[([u8; 3], [f32; 3])]) -> Vec<[u8; 3]> {
    let pts: Vec<_> = labs.iter().step_by((labs.len() / 4000).max(1)).collect();
    if pts.is_empty() {
        return vec![];
    }
    let dist = |a: &[f32; 3], b: &[f32; 3]| {
        ((a[0] - b[0]) * 0.7).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
    };
    // Start with colours that are far apart, so that a small bright accent gets its own place.
    let mut centres = vec![pts[pts.len() / 2].1];
    while centres.len() < 5 {
        let far = |p: &[f32; 3]| centres.iter().map(|c| dist(p, c)).fold(f32::MAX, f32::min);
        let Some(next) = pts.iter().max_by(|a, b| far(&a.1).total_cmp(&far(&b.1))) else { break };
        centres.push(next.1);
    }
    let mut groups = vec![(0usize, [0.0f32; 3], [0u32; 3]); 5];
    for _ in 0..8 {
        groups.fill((0, [0.0; 3], [0; 3]));
        for (rgb, lab) in &pts {
            let i = (0..5)
                .min_by(|a, b| dist(lab, &centres[*a]).total_cmp(&dist(lab, &centres[*b])))
                .unwrap_or(0);
            groups[i].0 += 1;
            for c in 0..3 {
                groups[i].1[c] += lab[c];
                groups[i].2[c] += rgb[c] as u32;
            }
        }
        for (c, g) in centres.iter_mut().zip(&groups).filter(|(_, g)| g.0 > 0) {
            *c = g.1.map(|v| v / g.0 as f32);
        }
    }
    groups.retain(|g| g.0 * 100 >= pts.len());
    groups.sort_by_key(|g| std::cmp::Reverse(g.0));
    groups.iter().map(|g| g.2.map(|v| (v / g.0 as u32) as u8)).collect()
}
