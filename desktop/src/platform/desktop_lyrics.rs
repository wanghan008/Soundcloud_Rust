//! Independent Win32 desktop-lyrics overlay. The overlay owns its own message loop;
//! it never asks the main egui/winit runner to repaint while the main window is parked.
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use crate::api::lyrics::{fetch_lyrics_for_track, LyricLine, LyricsPayload};
use crate::models::Track;
use tokio::runtime::Handle;

#[derive(Clone, Default)]
struct OverlayState {
    enabled: bool,
    visible: bool,
    tray_mode: bool,
    track_id: Option<u64>,
    lines: Vec<LyricLine>,
    position_secs: f64,
    is_playing: bool,
    playback_speed: f32,
    updated_at: Option<Instant>,
    click_through: bool,
    shortcut_held: bool,
    active_color: u32,
}

impl OverlayState {
    fn playback_position(&self) -> f64 {
        let mut pos = self.position_secs;
        if self.is_playing {
            if let Some(at) = self.updated_at {
                pos += at.elapsed().as_secs_f64() * f64::from(self.playback_speed.clamp(0.5, 2.0));
            }
        }
        pos
    }

    fn current_line(&self) -> Option<(String, Vec<f32>)> {
        let pos = self.playback_position();
        let idx = self.lines.partition_point(|line| line.time_secs <= pos);
        let index = idx.checked_sub(1)?;
        let line = self.lines.get(index)?;
        let next_time = self.lines.get(index + 1)
            .map(|next| next.time_secs)
            .filter(|next| *next > line.time_secs)
            .unwrap_or(line.time_secs + 4.0);
        let char_count = line.text.chars().count();
        let mut progress = vec![0.0f32; char_count];
        if line.word_timestamps.is_empty() {
            // Ordinary LRC has only line timestamps; estimate a left-to-right karaoke sweep.
            let line_progress = ((pos - line.time_secs) / (next_time - line.time_secs)).clamp(0.0, 1.0);
            let completed = line_progress * char_count as f64;
            for (i, value) in progress.iter_mut().enumerate() {
                *value = (completed - i as f64).clamp(0.0, 1.0) as f32;
            }
        } else {
            // Enhanced LRC supplies real word/syllable start timestamps.
            for (i, value) in progress.iter_mut().enumerate() {
                let marker_index = line.word_timestamps
                    .partition_point(|(char_offset, _)| *char_offset <= i)
                    .checked_sub(1);
                let Some(marker_index) = marker_index else { continue; };
                let (start_char, start_time) = line.word_timestamps[marker_index];
                let (end_char, end_time) = line.word_timestamps.get(marker_index + 1)
                    .copied().unwrap_or((char_count, next_time));
                let char_span = end_char.saturating_sub(start_char).max(1) as f64;
                let duration = (end_time - start_time).max(0.001);
                let segment = ((pos - start_time) / duration).clamp(0.0, 1.0) * char_span;
                *value = (segment - i.saturating_sub(start_char) as f64).clamp(0.0, 1.0) as f32;
            }
        }
        Some((line.text.clone(), progress))
    }

}

#[derive(Clone)]
pub struct DesktopLyricsOverlay {
    state: Arc<Mutex<OverlayState>>,
    #[cfg(target_os = "windows")]
    hwnd: Arc<AtomicIsize>,
    #[cfg(target_os = "windows")]
    stop: Arc<AtomicBool>,
    #[cfg(target_os = "windows")]
    worker: Arc<Mutex<Option<JoinHandle<()>>>>,
}

impl DesktopLyricsOverlay {
    pub fn new() -> Self {
        let state = Arc::new(Mutex::new(OverlayState { active_color: 0x005fb4ff, ..OverlayState::default() }));
        #[cfg(target_os = "windows")]
        {
            let hwnd = Arc::new(AtomicIsize::new(0));
            let stop = Arc::new(AtomicBool::new(false));
            let worker_state = state.clone();
            let worker_hwnd = hwnd.clone();
            let worker_stop = stop.clone();
            let worker = thread::Builder::new()
                .name("desktop-lyrics-overlay".into())
                .spawn(move || win32::run(worker_state, worker_hwnd, worker_stop))
                .ok();
            return Self { state, hwnd, stop, worker: Arc::new(Mutex::new(worker)) };
        }
        #[cfg(not(target_os = "windows"))]
        Self { state }
    }

