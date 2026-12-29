//! Photos with a known fault: the measurement must read the fault back.

use image::{Rgb, RgbImage};
use pickwright::advice::{self, Kind, Report};
use pickwright::analysis::{self, Analysis, Gray, blur, gauss};
use pickwright::develop;
use pickwright::exif_info::ExifInfo;

struct Dice(u64);
impl Dice {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
    fn normal(&mut self) -> f32 {
        (-2.0 * self.next().max(1e-6).ln()).sqrt() * (self.next() * std::f32::consts::TAU).cos()
    }
}

/// Turned boxes of many greys and sizes on a mid grey ground, with smooth edges of `sigma` pixels.
fn scene(w: u32, h: u32, sigma: f32) -> RgbImage {
    let mut d = Dice(77);
    let mut img = vec![120.0f32; (w * h) as usize];
    for _ in 0..90 {
        let (cx, cy) = (d.next() * w as f32, d.next() * h as f32);
        let (a, b) = (30.0 + d.next() * 90.0, 30.0 + d.next() * 90.0);
        let (sin, cos) = (d.next() * std::f32::consts::PI).sin_cos();
        let v = 30.0 + d.next() * 190.0;
        for y in 0..h {
            for x in 0..w {
                let (dx, dy) = (x as f32 - cx, y as f32 - cy);
                if dx.abs() < 180.0
                    && dy.abs() < 180.0
                    && (dx * cos + dy * sin).abs() < a
                    && (dy * cos - dx * sin).abs() < b
                {
                    img[(y * w + x) as usize] = v;
                }
            }
        }
    }
    if sigma > 0.0 {
        img = soften(&img, w, h, sigma);
    }
    grey(&img, w, h)
}
fn soften(v: &[f32], w: u32, h: u32, sigma: f32) -> Vec<f32> {
    let (mut tmp, mut out) = (vec![], vec![]);
    gauss(v, w as usize, h as usize, sigma, &mut tmp, &mut out);
    out
}
fn grey(v: &[f32], w: u32, h: u32) -> RgbImage {
    RgbImage::from_fn(w, h, |x, y| Rgb([v[(y * w + x) as usize].round().clamp(0.0, 255.0) as u8; 3]))
}
fn plane(img: &RgbImage) -> Vec<f32> {
    Gray::of(img).px.iter().map(|p| *p as f32).collect()
}
fn judged(img: &RgbImage) -> (Analysis, Report) {
    let a = analysis::analyse(img);
    let r = advice::judge(&a, &ExifInfo::default(), &[]);
    (a, r)
}

#[test]
fn blur_is_read_in_pixels() {
    for sigma in [0.8, 1.5, 2.5, 4.0, 6.0, 9.0] {
        let b = blur::measure(&Gray::of(&scene(1500, 1000, sigma)), 0.0);
        // Beyond 4 pixels a photo is lost anyway, so a rough reading will do.
        let slack = if sigma > 4.0 { 0.4 } else { 0.15 };
        assert!(
            (b.best - sigma).abs() < 0.2 + sigma * slack,
            "blurred by {sigma}, read {} / {}",
            b.best,
            b.typical
        );
        assert!(b.motion.is_none(), "{sigma}: {:?}", b.motion);
    }
}

#[test]
fn blur_does_not_depend_on_contrast_or_grain() {
    let sharp = plane(&scene(1200, 900, 2.0));
    let weak: Vec<f32> = sharp.iter().map(|v| 120.0 + (v - 120.0) * 0.4).collect();
    let mut d = Dice(5);
    let grainy: Vec<f32> = sharp.iter().map(|v| v + d.normal() * 5.0).collect();
    let read = |v: &[f32], n| blur::measure(&Gray::of(&grey(v, 1200, 900)), n).typical;
    let (a, b, c) = (read(&sharp, 0.0), read(&weak, 0.0), read(&grainy, 5.0));
    assert!((a - b).abs() < 0.3 && (a - c).abs() < 0.7, "{a} {b} {c}");
}

