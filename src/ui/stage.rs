//! Photos at a large size: one, several side by side, or two in a duel.

use eframe::egui::{
    self, Align, Align2, Color32, CursorIcon, Layout, Panel, Rect, RichText, Sense, Stroke, StrokeKind, Vec2,
    pos2, vec2,
};

use super::pictures::Look;
use super::theme::*;
use super::{App, Guide, Mode, Zoom};
use crate::advice::relative_blur;
use crate::store::LABELS;

impl App {
    pub(super) fn single(&mut self, ui: &mut egui::Ui) {
        if self.view.is_empty() {
            self.mode = Mode::Grid;
            return;
        }
        let bar = egui::Frame::new().fill(PANEL).inner_margin(egui::Margin::symmetric(12, 6));
        if !self.full_screen {
            Panel::bottom("strip").frame(bar).exact_size(92.0).show(ui, |ui| self.strip(ui));
            Panel::bottom("marks").frame(bar).show_separator_line(false).show(ui, |ui| self.mark_bar(ui));
        }
        let rect = ui.available_rect_before_wrap();
        let id = self.cur;
        let mut zoom = self.zoom;
        self.photo_at(ui, rect, id, &mut zoom, true);
        self.zoom = zoom;
        // The next ones are fetched already, so that the arrow keys feel instant.
        if let Some(at) = self.position() {
            for i in [at + 1, at + 2, at.wrapping_sub(1)] {
                if let Some(&n) = self.view.get(i) {
                    self.pics.big(&self.photos[n], n, self.look, false);
                }
            }
        }
        if let Some(w) = &self.workers
            && self.photos[id].analysis.is_none()
        {
            w.first(vec![id]);
        }
    }

    /// Draws one photo and handles zooming and moving. Gives back whether it was clicked.
    fn photo_at(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        id: usize,
        zoom: &mut Zoom,
        click_zooms: bool,
    ) -> bool {
        let thumb = self.pics.thumb(&self.photos[id], id);
        let ppp = ui.ctx().pixels_per_point();
        let stage = ui.painter().with_clip_rect(rect);
        let look = self.look;
        let area = rect.shrink(8.0);

        let known =
            self.pics.big(&self.photos[id], id, look, false).map(|b| (b.size, b.fit.resolution_vec2()));
        // Until the new look is ready the normal one stays, which avoids a flash.
        let drawn = if known.is_some() { look } else { Look::Normal };
        let known = known.or_else(|| {
            self.pics.big(&self.photos[id], id, drawn, false).map(|b| (b.size, b.fit.resolution_vec2()))
        });
        let size = match (&known, &self.photos[id].analysis, &thumb) {
            (Some(k), _, _) => k.0,
            (_, Some(a), _) => vec2(a.width as f32, a.height as f32),
            (_, _, Some(t)) => t.resolution_vec2() * 12.0,
            _ => {
                let text = self.pics.errors.get(&id).or(self.photos[id].error.as_ref()).cloned();
                stage.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    text.unwrap_or("Loading".into()),
                    medium(14.0),
                    SOFT,
                );
                return false;
            }
        };
        // Small photos are not blown up beyond twice their size.
        let fitting = (area.width() / size.x).min(area.height() / size.y).min(2.0);
        let mut scale = zoom.scale.map_or(fitting, |s| s / ppp);

