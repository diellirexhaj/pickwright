//! The panels beside the photos: filters on the left, advice on the right.

use eframe::egui::{self, Align, Color32, Layout, Rect, RichText, Sense, Stroke, pos2, vec2};
use std::collections::BTreeMap;

use super::pictures::Look;
use super::theme::*;
use super::{App, Filter, Mode, Show, Zoom};
use crate::advice::{Finding, Kind, Repair};
use crate::analysis::Analysis;
use crate::exif_info::ExifInfo;

/// A filter line: name on the left, count on the right.
fn row(ui: &mut egui::Ui, on: bool, name: &str, count: usize) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 6.0, 25.0), Sense::click());
    let p = ui.painter();
    if on || resp.hovered() {
        p.rect_filled(r, 4, if on { HOVER } else { RAISED });
    }
    let ink = if count == 0 && !on { Color32::from_gray(120) } else { TEXT };
    p.text(
        pos2(r.min.x + 8.0, r.center().y),
        egui::Align2::LEFT_CENTER,
        name,
        egui::FontId::proportional(13.5),
        ink,
    );
    p.text(
        pos2(r.max.x - 8.0, r.center().y),
        egui::Align2::RIGHT_CENTER,
        count,
        egui::FontId::proportional(12.5),
        SOFT,
    );
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, format!("{name}, {count}"))
    });
    resp.clicked()
}

