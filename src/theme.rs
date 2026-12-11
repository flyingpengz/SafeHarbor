//! Colours and drawing helpers: the SafeHarbor brand palette (navy-to-harbor-blue header, teal
//! accent, category colours) and simple vector icons.

use crate::items::Category;
use egui::{pos2, vec2, Align2, Color32, CornerRadius, FontFamily, FontId, Painter, Rect, Response, Sense, Stroke, StrokeKind, Ui};

// Brand core.
pub const NAVY: Color32 = Color32::from_rgb(0x0E, 0x3A, 0x5C);
pub const HARBOR: Color32 = Color32::from_rgb(0x1C, 0x6E, 0x8C);
pub const ACCENT: Color32 = Color32::from_rgb(0x17, 0x9E, 0x8E);
pub const ACCENT_DARK: Color32 = Color32::from_rgb(0x12, 0x86, 0x79);
pub const STEP_BLUE: Color32 = Color32::from_rgb(0x3B, 0x82, 0xC4);
pub const ROW_HOVER: Color32 = Color32::from_rgb(0xE8, 0xF2, 0xF3);
pub const SUBTITLE: Color32 = Color32::from_rgb(0xCB, 0xE4, 0xEC);

// Roles used by the pages.
pub const BG: Color32 = HARBOR;
/// Cards and panels: near-white surfaces on the harbor-blue background.
pub const CARD: Color32 = Color32::from_rgb(0xF5, 0xF9, 0xFB);
pub const CARD_HOVER: Color32 = Color32::WHITE;
pub const CARD_BORDER: Color32 = Color32::from_rgb(0xD3, 0xE2, 0xE8);
/// Text on cards.
pub const INK: Color32 = Color32::from_rgb(0x15, 0x30, 0x3D);
pub const INK_MUTED: Color32 = Color32::from_rgb(0x5B, 0x70, 0x7A);
/// Path / input fields inside cards.
pub const FIELD: Color32 = Color32::from_rgb(0xE8, 0xF0, 0xF3);
pub const RADIUS: u8 = 8;
pub const GRAD_TOP: Color32 = NAVY;
pub const APP_TITLE: Color32 = Color32::WHITE;
pub const JOB_TYPE: Color32 = SUBTITLE;
pub const TAB_INACTIVE: Color32 = Color32::from_rgb(0x3A, 0x83, 0x9E);
pub const TAB_INACTIVE_TEXT: Color32 = Color32::from_rgb(0xE8, 0xF2, 0xF3);
pub const TAB_HOVER: Color32 = Color32::from_rgb(0x4B, 0x92, 0xAB);
/// Items that weren't found: a faint, see-through card.
pub const GHOST: Color32 = Color32::from_rgb(0x2E, 0x7C, 0x98);
pub const GHOST_TEXT: Color32 = Color32::from_rgb(0xB4, 0xD3, 0xDE);
/// Amber for notices that need attention (admin rights).
pub const AMBER: Color32 = Color32::from_rgb(0xF2, 0xB3, 0x3D);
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

