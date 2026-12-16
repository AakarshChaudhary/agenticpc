use anyhow::{bail, Result};
use std::collections::VecDeque;
use windows::core::{Interface, BSTR};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Ole::{
    SafeArrayDestroy, SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern,
    IUIAutomationSelectionItemPattern, IUIAutomationTogglePattern, IUIAutomationValuePattern,
    UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId, UIA_ComboBoxControlTypeId,
    UIA_CONTROLTYPE_ID, UIA_DocumentControlTypeId, UIA_EditControlTypeId,
    UIA_HyperlinkControlTypeId, UIA_InvokePatternId, UIA_ListItemControlTypeId,
    UIA_MenuItemControlTypeId, UIA_PaneControlTypeId, UIA_RadioButtonControlTypeId,
    UIA_SelectionItemPatternId, UIA_TabItemControlTypeId, UIA_TextControlTypeId,
    UIA_TogglePatternId, UIA_ValuePatternId, UIA_WindowControlTypeId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowTextW, SendMessageTimeoutW, OBJID_CLIENT, SMTO_ABORTIFHUNG,
    WM_GETOBJECT,
};

use crate::capture::get_screen_info;
use crate::protocol::{Rect, UiElement, UiTreeResult};

fn init_uia() -> Result<IUIAutomation> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        Ok(uia)
    }
}

fn control_type_name(ct: UIA_CONTROLTYPE_ID) -> &'static str {
    match ct {
        x if x == UIA_ButtonControlTypeId => "Button",
        x if x == UIA_EditControlTypeId => "Edit",
        x if x == UIA_MenuItemControlTypeId => "MenuItem",
        x if x == UIA_ListItemControlTypeId => "ListItem",
        x if x == UIA_TabItemControlTypeId => "TabItem",
        x if x == UIA_HyperlinkControlTypeId => "Hyperlink",
        x if x == UIA_CheckBoxControlTypeId => "CheckBox",
        x if x == UIA_RadioButtonControlTypeId => "RadioButton",
        x if x == UIA_ComboBoxControlTypeId => "ComboBox",
        x if x == UIA_TextControlTypeId => "Text",
        x if x == UIA_DocumentControlTypeId => "Document",
        x if x == UIA_WindowControlTypeId => "Window",
        x if x == UIA_PaneControlTypeId => "Pane",
        _ => "Control",
    }
}

fn is_interactive_type(ct: UIA_CONTROLTYPE_ID) -> bool {
    ct == UIA_ButtonControlTypeId
        || ct == UIA_EditControlTypeId
        || ct == UIA_MenuItemControlTypeId
        || ct == UIA_ListItemControlTypeId
        || ct == UIA_TabItemControlTypeId
        || ct == UIA_HyperlinkControlTypeId
        || ct == UIA_CheckBoxControlTypeId
        || ct == UIA_RadioButtonControlTypeId
        || ct == UIA_ComboBoxControlTypeId
        || ct == UIA_DocumentControlTypeId
}

fn get_runtime_id(el: &IUIAutomationElement) -> Vec<i32> {
    unsafe {
        let Ok(sa) = el.GetRuntimeId() else {
            return Vec::new();
        };
        if sa.is_null() {
            return Vec::new();
        }
        let mut out = Vec::new();
        if let (Ok(lbound), Ok(ubound)) = (SafeArrayGetLBound(sa, 1), SafeArrayGetUBound(sa, 1)) {
            for idx in lbound..=ubound {
                let mut val = 0i32;
                if SafeArrayGetElement(sa, &idx, &mut val as *mut i32 as *mut _).is_ok() {
                    out.push(val);
                }
            }
        }
        let _ = SafeArrayDestroy(sa);
        out
    }
}

fn wake_chromium_accessibility(hwnd: windows::Win32::Foundation::HWND) {
    unsafe {
        let mut result = 0usize;
        let _ = SendMessageTimeoutW(
            hwnd,
            WM_GETOBJECT,
            WPARAM(0),
            LPARAM(OBJID_CLIENT.0 as isize),
            SMTO_ABORTIFHUNG,
            80,
            Some(&mut result),
        );
    }
}

