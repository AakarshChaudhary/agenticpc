use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(&self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(&self) -> i32 {
        (self.bottom - self.top).max(0)
    }

    pub fn center(&self) -> (i32, i32) {
        ((self.left + self.right) / 2, (self.top + self.bottom) / 2)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScreenInfo {
    pub virtual_x: i32,
    pub virtual_y: i32,
    pub virtual_width: i32,
    pub virtual_height: i32,
    pub primary_width: i32,
    pub primary_height: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptureResult {
    pub width: u32,
    pub height: u32,
    pub virtual_x: i32,
    pub virtual_y: i32,
    pub format: String,
    pub frame_hash: String,
    pub image_base64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiElement {
    pub id: usize,
    pub name: String,
    pub control_type: String,
    pub automation_id: String,
    pub class_name: String,
    pub rect: Rect,
    pub center: (i32, i32),
    pub is_enabled: bool,
    pub supports_invoke: bool,
    pub supports_value: bool,
    pub runtime_id: Vec<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiTreeResult {
    pub window_title: String,
    pub elements: Vec<UiElement>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WsRequest {
    Ping {
        id: String,
    },
    GetScreenInfo {
        id: String,
    },
    CaptureScreen {
        id: String,
        #[serde(default = "default_format")]
        format: String,
    },
    GetUiTree {
        id: String,
        #[serde(default = "default_max_elements")]
        max_elements: usize,
        #[serde(default)]
        desktop: bool,
        #[serde(default)]
        background_mode: bool,
    },
    ExecuteAction {
        id: String,
        action: ActionRequest,
        #[serde(default)]
        dry_run: bool,
    },
    ResetAbort {
        id: String,
    },
    GetClipboard {
        id: String,
    },
    SetClipboard {
        id: String,
        text: String,
    },
}

fn default_format() -> String {
    "png".to_string()
}

fn default_max_elements() -> usize {
    120
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ActionRequest {
    Click {
        x: i32,
        y: i32,
        #[serde(default = "default_left")]
        button: String,
        #[serde(default)]
        double_click: bool,
        #[serde(default)]
        runtime_id: Option<Vec<i32>>,
        #[serde(default)]
        target_rect: Option<Rect>,
        #[serde(default)]
        background_mode: bool,
    },
    Move {
        x: i32,
        y: i32,
    },
    Drag {
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
    },
    Scroll {
        x: i32,
        y: i32,
        #[serde(default)]
        delta_x: i32,
        #[serde(default)]
        delta_y: i32,
    },
    TypeText {
        text: String,
        #[serde(default)]
        runtime_id: Option<Vec<i32>>,
        #[serde(default)]
        target_rect: Option<Rect>,
        #[serde(default)]
        background_mode: bool,
    },
    Hotkey {
        keys: Vec<String>,
    },
    LaunchApp {
        name: String,
    },
    WindowControl {
        operation: String,
        #[serde(default)]
        target: String,
        #[serde(default)]
        target2: Option<String>,
    },
}

fn default_left() -> String {
    "left".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionResult {
    pub executed: bool,
    pub dry_run: bool,
    pub method: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WsResponse {
    Pong {
        id: String,
    },
    ScreenInfo {
        id: String,
        data: ScreenInfo,
    },
    CaptureResult {
        id: String,
        data: CaptureResult,
    },
    UiTreeResult {
        id: String,
        data: UiTreeResult,
    },
    ActionResult {
        id: String,
        data: ActionResult,
    },
    Ok {
        id: String,
        message: String,
    },
    ClipboardText {
        id: String,
        text: String,
    },
    Error {
        id: String,
        error: String,
    },
    AbortEvent {
        reason: String,
    },
}
