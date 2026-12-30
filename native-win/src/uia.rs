use anyhow::{bail, Result};
use std::collections::VecDeque;
use std::time::{Duration, Instant};
use windows::core::{Interface, BSTR, VARIANT};
use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Ole::{
    SafeArrayDestroy, SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationCacheRequest, IUIAutomationElement,
    IUIAutomationInvokePattern, IUIAutomationSelectionItemPattern, IUIAutomationTogglePattern,
    IUIAutomationTreeWalker, IUIAutomationValuePattern, TreeScope_Descendants,
    UIA_AutomationIdPropertyId, UIA_BoundingRectanglePropertyId, UIA_ButtonControlTypeId,
    UIA_CheckBoxControlTypeId, UIA_ClassNamePropertyId, UIA_ComboBoxControlTypeId,
    UIA_CONTROLTYPE_ID, UIA_ControlTypePropertyId, UIA_DocumentControlTypeId,
    UIA_EditControlTypeId, UIA_HyperlinkControlTypeId, UIA_ImageControlTypeId,
    UIA_InvokePatternId, UIA_IsEnabledPropertyId, UIA_IsOffscreenPropertyId,
    UIA_IsPasswordPropertyId, UIA_ListItemControlTypeId, UIA_MenuItemControlTypeId,
    UIA_NamePropertyId, UIA_PaneControlTypeId, UIA_ProcessIdPropertyId,
    UIA_RadioButtonControlTypeId, UIA_SelectionItemPatternId, UIA_TabItemControlTypeId,
    UIA_TextControlTypeId, UIA_TogglePatternId, UIA_ValuePatternId, UIA_WindowControlTypeId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetForegroundWindow, GetWindowTextW, SendMessageTimeoutW, WindowFromPoint,
    GA_ROOT, OBJID_CLIENT, SMTO_ABORTIFHUNG, WM_GETOBJECT,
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

const INTERACTIVE_CONTROL_TYPES: &[UIA_CONTROLTYPE_ID] = &[
    UIA_ButtonControlTypeId,
    UIA_EditControlTypeId,
    UIA_MenuItemControlTypeId,
    UIA_ListItemControlTypeId,
    UIA_TabItemControlTypeId,
    UIA_HyperlinkControlTypeId,
    UIA_CheckBoxControlTypeId,
    UIA_RadioButtonControlTypeId,
    UIA_ComboBoxControlTypeId,
];

fn is_interactive_type(ct: UIA_CONTROLTYPE_ID) -> bool {
    INTERACTIVE_CONTROL_TYPES.contains(&ct)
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
            60,
            Some(&mut result),
        );
    }
}

fn build_cache_request(uia: &IUIAutomation) -> Result<IUIAutomationCacheRequest> {
    unsafe {
        let cache = uia.CreateCacheRequest()?;
        cache.AddProperty(UIA_ControlTypePropertyId)?;
        cache.AddProperty(UIA_ProcessIdPropertyId)?;
        cache.AddProperty(UIA_IsPasswordPropertyId)?;
        cache.AddProperty(UIA_IsOffscreenPropertyId)?;
        cache.AddProperty(UIA_IsEnabledPropertyId)?;
        cache.AddProperty(UIA_BoundingRectanglePropertyId)?;
        cache.AddProperty(UIA_NamePropertyId)?;
        cache.AddProperty(UIA_AutomationIdPropertyId)?;
        cache.AddProperty(UIA_ClassNamePropertyId)?;
        Ok(cache)
    }
}

/// Verify via native hit-testing that `(x, y)` belongs to `fg_hwnd` and hits `element`
/// (or a container ancestor of `element`, as Chromium often returns a Document/Group).
/// Ported from Jiwa's `ActiveWindow.Hit` + `ActiveWindow.Covers`.
unsafe fn is_point_unoccluded(
    uia: &IUIAutomation,
    walker: &IUIAutomationTreeWalker,
    root: &IUIAutomationElement,
    fg_hwnd: windows::Win32::Foundation::HWND,
    element: &IUIAutomationElement,
    x: i32,
    y: i32,
) -> bool {
    let pt = POINT { x, y };
    if !fg_hwnd.0.is_null() {
        let hit_hwnd = WindowFromPoint(pt);
        if hit_hwnd.0.is_null() || GetAncestor(hit_hwnd, GA_ROOT) != fg_hwnd {
            return false;
        }
    }
    let Ok(mut hit) = uia.ElementFromPoint(pt) else {
        return false;
    };
    // A button's caption or icon can be the deepest element at its center.
    for _ in 0..4 {
        let ct = hit.CurrentControlType().unwrap_or(UIA_PaneControlTypeId);
        if ct != UIA_TextControlTypeId && ct != UIA_ImageControlTypeId {
            break;
        }
        match walker.GetParentElement(&hit) {
            Ok(p) => hit = p,
            Err(_) => return false,
        }
    }
    if uia
        .CompareElements(element, &hit)
        .map(|b| b.as_bool())
        .unwrap_or(false)
    {
        return true;
    }
    let hit_ct = hit.CurrentControlType().unwrap_or(UIA_PaneControlTypeId);
    if is_interactive_type(hit_ct) {
        return false;
    }
    let mut cur = element.clone();
    for _ in 0..32 {
        let Ok(parent) = walker.GetParentElement(&cur) else {
            return false;
        };
        if uia
            .CompareElements(&parent, &hit)
            .map(|b| b.as_bool())
            .unwrap_or(false)
        {
            return true;
        }
        if uia
            .CompareElements(&parent, root)
            .map(|b| b.as_bool())
            .unwrap_or(false)
        {
            return false;
        }
        cur = parent;
    }
    false
}

