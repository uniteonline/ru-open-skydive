# ru-skydive MCP Server (`ru-skydive-mcp.exe`) — Agent Integration Guide

> Turn **Antigravity (AGY)**, **Claude Code**, **OpenAI Codex CLI**, **Cursor**, **Windsurf**, **Cline**, or any MCP-compatible AI agent into a **#1 Open-Source WAA (84.5% Mean)** Windows 10/11 Computer-Use operator — with zero focus stealing, 40ms offline Cyrillic/Latin OCR, native UTF-16LE typing, and local 152-FZ banking PrivacyGuard.

[Русская версия ниже / Russian guide below](#-руководство-на-русском)

---

## 1. Install `ru-skydive-mcp.exe`

Choose either option:

- **Option A — Full Windows Installer (Recommended, includes GUI + MCP + offline PP-OCRv5 + CUA driver):**
  Download and run [`ru-skydive_1.1.1_x64-setup.exe`](https://github.com/uniteonline/ru-open-skydive/releases/tag/v1.1.1) (Russia direct no-VPN mirror: `https://modelseed.dev/downloads/tools/ru-skydive_1.1.1_x64-setup.exe`).
  The MCP server is installed automatically right next to the app at:
  ```text
  %LOCALAPPDATA%\ru-skydive\ru-skydive-mcp.exe
  ```
- **Option B — Standalone MCP Binary:**
  Download `ru-skydive-mcp.exe` directly from [GitHub Releases `v1.1.1`](https://github.com/uniteonline/ru-open-skydive/releases/tag/v1.1.1) (if placed alongside `resources/ocr/`, offline 40ms PP-OCRv5 activates automatically).
- **Option C — Build from Source (Rust):**
  ```powershell
  cd native/src-tauri
  cargo build --release --bin ru-skydive-mcp
  ```

Generate the exact config snippet for your client with one command:
```powershell
& "$env:LOCALAPPDATA\ru-skydive\ru-skydive-mcp.exe" --print-config agy
& "$env:LOCALAPPDATA\ru-skydive\ru-skydive-mcp.exe" --print-config claude
& "$env:LOCALAPPDATA\ru-skydive\ru-skydive-mcp.exe" --print-config cursor
& "$env:LOCALAPPDATA\ru-skydive\ru-skydive-mcp.exe" --print-config codex
```

---

## 2. Connect to Your Agent

### Antigravity (AGY)
1. Add `ru-skydive` to your Antigravity MCP config (`mcp_config.json`):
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
2. Optional: copy [`skills/ru-skydive/SKILL.md`](../skills/ru-skydive/SKILL.md) into your skills folder so AGY automatically follows the optimal low-token UIA/OCR → batch GUI → autonomous task workflow.

### Claude Code
Run once in PowerShell:
```powershell
claude mcp add --transport stdio ru-skydive -- "$env:LOCALAPPDATA\ru-skydive\ru-skydive-mcp.exe"
```
Or commit a project-level `.mcp.json`:
```json
{
  "mcpServers": {
    "ru-skydive": {
      "type": "stdio",
      "command": "C:/Users/<YOU>/AppData/Local/ru-skydive/ru-skydive-mcp.exe",
      "args": []
    }
  }
}
```

### OpenAI Codex CLI
Add to `~/.codex/config.toml`:
```toml
[mcp_servers.ru-skydive]
command = "C:/Users/<YOU>/AppData/Local/ru-skydive/ru-skydive-mcp.exe"
args = []
```

### Cursor / Windsurf / Cline
Add to `.cursor/mcp.json` (or your editor's MCP settings JSON):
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

---

## 3. MCP Tools Reference (6 Tools)

| Tool | Needs API Key? | Default Background Mode | Description |
| :--- | :---: | :---: | :--- |
| `windows_list_windows` | **No (local)** | Always zero-steal | Lists visible windows (`hwnd`, `title`, `exe_name`, size, foreground flag, hidden-desktop flag, `privacy_allowed`). |
| `windows_inspect_screen` | **No (local)** | `true` (when window targeted) | Returns viewport-prioritized COM UIA controls + 40ms offline Cyrillic/Latin PP-OCRv5 boxes + optional Set-of-Mark JPEG MCP `image` block (`include_screenshot: true`). Uses `PrintWindow` to inspect even covered windows. |
| `windows_gui_batch` | **No (local)** | `true` (when window targeted) | Executes an ordered batch of `click`, `type` (UTF-16LE Cyrillic/CJK safe), `hotkey`, `drag`, `scroll`, `uia_action`, `focus`, and `wait` actions with optional visual settle wait. |
| `windows_run_task` | Yes (or `$0` Ollama) | `true` | Delegates a full natural-language desktop task to `ru-skydive`'s autonomous WAA #1 (`84.5%` Mean) engine (`Tier 0` → `UIA/OCR` → `DeepSeek-V4.1-Flash` / `gemini-4-hydrogen` / `Doubao-Seed-2.1-lite` / `Ollama`). |
| `windows_clipboard` | **No (local)** | Always zero-steal | Gets or sets Unicode text in the Windows clipboard. |
| `windows_status` | **No (local)** | Always zero-steal | Returns version, masked provider config, offline OCR readiness, CUA sidecar status, primary monitor DPI geometry, and foreground privacy status. |

> **Why zero API key for 5 of 6 tools?** Your host agent (AGY, Claude Code, Codex, Cursor) already has its own LLM! It can drive Windows directly through `windows_list_windows` + `windows_inspect_screen` + `windows_gui_batch` at **$0 extra cost**, and optionally invoke `windows_run_task` when you want to offload a multi-step GUI loop to `ru-skydive`'s 100× cheaper three-brain router (`~$0.03/task` via Modelseed or `$0` via Ollama).

---

## 4. Optional Environment Overrides (for `windows_run_task`)

By default, `ru-skydive-mcp.exe` automatically shares `%APPDATA%\ru-skydive\config.json` with the `ru-skydive` GUI app (if you signed in once in the GUI, nothing else is needed). You can also override settings via MCP `env`:

```json
{
  "mcpServers": {
    "ru-skydive": {
      "command": "C:/Users/<YOU>/AppData/Local/ru-skydive/ru-skydive-mcp.exe",
      "args": [],
      "env": {
        "MODELSEED_API_KEY": "sk-...",
        "RU_SKYDIVE_PROVIDER": "modelseed",
        "RU_SKYDIVE_BACKGROUND_MODE": "true"
      }
    }
  }
}
```

Supported variables:
- `MODELSEED_API_KEY` — Modelseed gateway key (free welcome credits, works from Russia without VPN)
- `RU_SKYDIVE_PROVIDER` — `modelseed` | `custom` | `ollama`
- `RU_SKYDIVE_REGION` — `ru` | `global`
- `RU_SKYDIVE_BASE_URL` — Custom OpenAI-compatible base URL (when `provider=custom`)
- `RU_SKYDIVE_API_KEY` — Custom/BYOK provider API key
- `RU_SKYDIVE_FAST_MODEL` / `RU_SKYDIVE_VISION_MODEL` — Model overrides
- `RU_SKYDIVE_OLLAMA_URL` — Local Ollama endpoint (default `http://127.0.0.1:11434`)
- `RU_SKYDIVE_BACKGROUND_MODE` — `true` | `false`

---

## 🇷🇺 Руководство на русском

`ru-skydive-mcp.exe` — нативный консольный **MCP-сервер (JSON-RPC 2.0 over stdio)** на Rust, который входит в состав установщика `ru-skydive v1.1.1` и позволяет подключить движок управления Windows (`#1` среди open-source в Microsoft Windows Agent Arena — `84,5%`) напрямую в **Antigravity (AGY)**, **Claude Code**, **Codex CLI**, **Cursor**, **Windsurf** и **Cline**.

### Быстрый старт (30 секунд)
1. Установите `ru-skydive_1.1.1_x64-setup.exe` (или обновите плагин в Modelseed Desktop) — рядом с `ru-skydive.exe` появится `%LOCALAPPDATA%\ru-skydive\ru-skydive-mcp.exe`.
2. Сгенерируйте готовый JSON-конфиг:
   ```powershell
   & "$env:LOCALAPPDATA\ru-skydive\ru-skydive-mcp.exe" --print-config agy
   ```
3. Вставьте его в настройки MCP вашего агента (и при желании добавьте [`skills/ru-skydive/SKILL.md`](../skills/ru-skydive/SKILL.md)).

### Главные преимущества для разработчиков
- **5 из 6 инструментов работают полностью локально (0 ₽, без API-ключа)**: ваш Claude Code / AGY / Cursor сам читает Windows через UIA + офлайн `eslav_PP-OCRv5` (40 мс, русский/английский) и нажимает/вводит кириллицу без переключения раскладки.
- **Фоновый режим по умолчанию (`background_mode: true`)**: агент тестирует десктопные программы, 1С, LibreOffice или браузер, **не перехватывая мышь и фокус вашей IDE**.
- **Локальный щит 152-ФЗ (PrivacyGuard)**: окна Сбера, Т-Банка, Альфы, ВТБ, Госуслуг и менеджеров паролей блокируются локально до захвата пикселей.
- **Делегирование сложных задач (`windows_run_task`)**: можно одной командой отдать многошаговую GUI-задачу автономному движку `ru-skydive` (~2,8 ₽ за сложную задачу через Modelseed без VPN или 0 ₽ через Ollama).
