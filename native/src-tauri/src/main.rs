#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use ru_skydive::{
    config, cua_sidecar, excel_turbo, mcp_server, oauth, ocr_local, privacy, router, stt_local,
    updater, voice, win_native, workflows,
};

use config::{
    discover_ollama_models, fetch_modelseed_credits, load_config, model_catalog_json,
    prewarm_gateway_tls, save_config, verify_api_key, AppConfig, OllamaDiscovery, VerifyResult,
};
use cua_sidecar::{CuaSidecarManager, CuaStatus};
use oauth::{
    normalize_intent, normalize_language, normalize_provider, run_modelseed_oauth_login_opts,
    OAuthLoginOptions, OAuthLoginOutcome, OAuthSessionController,
};
use ocr_local::{ocr_status, prewarm_ocr, OcrStatus};
use privacy::PrivacyGuard;
use router::{
    capture_speculative_snapshot, execute_command_pipeline, replay_saved_workflow, ChatTurn,
    ExecutionReport, OverlayHighlight, PreCaptureSnapshot,
};
use serde::Serialize;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use stt_local::{LocalSttManager, LocalSttStatus};
use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, State, WebviewUrl,
    WebviewWindowBuilder,
};
use updater::{check_for_updates, UpdateCheckResult};
use voice::{
    decode_wav_pcm16_to_mono_f32, default_mic_name, encode_mono_f32_to_wav_16k,
    record_voice_blocking, record_voice_blocking_with_live, test_microphone, LiveAudioState,
    MicTestResult,
};
use workflows::{delete_workflow, list_workflows, save_workflow, SavedWorkflow, WorkflowStep};

struct BusyGuard(Arc<AtomicBool>);
impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

struct AppState {
    config: Mutex<AppConfig>,
    cua: Arc<CuaSidecarManager>,
    stt: Arc<LocalSttManager>,
    busy: Arc<AtomicBool>,
    recording: Arc<AtomicBool>,
    voice_stop: Arc<AtomicBool>,
    abort: Arc<AtomicBool>,
    oauth_sessions: Arc<OAuthSessionController>,
    awaiting_user_reply: Arc<AtomicBool>,
    conversation: Mutex<Vec<ChatTurn>>,
    last_turn_at: Mutex<Option<Instant>>,
    external_window: Mutex<(isize, String)>,
    precapture: Mutex<Option<PreCaptureSnapshot>>,
    last_steps: Mutex<(String, String, Vec<WorkflowStep>)>,
}

#[derive(Debug, Clone, Serialize)]
struct BootstrapState {
    version: String,
    config: AppConfig,
    models: serde_json::Value,
    cua: CuaStatus,
    stt: LocalSttStatus,
    ocr: OcrStatus,
    mic_name: String,
    credits: Option<i64>,
    workflows: Vec<SavedWorkflow>,
    active_window: String,
    privacy_safe: bool,
    privacy_reason: String,
}

#[derive(Debug, Clone, Serialize)]
struct PrivacyEventPayload {
    window_title: String,
    safe: bool,
    reason_ru: String,
}

fn is_own_window_title(title: &str) -> bool {
    let low = title.to_ascii_lowercase();
    low.contains("ru-skydive")
        || low.contains("ru-open-skydive")
        || low.contains("skydive hud")
        || low.contains("skydive overlay")
        || low.contains("dev.modelseed.skydive")
}

fn snapshot_conversation(state: &AppState) -> (Vec<ChatTurn>, bool) {
    let expired = state
        .last_turn_at
        .lock()
        .ok()
        .and_then(|t| *t)
        .map(|inst| inst.elapsed() > Duration::from_secs(600))
        .unwrap_or(false);
    if expired {
        if let Ok(mut c) = state.conversation.lock() {
            c.clear();
        }
        state.awaiting_user_reply.store(false, Ordering::Relaxed);
    }
    let history = state
        .conversation
        .lock()
        .map(|c| c.clone())
        .unwrap_or_default();
    let awaiting = state.awaiting_user_reply.load(Ordering::Relaxed);
    (history, awaiting)
}

fn record_conversation_turn(state: &AppState, user_text: &str, rep: &ExecutionReport) {
    if rep.tier == "setup_required" || rep.tier == "quota_exceeded" || rep.tier == "error" {
        return;
    }
    if let Ok(mut conv) = state.conversation.lock() {
        let clean_user = user_text.trim();
        if !clean_user.is_empty() {
            conv.push(ChatTurn {
                role: "user".into(),
                content: clean_user.to_string(),
            });
        }
        let clean_ai = rep.reply_ru.trim();
        if !clean_ai.is_empty() {
            conv.push(ChatTurn {
                role: "assistant".into(),
                content: clean_ai.to_string(),
            });
        }
        if conv.len() > 20 {
            let drain = conv.len() - 20;
            conv.drain(0..drain);
        }
    }
    if let Ok(mut ts) = state.last_turn_at.lock() {
        *ts = Some(Instant::now());
    }
    state
        .awaiting_user_reply
        .store(rep.needs_user_reply, Ordering::Relaxed);
}

#[tauri::command]
fn clear_conversation(state: State<'_, Arc<AppState>>) {
    if let Ok(mut conv) = state.conversation.lock() {
        conv.clear();
    }
    if let Ok(mut ts) = state.last_turn_at.lock() {
        *ts = None;
    }
    state.awaiting_user_reply.store(false, Ordering::Relaxed);
}

#[tauri::command]
async fn refresh_credits(state: State<'_, Arc<AppState>>) -> Result<Option<i64>, String> {
    let cfg = state.config.lock().map(|c| c.clone()).unwrap_or_default();
    tokio::task::spawn_blocking(move || fetch_modelseed_credits(&cfg))
        .await
        .map_err(|e| e.to_string())
}

fn find_fallback_external_window() -> (isize, String) {
    let (fg_h, fg_t) = win_native::get_foreground_window();
    if fg_h != 0
        && !fg_t.is_empty()
        && !is_own_window_title(&fg_t)
        && fg_t != "Program Manager"
        && fg_t != "Windows Input Experience"
    {
        return (fg_h, fg_t);
    }
    for win in win_native::list_visible_windows(16) {
        if !is_own_window_title(&win.title)
            && win.title != "Program Manager"
            && win.title != "Windows Input Experience"
        {
            return (win.hwnd, win.title);
        }
    }
    (0, String::new())
}

#[tauri::command]
fn get_bootstrap_state(state: State<'_, Arc<AppState>>) -> BootstrapState {
    let cfg = state.config.lock().map(|c| c.clone()).unwrap_or_default();
    let guard = PrivacyGuard::new(&cfg.extra_blocked_windows, &cfg.extra_risky_keywords);
    let (_, ext_title) = state
        .external_window
        .lock()
        .map(|w| w.clone())
        .unwrap_or((0, String::new()));
    let verdict = guard.can_capture(&ext_title);
    let mic_name = default_mic_name(cfg.use_loopback_mic).unwrap_or_else(|| "Не найден".into());
    // First-Principles: NEVER block the main UI thread on startup network I/O!
    // Frontend loads credits asynchronously via `refresh_credits` (spawn_blocking).
    BootstrapState {
        version: env!("CARGO_PKG_VERSION").to_string(),
        config: cfg,
        models: model_catalog_json(),
        cua: state.cua.status(),
        stt: state.stt.status(),
        ocr: ocr_status(),
        mic_name,
        credits: None,
        workflows: list_workflows(),
        active_window: ext_title,
        privacy_safe: verdict.allowed,
        privacy_reason: verdict.reason_ru,
    }
}