    pub fn update(
        &self,
        enabled: bool,
        track_id: Option<u64>,
        payload: Option<&LyricsPayload>,
        position_secs: f64,
        is_playing: bool,
        playback_speed: f32,
    ) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.enabled = enabled;
        if state.track_id != track_id {
            state.lines.clear();
            state.track_id = track_id;
        }
        state.lines = match payload {
            Some(LyricsPayload::Synced(lines)) => lines.clone(),
            _ => Vec::new(),
        };
        // Desktop lyrics are independent of the main window/tray visibility.
        state.visible = enabled && !state.lines.is_empty();
        state.position_secs = if position_secs.is_finite() { position_secs.max(0.0) } else { 0.0 };
        state.is_playing = is_playing;
        state.playback_speed = playback_speed;
        state.updated_at = Some(Instant::now());
        if !enabled {
            state.visible = false;
            state.tray_mode = false;
        }
        drop(state);
        #[cfg(target_os = "windows")]
        self.refresh_window();
    }

    pub fn set_tray_visible(&self, visible: bool) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.tray_mode = visible;
        // Keep the overlay visible even after restoring the main player from the tray.
        state.visible = state.enabled && !state.lines.is_empty();
        drop(state);
        #[cfg(target_os = "windows")]
        self.refresh_window();
    }

    /// Fetch lyrics on the headless playback path so track changes work while egui is parked.
    pub fn on_headless_track_changed(&self, rt: &Handle, track: &Track, position_secs: f64, is_playing: bool, playback_speed: f32) {
        let track_id = track.id;
        {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.track_id = Some(track_id);
            state.lines.clear();
            state.position_secs = position_secs.max(0.0);
            state.is_playing = is_playing;
            state.playback_speed = playback_speed;
            state.updated_at = Some(Instant::now());
            state.visible = false; // Lyrics are fetched asynchronously for the new track.
            if !state.enabled {
                state.visible = false;
                return;
            }
        }
        #[cfg(target_os = "windows")]
        self.refresh_window();

        let shared = self.state.clone();
        #[cfg(target_os = "windows")]
        let hwnd = self.hwnd.clone();
        let title = track.title.clone();
        let artist = track.artist.clone();
        let duration_ms = track.duration_ms;
        rt.spawn(async move {
            let payload = fetch_lyrics_for_track(&title, &artist, duration_ms)
                .await
                .unwrap_or(LyricsPayload::NotFound);
            let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
            if state.enabled && state.track_id == Some(track_id) {
                state.lines = match payload {
                    LyricsPayload::Synced(lines) => lines,
                    _ => Vec::new(),
                };
                state.visible = state.enabled && !state.lines.is_empty();
                drop(state);
                #[cfg(target_os = "windows")]
                {
                    let handle = hwnd.load(Ordering::Acquire);
                    if handle != 0 {
                        let visible = {
                            let state = shared.lock().unwrap_or_else(|e| e.into_inner());
                            state.visible && state.enabled
                        };
                        unsafe {
                            use windows_sys::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer, ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE};
                            ShowWindow(handle as _, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
                            if visible {
                                SetTimer(handle as _, 1, 100, None);
                                let _ = windows_sys::Win32::Graphics::Gdi::InvalidateRect(handle as _, std::ptr::null(), 1);
                            } else {
                                KillTimer(handle as _, 1);
                            }
                        }
                    }
                }
            }
        });
    }

    /// Re-anchor lyric timing after pause, resume, or seek while the main window is hidden.
    pub fn sync_headless_playback(&self, position_secs: f64, is_playing: bool, playback_speed: f32) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.position_secs = if position_secs.is_finite() { position_secs.max(0.0) } else { 0.0 };
        state.is_playing = is_playing;
        state.playback_speed = playback_speed;
        state.updated_at = Some(Instant::now());
    }

    pub fn shutdown(&self) {
        #[cfg(target_os = "windows")]
        {
            self.stop.store(true, Ordering::Release);
            self.refresh_window();
            if let Some(worker) = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take() {
                let _ = worker.join();
            }
        }
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.visible = false;
        state.enabled = false;
        state.lines.clear();
    }

    #[cfg(target_os = "windows")]
    fn refresh_window(&self) {
        let hwnd = self.hwnd.load(Ordering::Acquire);
        if hwnd == 0 { return; }
        unsafe {
            use windows_sys::Win32::UI::WindowsAndMessaging::{KillTimer, PostMessageW, SetTimer, ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE, WM_CLOSE};
            let visible = {
                let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                state.visible && state.enabled && !state.lines.is_empty()
            };
            ShowWindow(hwnd as _, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
            if visible {
                SetTimer(hwnd as _, 1, 100, None);
                let _ = windows_sys::Win32::Graphics::Gdi::InvalidateRect(hwnd as _, std::ptr::null(), 1);
            } else {
                KillTimer(hwnd as _, 1);
            }
            if self.stop.load(Ordering::Acquire) {
                let _ = PostMessageW(hwnd as _, WM_CLOSE, 0, 0);
            }
        }
    }
}

