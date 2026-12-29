//! The window.

mod dialogs;
mod drive;
mod grid;
mod keys;
mod pictures;
mod shoot;
mod side;
mod stage;
mod theme;

use eframe::egui::{self, Align, Color32, Layout, Panel, RichText, Vec2, vec2};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use crate::advice::Kind;
use crate::engine::{self, Job, Photo, Workers};
use crate::store::{Marks, Store};
use dialogs::Dialog;
use pictures::{Look, Pictures};
use theme::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Grid,
    Single,
    Compare,
    Duel,
    Shoot,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Sort {
    Time,
    Name,
    Best,
    Worst,
    Stars,
}
impl Sort {
    const ALL: [(Sort, &str); 5] = [
        (Sort::Time, "Time taken"),
        (Sort::Name, "File name"),
        (Sort::Best, "Best first"),
        (Sort::Worst, "Worst first"),
        (Sort::Stars, "Most stars"),
    ];
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Show {
    #[default]
    All,
    Picked,
    Unmarked,
    Rejected,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Filter {
    pub show: Show,
    pub stars: u8,
    pub label: u8,
    pub problem: Option<Kind>,
    pub clean: bool,
    pub faces: Option<bool>,
    /// Only the best photo of each group, and photos on their own.
    pub best_only: bool,
    pub grouped: bool,
    pub camera: Option<String>,
    pub text: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub thumb: f32,
    pub advance: bool,
    pub deep: bool,
    pub left: bool,
    pub right: bool,
    pub sort: Sort,
    pub recent: Vec<PathBuf>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            thumb: 200.0,
            advance: true,
            deep: false,
            left: true,
            right: true,
            sort: Sort::Time,
            recent: vec![],
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Zoom {
    /// Pixels on the screen per pixel of the photo. None fits the photo into the window.
    pub scale: Option<f32>,
    /// The place of the photo that is in the middle, 0..1.
    pub center: Vec2,
}
impl Default for Zoom {
    fn default() -> Self {
        Self { scale: None, center: vec2(0.5, 0.5) }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Guide {
    None,
    Thirds,
    /// Width and height of the crop.
    Crop(u8, u8),
}
impl Guide {
    const ALL: [(Guide, &str); 6] = [
        (Guide::None, "No guide"),
        (Guide::Thirds, "Thirds"),
        (Guide::Crop(4, 5), "4:5 post"),
        (Guide::Crop(9, 16), "9:16 story"),
        (Guide::Crop(1, 1), "1:1 square"),
        (Guide::Crop(16, 9), "16:9 wide"),
    ];
}

/// Two photos at a time, until one is left.
pub struct Duel {
    pub left: usize,
    pub right: usize,
    pub rest: Vec<usize>,
    pub all: Vec<usize>,
}

pub struct App {
    store: Arc<Store>,
    settings: Settings,
    folder: Option<PathBuf>,
    scanning: Option<Receiver<anyhow::Result<Vec<Photo>>>>,
    photos: Vec<Photo>,
    workers: Option<Workers>,
    measured: usize,
    dirty: bool,
    compared: Instant,
    pics: Pictures,
    /// Ids of the photos that pass the filter, in the order shown.
    view: Vec<usize>,
    cur: usize,
    anchor: usize,
    selected: BTreeSet<usize>,
    mode: Mode,
    filter: Filter,
    undo: Vec<Vec<(usize, Marks, Marks)>>,
    redo: Vec<Vec<(usize, Marks, Marks)>>,
    zoom: Zoom,
    look: Look,
    show_focus: bool,
    show_faces: bool,
    guide: Guide,
    compare: Vec<usize>,
    duel: Option<Duel>,
    dialog: Option<Dialog>,
    task: Option<dialogs::Task>,
    toast: Option<(String, bool, Instant)>,
    /// Scroll the grid and the strip to the current photo.
    follow: bool,
    columns: usize,
    scrolled: f32,
    full_screen: bool,
    drive: drive::Drive,
}

pub fn run(folder: Option<PathBuf>) -> anyhow::Result<()> {
    let store = Arc::new(Store::open(&crate::store::data_dir()).or_else(|_| Store::in_memory())?);
    let icon = egui::IconData { rgba: icon(64), width: 64, height: 64 };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Pickwright")
            .with_app_id("pickwright")
            .with_icon(icon)
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([900.0, 560.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "pickwright",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(&cc.egui_ctx, store, folder)))),
    )
    .map_err(|e| anyhow::anyhow!("the window could not be opened: {e}"))
}

/// A white check on a dark round-cornered square.
fn icon(n: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(n * n * 4);
    let line = |p: Vec2, a: Vec2, b: Vec2| {
        let t = ((p - a).dot(b - a) / (b - a).length_sq()).clamp(0.0, 1.0);
        (p - a - (b - a) * t).length()
    };
    for y in 0..n {
        for x in 0..n {
            let p = vec2(x as f32 + 0.5, y as f32 + 0.5) / n as f32;
            let corner = ((p - vec2(0.5, 0.5)).abs() - vec2(0.28, 0.28)).max(Vec2::ZERO).length() - 0.20;
            let d =
                line(p, vec2(0.27, 0.53), vec2(0.43, 0.69)).min(line(p, vec2(0.43, 0.69), vec2(0.74, 0.33)));
            let ink = ((0.062 - d) * n as f32 + 0.5).clamp(0.0, 1.0);
            let v = (34.0 + 206.0 * ink) as u8;
            out.extend([v, v, v, ((0.5 - corner * n as f32).clamp(0.0, 1.0) * 255.0) as u8]);
        }
    }
    out
}

impl App {
    fn new(ctx: &egui::Context, store: Arc<Store>, folder: Option<PathBuf>) -> Self {
        theme::apply(ctx);
        let settings: Settings = store.setting("window").unwrap_or_default();
        let mut app = Self {
            pics: Pictures::new(ctx, store.clone()),
            store,
            settings,
            folder: None,
            scanning: None,
            photos: vec![],
            workers: None,
            measured: 0,
            dirty: false,
            compared: Instant::now(),
            view: vec![],
            cur: 0,
            anchor: 0,
            selected: BTreeSet::new(),
            mode: Mode::Grid,
            filter: Filter::default(),
            undo: vec![],
            redo: vec![],
            zoom: Zoom::default(),
            look: Look::Normal,
            show_focus: false,
            show_faces: false,
            guide: Guide::None,
            compare: vec![],
            duel: None,
            dialog: None,
            task: None,
            toast: None,
            follow: false,
            columns: 1,
            scrolled: 0.0,
            full_screen: false,
            drive: drive::Drive::from_env(),
        };
        if let Some(f) = folder {
            app.open(ctx, &f);
        }
        app
    }

    fn save_settings(&self) {
        self.store.set_setting("window", &self.settings);
    }

    // Library ---------------------------------------------------------------------------------

    pub fn open(&mut self, ctx: &egui::Context, folder: &Path) {
        // One photo stands for its folder.
        let folder = if folder.is_file() { folder.parent().unwrap_or(folder) } else { folder }.to_path_buf();
        self.workers = None;
        self.photos.clear();
        self.view.clear();
        self.selected.clear();
        self.compare.clear();
        self.undo.clear();
        self.redo.clear();
        self.duel = None;
        self.dialog = None;
        self.cur = 0;
        self.measured = 0;
        self.filter = Filter::default();
        self.pics = Pictures::new(ctx, self.store.clone());
        if self.mode != Mode::Grid {
            self.mode = Mode::Grid;
        }
        self.settings.recent.retain(|r| *r != folder);
        self.settings.recent.insert(0, folder.clone());
        self.settings.recent.truncate(8);
        self.save_settings();
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(format!("{} - Pickwright", short_name(&folder))));
        let (tx, rx) = std::sync::mpsc::channel();
        let (store, deep, ctx) = (self.store.clone(), self.settings.deep, ctx.clone());
        self.folder = Some(folder.clone());
        self.scanning = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(engine::scan(&folder, deep, &store));
            ctx.request_repaint();
        });
    }

