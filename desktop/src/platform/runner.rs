//! Zero-spin native OpenGL + winit runner replacing `eframe`.
//!
//! Why this exists:
//! `eframe 0.33` forces `winit::event_loop::ControlFlow::Poll` whenever a repaint is pending.
//! When hiding a Windows HWND with `ShowWindow(SW_HIDE)`, Win32 synchronously dispatches
//! focus/move messages whose `egui_winit` responses schedule a repaint on a hidden HWND that
//! never receives `WM_PAINT`, trapping the main thread in a permanent 100% single-core CPU spin
//! (~8-10% total CPU).
//!
//! This runner maintains two hard invariants:
//! 1. `ControlFlow::Poll` is NEVER used anywhere (`Wait` or `WaitUntil` only).
//! 2. While `window_hidden == true`, all UI repaints are suppressed, GPU caches/textures are
//!    freed on transition to tray, the Win32 working set is trimmed once while parked, and
//!    the UI thread sleeps in kernel `WaitMessage()` at 0.0% CPU.

use std::ffi::CString;
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{ViewportCommand, ViewportId, ViewportInfo, ViewportOutput};
use egui_winit::ActionRequested;
use glow::HasContext as _;
use glutin::config::{ColorBufferType, Config, ConfigTemplateBuilder, GlConfig as _};
use glutin::context::{
    ContextApi, ContextAttributesBuilder, NotCurrentGlContext as _, PossiblyCurrentContext,
    PossiblyCurrentGlContext as _, Version,
};
use glutin::display::{GetGlDisplay as _, GlDisplay as _};
use glutin::surface::{GlSurface as _, Surface, SurfaceAttributesBuilder, SwapInterval, WindowSurface};
use glutin_winit::{ApiPreference, DisplayBuilder};
use raw_window_handle::HasWindowHandle as _;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{DeviceEvent, DeviceId, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Icon, Window, WindowAttributes, WindowId};


// Windows egui does not automatically inherit the OS CJK fallback chain. Load installed
// Chinese fonts explicitly so Simplified Chinese UI strings do not render as missing-glyph
// boxes. Keep the bundled Latin fonts first and append CJK fonts as per-glyph fallbacks.
#[cfg(target_os = "windows")]
fn install_windows_cjk_fonts(ctx: &egui::Context) {
    let candidates = [
        // Simplified Chinese fonts (preferred).
        r"C:\Windows\Fonts\msyh.ttc",
        r"C:\Windows\Fonts\simhei.ttf",
        r"C:\Windows\Fonts\simsun.ttc",
        r"C:\Windows\Fonts\Deng.ttf",
        // Japanese system fonts are useful fallbacks for shared Han characters.
        r"C:\Windows\Fonts\YuGothR.ttc",
        r"C:\Windows\Fonts\meiryo.ttc",
    ];

    let mut fonts = egui::FontDefinitions::default();
    let mut loaded = 0usize;

    for (index, path) in candidates.iter().enumerate() {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };

        let mut font_data = egui::FontData::from_owned(bytes);
        // TTC files are collections; index 0 is the regular face in the listed Windows fonts.
        font_data.index = 0;
        let name = format!("motly_system_cjk_{index}");
        fonts
            .font_data
            .insert(name.clone(), std::sync::Arc::new(font_data));

        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            fonts.families.entry(family).or_default().push(name.clone());
        }
        loaded += 1;
    }

    if loaded > 0 {
        ctx.set_fonts(fonts);
    }
}

#[cfg(not(target_os = "windows"))]
fn install_windows_cjk_fonts(_ctx: &egui::Context) {}

pub const MIN_WINDOW_WIDTH: f32 = 640.0;
pub const MIN_WINDOW_HEIGHT: f32 = 440.0;

static DETECTED_POTATO_HARDWARE: AtomicBool = AtomicBool::new(false);

/// Returns `true` when startup hardware inspection detected a software rasterizer,
/// legacy pre-3.0 / Sandy Bridge / GMA GPU, `<= 2` CPU hardware threads, or `< 3 GiB` RAM.
#[inline]
pub fn is_detected_potato_hardware() -> bool {
    DETECTED_POTATO_HARDWARE.load(Ordering::Relaxed)
}

/// Clamps requested logical `inner_size` and `min_inner_size` to fit comfortably within
/// the target monitor's logical dimensions (`90%` width × `86%` height, floored to `640×440`
/// unless the monitor itself is even smaller), ensuring frameless window controls never
/// spawn off-screen on `1024×600` netbooks or `1366×768` @ 125% (`1092×614`) displays.
pub(crate) fn clamp_window_sizes_to_monitor(
    requested_inner: [f32; 2],
    requested_min: [f32; 2],
    monitor_physical_px: Option<(u32, u32)>,
    scale_factor: f64,
) -> ([f32; 2], [f32; 2]) {
    let (inner_w, inner_h) = match monitor_physical_px {
        Some((phys_w, phys_h)) if phys_w > 0 && phys_h > 0 => {
            let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
                scale_factor
            } else {
                1.0
            };
            let mon_w = (f64::from(phys_w) / scale) as f32;
            let mon_h = (f64::from(phys_h) / scale) as f32;
            let max_w = (mon_w * 0.90).max(MIN_WINDOW_WIDTH).min(mon_w);
            let max_h = (mon_h * 0.86).max(MIN_WINDOW_HEIGHT).min(mon_h);
            (requested_inner[0].min(max_w), requested_inner[1].min(max_h))
        }
        _ => (requested_inner[0], requested_inner[1]),
    };
    let min_w = requested_min[0].min(inner_w);
    let min_h = requested_min[1].min(inner_h);
    ([inner_w, inner_h], [min_w, min_h])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GlConfigCandidate {
    pub num_samples: u8,
    pub rgb_888: bool,
    pub alpha_size: u8,
    pub hardware_accelerated: bool,
}

