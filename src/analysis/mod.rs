//! Everything that is measured in one photo. No opinions here: those are in `advice`.

pub mod blur;
pub mod color;
pub mod dust;
pub mod faces;
pub mod noise;
pub mod similar;
pub mod tilt;
pub mod tone;

use image::RgbImage;
use serde::{Deserialize, Serialize};

use crate::decode;

/// Raise this when the measurements change, so that saved ones are made again.
pub const VERSION: u32 = 4;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Analysis {
    pub width: u32,
    pub height: u32,
    pub blur: blur::Blur,
    pub tone: tone::Tone,
    pub color: color::Color,
    pub noise: noise::Noise,
    pub tilt: Option<tilt::Tilt>,
    pub faces: Vec<faces::Face>,
    pub spots: Vec<dust::Spot>,
    pub print: similar::Print,
    /// Quality setting of the JPEG, when it is one.
    pub jpeg_quality: Option<u8>,
}

impl Analysis {
    pub fn long_side(&self) -> u32 {
        self.width.max(self.height)
    }
    pub fn megapixels(&self) -> f32 {
        self.width as f32 * self.height as f32 / 1e6
    }
}

/// One brightness value per pixel.
pub struct Gray {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

impl Gray {
    pub fn of(img: &RgbImage) -> Self {
        let px = img
            .as_raw()
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| ((p[0] as u32 * 54 + p[1] as u32 * 183 + p[2] as u32 * 19 + 128) >> 8) as u8)
            .collect();
        Self { w: img.width() as usize, h: img.height() as usize, px }
    }
    pub fn at(&self, x: usize, y: usize) -> u8 {
        self.px[y * self.w + x]
    }
}

pub fn analyse(img: &RgbImage) -> Analysis {
    let gray = Gray::of(img);
    let medium = decode::resize(img, 1600);
    let medium_gray = Gray::of(&medium);
    let small = decode::resize(&medium, 400);
    let noise = noise::measure(&gray, &medium);
    let blur = blur::measure(&gray, noise.luma);
    let faces = faces::find(&gray, &medium);
    Analysis {
        width: img.width(),
        height: img.height(),
        tone: tone::measure(img, &gray, &small),
        color: color::measure(img, &gray, &small),
        tilt: tilt::measure(&medium_gray),
        spots: dust::find(&medium_gray),
        print: similar::Print::of(&small),
        noise,
        blur,
        faces,
        jpeg_quality: None,
    }
}

/// The value below which `share` of the numbers lie. Sorts the list.
pub fn percentile(v: &mut [f32], share: f32) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let i = ((v.len() - 1) as f32 * share).round() as usize;
    *v.select_nth_unstable_by(i, f32::total_cmp).1
}

/// Separable blur with the edges repeated. `tmp` and `out` are resized as needed.
pub fn gauss(src: &[f32], w: usize, h: usize, sigma: f32, tmp: &mut Vec<f32>, out: &mut Vec<f32>) {
    let r = (sigma * 3.0).ceil() as usize;
    let mut k: Vec<f32> = (0..=r).map(|i| (-((i * i) as f32) / (2.0 * sigma * sigma)).exp()).collect();
    let sum = k[0] + 2.0 * k[1..].iter().sum::<f32>();
    k.iter_mut().for_each(|v| *v /= sum);
    tmp.clear();
    tmp.resize(w * h, 0.0);
    out.clear();
    out.resize(w * h, 0.0);
    let mut line = vec![0.0f32; w + 2 * r];
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        line[..r].fill(row[0]);
        line[r..r + w].copy_from_slice(row);
        line[r + w..].fill(row[w - 1]);
        let dst = &mut tmp[y * w..(y + 1) * w];
        for (d, s) in dst.iter_mut().zip(&line[r..]) {
            *d = s * k[0];
        }
        for (i, kv) in k.iter().enumerate().skip(1) {
            let (a, b) = (&line[r - i..], &line[r + i..]);
            for ((d, a), b) in dst.iter_mut().zip(a).zip(b) {
                *d += (a + b) * kv;
            }
        }
    }
    for y in 0..h {
        let dst = &mut out[y * w..(y + 1) * w];
        for (d, s) in dst.iter_mut().zip(&tmp[y * w..]) {
            *d = s * k[0];
        }
        for (i, kv) in k.iter().enumerate().skip(1) {
            let (a, b) = (y.saturating_sub(i), (y + i).min(h - 1));
            for ((d, a), b) in dst.iter_mut().zip(&tmp[a * w..]).zip(&tmp[b * w..]) {
                *d += (a + b) * kv;
            }
        }
    }
}
