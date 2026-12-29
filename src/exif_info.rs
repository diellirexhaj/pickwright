//! Camera settings, read from the photo.

use exif::{Exif, In, Value};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufReader, Cursor, Read};
use std::path::Path;

use crate::decode;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExifInfo {
    /// Milliseconds since 1970 in the camera's own time.
    pub taken: Option<i64>,
    pub make: String,
    pub model: String,
    pub lens: String,
    pub iso: Option<u32>,
    /// Seconds.
    pub shutter: Option<f64>,
    pub aperture: Option<f64>,
    pub focal: Option<f64>,
    pub focal35: Option<f64>,
    pub bias: Option<f64>,
    pub flash: Option<bool>,
    pub orientation: u16,
    pub gps: bool,
}

impl ExifInfo {
    pub fn camera(&self) -> String {
        // "Canon" + "Canon EOS R6" should not become "Canon Canon EOS R6".
        let first = self.make.split_whitespace().next().unwrap_or("");
        if first.is_empty() || self.model.to_lowercase().starts_with(&first.to_lowercase()) {
            self.model.clone()
        } else {
            format!("{first} {}", self.model).trim().to_string()
        }
    }
    pub fn shutter_text(&self) -> Option<String> {
        self.shutter.map(shutter_text)
    }
    /// 1/200 s · f/2.8 · ISO 400 · 85 mm
    pub fn line(&self) -> String {
        let mut parts = Vec::new();
        parts.extend(self.shutter_text());
        parts.extend(self.aperture.map(|a| format!("f/{}", trim(a))));
        parts.extend(self.iso.map(|i| format!("ISO {i}")));
        parts.extend(self.focal.map(|f| format!("{} mm", trim(f))));
        parts.join("  ·  ")
    }
}

pub fn shutter_text(s: f64) -> String {
    if s >= 0.35 { format!("{} s", trim(s)) } else { format!("1/{} s", (1.0 / s).round()) }
}
pub fn trim(v: f64) -> String {
    let s = format!("{v:.1}");
    s.strip_suffix(".0").map(str::to_string).unwrap_or(s)
}

pub fn read(path: &Path) -> ExifInfo {
    read_with_thumb(path, false).0
}

/// The camera data and, when asked, the tiny preview that most cameras put next to it.
pub fn read_with_thumb(path: &Path, thumb: bool) -> (ExifInfo, Option<Vec<u8>>) {
    let mut info = ExifInfo { orientation: 1, ..Default::default() };
    let mut small = None;
    for exif in parse(path) {
        fill(&mut info, &exif);
        if thumb && small.is_none() {
            small = thumbnail(&exif);
        }
    }
    (info, small)
}

/// Camera, settings, date and author of a photo as a segment for a new JPEG. The location stays
/// out, because such files are sent to other people, and so does the turn, which is applied.
pub fn for_copy(path: &Path) -> Option<Vec<u8>> {
    const TIFF: [u16; 5] = [0x010f, 0x0110, 0x0132, 0x013b, 0x8298];
    const EXIF: [u16; 20] = [
        0x829a, 0x829d, 0x8822, 0x8827, 0x9003, 0x9004, 0x9010, 0x9011, 0x9012, 0x9204, 0x9207, 0x9209,
        0x920a, 0x9290, 0x9291, 0x9292, 0xa403, 0xa405, 0xa433, 0xa434,
    ];
    let mut fields: Vec<exif::Field> = Vec::new();
    for exif in parse(path) {
        for f in exif.fields().filter(|f| f.ifd_num == In::PRIMARY) {
            let n = f.tag.number();
            let context = match n {
                _ if TIFF.contains(&n) => exif::Context::Tiff,
                _ if EXIF.contains(&n) => exif::Context::Exif,
                _ => continue,
            };
            let known = matches!(
                f.value,
                Value::Ascii(_) | Value::Short(_) | Value::Long(_) | Value::Rational(_) | Value::SRational(_)
            );
            if known && fields.iter().all(|o| o.tag.number() != n) {
                fields.push(exif::Field {
                    tag: exif::Tag(context, n),
                    ifd_num: In::PRIMARY,
                    value: f.value.clone(),
                });
            }
        }
    }
    if fields.is_empty() {
        return None;
    }
    let mut writer = exif::experimental::Writer::new();
    fields.iter().for_each(|f| writer.push_field(f));
    let mut body = Cursor::new(Vec::new());
    writer.write(&mut body, true).ok()?;
    let body = body.into_inner();
    let len = u16::try_from(body.len() + 8).ok()?;
    let mut out = vec![0xff, 0xe1];
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(b"Exif\0\0");
    out.extend_from_slice(&body);
    Some(out)
}

fn parse(path: &Path) -> Vec<Exif> {
    let reader = exif::Reader::new();
    let Ok(file) = File::open(path) else { return vec![] };
    if !decode::is_raw(path) {
        return reader.read_from_container(&mut BufReader::new(file)).into_iter().collect();
    }
    let mut data = Vec::new();
    // Everything needed sits near the front, also in files of 100 MB.
    if file.take(24 << 20).read_to_end(&mut data).is_err() || data.len() < 16 {
        return vec![];
    }
    let mut found = Vec::new();
    if &data[4..8] == b"ftyp" {
        // Canon CR3: each part of the camera data is its own small TIFF in a CMT box.
        for tag in [b"CMT1", b"CMT2"] {
            if let Some(at) = memchr::memmem::find(&data, tag)
                && at >= 4
            {
                let len =
                    u32::from_be_bytes([data[at - 4], data[at - 3], data[at - 2], data[at - 1]]) as usize;
                if let Some(body) = data.get(at + 4..(at + len).saturating_sub(4)) {
                    found.extend(reader.read_raw(body.to_vec()));
                }
            }
        }
        return found;
    }
    if data.starts_with(b"FUJIFILM") {
        if let Some(at) = decode::largest_jpeg(&data) {
            found.extend(reader.read_from_container(&mut Cursor::new(&data[at..])));
        }
        return found;
    }
    // Olympus and Panasonic write a normal TIFF with their own number in the header.
    if matches!(&data[..2], b"II") {
        data[2] = 0x2a;
        data[3] = 0;
    }
    found.extend(reader.read_raw(data));
    found
}

