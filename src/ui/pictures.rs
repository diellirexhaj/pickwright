//! Loads photos in the background and keeps the ones on the graphics card that are in use.

use eframe::egui::{self, ColorImage, Rect, TextureHandle, TextureOptions, Vec2, pos2, vec2};
use image::RgbImage;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};

use crate::advice::Fix;
use crate::decode;
use crate::develop;
use crate::engine::Photo;
use crate::exif_info::{self, ExifInfo};
use crate::store::Store;

/// Longest side of the version that fills the window.
const FIT: u32 = 2200;
const TILE: u32 = 2048;
const MAX_THUMBS: usize = 900;
const MAX_BIG: usize = 14;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Look {
    Normal,
    /// With the suggested settings.
    Fixed,
    /// Lost highlights in red, lost shadows in blue.
    Clipping,
    Mono,
}

pub struct Big {
    /// Size of the whole photo in pixels.
    pub size: Vec2,
    pub fit: TextureHandle,
    /// Pieces in full resolution, with their place in 0..1.
    pub tiles: Vec<(Rect, TextureHandle)>,
    used: u64,
    tiles_used: u64,
}

struct Request {
    id: usize,
    path: PathBuf,
    key: String,
    exif: ExifInfo,
    what: What,
}
#[derive(Clone, Copy)]
enum What {
    Thumb,
    Big { look: Look, fix: Fix, full: bool },
}

enum Reply {
    Thumb(usize, Option<ColorImage>, bool),
    Fit(usize, Look, Vec2, ColorImage),
    Tile(usize, Look, Rect, ColorImage),
    /// Skipped because the user has moved on already.
    Dropped(usize, Look, bool),
    Failed(usize, String),
}

#[derive(Default)]
struct Queues {
    thumbs: Vec<Request>,
    big: Vec<Request>,
    stop: bool,
}

pub struct Pictures {
    queues: Arc<(Mutex<Queues>, Condvar)>,
    rx: Receiver<Reply>,
    tx: Sender<Reply>,
    waiting: Vec<Reply>,
    thumbs: HashMap<usize, (TextureHandle, u64, bool)>,
    asked_thumbs: HashSet<usize>,
    big: HashMap<(usize, Look), Big>,
    asked: HashSet<(usize, Look, bool)>,
    pub errors: HashMap<usize, String>,
    now: u64,
}

impl Drop for Pictures {
    fn drop(&mut self) {
        self.queues.0.lock().unwrap_or_else(|e| e.into_inner()).stop = true;
        self.queues.1.notify_all();
    }
}

type Recent = Arc<Mutex<Vec<(usize, Arc<RgbImage>)>>>;

impl Pictures {
    pub fn new(ctx: &egui::Context, store: Arc<Store>) -> Self {
        let queues: Arc<(Mutex<Queues>, Condvar)> = Default::default();
        let (tx, rx) = channel();
        let recent: Recent = Default::default();
        for n in 0..4 {
            let (queues, tx, ctx, store, recent) =
                (queues.clone(), tx.clone(), ctx.clone(), store.clone(), recent.clone());
            std::thread::spawn(move || {
                while let Some(r) = next(&queues, n < 2) {
                    let (id, what) = (r.id, r.what);
                    let work = std::panic::AssertUnwindSafe(|| answer(r, &store, &recent, &tx));
                    if std::panic::catch_unwind(work).is_err() {
                        let _ = tx.send(match what {
                            What::Thumb => Reply::Thumb(id, None, true),
                            What::Big { .. } => Reply::Failed(id, "this file cannot be shown".into()),
                        });
                    }
                    ctx.request_repaint();
                }
            });
        }
        Self {
            queues,
            rx,
            tx,
            waiting: vec![],
            thumbs: HashMap::new(),
            asked_thumbs: HashSet::new(),
            big: HashMap::new(),
            asked: HashSet::new(),
            errors: HashMap::new(),
            now: 0,
        }
    }

    /// Takes in what is ready. Once per frame.
    pub fn begin(&mut self, ctx: &egui::Context) {
        self.now += 1;
        self.waiting.extend(self.rx.try_iter());
        // Sending pixels to the graphics card takes time, so only so many per frame.
        let mut budget = 14_000_000i64;
        let mut rest = Vec::new();
        for reply in std::mem::take(&mut self.waiting) {
            let size = match &reply {
                Reply::Thumb(_, Some(i), _) | Reply::Fit(_, _, _, i) | Reply::Tile(_, _, _, i) => {
                    i.pixels().len() as i64
                }
                _ => 0,
            };
            if budget <= 0 && size > 0 {
                rest.push(reply);
                continue;
            }
            budget -= size;
            self.accept(ctx, reply);
        }
        if !rest.is_empty() {
            self.waiting = rest;
            ctx.request_repaint();
        }
        self.forget();
    }

