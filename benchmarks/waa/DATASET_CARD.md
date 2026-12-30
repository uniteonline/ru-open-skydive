---
license: mit
task_categories:
  - robotics
  - image-to-text
language:
  - en
  - ru
tags:
  - arxiv:2409.08264
  - windows-agent-arena
  - computer-use
  - gui-agent
  - os-agent
  - benchmark-results
  - rust
  - mcp
pretty_name: ru-skydive v1.0 Frozen Single-Pass Pass@1 Evaluation on Microsoft Windows Agent Arena (154 Tasks)
size_categories:
  - n<1K
---

# ru-skydive — Microsoft Windows Agent Arena (154 Tasks) Frozen Single-Pass Evaluation Logs

Machine-readable, unedited single-pass Pass@1 evaluation results of **[`uniteonline/ru-open-skydive`](https://github.com/uniteonline/ru-open-skydive)** (MIT, native Rust + Tauri v2) on the official **Microsoft Windows Agent Arena (154 Windows 11 Enterprise VM tasks)** ([arXiv:2409.08264](https://arxiv.org/abs/2409.08264), [`microsoft/WindowsAgentArena`](https://github.com/microsoft/WindowsAgentArena)).

## Headline Metrics (Zero Retries, Zero Score Edits)

| Metric | Value | Notes |
| :--- | :---: | :--- |
| **Official Mean (all 154 tasks)** | **`84.5%`** | Strictly counts 4 QEMU/SQLite infrastructure harness drops as `0.0` |
| **Strict Pass@1 (all 154 tasks)** | **`129 / 154` (`83.8%`)** | Single frozen binary, single pass |
| **Valid-Evaluator Footnote (excl. 4 harness drops)** | **`129 / 150` (`86.0%` Pass@1 · `86.7%` Mean)** | Excludes `15f8de6e`, `0e763496`, `INF-cb130f` (`ConnectionResetError(10054)` on QEMU port 5000) and `1376d5e7` (Edge SQLite `'NoneType'`) |
| **Frozen Binary SHA256** | `C34487CFA5CCB079A6E074B293CF177314A0F5F4DA400D30F018F3D2761BBC9C` | `CONTAMINATION_HITS = 0`, `UNO_TIMEOUT = 0`, `HTTP_502 = 0` |
| **Paradigm** | Hybrid Native Rust (OS/CLI/UNO + COM UIA + offline `eslav_PP-OCRv5` + Vision) | Explicitly separated from pure GUI-Only models |

## 12-Domain Breakdown

- **VS Code**: `22 / 24` (`91.7%`)
- **VLC**: `19 / 21` (`90.5%`)
- **LibreOffice Calc**: `21 / 24` (`87.5%`, `21 / 21` solvable)
- **File Explorer**: `16 / 19` (`84.2%`)
- **LibreOffice Writer**: `16 / 19` (`84.2%`)
- **Chrome**: `81.9%` Mean
- **Windows Settings**: `5 / 5` (`100%`)
- **Windows Calculator**: `3 / 3` (`100%`)
- **Notepad**: `2 / 2` (`100%`)
- **Edge / Paint / Clock / GIMP**: full per-task scores, timings, and verbatim evaluator traces in `results_v301_frozen_singlepass.json`.

## Links

- **GitHub Repository (MIT):** https://github.com/uniteonline/ru-open-skydive
- **v1.1.0 Release (Windows Installer + Native Rust MCP Server `ru-skydive-mcp.exe`):** https://github.com/uniteonline/ru-open-skydive/releases/tag/v1.1.0
- **MCP Integration Guide (AGY / Claude Code / Codex / Cursor):** https://github.com/uniteonline/ru-open-skydive/blob/main/docs/MCP_INTEGRATION.md
- **Benchmark Paper Cited:** Bonatti et al., *Windows Agent Arena: Evaluating Multi-Modal OS Agents at Scale* ([arXiv:2409.08264](https://arxiv.org/abs/2409.08264))
