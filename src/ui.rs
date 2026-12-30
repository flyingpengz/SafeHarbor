//! Drawing: the top bar, tabs, welcome page and the users / location page.
//! Positions assume an 800 x 516 window, top bar 85 high, tab bar 28 high.

use crate::app::{App, Modal, Screen, Tab, APP_NAME};
use crate::engine::{self, BackupIndex, Mode, Phase};
use crate::exports::{self, Browser};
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
        // Started with --job: start it now the window is up.
        if self.autostart {
            self.autostart = false;
            self.start_job(&ctx);
        }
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
        // Closing the window mid-copy would cut a file off half-way: ask to cancel first.
        if ctx.input(|i| i.viewport().close_requested()) && self.job_running() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.modal = Some(Modal::Message("A copy is still running. Click Cancel (or press Esc), wait for it to stop, then close SafeHarbor.".into()));
        }
        // After a restore with saved browser or email passwords: show how to use them (once per job).
        let passwords = self.job.as_ref().map(|j| {
            let p = j.progress.lock().unwrap();
            if p.phase == Phase::Done { p.passwords_dirs.clone() } else { Vec::new() }
        });
        if let Some(dirs) = passwords {
            if !dirs.is_empty() && !self.passwords_prompted && self.modal.is_none() {
                self.passwords_prompted = true;
                self.modal = Some(Modal::Passwords(dirs));
            }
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
        // GitHub, logs folder, preferences and about: flat white glyph buttons.
        for (i, which) in [0u8, 1, 3, 2].into_iter().enumerate() {
            let r = Rect::from_min_size(top.min + vec2(w - 142.0 + i as f32 * 34.0, 6.0), vec2(30.0, 30.0));
            let resp = ui.allocate_rect(r, Sense::click());
            if resp.hovered() {
                painter.rect_filled(r, CornerRadius::same(6), Color32::from_white_alpha(40));
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            match which {
                0 => {
                    if let Some(tex) = theme::github_texture(ui.ctx()) {
                        let [w, h] = tex.resolution();
                        let fit = Rect::from_center_size(r.center(), vec2(20.0, 20.0 * h as f32 / w.max(1) as f32));
                        painter.image(tex.id(), fit, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                    }
                }
                1 => theme::folder_glyph(&painter, r, Color32::WHITE),
                3 => theme::gear_glyph(&painter, r, Color32::WHITE),
                _ => theme::info_glyph(&painter, r, Color32::WHITE),
            }
            let resp = resp.on_hover_text(match which {
                0 => "SafeHarbor on GitHub",
                1 => "Open the logs folder",
                3 => "Logs, event log and email",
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
                    3 => {
                        self.prefs = crate::app::PrefsForm {
                            email_password: crate::creds::unprotect(&self.settings.email.password),
                            settings: Some(self.settings.clone()),
                            message: String::new(),
                        };
                        self.modal = Some(Modal::Preferences);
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
        let mut x = bar.left() + 4.0;
        for tab in Tab::ALL {
            if (tab == Tab::Public && self.public_hidden()) || (tab == Tab::Extra && self.extra_hidden()) {
                continue;
            }
            let galley = ui.painter().layout_no_wrap(tab.label().to_string(), font(17.0), Color32::WHITE);
            let r = Rect::from_min_size(pos2(x, bar.top() + 1.0), vec2(galley.size().x + 24.0, 26.0));
            let resp = ui.allocate_rect(r, Sense::click());
            let (bg, fg) = if tab == active {
                (CARD, INK)
            } else if resp.hovered() {
                (TAB_HOVER, Color32::WHITE)
            } else {
                (TAB_INACTIVE, TAB_INACTIVE_TEXT)
            };
            ui.painter().rect_filled(r, CornerRadius::same(13), bg);
            let f = if tab == active { theme::bold(17.0) } else { font(17.0) };
            ui.painter().text(r.center(), Align2::CENTER_CENTER, tab.label(), f, fg);
            if resp.hovered() && tab != active {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() {
                self.screen = Screen::Items(tab);
            }
            x = r.right() + 6.0;
        }
    }

    fn draw_welcome(&mut self, ui: &mut Ui, area: Rect) {
        let painter = ui.painter().clone();
        let cx = area.center().x;
        draw_watermark(&painter, area);
        painter.text(pos2(cx, area.top() + 48.0), Align2::CENTER_CENTER, "What do you want to do?", font(23.0), Color32::WHITE);
        // New version notice: a "Get SafeHarbor <version>" download link.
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
        let choices = [
            (Mode::Backup, 80.0, "Copy a user's files and settings to a drive or folder"),
            (Mode::Restore, 168.0, "Put a backup back onto this PC"),
            (Mode::Transfer, 256.0, "Move files and settings from one user to another"),
        ];
        for (mode, y, blurb) in choices {
            let r = Rect::from_min_size(pos2(cx - 215.0, area.top() + y), vec2(430.0, 78.0));
            let resp = ui.allocate_rect(r, Sense::click());
            painter.rect_filled(r, CornerRadius::same(12), if resp.hovered() { CARD_HOVER } else { CARD });
            if resp.hovered() {
                painter.rect_stroke(r, CornerRadius::same(12), Stroke::new(2.0, ACCENT), StrokeKind::Inside);
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            theme::mode_tile(&painter, Rect::from_min_size(r.min + vec2(12.0, 11.0), vec2(56.0, 56.0)), mode);
            painter.text(pos2(r.left() + 84.0, r.center().y - 11.0), Align2::LEFT_CENTER, mode.title(), theme::bold(19.0), INK);
            painter.text(pos2(r.left() + 84.0, r.center().y + 13.0), Align2::LEFT_CENTER, blurb, font(14.5), INK_MUTED);
            let chev = pos2(r.right() - 22.0, r.center().y);
            let cs = Stroke::new(2.5, if resp.hovered() { ACCENT } else { Color32::from_rgb(0xA8, 0xBC, 0xC5) });
            painter.line_segment([chev + vec2(-4.0, -7.0), chev + vec2(3.0, 0.0)], cs);
            painter.line_segment([chev + vec2(3.0, 0.0), chev + vec2(-4.0, 7.0)], cs);
            if resp.clicked() {
                self.set_mode(mode);
            }
        }
        // Administrator status at the bottom (only shown when rights are missing).
        if self.is_admin {
            return;
        }
        // Amber pill: not running as administrator.
        let text = "Not running as administrator. Click to restart as administrator.";
        let galley = painter.layout_no_wrap(text.to_string(), theme::bold(15.0), INK);
        let pill = Rect::from_center_size(pos2(cx, area.bottom() - 26.0), vec2(galley.size().x + 52.0, 32.0));
        if !self.is_admin {
            let resp = ui.allocate_rect(pill, Sense::click());
            let fill = if resp.hovered() { theme::lerp(AMBER, Color32::WHITE, 0.2) } else { AMBER };
            painter.rect_filled(pill, CornerRadius::same(16), fill);
            // Shield with "!".
            let sc = pos2(pill.left() + 20.0, pill.center().y);
            painter.add(egui::Shape::convex_polygon(
                vec![sc + vec2(-7.0, -8.0), sc + vec2(7.0, -8.0), sc + vec2(7.0, 1.0), sc + vec2(0.0, 9.0), sc + vec2(-7.0, 1.0)],
                INK,
                Stroke::NONE,
            ));
            painter.text(sc + vec2(0.0, -0.5), Align2::CENTER_CENTER, "!", theme::bold(12.0), AMBER);
            painter.galley(pos2(pill.left() + 36.0, pill.center().y - galley.size().y / 2.0), galley, INK);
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
                self.draw_users(ui, Rect::from_min_size(o + vec2(32.0, 104.0), vec2(panel_w, 186.0)));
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
        theme::panel(&painter, p.expand2(vec2(0.0, 2.0)));
        painter.text(p.min + vec2(8.0, 13.0), Align2::LEFT_CENTER, "Source drive:", font(17.0), INK);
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
        painter.text(p.min + vec2(wx, 13.0), Align2::LEFT_CENTER, "Or browse to a Windows folder:", font(17.0), INK);
        draw_windows_icon(&painter, Rect::from_min_size(p.min + vec2(wx, 28.0), vec2(26.0, 26.0)));
        let edit = Rect::from_min_size(p.min + vec2(wx + 32.0, 27.0), vec2(p.width() - wx - 40.0, 28.0));
        let mut shown = self.windows_dir.clone();
        ui.put(edit, TextEdit::singleline(&mut shown).font(font(16.0)).interactive(false).frame(white_frame()));
        if theme::folder_button(ui, Rect::from_min_size(pos2(edit.right() - 28.0, edit.top() + 2.0), vec2(26.0, 24.0))).clicked() {
            if let Some(dir) = rfd::FileDialog::new().set_title("Select a directory").pick_folder() {
                let s = dir.to_string_lossy().to_string();
                // The Windows folder's parent holds Users (a drive root, or Windows.old).
                let parent = Path::new(&s).parent().filter(|p| p.join("Users").is_dir()).map(|p| format!("{}\\", p.to_string_lossy().trim_end_matches('\\')));
                let root = parent.or_else(|| Path::new(&s).components().next().map(|c| format!("{}\\", c.as_os_str().to_string_lossy())));
                if let Some(root) = root {
                    self.source_drive = root;
                    self.refresh_profiles();
                    self.windows_dir = s;
                    self.reset_job_state();
                }
            }
        }
    }

    fn draw_users(&mut self, ui: &mut Ui, p: Rect) {
        let painter = ui.painter().clone();
        theme::panel(&painter, p);
        draw_user_icon(&painter, Rect::from_min_size(p.min + vec2(6.0, 4.0), vec2(26.0, 23.0)));
        painter.text(p.min + vec2(38.0, 16.0), Align2::LEFT_CENTER, "User profiles to back up:", font(17.0), INK);
        let list = Rect::from_min_size(p.min + vec2(6.0, 32.0), vec2(p.width() - 12.0, p.height() - 38.0));
        painter.rect_filled(list, egui::CornerRadius::same(5), Color32::WHITE);
        painter.rect_stroke(list, egui::CornerRadius::same(5), Stroke::new(1.0, CARD_BORDER), StrokeKind::Inside);
        let me = system::current_user();
        let same = self.source_is_running();
        let profiles = self.profiles.clone();
        let mut toggled: Option<usize> = None;
        let checked = self.user_checked.clone();
        ui.scope_builder(UiBuilder::new().max_rect(list.shrink(3.0)), |ui| {
            egui::ScrollArea::vertical().id_salt("users").auto_shrink([false, false]).show(ui, |ui| {
                if profiles.is_empty() {
                    ui.label(egui::RichText::new("No user profile found on this drive").color(Color32::GRAY));
                }
                for (i, name) in profiles.iter().enumerate() {
                    let (row, resp) = ui.allocate_exact_size(vec2(list.width() - 18.0, 26.0), Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_filled(row, egui::CornerRadius::same(4), ROW_HOVER);
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    theme::check_box(ui.painter(), Rect::from_min_size(row.min + vec2(4.0, 3.0), vec2(19.0, 20.0)), checked[i], true);
                    ui.painter().text(row.min + vec2(30.0, 13.0), Align2::LEFT_CENTER, name, font(16.0), INK);
                    if same && name.eq_ignore_ascii_case(&me) {
                        let w = ui.painter().layout_no_wrap(name.clone(), font(16.0), INK).size().x;
                        ui.painter().text(row.min + vec2(38.0 + w, 13.0), Align2::LEFT_CENTER, "signed in now", font(13.5), INK_MUTED);
                    }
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
        theme::panel(&painter, p);
        let label = if backup { "Save the backup in:" } else { "Backup folder:" };
        painter.text(p.min + vec2(8.0, 13.0), Align2::LEFT_CENTER, label, font(17.0), INK);
        let valid = if backup { !self.backup_location.trim().is_empty() && Path::new(self.backup_location.trim()).exists() } else { self.index.is_some() };
        let sc = p.min + vec2(16.0, 44.0);
        painter.circle_filled(sc, 11.0, if valid { ACCENT } else { ERR });
        if valid {
            let s = Stroke::new(2.6, Color32::WHITE);
            painter.line_segment([sc + vec2(-6.0, 0.5), sc + vec2(-1.5, 5.0)], s);
            painter.line_segment([sc + vec2(-1.5, 5.0), sc + vec2(6.5, -5.0)], s);
        } else {
            let s = Stroke::new(2.6, Color32::WHITE);
            painter.line_segment([sc + vec2(-4.0, -4.0), sc + vec2(4.0, 4.0)], s);
            painter.line_segment([sc + vec2(4.0, -4.0), sc + vec2(-4.0, 4.0)], s);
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
            theme::check_box(&painter, Rect::from_min_size(cb.min + vec2(0.0, 2.0), vec2(19.0, 20.0)), self.use_subfolder, true);
            painter.text(p.min + vec2(34.0, 77.0), Align2::LEFT_CENTER, "In a subfolder named", font(17.0), INK);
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
            painter.text(pos2(combo.right() + 4.0, p.top() + 77.0), Align2::LEFT_CENTER, "\\#PROFILENAME#", font(16.0), INK_MUTED);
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
            painter.text(p.min + vec2(300.0, 13.0), Align2::LEFT_CENTER, "No backup found in this folder", font(16.0), ERR);
        }
    }

    fn draw_links(&mut self, ui: &mut Ui, o: Pos2, panel_w: f32, bottom: f32) {
        let painter = ui.painter().clone();
        let p = Rect::from_min_size(o + vec2(32.0, 104.0), vec2(panel_w, 70.0));
        theme::panel(&painter, p);
        let half = panel_w / 2.0;
        let letter = |c: Pos2, l: &str| {
            painter.circle_filled(c, 10.5, STEP_BLUE);
            painter.text(c, Align2::CENTER_CENTER, l, theme::bold(13.0), Color32::WHITE);
        };
        letter(p.min + vec2(18.0, 18.0), "A");
        let src_title = if self.mode == Mode::Restore { "User in the backup:" } else { "Copy from user:" };
        painter.text(p.min + vec2(36.0, 18.0), Align2::LEFT_CENTER, src_title, font(17.0), INK);
        letter(p.min + vec2(half + 14.0, 18.0), "B");
        painter.text(p.min + vec2(half + 32.0, 18.0), Align2::LEFT_CENTER, if system::is_winpe() { "To user on drive:" } else { "To user on this PC:" }, font(17.0), INK);
        // Make a new account to restore / transfer into (needs administrator).
        let nu = Rect::from_min_size(pos2(p.right() - 126.0, p.top() + 4.0), vec2(114.0, 26.0));
        let pe = system::is_winpe();
        if pe {
            // On a rescue disk accounts can't be added to the Windows on the drive; pick that drive here.
            let mut target = self.system_drive.clone();
            let choices: Vec<String> = self.drives.iter().filter(|d| system::has_windows(d)).cloned().collect();
            ui.scope_builder(UiBuilder::new().max_rect(nu), |ui| {
                ComboBox::from_id_salt("target_drive").width(106.0).selected_text(target.clone()).show_ui(ui, |ui| {
                    for d in &choices {
                        ui.selectable_value(&mut target, d.clone(), drive_label(d, ""));
                    }
                });
            });
            if !target.eq_ignore_ascii_case(&self.system_drive) {
                self.set_target_drive(target);
            }
        } else {
            let resp = theme::button(ui, nu, "+ New user", 15.0, self.is_admin);
            let resp = if self.is_admin {
                resp.on_hover_text("Create a new account on this PC")
            } else {
                resp.on_hover_text("Restart SafeHarbor as administrator to add accounts")
            };
            if resp.clicked() {
                self.new_user = crate::app::NewUserForm::default();
                self.modal = Some(Modal::NewUser);
            }
        }
        let sources = self.link_sources();
        let targets = self.local_profiles.clone();
        if self.link_src >= sources.len() {
            self.link_src = 0;
        }
        if self.link_dst >= targets.len() {
            self.link_dst = 0;
        }
        let mut link_src = self.link_src;
        let mut link_dst = self.link_dst;
        ui.scope_builder(UiBuilder::new().max_rect(Rect::from_min_size(p.min + vec2(8.0, 34.0), vec2(half - 22.0, 29.0))), |ui| {
            let shown = sources.get(link_src).cloned().unwrap_or_default();
            ComboBox::from_id_salt("link_src").width(half - 30.0).selected_text(egui::RichText::new(shown).font(font(16.0))).show_ui(ui, |ui| {
                for (i, s) in sources.iter().enumerate() {
                    ui.selectable_value(&mut link_src, i, s);
                }
            });
        });
        let mut add_account = false;
        let mut refresh_targets = false;
        let can_add = self.is_admin && !pe;
        ui.scope_builder(UiBuilder::new().max_rect(Rect::from_min_size(p.min + vec2(half + 4.0, 34.0), vec2(half - 56.0, 29.0))), |ui| {
            let shown = targets.get(link_dst).cloned().unwrap_or_default();
            let combo = ComboBox::from_id_salt("link_dst").width(half - 64.0).selected_text(egui::RichText::new(shown).font(font(16.0))).show_ui(ui, |ui| {
                for (i, s) in targets.iter().enumerate() {
                    ui.selectable_value(&mut link_dst, i, s);
                }
                ui.separator();
                let item = ui.add_enabled(can_add, egui::Button::selectable(false, "Add a local user account..."));
                let item = if can_add { item } else { item.on_disabled_hover_text(if pe { "Accounts can only be added from the installed Windows" } else { "Restart SafeHarbor as administrator to add accounts" }) };
                if item.clicked() {
                    add_account = true;
                }
            });
            // Opening the list re-reads the accounts (one added in Settings, or by signing in once).
            if combo.response.clicked() {
                refresh_targets = true;
            }
        });
        if add_account {
            self.new_user = crate::app::NewUserForm::default();
            self.modal = Some(Modal::NewUser);
        }
        // Choosing a target user, or clicking "+", links the two accounts.
        let target_changed = link_dst != self.link_dst;
        self.link_src = link_src;
        self.link_dst = link_dst;
        let add = Rect::from_min_size(pos2(p.right() - 42.0, p.top() + 33.0), vec2(30.0, 30.0));
        let add_clicked = theme::plus_minus(ui, add, true, !sources.is_empty() && !targets.is_empty()).on_hover_text("Link these two users").clicked();
        if target_changed || add_clicked {
            if let (Some(s), Some(t)) = (sources.get(self.link_src), targets.get(self.link_dst)) {
                if !self.links.iter().any(|(a, b)| a == s && b == t) {
                    self.links.push((s.clone(), t.clone()));
                    self.reset_job_state();
                }
            }
        }
        // After the picks above are settled (the refresh keeps the same account picked).
        if refresh_targets {
            self.refresh_local_profiles();
        }

        // Summary of links: from y=180 down to just above the buttons.
        let sp = Rect::from_min_max(o + vec2(32.0, 180.0), pos2(o.x + 32.0 + panel_w, bottom - 8.0));
        theme::step_bubble(&painter, Rect::from_min_size(o + vec2(4.0, 180.0), vec2(25.0, 23.0)), 3);
        theme::panel(&painter, sp);
        let title = if self.mode == Mode::Restore { "What gets restored where:" } else { "What gets transferred where:" };
        painter.text(sp.min + vec2(8.0, 16.0), Align2::LEFT_CENTER, title, font(17.0), INK);
        painter.text(
            sp.min + vec2(8.0, 38.0),
            Align2::LEFT_CENTER,
            "Pick a user on each side and click +. Select a line and click \u{2212} (or press Delete) to remove it.",
            font(14.0),
            INK_MUTED,
        );
        let list = Rect::from_min_max(sp.min + vec2(8.0, 52.0), pos2(sp.right() - 50.0, sp.bottom() - 8.0));
        let rows: Vec<String> = self.links.iter().map(|(s, t)| format!("{}  \u{2192}  {}", s, t)).collect();
        let mut sel = self.selected_link;
        draw_string_list(ui, list, &rows, &mut sel, "links");
        self.selected_link = sel;
        // Delete removes the selected line, unless the key is meant for a text box or an open box.
        let del_key = self.modal.is_none() && !ui.ctx().egui_wants_keyboard_input() && ui.input(|i| i.key_pressed(egui::Key::Delete));
        let rm = Rect::from_min_size(pos2(list.right() + 9.0, list.top() + 2.0), vec2(30.0, 30.0));
        let rm_clicked = theme::plus_minus(ui, rm, false, self.selected_link.is_some()).on_hover_text("Remove the selected line").clicked();
        if (rm_clicked || del_key) && self.selected_link.is_some() {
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
        // Buttons of the admin and passwords boxes.
        let mut admin_yes = false;
        let mut open_folder: Option<PathBuf> = None;
        let mut open_browser: Option<Browser> = None;
        let mut export_open: Option<usize> = None;
        let mut export_pick: Option<usize> = None;
        let mut export_undo: Option<usize> = None;
        let mut export_start = false;
        let mut delete_dirs: Option<Vec<PathBuf>> = None;
        let mut form = self.new_user.clone();
        let mut create_user = false;
        let mut sched = self.schedule.clone();
        let mut sched_create = false;
        let mut sched_script = false;
        let mut prefs = self.prefs.clone();
        let mut prefs_save = false;
        let mut prefs_test = false;
        let is_admin = self.is_admin;
        let mut close_and_run = false;
        let mut run_anyway = false;
        let own_buttons = matches!(modal, Modal::AdminPrompt | Modal::Passwords(_) | Modal::NewUser | Modal::Schedule | Modal::Preferences | Modal::ClosePrograms(_) | Modal::ExportPasswords(_));
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18)).corner_radius(CornerRadius::same(10));
        egui::Modal::new(egui::Id::unique("message")).frame(frame).show(ctx, |ui| {
            ui.set_width(if own_buttons { 520.0 } else { 460.0 });
            match modal {
                Modal::Message(m) => {
                    ui.label(egui::RichText::new(m).font(font(17.0)));
                }
                Modal::NewUser => {
                    ui.label(egui::RichText::new("Add a user account to this PC").font(theme::bold(19.0)));
                    ui.add_space(8.0);
                    let field = |ui: &mut Ui, label: &str, value: &mut String, password: bool| {
                        ui.label(egui::RichText::new(label).font(font(15.0)));
                        ui.add(TextEdit::singleline(value).font(font(16.0)).password(password).desired_width(f32::INFINITY));
                        ui.add_space(4.0);
                    };
                    field(ui, "User name", &mut form.name, false);
                    field(ui, "Password (optional)", &mut form.password, true);
                    if !form.password.is_empty() {
                        field(ui, "Type the password again", &mut form.password2, true);
                    }
                    ui.checkbox(&mut form.admin, egui::RichText::new("Administrator (can install programs and change settings)").font(font(15.0)));
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("This makes a local account. The customer can link it to a Microsoft account later in Settings.").font(font(13.5)).color(INK_MUTED));
                    if !form.error.is_empty() {
                        ui.add_space(4.0);
                        ui.label(egui::RichText::new(&form.error).font(font(14.5)).color(ERR));
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new(egui::RichText::new("  Cancel  ").font(font(16.0)))).clicked() {
                            close = true;
                        }
                        ui.add_space(6.0);
                        let go = egui::Button::new(egui::RichText::new("  Create account  ").font(theme::bold(16.0)).color(Color32::WHITE)).fill(ACCENT);
                        if ui.add(go).clicked() {
                            create_user = true;
                        }
                    });
                }
                Modal::ClosePrograms(c) => {
                    let what = if c.spec.mode == Mode::Transfer { "transfer" } else { "restore" };
                    if c.open.is_empty() {
                        ui.label(egui::RichText::new(format!("Ready to start the {what}")).font(theme::bold(19.0)));
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new("The programs that were using the files are closed now.").font(font(15.5)));
                    } else {
                        ui.label(egui::RichText::new(format!("Close these programs before the {what}")).font(theme::bold(19.0)));
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new("They're using files that will be replaced. While they're open, those files can't be copied.").font(font(15.5)));
                        ui.add_space(6.0);
                        egui::ScrollArea::vertical().max_height(230.0).show(ui, |ui| {
                            for p in &c.open {
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(format!("  \u{2022}  {}", p.name)).font(theme::bold(16.0)));
                                    if !p.window {
                                        ui.label(egui::RichText::new("running in the background").font(font(14.0)).color(INK_MUTED));
                                    }
                                });
                            }
                        });
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new("Save any open work first: force closing doesn't save it.").font(font(15.0)).color(WARN));
                        if !c.stuck.is_empty() {
                            ui.add_space(4.0);
                            let help = if is_admin { "Close it by hand, or start without closing." } else { "Close it by hand, or restart SafeHarbor as administrator." };
                            ui.label(egui::RichText::new(format!("Couldn't close {}. {help}", crate::programs::names(&c.stuck))).font(font(14.5)).color(ERR));
                        }
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new(egui::RichText::new("  Cancel  ").font(font(16.0)))).clicked() {
                            close = true;
                        }
                        if !c.open.is_empty() {
                            ui.add_space(6.0);
                            let r = ui.add(egui::Button::new(egui::RichText::new("  Start without closing  ").font(font(16.0))));
                            run_anyway = r.on_hover_text("Files these programs are using won't be replaced").clicked();
                        }
                        ui.add_space(6.0);
                        let text = if c.open.is_empty() { "  Start  " } else { "  Force close and start  " };
                        close_and_run = ui.add(egui::Button::new(egui::RichText::new(text).font(theme::bold(16.0)).color(Color32::WHITE)).fill(ACCENT)).clicked();
                    });
                }
                Modal::ExportPasswords(e) => {
                    ui.label(egui::RichText::new("Export your browser passwords").font(theme::bold(19.0)));
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("Chrome and Edge only give their passwords to you, so export them from each profile you want in the backup.").font(font(15.0)));
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                        for (i, row) in e.rows.iter().enumerate() {
                            let waiting = e.waiting.is_some_and(|(w, _)| w == i);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(egui::RichText::new(format!("{} ({})", row.profile.browser.name(), row.profile.name)).font(theme::bold(15.5)));
                                match &row.export {
                                    Some(x) => {
                                        ui.label(egui::RichText::new(format!("{} password{} ready", x.count, if x.count == 1 { "" } else { "s" })).font(font(14.5)).color(ACCENT));
                                        if ui.button(egui::RichText::new("Undo").font(font(14.5))).on_hover_text("Leave this file out of the backup, and don't delete it").clicked() {
                                            export_undo = Some(i);
                                        }
                                    }
                                    None => {
                                        let text = if waiting { "Open again" } else { "Open browser" };
                                        if ui.button(egui::RichText::new(text).font(font(14.5))).clicked() {
                                            export_open = Some(i);
                                        }
                                        if ui.button(egui::RichText::new("Choose file...").font(font(14.5))).on_hover_text("If you already exported them, or saved the file somewhere else").clicked() {
                                            export_pick = Some(i);
                                        }
                                    }
                                }
                            });
                            if let Some(x) = &row.export {
                                ui.label(egui::RichText::new(format!("{}", x.original.display())).font(font(13.5)).color(INK_MUTED));
                                if x.in_onedrive() {
                                    ui.label(egui::RichText::new("This is a OneDrive folder. Once the file is deleted, empty OneDrive's recycle bin too.").font(font(14.0)).color(WARN));
                                }
                            } else if waiting {
                                let steps = format!(
                                    "1. Paste into the address bar and press Enter (SafeHarbor copied {}).\n2. {}\n3. Confirm with your Windows PIN or password, and save the file in Downloads.\nSafeHarbor finds it by itself.",
                                    row.profile.browser.page(),
                                    row.profile.browser.export_steps()
                                );
                                ui.label(egui::RichText::new(steps).font(font(14.5)));
                            }
                            ui.add_space(6.0);
                        }
                    });
                    if !e.error.is_empty() {
                        ui.label(egui::RichText::new(&e.error).font(font(14.5)).color(ERR));
                    }
                    ui.label(egui::RichText::new("The passwords are kept in the backup in plain text: anyone who can open it can read them. SafeHarbor deletes the exported files once the backup has them.").font(font(14.5)).color(WARN));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new(egui::RichText::new("  Cancel  ").font(font(16.0)))).clicked() {
                            close = true;
                        }
                        ui.add_space(6.0);
                        let text = match e.rows.iter().filter(|r| r.export.is_some()).count() {
                            0 => "  Back up without them  ",
                            n if n < e.rows.len() => "  Back up without the rest  ",
                            _ => "  Start the backup  ",
                        };
                        export_start = ui.add(egui::Button::new(egui::RichText::new(text).font(theme::bold(16.0)).color(Color32::WHITE)).fill(ACCENT)).clicked();
                    });
                }
                Modal::AdminPrompt => {
                    ui.label(egui::RichText::new("SafeHarbor isn't running as administrator").font(theme::bold(19.0)));
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new("Without administrator rights:").font(font(15.5)));
                    for line in [
                        "Other users' files can't be backed up or restored (Windows blocks their folders)",
                        "Files that Windows or other programs have locked may be skipped",
                        "Printers (drivers & settings) can't be saved or put back",
                        "Wi-Fi networks are restored for you only, not every account on the PC",
                    ] {
                        ui.label(egui::RichText::new(format!("  \u{2022}  {line}")).font(font(15.0)));
                    }
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new("Restart SafeHarbor as administrator?").font(theme::bold(16.0)));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new(egui::RichText::new("   No   ").font(font(16.0)))).clicked() {
                            close = true;
                        }
                        ui.add_space(6.0);
                        let yes = egui::Button::new(egui::RichText::new("   Yes   ").font(theme::bold(16.0)).color(Color32::WHITE)).fill(ACCENT);
                        if ui.add(yes).clicked() {
                            admin_yes = true;
                        }
                    });
                }
                Modal::Passwords(dirs) => {
                    let files: Vec<String> = dirs
                        .iter()
                        .flat_map(|dir| {
                            std::fs::read_dir(dir)
                                .map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.to_lowercase().ends_with(".csv")).collect::<Vec<_>>())
                                .unwrap_or_default()
                        })
                        .collect();
                    let has = |prefix: &str| files.iter().any(|f| f.to_lowercase().starts_with(prefix));
                    ui.label(egui::RichText::new("Import the saved passwords").font(theme::bold(19.0)));
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("Browsers don't let other programs add passwords, so import each file in its browser:").font(font(15.0)));
                    ui.add_space(4.0);
                    for f in &files {
                        ui.label(egui::RichText::new(format!("  \u{2022}  {f}")).font(font(14.5)));
                    }
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new("Chrome and Edge: the buttons below open the browser and copy the address of its password page. Paste it in the address bar and press Enter. In Chrome, click Select file next to Import passwords. In Edge, choose to import from a passwords CSV file. Firefox: Passwords, the \u{22EF} menu, Import from a File. Brave and Vivaldi: Settings, Passwords, Import. Email passwords (Outlook, Thunderbird) are for typing in when the account asks.").font(font(14.5)));
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("The files hold passwords in plain text: delete them once you've imported them.").font(font(14.5)).color(WARN));
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui.button(egui::RichText::new("Open the folder").font(font(15.0))).clicked() {
                            open_folder = dirs.first().cloned();
                        }
                        if has("chrome") && ui.button(egui::RichText::new("Open Chrome").font(font(15.0))).on_hover_text("Copies the address to paste").clicked() {
                            open_browser = Some(Browser::Chrome);
                        }
                        if has("edge") && ui.button(egui::RichText::new("Open Edge").font(font(15.0))).on_hover_text("Copies the address to paste").clicked() {
                            open_browser = Some(Browser::Edge);
                        }
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let del = egui::Button::new(egui::RichText::new(" I've imported them: delete the files ").font(font(15.0)).color(Color32::WHITE)).fill(ERR);
                        if ui.add(del).clicked() {
                            delete_dirs = Some(dirs.clone());
                        }
                        ui.add_space(6.0);
                        if ui.button(egui::RichText::new("  Close  ").font(font(15.0))).clicked() {
                            close = true;
                        }
                    });
                }
                Modal::Schedule => {
                    ui.label(egui::RichText::new("Schedule this backup").font(theme::bold(19.0)));
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("SafeHarbor saves these choices and Windows runs the backup on its own, with no window. New files are picked up each time.").font(font(14.5)).color(INK_MUTED));
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new("Name").font(font(15.0)));
                    ui.add(TextEdit::singleline(&mut sched.name).font(font(16.0)).desired_width(f32::INFINITY));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Run").font(font(15.0)));
                        ComboBox::from_id_salt("sched_when").width(160.0).selected_text(egui::RichText::new(sched.when.label()).font(font(15.0))).show_ui(ui, |ui| {
                            for w in system::When::ALL {
                                ui.selectable_value(&mut sched.when, w, w.label());
                            }
                        });
                        if sched.when == system::When::Weekly {
                            ui.label(egui::RichText::new("on").font(font(15.0)));
                            ComboBox::from_id_salt("sched_day").width(120.0).selected_text(egui::RichText::new(system::WEEKDAYS[sched.weekday.min(6)]).font(font(15.0))).show_ui(ui, |ui| {
                                for (i, d) in system::WEEKDAYS.iter().enumerate() {
                                    ui.selectable_value(&mut sched.weekday, i, *d);
                                }
                            });
                        }
                        if sched.when == system::When::Once {
                            ui.label(egui::RichText::new("on").font(font(15.0)));
                            ui.add(TextEdit::singleline(&mut sched.date).font(font(15.0)).desired_width(100.0).hint_text("YYYY-MM-DD"));
                        }
                        if sched.when != system::When::AtSignIn {
                            ui.label(egui::RichText::new("at").font(font(15.0)));
                            ui.add(TextEdit::singleline(&mut sched.time).font(font(15.0)).desired_width(56.0).hint_text("22:00"));
                        }
                    });
                    ui.add_space(6.0);
                    ui.checkbox(&mut sched.signed_out, egui::RichText::new("Run when I'm signed out too (needs my Windows password)").font(font(15.0)));
                    if sched.signed_out {
                        ui.add(TextEdit::singleline(&mut sched.password).font(font(15.0)).password(true).desired_width(f32::INFINITY).hint_text("Windows password (not saved by SafeHarbor)"));
                    }
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("Email and event log reports follow the settings under the gear button. If a file already exists, it's overwritten (\"Ask\" can't be answered when nobody is there).").font(font(13.5)).color(INK_MUTED));
                    if !is_admin {
                        ui.add_space(4.0);
                        ui.label(egui::RichText::new("Creating the task needs SafeHarbor running as administrator. You can still save a script.").font(font(14.5)).color(WARN));
                    }
                    if !sched.error.is_empty() {
                        ui.add_space(4.0);
                        ui.label(egui::RichText::new(&sched.error).font(font(14.5)).color(ERR));
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new(egui::RichText::new("  Cancel  ").font(font(16.0)))).clicked() {
                            close = true;
                        }
                        ui.add_space(6.0);
                        if ui.add(egui::Button::new(egui::RichText::new("  Save as a script...  ").font(font(16.0)))).clicked() {
                            sched_script = true;
                        }
                        ui.add_space(6.0);
                        let go = egui::Button::new(egui::RichText::new("  Create scheduled task  ").font(theme::bold(16.0)).color(Color32::WHITE)).fill(ACCENT);
                        if ui.add_enabled(is_admin, go).clicked() {
                            sched_create = true;
                        }
                    });
                }
                Modal::Preferences => {
                    if let Some(st) = prefs.settings.as_mut() {
                        ui.label(egui::RichText::new("Logs and reports").font(theme::bold(19.0)));
                        ui.add_space(6.0);
                        ComboBox::from_id_salt("keep_logs").width(380.0).selected_text(egui::RichText::new(st.keep_logs.label()).font(font(15.0))).show_ui(ui, |ui| {
                            for k in crate::settings::LogKeep::ALL {
                                ui.selectable_value(&mut st.keep_logs, k, k.label());
                            }
                        });
                        ui.checkbox(&mut st.desktop_logs, egui::RichText::new("Restore and transfer: also put the log on my desktop").font(font(15.0)));
                        ui.checkbox(&mut st.event_log, egui::RichText::new("Write to the Windows event log (Application, source SafeHarbor) for RMM tools").font(font(15.0)));
                        ui.add_space(10.0);
                        ui.label(egui::RichText::new("Email").font(theme::bold(17.0)));
                        ComboBox::from_id_salt("email_when").width(380.0).selected_text(egui::RichText::new(st.email.when.label()).font(font(15.0))).show_ui(ui, |ui| {
                            for w in crate::settings::EmailWhen::ALL {
                                ui.selectable_value(&mut st.email.when, w, w.label());
                            }
                        });
                        if st.email.when != crate::settings::EmailWhen::Never {
                            egui::Grid::new("email_grid").num_columns(2).spacing(vec2(8.0, 6.0)).show(ui, |ui| {
                                let row = |ui: &mut Ui, label: &str, value: &mut String, hint: &str, pw: bool| {
                                    ui.label(egui::RichText::new(label).font(font(15.0)));
                                    ui.add(TextEdit::singleline(value).font(font(15.0)).desired_width(300.0).hint_text(hint).password(pw));
                                    ui.end_row();
                                };
                                row(ui, "SMTP server", &mut st.email.server, "smtp.example.com", false);
                                ui.label(egui::RichText::new("Port").font(font(15.0)));
                                ui.horizontal(|ui| {
                                    ui.add(egui::DragValue::new(&mut st.email.port).range(1..=65535));
                                    ui.checkbox(&mut st.email.tls, egui::RichText::new("Secure connection (STARTTLS)").font(font(15.0)));
                                });
                                ui.end_row();
                                row(ui, "User name", &mut st.email.user, "often the email address", false);
                                row(ui, "Password", &mut prefs.email_password, "saved encrypted for this Windows account", true);
                                row(ui, "From", &mut st.email.from, "safeharbor@example.com", false);
                                row(ui, "To", &mut st.email.to, "you@example.com (separate several with ;)", false);
                            });
                            ui.label(egui::RichText::new("Use port 587 (or 25) with STARTTLS; port 465 isn't supported. Gmail and Microsoft 365 need an app password.").font(font(13.5)).color(INK_MUTED));
                        }
                        if !prefs.message.is_empty() {
                            ui.add_space(4.0);
                            let color = if prefs.message.starts_with("Test email sent") { OK } else { ERR };
                            ui.label(egui::RichText::new(&prefs.message).font(font(14.5)).color(color));
                        }
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            if ui.add(egui::Button::new(egui::RichText::new("  Cancel  ").font(font(16.0)))).clicked() {
                                close = true;
                            }
                            ui.add_space(6.0);
                            if st.email.when != crate::settings::EmailWhen::Never && ui.add(egui::Button::new(egui::RichText::new("  Send a test email  ").font(font(16.0)))).clicked() {
                                prefs_test = true;
                            }
                            ui.add_space(6.0);
                            let go = egui::Button::new(egui::RichText::new("  Save  ").font(theme::bold(16.0)).color(Color32::WHITE)).fill(ACCENT);
                            if ui.add(go).clicked() {
                                prefs_save = true;
                            }
                        });
                    }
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
            if !own_buttons {
                ui.add_space(10.0);
                if !busy && ui.button(egui::RichText::new("   OK   ").font(font(16.0))).clicked() {
                    close = true;
                }
            }
        });
        if form.password.is_empty() {
            form.password2.clear();
        }
        self.new_user = form;
        self.schedule = sched;
        self.prefs = prefs;
        if prefs_test || prefs_save {
            if let Some(st) = self.prefs.settings.as_mut() {
                st.email.password = crate::creds::protect(&self.prefs.email_password);
            }
        }
        if prefs_test {
            ctx.set_cursor_icon(egui::CursorIcon::Wait);
            if let Some(st) = &self.prefs.settings {
                let body = format!("<p>This is a test email from SafeHarbor on {}. Email reports are working.</p>", system::computer_name());
                self.prefs.message = match system::send_mail(&st.email, "SafeHarbor test email", &body) {
                    Ok(()) => format!("Test email sent to {}.", st.email.to.trim()),
                    Err(e) => format!("The test email wasn't sent: {e}"),
                };
            }
            return;
        }
        if prefs_save {
            if let Some(st) = self.prefs.settings.take() {
                self.settings.keep_logs = st.keep_logs;
                self.settings.desktop_logs = st.desktop_logs;
                self.settings.event_log = st.event_log;
                self.settings.email = st.email;
                self.settings.save();
            }
            self.modal = None;
            return;
        }
        if sched_create {
            ctx.set_cursor_icon(egui::CursorIcon::Wait);
            match self.schedule_job() {
                Ok(text) => {
                    self.schedule.password.clear();
                    self.schedule.error.clear();
                    self.modal = Some(Modal::Message(text));
                }
                Err(e) => self.schedule.error = e,
            }
            return;
        }
        if sched_script {
            match crate::jobs::valid_job_name(&self.schedule.name) {
                Err(e) => self.schedule.error = e,
                Ok(name) => {
                    if let Some(path) = rfd::FileDialog::new().set_title("Save the backup script").set_file_name(format!("{name}.cmd")).add_filter("Batch file", &["cmd"]).save_file() {
                        match self.save_job_script(&name, &path) {
                            Ok(()) => {
                                self.schedule.error.clear();
                                self.modal = Some(Modal::Message(format!(
                                    "Saved \"{}\". Run it as administrator to back up with these choices (no window opens).",
                                    path.display()
                                )));
                            }
                            Err(e) => self.schedule.error = e,
                        }
                    }
                }
            }
            return;
        }
        // Enter in the new-account box creates it (instead of closing the box).
        let is_new_user = matches!(self.modal, Some(Modal::NewUser));
        let is_form = matches!(self.modal, Some(Modal::NewUser | Modal::Schedule | Modal::Preferences | Modal::ClosePrograms(_) | Modal::ExportPasswords(_)));
        if is_new_user && ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
            create_user = true;
        }
        if create_user {
            ctx.set_cursor_icon(egui::CursorIcon::Wait);
            self.create_new_user();
            return;
        }
        if admin_yes {
            if system::relaunch_as_admin() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            close = true;
        }
        if let Some(Modal::ClosePrograms(c)) = &mut self.modal {
            if close_and_run {
                c.stuck = crate::programs::close(&c.spec.in_use);
                c.open = c.stuck.clone();
                c.checked = std::time::Instant::now();
                c.spec.close_programs = c.open.is_empty();
            } else if c.checked.elapsed() > std::time::Duration::from_secs(1) {
                // The person may be closing them by hand.
                c.open = crate::programs::find(&c.spec.in_use);
                c.checked = std::time::Instant::now();
            }
            if run_anyway || c.spec.close_programs {
                if let Some(Modal::ClosePrograms(c)) = self.modal.take() {
                    self.run_job(c.spec, c.retry, ctx);
                }
                return;
            }
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
        if let Some(d) = open_folder {
            system::open_path(&d);
        }
        if let Some(b) = open_browser {
            ctx.copy_text(b.import_page().to_string());
            system::open_browser(b.program(), None);
        }
        if let Some(Modal::ExportPasswords(e)) = &mut self.modal {
            if let Some(i) = export_open {
                let p = &e.rows[i].profile;
                ctx.copy_text(p.browser.page().to_string());
                system::open_browser(p.browser.program(), Some(&p.dir));
                e.waiting = Some((i, std::time::SystemTime::now()));
                e.error.clear();
            }
            if let Some(i) = export_undo {
                e.rows[i].export = None;
            }
            if let Some(i) = export_pick {
                if let Some(path) = rfd::FileDialog::new().set_title("Pick the exported passwords").add_filter("CSV file", &["csv"]).pick_file() {
                    match exports::read(&path, &e.rows[i].profile) {
                        Ok(export) => e.add(i, export),
                        Err(why) => e.error = why,
                    }
                }
            }
            if let Some((i, since)) = e.waiting {
                if e.checked.elapsed() > std::time::Duration::from_secs(1) {
                    e.checked = std::time::Instant::now();
                    if let Some(export) = exports::find(&exports::usual_folders(), since, &e.rows[i].profile) {
                        e.add(i, export);
                    }
                }
                ctx.request_repaint_after(std::time::Duration::from_secs(1));
            }
            if export_start {
                if let Some(Modal::ExportPasswords(e)) = self.modal.take() {
                    self.close_programs_then_run(e.into_spec(), false, ctx);
                }
                return;
            }
            if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                // The exported files stay where they are, in plain text.
                let left: Vec<String> = e.rows.iter().filter_map(|r| r.export.as_ref()).map(|x| format!("\"{}\"", x.original.display())).collect();
                if !left.is_empty() {
                    self.modal = Some(Modal::Message(format!("The backup didn't start. The passwords you exported are still in {}, in plain text. Delete them if you don't need them.", left.join(" and "))));
                    return;
                }
            }
        }
        if let Some(dirs) = delete_dirs {
            let problems: Vec<String> = dirs.iter().filter_map(|d| std::fs::remove_dir_all(d).err().map(|e| format!("\"{}\" ({})", d.display(), e))).collect();
            let text = if problems.is_empty() { "The password files were deleted.".to_string() } else { format!("Couldn't delete {}. Delete it by hand.", problems.join(", ")) };
            self.modal = Some(Modal::Message(text));
            return;
        }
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
        if !busy && (close || ctx.input(|i| i.key_pressed(egui::Key::Escape) || (!is_form && i.key_pressed(egui::Key::Enter)))) {
            if matches!(self.modal, Some(Modal::Schedule)) {
                self.schedule.password.clear();
            }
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

/// White, borderless text box frame for the flat path edits.
pub fn white_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(Color32::WHITE)
        .stroke(Stroke::new(1.0, CARD_BORDER))
        .corner_radius(CornerRadius::same(5))
        .inner_margin(egui::Margin { left: 6, right: 32, top: 4, bottom: 4 })
}