#[tauri::command]
async fn install_local_voice(state: State<'_, Arc<AppState>>) -> Result<LocalSttStatus, String> {
    let stt = state.stt.clone();
    tokio::task::spawn_blocking(move || stt.install_local_voice())
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn save_settings(state: State<'_, Arc<AppState>>, mut next: AppConfig) -> Result<AppConfig, String> {
    if next.provider == "modelseed" {
        if let Some(norm) = config::normalize_modelseed_api_key(&next.api_key) {
            next.api_key = norm;
        }
    }
    save_config(&next)?;
    if let Ok(mut guard) = state.config.lock() {
        *guard = next.clone();
    }
    config::reset_modelseed_fallback_origin();
    let prewarm_cfg = next.clone();
    std::thread::spawn(move || prewarm_gateway_tls(&prewarm_cfg));
    Ok(next)
}

#[tauri::command]
async fn verify_connection(
    state: State<'_, Arc<AppState>>,
    candidate: Option<AppConfig>,
) -> Result<VerifyResult, String> {
    let cfg = candidate.unwrap_or_else(|| state.config.lock().map(|c| c.clone()).unwrap_or_default());
    tokio::task::spawn_blocking(move || verify_api_key(&cfg))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn discover_ollama(url: String) -> Result<OllamaDiscovery, String> {
    tokio::task::spawn_blocking(move || discover_ollama_models(&url))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn check_updates() -> Result<UpdateCheckResult, String> {
    tokio::task::spawn_blocking(|| check_for_updates(env!("CARGO_PKG_VERSION")))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn start_oauth_login(
    state: State<'_, Arc<AppState>>,
    provider: Option<String>,
    intent: Option<String>,
    language: Option<String>,
) -> Result<OAuthLoginOutcome, String> {
    let opts = OAuthLoginOptions {
        provider: normalize_provider(provider.as_deref()).to_string(),
        intent: normalize_intent(intent.as_deref()).to_string(),
        language: normalize_language(language.as_deref()).to_string(),
    };
    let (attempt_id, cancel) = state.oauth_sessions.begin_attempt();
    let outcome =
        tokio::task::spawn_blocking(move || run_modelseed_oauth_login_opts(opts, cancel))
            .await
            .map_err(|e| e.to_string())?;
    let still_current = state.oauth_sessions.is_current(attempt_id);
    state.oauth_sessions.finish_attempt(attempt_id);
    if outcome.ok && still_current {
        if let Some(norm_key) = config::normalize_modelseed_api_key(&outcome.api_key) {
            if let Ok(mut cfg) = state.config.lock() {
                cfg.provider = "modelseed".into();
                cfg.api_key = norm_key;
                if !outcome.account_label.is_empty() {
                    cfg.account_label = outcome.account_label.clone();
                }
                let _ = save_config(&cfg);
            }
        }
    }
    Ok(outcome)
}

#[tauri::command]
fn cancel_oauth_login(state: State<'_, Arc<AppState>>) {
    state.oauth_sessions.cancel_active();
}

#[tauri::command]
async fn test_mic(
    state: State<'_, Arc<AppState>>,
    use_loopback: Option<bool>,
) -> Result<MicTestResult, String> {
    let prefer_lb = use_loopback.unwrap_or_else(|| {
        state
            .config
            .lock()
            .map(|c| c.use_loopback_mic)
            .unwrap_or(false)
    });
    tokio::task::spawn_blocking(move || test_microphone(prefer_lb))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn toggle_backend(state: State<'_, Arc<AppState>>) -> Result<String, String> {
    let mut cfg = state.config.lock().map_err(|_| "lock".to_string())?;
    let next = match cfg.backend.as_str() {
        "cua" => "win32",
        "win32" => "auto",
        _ => "cua",
    };
    cfg.backend = next.to_string();
    save_config(&cfg)?;
    Ok(cfg.backend.clone())
}

#[tauri::command]
fn toggle_background_mode(state: State<'_, Arc<AppState>>) -> Result<bool, String> {
    let mut cfg = state.config.lock().map_err(|_| "lock".to_string())?;
    cfg.background_mode = !cfg.background_mode;
    save_config(&cfg)?;
    Ok(cfg.background_mode)
}

#[tauri::command]
fn toggle_dictation_mode(state: State<'_, Arc<AppState>>) -> Result<bool, String> {
    let mut cfg = state.config.lock().map_err(|_| "lock".to_string())?;
    cfg.dictation_mode = !cfg.dictation_mode;
    save_config(&cfg)?;
    Ok(cfg.dictation_mode)
}

#[derive(Debug, Clone, Serialize)]
struct McpSetupInfo {
    version: String,
    binary_path: String,
    binary_found: bool,
    tools_total: usize,
    free_local_tools: usize,
    claude_code_cmd: String,
    cursor_json: String,
    antigravity_json: String,
}

#[derive(Debug, Clone, Serialize)]
struct McpSelfTestResult {
    ok: bool,
    source: String,
    server_version: String,
    tools_count: usize,
    tool_names: Vec<String>,
    message_ru: String,
}

fn detect_mcp_binary_path() -> (String, bool) {
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("ru-skydive-mcp.exe"));
            candidates.push(dir.join("ru-skydive-mcp-x86_64-pc-windows-msvc.exe"));
            candidates.push(dir.join("binaries").join("ru-skydive-mcp-x86_64-pc-windows-msvc.exe"));
            if let Some(parent) = dir.parent() {
                candidates.push(parent.join("release").join("ru-skydive-mcp.exe"));
                candidates.push(parent.join("binaries").join("ru-skydive-mcp-x86_64-pc-windows-msvc.exe"));
            }
        }
    }
    if let Some(local_data) = dirs::data_local_dir() {
        candidates.push(local_data.join("ru-skydive").join("ru-skydive-mcp.exe"));
    }
    for cand in candidates {
        if cand.is_file() {
            let clean = cand.to_string_lossy().to_string();
            return (clean, true);
        }
    }
    let fallback = dirs::data_local_dir()
        .map(|d| d.join("ru-skydive").join("ru-skydive-mcp.exe"))
        .unwrap_or_else(|| std::path::PathBuf::from("C:\\Tools\\ru-skydive\\ru-skydive-mcp.exe"));
    (fallback.to_string_lossy().to_string(), false)
}

#[tauri::command]
fn get_mcp_setup_info() -> McpSetupInfo {
    let (binary_path, binary_found) = detect_mcp_binary_path();
    let escaped = binary_path.replace('\\', "\\\\");
    let claude_code_cmd = format!("claude mcp add ru-skydive -- \"{binary_path}\"");
    let cursor_json = format!(
        "{{\n  \"mcpServers\": {{\n    \"ru-skydive\": {{\n      \"command\": \"{escaped}\"\n    }}\n  }}\n}}"
    );
    let antigravity_json = format!(
        "{{\n  \"mcpServers\": {{\n    \"ru-skydive\": {{\n      \"command\": \"{escaped}\",\n      \"args\": []\n    }}\n  }}\n}}"
    );
    McpSetupInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        binary_path,
        binary_found,
        tools_total: 6,
        free_local_tools: 5,
        claude_code_cmd,
        cursor_json,
        antigravity_json,
    }
}

#[tauri::command]
async fn test_mcp_server() -> Result<McpSelfTestResult, String> {
    tokio::task::spawn_blocking(|| {
        let req_payload = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-03-26\",\"capabilities\":{},\"clientInfo\":{\"name\":\"ru-skydive-hud\",\"version\":\"1.2.0\"}}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\",\"params\":{}}\n"
        );
        let (bin_path, found) = detect_mcp_binary_path();
        let (raw_output, source) = if found {
            use std::process::{Command, Stdio};
            #[cfg(windows)]
            use std::os::windows::process::CommandExt;
            let mut cmd = Command::new(&bin_path);
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            #[cfg(windows)]
            cmd.creation_flags(0x08000000);
            match cmd.spawn() {
                Ok(mut child) => {
                    if let Some(mut stdin) = child.stdin.take() {
                        let _ = stdin.write_all(req_payload.as_bytes());
                        let _ = stdin.flush();
                    }
                    match child.wait_with_output() {
                        Ok(out) => (String::from_utf8_lossy(&out.stdout).to_string(), format!("бинарник {}", bin_path)),
                        Err(e) => return McpSelfTestResult {
                            ok: false,
                            source: bin_path,
                            server_version: String::new(),
                            tools_count: 0,
                            tool_names: Vec::new(),
                            message_ru: format!("Ошибка запуска ru-skydive-mcp.exe: {e}"),
                        },
                    }
                }
                Err(e) => return McpSelfTestResult {
                    ok: false,
                    source: bin_path,
                    server_version: String::new(),
                    tools_count: 0,
                    tool_names: Vec::new(),
                    message_ru: format!("Не удалось запустить ru-skydive-mcp.exe: {e}"),
                },
            }
        } else {
            let srv = mcp_server::McpServer::new();
            let mut out = Vec::new();
            let res = srv.serve_stdio(std::io::Cursor::new(req_payload.as_bytes()), &mut out);
            srv.shutdown();
            if let Err(e) = res {
                return McpSelfTestResult {
                    ok: false,
                    source: "встроенный движок".into(),
                    server_version: String::new(),
                    tools_count: 0,
                    tool_names: Vec::new(),
                    message_ru: format!("Ошибка MCP самопроверки: {e}"),
                };
            }
            (String::from_utf8_lossy(&out).to_string(), "встроенный движок MCP".into())
        };

        let mut server_version = env!("CARGO_PKG_VERSION").to_string();
        let mut tool_names: Vec<String> = Vec::new();
        for line in raw_output.lines() {
            let trimmed = line.trim();
            if !trimmed.starts_with('{') {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
                if let Some(v) = val.pointer("/result/serverInfo/version").and_then(|x| x.as_str()) {
                    server_version = v.to_string();
                }
                if let Some(arr) = val.pointer("/result/tools").and_then(|x| x.as_array()) {
                    for item in arr {
                        if let Some(name) = item.get("name").and_then(|n| n.as_str()) {
                            tool_names.push(name.to_string());
                        }
                    }
                }
            }
        }
        let ok = !tool_names.is_empty();
        let message_ru = if ok {
            format!(
                "✓ MCP v{server_version} готов: {} инструментов ({}, 5 локально за 0 ₽) · {}",
                tool_names.len(),
                tool_names.join(", "),
                source
            )
        } else {
            format!("MCP-сервер ответил без списка инструментов ({source}).")
        };
        McpSelfTestResult {
            ok,
            source,
            server_version,
            tools_count: tool_names.len(),
            tool_names,
            message_ru,
        }
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn run_privacy_shield_test(state: State<'_, Arc<AppState>>) -> ExecutionReport {
    let t0 = Instant::now();
    let cfg = state.config.lock().map(|c| c.clone()).unwrap_or_default();
    let guard = PrivacyGuard::new(&cfg.extra_blocked_windows, &cfg.extra_risky_keywords);
    let diag = guard.run_diagnostic_self_test();
    let mut lines = Vec::new();
    lines.push(format!(
        "🛡 Самопроверка 152-ФЗ PrivacyGuard (0 ₽ · 0 байт отправлено в сеть): активны {} правил окон и {} правил критических действий.",
        diag.blocked_window_rules_count, diag.risky_keywords_count
    ));
    for s in &diag.samples {
        let icon = if s.blocked_or_confirmed { "✓" } else { "✕" };
        lines.push(format!("{icon} {} → {}", s.label, s.rule));
    }
    ExecutionReport {
        ok: diag.all_checks_passed,
        tier: "privacy_test_0rub".into(),
        transcript: "Тест 152-ФЗ щита (Сбер / Т-Банк / 1С)".into(),
        reply_ru: lines.join("\n"),
        needs_user_reply: false,
        capture_ms: 0,
        ttft_ms: 0,
        llm_ms: 0,
        exec_ms: t0.elapsed().as_millis() as u64,
        total_ms: t0.elapsed().as_millis() as u64,
        active_window: "Локальная диагностика".into(),
        steps_count: diag.samples.len(),
        recorded_steps: Vec::new(),
        artifacts: Vec::new(),
        trace: vec!["privacy_152fz_local_self_test: 0 bytes sent".into()],
    }
}

#[tauri::command]
fn set_hud_size(app: AppHandle, width: u32, height: u32) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("main") {
        let mon = win_native::get_primary_monitor();
        let scale = win.scale_factor().unwrap_or(1.0);
        let phys_w = ((width as f64) * scale).round() as u32;
        let phys_h = ((height as f64) * scale).round() as u32;
        let cur_pos = win.outer_position().ok();
        let cur_size = win.outer_size().ok();
        let _ = win.set_size(PhysicalSize::new(phys_w, phys_h));
        if let (Some(pos), Some(sz)) = (cur_pos, cur_size) {
            let bottom = pos.y + sz.height as i32;
            let center_x = pos.x + (sz.width as i32 / 2);
            let new_y =
                (bottom - phys_h as i32).clamp(24, (mon.height - phys_h as i32 - 44).max(24));
            let new_x = (center_x - (phys_w as i32 / 2))
                .clamp(12, (mon.width - phys_w as i32 - 12).max(12));
            let _ = win.set_position(PhysicalPosition::new(new_x, new_y));
        }
    }
    Ok(())
}

#[tauri::command]
fn demo_overlay_highlight(app: AppHandle) -> Result<(), String> {
    let mon = win_native::get_primary_monitor();
    emit_overlay_highlight(
        &app,
        OverlayHighlight {
            x: mon.left + mon.width / 2,
            y: mon.top + (mon.height as f64 * 0.42).round() as i32,
            w: 220,
            h: 64,
            label: "ru-skydive · Цель найдена".into(),
            color: "#34d399".into(),
            duration_ms: 2400,
        },
    );
    Ok(())
}

#[tauri::command]
fn abort_execution(state: State<'_, Arc<AppState>>) {
    state.abort.store(true, Ordering::Relaxed);
    state.voice_stop.store(true, Ordering::Relaxed);
}

fn spawn_speculative_precapture(state: Arc<AppState>) {
    let cfg = state.config.lock().map(|c| c.clone()).unwrap_or_default();
    let (ext_hwnd, ext_title) = state
        .external_window
        .lock()
        .map(|w| w.clone())
        .unwrap_or((0, String::new()));
    let guard = PrivacyGuard::new(&cfg.extra_blocked_windows, &cfg.extra_risky_keywords);
    std::thread::spawn(move || {
        // Capture UIA + active-window JPEG asynchronously while user is speaking (0ms perceived capture!)
        let snap = capture_speculative_snapshot(
            ext_hwnd,
            &ext_title,
            &guard,
            true,
            cfg.background_mode,
        );
        if let Ok(mut slot) = state.precapture.lock() {
            *slot = Some(snap);
        }
    });
}

fn ensure_overlay_window(app: &AppHandle) -> Option<tauri::WebviewWindow> {
    if let Some(ov) = app.get_webview_window("overlay") {
        return Some(ov);
    }
    let mon = win_native::get_primary_monitor();
    let mut builder = WebviewWindowBuilder::new(app, "overlay", WebviewUrl::App("overlay.html".into()))
        .title("ru-skydive Overlay")
        .inner_size(mon.width as f64, mon.height as f64)
        .position(mon.left as f64, mon.top as f64)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .visible(false)
        .focused(false);
    #[cfg(windows)]
    {
        builder = builder.data_directory(config::app_data_dir().join("webview-overlay"));
    }
    if let Ok(ov) = builder.build() {
        let _ = ov.set_ignore_cursor_events(true);
        #[cfg(windows)]
        if let Ok(hwnd) = ov.hwnd() {
            win_native::apply_exclude_from_capture(hwnd.0 as isize);
        }
        return Some(ov);
    }
    None
}

fn emit_overlay_highlight(app: &AppHandle, hl: OverlayHighlight) {
    if let Some(ov) = ensure_overlay_window(app) {
        let mon = win_native::get_monitor_for_point(hl.x, hl.y);
        let _ = ov.set_size(PhysicalSize::new(mon.width as u32, mon.height as u32));
        let _ = ov.set_position(PhysicalPosition::new(mon.left, mon.top));
        let _ = ov.set_ignore_cursor_events(true);
        let _ = ov.show();
        let mut local_hl = hl.clone();
        local_hl.x = hl.x - mon.left;
        local_hl.y = hl.y - mon.top;
        // Brief pause on first lazy creation so overlay.html event listener is ready
        let app_emit = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            let _ = app_emit.emit_to("overlay", "skydive://highlight", local_hl);
        });
        let app_clone = app.clone();
        let dur = hl.duration_ms.clamp(400, 6000);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(dur + 240));
            if let Some(w) = app_clone.get_webview_window("overlay") {
                let _ = w.hide();
            }
        });
    }
}

