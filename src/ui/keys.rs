use eframe::egui::{self, Key, Modifiers, vec2};

use super::dialogs::Dialog;
use super::pictures::Look;
use super::{App, Guide, Mode, Zoom};

/// Shown in the help window, in this order.
pub const HELP: &[(&str, &[(&str, &str)])] = &[
    (
        "Choose",
        &[
            ("P", "Pick"),
            ("X", "Reject"),
            ("U", "Take the mark away"),
            ("1 to 5, 0", "Stars"),
            ("6 to 9", "Colour label"),
            ("B", "Keep the best of the group, reject the rest"),
            ("Ctrl+Z, Ctrl+Y", "Undo, redo"),
        ],
    ),
    (
        "Look",
        &[
            ("G", "Grid"),
            ("E, Enter", "Single photo"),
            ("C", "Compare side by side"),
            ("V", "Duel: two at a time"),
            ("R", "The whole shoot"),
            ("Arrows", "Next and previous photo"),
            ("[ and ]", "Previous and next group"),
        ],
    ),
    (
        "Check",
        &[
            ("Space, Z", "100 % at the eyes or the sharpest place"),
            ("Wheel, drag", "Zoom, move"),
            ("F", "With the suggested fixes"),
            ("J", "Lost highlights and shadows"),
            ("H", "Where it is sharp"),
            ("K", "Faces"),
            ("M", "Black and white"),
            ("T", "Thirds and crops"),
        ],
    ),
    (
        "More",
        &[
            ("S", "Suggest picks"),
            ("Ctrl+E", "Export"),
            ("Ctrl+A, Ctrl+D", "Select all, select none"),
            ("Shift or Ctrl+click", "Select several"),
            ("Tab", "Hide the panels"),
            ("F11", "Full screen"),
            ("F5", "Look for new photos"),
        ],
    ),
];