    fn accept(&mut self, ctx: &egui::Context, reply: Reply) {
        let smooth = TextureOptions::LINEAR;
        match reply {
            Reply::Thumb(id, image, last) => {
                self.asked_thumbs.remove(&id);
                if let Some(image) = image {
                    let t = ctx.load_texture(format!("thumb {id}"), image, smooth);
                    self.thumbs.insert(id, (t, self.now, last));
                }
            }
            Reply::Fit(id, look, size, image) => {
                self.asked.remove(&(id, look, false));
                let fit = ctx.load_texture(format!("photo {id}"), image, smooth);
                self.big.insert(
                    (id, look),
                    Big { size, fit, tiles: vec![], used: self.now, tiles_used: self.now },
                );
            }
            Reply::Tile(id, look, at, image) => {
                if let Some(b) = self.big.get_mut(&(id, look)) {
                    // Single pixels should be visible as such when zoomed in far.
                    let options = TextureOptions { magnification: egui::TextureFilter::Nearest, ..smooth };
                    b.tiles.push((at, ctx.load_texture(format!("part of {id}"), image, options)));
                    b.tiles_used = self.now;
                }
            }
            Reply::Dropped(id, look, full) => {
                self.asked.remove(&(id, look, full));
            }
            Reply::Failed(id, e) => {
                self.errors.insert(id, e);
            }
        }
    }

    fn forget(&mut self) {
        while self.thumbs.len() > MAX_THUMBS {
            let Some(id) = self.thumbs.iter().min_by_key(|t| t.1.1).map(|t| *t.0) else { break };
            self.thumbs.remove(&id);
        }
        while self.big.len() > MAX_BIG {
            let Some(k) =
                self.big.iter().filter(|b| b.1.used + 2 < self.now).min_by_key(|b| b.1.used).map(|b| *b.0)
            else {
                break;
            };
            self.big.remove(&k);
            self.asked.remove(&(k.0, k.1, true));
        }
        // Full resolution takes 100 MB per photo.
        let mut heavy: Vec<_> =
            self.big.iter().filter(|b| !b.1.tiles.is_empty()).map(|b| (b.1.tiles_used, *b.0)).collect();
        heavy.sort_by_key(|h| std::cmp::Reverse(h.0));
        for (used, k) in heavy.into_iter().skip(3) {
            if used + 2 < self.now {
                if let Some(b) = self.big.get_mut(&k) {
                    b.tiles.clear();
                }
                self.asked.remove(&(k.0, k.1, true));
            }
        }
    }

    fn push(&self, p: &Photo, id: usize, what: What) {
        let r = Request { id, path: p.path.clone(), key: p.key.clone(), exif: p.exif.clone(), what };
        let mut q = self.queues.0.lock().unwrap_or_else(|e| e.into_inner());
        match what {
            What::Thumb => q.thumbs.push(r),
            What::Big { .. } => {
                q.big.push(r);
                // While someone holds the arrow key, the photos in between do not matter.
                while q.big.len() > 12 {
                    let old = q.big.remove(0);
                    if let What::Big { look, full, .. } = old.what {
                        let _ = self.tx.send(Reply::Dropped(old.id, look, full));
                    }
                }
            }
        }
        drop(q);
        self.queues.1.notify_all();
    }

    pub fn thumb(&mut self, p: &Photo, id: usize) -> Option<TextureHandle> {
        let known = self.thumbs.get_mut(&id).map(|t| {
            t.1 = self.now;
            (t.0.clone(), t.2)
        });
        // The tiny preview from the camera is replaced as soon as there is a better one.
        let better = known.as_ref().is_none_or(|k| !k.1 && p.analysis.is_some());
        if better && self.asked_thumbs.insert(id) {
            self.push(p, id, What::Thumb);
        }
        known.map(|k| k.0)
    }

    pub fn big(&mut self, p: &Photo, id: usize, look: Look, full: bool) -> Option<&Big> {
        let fix = p.report.as_ref().map(|r| r.fix).unwrap_or_default();
        let have = self.big.contains_key(&(id, look));
        if self.errors.contains_key(&id) {
            return None;
        }
        if !have && self.asked.insert((id, look, false)) {
            self.push(p, id, What::Big { look, fix, full: false });
        }
        if have && full && self.asked.insert((id, look, true)) {
            self.push(p, id, What::Big { look, fix, full: true });
        }
        let now = self.now;
        self.big.get_mut(&(id, look)).map(|b| {
            b.used = now;
            if full {
                b.tiles_used = now;
            }
            &*b
        })
    }

