//! Turns a photo file into upright sRGB pixels.
//!
//! RAW files are not developed here. Every camera stores a finished JPEG inside its RAW
//! file, and that is what gets shown and measured, like the preview on the camera itself.

use anyhow::{Context, Result, bail};
use image::{DynamicImage, ImageDecoder, ImageReader, Limits, RgbImage, metadata::Orientation};
use std::fs::File;
use std::io::Cursor;
use std::path::Path;

use crate::exif_info::ExifInfo;

pub const RAW: &[&str] = &[
    "cr2", "cr3", "crw", "nef", "nrw", "arw", "srf", "sr2", "dng", "raf", "orf", "rw2", "pef", "srw", "3fr",
    "fff", "iiq", "mos", "mrw", "rwl", "gpr", "erf", "kdc", "dcr",
];
const PLAIN: &[&str] = &["jpg", "jpeg", "jpe", "jfif", "png", "webp", "tif", "tiff", "bmp"];
/// Read through the picture codecs of Windows, when they are installed.
const SYSTEM: &[&str] = &["heic", "heif", "hif", "avif", "jxl"];

pub fn extension(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}
pub fn is_raw(path: &Path) -> bool {
    RAW.contains(&extension(path).as_str())
}
pub fn is_jpeg(path: &Path) -> bool {
    matches!(extension(path).as_str(), "jpg" | "jpeg" | "jpe" | "jfif")
}
pub fn is_photo(path: &Path) -> bool {
    let ext = extension(path);
    let ext = ext.as_str();
    RAW.contains(&ext) || PLAIN.contains(&ext) || (cfg!(windows) && SYSTEM.contains(&ext))
}

/// The whole photo, upright, in sRGB.
pub fn load(path: &Path, exif: &ExifInfo) -> Result<RgbImage> {
    let ext = extension(path);
    if SYSTEM.contains(&ext.as_str()) {
        return system_codec(path);
    }
    if is_raw(path) {
        let file = File::open(path)?;
        // SAFETY: the map is only read, and dropped before this function returns.
        let data = unsafe { memmap2::Mmap::map(&file)? };
        if let Some(start) = largest_jpeg(&data) {
            // The camera writes the direction into the RAW file, and not always into the preview.
            return decode(&data[start..], Some(exif.orientation));
        }
        return system_codec(path).context("this RAW file holds no preview that can be read");
    }
    let data = std::fs::read(path)?;
    if is_jpeg(path) && is_cut_off(&data) {
        bail!("The end of this file is missing. Copy it from the card again.");
    }
    decode(&data, None)
}

/// A JPEG whose copy was interrupted still opens, with a grey area at the bottom.
fn is_cut_off(d: &[u8]) -> bool {
    let mut i = 2;
    while d.get(i) == Some(&0xff) && i + 4 <= d.len() {
        let len = u16::from_be_bytes([d[i + 2], d[i + 3]]) as usize;
        i += 2 + len;
        if d.get(i + 1) == Some(&0xda) {
            // The mark for the end must come after the picture data has begun.
            return memchr::memmem::rfind(&d[i..], &[0xff, 0xd9]).is_none();
        }
    }
    i >= d.len()
}

