//! Gets photos out again: copies, moves, small JPEGs, a list, a table, a gallery for clients.
//! No file is ever overwritten.

use anyhow::{Context, Result, bail};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::advice::{Fix, Report};
use crate::analysis::Analysis;
use crate::decode;
use crate::develop;
use crate::engine::Photo;
use crate::exif_info::{self, ExifInfo, civil, trim};
use crate::store::{LABELS, Marks};
use crate::xmp;

/// Subfolder for rejected photos.
pub const REJECTED: &str = "_Rejected";

#[derive(Clone)]
pub struct Item {
    pub path: PathBuf,
    pub raw: Option<PathBuf>,
    pub marks: Marks,
    pub exif: ExifInfo,
    pub fix: Fix,
}

impl Item {
    pub fn of(p: &Photo) -> Self {
        Self {
            path: p.path.clone(),
            raw: p.raw.clone(),
            marks: p.marks,
            exif: p.exif.clone(),
            fix: p.report.as_ref().map(|r| r.fix).unwrap_or_default(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum How {
    Copy,
    Move,
    /// New JPEG files, smaller and with the suggested settings if wanted.
    Jpeg,
}

#[derive(Clone)]
pub struct Options {
    pub to: PathBuf,
    pub how: How,
    /// With {name}, {n}, {date}, {time} and {stars}.
    pub rename: String,
    pub with_raw: bool,
    /// Put stars and labels where other programs can read them.
    pub marks: bool,
    pub long_side: Option<u32>,
    pub quality: u8,
    pub apply_fix: bool,
}

#[derive(Default)]
pub struct Progress {
    pub done: AtomicUsize,
    pub stop: AtomicBool,
}

#[derive(Default, Debug)]
pub struct Outcome {
    pub done: usize,
    pub errors: Vec<String>,
}

pub fn run(items: &[Item], o: &Options, progress: &Progress) -> Result<Outcome> {
    std::fs::create_dir_all(&o.to).with_context(|| format!("{} cannot be made", o.to.display()))?;
    let mut out = Outcome::default();
    for (i, item) in items.iter().enumerate() {
        if progress.stop.load(Ordering::Relaxed) {
            break;
        }
        match one(item, i + 1, o) {
            Ok(()) => out.done += 1,
            Err(e) => out.errors.push(format!("{}: {e:#}", item.path.display())),
        }
        progress.done.fetch_add(1, Ordering::Relaxed);
    }
    Ok(out)
}

fn one(item: &Item, number: usize, o: &Options) -> Result<()> {
    let stem = new_name(&o.rename, item, number);
    let ending = |p: &Path| p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    if o.how == How::Jpeg {
        let mut img = decode::load(&item.path, &item.exif)?;
        if let Some(long) = o.long_side {
            img = decode::resize(&img, long);
        }
        if o.apply_fix {
            img = develop::apply(&img, &item.fix);
        }
        let mut data = decode::encode_jpeg(&img, o.quality);
        if let Some(camera) = exif_info::for_copy(&item.path) {
            // Camera data comes first of all, right after the start.
            data.splice(2..2, camera);
        }
        if o.marks {
            data = xmp::embed(&data, item.marks)?;
        }
        let target = free_name(&o.to, &stem, &[".jpg".into()]).with_extension_of(".jpg");
        return write_new(&target, &data);
    }
    let mut files = vec![&item.path];
    files.extend(item.raw.as_ref().filter(|_| o.with_raw || o.how == How::Move));
    // Both files of a pair must keep the same name, so a free one is looked for together.
    let endings: Vec<String> = files.iter().map(|f| ending(f)).collect();
    let base = free_name(&o.to, &stem, &endings);
    for (file, end) in files.iter().zip(&endings) {
        let target = base.with_extension_of(end);
        let old_side = xmp::sidecar(file);
        let new_side = xmp::sidecar(&target);
        if o.how == How::Move {
            relocate(file, &target)?;
            if old_side.exists() && !new_side.exists() {
                relocate(&old_side, &new_side)?;
            }
            continue;
        }
        let embedded = (o.marks && decode::is_jpeg(file))
            .then(|| std::fs::read(file).ok().and_then(|d| xmp::embed(&d, item.marks).ok()))
            .flatten();
        match embedded {
            Some(data) => write_new(&target, &data)?,
            None => copy_new(file, &target)?,
        }
        if old_side.exists() && !new_side.exists() {
            copy_new(&old_side, &new_side)?;
        }
        if o.marks && !decode::is_jpeg(file) {
            xmp::write_sidecar(&target, item.marks, None)?;
        }
    }
    Ok(())
}

fn new_name(pattern: &str, item: &Item, number: usize) -> String {
    let stem = item.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let (date, time) =
        item.exif.taken.map(civil).map_or(("undated".into(), String::new()), |(y, mo, d, h, mi, s)| {
            (format!("{y:04}-{mo:02}-{d:02}"), format!("{h:02}{mi:02}{s:02}"))
        });
    let name = pattern
        .replace("{name}", &stem)
        .replace("{n}", &format!("{number:04}"))
        .replace("{date}", &date)
        .replace("{time}", &time)
        .replace("{stars}", &item.marks.stars.to_string());
    let clean: String =
        name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '-' } else { c }).collect();
    let clean = clean.trim().trim_end_matches('.');
    if clean.is_empty() { stem } else { clean.to_string() }
}

struct Base {
    dir: PathBuf,
    stem: String,
}
impl Base {
    fn with_extension_of(&self, ending: &str) -> PathBuf {
        self.dir.join(format!("{}{ending}", self.stem))
    }
}

/// "IMG_1", or "IMG_1 (2)" when that is taken.
fn free_name(dir: &Path, stem: &str, endings: &[String]) -> Base {
    let mut base = Base { dir: dir.to_path_buf(), stem: stem.to_string() };
    let mut n = 2;
    while endings.iter().any(|e| base.with_extension_of(e).exists()) {
        base.stem = format!("{stem} ({n})");
        n += 1;
    }
    base
}

fn write_new(to: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut f =
        std::fs::File::create_new(to).with_context(|| format!("{} cannot be written", to.display()))?;
    if let Err(e) = f.write_all(data) {
        drop(f);
        let _ = std::fs::remove_file(to);
        return Err(e.into());
    }
    Ok(())
}

fn copy_new(from: &Path, to: &Path) -> Result<()> {
    if to.exists() {
        bail!("{} exists already", to.display());
    }
    let size = from.metadata()?.len();
    let copied = std::fs::copy(from, to);
    if copied.as_ref().ok() != Some(&size) {
        let _ = std::fs::remove_file(to);
        copied?;
        bail!("the copy is not complete");
    }
    Ok(())
}

/// Moves a file. To another disk it is copied, checked, and only then removed.
fn relocate(from: &Path, to: &Path) -> Result<()> {
    if to.exists() {
        bail!("{} exists already", to.display());
    }
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    copy_new(from, to)?;
    if let Ok(time) = from.metadata().and_then(|m| m.modified()) {
        // The date is part of how a photo is recognised.
        let _ = std::fs::File::options().write(true).open(to).and_then(|f| f.set_modified(time));
    }
    std::fs::remove_file(from).context("copied, but the original could not be removed")
}

/// Names for the search field of another program.
pub fn name_list<'a>(photos: impl Iterator<Item = &'a Photo>) -> String {
    photos.map(Photo::stem).collect::<Vec<_>>().join(", ")
}

/// Finds the photos that a client has named in a message. Endings, case and extra words do not matter.
pub fn match_list(text: &str, photos: &[Photo]) -> Vec<usize> {
    let text = text.to_lowercase();
    let part = |c: char| c.is_alphanumeric() || c == '_';
    photos
        .iter()
        .enumerate()
        .filter(|(_, p)| {
            let stem = p.stem().to_lowercase();
            !stem.is_empty()
                && text.match_indices(&stem).any(|(at, _)| {
                    // "IMG_12" is not meant when the list says "IMG_123".
                    let after = &text[at + stem.len()..];
                    !text[..at].ends_with(part) && !after.starts_with(part) && !after.starts_with(" (")
                })
        })
        .map(|(i, _)| i)
        .collect()
}

pub fn csv<'a>(photos: impl Iterator<Item = &'a Photo>) -> String {
    let quote = |s: &str| {
        // A leading sign would make a spreadsheet run the text as a formula.
        let s = if s.starts_with(['=', '+', '-', '@']) { format!("'{s}") } else { s.to_string() };
        format!("\"{}\"", s.replace('"', "\"\""))
    };
    let mut out = String::from(
        "\u{feff}file,flag,stars,label,score,after fixes,verdict,problems,settings,camera,lens,shutter,aperture,iso,focal length,width,height,blur px,noise\r\n",
    );
    for p in photos {
        let empty = Analysis::default();
        let a = p.analysis.as_deref().unwrap_or(&empty);
        let r = p.report.as_ref();
        let problems = r.map(|r| r.findings.iter().map(|f| f.kind.label()).collect::<Vec<_>>().join("; "));
        let sliders =
            r.map(|r| r.fix.sliders().iter().map(|(n, v)| format!("{n} {v}")).collect::<Vec<_>>().join("; "));
        let _ = write!(
            out,
            "{},{},{},{},{:.0},{:.0},{},{},{},{},{},{},{},{},{},{},{},{:.2},{:.2}\r\n",
            quote(&p.name),
            ["rejected", "", "picked"][(p.marks.flag + 1) as usize % 3],
            p.marks.stars,
            if p.marks.label > 0 { LABELS[p.marks.label as usize % 6] } else { "" },
            r.map_or(0.0, |r| r.score),
            r.map_or(0.0, |r| r.after),
            quote(r.map_or("", Report::verdict)),
            quote(&problems.unwrap_or_default()),
            quote(&sliders.unwrap_or_default()),
            quote(&p.exif.camera()),
            quote(&p.exif.lens),
            quote(&p.exif.shutter_text().unwrap_or_default()),
            p.exif.aperture.map(trim).unwrap_or_default(),
            p.exif.iso.map(|i| i.to_string()).unwrap_or_default(),
            p.exif.focal.map(trim).unwrap_or_default(),
            a.width,
            a.height,
            a.blur.best,
            a.noise.luma,
        );
    }
    out
}