pub fn draw_string_list(ui: &mut Ui, rect: Rect, items: &[String], selected: &mut Option<usize>, id: &str) {
    ui.painter().rect_filled(rect, CornerRadius::same(5), Color32::WHITE);
    ui.painter().rect_stroke(rect, CornerRadius::same(5), Stroke::new(1.0, CARD_BORDER), StrokeKind::Inside);
    ui.scope_builder(UiBuilder::new().max_rect(rect.shrink(2.0)), |ui| {
        egui::ScrollArea::vertical().id_salt(id.to_string()).auto_shrink([false, false]).show(ui, |ui| {
            for (i, s) in items.iter().enumerate() {
                let (row, resp) = ui.allocate_exact_size(vec2(rect.width() - 18.0, 21.0), Sense::click());
                let sel = *selected == Some(i);
                if sel {
                    ui.painter().rect_filled(row, CornerRadius::same(4), ACCENT_DARK);
                } else if resp.hovered() {
                    ui.painter().rect_filled(row, CornerRadius::same(4), ROW_HOVER);
                }
                ui.painter().text(row.min + vec2(4.0, 10.5), Align2::LEFT_CENTER, s, font(15.0), if sel { Color32::WHITE } else { INK });
                if resp.clicked() {
                    *selected = Some(i);
                }
            }
        });
    });
}

fn drive_label(d: &str, _system: &str) -> String {
    if d.to_lowercase().ends_with("windows.old\\") {
        format!("{}  (the previous Windows)", d)
    } else {
        d.to_string()
    }
}

fn backup_label(p: &Path) -> String {
    match BackupIndex::load(&engine::index_file(p)) {
        Some(i) => format!("{} - {} ({})", i.computer, i.date, p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()),
        None => p.display().to_string(),
    }
}

/// Faint SafeHarbor sailboat watermark behind the first pages.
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

/// Use Segoe UI when Windows has it.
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
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(0xB5, 0xC7, 0xCF));
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, INK);
        v.widgets.inactive.corner_radius = CornerRadius::same(5);
        v.widgets.hovered.corner_radius = CornerRadius::same(5);
        v.widgets.active.corner_radius = CornerRadius::same(5);
        v.widgets.open.corner_radius = CornerRadius::same(5);
        v.widgets.hovered.weak_bg_fill = Color32::WHITE;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, INK);
        v.window_corner_radius = CornerRadius::same(10);
        v.menu_corner_radius = CornerRadius::same(6);
        v.extreme_bg_color = Color32::WHITE;
        v.selection.bg_fill = ACCENT;
        v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    });
}
