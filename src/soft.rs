//! The window drawn without a graphics card, for rescue disks like Hiren's BootCD PE (Windows PE)
//! and PCs whose graphics driver doesn't work. eframe needs DirectX 12 or OpenGL 2, and Windows PE
//! has neither, so here the CPU fills egui's triangles and plain GDI puts the picture on screen.

use egui::epaint::{ImageDelta, Primitive, Vertex};
use egui::{Color32, ColorImage, TextureFilter, TextureId, TextureWrapMode};
use std::collections::HashMap;

// ------------------------------------------------------------------ Drawing

struct Texture {
    w: usize,
    h: usize,
    pixels: Vec<Color32>,
    options: egui::TextureOptions,
}

impl Texture {
    fn texel(&self, x: i32, y: i32) -> Color32 {
        let wrap = |v: i32, n: usize| {
            let n = n as i32;
            match self.options.wrap_mode {
                TextureWrapMode::ClampToEdge => v.clamp(0, n - 1),
                TextureWrapMode::Repeat => v.rem_euclid(n),
                TextureWrapMode::MirroredRepeat => {
                    let m = v.rem_euclid(2 * n);
                    if m < n { m } else { 2 * n - 1 - m }
                }
            }
        };
        self.pixels[wrap(y, self.h) as usize * self.w + wrap(x, self.w) as usize]
    }

    /// The texture's color (0..=255 per channel) at a point given in texels.
    fn sample(&self, u: f32, v: f32) -> [f32; 4] {
        let f = |c: Color32| c.to_array().map(f32::from);
        if self.options.magnification == TextureFilter::Nearest {
            return f(self.texel(u.floor() as i32, v.floor() as i32));
        }
        let (u, v) = (u - 0.5, v - 0.5);
        let (x, y) = (u.floor(), v.floor());
        let (fx, fy) = (u - x, v - y);
        let (x, y) = (x as i32, y as i32);
        if fx == 0.0 && fy == 0.0 {
            return f(self.texel(x, y));
        }
        let (a, b) = (f(self.texel(x, y)), f(self.texel(x + 1, y)));
        let (c, d) = (f(self.texel(x, y + 1)), f(self.texel(x + 1, y + 1)));
        std::array::from_fn(|i| {
            let top = a[i] + (b[i] - a[i]) * fx;
            let bottom = c[i] + (d[i] - c[i]) * fx;
            top + (bottom - top) * fy
        })
    }
}

/// Pixels a triangle may touch: `x0..x1`, `y0..y1`.
#[derive(Clone, Copy)]
struct Clip {
    x0: i64,
    y0: i64,
    x1: i64,
    y1: i64,
}

/// The picture being drawn, and egui's textures.
#[derive(Default)]
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub pixels: Vec<Color32>,
    textures: HashMap<TextureId, Texture>,
}

impl Canvas {
    pub fn resize(&mut self, w: usize, h: usize) {
        self.w = w;
        self.h = h;
        self.pixels.resize(w * h, Color32::BLACK);
    }

    pub fn set_texture(&mut self, id: TextureId, delta: &ImageDelta) {
        let egui::ImageData::Color(image) = &delta.image;
        let [w, h] = image.resolution();
        match delta.pos {
            None => {
                self.textures.insert(id, Texture { w, h, pixels: image.pixels().to_vec(), options: delta.options });
            }
            Some([x, y]) => {
                let Some(t) = self.textures.get_mut(&id) else { return };
                t.options = delta.options;
                if w == 0 || x + w > t.w || y + h > t.h {
                    return;
                }
                for (row, src) in image.pixels().chunks_exact(w).enumerate() {
                    let at = (y + row) * t.w + x;
                    t.pixels[at..at + w].copy_from_slice(src);
                }
            }
        }
    }

    pub fn free_texture(&mut self, id: TextureId) {
        self.textures.remove(&id);
    }

    pub fn paint(&mut self, primitives: &[egui::ClippedPrimitive], pixels_per_point: f32) {
        self.pixels.fill(Color32::BLACK);
        for p in primitives {
            // Paint callbacks need a graphics card; SafeHarbor doesn't use any.
            let Primitive::Mesh(mesh) = &p.primitive else { continue };
            let Some(tex) = self.textures.get(&mesh.texture_id) else { continue };
            if tex.pixels.is_empty() {
                continue;
            }
            let edge = |v: f32, max: usize| ((v * pixels_per_point).round() as i64).clamp(0, max as i64);
            let clip = Clip {
                x0: edge(p.clip_rect.min.x, self.w),
                y0: edge(p.clip_rect.min.y, self.h),
                x1: edge(p.clip_rect.max.x, self.w),
                y1: edge(p.clip_rect.max.y, self.h),
            };
            for t in mesh.indices.chunks_exact(3) {
                let tri = [t[0], t[1], t[2]].map(|i| mesh.vertices[i as usize]);
                fill_triangle(&mut self.pixels, self.w, clip, tex, tri, pixels_per_point);
            }
        }
    }