        let r = ui.interact(rect, ui.scope_id().with(("stage", id)), Sense::click_and_drag());
        let place = |scale: f32, center: Vec2| {
            let s = size * scale;
            let mut min = rect.center() - center * s;
            // No empty space beside the photo while there is more of it to show.
            for i in 0..2 {
                min[i] = if s[i] <= rect.size()[i] {
                    rect.center()[i] - s[i] / 2.0
                } else {
                    min[i].clamp(rect.max[i] - s[i], rect.min[i])
                };
            }
            Rect::from_min_size(min, s)
        };
        let mut to = place(scale, zoom.center);
        if zoom.scale.is_none() {
            to = place(scale, vec2(0.5, 0.5));
        }
        let mut change = |scale_new: f32, about: egui::Pos2, zoom: &mut Zoom, to: Rect| {
            let at = (about - to.min) / to.size();
            zoom.scale = Some(scale_new * ppp);
            zoom.center = at + (rect.center() - about) / (size * scale_new);
            scale = scale_new;
            place(scale, zoom.center)
        };
        if r.hovered() {
            let (wheel, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            let f = pinch * (wheel * 0.004).exp();
            if f != 1.0
                && let Some(mouse) = r.hover_pos()
            {
                let now = zoom.scale.map_or(fitting, |s| s / ppp);
                let new = (now * f).clamp(fitting, 16.0 / ppp);
                if new <= fitting * 1.001 {
                    *zoom = Zoom::default();
                    to = place(fitting, vec2(0.5, 0.5));
                } else {
                    to = change(new, mouse, zoom, to);
                }
            }
        }
        if r.dragged() && zoom.scale.is_some() {
            zoom.center = (rect.center() - to.min - r.drag_delta()) / to.size();
            to = place(to.width() / size.x, zoom.center);
            // Keep the middle where it really is, so that dragging back reacts at once.
            zoom.center = (rect.center() - to.min) / to.size();
        }
        let clicked = r.clicked();
        if clicked && click_zooms {
            if zoom.scale.is_some() {
                *zoom = Zoom::default();
                to = place(fitting, vec2(0.5, 0.5));
            } else if let Some(mouse) = r.interact_pointer_pos() {
                to = change(1.0 / ppp, mouse, zoom, to);
            }
        }
        if zoom.scale.is_some() {
            ui.ctx().set_cursor_icon(if r.dragged() {
                CursorIcon::Grabbing
            } else if r.hovered() {
                CursorIcon::Grab
            } else {
                CursorIcon::Default
            });
        }

        if let Some((_, fit_size)) = known {
            let need_full = to.width() * ppp > fit_size.x * 1.05 && size.x > fit_size.x;
            if let Some(b) = self.pics.big(&self.photos[id], id, drawn, need_full) {
                stage.image(b.fit.id(), to, uv(), Color32::WHITE);
                if need_full {
                    for (part, t) in &b.tiles {
                        let at = Rect::from_min_max(
                            to.min + part.min.to_vec2() * to.size(),
                            to.min + part.max.to_vec2() * to.size(),
                        );
                        if at.intersects(rect) {
                            stage.image(t.id(), at, uv(), Color32::WHITE);
                        }
                    }
                }
            }
        } else if let Some(t) = &thumb {
            stage.image(t.id(), to, uv(), Color32::WHITE);
        }
        // A photo that has been turned no longer matches the places that were measured.
        let turned =
            drawn == Look::Fixed && self.photos[id].report.as_ref().is_some_and(|r| r.fix.rotate != 0.0);
        if !turned {
            self.overlays(&stage, to, id);
        }
        self.guides(&stage, to, id);
        let zoomed = zoom.scale.map(|s| format!("{:.0} %", s * 100.0));
        let note = match (drawn, look) {
            (Look::Normal, Look::Normal) => None,
            (d, l) if d != l => Some("Working on it"),
            (Look::Fixed, _) => Some("With the suggested fixes"),
            (Look::Clipping, _) => Some("Red: no detail in white. Orange: one colour full. Blue: black"),
            _ => Some("Black and white"),
        };
        let text: Vec<String> = zoomed.into_iter().chain(note.map(String::from)).collect();
        if !text.is_empty() {
            badge(&stage, rect.left_top() + vec2(12.0, 12.0), &text.join("  ·  "));
        }
        clicked
    }