/// Scores an OpenGL framebuffer configuration (higher is better):
/// - Strongly prefers `num_samples == 0` so old Intel HD 2000/3000 / GMA drivers never
///   accidentally pick an 8×/16× MSAA pixel format that destroys fill-rate.
/// - Prefers 24-bit `Rgb { r_size: 8, g_size: 8, b_size: 8 }` + `alpha_size == 8`.
pub(crate) fn score_gl_config(c: GlConfigCandidate) -> i32 {
    let msaa_score = if c.num_samples == 0 {
        10_000
    } else {
        1_000 - i32::from(c.num_samples) * 20
    };
    let rgb_score = if c.rgb_888 { 500 } else { 0 };
    let alpha_score = if c.alpha_size == 8 {
        200
    } else if c.alpha_size > 0 {
        50
    } else {
        0
    };
    let hw_score = if c.hardware_accelerated { 10 } else { 0 };
    msaa_score + rgb_score + alpha_score + hw_score
}

pub(crate) fn parse_gl_major_minor(version_str: &str) -> Option<(u32, u32)> {
    for token in version_str.split_whitespace() {
        let cleaned = token.trim_matches(|c: char| !c.is_ascii_digit() && c != '.');
        let mut parts = cleaned.split('.');
        if let (Some(maj_s), Some(min_s)) = (parts.next(), parts.next()) {
            if !maj_s.is_empty() && !min_s.is_empty() {
                let min_digits: String = min_s.chars().take_while(|c| c.is_ascii_digit()).collect();
                if let (Ok(maj), Ok(min)) = (maj_s.parse::<u32>(), min_digits.parse::<u32>()) {
                    return Some((maj, min));
                }
            }
        }
    }
    None
}

fn contains_token_prefix_ci(lower_haystack: &str, lower_prefix: &str) -> bool {
    let bytes = lower_haystack.as_bytes();
    for (idx, _) in lower_haystack.match_indices(lower_prefix) {
        if idx == 0 || !bytes[idx - 1].is_ascii_alphabetic() {
            return true;
        }
    }
    false
}

/// Returns `true` when `GL_RENDERER` or `GL_VERSION` identifies a software rasterizer
/// or legacy iGPU (`GDI Generic`, `Microsoft Basic`, `llvmpipe`, `softpipe`, `SVGA3D`,
/// `GMA`, `HD Graphics 2000`, `HD Graphics 3000`, or OpenGL `< 3.0`).
pub(crate) fn is_potato_gl_renderer(renderer: &str, version: &str) -> bool {
    let r = renderer.to_ascii_lowercase();
    const SUBSTRINGS: &[&str] = &[
        "gdi generic",
        "microsoft basic",
        "llvmpipe",
        "softpipe",
        "swrast",
        "svga3d",
        "hd graphics 2000",
        "hd graphics 3000",
    ];
    if SUBSTRINGS.iter().any(|needle| r.contains(needle)) {
        return true;
    }
    if contains_token_prefix_ci(&r, "gma") {
        return true;
    }
    if let Some((major, _)) = parse_gl_major_minor(version) {
        if major < 3 {
            return true;
        }
    }
    false
}

pub(crate) fn evaluate_potato_hardware(
    gl_renderer: &str,
    gl_version: &str,
    cpu_threads: usize,
    total_ram_bytes: Option<u64>,
) -> bool {
    if is_potato_gl_renderer(gl_renderer, gl_version) {
        return true;
    }
    if cpu_threads > 0 && cpu_threads <= 2 {
        return true;
    }
    if let Some(ram) = total_ram_bytes {
        if ram > 0 && ram < 3 * 1024 * 1024 * 1024 {
            return true;
        }
    }
    false
}

#[cfg(target_os = "windows")]
fn total_physical_ram_bytes() -> Option<u64> {
    unsafe {
        use windows_sys::Win32::System::ProcessStatus::{
            K32GetPerformanceInfo, PERFORMANCE_INFORMATION,
        };
        let mut info: PERFORMANCE_INFORMATION = std::mem::zeroed();
        let cb = std::mem::size_of::<PERFORMANCE_INFORMATION>() as u32;
        info.cb = cb;
        if K32GetPerformanceInfo(&mut info, cb) != 0 && info.PageSize > 0 && info.PhysicalTotal > 0
        {
            Some((info.PhysicalTotal as u64).saturating_mul(info.PageSize as u64))
        } else {
            None
        }
    }
}

#[cfg(target_os = "linux")]
fn total_physical_ram_bytes() -> Option<u64> {
    let meminfo = std::fs::read_to_string("/proc/meminfo").ok()?;
    for line in meminfo.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            let kb_str = rest.split_whitespace().next()?;
            let kb = kb_str.parse::<u64>().ok()?;
            return Some(kb.saturating_mul(1024));
        }
    }
    None
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn total_physical_ram_bytes() -> Option<u64> {
    None
}

struct NoMatchingGlConfig;

