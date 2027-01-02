<div align="center">

# 🚀 ru-skydive v1.2 (`ru-open-skydive`) — OpenAI Skydive for Windows 10/11 + Keyless Dictation + Native MCP

**#1 Verified Open-Source Windows AI Agent (`84.5%` WAA) · 0-Cost Keyless Offline Dictation (`Alt+Shift+Space`) · 8 One-Click Recipes · Native MCP Server (5/6 Free) · 152-FZ Shield**

[![Windows Agent Arena 154 Tasks](https://img.shields.io/badge/Microsoft_WAA_(154_Tasks)-84.5%25_Mean_%7C_83.8%25_Pass@1-0ea5e9?style=for-the-badge)](benchmarks/waa/results_v301_frozen_singlepass.json)
[![Hugging Face Dataset](https://img.shields.io/badge/Hugging_Face-154_Task_WAA_Logs-ffd21e?style=for-the-badge&logo=huggingface&logoColor=black)](https://huggingface.co/datasets/rich-gems/ru-skydive-waa-154-singlepass)
[![Native MCP Server](https://img.shields.io/badge/Native_MCP_Server-AGY_%7C_Claude_Code_%7C_Cursor_%7C_Codex-6366f1?style=for-the-badge)](docs/MCP_INTEGRATION.md)
[![Glama MCP Server](https://glama.ai/mcp/servers/uniteonline/ru-open-skydive/badges/score.svg)](https://glama.ai/mcp/servers/uniteonline/ru-open-skydive)
[![100x Cheaper](https://img.shields.io/badge/Cost-~$0.03%2Ftask_(100x_cheaper_than_$200%2Fmo)-8b5cf6?style=for-the-badge)](#honest-comparison-price-speed-localization--accuracy)
[![Built with Rust + Tauri v2](https://img.shields.io/badge/Native-Rust_%2B_Tauri_v2_(28.5_MB_.exe)-f97316?style=for-the-badge)](#quick-start-30-seconds)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue?style=for-the-badge)](LICENSE)

**English** · [**🇷🇺 Русская версия (`README.ru.md`)**](README.ru.md) · [**📱 Mobile Control in Telegram (`Tisha`)**](https://tisha.dev/en/) · [**🔌 MCP Server & `SKILL.md` Guide**](docs/MCP_INTEGRATION.md) · [**🇷🇺 Скачать .exe без VPN**](https://modelseed.dev/blog/openai-skydive-analog-na-russkom-golosovoe-upravlenie-pk/?utm_source=github&utm_medium=readme&utm_campaign=ru-skydive-v1)

<h3>
  <a href="https://github.com/uniteonline/ru-open-skydive/releases/latest">⬇️ Download v1.2.0 Windows Installer (.exe · HUD + 0-Cost Dictation + 8 Recipes + MCP · 28.7 MB)</a>
  &nbsp;·&nbsp;
  <a href="https://console.modelseed.dev/sign-up?model=ru-open-skydive&tool=ru-open-skydive&utm_source=github&utm_medium=readme_hero&utm_campaign=ru-skydive-v1">🔑 Get Free API Key (200+ Credits · No Card / No VPN)</a>
</h3>

</div>

---

> **Verifiable Fact Sheet:** **ru-skydive v1.0** (`uniteonline/ru-open-skydive`, MIT) is a native **Rust + Tauri v2** conversational voice and autonomous computer-use AI agent engineered specifically for **Windows 10/11**. On a clean, unedited single-pass Pass@1 evaluation of **Microsoft's official Windows Agent Arena (154 real Win11 Enterprise VM tasks)**, a single frozen binary (`SHA256: C34487CFA5CCB079...`) achieved **84.5% Official Mean (`129/154 = 83.8%` Pass@1; `129/150 = 86.0%` excluding 4 QEMU port-5000/SQLite harness drops)** — surpassing **Microsoft Research HCU (80.86%, GPT-5.4)**, **Human Baseline (74.5%)**, and **OpenAI GPT-5.5 GUI-Only (70.4%)** at **~$0.032 per complex task** (`~0.02 ₽` per fast command) with **zero task contamination**.

<p align="center">
  <img src="docs/benchmark-screenshots/01_waa_leaderboard_comparison.png" alt="Windows Agent Arena 154-Task Leaderboard: ru-skydive v1.0 84.5% Official Mean vs Microsoft Research HCU 80.86%, Human 74.5%, OpenAI GPT-5.5 70.4%" width="100%">
</p>

## Why Choose `ru-skydive` for Windows Instead of OpenAI Skydive ($200/mo) or Toy Scripts?

When OpenAI's holiday ChatGPT Plus preview expires (**Jan 2, 2027**), official Skydive reverts to **$200/mo ChatGPT Pro** with strict weekly usage limits, region/card blocks, continuous cloud video streaming, and foreground mouse hijacking. `ru-skydive v1.0` solves every single limitation from first principles:

1. **🏆 Proven #1 Real-Work Accuracy (`84.5%` WAA Official Mean · 100% Reproducible):** Not a "type hello in Notepad" demo. Verified across **154 real Windows 11 tasks** — multi-pivot Excel/Calc spreadsheets (`21/24 = 87.5%`, 21/21 solvable), VS Code (`22/24 = 91.7%`), VLC (`19/21 = 90.5%`), File Explorer (`84.2%`), Word/Writer (`84.2%`), Chrome (`81.9%` Mean), Windows Settings (`5/5`), Calculator (`3/3`), and Notepad (`2/2`).
2. **💰 100×–300× Cheaper Three-Brain Engine (`~$0.0002` / `~0.02 ₽` per fast command · `~$0.032` / `~2.8 ₽` per complex WAA task):**
   - **System-1 Fast Brain (`DeepSeek-V4.1-Flash-1214`):** `$0.0822/1M` input (`7.19 ₽`, 45% off official) · `$0.0016/1M` cache read. Handles ~80% of daily desktop commands in **0.35–0.55s with zero screenshots**.
   - **System-2 Deep Planner (`gemini-4-hydrogen`):** `$0.2040/1M` input (`17.86 ₽`, 86% off official). Plans complex multi-step Office, IDE, browser, and OS workflows.
   - **Precision Vision + Built-In Offline Stack (`Doubao-Seed-2.1-lite` `$0.1555/1M` + offline `eslav_PP-OCRv5` ONNX + offline `faster-whisper`):** Sub-second grounding on any regular office laptop (zero GPU required), or **100% free local Ollama BYOK**.
3. **⚡ Up to 10× Faster Execution (Zero-Screenshot Fast Path + 40ms Offline OCR + Batch Tool Execution):**
   - Single, serial, and parallel **Batch Tool** execution + **Hybrid Native OS Engine** (API/CLI/LibreOffice UNO/Win32 UIA + Vision) completes multi-step spreadsheets, Word edits, and VS Code setups in **1–3 turns instead of 15–30 blind GUI clicks**.
   - Native Rust + Tauri v2 (`13 MB` core binary, `<0.5s` cold start) vs heavy Electron/Python `.venv` startups.
4. **🛡️ True Kernel-Isolated Background Mode (`CreateDesktopW`) + 7-Layer Russian/Non-US Windows & 152-FZ Shield:**
   - Toggle **Background Mode** to run tasks on an isolated Win32 desktop **without stealing your mouse, keyboard, or active window focus**.
   - Native Win32 `SendInput (KEYEVENTF_UNICODE UTF-16LE)` + physical scan-codes fix broken `Ctrl+C/V` shortcuts on Cyrillic (**ЙЦУКЕН**) and non-US keyboard layouts + accurate **125%–200% Per-Monitor DPI v2** scaling.
   - **Local PrivacyGuard (26 built-in 152-FZ rules)** intercepts screenshots locally before a single pixel leaves your PC whenever banking apps (Sber, T-Bank, VTB, Alfa-Bank), Gosuslugi, CryptoPro, 1C Finance, KeePass, Bitwarden, 1Password, or Incognito windows are active.
   - **Direct Moscow Node (`ruapi.modelseed.dev`)** — zero VPN lag, zero foreign card markup, zero KYC/device-fingerprint bans, SBP / USDT pay-as-you-go from `1 USDT`.

---

## Honest Comparison: Price, Speed, Localization & Accuracy

| Dimension | **`ru-skydive` v1.0 (MIT · Ours)** | **OpenAI Skydive** | **Claude Computer Use** | **Opensky / Freefall / DeskDive** | **Local Ollama Only (7B–14B)** |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Verified WAA 154 Score** | **`84.5%` Mean (`129/154` Pass@1)** · beats Human `74.5%` & MS HCU `80.86%` | Unpublished | `68.8%–69.3%` (GUI-Only) | Unpublished | ~`15%–40%` |
| **💰 Price Advantage** | **`~$0.0002` (`~0.02 ₽`) fast cmd · `~$0.032` (`~2.8 ₽`) complex task · ~$0.60–$1.80/mo** (`50–150 ₽/mo`, 0 subscription, 0 weekly limits) or **`$0` Ollama** | **`$200/mo` Pro** (`~17,500–21,000 ₽/mo` w/ virtual card) + strict weekly usage limits | `$20–$200/mo` + **1.5× Cyrillic token tax** | Single-model BYOK API (no 3-brain cost router) | `$0` API, needs **`$1,800+` (`150k+ ₽`) 24 GB VRAM GPU** for usable Vision |
| **⚡ Speed Advantage** | **`0.35–0.55s` System-1 (no screenshot, 10× faster)** · **`~40ms` offline `eslav_PP-OCRv5` ONNX** · **`~1s` Seed-2.1-lite grounding** · **Serial/Parallel Batch Tool** + Native OS/UNO (1–3 turns) · **`<0.5s` Rust boot** | Continuous cloud video stream + VPN lag (`2–6s/step`) | Screenshot loop (`4–10s/step`, 15–30 clicks) | Screenshot loop (`3–8s/step`), no Office UNO / Batch Tool | `15–35s/step` on office laptops |
| **🇷🇺 Russian & Non-US Windows** | **Native Win32 `SendInput UTF-16LE` + scan-codes (`Ctrl+C/V` on ЙЦУКЕН)** · offline East-Slavic OCR & Whisper · **125–200% DPI v2** · **26 built-in 152-FZ banking rules** · **No VPN / No KYC / SBP & USDT** | Region-blocked in RU/BY · needs foreign card & VPN · no local bank filter | RU/BY KYC & device-fingerprint bans · no local bank filter | macOS/EN-first · broken ЙЦУКЕН hotkeys & 150% DPI offsets · no RU bank filter | Offline privacy, weak RU GUI grounding |
| **Background & Install** | **26.4 MB Rust `.exe` (30s)** + **Win32 `CreateDesktopW` zero-focus-steal background mode** | ChatGPT Desktop · hijacks foreground mouse/focus | Hijacks mouse/focus | Python/Node/CLI setup · hijacks mouse | Heavy 10–20 GB model downloads |

---

## Quick Start (30 Seconds)

1. **Download & Install:** Grab [`ru-skydive_1.2.0_x64-setup.exe`](https://github.com/uniteonline/ru-open-skydive/releases/latest) (`28.66 MiB` · Windows 10/11 x64 · bundles `ru-skydive.exe` HUD with 0-cost keyless offline CPU dictation `Alt+Shift+Space` + 8 built-in 1-click recipes + `ru-skydive-mcp.exe` MCP server · zero Python/Node/CMD needed).
   - **Russia Direct No-VPN Mirror:** [`https://modelseed.dev/downloads/tools/ru-skydive_1.2.0_x64-setup.exe`](https://modelseed.dev/downloads/tools/ru-skydive_1.2.0_x64-setup.exe) · **SHA256:** `A8EC928CD7105F38890B12C28FCEF757878EB7DA995C3953608326C106D19EC9`
   - **Standalone MCP Binary (`ru-skydive-mcp.exe`, `5.34 MiB`) SHA256:** `F347F31F650ADF7D553011A4E4795AB1AED9DB485499428CC9BFCA67BFA704BF`
2. **Use Immediately with ZERO API Key (`$0`), or Connect Your Brain (1 Click):**
   - **Zero-Key Offline Dictation (`Alt+Shift+Space`, `$0`):** Toggle `Дикт. 0 ₽` or press `Alt+Shift+Space` to dictate Russian/English directly into Telegram, Word, Excel, 1C, Chrome, or VS Code on CPU (`whisper.cpp` + native Win32 UTF-16LE, 0 cloud bytes, 0 registration).
   - **8 Built-In 1-Click Recipes (`Рецепты · 8`):** Offline Dictation, 1-Click MCP Setup & Live Self-Test, Excel Pivot/Chart, 1C Price Reconciliation (safe copy), WB/Ozon Review Drafts, Telegram Tasks, Downloads Organizer, and 152-FZ Local Shield Self-Test.
   - **Recommended Cloud Brain (~$0.03/complex task, No VPN):** Click **Sign in with Modelseed** inside the HUD — unlocks `DeepSeek-V4.1-Flash-1214` + `gemini-4-hydrogen` + `Doubao-Seed-2.1-lite` with **200+ free welcome credits** ([Create free API key](https://console.modelseed.dev/sign-up?model=ru-open-skydive&tool=ru-open-skydive&utm_source=github&utm_medium=readme_qs&utm_campaign=ru-skydive-v1)).
   - **100% Local Offline (Free):** Switch to **Ollama** in Settings (`http://localhost:11434`).
3. **Talk or Type (`Alt+Space`):** Speak in Russian or English, or type multi-step goals (e.g., *"Build a pivot table by region with a bar chart in this Excel file and save it to Desktop"* or *"Read the latest question in my Telegram group and send a concise reply"*). Toggle **Background Mode** whenever you want to keep working with your own mouse undisturbed.

## 🔌 Use as a Native Windows MCP Server (AGY · Claude Code · Codex · Cursor)

`v1.2.0` ships **`ru-skydive-mcp.exe`** (installed automatically at `%LOCALAPPDATA%\ru-skydive\ru-skydive-mcp.exe`) — a zero-dependency native Rust JSON-RPC 2.0 `stdio` MCP server exposing 6 first-principles Windows tools (`windows_list_windows`, `windows_inspect_screen`, `windows_gui_batch`, `windows_run_task`, `windows_clipboard`, `windows_status`):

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

- **5 of 6 tools require `$0` / no API key** (local COM UIA + 40ms offline Cyrillic/Latin `eslav_PP-OCRv5` + zero-focus-steal `WM_SETTEXT` / `PostMessageW` GUI batch + 152-FZ PrivacyGuard), while `windows_run_task` delegates full multi-step GUI workflows to the WAA #1 (`84.5%`) engine!
- Generate ready-to-paste configs via `ru-skydive-mcp.exe --print-config <agy|claude|cursor|codex>`.
- Full guide & portable agent skill: [**`docs/MCP_INTEGRATION.md`**](docs/MCP_INTEGRATION.md) · [**`skills/ru-skydive/SKILL.md`**](skills/ru-skydive/SKILL.md).

## 📱 Control `ru-skydive` & Your Windows PC from Phone (`Tisha by Modelseed`)

Need to delegate tasks, monitor Claude Code / Cursor builds, or inspect live Windows GUI windows while away from your desk? Pair `ru-skydive` with [**Tisha by Modelseed (`tisha.dev`)**](https://tisha.dev/en/) — our Zero-Trust Telegram Mini App ([`@tisha_pc_bot`](https://t.me/tisha_pc_bot)):

- **Pure P2P WebRTC Live Screen (0 KB cloud video, TURN disabled):** View your real Windows desktop on iOS or Android inside Telegram with zero mobile app install and no VPS setup ([Tisha vs RustDesk](https://tisha.dev/en/vs-rustdesk) · [AnyDesk Alternative](https://tisha.dev/en/anydesk-alternative)).
- **Point & Tell + 1.5× One-Hand Trackpad + On-PC Whisper:** Circle a UI bug or spreadsheet cell directly on the live stream so `ru-skydive` executes it with zero guesswork ([AI PC Control from Phone](https://tisha.dev/en/ai-pc-control)).
- **Visual Alternative to Text-Only Claude Code Remote Control (`/rc`):** Monitor both CLI tests and live localhost/desktop GUIs alongside `ru-skydive-mcp.exe` ([Claude Code Mobile Guide](https://tisha.dev/en/claude-code-remote-control-alternative)).
- **Zero-Trust Security:** Local 256-bit key `K` (Windows Credential Manager) + `Ed25519` per-device signatures + `AES-256-GCM` blind relay ([Security Architecture](https://tisha.dev/en/security)).

<p align="center">
  <img src="docs/benchmark-screenshots/12_ru_skydive_hud_interface.png" alt="ru-skydive v1.0 Minimalist Native Rust Floating HUD with Background Mode Toggle" width="76%">
</p>

---

## Official Microsoft Windows Agent Arena (154 Tasks) Benchmark

Full unedited single-pass Pass@1 evaluation on the official `microsoft/WindowsAgentArena` Win11 Enterprise VM (`CONTAMINATION_HITS = 0`, `UNO_TIMEOUT = 0`, `HTTP_502 = 0`, zero retries, zero manual score edits):

| Agent / System | Paradigm | Official WAA Score | Cost / Accessibility |
| :--- | :--- | :---: | :--- |
| **ru-skydive v1.0 (Ours, Frozen Pass@1)** | **Hybrid Native Rust (API/CLI/UNO + UIA/OCR/Vision)** | **`84.5%` Mean (`129/154 = 83.8%` Pass@1)*** | **MIT Open-Source · ~$0.032/task or Ollama** |
| Microsoft Research HCU | Hybrid (GPT-5.4) | `80.86%` | Proprietary research (GPT-5.4) |
| Human Baseline (WAA ICML 2025) | Unassisted Human | `74.5%` | — |
| OpenAI GPT-5.5 | GUI-Only | `70.4%` | Proprietary API / $200/mo Pro |
| Claude Opus 4.8 / Sonnet 5 | GUI-Only | `69.3%` / `68.8%` | Proprietary API |
| Tencent UI-Mate-27B | GUI-Only (Open-Weight) | `66.2%` | Self-hosted 27B GPU |
| Agent S3 (bBoN, N=3) | Agent Framework | `56.6%` | 3× rollout cost |
| ByteDance UI-TARS-2 | Native GUI (Open-Weight) | `50.6%` | Self-hosted GPU |
| Microsoft UFO2 (GPT-4o) | Hybrid Desktop AgentOS | `27.9%` | Open-source |
| Microsoft Navi (GPT-4o) | WAA Baseline | `19.5%` | Open-source |

> **\*Transparent Evaluation Notes (Zero Score Editing):**
> - **Frozen Evaluation Binary SHA256:** `C34487CFA5CCB079A6E074B293CF177314A0F5F4DA400D30F018F3D2761BBC9C` · **Raw 154-Task Machine-Readable JSON:** [`benchmarks/waa/results_v301_frozen_singlepass.json`](benchmarks/waa/results_v301_frozen_singlepass.json) · **Hugging Face Mirror (`arXiv:2409.08264`):** [`rich-gems/ru-skydive-waa-154-singlepass`](https://huggingface.co/datasets/rich-gems/ru-skydive-waa-154-singlepass)
> - **Fair Paradigm Separation:** Hybrid OS agents (`ru-skydive`, `Microsoft Research HCU`, `UFO2`) combine native OS APIs/CLI/UIA/OCR with GUI vision, whereas pure GUI-Only models rely exclusively on pixel clicks. Both categories are transparently separated above.
> - **Infrastructure Exceptions Disclosed:** The headline `129/154 (83.8% Pass@1 | 84.5% Mean)` strictly counts **4 QEMU host-guest port-5000 / SQLite evaluator harness exceptions** (`15f8de6e`, `0e763496`, `INF-cb130f` `ConnectionResetError(10054)` + `1376d5e7` Edge SQLite `'NoneType'`) as `0.0`. Excluding those 4 non-agent harness drops yields **`129/150` (`86.0%` Pass@1 | `86.7%` Mean)**.

<p align="center">
  <img src="docs/benchmark-screenshots/02_waa_12_domains_breakdown.png" alt="ru-skydive v1.0 12-Domain WAA Pass@1 Breakdown" width="100%">
</p>

### Real Authentic Output Proofs (Zero Mockups)

| Multi-Pivot Styled Calc (`PASS 1.0`) | Pivot + Embedded Chart (`PASS 1.0`) | Live Russian Telegram Multi-Turn Reply |
| :---: | :---: | :---: |
| ![](docs/benchmark-screenshots/03_calc_3pivots_styled_result.png) | ![](docs/benchmark-screenshots/04_calc_pivot_chart_result.png) | ![](docs/benchmark-screenshots/11_telegram_group_reply_demo.png) |

---

## 🇷🇺 Для пользователей из России и СНГ (без VPN и зарубежной карты)

- **Полная русская документация в репозитории:** [**`README.ru.md`**](README.ru.md)
- **Скачать установщик Windows 10/11 (`.exe`, 28,66 МБ, HUD + 0 ₽ диктовка + 8 рецептов + MCP):** [Зеркало Modelseed без VPN](https://modelseed.dev/downloads/tools/ru-skydive_1.2.0_x64-setup.exe) · [GitHub Release v1.2.0](https://github.com/uniteonline/ru-open-skydive/releases/latest)
- **Вертикальные русские гайды:** [Windows MCP для Claude Code / Cursor / Codex](https://modelseed.dev/blog/windows-mcp-server-claude-code-cursor-codex/) · [8 рецептов для 1С, Excel и WB/Ozon (152-ФЗ)](https://modelseed.dev/blog/mcp-server-1c-excel-wildberries-ozon-windows/) · [Бесплатная офлайн-диктовка без API-ключа (0 ₽)](https://modelseed.dev/blog/besplatnaya-oflain-diktovka-golosom-windows-ii/)
- **Подключить как MCP-сервер к AGY / Claude Code / Codex / Cursor:** [**`docs/MCP_INTEGRATION.md`**](docs/MCP_INTEGRATION.md) · [**`skills/ru-skydive/SKILL.md`**](skills/ru-skydive/SKILL.md)
- **Без лимитов OpenAI Skydive и в 100× дешевле `$200/мес`:** единый ключ [**Modelseed**](https://console.modelseed.dev/sign-up?model=ru-open-skydive&tool=ru-open-skydive&utm_source=github&utm_medium=readme_ru&utm_campaign=ru-skydive-v1) работает напрямую через московский узел `ruapi.modelseed.dev` (оплата СБП / USDT, 200+ бесплатных кредитов на старт — хватит на 200+ команд). Тем же ключом можно пользоваться в `Claude Code`, `Codex` и `OpenCode`.
- **Подробный обзор, цены и гайд по Windows 10/11 и 1С:** [modelseed.dev — Skydive для Windows 10/11](https://modelseed.dev/blog/openai-skydive-analog-na-russkom-golosovoe-upravlenie-pk/?utm_source=github&utm_medium=readme_ru&utm_campaign=ru-skydive-v1)

## Build From Source (Rust + Tauri v2 + MCP)

```powershell
git clone https://github.com/uniteonline/ru-open-skydive.git
cd ru-open-skydive/native
npm install
npm run build:installer   # Builds ru-skydive-mcp.exe + ru-skydive.exe + NSIS installer

# Build standalone MCP server only:
cd src-tauri && cargo build --release --bin ru-skydive-mcp

# Run Rust unit tests (44/44 passing):
cargo test --lib
```

## Glama MCP Server Listing

[![uniteonline/ru-open-skydive MCP server](https://glama.ai/mcp/servers/uniteonline/ru-open-skydive/badges/score.svg)](https://glama.ai/mcp/servers/uniteonline/ru-open-skydive)

`ru-skydive-mcp.exe` is listed on the [Glama MCP Server Directory](https://glama.ai/mcp/servers/uniteonline/ru-open-skydive) where users can browse the server's 6 tools, inspect its quality score, and test MCP tool schemas with [MCP Inspector](https://glama.ai/mcp/inspector) before installing. See [`docs/MCP_INTEGRATION.md`](docs/MCP_INTEGRATION.md) and [`skills/ru-skydive/SKILL.md`](skills/ru-skydive/SKILL.md) for local `stdio` configuration in Claude Code, Codex, Cursor, and Antigravity.

## License & Credits

Released under the **MIT License**. Built by **Modelseed Open Source (`uniteonline`)**. Legacy Python `v0.4` code remains archived in the repository for reference.
