//! Presses keys and takes pictures of the window by itself, to check it and to make the
//! pictures of the readme. Only when PICKWRIGHT_DRIVE is set, for example to
//! "ready; shot grid.png; key E; wait 500; shot single.png; quit".

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, pos2};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::App;

enum Step {
    /// Until every photo is measured.
    Ready,
    Wait(u64),
    Key(Key, Modifiers),
    Text(String),
    Click(f32, f32, Modifiers),
    Move(f32, f32),
    Shot(String),
    Quit,
}

#[derive(Default)]
pub struct Drive {
    steps: VecDeque<Step>,
    until: Option<Instant>,
    release: Option<Event>,
    saving: Option<Arc<AtomicBool>>,
}

impl Drive {
    pub fn from_env() -> Self {
        let text = std::env::var("PICKWRIGHT_DRIVE").unwrap_or_default();
        let steps = text.split(';').filter_map(|s| {
            let (word, rest) = s.trim().split_once(' ').unwrap_or((s.trim(), ""));
            let mut n = rest.split_whitespace().filter_map(|v| v.parse::<f32>().ok());
            let mods = Modifiers {
                ctrl: rest.contains("ctrl"),
                command: rest.contains("ctrl"),
                shift: rest.contains("shift"),
                ..Default::default()
            };
            Some(match word {
                "ready" => Step::Ready,
                "wait" => Step::Wait(n.next()? as u64),
                "key" => Step::Key(Key::from_name(rest.split_whitespace().next()?)?, mods),
                "text" => Step::Text(rest.to_string()),
                "click" => Step::Click(n.next()?, n.next()?, mods),
                "move" => Step::Move(n.next()?, n.next()?),
                "shot" => Step::Shot(rest.to_string()),
                "quit" => Step::Quit,
                _ => return None,
            })
        });
        Self { steps: steps.collect(), ..Default::default() }
    }

    pub fn feed(&mut self, raw: &mut egui::RawInput) {
        if let Some(e) = self.release.take() {
            raw.events.push(e);
            return;
        }
        if self.until.is_some_and(|t| Instant::now() < t) || self.saving.is_some() {
            return;
        }
        let press = |button_at, pressed, modifiers| Event::PointerButton {
            pos: button_at,
            button: PointerButton::Primary,
            pressed,
            modifiers,
        };
        match self.steps.front() {
            Some(Step::Key(key, modifiers)) => {
                let event = |pressed| Event::Key {
                    key: *key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: *modifiers,
                };
                raw.events.push(Event::ModifiersChanged(*modifiers));
                raw.events.push(event(true));
                self.release = Some(event(false));
            }
            Some(Step::Text(t)) => raw.events.push(Event::Text(t.clone())),
            Some(Step::Move(x, y)) => raw.events.push(Event::PointerMoved(pos2(*x, *y))),
            Some(Step::Click(x, y, m)) => {
                let at = pos2(*x, *y);
                raw.events.push(Event::ModifiersChanged(*m));
                raw.events.extend([Event::PointerMoved(at), press(at, true, *m)]);
                self.release = Some(press(at, false, *m));
            }
            _ => return,
        }
        self.steps.pop_front();
        self.until = Some(Instant::now() + Duration::from_millis(120));
    }
}

impl App {
    pub(super) fn drive_after(&mut self, ctx: &egui::Context) {
        if self.drive.saving.as_ref().is_some_and(|s| s.load(Ordering::Relaxed)) {
            self.drive.saving = None;
        }
        if self.drive.steps.is_empty() && self.drive.saving.is_none() {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(30));
        if self.drive.until.is_some_and(|t| Instant::now() < t) || self.drive.saving.is_some() {
            return;
        }
        match self.drive.steps.front() {
            Some(Step::Ready) => {
                let ready = self.scanning.is_none() && self.measured >= self.photos.len() && !self.dirty;
                if !ready {
                    return;
                }
                self.drive.until = Some(Instant::now() + Duration::from_millis(600));
            }
            Some(Step::Wait(ms)) => self.drive.until = Some(Instant::now() + Duration::from_millis(*ms)),
            Some(Step::Shot(name)) => {
                let (name, saved) = (name.clone(), Arc::new(AtomicBool::new(false)));
                self.drive.saving = Some(saved.clone());
                let callback = egui::ScreenshotCallback::new(move |image| {
                    let rgb: Vec<u8> = image.pixels().iter().flat_map(|p| [p.r(), p.g(), p.b()]).collect();
                    let (w, h) = (image.width() as u32, image.height() as u32);
                    if let Err(e) = image::save_buffer(&name, &rgb, w, h, image::ColorType::Rgb8) {
                        eprintln!("{name}: {e}");
                    }
                    saved.store(true, Ordering::Relaxed);
                });
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(callback));
            }
            Some(Step::Quit) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            _ => return,
        }
        self.drive.steps.pop_front();
    }
}
