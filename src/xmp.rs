//! Stars, labels, picks and suggested settings in XMP, the format that Lightroom, Bridge,
//! Capture One, darktable and digiKam share.

use anyhow::{Context, Result, bail};
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::advice::Fix;
use crate::decode;
use crate::store::{LABELS, Marks};

const HEADER: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const EMPTY: &str = "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
<x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"Pickwright\">\n \
<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  \
<rdf:Description rdf:about=\"\"/>\n </rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>\n";

const SPACES: &[(&str, &str)] = &[
    ("xmp", "http://ns.adobe.com/xap/1.0/"),
    ("xmpDM", "http://ns.adobe.com/xmp/1.0/DynamicMedia/"),
    ("crs", "http://ns.adobe.com/camera-raw-settings/1.0/"),
];

/// IMG_1.CR3 gets IMG_1.xmp, as Adobe does it. Other files keep their ending: IMG_1.jpg.xmp.
pub fn sidecar(photo: &Path) -> PathBuf {
    if decode::is_raw(photo) {
        photo.with_extension("xmp")
    } else {
        let mut name = photo.as_os_str().to_owned();
        name.push(".xmp");
        name.into()
    }
}

/// Marks that another program has left in the sidecar or in the photo itself.
pub fn read(photo: &Path) -> Option<Marks> {
    let text = std::fs::read_to_string(sidecar(photo)).ok().or_else(|| embedded(photo))?;
    let m = parse(&text);
    (m != Marks::default()).then_some(m)
}

fn embedded(photo: &Path) -> Option<String> {
    if !decode::is_jpeg(photo) {
        return None;
    }
    let mut d = Vec::new();
    std::fs::File::open(photo).ok()?.take(256 * 1024).read_to_end(&mut d).ok()?;
    let (_, body) = packet(&d)?;
    Some(String::from_utf8_lossy(&d[body]).into_owned())
}

fn parse(xml: &str) -> Marks {
    let mut m = Marks::default();
    match get(xml, "xmp:Rating").and_then(|v| v.trim().parse::<f32>().ok()) {
        Some(r) if r < 0.0 => m.flag = -1,
        Some(r) => m.stars = r.clamp(0.0, 5.0) as u8,
        None => {}
    }
    match get(xml, "xmpDM:pick").map(str::trim) {
        Some("1") => m.flag = 1,
        Some("-1") => m.flag = -1,
        _ => {}
    }
    if let Some(l) = get(xml, "xmp:Label") {
        m.label =
            LABELS.iter().skip(1).position(|n| n.eq_ignore_ascii_case(l.trim())).map_or(0, |i| i as u8 + 1);
    }
    m
}

/// Writes the sidecar. One that exists keeps everything else in it, such as edits.
pub fn write_sidecar(photo: &Path, marks: Marks, fix: Option<&Fix>) -> Result<()> {
    let path = sidecar(photo);
    let old = match std::fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e).context(format!("{} cannot be read", path.display())),
    };
    // Settings that someone has made by hand are worth more than ours.
    let edited = old.as_deref().is_some_and(|t| t.contains("crs:"));
    let mut xml = with_marks(old.as_deref().unwrap_or(EMPTY), marks)
        .context(format!("{} is not XMP", path.display()))?;
    if let Some(fix) = fix.filter(|_| !edited) {
        xml = with_fix(&xml, fix, decode::is_raw(photo))?;
    }
    // First to the side, then in place: a crash must not leave half a file.
    let temp = path.with_extension("xmp.new");
    std::fs::write(&temp, xml)?;
    std::fs::rename(&temp, &path).inspect_err(|_| _ = std::fs::remove_file(&temp))?;
    Ok(())
}

fn with_marks(xml: &str, m: Marks) -> Result<String> {
    let rating = if m.flag < 0 && m.stars == 0 { "-1".to_string() } else { m.stars.to_string() };
    let mut out = set(xml, "xmp:Rating", &rating)?;
    out = set(&out, "xmpDM:pick", &m.flag.to_string())?;
    if m.label > 0 || get(&out, "xmp:Label").is_some() {
        out = set(&out, "xmp:Label", if m.label > 0 { LABELS[m.label as usize % 6] } else { "" })?;
    }
    Ok(out)
}

