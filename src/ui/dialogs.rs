//! Windows that ask something, and the longer jobs that follow from them.

use eframe::egui::{self, Id, Modal, RichText, vec2};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, channel};

use super::theme::*;
use super::{App, keys, short_name};
use crate::engine::{self, Photo};
use crate::export::{self, How, Item, Options, Outcome, Progress};
use crate::pick;
use crate::store::Marks;
use crate::xmp;

pub enum Dialog {
    Help,
    Suggest {
        count: usize,
        reject: bool,
        keep_marks: bool,
    },
    Export(Export),
    Paste(String),
    /// What to do with the rejected photos, and how many there are.
    Rejected(usize),
}

impl Dialog {
    pub fn suggest(photos: &[Photo]) -> Self {
        let n = photos.len();
        Dialog::Suggest { count: (n / 5).clamp(1.min(n), 60), reject: false, keep_marks: true }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Picked,
    Selected,
    Shown,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Copy,
    Move,
    Jpeg,
    Gallery,
    Sidecars,
    List,
    Table,
}

pub struct Export {
    which: Which,
    kind: Kind,
    to: Option<PathBuf>,
    rename: String,
    with_raw: bool,
    marks: bool,
    small: bool,
    long_side: u32,
    quality: u8,
    apply_fix: bool,
}

pub struct Task {
    name: String,
    total: usize,
    progress: Arc<Progress>,
    result: Receiver<Result<Outcome, String>>,
    /// The folder has changed, so it must be read again.
    reload: bool,
    done: String,
}

/// Fixed at the top, so that nothing slides under the pointer when a choice changes the height.
fn top_area(name: &str) -> egui::Area {
    Modal::default_area(Id::unique(name)).anchor(egui::Align2::CENTER_TOP, vec2(0.0, 110.0))
}

impl App {
    pub(super) fn open_export(&mut self) {
        let which = if self.selected.len() > 1 {
            Which::Selected
        } else if self.photos.iter().any(|p| p.marks.flag == 1) {
            Which::Picked
        } else {
            Which::Shown
        };
        self.dialog = Some(Dialog::Export(Export {
            which,
            kind: Kind::Copy,
            to: self.folder.as_ref().map(|f| f.join("Picks")),
            rename: "{name}".into(),
            with_raw: true,
            marks: true,
            small: true,
            long_side: 2048,
            quality: 88,
            apply_fix: false,
        }));
    }

    fn chosen(&self, which: Which) -> Vec<usize> {
        match which {
            Which::Picked => (0..self.photos.len()).filter(|i| self.photos[*i].marks.flag == 1).collect(),
            Which::Selected if self.selected.len() > 1 => self.selected.iter().copied().collect(),
            Which::Selected => self.photo().map(|_| self.cur).into_iter().collect(),
            Which::Shown => self.view.clone(),
        }
    }

    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        if self.task.is_some() {
            self.task_window(ctx);
            return;
        }
        let Some(mut dialog) = self.dialog.take() else { return };
        let mut stay = true;
        let wide = if matches!(dialog, Dialog::Help) { 760.0 } else { 480.0 };
        let r = Modal::new(Id::unique("dialog")).area(top_area("dialog")).frame(dialog_frame(ctx)).show(
            ctx,
            |ui| {
                ui.set_width(wide);
                match &mut dialog {
                    Dialog::Help => help(ui),
                    Dialog::Suggest { count, reject, keep_marks } => {
                        stay = self.suggest_window(ui, count, reject, keep_marks)
                    }
                    Dialog::Export(e) => stay = self.export_window(ui, e),
                    Dialog::Paste(text) => stay = self.paste_window(ui, text),
                    Dialog::Rejected(n) => stay = self.rejected_window(ui, *n),
                }
            },
        );
        // A window that has opened another one has put it in place already.
        if stay && !r.should_close() && self.dialog.is_none() {
            self.dialog = Some(dialog);
        }
    }

    // Suggestions -----------------------------------------------------------------------------