#[tauri::command]
async fn run_text_command(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    command: String,
    forced_mode: Option<String>,
) -> Result<ExecutionReport, String> {
    if state.busy.swap(true, Ordering::SeqCst) {
        return Err("Агент уже выполняет команду — нажмите Стоп или Esc.".into());
    }
    state.abort.store(false, Ordering::Relaxed);
    let st = state.inner().clone();
    let app_clone = app.clone();

    let report = tokio::task::spawn_blocking(move || {
        let _busy_guard = BusyGuard(st.busy.clone());
        let cfg = st.config.lock().map(|c| c.clone()).unwrap_or_default();
        let guard = PrivacyGuard::new(&cfg.extra_blocked_windows, &cfg.extra_risky_keywords);
        let (ext_hwnd, ext_title) = st
            .external_window
            .lock()
            .map(|w| w.clone())
            .unwrap_or((0, String::new()));
        let snap = st.precapture.lock().ok().and_then(|mut s| s.take());
        let (chat_hist, awaiting_reply) = snapshot_conversation(&st);
        let app_hide = app_clone.clone();
        let app_show = app_clone.clone();
        let app_ov = app_clone.clone();
        let app_stage = app_clone.clone();
        let app_delta = app_clone.clone();

        let rep = execute_command_pipeline(
            &cfg,
            &guard,
            &st.cua,
            &st.stt,
            Some(&command),
            None,
            forced_mode.as_deref(),
            &chat_hist,
            awaiting_reply,
            snap,
            ext_hwnd,
            &ext_title,
            st.abort.clone(),
            move || {
                if let Some(w) = app_hide.get_webview_window("main") {
                    let _ = w.hide();
                }
            },
            move || {
                if let Some(w) = app_show.get_webview_window("main") {
                    let _ = w.show();
                }
            },
            move |hl| emit_overlay_highlight(&app_ov, hl),
            move |stage| {
                let _ = app_stage.emit("skydive://stage", stage);
            },
            move |delta| {
                let _ = app_delta.emit("skydive://stream-delta", delta);
            },
        );
        record_conversation_turn(&st, &command, &rep);
        if !rep.recorded_steps.is_empty() {
            if let Ok(mut last) = st.last_steps.lock() {
                *last = (command.clone(), rep.active_window.clone(), rep.recorded_steps.clone());
            }
        }
        rep
    })
    .await
    .map_err(|e| e.to_string())?;

    Ok(report)
}