/// GitHub's official mark (white), for the "SafeHarbor on GitHub" button.
pub fn github_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let id = egui::Id::unique("github_mark_texture");
    if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return Some(t);
    }
    let mut img = image::load_from_memory(include_bytes!("../assets/github-mark-white.png")).ok()?.to_rgba8();
    // Use the mark's shape only, in white, whichever colour the file is (GitHub ships black and white versions).
    for px in img.pixels_mut() {
        px.0[0] = 255;
        px.0[1] = 255;
        px.0[2] = 255;
    }
    let size = [img.width() as usize, img.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    let tex = ctx.load_texture("github_mark", color, egui::TextureOptions::LINEAR);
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

/// A rounded card/panel surface.
pub fn panel(painter: &Painter, rect: Rect) {
    painter.rect_filled(rect, CornerRadius::same(RADIUS), CARD);
}

/// Shorten a path from the left ("…\Microsoft\Windows\Themes") so its end stays visible.
pub fn elide_left(painter: &Painter, text: &str, font_id: FontId, max_w: f32) -> String {
    let width = |t: &str| painter.layout_no_wrap(t.to_string(), font_id.clone(), Color32::BLACK).size().x;
    if width(text) <= max_w {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (1usize, chars.len());
    // Find the smallest cut that fits.
    while lo < hi {
        let mid = (lo + hi) / 2;
        let t: String = std::iter::once('…').chain(chars[mid..].iter().copied()).collect();
        if width(&t) <= max_w {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    std::iter::once('…').chain(chars[lo.min(chars.len())..].iter().copied()).collect()
}

pub fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

/// Vertical gradient between a top and bottom colour.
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
    p.rect_filled(rect, CornerRadius::same(6), fill);
    let border = if !enabled {
        Color32::from_gray(0xCC)
    } else if hovered {
        BUTTON_BORDER_HOVER
    } else {
        BUTTON_BORDER
    };
    p.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, border), StrokeKind::Inside);
    let color = if enabled { INK } else { Color32::from_gray(160) };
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
        lerp(BG, Color32::WHITE, 0.18)
    } else if hovered {
        ACCENT_DARK
    } else {
        ACCENT
    };
    p.rect_filled(rect, CornerRadius::same(6), fill);
    let fg = if enabled { Color32::WHITE } else { lerp(BG, Color32::WHITE, 0.55) };
    p.text(rect.center(), Align2::CENTER_CENTER, text, bold(size), fg);
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// A check box drawn in a 19x20 slot: a rounded box that fills with the accent colour and
/// shows a white tick when checked, so checked and unchecked boxes have the same shape.
pub fn check_box(painter: &Painter, rect: Rect, checked: bool, enabled: bool) {
    let r = Rect::from_min_size(rect.min, vec2(18.0, 18.0)).translate(vec2(0.5, 1.0));
    let radius = CornerRadius::same(4);
    if checked {
        let fill = if enabled { ACCENT } else { Color32::from_gray(150) };
        painter.rect_filled(r, radius, fill);
        let s = Stroke::new(2.4, Color32::WHITE);
        let a = pos2(r.left() + 4.2, r.center().y + 0.3);
        let b = pos2(r.left() + 7.6, r.bottom() - 4.6);
        let c = pos2(r.right() - 3.8, r.top() + 4.8);
        painter.line_segment([a, b], s);
        painter.line_segment([b, c], s);
    } else {
        let fill = if enabled { Color32::WHITE } else { Color32::from_gray(225) };
        painter.rect_filled(r, radius, fill);
        painter.rect_stroke(r, radius, Stroke::new(1.5, Color32::from_rgb(0x9C, 0xB2, 0xBC)), StrokeKind::Inside);
    }
}

/// Small yellow folder used on "browse" buttons inside path boxes.
pub fn folder_button(ui: &mut Ui, rect: Rect) -> Response {
    let resp = ui.allocate_rect(rect, Sense::click());
    let p = ui.painter();
    let b = Rect::from_center_size(rect.center(), vec2(rect.width().min(24.0), rect.height().min(22.0)));
    if resp.hovered() {
        p.rect_filled(b, CornerRadius::same(4), Color32::from_rgb(0xD6, 0xEC, 0xEA));
    }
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

/// A small square icon with a short label, used as an item picture.
pub fn item_icon(painter: &Painter, rect: Rect, letter: &str, color: Color32) {
    painter.rect_filled(rect, CornerRadius::same(6), color);
    painter.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, Color32::from_black_alpha(60)), StrokeKind::Inside);
    let size = if letter.chars().count() > 1 { rect.height() * 0.42 } else { rect.height() * 0.58 };
    painter.text(rect.center(), Align2::CENTER_CENTER, letter, bold(size), Color32::WHITE);
}

