use anyhow::{bail, Result};
use std::mem::size_of;
use std::thread;
use std::time::Duration;
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT, VIRTUAL_KEY,
    VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_F10, VK_F11, VK_F12,
    VK_F2, VK_F3, VK_F4, VK_F5, VK_F6, VK_F7, VK_F8, VK_F9, VK_HOME, VK_LEFT, VK_LWIN, VK_MENU,
    VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN,
};

use crate::killswitch::is_aborted;

fn to_virtual_desk_coords(x: i32, y: i32) -> (i32, i32) {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);

        let norm_x = (((x - vx) as f64 + 0.5) * 65535.0 / vw as f64)
            .round()
            .clamp(0.0, 65535.0) as i32;
        let norm_y = (((y - vy) as f64 + 0.5) * 65535.0 / vh as f64)
            .round()
            .clamp(0.0, 65535.0) as i32;
        (norm_x, norm_y)
    }
}

fn send_inputs(inputs: &[INPUT]) -> Result<()> {
    if is_aborted() {
        bail!("Aborted by kill switch");
    }
    unsafe {
        let sent = SendInput(inputs, size_of::<INPUT>() as i32);
        if sent as usize != inputs.len() {
            bail!(
                "SendInput sent {sent}/{} events (possible UIPI elevation block)",
                inputs.len()
            );
        }
    }
    Ok(())
}