fn trigger_offline_dictation_internal(
    app: AppHandle,
    state: Arc<AppState>,
    use_vad: bool,
) {
    if state.recording.load(Ordering::SeqCst) {
        state.voice_stop.store(true, Ordering::Relaxed);
        return;
    }
    if state.busy.swap(true, Ordering::SeqCst) {
        return;
    }

    // Keyless 0 RUB Offline Dictation works 100% locally via whisper.cpp — never requires an API key!
    if !state.stt.status().ready {
        state.busy.store(false, Ordering::SeqCst);
        let _ = app.emit(
            "skydive://result",
            ExecutionReport {
                ok: false,
                tier: "stt_install_required".into(),
                transcript: "Офлайн-диктовка (0 ₽)".into(),
                reply_ru: "Для бесплатной офлайн-диктовки (0 ₽, без API-ключа и VPN) нужно один раз установить локальный движок whisper.cpp + русскую модель (57 МБ). Нажмите кнопку ниже — установка займёт 10–15 секунд.".into(),
                needs_user_reply: false,
                capture_ms: 0,
                ttft_ms: 0,
                llm_ms: 0,
                exec_ms: 0,
                total_ms: 0,
                active_window: String::new(),
                steps_count: 0,
                recorded_steps: Vec::new(),
                artifacts: Vec::new(),
                trace: vec!["dictation_0rub: whisper.cpp not installed yet".into()],
            },
        );
        return;
    }

    state.recording.store(true, Ordering::SeqCst);
    state.voice_stop.store(false, Ordering::Relaxed);
    state.abort.store(false, Ordering::Relaxed);

    let prefer_lb = state
        .config
        .lock()
        .map(|c| c.use_loopback_mic)
        .unwrap_or(false);

    let _ = app.emit(
        "skydive://voice-state",
        serde_json::json!({ "state": "listening", "mode": "dictation" }),
    );

    std::thread::spawn(move || {
        let _busy_guard = BusyGuard(state.busy.clone());
        let total_t0 = Instant::now();
        let live_audio = Arc::new(LiveAudioState::new());
        let rec_done = Arc::new(AtomicBool::new(false));
        let worker_busy = Arc::new(AtomicBool::new(false));
        let latest_partial: Arc<Mutex<Option<(usize, String, u64)>>> = Arc::new(Mutex::new(None));

        let live_sub = live_audio.clone();
        let done_sub = rec_done.clone();
        let busy_sub = worker_busy.clone();
        let abort_sub = state.abort.clone();
        let stt_sub = state.stt.clone();
        let partial_slot = latest_partial.clone();
        let app_sub = app.clone();
        std::thread::spawn(move || {
            let mut last_decoded_samples = 0usize;
            while !done_sub.load(Ordering::Acquire) && !abort_sub.load(Ordering::Relaxed) {
                if live_sub.speech_started.load(Ordering::Acquire) {
                    let rate = live_sub.sample_rate.load(Ordering::Acquire) as usize;
                    let min_delta = (rate * 50) / 100;
                    let cur_len = live_sub.samples.lock().map(|s| s.len()).unwrap_or(0);
                    if rate > 0 && cur_len >= (rate * 65) / 100 && cur_len.saturating_sub(last_decoded_samples) >= min_delta {
                        if let Some((snap_len, wav)) = live_sub.snapshot_tail_wav(14.0) {
                            busy_sub.store(true, Ordering::Release);
                            let res = stt_sub.transcribe_wav_dictation_ru(&wav);
                            busy_sub.store(false, Ordering::Release);
                            last_decoded_samples = snap_len;
                            if let Ok((txt, ms)) = res {
                                if !txt.trim().is_empty() {
                                    if let Ok(mut slot) = partial_slot.lock() {
                                        *slot = Some((snap_len, txt.clone(), ms));
                                    }
                                    let _ = app_sub.emit(
                                        "skydive://voice-partial",
                                        serde_json::json!({
                                            "text": txt,
                                            "is_final": false,
                                            "stt_ms": ms,
                                        }),
                                    );
                                }
                            }
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });

        let app_lvl = app.clone();
        let rec = record_voice_blocking_with_live(
            state.voice_stop.clone(),
            state.abort.clone(),
            use_vad,
            prefer_lb,
            Duration::from_secs(24),
            Some(live_audio.clone()),
            move |level| {
                let _ = app_lvl.emit("skydive://audio-level", level);
            },
        );
        rec_done.store(true, Ordering::Release);
        state.recording.store(false, Ordering::SeqCst);
        let _ = app.emit("skydive://audio-level", 0.0f32);

        let recorded = match rec {
            Ok(r) => r,
            Err(err) => {
                let _ = app.emit("skydive://voice-state", serde_json::json!({ "state": "idle" }));
                let _ = app.emit(
                    "skydive://result",
                    ExecutionReport {
                        ok: false,
                        tier: "dictation_0rub".into(),
                        transcript: String::new(),
                        reply_ru: err,
                        needs_user_reply: false,
                        capture_ms: 0, ttft_ms: 0, llm_ms: 0, exec_ms: 0, total_ms: 0,
                        active_window: String::new(),
                        steps_count: 0,
                        recorded_steps: Vec::new(),
                        artifacts: Vec::new(),
                        trace: Vec::new(),
                    },
                );
                return;
            }
        };

        let _ = app.emit(
            "skydive://voice-state",
            serde_json::json!({ "state": "thinking", "duration_ms": recorded.duration_ms }),
        );

        let wait_t0 = Instant::now();
        while worker_busy.load(Ordering::Acquire) && wait_t0.elapsed() < Duration::from_millis(380) {
            std::thread::sleep(Duration::from_millis(16));
        }

        let mut reused_partial: Option<(String, u64)> = None;
        if let Ok(slot) = latest_partial.lock() {
            if let Some((p_samples, ref p_text, p_ms)) = *slot {
                let (tail_ms, tail_rms, _) = live_audio.tail_stats_since(p_samples);
                let quiet_thresh = if prefer_lb { 0.00045f32 } else { 0.020f32 };
                if !p_text.trim().is_empty()
                    && (tail_ms <= 300 || (tail_ms <= 700 && tail_rms < quiet_thresh))
                {
                    reused_partial = Some((p_text.clone(), p_ms));
                }
            }
        }

        let (final_text, stt_ms) = match reused_partial {
            Some(pair) => pair,
            None => match state.stt.transcribe_wav_dictation_ru(&recorded.wav_bytes) {
                Ok(pair) => pair,
                Err(e) => {
                    let _ = app.emit("skydive://voice-state", serde_json::json!({ "state": "idle" }));
                    let _ = app.emit(
                        "skydive://result",
                        ExecutionReport {
                            ok: false,
                            tier: "dictation_0rub".into(),
                            transcript: String::new(),
                            reply_ru: e,
                            needs_user_reply: false,
                            capture_ms: 0, ttft_ms: 0, llm_ms: 0, exec_ms: 0,
                            total_ms: total_t0.elapsed().as_millis() as u64,
                            active_window: String::new(),
                            steps_count: 0,
                            recorded_steps: Vec::new(),
                            artifacts: Vec::new(),
                            trace: Vec::new(),
                        },
                    );
                    return;
                }
            },
        };

        let _ = app.emit(
            "skydive://voice-partial",
            serde_json::json!({ "text": &final_text, "is_final": true, "stt_ms": stt_ms }),
        );

        let (ext_hwnd, ext_title) = state
            .external_window
            .lock()
            .map(|w| w.clone())
            .unwrap_or((0, String::new()));

        let exec_t0 = Instant::now();
        let (ok, reply_ru, target_title) = if ext_hwnd != 0 && !is_own_window_title(&ext_title) {
            win_native::restore_foreground_window(ext_hwnd);
            std::thread::sleep(Duration::from_millis(55));
            match win_native::type_russian_text(&final_text) {
                Ok(chars) => (
                    true,
                    format!(
                        "✓ Введено офлайн (0 ₽ · {stt_ms} мс · {chars} симв.) в «{}»:\n\n{}",
                        if ext_title.is_empty() { "активное окно" } else { ext_title.as_str() },
                        final_text
                    ),
                    ext_title,
                ),
                Err(e) => {
                    let _ = win_native::set_clipboard_text(&final_text);
                    (
                        true,
                        format!(
                            "✓ Текст распознан офлайн (0 ₽ · {stt_ms} мс) и скопирован в буфер (Ctrl+V), прямой ввод не прошёл ({e}):\n\n{final_text}"
                        ),
                        ext_title,
                    )
                }
            }
        } else {
            let _ = win_native::set_clipboard_text(&final_text);
            (
                true,
                format!(
                    "✓ Текст распознан офлайн (0 ₽ · {stt_ms} мс) и скопирован в буфер обмена (нажмите Ctrl+V в нужном окне):\n\n{final_text}"
                ),
                "Буфер обмена".into(),
            )
        };

        let _ = app.emit("skydive://voice-state", serde_json::json!({ "state": "idle" }));
        let _ = app.emit(
            "skydive://result",
            ExecutionReport {
                ok,
                tier: "dictation_0rub".into(),
                transcript: final_text,
                reply_ru,
                needs_user_reply: false,
                capture_ms: stt_ms,
                ttft_ms: 0,
                llm_ms: 0,
                exec_ms: exec_t0.elapsed().as_millis() as u64,
                total_ms: total_t0.elapsed().as_millis() as u64,
                active_window: target_title,
                steps_count: 1,
                recorded_steps: Vec::new(),
                artifacts: Vec::new(),
                trace: vec![format!("dictation_0rub: local whisper.cpp ({stt_ms}ms, 0 cloud bytes)")],
            },
        );
    });
}

#[tauri::command]
fn start_offline_dictation(app: AppHandle, state: State<'_, Arc<AppState>>) {
    trigger_offline_dictation_internal(app, state.inner().clone(), true);
}

fn trigger_voice_capture_internal(
    app: AppHandle,
    state: Arc<AppState>,
    use_vad: bool,
    forced_mode: Option<String>,
) {
    let dictation_on = state
        .config
        .lock()
        .map(|c| c.dictation_mode)
        .unwrap_or(false);
    if dictation_on && forced_mode.is_none() {
        trigger_offline_dictation_internal(app, state, use_vad);
        return;
    }
    if state.recording.load(Ordering::SeqCst) {
        state.voice_stop.store(true, Ordering::Relaxed);
        return;
    }
    if state.busy.swap(true, Ordering::SeqCst) {
        return;
    }
    state.recording.store(true, Ordering::SeqCst);
    state.voice_stop.store(false, Ordering::Relaxed);
    state.abort.store(false, Ordering::Relaxed);

    // Speculative Pre-Capture starts AT MILLISECOND 0 while the user is speaking!
    spawn_speculative_precapture(state.clone());

    let prefer_lb = state
        .config
        .lock()
        .map(|c| c.use_loopback_mic)
        .unwrap_or(false);

    let _ = app.emit(
        "skydive://voice-state",
        serde_json::json!({ "state": "listening", "mode": if use_vad { "vad" } else { "ptt" } }),
    );

    std::thread::spawn(move || {
        let _busy_guard = BusyGuard(state.busy.clone());
        // Local Sliding-Window Live Russian Subtitles (`whisper.cpp`, 0 cloud tokens!)
        let live_audio = Arc::new(LiveAudioState::new());
        let rec_done = Arc::new(AtomicBool::new(false));
        let worker_busy = Arc::new(AtomicBool::new(false));
        let latest_partial: Arc<Mutex<Option<(usize, String, u64)>>> = Arc::new(Mutex::new(None));

        if state.stt.status().ready {
            let live_sub = live_audio.clone();
            let done_sub = rec_done.clone();
            let busy_sub = worker_busy.clone();
            let abort_sub = state.abort.clone();
            let stt_sub = state.stt.clone();
            let partial_slot = latest_partial.clone();
            let app_sub = app.clone();
            std::thread::spawn(move || {
                let mut last_decoded_samples = 0usize;
                while !done_sub.load(Ordering::Acquire) && !abort_sub.load(Ordering::Relaxed) {
                    if live_sub.speech_started.load(Ordering::Acquire) {
                        let rate = live_sub.sample_rate.load(Ordering::Acquire) as usize;
                        let min_delta = (rate * 45) / 100; // fire next partial immediately once >=0.45s fresh audio arrives!
                        let cur_len = live_sub.samples.lock().map(|s| s.len()).unwrap_or(0);
                        if rate > 0 && cur_len >= (rate * 60) / 100 && cur_len.saturating_sub(last_decoded_samples) >= min_delta {
                            if let Some((snap_len, wav)) = live_sub.snapshot_tail_wav(12.0) {
                                busy_sub.store(true, Ordering::Release);
                                let res = stt_sub.transcribe_wav_ru_with_prompt(&wav, None);
                                busy_sub.store(false, Ordering::Release);
                                last_decoded_samples = snap_len;
                                if let Ok((txt, ms)) = res {
                                    if !txt.trim().is_empty() {
                                        if let Ok(mut slot) = partial_slot.lock() {
                                            *slot = Some((snap_len, txt.clone(), ms));
                                        }
                                        let _ = app_sub.emit(
                                            "skydive://voice-partial",
                                            serde_json::json!({
                                                "text": txt,
                                                "is_final": false,
                                                "stt_ms": ms,
                                            }),
                                        );
                                    }
                                }
                            }
                        }
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            });
        }

        let app_lvl = app.clone();
        let rec = record_voice_blocking_with_live(
            state.voice_stop.clone(),
            state.abort.clone(),
            use_vad,
            prefer_lb,
            Duration::from_secs(16),
            Some(live_audio.clone()),
            move |level| {
                let _ = app_lvl.emit("skydive://audio-level", level);
            },
        );
        rec_done.store(true, Ordering::Release);
        state.recording.store(false, Ordering::SeqCst);
        let _ = app.emit("skydive://audio-level", 0.0f32);

        let recorded = match rec {
            Ok(r) => r,
            Err(err) => {
                state.busy.store(false, Ordering::SeqCst);
                let _ = app.emit("skydive://voice-state", serde_json::json!({ "state": "idle" }));
                let _ = app.emit(
                    "skydive://result",
                    ExecutionReport {
                        ok: false,
                        tier: "voice".into(),
                        transcript: String::new(),
                        reply_ru: err,
                        needs_user_reply: false,
                        capture_ms: 0, ttft_ms: 0, llm_ms: 0, exec_ms: 0, total_ms: 0,
                        active_window: String::new(),
                        steps_count: 0,
                        recorded_steps: Vec::new(),
                        artifacts: Vec::new(),
                        trace: Vec::new(),
                    },
                );
                return;
            }
        };

        // Wait up to 380ms if an in-flight partial decode is about to land so we reuse it at ~0ms extra STT!
        let wait_t0 = Instant::now();
        while worker_busy.load(Ordering::Acquire) && wait_t0.elapsed() < Duration::from_millis(380) {
            std::thread::sleep(Duration::from_millis(16));
        }

        let commit_t0 = Instant::now();
        let mut reused_partial_text: Option<String> = None;
        if let Ok(slot) = latest_partial.lock() {
            if let Some((p_samples, ref p_text, _p_ms)) = *slot {
                let (tail_ms, tail_rms, _total) = live_audio.tail_stats_since(p_samples);
                let quiet_thresh = if prefer_lb { 0.00045f32 } else { 0.020f32 };
                if !p_text.trim().is_empty()
                    && (tail_ms <= 300 || (tail_ms <= 700 && tail_rms < quiet_thresh))
                {
                    reused_partial_text = Some(p_text.clone());
                }
            }
        }
        if let Some(ref txt) = reused_partial_text {
            let _ = app.emit(
                "skydive://voice-partial",
                serde_json::json!({
                    "text": txt,
                    "is_final": true,
                    "reused_partial": true,
                    "commit_ms": commit_t0.elapsed().as_millis() as u64,
                }),
            );
        }

        let _ = app.emit(
            "skydive://voice-state",
            serde_json::json!({ "state": "thinking", "duration_ms": recorded.duration_ms }),
        );

        let cfg = state.config.lock().map(|c| c.clone()).unwrap_or_default();
        let guard = PrivacyGuard::new(&cfg.extra_blocked_windows, &cfg.extra_risky_keywords);
        let (ext_hwnd, ext_title) = state
            .external_window
            .lock()
            .map(|w| w.clone())
            .unwrap_or((0, String::new()));
        let snap = state.precapture.lock().ok().and_then(|mut s| s.take());
        let (chat_hist, awaiting_reply) = snapshot_conversation(&state);

        let app_hide = app.clone();
        let app_show = app.clone();
        let app_ov = app.clone();
        let app_stage = app.clone();
        let app_delta = app.clone();
        let mut report = execute_command_pipeline(
            &cfg,
            &guard,
            &state.cua,
            &state.stt,
            reused_partial_text.as_deref(),
            if reused_partial_text.is_some() {
                None
            } else {
                Some(&recorded.wav_bytes)
            },
            forced_mode.as_deref(),
            &chat_hist,
            awaiting_reply,
            snap,
            ext_hwnd,
            &ext_title,
            state.abort.clone(),
            move || {
                if let Some(w) = app_hide.get_webview_window("main") {
                    let _ = w.hide();
                }
            },
            move || {
                if let Some(w) = app_show.get_webview_window("main") {
                    let _ = w.show();
                }
            },
            move |hl| emit_overlay_highlight(&app_ov, hl),
            move |stage| {
                let _ = app_stage.emit("skydive://stage", stage);
            },
            move |delta| {
                let _ = app_delta.emit("skydive://stream-delta", delta);
            },
        );
        if reused_partial_text.is_some() {
            if report.tier == "local_0tok" {
                report.tier = "voice_local_0tok".into();
            }
            report.trace.insert(0, "whisper_live_subtitle: reused_partial (0ms extra STT)".into());
        } else if !report.transcript.is_empty() {
            let _ = app.emit(
                "skydive://voice-partial",
                serde_json::json!({
                    "text": report.transcript,
                    "is_final": true,
                    "reused_partial": false,
                }),
            );
        }
        record_conversation_turn(&state, &report.transcript, &report);
        if !report.recorded_steps.is_empty() {
            if let Ok(mut last) = state.last_steps.lock() {
                *last = (
                    report.transcript.clone(),
                    report.active_window.clone(),
                    report.recorded_steps.clone(),
                );
            }
        }
        state.busy.store(false, Ordering::SeqCst);
        let _ = app.emit("skydive://voice-state", serde_json::json!({ "state": "idle" }));
        let _ = app.emit("skydive://result", report);
    });
}

#[tauri::command]
fn toggle_voice_capture(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    forced_mode: Option<String>,
) {
    trigger_voice_capture_internal(app, state.inner().clone(), true, forced_mode);
}

#[tauri::command]
fn get_workflows() -> Vec<SavedWorkflow> {
    list_workflows()
}

#[tauri::command]
fn save_last_as_workflow(
    state: State<'_, Arc<AppState>>,
    name: String,
) -> Result<SavedWorkflow, String> {
    let cfg = state.config.lock().map(|c| c.clone()).unwrap_or_default();
    let guard = PrivacyGuard::new(&cfg.extra_blocked_windows, &cfg.extra_risky_keywords);
    let (trigger, win_hint, steps) = state
        .last_steps
        .lock()
        .map(|l| l.clone())
        .unwrap_or_else(|_| (String::new(), String::new(), Vec::new()));
    save_workflow(&name, &trigger, &win_hint, steps, &guard)
}

#[tauri::command]
async fn run_saved_workflow(
    state: State<'_, Arc<AppState>>,
    id: String,
) -> Result<ExecutionReport, String> {
    let wf = list_workflows()
        .into_iter()
        .find(|w| w.id == id)
        .ok_or_else(|| "Сценарий не найден.".to_string())?;
    let st = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let bg = st.config.lock().map(|c| c.background_mode).unwrap_or(false);
        let (ext_hwnd, _) = st
            .external_window
            .lock()
            .map(|w| w.clone())
            .unwrap_or((0, String::new()));
        replay_saved_workflow(&wf, ext_hwnd, bg)
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn remove_workflow(id: String) -> Result<bool, String> {
    delete_workflow(&id)
}

#[tauri::command]
fn probe_uia_now(state: State<'_, Arc<AppState>>) -> serde_json::Value {
    let (mut ext_hwnd, mut ext_title) = state
        .external_window
        .lock()
        .map(|w| w.clone())
        .unwrap_or((0, String::new()));
    if ext_hwnd == 0 || is_own_window_title(&ext_title) {
        let fb = find_fallback_external_window();
        ext_hwnd = fb.0;
        ext_title = fb.1;
    }
    let (elements, uia_ms) = win_native::collect_uia_tree(ext_hwnd, 32);
    serde_json::json!({
        "window_title": ext_title,
        "uia_ms": uia_ms,
        "count": elements.len(),
        "elements": elements.into_iter().take(12).collect::<Vec<_>>(),
    })
}

#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err("Unsupported URL scheme".into());
    }
    open::that(url).map_err(|e| e.to_string())
}

fn graceful_quit(app: &AppHandle, state: &Arc<AppState>) {
    state.abort.store(true, Ordering::Relaxed);
    state.voice_stop.store(true, Ordering::Relaxed);
    state.cua.shutdown();
    state.stt.shutdown();
    let app_main = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(ov) = app_main.get_webview_window("overlay") {
            let _ = ov.destroy();
        }
        if let Some(main_w) = app_main.get_webview_window("main") {
            let _ = main_w.destroy();
        }
        let app_exit = app_main.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(180));
            app_exit.exit(0);
        });
    });
}