fn fill(info: &mut ExifInfo, exif: &Exif) {
    // By number alone: in a CR3 the same tags arrive in another place than usual.
    let get =
        |n: u16| exif.fields().find(|f| f.tag.number() == n && f.ifd_num == In::PRIMARY).map(|f| &f.value);
    let text = |n: u16| match get(n) {
        Some(Value::Ascii(v)) => v
            .iter()
            .map(|s| String::from_utf8_lossy(s).trim_matches(['\0', ' ']).to_string())
            .find(|s| !s.is_empty()),
        _ => None,
    };
    let num = |n: u16| {
        match get(n)? {
            Value::Rational(v) => v.first().map(|r| r.to_f64()),
            Value::SRational(v) => v.first().map(|r| r.to_f64()),
            v => v.get_uint(0).map(|u| u as f64),
        }
        .filter(|v| v.is_finite())
    };
    let positive = |n: u16| num(n).filter(|v| *v > 0.0);

    if let Some(t) =
        text(0x9003).or_else(|| text(0x9004)).or_else(|| text(0x0132)).and_then(|t| parse_time(&t))
    {
        let sub = text(0x9291)
            .and_then(|s| format!("0.{}", s.trim()).parse::<f64>().ok())
            .map_or(0, |f| (f * 1000.0) as i64);
        info.taken = Some(t * 1000 + sub);
    }
    if let Some(v) = text(0x010f) {
        info.make = v;
    }
    if let Some(v) = text(0x0110) {
        info.model = v;
    }
    if let Some(v) = text(0xa434) {
        info.lens = v;
    }
    info.iso = positive(0x8827).map(|v| v as u32).or(info.iso);
    info.shutter = positive(0x829a).or(info.shutter);
    info.aperture = positive(0x829d).or(info.aperture);
    info.focal = positive(0x920a).or(info.focal);
    info.focal35 = positive(0xa405).or(info.focal35);
    info.bias = num(0x9204).or(info.bias);
    info.flash = num(0x9209).map(|v| v as u32 & 1 == 1).or(info.flash);
    if let Some(o) = num(0x0112).filter(|o| (1.0..=8.0).contains(o)) {
        info.orientation = o as u16;
    }
    info.gps |= exif.fields().any(|f| f.tag == exif::Tag::GPSLatitude);
}

fn thumbnail(exif: &Exif) -> Option<Vec<u8>> {
    let at = exif.get_field(exif::Tag::JPEGInterchangeFormat, In::THUMBNAIL)?.value.get_uint(0)? as usize;
    let len =
        exif.get_field(exif::Tag::JPEGInterchangeFormatLength, In::THUMBNAIL)?.value.get_uint(0)? as usize;
    exif.buf().get(at..at.checked_add(len)?).map(<[u8]>::to_vec)
}

/// "2026:12:29 16:20:05" as seconds since 1970.
fn parse_time(s: &str) -> Option<i64> {
    let n: Vec<i64> = s
        .split([':', ' ', '-', 'T'])
        .take(6)
        .map(|p| p.get(..p.len().min(4))?.parse().ok())
        .collect::<Option<_>>()?;
    let [y, m, d, h, min, sec] = n[..] else { return None };
    if y < 1900 || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(days(y, m, d) * 86400 + h * 3600 + min * 60 + sec)
}

/// Days since 1970 (Howard Hinnant's civil calendar formula).
fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}

/// Milliseconds as (year, month, day, hour, minute, second).
pub fn civil(ms: i64) -> (i64, i64, i64, i64, i64, i64) {
    let secs = ms.div_euclid(1000);
    let (z, t) = (secs.div_euclid(86400) + 719468, secs.rem_euclid(86400));
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, doy - (153 * mp + 2) / 5 + 1, t / 3600, t % 3600 / 60, t % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_goes_there_and_back() {
        let t = parse_time("2026:12:29 16:20:05").unwrap();
        assert_eq!(t, 1_798_561_205);
        assert_eq!(civil(t * 1000 + 250), (2026, 12, 29, 16, 20, 5));
        assert_eq!(civil(parse_time("2024:02:29 00:00:00").unwrap() * 1000), (2024, 2, 29, 0, 0, 0));
        assert_eq!(parse_time("0000:00:00 00:00:00"), None);
        assert_eq!(parse_time("    :  :     :  :  "), None);
        assert_eq!(parse_time(""), None);
    }

    #[test]
    fn names_and_settings_read_well() {
        let e = ExifInfo {
            make: "Canon".into(),
            model: "Canon EOS R6".into(),
            shutter: Some(0.005),
            aperture: Some(2.8),
            iso: Some(400),
            focal: Some(85.0),
            ..Default::default()
        };
        assert_eq!(e.camera(), "Canon EOS R6");
        assert_eq!(e.line(), "1/200 s  ·  f/2.8  ·  ISO 400  ·  85 mm");
        let n =
            ExifInfo { make: "NIKON CORPORATION".into(), model: "NIKON Z 6".into(), ..Default::default() };
        assert_eq!(n.camera(), "NIKON Z 6");
        assert_eq!(shutter_text(1.3), "1.3 s");
    }
}
