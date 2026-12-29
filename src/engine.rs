//! Finds the photos in a folder and measures them in the background.

use anyhow::Result;
use rayon::prelude::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use crate::advice::{self, Report};
use crate::analysis::{self, Analysis};
use crate::decode;
use crate::exif_info::{self, ExifInfo};
use crate::pick;
use crate::store::{self, Marks, Store};
use crate::xmp;

pub const THUMB: u32 = 420;

pub struct Photo {
    /// The file that is shown. Of a RAW and JPEG pair, this is the JPEG.
    pub path: PathBuf,
    pub raw: Option<PathBuf>,
    pub name: String,
    pub key: String,
    pub size: u64,
    pub exif: ExifInfo,
    pub marks: Marks,
    pub analysis: Option<Arc<Analysis>>,
    pub report: Option<Report>,
    pub error: Option<String>,
    pub group: Option<usize>,
    /// The best of its group.
    pub winner: bool,
    pub quality: f32,
    pub dust: Vec<(f32, f32)>,
}

impl Photo {
    /// Every file that belongs to this photo.
    pub fn files(&self) -> impl Iterator<Item = &Path> {
        std::iter::once(self.path.as_path()).chain(self.raw.as_deref())
    }
    pub fn stem(&self) -> String {
        self.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    }
    pub fn score(&self) -> Option<f32> {
        self.report.as_ref().map(|r| r.score)
    }
}

/// All photos of a folder in the order they were taken.
pub fn scan(folder: &Path, deep: bool, store: &Store) -> Result<Vec<Photo>> {
    let mut files = Vec::new();
    if folder.is_file() {
        files.push(folder.to_path_buf());
    } else {
        walk(folder, deep, &mut files)?;
    }
    // IMG_1.CR3 next to IMG_1.JPG is one photo.
    let mut raws: HashMap<PathBuf, PathBuf> = HashMap::new();
    let plain: std::collections::HashSet<PathBuf> =
        files.iter().filter(|f| decode::is_jpeg(f)).map(|f| f.with_extension("")).collect();
    files.retain(|f| {
        let stem = f.with_extension("");
        let pair = decode::is_raw(f) && plain.contains(&stem);
        if pair {
            raws.insert(stem, f.clone());
        }
        !pair
    });
    let mut photos: Vec<Photo> = files
        .into_par_iter()
        .filter_map(|path| {
            let meta = path.metadata().ok()?;
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis() as i64);
            let name = path.file_name()?.to_string_lossy().into_owned();
            let key = store::key(&name, meta.len(), modified);
            let raw = decode::is_jpeg(&path).then(|| raws.get(&path.with_extension("")).cloned()).flatten();
            let marks = store
                .marks(&key)
                .or_else(|| xmp::read(&path))
                .or_else(|| raw.as_deref().and_then(xmp::read))
                .unwrap_or_default();
            Some(Photo {
                exif: exif_info::read(&path),
                size: meta.len(),
                raw,
                name,
                key,
                marks,
                path,
                analysis: None,
                report: None,
                error: None,
                group: None,
                winner: false,
                quality: 0.0,
                dust: Vec::new(),
            })
        })
        .collect();
    // Photos without a date stay in the order of their names, after the others.
    photos.sort_by(|a, b| {
        let time = |p: &Photo| p.exif.taken.unwrap_or(i64::MAX);
        time(a).cmp(&time(b)).then_with(|| natural(&a.name, &b.name))
    });
    Ok(photos)
}

fn walk(dir: &Path, deep: bool, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(dir)?.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        // file_type does not follow links, so a link to a parent cannot loop.
        let Ok(kind) = entry.file_type() else { continue };
        if name.starts_with('.') || name.starts_with('$') {
            continue;
        }
        if kind.is_dir() {
            if deep && name != crate::export::REJECTED {
                let _ = walk(&path, true, out);
            }
        } else if decode::is_photo(&path) {
            out.push(path);
        }
    }
    Ok(())
}

/// "2.jpg" comes before "10.jpg".
pub fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |s: &str| {
        let mut out: Vec<(u64, String)> = Vec::new();
        for c in s.to_lowercase().chars() {
            match (c.to_digit(10), out.last_mut()) {
                (Some(d), Some((n, t))) if t.is_empty() => *n = n.saturating_mul(10).saturating_add(d as u64),
                (Some(d), _) => out.push((d as u64, String::new())),
                (None, Some((_, t))) if !t.is_empty() => t.push(c),
                (None, _) => out.push((u64::MAX, c.to_string())),
            }
        }
        out
    };
    let stem = |s: &str| s.rsplit_once('.').map_or(s.to_string(), |p| p.0.to_string());
    parts(&stem(a)).cmp(&parts(&stem(b))).then_with(|| a.cmp(b))
}

/// Measures one photo, or takes the saved measurements.
pub fn measure(path: &Path, key: &str, exif: &ExifInfo, store: &Store) -> Result<Analysis> {
    if let Some(a) = store.analysis(key) {
        return Ok(a);
    }
    let img = decode::load(path, exif)?;
    let mut a = analysis::analyse(&img);
    a.jpeg_quality = decode::jpeg_quality(path);
    let thumb = decode::encode_jpeg(&decode::resize(&img, THUMB), 86);
    // Without a saved copy the photo is measured again next time, which is no reason to fail.
    let _ = store.save_analysis(key, &a, &thumb);
    Ok(a)
}