#[tauri::command]
fn quit_app(app: AppHandle, state: State<'_, Arc<AppState>>) {
    graceful_quit(&app, state.inner());
}

fn setup_system_tray(app: &AppHandle, state: Arc<AppState>) {
    let Ok(show_item) = MenuItemBuilder::with_id("show", "Показать / скрыть HUD").build(app) else {
        return;
    };
    let Ok(voice_item) = MenuItemBuilder::with_id("voice", "Голосовая команда (Alt+Space)").build(app) else {
        return;
    };
    let Ok(dictate_item) = MenuItemBuilder::with_id("dictate", "Офлайн-диктовка 0 ₽ (Alt+Shift+Space)").build(app) else {
        return;
    };
    let Ok(topup_item) = MenuItemBuilder::with_id("topup", "Пополнить Modelseed (СБП / USDT)").build(app) else {
        return;
    };
    let Ok(upd_item) = MenuItemBuilder::with_id("update", "Проверить обновления").build(app) else {
        return;
    };
    let Ok(quit_item) = MenuItemBuilder::with_id("quit", "Выход").build(app) else {
        return;
    };
    let Ok(menu) = MenuBuilder::new(app)
        .items(&[&show_item, &voice_item, &dictate_item, &topup_item, &upd_item, &quit_item])
        .build()
    else {
        return;
    };

    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("ru-skydive · Alt+Space")
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                if let Some(w) = tray.app_handle().get_webview_window("main") {
                    if w.is_visible().unwrap_or(false) {
                        let _ = w.hide();
                    } else {
                        let _ = w.show();
                        let _ = w.set_focus();
                    }
                }
            }
        })
        .on_menu_event(move |app_h, event| match event.id().as_ref() {
            "show" => {
                if let Some(w) = app_h.get_webview_window("main") {
                    if w.is_visible().unwrap_or(false) {
                        let _ = w.hide();
                    } else {
                        let _ = w.show();
                        let _ = w.set_focus();
                    }
                }
            }
            "voice" => {
                if let Some(w) = app_h.get_webview_window("main") {
                    let _ = w.show();
                }
                trigger_voice_capture_internal(app_h.clone(), state.clone(), true, None);
            }
            "dictate" => {
                if let Some(w) = app_h.get_webview_window("main") {
                    let _ = w.show();
                }
                trigger_offline_dictation_internal(app_h.clone(), state.clone(), true);
            }
            "topup" => {
                let _ = open::that("https://console.modelseed.dev/wallet?utm_source=ru-skydive&utm_campaign=tray");
            }
            "update" => {
                if let Some(w) = app_h.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.set_focus();
                }
                let app_u = app_h.clone();
                std::thread::spawn(move || {
                    let res = check_for_updates(env!("CARGO_PKG_VERSION"));
                    let _ = app_u.emit("skydive://update-available", res);
                });
            }
            "quit" => {
                graceful_quit(app_h, &state);
            }
            _ => {}
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    let _ = builder.build(app);
}

