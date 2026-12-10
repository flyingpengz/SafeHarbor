//! Drawing: the top bar, tabs, welcome page and the users / location page.
//! Positions are the original's (800 x 516 window, top bar 85 high, tab bar 28 high).

use crate::app::{App, Modal, Screen, Tab, APP_NAME};
use crate::engine::{self, BackupIndex, Mode, Phase};
use crate::system;
use crate::theme::{self, *};
use crate::updater;
use egui::{pos2, vec2, Align2, Color32, ComboBox, CornerRadius, Pos2, Rect, Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const TOP_H: f32 = 85.0;
pub const TAB_H: f32 = 28.0;

impl App {
    pub fn draw(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, BG);
        self.draw_top(ui, full);
        let below_top = Rect::from_min_max(pos2(full.left(), full.top() + TOP_H - 1.0), full.max);
        match self.screen {
            Screen::Welcome => self.draw_welcome(ui, below_top),
            Screen::Settings => self.draw_settings(ui, below_top),
            Screen::Items(tab) => {
                self.draw_tabs(ui, full, tab);
                let area = Rect::from_min_max(pos2(full.left(), full.top() + TOP_H + TAB_H), full.max);
                match tab {
                    Tab::User => self.draw_user_items(ui, area),
                    Tab::Public => self.draw_public_items(ui, area),
                    Tab::Extra => self.draw_extra(ui, area),
                    Tab::Optional => self.draw_optional(ui, area),
                }
            }
            Screen::Launch => self.draw_launch(ui, Rect::from_min_max(pos2(full.left(), full.top() + TOP_H), full.max)),
            Screen::Job => self.draw_job(ui, Rect::from_min_max(pos2(full.left(), full.top() + TOP_H), full.max)),
        }
        self.draw_modals(&ctx);
        if let Some(job) = &self.job {
            let p = job.progress.lock().unwrap();
            if p.quit_requested {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            if matches!(p.phase, Phase::Listing | Phase::Copying | Phase::Finishing) {
                ctx.request_repaint_after(std::time::Duration::from_millis(150));
            }
        }
    }

    pub fn job_running(&self) -> bool {
        self.job.as_ref().map(|j| matches!(j.progress.lock().unwrap().phase, Phase::Listing | Phase::Copying | Phase::Finishing)).unwrap_or(false)
    }

    fn draw_top(&mut self, ui: &mut Ui, full: Rect) {
        let top = Rect::from_min_size(full.min, vec2(full.width(), TOP_H));
        let painter = ui.painter().clone();
        theme::vertical_gradient(&painter, top, GRAD_TOP, BG);
        let mut title_x = 6.0;
        if let Some(logo) = theme::logo_texture(ui.ctx()) {
            let r = Rect::from_min_size(top.min + vec2(6.0, 3.0), vec2(36.0, 36.0));
            painter.image(logo.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            title_x = 48.0;
        }
        painter.text(top.min + vec2(title_x, 21.0), Align2::LEFT_CENTER, APP_NAME, font(35.0), APP_TITLE);
        let w = full.width();
        // Language (this version ships in English).
        let globe = Rect::from_min_size(top.min + vec2(w - 304.0, 5.0), vec2(26.0, 26.0));
        let gc = globe.center();
        let ws = Stroke::new(1.4, GRAD_TOP);
        painter.circle_filled(gc, 12.5, Color32::WHITE);
        painter.line_segment([gc - vec2(12.0, 0.0), gc + vec2(12.0, 0.0)], ws);
        painter.line_segment([gc - vec2(0.0, 12.0), gc + vec2(0.0, 12.0)], ws);
        painter.add(egui::Shape::ellipse_stroke(gc, vec2(5.5, 12.0), ws));
        let lang_rect = Rect::from_min_size(top.min + vec2(w - 279.0, 3.0), vec2(183.0, 29.0));
        ui.scope_builder(UiBuilder::new().max_rect(lang_rect), |ui| {
            let mut lang = "English".to_string();
            ComboBox::from_id_salt("language").width(175.0).selected_text(egui::RichText::new("English").font(font(16.0))).show_ui(ui, |ui| {
                ui.selectable_value(&mut lang, "English".to_string(), "English");
            });
        });
        // GitHub, logs folder and about.
        let icons = [
            ("", w - 90.0, 0u8, Color32::from_rgb(0x24, 0x29, 0x2E)),
            ("L", w - 63.0, 1, STEP_BLUE),
            ("i", w - 38.0, 2, MUTED),
        ];
        for (letter, x, which, color) in icons {
            let r = Rect::from_min_size(top.min + vec2(x, 7.0), vec2(22.0, 26.0));
            let resp = ui.allocate_rect(r, Sense::click());
            let fill = if resp.hovered() { theme::lerp(color, Color32::WHITE, 0.25) } else { color };
            painter.rect_filled(r, CornerRadius::same(3), fill);
            painter.rect_stroke(r, CornerRadius::same(3), Stroke::new(1.0, Color32::from_white_alpha(140)), StrokeKind::Inside);
            if which == 0 {
                theme::github_mark(&painter, r, Color32::WHITE, fill);
            } else {
                painter.text(r.center(), Align2::CENTER_CENTER, letter, theme::bold(15.0), Color32::WHITE);
            }
            let resp = resp.on_hover_text(match which {
                0 => "SafeHarbor on GitHub",
                1 => "Open the logs folder",
                _ => "About and updates",
            });
            if resp.clicked() {
                match which {
                    0 => system::open_url(updater::REPO_URL),
                    1 => {
                        if let Some(d) = engine::app_data_dir() {
                            let logs = d.join("logs");
                            let _ = std::fs::create_dir_all(&logs);
                            system::open_path(&logs);
                        }
                    }
                    _ => self.modal = Some(Modal::About),
                }
            }
        }
        if self.screen != Screen::Welcome {
            let home = Rect::from_min_size(top.min + vec2(4.0, 58.0), vec2(26.0, 26.0));
            let running = self.job_running();
            let resp = ui.allocate_rect(home, if running { Sense::hover() } else { Sense::click() });
            let c = if resp.hovered() && !running { Color32::WHITE } else { JOB_TYPE };
            let hc = home.center();
            painter.add(egui::Shape::convex_polygon(vec![hc + vec2(0.0, -11.0), hc + vec2(11.0, 0.0), hc + vec2(-11.0, 0.0)], c, Stroke::NONE));
            painter.rect_filled(Rect::from_min_max(hc + vec2(-7.5, -0.5), hc + vec2(7.5, 10.0)), 0.0, c);
            painter.rect_filled(Rect::from_min_max(hc + vec2(-2.5, 3.0), hc + vec2(2.5, 10.0)), 0.0, BG);
            if resp.clicked() && !running {
                self.screen = Screen::Welcome;
            }
            painter.text(pos2(top.center().x, top.top() + 72.0), Align2::CENTER_CENTER, self.mode.title(), font(19.0), JOB_TYPE);
        }
    }

    fn draw_tabs(&mut self, ui: &mut Ui, full: Rect, active: Tab) {
        let bar = Rect::from_min_size(pos2(full.left(), full.top() + TOP_H), vec2(full.width(), TAB_H));
        ui.painter().rect_filled(bar, 0.0, CARD);
        let mut x = bar.left() + 3.0;
        for tab in Tab::ALL {
            if tab == Tab::Public && self.public_hidden() {
                continue;
            }
            let galley = ui.painter().layout_no_wrap(tab.label().to_string(), font(19.0), Color32::WHITE);
            let r = Rect::from_min_size(pos2(x, bar.top() + 3.0), vec2(galley.size().x + 2.0, 25.0));
            let resp = ui.allocate_rect(r, Sense::click());
            let (bg, fg) = if tab == active {
                (BG, Color32::WHITE)
            } else if resp.hovered() {
                (TAB_HOVER, Color32::WHITE)
            } else {
                (TAB_INACTIVE, TAB_INACTIVE_TEXT)
            };
            ui.painter().rect_filled(r, 0.0, bg);
            ui.painter().text(pos2(r.left() + 1.0, r.center().y), Align2::LEFT_CENTER, tab.label(), font(19.0), fg);
            if resp.clicked() {
                self.screen = Screen::Items(tab);
            }
            x = r.right() + 4.0;
        }
    }

    fn draw_welcome(&mut self, ui: &mut Ui, area: Rect) {
        let painter = ui.painter().clone();
        let cx = area.center().x;
        draw_watermark(&painter, area);
        painter.text(pos2(cx, area.top() + 50.0), Align2::CENTER_CENTER, "What do you want to do ?", font(20.0), Color32::from_gray(0xE8));
        // New version notice, where the original shows its "Get ... <version>" download link.
        let notice = match &*self.update.lock().unwrap() {
            updater::State::Available(a) if !self.update_dismissed => Some(format!("Get SafeHarbor {}", a.version)),
            updater::State::Installing(v) => Some(format!("Installing SafeHarbor {} ...", v)),
            updater::State::Installed(v) => Some(format!("SafeHarbor {} installed - restart", v)),
            _ => None,
        };
        if let Some(text) = notice {
            let galley = painter.layout_no_wrap(text, theme::bold(17.0), Color32::WHITE);
            let r = Rect::from_min_size(pos2(area.right() - 24.0 - galley.size().x - 32.0, area.top() + 4.0), vec2(galley.size().x + 32.0, 26.0));
            let resp = ui.allocate_rect(r, Sense::click());
            let col = if resp.hovered() { SUBTITLE } else { Color32::WHITE };
            draw_download_icon(&painter, Rect::from_min_size(r.min, vec2(26.0, 26.0)), col);
            painter.galley(pos2(r.left() + 32.0, r.center().y - galley.size().y / 2.0), galley, col);
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.on_hover_text("Download and install the new version from GitHub").clicked() {
                self.modal = Some(Modal::Update);
            }
        }
        let choices = [(Mode::Backup, 77.0), (Mode::Restore, 163.0), (Mode::Transfer, 249.0)];
        for (mode, y) in choices {
            let r = Rect::from_min_size(pos2(cx - 185.0, area.top() + y), vec2(370.0, 77.0));
            let resp = ui.allocate_rect(r, Sense::click());
            painter.rect_filled(r, CornerRadius::same(9), if resp.hovered() { CARD_HOVER } else { CARD });
            if resp.hovered() {
                painter.rect_stroke(r, CornerRadius::same(9), Stroke::new(1.5, Color32::WHITE), StrokeKind::Inside);
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            draw_mode_icon(&painter, Rect::from_min_size(r.min + vec2(6.0, 6.0), vec2(90.0, 64.0)), mode);
            painter.text(pos2(r.left() + 104.0, r.center().y), Align2::LEFT_CENTER, mode.title(), font(16.0), Color32::BLACK);
            if resp.clicked() {
                self.set_mode(mode);
            }
        }
        // Administrator status at the bottom (only shown when rights are missing).
        if self.is_admin {
            return;
        }
        let y = area.bottom() - 18.0;
        let info = Rect::from_min_size(pos2(area.left() + 4.0, y - 12.0), vec2(24.0, 24.0));
        painter.circle_filled(info.center(), 11.0, Color32::WHITE);
        painter.text(info.center(), Align2::CENTER_CENTER, "i", theme::bold(15.0), BG);
        let text = if self.is_admin { "Running as administrator" } else { "Not running as administrator. Click here to reload as administrator." };
        let r = painter.text(pos2(area.left() + 31.0, y), Align2::LEFT_CENTER, text, theme::bold(16.0), Color32::WHITE);
        if !self.is_admin {
            let resp = ui.allocate_rect(r, Sense::click());
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() && system::relaunch_as_admin() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn draw_settings(&mut self, ui: &mut Ui, area: Rect) {
        let o = area.min;
        let painter = ui.painter().clone();
        let panel_w = area.width() - 36.0;
        draw_watermark(&painter, area);
        let mut step = 1;
        if self.mode != Mode::Restore {
            theme::step_bubble(&painter, Rect::from_min_size(o + vec2(4.0, 36.0), vec2(25.0, 23.0)), step);
            step += 1;
            self.draw_source_system(ui, Rect::from_min_size(o + vec2(32.0, 36.0), vec2(panel_w, 62.0)));
        }
        match self.mode {
            Mode::Backup => {
                theme::step_bubble(&painter, Rect::from_min_size(o + vec2(4.0, 104.0), vec2(25.0, 23.0)), step);
                step += 1;
                self.draw_users(ui, Rect::from_min_size(o + vec2(32.0, 104.0), vec2(386.0, 186.0)));
                theme::step_bubble(&painter, Rect::from_min_size(o + vec2(4.0, 296.0), vec2(25.0, 23.0)), step);
                self.draw_backup_path(ui, Rect::from_min_size(o + vec2(32.0, 296.0), vec2(panel_w, 95.0)), true);
            }
            Mode::Restore => {
                theme::step_bubble(&painter, Rect::from_min_size(o + vec2(4.0, 36.0), vec2(25.0, 23.0)), 1);
                self.draw_backup_path(ui, Rect::from_min_size(o + vec2(32.0, 36.0), vec2(panel_w, 62.0)), false);
                theme::step_bubble(&painter, Rect::from_min_size(o + vec2(4.0, 104.0), vec2(25.0, 23.0)), 2);
                self.draw_links(ui, o, panel_w, area.bottom() - 37.0);
            }
            Mode::Transfer => {
                theme::step_bubble(&painter, Rect::from_min_size(o + vec2(4.0, 104.0), vec2(25.0, 23.0)), step);
                self.draw_links(ui, o, panel_w, area.bottom() - 37.0);
            }
        }
        let bottom = area.bottom() - 37.0;
        if theme::button(ui, Rect::from_min_size(pos2(o.x + 4.0, bottom), vec2(165.0, 32.0)), "Previous", 19.0, true).clicked() {
            self.screen = Screen::Welcome;
        }
        let can_go = match self.mode {
            Mode::Backup => self.user_checked.iter().any(|c| *c),
            Mode::Restore => self.index.is_some() && !self.links.is_empty(),
            Mode::Transfer => !self.links.is_empty(),
        };
        if theme::button_primary(ui, Rect::from_min_size(pos2(area.right() - 168.0, bottom), vec2(165.0, 32.0)), "Next", 19.0, can_go).clicked() {
            self.next_from_settings();
        }
    }

    fn draw_source_system(&mut self, ui: &mut Ui, p: Rect) {
        let painter = ui.painter().clone();
        painter.rect_filled(p, 0.0, CARD);
        painter.text(p.min + vec2(4.0, 13.0), Align2::LEFT_CENTER, "Select source hard drive :", font(18.0), Color32::BLACK);
        draw_drive_icon(&painter, Rect::from_min_size(p.min + vec2(4.0, 28.0), vec2(26.0, 26.0)));
        let drives = self.drives.clone();
        let mut chosen = self.source_drive.clone();
        let sys = self.system_drive.clone();
        ui.scope_builder(UiBuilder::new().max_rect(Rect::from_min_size(p.min + vec2(34.0, 26.0), vec2(339.0, 29.0))), |ui| {
            ComboBox::from_id_salt("source_drive").width(331.0).selected_text(drive_label(&chosen, &sys)).show_ui(ui, |ui| {
                for d in &drives {
                    ui.selectable_value(&mut chosen, d.clone(), drive_label(d, &sys));
                }
            });
        });
        if !chosen.eq_ignore_ascii_case(&self.source_drive) {
            self.source_drive = chosen;
            self.refresh_profiles();
            self.reset_job_state();
        }
        let wx = (p.width() / 2.0 + 10.0).max(392.0);
        painter.text(p.min + vec2(wx, 13.0), Align2::LEFT_CENTER, "Or select windows directory :", font(18.0), Color32::BLACK);
        draw_windows_icon(&painter, Rect::from_min_size(p.min + vec2(wx, 28.0), vec2(26.0, 26.0)));
        let edit = Rect::from_min_size(p.min + vec2(wx + 32.0, 27.0), vec2(p.width() - wx - 40.0, 28.0));
        let mut shown = self.windows_dir.clone();
        ui.put(edit, TextEdit::singleline(&mut shown).font(font(16.0)).interactive(false).frame(white_frame()));
        if theme::folder_button(ui, Rect::from_min_size(pos2(edit.right() - 28.0, edit.top() + 2.0), vec2(26.0, 24.0))).clicked() {
            if let Some(dir) = rfd::FileDialog::new().set_title("Select a directory").pick_folder() {
                let s = dir.to_string_lossy().to_string();
                if let Some(root) = Path::new(&s).components().next() {
                    self.source_drive = format!("{}\\", root.as_os_str().to_string_lossy());
                    self.refresh_profiles();
                    self.windows_dir = s;
                    self.reset_job_state();
                }
            }
        }
    }

    fn draw_users(&mut self, ui: &mut Ui, p: Rect) {
        let painter = ui.painter().clone();
        painter.rect_filled(p, 0.0, CARD);
        draw_user_icon(&painter, Rect::from_min_size(p.min + vec2(4.0, 4.0), vec2(26.0, 23.0)));
        painter.text(p.min + vec2(36.0, 16.0), Align2::LEFT_CENTER, "Source user profile :", font(18.0), Color32::BLACK);
        let list = Rect::from_min_size(p.min + vec2(4.0, 32.0), vec2(368.0, p.height() - 38.0));
        painter.rect_filled(list, 0.0, Color32::WHITE);
        let me = system::current_user();
        let same = self.source_drive.eq_ignore_ascii_case(&self.system_drive);
        let profiles = self.profiles.clone();
        let mut toggled: Option<usize> = None;
        let checked = self.user_checked.clone();
        ui.scope_builder(UiBuilder::new().max_rect(list.shrink(2.0)), |ui| {
            egui::ScrollArea::vertical().id_salt("users").auto_shrink([false, false]).show(ui, |ui| {
                if profiles.is_empty() {
                    ui.label(egui::RichText::new("No user profile found on this drive").color(Color32::GRAY));
                }
                for (i, name) in profiles.iter().enumerate() {
                    let (row, resp) = ui.allocate_exact_size(vec2(list.width() - 18.0, 22.0), Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_filled(row, 0.0, ROW_HOVER);
                    }
                    theme::check_box(ui.painter(), Rect::from_min_size(row.min + vec2(2.0, 1.0), vec2(19.0, 20.0)), checked[i], true);
                    let label = if same && name.eq_ignore_ascii_case(&me) { format!("{}  (Current user)", name) } else { name.clone() };
                    ui.painter().text(row.min + vec2(26.0, 11.0), Align2::LEFT_CENTER, label, font(16.0), Color32::BLACK);
                    if resp.clicked() {
                        toggled = Some(i);
                    }
                }
            });
        });
        if let Some(i) = toggled {
            self.user_checked[i] = !self.user_checked[i];
            self.reset_job_state();
        }
    }

    fn draw_backup_path(&mut self, ui: &mut Ui, p: Rect, backup: bool) {
        let painter = ui.painter().clone();
        painter.rect_filled(p, 0.0, CARD);
        let label = if backup { "Backup location :" } else { "Select your backup folder :" };
        painter.text(p.min + vec2(4.0, 13.0), Align2::LEFT_CENTER, label, font(18.0), Color32::BLACK);
        let valid = if backup { !self.backup_location.trim().is_empty() && Path::new(self.backup_location.trim()).exists() } else { self.index.is_some() };
        let sc = p.min + vec2(16.0, 44.0);
        painter.circle_filled(sc, 12.5, Color32::WHITE);
        if valid {
            let s = Stroke::new(2.8, ACCENT);
            painter.line_segment([sc + vec2(-6.0, 0.5), sc + vec2(-1.5, 5.0)], s);
            painter.line_segment([sc + vec2(-1.5, 5.0), sc + vec2(6.5, -5.0)], s);
        } else {
            let s = Stroke::new(2.8, BAD);
            painter.line_segment([sc + vec2(-5.0, -5.0), sc + vec2(5.0, 5.0)], s);
            painter.line_segment([sc + vec2(5.0, -5.0), sc + vec2(-5.0, 5.0)], s);
        }
        let edit = Rect::from_min_size(p.min + vec2(34.0, 30.0), vec2(p.width() - 42.0, 28.0));
        let before = self.backup_location.clone();
        ui.put(edit, TextEdit::singleline(&mut self.backup_location).font(font(16.0)).hint_text("Click the folder to choose a location").frame(white_frame()));
        if theme::folder_button(ui, Rect::from_min_size(pos2(edit.right() - 28.0, edit.top() + 2.0), vec2(26.0, 24.0))).clicked() {
            let mut dlg = rfd::FileDialog::new().set_title(if backup { "Backup folder selection" } else { "Select your backup folder" });
            if Path::new(self.backup_location.trim()).is_dir() {
                dlg = dlg.set_directory(self.backup_location.trim());
            }
            if let Some(dir) = dlg.pick_folder() {
                self.backup_location = dir.to_string_lossy().to_string();
            }
        }
        if !backup && before != self.backup_location {
            let loc = self.backup_location.clone();
            self.scan_backups(&loc);
            self.reset_job_state();
        }
        if backup {
            let cb = Rect::from_min_size(p.min + vec2(8.0, 65.0), vec2(200.0, 25.0));
            let resp = ui.allocate_rect(cb, Sense::click());
            theme::check_box(&painter, Rect::from_min_size(cb.min, vec2(19.0, 20.0)), self.use_subfolder, true);
            painter.text(p.min + vec2(30.0, 77.0), Align2::LEFT_CENTER, "Backup in subfolder : \"", font(18.0), Color32::BLACK);
            if resp.clicked() {
                self.use_subfolder = !self.use_subfolder;
            }
            let combo = Rect::from_min_size(p.min + vec2(210.0, 62.0), vec2((p.width() - 370.0).max(200.0), 29.0));
            let mut pattern = self.subfolder_pattern.clone();
            ui.scope_builder(UiBuilder::new().max_rect(combo), |ui| {
                ui.add_enabled_ui(self.use_subfolder, |ui| {
                    ComboBox::from_id_salt("pattern").width(combo.width() - 8.0).selected_text(pattern.clone()).show_ui(ui, |ui| {
                        for pat in ["#DATE#", "#DATE#-#COMPUTERNAME#", "#DATE#\\#COMPUTERNAME#", "#COMPUTERNAME#", "#COMPUTERNAME#\\#DATE#"] {
                            ui.selectable_value(&mut pattern, pat.to_string(), pat);
                        }
                    });
                });
            });
            self.subfolder_pattern = pattern;
            painter.text(pos2(combo.right() + 4.0, p.top() + 77.0), Align2::LEFT_CENTER, "\\#PROFILENAME#\"", font(18.0), Color32::BLACK);
        } else if !self.backups_found.is_empty() {
            let found = self.backups_found.clone();
            let current = self.index.as_ref().map(|(d, _)| d.clone());
            let combo = Rect::from_min_size(pos2(p.left() + 300.0, p.top() + 1.0), vec2(p.width() - 304.0, 27.0));
            let mut pick: Option<PathBuf> = None;
            ui.scope_builder(UiBuilder::new().max_rect(combo), |ui| {
                let shown = current.as_ref().map(|c| backup_label(c)).unwrap_or_default();
                ComboBox::from_id_salt("backups").width(combo.width() - 8.0).selected_text(shown).show_ui(ui, |ui| {
                    for f in &found {
                        if ui.selectable_label(current.as_ref() == Some(f), backup_label(f)).clicked() {
                            pick = Some(f.clone());
                        }
                    }
                });
            });
            if let Some(f) = pick {
                self.load_backup(&f);
                self.reset_job_state();
            }
        } else if !self.backup_location.trim().is_empty() {
            painter.text(p.min + vec2(300.0, 13.0), Align2::LEFT_CENTER, "No backup found in this folder", font(16.0), Color32::from_rgb(0x80, 0, 0));
        }
    }

    fn draw_links(&mut self, ui: &mut Ui, o: Pos2, panel_w: f32, bottom: f32) {
        let painter = ui.painter().clone();
        let p = Rect::from_min_size(o + vec2(32.0, 104.0), vec2(panel_w, 70.0));
        painter.rect_filled(p, 0.0, CARD);
        let half = panel_w / 2.0;
        let letter = |c: Pos2, l: &str| {
            painter.circle_filled(c, 10.5, Color32::WHITE);
            painter.text(c, Align2::CENTER_CENTER, l, theme::bold(14.0), CARD);
        };
        letter(p.min + vec2(16.0, 18.0), "A");
        let src_title = if self.mode == Mode::Restore { "Backup user profile :" } else { "Source user profile :" };
        painter.text(p.min + vec2(40.0, 18.0), Align2::LEFT_CENTER, src_title, font(18.0), Color32::BLACK);
        letter(p.min + vec2(half + 15.0, 18.0), "B");
        painter.text(p.min + vec2(half + 39.0, 18.0), Align2::LEFT_CENTER, "Target user profile :", font(18.0), Color32::BLACK);
        let sources = self.link_sources();
        let targets = self.local_profiles.clone();
        if self.link_src >= sources.len() {
            self.link_src = 0;
        }
        if self.link_dst >= targets.len() {
            self.link_dst = 0;
        }
        let mut new_link = false;
        let mut link_src = self.link_src;
        let mut link_dst = self.link_dst;
        ui.scope_builder(UiBuilder::new().max_rect(Rect::from_min_size(p.min + vec2(2.0, 34.0), vec2(half - 12.0, 29.0))), |ui| {
            let shown = sources.get(link_src).cloned().unwrap_or_default();
            ComboBox::from_id_salt("link_src").width(half - 20.0).selected_text(egui::RichText::new(shown).font(font(16.0))).show_ui(ui, |ui| {
                for (i, s) in sources.iter().enumerate() {
                    ui.selectable_value(&mut link_src, i, s);
                }
            });
        });
        // Choosing the target user links the two accounts (as in the original).
        ui.scope_builder(UiBuilder::new().max_rect(Rect::from_min_size(p.min + vec2(half + 2.0, 34.0), vec2(half - 8.0, 29.0))), |ui| {
            let shown = targets.get(link_dst).cloned().unwrap_or_default();
            ComboBox::from_id_salt("link_dst").width(half - 16.0).selected_text(egui::RichText::new(shown).font(font(16.0))).show_ui(ui, |ui| {
                for (i, s) in targets.iter().enumerate() {
                    if ui.selectable_value(&mut link_dst, i, s).clicked() {
                        new_link = true;
                    }
                }
            });
        });
        self.link_src = link_src;
        self.link_dst = link_dst;
        if new_link {
            if let (Some(s), Some(t)) = (sources.get(self.link_src), targets.get(self.link_dst)) {
                if !self.links.iter().any(|(a, b)| a == s && b == t) {
                    self.links.push((s.clone(), t.clone()));
                    self.reset_job_state();
                }
            }
        }

        // Transfer summary: from y=180 down to just above the buttons.
        let sp = Rect::from_min_max(o + vec2(32.0, 180.0), pos2(o.x + 32.0 + panel_w, bottom - 8.0));
        theme::step_bubble(&painter, Rect::from_min_size(o + vec2(4.0, 180.0), vec2(25.0, 23.0)), 3);
        painter.rect_filled(sp, 0.0, CARD);
        let title = if self.mode == Mode::Restore { "Restore summary :" } else { "Transfer summary :" };
        painter.text(sp.min + vec2(6.0, 18.0), Align2::LEFT_CENTER, title, font(18.0), Color32::BLACK);
        painter.text(sp.min + vec2(6.0, 41.0), Align2::LEFT_CENTER, "Click \"-\" or hit Del key to remove selected link", theme::italic(16.0), Color32::BLACK);
        let list = Rect::from_min_max(sp.min + vec2(4.0, 54.0), pos2(sp.right() - 8.0, sp.bottom() - 40.0));
        let rows: Vec<String> = self.links.iter().map(|(s, t)| format!("{}  =>  {}", s, t)).collect();
        let mut sel = self.selected_link;
        draw_string_list(ui, list, &rows, &mut sel, "links");
        self.selected_link = sel;
        let del_key = ui.input(|i| i.key_pressed(egui::Key::Delete));
        let rm = Rect::from_min_size(pos2(sp.center().x - 20.0, list.bottom() + 9.0), vec2(40.0, 22.0));
        let rm_resp = ui.allocate_rect(rm, Sense::click());
        let rm_col = if rm_resp.hovered() { Color32::from_gray(0xF0) } else { Color32::WHITE };
        painter.rect_stroke(Rect::from_center_size(rm.center(), vec2(38.0, 14.0)), 0.0, Stroke::new(3.0, rm_col), StrokeKind::Inside);
        if (rm_resp.on_hover_text("Remove selected link").clicked() || del_key) && self.selected_link.is_some() {
            let i = self.selected_link.take().unwrap();
            if i < self.links.len() {
                self.links.remove(i);
                self.reset_job_state();
            }
        }
    }

    fn draw_modals(&mut self, ctx: &egui::Context) {
        let Some(modal) = &self.modal else { return };
        let mut close = false;
        let state = self.update.lock().unwrap().clone();
        let job_running = self.job_running();
        let mut check = false;
        let mut install: Option<updater::Available> = None;
        let mut restart = false;
        let mut later = false;
        let busy = matches!(state, updater::State::Installing(_));
        egui::Modal::new(egui::Id::unique("message")).show(ctx, |ui| {
            ui.set_width(460.0);
            match modal {
                Modal::Message(m) => {
                    ui.label(egui::RichText::new(m).font(font(17.0)));
                }
                Modal::About => {
                    ui.horizontal(|ui| {
                        if let Some(logo) = theme::logo_texture(ui.ctx()) {
                            ui.add(egui::Image::new(&logo).fit_to_exact_size(vec2(40.0, 40.0)));
                        }
                        ui.label(egui::RichText::new(APP_NAME).font(font(26.0)));
                    });
                    ui.label(format!("Version {}", updater::CURRENT));
                    ui.add_space(6.0);
                    ui.label("Free, open-source program to back up, restore and transfer Windows user profiles: personal folders, browser and email profiles, public data, extra files and folders.");
                    ui.add_space(6.0);
                    ui.label("License: MIT.");
                    ui.hyperlink_to("SafeHarbor on GitHub", updater::REPO_URL);
                    ui.add_space(8.0);
                    ui.separator();
                    update_section(ui, &state, job_running, &mut check, &mut install, &mut restart);
                }
                Modal::Update => {
                    ui.label(egui::RichText::new("SafeHarbor update").font(theme::bold(18.0)));
                    ui.add_space(4.0);
                    update_section(ui, &state, job_running, &mut check, &mut install, &mut restart);
                    if matches!(state, updater::State::Available(_)) && ui.button("Remind me later").clicked() {
                        later = true;
                    }
                }
            }
            ui.add_space(10.0);
            if !busy && ui.button(egui::RichText::new("   OK   ").font(font(16.0))).clicked() {
                close = true;
            }
        });
        let repaint = {
            let c = ctx.clone();
            move || c.request_repaint()
        };
        if check {
            updater::check_in_background(&self.update, repaint.clone());
        }
        if let Some(a) = install {
            updater::install_in_background(&self.update, a, repaint.clone());
        }
        if restart && updater::restart() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if later {
            self.update_dismissed = true;
            close = true;
        }
        if !busy && (close || ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Enter))) {
            self.modal = None;
        }
    }
}

/// Update status and buttons, shared by the About box and the update notice.
fn update_section(ui: &mut Ui, state: &updater::State, job_running: bool, check: &mut bool, install: &mut Option<updater::Available>, restart: &mut bool) {
    match state {
        updater::State::Idle => {
            ui.label("Updates come from SafeHarbor's releases on GitHub.");
        }
        updater::State::Checking => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Checking GitHub for updates...");
            });
        }
        updater::State::UpToDate => {
            ui.label(format!("You have the latest version ({}).", updater::CURRENT));
        }
        updater::State::Available(a) => {
            ui.label(egui::RichText::new(format!("Version {} is available (you have {}).", a.version, updater::CURRENT)).font(theme::bold(15.0)));
            ui.hyperlink_to("See what's new", &a.page);
            ui.add_space(4.0);
            if job_running {
                ui.label(egui::RichText::new("Wait for the current job to finish before updating.").color(WARN));
            } else if ui.button(egui::RichText::new(" Download and install ").font(font(16.0))).clicked() {
                *install = Some(a.clone());
            }
        }
        updater::State::Installing(v) => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("Downloading and checking version {}...", v));
            });
        }
        updater::State::Installed(v) => {
            ui.label(format!("Version {} is installed. It starts the next time you open SafeHarbor.", v));
            if job_running {
                ui.label(egui::RichText::new("Restart after the current job finishes.").color(WARN));
            } else if ui.button(egui::RichText::new(" Restart now ").font(font(16.0))).clicked() {
                *restart = true;
            }
        }
        updater::State::Failed(e) => {
            ui.label(egui::RichText::new(format!("Update check failed: {}", e)).color(ERR));
        }
    }
    let can_check = !matches!(state, updater::State::Checking | updater::State::Installing(_) | updater::State::Installed(_));
    if can_check && ui.button("Check for updates").clicked() {
        *check = true;
    }
}

