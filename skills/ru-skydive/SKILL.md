---
name: ru-skydive
description: Operate arbitrary Windows 10/11 desktop applications via the native `ru-skydive-mcp` Rust MCP server (#1 Open-Source Microsoft Windows Agent Arena 84.5% Mean). Use whenever a task requires inspecting or controlling Windows GUI apps (LibreOffice, 1C, Excel, Word, VS Code, Chrome, Telegram, Paint, File Explorer, Settings, Win32/UWP apps), reading screen content with 40ms offline Cyrillic/Latin OCR + COM UIA, typing Russian/Unicode text cleanly without layout issues, dragging sliders/canvas elements, or delegating end-to-end Windows desktop verification in zero-focus-steal background mode.
---

# ru-skydive — Native Windows 10/11 Computer-Use Skill (MCP)

Use the `ru-skydive` MCP server (`ru-skydive-mcp.exe`) to inspect and automate Windows 10/11 desktop applications safely, quickly, and without stealing the user's keyboard or mouse focus.

## Core Capabilities

| MCP Tool | Purpose | Latency / Cost | Focus Impact |
| :--- | :--- | :--- | :--- |
| `windows_list_windows` | Enumerate visible desktop windows (`hwnd`, `title`, `exe_name`, `privacy_allowed`, `on_hidden_desktop`) | `<10 ms` · 0 tokens | Zero |
| `windows_inspect_screen` | Read a window's COM UIA control tree + 40ms offline PP-OCRv5 (Russian/Cyrillic/Latin) + optional Set-of-Mark JPEG screenshot | `~50–180 ms` · 0 vision tokens by default | Zero (`background_only: true` default for targeted windows) |
| `windows_gui_batch` | Execute ordered Win32/UIA GUI sequences (`click`, `type` UTF-16LE, `hotkey`, `drag`, `scroll`, `uia_action`, `focus`, `wait`) | Native Win32 speed · 0 tokens | Zero (`background_mode: true` default for targeted windows) |
| `windows_run_task` | Delegate a complete natural-language desktop task to `ru-skydive`'s autonomous WAA #1 (`84.5%`) multi-brain engine | `0.4s` fast path / `~$0.03` complex | Zero (`background_mode: true` default) |
| `windows_clipboard` | Get or set the Windows Unicode clipboard (Cyrillic/CJK/UTF-16 safe) | `<5 ms` · 0 tokens | Zero |
| `windows_status` | Verify `ru-skydive-mcp` version, OCR/CUA readiness, primary monitor DPI, and masked provider status | `<10 ms` · 0 tokens | Zero |

---

## Standard Operating Workflow

Follow this progression from cheapest & safest to richest:

1. **Discover the target window first**:
   - Call `windows_list_windows` (optionally with `filter`, e.g., `"Notepad"`, `"Chrome"`, `"Calc"`, `"1C"`).
   - Pick the exact `hwnd` and verify `privacy_allowed: true`.
2. **Read the UI without wasting vision tokens**:
   - Call `windows_inspect_screen` with `hwnd` (or `window_title`), `include_uia: true`, `include_ocr: true`, and `include_screenshot: false`.
   - Use the returned `uia_elements` (names, roles, normalized `0..1000` & pixel coords) and `ocr.boxes` (40ms offline text + exact screen coordinates).
   - Set `include_screenshot: true` **only** when visual layout, icons, charts, or canvas drawing requires an image (returns a native MCP `image/jpeg` block with Set-of-Mark UIA IDs).
3. **Act deterministically in batches**:
   - Call `windows_gui_batch` with `hwnd` and an ordered `actions` array (`uia_action`, `click`, `type`, `hotkey`, `drag`, `scroll`, `wait`).
   - Prefer `uia_action` (zero-focus COM UIA invoke/set-value) or `click` + `element_name` whenever the control appears in `uia_elements`.
   - For Russian/Cyrillic/Unicode text, always use `{ "action": "type", "text": "..." }` — `ru-skydive` injects native UTF-16LE (`WM_CHAR` / `SendInput KEYEVENTF_UNICODE`) so keyboard layout (EN vs ЙЦУКЕН) never causes garbled characters.
   - Keep `background_mode: true` unless the target app strictly requires physical foreground activation (e.g., some UWP XAML popups or games) and the user expects foreground interaction.
4. **Delegate complex multi-step GUI workflows**:
   - When the task involves multi-screen reasoning or autonomous recovery across an app, call `windows_run_task` with a concise, unambiguous `instruction` and optional `target_window`.
   - Keep `background_mode: true` so the user's active IDE/terminal stays undisturbed.
5. **Verify the outcome**:
   - After `windows_gui_batch` or `windows_run_task`, confirm state via `windows_inspect_screen` (or file/CLI check) rather than assuming success.

---

## Safety & 152-FZ PrivacyGuard Rules

- `ru-skydive-mcp` enforces local **152-FZ PrivacyGuard** before capturing any pixel or sending any input: Russian banking portals (Sber, T-Bank, Alfa, VTB, Gosuslugi, Tax), crypto wallets, and password managers (KeePass, 1Password, Bitwarden) are automatically blocked locally.
- **Never attempt to circumvent** a PrivacyGuard block. If a tool returns a PrivacyGuard error, inform the user and let them handle the sensitive window manually.
- **Never steal focus unexpectedly**: keep `background_mode: true` whenever operating alongside the user's active IDE/terminal.

---

## Quick Setup for MCP Clients

Run `ru-skydive-mcp.exe --print-config <agy|claude|cursor|codex>` after installing `ru-skydive_1.1.1_x64-setup.exe` (installed at `%LOCALAPPDATA%\ru-skydive\ru-skydive-mcp.exe`).

- **Antigravity (AGY) / Cursor / Windsurf / Cline**:
  ```json
  {
    "mcpServers": {
      "ru-skydive": {
        "command": "C:/Users/<YOU>/AppData/Local/ru-skydive/ru-skydive-mcp.exe",
        "args": []
      }
    }
  }
  ```
- **Claude Code**:
  ```powershell
  claude mcp add --transport stdio ru-skydive -- "C:/Users/<YOU>/AppData/Local/ru-skydive/ru-skydive-mcp.exe"
  ```
- **OpenAI Codex CLI (`~/.codex/config.toml`)**:
  ```toml
  [mcp_servers.ru-skydive]
  command = "C:/Users/<YOU>/AppData/Local/ru-skydive/ru-skydive-mcp.exe"
  args = []
  ```

> **Zero-config for `windows_list_windows`, `windows_inspect_screen`, `windows_gui_batch`, `windows_clipboard`**: no API key required (100% local Win32 + COM UIA + offline ONNX PP-OCRv5).
> For `windows_run_task` (autonomous LLM loop), sign in once in the `ru-skydive` GUI or pass `MODELSEED_API_KEY` (or `RU_SKYDIVE_PROVIDER=ollama` / `custom`) in the MCP `env` block.