impl App {
    pub(super) fn keys(&mut self, ctx: &egui::Context) {
        if ctx.text_edit_focused() || self.task.is_some() {
            return;
        }
        let hit = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
        let ctrl = Modifiers::COMMAND;
        let none = Modifiers::NONE;
        if self.dialog.is_some() {
            if hit(none, Key::Escape) {
                self.dialog = None;
            }
            return;
        }
        if hit(ctrl, Key::O) {
            self.choose_folder(ctx);
        }
        if hit(none, Key::F11) {
            self.full_screen = !self.full_screen;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.full_screen));
        }
        if self.photos.is_empty() {
            return;
        }
        if hit(ctrl | Modifiers::SHIFT, Key::Z) || hit(ctrl, Key::Y) {
            self.undo(false);
        }
        if hit(ctrl, Key::Z) {
            self.undo(true);
        }
        if hit(ctrl, Key::A) {
            self.selected = self.view.iter().copied().collect();
        }
        if hit(ctrl, Key::D) {
            self.selected.clear();
        }
        if hit(ctrl, Key::E) {
            self.open_export();
        }
        if hit(none, Key::F5)
            && let Some(f) = self.folder.clone()
        {
            self.open(ctx, &f);
            return;
        }
        if hit(Modifiers::SHIFT, Key::Questionmark) || hit(none, Key::Questionmark) || hit(none, Key::F1) {
            self.dialog = Some(Dialog::Help);
        }
        // Everything below is a plain letter, which must not fire together with Ctrl.
        if ctx.input(|i| i.modifiers.command || i.modifiers.alt) {
            return;
        }
        if hit(none, Key::Escape) {
            if self.full_screen {
                self.full_screen = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            } else if self.zoom.scale.is_some() && self.mode != Mode::Grid {
                self.zoom = Zoom::default();
            } else if self.mode != Mode::Grid {
                self.duel = None;
                self.set_mode(Mode::Grid);
            } else {
                self.selected.clear();
            }
        }
        for (key, mode) in [
            (Key::G, Mode::Grid),
            (Key::E, Mode::Single),
            (Key::C, Mode::Compare),
            (Key::V, Mode::Duel),
            (Key::R, Mode::Shoot),
        ] {
            if hit(none, key) {
                self.set_mode(mode);
            }
        }
        if hit(none, Key::S) {
            self.dialog = Some(Dialog::suggest(&self.photos));
        }
        if hit(none, Key::Tab) {
            let on = !(self.settings.left || self.settings.right);
            (self.settings.left, self.settings.right) = (on, on);
            self.save_settings();
        }
        if self.mode == Mode::Shoot {
            return;
        }

        let toggle = |now: Look, look: Look| if now == look { Look::Normal } else { look };
        for (key, look) in [(Key::F, Look::Fixed), (Key::J, Look::Clipping), (Key::M, Look::Mono)] {
            if hit(none, key) {
                self.look = toggle(self.look, look);
                if self.mode == Mode::Grid {
                    self.mode = Mode::Single;
                }
            }
        }
        if hit(none, Key::H) {
            self.show_focus = !self.show_focus;
        }
        if hit(none, Key::K) {
            self.show_faces = !self.show_faces;
        }
        if hit(none, Key::T) {
            let at = Guide::ALL.iter().position(|g| g.0 == self.guide).unwrap_or(0);
            self.guide = Guide::ALL[(at + 1) % Guide::ALL.len()].0;
        }

        if self.mode == Mode::Duel {
            if hit(none, Key::ArrowLeft) {
                self.duel_win(true);
            } else if hit(none, Key::ArrowRight) {
                self.duel_win(false);
            }
            if hit(none, Key::Z) || hit(none, Key::Space) {
                self.toggle_zoom(self.duel.as_ref().map_or(self.cur, |d| d.left));
            }
            return;
        }

        if hit(none, Key::Space) || hit(none, Key::Z) {
            if self.mode == Mode::Grid {
                self.set_mode(Mode::Single);
            } else {
                self.toggle_zoom(self.cur);
            }
        }
        if hit(none, Key::Enter) {
            self.set_mode(if self.mode == Mode::Grid { Mode::Single } else { Mode::Grid });
        }
        let shift = ctx.input(|i| i.modifiers.shift);
        let row = if self.mode == Mode::Grid { self.columns as isize } else { 1 };
        let steps = [
            (Key::ArrowLeft, -1),
            (Key::ArrowRight, 1),
            (Key::ArrowUp, -row),
            (Key::ArrowDown, row),
            (Key::PageUp, -row * 4),
            (Key::PageDown, row * 4),
            (Key::Home, -1_000_000),
            (Key::End, 1_000_000),
        ];
        for (key, by) in steps {
            if ctx.input_mut(|i| i.consume_key(if shift { Modifiers::SHIFT } else { none }, key)) {
                if self.mode == Mode::Compare {
                    let n = self.compare.len() as isize;
                    let at = self.compare.iter().position(|i| *i == self.cur).unwrap_or(0) as isize;
                    self.cur = self.compare[(at + by.signum()).rem_euclid(n.max(1)) as usize];
                } else if shift && self.mode == Mode::Grid {
                    let anchor = self.anchor;
                    self.step(by);
                    self.anchor = anchor;
                    self.click(self.cur, Modifiers::SHIFT);
                } else {
                    self.step(by);
                }
            }
        }
        if hit(none, Key::OpenBracket) {
            self.step_group(false);
        }
        if hit(none, Key::CloseBracket) {
            self.step_group(true);
        }
        if hit(none, Key::P) {
            self.mark(|m| m.flag = 1, true);
        }
        if hit(none, Key::X) || hit(none, Key::Delete) {
            self.mark(|m| m.flag = -1, true);
        }
        if hit(none, Key::U) {
            self.mark(|m| m.flag = 0, false);
        }
        if hit(none, Key::B) {
            self.keep_best();
        }
        let numbers = [Key::Num0, Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5];
        for (n, key) in numbers.into_iter().enumerate() {
            if hit(none, key) {
                self.mark(move |m| m.stars = n as u8, true);
            }
        }
        for (n, key) in [Key::Num6, Key::Num7, Key::Num8, Key::Num9].into_iter().enumerate() {
            if hit(none, key) {
                let label = n as u8 + 1;
                let same = self.photos.get(self.cur).is_some_and(|p| p.marks.label == label);
                self.mark(move |m| m.label = if same { 0 } else { label }, false);
            }
        }
    }

    /// To 100 % where it matters: the eyes of the biggest face, or else the sharpest place.
    pub(super) fn toggle_zoom(&mut self, id: usize) {
        if self.zoom.scale.is_some() {
            self.zoom = Zoom::default();
            return;
        }
        let Some(a) = self.photos.get(id).and_then(|p| p.analysis.as_ref()) else { return };
        let center = match a.faces.first() {
            Some(f) => vec2(f.x + f.w * 0.5, f.y + f.h * 0.4),
            None => vec2(a.blur.focus.0, a.blur.focus.1),
        };
        self.zoom = Zoom { scale: Some(1.0), center };
    }
}