/// White, borderless text box frame (the original's flat path edits).
pub fn white_frame() -> egui::Frame {
    egui::Frame::NONE.fill(Color32::WHITE).inner_margin(egui::Margin { left: 6, right: 32, top: 4, bottom: 4 })
}

pub fn draw_string_list(ui: &mut Ui, rect: Rect, items: &[String], selected: &mut Option<usize>, id: &str) {
    ui.painter().rect_filled(rect, 0.0, Color32::WHITE);
    ui.scope_builder(UiBuilder::new().max_rect(rect.shrink(2.0)), |ui| {
        egui::ScrollArea::vertical().id_salt(id.to_string()).auto_shrink([false, false]).show(ui, |ui| {
            for (i, s) in items.iter().enumerate() {
                let (row, resp) = ui.allocate_exact_size(vec2(rect.width() - 18.0, 21.0), Sense::click());
                let sel = *selected == Some(i);
                if sel {
                    ui.painter().rect_filled(row, 0.0, ACCENT_DARK);
                } else if resp.hovered() {
                    ui.painter().rect_filled(row, 0.0, ROW_HOVER);
                }
                ui.painter().text(row.min + vec2(4.0, 10.5), Align2::LEFT_CENTER, s, font(15.0), if sel { Color32::WHITE } else { Color32::BLACK });
                if resp.clicked() {
                    *selected = Some(i);
                }
            }
        });
    });
}

