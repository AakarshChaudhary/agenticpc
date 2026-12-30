mod capture;
mod clipboard;
mod input;
mod killswitch;
mod overlay;
mod protocol;
mod uia;
mod window_ctrl;

use anyhow::Result;
use futures_util::{SinkExt, StreamExt};
use std::net::SocketAddr;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast;
use tokio_tungstenite::{accept_async, tungstenite::Message};
use tracing::{error, info, warn};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

use crate::killswitch::{is_aborted, reset_abort, start_killswitch};
use crate::protocol::{ActionRequest, ActionResult, WsRequest, WsResponse};

fn enable_per_monitor_dpi() {
    unsafe {
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_err() {
            warn!("Could not set DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2");
        } else {
            info!("Per-Monitor V2 DPI awareness enabled.");
        }
    }
}

async fn handle_request(req: WsRequest) -> WsResponse {
    match req {
        WsRequest::Ping { id } => WsResponse::Pong { id },
        WsRequest::ResetAbort { id } => {
            reset_abort();
            WsResponse::Ok {
                id,
                message: "abort_flag_reset".to_string(),
            }
        }
        WsRequest::GetClipboard { id } => {
            match tokio::task::spawn_blocking(clipboard::get_clipboard_text).await {
                Ok(Ok(text)) => WsResponse::ClipboardText { id, text },
                Ok(Err(e)) => WsResponse::Error {
                    id,
                    error: e.to_string(),
                },
                Err(e) => WsResponse::Error {
                    id,
                    error: format!("Clipboard task panicked: {e}"),
                },
            }
        }
        WsRequest::SetClipboard { id, text } => {
            match tokio::task::spawn_blocking(move || clipboard::set_clipboard_text(&text)).await {
                Ok(Ok(())) => WsResponse::Ok {
                    id,
                    message: "clipboard_set".to_string(),
                },
                Ok(Err(e)) => WsResponse::Error {
                    id,
                    error: e.to_string(),
                },
                Err(e) => WsResponse::Error {
                    id,
                    error: format!("Clipboard task panicked: {e}"),
                },
            }
        }
        WsRequest::GetScreenInfo { id } => {
            let data = capture::get_screen_info();
            WsResponse::ScreenInfo { id, data }
        }
        WsRequest::CaptureScreen { id, format } => {
            match tokio::task::spawn_blocking(move || capture::capture_virtual_screen(&format)).await
            {
                Ok(Ok(data)) => WsResponse::CaptureResult { id, data },
                Ok(Err(e)) => WsResponse::Error {
                    id,
                    error: e.to_string(),
                },
                Err(e) => WsResponse::Error {
                    id,
                    error: format!("Capture task panicked: {e}"),
                },
            }
        }
        WsRequest::GetUiTree {
            id,
            max_elements,
            desktop,
            background_mode,
        } => {
            match tokio::task::spawn_blocking(move || {
                uia::get_ui_tree(max_elements, desktop, background_mode)
            })
            .await
            {
                Ok(Ok(data)) => WsResponse::UiTreeResult { id, data },
                Ok(Err(e)) => WsResponse::Error {
                    id,
                    error: e.to_string(),
                },
                Err(e) => WsResponse::Error {
                    id,
                    error: format!("UIA task panicked: {e}"),
                },
            }
        }
        WsRequest::ExecuteAction {
            id,
            action,
            dry_run,
        } => {
            if is_aborted() {
                return WsResponse::Error {
                    id,
                    error: "Execution blocked: kill switch active (call reset_abort to clear)"
                        .to_string(),
                };
            }
            if dry_run {
                if let ActionRequest::Click {
                    x,
                    y,
                    ref target_rect,
                    ..
                } = action
                {
                    overlay::show_target_ring(x, y, target_rect.clone(), 500);
                }
                let detail = format!("DRY-RUN preview: {:?}", action);
                info!("{detail}");
                return WsResponse::ActionResult {
                    id,
                    data: ActionResult {
                        executed: false,
                        dry_run: true,
                        method: "dry_run".to_string(),
                        detail,
                    },
                };
            }

            let res = tokio::task::spawn_blocking(move || execute_live_action(action)).await;
            match res {
                Ok(Ok((method, detail))) => WsResponse::ActionResult {
                    id,
                    data: ActionResult {
                        executed: true,
                        dry_run: false,
                        method,
                        detail,
                    },
                },
                Ok(Err(e)) => WsResponse::Error {
                    id,
                    error: e.to_string(),
                },
                Err(e) => WsResponse::Error {
                    id,
                    error: format!("Action task panicked: {e}"),
                },
            }
        }
    }
}

