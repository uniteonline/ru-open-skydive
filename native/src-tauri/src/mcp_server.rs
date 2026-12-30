//! Native Model Context Protocol (MCP) JSON-RPC 2.0 stdio server for `ru-skydive`.
//!
//! Exposes `ru-skydive`'s Windows 10/11 computer-use primitives and WAA #1 (84.5% Mean)
//! autonomous execution engine directly to external AI coding/desktop agents
//! (Antigravity / AGY, Claude Code, Codex, Cursor, Windsurf, Cline, OpenClaw).
//!
//! First-principles invariants:
//! - Strict stdio hygiene: ONLY JSON-RPC 2.0 responses are written to `stdout`; all logs go to `stderr`.
//! - Supports both newline-delimited JSON (standard MCP stdio) and `Content-Length:` framed streams.
//! - Local 152-FZ PrivacyGuard enforces blocked-window rules BEFORE capturing pixels or sending inputs.
//! - Zero-focus-steal `background_mode` defaults to `true` for window-targeted operations so the user's
//!   active IDE/terminal is never interrupted unless explicitly opted out (`background_mode: false`).
//! - Never leaks raw API keys in status or error outputs.

use crate::config::{load_config, prewarm_gateway_tls, AppConfig};
use crate::cua_sidecar::CuaSidecarManager;
use crate::ocr_local;
use crate::privacy::PrivacyGuard;
use crate::router::{execute_command_pipeline, ChatTurn};
use crate::stt_local::LocalSttManager;
use crate::win_native;
use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const SERVER_NAME: &str = "ru-skydive-mcp";
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
const DEFAULT_PROTOCOL_VERSION: &str = "2025-03-26";

pub struct McpServer {
    cfg: AppConfig,
    guard: PrivacyGuard,
    cua: CuaSidecarManager,
    stt: LocalSttManager,
    abort: Arc<AtomicBool>,
    ocr_prewarmed: AtomicBool,
}

impl McpServer {
    pub fn new() -> Self {
        let cfg = load_mcp_config();
        let guard = PrivacyGuard::new(&cfg.extra_blocked_windows, &cfg.extra_risky_keywords);
        let cua = CuaSidecarManager::discover();
        let stt = LocalSttManager::new();
        Self {
            cfg,
            guard,
            cua,
            stt,
            abort: Arc::new(AtomicBool::new(false)),
            ocr_prewarmed: AtomicBool::new(false),
        }
    }

    pub fn shutdown(&self) {
        self.cua.shutdown();
        self.stt.shutdown();
    }

    fn ensure_ocr_warm(&self) {
        if !self.ocr_prewarmed.swap(true, Ordering::SeqCst) {
            ocr_local::prewarm_ocr();
        }
    }

    /// Run blocking JSON-RPC 2.0 MCP stdio loop on any `BufRead` / `Write` pair.
    pub fn serve_stdio<R: BufRead, W: Write>(&self, mut reader: R, mut writer: W) -> io::Result<()> {
        let mut use_content_length_reply = false;
        while let Some((raw_msg, framed_with_header)) = read_jsonrpc_message(&mut reader)? {
            if framed_with_header {
                use_content_length_reply = true;
            }
            let trimmed = raw_msg.trim();
            if trimmed.is_empty() {
                continue;
            }
            let parsed: Result<Value, _> = serde_json::from_str(trimmed);
            let response = match parsed {
                Ok(req) => self.handle_message(req),
                Err(e) => Some(jsonrpc_error(
                    Value::Null,
                    -32700,
                    &format!("Parse error: {e}"),
                    None,
                )),
            };
            if let Some(resp) = response {
                write_jsonrpc_message(&mut writer, &resp, use_content_length_reply)?;
            }
        }
        Ok(())
    }