fn drive_label(d: &str, _system: &str) -> String {
    d.to_string()
}

fn backup_label(p: &Path) -> String {
    match BackupIndex::load(&p.join(engine::INDEX_FILE)) {
        Some(i) => format!("{} - {} ({})", i.computer, i.date, p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()),
        None => p.display().to_string(),
    }
}

fn draw_mode_icon(p: &egui::Painter, r: Rect, mode: Mode) {
    let grey = Color32::from_gray(0x6A);
    let blue = ACCENT;
    let disk_rect = Rect::from_min_size(r.min, vec2(62.0, 64.0));
    match mode {
        Mode::Backup => {
            theme::hard_disk(p, disk_rect, grey, Color32::from_gray(0xD8));
            theme::block_arrow(p, pos2(disk_rect.right() + 2.0, disk_rect.bottom() - 16.0), true, blue);
        }
        Mode::Restore => {
            theme::hard_disk(p, disk_rect, Color32::WHITE, grey);
            theme::block_arrow(p, pos2(disk_rect.right() + 2.0, disk_rect.bottom() - 16.0), false, blue);
        }
        Mode::Transfer => {
            let second = Rect::from_min_size(r.min + vec2(44.0, 0.0), vec2(46.0, 64.0));
            p.rect_filled(second, CornerRadius::same(5), Color32::WHITE);
            let c = second.center() + vec2(4.0, -5.0);
            p.circle_stroke(c, 13.0, Stroke::new(3.0, grey));
            p.circle_filled(c, 3.5, grey);
            theme::hard_disk(p, disk_rect, grey, Color32::from_gray(0xD8));
            theme::block_arrow(p, pos2(disk_rect.right() + 2.0, disk_rect.bottom() - 16.0), true, blue);
        }
    }
}