#[test]
fn a_shake_is_told_from_missed_focus() {
    let (w, h) = (1500u32, 1000u32);
    let src = plane(&scene(w, h, 0.7));
    for (dx, dy, angle) in [(1i64, 0i64, 0.0f32), (0, 1, 90.0), (1, 1, 45.0)] {
        let mut v = vec![0.0; src.len()];
        for y in 0..h as i64 {
            for x in 0..w as i64 {
                let at = |k: i64| {
                    let (x, y) = ((x + dx * k).clamp(0, w as i64 - 1), (y + dy * k).clamp(0, h as i64 - 1));
                    src[(y * w as i64 + x) as usize]
                };
                v[(y * w as i64 + x) as usize] = (-6..=6).map(at).sum::<f32>() / 13.0;
            }
        }
        let (a, r) = judged(&grey(&v, w, h));
        let m = a.blur.motion.unwrap_or_else(|| panic!("no motion seen at {angle}: {}", a.blur.best));
        let off = (m.angle - angle + 90.0).rem_euclid(180.0) - 90.0;
        assert!(off.abs() < 15.0, "moved at {angle}, read {}", m.angle);
        let real = 13.0 * ((dx * dx + dy * dy) as f32).sqrt();
        assert!((m.length / real - 1.0).abs() < 0.45, "smeared by {real}, read {}", m.length);
        assert!(r.has(Kind::Motion) && !r.has(Kind::Soft));
    }
}

/// Ridges with trees: after a sideways shake no edge is left that lies across it.
#[test]
fn a_long_shake_over_a_landscape_is_seen() {
    let (w, h) = (2400usize, 1600usize);
    let mut d = Dice(21);
    let mut v = vec![200.0f32; w * h];
    for ridge in 0..4 {
        let (mut line, mut tree) = (500.0 + ridge as f32 * 230.0, vec![0.0f32; w]);
        for _ in 0..300 {
            let (at, tall) =
                ((d.normal().abs() * 0.3 * w as f32) as usize % w, 20.0 + d.normal().abs() * 14.0);
            for (x, t) in tree.iter_mut().enumerate().skip(at.saturating_sub(8)).take(16) {
                *t = t.max(tall * (1.0 - (x as f32 - at as f32).abs() / 8.0));
            }
        }
        for x in 0..w {
            line += d.normal() * 0.5;
            let hill = (1..6)
                .map(|k| (x as f32 / w as f32 * 11.0 * k as f32 + ridge as f32).sin() * 70.0 / k as f32)
                .sum::<f32>();
            for y in (line - hill - tree[x]).max(0.0) as usize..h {
                v[y * w + x] = 160.0 - ridge as f32 * 35.0;
            }
        }
    }
    let still = blur::measure(&Gray::of(&grey(&v, w as u32, h as u32)), 0.0);
    assert!(still.motion.is_none(), "{:?}", still.motion);
    let smeared: Vec<f32> = (0..w * h)
        .map(|i| (0..30).map(|k| v[i - i % w + (i % w + k).min(w - 1)]).sum::<f32>() / 30.0)
        .collect();
    let m = blur::measure(&Gray::of(&grey(&smeared, w as u32, h as u32)), 0.0).motion.expect("a shake");
    assert!(m.angle.min(180.0 - m.angle) < 10.0 && m.length >= 10.0, "{m:?}");
}

#[test]
fn the_sharp_part_is_found() {
    let (w, h) = (1500u32, 1000u32);
    let (sharp, soft) = (scene(w, h, 0.6), scene(w, h, 4.0));
    let img =
        RgbImage::from_fn(w, h, |x, y| *if x > 1000 && y < 400 { &sharp } else { &soft }.get_pixel(x, y));
    let b = blur::measure(&Gray::of(&img), 0.0);
    assert!(b.focus.0 > 0.62 && b.focus.1 < 0.45, "{:?}", b.focus);
    assert!(b.best < 1.2 && b.typical > 2.5, "{} {}", b.best, b.typical);
}

#[test]
fn grain_is_read_in_levels() {
    let base = plane(&scene(1200, 900, 1.0));
    for level in [0.0f32, 4.0, 10.0] {
        let mut d = Dice(9);
        let v: Vec<f32> = base.iter().map(|v| v + d.normal() * level).collect();
        let (a, r) = judged(&grey(&v, 1200, 900));
        assert!((a.noise.luma - level).abs() < 0.6 + level * 0.2, "{level}: {}", a.noise.luma);
        assert_eq!(r.has(Kind::Noise), level > 3.0);
    }
}

#[test]
fn a_crooked_horizon_is_measured_and_straightened() {
    let (w, h) = (1500u32, 1000u32);
    for lean in [-4.0f32, -1.5, 0.0, 2.3, 6.0] {
        let slope = lean.to_radians().tan();
        let img = RgbImage::from_fn(w, h, |x, y| {
            let line = 480.0 + (x as f32 - 750.0) * slope;
            let sea = (y as f32 - line).clamp(0.0, 1.0);
            let wave = ((x * 7 + y * 13) % 23) as f32 * sea * 0.4;
            Rgb([
                (215.0 - sea * 140.0 + wave) as u8,
                (220.0 - sea * 110.0 + wave) as u8,
                (230.0 - sea * 80.0) as u8,
            ])
        });
        let (a, r) = judged(&img);
        let read = a.tilt.map_or(0.0, |t| t.degrees);
        assert!((read + lean).abs() < 0.35, "leans {lean}, says turn by {read}");
        assert_eq!(r.has(Kind::Tilt), lean.abs() > 0.6);
        let straight = develop::rotate(&img, read);
        let left = analysis::analyse(&straight).tilt.map_or(0.0, |t| t.degrees);
        assert!(left.abs() < 0.4, "still {left} after turning");
    }
}

