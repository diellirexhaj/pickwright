//! Applies the suggested settings to a photo, to show what it could look like.
//! It is a preview of the direction. A RAW developer has more data to work with.

use image::RgbImage;
use rayon::prelude::*;

use crate::advice::{Fix, inner_size};
use crate::analysis::color::linear;

pub fn apply(img: &RgbImage, fix: &Fix) -> RgbImage {
    let mut out = if fix.rotate != 0.0 { rotate(img, fix.rotate) } else { img.clone() };
    if fix.noise > 0.0 || fix.color_noise > 0.0 {
        out = denoise(&out, fix.noise, fix.color_noise);
    }
    tones(&mut out, fix);
    if fix.sharpening > 0.0 {
        out = sharpen(&out, fix.sharpening);
    }
    out
}

fn encode(v: f32) -> f32 {
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

fn tones(img: &mut RgbImage, fix: &Fix) {
    let gains = fix.gains.unwrap_or([1.0; 3]);
    let ev = fix.exposure.exp2();
    let veil = fix.dehaze / 100.0 * 0.28;
    let contrast = fix.contrast / 100.0 + fix.dehaze / 100.0 * 0.25;
    // One table per channel does light, white balance and the way back to sRGB.
    let table: [Vec<f32>; 3] = std::array::from_fn(|c| {
        (0..=255u8)
            .map(|v| {
                let x = linear(v) * gains[c] * ev;
                // Above 80 % the brightest parts are pressed together instead of cut off.
                let x = if ev > 1.0 && x > 0.8 { 0.8 + 0.2 * (1.0 - (-(x - 0.8) / 0.2).exp()) } else { x };
                encode(x.clamp(0.0, 1.0))
            })
            .collect()
    });
    let curve = |l: f32| {
        let mut v = l;
        v += fix.highlights / 100.0 * 0.22 * smooth(0.5, 1.0, l) * l;
        v += fix.shadows / 100.0 * 0.55 * l * (1.0 - smooth(0.0, 0.55, l));
        v += fix.blacks / 100.0 * 0.16 * (1.0 - smooth(0.0, 0.3, l)) * (0.3 + l * 2.0);
        v = (v - veil) / (1.0 - veil);
        // An S around the middle.
        v += contrast * 0.9 * (v - 0.5) * v.clamp(0.0, 1.0) * (1.0 - v.clamp(0.0, 1.0)) * 2.0;
        v.clamp(0.0, 1.0)
    };
    let curve: Vec<f32> = (0..=1023).map(|i| curve(i as f32 / 1023.0)).collect();
    let vibrance = fix.vibrance / 100.0;
    img.as_mut().par_chunks_mut(3 * 4096).for_each(|part| {
        for p in part.as_chunks_mut::<3>().0 {
            let c = [table[0][p[0] as usize], table[1][p[1] as usize], table[2][p[2] as usize]];
            let l = c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722;
            let to = curve[(l * 1023.0) as usize];
            // Scaling keeps the colour, moving keeps the darkest parts clean: half of both.
            let f = if l > 0.004 { to / l } else { 1.0 };
            let mix = smooth(0.02, 0.2, l);
            let sat = 1.0 + vibrance * (c.iter().fold(0.0f32, |a, v| a.max((v - l).abs())) * 3.0).min(1.0);
            for i in 0..3 {
                let v = (c[i] * f) * mix + (c[i] + to - l) * (1.0 - mix);
                p[i] = ((to + (v - to) * sat).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            }
        }
    });
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Turns clockwise and crops so that no empty corner shows.
pub fn rotate(img: &RgbImage, degrees: f32) -> RgbImage {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let (iw, ih) = inner_size(w, h, degrees);
    let (ow, oh) = ((iw as u32).max(1), (ih as u32).max(1));
    let (sin, cos) = degrees.to_radians().sin_cos();
    let raw = img.as_raw();
    let stride = img.width() as usize * 3;
    let mut out = RgbImage::new(ow, oh);
    out.as_mut().par_chunks_mut(ow as usize * 3).enumerate().for_each(|(y, row)| {
        let dy = y as f32 + 0.5 - oh as f32 / 2.0;
        for (x, p) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let dx = x as f32 + 0.5 - ow as f32 / 2.0;
            let sx = (dx * cos + dy * sin + w / 2.0 - 0.5).clamp(0.0, w - 1.001);
            let sy = (-dx * sin + dy * cos + h / 2.0 - 0.5).clamp(0.0, h - 1.001);
            let (fx, fy) = (sx.fract(), sy.fract());
            let i = sy as usize * stride + sx as usize * 3;
            let right = if sx as u32 + 1 < img.width() { 3 } else { 0 };
            let below = if sy as u32 + 1 < img.height() { stride } else { 0 };
            for c in 0..3 {
                let v = |o: usize| raw[i + o + c] as f32;
                let top = v(0) * (1.0 - fx) + v(right) * fx;
                let bottom = v(below) * (1.0 - fx) + v(below + right) * fx;
                p[c] = (top * (1.0 - fy) + bottom * fy + 0.5) as u8;
            }
        }
    });
    out
}

/// Each pixel becomes the average of those around it that look alike.
fn denoise(img: &RgbImage, luma: f32, color: f32) -> RgbImage {
    let (w, h) = (img.width() as i32, img.height() as i32);
    let raw = img.as_raw();
    let mut out = img.clone();
    let reach = 6.0 + luma * 0.5;
    let weights: Vec<f32> = (0..256).map(|d| (-(d as f32 / reach).powi(2)).exp()).collect();
    let (keep_l, keep_c) = (1.0 - (luma / 60.0).min(0.85), 1.0 - (color / 60.0).min(0.95));
    out.as_mut().par_chunks_mut(w as usize * 3).enumerate().for_each(|(y, row)| {
        for x in 0..w {
            let at = (y as i32 * w + x) as usize * 3;
            let l0 = lum(&raw[at..]);
            let mut sum = [0.0f32; 3];
            let mut n = 0.0;
            for dy in -2..=2 {
                let yy = (y as i32 + dy).clamp(0, h - 1);
                for dx in -2..=2 {
                    let i = (yy * w + (x + dx).clamp(0, w - 1)) as usize * 3;
                    let k = weights[(lum(&raw[i..]) - l0).abs() as usize & 255];
                    n += k;
                    for c in 0..3 {
                        sum[c] += raw[i + c] as f32 * k;
                    }
                }
            }
            let mean = sum.map(|s| s / n);
            let ml = mean[0] * 0.2126 + mean[1] * 0.7152 + mean[2] * 0.0722;
            let l = ml + (l0 - ml) * keep_l;
            for c in 0..3 {
                let own = raw[at + c] as f32 - l0;
                let soft = mean[c] - ml;
                row[x as usize * 3 + c] = (l + soft + (own - soft) * keep_c).clamp(0.0, 255.0) as u8;
            }
        }
    });
    out
}

fn lum(p: &[u8]) -> f32 {
    p[0] as f32 * 0.2126 + p[1] as f32 * 0.7152 + p[2] as f32 * 0.0722
}

/// Unsharp mask on the brightness only, so that no coloured seams appear.
fn sharpen(img: &RgbImage, amount: f32) -> RgbImage {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let src: Vec<f32> = img.as_raw().as_chunks::<3>().0.iter().map(|p| lum(p)).collect();
    let (mut tmp, mut soft) = (Vec::new(), Vec::new());
    crate::analysis::gauss(&src, w, h, 1.2, &mut tmp, &mut soft);
    let k = amount / 60.0;
    let mut out = img.clone();
    for ((p, s), b) in out.as_mut().as_chunks_mut::<3>().0.iter_mut().zip(&src).zip(&soft) {
        let d = s - b;
        // Small differences are grain and stay as they are.
        let d = d.signum() * (d.abs() - 1.2).max(0.0) * k;
        *p = p.map(|v| (v as f32 + d).clamp(0.0, 255.0) as u8);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    #[test]
    fn nothing_to_fix_changes_nothing() {
        let img = RgbImage::from_fn(64, 48, |x, y| Rgb([(x * 4) as u8, (y * 5) as u8, 130]));
        let out = apply(&img, &Fix::default());
        assert!(img.as_raw().iter().zip(out.as_raw()).all(|(a, b)| a.abs_diff(*b) <= 1));
    }

    #[test]
    fn one_stop_doubles_the_light() {
        let mut img = RgbImage::from_pixel(8, 8, Rgb([80, 80, 80]));
        tones(&mut img, &Fix { exposure: 1.0, ..Default::default() });
        let f = linear(img.get_pixel(4, 4).0[0]) / linear(80);
        assert!((f - 2.0).abs() < 0.05, "{f}");
    }

    #[test]
    fn turning_leaves_no_empty_corner() {
        let img = RgbImage::from_pixel(300, 200, Rgb([200, 100, 50]));
        let out = rotate(&img, 7.0);
        assert!(out.width() < 300 && out.height() < 200);
        assert!(out.pixels().all(|p| p.0 == [200, 100, 50]));
        let ratio = out.width() as f32 / out.height() as f32;
        assert!((ratio - 1.5).abs() < 0.02, "{ratio}");
    }
}