    /// Handle a single decoded JSON-RPC 2.0 request or notification.
    /// Returns `None` for notifications (messages without an `id`).
    pub fn handle_message(&self, msg: Value) -> Option<Value> {
        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

        // JSON-RPC 2.0 notifications omit `id` and MUST NOT receive a response.
        if id.is_none() {
            if method == "notifications/cancelled" {
                self.abort.store(true, Ordering::SeqCst);
            }
            return None;
        }
        let req_id = id.unwrap();

        match method {
            "initialize" => {
                let requested = params
                    .get("protocolVersion")
                    .and_then(Value::as_str)
                    .unwrap_or(DEFAULT_PROTOCOL_VERSION);
                let negotiated = if SUPPORTED_PROTOCOL_VERSIONS.contains(&requested) {
                    requested
                } else {
                    DEFAULT_PROTOCOL_VERSION
                };
                Some(jsonrpc_ok(
                    req_id,
                    json!({
                        "protocolVersion": negotiated,
                        "capabilities": {
                            "tools": { "listChanged": false },
                            "resources": { "subscribe": false, "listChanged": false },
                            "prompts": { "listChanged": false }
                        },
                        "serverInfo": {
                            "name": SERVER_NAME,
                            "version": SERVER_VERSION
                        },
                        "instructions": "Native Windows 10/11 Computer-Use MCP server powered by ru-skydive (#1 Open-Source WAA 84.5% Mean). Start with `windows_list_windows` or `windows_inspect_screen` (UIA + offline 40ms Cyrillic/Latin OCR, zero vision tokens by default). Use `windows_gui_batch` for deterministic Win32/UIA GUI sequences (defaults to zero-focus-steal background_mode=true when targeting a window), or `windows_run_task` to delegate a full natural-language desktop task to ru-skydive's autonomous multi-brain engine. All window reads and inputs enforce local 152-FZ banking/password PrivacyGuard."
                    }),
                ))
            }
            "ping" => Some(jsonrpc_ok(req_id, json!({}))),
            "tools/list" => Some(jsonrpc_ok(req_id, json!({ "tools": mcp_tool_definitions() }))),
            "resources/list" => Some(jsonrpc_ok(req_id, json!({ "resources": [] }))),
            "prompts/list" => Some(jsonrpc_ok(req_id, json!({ "prompts": [] }))),
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let result = self.dispatch_tool(name, &args);
                Some(jsonrpc_ok(req_id, result))
            }
            _ => Some(jsonrpc_error(
                req_id,
                -32601,
                &format!("Method not found: {method}"),
                None,
            )),
        }
    }

    fn dispatch_tool(&self, name: &str, args: &Value) -> Value {
        self.abort.store(false, Ordering::SeqCst);
        match name {
            "windows_status" => self.tool_windows_status(),
            "windows_list_windows" => self.tool_windows_list_windows(args),
            "windows_inspect_screen" => self.tool_windows_inspect_screen(args),
            "windows_gui_batch" => self.tool_windows_gui_batch(args),
            "windows_run_task" => self.tool_windows_run_task(args),
            "windows_clipboard" => self.tool_windows_clipboard(args),
            _ => tool_error(&format!("Unknown tool: {name}")),
        }
    }

    fn tool_windows_status(&self) -> Value {
        let ocr = ocr_local::ocr_status();
        let cua = self.cua.status();
        let mon = win_native::get_primary_monitor();
        let (fg_hwnd, fg_title) = win_native::get_foreground_window();
        let fg_verdict = self.guard.can_capture(&fg_title);
        let active_key = self.cfg.active_api_key();
        let key_configured = self.cfg.provider == "ollama" || !active_key.is_empty();

        let payload = json!({
            "server": SERVER_NAME,
            "version": SERVER_VERSION,
            "provider": self.cfg.provider,
            "region": self.cfg.region,
            "api_origin": self.cfg.api_origin(),
            "api_key_configured": key_configured,
            "api_key_hint": mask_secret(&active_key),
            "models": {
                "fast": self.cfg.active_fast_model(),
                "sys2": self.cfg.active_sys2_model(),
                "vision": self.cfg.active_vision_model(),
            },
            "default_background_mode": true,
            "config_background_mode": self.cfg.background_mode,
            "ocr": {
                "ready": ocr.ready,
                "model": ocr.model_name,
            },
            "cua_driver": {
                "available": cua.available,
                "running": cua.running,
                "version": cua.version,
            },
            "primary_monitor": mon,
            "foreground_window": {
                "hwnd": fg_hwnd,
                "title": if fg_verdict.allowed { fg_title } else { "[REDACTED BY PRIVACYGUARD]".to_string() },
                "privacy_allowed": fg_verdict.allowed,
            }
        });
        tool_json_ok(payload)
    }

    fn tool_windows_list_windows(&self, args: &Value) -> Value {
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(40)
            .clamp(1, 150) as usize;
        let query = args
            .get("filter")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_lowercase();

        let (fg_hwnd, _) = win_native::get_foreground_window();
        let windows = win_native::list_visible_windows(limit);
        let mut items = Vec::with_capacity(windows.len());
        for w in windows {
            if !query.is_empty()
                && !w.title.to_lowercase().contains(&query)
                && !w.exe_name.to_lowercase().contains(&query)
            {
                continue;
            }
            let verdict = self.guard.can_capture(&w.title);
            items.push(json!({
                "hwnd": w.hwnd,
                "title": w.title,
                "exe_name": w.exe_name,
                "width": w.width,
                "height": w.height,
                "is_foreground": w.hwnd == fg_hwnd,
                "on_hidden_desktop": win_native::is_window_on_hidden_desktop(w.hwnd),
                "privacy_allowed": verdict.allowed,
                "privacy_rule": verdict.matched_rule,
            }));
        }

        tool_json_ok(json!({
            "count": items.len(),
            "primary_monitor": win_native::get_primary_monitor(),
            "windows": items,
        }))
    }

    fn resolve_target_window(
        &self,
        args: &Value,
        allow_foreground_fallback: bool,
    ) -> Result<(isize, String, bool), String> {
        if let Some(hwnd) = args.get("hwnd").and_then(Value::as_i64) {
            if hwnd != 0 {
                let h = hwnd as isize;
                let on_hidden = win_native::is_window_on_hidden_desktop(h);
                let title = win_native::with_desktop_context(on_hidden, || {
                    win_native::get_window_title(h)
                });
                return Ok((h, title, on_hidden));
            }
        }
        if let Some(q) = args.get("window_title").and_then(Value::as_str) {
            let trimmed = q.trim();
            if !trimmed.is_empty() {
                if let Ok((h, title, hidden)) = win_native::find_window_any_desktop_no_focus(trimmed)
                {
                    return Ok((h, title, hidden));
                }
                let (h, title) = win_native::find_window_by_title_no_focus(trimmed)?;
                return Ok((h, title, false));
            }
        }
        if allow_foreground_fallback {
            let (h, title) = win_native::get_foreground_window();
            if h == 0 {
                return Err("No active foreground window found. Pass `hwnd` or `window_title`.".into());
            }
            return Ok((h, title, false));
        }
        Err("Target window not specified. Pass `hwnd` or `window_title` (or set `background_mode: false` to use the active foreground window).".into())
    }

    fn tool_windows_inspect_screen(&self, args: &Value) -> Value {
        let t0 = Instant::now();
        let has_explicit_target = args.get("hwnd").and_then(Value::as_i64).unwrap_or(0) != 0
            || !args
                .get("window_title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .is_empty();
        let background_only = args
            .get("background_only")
            .and_then(Value::as_bool)
            .unwrap_or(has_explicit_target);
        let include_uia = args
            .get("include_uia")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let include_ocr = args
            .get("include_ocr")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let include_screenshot = args
            .get("include_screenshot")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let max_elements = args
            .get("max_elements")
            .and_then(Value::as_u64)
            .unwrap_or(80)
            .clamp(10, 200) as usize;
        let max_dim = args
            .get("max_dim")
            .and_then(Value::as_u64)
            .unwrap_or(1280)
            .clamp(480, 2560) as u32;
        let jpeg_quality = args
            .get("jpeg_quality")
            .and_then(Value::as_u64)
            .unwrap_or(72)
            .clamp(30, 95) as u8;

        let (hwnd, title, on_hidden) = match self.resolve_target_window(args, true) {
            Ok(v) => v,
            Err(e) => return tool_error(&e),
        };

        // 152-FZ PrivacyGuard gate BEFORE touching UIA or pixels!
        let verdict = self.guard.can_capture(&title);
        if !verdict.allowed {
            return tool_error(&verdict.reason_ru);
        }

        let mut monitor = win_native::with_desktop_context(on_hidden, || {
            win_native::get_window_rect_physical(hwnd)
                .unwrap_or_else(|| win_native::get_monitor_for_window(hwnd))
        });

        let (mut uia_nodes, uia_ms) = if include_uia {
            win_native::with_desktop_context(on_hidden, || {
                win_native::collect_uia_tree(hwnd, max_elements)
            })
        } else {
            (Vec::new(), 0)
        };

        let mut ocr_json = Value::Null;
        let mut ocr_ms = 0u64;
        if include_ocr {
            self.ensure_ocr_warm();
            let rgb_res = win_native::with_desktop_context(on_hidden, || {
                win_native::capture_window_rgb_ex(hwnd, background_only || on_hidden)
            });
            match rgb_res {
                Ok((rgb, rect, _cap_ms)) => {
                    match ocr_local::recognize_rgb_image(&rgb, rect.left, rect.top) {
                        Ok(res) => {
                            ocr_ms = res.total_ms;
                            ocr_json = json!({
                                "box_count": res.boxes.len(),
                                "det_ms": res.det_ms,
                                "rec_ms": res.rec_ms,
                                "total_ms": res.total_ms,
                                "boxes": res.boxes,
                            });
                        }
                        Err(e) => {
                            ocr_json = json!({ "error": e });
                        }
                    }
                }
                Err(e) => {
                    ocr_json = json!({ "error": e });
                }
            }
        }

        let mut screenshot_b64: Option<String> = None;
        let mut capture_ms = 0u64;

        if include_screenshot {
            let cap_res = win_native::with_desktop_context(on_hidden, || {
                win_native::capture_region_with_som_jpeg_b64_ex(
                    hwnd,
                    &uia_nodes,
                    max_dim,
                    jpeg_quality,
                    background_only || on_hidden,
                )
            });
            match cap_res {
                Ok(cap) => {
                    capture_ms = cap.capture_ms;
                    monitor = cap.monitor;
                    screenshot_b64 = Some(cap.jpeg_b64);
                }
                Err(e) => {
                    return tool_error(&format!("Screenshot capture failed: {e}"));
                }
            }
        }

        // First-Principles Coordinate Space Unification:
        // Re-normalize every UIA element's `(x, y)` (0..1000) against the exact `bounds` returned
        // by `windows_inspect_screen` so passing `(nx, ny)` directly into `windows_gui_batch` lands
        // on the exact pixel with zero drift even for non-maximized or secondary-monitor windows!
        let bw = monitor.width.max(1);
        let bh = monitor.height.max(1);
        for n in &mut uia_nodes {
            n.x = (((n.px_x - monitor.left) * 1000) / bw).clamp(0, 1000);
            n.y = (((n.px_y - monitor.top) * 1000) / bh).clamp(0, 1000);
        }

        let summary_json = json!({
            "hwnd": hwnd,
            "window_title": title,
            "on_hidden_desktop": on_hidden,
            "background_only": background_only || on_hidden,
            "bounds": monitor,
            "timing_ms": {
                "uia_ms": uia_ms,
                "ocr_ms": ocr_ms,
                "capture_ms": capture_ms,
                "total_ms": t0.elapsed().as_millis() as u64,
            },
            "uia_summary": win_native::format_uia_tree_prompt(&uia_nodes, max_elements),
            "uia_elements": uia_nodes,
            "ocr": ocr_json,
        });

        let mut content = vec![json!({
            "type": "text",
            "text": serde_json::to_string_pretty(&summary_json).unwrap_or_default()
        })];
        if let Some(b64) = screenshot_b64 {
            content.push(json!({
                "type": "image",
                "data": b64,
                "mimeType": "image/jpeg"
            }));
        }

        json!({
            "content": content,
            "isError": false
        })
    }

    fn tool_windows_gui_batch(&self, args: &Value) -> Value {
        let t0 = Instant::now();
        let actions = match args.get("actions").and_then(Value::as_array) {
            Some(a) if !a.is_empty() => a,
            _ => return tool_error("`actions` must be a non-empty array of GUI action objects."),
        };

        let has_explicit_target = args.get("hwnd").and_then(Value::as_i64).unwrap_or(0) != 0
            || !args
                .get("window_title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .is_empty();
        // Zero-focus-steal default: background_mode=true whenever a window is explicitly targeted!
        let background_mode = args
            .get("background_mode")
            .and_then(Value::as_bool)
            .unwrap_or(has_explicit_target);
        let settle_after = args
            .get("settle_after")
            .and_then(Value::as_bool)
            .unwrap_or(true);

        let (hwnd, title, on_hidden) = match self.resolve_target_window(args, !background_mode) {
            Ok(v) => v,
            Err(e) => return tool_error(&e),
        };

        let verdict = self.guard.can_capture(&title);
        if !verdict.allowed {
            return tool_error(&verdict.reason_ru);
        }

        let bounds = win_native::with_desktop_context(on_hidden, || {
            win_native::get_window_rect_physical(hwnd)
                .unwrap_or_else(|| win_native::get_monitor_for_window(hwnd))
        });

        let mut step_results = Vec::with_capacity(actions.len());
        let mut all_ok = true;

        for (idx, act) in actions.iter().enumerate() {
            if self.abort.load(Ordering::SeqCst) {
                step_results.push(json!({ "step": idx + 1, "ok": false, "error": "Cancelled" }));
                all_ok = false;
                break;
            }
            let step_t0 = Instant::now();
            let op = act
                .get("action")
                .or_else(|| act.get("type"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_lowercase();

            let res: Result<String, String> = win_native::with_desktop_context(on_hidden, || {
                match op.as_str() {
                    "click" => {
                        let right = act
                            .get("button")
                            .and_then(Value::as_str)
                            .map(|b| b.eq_ignore_ascii_case("right"))
                            .unwrap_or(false);
                        let double = act
                            .get("double")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        if let Some(el_name) = act.get("element_name").and_then(Value::as_str) {
                            if !right && !double {
                                if win_native::try_uia_invoke_or_set_value_ex(
                                    hwnd,
                                    el_name,
                                    None,
                                    None,
                                    background_mode && !on_hidden,
                                ) {
                                    return Ok(format!("uia_invoked:{el_name}"));
                                }
                            }
                        }
                        let (px_x, px_y) = resolve_action_xy(act, &bounds)?;
                        if background_mode || on_hidden {
                            win_native::bg_mouse_click(hwnd, px_x, px_y, right, double)?;
                        } else {
                            win_native::mouse_click(px_x, px_y, right, double)?;
                        }
                        Ok(format!("clicked({px_x},{px_y})"))
                    }
                    "type" | "text" => {
                        let text = act
                            .get("text")
                            .and_then(Value::as_str)
                            .ok_or_else(|| "Missing `text` for type action".to_string())?;
                        let n = if background_mode || on_hidden {
                            win_native::bg_type_text_ex(hwnd, text, on_hidden)?
                        } else {
                            win_native::type_russian_text(text)?
                        };
                        Ok(format!("typed({n} units)"))
                    }
                    "hotkey" | "key" => {
                        let combo = act
                            .get("combo")
                            .or_else(|| act.get("key"))
                            .and_then(Value::as_str)
                            .ok_or_else(|| "Missing `combo` for hotkey action".to_string())?;
                        if background_mode || on_hidden {
                            win_native::bg_send_hotkey_ex(hwnd, combo, on_hidden)?;
                        } else {
                            win_native::send_hotkey_combo(combo)?;
                        }
                        Ok(format!("hotkey({combo})"))
                    }
                    "drag" => {
                        let (x1, y1) = resolve_pair_xy(act, "x1", "y1", "nx1", "ny1", &bounds)?;
                        let (x2, y2) = resolve_pair_xy(act, "x2", "y2", "nx2", "ny2", &bounds)?;
                        if background_mode || on_hidden {
                            win_native::bg_mouse_drag(hwnd, x1, y1, x2, y2)?;
                        } else {
                            let modifier = act.get("modifier").and_then(Value::as_str);
                            win_native::mouse_drag_with_modifier(x1, y1, x2, y2, modifier)?;
                        }
                        Ok(format!("drag({x1},{y1}->{x2},{y2})"))
                    }
                    "scroll" => {
                        let delta = act.get("delta").and_then(Value::as_i64).unwrap_or(-360) as i32;
                        if background_mode || on_hidden {
                            let (px_x, px_y) = resolve_action_xy(act, &bounds).unwrap_or((
                                bounds.left + bounds.width / 2,
                                bounds.top + bounds.height / 2,
                            ));
                            win_native::bg_mouse_scroll(hwnd, px_x, px_y, delta)?;
                        } else {
                            win_native::mouse_scroll(delta)?;
                        }
                        Ok(format!("scroll({delta})"))
                    }
                    "uia_action" | "uia" => {
                        let el_name = act
                            .get("element_name")
                            .and_then(Value::as_str)
                            .ok_or_else(|| "Missing `element_name` for uia_action".to_string())?;
                        let val = act.get("value").and_then(Value::as_str);
                        let near = resolve_action_xy(act, &bounds).ok();
                        let ok = win_native::try_uia_invoke_or_set_value_ex(
                            hwnd,
                            el_name,
                            near,
                            val,
                            background_mode && !on_hidden,
                        );
                        if ok {
                            Ok(format!("uia_ok:{el_name}"))
                        } else {
                            Err(format!(
                                "UIA element `{el_name}` not found or rejected in current mode"
                            ))
                        }
                    }
                    "focus" => {
                        if background_mode && !on_hidden {
                            return Err("Refused `focus` while `background_mode=true` (zero-focus-steal invariant). Set `background_mode: false` explicitly to foreground a window.".into());
                        }
                        let restored = win_native::restore_foreground_window(hwnd);
                        if restored {
                            Ok(format!("focused({hwnd})"))
                        } else if !title.is_empty() {
                            win_native::focus_window_by_title(&title)
                        } else {
                            Err("Failed to focus target window".into())
                        }
                    }
                    "wait" => {
                        let ms = act
                            .get("ms")
                            .and_then(Value::as_u64)
                            .unwrap_or(300)
                            .min(15_000);
                        std::thread::sleep(Duration::from_millis(ms));
                        Ok(format!("waited({ms}ms)"))
                    }
                    other => Err(format!(
                        "Unsupported action `{other}`. Allowed: click, type, hotkey, drag, scroll, uia_action, focus, wait."
                    )),
                }
            });

            match res {
                Ok(detail) => {
                    step_results.push(json!({
                        "step": idx + 1,
                        "action": op,
                        "ok": true,
                        "detail": detail,
                        "ms": step_t0.elapsed().as_millis() as u64,
                    }));
                }
                Err(err) => {
                    all_ok = false;
                    step_results.push(json!({
                        "step": idx + 1,
                        "action": op,
                        "ok": false,
                        "error": err,
                        "ms": step_t0.elapsed().as_millis() as u64,
                    }));
                    let stop_on_error = args
                        .get("stop_on_error")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    if stop_on_error {
                        break;
                    }
                }
            }
        }

        let settle_ms = if settle_after && all_ok {
            win_native::with_desktop_context(on_hidden, || {
                win_native::wait_for_visual_settle_ex(hwnd, 900, background_mode || on_hidden)
            })
        } else {
            0
        };

        let payload = json!({
            "ok": all_ok,
            "hwnd": hwnd,
            "window_title": title,
            "background_mode": background_mode,
            "on_hidden_desktop": on_hidden,
            "steps": step_results,
            "settle_ms": settle_ms,
            "total_ms": t0.elapsed().as_millis() as u64,
        });
        json!({
            "content": [{
                "type": "text",
                "text": serde_json::to_string_pretty(&payload).unwrap_or_default()
            }],
            "isError": !all_ok
        })
    }

    fn tool_windows_run_task(&self, args: &Value) -> Value {
        let instruction = args
            .get("instruction")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if instruction.is_empty() {
            return tool_error("`instruction` is required and cannot be empty.");
        }

        let background_mode = args
            .get("background_mode")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let forced_mode = args
            .get("mode")
            .and_then(Value::as_str)
            .map(|s| s.trim())
            .filter(|s| matches!(*s, "fast" | "complex"));

        let mut run_cfg = self.cfg.clone();
        run_cfg.background_mode = background_mode;

        let (ext_hwnd, ext_title) = if let Some(q) = args
            .get("target_window")
            .or_else(|| args.get("window_title"))
            .and_then(Value::as_str)
        {
            let trimmed = q.trim();
            if !trimmed.is_empty() {
                if background_mode {
                    win_native::find_window_any_desktop_no_focus(trimmed)
                        .map(|(h, t, _)| (h, t))
                        .or_else(|_| win_native::find_window_by_title_no_focus(trimmed))
                        .unwrap_or((0, String::new()))
                } else {
                    win_native::find_window_by_title_no_focus(trimmed).unwrap_or((0, String::new()))
                }
            } else {
                (0, String::new())
            }
        } else if background_mode {
            // Strict Background Isolation Invariant: never hijack the user's active IDE/terminal window!
            (0, String::new())
        } else {
            win_native::get_foreground_window()
        };

        if !ext_title.is_empty() {
            let verdict = self.guard.can_capture(&ext_title);
            if !verdict.allowed {
                return tool_error(&verdict.reason_ru);
            }
        }

        self.ensure_ocr_warm();
        prewarm_gateway_tls(&run_cfg);
        if !run_cfg.background_mode && self.cua.status().available {
            let _ = self.cua.ensure_warm();
        }

        let history: Vec<ChatTurn> = Vec::new();
        let report = execute_command_pipeline(
            &run_cfg,
            &self.guard,
            &self.cua,
            &self.stt,
            Some(instruction),
            None,
            forced_mode,
            &history,
            false,
            None,
            ext_hwnd,
            &ext_title,
            self.abort.clone(),
            || {},
            || {},
            |_| {},
            |stage| {
                eprintln!("[ru-skydive-mcp][stage] {stage}");
            },
            |_| {},
        );

        let reply_text = if report.tier == "setup_required" {
            format!(
                "{}\n\n[MCP Hint] To use `windows_run_task` (autonomous LLM loop), either sign in once in `ru-skydive.exe` or pass `MODELSEED_API_KEY` (or `RU_SKYDIVE_PROVIDER=ollama`) in your MCP server `env`. Note: `windows_list_windows`, `windows_inspect_screen`, `windows_gui_batch`, `windows_clipboard`, and `windows_status` all work 100% locally without any API key.",
                report.reply_ru
            )
        } else {
            report.reply_ru
        };

        let payload = json!({
            "ok": report.ok,
            "tier": report.tier,
            "reply": reply_text,
            "needs_user_reply": report.needs_user_reply,
            "active_window": report.active_window,
            "background_mode": background_mode,
            "steps_count": report.steps_count,
            "artifacts": report.artifacts,
            "timing_ms": {
                "capture_ms": report.capture_ms,
                "ttft_ms": report.ttft_ms,
                "llm_ms": report.llm_ms,
                "exec_ms": report.exec_ms,
                "total_ms": report.total_ms,
            },
            "trace": report.trace,
        });
        json!({
            "content": [{
                "type": "text",
                "text": serde_json::to_string_pretty(&payload).unwrap_or_default()
            }],
            "isError": !report.ok
        })
    }

    fn tool_windows_clipboard(&self, args: &Value) -> Value {
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("get")
            .trim()
            .to_lowercase();
        match action.as_str() {
            "get" => {
                let text = win_native::get_clipboard_text().unwrap_or_default();
                tool_json_ok(json!({ "action": "get", "text": text, "chars": text.chars().count() }))
            }
            "set" => {
                let text = match args.get("text").and_then(Value::as_str) {
                    Some(t) => t,
                    None => return tool_error("`text` is required when `action` is `set`."),
                };
                match win_native::set_clipboard_text(text) {
                    Ok(()) => tool_json_ok(json!({ "action": "set", "ok": true, "chars": text.chars().count() })),
                    Err(e) => tool_error(&format!("Clipboard write failed: {e}")),
                }
            }
            other => tool_error(&format!("Unsupported clipboard action `{other}`. Use `get` or `set`.")),
        }
    }
}

impl Default for McpServer {
    fn default() -> Self {
        Self::new()
    }
}

/// Load `AppConfig` from `%APPDATA%\ru-skydive\config.json` and apply optional MCP env overrides.
pub fn load_mcp_config() -> AppConfig {
    let mut cfg = load_config();
    if let Ok(p) = std::env::var("RU_SKYDIVE_PROVIDER") {
        let p = p.trim().to_lowercase();
        if matches!(p.as_str(), "modelseed" | "custom" | "ollama") {
            cfg.provider = p;
        }
    }
    if let Ok(r) = std::env::var("RU_SKYDIVE_REGION") {
        let r = r.trim().to_lowercase();
        if matches!(r.as_str(), "ru" | "global") {
            cfg.region = r;
        }
    }
    if let Ok(url) = std::env::var("RU_SKYDIVE_BASE_URL") {
        let u = url.trim();
        if !u.is_empty() {
            cfg.custom_base_url = u.to_string();
        }
    }
    if let Ok(key) = std::env::var("RU_SKYDIVE_API_KEY") {
        let k = key.trim();
        if !k.is_empty() {
            if cfg.provider == "custom" {
                cfg.custom_api_key = k.to_string();
            } else {
                cfg.api_key = k.to_string();
            }
        }
    }
    if let Ok(m) = std::env::var("RU_SKYDIVE_FAST_MODEL") {
        let m = m.trim();
        if !m.is_empty() {
            match cfg.provider.as_str() {
                "custom" => cfg.custom_fast_model = m.to_string(),
                "ollama" => cfg.ollama_fast_model = m.to_string(),
                _ => cfg.fast_model = m.to_string(),
            }
        }
    }
    if let Ok(m) = std::env::var("RU_SKYDIVE_VISION_MODEL") {
        let m = m.trim();
        if !m.is_empty() {
            match cfg.provider.as_str() {
                "custom" => cfg.custom_vision_model = m.to_string(),
                "ollama" => cfg.ollama_vision_model = m.to_string(),
                _ => cfg.vision_model = m.to_string(),
            }
        }
    }
    if let Ok(u) = std::env::var("RU_SKYDIVE_OLLAMA_URL") {
        let u = u.trim();
        if !u.is_empty() {
            cfg.ollama_url = u.to_string();
        }
    }
    if let Ok(bg) = std::env::var("RU_SKYDIVE_BACKGROUND_MODE") {
        let b = bg.trim().to_lowercase();
        if matches!(b.as_str(), "1" | "true" | "yes" | "on") {
            cfg.background_mode = true;
        } else if matches!(b.as_str(), "0" | "false" | "no" | "off") {
            cfg.background_mode = false;
        }
    }
    cfg
}

pub fn mask_secret(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return format!("***({} chars)", chars.len());
    }
    let prefix: String = chars[..4].iter().collect();
    let suffix: String = chars[chars.len() - 3..].iter().collect();
    format!("{prefix}...{suffix} ({} chars)", chars.len())
}

fn resolve_action_xy(
    act: &Value,
    bounds: &win_native::MonitorGeometry,
) -> Result<(i32, i32), String> {
    resolve_pair_xy(act, "x", "y", "nx", "ny", bounds)
}

fn resolve_pair_xy(
    act: &Value,
    px_x_key: &str,
    px_y_key: &str,
    norm_x_key: &str,
    norm_y_key: &str,
    bounds: &win_native::MonitorGeometry,
) -> Result<(i32, i32), String> {
    if let (Some(x), Some(y)) = (
        act.get(px_x_key).and_then(Value::as_i64),
        act.get(px_y_key).and_then(Value::as_i64),
    ) {
        return Ok((x as i32, y as i32));
    }
    if let (Some(nx), Some(ny)) = (
        act.get(norm_x_key).and_then(Value::as_i64),
        act.get(norm_y_key).and_then(Value::as_i64),
    ) {
        return Ok(win_native::normalized_to_pixel(
            nx as i32, ny as i32, bounds,
        ));
    }
    Err(format!(
        "Missing coordinates: provide physical pixels (`{px_x_key}`, `{px_y_key}`) or 0..1000 normalized (`{norm_x_key}`, `{norm_y_key}`)."
    ))
}

fn jsonrpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn jsonrpc_error(id: Value, code: i32, message: &str, data: Option<Value>) -> Value {
    let mut err = json!({ "code": code, "message": message });
    if let Some(d) = data {
        err["data"] = d;
    }
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": err,
    })
}