impl App {
    pub(super) fn filters(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let mut f = self.filter.clone();
            let search = egui::TextEdit::singleline(&mut f.text)
                .hint_text("Find a name")
                .desired_width(ui.available_width() - 14.0);
            ui.add(search);
            ui.add_space(8.0);
            let count =
                |t: &dyn Fn(&crate::engine::Photo) -> bool| self.photos.iter().filter(|p| t(p)).count();
            for (show, name, n) in [
                (Show::All, "All", self.photos.len()),
                (Show::Unmarked, "To go", count(&|p| p.marks.flag == 0)),
                (Show::Picked, "Picked", count(&|p| p.marks.flag == 1)),
                (Show::Rejected, "Rejected", count(&|p| p.marks.flag == -1)),
            ] {
                if row(ui, f.show == show, name, n) {
                    f.show = show;
                }
            }
            let head = |ui: &mut egui::Ui, t: &str| {
                ui.add_space(12.0);
                ui.label(RichText::new(t).font(medium(13.0)).color(SOFT));
                ui.add_space(2.0);
            };
            head(ui, "At least");
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for n in 1..=5u8 {
                    let (r, resp) = ui.allocate_exact_size(vec2(22.0, 24.0), Sense::click());
                    star(ui.painter(), r.center(), 8.0, if n <= f.stars { TEXT } else { SOFT }, n <= f.stars);
                    if resp.on_hover_text(format!("{n} stars or more")).clicked() {
                        f.stars = if f.stars == n { 0 } else { n };
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for l in 1..6u8 {
                    let (r, resp) = ui.allocate_exact_size(vec2(22.0, 24.0), Sense::click());
                    ui.painter().circle_filled(r.center(), 6.5, LABEL_COLORS[l as usize]);
                    if f.label == l {
                        ui.painter().circle_stroke(r.center(), 9.5, Stroke::new(1.5, TEXT));
                    }
                    if resp.on_hover_text(crate::store::LABELS[l as usize]).clicked() {
                        f.label = if f.label == l { 0 } else { l };
                    }
                }
            });
            head(ui, "Groups");
            let grouped = count(&|p| p.group.is_some());
            if row(ui, f.best_only, "Best of each only", count(&|p| p.group.is_none() || p.winner)) {
                f.best_only = !f.best_only;
            }
            if row(ui, f.grouped, "In a group", grouped) {
                f.grouped = !f.grouped;
            }
            head(ui, "People");
            for (want, name) in [(true, "With faces"), (false, "Without faces")] {
                let n = count(&|p| p.analysis.as_ref().is_some_and(|a| a.faces.is_empty() != want));
                if row(ui, f.faces == Some(want), name, n) {
                    f.faces = if f.faces == Some(want) { None } else { Some(want) };
                }
            }
            head(ui, "Measured");
            if row(ui, f.clean, "Ready to use", count(&|p| p.score().is_some_and(|s| s >= 90.0))) {
                f.clean = !f.clean;
            }
            for k in Kind::ALL {
                let n = count(&|p| p.report.as_ref().is_some_and(|r| r.has(k)));
                if (n > 0 || f.problem == Some(k)) && row(ui, f.problem == Some(k), k.label(), n) {
                    f.problem = if f.problem == Some(k) { None } else { Some(k) };
                }
            }
            let mut cameras: BTreeMap<String, usize> = BTreeMap::new();
            for p in &self.photos {
                *cameras.entry(p.exif.camera()).or_default() += 1;
            }
            cameras.remove("");
            if cameras.len() > 1 {
                head(ui, "Camera");
                for (c, n) in cameras {
                    if row(ui, f.camera.as_ref() == Some(&c), &c, n) {
                        f.camera = if f.camera.as_ref() == Some(&c) { None } else { Some(c) };
                    }
                }
            }
            if f != Filter::default() {
                ui.add_space(12.0);
                if ui.button("Clear the filter").clicked() {
                    f = Filter::default();
                }
            }
            ui.add_space(16.0);
            self.set_filter(|old| *old = f);
        });
    }

    pub(super) fn advice(&mut self, ui: &mut egui::Ui) {
        let Some(photo) = self.photo() else {
            ui.label(soft("Choose a photo to see what it needs."));
            return;
        };
        let name = photo.name.clone();
        let (exif, error, raw) = (photo.exif.clone(), photo.error.clone(), photo.raw.is_some());
        let (report, analysis) = (photo.report.clone(), photo.analysis.clone());
        let group = photo.group.map(|_| self.group_of(self.cur));
        egui::ScrollArea::vertical().auto_shrink(false).id_salt("advice").show(ui, |ui| {
            ui.set_width(ui.available_width() - 12.0);
            ui.add(egui::Label::new(title(&name)).truncate()).on_hover_text(&name);
            let line = exif.line();
            if !line.is_empty() {
                ui.label(soft(line));
            }
            ui.add_space(8.0);
            let (Some(r), Some(a)) = (report, analysis) else {
                match error {
                    Some(e) => {
                        ui.label(RichText::new("This file could not be measured").color(WARN));
                        ui.label(soft(e));
                    }
                    None => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(soft("Measuring"));
                        });
                    }
                }
                return;
            };
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{:.0}", r.score)).font(medium(38.0)));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add_space(5.0);
                    ui.label(RichText::new(r.verdict()).font(medium(15.0)));
                    if r.after > r.score + 1.5 {
                        ui.label(soft(format!("{:.0} after the fixes below", r.after)));
                    } else {
                        ui.label(soft("Technical quality out of 100"));
                    }
                });
            });
            if let Some(group) = group {
                let place = 1 + group
                    .iter()
                    .filter(|i| self.photos[**i].quality > self.photos[self.cur].quality)
                    .count();
                ui.horizontal(|ui| {
                    ui.label(soft(format!("Number {place} of {} in its group", group.len())));
                    if ui.small_button("Compare").clicked() {
                        self.selected.clear();
                        self.start_compare();
                    }
                });
            }
            ui.add_space(4.0);
            if r.findings.is_empty() {
                ui.label("Nothing to fix. Sharp, well exposed and clean.");
            }
            for f in &r.findings {
                self.finding(ui, f);
            }
            let sliders = r.fix.sliders();
            if !sliders.is_empty() {
                section(ui, "Settings to try");
                let half = ui.available_width() / 2.0 - 8.0;
                egui::Grid::new("sliders").num_columns(2).min_col_width(half).spacing(vec2(16.0, 3.0)).show(
                    ui,
                    |ui| {
                        for (i, (name, value)) in sliders.iter().enumerate() {
                            ui.horizontal(|ui| {
                                ui.set_width(half);
                                ui.label(soft(*name));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(RichText::new(value).font(medium(13.0)))
                                });
                            });
                            if i % 2 == 1 {
                                ui.end_row();
                            }
                        }
                    },
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let on = self.look == Look::Fixed && self.mode == Mode::Single;
                    if ui
                        .button(if on { "Show the original" } else { "Show with fixes" })
                        .on_hover_text("F")
                        .clicked()
                    {
                        self.look = if on { Look::Normal } else { Look::Fixed };
                        self.mode = Mode::Single;
                    }
                    if ui.button("Copy").on_hover_text("Copy these settings as text").clicked() {
                        let text: Vec<String> = sliders.iter().map(|(n, v)| format!("{n} {v}")).collect();
                        ui.ctx().copy_text(text.join("\n"));
                        self.say("Settings copied", false);
                    }
                });
                ui.label(soft("Same names as in Lightroom and Camera Raw."));
            }
            section(ui, "Brightness");
            histogram(ui, &a);
            if !a.color.palette.is_empty() {
                section(ui, "Main colours");
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for c in &a.color.palette {
                        let hex = format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2]);
                        let (rect, resp) = ui.allocate_exact_size(vec2(56.0, 28.0), Sense::click());
                        ui.painter().rect_filled(rect, 3, Color32::from_rgb(c[0], c[1], c[2]));
                        if resp.on_hover_text(format!("{hex}, click to copy")).clicked() {
                            ui.ctx().copy_text(hex);
                            self.say("Colour copied", false);
                        }
                    }
                });
            }
            section(ui, "Details");
            details(ui, &a, &exif, raw);
            ui.add_space(20.0);
        });
    }

    fn finding(&mut self, ui: &mut egui::Ui, f: &Finding) {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(14.0, 18.0), Sense::hover());
            weight(ui.painter(), r.center(), 6.0, f.weight);
            ui.label(RichText::new(f.kind.label()).font(medium(14.5)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let ink = match f.repair {
                    Repair::Easy => PICK,
                    Repair::Partly => WARN,
                    Repair::No => REJECT,
                };
                ui.label(RichText::new(f.repair.label()).size(12.5).color(ink));
            });
        });
        ui.label(RichText::new(&f.what).size(13.5));
        ui.label(RichText::new(&f.fix).size(13.5));
        if let Some(n) = &f.next_time {
            ui.label(soft(format!("Next time: {n}")));
        }
        if let Some([x, y, w, h]) = f.area
            && ui.small_button("Show me where").clicked()
        {
            self.mode = Mode::Single;
            self.look = Look::Normal;
            self.show_faces = matches!(f.kind, Kind::MissedFace | Kind::FaceDark | Kind::FaceCut);
            self.zoom = Zoom { scale: Some(1.0), center: vec2(x + w / 2.0, y + h / 2.0) };
        }
    }
}