pub fn get_ui_tree(max_elements: usize, desktop: bool) -> Result<UiTreeResult> {
    let uia = init_uia()?;
    let screen = get_screen_info();
    let vx1 = screen.virtual_x;
    let vy1 = screen.virtual_y;
    let vx2 = vx1 + screen.virtual_width;
    let vy2 = vy1 + screen.virtual_height;

    unsafe {
        let fg_hwnd = GetForegroundWindow();
        let mut title_buf = [0u16; 256];
        let title_len = GetWindowTextW(fg_hwnd, &mut title_buf);
        let window_title = String::from_utf16_lossy(&title_buf[..title_len as usize]);

        let root = if desktop || fg_hwnd.0.is_null() {
            uia.GetRootElement()?
        } else {
            wake_chromium_accessibility(fg_hwnd);
            match uia.ElementFromHandle(fg_hwnd) {
                Ok(el) => el,
                Err(_) => uia.GetRootElement()?,
            }
        };

        let walker = uia.ControlViewWalker()?;
        let mut queue: VecDeque<(IUIAutomationElement, usize)> = VecDeque::new();
        queue.push_back((root, 0));

        let mut elements = Vec::new();
        let max_depth = 12usize;
        let mut visited = 0usize;
        let max_visited = 1500usize;

        while let Some((el, depth)) = queue.pop_front() {
            if elements.len() >= max_elements || visited >= max_visited {
                break;
            }
            visited += 1;

            let offscreen = el.CurrentIsOffscreen().map(|b| b.as_bool()).unwrap_or(false);
            if !offscreen {
                if let Ok(r) = el.CurrentBoundingRectangle() {
                    let rect = Rect {
                        left: r.left.max(vx1),
                        top: r.top.max(vy1),
                        right: r.right.min(vx2),
                        bottom: r.bottom.min(vy2),
                    };
                    if rect.width() >= 4 && rect.height() >= 4 {
                        let ct = el.CurrentControlType().unwrap_or(UIA_PaneControlTypeId);
                        let name = el.CurrentName().map(|b| b.to_string()).unwrap_or_default();
                        let automation_id = el
                            .CurrentAutomationId()
                            .map(|b| b.to_string())
                            .unwrap_or_default();
                        let class_name = el
                            .CurrentClassName()
                            .map(|b| b.to_string())
                            .unwrap_or_default();
                        let is_enabled =
                            el.CurrentIsEnabled().map(|b| b.as_bool()).unwrap_or(true);

                        let supports_invoke = el.GetCurrentPattern(UIA_InvokePatternId).is_ok()
                            || el.GetCurrentPattern(UIA_TogglePatternId).is_ok()
                            || el.GetCurrentPattern(UIA_SelectionItemPatternId).is_ok();
                        let supports_value = el.GetCurrentPattern(UIA_ValuePatternId).is_ok();

                        let keep = depth > 0
                            && (is_interactive_type(ct)
                                || supports_invoke
                                || supports_value
                                || (!name.trim().is_empty() && ct != UIA_WindowControlTypeId && ct != UIA_PaneControlTypeId));

                        if keep {
                            let id = elements.len() + 1;
                            let center = rect.center();
                            let runtime_id = get_runtime_id(&el);
                            elements.push(UiElement {
                                id,
                                name,
                                control_type: control_type_name(ct).to_string(),
                                automation_id,
                                class_name,
                                rect,
                                center,
                                is_enabled,
                                supports_invoke,
                                supports_value,
                                runtime_id,
                            });
                        }
                    }
                }
            }

            if depth < max_depth {
                if let Ok(mut child) = walker.GetFirstChildElement(&el) {
                    loop {
                        queue.push_back((child.clone(), depth + 1));
                        match walker.GetNextSiblingElement(&child) {
                            Ok(next) => child = next,
                            Err(_) => break,
                        }
                    }
                }
            }
        }

        Ok(UiTreeResult {
            window_title,
            elements,
        })
    }
}

fn find_by_runtime_id(uia: &IUIAutomation, target: &[i32]) -> Result<IUIAutomationElement> {
    if target.is_empty() {
        bail!("Empty runtime_id");
    }
    unsafe {
        let fg = GetForegroundWindow();
        let root = if fg.0.is_null() {
            uia.GetRootElement()?
        } else {
            uia.ElementFromHandle(fg)?
        };
        let walker = uia.ControlViewWalker()?;
        let mut queue = VecDeque::new();
        queue.push_back((root, 0usize));

        let mut visited = 0usize;
        while let Some((el, depth)) = queue.pop_front() {
            if visited > 1500 {
                break;
            }
            visited += 1;
            if get_runtime_id(&el) == target {
                return Ok(el);
            }
            if depth < 12 {
                if let Ok(mut child) = walker.GetFirstChildElement(&el) {
                    loop {
                        queue.push_back((child.clone(), depth + 1));
                        match walker.GetNextSiblingElement(&child) {
                            Ok(next) => child = next,
                            Err(_) => break,
                        }
                    }
                }
            }
        }
    }
    bail!("Element with runtime_id {:?} not found", target)
}

pub fn invoke_element_by_runtime_id(runtime_id: &[i32]) -> Result<String> {
    let uia = init_uia()?;
    let el = find_by_runtime_id(&uia, runtime_id)?;
    unsafe {
        if let Ok(pat) = el.GetCurrentPattern(UIA_InvokePatternId) {
            let invoke: IUIAutomationInvokePattern = pat.cast()?;
            invoke.Invoke()?;
            return Ok("uia_invoke".to_string());
        }
        if let Ok(pat) = el.GetCurrentPattern(UIA_TogglePatternId) {
            let toggle: IUIAutomationTogglePattern = pat.cast()?;
            toggle.Toggle()?;
            return Ok("uia_toggle".to_string());
        }
        if let Ok(pat) = el.GetCurrentPattern(UIA_SelectionItemPatternId) {
            let sel: IUIAutomationSelectionItemPattern = pat.cast()?;
            sel.Select()?;
            return Ok("uia_select".to_string());
        }
    }
    bail!("Element does not support Invoke/Toggle/SelectionItem UIA patterns")
}

pub fn set_value_by_runtime_id(runtime_id: &[i32], text: &str) -> Result<String> {
    let uia = init_uia()?;
    let el = find_by_runtime_id(&uia, runtime_id)?;
    unsafe {
        if let Ok(pat) = el.GetCurrentPattern(UIA_ValuePatternId) {
            let val: IUIAutomationValuePattern = pat.cast()?;
            val.SetValue(&BSTR::from(text))?;
            return Ok("uia_set_value".to_string());
        }
    }
    bail!("Element does not support ValuePattern")
}
