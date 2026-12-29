//! Says what the measurements mean: what is wrong with a photo, whether it can be repaired,
//! with which settings, and what to do differently next time.
//!
//! The settings use the names and scales of Lightroom and Camera Raw. Other programs have the
//! same sliders under similar names.

use serde::{Deserialize, Serialize};

use crate::analysis::{Analysis, blur::WIDEST, color::linear};
use crate::exif_info::{ExifInfo, shutter_text, trim};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Soft,
    Motion,
    MissedFace,
    Dark,
    Bright,
    Blown,
    Crushed,
    Flat,
    Haze,
    Noise,
    Cast,
    Loud,
    Tilt,
    Fringe,
    Dust,
    FaceDark,
    FaceCut,
    Small,
    Compressed,
}

impl Kind {
    pub const ALL: [Kind; 19] = [
        Kind::Soft,
        Kind::Motion,
        Kind::MissedFace,
        Kind::Dark,
        Kind::Bright,
        Kind::Blown,
        Kind::Crushed,
        Kind::Flat,
        Kind::Haze,
        Kind::Noise,
        Kind::Cast,
        Kind::Loud,
        Kind::Tilt,
        Kind::Fringe,
        Kind::Dust,
        Kind::FaceDark,
        Kind::FaceCut,
        Kind::Small,
        Kind::Compressed,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Kind::Soft => "Out of focus",
            Kind::Motion => "Motion blur",
            Kind::MissedFace => "Focus missed the face",
            Kind::Dark => "Too dark",
            Kind::Bright => "Too bright",
            Kind::Blown => "Blown highlights",
            Kind::Crushed => "Lost shadows",
            Kind::Flat => "Low contrast",
            Kind::Haze => "Haze",
            Kind::Noise => "Noise",
            Kind::Cast => "Colour cast",
            Kind::Loud => "Colours too strong",
            Kind::Tilt => "Crooked",
            Kind::Fringe => "Colour fringes",
            Kind::Dust => "Sensor dust",
            Kind::FaceDark => "Dark face",
            Kind::FaceCut => "Face cut off",
            Kind::Small => "Low resolution",
            Kind::Compressed => "Heavy compression",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Weight {
    Note,
    Minor,
    Major,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Repair {
    Easy,
    Partly,
    No,
}

impl Repair {
    pub fn label(self) -> &'static str {
        match self {
            Repair::Easy => "Easy to fix",
            Repair::Partly => "Partly fixable",
            Repair::No => "Cannot be fixed",
        }
    }
    fn share(self) -> f32 {
        match self {
            Repair::Easy => 0.9,
            Repair::Partly => 0.45,
            Repair::No => 0.0,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Finding {
    pub kind: Kind,
    pub weight: Weight,
    pub repair: Repair,
    /// What was measured.
    pub what: String,
    /// What to do about it in post.
    pub fix: String,
    /// What to change in the camera next time.
    pub next_time: Option<String>,
    /// Points taken off the score.
    pub cost: f32,
    /// The place in the photo, when there is one: x, y, w, h in 0..1.
    pub area: Option<[f32; 4]>,
}

/// Settings for a photo program.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Fix {
    /// Stops of light.
    pub exposure: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub blacks: f32,
    pub temp: f32,
    pub tint: f32,
    pub dehaze: f32,
    pub vibrance: f32,
    /// Clockwise degrees.
    pub rotate: f32,
    pub sharpening: f32,
    pub noise: f32,
    pub color_noise: f32,
    pub defringe: f32,
    /// The exact white balance correction behind `temp` and `tint`.
    #[serde(skip)]
    pub gains: Option<[f32; 3]>,
}

impl Fix {
    pub fn is_empty(&self) -> bool {
        *self == Fix::default()
    }
    /// Name and value of every slider that should move.
    pub fn sliders(&self) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        let mut add = |name, v: f32, digits: usize, unit: &str| {
            if v != 0.0 {
                out.push((name, format!("{v:+.digits$}{unit}")));
            }
        };
        add("Exposure", self.exposure, 2, "");
        add("Contrast", self.contrast, 0, "");
        add("Highlights", self.highlights, 0, "");
        add("Shadows", self.shadows, 0, "");
        add("Blacks", self.blacks, 0, "");
        add("Temp", self.temp, 0, "");
        add("Tint", self.tint, 0, "");
        add("Dehaze", self.dehaze, 0, "");
        add("Vibrance", self.vibrance, 0, "");
        add("Rotate", self.rotate, 1, "°");
        for (name, v) in [
            ("Sharpening", self.sharpening),
            ("Noise reduction", self.noise),
            ("Colour noise", self.color_noise),
            ("Defringe", self.defringe),
        ] {
            if v != 0.0 {
                out.push((name, format!("{v:.0}")));
            }
        }
        out
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    /// 0 to 100: technical quality, not whether it is a good picture.
    pub score: f32,
    /// What the score can become with the fixes below.
    pub after: f32,
    pub findings: Vec<Finding>,
    pub fix: Fix,
}

impl Report {
    pub fn has(&self, k: Kind) -> bool {
        self.findings.iter().any(|f| f.kind == k)
    }
    pub fn worst(&self) -> Weight {
        self.findings.iter().map(|f| f.weight).max().unwrap_or(Weight::Note)
    }
    pub fn verdict(&self) -> &'static str {
        if self.score >= 90.0 {
            "Ready to use"
        } else if self.after >= 88.0 {
            "Good after small fixes"
        } else if self.after >= 70.0 {
            "Usable with some work"
        } else if self.after >= 50.0 {
            "Weak: keep only if you need it"
        } else {
            "Hard to save"
        }
    }
}

/// Blur in pixels, made comparable between a phone photo and one of 60 megapixels.
pub fn relative_blur(px: f32, long_side: u32) -> f32 {
    px * (2400.0 / long_side.max(1) as f32).sqrt().clamp(0.55, 1.25)
}

fn place(at: (f32, f32)) -> &'static str {
    let col = (at.0 * 3.0) as usize;
    let row = (at.1 * 3.0) as usize;
    [
        ["at the top left", "at the top", "at the top right"],
        ["on the left", "in the middle", "on the right"],
        ["at the bottom left", "at the bottom", "at the bottom right"],
    ][row.min(2)][col.min(2)]
}

fn percent(v: f32) -> String {
    if v < 0.1 { format!("{:.1} %", v * 100.0) } else { format!("{:.0} %", v * 100.0) }
}
fn round_to(v: f32, step: f32) -> f32 {
    (v / step).round() * step
}
fn weigh(cost: f32) -> Weight {
    if cost >= 14.0 {
        Weight::Major
    } else if cost >= 4.0 {
        Weight::Minor
    } else {
        Weight::Note
    }
}

/// `dust` are the spots that sit in the same place in other photos of the shoot as well.
pub fn judge(a: &Analysis, exif: &ExifInfo, dust: &[(f32, f32)]) -> Report {
    let mut found: Vec<Finding> = Vec::new();
    let mut fix = Fix::default();
    let mut add = |kind, cost: f32, repair, what: String, fix: String, next: Option<String>, area| {
        found.push(Finding { kind, weight: weigh(cost), repair, what, fix, next_time: next, cost, area });
    };
    let long = a.long_side();
    let t = &a.tone;

    // Sharpness ---------------------------------------------------------------------------
    // A shake leaves the edges along its direction crisp, so the other ones count.
    let best = relative_blur(a.blur.seen(), long);
    let soft_cost = 62.0 * ((best - 1.15) / 2.9).clamp(0.0, 1.0).powf(0.8);
    let safe = exif.focal35.or(exif.focal).map(|f| 1.0 / f.max(30.0));
    let slow = matches!((exif.shutter, safe), (Some(s), Some(m)) if s > m * 1.1);
    let faster = || {
        let (s, m) = (exif.shutter?, safe?);
        let goal = [1.0 / 60.0, 1.0 / 125.0, 1.0 / 250.0, 1.0 / 500.0, 1.0 / 1000.0, 1.0 / 2000.0]
            .into_iter()
            .find(|g| *g < s * 0.6 && *g <= m * 1.05)?;
        Some(format!(
            "You shot at {}. Use {} or faster, and raise the ISO if it gets too dark.",
            shutter_text(s),
            shutter_text(goal)
        ))
    };
    let sharpen = |b: f32| round_to(40.0 + (b - 1.0).clamp(0.0, 2.0) * 25.0, 5.0);
    if a.blur.best >= WIDEST && a.blur.map.iter().all(|m| *m == 255) {
        add(
            Kind::Soft,
            45.0,
            Repair::No,
            "No clear edge anywhere: the photo is far out of focus, or shows only a smooth surface.".into(),
            "Nothing brings the detail back. Use it only as a background.".into(),
            None,
            None,
        );
    } else if let Some(m) = a.blur.motion.filter(|_| soft_cost > 3.0) {
        let way = match m.angle {
            x if !(25.0..155.0).contains(&x) => "sideways",
            x if (65.0..115.0).contains(&x) => "up and down",
            _ => "diagonal",
        };
        let part = if a.blur.in_focus > 0.5 || slow { "The camera moved" } else { "Something moved" };
        add(
            Kind::Motion,
            soft_cost.max(12.0),
            if best < 2.4 { Repair::Partly } else { Repair::No },
            format!(
                "{part} during the exposure: edges are smeared {way} by {}.",
                if m.length >= 9.5 {
                    "10 pixels or more".into()
                } else {
                    format!("about {:.0} pixels", m.length)
                }
            ),
            if best < 2.4 {
                format!(
                    "Sharpening {:.0} with a small radius helps for web size. For print, try an AI tool that removes motion blur.",
                    sharpen(best)
                )
            } else {
                "Sharpening will not save this. Take another frame of the same moment.".into()
            },
            faster().or_else(|| Some("Use a shorter exposure time, or rest the camera on something.".into())),
            None,
        );
        if best < 2.4 {
            fix.sharpening = sharpen(best);
        }
    } else if soft_cost > 3.0 {
        let hard = best > 2.6;
        add(
            Kind::Soft,
            soft_cost,
            if hard { Repair::No } else { Repair::Partly },
            format!(
                "Even the sharpest part, {}, is soft: edges are {:.1} pixels wide, where 1 is crisp.",
                place(a.blur.focus),
                a.blur.best
            ),
            if hard {
                "Too soft to repair. It can still work small, or as a background.".into()
            } else {
                format!(
                    "Sharpening {:.0}, radius 1.2, detail 30. Export smaller: at half the size it looks sharp.",
                    sharpen(best)
                )
            },
            if slow {
                faster()
            } else {
                Some("Put the focus point on the subject, and check at 100 % on the camera.".into())
            },
            None,
        );
        if !hard {
            fix.sharpening = sharpen(best);
        }
    }

    // Faces -------------------------------------------------------------------------------
    if let Some(main) = a.faces.first() {
        let big = main.w * a.width as f32 >= 60.0;
        let box_of = |f: &crate::analysis::faces::Face| Some([f.x, f.y, f.w, f.h]);
        if let Some(b) = main.blur.filter(|_| big) {
            let eyes = relative_blur(b, long);
            if eyes > best * 1.7 + 0.35 && eyes > 1.7 {
                add(
                    Kind::MissedFace,
                    (8.0 + (eyes - 1.7) * 16.0).min(42.0),
                    if eyes < 2.6 { Repair::Partly } else { Repair::No },
                    format!(
                        "The sharpest part is {}, not the face: {:.1} pixels blur at the eyes, {:.1} there.",
                        place(a.blur.focus),
                        b,
                        a.blur.best
                    ),
                    "Mask the face and add Texture +15 and Sharpness +25. Look for a frame where the eyes are sharp first.".into(),
                    Some(match exif.aperture.filter(|n| *n < 2.8) {
                        Some(n) => format!("Turn on eye focus, and close the aperture from f/{} to f/2.8 or f/4.", trim(n)),
                        None => "Turn on face or eye focus.".into(),
                    }),
                    box_of(main),
                );
            }
        }
        // Compared with its own surroundings, because skin itself can be of any brightness.
        if big && main.light < 72.0 && main.light < t.p50 * 0.62 {
            let stops = round_to(
                ((linear(t.p50.min(140.0) as u8) / linear(main.light.max(8.0) as u8)).log2() * 0.5)
                    .clamp(0.3, 1.5),
                0.1,
            );
            add(
                Kind::FaceDark,
                10.0,
                Repair::Easy,
                "The face is much darker than everything around it.".into(),
                format!("Mask the person and raise Exposure by {stops:+.1}, Shadows +20."),
                Some("Turn the person towards the light, use a reflector, or a little flash.".into()),
                box_of(main),
            );
        }
        let edge = |f: &&crate::analysis::faces::Face| {
            let m = 0.004;
            f.x <= m || f.y <= m || f.x + f.w >= 1.0 - m || f.y + f.h >= 1.0 - m
        };
        if let Some(cut) = a.faces.iter().filter(edge).find(|f| f.w * f.h > main.w * main.h * 0.3) {
            add(
                Kind::FaceCut,
                9.0,
                Repair::No,
                "A face touches the edge of the photo.".into(),
                "Crop in further on purpose, or extend the edge with generative fill.".into(),
                Some("Leave more room around people. You can always crop later.".into()),
                box_of(cut),
            );
        }
    }

    // Light -------------------------------------------------------------------------------
    // How many stops bring the middle of the photo to a normal brightness. Only part of the
    // way: night should still look like night.
    let middle = linear(t.p50.max(4.0) as u8);
    let stops = (linear(112) / middle).log2();
    let dark = t.p50 < 62.0 && t.p95 < 205.0;
    let bright = t.p50 > 196.0 && t.p5 > 70.0;
    if dark {
        let room = (linear(238) / linear(t.p99.max(20.0) as u8)).log2().max(0.0) + 0.6;
        fix.exposure = round_to((stops * 0.6).min(room).clamp(0.2, 3.0), 0.05);
        let cost = ((62.0 - t.p50) * 0.42 + 3.0).min(26.0);
        add(
            Kind::Dark,
            cost,
            if fix.exposure > 2.0 { Repair::Partly } else { Repair::Easy },
            format!(
                "Dark overall: half of the photo is below {:.0} % brightness. Fine if it is meant to be moody.",
                t.p50 / 2.55
            ),
            format!("Exposure {:+.2}. Then check the noise in the shadows.", fix.exposure),
            Some(format!("Use exposure compensation {:+.1}.", round_to(fix.exposure, 0.3))),
            None,
        );
    } else if bright {
        fix.exposure = round_to((stops * 0.45).clamp(-1.5, -0.15), 0.05);
        add(
            Kind::Bright,
            ((t.p50 - 196.0) * 0.4 + 3.0).min(20.0),
            if t.blown > 0.08 { Repair::Partly } else { Repair::Easy },
            format!(
                "Bright overall: half of the photo is above {:.0} % brightness. Fine for a white background.",
                t.p50 / 2.55
            ),
            format!("Exposure {:+.2}, Blacks -10 to keep some depth.", fix.exposure),
            Some(format!("Use exposure compensation {:+.1}.", round_to(fix.exposure, 0.3))),
            None,
        );
        fix.blacks = -10.0;
    }
    if t.blown > 0.006 && !(bright && t.blown > 0.3) {
        fix.highlights = -round_to((35.0 + t.blown * 600.0).min(90.0), 5.0);
        add(
            Kind::Blown,
            (2.0 + t.blown * 170.0).min(24.0),
            Repair::Partly,
            format!(
                "{} of the photo is pure white without any detail, mostly {}.",
                percent(t.blown),
                place(t.blown_at)
            ),
            format!(
                "Highlights {:.0}. A RAW file usually holds more detail here than a JPEG. Lamps and reflections may stay white.",
                fix.highlights
            ),
            Some("Turn on the highlight warning and use exposure compensation -0.7.".into()),
            None,
        );
    }
    if t.crushed > 0.03 {
        fix.shadows = round_to((15.0 + t.crushed * 150.0).min(60.0), 5.0);
        add(
            Kind::Crushed,
            (1.0 + t.crushed * 45.0).min(14.0),
            Repair::Partly,
            format!("{} of the photo is pure black, mostly {}.", percent(t.crushed), place(t.crushed_at)),
            format!("Shadows {:+.0}, Blacks +10. Leave it if the black is part of the look.", fix.shadows),
            None,
            None,
        );
        if !bright {
            fix.blacks = 10.0;
        }
    } else if dark {
        fix.shadows = 20.0;
    }

    let range = t.p99 - t.p1;
    if t.haze > 0.30 && t.p1 > 34.0 && t.p50 < 215.0 && a.color.strength < 0.09 {
        fix.dehaze = round_to(((t.haze - 0.2) * 90.0).clamp(10.0, 45.0), 5.0);
        add(
            Kind::Haze,
            (4.0 + (t.haze - 0.3) * 40.0).min(14.0),
            Repair::Easy,
            "A veil lies over the photo: even the darkest places are grey. Mist, light in the lens or a dirty front glass.".into(),
            format!("Dehaze {:+.0}. Cool the colours a little if they turn yellow.", fix.dehaze),
            Some("Clean the front glass, and shade it from the sun with your hand or a hood.".into()),
            None,
        );
    } else if range < 135.0 && !dark {
        fix.contrast = round_to(((150.0 - range) * 0.45).clamp(10.0, 45.0), 5.0);
        add(
            Kind::Flat,
            ((135.0 - range) * 0.18 + 3.0).min(14.0),
            Repair::Easy,
            format!("Little contrast: the photo uses {:.0} % of the brightness range.", range / 2.55),
            format!("Contrast {:+.0}, or drag Whites and Blacks to the ends of the histogram.", fix.contrast),
            None,
            None,
        );
    }

    // Colour ------------------------------------------------------------------------------
    let (ca, cb) = a.color.cast;
    let cast = ca.hypot(cb);
    if cast > 0.021 && a.color.grey_share > 0.12 {
        let name = if cb.abs() > ca.abs() * 1.5 {
            if cb > 0.0 { "yellow" } else { "blue" }
        } else if ca.abs() > cb.abs() * 1.5 {
            if ca > 0.0 { "magenta" } else { "green" }
        } else {
            match (ca > 0.0, cb > 0.0) {
                (true, true) => "orange",
                (true, false) => "purple",
                (false, true) => "yellow-green",
                (false, false) => "blue-green",
            }
        };
        // A little of the mood of the light should stay.
        let keep = 0.75;
        fix.temp = round_to((-cb * 620.0 * keep).clamp(-60.0, 60.0), 1.0);
        fix.tint = round_to((-ca * 620.0 * keep).clamp(-60.0, 60.0), 1.0);
        fix.gains = Some(a.color.gains.map(|g| 1.0 + (g - 1.0) * keep));
        add(
            Kind::Cast,
            ((cast - 0.021) * 260.0 + 3.0).min(13.0),
            Repair::Easy,
            format!("What should be grey looks {name}. Warm evening light is fine to keep."),
            format!(
                "Temp {:+.0}, Tint {:+.0}, or click something grey with the white balance picker.",
                fix.temp, fix.tint
            ),
            Some("Set the white balance to the light you are in, instead of automatic.".into()),
            None,
        );
    }
    if a.color.loud > 0.16 {
        fix.vibrance = -round_to((8.0 + a.color.loud * 40.0).min(30.0), 1.0);
        add(
            Kind::Loud,
            4.0,
            Repair::Easy,
            format!(
                "Very strong colours in {} of the photo. They can lose detail in print.",
                percent(a.color.loud)
            ),
            format!("Vibrance {:.0}, or lower only the loudest colour.", fix.vibrance),
            None,
            None,
        );
    }

    // Grain, geometry, lens ---------------------------------------------------------------
    // Shrinking hides noise, so a photo with many pixels may have more of it.
    let grain = a.noise.luma * (2400.0 / long.max(1) as f32).clamp(0.45, 1.2);
    if grain > 2.6 || a.noise.chroma > 2.4 {
        fix.noise = if grain > 2.6 { round_to((12.0 + (grain - 2.6) * 9.0).min(55.0), 5.0) } else { 0.0 };
        fix.color_noise = round_to((25.0 + a.noise.chroma * 5.0).min(60.0), 5.0);
        let cost = ((grain - 2.6).max(0.0) * 3.2 + (a.noise.chroma - 2.4).max(0.0) * 2.5 + 3.0).min(20.0);
        add(
            Kind::Noise,
            cost,
            if grain > 7.0 { Repair::Partly } else { Repair::Easy },
            match exif.iso {
                Some(iso) => format!("Visible grain in smooth areas, at ISO {iso}."),
                None => "Visible grain in smooth areas.".into(),
            },
            format!(
                "Noise reduction {:.0}, Colour noise {:.0}. AI noise reduction works better on RAW files.",
                fix.noise, fix.color_noise
            ),
            exif.iso
                .filter(|i| *i >= 1600)
                .map(|_| "Open the aperture or bring light, so that the ISO can stay lower.".into()),
            None,
        );
    }
    if let Some(tilt) = a.tilt.filter(|t| t.degrees.abs() >= 0.6) {
        fix.rotate = round_to(tilt.degrees, 0.1);
        let side = if tilt.degrees > 0.0 { "left" } else { "right" };
        let lost = 1.0 - inner_share(a.width as f32, a.height as f32, tilt.degrees);
        add(
            Kind::Tilt,
            (tilt.degrees.abs() * 2.0 + 1.5).min(10.0) * (0.5 + tilt.sure * 0.5),
            Repair::Easy,
            format!(
                "The photo leans {:.1}° to the {side}{}.",
                tilt.degrees.abs(),
                if tilt.sure < 0.5 { ", judging by its lines. It may be on purpose" } else { "" }
            ),
            format!("Rotate {:+.1}°. That crops away {}.", fix.rotate, percent(lost)),
            Some("Turn on the grid or the level in the viewfinder.".into()),
            None,
        );
    }
    if a.color.fringe > 0.10 {
        fix.defringe = 4.0;
        add(
            Kind::Fringe,
            (2.0 + a.color.fringe * 14.0).min(8.0),
            Repair::Easy,
            format!("Purple or green seams along {} of the hard edges.", percent(a.color.fringe)),
            "Turn on Remove Chromatic Aberration. If some stays, set Defringe to 4.".into(),
            exif.aperture
                .filter(|n| *n < 2.8)
                .map(|n| format!("Close the aperture a little: f/{} shows the most of it.", trim(n))),
            None,
        );
    }
    if !dust.is_empty() {
        add(
            Kind::Dust,
            (2.0 + dust.len() as f32 * 1.5).min(9.0),
            Repair::Easy,
            format!(
                "{} in the same place as in other photos of this shoot.",
                if dust.len() == 1 {
                    "A dark spot sits".to_string()
                } else {
                    format!("{} dark spots sit", dust.len())
                }
            ),
            "Remove it with the healing brush, and copy that setting to the whole shoot.".into(),
            Some("Clean the sensor. Dust shows most at f/11 and beyond.".into()),
            dust.first().map(|s| [s.0 - 0.015, s.1 - 0.015, 0.03, 0.03]),
        );
    }

    // File --------------------------------------------------------------------------------
    if long < 1200 {
        add(
            Kind::Small,
            ((1200.0 - long as f32) / 60.0 + 2.0).min(14.0),
            Repair::Partly,
            format!(
                "{} x {} pixels: sharp in print up to {:.0} x {:.0} cm.",
                a.width,
                a.height,
                a.width as f32 / 300.0 * 2.54,
                a.height as f32 / 300.0 * 2.54
            ),
            "Ask for the original file. If there is none, enlarge it with an AI upscaler.".into(),
            None,
            None,
        );
    }
    if let Some(q) = a.jpeg_quality.filter(|q| *q < 68) {
        add(
            Kind::Compressed,
            ((68 - q) as f32 * 0.3 + 2.0).min(10.0),
            Repair::No,
            format!("Saved at JPEG quality {q}. Smooth areas and edges can show blocks."),
            "Work from the original. Chat apps shrink photos: send them as a document instead.".into(),
            None,
            None,
        );
    }

    found.sort_by(|a, b| b.cost.total_cmp(&a.cost));
    let lost: f32 = found.iter().map(|f| f.cost).sum();
    let stays: f32 = found.iter().map(|f| f.cost * (1.0 - f.repair.share())).sum();
    let score = |lost: f32| if lost <= 60.0 { 100.0 - lost } else { 40.0 * (-(lost - 60.0) / 45.0).exp() };
    Report { score: score(lost), after: score(stays), findings: found, fix }
}

/// Share of the photo that is left after turning it and cropping it straight again.
pub fn inner_share(w: f32, h: f32, degrees: f32) -> f32 {
    let (iw, ih) = inner_size(w, h, degrees);
    iw * ih / (w * h)
}

/// Largest upright rectangle of the same shape inside the turned photo.
pub fn inner_size(w: f32, h: f32, degrees: f32) -> (f32, f32) {
    let (sin, cos) = degrees.to_radians().abs().sin_cos();
    let f = (w / (w * cos + h * sin)).min(h / (w * sin + h * cos));
    (w * f, h * f)
}
