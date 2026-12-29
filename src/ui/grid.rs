use eframe::egui::{self, Align2, Color32, Rect, Sense, Stroke, StrokeKind, pos2, vec2};

use super::theme::*;
use super::{App, Mode};
use crate::advice::Weight;

const GAP: f32 = 10.0;
const CAPTION: f32 = 24.0;

impl App {
    pub(super) fn grid(&mut self, ui: &mut egui::Ui) {
        if self.view.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.38);
                ui.label(title("No photo passes this filter"));
                if ui.button("Show all photos").clicked() {
                    self.set_filter(|f| *f = Default::default());
                }
            });
            return;
        }
        let want = self.settings.thumb;
        let width = ui.available_width() - 14.0;
        let cols = (((width - GAP) / (want + GAP)) as usize).max(1);
        self.columns = cols;
        let cell_w = (width - GAP) / cols as f32 - GAP;
        let cell = vec2(cell_w, (cell_w * 0.72).round() + CAPTION);
        let rows = self.view.len().div_ceil(cols);
        let line = cell.y + GAP;

        let mut area = egui::ScrollArea::vertical().auto_shrink(false).id_salt("grid");
        if std::mem::take(&mut self.follow) {
            // Scroll only as far as needed to see the photo.
            let row = self.position().unwrap_or(0) / cols;
            let now = self.scrolled;
            let seen = ui.available_height();
            let top = row as f32 * line;
            if top < now {
                area = area.vertical_scroll_offset(top);
            } else if top + line + GAP > now + seen {
                area = area.vertical_scroll_offset(top + line + GAP - seen);
            }
        }
        let mut clicked = None;
        let mut opened = None;
        let mut shown = Vec::new();
        let out = area.show_viewport(ui, |ui, seen| {
            ui.set_height(rows as f32 * line + GAP);
            ui.set_width(width);
            let origin = ui.max_rect().min + vec2(GAP, GAP);
            let first = ((seen.min.y / line) as usize).min(rows);
            let last = ((seen.max.y / line) as usize + 1).min(rows);
            // One row more on both sides is loaded, so that scrolling meets finished pictures.
            for i in first.saturating_sub(1) * cols..((last + 1) * cols).min(self.view.len()) {
                let id = self.view[i];
                shown.push(id);
                let at = origin + vec2((i % cols) as f32 * (cell.x + GAP), (i / cols) as f32 * line);
                let rect = Rect::from_min_size(at, cell);
                let r = ui.interact(rect, ui.scope_id().with(("photo", id)), Sense::click());
                r.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, true, self.photos[id].name.clone())
                });
                if r.clicked() {
                    clicked = Some(id);
                }
                if r.double_clicked() {
                    opened = Some(id);
                }
                let next_same = self.settings.sort == super::Sort::Time
                    && i % cols + 1 < cols
                    && self.view.get(i + 1).is_some_and(|n| {
                        self.photos[id].group.is_some() && self.photos[*n].group == self.photos[id].group
                    });
                self.cell(ui, rect, id, r.hovered(), next_same);
            }
        });
        self.scrolled = out.state.clamped_offset().y;
        if let Some(w) = &self.workers
            && self.measured < self.photos.len()
        {
            w.first(shown.into_iter().filter(|i| self.photos[*i].analysis.is_none()).collect());
        }
        if let Some(id) = clicked {
            let m = ui.input(|i| i.modifiers);
            self.click(id, m);
        }
        if let Some(id) = opened {
            self.go(id);
            self.mode = Mode::Single;
        }
    }

    fn cell(&mut self, ui: &egui::Ui, rect: Rect, id: usize, hovered: bool, linked: bool) {
        let p = ui.painter();
        let texture = self.pics.thumb(&self.photos[id], id);
        let photo = &self.photos[id];
        let frame = Rect::from_min_max(rect.min, pos2(rect.max.x, rect.max.y - CAPTION));
        let current = self.cur == id;
        let selected = self.selected.contains(&id);
        if selected || current {
            p.rect_filled(rect.expand(4.0), 4, Color32::from_gray(if selected { 66 } else { 44 }));
        } else if hovered {
            p.rect_filled(rect.expand(4.0), 4, Color32::from_gray(32));
        }
        let picture = match &texture {
            Some(t) => {
                let to = fit(t.resolution_vec2(), frame.shrink(2.0));
                let tint = if photo.marks.flag < 0 { Color32::from_white_alpha(70) } else { Color32::WHITE };
                p.image(t.id(), to, uv(), tint);
                to
            }
            None => {
                p.rect_filled(frame.shrink(2.0), 2, Color32::from_gray(30));
                if let Some(e) = &photo.error {
                    let g = p.layout(e.clone(), egui::FontId::proportional(12.0), SOFT, frame.width() - 24.0);
                    p.with_clip_rect(frame).galley(frame.center() - g.size() / 2.0, g, SOFT);
                }
                frame.shrink(2.0)
            }
        };
        if photo.marks.label > 0 {
            let c = LABEL_COLORS[photo.marks.label as usize % 6];
            p.rect_stroke(picture, 0, Stroke::new(3.0, c), StrokeKind::Outside);
        }
        if current {
            p.rect_stroke(rect.expand(4.0), 4, Stroke::new(2.0, TEXT), StrokeKind::Inside);
        }
        if photo.marks.flag != 0 {
            flag(p, picture.left_top() + vec2(14.0, 14.0), 9.0, photo.marks.flag);
        }
        if linked {
            // A thread to the next photo of the same group.
            let y = frame.center().y;
            p.line_segment(
                [pos2(rect.max.x - 2.0, y), pos2(rect.max.x + GAP + 2.0, y)],
                Stroke::new(3.0, SOFT),
            );
        }
        if photo.winner {
            let at = picture.right_top() + vec2(-6.0, 6.0);
            let g = p.layout_no_wrap("Best".into(), medium(12.0), Color32::from_gray(18));
            let tag = Align2::RIGHT_TOP.anchor_size(at, g.size() + vec2(10.0, 4.0));
            p.rect_filled(tag, 3, TEXT);
            p.galley(tag.min + vec2(5.0, 2.0), g, Color32::BLACK);
        }
        if photo.raw.is_some() {
            let at = picture.right_bottom() + vec2(-6.0, -6.0);
            let g = p.layout_no_wrap("RAW".into(), medium(10.5), TEXT);
            let tag = Align2::RIGHT_BOTTOM.anchor_size(at, g.size() + vec2(8.0, 3.0));
            p.rect_filled(tag, 3, Color32::from_black_alpha(170));
            p.galley(tag.min + vec2(4.0, 1.5), g, TEXT);
        }

        // Caption: stars or the name on the left, the score on the right.
        let y = rect.max.y - CAPTION / 2.0 + 3.0;
        let mut right = rect.max.x - 4.0;
        if let Some(r) = &photo.report {
            let t =
                p.text(pos2(right, y), Align2::RIGHT_CENTER, format!("{:.0}", r.score), medium(13.0), TEXT);
            right = t.min.x - 6.0;
            if r.worst() != Weight::Note {
                weight(p, pos2(right - 5.0, y), 5.0, r.worst());
                right -= 14.0;
            }
        }
        let mut left = rect.min.x + 4.0;
        for i in 0..photo.marks.stars {
            star(p, pos2(left + 6.0 + i as f32 * 13.0, y), 6.0, TEXT, true);
        }
        left += photo.marks.stars as f32 * 13.0 + if photo.marks.stars > 0 { 6.0 } else { 0.0 };
        if right - left > 24.0 {
            let font = egui::FontId::proportional(12.5);
            let mut job = egui::text::LayoutJob::simple_singleline(photo.stem(), font, SOFT);
            job.wrap = egui::text::TextWrapping::truncate_at_width(right - left - 4.0);
            let g = p.layout_job(job);
            p.galley(pos2(left, y - g.size().y / 2.0), g, SOFT);
        }
    }
}