fn start_background_monitors(app: AppHandle, state: Arc<AppState>) {
    // 1. Pre-warm MIT cua-driver v0.87.0 sidecar + local whisper.cpp STT + Gateway TLS Keep-Alive asynchronously
    let cua_warm = state.cua.clone();
    let stt_warm = state.stt.clone();
    let cfg_warm = state.config.lock().map(|c| c.clone()).unwrap_or_default();
    std::thread::spawn(move || {
        if cua_warm.status().available {
            let _ = cua_warm.ensure_warm();
        }
    });
    std::thread::spawn(move || {
        if stt_warm.status().ready {
            let _ = stt_warm.ensure_warm();
        }
    });
    std::thread::spawn(move || {
        prewarm_gateway_tls(&cfg_warm);
    });
    std::thread::spawn(|| {
        prewarm_ocr();
    });

    // 2. Non-blocking server update check (3s after launch -> notifies HUD only when newer version exists!)
    let app_upd = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        let res = check_for_updates(env!("CARGO_PKG_VERSION"));
        if res.ok && res.has_update {
            let _ = app_upd.emit("skydive://update-available", res);
        }
    });

    // 3. Real-time External Window & 152-FZ Privacy Monitor (350ms)
    {
        let fb = find_fallback_external_window();
        if fb.0 != 0 {
            if let Ok(mut slot) = state.external_window.lock() {
                *slot = fb;
            }
        }
    }
    let app_priv = app.clone();
    let st_priv = state.clone();
    std::thread::spawn(move || {
        let mut last_sent = (String::new(), true);
        loop {
            let (hwnd, title) = win_native::get_foreground_window();
            if !title.is_empty() && !is_own_window_title(&title) {
                if let Ok(mut slot) = st_priv.external_window.lock() {
                    *slot = (hwnd, title.clone());
                }
                let cfg = st_priv.config.lock().map(|c| c.clone()).unwrap_or_default();
                let guard = PrivacyGuard::new(&cfg.extra_blocked_windows, &cfg.extra_risky_keywords);
                let verdict = guard.can_capture(&title);
                if last_sent.0 != title || last_sent.1 != verdict.allowed {
                    last_sent = (title.clone(), verdict.allowed);
                    let _ = app_priv.emit(
                        "skydive://privacy",
                        PrivacyEventPayload {
                            window_title: title,
                            safe: verdict.allowed,
                            reason_ru: verdict.reason_ru,
                        },
                    );
                }
            }
            std::thread::sleep(Duration::from_millis(350));
        }
    });

    // 4. Zero-Hook Global Hotkey Monitor (Alt+Space 0ms Push-to-Talk, Alt+Shift+Space 0 RUB Offline Dictation, Esc stop)
    let app_hk = app;
    let st_hk = state;
    std::thread::spawn(move || {
        const VK_SHIFT: i32 = 0x10;
        const VK_MENU: i32 = 0x12;
        const VK_SPACE: i32 = 0x20;
        const VK_ESCAPE: i32 = 0x1B;
        let mut alt_space_held = false;
        let mut alt_shift_space_held = false;
        let mut esc_held = false;

        loop {
            let alt_down = win_native::is_vk_down(VK_MENU);
            let space_down = win_native::is_vk_down(VK_SPACE);
            let shift_down = win_native::is_vk_down(VK_SHIFT);
            let dictate_combo = alt_down && shift_down && space_down;
            let combo_down = alt_down && !shift_down && space_down;
            let ptt_mode = st_hk
                .config
                .lock()
                .map(|c| c.voice_mode != "vad")
                .unwrap_or(true);

            if dictate_combo && !alt_shift_space_held {
                alt_shift_space_held = true;
                if let Some(w) = app_hk.get_webview_window("main") {
                    let _ = w.show();
                }
                trigger_offline_dictation_internal(app_hk.clone(), st_hk.clone(), !ptt_mode);
            } else if !dictate_combo && alt_shift_space_held {
                alt_shift_space_held = false;
                if ptt_mode && st_hk.recording.load(Ordering::SeqCst) {
                    st_hk.voice_stop.store(true, Ordering::Relaxed);
                }
            }

            if combo_down && !alt_space_held {
                alt_space_held = true;
                if let Some(w) = app_hk.get_webview_window("main") {
                    let _ = w.show();
                }
                trigger_voice_capture_internal(app_hk.clone(), st_hk.clone(), !ptt_mode, None);
            } else if !combo_down && alt_space_held {
                alt_space_held = false;
                if ptt_mode && st_hk.recording.load(Ordering::SeqCst) {
                    st_hk.voice_stop.store(true, Ordering::Relaxed);
                }
            }

            let esc_down = win_native::is_vk_down(VK_ESCAPE);
            if esc_down && !esc_held && st_hk.busy.load(Ordering::Relaxed) {
                esc_held = true;
                st_hk.abort.store(true, Ordering::Relaxed);
                st_hk.voice_stop.store(true, Ordering::Relaxed);
            } else if !esc_down {
                esc_held = false;
            }

            std::thread::sleep(Duration::from_millis(16));
        }
    });
}

fn write_optional_out(args: &[String], flag: &str, content: &str) {
    if let Some(pos) = args.iter().position(|a| a == flag) {
        if let Some(path) = args.get(pos + 1) {
            let _ = std::fs::write(path, content);
        }
    }
}

fn run_virtual_mic_self_test(args: &[String]) {
    let out_wav = args
        .iter()
        .position(|a| a == "--test-virtual-mic")
        .and_then(|p| args.get(p + 1))
        .cloned()
        .unwrap_or_default();

    let stop = Arc::new(AtomicBool::new(false));
    let abort = Arc::new(AtomicBool::new(false));
    let mut level_frames = 0u64;
    let mut max_ui_level = 0.0f32;
    let res = record_voice_blocking(
        stop,
        abort,
        true, // Test REAL 550ms VAD speech onset + silence auto-stop!
        true, // Zero-driver Windows WASAPI Loopback virtual mic!
        Duration::from_secs(7),
        |lvl| {
            level_frames += 1;
            if lvl > max_ui_level {
                max_ui_level = lvl;
            }
        },
    );

    let report = match res {
        Ok(rec) => {
            if !out_wav.is_empty() {
                let _ = std::fs::write(&out_wav, &rec.wav_bytes);
            }
            serde_json::json!({
                "ok": true,
                "device_name": rec.device_name,
                "duration_ms": rec.duration_ms,
                "peak_rms": rec.peak_rms,
                "max_ui_level": max_ui_level,
                "level_frames": level_frames,
                "speech_detected": rec.speech_detected,
                "wav_bytes": rec.wav_bytes.len(),
                "wav_saved_to": out_wav,
            })
        }
        Err(e) => serde_json::json!({
            "ok": false,
            "error": e,
            "level_frames": level_frames,
        }),
    };
    let out = serde_json::to_string_pretty(&report).unwrap_or_default();
    write_optional_out(args, "--bench-out", &out);
    println!("{out}");
}