fn execute_live_action(action: ActionRequest) -> Result<(String, String)> {
    match action {
        ActionRequest::Click {
            x,
            y,
            button,
            double_click,
            runtime_id,
            target_rect,
            background_mode,
        } => {
            overlay::show_target_ring(x, y, target_rect, 340);
            if background_mode && !double_click && button.eq_ignore_ascii_case("left") {
                if let Some(ref rid) = runtime_id {
                    if let Ok(method) = uia::invoke_element_by_runtime_id(rid) {
                        return Ok((
                            method,
                            format!("Invoked element in background without moving cursor"),
                        ));
                    }
                }
            }
            input::click(x, y, &button, double_click)?;
            Ok((
                "send_input_click".to_string(),
                format!("Clicked ({x}, {y}) button={button} double={double_click}"),
            ))
        }
        ActionRequest::Move { x, y } => {
            input::move_mouse(x, y)?;
            Ok(("send_input_move".to_string(), format!("Moved to ({x}, {y})")))
        }
        ActionRequest::Drag { x1, y1, x2, y2 } => {
            input::drag(x1, y1, x2, y2)?;
            Ok((
                "send_input_drag".to_string(),
                format!("Dragged ({x1}, {y1}) -> ({x2}, {y2})"),
            ))
        }
        ActionRequest::Scroll {
            x,
            y,
            delta_x,
            delta_y,
        } => {
            input::scroll(x, y, delta_x, delta_y)?;
            Ok((
                "send_input_scroll".to_string(),
                format!("Scrolled ({delta_x}, {delta_y}) at ({x}, {y})"),
            ))
        }
        ActionRequest::TypeText {
            text,
            runtime_id,
            background_mode,
            ..
        } => {
            if background_mode {
                if let Some(ref rid) = runtime_id {
                    if let Ok(method) = uia::set_value_by_runtime_id(rid, &text) {
                        return Ok((method, format!("Set value in background ({} chars)", text.len())));
                    }
                }
            }
            input::type_text(&text)?;
            Ok((
                "send_input_unicode".to_string(),
                format!("Typed {} chars", text.len()),
            ))
        }
        ActionRequest::Hotkey { keys } => {
            input::hotkey(&keys)?;
            Ok((
                "send_input_hotkey".to_string(),
                format!("Pressed hotkey {:?}", keys),
            ))
        }
        ActionRequest::LaunchApp { name } => {
            let detail = window_ctrl::launch_app(&name)?;
            Ok(("win32_launch_app".to_string(), detail))
        }
        ActionRequest::WindowControl {
            operation,
            target,
            target2,
        } => {
            let detail = window_ctrl::window_control(&operation, &target, target2.as_deref())?;
            Ok(("win32_window_control".to_string(), detail))
        }
    }
}

async fn handle_connection(
    stream: TcpStream,
    addr: SocketAddr,
    mut abort_rx: broadcast::Receiver<String>,
) {
    info!("Client connected: {addr}");
    let ws_stream = match accept_async(stream).await {
        Ok(ws) => ws,
        Err(e) => {
            error!("WebSocket handshake failed for {addr}: {e}");
            return;
        }
    };

    let (mut write, mut read) = ws_stream.split();

    loop {
        tokio::select! {
            msg = read.next() => {
                match msg {
                    Some(Ok(Message::Text(txt))) => {
                        let response = match serde_json::from_str::<WsRequest>(&txt) {
                            Ok(req) => handle_request(req).await,
                            Err(e) => WsResponse::Error {
                                id: "unknown".to_string(),
                                error: format!("Invalid request JSON: {e}"),
                            },
                        };
                        let json = serde_json::to_string(&response).unwrap_or_else(|e| {
                            format!("{{\"type\":\"error\",\"id\":\"unknown\",\"error\":\"{e}\"}}")
                        });
                        if write.send(Message::Text(json.into())).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(e)) => {
                        warn!("WebSocket read error from {addr}: {e}");
                        break;
                    }
                    _ => {}
                }
            }
            Ok(reason) = abort_rx.recv() => {
                let evt = WsResponse::AbortEvent { reason };
                if let Ok(json) = serde_json::to_string(&evt) {
                    let _ = write.send(Message::Text(json.into())).await;
                }
            }
        }
    }
    info!("Client disconnected: {addr}");
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "pilot_native=info".into()),
        )
        .init();

    enable_per_monitor_dpi();
    overlay::start_overlay();
    let abort_tx_rx = start_killswitch();
    // Keep a dummy receiver alive so broadcast channel never closes
    let (abort_bcast, _) = broadcast::channel::<String>(16);
    let abort_bcast_clone = abort_bcast.clone();
    tokio::spawn(async move {
        let mut rx = abort_tx_rx;
        while let Ok(reason) = rx.recv().await {
            let _ = abort_bcast_clone.send(reason);
        }
    });

    let addr = std::env::var("PILOT_WS_ADDR").unwrap_or_else(|_| "127.0.0.1:8765".to_string());
    let listener = TcpListener::bind(&addr).await?;
    info!("pilot-native listening on ws://{addr}");

    while let Ok((stream, peer)) = listener.accept().await {
        let rx = abort_bcast.subscribe();
        tokio::spawn(handle_connection(stream, peer, rx));
    }
    Ok(())
}
