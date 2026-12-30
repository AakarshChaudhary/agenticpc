use anyhow::{bail, Result};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetTopWindow, GetWindow, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible, PostMessageW, SetForegroundWindow, SetWindowPos,
    ShowWindowAsync, GW_HWNDNEXT, GW_OWNER, HWND_TOP, SWP_NOZORDER, SWP_SHOWWINDOW, SW_MAXIMIZE,
    SW_MINIMIZE, SW_RESTORE, SW_SHOW, WM_CLOSE,
};

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn normalize_app_key(raw: &str) -> String {
    let s = raw
        .trim()
        .to_lowercase()
        .replace(".exe", "")
        .replace(".app", "");
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    match s.as_str() {
        "google chrome" | "क्रोम" | "गूगल क्रोम" => "chrome".to_string(),
        "microsoft edge" | "एज" | "माइक्रोसॉफ्ट एज" => "edge".to_string(),
        "brave browser" => "brave".to_string(),
        "mozilla firefox" => "firefox".to_string(),
        "notes" | "textedit" | "नोटपैड" => "notepad".to_string(),
        "calc" | "कैलकुलेटर" => "calculator".to_string(),
        "file explorer" | "explorer" | "finder" | "फाइल एक्सप्लोरर" | "फ़ाइल एक्सप्लोरर" => {
            "files".to_string()
        }
        "vs code" | "vs-code" | "visual studio code" | "वीएस कोड" | "विजुअल स्टूडियो कोड" => {
            "vscode".to_string()
        }
        "microsoft word" | "winword" => "word".to_string(),
        "microsoft excel" => "excel".to_string(),
        "power point" | "microsoft powerpoint" => "powerpoint".to_string(),
        "microsoft outlook" => "outlook".to_string(),
        "microsoft teams" => "teams".to_string(),
        "command prompt" | "commandprompt" | "कमांड प्रॉम्प्ट" | "सीएमडी" => "cmd".to_string(),
        "windows terminal" | "टर्मिनल" => "terminal".to_string(),
        "windows powershell" | "power shell" => "powershell".to_string(),
        "ms paint" | "mspaint" | "microsoft paint" | "पेंट" => "paint".to_string(),
        "task manager" => "taskmanager".to_string(),
        "snipping tool" => "snippingtool".to_string(),
        "vlc media player" => "vlc".to_string(),
        "system settings" | "system preferences" | "सेटिंग्स" => "settings".to_string(),
        "android studio" => "androidstudio".to_string(),
        _ => s,
    }
}

fn expected_exe(app_key: &str) -> Option<&'static str> {
    match app_key {
        "chrome" => Some("chrome.exe"),
        "edge" => Some("msedge.exe"),
        "brave" => Some("brave.exe"),
        "firefox" => Some("firefox.exe"),
        "notepad" => Some("notepad.exe"),
        "calculator" => Some("calculatorapp.exe"),
        "files" => Some("explorer.exe"),
        "vscode" => Some("code.exe"),
        "word" => Some("winword.exe"),
        "excel" => Some("excel.exe"),
        "powerpoint" => Some("powerpnt.exe"),
        "outlook" => Some("outlook.exe"),
        "slack" => Some("slack.exe"),
        "spotify" => Some("spotify.exe"),
        "terminal" => Some("windowsterminal.exe"),
        "cmd" => Some("cmd.exe"),
        "powershell" => Some("powershell.exe"),
        "paint" => Some("mspaint.exe"),
        "taskmanager" => Some("taskmgr.exe"),
        "snippingtool" => Some("snippingtool.exe"),
        "vlc" => Some("vlc.exe"),
        "whatsapp" => Some("whatsapp.exe"),
        "teams" => Some("ms-teams.exe"),
        "settings" => Some("systemsettings.exe"),
        "androidstudio" => Some("studio64.exe"),
        _ => None,
    }
}

unsafe fn get_hwnd_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let len = GetClassNameW(hwnd, &mut buf) as usize;
    String::from_utf16_lossy(&buf[..len])
}

unsafe fn get_hwnd_exe(hwnd: HWND) -> Option<String> {
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 {
        return None;
    }
    let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(
        handle,
        PROCESS_NAME_FORMAT(0),
        PWSTR(buf.as_mut_ptr()),
        &mut len,
    )
    .is_ok();
    let _ = CloseHandle(handle);
    if !ok || len == 0 {
        return None;
    }
    let full = String::from_utf16_lossy(&buf[..len as usize]);
    full.rsplit('\\').next().map(|s| s.to_lowercase())
}