fn mouse_input(dx: i32, dy: i32, mouse_data: u32, flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: mouse_data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn key_input(vk: VIRTUAL_KEY, scan: u16, flags: windows::Win32::UI::Input::KeyboardAndMouse::KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn move_mouse_instant(x: i32, y: i32) -> Result<()> {
    let (nx, ny) = to_virtual_desk_coords(x, y);
    send_inputs(&[mouse_input(
        nx,
        ny,
        0,
        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
    )])
}

fn ease_in_out_cubic(t: f64) -> f64 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

pub fn move_mouse(x: i32, y: i32) -> Result<()> {
    let glide_ms: u64 = std::env::var("PILOT_GLIDE_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(50);

    if glide_ms == 0 {
        return move_mouse_instant(x, y);
    }

    let mut pt = POINT::default();
    let got_pos = unsafe { GetCursorPos(&mut pt).is_ok() };
    if !got_pos {
        return move_mouse_instant(x, y);
    }

    let dx = (x - pt.x) as f64;
    let dy = (y - pt.y) as f64;
    let dist = (dx * dx + dy * dy).sqrt();
    if dist < 4.0 {
        return move_mouse_instant(x, y);
    }

    let steps = ((dist / 60.0).round() as u64).clamp(4, 10);
    let step_delay = Duration::from_millis((glide_ms / steps).max(4));

    for i in 1..=steps {
        if is_aborted() {
            bail!("Aborted during cursor glide");
        }
        let t = ease_in_out_cubic(i as f64 / steps as f64);
        let ix = (pt.x as f64 + dx * t).round() as i32;
        let iy = (pt.y as f64 + dy * t).round() as i32;
        move_mouse_instant(ix, iy)?;
        if i < steps {
            thread::sleep(step_delay);
        }
    }
    Ok(())
}

pub fn click(x: i32, y: i32, button: &str, double_click: bool) -> Result<()> {
    move_mouse(x, y)?;
    thread::sleep(Duration::from_millis(20));

    let (nx, ny) = to_virtual_desk_coords(x, y);
    let (down_flag, up_flag) = match button.to_lowercase().as_str() {
        "right" => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        "middle" => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
        _ => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
    };

    let base_flags = MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    let clicks = if double_click { 2 } else { 1 };
    for i in 0..clicks {
        send_inputs(&[
            mouse_input(nx, ny, 0, base_flags | down_flag),
            mouse_input(nx, ny, 0, base_flags | up_flag),
        ])?;
        if i + 1 < clicks {
            thread::sleep(Duration::from_millis(45));
        }
    }
    Ok(())
}

pub fn drag(x1: i32, y1: i32, x2: i32, y2: i32) -> Result<()> {
    move_mouse(x1, y1)?;
    thread::sleep(Duration::from_millis(25));
    let (nx1, ny1) = to_virtual_desk_coords(x1, y1);
    send_inputs(&[mouse_input(
        nx1,
        ny1,
        0,
        MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK | MOUSEEVENTF_LEFTDOWN,
    )])?;

    let steps = 12;
    for i in 1..=steps {
        if is_aborted() {
            let _ = release_all_keys();
            bail!("Aborted during drag");
        }
        let t = i as f64 / steps as f64;
        let ix = (x1 as f64 + (x2 - x1) as f64 * t).round() as i32;
        let iy = (y1 as f64 + (y2 - y1) as f64 * t).round() as i32;
        move_mouse_instant(ix, iy)?;
        thread::sleep(Duration::from_millis(12));
    }

    let (nx2, ny2) = to_virtual_desk_coords(x2, y2);
    send_inputs(&[mouse_input(
        nx2,
        ny2,
        0,
        MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK | MOUSEEVENTF_LEFTUP,
    )])
}

pub fn scroll(x: i32, y: i32, delta_x: i32, delta_y: i32) -> Result<()> {
    move_mouse(x, y)?;
    thread::sleep(Duration::from_millis(15));
    let mut inputs = Vec::new();
    if delta_y != 0 {
        // Windows WHEEL_DELTA = 120 per notch
        let amount = (delta_y * 120) as u32;
        inputs.push(mouse_input(0, 0, amount, MOUSEEVENTF_WHEEL));
    }
    if delta_x != 0 {
        let amount = (delta_x * 120) as u32;
        inputs.push(mouse_input(0, 0, amount, MOUSEEVENTF_HWHEEL));
    }
    if !inputs.is_empty() {
        send_inputs(&inputs)?;
    }
    Ok(())
}

pub fn type_text(text: &str) -> Result<()> {
    let mut inputs = Vec::with_capacity(text.len() * 2);
    for code_unit in text.encode_utf16() {
        if code_unit == b'\n' as u16 {
            inputs.push(key_input(VK_RETURN, 0, Default::default()));
            inputs.push(key_input(VK_RETURN, 0, KEYEVENTF_KEYUP));
        } else {
            inputs.push(key_input(VIRTUAL_KEY(0), code_unit, KEYEVENTF_UNICODE));
            inputs.push(key_input(
                VIRTUAL_KEY(0),
                code_unit,
                KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
            ));
        }
    }
    // Send in chunks so SendInput buffer doesn't overflow on long strings
    for chunk in inputs.chunks(64) {
        send_inputs(chunk)?;
        thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

fn parse_vk(name: &str) -> Result<VIRTUAL_KEY> {
    let lower = name.trim().to_lowercase();
    let vk = match lower.as_str() {
        "ctrl" | "control" => VK_CONTROL,
        "alt" | "menu" => VK_MENU,
        "shift" => VK_SHIFT,
        "win" | "super" | "cmd" | "lwin" => VK_LWIN,
        "rwin" => VK_RWIN,
        "enter" | "return" => VK_RETURN,
        "tab" => VK_TAB,
        "esc" | "escape" => VK_ESCAPE,
        "space" => VK_SPACE,
        "backspace" => VK_BACK,
        "delete" | "del" => VK_DELETE,
        "home" => VK_HOME,
        "end" => VK_END,
        "pageup" | "pgup" => VK_PRIOR,
        "pagedown" | "pgdn" => VK_NEXT,
        "up" => VK_UP,
        "down" => VK_DOWN,
        "left" => VK_LEFT,
        "right" => VK_RIGHT,
        "f1" => VK_F1,
        "f2" => VK_F2,
        "f3" => VK_F3,
        "f4" => VK_F4,
        "f5" => VK_F5,
        "f6" => VK_F6,
        "f7" => VK_F7,
        "f8" => VK_F8,
        "f9" => VK_F9,
        "f10" => VK_F10,
        "f11" => VK_F11,
        "f12" => VK_F12,
        s if s.len() == 1 => {
            let ch = s.chars().next().unwrap().to_ascii_uppercase();
            if ch.is_ascii_alphanumeric() {
                VIRTUAL_KEY(ch as u16)
            } else {
                bail!("Unsupported key name: {name}");
            }
        }
        _ => bail!("Unknown key name: {name}"),
    };
    Ok(vk)
}

fn is_extended_vk(vk: VIRTUAL_KEY) -> bool {
    matches!(
        vk,
        VK_LWIN | VK_RWIN | VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_PRIOR | VK_NEXT | VK_DELETE
    )
}

pub fn hotkey(keys: &[String]) -> Result<()> {
    if keys.is_empty() {
        bail!("Empty hotkey list");
    }
    let vks: Vec<VIRTUAL_KEY> = keys.iter().map(|k| parse_vk(k)).collect::<Result<_>>()?;
    // Press modifiers/keys in order with a brief hold so Windows shell shortcuts
    // (especially Win+R, Win, Alt+Tab) register reliably.
    for (i, &vk) in vks.iter().enumerate() {
        let scan = unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) as u16 };
        let flags = if is_extended_vk(vk) {
            KEYEVENTF_EXTENDEDKEY
        } else {
            Default::default()
        };
        send_inputs(&[key_input(vk, scan, flags)])?;
        if i + 1 < vks.len() {
            thread::sleep(Duration::from_millis(20));
        }
    }
    thread::sleep(Duration::from_millis(20));
    for &vk in vks.iter().rev() {
        let scan = unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) as u16 };
        let mut flags = KEYEVENTF_KEYUP;
        if is_extended_vk(vk) {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        send_inputs(&[key_input(vk, scan, flags)])?;
        thread::sleep(Duration::from_millis(12));
    }
    Ok(())
}

pub fn release_all_keys() {
    let release_vks = [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN];
    let mut inputs: Vec<INPUT> = release_vks
        .iter()
        .map(|&vk| key_input(vk, 0, KEYEVENTF_KEYUP))
        .collect();
    inputs.push(mouse_input(0, 0, 0, MOUSEEVENTF_LEFTUP));
    inputs.push(mouse_input(0, 0, 0, MOUSEEVENTF_RIGHTUP));
    unsafe {
        let _ = SendInput(&inputs, size_of::<INPUT>() as i32);
    }
}
