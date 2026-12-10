//! Drawing: item cards (User's data, Public data), extras, exclusions, summary and progress pages.

use crate::app::{App, Modal, Screen, Tab};
use crate::engine::{AfterJob, Answer, Level, Mode, OnExists, Phase, Prompt};
use crate::items::{Category, ItemDef, Kind, Scope, CATALOG};
use crate::system;
use crate::theme::{self, *};
use crate::ui::draw_string_list;
use egui::{pos2, vec2, Align2, Color32, ComboBox, Rect, Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder};

const CARD_W: f32 = 386.0;
const CARD_H: f32 = 74.0;
const CARD_STEP_Y: f32 = 78.0;

type Row = (Option<(&'static str, [u8; 3])>, String, bool);

impl App {
    fn nav_buttons(&mut self, ui: &mut Ui, area: Rect, prev: Screen, next: Option<Screen>) {
        let bottom = area.bottom() - 37.0;
        if theme::button(ui, Rect::from_min_size(pos2(area.left() + 4.0, bottom), vec2(165.0, 32.0)), "Previous", 19.0, true).clicked() {
            self.screen = prev;
        }
        if theme::button_primary(ui, Rect::from_min_size(pos2(area.right() - 168.0, bottom), vec2(165.0, 32.0)), "Next", 19.0, true).clicked() {
            match next {
                Some(s) => self.screen = s,
                None => self.go_launch(),
            }
        }
    }

    fn visible_items(&self, scope: Scope) -> Vec<&'static ItemDef> {
        CATALOG
            .iter()
            .filter(|i| i.scope == scope)
            .filter(|i| !(matches!(i.kind, Kind::Report(_) | Kind::Generated(_)) && self.mode != Mode::Backup))
            .collect()
    }

    fn select_all_row(&mut self, ui: &mut Ui, area: Rect, scope: Scope) {
        let painter = ui.painter().clone();
        let user = if scope == Scope::User { self.source_users().get(self.viewing).cloned().unwrap_or_default() } else { String::new() };
        let mut found = Vec::new();
        for i in self.visible_items(scope) {
            if self.item_found(&user, i) {
                found.push(i);
            }
        }
        let all = !found.is_empty() && found.iter().all(|i| self.is_checked(i.id));
        let r = Rect::from_min_size(pos2(area.center().x - 100.0, area.bottom() - 34.0), vec2(200.0, 25.0));
        let resp = ui.allocate_rect(r, Sense::click());
        theme::check_box(&painter, Rect::from_min_size(r.min + vec2(0.0, 2.0), vec2(20.0, 21.0)), all, true);
        painter.text(r.min + vec2(23.0, 12.0), Align2::LEFT_CENTER, "Select all / Select none", font(18.0), SOFT_WHITE);
        if resp.clicked() {
            for i in found {
                self.checked.insert(i.id, !all);
            }
        }
    }

    pub fn draw_user_items(&mut self, ui: &mut Ui, area: Rect) {
        if !self.checks_ready {
            self.init_checks();
        }
        let painter = ui.painter().clone();
        let users = self.source_users();
        if self.viewing >= users.len() {
            self.viewing = 0;
        }
        let user = users.get(self.viewing).cloned().unwrap_or_default();
        let lr = painter.text(pos2(area.center().x - 253.0, area.top() + 16.0), Align2::LEFT_CENTER, "Showing items for :", font(19.0), Color32::WHITE);
        let combo = Rect::from_min_size(pos2(lr.right() + 6.0, area.top() + 3.0), vec2(178.0, 29.0));
        let mut viewing = self.viewing;
        ui.scope_builder(UiBuilder::new().max_rect(combo), |ui| {
            ComboBox::from_id_salt("viewing").width(170.0).selected_text(egui::RichText::new(user.clone()).font(font(16.0))).show_ui(ui, |ui| {
                for (i, u) in users.iter().enumerate() {
                    ui.selectable_value(&mut viewing, i, u);
                }
            });
        });
        self.viewing = viewing;
        if self.mode != Mode::Backup {
            let targets: Vec<String> = self.links.iter().filter(|(s, _)| *s == user).map(|(_, t)| t.clone()).collect();
            painter.text(pos2(combo.right() + 10.0, area.top() + 16.0), Align2::LEFT_CENTER, format!("=>  {}", targets.join(", ")), font(17.0), Color32::WHITE);
        }
        let scroll = Rect::from_min_max(pos2(area.left(), area.top() + 35.0), pos2(area.right(), area.bottom() - 43.0));
        let sections: Vec<(Category, Vec<&'static ItemDef>)> = Category::USER_ORDER.iter().map(|c| (*c, CATALOG.iter().filter(|i| i.category == *c).collect())).collect();
        self.draw_cards(ui, scroll, &user, &sections, "user_scroll");
        self.select_all_row(ui, area, Scope::User);
        let next = self.next_tab(Tab::User);
        self.nav_buttons(ui, area, Screen::Settings, next);
    }

    pub fn draw_public_items(&mut self, ui: &mut Ui, area: Rect) {
        if !self.checks_ready {
            self.init_checks();
        }
        let scroll = Rect::from_min_max(pos2(area.left(), area.top() + 3.0), pos2(area.right(), area.bottom() - 43.0));
        let list = self.visible_items(Scope::Public);
        self.draw_cards(ui, scroll, "", &[(Category::Public, list)], "public_scroll");
        self.select_all_row(ui, area, Scope::Public);
        let next = self.next_tab(Tab::Public);
        self.nav_buttons(ui, area, Screen::Items(Tab::User), next);
    }

    fn draw_cards(&mut self, ui: &mut Ui, scroll: Rect, user: &str, sections: &[(Category, Vec<&'static ItemDef>)], id: &str) {
        let width = scroll.width();
        let cols = if width >= 790.0 { ((width - 22.0) / (CARD_W + 4.0)).floor().max(2.0) as usize } else { 1 };
        let card_w = if cols == 1 { width - 26.0 } else { ((width - 22.0) / cols as f32 - 4.0).max(CARD_W) };
        let mut total = 0.0;
        for (cat, list) in sections {
            let extra = usize::from(*cat == Category::WebBrowsers);
            total += 28.0 + (list.len() + extra).div_ceil(cols) as f32 * CARD_STEP_Y + 8.0;
        }
        ui.scope_builder(UiBuilder::new().max_rect(scroll), |ui| {
            egui::ScrollArea::vertical().id_salt(id.to_string()).auto_shrink([false, false]).show(ui, |ui| {
                let (content, _) = ui.allocate_exact_size(vec2(width - 14.0, total), Sense::hover());
                let mut y = content.top();
                for (cat, list) in sections {
                    ui.painter().text(pos2(content.left() + 4.0, y + 14.0), Align2::LEFT_CENTER, cat.title(), font(18.0), Color32::WHITE);
                    y += 28.0;
                    let cell = |idx: usize| Rect::from_min_size(pos2(content.left() + 4.0 + (idx % cols) as f32 * (card_w + 4.0), y + (idx / cols) as f32 * CARD_STEP_Y), vec2(card_w, CARD_H));
                    let mut idx = 0;
                    for item in list {
                        self.draw_card(ui, cell(idx), user, item);
                        idx += 1;
                    }
                    if *cat == Category::WebBrowsers {
                        // The original's BrowsersParametersPanel.
                        let r = cell(idx);
                        let resp = ui.allocate_rect(r, Sense::click());
                        ui.painter().rect_filled(r, 0.0, if resp.hovered() { CARD_HOVER } else { CARD });
                        theme::check_box(ui.painter(), Rect::from_min_size(r.min + vec2(5.0, 6.0), vec2(19.0, 20.0)), self.skip_browser_cache, true);
                        ui.painter().text(r.min + vec2(30.0, 17.0), Align2::LEFT_CENTER, "Exclude local browsers cache", font(17.0), Color32::BLACK);
                        ui.painter().text(r.min + vec2(30.0, 50.0), Align2::LEFT_CENTER, "Skips cache folders (smaller, faster copies)", font(14.0), Color32::from_gray(30));
                        if resp.clicked() {
                            self.skip_browser_cache = !self.skip_browser_cache;
                        }
                        idx += 1;
                    }
                    y += idx.div_ceil(cols) as f32 * CARD_STEP_Y + 8.0;
                }
            });
        });
    }

    fn draw_card(&mut self, ui: &mut Ui, r: Rect, user: &str, item: &'static ItemDef) {
        if !ui.is_rect_visible(r) {
            // Keep the layout cheap for cards scrolled out of view.
            return;
        }
        let found = self.item_found(user, item);
        let checked = self.is_checked(item.id);
        let head = Rect::from_min_size(r.min, vec2(r.width(), 36.0));
        let resp = ui.allocate_rect(head, if found { Sense::click() } else { Sense::hover() });
        let painter = ui.painter().clone();
        // Found items are blue cards; missing ones are grey (as in the original's Public data page).
        let bg = if !found {
            TAB_INACTIVE
        } else if resp.hovered() {
            CARD_HOVER
        } else {
            CARD
        };
        painter.rect_filled(r, egui::CornerRadius::same(7), bg);
        theme::check_box(&painter, Rect::from_min_size(r.min + vec2(5.0, 8.0), vec2(19.0, 20.0)), checked && found, true);
        let text_color = if found { Color32::BLACK } else { Color32::from_gray(0xE6) };
        let clip = painter.with_clip_rect(Rect::from_min_max(r.min, pos2(r.right() - 38.0, r.top() + 38.0)));
        clip.text(r.min + vec2(30.0, 19.0), Align2::LEFT_CENTER, item.label, font(17.0), text_color);
        ghost_icon(&painter, Rect::from_min_size(pos2(r.right() - 34.0, r.top() + 3.0), vec2(30.0, 30.0)), item.icon.0);
        if resp.clicked() {
            self.checked.insert(item.id, !checked);
        }
        let path_rect = Rect::from_min_size(r.min + vec2(0.0, 40.0), vec2(r.width(), 29.0));
        if let Kind::Report(_) = item.kind {
            return;
        }
        if let Kind::Generated(_) = item.kind {
            painter.rect_filled(path_rect, 0.0, Color32::WHITE);
            painter.with_clip_rect(path_rect.shrink(1.0)).text(path_rect.min + vec2(5.0, 14.5), Align2::LEFT_CENTER, "Gathered from this PC when the backup runs", font(16.0), Color32::from_gray(90));
            return;
        }
        let key = (user.to_string(), item.id);
        let mut text = self.paths.get(&key).cloned().unwrap_or_default();
        let editable = self.mode != Mode::Restore;
        if !editable || !found {
            painter.rect_filled(path_rect, 0.0, Color32::WHITE);
            let (shown, color) = if text.is_empty() { ("Not found".to_string(), ERR) } else { (text, Color32::BLACK) };
            painter.with_clip_rect(path_rect.shrink(1.0)).text(path_rect.min + vec2(5.0, 14.5), Align2::LEFT_CENTER, shown, font(17.0), color);
            if editable && theme::folder_button(ui, Rect::from_min_size(pos2(path_rect.right() - 28.0, path_rect.top() + 2.5), vec2(26.0, 24.0))).on_hover_text("Choose another folder").clicked() {
                if let Some(dir) = rfd::FileDialog::new().set_title("Select a directory").pick_folder() {
                    self.paths.insert(key, dir.to_string_lossy().to_string());
                    self.checked.insert(item.id, true);
                }
            }
            return;
        }
        let resp = ui.put(path_rect, TextEdit::singleline(&mut text).font(font(17.0)).frame(crate::ui::white_frame()));
        if resp.changed() {
            self.paths.insert(key.clone(), text);
        }
        let b = Rect::from_min_size(pos2(path_rect.right() - 28.0, path_rect.top() + 2.5), vec2(26.0, 24.0));
        if theme::folder_button(ui, b).on_hover_text("Choose another folder").clicked() {
            if let Some(dir) = rfd::FileDialog::new().set_title("Select a directory").pick_folder() {
                self.paths.insert(key, dir.to_string_lossy().to_string());
                self.checked.insert(item.id, true);
            }
        }
    }

    pub fn draw_extra(&mut self, ui: &mut Ui, area: Rect) {
        let painter = ui.painter().clone();
        let w = area.width() - 24.0;
        // Additional folders.
        let p = Rect::from_min_size(area.min + vec2(4.0, 4.0), vec2(w, 170.0));
        painter.rect_filled(p, 0.0, CARD);
        theme::item_icon(&painter, Rect::from_min_size(p.min + vec2(4.0, 4.0), vec2(32.0, 32.0)), "+F", theme::rgb([0x3B, 0x82, 0xC4]));
        painter.text(p.min + vec2(42.0, 20.0), Align2::LEFT_CENTER, "Additional Folders", font(18.0), Color32::BLACK);
        painter.text(p.min + vec2(250.0, 20.0), Align2::LEFT_CENTER, "Click \"+\" to add extra folder, \"-\" to remove selected extra folder", font(14.0), Color32::from_gray(30));
        let list = Rect::from_min_size(p.min + vec2(4.0, 40.0), vec2(w - 50.0, 124.0));
        let mut sel = self.selected_extra_folder;
        draw_string_list(ui, list, &self.extra_folders, &mut sel, "extra_folders");
        self.selected_extra_folder = sel;
        if theme::plus_minus(ui, Rect::from_min_size(pos2(list.right() + 8.0, list.top() + 8.0), vec2(32.0, 32.0)), true, true).on_hover_text("Add extra folder").clicked() {
            if let Some(dirs) = rfd::FileDialog::new().set_title("Select extra folders to copy").pick_folders() {
                for d in dirs {
                    let s = d.to_string_lossy().to_string();
                    if !self.extra_folders.contains(&s) {
                        self.extra_folders.push(s);
                    }
                }
            }
        }
        let can_remove = self.selected_extra_folder.is_some();
        if theme::plus_minus(ui, Rect::from_min_size(pos2(list.right() + 8.0, list.top() + 48.0), vec2(32.0, 32.0)), false, can_remove).on_hover_text("Remove selected extra folder").clicked() {
            if let Some(i) = self.selected_extra_folder.take() {
                if i < self.extra_folders.len() {
                    self.extra_folders.remove(i);
                }
            }
        }

        // Additional files.
        let p2 = Rect::from_min_size(area.min + vec2(4.0, 180.0), vec2(w, area.height() - 228.0));
        painter.rect_filled(p2, 0.0, CARD);
        theme::item_icon(&painter, Rect::from_min_size(p2.min + vec2(4.0, 4.0), vec2(32.0, 32.0)), "+f", theme::rgb([0x2A, 0x9D, 0xB5]));
        painter.text(p2.min + vec2(42.0, 20.0), Align2::LEFT_CENTER, "Additional Files", font(18.0), Color32::BLACK);
        painter.text(p2.min + vec2(250.0, 20.0), Align2::LEFT_CENTER, "Click \"+\" to add extra file, \"-\" to remove selected extra file", font(14.0), Color32::from_gray(30));
        let can_search = self.mode == Mode::Backup;
        let list_h = (p2.height() - if can_search { 92.0 } else { 46.0 }).max(40.0);
        let list = Rect::from_min_size(p2.min + vec2(4.0, 40.0), vec2(w - 50.0, list_h));
        let mut sel = self.selected_extra_file;
        draw_string_list(ui, list, &self.extra_files, &mut sel, "extra_files");
        self.selected_extra_file = sel;
        if theme::plus_minus(ui, Rect::from_min_size(pos2(list.right() + 8.0, list.top() + 2.0), vec2(32.0, 32.0)), true, true).on_hover_text("Add extra file").clicked() {
            if let Some(files) = rfd::FileDialog::new().set_title("Add extra file").pick_files() {
                for f in files {
                    let s = f.to_string_lossy().to_string();
                    if self.extra_files.contains(&s) {
                        self.modal = Some(Modal::Message("The file you are trying to add is already in the list".into()));
                    } else {
                        self.extra_files.push(s);
                    }
                }
            }
        }
        let can_remove = self.selected_extra_file.is_some();
        if theme::plus_minus(ui, Rect::from_min_size(pos2(list.right() + 8.0, list.top() + 40.0), vec2(32.0, 32.0)), false, can_remove).on_hover_text("Remove selected extra file").clicked() {
            if let Some(i) = self.selected_extra_file.take() {
                if i < self.extra_files.len() {
                    self.extra_files.remove(i);
                }
            }
        }
        if can_search {
            painter.text(pos2(p2.left() + 4.0, list.bottom() + 13.0), Align2::LEFT_CENTER, "Search files on system drive (ie: *.docx;*.db).", font(16.0), Color32::BLACK);
            ui.put(Rect::from_min_size(pos2(p2.left() + 4.0, list.bottom() + 25.0), vec2(w - 8.0, 26.0)), TextEdit::singleline(&mut self.wildcards).font(font(15.0)).hint_text("*.docx;*.xlsx"));
        }
        let prev = if self.public_hidden() { Screen::Items(Tab::User) } else { Screen::Items(Tab::Public) };
        self.nav_buttons(ui, area, prev, Some(Screen::Items(Tab::Optional)));
    }

    pub fn draw_optional(&mut self, ui: &mut Ui, area: Rect) {
        let painter = ui.painter().clone();
        let w = area.width() - 8.0;
        // Exclude files by type (ExcludeFilesPanel 792 x 104).
        let p = Rect::from_min_size(area.min + vec2(4.0, 3.0), vec2(w, 104.0));
        painter.rect_filled(p, 0.0, CARD);
        let resp = ui.allocate_rect(Rect::from_min_size(p.min, vec2(400.0, 34.0)), Sense::click());
        theme::check_box(&painter, Rect::from_min_size(p.min + vec2(5.0, 6.0), vec2(19.0, 20.0)), self.exclude_files_on, true);
        painter.text(p.min + vec2(30.0, 17.0), Align2::LEFT_CENTER, "Exclude files by type", font(18.0), Color32::BLACK);
        if resp.clicked() {
            self.exclude_files_on = !self.exclude_files_on;
        }
        theme::item_icon(&painter, Rect::from_min_size(pos2(p.right() - 36.0, p.top() + 2.0), vec2(32.0, 32.0)), "*.", theme::rgb([0xC0, 0x3A, 0x3A]));
        painter.text(p.min + vec2(5.0, 51.0), Align2::LEFT_CENTER, "separate entries with \";\", ie: \"*.tmp;*~*.*\"", font(16.0), Color32::BLACK);
        ui.put(Rect::from_min_size(p.min + vec2(5.0, 68.0), vec2(w - 12.0, 31.0)), TextEdit::singleline(&mut self.exclude_files).font(font(16.0)));

        // Exclude folders (ExcludeFoldersPanel).
        let p2 = Rect::from_min_size(area.min + vec2(4.0, 113.0), vec2(w, area.height() - 161.0));
        painter.rect_filled(p2, 0.0, CARD);
        let resp = ui.allocate_rect(Rect::from_min_size(p2.min, vec2(400.0, 34.0)), Sense::click());
        theme::check_box(&painter, Rect::from_min_size(p2.min + vec2(5.0, 6.0), vec2(19.0, 20.0)), self.exclude_folders_on, true);
        painter.text(p2.min + vec2(30.0, 17.0), Align2::LEFT_CENTER, "Exclude folders", font(18.0), Color32::BLACK);
        if resp.clicked() {
            self.exclude_folders_on = !self.exclude_folders_on;
        }
        theme::item_icon(&painter, Rect::from_min_size(pos2(p2.right() - 36.0, p2.top() + 2.0), vec2(32.0, 32.0)), "-F", theme::rgb([0xC0, 0x3A, 0x3A]));
        painter.text(p2.min + vec2(5.0, 50.0), Align2::LEFT_CENTER, "Click \"+\" to add a folder exclusion, \"-\" to remove selected folder exclusion", font(15.0), Color32::BLACK);
        let list = Rect::from_min_size(p2.min + vec2(5.0, 66.0), vec2(w - 56.0, p2.height() - 72.0));
        let mut sel = self.selected_exclude;
        draw_string_list(ui, list, &self.exclude_folders, &mut sel, "exclude_folders");
        self.selected_exclude = sel;
        if theme::plus_minus(ui, Rect::from_min_size(pos2(list.right() + 8.0, list.top() + 4.0), vec2(32.0, 32.0)), true, true).on_hover_text("Add a folder exclusion").clicked() {
            if let Some(dirs) = rfd::FileDialog::new().set_title("Exclude folders").pick_folders() {
                for d in dirs {
                    let s = d.to_string_lossy().to_string();
                    if !self.exclude_folders.contains(&s) {
                        self.exclude_folders.push(s);
                    }
                }
                self.exclude_folders_on = true;
            }
        }
        let can_remove = self.selected_exclude.is_some();
        if theme::plus_minus(ui, Rect::from_min_size(pos2(list.right() + 8.0, list.top() + 42.0), vec2(32.0, 32.0)), false, can_remove).on_hover_text("Remove folder exclusion").clicked() {
            if let Some(i) = self.selected_exclude.take() {
                if i < self.exclude_folders.len() {
                    self.exclude_folders.remove(i);
                }
            }
        }
        self.nav_buttons(ui, area, Screen::Items(Tab::Extra), None);
    }

    fn summary_rows(&self) -> Vec<Row> {
        let mut rows: Vec<Row> = Vec::new();
        match self.mode {
            Mode::Backup => {
                let root = self.backup_root();
                let probe = if self.backup_location.trim().is_empty() { root.clone() } else { std::path::PathBuf::from(self.backup_location.trim()) };
                let probe = probe.ancestors().find(|p| p.exists()).map(|p| p.to_path_buf()).unwrap_or(probe.clone());
                let free = crate::system::free_space(&probe).map(crate::system::human_size).unwrap_or_else(|| "unknown".into());
                rows.push((Some(("DB", [0x0E, 0x3A, 0x5C])), format!("Backup location : \"{}\" ({} free)", root.display(), free), false));
            }
            Mode::Restore => {
                if let Some((d, i)) = &self.index {
                    rows.push((None, format!("Backup : {}  ({} - {})", d.display(), i.computer, i.date), true));
                }
                let target = if self.restore_to_original { "Restore to the original location".to_string() } else { format!("Restore to : {}", self.restore_location) };
                rows.push((None, target, true));
            }
            Mode::Transfer => {
                rows.push((None, format!("Source system drive : {}", self.source_drive), true));
                rows.push((None, format!("Target system drive : {}", self.system_drive), true));
            }
        }
        for u in &self.source_users() {
            if self.mode != Mode::Backup {
                let t: Vec<String> = self.links.iter().filter(|(s, _)| s == u).map(|(_, t)| t.clone()).collect();
                rows.push((None, format!("{}  =>  {}", u.to_uppercase(), t.join(", ").to_uppercase()), true));
            }
            for item in CATALOG.iter().filter(|i| i.scope == Scope::User && self.is_checked(i.id)) {
                let has = self.paths.get(&(u.clone(), item.id)).map(|s| !s.trim().is_empty()).unwrap_or(false)
                    || matches!(item.kind, Kind::Generated(_));
                if has {
                    rows.push((Some((item.icon.0, theme::category_rgb(item.category))), format!("{} - {}", u.to_uppercase(), item.label), false));
                }
            }
        }
        let public: Vec<&ItemDef> = self.visible_items(Scope::Public).into_iter().filter(|i| self.is_checked(i.id)).collect();
        if !public.is_empty() && !self.public_hidden() {
            rows.push((None, "Public data".into(), true));
            for item in public {
                rows.push((Some((item.icon.0, theme::category_rgb(item.category))), item.label.to_string(), false));
            }
        }
        if !self.extra_folders.is_empty() || !self.extra_files.is_empty() || (!self.wildcards.trim().is_empty() && self.mode == Mode::Backup) {
            rows.push((None, "Extra files and folders".into(), true));
            for f in &self.extra_folders {
                rows.push((Some(("+F", [0x3B, 0x82, 0xC4])), f.clone(), false));
            }
            for f in &self.extra_files {
                rows.push((Some(("+f", [0x2A, 0x9D, 0xB5])), f.clone(), false));
            }
            if !self.wildcards.trim().is_empty() && self.mode == Mode::Backup {
                rows.push((Some(("?", [100, 110, 120])), format!("Search files on system drive : {}", self.wildcards.trim()), false));
            }
        }
        if self.exclude_files_on && !self.exclude_files.trim().is_empty() {
            rows.push((Some(("*.", [0xC0, 0x3A, 0x3A])), format!("Exclude files by type : {}", self.exclude_files.trim()), true));
        }
        if self.exclude_folders_on && !self.exclude_folders.is_empty() {
            rows.push((Some(("-F", [0xC0, 0x3A, 0x3A])), format!("Exclude folders : {}", self.exclude_folders.join("; ")), true));
        }
        rows
    }

    pub fn draw_launch(&mut self, ui: &mut Ui, area: Rect) {
        let painter = ui.painter().clone();
        let o = area.min;
        let w = area.width();
        painter.text(o + vec2(3.0, 17.0), Align2::LEFT_CENTER, "Selected items :", font(18.0), Color32::WHITE);
        let list = Rect::from_min_size(o + vec2(4.0, 33.0), vec2(w - 8.0, area.height() - 33.0 - 146.0));
        painter.rect_filled(list, 0.0, Color32::WHITE);
        let rows = self.summary_rows();
        ui.scope_builder(UiBuilder::new().max_rect(list.shrink(2.0)), |ui| {
            egui::ScrollArea::vertical().id_salt("summary").auto_shrink([false, false]).show(ui, |ui| {
                // The original lists one item per 32-pixel row, each with a large icon.
                for (icon, text, strong) in &rows {
                    let (row, _) = ui.allocate_exact_size(vec2(list.width() - 18.0, 32.0), Sense::hover());
                    let mut x = row.left() + 2.0;
                    if let Some((l, c)) = icon {
                        theme::item_icon(ui.painter(), Rect::from_min_size(pos2(x, row.top() + 2.0), vec2(28.0, 28.0)), l, theme::rgb(*c));
                    }
                    x += 38.0;
                    let f = if *strong { theme::bold(17.0) } else { font(17.0) };
                    ui.painter().text(pos2(x, row.center().y), Align2::LEFT_CENTER, text, f, Color32::BLACK);
                }
            });
        });

        // Options (LaunchPanel: check boxes from y = 291, 22 apart).
        let mut opt_y = area.bottom() - 140.0;
        let mut option = |ui: &mut Ui, value: &mut bool, text: &str| {
            let r = Rect::from_min_size(pos2(o.x + 3.0, opt_y), vec2(480.0, 22.0));
            let resp = ui.allocate_rect(r, Sense::click());
            theme::check_box(ui.painter(), Rect::from_min_size(r.min + vec2(0.0, 1.0), vec2(19.0, 20.0)), *value, true);
            ui.painter().text(r.min + vec2(21.0, 11.0), Align2::LEFT_CENTER, text, font(18.0), Color32::WHITE);
            if resp.clicked() {
                *value = !*value;
            }
            opt_y += 22.0;
        };
        match self.mode {
            Mode::Backup => option(ui, &mut self.skip_browser_cache, "Exclude local browsers cache"),
            Mode::Restore | Mode::Transfer => option(ui, &mut self.remove_source, "Remove source files (saves disk space)"),
        }
        option(ui, &mut self.keep_folder_dates, "Keep folders dates (slower)");
        if self.mode == Mode::Backup {
            let was = self.purge;
            option(ui, &mut self.purge, "Purge old files on the destination");
            if self.purge && !was {
                self.modal = Some(Modal::Message("This will destroy old files in the destination folder. Only use it with a folder kept for backups.".into()));
            }
        } else if self.mode == Mode::Restore {
            option(ui, &mut self.restore_to_original, "Restore to the original location");
        }

        let combo = Rect::from_min_size(pos2(o.x + 3.0, area.bottom() - 70.0), vec2(471.0, 29.0));
        let mut after = self.after;
        ui.scope_builder(UiBuilder::new().max_rect(combo), |ui| {
            ComboBox::from_id_salt("after_job").width(463.0).selected_text(egui::RichText::new(after.label()).font(font(16.0))).show_ui(ui, |ui| {
                for a in AfterJob::ALL {
                    ui.selectable_value(&mut after, a, a.label());
                }
            });
        });
        self.after = after;
        if self.mode == Mode::Restore && !self.restore_to_original {
            let e = Rect::from_min_size(pos2(o.x + 3.0, area.bottom() - 37.0), vec2(250.0, 27.0));
            ui.put(e, TextEdit::singleline(&mut self.restore_location).font(font(14.0)).hint_text("Choose another location"));
            if theme::button(ui, Rect::from_min_size(pos2(e.right() + 4.0, e.top()), vec2(30.0, 27.0)), "...", 15.0, true).clicked() {
                if let Some(d) = rfd::FileDialog::new().set_title("Choose another location").pick_folder() {
                    self.restore_location = d.to_string_lossy().to_string();
                }
            }
        }
        let gs = Rect::from_min_size(pos2(area.center().x - 120.0, area.bottom() - 33.0), vec2(240.0, 25.0));
        let resp = ui.allocate_rect(gs, Sense::click());
        theme::check_box(&painter, Rect::from_min_size(gs.min + vec2(0.0, 2.0), vec2(19.0, 20.0)), self.get_size, true);
        painter.text(gs.min + vec2(21.0, 12.0), Align2::LEFT_CENTER, "Show total size before copy", font(18.0), Color32::WHITE);
        if resp.clicked() {
            self.get_size = !self.get_size;
        }
        // ActionOnFilesPanel (284 x 66).
        let fp = Rect::from_min_size(pos2(area.right() - 290.0, area.bottom() - 107.0), vec2(284.0, 66.0));
        painter.rect_filled(fp, 0.0, CARD);
        painter.text(fp.min + vec2(4.0, 13.0), Align2::LEFT_CENTER, "If files already exist", font(18.0), Color32::BLACK);
        let mut on_exists = self.on_exists;
        ui.scope_builder(UiBuilder::new().max_rect(Rect::from_min_size(fp.min + vec2(4.0, 29.0), vec2(275.0, 29.0))), |ui| {
            ComboBox::from_id_salt("on_exists").width(267.0).selected_text(egui::RichText::new(on_exists.label()).font(font(16.0))).show_ui(ui, |ui| {
                for a in OnExists::ALL {
                    ui.selectable_value(&mut on_exists, a, a.label());
                }
            });
        });
        self.on_exists = on_exists;
        let bottom = area.bottom() - 37.0;
        if theme::button_primary(ui, Rect::from_min_size(pos2(area.right() - 168.0, bottom), vec2(165.0, 32.0)), "Launch", 19.0, true).clicked() {
            let ctx = ui.ctx().clone();
            self.start_job(&ctx);
        }
        if theme::button(ui, Rect::from_min_size(pos2(o.x + 4.0, bottom), vec2(165.0, 32.0)), "Previous", 19.0, true).clicked() {
            self.screen = Screen::Items(Tab::Optional);
        }
    }

    pub fn draw_job(&mut self, ui: &mut Ui, area: Rect) {
        let Some(job) = &self.job else {
            self.screen = Screen::Launch;
            return;
        };
        let p = job.progress.lock().unwrap().clone();
        let cancel = job.cancel.clone();
        let answers = job.answers.clone();
        let progress = job.progress.clone();
        let painter = ui.painter().clone();
        let o = area.min;
        let w = area.width();
        let h = area.height();
        painter.text(o + vec2(3.0, 15.0), Align2::LEFT_CENTER, "Log :", font(18.0), Color32::WHITE);
        let log_rect = Rect::from_min_size(o + vec2(4.0, 29.0), vec2(w - 8.0, h - 29.0 - 186.0));
        painter.rect_filled(log_rect, 0.0, Color32::WHITE);
        ui.scope_builder(UiBuilder::new().max_rect(log_rect.shrink(2.0)), |ui| {
            egui::ScrollArea::both().id_salt("log").auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
                for line in &p.log {
                    let (color, f) = match line.level {
                        Level::Title => (NAVY, theme::bold(15.0)),
                        Level::Info => (Color32::BLACK, font(15.0)),
                        Level::Ok => (OK, font(15.0)),
                        Level::Warning => (WARN, font(15.0)),
                        Level::Error => (ERR, theme::bold(15.0)),
                    };
                    let prefix = match line.level {
                        Level::Warning => "[WARNING] ",
                        Level::Error => "[ERROR] ",
                        _ => "",
                    };
                    ui.add(egui::Label::new(egui::RichText::new(format!("{}  {}{}", line.time, prefix, line.text)).font(f).color(color)).extend());
                }
            });
        });
        // Progress bar: white bar on a dark background, 10000 steps.
        let bar = Rect::from_min_size(pos2(o.x + 3.0, log_rect.bottom() + 4.0), vec2(w - 6.0, 17.0));
        painter.rect_filled(bar, 0.0, NAVY);
        painter.rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * p.fraction(), bar.height())), 0.0, ACCENT);
        painter.rect_stroke(bar, 0.0, Stroke::new(1.0, Color32::WHITE), StrokeKind::Inside);

        let y0 = bar.bottom() + 4.0;
        let left = [
            ("Total files to copy:", p.total_files.to_string()),
            ("Copied files:", p.copied_files.to_string()),
            ("Remaining files: ", p.total_files.saturating_sub(p.copied_files + p.failed_files).to_string()),
            ("Failed files:", p.failed_files.to_string()),
        ];
        let right = [
            ("Total size to copy:", system::human_size(p.total_bytes)),
            ("Size copied:", system::human_size(p.copied_bytes)),
            ("Remaining size: ", system::human_size(p.total_bytes.saturating_sub(p.done_bytes))),
            ("Failed size: ", system::human_size(p.failed_bytes)),
        ];
        let right_x = (w / 2.0 + 5.0).max(405.0);
        for (i, ((ll, lv), (rl, rv))) in left.iter().zip(right.iter()).enumerate() {
            let y = y0 + i as f32 * 24.0;
            painter.text(pos2(o.x + 20.0, y + 11.0), Align2::LEFT_CENTER, *ll, font(15.0), Color32::WHITE);
            counter_box(&painter, Rect::from_min_size(pos2(o.x + 250.0, y), vec2(150.0, 23.0)), lv);
            painter.text(pos2(o.x + right_x, y + 11.0), Align2::LEFT_CENTER, *rl, font(15.0), Color32::WHITE);
            counter_box(&painter, Rect::from_min_size(pos2(o.x + right_x + 223.0, y), vec2(150.0, 23.0)), rv);
        }
        let y = y0 + 4.0 * 24.0 + 6.0;
        painter.text(pos2(o.x + 20.0, y + 11.0), Align2::LEFT_CENTER, "Copying file:", font(15.0), Color32::WHITE);
        counter_box(&painter, Rect::from_min_size(pos2(o.x + 250.0, y), vec2(right_x + 373.0 - 250.0, 23.0)), &p.current);

        let running = matches!(p.phase, Phase::Listing | Phase::Copying | Phase::Finishing);
        let bottom = area.bottom() - 37.0;
        if running {
            if theme::button(ui, Rect::from_min_size(pos2(area.right() - 168.0, bottom), vec2(165.0, 32.0)), "Cancel", 19.0, true).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            painter.text(pos2(area.center().x, bottom + 16.0), Align2::CENTER_CENTER, "Press Esc to cancel", font(15.0), SOFT_WHITE);
        } else {
            if theme::button(ui, Rect::from_min_size(pos2(area.right() - 168.0, bottom), vec2(165.0, 32.0)), "Exit", 19.0, true).clicked() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
            if theme::button(ui, Rect::from_min_size(pos2(o.x + 4.0, bottom), vec2(165.0, 32.0)), "Previous", 19.0, true).clicked() {
                self.screen = Screen::Launch;
            }
            if let Some(log) = &p.log_file {
                if theme::button(ui, Rect::from_min_size(pos2(area.center().x - 70.0, bottom), vec2(140.0, 32.0)), "Show log", 19.0, true).clicked() {
                    system::open_path(log);
                }
            }
        }

        // Questions from the copy engine.
        if let Some(prompt) = p.prompt.clone() {
            let ctx = ui.ctx().clone();
            let mut answer: Option<Answer> = None;
            let mut apply_to_all = self.apply_to_all;
            egui::Modal::new(egui::Id::unique("prompt")).show(&ctx, |ui| {
                ui.set_width(540.0);
                match &prompt {
                    Prompt::Exists { target, source_info, target_info } => {
                        ui.label(egui::RichText::new("This file already exists").font(theme::bold(18.0)));
                        ui.add_space(4.0);
                        ui.label(egui::RichText::new(target).font(font(14.0)));
                        ui.add_space(6.0);
                        ui.label(format!("New file : {}", source_info));
                        ui.label(format!("Current file : {}", target_info));
                        ui.add_space(6.0);
                        ui.checkbox(&mut apply_to_all, "Apply to all");
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            for (text, c) in [("Overwrite", OnExists::Overwrite), ("Skip", OnExists::Skip), ("Keep both", OnExists::KeepBoth), ("Keep newest", OnExists::KeepNewest)] {
                                if ui.button(egui::RichText::new(text).font(font(16.0))).clicked() {
                                    answer = Some(Answer::Exists { choice: c, apply_to_all });
                                }
                            }
                            if ui.button(egui::RichText::new("Cancel").font(font(16.0))).clicked() {
                                answer = Some(Answer::Cancel);
                            }
                        });
                    }
                    Prompt::DriveLost { message } => {
                        ui.label(egui::RichText::new(message).font(font(17.0)));
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui.button(egui::RichText::new("Continue").font(font(16.0))).clicked() {
                                answer = Some(Answer::Continue);
                            }
                            if ui.button(egui::RichText::new("Cancel").font(font(16.0))).clicked() {
                                answer = Some(Answer::Cancel);
                            }
                        });
                    }
                }
            });
            self.apply_to_all = apply_to_all;
            if let Some(a) = answer {
                progress.lock().unwrap().prompt = None;
                let _ = answers.send(a);
            }
        }
    }
}

/// Pale outline icon on the right of a card (the original uses light line pictures there).
fn ghost_icon(painter: &egui::Painter, rect: Rect, letter: &str) {
    let c = Color32::from_white_alpha(200);
    painter.rect_stroke(rect.shrink(2.0), egui::CornerRadius::same(4), Stroke::new(2.0, c), StrokeKind::Inside);
    let size = if letter.chars().count() > 1 { 12.0 } else { 17.0 };
    painter.text(rect.center(), Align2::CENTER_CENTER, letter, theme::bold(size), c);
}

fn counter_box(painter: &egui::Painter, r: Rect, text: &str) {
    painter.rect_filled(r, 0.0, Color32::WHITE);
    painter.rect_stroke(r, 0.0, Stroke::new(1.0, Color32::from_gray(122)), StrokeKind::Inside);
    painter.with_clip_rect(r.shrink(1.0)).text(pos2(r.left() + 4.0, r.center().y), Align2::LEFT_CENTER, text, font(13.0), Color32::BLACK);
}