unsafe fn is_eligible_window(hwnd: HWND, self_pid: u32) -> bool {
    if hwnd.0.is_null() || !IsWindowVisible(hwnd).as_bool() || !IsWindowEnabled(hwnd).as_bool() {
        return false;
    }
    if let Ok(owner) = GetWindow(hwnd, GW_OWNER) {
        if !owner.0.is_null() {
            return false;
        }
    }
    let mut cloaked = 0u32;
    let _ = DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        &mut cloaked as *mut u32 as *mut _,
        std::mem::size_of::<u32>() as u32,
    );
    if cloaked != 0 {
        return false;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 || pid == self_pid {
        return false;
    }
    let cls = get_hwnd_class(hwnd);
    if cls.is_empty()
        || matches!(
            cls.as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "Windows.UI.Core.CoreWindow"
                | "#32768"
                | "tooltips_class32"
        )
    {
        return false;
    }
    if let Some(exe) = get_hwnd_exe(hwnd) {
        if matches!(
            exe.as_str(),
            "startmenuexperiencehost.exe"
                | "searchhost.exe"
                | "shellexperiencehost.exe"
                | "lockapp.exe"
                | "textinputhost.exe"
        ) {
            return false;
        }
    }
    true
}

unsafe fn window_matches(hwnd: HWND, app_key: &str, self_pid: u32) -> bool {
    if !is_eligible_window(hwnd, self_pid) {
        return false;
    }
    if app_key == "active" {
        return true;
    }
    let cls = get_hwnd_class(hwnd);
    if app_key == "files" && cls != "CabinetWClass" {
        return false;
    }
    if matches!(app_key, "chrome" | "edge" | "brave") && cls != "Chrome_WidgetWin_1" {
        return false;
    }
    let Some(exe) = get_hwnd_exe(hwnd) else {
        return false;
    };
    if let Some(expected) = expected_exe(app_key) {
        if exe == expected {
            return true;
        }
    }
    let exe_stem = exe.trim_end_matches(".exe");
    exe_stem == app_key || exe_stem.contains(app_key)
}

unsafe fn find_matching_windows(app_key: &str) -> Vec<HWND> {
    let self_pid = GetCurrentProcessId();
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let mut cur = GetTopWindow(None).unwrap_or_default();
    while !cur.0.is_null() && seen.len() < 4096 {
        let key = cur.0 as usize;
        if !seen.insert(key) {
            break;
        }
        if window_matches(cur, app_key, self_pid) {
            found.push(cur);
        }
        cur = GetWindow(cur, GW_HWNDNEXT).unwrap_or_default();
    }
    found
}

unsafe fn select_target_window(app_key: &str) -> Option<HWND> {
    let self_pid = GetCurrentProcessId();
    let fg = GetForegroundWindow();
    if app_key == "active" {
        if is_eligible_window(fg, self_pid) {
            return Some(fg);
        }
        return find_matching_windows("active").into_iter().next();
    }
    if window_matches(fg, app_key, self_pid) {
        return Some(fg);
    }
    find_matching_windows(app_key).into_iter().next()
}