impl Default for DesktopLyricsOverlay {
    fn default() -> Self { Self::new() }
}

#[cfg(target_os = "windows")]
mod win32 {
    use super::*;
    use std::ffi::c_void;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM, POINT};
    use windows_sys::Win32::Graphics::Gdi::{
        BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, EndPaint, FillRect,
        GetCharWidth32W, SelectObject, SetBkMode, SetTextColor, TextOutW, TRANSPARENT,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, ReleaseCapture, VK_CONTROL, VK_L, VK_MENU,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
        DispatchMessageW, GetCursorPos, GetMessageW, GetWindowLongPtrW, LoadCursorW,
        PostQuitMessage, RegisterClassW, SendMessageW, SetLayeredWindowAttributes,
        SetWindowLongPtrW, SetWindowPos, ShowWindow, TrackPopupMenu, TranslateMessage,
        CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, GWL_EXSTYLE, HWND_TOPMOST, MF_STRING, MSG,
        SW_HIDE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_NOZORDER, SWP_SHOWWINDOW, TPM_NONOTIFY, TPM_RETURNCMD, WM_CONTEXTMENU,
        WM_DESTROY, WM_LBUTTONDOWN, WM_NCHITTEST, WM_PAINT, WM_RBUTTONUP,
        WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, HTCAPTION, LWA_COLORKEY,
    };

    const CLASS_NAME: &[u16] = &[77,111,116,108,121,68,101,115,107,116,111,112,76,121,114,105,99,115,0];
    static STATE: std::sync::OnceLock<Arc<Mutex<OverlayState>>> = std::sync::OnceLock::new();

    pub fn run(state: Arc<Mutex<OverlayState>>, hwnd_out: Arc<AtomicIsize>, stop: Arc<AtomicBool>) {
        let _ = STATE.set(state);
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: instance,
                hIcon: std::ptr::null_mut(),
                hCursor: LoadCursorW(std::ptr::null_mut(),  IDC_ARROW),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: CLASS_NAME.as_ptr(),
            };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE,
                CLASS_NAME.as_ptr(),
                CLASS_NAME.as_ptr(),
                WS_POPUP,
                CW_USEDEFAULT, CW_USEDEFAULT, 920, 100,
                std::ptr::null_mut(), std::ptr::null_mut(), instance, null_mut::<c_void>(),
            );
            if hwnd.is_null() { return; }
            hwnd_out.store(hwnd as isize, Ordering::Release);
            // Black is the color key: all unused overlay pixels are truly transparent.
            SetLayeredWindowAttributes(hwnd, 0x000000, 255, LWA_COLORKEY);
            let sw = windows_sys::Win32::UI::WindowsAndMessaging::GetSystemMetrics(0);
            let sh = windows_sys::Win32::UI::WindowsAndMessaging::GetSystemMetrics(1);
            SetWindowPos(hwnd, HWND_TOPMOST, (sw - 920) / 2, sh - 190, 920, 100, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            ShowWindow(hwnd, SW_HIDE);

            let mut msg: MSG = std::mem::zeroed();
            while !stop.load(Ordering::Acquire) {
                let result = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
                if result <= 0 { break; }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            ShowWindow(hwnd, SW_HIDE);
            windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd);
            hwnd_out.store(0, Ordering::Release);
        }
    }

    unsafe fn draw_lyric_line(
        hdc: windows_sys::Win32::Graphics::Gdi::HDC,
        text: &str,
        y: i32,
        font_px: i32,
        progress: Option<&[f32]>,
        active_color: u32,
    ) {
        // Segoe UI has incomplete CJK coverage on many Windows installations and can render Chinese as tofu (□).
        // Prefer the Windows CJK UI font and explicitly request the Simplified-Chinese charset.
        // GDI can still fall back to an installed CJK font if this face is unavailable.
        let face: Vec<u16> = "Microsoft YaHei UI".encode_utf16().chain(std::iter::once(0)).collect();
        const GB2312_CHARSET: u32 = 134;
        let font = CreateFontW(-font_px, 0, 0, 0, 700, 0, 0, GB2312_CHARSET, 0, 0, 0, 5, 0, face.as_ptr());
        let old_font = SelectObject(hdc, font);
        let chars: Vec<char> = text.chars().collect();
        let mut glyphs: Vec<(Vec<u16>, i32)> = Vec::with_capacity(chars.len());
        let mut total_width = 0i32;
        for ch in &chars {
            let mut buf = [0u16; 2];
            let encoded = ch.encode_utf16(&mut buf).to_vec();
            let mut width = 0i32;
            for unit in &encoded {
                let mut unit_width = 0i32;
                if GetCharWidth32W(hdc, *unit as u32, *unit as u32, &mut unit_width) != 0 {
                    width += unit_width.max(0);
                }
            }
            total_width += width;
            glyphs.push((encoded, width));
        }
        let mut x = ((920 - total_width) / 2).max(18);
        for (index, (encoded, width)) in glyphs.iter().enumerate() {
            let color = if let Some(progress) = progress {
                let t = progress.get(index).copied().unwrap_or(0.0).clamp(0.0, 1.0);
                let base = 0x00d8d8d8u32;
                let r = ((active_color & 0xff) as f32 * t + (base & 0xff) as f32 * (1.0 - t)) as u32;
                let g = (((active_color >> 8) & 0xff) as f32 * t + ((base >> 8) & 0xff) as f32 * (1.0 - t)) as u32;
                let b = (((active_color >> 16) & 0xff) as f32 * t + ((base >> 16) & 0xff) as f32 * (1.0 - t)) as u32;
                (b << 16) | (g << 8) | r
            } else {
                0x00d8d8d8
            };
            SetTextColor(hdc, color);
            TextOutW(hdc, x, y, encoded.as_ptr(), encoded.len() as i32);
            x += *width;
        }
        SelectObject(hdc, old_font);
        DeleteObject(font);
    }


    const MENU_CLICK_THROUGH: usize = 100;
    const MENU_COLOR_ORANGE: usize = 201;
    const MENU_COLOR_CYAN: usize = 202;
    const MENU_COLOR_GREEN: usize = 203;
    const MENU_COLOR_WHITE: usize = 204;
    const MENU_POS_BOTTOM: usize = 301;
    const MENU_POS_TOP: usize = 302;
    const MENU_POS_LEFT: usize = 303;
    const MENU_POS_RIGHT: usize = 304;

    unsafe fn apply_click_through(hwnd: HWND, enabled: bool) {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let flag = WS_EX_TRANSPARENT as isize;
        let next = if enabled { style | flag } else { style & !flag };
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
        SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    }

    unsafe fn show_overlay_menu(hwnd: HWND) {
        let menu = CreatePopupMenu();
        if menu.is_null() { return; }
        let click_through = STATE.get().map(|state| {
            state.lock().unwrap_or_else(|e| e.into_inner()).click_through
        }).unwrap_or(false);
        let click_label = if click_through {
            "关闭鼠标穿透（Ctrl+Alt+L）"
        } else {
            "开启鼠标穿透（Ctrl+Alt+L）"
        };
        let click_w: Vec<u16> = click_label.encode_utf16().chain(std::iter::once(0)).collect();
        let orange: Vec<u16> = "歌词颜色：橙色".encode_utf16().chain(std::iter::once(0)).collect();
        let cyan: Vec<u16> = "歌词颜色：青色".encode_utf16().chain(std::iter::once(0)).collect();
        let green: Vec<u16> = "歌词颜色：绿色".encode_utf16().chain(std::iter::once(0)).collect();
        let white: Vec<u16> = "歌词颜色：白色".encode_utf16().chain(std::iter::once(0)).collect();
        let bottom: Vec<u16> = "位置：底部居中".encode_utf16().chain(std::iter::once(0)).collect();
        let top: Vec<u16> = "位置：顶部居中".encode_utf16().chain(std::iter::once(0)).collect();
        let left: Vec<u16> = "位置：左下角".encode_utf16().chain(std::iter::once(0)).collect();
        let right: Vec<u16> = "位置：右下角".encode_utf16().chain(std::iter::once(0)).collect();
        AppendMenuW(menu, MF_STRING, MENU_CLICK_THROUGH, click_w.as_ptr());
        AppendMenuW(menu, MF_STRING, MENU_COLOR_ORANGE, orange.as_ptr());
        AppendMenuW(menu, MF_STRING, MENU_COLOR_CYAN, cyan.as_ptr());
        AppendMenuW(menu, MF_STRING, MENU_COLOR_GREEN, green.as_ptr());
        AppendMenuW(menu, MF_STRING, MENU_COLOR_WHITE, white.as_ptr());
        AppendMenuW(menu, MF_STRING, MENU_POS_BOTTOM, bottom.as_ptr());
        AppendMenuW(menu, MF_STRING, MENU_POS_TOP, top.as_ptr());
        AppendMenuW(menu, MF_STRING, MENU_POS_LEFT, left.as_ptr());
        AppendMenuW(menu, MF_STRING, MENU_POS_RIGHT, right.as_ptr());
        let mut point: POINT = std::mem::zeroed();
        GetCursorPos(&mut point);
        let selected = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY, point.x, point.y, 0, hwnd, std::ptr::null()) as usize;
        DestroyMenu(menu);
        match selected {
            MENU_CLICK_THROUGH => {
                if let Some(state) = STATE.get() {
                    let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
                    state.click_through = !state.click_through;
                    apply_click_through(hwnd, state.click_through);
                }
            }
            MENU_COLOR_ORANGE | MENU_COLOR_CYAN | MENU_COLOR_GREEN | MENU_COLOR_WHITE => {
                if let Some(state) = STATE.get() {
                    let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
                    state.active_color = match selected {
                        MENU_COLOR_CYAN => 0x00e6d35a,
                        MENU_COLOR_GREEN => 0x0055d66b,
                        MENU_COLOR_WHITE => 0x00ffffff,
                        _ => 0x005fb4ff,
                    };
                }
                windows_sys::Win32::Graphics::Gdi::InvalidateRect(hwnd, std::ptr::null(), 1);
            }
            MENU_POS_BOTTOM | MENU_POS_TOP | MENU_POS_LEFT | MENU_POS_RIGHT => {
                let sw = windows_sys::Win32::UI::WindowsAndMessaging::GetSystemMetrics(0);
                let sh = windows_sys::Win32::UI::WindowsAndMessaging::GetSystemMetrics(1);
                let (x, y) = match selected {
                    MENU_POS_TOP => ((sw - 920) / 2, 50),
                    MENU_POS_LEFT => (24, sh - 190),
                    MENU_POS_RIGHT => (sw - 944, sh - 190),
                    _ => ((sw - 920) / 2, sh - 190),
                };
                SetWindowPos(hwnd, HWND_TOPMOST, x, y, 920, 100, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
            _ => {}
        }
    }

    unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match msg {
            WM_NCHITTEST => {
                let click_through = STATE.get().map(|state| {
                    state.lock().unwrap_or_else(|e| e.into_inner()).click_through
                }).unwrap_or(false);
                if click_through { -1 } else { 1 } // HTTRANSPARENT / HTCLIENT
            },
            WM_LBUTTONDOWN => {
                ReleaseCapture();
                SendMessageW(hwnd, 0x00A1, HTCAPTION as usize, 0);
                0
            }
            WM_RBUTTONUP | WM_CONTEXTMENU => {
                show_overlay_menu(hwnd);
                0
            }
            WM_TIMER => {
                // Poll globally: mouse input is ignored while click-through is enabled.
                let combo_down = GetAsyncKeyState(VK_CONTROL as i32) < 0
                    && GetAsyncKeyState(VK_MENU as i32) < 0
                    && GetAsyncKeyState(VK_L as i32) < 0;
                if let Some(state) = STATE.get() {
                    let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
                    if combo_down && !state.shortcut_held {
                        state.click_through = !state.click_through;
                        apply_click_through(hwnd, state.click_through);
                    }
                    state.shortcut_held = combo_down;
                }
                let _ = windows_sys::Win32::Graphics::Gdi::InvalidateRect(hwnd, std::ptr::null(), 1);
                0
            }
            WM_PAINT => {
                let mut ps: windows_sys::Win32::Graphics::Gdi::PAINTSTRUCT = std::mem::zeroed();
                let hdc = BeginPaint(hwnd, &mut ps);
                let brush = CreateSolidBrush(0x000000);
                FillRect(hdc, &ps.rcPaint, brush);
                DeleteObject(brush);
                SetBkMode(hdc, TRANSPARENT as i32);
                let lines = STATE.get().and_then(|state| {
                    let state = state.lock().unwrap_or_else(|e| e.into_inner());
                    if state.visible && state.enabled {
                        Some((state.current_line(), state.active_color))
                    } else {
                        None
                    }
                });
                if let Some((current, active_color)) = lines {
                    // Show only the active lyric, centered in the overlay.
                    if let Some((text, progress)) = current {
                        draw_lyric_line(hdc, &text, 32, 36, Some(&progress), active_color);
                    }
                }
                EndPaint(hwnd, &ps);
                0
            }
            WM_DESTROY => { PostQuitMessage(0); 0 }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    const IDC_ARROW: *const u16 = 32512usize as *const u16;
}
