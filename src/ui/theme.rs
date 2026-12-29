//! Greys without any tint, so that the interface does not change how colours in a photo look.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Painter, Pos2, Rect,
    RichText, Shape, Stroke, TextStyle, Vec2, pos2, vec2,
};
use std::sync::Arc;

pub const STAGE: Color32 = Color32::from_gray(20);
pub const PANEL: Color32 = Color32::from_gray(30);
pub const RAISED: Color32 = Color32::from_gray(46);
pub const HOVER: Color32 = Color32::from_gray(60);
pub const LINE: Color32 = Color32::from_gray(56);
pub const TEXT: Color32 = Color32::from_gray(232);
pub const SOFT: Color32 = Color32::from_gray(166);
pub const PICK: Color32 = Color32::from_rgb(98, 190, 122);
pub const REJECT: Color32 = Color32::from_rgb(232, 104, 95);
pub const WARN: Color32 = Color32::from_rgb(226, 170, 66);
pub const LABEL_COLORS: [Color32; 6] = [
    Color32::TRANSPARENT,
    Color32::from_rgb(214, 74, 70),
    Color32::from_rgb(222, 190, 62),
    Color32::from_rgb(88, 172, 96),
    Color32::from_rgb(78, 134, 214),
    Color32::from_rgb(152, 104, 200),
];

pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("medium".into()))
}
pub fn title(text: impl Into<String>) -> RichText {
    RichText::new(text).font(medium(15.0)).color(TEXT)
}
pub fn soft(text: impl Into<String>) -> RichText {
    RichText::new(text).size(13.0).color(SOFT)
}

pub fn apply(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let mut add = |name: &str, data: &'static [u8]| {
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_static(data)));
    };
    add("inter", include_bytes!("../../assets/fonts/Inter-Regular.ttf"));
    add("inter-medium", include_bytes!("../../assets/fonts/Inter-Medium.ttf"));
    let fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let with =
        |name: &str| std::iter::once(name.to_string()).chain(fallback.iter().cloned()).collect::<Vec<_>>();
    fonts.families.insert(FontFamily::Proportional, with("inter"));
    fonts.families.insert(FontFamily::Name("medium".into()), with("inter-medium"));
    ctx.set_fonts(fonts);

    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Small, FontId::proportional(12.5)),
            (TextStyle::Body, FontId::proportional(14.0)),
            (TextStyle::Button, FontId::proportional(14.0)),
            (TextStyle::Monospace, FontId::monospace(13.0)),
            (TextStyle::Heading, medium(20.0)),
        ]
        .into();
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(10.0, 5.0);
        s.spacing.interact_size = vec2(32.0, 28.0);
        s.spacing.window_margin = Margin::same(20);
        s.spacing.menu_margin = Margin::same(8);
        s.interaction.selectable_labels = false;
        s.animation_time = 0.08;
        let v = &mut s.visuals;
        *v = egui::Visuals::dark();
        v.panel_fill = PANEL;
        v.window_fill = Color32::from_gray(38);
        v.window_stroke = Stroke::new(1.0, LINE);
        v.window_corner_radius = CornerRadius::same(8);
        v.menu_corner_radius = CornerRadius::same(6);
        v.extreme_bg_color = STAGE;
        v.faint_bg_color = Color32::from_gray(35);
        v.selection.bg_fill = Color32::from_gray(92);
        v.selection.stroke = Stroke::new(1.0, TEXT);
        v.hyperlink_color = TEXT;
        v.weak_text_color = Some(SOFT);
        let w = &mut v.widgets;
        for (state, fill, text) in [
            (&mut w.noninteractive, PANEL, TEXT),
            (&mut w.inactive, RAISED, TEXT),
            (&mut w.hovered, HOVER, Color32::WHITE),
            (&mut w.active, Color32::from_gray(76), Color32::WHITE),
            (&mut w.open, HOVER, Color32::WHITE),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.fg_stroke = Stroke::new(1.0, text);
            state.bg_stroke = Stroke::NONE;
            state.corner_radius = CornerRadius::same(5);
            state.expansion = 0.0;
        }
        // Boxes to tick must be seen before they are ticked.
        w.inactive.bg_fill = Color32::from_gray(80);
        w.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        w.hovered.bg_stroke = Stroke::new(1.0, Color32::from_gray(96));
    });
}