fn pick_best_gl_config(configs: Box<dyn Iterator<Item = Config> + '_>) -> Option<Config> {
    let mut best: Option<(i32, Config)> = None;
    for cfg in configs {
        let candidate = GlConfigCandidate {
            num_samples: cfg.num_samples(),
            rgb_888: matches!(
                cfg.color_buffer_type(),
                Some(ColorBufferType::Rgb {
                    r_size: 8,
                    g_size: 8,
                    b_size: 8,
                })
            ),
            alpha_size: cfg.alpha_size(),
            hardware_accelerated: cfg.hardware_accelerated(),
        };
        let score = score_gl_config(candidate);
        let is_better = match &best {
            None => true,
            Some((best_score, _)) => score > *best_score,
        };
        if is_better {
            best = Some((score, cfg));
        }
    }
    best.map(|(_, cfg)| cfg)
}

fn try_build_gl_display(
    event_loop: &ActiveEventLoop,
    attrs: WindowAttributes,
    template: ConfigTemplateBuilder,
    api_pref: ApiPreference,
) -> Result<(Option<Window>, Config), String> {
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        DisplayBuilder::new()
            .with_preference(api_pref)
            .with_window_attributes(Some(attrs))
            .build(event_loop, template, |configs| match pick_best_gl_config(configs) {
                Some(cfg) => cfg,
                None => std::panic::resume_unwind(Box::new(NoMatchingGlConfig)),
            })
    }));
    match res {
        Ok(Ok(pair)) => Ok(pair),
        Ok(Err(e)) => Err(format!("{e}")),
        Err(payload) => {
            if payload.is::<NoMatchingGlConfig>() {
                Err("No compatible OpenGL configuration yielded by display driver".to_string())
            } else {
                std::panic::resume_unwind(payload);
            }
        }
    }
}

#[derive(Debug, Clone)]
pub enum RunnerEvent {
    RequestRepaint(Instant),
    WakeFromTray,
}

pub struct NativeWindowConfig {
    pub title: String,
    pub inner_size: [f32; 2],
    pub min_inner_size: [f32; 2],
    pub decorations: bool,
    pub icon_rgba: Option<(Vec<u8>, u32, u32)>,
}

pub trait NativeApp {
    fn update(&mut self, ctx: &egui::Context, window: &Window);
    fn take_hide_request(&mut self) -> bool;
    fn should_close_to_tray(&self) -> bool;
    fn explicit_quit_requested(&self) -> bool;
    fn on_hide_to_tray(&mut self, ctx: &egui::Context, window: &Window);
    fn on_restore_from_tray(&mut self);
    fn on_exit(&mut self);
}

pub type AppFactory = Box<
    dyn FnOnce(
        &egui::Context,
        &Window,
        Arc<dyn Fn() + Send + Sync>,
    ) -> Box<dyn NativeApp>,
>;

// Drop order matters: GL context & surface MUST be destroyed BEFORE the native Window!
struct GlState {
    gl_context: Option<PossiblyCurrentContext>,
    gl_surface: Surface<WindowSurface>,
    gl: Arc<glow::Context>,
    window: Window,
}

impl GlState {
    fn create(event_loop: &ActiveEventLoop, cfg: &mut NativeWindowConfig) -> Result<Self, String> {
        let monitor = event_loop
            .primary_monitor()
            .or_else(|| event_loop.available_monitors().next());
        let (monitor_px, monitor_scale) = match monitor {
            Some(mon) => {
                let sz = mon.size();
                (Some((sz.width, sz.height)), mon.scale_factor())
            }
            None => (None, 1.0),
        };
        let (clamped_inner, clamped_min) = clamp_window_sizes_to_monitor(
            cfg.inner_size,
            cfg.min_inner_size,
            monitor_px,
            monitor_scale,
        );

        let mut attrs = WindowAttributes::default()
            .with_title(cfg.title.clone())
            .with_decorations(cfg.decorations)
            .with_resizable(true)
            .with_inner_size(LogicalSize::new(
                f64::from(clamped_inner[0]),
                f64::from(clamped_inner[1]),
            ))
            .with_min_inner_size(LogicalSize::new(
                f64::from(clamped_min[0]),
                f64::from(clamped_min[1]),
            ))
            .with_visible(false);

        if let Some((rgba, w, h)) = cfg.icon_rgba.take() {
            if let Ok(icon) = Icon::from_rgba(rgba, w, h) {
                attrs = attrs.with_window_icon(Some(icon));
            }
        }

        Self::create_with_api_pref(event_loop, attrs.clone(), ApiPreference::FallbackEgl).or_else(
            |primary_err| {
                Self::create_with_api_pref(event_loop, attrs, ApiPreference::PreferEgl).map_err(
                    |egl_err| format!("{primary_err} (EGL fallback: {egl_err})"),
                )
            },
        )
    }