fn section(ui: &mut egui::Ui, name: &str) {
    ui.add_space(16.0);
    ui.label(RichText::new(name).font(medium(13.0)).color(SOFT));
    ui.add_space(2.0);
}

fn histogram(ui: &mut egui::Ui, a: &Analysis) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 84.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, 3, STAGE);
    let r = r.shrink(4.0);
    // The square root lets small counts be seen beside large ones.
    let height = |v: u16| (v as f32 / 1000.0).sqrt() * r.height();
    let light = &a.tone.hist[3];
    let step = r.width() / light.len().max(1) as f32;
    for (i, v) in light.iter().enumerate() {
        let x = r.min.x + i as f32 * step;
        let bar = Rect::from_min_max(pos2(x, r.max.y - height(*v)), pos2(x + step + 0.3, r.max.y));
        p.rect_filled(bar, 0, Color32::from_gray(92));
    }
    for (c, color) in
        [Color32::from_rgb(235, 96, 88), Color32::from_rgb(98, 196, 112), Color32::from_rgb(98, 150, 240)]
            .into_iter()
            .enumerate()
    {
        let line = a.tone.hist[c]
            .iter()
            .enumerate()
            .map(|(i, v)| pos2(r.min.x + (i as f32 + 0.5) * step, r.max.y - height(*v)));
        p.line(line.collect(), Stroke::new(1.2, color));
    }
    if let Some(m) = resp.hover_pos() {
        let at = ((m.x - r.min.x) / r.width()).clamp(0.0, 1.0);
        p.line_segment([pos2(m.x, r.min.y), pos2(m.x, r.max.y)], Stroke::new(1.0, SOFT));
        resp.on_hover_text_at_pointer(format!("Brightness {:.0} %", at * 100.0));
    }
    ui.horizontal(|ui| {
        ui.label(soft(format!("Black {:.1} %", a.tone.crushed * 100.0)));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(soft(format!("White {:.1} %", a.tone.blown * 100.0)))
        });
    });
}

fn details(ui: &mut egui::Ui, a: &Analysis, exif: &ExifInfo, raw: bool) {
    let mut rows: Vec<(&str, String)> = vec![
        (
            "Size",
            format!(
                "{} x {}, {:.1} MP{}",
                a.width,
                a.height,
                a.megapixels(),
                if raw { ", with RAW" } else { "" }
            ),
        ),
        ("Print at 300 dpi", format!("{:.0} x {:.0} cm", a.width as f32 / 118.11, a.height as f32 / 118.11)),
        (
            "Sharpest edges",
            if a.blur.best >= crate::analysis::blur::WIDEST {
                "none found".into()
            } else {
                format!("{:.1} px wide", a.blur.best)
            },
        ),
        ("Whole photo", format!("{:.1} px, {:.0} % in focus", a.blur.typical, a.blur.in_focus * 100.0)),
        ("Grain", format!("{:.1} levels, colour {:.1}", a.noise.luma, a.noise.chroma)),
        ("Faces", if a.faces.is_empty() { "none found".into() } else { a.faces.len().to_string() }),
    ];
    if let Some(q) = a.jpeg_quality {
        rows.push(("JPEG quality", q.to_string()));
    }
    if let Some(t) = exif.taken {
        let (y, mo, d, h, mi, s) = crate::exif_info::civil(t);
        rows.push(("Taken", format!("{d:02}.{mo:02}.{y}, {h:02}:{mi:02}:{s:02}")));
    }
    if !exif.model.is_empty() {
        rows.push(("Camera", exif.camera()));
    }
    if !exif.lens.is_empty() {
        rows.push(("Lens", exif.lens.clone()));
    }
    if exif.flash == Some(true) {
        rows.push(("Flash", "fired".into()));
    }
    if exif.gps {
        rows.push(("Location", "saved in the file".into()));
    }
    egui::Grid::new("details").num_columns(2).spacing(vec2(16.0, 3.0)).show(ui, |ui| {
        for (name, value) in rows {
            ui.label(soft(name));
            ui.add(egui::Label::new(RichText::new(value).size(13.0)).wrap());
            ui.end_row();
        }
    });
}