    fn suggest_window(
        &mut self,
        ui: &mut egui::Ui,
        count: &mut usize,
        reject: &mut bool,
        keep: &mut bool,
    ) -> bool {
        ui.heading("Suggest picks");
        let measured = self.photos.iter().filter(|p| p.analysis.is_some()).count();
        ui.label(soft("Takes the technically best photos and avoids showing the same moment twice. It cannot judge expressions or meaning, so look through the result."));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.label("How many photos do you need?");
            ui.add(egui::DragValue::new(count).range(1..=measured.max(1)).speed(0.3));
            ui.label(soft(format!("of {measured}")));
        });
        ui.checkbox(reject, "Reject the weaker photos of each group");
        ui.checkbox(keep, "Leave photos that I have marked already");
        if measured < self.photos.len() {
            ui.label(
                RichText::new(format!(
                    "{} photos are not measured yet and are left out.",
                    self.photos.len() - measured
                ))
                .color(WARN),
            );
        }
        ui.add_space(14.0);
        let mut stay = true;
        ui.horizontal(|ui| {
            if primary(ui, measured > 0, "Mark them").clicked() {
                self.suggest(*count, *reject, *keep);
                stay = false;
            }
            if ui.button("Cancel").clicked() {
                stay = false;
            }
        });
        stay
    }

    fn suggest(&mut self, count: usize, reject: bool, keep: bool) {
        let ids: Vec<usize> = (0..self.photos.len())
            .filter(|i| {
                let p = &self.photos[*i];
                p.analysis.is_some() && !(keep && p.marks.flag != 0)
            })
            .collect();
        let all: Vec<_> = ids.iter().filter_map(|i| engine::candidate(&self.photos[*i])).collect();
        let chosen = pick::best_set(&all, count);
        let taken: std::collections::HashSet<usize> = chosen.iter().map(|i| ids[*i]).collect();
        let mut list = Vec::new();
        for i in ids {
            let old = self.photos[i].marks;
            let p = &self.photos[i];
            let flag = if taken.contains(&i) {
                1
            } else if reject && p.group.is_some() && !p.winner {
                -1
            } else {
                old.flag
            };
            if flag != old.flag {
                list.push((i, old, Marks { flag, ..old }));
            }
        }
        let picked = list.iter().filter(|c| c.2.flag == 1).count();
        self.apply_marks(list);
        self.refilter();
        self.say(format!("{picked} photos picked. Ctrl+Z takes it back."), false);
    }

    // Export ----------------------------------------------------------------------------------

    fn export_window(&mut self, ui: &mut egui::Ui, e: &mut Export) -> bool {
        ui.heading("Export");
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            for (w, name) in
                [(Which::Picked, "Picked"), (Which::Selected, "Selected"), (Which::Shown, "All shown")]
            {
                let n = self.chosen(w).len();
                ui.selectable_value(&mut e.which, w, format!("{name} ({n})"));
            }
        });
        ui.separator();
        for (k, name, hint) in [
            (Kind::Copy, "Copy the originals", "To another folder. Nothing changes here."),
            (Kind::Move, "Move the originals", "RAW files and sidecars go along."),
            (Kind::Jpeg, "New JPEG files", "Smaller, and with the suggested fixes if you want."),
            (
                Kind::Gallery,
                "Page for a client",
                "One file to send. The client clicks what they like and sends a list back.",
            ),
            (
                Kind::Sidecars,
                "Stars and settings for Lightroom",
                "XMP files beside the photos. Existing edits stay.",
            ),
            (Kind::List, "List of names", "On the clipboard, for the search of another program."),
            (Kind::Table, "Table with all measurements", "CSV for Excel."),
        ] {
            ui.radio_value(&mut e.kind, k, name).on_hover_text(hint);
        }
        ui.separator();
        let files = matches!(e.kind, Kind::Copy | Kind::Move | Kind::Jpeg);
        if files {
            ui.horizontal(|ui| {
                ui.label("To");
                let name = e.to.as_ref().map_or("Choose a folder".into(), |t| t.display().to_string());
                if ui.add(egui::Button::new(name).truncate()).clicked()
                    && let Some(f) = rfd::FileDialog::new().set_title("Where to?").pick_folder()
                {
                    e.to = Some(f);
                }
            });
            ui.horizontal(|ui| {
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut e.rename).desired_width(200.0));
                ui.label(soft("{name} {n} {date} {time} {stars}"));
            });
        }
        if e.kind == Kind::Copy {
            ui.checkbox(&mut e.with_raw, "Also the RAW files that belong to them");
        }
        if matches!(e.kind, Kind::Copy | Kind::Jpeg) {
            ui.checkbox(&mut e.marks, "Write stars and labels into the copies");
        }
        if e.kind == Kind::Jpeg {
            ui.horizontal(|ui| {
                ui.checkbox(&mut e.small, "Longest side");
                ui.add_enabled(
                    e.small,
                    egui::DragValue::new(&mut e.long_side).range(320..=12000).suffix(" px"),
                );
                ui.add_space(12.0);
                ui.label("Quality");
                ui.add(egui::DragValue::new(&mut e.quality).range(40..=100));
            });
            ui.checkbox(&mut e.apply_fix, "Apply the suggested fixes");
        }
        if e.kind == Kind::Sidecars {
            ui.checkbox(&mut e.apply_fix, "Also the suggested settings, where no edits exist yet");
            ui.label(soft("Lightroom reads these files for RAW photos. After writing, choose Read Metadata from File there."));
        }
        ui.add_space(12.0);
        let ids = self.chosen(e.which);
        let ready = !ids.is_empty() && (!files || e.to.is_some());
        let word = match e.kind {
            Kind::Copy => "Copy",
            Kind::Move => "Move",
            Kind::List => "Copy the list",
            Kind::Sidecars => "Write",
            _ => "Save",
        };
        let mut stay = true;
        ui.horizontal(|ui| {
            if primary(ui, ready, word).clicked() {
                stay = !self.start_export(ui.ctx(), e, &ids);
            }
            if ui.button("Cancel").clicked() {
                stay = false;
            }
            if ui
                .button("Pick from a list...")
                .on_hover_text("Paste the names that a client sent back")
                .clicked()
            {
                self.dialog = Some(Dialog::Paste(String::new()));
            }
            let rejected = self.photos.iter().filter(|p| p.marks.flag == -1).count();
            if rejected > 0
                && ui.button("Rejected...").on_hover_text("Put the rejected photos aside").clicked()
            {
                self.dialog = Some(Dialog::Rejected(rejected));
            }
        });
        stay
    }

    /// True when it has started or is done.
    fn start_export(&mut self, ctx: &egui::Context, e: &Export, ids: &[usize]) -> bool {
        let items: Vec<Item> = ids.iter().map(|i| Item::of(&self.photos[*i])).collect();
        let total = items.len();
        let folder = self.folder.clone().unwrap_or_default();
        match e.kind {
            Kind::Copy | Kind::Move | Kind::Jpeg => {
                let how = match e.kind {
                    Kind::Copy => How::Copy,
                    Kind::Move => How::Move,
                    _ => How::Jpeg,
                };
                let Some(to) = e.to.clone() else { return false };
                let options = Options {
                    how,
                    rename: e.rename.clone(),
                    with_raw: e.with_raw,
                    marks: e.marks,
                    long_side: e.small.then_some(e.long_side),
                    quality: e.quality,
                    apply_fix: e.apply_fix,
                    to: to.clone(),
                };
                let (name, word) = match how {
                    How::Copy => ("Copying", "copied"),
                    How::Move => ("Moving", "moved"),
                    How::Jpeg => ("Saving", "saved"),
                };
                self.start(
                    ctx,
                    name,
                    total,
                    how == How::Move,
                    format!("{word} to {}", short_name(&to)),
                    move |p| export::run(&items, &options, p),
                );
            }
            Kind::Gallery => {
                let title = short_name(&folder);
                let name = format!("{title} - choose photos.html");
                let Some(to) =
                    rfd::FileDialog::new().set_file_name(name).add_filter("Web page", &["html"]).save_file()
                else {
                    return false;
                };
                let done = format!("in {}", short_name(&to));
                self.start(ctx, "Making the page", total, false, done, move |p| {
                    export::gallery(&items, &title, &to, p)
                });
            }
            Kind::Sidecars => {
                let fixes = e.apply_fix;
                self.start(ctx, "Writing", total, false, "have their XMP file".into(), move |p| {
                    let mut out = Outcome::default();
                    for i in &items {
                        // Of a pair, the RAW file is the one that gets developed.
                        let file = i.raw.as_ref().unwrap_or(&i.path);
                        match xmp::write_sidecar(file, i.marks, fixes.then_some(&i.fix)) {
                            Ok(()) => out.done += 1,
                            Err(e) => out.errors.push(format!("{e:#}")),
                        }
                        p.done.fetch_add(1, Ordering::Relaxed);
                    }
                    Ok(out)
                });
            }
            Kind::List => {
                ctx.copy_text(export::name_list(ids.iter().map(|i| &self.photos[*i])));
                self.say(format!("{total} names copied"), false);
            }
            Kind::Table => {
                let name = format!("{}.csv", short_name(&folder));
                let Some(to) =
                    rfd::FileDialog::new().set_file_name(name).add_filter("Table", &["csv"]).save_file()
                else {
                    return false;
                };
                match std::fs::write(&to, export::csv(ids.iter().map(|i| &self.photos[*i]))) {
                    Ok(()) => self.say(format!("Table saved in {}", short_name(&to)), false),
                    Err(e) => self.say(format!("The table could not be saved: {e}"), true),
                }
            }
        }
        true
    }

    fn paste_window(&mut self, ui: &mut egui::Ui, text: &mut String) -> bool {
        ui.heading("Pick from a list");
        ui.label(soft("Paste the message from your client. Every photo that is named in it gets picked."));
        ui.add_space(6.0);
        egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(text)
                    .desired_rows(8)
                    .desired_width(f32::INFINITY)
                    .hint_text("IMG_0412, IMG_0420..."),
            );
        });
        let found = export::match_list(text, &self.photos);
        ui.label(if text.trim().is_empty() {
            String::new()
        } else {
            format!("{} photos found", found.len())
        });
        ui.add_space(8.0);
        let mut stay = true;
        ui.horizontal(|ui| {
            if primary(ui, !found.is_empty(), "Pick them").clicked() {
                self.change(&found, |m| m.flag = 1);
                self.refilter();
                self.say(format!("{} photos picked", found.len()), false);
                stay = false;
            }
            if ui.button("Cancel").clicked() {
                stay = false;
            }
        });
        stay
    }

    fn rejected_window(&mut self, ui: &mut egui::Ui, n: usize) -> bool {
        ui.heading(if n == 1 { "1 rejected photo".into() } else { format!("{n} rejected photos") });
        ui.label("Put them aside in a subfolder, or send them to the Recycle Bin. RAW files and sidecars go along.");
        ui.add_space(14.0);
        let mut stay = true;
        let items: Vec<Item> = self.photos.iter().filter(|p| p.marks.flag == -1).map(Item::of).collect();
        ui.horizontal(|ui| {
            let ctx = ui.ctx().clone();
            if primary(ui, true, &format!("Move to {}", export::REJECTED)).clicked() {
                let to = self.folder.clone().unwrap_or_default().join(export::REJECTED);
                let options = Options {
                    to,
                    how: How::Move,
                    rename: "{name}".into(),
                    with_raw: true,
                    marks: false,
                    long_side: None,
                    quality: 90,
                    apply_fix: false,
                };
                let done = format!("moved to {}", export::REJECTED);
                self.start(&ctx, "Moving", items.len(), true, done, move |p| {
                    export::run(&items, &options, p)
                });
                stay = false;
            } else if ui.button("Recycle Bin").clicked() {
                self.start(&ctx, "Removing", items.len(), true, "in the Recycle Bin".into(), move |p| {
                    let mut out = Outcome::default();
                    for i in &items {
                        let mut files = vec![i.path.clone()];
                        files.extend(i.raw.clone());
                        let sides: Vec<PathBuf> =
                            files.iter().map(|f| xmp::sidecar(f)).filter(|s| s.exists()).collect();
                        files.extend(sides);
                        match trash::delete_all(&files) {
                            Ok(()) => out.done += 1,
                            Err(e) => out.errors.push(format!("{}: {e}", i.path.display())),
                        }
                        p.done.fetch_add(1, Ordering::Relaxed);
                        if p.stop.load(Ordering::Relaxed) {
                            break;
                        }
                    }
                    Ok(out)
                });
                stay = false;
            }
            if ui.button("Cancel").clicked() {
                stay = false;
            }
        });
        stay
    }

    // Longer jobs -----------------------------------------------------------------------------

    fn start(
        &mut self,
        ctx: &egui::Context,
        name: &str,
        total: usize,
        reload: bool,
        done: String,
        work: impl FnOnce(&Progress) -> anyhow::Result<Outcome> + Send + 'static,
    ) {
        let progress = Arc::new(Progress::default());
        let (tx, result) = channel();
        let (p, ctx) = (progress.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(work(&p).map_err(|e| format!("{e:#}")));
            ctx.request_repaint();
        });
        self.task = Some(Task { name: name.into(), total, progress, result, reload, done });
    }

    fn task_window(&mut self, ctx: &egui::Context) {
        let Some(t) = &self.task else { return };
        ctx.request_repaint_after_secs(0.1);
        Modal::new(Id::unique("task")).frame(dialog_frame(ctx)).show(ctx, |ui| {
            ui.set_width(360.0);
            let n = t.progress.done.load(Ordering::Relaxed);
            ui.label(title(format!("{} {} of {}", t.name, (n + 1).min(t.total), t.total)));
            ui.add(egui::ProgressBar::new(n as f32 / t.total.max(1) as f32).desired_height(6.0).fill(TEXT));
            ui.add_space(6.0);
            if ui.button("Stop").clicked() {
                t.progress.stop.store(true, Ordering::Relaxed);
            }
        });
    }

    pub(super) fn finish_task(&mut self, ctx: &egui::Context) {
        let Some(result) = self.task.as_ref().and_then(|t| t.result.try_recv().ok()) else { return };
        let Some(t) = self.task.take() else { return };
        let folder = self.folder.clone();
        if t.reload
            && let Some(f) = folder
        {
            self.open(ctx, &f);
        }
        match result {
            Ok(o) if o.errors.is_empty() => {
                let s = if o.done == 1 { "photo" } else { "photos" };
                self.say(format!("{} {s} {}", o.done, t.done), false);
            }
            Ok(o) => {
                let more = if o.errors.len() > 1 {
                    format!(" and {} more", o.errors.len() - 1)
                } else {
                    String::new()
                };
                self.say(format!("{} of {} done. Failed: {}{more}", o.done, t.total, o.errors[0]), true);
            }
            Err(e) => self.say(e, true),
        }
    }
}

fn help(ui: &mut egui::Ui) {
    ui.heading("Keys");
    ui.add_space(6.0);
    ui.columns(2, |c| {
        for (i, (name, list)) in keys::HELP.iter().enumerate() {
            let ui = &mut c[i % 2];
            ui.label(RichText::new(*name).font(medium(14.0)));
            egui::Grid::new(name).num_columns(2).spacing(vec2(14.0, 4.0)).show(ui, |ui| {
                for (key, what) in *list {
                    ui.label(RichText::new(*key).font(medium(13.0)));
                    ui.label(soft(*what));
                    ui.end_row();
                }
            });
            ui.add_space(12.0);
        }
    });
}