    fn create_with_api_pref(
        event_loop: &ActiveEventLoop,
        attrs: WindowAttributes,
        api_pref: ApiPreference,
    ) -> Result<Self, String> {
        let strict_template = ConfigTemplateBuilder::new()
            .prefer_hardware_accelerated(None)
            .with_depth_size(0)
            .with_stencil_size(0)
            .with_transparency(false);

        let (window, gl_config) =
            try_build_gl_display(event_loop, attrs.clone(), strict_template, api_pref).or_else(
                |strict_err| {
                    try_build_gl_display(
                        event_loop,
                        attrs.clone(),
                        ConfigTemplateBuilder::default(),
                        api_pref,
                    )
                    .map_err(|fallback_err| {
                        format!(
                            "DisplayBuilder failed (strict: {strict_err}; default: {fallback_err})"
                        )
                    })
                },
            )?;

        let window = match window {
            Some(w) => w,
            None => glutin_winit::finalize_window(event_loop, attrs, &gl_config)
                .map_err(|e| format!("finalize_window failed: {e}"))?,
        };

        let raw_wh = window
            .window_handle()
            .map_err(|e| format!("window_handle failed: {e}"))?
            .as_raw();

        let candidate_apis: [(&str, ContextApi); 6] = [
            ("OpenGl(default)", ContextApi::OpenGl(None)),
            ("OpenGl(3.0)", ContextApi::OpenGl(Some(Version::new(3, 0)))),
            ("OpenGl(2.1)", ContextApi::OpenGl(Some(Version::new(2, 1)))),
            ("OpenGl(2.0)", ContextApi::OpenGl(Some(Version::new(2, 0)))),
            ("Gles(default)", ContextApi::Gles(None)),
            ("Gles(2.0)", ContextApi::Gles(Some(Version::new(2, 0)))),
        ];

        let gl_display = gl_config.display();
        let mut first_ctx_err = String::new();
        let mut last_ctx_err = String::new();
        let mut created_ctx = None;
        for (label, api) in candidate_apis {
            let ctx_attrs = ContextAttributesBuilder::new()
                .with_context_api(api)
                .build(Some(raw_wh));
            match unsafe { gl_display.create_context(&gl_config, &ctx_attrs) } {
                Ok(ctx) => {
                    created_ctx = Some(ctx);
                    break;
                }
                Err(err) => {
                    let msg = format!("{label}: {err}");
                    if first_ctx_err.is_empty() {
                        first_ctx_err.clone_from(&msg);
                    }
                    last_ctx_err = msg;
                }
            }
        }
        let not_current = created_ctx.ok_or_else(|| {
            format!("GL create_context failed ({first_ctx_err}; final fallback {last_ctx_err})")
        })?;

        let (w_px, h_px): (u32, u32) = window.inner_size().into();
        let surf_attrs = SurfaceAttributesBuilder::<WindowSurface>::new().build(
            raw_wh,
            NonZeroU32::new(w_px.max(1)).unwrap(),
            NonZeroU32::new(h_px.max(1)).unwrap(),
        );
        let gl_surface = unsafe {
            gl_display
                .create_window_surface(&gl_config, &surf_attrs)
                .map_err(|e| format!("create_window_surface failed: {e}"))?
        };
        let gl_context = not_current
            .make_current(&gl_surface)
            .map_err(|e| format!("make_current failed: {e}"))?;

        let _ = gl_surface.set_swap_interval(&gl_context, SwapInterval::Wait(NonZeroU32::MIN));

        let gl = unsafe {
            Arc::new(glow::Context::from_loader_function(|s| {
                let cstr = CString::new(s).expect("valid C proc name");
                gl_display.get_proc_address(&cstr)
            }))
        };

        let gl_renderer = unsafe { gl.get_parameter_string(glow::RENDERER) };
        let gl_version = unsafe { gl.get_parameter_string(glow::VERSION) };

        if let Some((major, _)) = parse_gl_major_minor(&gl_version) {
            if major < 2 {
                let _ = gl_context.make_not_current();
                return Err(format!(
                    "OpenGL 2.0+ or OpenGL ES 2.0+ is required, but driver reported '{gl_version}' on '{gl_renderer}'"
                ));
            }
        }

        let cpu_threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let potato = evaluate_potato_hardware(
            &gl_renderer,
            &gl_version,
            cpu_threads,
            total_physical_ram_bytes(),
        );
        DETECTED_POTATO_HARDWARE.store(potato, Ordering::Relaxed);
        if potato {
            crate::ui::widgets::set_low_spec_enabled(true);
        }

        Ok(Self {
            gl_context: Some(gl_context),
            gl_surface,
            gl,
            window,
        })
    }

    fn resize(&self, physical_size: winit::dpi::PhysicalSize<u32>) {
        if physical_size.width == 0 || physical_size.height == 0 {
            return;
        }
        if let Some(ref ctx) = self.gl_context {
            let w = NonZeroU32::new(physical_size.width).unwrap();
            let h = NonZeroU32::new(physical_size.height).unwrap();
            self.gl_surface.resize(ctx, w, h);
        }
    }

    fn swap_buffers(&self) {
        if let Some(ref ctx) = self.gl_context {
            let _ = self.gl_surface.swap_buffers(ctx);
        }
    }

    fn release_context(&mut self) {
        if let Some(ctx) = self.gl_context.take() {
            let _ = ctx.make_not_current();
        }
    }
}

struct ActiveRunner {
    gl_state: GlState,
    egui_ctx: egui::Context,
    egui_winit: egui_winit::State,
    painter: egui_glow::Painter,
    viewport_info: ViewportInfo,
    app: Box<dyn NativeApp>,
    next_repaint: Option<Instant>,
    redraw_queued: bool,
    first_frame_shown: bool,
    #[cfg(feature = "demo-capture")]
    frame_count: u64,
    #[cfg(feature = "demo-capture")]
    screenshot_saved: bool,
}

pub struct MotlyRunner {
    cfg: NativeWindowConfig,
    factory: Option<AppFactory>,
    proxy: EventLoopProxy<RunnerEvent>,
    window_hidden: Arc<AtomicBool>,
    state: Option<ActiveRunner>,
    startup_error: Option<String>,
}

