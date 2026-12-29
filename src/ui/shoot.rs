//! What a whole shoot has in common: where it is strong, and which habit costs the most photos.

use eframe::egui::{self, Color32, Rect, RichText, Sense, pos2, vec2};
use std::collections::BTreeMap;

use super::theme::*;
use super::{App, Filter, Mode};
use crate::advice::{Kind, Repair, relative_blur};
use crate::engine::Photo;
use crate::exif_info::shutter_text;

impl App {
    pub(super) fn shoot(&mut self, ui: &mut egui::Ui) {
        let mut open: Option<Filter> = None;
        egui::ScrollArea::vertical().auto_shrink(false).id_salt("shoot").show(ui, |ui| {
            let width = ui.available_width().min(1080.0);
            let side = ((ui.available_width() - width) / 2.0).max(28.0);
            egui::Frame::new()
                .inner_margin(egui::Margin { left: side as i8, right: side as i8, top: 24, bottom: 32 })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let done: Vec<&Photo> = self.photos.iter().filter(|p| p.report.is_some()).collect();
                    if done.is_empty() {
                        ui.label(soft("The photos are still being measured."));
                        return;
                    }
                    let n = done.len() as f32;
                    let scores: Vec<f32> = done.iter().filter_map(|p| p.score()).collect();
                    let ready = scores.iter().filter(|s| **s >= 90.0).count();
                    let groups =
                        done.iter().filter_map(|p| p.group).collect::<std::collections::BTreeSet<_>>().len();
                    ui.label(RichText::new(headline(&done)).font(medium(24.0)));
                    ui.add_space(4.0);
                    let mut line = vec![
                        format!("{} photos measured", done.len()),
                        format!("average score {:.0}", scores.iter().sum::<f32>() / n),
                        format!("{ready} ready to use"),
                    ];
                    if groups > 0 {
                        line.push(if groups == 1 {
                            "1 group of similar photos".into()
                        } else {
                            format!("{groups} groups of similar photos")
                        });
                    }
                    ui.label(soft(line.join("  ·  ")));

                    heading(ui, "What costs quality", "Click a line to see its photos.");
                    let mut kinds: Vec<(Kind, usize, f32)> = Kind::ALL
                        .iter()
                        .map(|k| {
                            let found = done
                                .iter()
                                .filter_map(|p| p.report.as_ref()?.findings.iter().find(|f| f.kind == *k));
                            let costs: Vec<f32> = found.map(|f| f.cost).collect();
                            (*k, costs.len(), costs.iter().sum())
                        })
                        .filter(|k| k.1 > 0)
                        .collect();
                    kinds.sort_by_key(|k| std::cmp::Reverse(k.1));
                    if kinds.is_empty() {
                        ui.label("Nothing found. This shoot is technically clean.");
                    }
                    for (k, count, _) in kinds.iter().take(10) {
                        if bar(
                            ui,
                            k.label(),
                            *count as f32 / n,
                            &format!("{count}"),
                            &format!("{count} of {} photos", done.len()),
                        ) {
                            open = Some(Filter { problem: Some(*k), ..Default::default() });
                        }
                    }

                    let tips = together(&done);
                    if !tips.is_empty() {
                        heading(
                            ui,
                            "Fix many at once",
                            "Select these photos in your photo program and change them together.",
                        );
                        for (text, k) in tips {
                            ui.horizontal(|ui| {
                                if ui.button("Show").clicked() {
                                    open = Some(Filter { problem: Some(k), ..Default::default() });
                                }
                                ui.label(text);
                            });
                        }
                    }

                    // The advice that would have saved the most points.
                    let mut next: BTreeMap<Kind, (f32, usize, &str)> = BTreeMap::new();
                    for f in done.iter().filter_map(|p| p.report.as_ref()).flat_map(|r| &r.findings) {
                        if let Some(t) = &f.next_time {
                            let e = next.entry(f.kind).or_insert((0.0, 0, t));
                            e.0 += f.cost * if f.repair == Repair::No { 1.5 } else { 1.0 };
                            e.1 += 1;
                        }
                    }
                    let mut next: Vec<_> =
                        next.into_iter().filter(|e| e.1.1 >= 2 || done.len() < 10).collect();
                    next.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
                    if !next.is_empty() {
                        heading(ui, "For the next shoot", "In the order of how much it would have helped.");
                        for (k, (_, count, text)) in next.iter().take(4) {
                            ui.label(RichText::new(format!("{} ({count})", k.label())).font(medium(14.0)));
                            ui.label(soft(*text));
                            ui.add_space(4.0);
                        }
                    }

                    heading(ui, "Scores", "How many photos reached which score.");
                    histogram(ui, &scores);

                    type By = fn(&Photo) -> Option<(i64, String)>;
                    let tables: [(&str, By); 4] = [
                        ("Exposure time", |p| {
                            let s = p.exif.shutter?;
                            // Whole stops: 1/100 and 1/125 belong together.
                            let stop = s.log2().round();
                            Some((stop as i64, format!("about {}", shutter_text(nice(stop.exp2())))))
                        }),
                        ("ISO", |p| {
                            let stop = (p.exif.iso? as f64 / 100.0).log2().round();
                            Some((stop as i64, format!("ISO {:.0}", 100.0 * stop.exp2())))
                        }),
                        ("Lens", |p| {
                            (!p.exif.lens.is_empty()).then(|| {
                                (
                                    p.exif
                                        .lens
                                        .bytes()
                                        .fold(0i64, |h, b| h.wrapping_mul(31).wrapping_add(b as i64)),
                                    p.exif.lens.clone(),
                                )
                            })
                        }),
                        ("Camera", |p| {
                            let c = p.exif.camera();
                            (!c.is_empty()).then(|| {
                                (c.bytes().fold(0i64, |h, b| h.wrapping_mul(31).wrapping_add(b as i64)), c)
                            })
                        }),
                    ];
                    for (name, by) in tables {
                        let mut rows: BTreeMap<i64, (String, Vec<&Photo>)> = BTreeMap::new();
                        for p in &done {
                            if let Some((k, label)) = by(p) {
                                rows.entry(k).or_insert((label, vec![])).1.push(p);
                            }
                        }
                        if rows.len() < 2 {
                            continue;
                        }
                        heading(
                            ui,
                            &format!("Sharp photos by {}", name.to_lowercase()),
                            "Share of the photos that came out sharp.",
                        );
                        for (label, list) in rows.into_values() {
                            let sharp = list.iter().filter(|p| is_sharp(p)).count();
                            let share = sharp as f32 / list.len() as f32;
                            bar(
                                ui,
                                &label,
                                share,
                                &format!("{:.0} %", share * 100.0),
                                &format!("{sharp} of {} photos are sharp", list.len()),
                            );
                        }
                    }
                });
        });
        if let Some(f) = open {
            self.set_filter(|old| *old = f);
            self.mode = Mode::Grid;
        }
    }
}