fn with_fix(xml: &str, f: &Fix, raw: bool) -> Result<String> {
    let mut out = xml.to_string();
    let mut put = |name: &str, v: f32, text: String| -> Result<()> {
        if v != 0.0 {
            out = set(&out, name, &text)?;
        }
        Ok(())
    };
    put("crs:Exposure2012", f.exposure, format!("{:+.2}", f.exposure))?;
    put("crs:Contrast2012", f.contrast, format!("{:+.0}", f.contrast))?;
    put("crs:Highlights2012", f.highlights, format!("{:+.0}", f.highlights))?;
    put("crs:Shadows2012", f.shadows, format!("{:+.0}", f.shadows))?;
    put("crs:Blacks2012", f.blacks, format!("{:+.0}", f.blacks))?;
    put("crs:Dehaze", f.dehaze, format!("{:+.0}", f.dehaze))?;
    put("crs:Vibrance", f.vibrance, format!("{:+.0}", f.vibrance))?;
    put("crs:Sharpness", f.sharpening, format!("{:.0}", f.sharpening))?;
    put("crs:LuminanceSmoothing", f.noise, format!("{:.0}", f.noise))?;
    put("crs:ColorNoiseReduction", f.color_noise, format!("{:.0}", f.color_noise))?;
    put("crs:DefringePurpleAmount", f.defringe, format!("{:.0}", f.defringe))?;
    if !raw {
        // RAW files count in kelvin instead, and that number is not known here.
        put("crs:IncrementalTemperature", f.temp, format!("{:+.0}", f.temp))?;
        put("crs:IncrementalTint", f.tint, format!("{:+.0}", f.tint))?;
    }
    if out.contains("crs:") {
        out = set(&out, "crs:ProcessVersion", "11.0")?;
        out = set(&out, "crs:HasSettings", "True")?;
    }
    Ok(out)
}

/// The value of a property, written as an attribute or as an element.
fn get<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let (a, b) = find(xml, name)?;
    Some(&xml[a..b])
}

fn find(xml: &str, name: &str) -> Option<(usize, usize)> {
    for quote in ['"', '\''] {
        let open = format!("{name}={quote}");
        for (at, _) in xml.match_indices(&open) {
            // "xmp:Rating" must not be found inside "foo_xmp:Rating".
            if xml[..at].ends_with(char::is_whitespace) {
                let a = at + open.len();
                return Some((a, a + xml[a..].find(quote)?));
            }
        }
    }
    let open = format!("<{name}>");
    let a = xml.find(&open)? + open.len();
    Some((a, a + xml[a..].find("</")?))
}

fn set(xml: &str, name: &str, value: &str) -> Result<String> {
    if let Some((a, b)) = find(xml, name) {
        return Ok(format!("{}{value}{}", &xml[..a], &xml[b..]));
    }
    let tag = "<rdf:Description";
    let Some(at) = xml.find(tag).map(|i| i + tag.len()) else { bail!("no rdf:Description") };
    let prefix = name.split(':').next().unwrap_or_default();
    let space = SPACES
        .iter()
        .find(|(p, _)| *p == prefix)
        .filter(|_| !xml.contains(&format!("xmlns:{prefix}=")))
        .map(|(p, uri)| format!("\n    xmlns:{p}=\"{uri}\""))
        .unwrap_or_default();
    Ok(format!("{}{space}\n    {name}=\"{value}\"{}", &xml[..at], &xml[at..]))
}

/// The XMP part of a JPEG: the whole segment, and the text inside it.
fn packet(d: &[u8]) -> Option<(std::ops::Range<usize>, std::ops::Range<usize>)> {
    let mut i = 2;
    while d.get(i) == Some(&0xff) {
        let marker = *d.get(i + 1)?;
        let len = u16::from_be_bytes([*d.get(i + 2)?, *d.get(i + 3)?]) as usize;
        if marker == 0xda || len < 2 {
            return None;
        }
        let end = i + 2 + len;
        if marker == 0xe1 && d.get(i + 4..end)?.starts_with(HEADER) {
            return Some((i..end, i + 4 + HEADER.len()..end));
        }
        i = end;
    }
    None
}