/// One web page with small copies of the photos. The client clicks the ones they like and sends
/// the list back, which `match_list` reads. Works from an e-mail attachment, without internet.
pub fn gallery(items: &[Item], title: &str, to: &Path, progress: &Progress) -> Result<Outcome> {
    let escape =
        |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let mut out = Outcome::default();
    let mut page = include_str!("../assets/gallery.html").replace("{title}", &escape(title));
    let mut cards = String::new();
    for item in items {
        if progress.stop.load(Ordering::Relaxed) {
            bail!("stopped");
        }
        match decode::load(&item.path, &item.exif) {
            Ok(img) => {
                let small = decode::resize(&img, 1100);
                let name =
                    item.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let _ = writeln!(
                    cards,
                    "<button type=\"button\" class=\"p\" data-name=\"{0}\" aria-pressed=\"false\"><img alt=\"{0}\" width=\"{1}\" height=\"{2}\" src=\"data:image/jpeg;base64,{3}\"><span>{0}</span></button>",
                    escape(&name),
                    small.width(),
                    small.height(),
                    base64(&decode::encode_jpeg(&small, 78)),
                );
                out.done += 1;
            }
            Err(e) => out.errors.push(format!("{}: {e:#}", item.path.display())),
        }
        progress.done.fetch_add(1, Ordering::Relaxed);
    }
    page = page.replace("{cards}", &cards);
    std::fs::write(to, page).with_context(|| format!("{} cannot be written", to.display()))?;
    Ok(out)
}