fn is_sharp(p: &Photo) -> bool {
    p.analysis.as_ref().is_some_and(|a| {
        let b = a
            .faces
            .first()
            .and_then(|f| f.blur)
            .unwrap_or(a.blur.best)
            .max(a.blur.motion.map_or(0.0, |m| m.blur));
        relative_blur(b, a.long_side()) < 1.6
    })
}

/// 1/128 s is written as 1/125 s on every camera.
fn nice(s: f64) -> f64 {
    [8000.0, 4000.0, 2000.0, 1000.0, 500.0, 250.0, 125.0, 60.0, 30.0, 15.0, 8.0, 4.0]
        .into_iter()
        .map(|d: f64| 1.0 / d)
        .find(|n| (n / s).log2().abs() < 0.3)
        .unwrap_or(s)
}

fn headline(done: &[&Photo]) -> String {
    let n = done.len() as f32;
    // Faults too small to matter should not make the headline.
    let has = |k: Kind| {
        let real = |p: &&&Photo| {
            p.report.as_ref().is_some_and(|r| r.findings.iter().any(|f| f.kind == k && f.cost >= 8.0))
        };
        done.iter().filter(real).count() as f32 / n
    };
    let worst = [
        (Kind::Motion, "Camera shake is what holds this shoot back"),
        (Kind::Soft, "Focus is what holds this shoot back"),
        (Kind::MissedFace, "The focus often missed the faces"),
        (Kind::Dark, "Many photos are too dark"),
        (Kind::Bright, "Many photos are too bright"),
        (Kind::Blown, "Many photos lose detail in the highlights"),
        (Kind::Noise, "Noise is what holds this shoot back"),
        (Kind::Cast, "The white balance is off in many photos"),
        (Kind::Tilt, "Many photos are a little crooked"),
        (Kind::Small, "Most of these files are too small for print"),
    ]
    .into_iter()
    .map(|(k, t)| (has(k), t))
    .max_by(|a, b| a.0.total_cmp(&b.0));
    match worst {
        Some((share, text)) if share >= 0.25 => text.into(),
        _ if done.iter().filter(|p| p.score().is_some_and(|s| s >= 75.0)).count() as f32 >= n * 0.8 => {
            "A technically solid shoot".into()
        }
        _ => "Different photos, different problems".into(),
    }
}

/// One value for all only helps when the photos are off by about the same. Sorts the values.
fn near(v: &mut [f32]) -> bool {
    v.sort_by(f32::total_cmp);
    let (low, middle, high) = (v[v.len() / 5], v[v.len() / 2], v[v.len() - 1 - v.len() / 5]);
    low * high > 0.0 && high - low <= middle.abs() * 0.8
}