#[test]
fn a_cast_is_named_and_removed() {
    let base = scene(900, 700, 1.0);
    for (gain, word, temp_up) in [([1.18f32, 1.0, 0.72], "yellow", false), ([0.8, 1.0, 1.25], "blue", true)] {
        let mut img = base.clone();
        img.pixels_mut().for_each(|p| (0..3).for_each(|c| p[c] = (p[c] as f32 * gain[c]).min(255.0) as u8));
        let (a, r) = judged(&img);
        let f = r.findings.iter().find(|f| f.kind == Kind::Cast).expect("a cast");
        assert!(f.what.contains(word) || f.what.contains("orange"), "{}", f.what);
        assert_eq!(r.fix.temp > 0.0, temp_up);
        let after = analysis::analyse(&develop::apply(&img, &r.fix));
        let size = |a: &Analysis| a.color.cast.0.hypot(a.color.cast.1);
        assert!(size(&after) < size(&a) * 0.55, "{} -> {}", size(&a), size(&after));
    }
    assert!(!judged(&base).1.has(Kind::Cast));
}

#[test]
fn dark_and_bright_photos_get_brought_back() {
    let base = scene(900, 700, 1.0);
    for (gain, add, kind) in [(0.32f32, 0.0f32, Kind::Dark), (0.42, 148.0, Kind::Bright)] {
        let mut img = base.clone();
        img.pixels_mut().for_each(|p| p.0 = p.0.map(|v| (v as f32 * gain + add) as u8));
        let (a, r) = judged(&img);
        assert!(r.has(kind), "{kind:?} not found at a middle of {}", a.tone.p50);
        assert_eq!(r.fix.exposure > 0.0, kind == Kind::Dark);
        let after = analysis::analyse(&develop::apply(&img, &r.fix));
        assert!(
            (after.tone.p50 - 118.0).abs() < (a.tone.p50 - 118.0).abs(),
            "{} -> {}",
            a.tone.p50,
            after.tone.p50
        );
        assert!(r.after > r.score);
    }
}

#[test]
fn lost_highlights_are_counted_and_placed() {
    let mut img = scene(900, 600, 1.0);
    for y in 0..150 {
        for x in 700..900 {
            img.put_pixel(x, y, Rgb([255; 3]));
        }
    }
    let (a, r) = judged(&img);
    let share = 200.0 * 150.0 / (900.0 * 600.0);
    assert!((a.tone.blown - share).abs() < 0.005, "{}", a.tone.blown);
    let f = r.findings.iter().find(|f| f.kind == Kind::Blown).unwrap();
    assert!(f.what.contains("at the top right"), "{}", f.what);
}

#[test]
fn dust_is_found_in_a_sky() {
    let spots = [(400.0f32, 200.0f32), (1100.0, 330.0)];
    let img = RgbImage::from_fn(1600, 1000, |x, y| {
        let mut v = 190.0 + y as f32 * 0.04;
        for s in spots {
            let r = (x as f32 - s.0).hypot(y as f32 - s.1);
            v -= 22.0 * (-(r / 5.0).powi(2)).exp();
        }
        Rgb([(v * 0.85) as u8, (v * 0.93) as u8, v as u8])
    });
    let found = analysis::analyse(&img).spots;
    assert_eq!(found.len(), 2, "{found:?}");
    for (f, s) in found.iter().zip(spots) {
        assert!((f.x * 1600.0 - s.0).abs() < 2.0 && (f.y * 1000.0 - s.1).abs() < 2.0);
    }
    assert!(analysis::analyse(&scene(1600, 1000, 1.0)).spots.len() <= 2);
}

#[test]
fn a_good_photo_gets_a_good_score_and_odd_ones_do_not_crash() {
    let (_, r) = judged(&scene(2400, 1600, 0.7));
    assert!(r.score > 88.0, "{} {:?}", r.score, r.findings);
    for (w, h) in [(1, 1), (3, 2000), (2000, 3), (40, 40), (260, 260)] {
        for v in [0, 128, 255] {
            let (_, r) = judged(&RgbImage::from_pixel(w, h, Rgb([v; 3])));
            assert!(r.score.is_finite() && (0.0..=100.0).contains(&r.score));
        }
    }
}