fn tool_json_ok(payload: Value) -> Value {
    json!({
        "content": [{
            "type": "text",
            "text": serde_json::to_string_pretty(&payload).unwrap_or_default()
        }],
        "isError": false
    })
}

fn tool_error(msg: &str) -> Value {
    json!({
        "content": [{
            "type": "text",
            "text": msg
        }],
        "isError": true
    })
}

/// Reads either a newline-delimited JSON-RPC message (MCP stdio standard) or a
/// `Content-Length: N\r\n\r\n<payload>` LSP-framed message cleanly.
pub fn read_jsonrpc_message<R: BufRead>(reader: &mut R) -> io::Result<Option<(String, bool)>> {
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("Content-Length:")
            .or_else(|| trimmed.strip_prefix("content-length:"))
        {
            let content_len: usize = rest.trim().parse().map_err(|e| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Invalid Content-Length header: {e}"),
                )
            })?;
            // Drain remaining headers until blank line
            loop {
                let mut hdr = String::new();
                let hn = reader.read_line(&mut hdr)?;
                if hn == 0 || hdr.trim().is_empty() {
                    break;
                }
            }
            let mut body = vec![0u8; content_len];
            reader.read_exact(&mut body)?;
            let text = String::from_utf8(body)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            return Ok(Some((text, true)));
        }
        return Ok(Some((trimmed.to_string(), false)));
    }
}