fn find_known_executable(app_key: &str) -> Option<(PathBuf, Vec<&'static str>)> {
    let env = |k: &str| std::env::var(k).ok();
    let prog_files: Vec<String> = ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"]
        .iter()
        .filter_map(|k| env(k))
        .collect();
    let local_app_data = env("LOCALAPPDATA");
    let sys_root = env("SystemRoot").unwrap_or_else(|| "C:\\Windows".to_string());

    let check_paths = |rels: &[&str], user_rel: Option<&str>| -> Option<PathBuf> {
        for base in &prog_files {
            for r in rels {
                let p = Path::new(base).join(r);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        if let (Some(la), Some(ur)) = (&local_app_data, user_rel) {
            let p = Path::new(la).join(ur);
            if p.is_file() {
                return Some(p);
            }
        }
        None
    };

    match app_key {
        "chrome" => check_paths(&["Google\\Chrome\\Application\\chrome.exe"], None)
            .map(|p| (p, vec![])),
        "edge" => check_paths(&["Microsoft\\Edge\\Application\\msedge.exe"], None)
            .map(|p| (p, vec![])),
        "brave" => check_paths(
            &["BraveSoftware\\Brave-Browser\\Application\\brave.exe"],
            Some("BraveSoftware\\Brave-Browser\\Application\\brave.exe"),
        )
        .map(|p| (p, vec![])),
        "firefox" => {
            check_paths(&["Mozilla Firefox\\firefox.exe"], None).map(|p| (p, vec![]))
        }
        "vscode" => check_paths(
            &["Microsoft VS Code\\Code.exe"],
            Some("Programs\\Microsoft VS Code\\Code.exe"),
        )
        .map(|p| (p, vec![])),
        "word" => check_paths(
            &[
                "Microsoft Office\\root\\Office16\\WINWORD.EXE",
                "Microsoft Office\\Office16\\WINWORD.EXE",
            ],
            None,
        )
        .map(|p| (p, vec![])),
        "excel" => check_paths(
            &[
                "Microsoft Office\\root\\Office16\\EXCEL.EXE",
                "Microsoft Office\\Office16\\EXCEL.EXE",
            ],
            None,
        )
        .map(|p| (p, vec![])),
        "powerpoint" => check_paths(
            &[
                "Microsoft Office\\root\\Office16\\POWERPNT.EXE",
                "Microsoft Office\\Office16\\POWERPNT.EXE",
            ],
            None,
        )
        .map(|p| (p, vec![])),
        "outlook" => check_paths(
            &[
                "Microsoft Office\\root\\Office16\\OUTLOOK.EXE",
                "Microsoft Office\\Office16\\OUTLOOK.EXE",
            ],
            None,
        )
        .map(|p| (p, vec![])),
        "vlc" => check_paths(&["VideoLAN\\VLC\\vlc.exe"], None).map(|p| (p, vec![])),
        "androidstudio" => check_paths(
            &[
                "Android\\Android Studio\\bin\\studio64.exe",
                "Android\\Android Studio\\bin\\studio.exe",
            ],
            Some("Android\\android-studio\\bin\\studio64.exe"),
        )
        .map(|p| (p, vec![])),
        "notepad" => Some((PathBuf::from(sys_root).join("System32\\notepad.exe"), vec![])),
        "cmd" => Some((PathBuf::from(sys_root).join("System32\\cmd.exe"), vec!["/d"])),
        "powershell" => Some((
            PathBuf::from(sys_root).join("System32\\WindowsPowerShell\\v1.0\\powershell.exe"),
            vec!["-NoProfile"],
        )),
        "taskmanager" => Some((PathBuf::from(sys_root).join("System32\\Taskmgr.exe"), vec![])),
        "paint" => Some((PathBuf::from(sys_root).join("System32\\mspaint.exe"), vec![])),
        "snippingtool" => {
            Some((PathBuf::from(sys_root).join("System32\\SnippingTool.exe"), vec![]))
        }
        "files" => Some((PathBuf::from(sys_root).join("explorer.exe"), vec![])),
        _ => None,
    }
}

fn store_or_uri_target(app_key: &str) -> Option<&'static str> {
    match app_key {
        "calculator" => Some("calc.exe"),
        "settings" => Some("ms-settings:"),
        "spotify" => Some("spotify:"),
        "slack" => Some("slack:"),
        "mail" => Some("mailto:"),
        "camera" => Some("microsoft.windows.camera:"),
        "calendar" => Some("outlookcal:"),
        "terminal" => Some("wt.exe"),
        "whatsapp" => Some("shell:AppsFolder\\5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App"),
        "teams" => Some("shell:AppsFolder\\MSTeams_8wekyb3d8bbwe!MSTeams"),
        _ => None,
    }
}

fn shell_open(target: &str, args: Option<&str>) -> Result<()> {
    let op = to_wide("open");
    let file = to_wide(target);
    let params = args.map(to_wide);
    let params_ptr = params
        .as_ref()
        .map(|v| PCWSTR(v.as_ptr()))
        .unwrap_or(PCWSTR::null());
    let res = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(op.as_ptr()),
            PCWSTR(file.as_ptr()),
            params_ptr,
            PCWSTR::null(),
            SW_SHOW,
        )
    };
    if (res.0 as isize) <= 32 {
        bail!("ShellExecuteW failed for '{target}' (code={})", res.0 as isize);
    }
    Ok(())
}

pub fn launch_app(name: &str) -> Result<String> {
    let app_key = normalize_app_key(name);
    if app_key.is_empty() {
        bail!("Empty application name");
    }

    // Window reuse (Jiwa-style): if the app already has a window open, focus/restore it.
    if app_key != "files" {
        if let Some(hwnd) = unsafe { select_target_window(&app_key) } {
            unsafe {
                if IsIconic(hwnd).as_bool() {
                    let _ = ShowWindowAsync(hwnd, SW_RESTORE);
                }
                let _ = SetForegroundWindow(hwnd);
            }
            return Ok(format!("Focused existing '{app_key}' window"));
        }
    }

    if let Some((exe_path, args)) = find_known_executable(&app_key) {
        let arg_str = if args.is_empty() {
            None
        } else {
            Some(args.join(" "))
        };
        shell_open(&exe_path.to_string_lossy(), arg_str.as_deref())?;
        return Ok(format!("Launched '{app_key}' ({})", exe_path.display()));
    }

    if let Some(uri_or_aumid) = store_or_uri_target(&app_key) {
        if uri_or_aumid.starts_with("shell:") {
            shell_open("explorer.exe", Some(uri_or_aumid))?;
        } else {
            shell_open(uri_or_aumid, None)?;
        }
        return Ok(format!("Launched '{app_key}'"));
    }

    // Fallback: try ShellExecuteW directly (works for App Paths like winword, excel, etc.)
    shell_open(&app_key, None)?;
    Ok(format!("Launched '{app_key}' via shell"))
}