impl MotlyRunner {
    fn enter_tray_mode(st: &mut ActiveRunner, hidden: &Arc<AtomicBool>, event_loop: &ActiveEventLoop) {
        if hidden.load(Ordering::Acquire) {
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }
        hidden.store(true, Ordering::Release);
        st.next_repaint = None;
        st.redraw_queued = false;

        // Release transient GPU/RAM UI caches cleanly BEFORE sleeping in tray.
        st.app.on_hide_to_tray(&st.egui_ctx, &st.gl_state.window);
        let delta = {
            let tex_mgr = st.egui_ctx.tex_manager();
            let mut tm = tex_mgr.write();
            tm.take_delta()
        };
        for id in delta.free {
            st.painter.free_texture(id);
        }
        unsafe {
            st.gl_state.gl.flush();
        }
        st.gl_state.window.set_visible(false);
        event_loop.set_control_flow(ControlFlow::Wait);

        // Trim UI working set ONCE after the window is hidden and ControlFlow::Wait is active,
        // ONLY when audio is paused/idle so active rodio/symphonia decoders never page-fault on HDDs.
        let idle_for_trim = !crate::audio::headless::is_headless_playing_global();
        #[cfg(target_os = "windows")]
        if idle_for_trim {
            unsafe {
                use windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet;
                use windows_sys::Win32::System::Threading::GetCurrentProcess;
                let _ = K32EmptyWorkingSet(GetCurrentProcess());
            }
        }
        #[cfg(not(target_os = "windows"))]
        let _ = idle_for_trim;
    }

    fn restore_from_tray(st: &mut ActiveRunner, hidden: &Arc<AtomicBool>) {
        hidden.store(false, Ordering::Release);
        st.gl_state.window.set_visible(true);
        st.gl_state.window.focus_window();
        st.app.on_restore_from_tray();
        st.next_repaint = Some(Instant::now());
        if !st.redraw_queued {
            st.redraw_queued = true;
            st.gl_state.window.request_redraw();
        }
    }

    fn paint_frame(
        st: &mut ActiveRunner,
        hidden: &Arc<AtomicBool>,
        event_loop: &ActiveEventLoop,
    ) {
        st.redraw_queued = false;
        if hidden.load(Ordering::Acquire) {
            return;
        }
        if st.app.explicit_quit_requested() {
            st.app.on_exit();
            st.painter.destroy();
            event_loop.exit();
            return;
        }

        let win = &st.gl_state.window;
        egui_winit::update_viewport_info(&mut st.viewport_info, &st.egui_ctx, win, false);
        let raw_input = st.egui_winit.take_egui_input(win);

        let full_output = st.egui_ctx.run(raw_input, |ctx| {
            st.app.update(ctx, win);
        });

        let egui::FullOutput {
            platform_output,
            textures_delta,
            shapes,
            pixels_per_point,
            viewport_output,
        } = full_output;

        st.egui_winit.handle_platform_output(win, platform_output);

        let mut close_cmd = false;
        let mut cancel_close = false;
        let mut actions_requested: Vec<ActionRequested> = Vec::new();
        for (_, ViewportOutput { commands, .. }) in viewport_output {
            let mut filtered = Vec::with_capacity(commands.len());
            for cmd in commands {
                match cmd {
                    ViewportCommand::Close => close_cmd = true,
                    ViewportCommand::CancelClose => cancel_close = true,
                    other => filtered.push(other),
                }
            }
            egui_winit::process_viewport_commands(
                &st.egui_ctx,
                &mut st.viewport_info,
                filtered,
                win,
                &mut actions_requested,
            );
        }
        st.viewport_info.events.clear();

        for action in actions_requested {
            match action {
                ActionRequested::Cut => {
                    st.egui_winit.egui_input_mut().events.push(egui::Event::Cut);
                }
                ActionRequested::Copy => {
                    st.egui_winit.egui_input_mut().events.push(egui::Event::Copy);
                }
                ActionRequested::Paste => {
                    if let Some(text) = st.egui_winit.clipboard_text() {
                        let norm = text.replace("\r\n", "\n");
                        if !norm.is_empty() {
                            st.egui_winit
                                .egui_input_mut()
                                .events
                                .push(egui::Event::Paste(norm));
                        }
                    }
                }
                ActionRequested::Screenshot(user_data) => {
                    let dims: [u32; 2] = win.inner_size().into();
                    let image = st.painter.read_screen_rgba(dims);
                    st.egui_winit
                        .egui_input_mut()
                        .events
                        .push(egui::Event::Screenshot {
                            viewport_id: ViewportId::ROOT,
                            user_data,
                            image: Arc::new(image),
                        });
                }
            }
        }

        if st.app.take_hide_request()
            || (close_cmd && !cancel_close && st.app.should_close_to_tray() && !st.app.explicit_quit_requested())
        {
            for &id in &textures_delta.free {
                st.painter.free_texture(id);
            }
            Self::enter_tray_mode(st, hidden, event_loop);
            return;
        }

        if close_cmd && !cancel_close {
            for &id in &textures_delta.free {
                st.painter.free_texture(id);
            }
            st.app.on_exit();
            st.painter.destroy();
            event_loop.exit();
            return;
        }

        let dims: [u32; 2] = win.inner_size().into();
        if dims[0] > 0 && dims[1] > 0 && win.is_minimized() != Some(true) {
            let clipped = st.egui_ctx.tessellate(shapes, pixels_per_point);
            st.painter.clear(dims, [0.03, 0.03, 0.05, 1.0]);
            st.painter
                .paint_and_update_textures(dims, pixels_per_point, &clipped, &textures_delta);
            st.gl_state.swap_buffers();

            if !st.first_frame_shown {
                st.first_frame_shown = true;
                win.set_visible(true);
            }

            #[cfg(feature = "demo-capture")]
            {
                st.frame_count += 1;
                if !st.screenshot_saved && st.frame_count >= 4 {
                    if let Ok(path) = std::env::var("EFRAME_SCREENSHOT_TO") {
                        st.screenshot_saved = true;
                        let img = st.painter.read_screen_rgba(dims);
                        let mut raw = Vec::with_capacity(img.pixels.len() * 4);
                        for px in img.pixels {
                            raw.push(px.r());
                            raw.push(px.g());
                            raw.push(px.b());
                            raw.push(px.a());
                        }
                        let _ = image::save_buffer(
                            &path,
                            &raw,
                            img.size[0] as u32,
                            img.size[1] as u32,
                            image::ColorType::Rgba8,
                        );
                        st.app.on_exit();
                        st.painter.destroy();
                        st.gl_state.release_context();
                        event_loop.exit();
                    }
                }
            }
        } else {
            for &id in &textures_delta.free {
                st.painter.free_texture(id);
            }
        }
    }
}