pub fn write_jsonrpc_message<W: Write>(
    writer: &mut W,
    msg: &Value,
    content_length_frame: bool,
) -> io::Result<()> {
    let serialized = serde_json::to_string(msg)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if content_length_frame {
        write!(
            writer,
            "Content-Length: {}\r\n\r\n{}",
            serialized.len(),
            serialized
        )?;
    } else {
        writeln!(writer, "{serialized}")?;
    }
    writer.flush()
}

pub fn mcp_tool_definitions() -> Value {
    let gui_action_props: Value = serde_json::from_str(
        r#"{
            "action": { "type": "string", "enum": ["click", "type", "hotkey", "drag", "scroll", "uia_action", "focus", "wait"] },
            "x": { "type": "integer", "description": "Physical screen pixel X." },
            "y": { "type": "integer", "description": "Physical screen pixel Y." },
            "nx": { "type": "integer", "minimum": 0, "maximum": 1000, "description": "Normalized 0..1000 X relative to window bounds." },
            "ny": { "type": "integer", "minimum": 0, "maximum": 1000, "description": "Normalized 0..1000 Y relative to window bounds." },
            "x1": { "type": "integer" },
            "y1": { "type": "integer" },
            "x2": { "type": "integer" },
            "y2": { "type": "integer" },
            "nx1": { "type": "integer", "minimum": 0, "maximum": 1000 },
            "ny1": { "type": "integer", "minimum": 0, "maximum": 1000 },
            "nx2": { "type": "integer", "minimum": 0, "maximum": 1000 },
            "ny2": { "type": "integer", "minimum": 0, "maximum": 1000 },
            "button": { "type": "string", "enum": ["left", "right"], "default": "left" },
            "double": { "type": "boolean", "default": false },
            "modifier": { "type": "string", "description": "Optional drag modifier: shift, ctrl, alt." },
            "text": { "type": "string", "description": "UTF-16LE Unicode text to type (Cyrillic/CJK/Emoji supported natively)." },
            "combo": { "type": "string", "description": "Hotkey combo such as ctrl+s, ctrl+shift+p, alt+f4, enter." },
            "delta": { "type": "integer", "description": "Mouse wheel delta (negative scrolls down, e.g. -360)." },
            "element_name": { "type": "string", "description": "COM UIA control name for uia_action or UIA-first click." },
            "value": { "type": "string", "description": "Optional text value for UIA ValuePattern in uia_action." },
            "ms": { "type": "integer", "minimum": 1, "maximum": 15000, "description": "Milliseconds to sleep for wait." }
        }"#,
    )
    .expect("valid static gui_action_props JSON");

    Value::Array(vec![
        json!({
            "name": "windows_list_windows",
            "description": "List visible Windows 10/11 desktop windows with HWND, title, executable name, dimensions, foreground state, hidden-desktop flag, and 152-FZ PrivacyGuard status. Fast (<10ms), zero LLM calls, zero focus stealing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "filter": {
                        "type": "string",
                        "description": "Optional case-insensitive substring filter applied to window title or exe_name."
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 150,
                        "default": 40,
                        "description": "Maximum number of windows to return."
                    }
                },
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "windows_inspect_screen",
            "description": "Inspect a Windows 10/11 window using COM UI Automation (viewport-prioritized controls + normalized/pixel coords), 40ms offline PP-OCRv5 Cyrillic/Latin OCR, and optional Set-of-Mark JPEG screenshot. Enforces local 152-FZ PrivacyGuard before capturing any pixel and uses background PrintWindow by default when a window is specified.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "hwnd": {
                        "type": "integer",
                        "description": "Target Win32 HWND from `windows_list_windows`."
                    },
                    "window_title": {
                        "type": "string",
                        "description": "Case-insensitive window title substring to locate without stealing focus."
                    },
                    "background_only": {
                        "type": "boolean",
                        "description": "Use PrintWindow(PW_RENDERFULLCONTENT) to inspect even covered/background windows with zero focus stealing (defaults to true when hwnd/window_title is provided)."
                    },
                    "include_uia": {
                        "type": "boolean",
                        "default": true,
                        "description": "Collect COM UIA accessibility tree."
                    },
                    "include_ocr": {
                        "type": "boolean",
                        "default": true,
                        "description": "Run local 40ms offline Cyrillic/Latin PP-OCRv5 over the window."
                    },
                    "include_screenshot": {
                        "type": "boolean",
                        "default": false,
                        "description": "Also return a native MCP JPEG image block annotated with Set-of-Mark UIA IDs."
                    },
                    "max_elements": {
                        "type": "integer",
                        "minimum": 10,
                        "maximum": 200,
                        "default": 80
                    },
                    "max_dim": {
                        "type": "integer",
                        "minimum": 480,
                        "maximum": 2560,
                        "default": 1280
                    },
                    "jpeg_quality": {
                        "type": "integer",
                        "minimum": 30,
                        "maximum": 95,
                        "default": 72
                    }
                },
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "windows_gui_batch",
            "description": "Execute an ordered batch of native Win32/UIA GUI actions (click, type UTF-16LE Russian/Unicode text, hotkey, drag, scroll, uia_action, focus, wait) on a Windows desktop window. Defaults to zero-focus-steal `background_mode=true` when targeting a window by hwnd/window_title. Enforces 152-FZ PrivacyGuard.",
            "inputSchema": {
                "type": "object",
                "required": ["actions"],
                "properties": {
                    "hwnd": {
                        "type": "integer",
                        "description": "Target Win32 HWND."
                    },
                    "window_title": {
                        "type": "string",
                        "description": "Case-insensitive target window title substring."
                    },
                    "background_mode": {
                        "type": "boolean",
                        "description": "When true (default for targeted windows), injects PostMessageW/UIA events without moving the user's mouse or stealing focus. Set false for foreground SendInput execution."
                    },
                    "stop_on_error": {
                        "type": "boolean",
                        "default": true
                    },
                    "settle_after": {
                        "type": "boolean",
                        "default": true,
                        "description": "Wait briefly for visual frame settle after completing the batch."
                    },
                    "actions": {
                        "type": "array",
                        "minItems": 1,
                        "items": {
                            "type": "object",
                            "required": ["action"],
                            "properties": gui_action_props
                        }
                    }
                },
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": true
            }
        }),
        json!({
            "name": "windows_run_task",
            "description": "Delegate a complete natural-language Windows 10/11 desktop task to ru-skydive's autonomous multi-brain engine (#1 Open-Source Microsoft Windows Agent Arena 84.5% Mean). Automatically routes between <15ms local Tier 0, UIA/OCR fast path, and vision/System-2 planning. Defaults to `background_mode=true` (zero focus stealing on your active IDE/terminal).",
            "inputSchema": {
                "type": "object",
                "required": ["instruction"],
                "properties": {
                    "instruction": {
                        "type": "string",
                        "description": "Natural-language desktop task in English or Russian."
                    },
                    "target_window": {
                        "type": "string",
                        "description": "Optional window title substring to anchor the task."
                    },
                    "background_mode": {
                        "type": "boolean",
                        "default": true,
                        "description": "Isolate execution (hidden Win32 desktop / background events) so the user's mouse and active IDE focus are not stolen."
                    },
                    "mode": {
                        "type": "string",
                        "enum": ["auto", "fast", "complex"],
                        "default": "auto",
                        "description": "Optional routing override."
                    }
                },
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": true
            }
        }),
        json!({
            "name": "windows_clipboard",
            "description": "Read or write the Windows Unicode clipboard (full Cyrillic/CJK/UTF-16 support).",
            "inputSchema": {
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["get", "set"]
                    },
                    "text": {
                        "type": "string",
                        "description": "Unicode text to write when `action` is `set`."
                    }
                },
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "windows_status",
            "description": "Return ru-skydive-mcp version, active provider/model routing (API key strictly masked), offline PP-OCRv5 status, CUA sidecar status, primary monitor DPI geometry, and PrivacyGuard readiness.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        }),
    ])
}

