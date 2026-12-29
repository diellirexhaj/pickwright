//! Finds faces, and measures each one by itself: a photo of people is judged by the faces.

use super::{Gray, blur};
use crate::decode;
use image::RgbImage;
use rustface::{Detector, ImageData, Model};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Face {
    /// 0..1
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// How certain the detector is. Above 2 is kept.
    pub sure: f32,
    /// Edge blur in pixels of the full size, when there were enough edges.
    pub blur: Option<f32>,
    /// Brightness of the skin, 0..255.
    pub light: f32,
}

static MODEL: &[u8] = include_bytes!("../../assets/seeta_fd_frontal_v1.0.bin");

fn model() -> Model {
    static PARSED: OnceLock<Model> = OnceLock::new();
    PARSED.get_or_init(|| rustface::read_model(MODEL).expect("the built-in model is complete")).clone()
}

thread_local! {
    static DETECTOR: RefCell<Option<Box<dyn Detector>>> = const { RefCell::new(None) };
}

pub fn find(gray: &Gray, medium: &RgbImage) -> Vec<Face> {
    let small = decode::resize(medium, 1000);
    let g = Gray::of(&small);
    if g.w < 60 || g.h < 60 {
        return vec![];
    }
    // Taken out while in use: the detector works on several threads, and one of them may start
    // on another photo in the meantime.
    let detector = DETECTOR.take().unwrap_or_else(|| {
        let mut d = rustface::create_detector_with_model(model());
        d.set_min_face_size(40);
        d.set_score_thresh(2.0);
        d.set_pyramid_scale_factor(0.8);
        d.set_slide_window_step(4, 4);
        d
    });
    let found = detector.detect(&ImageData::new(&g.px, g.w as u32, g.h as u32));
    DETECTOR.set(Some(detector));
    let (sw, sh) = (g.w as f32, g.h as f32);
    let mut faces: Vec<Face> = found
        .iter()
        .filter_map(|f| {
            let b = f.bbox();
            let x0 = (b.x() as f32).max(0.0);
            let y0 = (b.y() as f32).max(0.0);
            let x1 = (b.x() as f32 + b.width() as f32).min(sw);
            let y1 = (b.y() as f32 + b.height() as f32).min(sh);
            if x1 - x0 < 20.0 || y1 - y0 < 20.0 {
                return None;
            }
            let mut face = Face {
                x: x0 / sw,
                y: y0 / sh,
                w: (x1 - x0) / sw,
                h: (y1 - y0) / sh,
                sure: f.score() as f32,
                blur: None,
                light: 0.0,
            };
            if !skin(&small, x0, y0, x1, y1) {
                return None;
            }
            face.light = light(&g, &face);
            face.blur = eyes_blur(gray, &face);
            Some(face)
        })
        .collect();
    faces.sort_by(|a, b| (b.w * b.h).total_cmp(&(a.w * a.h)));
    faces
}

/// The detector sees only grey. A face has soft, warm or neutral tones: patterns on walls and
/// plants that look like one are usually green, blue or without any shading.
fn skin(img: &RgbImage, x0: f32, y0: f32, x1: f32, y1: f32) -> bool {
    let (mut warm, mut n) = (0, 0);
    for y in (y0 as u32..y1 as u32).step_by(3) {
        for x in (x0 as u32..x1 as u32).step_by(3) {
            let [r, g, b] = img.get_pixel(x, y).0.map(|v| v as i32);
            n += 1;
            // Skin of every tone is red before green; black and white photos pass as well.
            warm += i32::from(r + 6 >= g && r + 14 >= b);
        }
    }
    n > 0 && warm * 2 > n
}

fn light(g: &Gray, f: &Face) -> f32 {
    // The middle of the face, without hair and background.
    let x0 = ((f.x + f.w * 0.25) * g.w as f32) as usize;
    let x1 = ((f.x + f.w * 0.75) * g.w as f32) as usize;
    let y0 = ((f.y + f.h * 0.3) * g.h as f32) as usize;
    let y1 = ((f.y + f.h * 0.8) * g.h as f32) as usize;
    let mut v: Vec<f32> = (y0..y1.min(g.h))
        .flat_map(|y| (x0..x1.min(g.w)).map(move |x| (x, y)))
        .map(|(x, y)| g.at(x, y) as f32)
        .collect();
    super::percentile(&mut v, 0.6)
}

/// Eyes, lashes and brows have the clearest edges in a face, and focus belongs there.
fn eyes_blur(g: &Gray, f: &Face) -> Option<f32> {
    let px = |v: f32, size: usize| (v.clamp(0.0, 1.0) * size as f32) as usize;
    blur::of_area(
        g,
        px(f.x + f.w * 0.1, g.w),
        px(f.y + f.h * 0.18, g.h),
        px(f.x + f.w * 0.9, g.w),
        px(f.y + f.h * 0.58, g.h),
        1.0,
    )
}