impl ApplicationHandler<RunnerEvent> for MotlyRunner {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }
        let mut gl_state = match GlState::create(event_loop, &mut self.cfg) {
            Ok(s) => s,
            Err(err) => {
                self.startup_error = Some(err);
                event_loop.exit();
                return;
            }
        };

        let dither = !is_detected_potato_hardware();
        let painter_res = egui_glow::Painter::new(gl_state.gl.clone(), "", None, dither)
            .or_else(|_| {
                egui_glow::Painter::new(
                    gl_state.gl.clone(),
                    "",
                    Some(egui_glow::ShaderVersion::Gl120),
                    false,
                )
            })
            .or_else(|_| {
                egui_glow::Painter::new(
                    gl_state.gl.clone(),
                    "",
                    Some(egui_glow::ShaderVersion::Es100),
                    false,
                )
            });
        let painter = match painter_res {
            Ok(p) => p,
            Err(err) => {
                gl_state.release_context();
                self.startup_error = Some(format!("egui_glow::Painter::new failed: {err}"));
                event_loop.exit();
                return;
            }
        };

        let egui_ctx = egui::Context::default();
        install_windows_cjk_fonts(&egui_ctx);
        let max_tex = painter.max_texture_side();
        let egui_winit = egui_winit::State::new(
            egui_ctx.clone(),
            ViewportId::ROOT,
            event_loop,
            Some(gl_state.window.scale_factor() as f32),
            event_loop.system_theme(),
            Some(max_tex),
        );

        let mut viewport_info = ViewportInfo::default();
        egui_winit::update_viewport_info(&mut viewport_info, &egui_ctx, &gl_state.window, true);
        let ppp = egui_winit::pixels_per_point(&egui_ctx, &gl_state.window);
        egui_ctx.input_mut(|i| {
            i.pixels_per_point = ppp;
            i.raw.viewports.insert(ViewportId::ROOT, viewport_info.clone());
        });

        let proxy_repaint = self.proxy.clone();
        let hidden_repaint = self.window_hidden.clone();
        egui_ctx.set_request_repaint_callback(move |info| {
            if !hidden_repaint.load(Ordering::Acquire) {
                let when = Instant::now() + info.delay;
                let _ = proxy_repaint.send_event(RunnerEvent::RequestRepaint(when));
            }
        });

        let tray_proxy = self.proxy.clone();
        let wake_tray: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            let _ = tray_proxy.send_event(RunnerEvent::WakeFromTray);
        });

        let factory = self.factory.take().expect("AppFactory called once");
        let app = factory(&egui_ctx, &gl_state.window, wake_tray);

        // Clear framebuffer to dark obsidian and swap once BEFORE showing to eliminate white flash.
        let init_dims: [u32; 2] = gl_state.window.inner_size().into();
        if init_dims[0] > 0 && init_dims[1] > 0 {
            painter.clear(init_dims, [0.03, 0.03, 0.05, 1.0]);
            gl_state.swap_buffers();
        }
        gl_state.window.set_visible(true);
        gl_state.window.request_redraw();

        self.state = Some(ActiveRunner {
            gl_state,
            egui_ctx,
            egui_winit,
            painter,
            viewport_info,
            app,
            next_repaint: Some(Instant::now()),
            redraw_queued: true,
            first_frame_shown: false,
            #[cfg(feature = "demo-capture")]
            frame_count: 0,
            #[cfg(feature = "demo-capture")]
            screenshot_saved: false,
        });
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        let Some(st) = self.state.as_mut() else {
            return;
        };
        if self.window_hidden.load(Ordering::Acquire) {
            st.next_repaint = None;
            st.redraw_queued = false;
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }
        if matches!(cause, StartCause::ResumeTimeReached { .. }) {
            st.next_repaint = None;
            if !st.redraw_queued {
                st.redraw_queued = true;
                st.gl_state.window.request_redraw();
            }
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: RunnerEvent) {
        let Some(st) = self.state.as_mut() else {
            return;
        };
        match event {
            RunnerEvent::RequestRepaint(when) => {
                if self.window_hidden.load(Ordering::Acquire) {
                    return;
                }
                match st.next_repaint {
                    None => st.next_repaint = Some(when),
                    Some(prev) if when < prev => st.next_repaint = Some(when),
                    _ => {}
                }
            }
            RunnerEvent::WakeFromTray => {
                if st.app.explicit_quit_requested() {
                    st.app.on_exit();
                    st.painter.destroy();
                    event_loop.exit();
                    return;
                }
                if self.window_hidden.load(Ordering::Acquire) {
                    Self::restore_from_tray(st, &self.window_hidden);
                } else {
                    if st.gl_state.window.is_visible() == Some(false) {
                        st.gl_state.window.set_visible(true);
                        st.gl_state.window.focus_window();
                        st.app.on_restore_from_tray();
                    }
                    st.next_repaint = Some(Instant::now());
                    if !st.redraw_queued {
                        st.redraw_queued = true;
                        st.gl_state.window.request_redraw();
                    }
                }
            }
        }
    }

    fn device_event(&mut self, event_loop: &ActiveEventLoop, _: DeviceId, _: DeviceEvent) {
        // WindowEvent::CursorMoved delivers exact client-area pointer coordinates; disable raw
        // WM_INPUT device events so moving the mouse outside the window stops waking the loop.
        event_loop.listen_device_events(winit::event_loop::DeviceEvents::Never);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(st) = self.state.as_mut() else {
            return;
        };

        if matches!(event, WindowEvent::Destroyed) {
            st.app.on_exit();
            st.painter.destroy();
            event_loop.exit();
            return;
        }

        if matches!(event, WindowEvent::CloseRequested) {
            if st.app.should_close_to_tray() && !st.app.explicit_quit_requested() {
                Self::enter_tray_mode(st, &self.window_hidden, event_loop);
            } else {
                st.app.on_exit();
                st.painter.destroy();
                event_loop.exit();
            }
            return;
        }

        // Critical: while hidden in System Tray, ignore ALL focus/move/occlusion/redraw events!
        if self.window_hidden.load(Ordering::Acquire) {
            return;
        }

        if let WindowEvent::Resized(size) = &event {
            st.gl_state.resize(*size);
        }

        if matches!(event, WindowEvent::RedrawRequested) {
            Self::paint_frame(st, &self.window_hidden, event_loop);
            return;
        }

        let resp = st.egui_winit.on_window_event(&st.gl_state.window, &event);
        if resp.repaint && st.gl_state.window.is_minimized() != Some(true) {
            st.next_repaint = Some(Instant::now());
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(st) = self.state.as_mut() else {
            return;
        };

        if st.app.explicit_quit_requested() {
            st.app.on_exit();
            st.painter.destroy();
            event_loop.exit();
            return;
        }

        if self.window_hidden.load(Ordering::Acquire) || st.gl_state.window.is_minimized() == Some(true)
        {
            st.next_repaint = None;
            st.redraw_queued = false;
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }

        if let Some(when) = st.next_repaint {
            let now = Instant::now();
            if when <= now {
                st.next_repaint = None;
                if !st.redraw_queued {
                    st.redraw_queued = true;
                    st.gl_state.window.request_redraw();
                }
                event_loop.set_control_flow(ControlFlow::Wait);
            } else {
                // Keep reasonable minimum gap so tiny floating timers never hot-spin.
                let target = when.max(now + Duration::from_millis(8));
                event_loop.set_control_flow(ControlFlow::WaitUntil(target));
            }
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(mut st) = self.state.take() {
            st.app.on_exit();
            st.painter.destroy();
            st.gl_state.release_context();
        }
    }
}

pub fn run_native_app(
    cfg: NativeWindowConfig,
    window_hidden: Arc<AtomicBool>,
    factory: AppFactory,
) -> Result<(), String> {
    let event_loop = EventLoop::<RunnerEvent>::with_user_event()
        .build()
        .map_err(|e| format!("Failed to create event loop: {e}"))?;
    let proxy = event_loop.create_proxy();

    let mut runner = MotlyRunner {
        cfg,
        factory: Some(factory),
        proxy,
        window_hidden,
        state: None,
        startup_error: None,
    };

    event_loop
        .run_app(&mut runner)
        .map_err(|e| format!("Event loop error: {e}"))?;

    if let Some(err) = runner.startup_error {
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_clamping_fits_1366x768_at_125_percent_dpi() {
        let (inner, min) =
            clamp_window_sizes_to_monitor([1180.0, 760.0], [640.0, 440.0], Some((1366, 768)), 1.25);
        // Logical monitor is 1092.8 × 614.4 -> 90%×86% = 983.52 × 528.384.
        assert!((inner[0] - 983.52).abs() < 0.05, "unexpected inner_w: {}", inner[0]);
        assert!((inner[1] - 528.384).abs() < 0.05, "unexpected inner_h: {}", inner[1]);
        assert_eq!(min, [640.0, 440.0]);
        assert!(min[0] <= inner[0] && min[1] <= inner[1]);

        // Even if a caller passes a larger min_inner_size, min is clamped <= inner_size.
        let (inner2, min2) =
            clamp_window_sizes_to_monitor([1180.0, 760.0], [860.0, 540.0], Some((1366, 768)), 1.25);
        assert_eq!(min2[0], 860.0);
        assert!((min2[1] - inner2[1]).abs() < 1e-4);
    }

    #[test]
    fn window_clamping_handles_1024x600_netbook_and_1920x1080_desktop() {
        // 1024×600 netbook @ 100%: clamped to 921.6 × 516.0.
        let (inner_netbook, min_netbook) =
            clamp_window_sizes_to_monitor([1180.0, 760.0], [640.0, 440.0], Some((1024, 600)), 1.0);
        assert!((inner_netbook[0] - 921.6).abs() < 0.05);
        assert!((inner_netbook[1] - 516.0).abs() < 0.05);
        assert_eq!(min_netbook, [640.0, 440.0]);

        // 1920×1080 desktop @ 100%: 1180×760 fits comfortably inside 1728×928.8 -> untouched.
        let (inner_fhd, min_fhd) =
            clamp_window_sizes_to_monitor([1180.0, 760.0], [640.0, 440.0], Some((1920, 1080)), 1.0);
        assert_eq!(inner_fhd, [1180.0, 760.0]);
        assert_eq!(min_fhd, [640.0, 440.0]);

        // Unknown/headless monitor: preserves requested dimensions.
        let (inner_none, min_none) =
            clamp_window_sizes_to_monitor([1180.0, 760.0], [640.0, 440.0], None, 1.0);
        assert_eq!(inner_none, [1180.0, 760.0]);
        assert_eq!(min_none, [640.0, 440.0]);
    }

    #[test]
    fn gl_config_scorer_prefers_msaa_free_rgba8_pixel_format() {
        let ideal = GlConfigCandidate {
            num_samples: 0,
            rgb_888: true,
            alpha_size: 8,
            hardware_accelerated: true,
        };
        let msaa_8x = GlConfigCandidate {
            num_samples: 8,
            rgb_888: true,
            alpha_size: 8,
            hardware_accelerated: true,
        };
        let no_alpha = GlConfigCandidate {
            num_samples: 0,
            rgb_888: true,
            alpha_size: 0,
            hardware_accelerated: true,
        };
        let rgb565 = GlConfigCandidate {
            num_samples: 0,
            rgb_888: false,
            alpha_size: 0,
            hardware_accelerated: true,
        };

        assert!(score_gl_config(ideal) > score_gl_config(no_alpha));
        assert!(score_gl_config(no_alpha) > score_gl_config(rgb565));
        assert!(score_gl_config(rgb565) > score_gl_config(msaa_8x));
    }

    #[test]
    fn potato_gl_renderer_detects_software_and_legacy_gpus_without_false_positives() {
        assert!(is_potato_gl_renderer("GDI Generic", "1.1.0"));
        assert!(is_potato_gl_renderer(
            "Microsoft Basic Render Driver",
            "3.3.0"
        ));
        assert!(is_potato_gl_renderer(
            "llvmpipe (LLVM 15.0.7, 256 bits)",
            "4.5 (Compatibility Profile) Mesa 23.2.1"
        ));
        assert!(is_potato_gl_renderer("Gallium 0.4 on softpipe", "2.1 Mesa"));
        assert!(is_potato_gl_renderer("SVGA3D; build: RELEASE; LLVM;", "3.3 Mesa"));
        assert!(is_potato_gl_renderer(
            "Intel(R) GMA 3150",
            "1.4.0 - Build 8.14.10.2230"
        ));
        assert!(is_potato_gl_renderer(
            "Intel(R) HD Graphics 2000",
            "3.1.0 - Build 9.17.10.4229"
        ));
        assert!(is_potato_gl_renderer(
            "Intel(R) HD Graphics 3000",
            "3.1.0 - Build 9.17.10.4459"
        ));
        assert!(is_potato_gl_renderer(
            "Intel(R) HD Graphics",
            "2.1.0 - Build 8.15.10.2900"
        ));
        assert!(is_potato_gl_renderer(
            "OpenGL ES 2.0 WebView",
            "OpenGL ES 2.0 (ANGLE 2.1.0)"
        ));

        // Modern hardware GPUs must NOT be flagged as potato renderers.
        assert!(!is_potato_gl_renderer(
            "NVIDIA GeForce RTX 4070/PCIe/SSE2",
            "4.6.0 NVIDIA 560.94"
        ));
        assert!(!is_potato_gl_renderer(
            "AMD Radeon RX 7800 XT",
            "4.6.0 Core Profile Context 24.7.1"
        ));
        assert!(!is_potato_gl_renderer(
            "Intel(R) Iris(R) Xe Graphics",
            "4.6.0 - Build 31.0.101.5186"
        ));
        // Word-boundary check: hypothetical GPU name containing "sigma" must not match "gma".
        assert!(!is_potato_gl_renderer("SigmaCore GPU", "4.6.0"));

        // Dual-core CPU or < 3 GiB RAM also triggers potato mode even with GL 3.3+.
        assert!(evaluate_potato_hardware(
            "NVIDIA GeForce GTX 750",
            "4.6.0",
            2,
            Some(8 * 1024 * 1024 * 1024)
        ));
        assert!(evaluate_potato_hardware(
            "Intel(R) HD Graphics 4000",
            "4.0.0",
            4,
            Some(2 * 1024 * 1024 * 1024)
        ));
        assert!(!evaluate_potato_hardware(
            "NVIDIA GeForce RTX 4070",
            "4.6.0 NVIDIA 560.94",
            12,
            Some(16 * 1024 * 1024 * 1024)
        ));
    }
}
