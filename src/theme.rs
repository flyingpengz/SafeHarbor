//! Colours and drawing helpers. The layout follows the original; the colours and logo are the
//! SafeHarbor brand's (navy-to-harbor-blue header, teal accent, category colours).

use crate::items::Category;
use egui::{pos2, vec2, Align2, Color32, CornerRadius, FontFamily, FontId, Painter, Rect, Response, Sense, Stroke, StrokeKind, Ui};

// Brand core.
pub const NAVY: Color32 = Color32::from_rgb(0x0E, 0x3A, 0x5C);
pub const HARBOR: Color32 = Color32::from_rgb(0x1C, 0x6E, 0x8C);
pub const ACCENT: Color32 = Color32::from_rgb(0x17, 0x9E, 0x8E);
pub const ACCENT_DARK: Color32 = Color32::from_rgb(0x12, 0x86, 0x79);
pub const STEP_BLUE: Color32 = Color32::from_rgb(0x3B, 0x82, 0xC4);
pub const ROW_HOVER: Color32 = Color32::from_rgb(0xE8, 0xF2, 0xF3);
pub const MUTED: Color32 = Color32::from_rgb(0x62, 0x72, 0x7B);
pub const SUBTITLE: Color32 = Color32::from_rgb(0xCB, 0xE4, 0xEC);

// Roles used by the pages.
pub const BG: Color32 = HARBOR;
pub const CARD: Color32 = Color32::from_rgb(0x93, 0xC3, 0xD4);
pub const CARD_HOVER: Color32 = Color32::from_rgb(0xA3, 0xCD, 0xDB);
pub const GRAD_TOP: Color32 = NAVY;
pub const APP_TITLE: Color32 = Color32::WHITE;
pub const JOB_TYPE: Color32 = SUBTITLE;
pub const TAB_INACTIVE: Color32 = MUTED;
pub const TAB_INACTIVE_TEXT: Color32 = Color32::from_rgb(0xE8, 0xF2, 0xF3);
pub const TAB_HOVER: Color32 = ACCENT;
pub const SOFT_WHITE: Color32 = Color32::from_rgb(0xE5, 0xE5, 0xE5);
pub const BUTTON: Color32 = Color32::from_rgb(0xFD, 0xFD, 0xFD);
pub const BUTTON_HOVER: Color32 = ROW_HOVER;
pub const BUTTON_BORDER: Color32 = Color32::from_rgb(0xC9, 0xD3, 0xD8);
pub const BUTTON_BORDER_HOVER: Color32 = ACCENT;
pub const WARN: Color32 = Color32::from_rgb(0xB5, 0x7A, 0x12);
pub const ERR: Color32 = Color32::from_rgb(0xC0, 0x3A, 0x3A);
pub const OK: Color32 = ACCENT_DARK;
pub const GOOD: Color32 = ACCENT;
pub const BAD: Color32 = ERR;

/// The brand's colour for each item category (used on the item pictures).
pub fn category_rgb(c: Category) -> [u8; 3] {
    match c {
        Category::PersonalFolders => [0x3B, 0x82, 0xC4],
        Category::WebBrowsers => [0xE1, 0x7A, 0x2B],
        Category::Email => [0x8E, 0x5B, 0xC9],
        Category::Office => [0x3F, 0xA6, 0x5C],
        Category::Misc => [0x7A, 0x86, 0x90],
        Category::Cloud => [0x2A, 0x9D, 0xB5],
        Category::Security => [0xC8, 0x4A, 0x4A],
        Category::Public => [0xB5, 0x7A, 0x2A],
    }
}

/// The SafeHarbor logo picture, loaded once.
pub fn logo_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let id = egui::Id::unique("safeharbor_logo");
    if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return Some(t);
    }
    let img = image::load_from_memory(include_bytes!("../assets/safeharbor-256.png")).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    let tex = ctx.load_texture("safeharbor_logo", color, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
    Some(tex)
}

/// The window and taskbar icon.
pub fn window_icon() -> Option<egui::IconData> {
    let img = image::load_from_memory(include_bytes!("../assets/safeharbor-64.png")).ok()?.to_rgba8();
    Some(egui::IconData { width: img.width(), height: img.height(), rgba: img.into_raw() })
}

pub fn font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn italic(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("italic".into()))
}

pub fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

/// Vertical gradient (the original's TopGradient: StartColor #020281 → EndColor #4972A9).
pub fn vertical_gradient(painter: &Painter, rect: Rect, top: Color32, bottom: Color32) {
    let steps = 64;
    for i in 0..steps {
        let t0 = i as f32 / steps as f32;
        let t1 = (i + 1) as f32 / steps as f32;
        let c = lerp(top, bottom, (t0 + t1) / 2.0);
        let r = Rect::from_min_max(pos2(rect.left(), rect.top() + rect.height() * t0), pos2(rect.right(), rect.top() + rect.height() * t1 + 0.5));
        painter.rect_filled(r, 0.0, c);
    }
}