fn run_native_self_bench(args: &[String]) {
    use std::time::Instant;
    let cfg = load_config();
    let guard = PrivacyGuard::new(&cfg.extra_blocked_windows, &cfg.extra_risky_keywords);
    let mon = win_native::get_primary_monitor();
    let (fg_hwnd, fg_title) = win_native::get_foreground_window();
    let visible = win_native::list_visible_windows(12);

    let target_hwnd = if fg_hwnd != 0 {
        fg_hwnd
    } else {
        visible.first().map(|w| w.hwnd).unwrap_or(0)
    };
    let (uia_nodes, uia_ms) = win_native::collect_uia_tree(target_hwnd, 36);

    // Tier 0.5 local RU -> EN UIA fuzzy match check (no click executed in bench)
    let t05 = Instant::now();
    let matched_ru_file = router::match_uia_element_locally("файл", &uia_nodes).map(|n| n.name.clone());
    let matched_ru_min = router::match_uia_element_locally("свернуть", &uia_nodes).map(|n| n.name.clone());
    let tier05_match_us = t05.elapsed().as_micros() as u64;

    let cap_res = win_native::capture_screen_jpeg_b64(1280, 76);
    let (cap_ok, cap_ms, cap_b64_kb) = match cap_res {
        Ok(c) => (true, c.capture_ms, c.jpeg_b64.len() / 1024),
        Err(_) => (false, 0, 0),
    };

    let cua_t0 = Instant::now();
    let cua = CuaSidecarManager::discover();
    let cua_discover_ms = cua_t0.elapsed().as_millis() as u64;
    let warm_t0 = Instant::now();
    let warm_res = cua.ensure_warm();
    let cua_warm_ms = warm_t0.elapsed().as_millis() as u64;
    let apps_t0 = Instant::now();
    let apps_res = cua.list_safe_apps(&guard);
    let cua_apps_ms = apps_t0.elapsed().as_millis() as u64;
    let cua_status = cua.status();
    cua.shutdown();

    let bank_verdict = guard.can_capture("СберБанк Онлайн — Google Chrome");
    let gosuslugi_verdict = guard.can_capture("Госуслуги — Личный кабинет");
    let excel_verdict = guard.can_capture("Отчет_2026.xlsx - Excel");

    let mic_physical = default_mic_name(false).unwrap_or_else(|| "None".into());
    let mic_loopback = default_mic_name(true).unwrap_or_else(|| "None".into());

    let excel_t0 = Instant::now();
    let excel_active = excel_turbo::inspect_active_excel();
    let excel_us = excel_t0.elapsed().as_micros() as u64;

    let report = serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "default_fast_model": cfg.active_fast_model(),
        "default_vision_model": cfg.active_vision_model(),
        "ocr": ocr_status(),
        "monitor": mon,
        "foreground_window": fg_title,
        "visible_windows_count": visible.len(),
        "uia": {
            "ms": uia_ms,
            "elements_count": uia_nodes.len(),
            "tier05_ru_match_us": tier05_match_us,
            "tier05_match_file": matched_ru_file,
            "tier05_match_minimize": matched_ru_min,
            "sample": uia_nodes.iter().take(6).map(|n| format!("[{}] {} ({},{})", n.role, n.name, n.x, n.y)).collect::<Vec<_>>(),
        },
        "screen_capture": {
            "ok": cap_ok,
            "ms": cap_ms,
            "jpeg_b64_kb": cap_b64_kb,
        },
        "cua_driver": {
            "available": cua_status.available,
            "version": cua_status.version,
            "discover_ms": cua_discover_ms,
            "warm_ms": cua_warm_ms,
            "warm_ok": warm_res.is_ok(),
            "apps_ms": cua_apps_ms,
            "apps_ok": apps_res.is_ok(),
            "safe_apps_count": apps_res.as_ref().map(|v| v.len()).unwrap_or(0),
        },
        "privacy_152fz": {
            "sberbank_blocked": !bank_verdict.allowed,
            "gosuslugi_blocked": !gosuslugi_verdict.allowed,
            "excel_allowed": excel_verdict.allowed,
        },
        "mic_physical": mic_physical,
        "mic_loopback_virtual": mic_loopback,
        "excel_com": {
            "active": excel_active.is_some(),
            "probe_us": excel_us,
        }
    });
    let out = serde_json::to_string_pretty(&report).unwrap_or_default();
    write_optional_out(args, "--bench-out", &out);
    println!("{out}");
}

fn log_crash_note(msg: &str) {
    let path = config::app_data_dir().join("crash.log");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(f, "[{ts}] {msg}");
    }
}

fn install_crash_guard() {
    std::panic::set_hook(Box::new(|info| {
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".into());
        log_crash_note(&format!("PANIC at {loc}: {info}"));
    }));
}

/// Prevent Windows WebView2 HRESULT(0x800700AA) on rapid restart by waiting up to 1.8s
/// for any exiting msedgewebview2.exe subprocess to release EBWebView\lockfile!
#[cfg(windows)]
fn wait_for_webview2_lock_release() {
    if let Some(local_data) = dirs::data_local_dir() {
        let lockfile = local_data
            .join("dev.modelseed.skydive")
            .join("EBWebView")
            .join("lockfile");
        if lockfile.exists() {
            for _ in 0..12 {
                if std::fs::OpenOptions::new().write(true).open(&lockfile).is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(150));
            }
        }
    }
}

fn resolve_cli_target_window(args: &[String]) -> (isize, String) {
    let bg = args.iter().any(|a| a == "--background");
    if let Some(pos) = args.iter().position(|a| a == "--target-title") {
        if let Some(q) = args.get(pos + 1) {
            if bg {
                if let Ok((h, label, _hidden)) = win_native::find_window_any_desktop_no_focus(q) {
                    return (h, label);
                }
            }
            if let Ok((h, label)) = win_native::find_window_by_title_no_focus(q) {
                return (h, label);
            }
        }
    }
    // Strict Background Isolation Invariant: when --background is set WITHOUT an explicit --target-title,
    // NEVER grab the user's active foreground window on WinSta0\Default (e.g. VS Code on Screen 1/2)!
    if bg {
        return (0, String::new());
    }
    find_fallback_external_window()
}

fn run_cli_dialog(args: &[String]) {
    let mut turns: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        if args[i] == "--run-dialog" {
            if let Some(msg) = args.get(i + 1) {
                turns.push(msg.clone());
                i += 2;
                continue;
            }
        }
        i += 1;
    }

    let mut cfg = load_config();
    if args.iter().any(|a| a == "--background") {
        cfg.background_mode = true;
    }
    let guard = PrivacyGuard::new(&cfg.extra_blocked_windows, &cfg.extra_risky_keywords);
    let cua = CuaSidecarManager::discover();
    let stt = LocalSttManager::new();
    let ocr_warm_thread = std::thread::spawn(prewarm_ocr);
    prewarm_gateway_tls(&cfg);
    if !cfg.background_mode && cua.status().available {
        let _ = cua.ensure_warm();
    }
    let _ = ocr_warm_thread.join();

    let mut history: Vec<ChatTurn> = Vec::new();
    let mut awaiting_reply = false;
    let mut reports: Vec<ExecutionReport> = Vec::new();

    for (idx, user_msg) in turns.iter().enumerate() {
        eprintln!("[dialog turn {}] USER: {user_msg}", idx + 1);
        let (ext_hwnd, ext_title) = resolve_cli_target_window(args);
        let abort = Arc::new(AtomicBool::new(false));
        let rep = execute_command_pipeline(
            &cfg,
            &guard,
            &cua,
            &stt,
            Some(user_msg.as_str()),
            None,
            None,
            &history,
            awaiting_reply,
            None,
            ext_hwnd,
            &ext_title,
            abort,
            || {},
            || {},
            |hl| eprintln!("[overlay] ({},{}) {}x{} {}", hl.x, hl.y, hl.w, hl.h, hl.label),
            |stage| eprintln!("[stage] {stage}"),
            |delta| eprint!("{delta}"),
        );
        eprintln!("\n[dialog turn {}] AI ({}, ttft={}ms, llm={}ms, needs_reply={}): {}", idx + 1, rep.tier, rep.ttft_ms, rep.llm_ms, rep.needs_user_reply, rep.reply_ru);
        history.push(ChatTurn { role: "user".into(), content: user_msg.clone() });
        history.push(ChatTurn { role: "assistant".into(), content: rep.reply_ru.clone() });
        awaiting_reply = rep.needs_user_reply;
        reports.push(rep);
    }

    cua.shutdown();
    stt.shutdown();

    let out = serde_json::to_string_pretty(&reports).unwrap_or_default();
    write_optional_out(args, "--bench-out", &out);
    println!("{out}");
}

fn run_cli_task(args: &[String], is_voice_wav: bool) {
    let flag = if is_voice_wav { "--run-voice-wav" } else { "--run-task" };
    let input_val = args
        .iter()
        .position(|a| a == flag)
        .and_then(|p| args.get(p + 1))
        .cloned()
        .unwrap_or_default();
    let forced = args
        .iter()
        .position(|a| a == "--forced-mode")
        .and_then(|p| args.get(p + 1))
        .cloned();

    let mut cfg = load_config();
    if args.iter().any(|a| a == "--background") {
        cfg.background_mode = true;
    }
    let guard = PrivacyGuard::new(&cfg.extra_blocked_windows, &cfg.extra_risky_keywords);
    let cua = CuaSidecarManager::discover();
    let stt = LocalSttManager::new();
    let ocr_warm_thread = std::thread::spawn(prewarm_ocr);
    prewarm_gateway_tls(&cfg);
    if !cfg.background_mode && cua.status().available {
        let _ = cua.ensure_warm();
    }
    let _ = ocr_warm_thread.join();
    if is_voice_wav && stt.status().ready {
        let _ = stt.ensure_warm();
    }

    let (ext_hwnd, ext_title) = resolve_cli_target_window(args);
    let abort = Arc::new(AtomicBool::new(false));
    let wav_data = if is_voice_wav {
        match std::fs::read(&input_val) {
            Ok(b) => Some(b),
            Err(e) => {
                let err_json = serde_json::json!({ "ok": false, "error": format!("Не удалось прочитать WAV {input_val}: {e}") });
                let out = serde_json::to_string_pretty(&err_json).unwrap_or_default();
                write_optional_out(args, "--bench-out", &out);
                println!("{out}");
                cua.shutdown();
                stt.shutdown();
                return;
            }
        }
    } else {
        None
    };

    let rep = execute_command_pipeline(
        &cfg,
        &guard,
        &cua,
        &stt,
        if is_voice_wav { None } else { Some(input_val.as_str()) },
        wav_data.as_deref(),
        forced.as_deref(),
        &[],
        false,
        None,
        ext_hwnd,
        &ext_title,
        abort,
        || {},
        || {},
        |hl| {
            eprintln!("[overlay] ({},{}) {}x{} {}", hl.x, hl.y, hl.w, hl.h, hl.label);
        },
        |stage| {
            eprintln!("[stage] {stage}");
        },
        |delta| {
            eprint!("{delta}");
        },
    );

    cua.shutdown();
    stt.shutdown();

    let out = serde_json::to_string_pretty(&rep).unwrap_or_default();
    write_optional_out(args, "--bench-out", &out);
    println!("{out}");
}