/// Faint SafeHarbor sailboat behind the first pages (same place as the original's big logo).
/// Drawn from the brand logo's shapes on a 100 x 100 grid, as light tints of the background.
pub fn draw_watermark(p: &egui::Painter, area: Rect) {
    let faint = theme::lerp(BG, Color32::WHITE, 0.07);
    let soft = theme::lerp(BG, Color32::WHITE, 0.12);
    let size = 300.0;
    let o = pos2(area.right() - 186.0 - size / 2.0, area.top() + 100.0);
    let at = |x: f32, y: f32| o + vec2(x, y) * (size / 100.0);
    // Sails, mast and hull.
    p.add(egui::Shape::convex_polygon(vec![at(51.5, 17.0), at(76.0, 59.0), at(51.5, 59.0)], soft, Stroke::NONE));
    p.add(egui::Shape::convex_polygon(vec![at(47.0, 23.5), at(47.0, 59.0), at(28.0, 59.0)], faint, Stroke::NONE));
    p.line_segment([at(49.3, 17.0), at(49.3, 60.5)], Stroke::new(6.0, soft));
    p.add(egui::Shape::convex_polygon(vec![at(19.0, 60.5), at(81.0, 60.5), at(68.0, 73.5), at(32.0, 73.5)], soft, Stroke::NONE));
    // Two waves.
    for y in [80.0f32, 88.5] {
        let n = 48;
        let pts: Vec<Pos2> = (0..=n).map(|i| {
            let x = 12.0 + 76.0 * i as f32 / n as f32;
            at(x, y + 1.8 * ((x - 12.0) / 19.0 * std::f32::consts::PI).sin())
        }).collect();
        if (area.top()..area.bottom() - 6.0).contains(&pts[0].y) {
            p.add(egui::Shape::line(pts, Stroke::new(7.0, faint)));
        }
    }
}

