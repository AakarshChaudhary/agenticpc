# Pilot — Windows Desktop Control Agent

A native Windows desktop control agent combining a **Rust** senses-and-actuator daemon (`native-win/`) with a **Python** Google Gemini brain (`brain/`). Pilot sees the live desktop, maps interactive controls with Windows UI Automation, and executes real mouse/keyboard actions in real time.

## Features

- **Gemini Live Streaming + Automatic Fallback**: Uses Gemini Live bidirectional WebSocket streaming (`gemini-4-live` by default) and automatically falls back to the turn-by-turn planner (`gemini-2.5-flash`) if the live stream is unavailable.
- **Deterministic Fast-Path Commands**: Handles common app launches, window controls, and quick actions locally before invoking the LLM.
- **Per-Monitor V2 DPI-Aware Capture**: `BitBlt` + `CAPTUREBLT` virtual screen capture with FNV-1a frame hashing and JPEG encoding (`quality=72`).
- **Fast Filtered Windows UI Automation (`IUIAutomation`)**: Single `FindAllBuildCache` query with an `OrCondition` for interactive control types and `IsOffscreen == false`, Chromium/Electron `WM_GETOBJECT` wake-up, and optional **Background Mode** (`InvokePattern` / `ValuePattern`).
- **Accurate Grounding**: Clean screenshots paired with compact normalized `[role, label, center_x, center_y]` control hints, native aim-snapping onto UIA centers, and optional 2nd-pass crop-and-zoom verification (`crop_verify`).
- **Clean Click Highlight Overlay**: Visual target ring uses `WDA_EXCLUDEFROMCAPTURE` so you can see where Pilot clicks without polluting screenshots or frame diffs.
- **Loop Guard & Screen-Settle Detection**: Blocks repetitive no-op actions and waits for real visual updates before planning the next step.
- **Emergency Kill Switch**: Low-level keyboard hook (`WH_KEYBOARD_LL`) — **double-tap `Esc` at any time** to immediately abort and release held keys.

## Requirements