pub fn get_ui_tree(
    max_elements: usize,
    desktop: bool,
    background_mode: bool,
) -> Result<UiTreeResult> {
    let uia = init_uia()?;
    let cache = build_cache_request(&uia)?;
    let screen = get_screen_info();
    let vx1 = screen.virtual_x;
    let vy1 = screen.virtual_y;
    let vx2 = vx1 + screen.virtual_width;
    let vy2 = vy1 + screen.virtual_height;
    let self_pid = unsafe { GetCurrentProcessId() as i32 };
    let started = Instant::now();
    let budget = Duration::from_millis(550);

    unsafe {
        let fg_hwnd = GetForegroundWindow();
        let mut title_buf = [0u16; 256];
        let title_len = GetWindowTextW(fg_hwnd, &mut title_buf);
        let window_title = String::from_utf16_lossy(&title_buf[..title_len as usize]);

        let root = if desktop || fg_hwnd.0.is_null() {
            uia.GetRootElementBuildCache(&cache)?
        } else {
            wake_chromium_accessibility(fg_hwnd);
            match uia.ElementFromHandleBuildCache(fg_hwnd, &cache) {
                Ok(el) => el,
                Err(_) => uia.GetRootElementBuildCache(&cache)?,
            }
        };

        // Build an OrCondition over interactive control types combined with IsOffscreen == false.
        let mut type_cond = uia.CreatePropertyCondition(
            UIA_ControlTypePropertyId,
            &VARIANT::from(INTERACTIVE_CONTROL_TYPES[0].0),
        )?;
        for ct in &INTERACTIVE_CONTROL_TYPES[1..] {
            let next_cond = uia.CreatePropertyCondition(
                UIA_ControlTypePropertyId,
                &VARIANT::from(ct.0),
            )?;
            type_cond = uia.CreateOrCondition(&type_cond, &next_cond)?;
        }
        let not_offscreen =
            uia.CreatePropertyCondition(UIA_IsOffscreenPropertyId, &VARIANT::from(false))?;
        let filter = uia.CreateAndCondition(&type_cond, &not_offscreen)?;

        let walker = uia.ControlViewWalker()?;
        let found = root.FindAllBuildCache(TreeScope_Descendants, &filter, &cache)?;
        let total = found.Length()? as usize;

        let mut elements = Vec::with_capacity(max_elements.min(total));

        for idx in 0..total {
            if elements.len() >= max_elements || started.elapsed() >= budget {
                break;
            }
            let Ok(el) = found.GetElement(idx as i32) else {
                continue;
            };

            let pid = el.CachedProcessId().unwrap_or(0);
            let is_password = el.CachedIsPassword().map(|b| b.as_bool()).unwrap_or(false);
            let offscreen = el.CachedIsOffscreen().map(|b| b.as_bool()).unwrap_or(false);
            let ct = el.CachedControlType().unwrap_or(UIA_PaneControlTypeId);

            if is_password || offscreen || pid == self_pid {
                continue;
            }

            let is_enabled = el.CachedIsEnabled().map(|b| b.as_bool()).unwrap_or(true);
            if !is_enabled {
                continue;
            }

            if let Ok(r) = el.CachedBoundingRectangle() {
                let rect = Rect {
                    left: r.left.max(vx1),
                    top: r.top.max(vy1),
                    right: r.right.min(vx2),
                    bottom: r.bottom.min(vy2),
                };
                if rect.width() >= 3 && rect.height() >= 3 {
                    let name = el.CachedName().map(|b| b.to_string()).unwrap_or_default();
                    let name_trimmed = name.trim();
                    if !name_trimmed.is_empty() && name_trimmed.len() <= 96 {
                        let (cx, cy) = rect.center();
                        let visible = desktop
                            || is_point_unoccluded(
                                &uia, &walker, &root, fg_hwnd, &el, cx, cy,
                            );
                        if visible {
                            let automation_id = el
                                .CachedAutomationId()
                                .map(|b| b.to_string())
                                .unwrap_or_default();
                            let class_name = el
                                .CachedClassName()
                                .map(|b| b.to_string())
                                .unwrap_or_default();

                            let id = elements.len() + 1;
                            let runtime_id = if background_mode {
                                get_runtime_id(&el)
                            } else {
                                Vec::new()
                            };
                            elements.push(UiElement {
                                id,
                                name: name_trimmed.to_string(),
                                control_type: control_type_name(ct).to_string(),
                                automation_id,
                                class_name,
                                rect,
                                center: (cx, cy),
                                is_enabled,
                                supports_invoke: false,
                                supports_value: false,
                                runtime_id,
                            });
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
            if visited > 800 {
                break;
            }
            visited += 1;
            if get_runtime_id(&el) == target {
                return Ok(el);
            }
            if depth < 16 {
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