/// Download arrow over a tray (next to the new-version link).
fn draw_download_icon(p: &egui::Painter, r: Rect, col: Color32) {
    let c = r.center();
    p.rect_filled(Rect::from_center_size(c + vec2(0.0, -5.0), vec2(5.0, 11.0)), 0.0, col);
    p.add(egui::Shape::convex_polygon(vec![c + vec2(-8.0, 0.0), c + vec2(8.0, 0.0), c + vec2(0.0, 8.0)], col, Stroke::NONE));
    let s = Stroke::new(3.0, col);
    p.line_segment([c + vec2(-11.0, 6.0), c + vec2(-11.0, 12.0)], s);
    p.line_segment([c + vec2(-12.5, 12.0), c + vec2(12.5, 12.0)], s);
    p.line_segment([c + vec2(11.0, 6.0), c + vec2(11.0, 12.0)], s);
}

fn draw_drive_icon(p: &egui::Painter, r: Rect) {
    let d = Rect::from_center_size(r.center(), vec2(24.0, 14.0));
    p.rect_filled(d, CornerRadius::same(2), Color32::from_gray(90));
    p.circle_filled(pos2(d.right() - 5.0, d.center().y), 2.0, GOOD);
}

fn draw_windows_icon(p: &egui::Painter, r: Rect) {
    let c = r.center();
    let tiles = [
        (-5.5, -5.5, Color32::from_rgb(0xF2, 0x50, 0x22)),
        (5.5, -5.5, Color32::from_rgb(0x7F, 0xBA, 0x00)),
        (-5.5, 5.5, Color32::from_rgb(0x00, 0xA4, 0xEF)),
        (5.5, 5.5, Color32::from_rgb(0xFF, 0xB9, 0x00)),
    ];
    for (dx, dy, col) in tiles {
        p.rect_filled(Rect::from_center_size(c + vec2(dx, dy), vec2(10.0, 10.0)), 0.0, col);
    }
}