    fn overlays(&self, p: &egui::Painter, to: Rect, id: usize) {
        let Some(a) = &self.photos[id].analysis else { return };
        let at = |x: f32, y: f32| to.min + vec2(x, y) * to.size();
        if self.show_focus && a.blur.cols > 0 {
            // Tiles have a fixed size in pixels, so the last row and column may be cut.
            let tile = (a.long_side() as usize).div_ceil(40).max(32) as f32;
            let (tw, th) = (tile / a.width as f32, tile / a.height as f32);
            let near = a.blur.best * 1.35 + 0.15;
            for (i, v) in a.blur.map.iter().enumerate().filter(|v| *v.1 != 255) {
                let (x, y) = ((i % a.blur.cols) as f32 * tw, (i / a.blur.cols) as f32 * th);
                let b = *v as f32 / 10.0;
                if b <= near {
                    let r = Rect::from_min_max(at(x, y), at((x + tw).min(1.0), (y + th).min(1.0)));
                    p.rect_filled(r, 0, Color32::from_rgba_unmultiplied(98, 220, 122, 84));
                }
            }
            badge(
                p,
                to.left_bottom()
                    .max(p.clip_rect().left_bottom() + vec2(12.0, -40.0))
                    .min(p.clip_rect().left_bottom() + vec2(12.0, -40.0)),
                "Green: in focus",
            );
        }
        if self.show_faces {
            for f in &a.faces {
                let r = Rect::from_min_max(at(f.x, f.y), at(f.x + f.w, f.y + f.h));
                p.rect_stroke(r, 3, Stroke::new(2.0, TEXT), StrokeKind::Outside);
                let text = match f.blur {
                    Some(b) => format!(
                        "{} · {b:.1} px",
                        if relative_blur(b, a.long_side()) < 1.6 { "Eyes sharp" } else { "Eyes soft" }
                    ),
                    None => "Face".into(),
                };
                badge(p, r.left_bottom() + vec2(0.0, 5.0), &text);
            }
            if a.faces.is_empty() {
                badge(p, p.clip_rect().left_bottom() + vec2(12.0, -72.0), "No face found");
            }
        }
        for s in &self.photos[id].dust {
            p.circle_stroke(at(s.0, s.1), (to.width() * 0.012).max(9.0), Stroke::new(1.5, WARN));
        }
    }

    fn guides(&self, p: &egui::Painter, to: Rect, id: usize) {
        let line = Stroke::new(1.0, Color32::from_white_alpha(130));
        let thirds = |r: Rect| {
            for i in 1..3 {
                let f = i as f32 / 3.0;
                let (x, y) = (r.min.x + r.width() * f, r.min.y + r.height() * f);
                p.line_segment([pos2(x, r.min.y), pos2(x, r.max.y)], line);
                p.line_segment([pos2(r.min.x, y), pos2(r.max.x, y)], line);
            }
        };
        match self.guide {
            Guide::None => {}
            Guide::Thirds => thirds(to),
            Guide::Crop(w, h) => {
                let shape = w as f32 / h as f32;
                let size = if to.width() / to.height() > shape {
                    vec2(to.height() * shape, to.height())
                } else {
                    vec2(to.width(), to.width() / shape)
                };
                // Around the people, or else around what is in focus.
                let middle = self.photos[id].analysis.as_ref().map_or(vec2(0.5, 0.5), |a| {
                    if a.faces.is_empty() {
                        return vec2(a.blur.focus.0, a.blur.focus.1);
                    }
                    let n = a.faces.len() as f32;
                    a.faces.iter().fold(Vec2::ZERO, |s, f| s + vec2(f.x + f.w / 2.0, f.y + f.h / 2.0)) / n
                });
                let room = to.size() - size;
                let min = to.min + (middle * to.size() - size / 2.0).max(Vec2::ZERO).min(room);
                let r = Rect::from_min_size(min, size);
                let dim = Color32::from_black_alpha(165);
                for side in [
                    Rect::from_min_max(to.min, pos2(r.min.x, to.max.y)),
                    Rect::from_min_max(pos2(r.max.x, to.min.y), to.max),
                    Rect::from_min_max(pos2(r.min.x, to.min.y), pos2(r.max.x, r.min.y)),
                    Rect::from_min_max(pos2(r.min.x, r.max.y), pos2(r.max.x, to.max.y)),
                ] {
                    p.rect_filled(side, 0, dim);
                }
                p.rect_stroke(r, 0, Stroke::new(1.5, TEXT), StrokeKind::Inside);
                thirds(r);
            }
        }
    }