pub fn lerp(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

/// A classic Windows push button.
pub fn button(ui: &mut Ui, rect: Rect, text: &str, size: f32, enabled: bool) -> Response {
    let resp = ui.allocate_rect(rect, if enabled { Sense::click() } else { Sense::hover() });
    let hovered = enabled && resp.hovered();
    let p = ui.painter();
    let fill = if !enabled {
        Color32::from_gray(0xF0)
    } else if hovered {
        BUTTON_HOVER
    } else {
        BUTTON
    };
    p.rect_filled(rect, CornerRadius::same(5), fill);
    let border = if !enabled {
        Color32::from_gray(0xCC)
    } else if hovered {
        BUTTON_BORDER_HOVER
    } else {
        BUTTON_BORDER
    };
    p.rect_stroke(rect, CornerRadius::same(5), Stroke::new(1.0, border), StrokeKind::Inside);
    let color = if enabled { Color32::BLACK } else { Color32::from_gray(160) };
    p.text(rect.center(), Align2::CENTER_CENTER, text, font(size), color);
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// A filled accent button for the main action (Next, Launch) — a small modern lift.
pub fn button_primary(ui: &mut Ui, rect: Rect, text: &str, size: f32, enabled: bool) -> Response {
    let resp = ui.allocate_rect(rect, if enabled { Sense::click() } else { Sense::hover() });
    let hovered = enabled && resp.hovered();
    let p = ui.painter();
    let fill = if !enabled {
        Color32::from_gray(0xC4)
    } else if hovered {
        ACCENT_DARK
    } else {
        ACCENT
    };
    p.rect_filled(rect, CornerRadius::same(5), fill);
    p.text(rect.center(), Align2::CENTER_CENTER, text, bold(size), Color32::WHITE);
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// The original's 19x20 picture check box.
pub fn check_box(painter: &Painter, rect: Rect, checked: bool, enabled: bool) {
    let r = Rect::from_min_size(rect.min, vec2(17.0, 17.0)).translate(vec2(1.0, 1.5));
    let fill = if enabled { Color32::WHITE } else { Color32::from_gray(225) };
    painter.rect_filled(r, 0.0, fill);
    if checked {
        // Black tick that overflows the box a little, like the original's CheckedSmall picture.
        let c = if enabled { Color32::BLACK } else { Color32::from_gray(120) };
        let pts = [pos2(r.left() + 2.0, r.center().y + 0.5), pos2(r.left() + 6.5, r.bottom() - 2.0), pos2(r.right() + 1.0, r.top() - 1.5)];
        painter.line_segment([pts[0], pts[1]], Stroke::new(3.0, c));
        painter.line_segment([pts[1], pts[2]], Stroke::new(3.0, c));
    }
}

/// Small yellow folder used on "browse" buttons inside path boxes.
pub fn folder_button(ui: &mut Ui, rect: Rect) -> Response {
    let resp = ui.allocate_rect(rect, Sense::click());
    let p = ui.painter();
    let bg = if resp.hovered() { Color32::from_rgb(0xE5, 0xF1, 0xFB) } else { Color32::from_gray(0xF4) };
    let b = Rect::from_center_size(rect.center(), vec2(rect.width().min(22.0), rect.height().min(20.0)));
    p.rect_filled(b, CornerRadius::same(2), bg);
    p.rect_stroke(b, CornerRadius::same(2), Stroke::new(1.0, Color32::from_gray(0xB0)), StrokeKind::Inside);
    let c = b.center();
    let body = Rect::from_center_size(c + vec2(0.0, 1.5), vec2(13.0, 8.5));
    p.rect_filled(Rect::from_min_size(body.min - vec2(0.0, 2.5), vec2(6.0, 3.0)), 1.0, Color32::from_rgb(0xC8, 0x9A, 0x1E));
    p.rect_filled(body, 1.0, Color32::from_rgb(0xF2, 0xC9, 0x4C));
    p.rect_stroke(body, 1.0, Stroke::new(0.8, Color32::from_rgb(0xA0, 0x78, 0x10)), StrokeKind::Inside);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// Hard disk picture (grey or white body, platter and arm) used on the welcome buttons.
pub fn hard_disk(painter: &Painter, rect: Rect, body: Color32, detail: Color32) {
    painter.rect_filled(rect, CornerRadius::same(5), body);
    let c = rect.center() + vec2(0.0, -rect.height() * 0.08);
    let r = rect.width().min(rect.height()) * 0.3;
    painter.circle_stroke(c, r, Stroke::new(3.0, detail));
    painter.circle_filled(c, r * 0.28, detail);
    let arm_end = pos2(rect.left() + rect.width() * 0.22, rect.bottom() - rect.height() * 0.12);
    painter.line_segment([c + vec2(r * 0.2, r * 0.45), arm_end], Stroke::new(3.0, detail));
    painter.circle_filled(arm_end, 2.5, detail);
}

/// Thick blue arrow pointing right (or left).
pub fn block_arrow(painter: &Painter, center: egui::Pos2, right: bool, color: Color32) {
    let d = if right { 1.0 } else { -1.0 };
    let pts = vec![
        center + vec2(-12.0 * d, -5.0),
        center + vec2(1.0 * d, -5.0),
        center + vec2(1.0 * d, -12.0),
        center + vec2(14.0 * d, 0.0),
        center + vec2(1.0 * d, 12.0),
        center + vec2(1.0 * d, 5.0),
        center + vec2(-12.0 * d, 5.0),
    ];
    painter.add(egui::Shape::closed_line(pts.clone(), Stroke::new(2.0, Color32::WHITE)));
    // Two convex halves: the shaft and the head.
    painter.add(egui::Shape::convex_polygon(vec![pts[0], pts[1], pts[5], pts[6]], color, Stroke::NONE));
    painter.add(egui::Shape::convex_polygon(vec![pts[2], pts[3], pts[4]], color, Stroke::NONE));
}

/// A small square icon with a short label, standing in for the original's item pictures.
pub fn item_icon(painter: &Painter, rect: Rect, letter: &str, color: Color32) {
    painter.rect_filled(rect, CornerRadius::same(6), color);
    painter.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, Color32::from_black_alpha(60)), StrokeKind::Inside);
    let size = if letter.chars().count() > 1 { rect.height() * 0.42 } else { rect.height() * 0.58 };
    painter.text(rect.center(), Align2::CENTER_CENTER, letter, bold(size), Color32::WHITE);
}

/// The GitHub "Octocat" mark: a cat silhouette in `fg` with `bg`-coloured eyes, fitted to `rect`.
pub fn github_mark(p: &Painter, rect: Rect, fg: Color32, bg: Color32) {
    let s = rect.width().min(rect.height());
    let c = rect.center() + vec2(0.0, s * 0.02);
    let at = |dx: f32, dy: f32| c + vec2(dx, dy) * s;
    // Ears.
    for sign in [-1.0f32, 1.0] {
        p.add(egui::Shape::convex_polygon(
            vec![at(sign * 0.12, -0.28), at(sign * 0.30, -0.42), at(sign * 0.30, -0.16)],
            fg,
            Stroke::NONE,
        ));
    }
    // Head.
    p.circle_filled(at(0.0, -0.08), s * 0.30, fg);
    p.rect_filled(Rect::from_min_max(at(-0.30, -0.08), at(0.30, 0.16)), CornerRadius::same(2), fg);
    // Body and the little tail/leg flick.
    p.add(egui::Shape::convex_polygon(
        vec![at(-0.26, 0.10), at(0.26, 0.10), at(0.20, 0.40), at(-0.20, 0.40)],
        fg,
        Stroke::NONE,
    ));
    p.add(egui::Shape::convex_polygon(
        vec![at(-0.20, 0.30), at(-0.34, 0.30), at(-0.34, 0.44), at(-0.22, 0.44)],
        fg,
        Stroke::NONE,
    ));
    // Eyes.
    p.circle_filled(at(-0.11, -0.10), s * 0.055, bg);
    p.circle_filled(at(0.11, -0.10), s * 0.055, bg);
}

/// Numbered step bubble (the original's WelcomeStep pictures).
pub fn step_bubble(painter: &Painter, rect: Rect, n: u32) {
    painter.circle_filled(rect.center(), 11.5, Color32::WHITE);
    painter.text(rect.center(), Align2::CENTER_CENTER, n.to_string(), bold(15.0), BG);
}

/// "+" and "-" round buttons used to add and remove list entries.
pub fn plus_minus(ui: &mut Ui, rect: Rect, plus: bool, enabled: bool) -> Response {
    let resp = ui.allocate_rect(rect, if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    let base = if plus { GOOD } else { BAD };
    let c = if !enabled { Color32::from_gray(150) } else if resp.hovered() { lerp(base, Color32::WHITE, 0.2) } else { base };
    p.circle_filled(rect.center(), rect.width() / 2.0, c);
    p.circle_stroke(rect.center(), rect.width() / 2.0, Stroke::new(1.5, Color32::WHITE));
    let s = Stroke::new(3.5, Color32::WHITE);
    let h = rect.width() * 0.27;
    p.line_segment([rect.center() - vec2(h, 0.0), rect.center() + vec2(h, 0.0)], s);
    if plus {
        p.line_segment([rect.center() - vec2(0.0, h), rect.center() + vec2(0.0, h)], s);
    }
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}