/// Photos that need about the same change.
fn together(done: &[&Photo]) -> Vec<(String, Kind)> {
    let mut out = Vec::new();
    let mut add = |k: Kind, value: fn(&crate::advice::Fix) -> f32, text: &dyn Fn(usize, f32) -> String| {
        let mut v: Vec<f32> = done
            .iter()
            .filter_map(|p| p.report.as_ref())
            .filter(|r| r.has(k))
            .map(|r| value(&r.fix))
            .filter(|v| *v != 0.0)
            .collect();
        // Casts that need the same warmth can still differ between green and magenta.
        let tint: Vec<f32> =
            done.iter().filter_map(|p| p.report.as_ref()).filter(|r| r.has(k)).map(|r| r.fix.tint).collect();
        let alike = v.len() >= 3 && near(&mut v) && (k != Kind::Cast || near(&mut tint.clone()));
        if alike {
            out.push((text(v.len(), v[v.len() / 2]), k));
        }
    };
    add(Kind::Dark, |f| f.exposure, &|n, v| format!("{n} photos are dark. Start with Exposure {v:+.2}."));
    add(Kind::Bright, |f| f.exposure, &|n, v| format!("{n} photos are bright. Start with Exposure {v:+.2}."));
    add(Kind::Cast, |f| f.temp, &|n, v| format!("{n} photos have a colour cast. Start with Temp {v:+.0}."));
    add(Kind::Haze, |f| f.dehaze, &|n, v| format!("{n} photos look hazy. Start with Dehaze {v:+.0}."));
    add(Kind::Noise, |f| f.noise.max(f.color_noise), &|n, v| {
        format!("{n} photos are noisy. Start with Noise reduction {v:.0}.")
    });
    let dusty = done.iter().filter(|p| !p.dust.is_empty()).count();
    if dusty >= 3 {
        out.push((
            format!(
                "{dusty} photos show the same dust on the sensor. Heal it once and copy that to the others."
            ),
            Kind::Dust,
        ));
    }
    out
}

fn heading(ui: &mut egui::Ui, name: &str, hint: &str) {
    ui.add_space(28.0);
    ui.label(RichText::new(name).font(medium(17.0)));
    ui.label(soft(hint));
    ui.add_space(6.0);
}

/// Name, bar and number in one line. True when it was clicked.
fn bar(ui: &mut egui::Ui, name: &str, share: f32, value: &str, hint: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(r, 4, Color32::from_gray(34));
    }
    let label = 210.0;
    let mut job =
        egui::text::LayoutJob::simple_singleline(name.into(), egui::FontId::proportional(14.0), TEXT);
    job.wrap = egui::text::TextWrapping::truncate_at_width(label - 16.0);
    let g = p.layout_job(job);
    p.galley(pos2(r.min.x + 6.0, r.center().y - g.size().y / 2.0), g, TEXT);
    let room = r.width() - label - 70.0;
    let left = r.min.x + label;
    let end = left + (room * share.clamp(0.0, 1.0)).max(2.0);
    let fill = Rect::from_min_max(pos2(left, r.center().y - 6.0), pos2(end, r.center().y + 6.0));
    let round = egui::CornerRadius { nw: 0, sw: 0, ne: 4, se: 4 };
    p.rect_filled(fill, round, Color32::from_gray(if resp.hovered() { 200 } else { 160 }));
    p.text(pos2(end + 8.0, r.center().y), egui::Align2::LEFT_CENTER, value, medium(13.0), TEXT);
    let clicked = resp.clicked();
    resp.on_hover_text(hint);
    clicked
}

fn histogram(ui: &mut egui::Ui, scores: &[f32]) {
    let mut bins = [0usize; 10];
    scores.iter().for_each(|s| bins[((s / 10.0) as usize).min(9)] += 1);
    let top = bins.iter().max().copied().unwrap_or(1).max(1) as f32;
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width().min(620.0), 150.0), Sense::hover());
    let p = ui.painter();
    let base = r.max.y - 22.0;
    let w = r.width() / 10.0;
    for (i, n) in bins.iter().enumerate() {
        let x = r.min.x + i as f32 * w;
        let h = (base - r.min.y - 20.0) * *n as f32 / top;
        let bar = Rect::from_min_max(pos2(x + 1.0, base - h), pos2(x + w - 1.0, base));
        let over = resp.hover_pos().is_some_and(|m| m.x >= x && m.x < x + w);
        let round = egui::CornerRadius { nw: 4, ne: 4, sw: 0, se: 0 };
        p.rect_filled(bar, round, Color32::from_gray(if over { 200 } else { 160 }));
        if *n > 0 {
            p.text(pos2(x + w / 2.0, base - h - 4.0), egui::Align2::CENTER_BOTTOM, n, medium(13.0), TEXT);
        }
        let range = if i == 9 { "90+".into() } else { format!("{}", i * 10) };
        p.text(
            pos2(x + w / 2.0, base + 5.0),
            egui::Align2::CENTER_TOP,
            range,
            egui::FontId::proportional(12.0),
            SOFT,
        );
    }
    p.line_segment([pos2(r.min.x, base), pos2(r.max.x, base)], egui::Stroke::new(1.0, LINE));
}