pub fn draw_user_icon(p: &egui::Painter, r: Rect) {
    let c = r.center();
    let col = NAVY;
    p.circle_filled(c + vec2(0.0, -5.0), 5.5, col);
    p.add(egui::Shape::convex_polygon(vec![c + vec2(-10.0, 11.0), c + vec2(-7.0, 2.0), c + vec2(7.0, 2.0), c + vec2(10.0, 11.0)], col, Stroke::NONE));
}

/// Use Segoe UI (the original's font) when Windows has it.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let load = |name: &str| std::fs::read(Path::new(&windir).join("Fonts").join(name)).ok();
    let mut bold_family: Vec<String> = Vec::new();
    if let Some(bytes) = load("segoeui.ttf") {
        fonts.font_data.insert("segoe".into(), Arc::new(egui::FontData::from_owned(bytes)));
        fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "segoe".into());
    }
    if let Some(bytes) = load("segoeuib.ttf") {
        fonts.font_data.insert("segoe_bold".into(), Arc::new(egui::FontData::from_owned(bytes)));
        bold_family.push("segoe_bold".into());
    }
    let mut italic_family: Vec<String> = Vec::new();
    if let Some(bytes) = load("segoeuii.ttf") {
        fonts.font_data.insert("segoe_italic".into(), Arc::new(egui::FontData::from_owned(bytes)));
        italic_family.push("segoe_italic".into());
    }
    if let Some(bytes) = load("seguisym.ttf") {
        fonts.font_data.insert("segoe_sym".into(), Arc::new(egui::FontData::from_owned(bytes)));
        fonts.families.entry(egui::FontFamily::Proportional).or_default().push("segoe_sym".into());
    }
    let prop = fonts.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or_default();
    for f in prop {
        if !bold_family.contains(&f) {
            bold_family.push(f.clone());
        }
        if !italic_family.contains(&f) {
            italic_family.push(f);
        }
    }
    fonts.families.insert(egui::FontFamily::Name("italic".into()), italic_family);
    fonts.families.insert(egui::FontFamily::Name("bold".into()), bold_family);
    ctx.set_fonts(fonts);
}

pub fn style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Light);
    ctx.style_mut_of(egui::Theme::Light, |s| {
        s.text_styles.insert(egui::TextStyle::Body, font(15.0));
        s.text_styles.insert(egui::TextStyle::Button, font(15.0));
        s.spacing.interact_size.y = 24.0;
        let v = &mut s.visuals;
        v.widgets.inactive.bg_fill = Color32::WHITE;
        v.widgets.inactive.weak_bg_fill = Color32::WHITE;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, Color32::from_gray(122));
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, Color32::BLACK);
        v.widgets.inactive.corner_radius = CornerRadius::ZERO;
        v.widgets.hovered.corner_radius = CornerRadius::ZERO;
        v.widgets.active.corner_radius = CornerRadius::ZERO;
        v.widgets.hovered.weak_bg_fill = Color32::WHITE;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(0x00, 0x78, 0xD7));
        v.extreme_bg_color = Color32::WHITE;
        v.selection.bg_fill = Color32::from_rgb(0x00, 0x78, 0xD7);
        v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    });
}