/// `turn` is the EXIF orientation to use when the picture itself has none.
fn decode(data: &[u8], turn: Option<u16>) -> Result<RgbImage> {
    let mut reader = ImageReader::new(Cursor::new(data)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(2 << 30);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let icc = decoder.icc_profile().ok().flatten();
    let mut orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    if orientation == Orientation::NoTransforms
        && let Some(o) = turn.and_then(|t| Orientation::from_exif(t as u8))
    {
        orientation = o;
    }
    let mut img = DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(orientation);
    let mut rgb = flatten(img);
    if let Some(icc) = icc {
        to_srgb(&mut rgb, &icc);
    }
    Ok(rgb)
}

/// Transparent pictures are put on white, as a browser or a print would show them.
fn flatten(img: DynamicImage) -> RgbImage {
    if !img.color().has_alpha() {
        return img.into_rgb8();
    }
    let rgba = img.into_rgba8();
    let mut out = RgbImage::new(rgba.width(), rgba.height());
    for (o, p) in out.pixels_mut().zip(rgba.pixels()) {
        let a = p[3] as u32;
        for c in 0..3 {
            o[c] = ((p[c] as u32 * a + 255 * (255 - a) + 127) / 255) as u8;
        }
    }
    out
}

/// Phones save in Display P3 and many cameras in Adobe RGB. Shown as they are, they look dull.
fn to_srgb(img: &mut RgbImage, icc: &[u8]) {
    use moxcms::{ColorProfile, DataColorSpace, Layout, TransformOptions};
    let Ok(profile) = ColorProfile::new_from_slice(icc) else { return };
    if profile.color_space != DataColorSpace::Rgb {
        return;
    }
    let srgb = ColorProfile::new_srgb();
    let near = |a: moxcms::Xyzd, b: moxcms::Xyzd| {
        (a.x - b.x).abs() < 0.003 && (a.y - b.y).abs() < 0.003 && (a.z - b.z).abs() < 0.003
    };
    if near(profile.red_colorant, srgb.red_colorant) && near(profile.green_colorant, srgb.green_colorant) {
        return;
    }
    let Ok(transform) =
        profile.create_transform_8bit(Layout::Rgb, &srgb, Layout::Rgb, TransformOptions::default())
    else {
        return;
    };
    let row = img.width() as usize * 3;
    let mut line = vec![0u8; row];
    for chunk in img.as_mut().chunks_exact_mut(row) {
        if transform.transform(chunk, &mut line).is_ok() {
            chunk.copy_from_slice(&line);
        }
    }
}

/// Where the biggest JPEG in a RAW file begins. The files of all makers are laid out
/// differently, but each preview is a complete JPEG, so it can be found by its own header.
pub fn largest_jpeg(data: &[u8]) -> Option<usize> {
    let mut best: Option<(u64, usize)> = None;
    for start in memchr::memmem::find_iter(data, &[0xff, 0xd8, 0xff]) {
        if let Some((w, h)) = jpeg_size(&data[start..]) {
            let area = w as u64 * h as u64;
            if area >= 160 * 120 && best.is_none_or(|(a, _)| area > a) {
                best = Some((area, start));
            }
        }
    }
    best.map(|(_, start)| start)
}

/// Size of an ordinary JPEG. The sensor data of some cameras is a lossless JPEG, which has
/// another frame header and is refused here.
fn jpeg_size(d: &[u8]) -> Option<(u16, u16)> {
    let mut i = 2;
    let mut size = None;
    for _ in 0..200 {
        if *d.get(i)? != 0xff {
            return None;
        }
        let marker = *d.get(i + 1)?;
        if marker == 0xff {
            i += 1;
            continue;
        }
        let len = u16::from_be_bytes([*d.get(i + 2)?, *d.get(i + 3)?]) as usize;
        if len < 2 {
            return None;
        }
        match marker {
            0xc0..=0xc2 => {
                let s = d.get(i + 4..i + 10)?;
                if s[0] != 8 || !matches!(s[5], 1 | 3) {
                    return None;
                }
                size = Some((u16::from_be_bytes([s[3], s[4]]), u16::from_be_bytes([s[1], s[2]])));
            }
            0xda => return size.filter(|(w, h)| *w > 0 && *h > 0),
            0xc4 | 0xcc | 0xdb..=0xdd | 0xe0..=0xef | 0xfe => {}
            _ => return None,
        }
        i += 2 + len;
    }
    None
}

/// Quality setting a JPEG was saved with, read back from its quantisation table.
pub fn jpeg_quality(path: &Path) -> Option<u8> {
    use std::io::Read;
    if !is_jpeg(path) {
        return None;
    }
    let mut d = Vec::new();
    File::open(path).ok()?.take(512 * 1024).read_to_end(&mut d).ok()?;
    let mut i = 2;
    while d.get(i) == Some(&0xff) {
        let marker = *d.get(i + 1)?;
        let len = u16::from_be_bytes([*d.get(i + 2)?, *d.get(i + 3)?]) as usize;
        if marker == 0xdb {
            let table = d.get(i + 4..i + 2 + len)?;
            if table[0] != 0 {
                return None;
            }
            // The standard luminance table adds up to 3688 at quality 50.
            let sum: u32 = table.get(1..65)?.iter().map(|v| *v as u32).sum();
            let scale = sum as f32 * 100.0 / 3688.0;
            let q = if scale <= 100.0 { (200.0 - scale) / 2.0 } else { 5000.0 / scale };
            return Some(q.round().clamp(1.0, 100.0) as u8);
        }
        if marker == 0xda || len < 2 {
            return None;
        }
        i += 2 + len;
    }
    None
}

pub fn resize(img: &RgbImage, long: u32) -> RgbImage {
    let (w, h) = img.dimensions();
    let side = w.max(h);
    if side <= long {
        return img.clone();
    }
    let f = long as f64 / side as f64;
    let (nw, nh) = (((w as f64 * f).round() as u32).max(1), ((h as f64 * f).round() as u32).max(1));
    resize_to(img, nw, nh)
}

pub fn resize_to(img: &RgbImage, w: u32, h: u32) -> RgbImage {
    use fast_image_resize as fir;
    let src = fir::images::ImageRef::new(img.width(), img.height(), img.as_raw(), fir::PixelType::U8x3);
    let mut dst = fir::images::Image::new(w, h, fir::PixelType::U8x3);
    let options =
        fir::ResizeOptions::new().resize_alg(fir::ResizeAlg::Convolution(fir::FilterType::CatmullRom));
    match src.map(|s| fir::Resizer::new().resize(&s, &mut dst, &options)) {
        Ok(Ok(())) => RgbImage::from_raw(w, h, dst.into_vec()).expect("size matches"),
        _ => image::imageops::thumbnail(img, w, h),
    }
}

pub fn encode_jpeg(img: &RgbImage, quality: u8) -> Vec<u8> {
    let mut out = Vec::new();
    // Writing to memory cannot fail for a valid picture.
    let _ = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality).encode_image(img);
    out
}

