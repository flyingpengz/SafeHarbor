#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! SafeHarbor: an open-source wizard to back up, restore and transfer Windows user profiles.
//!
//! `--screenshot <file.png>` opens the window without taking focus, draws about 120 frames,
//! saves the window's picture and exits. `--page <name>` opens a given page first
//! (welcome, settings, user, public, extra, optional, launch, transfer).
//!
//! `--job <file.json>` runs a saved backup job (see jobs.rs): with `--silent` there is no window
//! (for Task Scheduler; exit code 0 done, 1 with errors, 2 not run), without it the window opens
//! and the job starts straight away.
//!
//! `--software` draws the window without the graphics card (see soft.rs). Rescue disks like Hiren's
//! BootCD PE always use it, and SafeHarbor restarts itself with it when the graphics card fails.

mod app;
mod cloud;
mod creds;
mod engine;
mod exports;
mod fonts;
mod hive;
mod items;
mod jobs;
mod lively;
mod locked;
mod mozilla;
mod old_windows;
mod pages;
mod pc;
mod programs;
mod settings;
#[cfg(any(windows, test))]
mod soft;
mod system;
mod theme;
mod ui;
mod updater;

use std::path::PathBuf;

/// Draw the window without the graphics card.
#[cfg(windows)]
const SOFTWARE_FLAG: &str = "--software";

struct Runner(app::App);

impl eframe::App for Runner {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.frame(ui);
    }
}

impl Runner {
    fn frame(&mut self, ui: &mut egui::Ui) {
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

/// Shows an error box (the release build has no console, so errors would otherwise vanish)
/// and saves the same text to %TEMP%\SafeHarbor-error.txt.
fn report_error(title: &str, text: &str) {
    let log = std::env::temp_dir().join("SafeHarbor-error.txt");
    let _ = std::fs::write(&log, format!("{title}\r\n\r\n{text}\r\n"));
    let body = format!("{text}\n\nThese details were saved to:\n{}", log.display());
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
        let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let (t, b) = (wide(title), wide(&body));
        unsafe {
            MessageBoxW(std::ptr::null_mut(), b.as_ptr(), t.as_ptr(), MB_OK | MB_ICONERROR);
        }
    }
    #[cfg(not(windows))]
    eprintln!("{title}: {body}");
}

fn main() -> eframe::Result {
    // A crash on the main thread shows a message instead of the window silently never appearing.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        if std::thread::current().name() == Some("main") {
            let trace = std::backtrace::Backtrace::force_capture();
            report_error(
                "SafeHarbor crashed",
                &format!("SafeHarbor {} hit an unexpected error:\n\n{info}\n\n{trace}", env!("CARGO_PKG_VERSION")),
            );
        }
    }));

    let args: Vec<String> = std::env::args().collect();
    let screenshot = args.iter().position(|a| a == "--screenshot").and_then(|i| args.get(i + 1)).map(PathBuf::from);
    let job_file = args.iter().position(|a| a.eq_ignore_ascii_case("--job")).and_then(|i| args.get(i + 1)).map(PathBuf::from);
    if let Some(job) = &job_file {
        if args.iter().any(|a| a.eq_ignore_ascii_case("--silent")) {
            std::process::exit(jobs::run_silent(job));
        }
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(app::APP_NAME)
        .with_inner_size([800.0, 600.0])
        .with_min_inner_size([800.0, 516.0]);
    if let Some(icon) = theme::window_icon() {
        viewport = viewport.with_icon(icon);
    }
    let taking_screenshot = screenshot.is_some();
    if taking_screenshot {
        viewport = viewport.with_active(false);
        #[cfg(windows)]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    let page = args.iter().position(|a| a == "--page").and_then(|i| args.get(i + 1)).cloned();
    let make_app = move |ctx: &egui::Context| {
        let mut app = app::App::new(ctx, screenshot);
        if let Some(p) = page {
            app.preview_page(&p);
        }
        // A saved job: load it and start as soon as the window is up.
        if let Some(job) = job_file {
            match jobs::load(&job).and_then(|j| app.apply_job(&j)) {
                Ok(()) => {
                    app.autostart = true;
                    app.modal = None;
                }
                Err(e) => app.modal = Some(app::Modal::Message(format!("The saved job couldn't be loaded: {e}"))),
            }
        }
        Runner(app)
    };

    // Rescue disks have no graphics driver that eframe can use, so the window is drawn in software.
    #[cfg(windows)]
    if system::is_winpe() || args.iter().any(|a| a.eq_ignore_ascii_case(SOFTWARE_FLAG)) {
        if let Err(e) = soft::run(viewport, make_app) {
            report_error("SafeHarbor couldn't start", &format!("SafeHarbor {} couldn't open its window:\n\n{e}", env!("CARGO_PKG_VERSION")));
            std::process::exit(1);
        }
        return Ok(());
    }

    let mut options = eframe::NativeOptions { viewport, ..Default::default() };
    // Use DirectX 12 (with Windows' built-in WARP software renderer as the last resort) and
    // OpenGL, but skip Vulkan: some Intel graphics drivers (igvk64.dll) crash the whole app
    // just by being probed, before any window opens. Setting WGPU_BACKEND still overrides this.
    #[cfg(windows)]
    if std::env::var_os("WGPU_BACKEND").is_none() {
        if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
            setup.instance_descriptor.backends = eframe::wgpu::Backends::DX12 | eframe::wgpu::Backends::GL;
        }
    }
    if taking_screenshot {
        options.run_and_return = true;
        #[cfg(target_os = "macos")]
        {
            options.event_loop_builder = Some(Box::new(|builder| {
                use eframe::egui_winit::winit::platform::macos::EventLoopBuilderExtMacOS;
                builder.with_activate_ignoring_other_apps(false);
            }));
        }
    }
    let result = eframe::run_native(app::APP_NAME, options, Box::new(move |cc| Ok(Box::new(make_app(&cc.egui_ctx)))));
    #[cfg(windows)]
    if result.is_err() {
        // No usable graphics driver: try again without one. (A window system can only be started
        // once per process, so this takes a new one.)
        let again = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).args(&args[1..]).arg(SOFTWARE_FLAG).spawn());
        if again.is_ok() {
            return Ok(());
        }
    }
    if let Err(e) = &result {
        report_error(
            "SafeHarbor couldn't start",
            &format!(
                "SafeHarbor {} couldn't open its window:\n\n{e}\n\nThis usually means the graphics driver is missing or too old. Installing the latest driver from the PC maker (or Windows Update) normally fixes it.",
                env!("CARGO_PKG_VERSION")
            ),
        );
    }
    result
}
