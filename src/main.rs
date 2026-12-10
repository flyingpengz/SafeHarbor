#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! SafeHarbor: an open-source wizard to back up, restore and transfer Windows user profiles.
//!
//! `--screenshot <file.png>` opens the window without taking focus, draws about 120 frames,
//! saves the window's picture and exits. `--page <name>` opens a given page first
//! (welcome, settings, user, public, extra, optional, launch, transfer).

mod app;
mod creds;
mod engine;
mod items;
mod pages;
mod settings;
mod system;
mod theme;
mod ui;
mod updater;

use std::path::PathBuf;

struct Runner(app::App);

impl eframe::App for Runner {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.0.draw(ui);
        let ctx = ui.ctx().clone();
        if let Some(shot) = &mut self.0.screenshot {
            shot.frames += 1;
            let ready = shot.image.lock().unwrap().take();
            if let Some(img) = ready {
                save_png(&shot.path, &img);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
            if shot.frames >= 120 && !shot.requested {
                shot.requested = true;
                let slot = shot.image.clone();
                let c2 = ctx.clone();
                ctx.request_screenshot(move |img| {
                    *slot.lock().unwrap() = Some(img);
                    c2.request_repaint();
                });
            }
            ctx.request_repaint();
        }
    }
}

fn save_png(path: &PathBuf, img: &egui::ColorImage) {
    let [w, h] = img.resolution();
    let mut bytes = Vec::with_capacity(w * h * 4);
    for p in img.pixels() {
        bytes.extend_from_slice(&[p.r(), p.g(), p.b(), 255]);
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Some(buf) = image::RgbaImage::from_raw(w as u32, h as u32, bytes) {
        if let Err(e) = buf.save(path) {
            eprintln!("could not save screenshot: {e}");
        }
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    let screenshot = args.iter().position(|a| a == "--screenshot").and_then(|i| args.get(i + 1)).map(PathBuf::from);

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(app::APP_NAME)
        .with_inner_size([800.0, 600.0])
        .with_min_inner_size([800.0, 516.0]);
    if let Some(icon) = theme::window_icon() {
        viewport = viewport.with_icon(icon);
    }
    if screenshot.is_some() {
        viewport = viewport.with_active(false);
        #[cfg(windows)]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    let mut options = eframe::NativeOptions { viewport, ..Default::default() };
    if screenshot.is_some() {
        options.run_and_return = true;
        #[cfg(target_os = "macos")]
        {
            options.event_loop_builder = Some(Box::new(|builder| {
                use eframe::egui_winit::winit::platform::macos::EventLoopBuilderExtMacOS;
                builder.with_activate_ignoring_other_apps(false);
            }));
        }
    }
    let page = args.iter().position(|a| a == "--page").and_then(|i| args.get(i + 1)).cloned();
    eframe::run_native(
        app::APP_NAME,
        options,
        Box::new(move |cc| {
            let mut app = app::App::new(cc, screenshot);
            if let Some(p) = page {
                app.preview_page(&p);
            }
            Ok(Box::new(Runner(app)))
        }),
    )
}