    fn mark_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let m = self.photos[self.cur].marks;
            if flag_button(ui, m.flag == -1, -1, "Reject").on_hover_text("X").clicked() {
                self.mark(|m| m.flag = if m.flag == -1 { 0 } else { -1 }, true);
            }
            if flag_button(ui, m.flag == 1, 1, "Pick").on_hover_text("P").clicked() {
                self.mark(|m| m.flag = if m.flag == 1 { 0 } else { 1 }, true);
            }
            ui.add_space(8.0);
            if let Some(n) = stars_input(ui, m.stars) {
                self.mark(move |m| m.stars = n, false);
            }
            ui.add_space(8.0);
            for l in 1..6u8 {
                let (r, resp) = ui.allocate_exact_size(vec2(22.0, 28.0), Sense::click());
                let c = LABEL_COLORS[l as usize];
                if m.label == l {
                    ui.painter().circle_stroke(r.center(), 9.5, Stroke::new(1.5, TEXT));
                }
                ui.painter().circle_filled(r.center(), if resp.hovered() { 7.5 } else { 6.5 }, c);
                resp.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::Role::RadioButton,
                        true,
                        m.label == l,
                        LABELS[l as usize],
                    )
                });
                if resp.on_hover_text(LABELS[l as usize]).clicked() {
                    self.mark(move |m| m.label = if m.label == l { 0 } else { l }, false);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let name = Guide::ALL.iter().find(|g| g.0 == self.guide).map_or("", |g| g.1);
                egui::ComboBox::from_id_salt("guide").selected_text(name).width(104.0).show_ui(ui, |ui| {
                    for (g, name) in Guide::ALL {
                        ui.selectable_value(&mut self.guide, g, name);
                    }
                });
                if toggle(ui, self.show_faces, "Faces", "K").clicked() {
                    self.show_faces = !self.show_faces;
                }
                if toggle(ui, self.show_focus, "Focus", "H").clicked() {
                    self.show_focus = !self.show_focus;
                }
                for (look, name, key) in [
                    (Look::Mono, "B&W", "M"),
                    (Look::Clipping, "Clipping", "J"),
                    (Look::Fixed, "With fixes", "F"),
                ] {
                    if toggle(ui, self.look == look, name, key).clicked() {
                        self.look = if self.look == look { Look::Normal } else { look };
                    }
                }
            });
        });
    }

    fn strip(&mut self, ui: &mut egui::Ui) {
        let (h, gap) = (72.0, 4.0);
        let w = 96.0;
        let at = self.position().unwrap_or(0);
        let mut area = egui::ScrollArea::horizontal().auto_shrink(false).id_salt("strip");
        if std::mem::take(&mut self.follow) {
            area = area.horizontal_scroll_offset(
                ((at as f32 + 0.5) * (w + gap) - ui.available_width() / 2.0).max(0.0),
            );
        }
        let mut go = None;
        area.show_viewport(ui, |ui, seen| {
            ui.set_width(self.view.len() as f32 * (w + gap));
            ui.set_height(h);
            let origin = ui.max_rect().min;
            let first = (seen.min.x / (w + gap)) as usize;
            let last = ((seen.max.x / (w + gap)) as usize + 2).min(self.view.len());
            for i in first..last {
                let id = self.view[i];
                let rect = Rect::from_min_size(origin + vec2(i as f32 * (w + gap), 0.0), vec2(w, h));
                let r = ui.interact(rect, ui.scope_id().with(("strip", id)), Sense::click());
                if r.clicked() {
                    go = Some((id, ui.input(|i| i.modifiers)));
                }
                let t = self.pics.thumb(&self.photos[id], id);
                let photo = &self.photos[id];
                let p = ui.painter();
                let on = id == self.cur;
                p.rect_filled(rect, 3, Color32::from_gray(if self.selected.contains(&id) { 66 } else { 22 }));
                let mut picture = rect;
                if let Some(t) = t {
                    picture = fit(t.resolution_vec2(), rect.shrink(3.0));
                    let dim = if photo.marks.flag < 0 {
                        60
                    } else if on || r.hovered() {
                        255
                    } else {
                        190
                    };
                    p.image(t.id(), picture, uv(), Color32::from_white_alpha(dim));
                }
                flag(p, picture.left_top() + vec2(9.0, 9.0), 6.5, photo.marks.flag);
                if photo.marks.label > 0 {
                    let line = Rect::from_min_max(pos2(rect.min.x, rect.max.y - 3.0), rect.max);
                    p.rect_filled(line, 0, LABEL_COLORS[photo.marks.label as usize % 6]);
                }
                if on {
                    p.rect_stroke(rect, 3, Stroke::new(2.0, TEXT), StrokeKind::Inside);
                }
            }
        });
        if let Some((id, m)) = go {
            self.click(id, m);
        }
    }

    pub(super) fn compare_view(&mut self, ui: &mut egui::Ui) {
        self.compare.retain(|i| *i < self.photos.len());
        if self.compare.is_empty() {
            self.mode = Mode::Grid;
            return;
        }
        let list = self.compare.clone();
        let shape = list
            .iter()
            .filter_map(|i| self.photos[*i].analysis.as_ref())
            .map(|a| a.width as f32 / a.height as f32)
            .sum::<f32>()
            / list.len() as f32;
        let area = ui.available_rect_before_wrap();
        // The arrangement in which the photos come out largest.
        let shape = if shape > 0.0 { shape } else { 1.5 };
        let cols = (1..=list.len())
            .max_by(|a, b| {
                let size = |c: usize| {
                    let rows = list.len().div_ceil(c);
                    let (w, h) = (area.width() / c as f32, area.height() / rows as f32 - 72.0);
                    w.min(h * shape)
                };
                size(*a).total_cmp(&size(*b))
            })
            .unwrap_or(1);
        let rows = list.len().div_ceil(cols);
        let cell = vec2(area.width() / cols as f32, area.height() / rows as f32);
        let best = |f: &dyn Fn(usize) -> Option<f32>| {
            let v: Vec<(usize, f32)> = list.iter().filter_map(|i| Some((*i, f(*i)?))).collect();
            let top = v.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1))?;
            // A tiny lead is not worth a word.
            v.iter().all(|x| x.0 == top.0 || top.1 - x.1 > 0.12).then_some(top.0)
        };
        let sharpest = best(&|i| {
            self.photos[i].analysis.as_ref().map(|a| {
                -a.faces
                    .first()
                    .and_then(|f| f.blur)
                    .unwrap_or(a.blur.best)
                    .max(a.blur.motion.map_or(0.0, |m| m.blur))
            })
        });
        let leader = best(&|i| self.photos[i].report.as_ref().map(|_| self.photos[i].quality));
        let mut zoom = self.zoom;
        for (n, id) in list.iter().copied().enumerate() {
            let min = area.min + vec2((n % cols) as f32 * cell.x, (n / cols) as f32 * cell.y);
            let rect = Rect::from_min_size(min, cell).shrink(3.0);
            let view = Rect::from_min_max(rect.min, pos2(rect.max.x, rect.max.y - 66.0));
            if self.photo_at(ui, view, id, &mut zoom, false) {
                self.cur = id;
            }
            let foot = Rect::from_min_max(pos2(rect.min.x, view.max.y), rect.max);
            if self.cur == id {
                ui.painter().rect_stroke(rect, 4, Stroke::new(2.0, TEXT), StrokeKind::Inside);
            }
            let mut tags = Vec::new();
            if leader == Some(id) {
                tags.push("Best score");
            }
            if sharpest == Some(id) {
                tags.push("Sharpest");
            }
            self.foot(ui, foot, id, &tags);
        }
        self.zoom = zoom;
    }

    fn foot(&mut self, ui: &mut egui::Ui, rect: Rect, id: usize, tags: &[&str]) {
        let mut ui = ui
            .new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(10.0, 4.0))).id_salt(("foot", id)));
        ui.spacing_mut().item_spacing.y = 0.0;
        let photo = &self.photos[id];
        let (marks, score) = (photo.marks, photo.score());
        let mut line = vec![photo.stem()];
        line.extend(score.map(|s| format!("{s:.0} points")));
        if let Some(a) = &photo.analysis {
            line.push(match a.faces.first().and_then(|f| f.blur) {
                Some(b) => format!("eyes {b:.1} px"),
                None if a.blur.motion.is_some() => "smeared".into(),
                None => format!("blur {:.1} px", a.blur.best),
            });
        }
        ui.horizontal(|ui| {
            for t in tags {
                ui.label(
                    RichText::new(format!(" {t} "))
                        .font(medium(12.0))
                        .color(Color32::from_gray(18))
                        .background_color(TEXT),
                );
            }
            ui.add(egui::Label::new(soft(line.join("  ·  "))).truncate());
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().interact_size.y = 24.0;
            ui.spacing_mut().button_padding.y = 2.0;
            for (f, name) in [(-1i8, "Reject"), (1, "Pick")] {
                if flag_button(ui, marks.flag == f, f, name).clicked() {
                    self.cur = id;
                    self.mark(move |m| m.flag = if m.flag == f { 0 } else { f }, false);
                }
            }
            if let Some(n) = stars_input(ui, marks.stars) {
                self.cur = id;
                self.mark(move |m| m.stars = n, false);
            }
        });
    }

    pub(super) fn duel_view(&mut self, ui: &mut egui::Ui) {
        let Some(d) = &self.duel else {
            self.mode = Mode::Grid;
            return;
        };
        let (left, right, to_go) = (d.left, d.right, d.rest.len());
        let bar = egui::Frame::new().fill(PANEL).inner_margin(egui::Margin::symmetric(12, 8));
        let mut won = None;
        Panel::bottom("duel").frame(bar).show(ui, |ui| {
            ui.columns(3, |c| {
                c[0].vertical_centered(|ui| {
                    if ui.button("Keep the left one  (Left arrow)").clicked() {
                        won = Some(true);
                    }
                });
                c[1].vertical_centered(|ui| {
                    let left = match to_go {
                        0 => "Last round".into(),
                        1 => "1 more photo after this".into(),
                        n => format!("{n} more photos after this"),
                    };
                    ui.add_space(5.0);
                    ui.label(soft(left));
                });
                c[2].vertical_centered(|ui| {
                    if ui.button("Keep the right one  (Right arrow)").clicked() {
                        won = Some(false);
                    }
                });
            });
        });
        let area = ui.available_rect_before_wrap();
        let mut zoom = self.zoom;
        let half = area.width() / 2.0;
        for (n, id) in [left, right].into_iter().enumerate() {
            let min = area.min + vec2(n as f32 * half, 0.0);
            let view = Rect::from_min_size(min, vec2(half, area.height())).shrink(3.0);
            self.photo_at(ui, view, id, &mut zoom, true);
        }
        self.zoom = zoom;
        if let Some(n) = self.duel.as_ref().and_then(|d| d.rest.first()).copied() {
            self.pics.big(&self.photos[n], n, self.look, false);
        }
        if let Some(l) = won {
            self.duel_win(l);
        }
    }
}