    fn choose_folder(&mut self, ctx: &egui::Context) {
        let mut d = rfd::FileDialog::new().set_title("Choose a folder of photos");
        if let Some(f) = &self.folder {
            d = d.set_directory(f);
        }
        if let Some(f) = d.pick_folder() {
            self.open(ctx, &f);
        }
    }

    fn receive(&mut self, ctx: &egui::Context) {
        if let Some(result) = self.scanning.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.scanning = None;
            match result {
                Ok(photos) => {
                    let jobs = photos
                        .iter()
                        .enumerate()
                        .map(|(id, p)| Job {
                            id,
                            path: p.path.clone(),
                            key: p.key.clone(),
                            exif: p.exif.clone(),
                        })
                        .collect();
                    self.photos = photos;
                    let wake = ctx.clone();
                    self.workers =
                        Some(Workers::start(jobs, self.store.clone(), move || wake.request_repaint()));
                    self.refilter();
                    self.cur = self.view.first().copied().unwrap_or(0);
                    self.follow = true;
                }
                Err(e) => self.say(format!("This folder cannot be read: {e}"), true),
            }
        }
        if let Some(w) = &self.workers {
            for (id, result) in w.done.try_iter() {
                self.measured += 1;
                let Some(p) = self.photos.get_mut(id) else { continue };
                match result {
                    Ok(a) => {
                        p.analysis = Some(Arc::new(a));
                        engine::judge(p);
                    }
                    Err(e) => p.error = Some(e),
                }
                self.dirty = true;
            }
            let finished = self.measured >= self.photos.len();
            // Groups change while photos come in, but not so often that the screen is restless.
            if self.dirty && (finished || self.compared.elapsed() > Duration::from_secs(3)) {
                let before: Vec<_> = self.photos.iter().map(|p| p.dust.len()).collect();
                engine::compare(&mut self.photos);
                for (id, n) in before.into_iter().enumerate() {
                    if self.photos[id].dust.len() != n {
                        self.pics.forget_fixed(id);
                    }
                }
                self.dirty = false;
                self.compared = Instant::now();
                self.refilter();
            } else if self.dirty {
                ctx.request_repaint_after(Duration::from_secs(1));
            }
        }
    }

    // What is shown ---------------------------------------------------------------------------

    fn passes(&self, p: &Photo) -> bool {
        let f = &self.filter;
        let report = p.report.as_ref();
        (match f.show {
            Show::All => true,
            Show::Picked => p.marks.flag == 1,
            Show::Unmarked => p.marks.flag == 0,
            Show::Rejected => p.marks.flag == -1,
        }) && p.marks.stars >= f.stars
            && (f.label == 0 || p.marks.label == f.label)
            && f.problem.is_none_or(|k| report.is_some_and(|r| r.has(k)))
            && (!f.clean || report.is_some_and(|r| r.score >= 90.0))
            && f.faces.is_none_or(|want| p.analysis.as_ref().is_some_and(|a| a.faces.is_empty() != want))
            && (!f.best_only || p.group.is_none() || p.winner)
            && (!f.grouped || p.group.is_some())
            && f.camera.as_ref().is_none_or(|c| p.exif.camera() == *c)
            && (f.text.trim().is_empty() || p.name.to_lowercase().contains(&f.text.trim().to_lowercase()))
    }

    fn refilter(&mut self) {
        let at = self.position();
        let mut view: Vec<usize> = (0..self.photos.len()).filter(|i| self.passes(&self.photos[*i])).collect();
        let photos = &self.photos;
        // The ids are in the order of time already, and every sort here keeps that among equals.
        match self.settings.sort {
            Sort::Time => {}
            Sort::Name => view.sort_by(|a, b| engine::natural(&photos[*a].name, &photos[*b].name)),
            Sort::Best | Sort::Worst => {
                let up = self.settings.sort == Sort::Worst;
                view.sort_by(|a, b| {
                    let q = |i: usize| {
                        photos[i]
                            .report
                            .as_ref()
                            .map_or(if up { f32::MAX } else { f32::MIN }, |_| photos[i].quality)
                    };
                    if up { q(*a).total_cmp(&q(*b)) } else { q(*b).total_cmp(&q(*a)) }
                });
            }
            Sort::Stars => {
                view.sort_by_key(|i| std::cmp::Reverse((photos[*i].marks.stars, photos[*i].marks.flag)))
            }
        }
        self.view = view;
        self.selected.retain(|i| photos.get(*i).is_some());
        if !self.view.contains(&self.cur) && !self.view.is_empty() {
            self.cur = self.view[at.unwrap_or(0).min(self.view.len() - 1)];
            self.selected.clear();
        }
    }

    fn set_filter(&mut self, change: impl FnOnce(&mut Filter)) {
        let old = self.filter.clone();
        change(&mut self.filter);
        if old != self.filter {
            self.refilter();
            self.selected.clear();
            self.follow = true;
        }
    }

    fn position(&self) -> Option<usize> {
        self.view.iter().position(|i| *i == self.cur)
    }
    fn photo(&self) -> Option<&Photo> {
        self.view.contains(&self.cur).then(|| self.photos.get(self.cur)).flatten()
    }

    fn go(&mut self, id: usize) {
        self.cur = id;
        self.anchor = id;
        self.selected.clear();
        self.follow = true;
    }
    fn step(&mut self, by: isize) {
        if self.view.is_empty() {
            return;
        }
        let at = self.position().unwrap_or(0) as isize;
        let to = (at + by).clamp(0, self.view.len() as isize - 1) as usize;
        self.go(self.view[to]);
    }
    /// To the first photo of the next or the previous group.
    fn step_group(&mut self, forward: bool) {
        let Some(at) = self.position() else { return };
        let group = |i: usize| self.photos[self.view[i]].group;
        let starts = |i: usize| group(i).is_some() && (i == 0 || group(i - 1) != group(i));
        let found = if forward {
            (at + 1..self.view.len()).find(|i| starts(*i) && group(*i) != group(at))
        } else {
            (0..at).rev().find(|i| starts(*i))
        };
        match found {
            Some(i) => self.go(self.view[i]),
            None => self.say(if forward { "No more groups" } else { "No group before this one" }, false),
        }
    }

    fn click(&mut self, id: usize, m: egui::Modifiers) {
        if m.shift {
            let at = |i: usize| self.view.iter().position(|v| *v == i).unwrap_or(0);
            let (a, b) = (at(self.anchor), at(id));
            if !m.command {
                self.selected.clear();
            }
            self.selected.extend(&self.view[a.min(b)..=a.max(b)]);
        } else if m.command {
            if self.selected.is_empty() {
                self.selected.insert(self.cur);
            }
            if !self.selected.remove(&id) {
                self.selected.insert(id);
            }
            self.anchor = id;
        } else {
            self.selected.clear();
            self.anchor = id;
        }
        self.cur = id;
    }

    /// The photos a key or button acts on.
    fn targets(&self) -> Vec<usize> {
        if self.selected.len() > 1 && matches!(self.mode, Mode::Grid | Mode::Single) {
            self.selected.iter().copied().collect()
        } else if self.photo().is_some() || self.mode == Mode::Compare {
            vec![self.cur]
        } else {
            vec![]
        }
    }

    fn group_of(&self, id: usize) -> Vec<usize> {
        let g = self.photos.get(id).and_then(|p| p.group);
        (0..self.photos.len()).filter(|i| g.is_some() && self.photos[*i].group == g).collect()
    }

    // Marks -----------------------------------------------------------------------------------

    fn change(&mut self, ids: &[usize], f: impl Fn(&mut Marks)) {
        let list = ids.iter().filter_map(|i| {
            let old = self.photos.get(*i)?.marks;
            let mut new = old;
            f(&mut new);
            (new != old).then_some((*i, old, new))
        });
        self.apply_marks(list.collect());
    }

    fn apply_marks(&mut self, list: Vec<(usize, Marks, Marks)>) {
        if list.is_empty() {
            return;
        }
        self.set_marks(list.iter().map(|c| (c.0, c.2)).collect());
        self.undo.push(list);
        self.redo.clear();
    }

    fn set_marks(&mut self, list: Vec<(usize, Marks)>) {
        for (i, m) in &list {
            self.photos[*i].marks = *m;
        }
        let saved = self.store.set_marks(list.iter().map(|(i, m)| (self.photos[*i].key.as_str(), *m)));
        if let Err(e) = saved {
            self.say(format!("Your marks could not be saved: {e}"), true);
        }
    }

    /// Marks the current photo or the selection, and goes on to the next one.
    fn mark(&mut self, f: impl Fn(&mut Marks), advance: bool) {
        let ids = self.targets();
        self.change(&ids, f);
        if self.mode == Mode::Compare {
            // What is rejected leaves the comparison, until one or two are left.
            if self.photos[self.cur].marks.flag < 0 && self.compare.len() > 1 {
                let at = self.compare.iter().position(|i| *i == self.cur).unwrap_or(0);
                self.compare.retain(|i| *i != self.cur);
                self.cur = self.compare[at.min(self.compare.len() - 1)];
            }
        } else if advance && self.settings.advance && ids.len() == 1 {
            self.step(1);
        }
        self.refilter();
    }

    fn undo(&mut self, back: bool) {
        let from = if back { &mut self.undo } else { &mut self.redo };
        let Some(list) = from.pop() else {
            self.say(if back { "Nothing to undo" } else { "Nothing to redo" }, false);
            return;
        };
        self.set_marks(list.iter().map(|c| (c.0, if back { c.1 } else { c.2 })).collect());
        let first = list[0].0;
        if back { &mut self.redo } else { &mut self.undo }.push(list);
        self.refilter();
        if self.view.contains(&first) {
            self.go(first);
        }
    }

    /// Picks the best photo of the current group and rejects the others.
    fn keep_best(&mut self) {
        let group = self.group_of(self.cur);
        let Some(best) = group.iter().copied().find(|i| self.photos[*i].winner) else {
            self.say("This photo is not part of a group", false);
            return;
        };
        self.keep(best, &group);
        self.say(format!("Kept {}, rejected {} others", self.photos[best].name, group.len() - 1), false);
    }

    fn keep(&mut self, best: usize, all: &[usize]) {
        let list = all
            .iter()
            .map(|i| {
                let old = self.photos[*i].marks;
                (*i, old, Marks { flag: if *i == best { 1 } else { -1 }, ..old })
            })
            .filter(|c| c.1 != c.2)
            .collect();
        self.apply_marks(list);
        self.refilter();
        if self.view.contains(&best) {
            self.go(best);
        }
    }

    // Modes -----------------------------------------------------------------------------------

    fn set_mode(&mut self, mode: Mode) {
        match mode {
            Mode::Compare => self.start_compare(),
            Mode::Duel => self.start_duel(),
            _ => {
                self.mode = mode;
                self.follow = true;
            }
        }
    }

    /// The selection, or the group of the photo, or it and its neighbour.
    fn contestants(&self, most: usize) -> Vec<usize> {
        let mut list: Vec<usize> = if self.selected.len() > 1 {
            self.view.iter().copied().filter(|i| self.selected.contains(i)).collect()
        } else {
            self.group_of(self.cur).into_iter().filter(|i| self.photos[*i].marks.flag >= 0).collect()
        };
        if list.len() < 2 {
            let at = self.position().unwrap_or(0);
            list =
                self.view.iter().copied().skip(at.min(self.view.len().saturating_sub(2))).take(2).collect();
        }
        if list.len() > most {
            // The best ones, in the order they were taken.
            list.sort_by(|a, b| self.photos[*b].quality.total_cmp(&self.photos[*a].quality));
            list.truncate(most);
            list.sort_unstable();
        }
        list
    }

    fn start_compare(&mut self) {
        let list = self.contestants(9);
        if list.len() < 2 {
            self.say("Select at least two photos to compare", false);
            return;
        }
        if !list.contains(&self.cur) {
            self.cur = list[0];
        }
        self.compare = list;
        self.zoom = Zoom::default();
        self.mode = Mode::Compare;
    }

    fn start_duel(&mut self) {
        let all = self.contestants(64);
        let [left, right, rest @ ..] = &all[..] else {
            self.say("Select at least two photos for a duel", false);
            return;
        };
        self.duel = Some(Duel { left: *left, right: *right, rest: rest.to_vec(), all: all.clone() });
        self.zoom = Zoom::default();
        self.mode = Mode::Duel;
    }

    fn duel_win(&mut self, left_wins: bool) {
        let Some(d) = &mut self.duel else { return };
        let best = if left_wins { d.left } else { d.right };
        if d.rest.is_empty() {
            let all = std::mem::take(&mut d.all);
            self.duel = None;
            self.mode = Mode::Grid;
            self.keep(best, &all);
            self.say(format!("{} wins and is picked. Ctrl+Z takes it back.", self.photos[best].name), false);
            return;
        }
        // The new one takes the place of the one that lost, so the winner does not move.
        let next = d.rest.remove(0);
        *if left_wins { &mut d.right } else { &mut d.left } = next;
    }

    fn say(&mut self, text: impl Into<String>, bad: bool) {
        self.toast = Some((text.into(), bad, Instant::now()));
    }

    // Layout ----------------------------------------------------------------------------------

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let name = self.folder.as_deref().map(short_name).unwrap_or("Open a folder".into());
            let recent = self.settings.recent.clone();
            ui.menu_button(RichText::new(format!("{name}  ")).font(medium(14.0)), |ui| {
                ui.set_min_width(260.0);
                if ui.button("Open another folder...  Ctrl+O").clicked() {
                    self.choose_folder(&ctx);
                }
                if ui.checkbox(&mut self.settings.deep, "With subfolders").changed() {
                    self.save_settings();
                    if let Some(f) = self.folder.clone() {
                        self.open(&ctx, &f);
                    }
                }
                if self.folder.is_some() && ui.button("Look for new photos  F5").clicked() {
                    let f = self.folder.clone().unwrap_or_default();
                    self.open(&ctx, &f);
                }
                if recent.len() > 1 {
                    ui.separator();
                    ui.label(soft("Recent"));
                    for r in recent.iter().skip(1) {
                        if ui.button(short_name(r)).on_hover_text(r.display().to_string()).clicked() {
                            self.open(&ctx, r);
                        }
                    }
                }
            });
            if self.photos.is_empty() {
                return;
            }
            ui.add_space(12.0);
            for (mode, name, hint) in [
                (Mode::Grid, "Grid", "All photos (G)"),
                (Mode::Single, "Single", "One photo at a time (E or double click)"),
                (Mode::Compare, "Compare", "The selection or the group side by side (C)"),
                (Mode::Duel, "Duel", "Two at a time until the best is left (V)"),
                (Mode::Shoot, "Shoot", "What the whole shoot has in common (R)"),
            ] {
                if tab(ui, self.mode == mode, name).on_hover_text(hint).clicked() {
                    self.set_mode(mode);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button("Export...")
                    .on_hover_text("Copy, move, resize or list photos (Ctrl+E)")
                    .clicked()
                {
                    self.open_export();
                }
                if ui
                    .button("Suggest picks...")
                    .on_hover_text("Let the measurements choose a first set (S)")
                    .clicked()
                {
                    self.dialog = Some(Dialog::suggest(&self.photos));
                }
                if ui.button("Keys").on_hover_text("All keys (?)").clicked() {
                    self.dialog = Some(Dialog::Help);
                }
                if self.mode == Mode::Grid {
                    let slider = egui::Slider::new(&mut self.settings.thumb, 110.0..=420.0).show_value(false);
                    if ui.add(slider).on_hover_text("Size of the photos").drag_stopped() {
                        self.save_settings();
                    }
                    let mut sort = self.settings.sort;
                    let name = Sort::ALL.iter().find(|s| s.0 == sort).map_or("", |s| s.1);
                    egui::ComboBox::from_id_salt("sort").selected_text(name).width(116.0).show_ui(ui, |ui| {
                        for (s, name) in Sort::ALL {
                            ui.selectable_value(&mut sort, s, name);
                        }
                    });
                    if sort != self.settings.sort {
                        self.settings.sort = sort;
                        self.save_settings();
                        self.refilter();
                        self.follow = true;
                    }
                }
            });
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let count = |f: i8| self.photos.iter().filter(|p| p.marks.flag == f).count();
            let (picked, rejected, open) = (count(1), count(-1), count(0));
            ui.label(soft(format!("{} photos", self.photos.len())));
            for (flag, n, word) in [(1, picked, "picked"), (-1, rejected, "rejected")] {
                let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), egui::Sense::hover());
                theme::flag(ui.painter(), r.center(), 6.0, flag);
                ui.label(soft(format!("{n} {word}")));
            }
            ui.label(soft(format!("{open} to go")));
            if self.view.len() != self.photos.len() {
                ui.label(soft(format!("·  {} shown", self.view.len())));
            }
            if self.selected.len() > 1 {
                ui.label(RichText::new(format!("·  {} selected", self.selected.len())).size(13.0));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.measured < self.photos.len() {
                    let done = self.measured as f32 / self.photos.len() as f32;
                    let (r, _) = ui.allocate_exact_size(vec2(140.0, 4.0), egui::Sense::hover());
                    ui.painter().rect_filled(r, 2, RAISED);
                    let mut full = r;
                    full.set_width(r.width() * done);
                    ui.painter().rect_filled(full, 2, TEXT);
                    ui.label(soft(format!("Measuring {} of {}", self.measured, self.photos.len())));
                } else if ui.checkbox(&mut self.settings.advance, soft("Go on after marking")).changed() {
                    self.save_settings();
                }
            });
        });
    }

    fn welcome(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.28).max(20.0));
            if self.scanning.is_some() {
                ui.spinner();
                ui.label(soft("Looking for photos"));
                return;
            }
            let empty = self.folder.is_some();
            ui.label(
                RichText::new(if empty {
                    "No photos in this folder"
                } else {
                    "Pick the best photos of a shoot"
                })
                .font(medium(26.0)),
            );
            ui.add_space(4.0);
            ui.label(soft(if empty {
                "Choose another folder, or include its subfolders."
            } else {
                "Open a folder or drop one here. Your files stay as they are."
            }));
            ui.add_space(16.0);
            if primary(ui, true, "Open a folder").clicked() {
                self.choose_folder(&ctx);
            }
            if empty && !self.settings.deep && ui.button("Include subfolders").clicked() {
                self.settings.deep = true;
                self.save_settings();
                if let Some(f) = self.folder.clone() {
                    self.open(&ctx, &f);
                }
            }
            let recent: Vec<_> = self
                .settings
                .recent
                .iter()
                .filter(|r| Some(*r) != self.folder.as_ref())
                .take(5)
                .cloned()
                .collect();
            if !recent.is_empty() {
                ui.add_space(28.0);
                ui.label(soft("Recent"));
                for r in recent {
                    let link = egui::Button::new(RichText::new(short_name(&r))).frame(false);
                    if ui.add(link).on_hover_text(r.display().to_string()).clicked() {
                        self.open(&ctx, &r);
                    }
                }
            }
        });
    }

    fn show_toast(&mut self, ctx: &egui::Context) {
        let Some((text, bad, since)) = &self.toast else { return };
        let left = if *bad { 9.0 } else { 3.2 } - since.elapsed().as_secs_f32();
        if left <= 0.0 {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after_secs(left);
        egui::Area::new(egui::Id::unique("toast"))
            .anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -64.0))
            .order(egui::Order::Tooltip)
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(TEXT)
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(16, 10))
                    .show(ui, |ui| {
                        ui.set_max_width(640.0);
                        let ink = if *bad { Color32::from_rgb(150, 24, 20) } else { Color32::from_gray(20) };
                        ui.label(RichText::new(text).color(ink).font(medium(14.0)));
                    });
            });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.pics.begin(&ctx);
        self.receive(&ctx);
        self.finish_task(&ctx);
        if let Some(f) = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf())) {
            self.open(&ctx, &f);
        }
        self.keys(&ctx);

        let bar = |v: i8| egui::Frame::new().fill(PANEL).inner_margin(egui::Margin::symmetric(12, v));
        if !self.full_screen || self.photos.is_empty() {
            Panel::top("top").frame(bar(7)).show(ui, |ui| self.top_bar(ui));
        }
        if self.photos.is_empty() {
            egui::CentralPanel::default().show(ui, |ui| self.welcome(ui));
        } else {
            let sides = matches!(self.mode, Mode::Grid | Mode::Single) && !self.full_screen;
            if !self.full_screen {
                Panel::bottom("status").frame(bar(4)).show(ui, |ui| self.status_bar(ui));
            }
            let side = egui::Frame::new().fill(PANEL).inner_margin(egui::Margin {
                left: 14,
                right: 6,
                top: 10,
                bottom: 0,
            });
            if sides && self.settings.left && self.mode == Mode::Grid {
                Panel::left("filter")
                    .frame(side)
                    .resizable(false)
                    .exact_size(212.0)
                    .show(ui, |ui| self.filters(ui));
            }
            if sides && self.settings.right {
                Panel::right("advice")
                    .frame(side)
                    .resizable(false)
                    .exact_size(344.0)
                    .show(ui, |ui| self.advice(ui));
            }
            let stage = egui::Frame::new().fill(STAGE);
            egui::CentralPanel::default().frame(stage).show(ui, |ui| match self.mode {
                Mode::Grid => self.grid(ui),
                Mode::Single => self.single(ui),
                Mode::Compare => self.compare_view(ui),
                Mode::Duel => self.duel_view(ui),
                Mode::Shoot => self.shoot(ui),
            });
        }
        self.dialogs(&ctx);
        self.show_toast(&ctx);
        self.drive_after(&ctx);
    }

    fn raw_input_hook(&mut self, _: &egui::Context, raw: &mut egui::RawInput) {
        self.drive.feed(raw);
    }
}

fn tab(ui: &mut egui::Ui, on: bool, name: &str) -> egui::Response {
    let text = RichText::new(name).font(medium(14.0)).color(if on { TEXT } else { SOFT });
    let r = ui.add(egui::Button::new(text).fill(if on { RAISED } else { Color32::TRANSPARENT }));
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
    r
}

fn short_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
}