- **OS**: Windows 10 or Windows 11 (x64)
- **Rust toolchain**: `rustup` / `cargo` (edition 2021)
- **C++ Build Tools**: Visual Studio 2017+ or Build Tools for Visual Studio with the **Desktop development with C++** workload (MSVC `link.exe` is required to build `native-win`)
- **Python**: `>= 3.11`
- **Package manager**: [`uv`](https://docs.astral.sh/uv/)
- **API key**: A Google Gemini API key with access to your configured models (`GEMINI_API_KEY`)

## Setup

1. **Clone the repository**
   ```powershell
   git clone https://github.com/AakarshChaudhary/agenticpc
   cd agentic-pc
   ```

2. **Configure your API key**
   ```powershell
   copy .env.example .env
   ```
   Open `.env` and set your key:
   ```env
   GEMINI_API_KEY=your_gemini_api_key_here
   ```

3. **Build the native Windows server (`native-win`)**
   ```powershell
   cargo build --manifest-path native-win\Cargo.toml
   ```
   *(For a faster optimized binary, use `--release` and run `.\native-win\target\release\pilot-native.exe`.)*

4. **Install Python dependencies (`brain`)**
   ```powershell
   cd brain
   uv sync
   cd ..
   ```

## Running Pilot

Pilot runs in **live mode** and executes real mouse and keyboard actions. Keep a hand near `Esc` when testing new tasks.

### Terminal 1 — Start the native Rust server
```powershell
.\native-win\target\debug\pilot-native.exe
```
By default it listens on `ws://127.0.0.1:8765`. Override with the `PILOT_WS_ADDR` environment variable if needed.

### Terminal 2 — Run a task
```powershell
cd brain
uv run pilot "Open Calculator, compute 24 * 7, and tell me the result"
```

### CLI Options

```text
pilot <goal...> [--background] [--model MODEL] [-y | --yes]
```

| Flag | Description |
| --- | --- |
| `goal` | Natural-language task for Pilot to execute |
| `--background` | Prefer Windows UIA `Invoke`/`Value` patterns without moving the physical cursor (also queries UIA `RuntimeId`s) |
| `--model MODEL` | Override the configured Gemini model (planner, grounding, and live model) |
| `-y`, `--yes` | Skip interactive safety confirmation prompts |

### Example Tasks

```powershell
# Multi-step app interaction
uv run pilot "Open Calculator, compute 24 * 7, and tell me the result"

# Typing into an editor
uv run pilot "Open Notepad and type: Testing Pilot live mode."

# Browser search
uv run pilot "Open Chrome, search for Rust UI Automation FindAll on Google, and stop once results load"

# Window management
uv run pilot "Open Notepad and Calculator side by side"

# Background UIA mode (no cursor movement)
uv run pilot --background "Open Calculator and compute 15 + 27"
```

## Configuration (`pilot.toml`)

```toml
[server]
host = "127.0.0.1"
port = 8765

[gemini]
planner_model = "gemini-2.5-flash"
grounding_model = "gemini-2.5-flash"
fallback_models = ["gemini-2.5-flash-lite", "gemini-3.5-flash-lite"]
live_model = "gemini-4-live"
live_thinking_level = "LOW"
live_fps = 1.0
crop_verify = false          # Set true to enable 2nd-pass crop-and-zoom verification
max_image_width = 1024       # Downscales screenshots sent to Gemini while keeping exact physical click coords
thinking_budget = 0          # 0 for fastest response; omit/null for model default
temperature = 0.1

[agent]
max_steps = 30
step_delay_ms = 100
background_mode = false
max_ui_elements = 64

[safety]
confirm_risky_actions = false # Set true to prompt before risky actions/keywords
risky_keywords = [
    "send", "submit", "pay", "purchase", "buy", "checkout", "order",
    "delete", "remove", "uninstall", "format", "shutdown", "restart",
    "password", "credit card", "transfer", "confirm"
]
```

> **Tip for open-source users**: If you want Pilot to prompt for confirmation before actions involving sensitive words (like `send`, `delete`, `pay`, `submit`), set `confirm_risky_actions = true` in `pilot.toml`.

## Safety & Emergency Stop

- **Kill switch**: Double-tap **`Esc`** at any time to immediately stop the active task and release any held keys.
- **Prompt-injection hardening**: Screen labels and UI text are passed to Gemini as untrusted data with explicit instructions to follow only the user's goal.
- **Sensitive label filtering**: Strings resembling API keys, tokens, emails, URLs, passwords, or OTP codes are stripped from UIA control hints before sending to Gemini.
- **Never commit `.env`**: Make sure your `GEMINI_API_KEY` stays local and out of version control.

## Project Structure

```text
agentic-pc/
├── pilot.toml                  # Runtime configuration (server, Gemini, agent, safety)
├── .env.example                # Environment variable template (GEMINI_API_KEY)
├── native-win/                 # Rust Windows senses & actuator WebSocket server
│   ├── Cargo.toml
│   └── src/
│       ├── main.rs             # WebSocket server & request routing
│       ├── protocol.rs         # Request/response JSON schemas
│       ├── capture.rs          # DPI-aware virtual screen capture & FNV-1a hashing
│       ├── uia.rs              # Filtered IUIAutomation FindAll & RuntimeId invoke/value
│       ├── input.rs            # SendInput mouse/keyboard/hotkey/scroll/drag
│       ├── window_ctrl.rs      # App launching & window management (snap/focus/close)
│       ├── clipboard.rs        # Win32 clipboard read/write
│       ├── overlay.rs          # Target highlight ring (excluded from capture)
│       └── killswitch.rs       # Low-level WH_KEYBOARD_LL double-Esc abort hook
└── brain/                      # Python Gemini agent & grounding package
    ├── pyproject.toml
    ├── src/pilot_win/
    │   ├── cli.py              # `pilot` CLI entrypoint
    │   ├── live_agent.py       # Gemini Live streaming loop
    │   ├── agent.py            # Turn-by-turn planner fallback loop (with step timing logs)
    │   ├── gemini_client.py    # Gemini API wrapper, retries, verification & crop refinement
    │   ├── grounding.py        # Aim-snapping & action payload resolution
    │   ├── local_commands.py   # Fast-path local command matching
    │   ├── loop_guard.py       # Loop detection, screen-settle polling & frame diffing
    │   ├── som.py              # Compact control hints, JPEG scaling & frame caching
    │   ├── safety.py           # Risky action confirmation gate
    │   ├── config.py           # pilot.toml + .env loader
    │   ├── protocol.py         # Pydantic models
    │   └── ws_client.py        # Async WebSocket client for pilot-native
    └── tests/                  # Unit tests (grounding, safety, loop guard)
```

## Development & Testing

```powershell
# Type-check native Rust server
cargo check --manifest-path native-win\Cargo.toml

# Run Python unit tests
cd brain
uv run pytest
```

In the turn-by-turn fallback loop (`agent.py`), each step prints timing metrics (`capture_ms`, `uia_ms`, `llm_ms`) to help benchmark capture, UIA, and model latency.

## Troubleshooting

- **`linker 'link.exe' not found` when running `cargo build`**
  Install Visual Studio Build Tools with **Desktop development with C++** and run `cargo build` from a terminal where MSVC is available (or the *Developer PowerShell for VS*).
- **`Error: GEMINI_API_KEY is not set`**
  Ensure `.env` exists at the repository root (next to `pilot.toml`) and contains a valid `GEMINI_API_KEY=...`.
- **Connection refused on `ws://127.0.0.1:8765`**
  Start `pilot-native.exe` in Terminal 1 before running `uv run pilot ...` in Terminal 2, and confirm `[server]` host/port in `pilot.toml` matches `PILOT_WS_ADDR`.
- **Live stream unavailable**
  Pilot automatically falls back to `planner_model` (default `gemini-2.5-flash`) if the configured `live_model` is unavailable for your API key.
- **Background mode clicks don't work on some apps**
  Not all Windows/Electron/UWP controls expose UIA `InvokePattern` or `ValuePattern`; Pilot automatically falls back to `SendInput` when a background pattern call fails.