unsafe fn get_monitor_work_area(hwnd: HWND) -> RECT {
    let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(hmon, &mut mi).as_bool() {
        mi.rcWork
    } else {
        RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        }
    }
}

unsafe fn snap_hwnd(hwnd: HWND, left_side: bool, work: RECT) -> Result<()> {
    let _ = ShowWindowAsync(hwnd, SW_RESTORE);
    let total_w = (work.right - work.left).max(200);
    let total_h = (work.bottom - work.top).max(200);
    let half_w = total_w / 2;
    let (x, w) = if left_side {
        (work.left, half_w)
    } else {
        (work.left + half_w, total_w - half_w)
    };
    SetWindowPos(
        hwnd,
        HWND_TOP,
        x,
        work.top,
        w,
        total_h,
        SWP_NOZORDER | SWP_SHOWWINDOW,
    )?;
    let _ = SetForegroundWindow(hwnd);
    Ok(())
}

pub fn window_control(operation: &str, target: &str, target2: Option<&str>) -> Result<String> {
    let op = operation.trim().to_lowercase();
    let t1 = normalize_app_key(if target.trim().is_empty() {
        "active"
    } else {
        target
    });

    if op == "side_by_side" {
        let mut windows = unsafe { find_matching_windows(&t1) };
        if windows.is_empty() && t1 != "active" {
            let _ = launch_app(&t1);
            std::thread::sleep(std::time::Duration::from_millis(650));
            windows = unsafe { find_matching_windows(&t1) };
        }
        let Some(&hwnd1) = windows.first() else {
            bail!("No open window found for '{t1}'");
        };

        let hwnd2 = if let Some(t2_raw) = target2.filter(|s| !s.trim().is_empty()) {
            let t2 = normalize_app_key(t2_raw);
            let mut w2 = unsafe { find_matching_windows(&t2) };
            if w2.is_empty() {
                let _ = launch_app(&t2);
                std::thread::sleep(std::time::Duration::from_millis(650));
                w2 = unsafe { find_matching_windows(&t2) };
            }
            w2.into_iter()
                .find(|&h| h != hwnd1)
                .ok_or_else(|| anyhow::anyhow!("No open window found for '{t2}'"))?
        } else {
            let all = unsafe { find_matching_windows("active") };
            all.into_iter()
                .find(|&h| h != hwnd1)
                .ok_or_else(|| anyhow::anyhow!("Need two open windows for side_by_side"))?
        };

        unsafe {
            let work = get_monitor_work_area(hwnd1);
            snap_hwnd(hwnd1, true, work)?;
            snap_hwnd(hwnd2, false, work)?;
        }
        return Ok(format!("Arranged '{t1}' and second window side by side"));
    }

    let hwnd = unsafe { select_target_window(&t1) }
        .ok_or_else(|| anyhow::anyhow!("No matching open window found for '{t1}'"))?;

    unsafe {
        match op.as_str() {
            "close" | "close_window" => {
                PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0))?;
                Ok(format!("Closed '{t1}' window"))
            }
            "minimize" | "minimize_window" => {
                let _ = ShowWindowAsync(hwnd, SW_MINIMIZE);
                Ok(format!("Minimized '{t1}' window"))
            }
            "maximize" | "maximize_window" => {
                let _ = ShowWindowAsync(hwnd, SW_MAXIMIZE);
                let _ = SetForegroundWindow(hwnd);
                Ok(format!("Maximized '{t1}' window"))
            }
            "restore" | "restore_window" => {
                let _ = ShowWindowAsync(hwnd, SW_RESTORE);
                let _ = SetForegroundWindow(hwnd);
                Ok(format!("Restored '{t1}' window"))
            }
            "focus" | "focus_window" => {
                if IsIconic(hwnd).as_bool() {
                    let _ = ShowWindowAsync(hwnd, SW_RESTORE);
                }
                let _ = SetForegroundWindow(hwnd);
                Ok(format!("Focused '{t1}' window"))
            }
            "snap_left" => {
                let work = get_monitor_work_area(hwnd);
                snap_hwnd(hwnd, true, work)?;
                Ok(format!("Snapped '{t1}' window left"))
            }
            "snap_right" => {
                let work = get_monitor_work_area(hwnd);
                snap_hwnd(hwnd, false, work)?;
                Ok(format!("Snapped '{t1}' window right"))
            }
            _ => bail!("Unsupported window_control operation: {operation}"),
        }
    }
}