fn badge(p: &egui::Painter, at: egui::Pos2, text: &str) {
    let g = p.layout_no_wrap(text.into(), medium(12.5), TEXT);
    let r = Rect::from_min_size(at, g.size() + vec2(14.0, 8.0));
    p.rect_filled(r, 4, Color32::from_black_alpha(185));
    p.galley(r.min + vec2(7.0, 4.0), g, TEXT);
}

fn toggle(ui: &mut egui::Ui, on: bool, name: &str, key: &str) -> egui::Response {
    let ink = if on { Color32::from_gray(18) } else { TEXT };
    let r = ui.add(egui::Button::new(RichText::new(name).color(ink)).fill(if on { TEXT } else { RAISED }));
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, name));
    r.on_hover_text(key)
}

fn flag_button(ui: &mut egui::Ui, on: bool, kind: i8, name: &str) -> egui::Response {
    let color = if kind > 0 { PICK } else { REJECT };
    let ink = if on { Color32::from_gray(14) } else { TEXT };
    let text = RichText::new(format!("     {name}")).font(medium(14.0)).color(ink);
    let r = ui.add(egui::Button::new(text).fill(if on { color } else { RAISED }));
    let c = pos2(r.rect.min.x + 17.0, r.rect.center().y);
    let mark = if on { ink } else { color };
    if kind > 0 {
        check(ui.painter(), c, 9.0, mark)
    } else {
        cross(ui.painter(), c, 9.0, mark)
    }
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, name));
    r
}

/// Five stars to click. A click on the last lit one takes them all away.
fn stars_input(ui: &mut egui::Ui, now: u8) -> Option<u8> {
    let mut out = None;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for n in 1..=5u8 {
            let (r, resp) = ui.allocate_exact_size(vec2(22.0, 24.0), Sense::click());
            let on = n <= now;
            star(
                ui.painter(),
                r.center(),
                if resp.hovered() { 9.0 } else { 8.0 },
                if on { TEXT } else { SOFT },
                on,
            );
            resp.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, format!("{n} stars"))
            });
            if resp.clicked() {
                out = Some(if now == n { 0 } else { n });
            }
        }
    });
    out
}
