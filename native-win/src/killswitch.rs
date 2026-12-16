use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::broadcast;
use tracing::{info, warn};
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_SYSKEYDOWN,
};

use crate::input::release_all_keys;

static ABORTED: AtomicBool = AtomicBool::new(false);
static LAST_ESC_MS: AtomicU64 = AtomicU64::new(0);
static ABORT_TX: std::sync::OnceLock<broadcast::Sender<String>> = std::sync::OnceLock::new();

const DOUBLE_ESC_WINDOW_MS: u64 = 450;

pub fn is_aborted() -> bool {
    ABORTED.load(Ordering::SeqCst)
}

pub fn reset_abort() {
    ABORTED.store(false, Ordering::SeqCst);
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

unsafe extern "system" fn keyboard_hook_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0 && (wparam.0 as u32 == WM_KEYDOWN || wparam.0 as u32 == WM_SYSKEYDOWN) {
        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        if kb.vkCode == VK_ESCAPE.0 as u32 {
            let now = now_ms();
            let prev = LAST_ESC_MS.swap(now, Ordering::SeqCst);
            if prev > 0 && now.saturating_sub(prev) <= DOUBLE_ESC_WINDOW_MS {
                warn!("KILL SWITCH TRIGGERED: Double-Esc detected!");
                ABORTED.store(true, Ordering::SeqCst);
                release_all_keys();
                if let Some(tx) = ABORT_TX.get() {
                    let _ = tx.send("Double-Esc emergency kill switch triggered".to_string());
                }
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

pub fn start_killswitch() -> broadcast::Receiver<String> {
    let (tx, rx) = broadcast::channel(16);
    let _ = ABORT_TX.set(tx);

    std::thread::Builder::new()
        .name("killswitch-hook".to_string())
        .spawn(|| unsafe {
            let hook = match SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook_proc), None, 0) {
                Ok(h) => h,
                Err(e) => {
                    warn!("Failed to install WH_KEYBOARD_LL killswitch hook: {e}");
                    return;
                }
            };
            info!("Kill switch active: double-tap Esc to emergency abort.");

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let _ = UnhookWindowsHookEx(hook);
        })
        .expect("Failed to spawn killswitch thread");

    rx
}
