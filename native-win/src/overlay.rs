use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};
use tracing::warn;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, PeekMessageW, RegisterClassExW,
    SetWindowDisplayAffinity, ShowWindow, TranslateMessage, UpdateLayeredWindow, CS_HREDRAW,
    CS_VREDRAW, MSG, PM_REMOVE, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WDA_EXCLUDEFROMCAPTURE,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::protocol::Rect;

#[derive(Debug, Clone)]
pub enum OverlayCmd {
    Highlight {
        x: i32,
        y: i32,
        rect: Option<Rect>,
        duration_ms: u64,
    },
}

static OVERLAY_TX: std::sync::OnceLock<Sender<OverlayCmd>> = std::sync::OnceLock::new();

pub fn start_overlay() {
    let (tx, rx) = mpsc::channel::<OverlayCmd>();
    if OVERLAY_TX.set(tx).is_err() {
        return;
    }

    std::thread::Builder::new()
        .name("pilot-overlay".to_string())
        .spawn(move || unsafe {
            run_overlay_loop(rx);
        })
        .ok();
}

pub fn show_target_ring(x: i32, y: i32, rect: Option<Rect>, duration_ms: u64) {
    if let Some(tx) = OVERLAY_TX.get() {
        let _ = tx.send(OverlayCmd::Highlight {
            x,
            y,
            rect,
            duration_ms,
        });
    }
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn run_overlay_loop(rx: mpsc::Receiver<OverlayCmd>) {
    let class_name: Vec<u16> = "PilotHighlightOverlay\0".encode_utf16().collect();
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(overlay_wnd_proc),
        hInstance: HINSTANCE::default(),
        lpszClassName: PCWSTR(class_name.as_ptr()),
        ..Default::default()
    };
    RegisterClassExW(&wc);

    let ex_style =
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    let hwnd = match CreateWindowExW(
        ex_style,
        PCWSTR(class_name.as_ptr()),
        PCWSTR::null(),
        WS_POPUP,
        0,
        0,
        128,
        128,
        None,
        None,
        None,
        None,
    ) {
        Ok(h) => h,
        Err(e) => {
            warn!("Failed to create overlay window: {e}");
            return;
        }
    };

    // Hide the highlight ring from BitBlt/CAPTUREBLT so screenshots and frame hashes stay clean.
    if SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE).is_err() {
        warn!("Could not set WDA_EXCLUDEFROMCAPTURE on overlay window");
    }

    let mut active_until: Option<Instant> = None;
    let mut active_start = Instant::now();
    let mut active_dur = Duration::from_millis(280);
    let mut target_x = 0i32;
    let mut target_y = 0i32;
    let mut target_rect: Option<Rect> = None;

    loop {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        while let Ok(cmd) = rx.try_recv() {
            match cmd {
                OverlayCmd::Highlight {
                    x,
                    y,
                    rect,
                    duration_ms,
                } => {
                    target_x = x;
                    target_y = y;
                    target_rect = rect;
                    active_start = Instant::now();
                    active_dur = Duration::from_millis(duration_ms.max(120));
                    active_until = Some(active_start + active_dur);
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
            }
        }

        if let Some(until) = active_until {
            let now = Instant::now();
            if now >= until {
                let _ = ShowWindow(hwnd, SW_HIDE);
                active_until = None;
            } else {
                let progress =
                    (now - active_start).as_secs_f32() / active_dur.as_secs_f32().max(0.01);
                render_frame(hwnd, target_x, target_y, target_rect.as_ref(), progress);
                std::thread::sleep(Duration::from_millis(16));
                continue;
            }
        }

        // Idle: block until next command without spinning CPU
        match rx.recv() {
            Ok(OverlayCmd::Highlight {
                x,
                y,
                rect,
                duration_ms,
            }) => {
                target_x = x;
                target_y = y;
                target_rect = rect;
                active_start = Instant::now();
                active_dur = Duration::from_millis(duration_ms.max(120));
                active_until = Some(active_start + active_dur);
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            Err(_) => break,
        }
    }
}

unsafe fn render_frame(
    hwnd: HWND,
    cx: i32,
    cy: i32,
    rect: Option<&Rect>,
    progress: f32,
) {
    let pad = 40i32;
    let (win_x, win_y, win_w, win_h) = if let Some(r) = rect {
        let x1 = (r.left - pad).min(cx - pad);
        let y1 = (r.top - pad).min(cy - pad);
        let x2 = (r.right + pad).max(cx + pad);
        let y2 = (r.bottom + pad).max(cy + pad);
        (x1, y1, (x2 - x1).clamp(96, 900), (y2 - y1).clamp(96, 600))
    } else {
        (cx - 48, cy - 48, 96, 96)
    };

    let screen_dc = GetDC(None);
    let mem_dc = CreateCompatibleDC(screen_dc);
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: win_w,
            biHeight: -win_h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        bmiColors: [Default::default()],
    };

    let mut bits_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
    let Ok(hbitmap) = CreateDIBSection(screen_dc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0)
    else {
        let _ = DeleteDC(mem_dc);
        ReleaseDC(None, screen_dc);
        return;
    };

    let old = SelectObject(mem_dc, hbitmap);
    let pixel_count = (win_w as usize) * (win_h as usize);
    let buf = std::slice::from_raw_parts_mut(bits_ptr as *mut u32, pixel_count);
    buf.fill(0);

    // Fade out smoothly in the second half of the animation
    let alpha_scale = if progress < 0.55 {
        1.0
    } else {
        (1.0 - (progress - 0.55) / 0.45).clamp(0.0, 1.0)
    };

    // 1. Optional UIA target bounding box glow
    if let Some(r) = rect {
        let bx1 = (r.left - win_x).clamp(2, win_w - 3);
        let by1 = (r.top - win_y).clamp(2, win_h - 3);
        let bx2 = (r.right - win_x).clamp(2, win_w - 3);
        let by2 = (r.bottom - win_y).clamp(2, win_h - 3);
        let box_alpha = (210.0 * alpha_scale) as u32;
        let box_px = premul_bgra(56, 189, 248, box_alpha); // sky-400 cyan
        for px in bx1..=bx2 {
            for t in 0..2 {
                set_px(buf, win_w, win_h, px, by1 + t, box_px);
                set_px(buf, win_w, win_h, px, by2 - t, box_px);
            }
        }
        for py in by1..=by2 {
            for t in 0..2 {
                set_px(buf, win_w, win_h, bx1 + t, py, box_px);
                set_px(buf, win_w, win_h, bx2 - t, py, box_px);
            }
        }
    }

    // 2. Animated target highlight ring (shrinks in, then ripples out)
    let local_cx = (cx - win_x) as f32;
    let local_cy = (cy - win_y) as f32;
    let ring_r = if progress < 0.45 {
        26.0 - (progress / 0.45) * 12.0 // 26px -> 14px lock-on
    } else {
        14.0 + ((progress - 0.45) / 0.55) * 18.0 // 14px -> 32px click ripple
    };
    let ring_alpha = (235.0 * alpha_scale) as u32;
    let thickness = 2.6f32;

    let min_x = (local_cx - ring_r - 4.0).floor().max(0.0) as i32;
    let max_x = (local_cx + ring_r + 4.0).ceil().min((win_w - 1) as f32) as i32;
    let min_y = (local_cy - ring_r - 4.0).floor().max(0.0) as i32;
    let max_y = (local_cy + ring_r + 4.0).ceil().min((win_h - 1) as f32) as i32;

    for py in min_y..=max_y {
        for px in min_x..=max_x {
            let d = ((px as f32 - local_cx).powi(2) + (py as f32 - local_cy).powi(2)).sqrt();
            let diff = (d - ring_r).abs();
            if diff <= thickness {
                let aa = (1.0 - diff / thickness).clamp(0.0, 1.0);
                let a = ((ring_alpha as f32) * aa) as u32;
                let px_val = premul_bgra(56, 189, 248, a);
                buf[(py as usize) * (win_w as usize) + (px as usize)] = px_val;
            }
        }
    }

    let pt_dst = POINT { x: win_x, y: win_y };
    let size = SIZE {
        cx: win_w,
        cy: win_h,
    };
    let pt_src = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };

    let _ = UpdateLayeredWindow(
        hwnd,
        screen_dc,
        Some(&pt_dst),
        Some(&size),
        mem_dc,
        Some(&pt_src),
        COLORREF(0),
        Some(&blend),
        ULW_ALPHA,
    );

    SelectObject(mem_dc, old);
    let _ = DeleteObject(hbitmap);
    let _ = DeleteDC(mem_dc);
    ReleaseDC(None, screen_dc);
}

#[inline]
fn premul_bgra(r: u32, g: u32, b: u32, a: u32) -> u32 {
    let pr = (r * a) / 255;
    let pg = (g * a) / 255;
    let pb = (b * a) / 255;
    (a << 24) | (pr << 16) | (pg << 8) | pb
}

#[inline]
fn set_px(buf: &mut [u32], w: i32, h: i32, x: i32, y: i32, val: u32) {
    if x >= 0 && y >= 0 && x < w && y < h {
        buf[(y as usize) * (w as usize) + (x as usize)] = val;
    }
}
