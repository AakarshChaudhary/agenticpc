# Freefall-Win (Windows Skydive Clone — Google Gemini Edition)

A Windows-native voice/text + screen control agent inspired by [`walidboulanouar/freefall`](https://github.com/walidboulanouar/freefall), built with **Rust** (Windows senses & actuator) and **Python** (Google Gemini planner & Set-of-Mark grounding).

## Architecture

1. **`native-win/` (Rust + `windows-rs`)**:
   - **Per-Monitor V2 DPI Awareness** (`DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2`) for exact 1:1 pixel coordinates across multi-monitor setups.
   - **Virtual Screen Capture** (`BitBlt` + `CAPTUREBLT`) with FNV-1a frame hashing.
   - **Windows UI Automation (`IUIAutomation`)** with Chromium/Electron `WM_GETOBJECT` wake-up, extracting interactive elements + `RuntimeId`s and supporting **Background Mode** (`InvokePattern` / `ValuePattern`).
   - **Accurate Input (`SendInput`)** using `MOUSEEVENTF_VIRTUALDESK` and `KEYEVENTF_UNICODE`.
   - **Emergency Kill Switch**: Low-level keyboard hook (`WH_KEYBOARD_LL`) — double-tap `Esc` at any time to abort and release all held keys.

2. **`brain/` (Python + `uv` + `google-genai`)**:
   - **Google Gemini** (`gemini-2.5-flash` / `gemini-2.5-pro`) with Pydantic structured outputs.
   - **Hybrid Grounding**: Set-of-Mark (SoM) numbered UIA bounding boxes first, with normalized `[0..1000]` + 2nd-pass **crop-and-zoom verification** fallback.
   - **Safety Gate**: Defaults to `--dry-run` (pass `--live` to execute) and prompts before risky actions.

## Setup & Run

1. Copy `.env.example` to `.env` and set your `GEMINI_API_KEY`:
   ```powershell
   copy .env.example .env
   ```

2. Start the Rust Windows server (Terminal 1):
   ```powershell
   cargo run --manifest-path native-win\Cargo.toml
   ```

3. Run a task with the Python brain (Terminal 2):
   ```powershell
   cd brain
   uv run freefall "Open Notepad and type hello world"          # Dry-run preview (default)
   uv run freefall --live "Open Notepad and type hello world"   # Live execution
   ```