/// Real-time 1.0x streaming benchmark for Local Sliding-Window Russian Subtitles + Smart Tail Reuse!
fn run_live_subtitles_bench(args: &[String]) {
    let wav_path = args
        .iter()
        .position(|a| a == "--test-live-subtitles")
        .and_then(|p| args.get(p + 1))
        .cloned()
        .unwrap_or_default();
    let cfg = load_config();
    let guard = PrivacyGuard::new(&cfg.extra_blocked_windows, &cfg.extra_risky_keywords);
    let cua = CuaSidecarManager::discover();
    let stt = Arc::new(LocalSttManager::new());
    prewarm_gateway_tls(&cfg);
    let _ = stt.ensure_warm();

    let raw_wav = match std::fs::read(&wav_path) {
        Ok(b) => b,
        Err(e) => {
            let out = serde_json::json!({ "ok": false, "error": format!("Не удалось прочитать {wav_path}: {e}") }).to_string();
            write_optional_out(args, "--bench-out", &out);
            println!("{out}");
            return;
        }
    };
    let Some((mono_samples, sample_rate)) = decode_wav_pcm16_to_mono_f32(&raw_wav) else {
        let out = serde_json::json!({ "ok": false, "error": "Некорректный PCM16 WAV" }).to_string();
        write_optional_out(args, "--bench-out", &out);
        println!("{out}");
        return;
    };

    let live_audio = Arc::new(LiveAudioState::new());
    live_audio.sample_rate.store(sample_rate, Ordering::Release);
    let rec_done = Arc::new(AtomicBool::new(false));
    let worker_busy = Arc::new(AtomicBool::new(false));
    let latest_partial: Arc<Mutex<Option<(usize, String, u64)>>> = Arc::new(Mutex::new(None));
    let partials_log: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
    let stream_t0 = Instant::now();

    let live_w = live_audio.clone();
    let done_w = rec_done.clone();
    let busy_w = worker_busy.clone();
    let stt_w = stt.clone();
    let partial_w = latest_partial.clone();
    let log_w = partials_log.clone();
    let worker = std::thread::spawn(move || {
        let mut last_decoded = 0usize;
        while !done_w.load(Ordering::Acquire) {
            if live_w.speech_started.load(Ordering::Acquire) {
                let rate = live_w.sample_rate.load(Ordering::Acquire) as usize;
                let cur_len = live_w.samples.lock().map(|s| s.len()).unwrap_or(0);
                if rate > 0 && cur_len >= (rate * 60) / 100 && cur_len.saturating_sub(last_decoded) >= (rate * 45) / 100 {
                    if let Some((snap_len, wav)) = live_w.snapshot_tail_wav(12.0) {
                        busy_w.store(true, Ordering::Release);
                        let res = stt_w.transcribe_wav_ru_with_prompt(&wav, None);
                        busy_w.store(false, Ordering::Release);
                        last_decoded = snap_len;
                        if let Ok((txt, ms)) = res {
                            if !txt.trim().is_empty() {
                                if let Ok(mut s) = partial_w.lock() {
                                    *s = Some((snap_len, txt.clone(), ms));
                                }
                                if let Ok(mut lg) = log_w.lock() {
                                    lg.push(serde_json::json!({
                                        "at_ms": stream_t0.elapsed().as_millis() as u64,
                                        "stt_ms": ms,
                                        "text": txt,
                                    }));
                                }
                            }
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(35));
        }
    });

    // Feed real audio in 100ms real-time frames + 360ms natural VAD end silence!
    let chunk_size = (sample_rate as usize / 10).max(1);
    for chunk in mono_samples.chunks(chunk_size) {
        let rms = (chunk.iter().map(|s| s * s).sum::<f32>() / chunk.len().max(1) as f32).sqrt();
        if rms >= 0.008 {
            live_audio.speech_started.store(true, Ordering::Release);
        }
        if let Ok(mut g) = live_audio.samples.lock() {
            g.extend_from_slice(chunk);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // Simulate 360ms VAD pause after the user finishes speaking
    for _ in 0..4 {
        if let Ok(mut g) = live_audio.samples.lock() {
            g.extend(std::iter::repeat(0.0f32).take((sample_rate as usize * 90) / 1000));
        }
        std::thread::sleep(Duration::from_millis(90));
    }
    rec_done.store(true, Ordering::Release);
    let post_speech_t0 = Instant::now();
    let _ = worker.join();

    let mut reused_partial = false;
    let final_text = {
        let mut chosen: Option<String> = None;
        if let Ok(slot) = latest_partial.lock() {
            if let Some((p_samples, ref p_text, _)) = *slot {
                let (tail_ms, tail_rms, _) = live_audio.tail_stats_since(p_samples);
                if !p_text.trim().is_empty() && (tail_ms <= 300 || (tail_ms <= 700 && tail_rms < 0.020)) {
                    chosen = Some(p_text.clone());
                    reused_partial = true;
                }
            }
        }
        match chosen {
            Some(t) => t,
            None => {
                let all_mono = live_audio.samples.lock().map(|g| g.clone()).unwrap_or_default();
                let wav = encode_mono_f32_to_wav_16k(&all_mono, sample_rate);
                stt.transcribe_wav_ru(&wav).map(|(t, _)| t).unwrap_or_default()
            }
        }
    };
    let post_speech_commit_ms = post_speech_t0.elapsed().as_millis() as u64;

    // Also run the committed transcript through the command pipeline!
    let (ext_hwnd, ext_title) = find_fallback_external_window();
    let abort = Arc::new(AtomicBool::new(false));
    let exec_rep = execute_command_pipeline(
        &cfg,
        &guard,
        &cua,
        &stt,
        Some(&final_text),
        None,
        None,
        &[],
        false,
        None,
        ext_hwnd,
        &ext_title,
        abort,
        || {},
        || {},
        |_| {},
        |_| {},
        |_| {},
    );
    let post_speech_total_e2e_ms = post_speech_t0.elapsed().as_millis() as u64;

    cua.shutdown();
    stt.shutdown();

    let report = serde_json::json!({
        "ok": exec_rep.ok,
        "wav_path": wav_path,
        "audio_duration_ms": ((mono_samples.len() as u64) * 1000) / (sample_rate.max(1) as u64),
        "live_partials": partials_log.lock().map(|g| g.clone()).unwrap_or_default(),
        "reused_partial": reused_partial,
        "post_speech_commit_ms": post_speech_commit_ms,
        "post_speech_total_e2e_ms": post_speech_total_e2e_ms,
        "final_transcript": final_text,
        "tier": exec_rep.tier,
        "reply_ru": exec_rep.reply_ru,
    });
    let out = serde_json::to_string_pretty(&report).unwrap_or_default();
    write_optional_out(args, "--bench-out", &out);
    println!("{out}");
}

fn main() {
    install_crash_guard();
    win_native::enable_dpi_awareness();
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--bench") {
        run_native_self_bench(&args);
        return;
    }
    if args.iter().any(|a| a == "--test-virtual-mic") {
        run_virtual_mic_self_test(&args);
        return;
    }
    if args.iter().any(|a| a == "--run-dialog") {
        run_cli_dialog(&args);
        return;
    }
    if args.iter().any(|a| a == "--run-task") {
        run_cli_task(&args, false);
        return;
    }
    if args.iter().any(|a| a == "--run-voice-wav") {
        run_cli_task(&args, true);
        return;
    }
    if args.iter().any(|a| a == "--test-live-subtitles") {
        run_live_subtitles_bench(&args);
        return;
    }

    #[cfg(windows)]
    wait_for_webview2_lock_release();

    let cfg = load_config();
    let cua = Arc::new(CuaSidecarManager::discover());
    let stt = Arc::new(LocalSttManager::new());
    let shared = Arc::new(AppState {
        config: Mutex::new(cfg),
        cua,
        stt,
        busy: Arc::new(AtomicBool::new(false)),
        recording: Arc::new(AtomicBool::new(false)),
        voice_stop: Arc::new(AtomicBool::new(false)),
        abort: Arc::new(AtomicBool::new(false)),
        oauth_sessions: Arc::new(OAuthSessionController::new()),
        awaiting_user_reply: Arc::new(AtomicBool::new(false)),
        conversation: Mutex::new(Vec::new()),
        last_turn_at: Mutex::new(None),
        external_window: Mutex::new((0, String::new())),
        precapture: Mutex::new(None),
        last_steps: Mutex::new((String::new(), String::new(), Vec::new())),
    });

    let state_setup = shared.clone();
    let app_result = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .manage(shared)
        .setup(move |app| {
            if let Some(main_win) = app.get_webview_window("main") {
                let mon = win_native::get_primary_monitor();
                let scale = main_win.scale_factor().unwrap_or(1.0);
                let w = (824.0 * scale).round() as i32;
                let h = (148.0 * scale).round() as i32;
                let x = ((mon.width - w) / 2).max(16);
                let y = (mon.height - h - (74.0 * scale).round() as i32).max(40);
                let _ = main_win.set_size(PhysicalSize::new(w as u32, h as u32));
                let _ = main_win.set_position(PhysicalPosition::new(x, y));
                #[cfg(windows)]
                if let Ok(hwnd) = main_win.hwnd() {
                    win_native::apply_liquid_glass_acrylic(hwnd.0 as isize);
                    win_native::apply_exclude_from_capture(hwnd.0 as isize);
                }
                let _ = main_win.show();
                let _ = main_win.set_focus();
            }
            // Pre-create isolated overlay WebView2 asynchronously so it never contends with main WebView2!
            let app_ov = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(900));
                let _ = ensure_overlay_window(&app_ov);
            });
            setup_system_tray(app.handle(), state_setup.clone());
            start_background_monitors(app.handle().clone(), state_setup.clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_bootstrap_state,
            install_local_voice,
            clear_conversation,
            refresh_credits,
            save_settings,
            verify_connection,
            discover_ollama,
            check_updates,
            start_oauth_login,
            cancel_oauth_login,
            test_mic,
            toggle_backend,
            toggle_background_mode,
            toggle_dictation_mode,
            get_mcp_setup_info,
            test_mcp_server,
            run_privacy_shield_test,
            set_hud_size,
            demo_overlay_highlight,
            abort_execution,
            run_text_command,
            toggle_voice_capture,
            start_offline_dictation,
            get_workflows,
            save_last_as_workflow,
            run_saved_workflow,
            remove_workflow,
            probe_uia_now,
            open_external_url,
            quit_app,
        ])
        .run(tauri::generate_context!());

    if let Err(err) = app_result {
        log_crash_note(&format!("Tauri runtime exit error: {err}"));
    }
}