/// The same JPEG with the marks inside. The picture itself is copied byte for byte.
pub fn embed(jpeg: &[u8], marks: Marks) -> Result<Vec<u8>> {
    if !jpeg.starts_with(&[0xff, 0xd8]) {
        bail!("not a JPEG");
    }
    let (old, xml) = match packet(jpeg) {
        Some((segment, body)) => (segment, String::from_utf8_lossy(&jpeg[body]).into_owned()),
        // After the first segment, because JFIF wants to stay in front.
        None => {
            let at = match jpeg.get(2..6) {
                Some([0xff, 0xe0, a, b]) => 4 + u16::from_be_bytes([*a, *b]) as usize,
                _ => 2,
            };
            (at..at, EMPTY.to_string())
        }
    };
    let xml = with_marks(&xml, marks)?;
    let len = 2 + HEADER.len() + xml.len();
    if len > 65535 || old.end > jpeg.len() {
        bail!("no room for the marks");
    }
    let mut out = Vec::with_capacity(jpeg.len() + len);
    out.extend_from_slice(&jpeg[..old.start]);
    out.extend_from_slice(&[0xff, 0xe1]);
    out.extend_from_slice(&(len as u16).to_be_bytes());
    out.extend_from_slice(HEADER);
    out.extend_from_slice(xml.as_bytes());
    out.extend_from_slice(&jpeg[old.end..]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: Marks = Marks { flag: 1, stars: 4, label: 3 };

    #[test]
    fn marks_go_there_and_back() {
        for m in [M, Marks { flag: -1, stars: 0, label: 0 }, Marks { flag: 0, stars: 5, label: 1 }] {
            assert_eq!(parse(&with_marks(EMPTY, m).unwrap()), m);
        }
    }

    #[test]
    fn edits_of_other_programs_stay() {
        let dir = tempfile::tempdir().unwrap();
        let photo = dir.path().join("IMG_1.CR3");
        let old = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF><rdf:Description rdf:about=\"\" \
            xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmlns:crs=\"c\" crs:Exposure2012=\"+1.00\">\
            <xmp:Rating>2</xmp:Rating></rdf:Description></rdf:RDF></x:xmpmeta>";
        std::fs::write(sidecar(&photo), old).unwrap();
        let fix = Fix { exposure: -2.0, ..Default::default() };
        write_sidecar(&photo, M, Some(&fix)).unwrap();
        let new = std::fs::read_to_string(dir.path().join("IMG_1.xmp")).unwrap();
        assert!(new.contains("crs:Exposure2012=\"+1.00\"") && new.contains("<xmp:Rating>4</xmp:Rating>"));
        assert_eq!(new.matches("xmlns:xmp=").count(), 1);
        assert_eq!(read(&photo), Some(M));
    }

    #[test]
    fn a_new_sidecar_carries_the_settings() {
        let dir = tempfile::tempdir().unwrap();
        let photo = dir.path().join("a.nef");
        let fix = Fix { exposure: 0.75, temp: 12.0, ..Default::default() };
        write_sidecar(&photo, M, Some(&fix)).unwrap();
        let text = std::fs::read_to_string(dir.path().join("a.xmp")).unwrap();
        assert!(text.contains("crs:Exposure2012=\"+0.75\"") && !text.contains("IncrementalTemperature"));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_marked_jpeg_is_still_the_same_picture() {
        let img = image::RgbImage::from_fn(80, 60, |x, y| image::Rgb([x as u8 * 3, y as u8 * 4, 9]));
        let plain = decode::encode_jpeg(&img, 90);
        let once = embed(&plain, M).unwrap();
        let twice = embed(&once, Marks { flag: 0, stars: 1, label: 5 }).unwrap();
        assert_eq!(decode::decode_small(&plain).unwrap(), decode::decode_small(&twice).unwrap());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.jpg");
        std::fs::write(&path, &twice).unwrap();
        assert_eq!(read(&path), Some(Marks { flag: 0, stars: 1, label: 5 }));
        assert_eq!(twice.windows(HEADER.len()).filter(|w| *w == HEADER).count(), 1);
    }
}