/// Folder outline glyph (logs button).
pub fn folder_glyph(p: &Painter, rect: Rect, col: Color32) {
    let c = rect.center();
    let s = Stroke::new(1.8, col);
    let body = Rect::from_center_size(c + vec2(0.0, 1.5), vec2(17.0, 12.0));
    p.rect_stroke(body, CornerRadius::same(2), s, StrokeKind::Middle);
    p.line_segment([body.left_top() + vec2(0.5, 0.0), body.left_top() + vec2(0.5, -3.0)], s);
    p.line_segment([body.left_top() + vec2(0.0, -3.0), body.left_top() + vec2(6.0, -3.0)], s);
    p.line_segment([body.left_top() + vec2(6.0, -3.0), body.left_top() + vec2(8.0, 0.0)], s);
}

/// Circled "i" glyph (about button).
pub fn info_glyph(p: &Painter, rect: Rect, col: Color32) {
    let c = rect.center();
    p.circle_stroke(c, 9.0, Stroke::new(1.8, col));
    p.circle_filled(c + vec2(0.0, -4.2), 1.4, col);
    p.line_segment([c + vec2(0.0, -1.0), c + vec2(0.0, 5.0)], Stroke::new(2.0, col));
}

/// A cog: preferences.
pub fn gear_glyph(p: &Painter, rect: Rect, col: Color32) {
    let c = rect.center();
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::TAU / 8.0;
        let d = vec2(a.cos(), a.sin());
        p.line_segment([c + d * 6.5, c + d * 10.0], Stroke::new(3.2, col));
    }
    p.circle_stroke(c, 6.5, Stroke::new(2.6, col));
    p.circle_filled(c, 2.0, col);
}

/// Square-ish icon tile for the home screen choices: a coloured tile with a white drawing.
pub fn mode_tile(p: &Painter, rect: Rect, mode: crate::engine::Mode) {
    use crate::engine::Mode;
    let fill = match mode {
        Mode::Backup => STEP_BLUE,
        Mode::Restore => ACCENT,
        Mode::Transfer => Color32::from_rgb(0x7A, 0x5C, 0xC4),
    };
    p.rect_filled(rect, CornerRadius::same(12), fill);
    let w = Color32::WHITE;
    let s = Stroke::new(2.4, w);
    let c = rect.center();
    let arrow = |from: egui::Pos2, to: egui::Pos2| {
        p.line_segment([from, to], Stroke::new(3.0, w));
        let d = (to - from).normalized();
        let n = vec2(-d.y, d.x);
        p.add(egui::Shape::convex_polygon(vec![to + d * 3.0, to - d * 5.0 + n * 6.0, to - d * 5.0 - n * 6.0], w, Stroke::NONE));
    };
    match mode {
        Mode::Backup | Mode::Restore => {
            // A drive at the bottom, an arrow going into it (backup) or coming out (restore).
            let drive = Rect::from_center_size(c + vec2(0.0, 10.0), vec2(30.0, 12.0));
            p.rect_stroke(drive, CornerRadius::same(3), s, StrokeKind::Middle);
            p.circle_filled(pos2(drive.right() - 6.0, drive.center().y), 2.0, w);
            if mode == Mode::Backup {
                arrow(c + vec2(0.0, -16.0), c + vec2(0.0, -1.0));
            } else {
                arrow(c + vec2(0.0, -1.0), c + vec2(0.0, -16.0));
            }
        }
        Mode::Transfer => {
            // Two people with an arrow from one to the other.
            for (dx, filled) in [(-12.0f32, true), (12.0, false)] {
                let hc = c + vec2(dx, -6.0);
                let shoulders = Rect::from_center_size(c + vec2(dx, 9.0), vec2(16.0, 9.0));
                if filled {
                    p.circle_filled(hc, 5.0, w);
                    p.rect_filled(shoulders, CornerRadius { nw: 7, ne: 7, sw: 1, se: 1 }, w);
                } else {
                    p.circle_stroke(hc, 4.4, s);
                    p.rect_stroke(shoulders, CornerRadius { nw: 7, ne: 7, sw: 1, se: 1 }, s, StrokeKind::Middle);
                }
            }
            arrow(c + vec2(-4.0, -16.5), c + vec2(5.0, -16.5));
        }
    }
}

/// Numbered step bubble.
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