/// The box around a dialog.
pub fn dialog_frame(ctx: &egui::Context) -> egui::Frame {
    egui::Frame::popup(&ctx.global_style()).inner_margin(22)
}

/// The one button in a dialog that does the thing.
pub fn primary(ui: &mut egui::Ui, on: bool, text: &str) -> egui::Response {
    let label = RichText::new(text).font(medium(14.0)).color(Color32::from_gray(18));
    ui.add_enabled(on, egui::Button::new(label).fill(TEXT))
}

pub fn star(p: &Painter, at: Pos2, r: f32, color: Color32, full: bool) {
    let points: Vec<Pos2> = (0..10)
        .map(|i| {
            let a = i as f32 * std::f32::consts::PI / 5.0 - std::f32::consts::FRAC_PI_2;
            at + Vec2::angled(a) * if i % 2 == 0 { r } else { r * 0.45 }
        })
        .collect();
    if full {
        // The outline is not convex, so it is put together from five kites.
        for i in 0..5 {
            let k = i * 2;
            let kite = vec![at, points[(k + 9) % 10], points[k], points[k + 1]];
            p.add(Shape::convex_polygon(kite, color, Stroke::NONE));
        }
    } else {
        p.add(Shape::closed_line(points, Stroke::new(1.0, color)));
    }
}

pub fn check(p: &Painter, c: Pos2, r: f32, color: Color32) {
    let s = Stroke::new(r * 0.28, color);
    p.line(vec![c + vec2(-0.5, 0.02) * r, c + vec2(-0.12, 0.4) * r, c + vec2(0.52, -0.38) * r], s);
}
pub fn cross(p: &Painter, c: Pos2, r: f32, color: Color32) {
    let s = Stroke::new(r * 0.28, color);
    p.line_segment([c + vec2(-0.4, -0.4) * r, c + vec2(0.4, 0.4) * r], s);
    p.line_segment([c + vec2(0.4, -0.4) * r, c + vec2(-0.4, 0.4) * r], s);
}

/// Picked or rejected, as a round mark.
pub fn flag(p: &Painter, c: Pos2, r: f32, flag: i8) {
    let ink = Color32::from_gray(14);
    match flag {
        1 => {
            p.circle_filled(c, r, PICK);
            check(p, c, r, ink);
        }
        -1 => {
            p.circle_filled(c, r, REJECT);
            cross(p, c, r, ink);
        }
        _ => {}
    }
}

/// How heavy a problem is, readable without colour: triangle, dot or ring.
pub fn weight(p: &Painter, c: Pos2, r: f32, w: crate::advice::Weight) {
    use crate::advice::Weight;
    match w {
        Weight::Major => {
            let t = vec![c + vec2(0.0, -r), c + vec2(r, r * 0.8), c + vec2(-r, r * 0.8)];
            p.add(Shape::convex_polygon(t, REJECT, Stroke::NONE));
        }
        Weight::Minor => {
            p.circle_filled(c, r * 0.8, WARN);
        }
        Weight::Note => {
            p.circle_stroke(c, r * 0.7, Stroke::new(1.5, SOFT));
        }
    }
}

pub fn fit(size: Vec2, into: Rect) -> Rect {
    if size.x <= 0.0 || size.y <= 0.0 {
        return into;
    }
    Rect::from_center_size(into.center(), size * (into.width() / size.x).min(into.height() / size.y))
}
pub fn uv() -> Rect {
    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))
}