pub fn decode_small(data: &[u8]) -> Result<RgbImage> {
    Ok(image::load_from_memory(data)?.into_rgb8())
}

#[cfg(windows)]
fn system_codec(path: &Path) -> Result<RgbImage> {
    use windows::Win32::Foundation::GENERIC_READ;
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;
    use windows::core::HSTRING;
    // SAFETY: plain COM calls; every buffer is as long as the size that is passed with it.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let decoder = factory
            .CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)
            .context("Windows has no codec for this file. For HEIC, install \"HEIF Image Extensions\" from the Microsoft Store")?;
        let frame = decoder.GetFrame(0)?;
        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(
            &frame,
            &GUID_WICPixelFormat24bppRGB,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let (mut w, mut h) = (0, 0);
        converter.GetSize(&mut w, &mut h)?;
        if w == 0 || h == 0 || w as u64 * h as u64 > 400_000_000 {
            bail!("unusual picture size {w} x {h}");
        }
        let mut data = vec![0u8; w as usize * h as usize * 3];
        converter.CopyPixels(std::ptr::null(), w * 3, &mut data)?;
        RgbImage::from_raw(w, h, data).context("picture data has the wrong length")
    }
}
#[cfg(not(windows))]
fn system_codec(_: &Path) -> Result<RgbImage> {
    bail!("this format cannot be read on this system")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo(w: u32, h: u32) -> RgbImage {
        RgbImage::from_fn(w, h, |x, y| image::Rgb([(x * 255 / w) as u8, (y * 255 / h) as u8, 90]))
    }

    #[test]
    fn finds_the_big_preview_in_a_raw_file() {
        let mut raw = vec![0x49, 0x49, 0x2a, 0, 8, 0, 0, 0];
        raw.extend(encode_jpeg(&photo(200, 150), 80));
        raw.extend([0xff, 0xd8, 0xff, 0xc3, 0, 11, 14, 0x20, 0, 0x30, 0, 1]); // lossless sensor data
        let at = raw.len();
        raw.extend(encode_jpeg(&photo(900, 600), 80));
        raw.extend([7; 500]);
        assert_eq!(largest_jpeg(&raw), Some(at));
        assert_eq!(decode(&raw[at..], Some(6)).unwrap().dimensions(), (600, 900));
    }

    #[test]
    fn broken_files_give_an_error() {
        assert!(decode(&[0xff, 0xd8, 0xff, 0xe0, 0, 4], None).is_err());
        let whole = encode_jpeg(&photo(300, 200), 90);
        assert!(!is_cut_off(&whole));
        assert!(is_cut_off(&whole[..whole.len() / 2]) && is_cut_off(&whole[..30]));
        assert_eq!(largest_jpeg(&[0xff, 0xd8, 0xff]), None);
        assert_eq!(largest_jpeg(&[0xff, 0xd8, 0xff, 0xe0, 0xff, 0xff, 0]), None);
    }

    #[test]
    fn reads_the_jpeg_quality_back() {
        let dir = tempfile::tempdir().unwrap();
        for q in [35u8, 60, 92] {
            let path = dir.path().join("a.jpg");
            std::fs::write(&path, encode_jpeg(&photo(64, 64), q)).unwrap();
            let got = jpeg_quality(&path).unwrap();
            assert!(got.abs_diff(q) <= 2, "{q} was read as {got}");
        }
    }
}