pub fn run_stdio_server() -> io::Result<()> {
    win_native::enable_dpi_awareness();
    let server = McpServer::new();
    let stdin = io::stdin();
    let stdout = io::stdout();
    let reader = BufReader::new(stdin.lock());
    let writer = stdout.lock();
    let res = server.serve_stdio(reader, writer);
    server.shutdown();
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn mcp_handshake_and_tools_list_ndjson() {
        let server = McpServer::new();
        let input = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-03-26\",\"capabilities\":{},\"clientInfo\":{\"name\":\"test\",\"version\":\"1.0\"}}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/list\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"unknown/method\"}\n"
        );
        let mut out = Vec::new();
        server
            .serve_stdio(Cursor::new(input.as_bytes()), &mut out)
            .expect("serve_stdio should succeed");
        server.shutdown();

        let text = String::from_utf8(out).expect("utf8 output");
        let lines: Vec<&str> = text.lines().collect();
        // Notification must NOT produce a response -> exactly 4 lines for ids 1, 2, 3, 4
        assert_eq!(lines.len(), 4, "expected 4 responses, got: {text}");

        let r1: Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(r1["id"], 1);
        assert_eq!(r1["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(r1["result"]["serverInfo"]["name"], "ru-skydive-mcp");

        let r2: Value = serde_json::from_str(lines[1]).unwrap();
        assert_eq!(r2["id"], 2);
        assert!(r2["result"].is_object());

        let r3: Value = serde_json::from_str(lines[2]).unwrap();
        let tools = r3["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 6);
        let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"windows_list_windows"));
        assert!(names.contains(&"windows_inspect_screen"));
        assert!(names.contains(&"windows_gui_batch"));
        assert!(names.contains(&"windows_run_task"));
        assert!(names.contains(&"windows_clipboard"));
        assert!(names.contains(&"windows_status"));

        let r4: Value = serde_json::from_str(lines[3]).unwrap();
        assert_eq!(r4["id"], 4);
        assert_eq!(r4["error"]["code"], -32601);
    }

    #[test]
    fn mcp_content_length_framing_roundtrip() {
        let server = McpServer::new();
        let payload = "{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"ping\"}";
        let framed = format!("Content-Length: {}\r\n\r\n{}", payload.len(), payload);
        let mut out = Vec::new();
        server
            .serve_stdio(Cursor::new(framed.as_bytes()), &mut out)
            .expect("framed serve_stdio should succeed");
        server.shutdown();

        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("Content-Length: "));
        let body = text.split("\r\n\r\n").nth(1).unwrap();
        let resp: Value = serde_json::from_str(body).unwrap();
        assert_eq!(resp["id"], 7);
    }

    #[test]
    fn status_tool_never_leaks_raw_api_key() {
        assert_eq!(mask_secret(""), "");
        let fake_key = "sk-test-secret-1234567890abcdef";
        let masked = mask_secret(fake_key);
        assert!(!masked.contains("secret"));
        assert!(!masked.contains("1234567890"));
        assert!(masked.starts_with("sk-t...def"));

        let server = McpServer::new();
        let resp = server
            .handle_message(json!({
                "jsonrpc": "2.0",
                "id": 9,
                "method": "tools/call",
                "params": { "name": "windows_status", "arguments": {} }
            }))
            .unwrap();
        server.shutdown();
        assert_eq!(resp["result"]["isError"], false);
        let body = resp["result"]["content"][0]["text"].as_str().unwrap();
        let parsed: Value = serde_json::from_str(body).unwrap();
        assert_eq!(parsed["server"], "ru-skydive-mcp");
        assert!(parsed["api_key_hint"].is_string());
    }

    #[test]
    fn privacy_guard_blocks_bank_titles_in_mcp_server() {
        let server = McpServer::new();
        assert!(!server.guard.can_capture("СберБанк Онлайн — Chrome").allowed);
        assert!(!server.guard.can_capture("KeePassXC - Vault").allowed);
        assert!(server.guard.can_capture("Untitled - Notepad").allowed);
        server.shutdown();
    }
}
