# `ru-skydive-mcp` — Native Windows 10/11 Computer-Use MCP Server (MIT)

Give **Claude Code**, **Cursor**, **Codex CLI**, **Antigravity (AGY)**, **Windsurf**, or **Cline** native Windows 10/11 eyes and hands in **1 command** — powered by [**`ru-skydive` v1.2.0**](https://github.com/uniteonline/ru-open-skydive) (**#1 Open-Source Agent on Microsoft Windows Agent Arena: `84.5%` Official Mean / `129/154` Pass@1**, surpassing Microsoft Research HCU `80.86%`, Human `74.5%`, and OpenAI GPT-5.5 `70.4%`).

- **Zero Python / Zero WSL / Zero Admin Privileges:** Automatically downloads and SHA-256 verifies the native `5.34 MiB` Rust binary (`ru-skydive-mcp.exe`) on first run (dual-origin: GitHub Releases + Russia Direct no-VPN mirror).
- **6 Clean, Orthogonal Tools (5 of 6 run 100% locally at `$0` with NO API key):** Avoids context bloat while giving coding agents viewport-prioritized COM UI Automation, `~40ms` offline Cyrillic/Latin OCR (`eslav_PP-OCRv5`), zero-focus-steal Win32 background GUI actions, clipboard access, and full autonomous WAA `84.5%` task execution.
- **Built-In 152-FZ Banking & Password Shield:** Hardcoded local rules block screenshots/UIA inspection of 40+ banking apps (Sber, T-Bank, VTB, Alfa-Bank), Gosuslugi, CryptoPro, Bitwarden, KeePass, 1Password, and Incognito windows before a single byte reaches any LLM.

---

## ⚡ 10-Second Setup

### Claude Code (Windows PowerShell)
```powershell
claude mcp add ru-skydive -- npx -y ru-skydive-mcp
```

### Cursor / Antigravity / Codex / Windsurf (`mcp.json`)
```json
{
  "mcpServers": {
    "ru-skydive": {
      "command": "npx",
      "args": ["-y", "ru-skydive-mcp"]
    }
  }
}
```

### Self-Test Without Editing Any Config
```powershell
npx -y ru-skydive-mcp --print-config claude
```

---

## 🛠️ 6 JSON-RPC 2.0 `stdio` MCP Tools

| Tool | API Key Required? | Cost | What It Does |
| :--- | :---: | :---: | :--- |
| `windows_list_windows` | **No (100% local)** | **`$0`** | Enumerates visible Windows 10/11 HWNDs, PIDs, titles & bounds (filtered by PrivacyGuard) |
| `windows_inspect_screen` | **No (100% local)** | **`$0`** | Viewport-prioritized COM UIA (`~35ms`) + offline `eslav_PP-OCRv5` OCR (`~40ms`) + optional Set-of-Mark JPEG |
| `windows_gui_batch` | **No (100% local)** | **`$0`** | Clicks, Win32 `SendInput UTF-16LE` Cyrillic/ЙЦУКЕН typing, scroll & hotkeys in zero-focus-steal background mode |
| `windows_clipboard` | **No (100% local)** | **`$0`** | Safely reads or writes the Windows clipboard |
| `windows_status` | **No (100% local)** | **`$0`** | Reports `ru-skydive` version, monitor DPI, offline OCR readiness, CUA sidecar & sanitized config |
| `windows_run_task` | Modelseed / Ollama / BYOK | `~$0.03` or `$0` Ollama | Delegates a full multi-step natural-language desktop workflow to the WAA `84.5%` engine |

---

## 🏆 Verified Benchmark & Full Desktop App

- **Full Desktop App (`.exe` · HUD + `0 ₽` Keyless Offline CPU Dictation `Alt+Shift+Space` + 8 One-Click Recipes + MCP):**
  - GitHub Releases: https://github.com/uniteonline/ru-open-skydive/releases/latest
  - Russia Direct No-VPN Mirror: https://modelseed.dev/downloads/tools/ru-skydive_1.2.0_x64-setup.exe
  - Winget (coming via `microsoft/winget-pkgs`): `winget install Modelseed.RuSkydive`
- **Hugging Face 154-Task Raw WAA Logs (`arXiv:2409.08264`):** https://huggingface.co/datasets/rich-gems/ru-skydive-waa-154-singlepass
- **Documentation:**
  - Russian MCP Guide: https://modelseed.dev/blog/windows-mcp-server-claude-code-cursor-codex/
  - English Overview & Benchmark: https://en.modelseed.dev/docs/open-skydive-windows-alternative-deepseek-claude/
  - Portable Agent Skill (`SKILL.md`): https://github.com/uniteonline/ru-open-skydive/blob/main/skills/ru-skydive/SKILL.md
- **Optional Cloud Brain (No VPN / No Card Required · 200+ Free Credits):** https://console.modelseed.dev/sign-up?model=ru-open-skydive&tool=ru-open-skydive

## License
MIT © Modelseed