    /// The suggestion for this photo has changed, so its preview is out of date.
    pub fn forget_fixed(&mut self, id: usize) {
        self.big.remove(&(id, Look::Fixed));
        self.asked.retain(|a| (a.0, a.1) != (id, Look::Fixed));
    }
}

fn next(queues: &(Mutex<Queues>, Condvar), big: bool) -> Option<Request> {
    let mut q = queues.0.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if q.stop {
            return None;
        }
        // The newest wish first: that is what the user is looking at.
        if let Some(r) = if big { q.big.pop() } else { q.thumbs.pop() } {
            return Some(r);
        }
        q = queues.1.wait(q).unwrap_or_else(|e| e.into_inner());
    }
}

fn to_egui(img: &RgbImage) -> ColorImage {
    ColorImage::from_rgb([img.width() as usize, img.height() as usize], img.as_raw())
}

fn answer(r: Request, store: &Store, recent: &Recent, tx: &Sender<Reply>) {
    match r.what {
        What::Thumb => {
            let saved = store.thumb(&r.key).and_then(|t| decode::decode_small(&t).ok());
            let last = saved.is_some();
            let image = saved.or_else(|| {
                let small = exif_info::read_with_thumb(&r.path, true).1?;
                let img = image::DynamicImage::ImageRgb8(decode::decode_small(&small).ok()?);
                let mut img = img;
                if let Some(o) = image::metadata::Orientation::from_exif(r.exif.orientation as u8) {
                    img.apply_orientation(o);
                }
                Some(img.into_rgb8())
            });
            let _ = tx.send(Reply::Thumb(r.id, image.as_ref().map(to_egui), last));
        }
        What::Big { look, fix, full } => {
            let known = {
                let mut v = recent.lock().unwrap_or_else(|e| e.into_inner());
                v.iter().position(|e| e.0 == r.id).map(|i| {
                    let e = v.remove(i);
                    let img = e.1.clone();
                    v.push(e);
                    img
                })
            };
            let img = match known {
                Some(img) => img,
                None => match decode::load(&r.path, &r.exif) {
                    Ok(img) => {
                        let img = Arc::new(img);
                        let mut v = recent.lock().unwrap_or_else(|e| e.into_inner());
                        v.push((r.id, img.clone()));
                        while v.len() > 5 {
                            v.remove(0);
                        }
                        img
                    }
                    Err(e) => {
                        let _ = tx.send(Reply::Failed(r.id, format!("{e:#}")));
                        return;
                    }
                },
            };
            let size = |i: &RgbImage| vec2(i.width() as f32, i.height() as f32);
            if !full {
                let small = decode::resize(&img, FIT);
                let (shown, whole) = match look {
                    Look::Normal => (small, size(&img)),
                    Look::Fixed => {
                        let f = img.width() as f32 / small.width() as f32;
                        let out = develop::apply(&small, &fix);
                        let whole = size(&out) * f;
                        (out, whole)
                    }
                    Look::Clipping => (decode::resize(&painted(&img, look), FIT), size(&img)),
                    Look::Mono => (painted(&small, look), size(&img)),
                };
                let _ = tx.send(Reply::Fit(r.id, look, whole, to_egui(&shown)));
                return;
            }
            let made;
            let img: &RgbImage = match look {
                Look::Normal => &img,
                Look::Fixed => {
                    made = develop::apply(&img, &fix);
                    &made
                }
                _ => {
                    made = painted(&img, look);
                    &made
                }
            };
            let (w, h) = img.dimensions();
            for y in (0..h).step_by(TILE as usize) {
                for x in (0..w).step_by(TILE as usize) {
                    let (tw, th) = (TILE.min(w - x), TILE.min(h - y));
                    let part = image::imageops::crop_imm(img, x, y, tw, th).to_image();
                    let at = Rect::from_min_max(
                        pos2(x as f32 / w as f32, y as f32 / h as f32),
                        pos2((x + tw) as f32 / w as f32, (y + th) as f32 / h as f32),
                    );
                    let _ = tx.send(Reply::Tile(r.id, look, at, to_egui(&part)));
                }
            }
        }
    }
}

fn painted(img: &RgbImage, look: Look) -> RgbImage {
    let mut out = img.clone();
    for p in out.pixels_mut() {
        let [r, g, b] = p.0;
        let l = ((r as u32 * 54 + g as u32 * 183 + b as u32 * 19) >> 8) as u8;
        let (lo, hi) = (r.min(g).min(b), r.max(g).max(b));
        p.0 = match look {
            Look::Clipping if lo >= 252 => [255, 40, 40],
            Look::Clipping if hi >= 254 => [255, 150, 40],
            Look::Clipping if hi <= 3 => [50, 90, 255],
            Look::Clipping => [l / 2 + 40; 3],
            _ => [l; 3],
        };
    }
    out
}