/// Everything that needs the whole shoot: groups, dust, and with that the final advice.
pub fn compare(photos: &mut [Photo]) {
    let known: Vec<usize> = (0..photos.len()).filter(|i| photos[*i].analysis.is_some()).collect();
    let shots: Vec<pick::Shot> = known
        .iter()
        .filter_map(|i| {
            photos[*i].analysis.as_ref().map(|a| pick::Shot { taken: photos[*i].exif.taken, print: a.print })
        })
        .collect();
    let groups = pick::groups(&shots);
    for p in photos.iter_mut() {
        p.group = None;
        p.winner = false;
    }
    for (i, g) in known.iter().zip(&groups) {
        photos[*i].group = *g;
    }
    let view: Vec<_> = photos.iter().map(|p| (p.analysis.as_deref(), &p.exif, p.group)).collect();
    let dust = pick::sensor_dust(&view);
    for (p, d) in photos.iter_mut().zip(dust) {
        let changed = p.dust != d;
        p.dust = d;
        if changed || p.report.is_none() {
            judge(p);
        }
    }
    let all: Vec<pick::Candidate> = known.iter().filter_map(|i| candidate(&photos[*i])).collect();
    for i in pick::winners(&all).into_values() {
        photos[known[i]].winner = true;
    }
}

pub fn candidate(p: &Photo) -> Option<pick::Candidate> {
    let a = p.analysis.as_ref()?;
    Some(pick::Candidate { print: a.print, group: p.group, quality: p.quality })
}

pub fn judge(p: &mut Photo) {
    if let Some(a) = &p.analysis {
        let r = advice::judge(a, &p.exif, &p.dust);
        p.quality = pick::quality(a, &r);
        p.report = Some(r);
    }
}

pub struct Job {
    pub id: usize,
    pub path: PathBuf,
    pub key: String,
    pub exif: ExifInfo,
}

struct Queue {
    jobs: Vec<Option<Job>>,
    next: usize,
    /// What is on screen right now goes first.
    first: Vec<usize>,
}

/// Threads that measure the photos of one folder. They stop when this is dropped.
pub struct Workers {
    queue: Arc<Mutex<Queue>>,
    stop: Arc<AtomicBool>,
    pub done: Receiver<(usize, Result<Analysis, String>)>,
}

impl Workers {
    /// `wake` is called after every photo. `jobs[i].id` must be `i`.
    pub fn start(jobs: Vec<Job>, store: Arc<Store>, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let queue = Arc::new(Mutex::new(Queue {
            jobs: jobs.into_iter().map(Some).collect(),
            next: 0,
            first: vec![],
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let wake = Arc::new(wake);
        let (tx, done) = channel();
        // Half of the threads, so that looking at photos stays smooth meanwhile.
        let count = std::thread::available_parallelism().map_or(4, |n| n.get()).div_ceil(2).clamp(1, 12);
        for _ in 0..count {
            let (queue, stop, store, wake) = (queue.clone(), stop.clone(), store.clone(), wake.clone());
            let tx: Sender<_> = tx.clone();
            std::thread::spawn(move || {
                yield_to_others();
                while !stop.load(Ordering::Relaxed) {
                    let Some(job) = take(&queue) else { break };
                    // A damaged file must not take the program down with it.
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        measure(&job.path, &job.key, &job.exif, &store).map_err(|e| format!("{e:#}"))
                    }))
                    .unwrap_or_else(|_| Err("this file could not be measured".into()));
                    if tx.send((job.id, result)).is_err() {
                        break;
                    }
                    wake();
                }
            });
        }
        Self { queue, stop, done }
    }
    pub fn first(&self, ids: Vec<usize>) {
        self.queue.lock().unwrap_or_else(|e| e.into_inner()).first = ids;
    }
}

impl Drop for Workers {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn take(queue: &Mutex<Queue>) -> Option<Job> {
    let mut q = queue.lock().unwrap_or_else(|e| e.into_inner());
    while !q.first.is_empty() {
        let id = q.first.remove(0);
        if let Some(job) = q.jobs.get_mut(id).and_then(Option::take) {
            return Some(job);
        }
    }
    while q.next < q.jobs.len() {
        let i = q.next;
        q.next += 1;
        if let Some(job) = q.jobs[i].take() {
            return Some(job);
        }
    }
    None
}

fn yield_to_others() {
    #[cfg(windows)]
    // SAFETY: changes only the priority of the thread that calls it.
    unsafe {
        use windows::Win32::System::Threading::*;
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_sort_like_people_do() {
        let mut v = ["IMG_10.jpg", "img_9.jpg", "IMG_2 (1).jpg", "IMG_2.jpg", "a.jpg"];
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(v, ["a.jpg", "IMG_2.jpg", "IMG_2 (1).jpg", "img_9.jpg", "IMG_10.jpg"]);
    }
}
