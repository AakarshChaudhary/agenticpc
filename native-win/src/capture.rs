use anyhow::{bail, Result};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use image::{codecs::jpeg::JpegEncoder, codecs::png::PngEncoder, ColorType, ImageEncoder};
use std::io::Cursor;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

use crate::protocol::{CaptureResult, ScreenInfo};

pub fn get_screen_info() -> ScreenInfo {
    unsafe {
        ScreenInfo {
            virtual_x: GetSystemMetrics(SM_XVIRTUALSCREEN),
            virtual_y: GetSystemMetrics(SM_YVIRTUALSCREEN),
            virtual_width: GetSystemMetrics(SM_CXVIRTUALSCREEN),
            virtual_height: GetSystemMetrics(SM_CYVIRTUALSCREEN),
            primary_width: GetSystemMetrics(SM_CXSCREEN),
            primary_height: GetSystemMetrics(SM_CYSCREEN),
        }
    }
}

fn fnv1a_hash(data: &[u8]) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    // Sample every 16th byte for ultra-fast frame diffing
    for &b in data.iter().step_by(16) {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

pub fn capture_virtual_screen(format: &str) -> Result<CaptureResult> {
    let info = get_screen_info();
    let vx = info.virtual_x;
    let vy = info.virtual_y;
    let vw = info.virtual_width;
    let vh = info.virtual_height;

    if vw <= 0 || vh <= 0 {
        bail!("Invalid virtual screen dimensions: {vw}x{vh}");
    }

    let rgb_bytes = unsafe {
        let screen_dc = GetDC(None);
        if screen_dc.is_invalid() {
            bail!("GetDC(None) failed");
        }

        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_invalid() {
            ReleaseDC(None, screen_dc);
            bail!("CreateCompatibleDC failed");
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: vw,
                biHeight: -vh, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [Default::default()],
        };

        let mut bits_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        let hbitmap = match CreateDIBSection(screen_dc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0) {
            Ok(hb) => hb,
            Err(e) => {
                let _ = DeleteDC(mem_dc);
                ReleaseDC(None, screen_dc);
                bail!("CreateDIBSection failed: {e}");
            }
        };

        let old_obj = SelectObject(mem_dc, hbitmap);
        let blt_res = BitBlt(mem_dc, 0, 0, vw, vh, screen_dc, vx, vy, SRCCOPY | CAPTUREBLT);

        let pixel_count = (vw as usize) * (vh as usize);
        let mut rgb = Vec::with_capacity(pixel_count * 3);
        if blt_res.is_ok() && !bits_ptr.is_null() {
            let bgra = std::slice::from_raw_parts(bits_ptr as *const u8, pixel_count * 4);
            for px in bgra.chunks_exact(4) {
                rgb.push(px[2]); // R
                rgb.push(px[1]); // G
                rgb.push(px[0]); // B
            }
        }

        SelectObject(mem_dc, old_obj);
        let _ = DeleteObject(hbitmap);
        let _ = DeleteDC(mem_dc);
        ReleaseDC(None, screen_dc);

        if blt_res.is_err() || rgb.is_empty() {
            bail!("BitBlt screen capture failed");
        }
        rgb
    };

    let frame_hash = fnv1a_hash(&rgb_bytes);
    let mut encoded = Vec::new();
    let out_fmt = if format.eq_ignore_ascii_case("jpeg") || format.eq_ignore_ascii_case("jpg") {
        let mut cursor = Cursor::new(&mut encoded);
        let encoder = JpegEncoder::new_with_quality(&mut cursor, 85);
        encoder.write_image(&rgb_bytes, vw as u32, vh as u32, ColorType::Rgb8.into())?;
        "jpeg"
    } else {
        let mut cursor = Cursor::new(&mut encoded);
        let encoder = PngEncoder::new(&mut cursor);
        encoder.write_image(&rgb_bytes, vw as u32, vh as u32, ColorType::Rgb8.into())?;
        "png"
    };

    Ok(CaptureResult {
        width: vw as u32,
        height: vh as u32,
        virtual_x: vx,
        virtual_y: vy,
        format: out_fmt.to_string(),
        frame_hash,
        image_base64: BASE64.encode(&encoded),
    })
}