    pub fn image(&self) -> ColorImage {
        ColorImage::new([self.w, self.h], self.pixels.clone())
    }
}

/// Positions are rounded to 1/256 pixel, so triangles that share an edge agree exactly on which
/// of them owns each pixel: no gaps, and nothing see-through drawn twice.
const SUB: i64 = 256;

fn fill_triangle(pixels: &mut [Color32], width: usize, clip: Clip, tex: &Texture, mut v: [Vertex; 3], ppp: f32) {
    if v.iter().any(|v| !v.pos.x.is_finite() || !v.pos.y.is_finite()) {
        return;
    }
    let fixed = |v: &Vertex| {
        let f = |c: f32| ((c * ppp).clamp(-1.0e6, 1.0e6) * SUB as f32).round() as i64;
        (f(v.pos.x), f(v.pos.y))
    };
    let mut p = [fixed(&v[0]), fixed(&v[1]), fixed(&v[2])];
    let mut area = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[1].1 - p[0].1) * (p[2].0 - p[0].0);
    if area == 0 {
        return;
    }
    if area < 0 {
        v.swap(1, 2);
        p.swap(1, 2);
        area = -area;
    }
    let min = |a: [i64; 3]| a.into_iter().min().unwrap_or(0);
    let max = |a: [i64; 3]| a.into_iter().max().unwrap_or(0);
    let (xs, ys) = (p.map(|p| p.0), p.map(|p| p.1));
    let (x0, x1) = (min(xs).div_euclid(SUB).max(clip.x0), (max(xs).div_euclid(SUB) + 1).min(clip.x1));
    let (y0, y1) = (min(ys).div_euclid(SUB).max(clip.y0), (max(ys).div_euclid(SUB) + 1).min(clip.y1));
    if x0 >= x1 || y0 >= y1 {
        return;
    }

    // For each edge: its value at the first pixel's center and the change per pixel right and down.
    // Edge i is opposite corner i, so its value over `area` is that corner's share of the pixel.
    let edges: [(i64, i64, i64); 3] = std::array::from_fn(|i| {
        let (a, b) = (p[(i + 1) % 3], p[(i + 2) % 3]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let (cx, cy) = (x0 * SUB + SUB / 2, y0 * SUB + SUB / 2);
        (dx * (cy - a.1) - dy * (cx - a.0), -dy * SUB, dx * SUB)
    });
    // A pixel exactly on an edge belongs to the triangle for which it's a top or left edge.
    let owns: [i64; 3] = std::array::from_fn(|i| {
        let (a, b) = (p[(i + 1) % 3], p[(i + 2) % 3]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        if dy < 0 || (dy == 0 && dx > 0) { 0 } else { 1 }
    });

    let inv = 1.0 / area as f32;
    let (tw, th) = (tex.w as f32, tex.h as f32);
    let color = v.map(|v| v.color.to_array().map(f32::from));
    let uv = v.map(|v| (v.uv.x * tw, v.uv.y * th));
    let flat_color = v[0].color == v[1].color && v[1].color == v[2].color;
    let flat_uv = uv[0] == uv[1] && uv[1] == uv[2];
    let flat_texel = if flat_uv { tex.sample(uv[0].0, uv[0].1) } else { [0.0; 4] };
    let shade = |c: [f32; 4], t: [f32; 4]| -> [u8; 4] { std::array::from_fn(|i| (c[i] * t[i] / 255.0 + 0.5) as u8) };
    let solid = (flat_color && flat_uv).then(|| shade(color[0], flat_texel));
    if solid == Some([0; 4]) {
        return;
    }

    for y in y0..y1 {
        // The run of pixels in this row that is inside all three edges.
        let (mut from, mut to) = (0, x1 - x0);
        let row: [i64; 3] = std::array::from_fn(|i| edges[i].0 + edges[i].2 * (y - y0));
        for i in 0..3 {
            // Inside means row + step * x >= owns.
            let (step, need) = (edges[i].1, owns[i] - row[i]);
            if step > 0 {
                from = from.max(-(-need).div_euclid(step));
            } else if step < 0 {
                to = to.min((-need).div_euclid(-step) + 1);
            } else if need > 0 {
                to = 0;
            }
        }
        if from >= to {
            continue;
        }
        let start = y as usize * width + x0 as usize;
        let line = &mut pixels[start + from as usize..start + to as usize];
        if let Some(c) = solid {
            if c[3] == 255 {
                line.fill(Color32::from_rgba_premultiplied(c[0], c[1], c[2], 255));
            } else {
                line.iter_mut().for_each(|d| *d = blend(*d, c));
            }
            continue;
        }
        for (n, d) in line.iter_mut().enumerate() {
            let x = from + n as i64;
            let b = (row[1] + edges[1].1 * x) as f32 * inv;
            let c = (row[2] + edges[2].1 * x) as f32 * inv;
            let a = 1.0 - b - c;
            let tint = if flat_color { color[0] } else { std::array::from_fn(|i| color[0][i] * a + color[1][i] * b + color[2][i] * c) };
            let texel = if flat_uv { flat_texel } else { tex.sample(uv[0].0 * a + uv[1].0 * b + uv[2].0 * c, uv[0].1 * a + uv[1].1 * b + uv[2].1 * c) };
            *d = blend(*d, shade(tint, texel));
        }
    }
}

/// Put a color with premultiplied alpha over an opaque pixel.
fn blend(under: Color32, over: [u8; 4]) -> Color32 {
    if over[3] == 255 {
        return Color32::from_rgba_premultiplied(over[0], over[1], over[2], 255);
    }
    let keep = 255 - over[3] as u32;
    let u = under.to_array();
    let mix = |i: usize| (over[i] as u32 + (u[i] as u32 * keep + 127) / 255).min(255) as u8;
    Color32::from_rgba_premultiplied(mix(0), mix(1), mix(2), 255)
}

// ------------------------------------------------------------------ The window

#[cfg(windows)]
pub use window::run;

#[cfg(windows)]
mod window {
    use super::Canvas;
    use crate::Runner;
    use egui::{ViewportEvent, ViewportId, ViewportInfo};
    use egui_winit::winit::application::ApplicationHandler;
    use egui_winit::winit::event::WindowEvent;
    use egui_winit::winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
    use egui_winit::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use egui_winit::winit::window::{Window, WindowId};
    use egui_winit::ActionRequested;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    /// Fast enough to feel smooth, slow enough to leave the CPU for copying.
    const FRAME: Duration = Duration::from_millis(16);

    /// "Draw again at this time", sent by egui from any thread.
    struct Repaint(Instant);

    struct Open {
        window: Window,
        input: egui_winit::State,
        info: ViewportInfo,
        app: Runner,
    }

    struct Host<F> {
        ctx: egui::Context,
        viewport: egui::ViewportBuilder,
        make_app: Option<F>,
        open: Option<Open>,
        canvas: Canvas,
        next: Option<Instant>,
        shown: bool,
        error: Option<String>,
    }

    /// Open the window and run until it's closed.
    pub fn run(viewport: egui::ViewportBuilder, make_app: impl FnOnce(&egui::Context) -> Runner) -> Result<(), String> {
        let events = EventLoop::<Repaint>::with_user_event().build().map_err(|e| e.to_string())?;
        let ctx = egui::Context::default();
        let proxy = events.create_proxy();
        ctx.set_request_repaint_callback(move |info| {
            if let Some(at) = Instant::now().checked_add(info.delay) {
                let _ = proxy.send_event(Repaint(at));
            }
        });
        let mut host = Host { ctx, viewport, make_app: Some(make_app), open: None, canvas: Canvas::default(), next: None, shown: false, error: None };
        events.run_app(&mut host).map_err(|e| e.to_string())?;
        host.error.map_or(Ok(()), Err)
    }

    impl<F: FnOnce(&egui::Context) -> Runner> Host<F> {
        fn start(&mut self, events: &ActiveEventLoop) -> Result<(), String> {
            // Hidden until the first picture is ready, so it doesn't flash white.
            let window = egui_winit::create_window(&self.ctx, events, &self.viewport.clone().with_visible(false)).map_err(|e| e.to_string())?;
            let input = egui_winit::State::new(self.ctx.clone(), ViewportId::ROOT, events, Some(window.scale_factor() as f32), window.theme(), Some(4096));
            let mut info = ViewportInfo::default();
            egui_winit::update_viewport_info(&mut info, &self.ctx, &window, true);
            let Some(make_app) = self.make_app.take() else { return Ok(()) };
            let app = make_app(&self.ctx);
            self.open = Some(Open { window, input, info, app });
            self.next = Some(Instant::now());
            Ok(())
        }

        fn draw(&mut self, events: &ActiveEventLoop) {
            self.next = None;
            let Some(Open { window, input, info, app }) = &mut self.open else { return };
            egui_winit::update_viewport_info(info, &self.ctx, window, false);
            let mut raw = input.take_egui_input(window);
            raw.viewports = std::iter::once((ViewportId::ROOT, info.clone())).collect();
            let closing = info.close_requested();
            info.events.clear();

            let mut out = self.ctx.run_ui(raw, |ui| app.frame(ui));
            input.handle_platform_output(window, out.platform_output);

            for (id, deltas) in std::mem::take(&mut out.textures_delta.set) {
                deltas.iter().for_each(|d| self.canvas.set_texture(id, d));
            }
            let size = window.inner_size();
            if size.width > 0 && size.height > 0 {
                self.canvas.resize(size.width as usize, size.height as usize);
                let primitives = self.ctx.tessellate(out.shapes, out.pixels_per_point);
                self.canvas.paint(&primitives, out.pixels_per_point);
                show(window, &self.canvas);
            }
            for id in std::mem::take(&mut out.textures_delta.free) {
                self.canvas.free_texture(id);
            }
            if !self.shown {
                self.shown = true;
                window.set_visible(true);
                show(window, &self.canvas);
            }

            let commands = out.viewport_output.remove(&ViewportId::ROOT).map(|v| v.commands).unwrap_or_default();
            if closing && !commands.contains(&egui::ViewportCommand::CancelClose) {
                events.exit();
                return;
            }
            let mut actions = Vec::new();
            egui_winit::process_viewport_commands(&self.ctx, info, commands, window, &mut actions);
            for action in actions {
                match action {
                    ActionRequested::Screenshot(callback) => callback.complete(Arc::new(self.canvas.image())),
                    ActionRequested::Cut => input.egui_input_mut().events.push(egui::Event::Cut),
                    ActionRequested::Copy => input.egui_input_mut().events.push(egui::Event::Copy),
                    ActionRequested::Paste => {
                        if let Some(text) = input.clipboard_text().filter(|t| !t.is_empty()) {
                            input.egui_input_mut().events.push(egui::Event::Paste(text.replace("\r\n", "\n")));
                        }
                    }
                    ActionRequested::PaintWhileHidden => {}
                }
            }
            // A close asked for by the app is answered in the next frame.
            if info.close_requested() {
                self.next = Some(Instant::now());
            }
        }

        fn draw_by(&mut self, at: Instant) {
            self.next = Some(self.next.map_or(at, |n| n.min(at)));
        }
    }

    impl<F: FnOnce(&egui::Context) -> Runner> ApplicationHandler<Repaint> for Host<F> {
        fn resumed(&mut self, events: &ActiveEventLoop) {
            if self.open.is_none() {
                if let Err(e) = self.start(events) {
                    self.error = Some(e);
                    events.exit();
                }
            }
        }

        fn user_event(&mut self, _events: &ActiveEventLoop, Repaint(at): Repaint) {
            self.draw_by(at);
        }

        fn window_event(&mut self, events: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
            let Some(open) = &mut self.open else { return };
            match event {
                // Windows wants the picture again (another window was on top): the last one will do.
                WindowEvent::RedrawRequested => {
                    show(&open.window, &self.canvas);
                    return;
                }
                WindowEvent::CloseRequested => open.info.events.push(ViewportEvent::Close),
                _ => {}
            }
            let response = open.input.on_window_event(&open.window, &event);
            // While the window's edge is dragged Windows doesn't let the timer below run.
            if matches!(event, WindowEvent::Resized(_)) {
                self.draw(events);
            } else if response.repaint {
                self.draw_by(Instant::now() + FRAME / 4);
            }
        }

        fn about_to_wait(&mut self, events: &ActiveEventLoop) {
            if self.next.is_some_and(|at| at <= Instant::now()) {
                let began = Instant::now();
                self.draw(events);
                // Whatever asked for another frame straight away waits its turn.
                self.next = self.next.map(|at| at.max(began + FRAME));
            }
            events.set_control_flow(self.next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
        }
    }

    /// Put the picture in the window with GDI, which every Windows has.
    fn show(window: &Window, canvas: &Canvas) {
        use windows_sys::Win32::Graphics::Gdi::{GetDC, ReleaseDC, SetDIBitsToDevice, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS};
        let Ok(RawWindowHandle::Win32(handle)) = window.window_handle().map(|h| h.as_raw()) else { return };
        let (w, h) = (canvas.w as u32, canvas.h as u32);
        if w == 0 || h == 0 {
            return;
        }
        // GDI wants blue first.
        let bgr: Vec<u32> = canvas.pixels.iter().map(|c| u32::from_be_bytes([0, c.r(), c.g(), c.b()])).collect();
        let hwnd = handle.hwnd.get() as *mut core::ffi::c_void;
        unsafe {
            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32), // top row first
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let dc = GetDC(hwnd);
            if !dc.is_null() {
                SetDIBitsToDevice(dc, 0, 0, w, h, 0, 0, 0, h, bgr.as_ptr().cast(), &bmi, DIB_RGB_COLORS);
                ReleaseDC(hwnd, dc);
            }
        }
    }
}

// ------------------------------------------------------------------ Missing Windows parts

/// build.rs has some DLLs loaded only when they're first used. When one is missing, this answers
/// its functions with "not implemented" instead of letting Windows close the program.
#[cfg(all(windows, target_env = "msvc"))]
mod missing_dlls {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::E_NOTIMPL;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

    // From delayimp.h.
    const FAIL_LOAD_LIB: u32 = 3;
    const FAIL_GET_PROC: u32 = 4;

    type Hook = unsafe extern "system" fn(u32, *const c_void) -> *const c_void;

    /// The Visual C++ delay-load helper calls this by name.
    #[no_mangle]
    #[used]
    pub static __pfnDliFailureHook2: Hook = hook;

    unsafe extern "system" fn hook(notify: u32, _info: *const c_void) -> *const c_void {
        match notify {
            // Any module will do: this program has none of the functions, which leads to the next case.
            FAIL_LOAD_LIB => unsafe { GetModuleHandleW(std::ptr::null()) },
            FAIL_GET_PROC => not_implemented as *const c_void,
            _ => std::ptr::null(),
        }
    }

    extern "system" fn not_implemented() -> i32 {
        E_NOTIMPL
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, Rect};

    fn canvas(w: usize, h: usize) -> Canvas {
        let mut c = Canvas::default();
        c.resize(w, h);
        c.set_texture(TextureId::default(), &ImageDelta::full(ColorImage::filled([1, 1], Color32::WHITE), egui::TextureOptions::LINEAR));
        c
    }

    fn paint(c: &mut Canvas, clip: Rect, tris: &[[(f32, f32); 3]], color: Color32) {
        let mut mesh = egui::Mesh::default();
        for t in tris {
            for (x, y) in t {
                mesh.indices.push(mesh.vertices.len() as u32);
                mesh.vertices.push(Vertex { pos: pos2(*x, *y), uv: pos2(0.0, 0.0), color });
            }
        }
        c.paint(&[egui::ClippedPrimitive { clip_rect: clip, primitive: Primitive::Mesh(mesh) }], 1.0);
    }

    #[test]
    fn shared_edges_are_drawn_once() {
        // A see-through square made of triangles around an odd middle point, in both windings.
        let mut c = canvas(20, 20);
        let m = (9.3, 7.7);
        let (a, b, d, e) = ((2.0, 2.0), (18.0, 2.0), (18.0, 18.0), (2.0, 18.0));
        let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(20.0, 20.0));
        paint(&mut c, all, &[[a, b, m], [d, b, m], [d, e, m], [a, e, m]], Color32::from_rgba_premultiplied(100, 100, 100, 100));
        for y in 0..20 {
            for x in 0..20 {
                let inside = (2..18).contains(&x) && (2..18).contains(&y);
                assert_eq!(c.pixels[y * 20 + x].r(), if inside { 100 } else { 0 }, "pixel {x},{y}");
            }
        }
    }

    #[test]
    fn clipping_keeps_inside_the_window() {
        let mut c = canvas(10, 10);
        let clip = Rect::from_min_max(pos2(3.0, 4.0), pos2(500.0, 6.0));
        paint(&mut c, clip, &[[(-900.0, -900.0), (900.0, -900.0), (0.0, 900.0)]], Color32::WHITE);
        let lit = c.pixels.iter().filter(|p| p.r() == 255).count();
        assert_eq!(lit, 7 * 2);
    }

    #[test]
    fn part_of_a_texture_is_replaced() {
        let mut c = canvas(1, 1);
        let id = TextureId::Managed(7);
        c.set_texture(id, &ImageDelta::full(ColorImage::filled([4, 4], Color32::BLACK), egui::TextureOptions::NEAREST));
        c.set_texture(id, &ImageDelta::partial([1, 2], ColorImage::filled([2, 1], Color32::RED), egui::TextureOptions::NEAREST));
        let red: Vec<usize> = c.textures[&id].pixels.iter().enumerate().filter(|(_, p)| **p == Color32::RED).map(|(i, _)| i).collect();
        assert_eq!(red, vec![9, 10]);
    }
}