fn base64(d: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(d.len().div_ceil(3) * 4);
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { ABC[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn item(path: PathBuf, raw: Option<PathBuf>) -> Item {
        let marks = Marks { flag: 1, stars: 4, label: 0 };
        Item {
            path,
            raw,
            marks,
            exif: ExifInfo { taken: Some(1_798_561_205_000), ..Default::default() },
            fix: Fix::default(),
        }
    }
    fn options(to: PathBuf, how: How) -> Options {
        Options {
            to,
            how,
            rename: "{name}".into(),
            with_raw: true,
            marks: true,
            long_side: Some(50),
            quality: 85,
            apply_fix: true,
        }
    }
    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn copies_never_replace_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let (a, raw, to) = (dir.path().join("a.jpg"), dir.path().join("a.cr3"), dir.path().join("out"));
        let img = image::RgbImage::from_pixel(100, 80, image::Rgb([9, 90, 200]));
        fs::write(&a, decode::encode_jpeg(&img, 90)).unwrap();
        fs::write(&raw, b"raw").unwrap();
        let before = fs::read(&a).unwrap();
        let items = [item(a.clone(), Some(raw))];
        for _ in 0..2 {
            let r = run(&items, &options(to.clone(), How::Copy), &Progress::default()).unwrap();
            assert_eq!((r.done, r.errors.len()), (1, 0), "{:?}", r.errors);
        }
        assert_eq!(names(&to), ["a (2).cr3", "a (2).jpg", "a (2).xmp", "a.cr3", "a.jpg", "a.xmp"]);
        assert_eq!(fs::read(&a).unwrap(), before);
        assert_eq!(xmp::read(&to.join("a.jpg")).unwrap().stars, 4);
        let r = run(&items, &options(to.clone(), How::Jpeg), &Progress::default()).unwrap();
        assert_eq!(r.done, 1);
        assert_eq!(image::image_dimensions(to.join("a (3).jpg")).unwrap(), (50, 40));
    }

    #[test]
    fn a_move_takes_the_pair_and_its_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let (a, raw, to) = (dir.path().join("b.jpg"), dir.path().join("b.nef"), dir.path().join("out"));
        for f in [&a, &raw, &dir.path().join("b.xmp")] {
            fs::write(f, b"x").unwrap();
        }
        run(&[item(a, Some(raw))], &options(to.clone(), How::Move), &Progress::default()).unwrap();
        assert_eq!(names(&to), ["b.jpg", "b.nef", "b.xmp"]);
        assert_eq!(names(dir.path()), ["out"]);
    }

    #[test]
    fn names_follow_the_pattern() {
        let i = item("x/IMG:7.jpg".into(), None);
        assert_eq!(new_name("{date}_{n}_{stars}", &i, 12), "2026-12-29_0012_4");
        assert_eq!(new_name("../{name}", &item("IMG_7.jpg".into(), None), 1), "..-IMG_7");
        assert_eq!(new_name("  ", &item("IMG_7.jpg".into(), None), 1), "IMG_7");
    }

    #[test]
    fn a_new_jpeg_keeps_the_camera_data_but_not_the_place() {
        use ::exif::{Context, Field, In, Rational, Tag, Value};
        let dir = tempfile::tempdir().unwrap();
        let ascii = |s: &str| Value::Ascii(vec![s.as_bytes().to_vec()]);
        let angle = Value::Rational([42, 40, 0].map(|num| Rational { num, denom: 1 }).to_vec());
        let fields = [
            (Tag::Model, ascii("Example M1")),
            (Tag::Copyright, ascii("Somebody")),
            (Tag::Orientation, Value::Short(vec![6])),
            (Tag::DateTimeOriginal, ascii("2026:12:12 08:30:15")),
            (Tag::ExposureTime, Value::Rational(vec![Rational { num: 1, denom: 400 }])),
            (Tag(Context::Gps, 1), ascii("N")),
            (Tag::GPSLatitude, angle),
        ]
        .map(|(tag, value)| Field { tag, ifd_num: In::PRIMARY, value });
        let mut writer = ::exif::experimental::Writer::new();
        fields.iter().for_each(|f| writer.push_field(f));
        let mut body = std::io::Cursor::new(Vec::new());
        writer.write(&mut body, true).unwrap();
        let mut segment = vec![0xff, 0xe1];
        segment.extend((body.get_ref().len() as u16 + 8).to_be_bytes());
        segment.extend(b"Exif\0\0");
        segment.extend(body.into_inner());
        let mut jpeg = decode::encode_jpeg(&image::RgbImage::new(100, 80), 90);
        jpeg.splice(2..2, segment);
        let (from, to) = (dir.path().join("a.jpg"), dir.path().join("out"));
        fs::write(&from, jpeg).unwrap();

        let mut it = item(from.clone(), None);
        it.exif = exif_info::read(&from);
        assert!(it.exif.gps && it.exif.orientation == 6);
        assert_eq!(
            run(&[it.clone()], &options(to.clone(), How::Jpeg), &Progress::default()).unwrap().done,
            1
        );
        let new = exif_info::read(&to.join("a.jpg"));
        assert_eq!((new.model.as_str(), new.taken, new.shutter), ("Example M1", it.exif.taken, Some(0.0025)));
        assert!(!new.gps && new.orientation == 1);
        assert!(fs::read(to.join("a.jpg")).unwrap().windows(8).any(|w| w == b"Somebody"));
        // The marks are there as well, and the picture stands upright.
        assert_eq!(xmp::read(&to.join("a.jpg")).unwrap().stars, 4);
        assert_eq!(image::image_dimensions(to.join("a.jpg")).unwrap(), (40, 50));

        let page = dir.path().join("page.html");
        assert_eq!(gallery(&[it], "A & <b>", &page, &Progress::default()).unwrap().done, 1);
        let html = fs::read_to_string(&page).unwrap();
        assert!(
            html.contains("A &amp; &lt;b&gt;")
                && html.contains("data-name=\"a\"")
                && !html.contains("{cards}")
        );
    }

    #[test]
    fn base64_is_right() {
        assert_eq!(
            [&b""[..], b"f", b"fo", b"foo", b"foob"].map(base64),
            ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYg=="]
        );
    }
}
