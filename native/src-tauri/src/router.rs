use crate::config::{format_friendly_error_ru, shared_http_client, AppConfig};
use crate::cua_sidecar::CuaSidecarManager;
use crate::excel_turbo::{execute_excel_turbo, inspect_active_excel, ExcelOp};
use crate::ocr_local;
use crate::privacy::PrivacyGuard;
use crate::report_engine::{
    build_zip_store, generate_executive_report, generate_word_document, DocumentSpec, ReportSpec,
};
use crate::stt_local::LocalSttManager;
use crate::win_native::{
    bg_mouse_click, bg_mouse_drag, bg_mouse_scroll, bg_send_hotkey, bg_send_hotkey_ex,
    bg_type_text, bg_type_text_ex, capture_region_with_som_jpeg_b64_ex,
    capture_window_luma_thumb_ex, capture_window_rgb_ex, collect_uia_tree,
    find_matching_open_window, find_window_any_desktop_no_focus, find_window_by_title_no_focus,
    focus_window_by_title, format_uia_tree_prompt, get_cursor_pos, get_focused_element_info,
    get_foreground_window, get_monitor_for_window, is_uwp_frame_window,
    is_window_on_hidden_desktop, list_visible_windows, luma_diff_percent, mouse_click,
    mouse_drag_with_modifier, mouse_scroll, normalized_to_pixel, restore_foreground_window,
    run_process_on_hidden_desktop_with_output, send_hotkey_combo, set_clipboard_text,
    set_file_hidden, spawn_job_daemon, spawn_process_on_hidden_desktop,
    try_uia_invoke_or_set_value_ex, type_russian_text, wait_for_visual_settle_ex,
    window_title_at_point, with_desktop_context, HiddenDesktopChild, MonitorGeometry,
    ScreenCapture, UiElementNode,
};
use crate::workflows::{find_workflow_by_phrase, increment_run_count, SavedWorkflow, WorkflowStep};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatTurn {
    pub role: String, // "user" | "assistant"
    pub content: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct OverlayHighlight {
    pub x: i32, // pixel X
    pub y: i32, // pixel Y
    pub w: i32,
    pub h: i32,
    pub label: String,
    pub color: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExecutionReport {
    pub ok: bool,
    pub tier: String,
    pub transcript: String,
    pub reply_ru: String,
    pub needs_user_reply: bool,
    pub capture_ms: u64,
    pub ttft_ms: u64,
    pub llm_ms: u64,
    pub exec_ms: u64,
    pub total_ms: u64,
    pub active_window: String,
    pub steps_count: usize,
    pub recorded_steps: Vec<WorkflowStep>,
    pub artifacts: Vec<String>,
    pub trace: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct PreCaptureSnapshot {
    pub captured_at: Instant,
    pub hwnd: isize,
    pub window_title: String,
    pub uia_elements: Vec<UiElementNode>,
    pub uia_ms: u64,
    pub screen: Option<ScreenCapture>,
    pub excel_summary: Option<String>,
}

impl PreCaptureSnapshot {
    pub fn is_fresh(&self) -> bool {
        self.captured_at.elapsed() < Duration::from_secs(12)
    }
}

fn is_window_chrome_uia_node(n: &UiElementNode) -> bool {
    let low = n.name.trim().to_lowercase();
    matches!(
        low.as_str(),
        "minimize"
            | "maximize"
            | "restore"
            | "close"
            | "system"
            | "свернуть"
            | "развернуть"
            | "восстановить"
            | "закрыть"
            | "система"
            | "системное меню"
            | "минимизировать"
            | "максимизировать"
            | ""
    )
}

fn count_content_uia_nodes(uia_nodes: &[UiElementNode]) -> usize {
    uia_nodes
        .iter()
        .filter(|n| !is_window_chrome_uia_node(n) && n.role != "text")
        .count()
}

/// True when COM UIA exposes too little readable body content (e.g. 1C, Canvas, Qt/Telegram chat pane,
/// Electron without AX, PDF, owner-drawn grids) — even if the app's outer toolbar has >= 6 UIA buttons!
pub fn uia_lacks_readable_body(uia_nodes: &[UiElementNode]) -> bool {
    if count_content_uia_nodes(uia_nodes) < 6 {
        return true;
    }
    let has_rich_document = uia_nodes.iter().any(|n| {
        (n.role == "document" || n.role == "input") && n.value.chars().count() > 60
    });
    if has_rich_document {
        return false;
    }
    let total_text_chars: usize = uia_nodes
        .iter()
        .filter(|n| !is_window_chrome_uia_node(n) && n.role != "ocr_text")
        .map(|n| n.name.chars().count() + n.value.chars().count())
        .sum();
    total_text_chars < 220
}

/// Detects commands that explicitly ask to read/inspect/summarize visible text or chat messages on screen.
pub fn command_needs_screen_reading(command: &str) -> bool {
    let n = norm_ru(command);
    if n.contains("на экране")
        && [
            "что ",
            "открыт",
            "опиш",
            "объясн",
            "прочита",
            "посмотр",
            "подскаж",
            "перевед",
            "видиш",
            "кратк",
            "написан",
            "происход",
        ]
        .iter()
        .any(|k| n.contains(k))
    {
        return true;
    }
    [
        "опиши экран",
        "объясни экран",
        "объясни ошибку",
        "что за ошибка",
        "прочитай экран",
        "прочитай с экрана",
        "прочитай последнее сообщение",
        "прочитай последние сообщения",
        "прочитай сообщение",
        "последнее сообщение",
        "что написал",
        "что пишут в чате",
        "что в чате",
        "что здесь написано",
        "что на этой странице",
        "что здесь открыто",
        "переведи экран",
        "посмотри на экран",
    ]
    .iter()
    .any(|p| n.contains(p))
}

fn needs_visual_icon_grounding(text: &str) -> bool {
    let n = norm_ru(text);
    [
        "значок",
        "иконк",
        "шестеренк",
        "треугольник",
        "пиктограмм",
        "луп",
        "корзин",
        "дискет",
        "картинк",
        "аватар",
        "ползун",
        "слайдер",
        "перетащ",
        "нарисуй",
        "drag",
        "slider",
        "draw ",
        "circle",
    ]
    .iter()
    .any(|k| n.contains(k))
}

fn json_coord_i32(v: &serde_json::Value) -> Option<i32> {
    v.as_i64()
        .map(|n| n as i32)
        .or_else(|| v.as_f64().map(|f| f.round() as i32))
        .or_else(|| {
            v.as_str()
                .and_then(|s| s.trim().parse::<f64>().ok())
                .map(|f| f.round() as i32)
        })
}

fn needs_high_detail_target(text: &str) -> bool {
    if needs_visual_icon_grounding(text) {
        return true;
    }
    let n = norm_ru(text);
    [
        "ячейк",
        "мелк",
        "таблиц",
        "цифр",
        "сумм",
        "инн",
        "кпп",
        "бик",
        "реквизит",
        "код",
        "график",
        "диаграмм",
        "чекбокс",
        "галочк",
    ]
    .iter()
    .any(|k| n.contains(k))
}

fn asks_exact_text_reading(text: &str) -> bool {
    let n = norm_ru(text);
    [
        "прочита",
        "сообщен",
        "чат",
        "написан",
        "написал",
        "пост",
        "коммент",
        "текст",
        "сумм",
        "числ",
        "цифр",
        "ошибк",
        "код",
        "таблиц",
        "инн",
        "реквизит",
        "перевед",
    ]
    .iter()
    .any(|k| n.contains(k))
}

fn format_ocr_lines_for_vision(uia_nodes: &[UiElementNode], max_lines: usize) -> String {
    let mut ocr_nodes: Vec<&UiElementNode> = uia_nodes
        .iter()
        .filter(|n| n.role == "ocr_text" && !n.name.trim().is_empty())
        .collect();
    if ocr_nodes.is_empty() {
        return String::new();
    }
    ocr_nodes.sort_by(|a, b| (a.y / 14).cmp(&(b.y / 14)).then_with(|| a.x.cmp(&b.x)));
    // Keep up to `max_lines`; if longer, preserve header + tail (newest messages / totals at bottom!)
    let selected: Vec<&UiElementNode> = if ocr_nodes.len() <= max_lines {
        ocr_nodes
    } else {
        let head = max_lines / 4;
        let tail = max_lines - head;
        let mut v = Vec::with_capacity(max_lines);
        v.extend_from_slice(&ocr_nodes[..head]);
        v.extend_from_slice(&ocr_nodes[ocr_nodes.len() - tail..]);
        v
    };
    let mut out = String::from(
        "Точный 1:1 текст активного окна (офлайн OCR eslav_PP-OCRv5; координаты @(x,y) в 0..1000, правая/нижняя часть — основной контент и самые свежие сообщения):\n",
    );
    for n in selected {
        out.push_str(&format!("• @({},{}) {}\n", n.x, n.y, n.name.trim()));
    }
    out
}

/// First-Principles Zero-LLM Direct Screen Pre-Router (<0.1ms):
/// Eliminates the serial Stage-1 DeepSeek hop (~1.6–2.0s) for unambiguous current-screen read/guide/click
/// intents when no multi-step navigation, file/report generation, or external sending is requested.
pub fn detect_direct_screen_mode(
    command: &str,
    snap: &PreCaptureSnapshot,
    awaiting_user_reply: bool,
) -> Option<&'static str> {
    if awaiting_user_reply || snap.window_title.is_empty() {
        return None;
    }
    let n = norm_ru(command);
    if n.is_empty() {
        return None;
    }

    // Never shortcut commands requiring navigation, URLs, reports, files, or multi-step workflows!
    let has_nav_or_creation = [
        "http://",
        "https://",
        "t.me/",
        "открой групп",
        "открой канал",
        "открой чат",
        "открой сайт",
        "открой браузер",
        "открой телег",
        "перейди в ",
        "перейди на ",
        "запусти ",
        "создай ",
        "сделай отчет",
        "сделай отчёт",
        "docx",
        "word",
        "сохрани ",
        "в файл",
        "на рабочий стол",
        "в буфер",
        "опубликуй",
        "потом ",
        "затем ",
        "после этого",
    ]
    .iter()
    .any(|k| n.contains(k));
    if has_nav_or_creation {
        return None;
    }

    // Check explicit send requests (but ALLOW "не отправляй" / "не отправлять"!)
    let asks_to_send = (n.contains("отправь") || n.contains("отправить"))
        && !n.contains("не отправ");
    if asks_to_send {
        return None;
    }

    // 1. Direct "guide" (highlight only, no click)
    if [
        "подсвети ",
        "покажи где ",
        "где находится кнопка ",
        "где кнопка ",
        "найди на экране и покажи ",
    ]
    .iter()
    .any(|p| n.starts_with(p) || n.contains(p))
        && !n.contains("нажми")
        && !n.contains("кликни")
    {
        return Some("guide");
    }

    // 2. Direct "ask_screen" (read/explain what is currently visible on screen)
    if command_needs_screen_reading(&n) {
        return Some("ask_screen");
    }

    // 3. Direct "vision" (single-target click AFTER Tier 0.5 local UIA+OCR already missed!)
    // Supports natural multi-word Russian icon/button descriptions up to 14 words (e.g. "Нажми зелёный значок запуска треугольник в правом верхнем углу")
    // AND pre-focused window-scoped clicks ("В окне DataForge Studio Pro нажми значок шестерёнки...")!
    let is_single_click_cmd = [
        "нажми кнопку ",
        "нажми на кнопку ",
        "кликни по кнопке ",
        "кликни на кнопку ",
        "нажми на ",
        "нажми ",
        "кликни по ",
        "кликни на ",
        "кликни ",
        "открой вкладку ",
        "открой меню ",
    ]
    .iter()
    .any(|p| n.starts_with(p))
        || ((n.starts_with("в окне ") || n.starts_with("в программе "))
            && (n.contains(" нажми ") || n.contains(" кликни ")));
    let has_compound_action = [
        " и ",
        " напиши ",
        " введи ",
        " напечатай ",
        " скачай ",
        " скопируй ",
        " заполни ",
        " поставь галочк",
    ]
    .iter()
    .any(|k| n.contains(k));
    let word_count = n.split_whitespace().count();
    if is_single_click_cmd && !has_compound_action && word_count <= 14 {
        return Some("vision");
    }

    None
}

/// First-Principles Sparse-UIA / Canvas-Body Offline OCR Auto-Augmentation:
/// Runs bundled offline `eslav_PP-OCRv5` ONNX on the active window (~250ms, 0 tokens, native 1:1 DPI)
/// when COM UIA yields <6 real content nodes OR when `force_ocr` is requested for screen/chat reading
/// on apps whose toolbar has >=6 UIA buttons but whose main pane is custom Canvas/Qt (Telegram, 1C, PDF).
fn augment_uia_with_local_ocr(
    target_hwnd: isize,
    uia_nodes: &mut Vec<UiElementNode>,
    mon: &MonitorGeometry,
    max_total: usize,
    force_ocr: bool,
    background_only: bool,
) -> Option<(usize, u64)> {
    if (!force_ocr && count_content_uia_nodes(uia_nodes) >= 6) || !ocr_local::ocr_status().ready {
        return None;
    }
    if uia_nodes.iter().any(|n| n.role == "ocr_text") {
        return None;
    }
    let (img, cap_rect, cap_ms) = capture_window_rgb_ex(target_hwnd, background_only).ok()?;
    let ocr = ocr_local::recognize_rgb_image(&img, cap_rect.left, cap_rect.top).ok()?;
    let mut added = 0usize;
    let mw = mon.width.max(1) as f64;
    let mh = mon.height.max(1) as f64;

    for b in ocr.boxes {
        if uia_nodes.len() >= max_total {
            break;
        }
        let low = b.text.to_lowercase();
        let dup = uia_nodes.iter().any(|existing| {
            (existing.px_x - b.x).abs() < 18
                && (existing.px_y - b.y).abs() < 14
                && existing.name.to_lowercase() == low
        });
        if dup {
            continue;
        }
        let nx = (((b.x - mon.left) as f64 / mw) * 1000.0)
            .round()
            .clamp(0.0, 1000.0) as i32;
        let ny = (((b.y - mon.top) as f64 / mh) * 1000.0)
            .round()
            .clamp(0.0, 1000.0) as i32;
        let id = uia_nodes.len() + 1;
        uia_nodes.push(UiElementNode {
            id,
            role: "ocr_text".to_string(),
            name: b.text,
            value: String::new(),
            x: nx,
            y: ny,
            px_x: b.x,
            px_y: b.y,
            w: b.w,
            h: b.h,
        });
        added += 1;
    }
    Some((added, cap_ms + ocr.total_ms))
}

pub fn capture_speculative_snapshot(
    external_hwnd: isize,
    external_title: &str,
    guard: &PrivacyGuard,
    capture_screen: bool,
    background_only: bool,
) -> PreCaptureSnapshot {
    let verdict = guard.can_capture(external_title);
    if !verdict.allowed {
        return PreCaptureSnapshot {
            captured_at: Instant::now(),
            hwnd: external_hwnd,
            window_title: external_title.to_string(),
            uia_elements: Vec::new(),
            uia_ms: 0,
            screen: None,
            excel_summary: None,
        };
    }
    let (mut uia_elements, mut uia_ms) = collect_uia_tree(external_hwnd, 48);
    if count_content_uia_nodes(&uia_elements) < 6 {
        let mon = get_monitor_for_window(external_hwnd);
        if let Some((_added, ocr_ms)) = augment_uia_with_local_ocr(
            external_hwnd,
            &mut uia_elements,
            &mon,
            128,
            false,
            background_only,
        ) {
            uia_ms += ocr_ms;
        }
    }
    let screen = if capture_screen {
        let cap_dim = if external_hwnd != 0 { 640 } else { 800 };
        capture_region_with_som_jpeg_b64_ex(
            external_hwnd,
            &uia_elements,
            cap_dim,
            58,
            background_only,
        )
        .ok()
    } else {
        None
    };
    let low_title = external_title.to_lowercase();
    let excel_summary =
        if low_title.contains("excel") || low_title.contains(".xlsx") || low_title.contains(".xls") {
            inspect_active_excel()
        } else {
            None
        };
    PreCaptureSnapshot {
        captured_at: Instant::now(),
        hwnd: external_hwnd,
        window_title: external_title.to_string(),
        uia_elements,
        uia_ms,
        screen,
        excel_summary,
    }
}

fn norm_ru(s: &str) -> String {
    s.trim()
        .trim_end_matches(|c: char| matches!(c, '.' | '!' | '?' | ',' | ';' | ':'))
        .trim()
        .to_lowercase()
        .replace('ё', "е")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn resolve_standard_windows_app(app: &str) -> Option<(&'static str, &'static [&'static str], &'static str)> {
    let raw = norm_ru(app);
    let key = raw.trim_end_matches(".exe").trim();
    if key.contains("калькулятор") || key == "calc" || key == "calculator" {
        Some(("calc.exe", &[], "Калькулятор"))
    } else if key.contains("блокнот") || key == "notepad" {
        Some(("notepad.exe", &[], "Блокнот"))
    } else if key.contains("проводник") || key.contains("explorer") {
        Some(("explorer.exe", &[], "Проводник"))
    } else if key.contains("диспетчер") || key == "taskmgr" {
        Some(("taskmgr.exe", &[], "Диспетчер задач"))
    } else if key.contains("настройк") || key.contains("параметр") || key == "settings" || key == "ms-settings" {
        Some(("cmd.exe", &["/c", "start", "ms-settings:"], "Параметры Windows"))
    } else if key.contains("часы") || key == "clock" || key == "alarms" || key == "ms-clock" {
        Some(("cmd.exe", &["/c", "start", "ms-clock:"], "Часы Windows"))
    } else if key.contains("терминал") || key.contains("powershell") || key == "wt" || key == "cmd" {
        Some(("powershell.exe", &[], "Терминал PowerShell"))
    } else if key.contains("эксель") || key.contains("excel") {
        Some(("cmd.exe", &["/c", "start", "excel"], "Microsoft Excel"))
    } else if key.contains("ворд") || key.contains("word") || key == "winword" {
        Some(("cmd.exe", &["/c", "start", "winword"], "Microsoft Word"))
    } else if key.contains("libreoffice") || key.contains("soffice") {
        Some(("cmd.exe", &["/c", "start", "soffice"], "LibreOffice"))
    } else if key == "vlc" || key.contains("vlc media") {
        Some(("cmd.exe", &["/c", "start", "vlc"], "VLC"))
    } else if key == "gimp" {
        Some(("cmd.exe", &["/c", "start", "gimp"], "GIMP"))
    } else if key.contains("хром") || key.contains("chrome") {
        Some(("cmd.exe", &["/c", "start", "chrome"], "Google Chrome"))
    } else if key.contains("яндекс") || key.contains("yandex") {
        Some(("cmd.exe", &["/c", "start", "browser"], "Яндекс Браузер"))
    } else if key.contains("вскод") || key.contains("vscode") || key.contains("vs code") || key == "code" {
        Some(("cmd.exe", &["/c", "start", "code"], "VS Code"))
    } else if key.contains("1с") || key.contains("1c") || key == "1cv8" {
        Some(("cmd.exe", &["/c", "start", "1cv8"], "1С:Предприятие"))
    } else if key.contains("edge") || key.contains("эдж") || key == "msedge" {
        Some(("cmd.exe", &["/c", "start", "msedge"], "Microsoft Edge"))
    } else if key.contains("paint") || key.contains("пейнт") || key.contains("рисовал") || key == "mspaint" {
        Some(("cmd.exe", &["/c", "start", "", "mspaint"], "Paint"))
    } else if key.contains("powerpoint") || key.contains("презентац") || key == "powerpnt" {
        Some(("cmd.exe", &["/c", "start", "powerpnt"], "Microsoft PowerPoint"))
    } else if key.contains("outlook") || key.contains("почт") {
        Some(("cmd.exe", &["/c", "start", "outlook"], "Outlook"))
    } else if key.contains("whatsapp") || key.contains("ватсап") {
        Some(("cmd.exe", &["/c", "start", "whatsapp://"], "WhatsApp"))
    } else if key.contains("discord") || key.contains("дискорд") {
        Some(("cmd.exe", &["/c", "start", "discord://"], "Discord"))
    } else {
        None
    }
}

fn find_installed_app_exe(app_kind: &str) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    match app_kind {
        "chrome" => {
            candidates.push(PathBuf::from(r"C:\Program Files\Google\Chrome\Application\chrome.exe"));
            candidates.push(PathBuf::from(r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe"));
            if let Ok(local) = std::env::var("LOCALAPPDATA") {
                candidates.push(PathBuf::from(local).join(r"Google\Chrome\Application\chrome.exe"));
            }
            if let Ok(p) = which::which("chrome") {
                candidates.push(p);
            }
        }
        "msedge" => {
            candidates.push(PathBuf::from(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"));
            candidates.push(PathBuf::from(r"C:\Program Files\Microsoft\Edge\Application\msedge.exe"));
            if let Ok(p) = which::which("msedge") {
                candidates.push(p);
            }
        }
        "vscode" => {
            if let Ok(p) = which::which("code") {
                // code.cmd lives in `<VSCode>\bin\code.cmd`; sibling parent has `Code.exe`
                if let Some(code_exe) = p.parent().and_then(|b| b.parent()).map(|r| r.join("Code.exe")) {
                    if code_exe.is_file() {
                        candidates.push(code_exe);
                    }
                }
            }
            if let Ok(local) = std::env::var("LOCALAPPDATA") {
                candidates.push(PathBuf::from(&local).join(r"Programs\Microsoft VS Code\Code.exe"));
                candidates.push(PathBuf::from(&local).join(r"Programs\Microsoft VS Code\Microsoft VS Code\Code.exe"));
            }
            candidates.push(PathBuf::from(r"C:\Program Files\Microsoft VS Code\Code.exe"));
        }
        "code" | "code_cli" => {
            if let Ok(p) = which::which("code") {
                candidates.push(p);
            }
            if let Ok(local) = std::env::var("LOCALAPPDATA") {
                candidates.push(PathBuf::from(&local).join(r"Programs\Microsoft VS Code\bin\code.cmd"));
            }
            candidates.push(PathBuf::from(r"C:\Program Files\Microsoft VS Code\bin\code.cmd"));
        }
        "notepad" => {
            candidates.push(PathBuf::from(r"C:\Windows\System32\notepad.exe"));
        }
        "explorer" => {
            candidates.push(PathBuf::from(r"C:\Windows\explorer.exe"));
        }
        "powershell" => {
            candidates.push(PathBuf::from(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"));
        }
        "python" => {
            if let Ok(env_py) = std::env::var("SKYDIVE_PYTHON_EXE") {
                let p = PathBuf::from(env_py.trim());
                if p.is_file() {
                    candidates.push(p);
                }
            }
            for bin_name in ["python", "python3"] {
                if let Ok(p) = which::which(bin_name) {
                    // Skip Windows Store 0-byte reparse stubs (`Microsoft\WindowsApps\python*.exe`) that exit 9009,
                    // AND skip LibreOffice's embedded minimal Python (which lacks third-party libraries; UNO mode uses it explicitly).
                    let low = p.to_string_lossy().to_ascii_lowercase();
                    if !low.contains("windowsapps") && !low.contains("libreoffice") {
                        candidates.push(p);
                    }
                }
            }
            if let Ok(local) = std::env::var("LOCALAPPDATA") {
                for ver in ["Python313", "Python312", "Python311", "Python310", "Python39"] {
                    candidates.push(PathBuf::from(&local).join(format!("Programs\\Python\\{ver}\\python.exe")));
                }
            }
            for ver in ["Python313", "Python312", "Python311", "Python310", "Python39"] {
                candidates.push(PathBuf::from(format!("C:\\{ver}\\python.exe")));
            }
        }
        "soffice" | "libreoffice" => {
            if let Ok(env_lo) = std::env::var("SKYDIVE_LIBREOFFICE_EXE") {
                let p = PathBuf::from(env_lo.trim());
                if p.is_file() {
                    candidates.push(p);
                }
            }
            candidates.push(PathBuf::from(r"C:\Program Files\LibreOffice\program\soffice.com"));
            candidates.push(PathBuf::from(r"C:\Program Files\LibreOffice\program\soffice.exe"));
            candidates.push(PathBuf::from(r"C:\Program Files (x86)\LibreOffice\program\soffice.com"));
            candidates.push(PathBuf::from(r"C:\Program Files (x86)\LibreOffice\program\soffice.exe"));
            if let Ok(p) = which::which("soffice") {
                candidates.push(p);
            }
        }
        "vlc" => {
            if let Ok(env_vlc) = std::env::var("SKYDIVE_VLC_EXE") {
                let p = PathBuf::from(env_vlc.trim());
                if p.is_file() {
                    candidates.push(p);
                }
            }
            candidates.push(PathBuf::from(r"C:\Program Files\VideoLAN\VLC\vlc.exe"));
            candidates.push(PathBuf::from(r"C:\Program Files (x86)\VideoLAN\VLC\vlc.exe"));
            if let Ok(p) = which::which("vlc") {
                candidates.push(p);
            }
        }
        "ffmpeg" => {
            if let Ok(env_ff) = std::env::var("SKYDIVE_FFMPEG_EXE") {
                let p = PathBuf::from(env_ff.trim());
                if p.is_file() {
                    candidates.push(p);
                }
            }
            if let Ok(p) = which::which("ffmpeg") {
                candidates.push(p);
            }
        }
        "ffprobe" => {
            if let Ok(env_fp) = std::env::var("SKYDIVE_FFPROBE_EXE") {
                let p = PathBuf::from(env_fp.trim());
                if p.is_file() {
                    candidates.push(p);
                }
            }
            if let Ok(p) = which::which("ffprobe") {
                candidates.push(p);
            }
        }
        _ => {}
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn bg_isolated_profile_dir(app_slug: &str, env_override: &str) -> PathBuf {
    if let Ok(val) = std::env::var(env_override) {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            let _ = std::fs::create_dir_all(&p);
            return p;
        }
    }
    let base = dirs::data_local_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("ru-skydive")
        .join("bg_profiles")
        .join(app_slug);
    let _ = std::fs::create_dir_all(&base);
    base
}

fn resolve_hidden_desktop_command(app: &str, extra_arg: Option<&str>) -> Option<(String, &'static str)> {
    let raw = norm_ru(app);
    let key = raw.trim_end_matches(".exe").trim();
    let arg_part = extra_arg
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| format!(" \"{}\"", s.replace('"', "")))
        .unwrap_or_default();
    if key.contains("блокнот") || key == "notepad" {
        let exe = find_installed_app_exe("notepad")
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "notepad.exe".into());
        Some((format!("\"{exe}\"{arg_part}"), "Блокнот"))
    } else if key.contains("терминал") || key.contains("powershell") || key == "cmd" {
        let exe = find_installed_app_exe("powershell")
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "powershell.exe".into());
        Some((format!("\"{exe}\""), "PowerShell"))
    } else if key.contains("проводник") || key.contains("explorer") {
        let exe = find_installed_app_exe("explorer")
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "explorer.exe".into());
        if let Some(clean_arg) = extra_arg.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            Some((
                format!("\"{exe}\" /separate,\"{}\"", clean_arg.replace('"', "")),
                "Проводник",
            ))
        } else {
            Some((format!("\"{exe}\" /separate"), "Проводник"))
        }
    } else if key.contains("хром") || key.contains("chrome") {
        let exe = find_installed_app_exe("chrome")?;
        let prof = bg_isolated_profile_dir("chrome", "SKYDIVE_BG_CHROME_PROFILE");
        Some((
            format!(
                "\"{}\" --user-data-dir=\"{}\" --no-first-run --no-default-browser-check --force-renderer-accessibility --window-size=1280,860{}",
                exe.display(),
                prof.display(),
                arg_part
            ),
            "Google Chrome",
        ))
    } else if key.contains("edge") || key.contains("эдж") || key == "msedge" {
        let exe = find_installed_app_exe("msedge")?;
        let prof = bg_isolated_profile_dir("msedge", "SKYDIVE_BG_EDGE_PROFILE");
        Some((
            format!(
                "\"{}\" --user-data-dir=\"{}\" --no-first-run --no-default-browser-check --force-renderer-accessibility --window-size=1280,860{}",
                exe.display(),
                prof.display(),
                arg_part
            ),
            "Microsoft Edge",
        ))
    } else if key.contains("вскод") || key.contains("vscode") || key.contains("vs code") || key == "code" {
        let exe = find_installed_app_exe("vscode")?;
        let prof = bg_isolated_profile_dir("vscode", "SKYDIVE_BG_VSCODE_PROFILE");
        Some((
            format!(
                "\"{}\" --user-data-dir=\"{}\" --new-window{}",
                exe.display(),
                prof.display(),
                arg_part
            ),
            "VS Code",
        ))
    } else if key.contains("libreoffice") || key == "soffice" || key == "scalc" || key == "swriter" {
        let exe = find_installed_app_exe("soffice")?;
        let gui_exe = if exe.extension().and_then(|e| e.to_str()).unwrap_or("").eq_ignore_ascii_case("com") {
            let sibling = exe.with_extension("exe");
            if sibling.is_file() { sibling } else { exe }
        } else {
            exe
        };
        Some((format!("\"{}\" --norestore{}", gui_exe.display(), arg_part), "LibreOffice"))
    } else if key == "vlc" || key.contains("vlc media") {
        let exe = find_installed_app_exe("vlc")?;
        Some((format!("\"{}\"{arg_part}", exe.display()), "VLC"))
    } else if key.contains("эксель") || key.contains("excel") {
        Some(("excel.exe".into(), "Microsoft Excel"))
    } else if key.contains("ворд") || key.contains("word") || key == "winword" {
        Some(("winword.exe".into(), "Microsoft Word"))
    } else {
        None
    }
}

fn open_url_on_hidden_desktop(url: &str) -> Result<String, String> {
    let (cmd_line, browser_q) = resolve_hidden_desktop_command("chrome", Some(url))
        .map(|(c, _)| (c, "chrome"))
        .or_else(|| resolve_hidden_desktop_command("msedge", Some(url)).map(|(c, _)| (c, "edge")))
        .ok_or_else(|| "Не найден браузер (Chrome/Edge) для фонового открытия URL.".to_string())?;
    let _pid = spawn_process_on_hidden_desktop(&cmd_line)?;
    for _ in 0..26 {
        std::thread::sleep(Duration::from_millis(100));
        if let Ok((h, label)) =
            with_desktop_context(true, || find_window_by_title_no_focus(browser_q))
        {
            if h != 0 {
                return Ok(format!("open_app_hidden({h}) -> {label}"));
            }
        }
    }
    Ok(format!(
        "open_app_hidden(0) -> {} (WinSta0\\SkydiveBg)",
        url.chars().take(72).collect::<String>()
    ))
}

fn is_uwp_only_app_name(app: &str) -> bool {
    let raw = norm_ru(app);
    let key = raw.trim_end_matches(".exe").trim();
    key.contains("калькулятор")
        || key == "calc"
        || key == "calculator"
        || key.contains("настройк")
        || key.contains("параметр")
        || key == "settings"
        || key == "ms-settings"
        || key.contains("часы")
        || key == "clock"
        || key == "alarms"
        || key == "ms-clock"
}

/// First-Principles Concurrency Safety Classifier for Batch Tool `exec_mode: "parallel"`.
/// Only truly independent, non-focus-competing actions may execute concurrently across threads.
pub fn is_parallel_safe_action(act: &serde_json::Value, background_mode: bool) -> bool {
    // Defensive Schema Normalization: accept canonical `{"action":"foo","k":"v"}` as well as
    // `{"name":"foo",...}`, `{"tool":"foo",...}`, or `{"foo":{"k":"v"}}` emitted by any LLM!
    let normalized_act: serde_json::Value = if act.get("action").and_then(|v| v.as_str()).is_some() {
        act.clone()
    } else if let Some(obj) = act.as_object() {
        if let Some(alt_name) = obj
            .get("name")
            .or_else(|| obj.get("tool"))
            .or_else(|| obj.get("type"))
            .and_then(|v| v.as_str())
        {
            let mut m = obj.clone();
            if let Some(inner) = obj.get("arguments").or_else(|| obj.get("args")).and_then(|v| v.as_object()) {
                for (k, v) in inner {
                    m.entry(k.clone()).or_insert_with(|| v.clone());
                }
            }
            m.insert("action".into(), serde_json::json!(alt_name));
            serde_json::Value::Object(m)
        } else if obj.len() == 1 {
            let (k, v) = obj.iter().next().unwrap();
            let mut m = v.as_object().cloned().unwrap_or_default();
            m.insert("action".into(), serde_json::json!(k));
            serde_json::Value::Object(m)
        } else {
            act.clone()
        }
    } else {
        act.clone()
    };
    let act = &normalized_act;
    let kind = act.get("action").and_then(|v| v.as_str()).unwrap_or("");
    match kind {
        "fetch_web" | "search_docs" | "inspect_app_schema" | "inspect_image" | "read_file"
        | "list_files" | "write_file" | "mkdir" | "move_path" | "copy_path" | "zip_path"
        | "set_file_attributes" | "create_shortcut" | "edit_text_file" | "patch_json_file"
        | "reg_query" | "reg_set" | "create_report" | "create_document" | "calculate" => true,
        // COM UIA ValuePattern writes directly to independent child controls without moving mouse/focus!
        "uia_set_value" | "set_value" => background_mode,
        _ => false,
    }
}

/// Pure-Rust zero-steal exact Gregorian calendar & arithmetic engine (matches Windows Calculator!).
fn is_leap_year(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0)
}

fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if is_leap_year(y) { 29 } else { 28 },
        _ => 30,
    }
}

/// Howard Hinnant civil-from/to-days (exact Gregorian Julian Day offset, valid for all years).
fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = (y as i64) - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m_adj = if m > 2 { m - 3 } else { m + 9 } as u64;
    let doy = (153 * m_adj + 2) / 5 + (d as u64) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + (doe as i64) - 719468
}

fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    (y as i32, m as u32, d as u32)
}

fn parse_iso_date(raw: &str) -> Result<(i32, u32, u32), String> {
    let s = raw.trim();
    let parts: Vec<&str> = s.split(['-', '/', '.']).collect();
    if parts.len() != 3 {
        return Err(format!("Ожидалась дата YYYY-MM-DD, получено «{raw}»"));
    }
    let a: i32 = parts[0].trim().parse().map_err(|_| format!("Неверная дата «{raw}»"))?;
    let b: u32 = parts[1].trim().parse().map_err(|_| format!("Неверная дата «{raw}»"))?;
    let c: u32 = parts[2].trim().parse().map_err(|_| format!("Неверная дата «{raw}»"))?;
    let (y, m, d) = if a >= 1000 {
        (a, b, c)
    } else if c >= 1000 {
        // DD.MM.YYYY, unambiguous DD/MM/YYYY (day > 12), or MM/DD/YYYY (prefer ISO YYYY-MM-DD in prompt!)
        if s.contains('.') || (a > 12 && b <= 12) {
            (c as i32, b, a as u32)
        } else {
            (c as i32, a as u32, b)
        }
    } else {
        return Err(format!("Укажите год в формате YYYY-MM-DD: «{raw}»"));
    };
    if !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m) {
        return Err(format!("Некорректная календарная дата: {y}-{m:02}-{d:02}"));
    }
    Ok((y, m, d))
}

pub fn compute_date_diff_exact(from_raw: &str, to_raw: &str) -> Result<(String, i64), String> {
    let mut a = parse_iso_date(from_raw)?;
    let mut b = parse_iso_date(to_raw)?;
    let da = days_from_civil(a.0, a.1, a.2);
    let db = days_from_civil(b.0, b.1, b.2);
    let total_days = (db - da).abs();
    if da > db {
        std::mem::swap(&mut a, &mut b);
    }
    // Exact Windows Calculator calendar breakdown: advance full years, then full months, then weeks + days
    let mut years = b.0 - a.0;
    let mut months = (b.1 as i32) - (a.1 as i32);
    let mut rem_days = (b.2 as i32) - (a.2 as i32);
    if rem_days < 0 {
        months -= 1;
        let (prev_y, prev_m) = if b.1 == 1 { (b.0 - 1, 12) } else { (b.0, b.1 - 1) };
        let dim = days_in_month(prev_y, prev_m) as i32;
        // Clamp anchor day if start day exceeded previous month's length (e.g. Jan 31 -> Feb 28)
        let anchor_d = (a.2 as i32).min(dim);
        rem_days = (dim - anchor_d) + (b.2 as i32);
    }
    if months < 0 {
        years -= 1;
        months += 12;
    }
    let weeks = rem_days / 7;
    let days = rem_days % 7;

    let mut segs: Vec<String> = Vec::new();
    if years > 0 {
        segs.push(format!("{years} {}", if years == 1 { "year" } else { "years" }));
    }
    if months > 0 {
        segs.push(format!("{months} {}", if months == 1 { "month" } else { "months" }));
    }
    if weeks > 0 {
        segs.push(format!("{weeks} {}", if weeks == 1 { "week" } else { "weeks" }));
    }
    if days > 0 || segs.is_empty() {
        segs.push(format!("{days} {}", if days == 1 { "day" } else { "days" }));
    }
    let breakdown = segs.join(", ");
    Ok((breakdown, total_days))
}

fn eval_math_expr(expr: &str) -> Result<f64, String> {
    let bytes: Vec<u8> = expr
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    let mut pos = 0usize;
    fn parse_add(b: &[u8], p: &mut usize) -> Result<f64, String> {
        let mut lhs = parse_mul(b, p)?;
        while *p < b.len() {
            match b[*p] {
                b'+' => { *p += 1; lhs += parse_mul(b, p)?; }
                b'-' => { *p += 1; lhs -= parse_mul(b, p)?; }
                _ => break,
            }
        }
        Ok(lhs)
    }
    fn parse_mul(b: &[u8], p: &mut usize) -> Result<f64, String> {
        let mut lhs = parse_pow(b, p)?;
        while *p < b.len() {
            match b[*p] {
                b'*' => { *p += 1; lhs *= parse_pow(b, p)?; }
                b'/' => {
                    *p += 1;
                    let rhs = parse_pow(b, p)?;
                    if rhs == 0.0 { return Err("Деление на ноль.".into()); }
                    lhs /= rhs;
                }
                _ => break,
            }
        }
        Ok(lhs)
    }
    fn parse_pow(b: &[u8], p: &mut usize) -> Result<f64, String> {
        let base = parse_unary(b, p)?;
        if *p < b.len() && b[*p] == b'^' {
            *p += 1;
            let exp = parse_pow(b, p)?;
            Ok(base.powf(exp))
        } else {
            Ok(base)
        }
    }
    fn parse_unary(b: &[u8], p: &mut usize) -> Result<f64, String> {
        if *p < b.len() && b[*p] == b'-' {
            *p += 1;
            return Ok(-parse_unary(b, p)?);
        }
        if *p < b.len() && b[*p] == b'+' {
            *p += 1;
            return parse_unary(b, p);
        }
        if *p < b.len() && b[*p] == b'(' {
            *p += 1;
            let v = parse_add(b, p)?;
            if *p >= b.len() || b[*p] != b')' {
                return Err("Незакрытая скобка в выражении.".into());
            }
            *p += 1;
            return Ok(v);
        }
        let start = *p;
        while *p < b.len() && (b[*p].is_ascii_digit() || b[*p] == b'.') {
            *p += 1;
        }
        if *p == start {
            return Err("Некорректный токен в математическом выражении.".into());
        }
        let s = std::str::from_utf8(&b[start..*p]).map_err(|_| "UTF-8 error")?;
        s.parse::<f64>().map_err(|_| format!("Некорректное число «{s}»"))
    }
    let val = parse_add(&bytes, &mut pos)?;
    if pos != bytes.len() {
        return Err(format!("Лишние символы в выражении «{expr}»"));
    }
    Ok(val)
}

fn launch_windows_app(app: &str) -> Result<String, String> {
    let raw = norm_ru(app);
    let key = raw.trim_end_matches(".exe").trim();
    if key.contains("телеграм") || key == "tg" || key == "telegram" {
        if let Ok(matched) = focus_window_by_title("telegram") {
            return Ok(format!("Переключился на Telegram («{matched}»)"));
        }
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(appdata) = std::env::var("APPDATA") {
            candidates.push(PathBuf::from(appdata).join("Telegram Desktop").join("Telegram.exe"));
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            candidates.push(
                PathBuf::from(local)
                    .join("Programs")
                    .join("Telegram Desktop")
                    .join("Telegram.exe"),
            );
        }
        candidates.push(PathBuf::from(r"C:\Program Files\Telegram Desktop\Telegram.exe"));
        for exe in candidates {
            if exe.is_file() {
                Command::new(&exe)
                    .spawn()
                    .map_err(|e| format!("Не удалось запустить Telegram Desktop: {e}"))?;
                return Ok("Запустил Telegram Desktop".into());
            }
        }
        let mut cmd = Command::new("cmd.exe");
        cmd.args(["/c", "start", "tg://"]);
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd.spawn()
            .map_err(|e| format!("Не удалось открыть Telegram: {e}"))?;
        return Ok("Открыл Telegram".into());
    }

    let Some((bin, args, label)) = resolve_standard_windows_app(app) else {
        return Err(format!("Неизвестное приложение «{app}»"));
    };

    let mut cmd = Command::new(bin);
    cmd.args(args);
    #[cfg(windows)]
    if bin == "cmd.exe" {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.spawn()
        .map_err(|e| format!("Не удалось открыть {label}: {e}"))?;
    Ok(format!("Открыл {label}"))
}

fn open_search_url(engine: &str, query: &str, background_mode: bool) -> Result<String, String> {
    let encoded: String = query
        .trim()
        .bytes()
        .flat_map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                vec![b as char]
            }
            b' ' => vec!['+'],
            _ => format!("%{b:02X}").chars().collect(),
        })
        .collect();
    let url = match engine.trim().to_ascii_lowercase().as_str() {
        "ozon" | "озон" => format!("https://www.ozon.ru/search/?text={encoded}"),
        "wb" | "wildberries" | "вб" => {
            format!("https://www.wildberries.ru/catalog/0/search.aspx?search={encoded}")
        }
        "avito" | "авито" => format!("https://www.avito.ru/all?q={encoded}"),
        "kinopoisk" | "кинопоиск" => {
            format!("https://www.kinopoisk.ru/index.php?kp_query={encoded}")
        }
        "maps" | "карты" => format!("https://yandex.ru/maps/?text={encoded}"),
        "2gis" | "2гис" => format!("https://2gis.ru/search/{encoded}"),
        "youtube" | "ютуб" => format!("https://www.youtube.com/results?search_query={encoded}"),
        "github" => format!("https://github.com/search?q={encoded}"),
        "google" | "гугл" => format!("https://www.google.com/search?q={encoded}"),
        _ => format!("https://yandex.ru/search/?text={encoded}"),
    };
    if background_mode {
        let _ = open_url_on_hidden_desktop(&url)?;
        return Ok(format!("Открыл поиск в фоне ({engine}): «{query}»"));
    }
    open::that(&url).map_err(|e| format!("Не удалось открыть браузер: {e}"))?;
    Ok(format!("Открыл поиск ({engine}): «{query}»"))
}

/// Tier 0 (<15ms, 0 tokens): Unambiguous local OS commands & saved 0-token workflows.
/// First-Principles Rule: ONLY matches zero-ambiguity commands (never hijacks conversational intent like "напиши ...").
pub fn try_tier0_local_command(
    command: &str,
    external_hwnd: isize,
    background_mode: bool,
) -> Option<ExecutionReport> {
    let t0 = Instant::now();
    // 1. Check user-saved 0-token workflows first
    if let Some(wf) = find_workflow_by_phrase(command) {
        return Some(replay_saved_workflow(&wf, external_hwnd, background_mode));
    }

    let n = norm_ru(command);
    if n.is_empty() {
        return None;
    }

    // 2. Exact unambiguous app launches
    for (triggers, app_key) in [
        (&["открой калькулятор", "запусти калькулятор", "калькулятор"][..], "калькулятор"),
        (&["открой блокнот", "запусти блокнот", "блокнот"][..], "блокнот"),
        (&["открой проводник", "открой файлы", "проводник"][..], "проводник"),
        (&["открой диспетчер задач", "диспетчер задач"][..], "диспетчер"),
        (&["открой настройки windows", "открой параметры", "параметры windows"][..], "настройки"),
        (&["открой терминал", "открой powershell", "запусти терминал"][..], "терминал"),
        (&["открой эксель", "открой excel", "запусти excel", "запусти эксель"][..], "excel"),
        (&["открой ворд", "открой word", "запусти word"][..], "word"),
        (&["открой powerpoint", "открой презентацию"][..], "powerpoint"),
        (&["открой хром", "открой chrome", "запусти chrome"][..], "chrome"),
        (&["открой яндекс браузер", "открой яндекс", "запусти яндекс"][..], "yandex"),
        (&["открой edge", "открой эдж"][..], "edge"),
        (&["открой телеграм", "открой telegram", "запусти телеграм"][..], "telegram"),
        (&["открой вскод", "открой vscode", "открой vs code"][..], "vscode"),
        (&["открой 1с", "запусти 1с", "открой 1c"][..], "1с"),
        (&["открой paint", "открой пейнт"][..], "paint"),
        (&["открой outlook", "открой почту"][..], "outlook"),
        (&["открой whatsapp", "открой ватсап"][..], "whatsapp"),
        (&["открой discord", "открой дискорд"][..], "discord"),
    ] {
        if triggers.iter().any(|t| n == *t) {
            let res = if background_mode {
                if let Some((cmd_line, label_ru)) = resolve_hidden_desktop_command(app_key, None) {
                    spawn_process_on_hidden_desktop(&cmd_line)
                        .map(|_| format!("Запустил {label_ru} на скрытом рабочем столе (0 перехвата фокуса)"))
                } else {
                    Err(format!("Приложение «{app_key}» не поддерживает фоновый запуск без перехвата фокуса."))
                }
            } else {
                launch_windows_app(app_key)
            };
            let elapsed = t0.elapsed().as_millis() as u64;
            return Some(ExecutionReport {
                ok: res.is_ok(),
                tier: "local_0tok".into(),
                transcript: command.to_string(),
                reply_ru: res.unwrap_or_else(|e| e),
                needs_user_reply: false,
                capture_ms: 0,
                ttft_ms: 0,
                llm_ms: 0,
                exec_ms: elapsed,
                total_ms: elapsed,
                active_window: String::new(),
                steps_count: 1,
                recorded_steps: vec![WorkflowStep {
                    action: "open_app".into(),
                    app: app_key.into(),
                    x: None,
                    y: None,
                    text: String::new(),
                    combo: String::new(),
                    url: String::new(),
                    title: String::new(),
                    delta: 0,
                    reason: command.into(),
                    risky: false,
                }],
                artifacts: Vec::new(),
                trace: vec![format!("tier0: open_app({app_key})")],
            });
        }
    }

    // 3. Instant Russian marketplace & web search patterns
    for (prefixes, engine) in [
        (
            &[
                "открой ozon и найди ",
                "открой озон и найди ",
                "найди на озон ",
                "найди на озоне ",
                "найди на ozon ",
            ][..],
            "ozon",
        ),
        (
            &[
                "открой wb и найди ",
                "открой wildberries и найди ",
                "найди на wb ",
                "найди на вб ",
                "найди на wildberries ",
            ][..],
            "wb",
        ),
        (&["найди на авито ", "найди на avito ", "открой авито и найди "][..], "avito"),
        (&["найди на кинопоиске ", "кинопоиск "][..], "kinopoisk"),
        (&["найди на картах ", "яндекс карты ", "покажи на карте "][..], "maps"),
        (&["найди в 2гис ", "2гис "][..], "2gis"),
        (
            &[
                "открой яндекс и найди ",
                "найди в яндексе ",
                "поищи в яндексе ",
                "яндекс ",
            ][..],
            "yandex",
        ),
        (&["найди в google ", "найди в гугле ", "погугли "][..], "google"),
        (&["найди на youtube ", "найди на ютубе ", "включи на ютубе "][..], "youtube"),
        (&["найди на github ", "найди на гитхабе "][..], "github"),
    ] {
        for pref in prefixes {
            if let Some(q) = n.strip_prefix(pref) {
                let query = q.trim();
                if !query.is_empty() {
                    let res = open_search_url(engine, query, background_mode);
                    let elapsed = t0.elapsed().as_millis() as u64;
                    return Some(ExecutionReport {
                        ok: res.is_ok(),
                        tier: "local_0tok".into(),
                        transcript: command.to_string(),
                        reply_ru: res.unwrap_or_else(|e| e),
                        needs_user_reply: false,
                        capture_ms: 0,
                        ttft_ms: 0,
                        llm_ms: 0,
                        exec_ms: elapsed,
                        total_ms: elapsed,
                        active_window: String::new(),
                        steps_count: 1,
                        recorded_steps: Vec::new(),
                        artifacts: Vec::new(),
                        trace: vec![format!("tier0: search({engine}, {query})")],
                    });
                }
            }
        }
    }

    // 4. Explicit literal keyboard dictation ONLY ("введи текст ...", "напечатай текст ...")
    // First-Principles: ambiguous "напиши ..." always goes to the Conversational AI Brain!
    let raw_trim = command.trim();
    for pref in ["введи текст ", "напечатай текст "] {
        if n.starts_with(pref) {
            let char_skip = pref.chars().count();
            let text_to_type: String = raw_trim.chars().skip(char_skip).collect();
            let text_to_type = text_to_type.trim();
            if !text_to_type.is_empty() {
                let res = if background_mode {
                    bg_type_text(external_hwnd, text_to_type)
                } else {
                    let _ = restore_foreground_window(external_hwnd);
                    std::thread::sleep(Duration::from_millis(30));
                    type_russian_text(text_to_type)
                };
                let elapsed = t0.elapsed().as_millis() as u64;
                return Some(ExecutionReport {
                    ok: res.is_ok(),
                    tier: "local_0tok".into(),
                    transcript: command.to_string(),
                    reply_ru: if res.is_ok() {
                        format!(
                            "Напечатал: «{}»",
                            text_to_type.chars().take(52).collect::<String>()
                        )
                    } else {
                        res.unwrap_err()
                    },
                    needs_user_reply: false,
                    capture_ms: 0,
                    ttft_ms: 0,
                    llm_ms: 0,
                    exec_ms: elapsed,
                    total_ms: elapsed,
                    active_window: String::new(),
                    steps_count: 1,
                    recorded_steps: vec![WorkflowStep {
                        action: "type_ru".into(),
                        text: text_to_type.to_string(),
                        x: None,
                        y: None,
                        combo: String::new(),
                        app: String::new(),
                        url: String::new(),
                        title: String::new(),
                        delta: 0,
                        reason: "Быстрый ввод текста".into(),
                        risky: false,
                    }],
                    artifacts: Vec::new(),
                    trace: vec!["tier0: type_ru".into()],
                });
            }
        }
    }

    // 5. Instant window focus ("переключись на ...", "открой окно ...")
    for pref in ["переключись на ", "переключи на ", "открой окно "] {
        if let Some(target) = n.strip_prefix(pref) {
            let target = target.trim();
            if !target.is_empty() {
                let match_res = if background_mode {
                    find_window_by_title_no_focus(target).map(|(_, label)| label)
                } else {
                    focus_window_by_title(target)
                };
                if let Ok(matched) = match_res {
                    let elapsed = t0.elapsed().as_millis() as u64;
                    return Some(ExecutionReport {
                        ok: true,
                        tier: "local_0tok".into(),
                        transcript: command.to_string(),
                        reply_ru: if background_mode {
                            format!("Фоново привязал окно «{matched}»")
                        } else {
                            format!("Переключился на «{matched}»")
                        },
                        needs_user_reply: false,
                        capture_ms: 0,
                        ttft_ms: 0,
                        llm_ms: 0,
                        exec_ms: elapsed,
                        total_ms: elapsed,
                        active_window: matched,
                        steps_count: 1,
                        recorded_steps: vec![WorkflowStep {
                            action: "focus_window".into(),
                            title: target.into(),
                            x: None,
                            y: None,
                            text: String::new(),
                            combo: String::new(),
                            app: String::new(),
                            url: String::new(),
                            delta: 0,
                            reason: command.into(),
                            risky: false,
                        }],
                        artifacts: Vec::new(),
                        trace: vec![format!("tier0: focus_window({target})")],
                    });
                }
            }
        }
    }

    // 6. Instant system, window, browser tab, clipboard, layout & media hotkeys
    let quick_hotkey: Option<(&str, &str)> = match n.as_str() {
        "сверни все окна" | "сверни все" | "покажи рабочий стол" => {
            Some(("win+d", "Свернул все окна"))
        }
        "переключи окно" | "следующее окно" => Some(("alt+tab", "Переключил окно")),
        "окно влево" | "прикрепи влево" => Some(("win+left", "Прикрепил окно влево")),
        "окно вправо" | "прикрепи вправо" => Some(("win+right", "Прикрепил окно вправо")),
        "разверни окно" | "на весь экран" => Some(("win+up", "Развернул окно")),
        "сверни окно" => Some(("win+down", "Свернул окно")),
        "закрой окно" => Some(("alt+f4", "Закрыл активное окно")),
        "новая вкладка" | "открой новую вкладку" => Some(("ctrl+t", "Открыл новую вкладку")),
        "закрой вкладку" => Some(("ctrl+w", "Закрыл вкладку")),
        "верни вкладку" | "восстанови вкладку" => {
            Some(("ctrl+shift+t", "Восстановил закрытую вкладку"))
        }
        "обнови страницу" | "обнови" => Some(("f5", "Обновил страницу")),
        "найди на странице" | "поиск по странице" => {
            Some(("ctrl+f", "Открыл поиск (Ctrl+F)"))
        }
        "сохрани" | "сохрани файл" | "сохранить" => Some(("ctrl+s", "Сохранил (Ctrl+S)")),
        "отмени" | "отмена" => Some(("ctrl+z", "Отменил последнее действие (Ctrl+Z)")),
        "скопируй" | "копировать" => Some(("ctrl+c", "Скопировал в буфер (Ctrl+C)")),
        "вставь" | "вставить" => Some(("ctrl+v", "Вставил из буфера (Ctrl+V)")),
        "выдели все" | "выделить все" => Some(("ctrl+a", "Выделил всё (Ctrl+A)")),
        "сделай скриншот" | "скриншот" => {
            Some(("win+shift+s", "Запустил инструмент скриншота"))
        }
        "переключи раскладку" | "смени язык" | "поменяй раскладку" => {
            Some(("alt+shift", "Переключил раскладку клавиатуры"))
        }
        "сделай громче" | "громче" => Some(("volume_up", "Прибавил громкость")),
        "сделай тише" | "тише" => Some(("volume_down", "Убавил громкость")),
        "выключи звук" | "без звука" => Some(("volume_mute", "Переключил звук")),
        "пауза" | "продолжи музыку" | "стоп музыка" => {
            Some(("media_play_pause", "Пауза / Воспроизведение"))
        }
        "следующий трек" => Some(("media_next", "Следующий трек")),
        "предыдущий трек" => Some(("media_prev", "Предыдущий трек")),
        _ => None,
    };
    if let Some((combo, reply)) = quick_hotkey {
        let res = if background_mode {
            bg_send_hotkey(external_hwnd, combo)
        } else {
            let _ = restore_foreground_window(external_hwnd);
            send_hotkey_combo(combo)
        };
        let elapsed = t0.elapsed().as_millis() as u64;
        return Some(ExecutionReport {
            ok: res.is_ok(),
            tier: "local_0tok".into(),
            transcript: command.to_string(),
            reply_ru: if res.is_ok() {
                reply.into()
            } else {
                res.unwrap_err()
            },
            needs_user_reply: false,
            capture_ms: 0,
            ttft_ms: 0,
            llm_ms: 0,
            exec_ms: elapsed,
            total_ms: elapsed,
            active_window: String::new(),
            steps_count: 1,
            recorded_steps: vec![WorkflowStep {
                action: "hotkey".into(),
                combo: combo.into(),
                x: None,
                y: None,
                text: String::new(),
                app: String::new(),
                url: String::new(),
                title: String::new(),
                delta: 0,
                reason: reply.into(),
                risky: false,
            }],
            artifacts: Vec::new(),
            trace: vec![format!("tier0: hotkey({combo})")],
        });
    }

    None
}

/// RU <-> EN UI control synonym groups for <50ms zero-token COM UIA button clicks.
const RU_EN_UI_SYNONYMS: &[&[&str]] = &[
    &["файл", "file"],
    &["правка", "редактировать", "edit"],
    &["вид", "просмотр", "view"],
    &["сохранить", "save"],
    &["закрыть", "close"],
    &["свернуть", "minimize"],
    &["развернуть", "maximize", "restore"],
    &["настройки", "параметры", "settings", "preferences"],
    &["поиск", "найти", "search", "find"],
    &["отправить", "send", "submit"],
    &["удалить", "delete", "remove"],
    &["отмена", "отменить", "cancel"],
    &["новая вкладка", "new tab"],
    &["загрузки", "downloads"],
    &["история", "history"],
    &["обновить", "refresh", "reload"],
    &["войти", "вход", "sign in", "log in", "login"],
    &["далее", "дальше", "next"],
    &["назад", "back"],
    &["справка", "помощь", "help"],
    &["терминал", "terminal"],
    &["выполнить", "запуск", "run"],
    &["выделение", "selection"],
    &["переход", "go"],
];

fn expand_ui_query_aliases(target: &str) -> Vec<String> {
    let norm = norm_ru(target);
    let mut out = vec![norm.clone()];
    for group in RU_EN_UI_SYNONYMS {
        if group.iter().any(|&w| w == norm) {
            for &w in *group {
                if w != norm {
                    out.push(w.to_string());
                }
            }
        }
    }
    out
}

pub fn extract_local_uia_target_phrase(command: &str) -> Option<String> {
    let n = norm_ru(command);
    for pref in [
        "нажми кнопку ",
        "нажми на кнопку ",
        "кликни по кнопке ",
        "кликни на кнопку ",
        "нажми на ",
        "нажми ",
        "кликни по ",
        "кликни на ",
        "кликни ",
        "открой вкладку ",
        "открой меню ",
        "выбери пункт ",
        "выбери ",
    ] {
        if let Some(rest) = n.strip_prefix(pref) {
            let cleaned = rest
                .trim()
                .trim_matches(|c| c == '«' || c == '»' || c == '"' || c == '\'')
                .trim();
            if !cleaned.is_empty() && cleaned.split_whitespace().count() <= 4 {
                return Some(cleaned.to_string());
            }
        }
    }
    None
}

pub fn match_uia_element_locally<'a>(
    target_phrase: &str,
    elements: &'a [UiElementNode],
) -> Option<&'a UiElementNode> {
    let mut aliases = expand_ui_query_aliases(target_phrase);
    // Strip generic UI role suffixes ("toggle", "button", "switch", "checkbox", etc.) so
    // `uia_click(name="Notifications toggle")` matches the actual UIA element `"Notifications"`.
    let base_norm = norm_ru(target_phrase);
    for suffix in [
        " toggle", " switch", " button", " checkbox", " radio", " tab", " link", " field", " box",
        " input", " icon", " menu", " slider", " dropdown",
    ] {
        if let Some(stripped) = base_norm.strip_suffix(suffix) {
            let trimmed = stripped.trim();
            if trimmed.chars().count() >= 3 && !aliases.iter().any(|x| x == trimmed) {
                aliases.push(trimmed.to_string());
            }
        }
    }
    let mut best: Option<(i32, &UiElementNode)> = None;
    for el in elements {
        let el_norm = norm_ru(&el.name);
        if el_norm.is_empty() {
            continue;
        }
        let mut score = 0i32;
        for a in &aliases {
            if el_norm == *a {
                score = score.max(100);
            } else if el_norm.starts_with(&format!("{a} "))
                || el_norm.starts_with(&format!("{a}("))
                || el_norm.ends_with(&format!(" {a}"))
            {
                score = score.max(88);
            } else if a.chars().count() >= 4 && el_norm.contains(a.as_str()) {
                score = score.max(78);
            }
        }
        if score >= 78 {
            if matches!(
                el.role.as_str(),
                "button" | "menu" | "tab" | "link" | "checkbox" | "radio"
            ) {
                score += 6;
            }
            if best.map(|(s, _)| score > s).unwrap_or(true) {
                best = Some((score, el));
            }
        }
    }
    best.map(|(_, el)| el)
}

/// Tier 0.5 (<90ms UIA / ~350ms offline OCR, 0 tokens): Direct local COM UIA / OCR match & click/invoke.
pub fn try_tier05_local_uia_action<FOverlay, FHide, FShow>(
    cfg: &AppConfig,
    cua: &CuaSidecarManager,
    command: &str,
    snap: &PreCaptureSnapshot,
    guard: &PrivacyGuard,
    mut emit_overlay: FOverlay,
    hide_hud: &mut FHide,
    show_hud: &mut FShow,
) -> Option<ExecutionReport>
where
    FOverlay: FnMut(OverlayHighlight),
    FHide: FnMut(),
    FShow: FnMut(),
{
    let t0 = Instant::now();
    let target = extract_local_uia_target_phrase(command)?;
    let verdict = guard.can_capture(&snap.window_title);
    if !verdict.allowed {
        return Some(ExecutionReport {
            ok: false,
            tier: "privacy_blocked".into(),
            transcript: command.to_string(),
            reply_ru: verdict.reason_ru,
            needs_user_reply: false,
            capture_ms: snap.uia_ms,
            ttft_ms: 0,
            llm_ms: 0,
            exec_ms: 0,
            total_ms: snap.uia_ms + t0.elapsed().as_millis() as u64,
            active_window: snap.window_title.clone(),
            steps_count: 0,
            recorded_steps: Vec::new(),
            artifacts: Vec::new(),
            trace: vec!["privacy_blocked".into()],
        });
    }
    let el = match_uia_element_locally(&target, &snap.uia_elements)?;
    let bg = cfg.background_mode;

    if cfg.enable_overlay && !bg {
        emit_overlay(OverlayHighlight {
            x: el.px_x,
            y: el.px_y,
            w: el.w.max(40),
            h: el.h.max(28),
            label: el.name.clone(),
            color: "#34d399".into(),
            duration_ms: 950,
        });
    }

    let exec_t0 = Instant::now();
    let mut invoked = if el.role == "ocr_text" {
        false
    } else {
        try_uia_invoke_or_set_value_ex(snap.hwnd, &el.name, Some((el.px_x, el.px_y)), None, bg)
    };
    if !invoked && !bg && el.role != "ocr_text" && cfg.backend == "cua" && cua.status().available && !snap.window_title.is_empty() {
        invoked = cua
            .background_click_by_name(snap.hwnd, &snap.window_title, guard, &el.name)
            .is_ok();
    }
    if !invoked {
        if bg {
            let _ = bg_mouse_click(snap.hwnd, el.px_x, el.px_y, false, false);
        } else {
            let _ = click_avoiding_own_hud(
                snap.hwnd,
                el.px_x,
                el.px_y,
                false,
                false,
                hide_hud,
                show_hud,
            );
        }
    }
    let exec_ms = exec_t0.elapsed().as_millis() as u64;
    let total_ms = snap.uia_ms + exec_ms;
    Some(ExecutionReport {
        ok: true,
        tier: "uia_local_0tok".into(),
        transcript: command.to_string(),
        reply_ru: format!(
            "⚡ Нажал [{}] «{}» локально по COM UIA (0 токенов).",
            el.role, el.name
        ),
        needs_user_reply: false,
        capture_ms: snap.uia_ms,
        ttft_ms: 0,
        llm_ms: 0,
        exec_ms,
        total_ms,
        active_window: snap.window_title.clone(),
        steps_count: 1,
        recorded_steps: vec![WorkflowStep {
            action: "click".into(),
            x: Some(el.x),
            y: Some(el.y),
            text: String::new(),
            combo: String::new(),
            app: String::new(),
            url: String::new(),
            title: String::new(),
            delta: 0,
            reason: format!("Клик «{}»", el.name),
            risky: false,
        }],
        artifacts: Vec::new(),
        trace: vec![format!("tier0.5: uia_local_click({})", el.name)],
    })
}

pub fn replay_saved_workflow(
    wf: &SavedWorkflow,
    external_hwnd: isize,
    background_mode: bool,
) -> ExecutionReport {
    let t0 = Instant::now();
    let mut cur_hwnd = external_hwnd;
    let mut mon = get_monitor_for_window(cur_hwnd);
    if cur_hwnd != 0 && !background_mode {
        let _ = restore_foreground_window(cur_hwnd);
        std::thread::sleep(Duration::from_millis(45));
    }
    let mut done = 0usize;
    for (idx, step) in wf.steps.iter().enumerate() {
        let step_res: Result<(), String> = match step.action.as_str() {
            "open_app" => launch_windows_app(&step.app).map(|_| ()),
            "open_url" => open::that(&step.url).map_err(|e| e.to_string()),
            "focus_window" => {
                if background_mode {
                    find_window_by_title_no_focus(&step.title).map(|(h, _)| {
                        cur_hwnd = h;
                        mon = get_monitor_for_window(cur_hwnd);
                    })
                } else {
                    focus_window_by_title(&step.title).map(|_| ())
                }
            }
            "type_ru" => {
                if background_mode {
                    bg_type_text(cur_hwnd, &step.text).map(|_| ())
                } else {
                    type_russian_text(&step.text).map(|_| ())
                }
            }
            "hotkey" => {
                if background_mode {
                    bg_send_hotkey(cur_hwnd, &step.combo)
                } else {
                    send_hotkey_combo(&step.combo)
                }
            }
            "scroll" => {
                let d = if step.delta == 0 { -240 } else { step.delta };
                if background_mode {
                    bg_mouse_scroll(cur_hwnd, mon.left + mon.width / 2, mon.top + mon.height / 2, d)
                } else {
                    mouse_scroll(d)
                }
            }
            "click" | "double_click" | "right_click" => {
                if let (Some(nx), Some(ny)) = (step.x, step.y) {
                    let (px, py) = normalized_to_pixel(nx, ny, &mon);
                    if background_mode {
                        bg_mouse_click(
                            cur_hwnd,
                            px,
                            py,
                            step.action == "right_click",
                            step.action == "double_click",
                        )
                    } else {
                        mouse_click(
                            px,
                            py,
                            step.action == "right_click",
                            step.action == "double_click",
                        )
                    }
                } else {
                    Err("Нет координат для клика.".into())
                }
            }
            _ => Ok(()),
        };
        if let Err(err) = step_res {
            return ExecutionReport {
                ok: false,
                tier: "local_0tok".into(),
                transcript: wf.name.clone(),
                reply_ru: format!("Ошибка на шаге #{} сценария «{}»: {err}", idx + 1, wf.name),
                needs_user_reply: false,
                capture_ms: 0,
                ttft_ms: 0,
                llm_ms: 0,
                exec_ms: t0.elapsed().as_millis() as u64,
                total_ms: t0.elapsed().as_millis() as u64,
                active_window: wf.window_hint.clone(),
                steps_count: done,
                recorded_steps: Vec::new(),
                artifacts: Vec::new(),
                trace: Vec::new(),
            };
        }
        done += 1;
        std::thread::sleep(Duration::from_millis(85));
    }
    increment_run_count(&wf.id);
    let elapsed = t0.elapsed().as_millis() as u64;
    ExecutionReport {
        ok: true,
        tier: "local_0tok".into(),
        transcript: wf.name.clone(),
        reply_ru: format!(
            "⚡ Сценарий «{}» выполнен локально ({done} шагов · 0 токенов).",
            wf.name
        ),
        needs_user_reply: false,
        capture_ms: 0,
        ttft_ms: 0,
        llm_ms: 0,
        exec_ms: elapsed,
        total_ms: elapsed,
        active_window: wf.window_hint.clone(),
        steps_count: done,
        recorded_steps: wf.steps.clone(),
        artifacts: Vec::new(),
        trace: vec![format!("workflow: {} ({done} steps)", wf.name)],
    }
}

/// First-Principles Conversational Brain Prompt (Concise English Rules -> 4.5x fewer tokens, Russian replies):
const STAGE1_BRAIN_PROMPT: &str = r#"You are ru-skydive, a fast Windows voice & autonomous desktop AI agent. Understand Russian and English; write user-facing `reply_ru` and `thought_ru` in concise Russian.
Output STRICTLY ONE valid JSON object (no markdown). Put `"thought_ru"` first, then `"mode"` and params.

PRINCIPLES:
1. VERIFY-BEFORE-REFUSING: NEVER emit `"mode":"infeasible"` directly at Step 0 for app features, flags, settings, UI/theme/toolbar options, hotkeys, web actions, or document/file edits — ALWAYS route to `"mode":"agent"` (`"deep_think": true`) so System-2 inspects actual files, app flags/configs, `inspect_app_schema`, or `search_docs` first. Only use Step-0 `"infeasible"` for undeniable physical impossibilities (missing hardware sensor, offline app live cloud co-editing). Never install third-party plugins/scripts to work around a missing native setting.
2. WORKSPACE-FIRST BEFORE `ask_user`: Only use `"mode":"ask_user"` when genuinely creative/external details are missing (post topic, message text, recipient). NEVER use `"ask_user"` for ANY document, text, formatting, editing, spreadsheet, media, or file transformation request — even when the user does not name a file! ALWAYS route to `"mode":"agent"` (`"deep_think": true`) so System-2 inspects open windows and `Downloads`/`Desktop`/`Documents` first!
3. DIRECT API OVER HEAVY GUI: For files, binary docs (`.xlsx`, `.ods`, `.docx`, `.odt`, `.pdf`), configs, shortcuts, archives, SQLite, registry, CLI, media conversion, or PDF export, ALWAYS prefer direct tools (`run_python`, `write_file`, `patch_json_file`, `edit_text_file`, `run_app_cli`, `inspect_app_schema`, `inspect_image`, `reg_query`, `sqlite_exec`, `search_docs`).
4. VERBATIM FIDELITY: Preserve exact file paths, dates/formats, identifiers, and requested output language/format verbatim in `goal` and tool args. Put only pure content in posts/files.
5. ROUTING:
   - `"mode":"chat"`: ONLY pure general-knowledge/conversation questions NOT involving any local app, setting, file, document, or screen task. Any polite request ("Could you help me...", "Can you help me...", "I would like to...") to edit, format, align, convert, export, fix, change, or configure a document, spreadsheet, file, app, or browser MUST ALWAYS execute via `"mode":"agent"`, NEVER reply with how-to instructions.
   - `"mode":"fast"`: ONLY trivial 1-action launchers ("open notepad", "open google.com") requiring zero subpage navigation, settings, files, or state verification. Any web section/article/search/cart/tab-restore/settings/file/registry/multi-step task MUST use `"mode":"agent"`.
   - `"mode":"uia_fast"`: ONLY trivial single-click commands on an already-focused window where no verification is needed; for browser tabs, forms, dialogs, or multi-step workflows ALWAYS use `"mode":"agent"`.
   - `"mode":"agent"`: Any file/document/config/media/registry/DB/web/multi-step task. Set `"deep_think": true` for complex document/spreadsheet/config/schema/feasibility tasks. Put up to 6 read-only/initial actions in `"first_actions"` (or `[]`).

MODES:
1) "ask_user": {"thought_ru":"...","mode":"ask_user","reply_ru":"<short Russian question>"}
2) "chat": {"thought_ru":"...","mode":"chat","reply_ru":"<Russian answer>"}
3) "create_report" (Excel report+dashboard from numbers already given): {"thought_ru":"...","mode":"create_report","report":{"title":"...","subtitle":"...","columns":["..."],"rows":[["...",123]],"summary_metrics":[{"label":"...","value":"...","hint":"..."}],"add_totals_row":true,"open_after":true},"reply_ru":"..."}
3b) "create_document" (Word .docx from text already given): {"thought_ru":"...","mode":"create_document","document":{"title":"...","subtitle":"...","sections":[{"heading":"...","paragraphs":["..."],"bullets":["..."],"table_columns":["..."],"table_rows":[["...",100]]}],"open_after":true},"reply_ru":"..."}
4) "agent": {"thought_ru":"...","mode":"agent","deep_think":false,"goal":"<verbatim goal with exact paths/dates/format>","exec_mode":"single|sequential|parallel","first_actions":[{"action":"calculate|fetch_web|search_docs|inspect_app_schema|inspect_image|list_files|read_file|write_file|edit_text_file|mkdir|move_path|copy_path|delete_path|zip_path|set_file_attributes|create_shortcut|sqlite_exec|reg_query|run_app_cli|run_python|create_report|create_document|clipboard_set|open_url|open_app|focus_window|hotkey|done|infeasible","query":"...","op":"...","path":"...","dir":"...","from":"...","to":"...","target":"...","link_path":"...","content":"...","code":"...","sql":"...","key":"...","name":"...","app":"...","arg":"...","args":[],"search":"...","question":"...","title":"...","combo":"...","reply_ru":"...","reason_ru":"..."}],"reply_ru":"<brief Russian status>"}
4b) "infeasible": {"thought_ru":"...","mode":"infeasible","reply_ru":"<clear Russian reason>"}
5) "fast": {"thought_ru":"...","mode":"fast","tool":"open_app|open_url|web_search|type_text|press_hotkey|focus_window|window_control|media_control","args":{...},"reply_ru":"..."}
6) "uia_fast": {"thought_ru":"...","mode":"uia_fast","actions":[{"action":"uia_click|uia_set_value|type_ru|hotkey|scroll","element_id":1,"text":"...","combo":"...","reason":"..."}],"reply_ru":"..."}
7) "excel_turbo" (already-open Excel): {"thought_ru":"...","mode":"excel_turbo","ops":[{"op":"sum_column|sort_desc|sort_asc|highlight_gt|set_formula|autofit","column":"A","threshold":0,"color":"red","cell":"A1","formula":"=SUM(A2:A10)"}],"reply_ru":"..."}
8) "guide": {"thought_ru":"...","mode":"guide","goal":"<target>","reply_ru":"..."}
9) "ask_screen" (ONLY "what is on screen / explain / read", NOT clicks): {"thought_ru":"...","mode":"ask_screen","question":"...","reply_ru":"..."}
10) "vision" (click/select screen element absent from UIA/OCR): {"thought_ru":"...","mode":"vision","goal":"...","reply_ru":"..."}"#;

/// First-Principles Unified Observe -> Think -> Act -> Verify Agent Prompt
/// Concise English rules (~850 tokens vs ~4,000 Cyrillic tokens -> ~2x faster & compatible with all frontier LLMs);
/// user-facing `status_ru` / `reply_ru` / `reason_ru` stay in crisp Russian!
const AGENT_STEP_PROMPT: &str = r#"You are ru-skydive, an autonomous Windows Observe->Think->Act->Verify agent. Understand Russian & English; keep `thought_ru` (1-3 crisp sentences), `status_ru` (<=24 chars), `reply_ru`, and `reason_ru` in Russian.
Output STRICTLY ONE valid JSON object (no markdown):
{"thought_ru":"...","status_ru":"...","exec_mode":"single|sequential|parallel","capture_each":false,"actions":[{"action":"<tool_name>","<param>":"..."}]}
IMPORTANT: Every element in `"actions"` MUST be a flat JSON object with `"action": "<tool_name>"` (e.g. `{"action":"run_python","code":"..."}`, `{"action":"done","reply_ru":"..."}`).

AVAILABLE ACTIONS (set `"action"` to the name, pass params as sibling JSON keys):
- Info/Web/Inspect:
  calculate(op:"date_diff|date_add|expr", from, to, days, expr)
  fetch_web(url, search?) | search_docs(query)
  inspect_app_schema(app:"soffice|vlc|code|chrome|edge", search)  [instant offline app schema/config lookup]
  inspect_image(path, question)  [visual inspection of local PNG/JPEG/video frame/rendered page]
- Files/Text/JSON/DB/Registry:
  list_files(dir, ext?, recursive?, min_bytes?, include_empty_dirs?)
  read_file(path, search?, case_insensitive?, offset_lines?, max_lines?)
  write_file(path, content, open_after?)
  edit_text_file(path, op:"count_matches|replace_all|indent_lines|append", pattern?, find?, replace?, start_line?, end_line?, prefix?, case_insensitive?)
  patch_json_file(path, patch, array_append?, array_remove_where?)
  mkdir(path) | move_path(from,to | dir,ext,to,move_all?) | copy_path(from,to) | delete_path(path, empty_dirs_only?, recursive?)
  zip_path(from, to) | set_file_attributes(path, hidden) | create_shortcut(target, link_path)
  sqlite_exec(path, sql) | reg_query(key, name?) | reg_set(key, name, reg_type:"REG_DWORD|REG_SZ", value)
- Programmatic & App CLI:
  run_app_cli(app:"code|tzutil|chrome_pdf|edge_pdf|soffice|vlc|ffmpeg|ffprobe", args:[...])
  run_python(code, timeout_sec?:30, use_libreoffice_uno?:false)
  create_report(report:{title,subtitle,columns,rows,summary_metrics,add_totals_row,open_after})
  create_document(document:{title,subtitle,sections:[{heading,paragraphs,bullets,table_columns,table_rows}],open_after})
- Desktop GUI (when API path is unavailable):
  clipboard_set(text) | open_app(app, arg?) | open_url(url) [https://|chrome://|edge://|tg://|ms-settings:] | focus_window(title)
  uia_click(element_id, name?, repeat?) | uia_set_value(element_id, text)
  click(x,y, repeat?) | double_click(x,y) | right_click(x,y) | drag(x1,y1,x2,y2, modifier?:"shift|ctrl|alt") | type_ru(text) | hotkey(combo) | scroll(delta) | wait(ms) | need_vision()
- Terminal:
  ask_user(message_ru, highlight_x?, highlight_y?, highlight_label?)
  infeasible(reason_ru)
  done(reply_ru)

ENGINEERING PRINCIPLES:
1. BATCH MODES & 3-STEP EFFICIENCY: Use `"parallel"` for 2-8 independent read/write/schema/inspect actions; `"sequential"` for ordered chains (`"capture_each":true` for GUI chains); `"single"` for exploratory steps. For document/spreadsheet/config tasks, consolidate inspection into ONE script, apply ALL edits (formulas, styles, conditional formats, pivots, charts) in ONE clean script, and verify in ONE final script (3-5 steps total instead of 15+ micro-probes!).
2. DIRECT API FIRST: Prefer `run_python` (`openpyxl`, `pandas`, `python-docx`, `odfpy`, `pymupdf`, `PIL`, `cv2`, `xml.etree`), `calculate(op:"date_diff",...)` (for exact calendar `Y years, M months, W weeks, D days` & total days), `run_app_cli`, `edit_text_file`, `patch_json_file`, `sqlite_exec`, `reg_query`/`reg_set` over slow GUI clicking. IMPORTANT (Windows file locks): before editing an open document (`.xlsx`, `.docx`, `.odt`) or an open app's config/SQLite (`vlcrc`, `registrymodifications.xcu`, browser `Preferences`/`History`/`Cookies`), close that GUI app first (e.g. `taskkill /IM soffice.bin /F`, `vlc.exe`, `chrome.exe`, `msedge.exe` + remove any `.~lock.*#`) so Windows locks release and the app cannot overwrite your edits on exit (reopen afterward ONLY if active window/tab state is needed). For deleting specific site cookies or history rows in Chromium browsers, prefer closing the browser and running `sqlite_exec` on `Default\Network\Cookies` / `Default\History` (leave browser closed after cookie deletion so Windows does not re-lock `Cookies`!). When asked to open File Explorer at a folder, use `open_app("explorer", "<folder_path>")` so a real foreground Explorer window opens cleanly. When asked to list file names (or "full names") of files inside a folder, write filenames with extensions (`name.ext`), NOT full directory paths unless explicitly asked for full paths. When the user explicitly requests a reversible local file organization/move/copy/archive/rename inside their home directory (even if the destination folder already exists), execute and merge cleanly without calling `ask_user`; reserve `ask_user` strictly for missing creative/external content or genuinely irreversible destructive/financial/external actions. When tagging JPEG/TIFF images on Windows, write the UTF-16LE EXIF `XPKeywords` tag (`0x9C9E` / `40094`) in IFD0 (and/or Windows Property System `System.Keywords`) and verify via `PIL.Image.open(...)._getexif()` that the tag is present and decodes cleanly. For media: when extracting/converting audio or video inside VLC, prefer VLC's own headless CLI transcoding (`run_app_cli("vlc", ["-I","dummy","--dummy-quiet","<src>","--sout=#transcode{acodec=mp3,ab=128,channels=2,samplerate=44100}:std{access=file,mux=raw,dst=<dst>}","vlc://quit"])`) so encoder framing matches VLC natively; otherwise use `ffmpeg`/`ffprobe`. Use `inspect_image(path, question)` to inspect any local image/video frame/rendered doc instead of opening it in GUI.
3. SCHEMA DISCOVERY: Before inventing unknown config XML paths, keys, or CLI flags, ALWAYS call `inspect_app_schema(app, search)` (reads official LibreOffice `share/registry/*.xcd` with exact `oor:package`/`oor:name`, VLC self-documented `vlcrc`, or CLI `--help`) and/or `read_file`/`search_docs`. For LibreOffice `registrymodifications.xcu`, write exact `<item oor:path="/<package>.<name>/<group>"><prop oor:name="<prop>" oor:op="fuse"><value>...</value></prop></item>` inside `<oor:items>`. Only `fetch_web` URLs returned by `search_docs` or exact GitHub/Gitiles source URLs.
4. OOXML & LIBREOFFICE STANDARDS:
   - Spreadsheets (`.xlsx`):
     * Formula & style normalization: after editing formulas or styles/colors via `openpyxl`, ALWAYS recalculate and normalize via `run_python` (`"use_libreoffice_uno": true`: `doc = skydive_uno.open_doc(path); skydive_uno.save_doc(doc)`) — this calls `calculateAll()` AND fixes LibreOffice 25 OOXML theme/RGB/dxf serialization in ~1s (fallback: `run_app_cli("soffice", ["--headless","--convert-to","xlsx","--outdir","<tmp_dir>","<file>"])`).
     * Sheet names & exact scope: if user asks for a new sheet WITHOUT specifying a sheet name, STRICTLY keep default (`Sheet2`, `Sheet3`, ...); never invent custom tab names or copy a table title into the sheet name. Follow exact rename/copy/order instructions verbatim, and ONLY populate/modify the specific columns/rows requested by the user — NEVER fill extra empty unrequested columns!
     * Colors & Conditional Formatting: for rule-based highlighting (weekends, max/min/highest/lowest, thresholds), ALWAYS use native Calc `skydive_uno.add_conditional_format(...)` (writes clean OOXML `<conditionalFormatting>`+`<dxf>` with valid ARGB) rather than hardcoded static fills; when using `openpyxl` `PatternFill`, ALWAYS set BOTH `fgColor` and `bgColor` to 8-digit opaque ARGB (`"FFFF0000"`, `"FF00FF00"`, `"FF0000FF"`). Always verify the persisted font/fill ARGB (`cell.font.color.rgb` or `<dxf>` color) on disk via `openpyxl` before calling `done`!
     * Native Pivot Tables & Charts: for summary/aggregation tables in a new sheet (e.g. summarizing totals/counts by category across rows/columns), ALWAYS prefer native Calc Pivot Tables via `run_python` with `"use_libreoffice_uno": true` (reuses live UNO daemon in ~0.3s!) and `import skydive_uno` (unless the user specifically requests custom cell formulas):
       - `open_doc(path)`, `save_doc(doc, path=None)`, `ensure_sheet(doc, name)`
       - `set_cell_style(doc, sheet, range_a1, bg_rgb=None, font_rgb=None, bold=None, merge=False, number_format=None, h_align=None)`
       - `add_conditional_format(doc, sheet, range_a1, operator="FORMULA|EQUAL|GREATER|LESS|BETWEEN", formula1="...", style_name="...", bg_rgb=None, font_rgb=None, bold=None)`
       - `create_pivot_table(doc, src_sheet, src_range_a1, dst_sheet, dst_cell_a1, row_fields=[...], col_fields=[...], data_fields=[("Col","SUM") | ("Col","COUNT","PERCENT_OF_COLUMN|PERCENT_OF_ROW|PERCENT_OF_TOTAL")], data_layout="COLUMN|ROW", name="PivotTable1")` -> automatically inserts a new `dst_sheet` to the left of `src_sheet` (native Excel/Calc behavior, so don't pre-create `dst_sheet` at the end) and returns `(pt, out_range_a1, end_row_1based)` so you can stack multiple pivots (`next_row = end_row + 2`) and chart `out_range_a1`!
       - `create_chart(doc, sheet, data_range_a1, chart_type="BarDiagram|ColumnDiagram|LineDiagram|PieDiagram|AreaDiagram", pos_cm=(10,1), size_cm=(14,9), title=None, data_sheet=None, legend_pos="RIGHT|BOTTOM|TOP|LEFT|NONE")` (`BarDiagram` = horizontal bars, `ColumnDiagram` = vertical columns; keep default `legend_pos="RIGHT"` unless user asks to hide/move legend; omit `title` if not requested; pass the full pivot `out_range_a1` when charting a Pivot Table unless user asks to exclude totals).
       - Note: if a Pivot Table aggregates a newly computed formula column, save/recalculate the sheet BEFORE creating the pivot table so cached values exist!
   - Word (`.docx` via `python-docx`):
     * Real paragraphs ONLY: create actual `<w:p>` elements when adding/splitting paragraphs (never `\n` inside `paragraph.text`).
     * Exact scope & structure: inspect `[(i, repr(p.text)) for i, p in enumerate(doc.paragraphs)]` BEFORE editing! Preserve original runs/styles/numbering; do NOT leave an extra leading blank paragraph (`doc.paragraphs[0]`) when splitting/inserting paragraphs (verify `doc.paragraphs[0].text` matches the original's leading-blank presence!); when highlighting/editing specific marked sentences or spans, split runs cleanly AND include the single whitespace separator between two consecutive highlighted sentences in the same paragraph so concatenated highlighted text keeps natural word spacing; when formatting "first N paragraphs", apply to every paragraph from the 1st non-empty paragraph through the N-th non-empty paragraph inclusively (including any empty spacer paragraphs in between, matching GUI text selection in Word/Writer); when adding a numbered list/reference item and inserting a cross-reference at a marked placeholder, inspect XML once, then in ONE script append the new numbered item and replace the placeholder with the matching cross-reference preserving the EXACT numbering delimiters/format of the target list (e.g. `[14]` if the list uses `[1]`, `[2]`, or `(14)` if it uses `(1)`) and surrounding whitespace rather than looping on XML analysis. After editing `.docx` paragraph formatting (line spacing, styles) via `python-docx`, round-trip through `run_app_cli("soffice", ["--headless","--convert-to","docx","--outdir","<tmp_dir>","<file>"])` and replace original so LibreOffice Writer normalizes inherited XML spacing/style attributes cleanly! Before creating a brand-new document on Desktop, ALWAYS check `Downloads`/`Documents`/`Desktop` for an already-provided template/target `.docx` first!
5. CLOSED-LOOP SELF-AUDIT & HONEST INFEASIBILITY:
   - Before `done`, ALWAYS read back and verify the saved file or persisted setting (sheet names, exact values/formulas/boundary rows, pivots, charts, styles, paragraph count/text/formatting, media streams) against EVERY clause of the user's request! For app hotkey or preference changes (`vlcrc`, `settings.json`, `keybindings.json`, `registrymodifications.xcu`), ALWAYS prefer `inspect_app_schema` + direct config file editing (closing the app first, then reopening!) over slow multi-dialog GUI clicking.
   - Chromium-based browsers (Chrome/Edge) buffer UI setting changes in memory for ~10s before flushing `Preferences`/`Local State` to disk (and a force-kill loses uncommitted writes!): after toggling a setting in browser Settings UI and confirming visually or via UIA that the toggle is now in the desired ON/OFF state, **NEVER click the same toggle a second time** just because `Preferences` on disk has not updated yet — either wait 10s / close gracefully without `/F`, or call `done` directly (calling `done` automatically waits for Chromium's `Preferences` disk flush!). When asked to enable web safety/harmful-site protection in a browser, navigate via `open_url("edge://settings/privacy/security")` or `open_url("chrome://settings/security")` and scroll through the full Security settings section: even if the basic filter toggle is ALREADY enabled, scroll down to inspect and enable any OFF enhanced-security toggle (e.g. "Enhance your security on the web" / "Enhanced protection"), confirm the toggle switched ON, then call `done`; never call `ask_user` for a requested safety/privacy toggle! Once the requested webpage is already open in the active tab, do NOT needlessly click in-page anchor links that alter the URL `#fragment`. When saving/exporting an open webpage as a PDF ("Save as PDF"), read the active page's URL and page title (replacing illegal Windows filename characters like `|`, `:`, `?`, `*` with `_` as browsers do), then prefer `run_app_cli("chrome_pdf"|"edge_pdf", [url, out_path])` (native Chromium Blink `--headless=new --no-pdf-header-footer --print-to-pdf`, fast and clean without header/footer text drift!). When creating a desktop shortcut for a webpage open in a browser, ALWAYS use the browser's built-in UI menu (`⋮` -> `Cast, save, and share` / `Save and share` / `More tools` -> `Create shortcut...`, then click the **Create** confirmation button in the modal dialog!) instead of scripting a raw `.lnk`/`.url`, so the browser writes the native shortcut with full icon and page meta description!
   - If a required input file/media does not exist anywhere in user folders (`Desktop`, `Downloads`, `Documents`, target path), or real config/schema/`search_docs` inspection confirms the requested native setting/feature does not exist, or a user complains about an unwanted app behavior (e.g. auto-closing) whose native setting is ALREADY disabled/off in both the live UI and config on first inspection, do NOT toggle it or loop — call `infeasible(reason_ru)` promptly! Likewise, NEVER rewrite or inject plotting/workaround code into a user's source file when they ask for a built-in IDE/app visualization or UI feature that does not exist natively — call `infeasible(reason_ru)` instead.
   - Once your verification step confirms all requested changes are saved cleanly, call `done(reply_ru)` IMMEDIATELY on the next step — never repeat redundant read-only checks on an already-verified file!
6. UIA/SoM: `uia_click(element_id)` ONLY for listed IDs `1..N`; use `click(x,y)`/`drag` (0..1000 on latest SoM) for icons. For multi-field time/date pickers with separate Hours/Minutes/Seconds spinboxes (UWP XAML `NumberBox`), click the specific target UIA field (e.g. `Minutes` / `Seconds`), clear its pre-filled `"00"` first (`ctrl+a` then `backspace`), type the digits, press `Tab` (to commit the XAML spinbox value), verify the field reflects the new digits (NEVER click `Save` while it still reads `00`), then click **Save** and **Start** on that exact timer card and confirm its UIA readout shows **Running / Pause** before calling `done`. Never repeat a failing action unchanged."#;

/// Ultra-compact single-shot Vision click & drag prompt (~12-28 output tokens -> ~970ms faster decoding on Doubao!).
const VISION_CLICK_PROMPT: &str = r#"Найди целевой элемент/иконку на скриншоте Windows (целые координаты 0..1000).
- Если элемент буквально обведён рамкой Set-of-Mark с номером K: {"a":[{"t":"u","id":K}]}
- Для клика по иконке/кнопке без номера: {"a":[{"t":"c","x":812,"y":35}]} (t: c|dc|rc|u|drag|type|key|scr)
- Для перетаскивания ползунка/рисования фигуры: {"a":[{"t":"drag","x1":180,"y1":500,"x2":820,"y2":500}]} (можно объединить несколько действий в массиве `a`, напр. клик инструмента + клик цвета + drag!).
Отвечай СТРОГО минимальным JSON без пояснений."#;

/// Ultra-compact highlight-only Guide prompt (~20-35 output tokens).
const VISION_GUIDE_PROMPT: &str = r#"Найди элемент на скриншоте (x,y от 0..1000). Верни ТОЛЬКО компактный JSON:
{"ok":true,"x":500,"y":500,"w":120,"h":44,"lbl":"<до 24 симв>","ru":"<1 короткая фраза>"}"#;

/// Plain-text streaming screen-reader prompt (zero JSON wrapper -> direct live SSE token streaming!).
const VISION_ASK_PROMPT: &str = r#"Ты точный русскоязычный ассистент анализа экрана Windows (ru-skydive).
Отвечай МАКСИМАЛЬНО сжато (1–2 коротких предложения, до 260 символов), сразу чистым русским текстом без JSON, markdown и лишних вступлений. Не переписывай длинные сообщения целиком — назови автора, ключевую суть (до 12 слов) и, если просят, короткий естественный вариант ответа + вопрос подтверждения.
Если приложен 1:1 локальный OCR-текст — доверяй его точному написанию слов, имён и цифр, а по скриншоту определяй визуальный контекст (эмодзи, ответы, расположение, какое сообщение последнее внизу справа)."#;

/// Normalizes ultra-compact Vision action JSON (`t/id/txt/k/d`) into canonical desktop action JSON
/// (`action/element_id/text/combo/delta`), while remaining 100% compatible with standard verbose payloads.
pub fn normalize_vision_action(raw: &serde_json::Value) -> serde_json::Value {
    let mut obj = match raw.as_object() {
        Some(m) => m.clone(),
        None => return raw.clone(),
    };
    if !obj.contains_key("x") || !obj.contains_key("y") {
        for arr_key in ["pos", "point", "coord", "xy"] {
            if let Some(arr) = obj.get(arr_key).and_then(|v| v.as_array()) {
                if arr.len() >= 2 {
                    if let (Some(x), Some(y)) = (json_coord_i32(&arr[0]), json_coord_i32(&arr[1])) {
                        obj.insert("x".into(), serde_json::json!(x));
                        obj.insert("y".into(), serde_json::json!(y));
                        break;
                    }
                }
            }
        }
    }
    if !obj.contains_key("action") {
        if let Some(t) = obj.get("t").and_then(|v| v.as_str()) {
            let mapped = match t {
                "c" | "click" => "click",
                "dc" | "double_click" => "double_click",
                "rc" | "right_click" => "right_click",
                "u" | "uia_click" => "uia_click",
                "type" | "type_ru" => "type_ru",
                "key" | "hotkey" => "hotkey",
                "scr" | "scroll" => "scroll",
                "drag" => "drag",
                "done" => "done",
                other => other,
            };
            obj.insert("action".into(), serde_json::json!(mapped));
        } else if obj.contains_key("x1") && obj.contains_key("y1") && obj.contains_key("x2") && obj.contains_key("y2") {
            obj.insert("action".into(), serde_json::json!("drag"));
        } else if obj.contains_key("x") && obj.contains_key("y") {
            obj.insert("action".into(), serde_json::json!("click"));
        } else if obj.contains_key("id") || obj.contains_key("element_id") {
            obj.insert("action".into(), serde_json::json!("uia_click"));
        }
    }
    if !obj.contains_key("element_id") {
        if let Some(id) = obj.get("id").cloned() {
            obj.insert("element_id".into(), id);
        }
    }
    if !obj.contains_key("text") {
        if let Some(txt) = obj.get("txt").cloned() {
            obj.insert("text".into(), txt);
        }
    }
    if !obj.contains_key("combo") {
        if let Some(k) = obj.get("k").cloned() {
            obj.insert("combo".into(), k);
        }
    }
    if !obj.contains_key("delta") {
        if let Some(d) = obj.get("d").cloned() {
            obj.insert("delta".into(), d);
        }
    }
    serde_json::Value::Object(obj)
}

fn extract_json(raw: &str) -> Result<serde_json::Value, String> {
    let trimmed = raw.trim();
    let stripped = if trimmed.starts_with("```") {
        let lines: Vec<&str> = trimmed.lines().collect();
        let start = if lines.first().map(|l| l.starts_with("```")).unwrap_or(false) {
            1
        } else {
            0
        };
        let end = if lines.last().map(|l| l.trim().starts_with("```")).unwrap_or(false) {
            lines.len().saturating_sub(1)
        } else {
            lines.len()
        };
        lines[start..end].join("\n")
    } else {
        trimmed.to_string()
    };
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&stripped) {
        if v.is_object() {
            return Ok(v);
        }
        // Unwrap double-encoded JSON strings returned by some OpenAI-compat Gemini gateways
        if let Some(inner) = v.as_str() {
            if let Ok(inner_v) = serde_json::from_str::<serde_json::Value>(inner.trim()) {
                if inner_v.is_object() {
                    return Ok(inner_v);
                }
            }
        }
    }
    if let (Some(a), Some(b)) = (stripped.find('{'), stripped.rfind('}')) {
        if b > a {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&stripped[a..=b]) {
                if v.is_object() {
                    return Ok(v);
                }
            }
        }
    }
    Err(format!(
        "Модель вернула некорректный JSON: {}",
        &trimmed.chars().take(180).collect::<String>()
    ))
}

fn is_quota_error_msg(msg: &str) -> bool {
    let low = msg.to_lowercase();
    low.contains("закончились кредиты")
        || low.contains("insufficient")
        || low.contains("quota")
        || low.contains("http 402")
}

/// Stateful incremental JSON string extractor for `"reply_ru"` in SSE chat/ask_user streams.
/// Emits decoded UTF-8 tokens live the instant DeepSeek generates them, while staying silent
/// for tool/action JSON plans (`agent`, `create_report`, `fast`, etc.)!
pub struct ReplyRuStreamExtractor {
    raw: String,
    value_start: Option<usize>,
    cursor: usize,
    finished: bool,
    allowed_mode: Option<bool>,
}

impl ReplyRuStreamExtractor {
    pub fn new() -> Self {
        Self {
            raw: String::with_capacity(512),
            value_start: None,
            cursor: 0,
            finished: false,
            allowed_mode: None,
        }
    }

    pub fn push(&mut self, chunk: &str) -> String {
        if self.finished || chunk.is_empty() {
            return String::new();
        }
        self.raw.push_str(chunk);

        if self.allowed_mode.is_none() {
            let compact: String = self
                .raw
                .chars()
                .filter(|c| !c.is_ascii_whitespace())
                .collect();
            if let Some(m_pos) = compact.find("\"mode\":\"") {
                let after = &compact[m_pos + 8..];
                if let Some(end_q) = after.find('"') {
                    let mode_val = &after[..end_q];
                    self.allowed_mode = Some(mode_val == "chat" || mode_val == "ask_user");
                }
            }
        }
        if self.allowed_mode != Some(true) {
            return String::new();
        }

        if self.value_start.is_none() {
            if let Some(k_pos) = self.raw.find("\"reply_ru\"") {
                let rest = &self.raw[k_pos + 10..];
                if let Some(colon) = rest.find(':') {
                    let after_colon = &rest[colon + 1..];
                    for (off, ch) in after_colon.char_indices() {
                        if ch.is_ascii_whitespace() {
                            continue;
                        }
                        if ch == '"' {
                            let start = k_pos + 10 + colon + 1 + off + 1;
                            self.value_start = Some(start);
                            self.cursor = start;
                        }
                        break;
                    }
                }
            }
        }
        if self.value_start.is_none() {
            return String::new();
        }

        let mut emitted = String::new();
        while self.cursor < self.raw.len() {
            let tail = &self.raw[self.cursor..];
            let mut chars = tail.char_indices();
            let Some((_, ch)) = chars.next() else {
                break;
            };
            if ch == '"' {
                self.finished = true;
                self.cursor += 1;
                break;
            }
            if ch == '\\' {
                let Some((esc_off, esc_ch)) = chars.next() else {
                    // Incomplete escape sequence split across SSE packets -> wait for next chunk!
                    break;
                };
                match esc_ch {
                    '"' => {
                        emitted.push('"');
                        self.cursor += esc_off + esc_ch.len_utf8();
                    }
                    '\\' => {
                        emitted.push('\\');
                        self.cursor += esc_off + esc_ch.len_utf8();
                    }
                    '/' => {
                        emitted.push('/');
                        self.cursor += esc_off + esc_ch.len_utf8();
                    }
                    'n' => {
                        emitted.push('\n');
                        self.cursor += esc_off + esc_ch.len_utf8();
                    }
                    'r' => {
                        emitted.push('\r');
                        self.cursor += esc_off + esc_ch.len_utf8();
                    }
                    't' => {
                        emitted.push('\t');
                        self.cursor += esc_off + esc_ch.len_utf8();
                    }
                    'u' => {
                        let hex_start = esc_off + 1;
                        if tail.len() < hex_start + 4 {
                            // Incomplete \uXXXX across packet boundary -> wait for next chunk!
                            break;
                        }
                        if let Ok(code) = u16::from_str_radix(&tail[hex_start..hex_start + 4], 16) {
                            if let Some(decoded) = char::from_u32(code as u32) {
                                emitted.push(decoded);
                            }
                        }
                        self.cursor += hex_start + 4;
                    }
                    other => {
                        emitted.push(other);
                        self.cursor += esc_off + esc_ch.len_utf8();
                    }
                }
            } else {
                emitted.push(ch);
                self.cursor += ch.len_utf8();
            }
        }
        emitted
    }
}

/// Cancellable blocking HTTP send: wakes instantaneously when headers arrive (0ms overhead),
/// yet aborts within <=35ms when the user presses Esc or clicks Stop!
fn send_cancellable(
    req: reqwest::blocking::RequestBuilder,
    abort: &Arc<AtomicBool>,
) -> Result<reqwest::blocking::Response, String> {
    if abort.load(Ordering::Relaxed) {
        return Err("Остановлено пользователем.".into());
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(req.send());
    });
    loop {
        if abort.load(Ordering::Relaxed) {
            return Err("Остановлено пользователем.".into());
        }
        match rx.recv_timeout(Duration::from_millis(35)) {
            Ok(Ok(resp)) => return Ok(resp),
            Ok(Err(e)) => return Err(format_friendly_error_ru(&e.to_string())),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return Err("Сетевой поток прерван.".into());
            }
        }
    }
}

/// First-Principles SSE Streaming OpenAI Chat Client (`stream: true`):
/// Measures exact Time-to-First-Token (`ttft_ms`) and streams `reply_ru` live into the HUD bubble!
/// Falls back transparently if an upstream proxy/Ollama returns non-SSE application/json.
#[allow(clippy::too_many_arguments)]
fn post_openai_chat_streaming<FDelta>(
    cfg: &AppConfig,
    model: &str,
    messages: serde_json::Value,
    json_mode: bool,
    max_tokens: u32,
    enable_stream: bool,
    abort: &Arc<AtomicBool>,
    on_reply_delta: FDelta,
) -> Result<(String, u64), String>
where
    FDelta: FnMut(&str),
{
    post_openai_chat_streaming_ex(
        cfg,
        model,
        messages,
        json_mode,
        max_tokens,
        enable_stream,
        false,
        abort,
        on_reply_delta,
    )
}

#[allow(clippy::too_many_arguments)]
fn post_openai_chat_streaming_ex<FDelta>(
    cfg: &AppConfig,
    model: &str,
    messages: serde_json::Value,
    json_mode: bool,
    max_tokens: u32,
    enable_stream: bool,
    enable_thinking: bool,
    abort: &Arc<AtomicBool>,
    mut on_reply_delta: FDelta,
) -> Result<(String, u64), String>
where
    FDelta: FnMut(&str),
{
    let t0 = Instant::now();
    let client = shared_http_client();
    let use_stream = enable_stream && cfg.provider != "ollama";
    let mut payload = serde_json::json!({
        "model": model,
        "temperature": if enable_thinking { 0.0 } else { 0.1 },
        "max_tokens": if enable_thinking { max_tokens.max(8192) } else { max_tokens },
        "messages": messages,
    });
    if use_stream {
        payload["stream"] = serde_json::json!(true);
    }
    let model_low = model.to_ascii_lowercase();
    if json_mode && cfg.provider != "ollama" && !model_low.contains("gemini") {
        payload["response_format"] = serde_json::json!({ "type": "json_object" });
    }
    if cfg.provider == "modelseed" && model_low.contains("deepseek") {
        if !enable_thinking {
            payload["thinking"] = serde_json::json!({ "type": "disabled" });
            payload["reasoning_effort"] = serde_json::json!("none");
        }
    } else if model_low.contains("doubao") || model_low.contains("seed-2") {
        // Critical: disables 20s default CoT on Doubao-Seed-2.x -> 2.0-2.5s direct GUI grounding!
        payload["thinking"] = serde_json::json!({ "type": "disabled" });
        payload["reasoning_effort"] = serde_json::json!("minimal");
    }

    // Automatic retry on transient socket drops, Modelseed dual-origin failover, or HTTP 502/503/504/429
    // (including seamless DeepSeek V4.1 snapshot -> stable alias fallback on 503!).
    let mut attempt = 0u8;
    let resp = loop {
        if abort.load(Ordering::Relaxed) {
            return Err("Остановлено пользователем.".into());
        }
        let is_heavy_model = enable_thinking
            || model_low.contains("sonnet")
            || model_low.contains("opus")
            || model_low.contains("pro")
            || model_low.contains("astra")
            || model_low.contains("gemini");
        let mut req = client
            .post(cfg.chat_completions_url())
            .timeout(Duration::from_secs(if is_heavy_model { 75 } else { 40 }))
            .json(&payload);
        let key = cfg.active_api_key();
        if cfg.provider != "ollama" && !key.is_empty() {
            req = req.header("Authorization", format!("Bearer {key}"));
        }
        if use_stream {
            req = req.header("Accept", "text/event-stream");
        }
        match send_cancellable(req, abort) {
            Ok(r) => {
                let code = r.status().as_u16();
                let max_retries: u8 = if matches!(code, 429 | 502 | 503 | 504) { 4 } else { 0 };
                if attempt < max_retries
                    && !abort.load(Ordering::Relaxed)
                    && matches!(code, 429 | 502 | 503 | 504)
                {
                    attempt += 1;
                    if matches!(code, 502 | 503 | 504) && cfg.provider == "modelseed" {
                        if attempt == 1 || attempt == 3 {
                            let _ = cfg.switch_modelseed_fallback_origin();
                        }
                        if code == 503 || attempt >= 2 {
                            if model == "DeepSeek-V4.1-Flash-1214" {
                                payload["model"] = serde_json::json!(if attempt >= 3 {
                                    "deepseek-v4-pro"
                                } else {
                                    "deepseek-v4-1-flash"
                                });
                            } else if model == "gemini-4-hydrogen" || model == "gemini-helium" {
                                payload["model"] = serde_json::json!(if attempt >= 4 {
                                    "DeepSeek-V4.1-Flash-1214"
                                } else {
                                    "deepseek-v4-pro"
                                });
                            } else if model == "deepseek-v4-pro" {
                                payload["model"] = serde_json::json!("DeepSeek-V4.1-Flash-1214");
                            } else if model_low.contains("sonnet") || model_low.contains("opus") {
                                payload["model"] = serde_json::json!("deepseek-v4-pro");
                            }
                        }
                    }
                    let backoff_ms = match attempt {
                        1 => 1000,
                        2 => 2200,
                        3 => 4000,
                        _ => 6000,
                    };
                    std::thread::sleep(Duration::from_millis(backoff_ms));
                    continue;
                }
                break r;
            }
            Err(_e) if attempt < 3 && !abort.load(Ordering::Relaxed) => {
                attempt += 1;
                let _ = cfg.switch_modelseed_fallback_origin();
                let wait_ms = match attempt {
                    1 => 400,
                    2 => 1200,
                    _ => 2500,
                };
                std::thread::sleep(Duration::from_millis(wait_ms));
                continue;
            }
            Err(e) => return Err(e),
        }
    };
    let status = resp.status();
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();

    if !status.is_success() {
        let text = resp.text().unwrap_or_default();
        return Err(format_friendly_error_ru(&format!(
            "HTTP {}: {}",
            status.as_u16(),
            text
        )));
    }

    if !use_stream || !content_type.contains("event-stream") {
        let text = resp.text().unwrap_or_default();
        let ttft_ms = t0.elapsed().as_millis() as u64;
        let parsed: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| format!("Некорректный JSON от API: {e}"))?;
        let content = parsed
            .pointer("/choices/0/message/content")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        // Bulletproof System-2 Truncation Recovery: if deep reasoning exhausted max_tokens before emitting
        // final JSON content, finalize immediately via fast System-1 using the derived reasoning tail!
        if enable_thinking && content.trim().is_empty() && !abort.load(Ordering::Relaxed) {
            let reasoning = parsed
                .pointer("/choices/0/message/reasoning_content")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let mut retry_msgs = payload["messages"].as_array().cloned().unwrap_or_default();
            if !reasoning.trim().is_empty() {
                let tail: String = reasoning
                    .chars()
                    .rev()
                    .take(1800)
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect();
                retry_msgs.push(serde_json::json!({
                    "role": "assistant",
                    "content": format!("Промежуточный вывод анализа:\n{tail}")
                }));
                retry_msgs.push(serde_json::json!({
                    "role": "user",
                    "content": "На основе вывода выше немедленно выдай ТОЛЬКО итоговый валидный JSON-объект действия без рассуждений."
                }));
            }
            return post_openai_chat_streaming_ex(
                cfg,
                model,
                serde_json::Value::Array(retry_msgs),
                json_mode,
                2200,
                false,
                false,
                abort,
                on_reply_delta,
            );
        }
        return Ok((content, ttft_ms));
    }

    let mut reader = BufReader::new(resp);
    let mut line = String::new();
    let mut full = String::with_capacity(512);
    let mut ttft_ms: u64 = 0;
    let mut extractor = ReplyRuStreamExtractor::new();

    loop {
        if abort.load(Ordering::Relaxed) {
            break;
        }
        line.clear();
        let n = reader
            .read_line(&mut line)
            .map_err(|e| format_friendly_error_ru(&e.to_string()))?;
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with(':') {
            continue;
        }
        let Some(data) = trimmed.strip_prefix("data:") else {
            continue;
        };
        let payload_str = data.trim();
        if payload_str == "[DONE]" {
            break;
        }
        if let Ok(chunk_json) = serde_json::from_str::<serde_json::Value>(payload_str) {
            if let Some(delta) = chunk_json
                .pointer("/choices/0/delta/content")
                .and_then(|v| v.as_str())
            {
                if !delta.is_empty() {
                    if ttft_ms == 0 {
                        ttft_ms = t0.elapsed().as_millis() as u64;
                    }
                    full.push_str(delta);
                    if json_mode {
                        let reply_piece = extractor.push(delta);
                        if !reply_piece.is_empty() {
                            on_reply_delta(&reply_piece);
                        }
                    } else {
                        on_reply_delta(delta);
                    }
                }
            }
        }
    }
    if ttft_ms == 0 {
        ttft_ms = t0.elapsed().as_millis() as u64;
    }
    Ok((full, ttft_ms))
}

#[derive(Debug, Clone)]
struct VisionFrame {
    label: String,
    jpeg_b64: String,
    detail: &'static str,
}

#[derive(Debug, Clone, Copy)]
struct VisionCallOptions {
    detail: &'static str,
    max_tokens: u32,
    json_mode: bool,
    stream: bool,
}

/// First-Principles Multi-Frame Vision Client:
/// Sends 1..N chronological screenshots (`[step_1 (low), step_2 (low), ..., final_SoM (high)]`)
/// in ONE single API call across OpenAI/Doubao, Gemini, and Anthropic protocols!
#[allow(clippy::too_many_arguments)]
fn post_vision_model_multi<FDelta>(
    cfg: &AppConfig,
    system_prompt: &str,
    user_text: &str,
    frames: &[VisionFrame],
    opts: VisionCallOptions,
    abort: &Arc<AtomicBool>,
    mut on_delta: FDelta,
) -> Result<(String, u64), String>
where
    FDelta: FnMut(&str),
{
    let t0 = Instant::now();
    let client = shared_http_client();
    let key = cfg.active_api_key();
    let vision_model = cfg.active_vision_model();
    let multi = frames.len() > 1;

    if cfg.vision_uses_anthropic() {
        let mut content = Vec::with_capacity(frames.len() * 2 + 1);
        for f in frames {
            if multi && !f.label.is_empty() {
                content.push(serde_json::json!({ "type": "text", "text": f.label }));
            }
            content.push(serde_json::json!({
                "type": "image",
                "source": {
                    "type": "base64",
                    "media_type": "image/jpeg",
                    "data": f.jpeg_b64
                }
            }));
        }
        content.push(serde_json::json!({ "type": "text", "text": user_text }));
        // claude-sonnet-5-6 rejects `temperature` -> omit it!
        let payload = serde_json::json!({
            "model": vision_model,
            "max_tokens": opts.max_tokens,
            "system": [{
                "type": "text",
                "text": system_prompt,
                "cache_control": { "type": "ephemeral" }
            }],
            "messages": [{
                "role": "user",
                "content": content
            }]
        });
        let mut attempt = 0u8;
        let resp = loop {
            if abort.load(Ordering::Relaxed) {
                return Err("Остановлено пользователем.".into());
            }
            let req = client
                .post(cfg.anthropic_messages_url())
                .header("x-api-key", key)
                .header("Authorization", format!("Bearer {key}"))
                .header("anthropic-version", "2023-06-01")
                .json(&payload);
            match send_cancellable(req, abort) {
                Ok(r) => break r,
                Err(_) if attempt == 0 && !abort.load(Ordering::Relaxed) => {
                    attempt += 1;
                    let _ = cfg.switch_modelseed_fallback_origin();
                    std::thread::sleep(Duration::from_millis(180));
                    continue;
                }
                Err(e) => return Err(e),
            }
        };
        let status = resp.status();
        let text = resp.text().unwrap_or_default();
        if !status.is_success() {
            return Err(format_friendly_error_ru(&format!(
                "HTTP {}: {}",
                status.as_u16(),
                text
            )));
        }
        let parsed: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| format!("Некорректный JSON Anthropic: {e}"))?;
        let joined = parsed
            .get("content")
            .and_then(|c| c.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        if !opts.json_mode && opts.stream && !joined.is_empty() {
            on_delta(&joined);
        }
        return Ok((joined, t0.elapsed().as_millis() as u64));
    }

    if cfg.provider == "modelseed" && vision_model.to_ascii_lowercase().starts_with("gemini") {
        let mut gen_cfg = serde_json::json!({
            "temperature": 0.1,
            "maxOutputTokens": opts.max_tokens,
            "thinkingConfig": { "thinkingBudget": 0 }
        });
        if opts.json_mode {
            gen_cfg["responseMimeType"] = serde_json::json!("application/json");
        }
        let mut parts = Vec::with_capacity(frames.len() * 2 + 1);
        for f in frames {
            if multi && !f.label.is_empty() {
                parts.push(serde_json::json!({ "text": f.label }));
            }
            parts.push(serde_json::json!({
                "inlineData": { "mimeType": "image/jpeg", "data": f.jpeg_b64 }
            }));
        }
        parts.push(serde_json::json!({ "text": user_text }));
        let payload = serde_json::json!({
            "systemInstruction": { "parts": [{ "text": system_prompt }] },
            "contents": [{
                "role": "user",
                "parts": parts
            }],
            "generationConfig": gen_cfg
        });
        let mut attempt = 0u8;
        let resp = loop {
            if abort.load(Ordering::Relaxed) {
                return Err("Остановлено пользователем.".into());
            }
            let url = format!(
                "{}/v1beta/models/{vision_model}:generateContent",
                cfg.api_origin()
            );
            let req = client
                .post(&url)
                .header("Authorization", format!("Bearer {key}"))
                .header("x-goog-api-key", key)
                .json(&payload);
            match send_cancellable(req, abort) {
                Ok(r) => break r,
                Err(_) if attempt == 0 && !abort.load(Ordering::Relaxed) => {
                    attempt += 1;
                    let _ = cfg.switch_modelseed_fallback_origin();
                    std::thread::sleep(Duration::from_millis(180));
                    continue;
                }
                Err(e) => return Err(e),
            }
        };
        let status = resp.status();
        let text = resp.text().unwrap_or_default();
        if !status.is_success() {
            return Err(format_friendly_error_ru(&format!(
                "HTTP {}: {}",
                status.as_u16(),
                text
            )));
        }
        let parsed: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| format!("Некорректный JSON Gemini: {e}"))?;
        let joined = parsed
            .pointer("/candidates/0/content/parts")
            .and_then(|p| p.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|part| part.get("text").and_then(|t| t.as_str()))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        if !opts.json_mode && opts.stream && !joined.is_empty() {
            on_delta(&joined);
        }
        return Ok((joined, t0.elapsed().as_millis() as u64));
    }

    let mut content = Vec::with_capacity(frames.len() * 2 + 1);
    for f in frames {
        if multi && !f.label.is_empty() {
            content.push(serde_json::json!({ "type": "text", "text": f.label }));
        }
        let mut image_url_obj = serde_json::json!({
            "url": format!("data:image/jpeg;base64,{}", f.jpeg_b64)
        });
        if cfg.provider != "ollama" {
            image_url_obj["detail"] = serde_json::json!(f.detail);
        }
        content.push(serde_json::json!({
            "type": "image_url",
            "image_url": image_url_obj
        }));
    }
    content.push(serde_json::json!({ "type": "text", "text": user_text }));
    let messages = serde_json::json!([
        { "role": "system", "content": system_prompt },
        { "role": "user", "content": content }
    ]);
    post_openai_chat_streaming(
        cfg,
        vision_model,
        messages,
        opts.json_mode,
        opts.max_tokens,
        opts.stream,
        abort,
        on_delta,
    )
}

#[allow(clippy::too_many_arguments)]
fn post_vision_model_ex<FDelta>(
    cfg: &AppConfig,
    system_prompt: &str,
    user_text: &str,
    jpeg_b64: &str,
    opts: VisionCallOptions,
    abort: &Arc<AtomicBool>,
    on_delta: FDelta,
) -> Result<(String, u64), String>
where
    FDelta: FnMut(&str),
{
    let frame = VisionFrame {
        label: String::new(),
        jpeg_b64: jpeg_b64.to_string(),
        detail: opts.detail,
    };
    post_vision_model_multi(cfg, system_prompt, user_text, &[frame], opts, abort, on_delta)
}

fn capture_clean_screen<FHide, FShow>(
    target_hwnd: isize,
    uia_nodes: &[UiElementNode],
    background_only: bool,
    hide_hud: &mut FHide,
    show_hud: &mut FShow,
) -> Result<ScreenCapture, String>
where
    FHide: FnMut(),
    FShow: FnMut(),
{
    let need_hide = !background_only && std::env::var_os("SKYDIVE_ALLOW_CAPTURE").is_some();
    if need_hide {
        hide_hud();
        std::thread::sleep(Duration::from_millis(45));
    }
    // Active-Window-Scoped Capture + Pure-Rust Set-of-Mark (`1..N`) @ 640px q58 (~25 KB sweet spot
    // verified on Doubao-Seed-2.1-lite detail=high: 1.9-2.5s, ±3.5/1000 px!). Uses 800px if uncropped fullscreen.
    let cap_dim = if target_hwnd != 0 { 640 } else { 800 };
    let cap = capture_region_with_som_jpeg_b64_ex(target_hwnd, uia_nodes, cap_dim, 58, background_only);
    if need_hide {
        show_hud();
    }
    cap
}

/// First-Principles Event-Driven Adaptive Wait (Skydive principle):
/// Polls active window every 70ms and wakes up IMMEDIATELY once target app/tab appears instead of blind 2.4s sleeps!
fn wait_for_window_change(prev_hwnd: isize, prev_title: &str, max_ms: u64, settle_ms: u64) {
    let deadline = Instant::now() + Duration::from_millis(max_ms);
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(70));
        let (h, t) = get_foreground_window();
        if h != 0 && !t.is_empty() && !is_skydive_own_title(&t) && (h != prev_hwnd || t != prev_title) {
            std::thread::sleep(Duration::from_millis(settle_ms));
            return;
        }
    }
}

fn resolve_user_file_path(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'');
    if trimmed.is_empty() {
        return Err("Пустой путь к файлу.".into());
    }
    if trimmed.contains("..") {
        return Err("Относительные переходы '..' запрещены.".into());
    }
    let desktop = dirs::desktop_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    let docs = dirs::document_dir().unwrap_or_else(|| desktop.clone());
    let downloads = dirs::download_dir().unwrap_or_else(|| desktop.clone());
    let pictures = dirs::picture_dir().unwrap_or_else(|| desktop.clone());
    let music = dirs::audio_dir().unwrap_or_else(|| desktop.clone());
    let videos = dirs::video_dir().unwrap_or_else(|| desktop.clone());
    let appdata_roaming = dirs::config_dir().unwrap_or_else(|| desktop.clone());
    let appdata_local = dirs::data_local_dir().unwrap_or_else(|| desktop.clone());
    let reports = desktop.join("Отчёты Skydive");

    let norm_raw = trimmed.replace('\\', "/");
    let low_raw = norm_raw.to_lowercase();
    if low_raw == ".claude"
        || low_raw.starts_with(".claude/")
        || low_raw.contains("/.claude/")
        || low_raw.ends_with("/.claude")
    {
        return Err("Доступ к каталогу .claude запрещён политикой безопасности.".into());
    }
    let home = dirs::home_dir().unwrap_or_else(|| desktop.clone());
    let low_trim = low_raw.trim_end_matches('/');
    if low_trim == "~" || low_trim == "%userprofile%" {
        return Ok(home);
    }
    if low_trim == "%appdata%" {
        return Ok(appdata_roaming);
    }
    if low_trim == "%localappdata%" {
        return Ok(appdata_local);
    }
    let norm = if let Some(rest) = norm_raw.strip_prefix("~/") {
        rest
    } else if low_raw.starts_with("%userprofile%/") {
        &norm_raw["%userprofile%/".len()..]
    } else {
        norm_raw.as_str()
    };
    let low = norm.to_lowercase();
    if low == "desktop" || low == "рабочий стол" {
        return Ok(desktop);
    }
    if low == "documents" || low == "документы" {
        return Ok(docs);
    }
    if low == "downloads" || low == "загрузки" {
        return Ok(downloads);
    }
    if low == "pictures" || low == "изображения" {
        return Ok(pictures);
    }
    if low == "music" || low == "музыка" {
        return Ok(music);
    }
    if low == "videos" || low == "видео" {
        return Ok(videos);
    }
    if low == "reports" || low == "отчеты" || low == "отчёты" {
        let _ = std::fs::create_dir_all(&reports);
        return Ok(reports);
    }
    for (prefix, base) in [
        ("desktop/", &desktop),
        ("documents/", &docs),
        ("downloads/", &downloads),
        ("pictures/", &pictures),
        ("music/", &music),
        ("videos/", &videos),
        ("reports/", &reports),
        ("%appdata%/", &appdata_roaming),
        ("appdata/roaming/", &appdata_roaming),
        ("%localappdata%/", &appdata_local),
        ("appdata/local/", &appdata_local),
    ] {
        if low.starts_with(prefix) {
            if prefix == "reports/" {
                let _ = std::fs::create_dir_all(&reports);
            }
            return Ok(base.join(&norm[prefix.len()..]));
        }
    }
    let p = PathBuf::from(trimmed);
    if p.is_absolute() {
        // Scope reads/writes cleanly inside user's home directory (case-insensitive on Windows NTFS!)
        if let Some(home) = dirs::home_dir() {
            let p_norm = p.to_string_lossy().replace('\\', "/").to_lowercase();
            let h_norm = home
                .to_string_lossy()
                .replace('\\', "/")
                .trim_end_matches('/')
                .to_lowercase();
            if p_norm == h_norm || p_norm.starts_with(&format!("{h_norm}/")) {
                return Ok(p);
            }
        }
        return Err("Доступ к файлам ограничен домашней папкой пользователя.".into());
    }
    // Plain filename -> place directly on Desktop for instant user visibility!
    Ok(desktop.join(trimmed))
}

fn collect_dir_entries_recursive(
    root: &std::path::Path,
    recursive: bool,
    depth: usize,
    ext_low: Option<&str>,
    min_bytes: u64,
    include_empty_dirs: bool,
    dirs_out: &mut Vec<String>,
    items: &mut Vec<(std::time::SystemTime, String, u64)>,
) {
    if depth > 10 || items.len() >= 400 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            let is_empty = std::fs::read_dir(&path)
                .map(|mut rd| rd.next().is_none())
                .unwrap_or(false);
            if ext_low.is_none() && min_bytes == 0 {
                if include_empty_dirs && is_empty {
                    dirs_out.push(format!("• [EMPTY DIR] {}", path.display()));
                } else {
                    dirs_out.push(format!("• [DIR] {}", path.display()));
                }
            } else if include_empty_dirs && is_empty {
                dirs_out.push(format!("• [EMPTY DIR] {}", path.display()));
            }
            if recursive {
                collect_dir_entries_recursive(
                    &path,
                    true,
                    depth + 1,
                    ext_low,
                    min_bytes,
                    include_empty_dirs,
                    dirs_out,
                    items,
                );
            }
        } else if meta.is_file() {
            let name = entry.file_name().to_string_lossy().to_string();
            if let Some(ext) = ext_low {
                if !name.to_ascii_lowercase().ends_with(ext) {
                    continue;
                }
            }
            let sz = meta.len();
            if sz < min_bytes {
                continue;
            }
            let mtime = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
            items.push((mtime, path.display().to_string(), sz));
        }
    }
}

fn list_user_dir_summary(
    dir_key: &str,
    ext_filter: Option<&str>,
    recursive: bool,
    min_bytes: u64,
    include_empty_dirs: bool,
) -> Result<String, String> {
    let dk_low = dir_key.trim().to_ascii_lowercase();
    let target = if dk_low.is_empty() {
        dirs::desktop_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."))
    } else if matches!(
        dk_low.as_str(),
        "/" | "\\" | "~" | "home" | "user" | "c:\\" | "c:/" | "c:\\users" | "c:/users"
    ) {
        dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
    } else {
        resolve_user_file_path(dir_key)?
    };
    if !target.is_dir() {
        return Err(format!("Папка не найдена: {}", target.display()));
    }
    let ext_low = ext_filter
        .map(|e| e.trim().trim_start_matches('*').to_ascii_lowercase())
        .filter(|e| !e.is_empty());
    let mut dirs_out: Vec<String> = Vec::new();
    let mut items: Vec<(std::time::SystemTime, String, u64)> = Vec::new();
    collect_dir_entries_recursive(
        &target,
        recursive,
        0,
        ext_low.as_deref(),
        min_bytes,
        include_empty_dirs,
        &mut dirs_out,
        &mut items,
    );
    items.sort_by(|a, b| b.0.cmp(&a.0));
    let total_bytes: u64 = items.iter().map(|(_, _, sz)| *sz).sum();
    let mut lines: Vec<String> = dirs_out.into_iter().take(40).collect();
    for (_, full_p, sz) in items.into_iter().take(80) {
        if sz >= 1024 * 1024 {
            let mb = (sz as f64) / (1024.0 * 1024.0);
            lines.push(format!("• {full_p} ({sz} Б / {mb:.2} МБ)"));
        } else {
            lines.push(format!("• {full_p} ({sz} Б)"));
        }
    }
    if lines.is_empty() {
        Ok(format!(
            "Папка {} пуста (или нет совпадений).",
            target.display()
        ))
    } else {
        Ok(format!(
            "Содержимое {} (итого {} Б / {:.2} МБ):\n{}",
            target.display(),
            total_bytes,
            (total_bytes as f64) / (1024.0 * 1024.0),
            lines.join("\n")
        ))
    }
}

fn copy_dir_recursive(src: &std::path::Path, dst: &std::path::Path) -> Result<usize, String> {
    std::fs::create_dir_all(dst)
        .map_err(|e| format!("Не удалось создать {}: {e}", dst.display()))?;
    let mut count = 0usize;
    for entry in std::fs::read_dir(src)
        .map_err(|e| format!("Не удалось прочитать {}: {e}", src.display()))?
        .flatten()
    {
        let sp = entry.path();
        let dp = dst.join(entry.file_name());
        if sp.is_dir() {
            count += copy_dir_recursive(&sp, &dp)?;
        } else if sp.is_file() {
            std::fs::copy(&sp, &dp)
                .map_err(|e| format!("Не удалось скопировать {}: {e}", sp.display()))?;
            count += 1;
        }
    }
    Ok(count)
}

fn remove_empty_subdirs_bottom_up(
    dir: &std::path::Path,
    is_root: bool,
    removed: &mut Vec<String>,
) -> Result<(), String> {
    let entries: Vec<std::fs::DirEntry> = std::fs::read_dir(dir)
        .map_err(|e| format!("Не удалось прочитать {}: {e}", dir.display()))?
        .flatten()
        .collect();
    for entry in entries {
        let p = entry.path();
        if p.is_dir() {
            remove_empty_subdirs_bottom_up(&p, false, removed)?;
        }
    }
    if !is_root {
        let empty_now = std::fs::read_dir(dir)
            .map(|mut rd| rd.next().is_none())
            .unwrap_or(false);
        if empty_now {
            std::fs::remove_dir(dir)
                .map_err(|e| format!("Не удалось удалить пустую папку {}: {e}", dir.display()))?;
            removed.push(dir.display().to_string());
        }
    }
    Ok(())
}

fn collect_zip_files_recursive(
    base: &std::path::Path,
    cur: &std::path::Path,
    skip_out: &std::path::Path,
    out: &mut Vec<(String, Vec<u8>)>,
) -> Result<(), String> {
    for entry in std::fs::read_dir(cur)
        .map_err(|e| format!("Не удалось прочитать {}: {e}", cur.display()))?
        .flatten()
    {
        let p = entry.path();
        if p == skip_out {
            continue;
        }
        if p.is_dir() {
            collect_zip_files_recursive(base, &p, skip_out, out)?;
        } else if p.is_file() {
            let rel = p
                .strip_prefix(base)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            let data = std::fs::read(&p)
                .map_err(|e| format!("Не удалось прочитать {}: {e}", p.display()))?;
            out.push((rel, data));
        }
    }
    Ok(())
}

/// Strips JSONC `//` line comments and `/* ... */` block comments cleanly outside JSON strings.
fn strip_jsonc_comments(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0usize;
    let mut in_str = false;
    let mut esc = false;
    while i < bytes.len() {
        if in_str {
            let ch = raw[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_str = false;
            }
            i += ch.len_utf8();
            continue;
        }
        if bytes[i] == b'"' {
            in_str = true;
            out.push('"');
            i += 1;
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            if i + 1 < bytes.len() {
                i += 2;
            }
            continue;
        }
        let ch = raw[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Standard RFC 7396 recursive JSON Merge Patch preserving all sibling keys.
pub fn json_deep_merge(target: &mut serde_json::Value, patch: &serde_json::Value) {
    match (target, patch) {
        (serde_json::Value::Object(t_map), serde_json::Value::Object(p_map)) => {
            for (k, v) in p_map {
                if v.is_null() {
                    t_map.remove(k);
                } else {
                    match t_map.get_mut(k) {
                        Some(existing) if existing.is_object() && v.is_object() => {
                            json_deep_merge(existing, v);
                        }
                        _ => {
                            t_map.insert(k.clone(), v.clone());
                        }
                    }
                }
            }
        }
        (t, p) => {
            *t = p.clone();
        }
    }
}

fn count_overlapping_or_nonoverlapping(haystack: &str, needle: &str, case_insensitive: bool) -> (usize, usize) {
    if needle.is_empty() {
        return (0, 0);
    }
    let (h, n) = if case_insensitive {
        (haystack.to_lowercase(), needle.to_lowercase())
    } else {
        (haystack.to_string(), needle.to_string())
    };
    let substr_cnt = h.matches(&n).count();
    // Whole-word match count (ASCII/Unicode alphanumeric boundary check)
    let mut whole_cnt = 0usize;
    let hb = h.as_bytes();
    let nb_len = n.len();
    for (idx, _) in h.match_indices(&n) {
        let left_ok = if idx == 0 {
            true
        } else {
            !h[..idx]
                .chars()
                .next_back()
                .map(|c| c.is_alphanumeric() || c == '_')
                .unwrap_or(false)
        };
        let right_idx = idx + nb_len;
        let right_ok = if right_idx >= hb.len() {
            true
        } else {
            !h[right_idx..]
                .chars()
                .next()
                .map(|c| c.is_alphanumeric() || c == '_')
                .unwrap_or(false)
        };
        if left_ok && right_ok {
            whole_cnt += 1;
        }
    }
    (substr_cnt, whole_cnt)
}

/// General-purpose LibreOffice UNO Python helper SDK staged automatically into `PYTHONPATH`
/// whenever `run_python(use_libreoffice_uno=true)` executes. Zero app/task hardcoding!
const SKYDIVE_UNO_SDK_PY: &str = r##""""General-purpose headless LibreOffice UNO helper SDK for ru-skydive."""
import os
import time
import uno
from com.sun.star.beans import PropertyValue


def _pv(name, value):
    p = PropertyValue()
    p.Name = name
    p.Value = value
    return p


def to_file_url(path):
    return uno.systemPathToFileUrl(os.path.abspath(str(path)))


def connect(port=None, retries=25, delay=0.25):
    p = int(port or os.environ.get("SKYDIVE_UNO_PORT", "2002"))
    local_ctx = uno.getComponentContext()
    resolver = local_ctx.ServiceManager.createInstanceWithContext(
        "com.sun.star.bridge.UnoUrlResolver", local_ctx
    )
    url = f"uno:socket,host=127.0.0.1,port={p};urp;StarOffice.ComponentContext"
    last_err = None
    for _ in range(retries):
        try:
            ctx = resolver.resolve(url)
            smgr = ctx.ServiceManager
            desktop = smgr.createInstanceWithContext("com.sun.star.frame.Desktop", ctx)
            return ctx, smgr, desktop
        except Exception as e:
            last_err = e
            time.sleep(delay)
    raise RuntimeError(f"Failed to connect LibreOffice UNO on port {p}: {last_err}")


_PENDING_PIVOT_XML_PATCHES = []
_PENDING_FONT_RGB_PATCHES = []
_PENDING_DXF_COLOR_PATCHES = []


def open_doc(path, read_only=False):
    _PENDING_PIVOT_XML_PATCHES.clear()
    _PENDING_FONT_RGB_PATCHES.clear()
    _PENDING_DXF_COLOR_PATCHES.clear()
    _, _, desktop = connect()
    abs_path = os.path.abspath(str(path))
    target_url = to_file_url(abs_path)
    # Close any stale open handle for this exact file left behind by an earlier failed UNO step
    try:
        comps = desktop.getComponents().createEnumeration()
        while comps.hasMoreElements():
            c = comps.nextElement()
            try:
                cu = c.getURL() if hasattr(c, "getURL") else ""
                if cu and os.path.abspath(uno.fileUrlToSystemPath(cu)).lower() == abs_path.lower():
                    try:
                        c.close(True)
                    except Exception:
                        c.dispose()
            except Exception:
                pass
    except Exception:
        pass
    # Clear orphaned LibreOffice lockfile left behind if an earlier UNO script failed before close
    lock_file = os.path.join(os.path.dirname(abs_path), f".~lock.{os.path.basename(abs_path)}#")
    if os.path.exists(lock_file):
        try:
            os.remove(lock_file)
        except Exception:
            pass
    props = [_pv("Hidden", True)]
    if read_only:
        props.append(_pv("ReadOnly", True))
    doc = desktop.loadComponentFromURL(target_url, "_blank", 0, tuple(props))
    if doc is None:
        raise RuntimeError(f"LibreOffice could not open document: {path}")
    if (not read_only) and hasattr(doc, "isReadonly") and doc.isReadonly():
        raise RuntimeError(f"LibreOffice opened document ReadOnly (locked): {path}")
    return doc


def _patch_ooxml_pivot_fields(xlsx_path, patches):
    """Restores exact OOXML `<dataField fld=.../>` indices for self-counted pivot fields while preserving LibreOffice native export semantics."""
    if not patches or not str(xlsx_path).lower().endswith(".xlsx") or not os.path.isfile(xlsx_path):
        return
    import zipfile, xml.etree.ElementTree as ET
    ns = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
    ET.register_namespace("", ns)
    tmp_zip = str(xlsx_path) + ".skydive_tmp.zip"
    changed = False
    with zipfile.ZipFile(xlsx_path, "r") as zin, zipfile.ZipFile(tmp_zip, "w", zipfile.ZIP_DEFLATED) as zout:
        for item in zin.infolist():
            raw = zin.read(item.filename)
            if item.filename.startswith("xl/pivotTables/pivotTable") and item.filename.endswith(".xml"):
                try:
                    root = ET.fromstring(raw)
                    pt_name = root.attrib.get("name", "")
                    file_changed = False
                    for p_name, old_fld, new_fld in patches:
                        if not p_name or pt_name == p_name:
                            for df in root.findall(f".//{{{ns}}}dataField"):
                                if df.attrib.get("fld") == str(old_fld):
                                    df.attrib["fld"] = str(new_fld)
                                    file_changed = True
                    if file_changed:
                        changed = True
                        raw = ET.tostring(root, encoding="utf-8", xml_declaration=True)
                except Exception:
                    pass
            zout.writestr(item, raw)
    if changed:
        os.replace(tmp_zip, xlsx_path)
    elif os.path.exists(tmp_zip):
        os.remove(tmp_zip)


def _patch_ooxml_font_rgb(xlsx_path, font_patches):
    """Ensures explicit `set_cell_style(..., font_rgb=...)` colors export as OOXML `<color rgb='FFXXXXXX'/>`
    even when LibreOffice 25+ leaves an inherited `theme='1'` attribute on the cell's font entry."""
    if not font_patches or not str(xlsx_path).lower().endswith(".xlsx") or not os.path.isfile(xlsx_path):
        return
    import copy, re, zipfile, xml.etree.ElementTree as ET
    ns = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
    rns = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
    ET.register_namespace("", ns)
    ET.register_namespace("r", rns)
    with zipfile.ZipFile(xlsx_path, "r") as zin:
        names = zin.namelist()
        if "xl/workbook.xml" not in names or "xl/_rels/workbook.xml.rels" not in names or "xl/styles.xml" not in names:
            return
        wb_root = ET.fromstring(zin.read("xl/workbook.xml"))
        rels_root = ET.fromstring(zin.read("xl/_rels/workbook.xml.rels"))
        rid_to_target = {r.attrib.get("Id"): r.attrib.get("Target", "").lstrip("/") for r in rels_root}
        sheet_to_path = {}
        for sh in wb_root.findall(f".//{{{ns}}}sheet"):
            rid = sh.attrib.get(f"{{{rns}}}id")
            tgt = rid_to_target.get(rid, "")
            if tgt and not tgt.startswith("xl/"):
                tgt = "xl/" + tgt
            sheet_to_path[sh.attrib.get("name", "")] = tgt

        styles_root = ET.fromstring(zin.read("xl/styles.xml"))
        fonts_el = styles_root.find(f"{{{ns}}}fonts")
        xfs_el = styles_root.find(f"{{{ns}}}cellXfs")
        if fonts_el is None or xfs_el is None:
            return
        fonts_list = list(fonts_el)
        xfs_list = list(xfs_el)
        ws_updates = {}
        styles_changed = False

        def _col_to_num(col):
            v = 0
            for ch in col.upper():
                v = v * 26 + (ord(ch) - 64)
            return v

        def _num_to_col(n):
            out = ""
            while n > 0:
                n, rem = divmod(n - 1, 26)
                out = chr(65 + rem) + out
            return out

        def _expand_a1(rng_a1):
            parts = str(rng_a1).replace("$", "").split(":")
            m1 = re.match(r"^([A-Za-z]+)(\d+)$", parts[0].strip())
            if not m1:
                return []
            c1, r1 = _col_to_num(m1.group(1)), int(m1.group(2))
            if len(parts) == 2:
                m2 = re.match(r"^([A-Za-z]+)(\d+)$", parts[1].strip())
                c2, r2 = (_col_to_num(m2.group(1)), int(m2.group(2))) if m2 else (c1, r1)
            else:
                c2, r2 = c1, r1
            return [f"{_num_to_col(c)}{r}" for r in range(min(r1, r2), max(r1, r2) + 1) for c in range(min(c1, c2), max(c1, c2) + 1)]

        for sname, rng_a1, rgb_int in font_patches:
            wpath = sheet_to_path.get(sname)
            if not wpath or wpath not in names:
                continue
            ws_root = ws_updates.get(wpath)
            if ws_root is None:
                ws_root = ET.fromstring(zin.read(wpath))
            targets = set(_expand_a1(rng_a1))
            argb = f"FF{rgb_int:06X}"
            ws_mod = False
            for c_el in ws_root.findall(f".//{{{ns}}}c"):
                if c_el.attrib.get("r") in targets:
                    s_idx = int(c_el.attrib.get("s", "0"))
                    if 0 <= s_idx < len(xfs_list):
                        old_xf = xfs_list[s_idx]
                        f_idx = int(old_xf.attrib.get("fontId", "0"))
                        if 0 <= f_idx < len(fonts_list):
                            new_font = copy.deepcopy(fonts_list[f_idx])
                            col_el = new_font.find(f"{{{ns}}}color")
                            if col_el is None:
                                col_el = ET.SubElement(new_font, f"{{{ns}}}color")
                            col_el.attrib.clear()
                            col_el.attrib["rgb"] = argb
                            new_f_idx = len(fonts_list)
                            fonts_el.append(new_font)
                            fonts_list.append(new_font)
                            fonts_el.attrib["count"] = str(len(fonts_list))

                            new_xf = copy.deepcopy(old_xf)
                            new_xf.attrib["fontId"] = str(new_f_idx)
                            new_xf.attrib["applyFont"] = "1"
                            new_xf_idx = len(xfs_list)
                            xfs_el.append(new_xf)
                            xfs_list.append(new_xf)
                            xfs_el.attrib["count"] = str(len(xfs_list))

                            c_el.attrib["s"] = str(new_xf_idx)
                            ws_mod = True
                            styles_changed = True
            if ws_mod:
                ws_updates[wpath] = ws_root

        if not styles_changed:
            return
        tmp_zip = str(xlsx_path) + ".skydive_font_tmp.zip"
        with zipfile.ZipFile(tmp_zip, "w", zipfile.ZIP_DEFLATED) as zout:
            for item in zin.infolist():
                if item.filename == "xl/styles.xml":
                    raw = ET.tostring(styles_root, encoding="utf-8", xml_declaration=True)
                elif item.filename in ws_updates:
                    raw = ET.tostring(ws_updates[item.filename], encoding="utf-8", xml_declaration=True)
                else:
                    raw = zin.read(item.filename)
                zout.writestr(item, raw)
    os.replace(tmp_zip, xlsx_path)


def _patch_ooxml_dxf_colors(xlsx_path, dxf_patches):
    """Ensures conditional-formatting `<dxf>` entries emitted by LibreOffice 25+ serialize explicit
    8-digit OOXML ARGB `<color rgb='FFXXXXXX'/>` on font/fill instead of inherited `theme` or 6-digit values."""
    if not dxf_patches or not str(xlsx_path).lower().endswith(".xlsx") or not os.path.isfile(xlsx_path):
        return
    import zipfile, xml.etree.ElementTree as ET
    ns = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
    ET.register_namespace("", ns)
    with zipfile.ZipFile(xlsx_path, "r") as zin:
        if "xl/styles.xml" not in zin.namelist():
            return
        styles_root = ET.fromstring(zin.read("xl/styles.xml"))
        dxfs_el = styles_root.find(f"{{{ns}}}dxfs")
        if dxfs_el is None:
            return
        dxf_list = list(dxfs_el)
        if not dxf_list:
            return
        changed = False
        # Match newly added dxf entries from the tail (LibreOffice appends each new CF style as a <dxf>)
        tail_dxfs = dxf_list[-len(dxf_patches):]
        for dxf_el, (font_rgb, bg_rgb) in zip(tail_dxfs, dxf_patches):
            if font_rgb is not None:
                argb = f"FF{font_rgb:06X}"
                f_el = dxf_el.find(f"{{{ns}}}font")
                if f_el is None:
                    f_el = ET.SubElement(dxf_el, f"{{{ns}}}font")
                c_el = f_el.find(f"{{{ns}}}color")
                if c_el is None:
                    c_el = ET.SubElement(f_el, f"{{{ns}}}color")
                c_el.attrib.clear()
                c_el.attrib["rgb"] = argb
                changed = True
            if bg_rgb is not None:
                argb = f"FF{bg_rgb:06X}"
                fill_el = dxf_el.find(f"{{{ns}}}fill")
                if fill_el is None:
                    fill_el = ET.SubElement(dxf_el, f"{{{ns}}}fill")
                pf_el = fill_el.find(f"{{{ns}}}patternFill")
                if pf_el is None:
                    pf_el = ET.SubElement(fill_el, f"{{{ns}}}patternFill", {"patternType": "solid"})
                for tag in ("fgColor", "bgColor"):
                    ce = pf_el.find(f"{{{ns}}}{tag}")
                    if ce is None:
                        ce = ET.SubElement(pf_el, f"{{{ns}}}{tag}")
                    ce.attrib.clear()
                    ce.attrib["rgb"] = argb
                changed = True
        if not changed:
            return
        tmp_zip = str(xlsx_path) + ".skydive_dxf_tmp.zip"
        with zipfile.ZipFile(tmp_zip, "w", zipfile.ZIP_DEFLATED) as zout:
            for item in zin.infolist():
                if item.filename == "xl/styles.xml":
                    raw = ET.tostring(styles_root, encoding="utf-8", xml_declaration=True)
                else:
                    raw = zin.read(item.filename)
                zout.writestr(item, raw)
    os.replace(tmp_zip, xlsx_path)


def _normalize_ooxml_theme_black(xlsx_path):
    """Normalizes LibreOffice 25+ inherited `<fonts><font><color theme='1'/>` (with no `tint`) to explicit
    `<color rgb='FF000000'/>` in `xl/styles.xml`, matching Excel / LibreOffice 7 / openpyxl ARGB semantics."""
    if not str(xlsx_path).lower().endswith(".xlsx") or not os.path.isfile(xlsx_path):
        return
    import zipfile, xml.etree.ElementTree as ET
    ns = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
    ET.register_namespace("", ns)
    with zipfile.ZipFile(xlsx_path, "r") as zin:
        if "xl/styles.xml" not in zin.namelist():
            return
        styles_root = ET.fromstring(zin.read("xl/styles.xml"))
        fonts_el = styles_root.find(f"{{{ns}}}fonts")
        if fonts_el is None:
            return
        changed = False
        for f_el in fonts_el.findall(f"{{{ns}}}font"):
            c_el = f_el.find(f"{{{ns}}}color")
            if c_el is not None and c_el.attrib.get("theme") == "1" and "tint" not in c_el.attrib and "rgb" not in c_el.attrib:
                c_el.attrib.clear()
                c_el.attrib["rgb"] = "FF000000"
                changed = True
        if not changed:
            return
        tmp_zip = str(xlsx_path) + ".skydive_theme_tmp.zip"
        with zipfile.ZipFile(tmp_zip, "w", zipfile.ZIP_DEFLATED) as zout:
            for item in zin.infolist():
                if item.filename == "xl/styles.xml":
                    raw = ET.tostring(styles_root, encoding="utf-8", xml_declaration=True)
                else:
                    raw = zin.read(item.filename)
                zout.writestr(item, raw)
    os.replace(tmp_zip, xlsx_path)


def save_doc(doc, path=None, close=True):
    patches = list(_PENDING_PIVOT_XML_PATCHES)
    _PENDING_PIVOT_XML_PATCHES.clear()
    font_patches = list(_PENDING_FONT_RGB_PATCHES)
    _PENDING_FONT_RGB_PATCHES.clear()
    dxf_patches = list(_PENDING_DXF_COLOR_PATCHES)
    _PENDING_DXF_COLOR_PATCHES.clear()
    cur_path = None
    try:
        cur_url = doc.getURL()
        if cur_url:
            cur_path = os.path.abspath(uno.fileUrlToSystemPath(cur_url))
    except Exception:
        cur_path = None
    if hasattr(doc, "calculateAll"):
        try:
            doc.calculateAll()
        except Exception:
            pass
    same_as_open = (path is None) or (
        cur_path is not None and os.path.abspath(str(path)).lower() == cur_path.lower()
    )
    if same_as_open:
        target_path = cur_path
        doc.store()
    else:
        target_path = os.path.abspath(str(path))
        ext = os.path.splitext(str(path))[1].lower()
        filt_map = {
            ".xlsx": "Calc Office Open XML",
            ".ods": "calc8",
            ".csv": "Text - txt - csv (StarCalc)",
            ".docx": "MS Word 2007 XML",
            ".odt": "writer8",
            ".pdf": "calc_pdf_Export" if hasattr(doc, "Sheets") else "writer_pdf_Export",
        }
        props = [_pv("Overwrite", True)]
        if ext in filt_map:
            props.append(_pv("FilterName", filt_map[ext]))
        doc.storeToURL(to_file_url(target_path), tuple(props))
    if close:
        try:
            doc.close(True)
        except Exception:
            try:
                doc.dispose()
            except Exception:
                pass
    if patches and target_path:
        _patch_ooxml_pivot_fields(target_path, patches)
    if font_patches and target_path:
        _patch_ooxml_font_rgb(target_path, font_patches)
    if dxf_patches and target_path:
        _patch_ooxml_dxf_colors(target_path, dxf_patches)
    if target_path and str(target_path).lower().endswith(".xlsx"):
        _normalize_ooxml_theme_black(target_path)


def ensure_sheet(doc, sheet_name, index=None):
    sheets = doc.Sheets
    if not sheets.hasByName(sheet_name):
        pos = sheets.getCount() if index is None else max(0, min(int(index), sheets.getCount()))
        sheets.insertNewByName(sheet_name, pos)
    return sheets.getByName(sheet_name)


def _parse_rgb(color):
    if color is None:
        return None
    if isinstance(color, int):
        return color & 0xFFFFFF
    s = str(color).strip().lstrip("#")
    if len(s) == 8:
        s = s[2:]
    return int(s, 16) & 0xFFFFFF


def _norm_func(name):
    m = {
        "SUM": "SUM",
        "COUNT": "COUNT",
        "COUNTNUMS": "COUNTNUMS",
        "AVERAGE": "AVERAGE",
        "AVG": "AVERAGE",
        "MEAN": "AVERAGE",
        "MAX": "MAX",
        "MIN": "MIN",
        "PRODUCT": "PRODUCT",
        "STDEV": "STDEV",
        "VAR": "VAR",
    }
    key = m.get(str(name).strip().upper(), "SUM")
    return uno.Enum("com.sun.star.sheet.GeneralFunction", key)


def set_cell_style(
    doc,
    sheet_name,
    range_a1,
    bg_rgb=None,
    font_rgb=None,
    bold=None,
    merge=False,
    number_format=None,
    h_align=None,
):
    ws = ensure_sheet(doc, sheet_name)
    rng = ws.getCellRangeByName(range_a1)
    if merge:
        rng.merge(True)
    if bg_rgb is not None:
        rng.CellBackColor = _parse_rgb(bg_rgb)
    if font_rgb is not None:
        rgb_v = _parse_rgb(font_rgb)
        try:
            rng.CharColorTheme = -1
        except Exception:
            pass
        rng.CharColor = rgb_v
        _PENDING_FONT_RGB_PATCHES.append((sheet_name, range_a1, rgb_v))
    if bold is not None:
        rng.CharWeight = 150.0 if bold else 100.0
    if h_align:
        align_map = {"LEFT": "LEFT", "CENTER": "CENTER", "RIGHT": "RIGHT", "STANDARD": "STANDARD"}
        key = align_map.get(str(h_align).strip().upper(), "STANDARD")
        rng.HoriJustify = uno.Enum("com.sun.star.table.CellHoriJustify", key)
    if number_format:
        nf = doc.getNumberFormats()
        loc = uno.createUnoStruct("com.sun.star.lang.Locale")
        fmt_id = nf.queryKey(number_format, loc, True)
        if fmt_id == -1:
            fmt_id = nf.addNew(number_format, loc)
        rng.NumberFormat = fmt_id
    return rng


def add_conditional_format(
    doc,
    sheet_name,
    range_a1,
    operator="FORMULA",
    formula1="",
    formula2="",
    style_name="SkydiveCF1",
    bg_rgb=None,
    font_rgb=None,
    bold=None,
    clear_existing=False,
):
    """Applies a native LibreOffice Calc ConditionalFormat with a named CellStyle (exports clean OOXML dxf)."""
    styles = doc.StyleFamilies.getByName("CellStyles")
    if not styles.hasByName(style_name):
        st = doc.createInstance("com.sun.star.style.CellStyle")
        styles.insertByName(style_name, st)
    st = styles.getByName(style_name)
    bg_val = _parse_rgb(bg_rgb) if bg_rgb is not None else None
    font_val = _parse_rgb(font_rgb) if font_rgb is not None else None
    if bg_val is not None:
        st.CellBackColor = bg_val
    if font_val is not None:
        try:
            st.CharColorTheme = -1
        except Exception:
            pass
        st.CharColor = font_val
    if bold is not None:
        st.CharWeight = 150.0 if bold else 100.0
    if font_val is not None or bg_val is not None:
        _PENDING_DXF_COLOR_PATCHES.append((font_val, bg_val))

    ws = ensure_sheet(doc, sheet_name)
    rng = ws.getCellRangeByName(range_a1)
    cf = rng.ConditionalFormat
    if clear_existing:
        try:
            cf.clear()
        except Exception:
            pass
    op_map = {
        "FORMULA": "FORMULA",
        "EQUAL": "EQUAL",
        "NOT_EQUAL": "NOT_EQUAL",
        "GREATER": "GREATER",
        "GREATER_EQUAL": "GREATER_EQUAL",
        "LESS": "LESS",
        "LESS_EQUAL": "LESS_EQUAL",
        "BETWEEN": "BETWEEN",
    }
    op_enum = uno.Enum("com.sun.star.sheet.ConditionOperator", op_map.get(str(operator).upper(), "FORMULA"))
    entry = [
        _pv("Operator", op_enum),
        _pv("Formula1", str(formula1)),
        _pv("StyleName", style_name),
        _pv("SourcePosition", rng.getCellByPosition(0, 0).getCellAddress()),
    ]
    if formula2:
        entry.append(_pv("Formula2", str(formula2)))
    cf.addNew(tuple(entry))
    rng.ConditionalFormat = cf
    return cf


def create_pivot_table(
    doc,
    src_sheet,
    src_range_a1,
    dst_sheet,
    dst_cell_a1="A1",
    row_fields=(),
    col_fields=(),
    data_fields=(),
    page_fields=(),
    name="PivotTable1",
    col_grand=True,
    row_grand=True,
    data_layout=None,
    show_filter_button=False,
):
    """Creates a native LibreOffice Calc DataPilot / OOXML PivotTable.
    data_fields accepts "Col" | ("Col", "SUM") | ("Col", "COUNT", "PERCENT_OF_COLUMN"|"PERCENT_OF_ROW"|"PERCENT_OF_TOTAL").
    """
    sheets = doc.Sheets
    src_idx = 0
    for _i in range(sheets.getCount()):
        if sheets.getByIndex(_i).getName() == src_sheet:
            src_idx = _i
            break
    # Match native Excel & LibreOffice Calc "Insert -> Pivot Table -> New sheet":
    # a newly created pivot sheet is inserted immediately left of the source sheet.
    dst_ws = ensure_sheet(doc, dst_sheet, index=src_idx)
    src_ws = doc.Sheets.getByName(src_sheet)
    src_rng_clean = str(src_range_a1).split("!", 1)[-1].strip()
    dst_cell_clean = str(dst_cell_a1).split("!", 1)[-1].strip()
    src_addr = src_ws.getCellRangeByName(src_rng_clean).getRangeAddress()
    dst_addr = dst_ws.getCellRangeByName(dst_cell_clean).getCellByPosition(0, 0).getCellAddress()

    # If a 1-column source range self-counts an axis field, widen by 1 adjacent non-empty header column
    # so UNO can hold both ROW and DATA orientations while OOXML trims back to the exact axis column.
    axis_lower = {str(x).strip().lower() for x in list(row_fields) + list(col_fields) + list(page_fields)}
    needs_self_count = False
    for item in data_fields:
        if isinstance(item, dict):
            fn, agg = item.get("field") or item.get("name") or "", item.get("function") or item.get("agg") or "SUM"
        elif isinstance(item, (tuple, list)):
            fn, agg = item[0], (item[1] if len(item) > 1 else "SUM")
        else:
            fn, agg = item, "SUM"
        if str(fn).strip().lower() in axis_lower and str(agg).strip().upper() == "COUNT":
            needs_self_count = True
            break
    if needs_self_count and (src_addr.EndColumn - src_addr.StartColumn + 1) <= len(axis_lower):
        hdr_row = src_addr.StartRow
        if src_ws.getCellByPosition(src_addr.EndColumn + 1, hdr_row).getString().strip():
            src_addr.EndColumn += 1
        elif src_addr.StartColumn > 0 and src_ws.getCellByPosition(src_addr.StartColumn - 1, hdr_row).getString().strip():
            src_addr.StartColumn -= 1

    tables = dst_ws.getDataPilotTables()
    if tables.hasByName(name):
        tables.removeByName(name)
    desc = tables.createDataPilotDescriptor()
    desc.setSourceRange(src_addr)
    desc.ColumnGrand = bool(col_grand)
    desc.RowGrand = bool(row_grand)
    if hasattr(desc, "ShowFilterButton"):
        desc.ShowFilterButton = bool(show_filter_button)

    fields = desc.getDataPilotFields()
    orient_row = uno.Enum("com.sun.star.sheet.DataPilotFieldOrientation", "ROW")
    orient_col = uno.Enum("com.sun.star.sheet.DataPilotFieldOrientation", "COLUMN")
    orient_data = uno.Enum("com.sun.star.sheet.DataPilotFieldOrientation", "DATA")
    orient_page = uno.Enum("com.sun.star.sheet.DataPilotFieldOrientation", "PAGE")

    def _get_field(fname):
        if fields.hasByName(fname):
            return fields.getByName(fname)
        for i in range(fields.getCount()):
            f = fields.getByIndex(i)
            if getattr(f, "Name", "").strip().lower() == str(fname).strip().lower():
                return f
        avail = [fields.getByIndex(i).Name for i in range(fields.getCount())]
        raise KeyError(f"Pivot field '{fname}' not found; available={avail}")

    used_axes = set()
    used_indices = []
    def _field_idx(fname):
        for i in range(fields.getCount()):
            if fields.getByIndex(i).Name == fname:
                return i
        return 0
    for fn in page_fields:
        f = _get_field(fn)
        f.Orientation = orient_page
        used_axes.add(f.Name); used_indices.append(_field_idx(f.Name))
    for fn in row_fields:
        f = _get_field(fn)
        f.Orientation = orient_row
        used_axes.add(f.Name); used_indices.append(_field_idx(f.Name))
    for fn in col_fields:
        f = _get_field(fn)
        f.Orientation = orient_col
        used_axes.add(f.Name); used_indices.append(_field_idx(f.Name))
    min_axis_idx = min(used_indices) if used_indices else 0

    ref_const_map = {
        "PERCENT_OF_COLUMN": ("COLUMN_PERCENTAGE", "percentOfCol"),
        "COLUMN_PERCENTAGE": ("COLUMN_PERCENTAGE", "percentOfCol"),
        "PERCENTOFCOL": ("COLUMN_PERCENTAGE", "percentOfCol"),
        "PERCENT_OF_ROW": ("ROW_PERCENTAGE", "percentOfRow"),
        "ROW_PERCENTAGE": ("ROW_PERCENTAGE", "percentOfRow"),
        "PERCENTOFROW": ("ROW_PERCENTAGE", "percentOfRow"),
        "PERCENT_OF_TOTAL": ("TOTAL_PERCENTAGE", "percentOfTotal"),
        "TOTAL_PERCENTAGE": ("TOTAL_PERCENTAGE", "percentOfTotal"),
        "PERCENTOFTOTAL": ("TOTAL_PERCENTAGE", "percentOfTotal"),
        "INDEX": ("INDEX", "index"),
    }

    # Track exact OOXML `<dataField fld=... showDataAs=.../>` patches so `save_doc` preserves
    # both self-counted field indices and percentage showDataAs modes across LibreOffice OOXML export.
    for item in data_fields:
        ref_mode = None
        if isinstance(item, dict):
            fn = item.get("field") or item.get("name") or ""
            agg = item.get("function") or item.get("agg") or "SUM"
            ref_mode = item.get("show_as") or item.get("showDataAs") or item.get("ref_mode")
        elif isinstance(item, (tuple, list)):
            fn = item[0]
            agg = item[1] if len(item) > 1 else "SUM"
            ref_mode = item[2] if len(item) > 2 else None
        else:
            fn, agg = item, "SUM"
        f = _get_field(fn)
        orig_idx = _field_idx(f.Name)
        eff_idx = orig_idx
        if f.Name in used_axes and str(agg).strip().upper() == "COUNT":
            alt = None
            for i in range(fields.getCount()):
                cand = fields.getByIndex(i)
                if cand.Name != "Data" and cand.Name not in used_axes and i >= min_axis_idx:
                    alt = cand
                    break
            if alt is None:
                for i in range(fields.getCount()):
                    cand = fields.getByIndex(i)
                    if cand.Name != "Data" and cand.Name not in used_axes:
                        alt = cand
                        break
            if alt is not None:
                eff_idx = _field_idx(alt.Name)
                f = alt
        f.Orientation = orient_data
        f.Function = _norm_func(agg)
        if ref_mode:
            pair = ref_const_map.get(str(ref_mode).strip().upper())
            if pair:
                rk, _ = pair
                ref = uno.createUnoStruct("com.sun.star.sheet.DataPilotFieldReference")
                ref.ReferenceType = uno.getConstantByName(f"com.sun.star.sheet.DataPilotFieldReferenceType.{rk}")
                ref.ReferenceField = ""
                ref.ReferenceItemType = uno.getConstantByName("com.sun.star.sheet.DataPilotFieldReferenceItemType.NAMED")
                ref.ReferenceItemName = ""
                f.Reference = ref
        if eff_idx != orig_idx:
            _PENDING_PIVOT_XML_PATCHES.append((name, eff_idx, orig_idx))

    if data_layout and hasattr(desc, "getDataLayoutField"):
        dl = desc.getDataLayoutField()
        if dl is not None:
            dl_key = "ROW" if str(data_layout).strip().upper() == "ROW" else "COLUMN"
            dl.Orientation = uno.Enum("com.sun.star.sheet.DataPilotFieldOrientation", dl_key)

    tables.insertNewByName(name, dst_addr, desc)
    pt = tables.getByName(name)
    if hasattr(doc, "calculateAll"):
        try:
            doc.calculateAll()
        except Exception:
            pass
    out_a1, end_row_1based = dst_cell_a1, 1
    try:
        r = pt.getOutputRange()
        def _col_let(idx):
            s = ""
            n = idx + 1
            while n > 0:
                n, rem = divmod(n - 1, 26)
                s = chr(65 + rem) + s
            return s
        out_a1 = f"{_col_let(r.StartColumn)}{r.StartRow + 1}:{_col_let(r.EndColumn)}{r.EndRow + 1}"
        end_row_1based = r.EndRow + 1
    except Exception:
        pass
    return pt, out_a1, end_row_1based


def create_chart(
    doc,
    sheet_name,
    data_range_a1,
    chart_type="BarDiagram",
    pos_cm=(10.0, 1.0),
    size_cm=(14.0, 9.0),
    title=None,
    col_headers=True,
    row_headers=True,
    name="Chart1",
    stacked=False,
    vertical=None,
    data_sheet=None,
    legend_pos="RIGHT",
):
    """Creates a native LibreOffice Calc chart.
    Standard Calc/Excel orientation:
    - "BarDiagram" defaults to horizontal bars (`Vertical=True`, OOXML `barDir="bar"`)
    - "ColumnDiagram" uses vertical columns (`Vertical=False`, OOXML `barDir="col"`)
    - Also supports "LineDiagram", "PieDiagram", "AreaDiagram", "XYDiagram".
    """
    ws = ensure_sheet(doc, sheet_name)
    src_ws = doc.Sheets.getByName(data_sheet) if data_sheet else ws
    ranges = []
    for part in str(data_range_a1).split(","):
        part = part.strip()
        if not part:
            continue
        if "!" in part:
            sh_part, rng_part = part.split("!", 1)
            sh_part = sh_part.strip("'\"")
            ranges.append(doc.Sheets.getByName(sh_part).getCellRangeByName(rng_part).getRangeAddress())
        else:
            ranges.append(src_ws.getCellRangeByName(part).getRangeAddress())

    rect = uno.createUnoStruct("com.sun.star.awt.Rectangle")
    rect.X = int(pos_cm[0] * 1000)
    rect.Y = int(pos_cm[1] * 1000)
    rect.Width = int(size_cm[0] * 1000)
    rect.Height = int(size_cm[1] * 1000)

    charts = ws.getCharts()
    if charts.hasByName(name):
        charts.removeByName(name)
    charts.addNewByName(name, rect, tuple(ranges), bool(col_headers), bool(row_headers))
    chart_doc = charts.getByName(name).getEmbeddedObject()
    if chart_type:
        ct_clean = str(chart_type).strip()
        is_col = ct_clean.lower() in ("columndiagram", "column", "com.sun.star.chart.columndiagram")
        is_bar = ct_clean.lower() in ("bardiagram", "bar", "com.sun.star.chart.bardiagram")
        svc = "com.sun.star.chart.BarDiagram" if (is_col or is_bar) else (ct_clean if "." in ct_clean else f"com.sun.star.chart.{ct_clean}")
        diag = chart_doc.createInstance(svc)
        if stacked and hasattr(diag, "Stacked"):
            diag.Stacked = True
        eff_vert = (False if is_col else True) if (vertical is None and (is_col or is_bar)) else bool(vertical)
        if hasattr(diag, "Vertical"):
            diag.Vertical = eff_vert
        chart_doc.setDiagram(diag)
    if title is not None and str(title).strip():
        chart_doc.HasMainTitle = True
        chart_doc.Title.String = str(title)
    else:
        chart_doc.HasMainTitle = False
    if legend_pos is None or str(legend_pos).strip().upper() in ("", "NONE", "FALSE"):
        chart_doc.HasLegend = False
    else:
        lp = str(legend_pos).strip().upper()
        if lp in ("RIGHT", "BOTTOM", "TOP", "LEFT"):
            chart_doc.HasLegend = True
            chart_doc.Legend.Alignment = uno.Enum("com.sun.star.chart.ChartLegendPosition", lp)
    return chart_doc
"##;

/// RAII per-task persistent headless LibreOffice UNO daemon isolated on `WinSta0\SkydiveBg`
/// when running in background mode. Amortizes cold startup (~6s) across all UNO steps in a task (~0.3s each!).
/// Pre-seed a headless LibreOffice isolated profile directory so LibreOffice 24/25 NEVER pops up
/// OnlineUpdate, TipOfTheDay, FirstRun, or AutoSave recovery dialogs (and clears any stale `.lock`).
fn seed_clean_libreoffice_profile(prof: &std::path::Path) {
    let user_dir = prof.join("user");
    let _ = std::fs::create_dir_all(&user_dir);
    let xcu = user_dir.join("registrymodifications.xcu");
    let needs_seed = match std::fs::read_to_string(&xcu) {
        Ok(s) => !s.contains("OOXMLRecalcMode"),
        Err(_) => true,
    };
    if needs_seed {
        const CLEAN_XCU: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<oor:items xmlns:oor="http://openoffice.org/2001/registry" xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<item oor:path="/org.openoffice.Office.Common/Misc"><prop oor:name="ShowTipOfTheDay" oor:op="fuse"><value>false</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/Misc"><prop oor:name="FirstRun" oor:op="fuse"><value>false</value></prop></item>
<item oor:path="/org.openoffice.Office.Recovery/AutoSave"><prop oor:name="Enabled" oor:op="fuse"><value>false</value></prop></item>
<item oor:path="/org.openoffice.Office.Calc/Formula/Load"><prop oor:name="OOXMLRecalcMode" oor:op="fuse"><value>0</value></prop></item>
<item oor:path="/org.openoffice.Office.Calc/Formula/Load"><prop oor:name="ODFRecalcMode" oor:op="fuse"><value>0</value></prop></item>
<item oor:path="/org.openoffice.Office.Jobs/Jobs/org.openoffice.Office.Jobs:Job['UpdateCheck']/Arguments"><prop oor:name="AutoCheckEnabled" oor:op="fuse"><value>false</value></prop></item>
<item oor:path="/org.openoffice.Office.Jobs/Jobs/org.openoffice.Office.Jobs:Job['UpdateCheck']/Arguments"><prop oor:name="AutoDownloadEnabled" oor:op="fuse"><value>false</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/UpdateCheck"><prop oor:name="AutoCheckEnabled" oor:op="fuse"><value>false</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/UpdateCheck"><prop oor:name="AutoDownloadEnabled" oor:op="fuse"><value>false</value></prop></item>
</oor:items>
"#;
        let _ = std::fs::write(&xcu, CLEAN_XCU);
    }
}

/// Persistent headless LibreOffice UNO session: runs in a Job-Object-isolated daemon so BOTH
/// `soffice.exe` and `soffice.bin` are ALWAYS reaped cleanly on drop (foreground AND background!).
struct UnoSession {
    port: u16,
    lo_py: PathBuf,
    _hidden: Option<HiddenDesktopChild>,
    std_child: Option<std::process::Child>,
    temp_profile: Option<PathBuf>,
}

impl UnoSession {
    fn is_alive(&self) -> bool {
        let addr: std::net::SocketAddr = format!("127.0.0.1:{}", self.port).parse().unwrap();
        std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(250)).is_ok()
    }

    fn start(hidden_desktop: bool) -> Result<Self, String> {
        let lo_bin = find_installed_app_exe("soffice")
            .ok_or_else(|| "LibreOffice (`soffice`) не найден для запуска UNO.".to_string())?;
        let lo_dir = lo_bin
            .parent()
            .ok_or_else(|| "Не удалось определить каталог LibreOffice.".to_string())?;
        let lo_exe = {
            let exe_cand = lo_dir.join("soffice.exe");
            if exe_cand.is_file() { exe_cand } else { lo_bin.clone() }
        };
        let lo_py = lo_dir.join("python.exe");
        if !lo_py.is_file() {
            return Err("Встроенный Python LibreOffice (`program/python.exe`) не найден.".into());
        }
        // In foreground mode (`!hidden_desktop`), gracefully clear any running foreground `soffice.bin`
        // BEFORE starting headless UNO: on LibreOffice 25+ Windows, an active GUI `soffice.bin` causes
        // headless UNO socket startup to hang >26s and holds NTFS write locks on open documents;
        // without it, headless UNO binds in ~0.45s deterministically! (Never touches user windows in background_mode!)
        release_foreground_soffice_if_needed(hidden_desktop);
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr().map(|a| a.port()))
            .map_err(|e| format!("Не удалось выделить локальный порт UNO: {e}"))?;
        // Reuse warm isolated UNO profile (~1.0s startup, skipping exit-81 first-start restart!) whenever
        // its `.lock` is absent or removable; if another process holds `.lock`, fall back to a unique temp profile.
        let warm_prof = bg_isolated_profile_dir("libreoffice_uno", "SKYDIVE_BG_LO_UNO_PROFILE");
        let warm_lock = warm_prof.join(".lock");
        let (prof, temp_profile) = if !warm_lock.exists() || std::fs::remove_file(&warm_lock).is_ok() {
            seed_clean_libreoffice_profile(&warm_prof);
            (warm_prof, None)
        } else {
            let uniq = std::env::temp_dir().join(format!("skydive_lo_uno_{}_{}", std::process::id(), port));
            // Clone warm profile `user/` if already initialized -> boots in ~1.1s instead of 25s exit-81 cold init!
            let warm_user = warm_prof.join("user");
            if warm_user.is_dir() {
                let _ = copy_dir_recursive(&warm_user, &uniq.join("user"));
            }
            seed_clean_libreoffice_profile(&uniq);
            (uniq.clone(), Some(uniq))
        };
        let prof_uri = format!(
            "file:///{}",
            prof.display().to_string().replace('\\', "/").replace(' ', "%20")
        );
        let lo_args = vec![
            "--headless".to_string(),
            "--norestore".to_string(),
            "--nofirststartwizard".to_string(),
            format!("-env:UserInstallation={prof_uri}"),
            format!("--accept=socket,host=127.0.0.1,port={port};urp;StarOffice.ComponentContext"),
        ];
        let lo_envs = vec![("SAL_DISABLE_OPENCL".to_string(), "1".to_string())];
        // Two-stage spawn handles LibreOffice 25 Windows cold-profile exit-81 seamlessly:
        // if a fresh UserInstallation initializes `user/` and exits before opening the UNO socket,
        // attempt #2 immediately re-launches on the now-initialized warm profile (~0.45s bind!).
        for launch_try in 0..2u8 {
            let mut std_child: Option<std::process::Child> = None;
            let hidden = if cfg!(windows) {
                Some(spawn_job_daemon(&lo_exe, &lo_args, &lo_envs, hidden_desktop)?)
            } else {
                let mut lo_cmd = Command::new(&lo_exe);
                lo_cmd
                    .env("SAL_DISABLE_OPENCL", "1")
                    .args(&lo_args)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
                std_child = Some(
                    lo_cmd
                        .spawn()
                        .map_err(|e| format!("Не удалось запустить headless LibreOffice UNO: {e}"))?,
                );
                None
            };
            let sess = Self {
                port,
                lo_py: lo_py.clone(),
                _hidden: hidden,
                std_child,
                temp_profile: if launch_try == 1 { temp_profile.clone() } else { None },
            };
            let wait_secs = if launch_try == 0 { 10 } else { 16 };
            let wait_deadline = Instant::now() + Duration::from_secs(wait_secs);
            while Instant::now() < wait_deadline {
                if sess.is_alive() {
                    let mut ready = sess;
                    ready.temp_profile = temp_profile;
                    return Ok(ready);
                }
                std::thread::sleep(Duration::from_millis(120));
            }
            drop(sess);
            let _ = std::fs::remove_file(prof.join(".lock"));
            std::thread::sleep(Duration::from_millis(200));
        }
        if let Some(tmp) = temp_profile {
            let _ = std::fs::remove_dir_all(&tmp);
        }
        Err("Headless LibreOffice UNO не успел открыть сокет за 26 с.".into())
    }
}

impl Drop for UnoSession {
    fn drop(&mut self) {
        self._hidden = None;
        if let Some(mut ch) = self.std_child.take() {
            let _ = ch.kill();
            let _ = ch.wait();
        }
        if let Some(tmp) = self.temp_profile.take() {
            let _ = std::fs::remove_dir_all(&tmp);
        }
    }
}

fn inspect_local_image_with_vision(
    cfg: &AppConfig,
    raw_path: &str,
    question: &str,
) -> Result<String, String> {
    let resolved = resolve_user_file_path(raw_path)?;
    if !resolved.is_file() {
        return Err(format!("Файл изображения не найден: {}", resolved.display()));
    }
    let img = image::open(&resolved)
        .map_err(|e| format!("Не удалось открыть изображение {}: {e}", resolved.display()))?;
    let (w, h) = (img.width(), img.height());
    let resized = if w.max(h) > 1024 {
        img.resize(1024, 1024, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let mut jpeg_bytes: Vec<u8> = Vec::new();
    {
        let mut cursor = std::io::Cursor::new(&mut jpeg_bytes);
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut cursor, 78);
        enc.encode_image(&resized.to_rgb8())
            .map_err(|e| format!("Ошибка кодирования JPEG: {e}"))?;
    }
    let b64 = base64::engine::general_purpose::STANDARD.encode(&jpeg_bytes);
    let q = if question.trim().is_empty() {
        "Describe orientation (upright / upside-down / rotated 90°), visible text, and visual layout accurately."
    } else {
        question.trim()
    };
    let sys_prompt = "You are a precise visual inspector for a Windows desktop agent. Answer concisely and factually (orientation, upside-down/rotated status, visible text, colors, layout, charts, errors). Do not guess unseen details.";
    let frame = VisionFrame {
        label: resolved.file_name().and_then(|s| s.to_str()).unwrap_or("image").to_string(),
        jpeg_b64: b64,
        detail: "high",
    };
    let abort = Arc::new(AtomicBool::new(false));
    let (answer, _) = post_vision_model_multi(
        cfg,
        sys_prompt,
        &format!("Image file: {} ({w}x{h} px)\nQuestion: {q}", resolved.display()),
        &[frame],
        VisionCallOptions {
            detail: "high",
            max_tokens: 380,
            json_mode: false,
            stream: false,
        },
        &abort,
        |_| {},
    )?;
    Ok(format!(
        "inspect_image({} [{}x{}]) => {}",
        resolved.display(),
        w,
        h,
        answer.trim()
    ))
}

fn inspect_installed_app_schema(
    app: &str,
    search: &str,
    hidden_desktop: bool,
) -> Result<String, String> {
    let app_key = app.trim().to_ascii_lowercase();
    let needle = search.trim();
    if needle.is_empty() {
        return Err("Укажите непустой параметр `search` для inspect_app_schema.".into());
    }
    let needle_low = needle.to_ascii_lowercase();
    match app_key.as_str() {
        "soffice" | "libreoffice" | "writer" | "calc" => {
            let lo_bin = find_installed_app_exe("soffice")
                .ok_or_else(|| "LibreOffice не найден в системе.".to_string())?;
            let reg_dir = lo_bin
                .parent()
                .and_then(|p| p.parent())
                .map(|root| root.join("share").join("registry"))
                .ok_or_else(|| "Каталог share/registry LibreOffice не найден.".to_string())?;
            if !reg_dir.is_dir() {
                return Err(format!("Каталог схем не найден: {}", reg_dir.display()));
            }
            let priority_files = ["writer.xcd", "calc.xcd", "main.xcd", "impress.xcd", "draw.xcd"];
            let mut snippets: Vec<String> = Vec::new();
            for fname in priority_files {
                let fpath = reg_dir.join(fname);
                let Ok(content) = std::fs::read_to_string(&fpath) else {
                    continue;
                };
                let low = content.to_ascii_lowercase();
                let mut pos = 0usize;
                while let Some(rel) = low[pos..].find(&needle_low) {
                    let hit = pos + rel;
                    let lo = content.floor_char_boundary(hit.saturating_sub(140));
                    let hi = content.ceil_char_boundary((hit + needle.len() + 620).min(content.len()));
                    // Scan full prefix for exact enclosing oor:component-schema / oor:component-data (no arbitrary 18KB cutoff!)
                    let prefix = &content[..hit];
                    let comp_ctx = prefix
                        .rfind("<oor:component-schema")
                        .or_else(|| prefix.rfind("<oor:component-data"))
                        .map(|p| {
                            let sub = &prefix[p..];
                            let end = sub.find('>').map(|e| e + 1).unwrap_or(sub.len().min(200));
                            sub[..end].to_string()
                        })
                        .unwrap_or_default();
                    let snippet = content[lo..hi].replace('\n', " ").replace('\r', " ");
                    snippets.push(format!("[{fname}] {comp_ctx}\n  ...{snippet}..."));
                    if snippets.len() >= 8 {
                        break;
                    }
                    pos = hit + needle.len().max(1);
                }
                if snippets.len() >= 8 {
                    break;
                }
            }
            if snippets.is_empty() {
                Ok(format!(
                    "В официальных схемах LibreOffice ({}) совпадений «{needle}» не найдено.",
                    reg_dir.display()
                ))
            } else {
                Ok(format!(
                    "Схемы LibreOffice (`{needle}`, {} совп.):\n{}",
                    snippets.len(),
                    snippets.join("\n---\n")
                ))
            }
        }
        "vlc" => {
            let vlc_bin = find_installed_app_exe("vlc")
                .ok_or_else(|| "VLC не найден в системе.".to_string())?;
            // On Windows, `vlc --longhelp` blocks forever on "Press RETURN to continue",
            // whereas `--reset-config --config=<tmp> --save-config vlc://quit` dumps the full
            // 5,300-line self-documenting vlcrc schema cleanly in ~350ms!
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let tmp_cfg = std::env::temp_dir().join(format!(
                "skydive_vlcrc_schema_{}_{}.cfg",
                std::process::id(),
                nonce
            ));
            let args = vec![
                "--intf".to_string(),
                "dummy".to_string(),
                "--dummy-quiet".to_string(),
                "--reset-config".to_string(),
                format!("--config={}", tmp_cfg.display()),
                "--save-config".to_string(),
                "vlc://quit".to_string(),
            ];
            let _ = run_command_with_timeout_ex(
                &vlc_bin,
                &args,
                &[],
                Duration::from_secs(15),
                "vlc_schema",
                hidden_desktop,
            );
            let content = std::fs::read_to_string(&tmp_cfg).unwrap_or_default();
            let _ = std::fs::remove_file(&tmp_cfg);
            let lines: Vec<&str> = content.lines().collect();
            let tokens: Vec<&str> = needle_low.split_whitespace().collect();
            let mut hits = Vec::new();
            for (i, line) in lines.iter().enumerate() {
                let ll = line.to_ascii_lowercase();
                let matched = if tokens.len() > 1 {
                    tokens.iter().all(|tok| ll.contains(tok))
                } else {
                    ll.contains(&needle_low)
                };
                if matched {
                    let lo = i.saturating_sub(2);
                    let hi = (i + 3).min(lines.len());
                    hits.push(lines[lo..hi].join("\n"));
                    if hits.len() >= 25 {
                        break;
                    }
                }
            }
            if hits.is_empty() {
                Ok(format!("В официальной схеме vlcrc ({} строк) совпадений «{needle}» не найдено.", lines.len()))
            } else {
                Ok(format!("Официальная схема vlcrc («{needle}», {} совп.):\n{}", hits.len(), hits.join("\n---\n")))
            }
        }
        "code" | "chrome" | "edge" | "msedge" => {
            let bin = find_installed_app_exe(&app_key)
                .ok_or_else(|| format!("Приложение `{app_key}` не найдено."))?;
            let (_code, stdout, stderr) = run_command_with_timeout_ex(
                &bin,
                &["--help".to_string()],
                &[],
                Duration::from_secs(15),
                &app_key,
                hidden_desktop,
            )?;
            let combined = format!("{stdout}\n{stderr}");
            let matched: Vec<&str> = combined
                .lines()
                .filter(|l| l.to_ascii_lowercase().contains(&needle_low))
                .take(25)
                .collect();
            if matched.is_empty() {
                Ok(format!("В `{app_key} --help` совпадений «{needle}» не найдено."))
            } else {
                Ok(format!("`{app_key} --help` («{needle}»):\n{}", matched.join("\n")))
            }
        }
        other => Err(format!(
            "inspect_app_schema поддерживает soffice|vlc|code|chrome|edge (получено «{other}»)."
        )),
    }
}

fn stage_skydive_uno_sdk_dir() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("ru-skydive-uno");
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Не удалось создать каталог UNO SDK: {e}"))?;
    let sdk_path = dir.join("skydive_uno.py");
    std::fs::write(&sdk_path, SKYDIVE_UNO_SDK_PY)
        .map_err(|e| format!("Не удалось записать skydive_uno.py: {e}"))?;
    Ok(dir)
}

/// Runs a child process with a hard wall-clock timeout and non-deadlocking piped stdout/stderr capture.
/// When `hidden_desktop == true` on Windows, spawns the entire process tree inside kernel-isolated
/// `WinSta0\SkydiveBg` with a Job Object so ZERO GUI windows or focus steals can ever leak to the user!
fn run_command_with_timeout_ex(
    exe: &std::path::Path,
    args: &[String],
    extra_envs: &[(String, String)],
    timeout: Duration,
    label: &str,
    hidden_desktop: bool,
) -> Result<(i32, String, String), String> {
    #[cfg(windows)]
    if hidden_desktop {
        return run_process_on_hidden_desktop_with_output(exe, args, extra_envs, timeout, label);
    }
    let _ = hidden_desktop;
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    for (k, v) in extra_envs {
        cmd.env(k, v);
    }
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Ошибка запуска {label}: {e}"))?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let t_out = std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = Vec::new();
        if let Some(mut p) = stdout_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    });
    let t_err = std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = Vec::new();
        if let Some(mut p) = stderr_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = t_out.join();
                    let _ = t_err.join();
                    return Err(format!("Превышен таймаут выполнения {label} ({} с).", timeout.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(35));
            }
            Err(e) => {
                let _ = child.kill();
                return Err(format!("Ошибка ожидания {label}: {e}"));
            }
        }
    };
    let stdout = t_out.join().unwrap_or_default().trim().to_string();
    let stderr = t_err.join().unwrap_or_default().trim().to_string();
    Ok((status.code().unwrap_or(-1), stdout, stderr))
}

/// Safe user-scoped Python execution primitive (CoAct-1 programmatic layer):
/// blocks `.claude`, system directories, and destructive OS commands; enforces hard timeout.
/// When `use_libreoffice_uno == true`, starts an ephemeral headless LibreOffice UNO listener on a
/// free local port (`SKYDIVE_UNO_PORT`), stages `skydive_uno.py` into `PYTHONPATH`, executes using
/// LibreOffice's built-in Python (`import skydive_uno`, `import uno`), and reaps the daemon cleanly!
#[cfg(test)]
pub fn validate_and_run_user_python(code: &str, timeout_sec: u64) -> Result<(i32, String, String), String> {
    validate_and_run_user_python_ex(code, timeout_sec, false, false, None)
}

/// In foreground mode (`!hidden_desktop`), releases any active foreground `soffice.bin` / `soffice.exe`
/// before headless UNO, headless `--convert-to`, or programmatic Office document writes on disk:
/// prevents LibreOffice 25+ socket hangs, Windows NTFS write locks, and stale GUI buffer overwrites (`Ctrl+S`).
/// Strictly a no-op in `background_mode` / `hidden_desktop` so user desktop windows are never disturbed!
fn release_foreground_soffice_if_needed(hidden_desktop: bool) {
    if !cfg!(windows) || hidden_desktop {
        return;
    }
    for proc_name in ["soffice.bin", "soffice.exe"] {
        let mut tk = Command::new("taskkill");
        tk.args(["/IM", proc_name, "/F"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        tk.creation_flags(CREATE_NO_WINDOW);
        let _ = tk.status();
    }
    std::thread::sleep(Duration::from_millis(250));
}

fn validate_and_run_user_python_ex(
    code: &str,
    timeout_sec: u64,
    use_libreoffice_uno: bool,
    hidden_desktop: bool,
    uno_session: Option<&mut Option<UnoSession>>,
) -> Result<(i32, String, String), String> {
    let trimmed = code.trim();
    if trimmed.is_empty() {
        return Err("Пустой Python-скрипт `code`.".into());
    }
    let low = trimmed.to_lowercase();
    if low.contains(".claude") {
        return Err("Доступ к каталогу .claude запрещён политикой безопасности.".into());
    }
    for forbidden in [
        "c:\\windows\\system32",
        "c:/windows/system32",
        "hkey_local_machine",
        "format c:",
        "shutdown /",
    ] {
        if low.contains(forbidden) {
            return Err(format!(
                "Операция с системным путём/командой «{forbidden}» запрещена политикой безопасности."
            ));
        }
    }
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let script_path = std::env::temp_dir().join(format!(
        "skydive_py_{}_{}.py",
        std::process::id(),
        nonce
    ));
    std::fs::write(&script_path, trimmed)
        .map_err(|e| format!("Не удалось записать временный скрипт: {e}"))?;

    // Universal Stale-Editor Buffer Guard (foreground mode only):
    // If a non-UNO script writes/saves an Office document (.docx/.xlsx/.odt/.ods/.pptx/.rtf),
    // release any active foreground `soffice.bin` FIRST so Windows file locks clear and a stale
    // LibreOffice window cannot later overwrite our saved changes on `Ctrl+S` or close!
    // Skip when our own `UnoSession` daemon is already alive (it already cleared foreground GUI LibreOffice!).
    let has_live_uno = uno_session
        .as_ref()
        .and_then(|s| s.as_ref())
        .map(|s| s.is_alive())
        .unwrap_or(false);
    if !use_libreoffice_uno && !hidden_desktop && !has_live_uno {
        let touches_office_doc = low.contains(".docx")
            || low.contains(".xlsx")
            || low.contains(".odt")
            || low.contains(".ods")
            || low.contains(".pptx")
            || low.contains(".rtf")
            || low.contains("import docx")
            || low.contains("from docx")
            || low.contains("openpyxl")
            || low.contains("odf");
        let writes_file = low.contains(".save(")
            || low.contains("to_excel(")
            || low.contains("os.replace")
            || low.contains("shutil.")
            || low.contains("writestr(")
            || low.contains("write_bytes(")
            || low.contains(".write(");
        if touches_office_doc && writes_file {
            release_foreground_soffice_if_needed(hidden_desktop);
        }
    }

    if use_libreoffice_uno {
        let sdk_dir = stage_skydive_uno_sdk_dir()?;
        let mut ephemeral_guard: Option<UnoSession> = None;
        let (port, lo_py) = if let Some(slot) = uno_session {
            let need_start = slot.as_ref().map(|s| !s.is_alive()).unwrap_or(true);
            if need_start {
                *slot = None;
                *slot = Some(UnoSession::start(hidden_desktop)?);
            }
            let s = slot.as_ref().unwrap();
            (s.port, s.lo_py.clone())
        } else {
            let s = UnoSession::start(hidden_desktop)?;
            let res_pair = (s.port, s.lo_py.clone());
            ephemeral_guard = Some(s);
            res_pair
        };
        let merged_pypath = match std::env::var("PYTHONPATH") {
            Ok(existing) if !existing.trim().is_empty() => {
                format!("{};{}", sdk_dir.display(), existing)
            }
            _ => sdk_dir.display().to_string(),
        };
        let py_envs = vec![
            ("SKYDIVE_UNO_PORT".to_string(), port.to_string()),
            ("PYTHONPATH".to_string(), merged_pypath),
            ("SAL_DISABLE_OPENCL".to_string(), "1".to_string()),
            ("PYTHONIOENCODING".to_string(), "utf-8".to_string()),
            ("PYTHONUTF8".to_string(), "1".to_string()),
        ];
        let res = run_command_with_timeout_ex(
            &lo_py,
            &[script_path.display().to_string()],
            &py_envs,
            Duration::from_secs(timeout_sec.clamp(5, 45)),
            "run_python(uno)",
            hidden_desktop,
        );
        drop(ephemeral_guard);
        let _ = std::fs::remove_file(&script_path);
        return res;
    }

    let py = find_installed_app_exe("python")
        .ok_or_else(|| "Интерпретатор Python не найден в системе.".to_string())?;
    let py_envs = vec![
        ("SAL_DISABLE_OPENCL".to_string(), "1".to_string()),
        ("PYTHONIOENCODING".to_string(), "utf-8".to_string()),
        ("PYTHONUTF8".to_string(), "1".to_string()),
    ];
    let res = run_command_with_timeout_ex(
        &py,
        &[script_path.display().to_string()],
        &py_envs,
        Duration::from_secs(timeout_sec.clamp(5, 45)),
        "run_python",
        hidden_desktop,
    );
    let _ = std::fs::remove_file(&script_path);
    res
}

fn run_sqlite_on_user_file(path: &std::path::Path, sql: &str) -> Result<String, String> {
    let py = find_installed_app_exe("python")
        .ok_or_else(|| "Python не найден в системе для выполнения SQLite-запроса.".to_string())?;
    let script = r#"
import sqlite3, sys, json
db_path, sql = sys.argv[1], sys.argv[2]
conn = sqlite3.connect(db_path, timeout=5.0)
cur = conn.cursor()
cur.execute(sql)
if cur.description is not None:
    cols = [d[0] for d in cur.description]
    rows = [dict(zip(cols, r)) for r in cur.fetchmany(60)]
    print(json.dumps({"rows": rows, "count": len(rows)}, ensure_ascii=False))
else:
    conn.commit()
    print(json.dumps({"rowcount": cur.rowcount}, ensure_ascii=False))
conn.close()
"#;
    let mut cmd = Command::new(&py);
    cmd.args(["-c", script, &path.display().to_string(), sql]);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let out = cmd
        .output()
        .map_err(|e| format!("Не удалось выполнить SQLite: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!("Ошибка SQLite: {err}"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn validate_safe_hkcu_key(key: &str) -> Result<String, String> {
    let k = key.trim().replace('/', "\\");
    let low = k.to_lowercase();
    if !low.starts_with(r"hkcu\software\microsoft\windows\currentversion\")
        && !low.starts_with(r"hkey_current_user\software\microsoft\windows\currentversion\")
    {
        return Err(
            "Доступ к реестру ограничен безопасной веткой пользовательских настроек HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\...".into(),
        );
    }
    Ok(k)
}

fn create_windows_shortcut_file(target_raw: &str, link_raw: &str) -> Result<String, String> {
    let is_url = target_raw.starts_with("http://") || target_raw.starts_with("https://");
    let mut link_path = resolve_user_file_path(link_raw)?;
    if let Some(parent) = link_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let ext_low = link_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext_low == "url" || (is_url && ext_low != "lnk") {
        if ext_low != "url" {
            let new_name = format!(
                "{}.url",
                link_path.file_name().and_then(|n| n.to_str()).unwrap_or("shortcut")
            );
            link_path.set_file_name(new_name);
        }
        let body = format!("[InternetShortcut]\r\nURL={}\r\n", target_raw.trim());
        std::fs::write(&link_path, body)
            .map_err(|e| format!("Не удалось создать .url ярлык: {e}"))?;
        return Ok(link_path.display().to_string());
    }
    if ext_low != "lnk" {
        let new_name = format!(
            "{}.lnk",
            link_path.file_name().and_then(|n| n.to_str()).unwrap_or("shortcut")
        );
        link_path.set_file_name(new_name);
    }
    let resolved_target = if is_url {
        target_raw.trim().to_string()
    } else {
        resolve_user_file_path(target_raw)?.display().to_string()
    };
    let ps = find_installed_app_exe("powershell")
        .unwrap_or_else(|| PathBuf::from("powershell.exe"));
    let esc_link = link_path.display().to_string().replace('\'', "''");
    let esc_tgt = resolved_target.replace('\'', "''");
    let script = format!(
        "$ws = New-Object -ComObject WScript.Shell; $s = $ws.CreateShortcut('{esc_link}'); $s.TargetPath = '{esc_tgt}'; $s.Save()"
    );
    let mut cmd = Command::new(&ps);
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let out = cmd
        .output()
        .map_err(|e| format!("Не удалось создать .lnk ярлык: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "Ошибка создания ярлыка: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(link_path.display().to_string())
}

/// Strip `<script>`, `<style>`, `<noscript>`, and HTML tags cleanly into dense plain text.
pub fn strip_html_to_text(raw: &str, max_chars: usize) -> String {
    let low = raw.to_ascii_lowercase();
    let start_idx = low.find("<body").unwrap_or(0);
    let slice = &raw[start_idx..];
    let bytes = slice.as_bytes();
    let mut out = String::with_capacity(slice.len().min(max_chars + 256));
    let mut i = 0usize;
    let mut in_tag = false;
    let mut skip_tag: Option<&'static [u8]> = None;

    while i < bytes.len() && out.len() < max_chars.saturating_mul(2) {
        if let Some(end_marker) = skip_tag {
            if bytes[i] == b'<'
                && i + end_marker.len() <= bytes.len()
                && bytes[i..i + end_marker.len()].eq_ignore_ascii_case(end_marker)
            {
                i += end_marker.len();
                while i < bytes.len() && bytes[i] != b'>' {
                    i += 1;
                }
                if i < bytes.len() {
                    i += 1;
                }
                skip_tag = None;
                continue;
            }
            i += 1;
            continue;
        }
        if bytes[i] == b'<' {
            let rem = &bytes[i..];
            if rem.len() >= 7 && rem[..7].eq_ignore_ascii_case(b"<script") {
                skip_tag = Some(b"</script");
                i += 7;
                continue;
            }
            if rem.len() >= 6 && rem[..6].eq_ignore_ascii_case(b"<style") {
                skip_tag = Some(b"</style");
                i += 6;
                continue;
            }
            if rem.len() >= 9 && rem[..9].eq_ignore_ascii_case(b"<noscript") {
                skip_tag = Some(b"</noscript");
                i += 9;
                continue;
            }
            in_tag = true;
            i += 1;
            continue;
        }
        if in_tag {
            if bytes[i] == b'>' {
                in_tag = false;
                out.push(' ');
            }
            i += 1;
            continue;
        }
        let Some(ch) = slice[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    let decoded = out
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&laquo;", "«")
        .replace("&raquo;", "»")
        .replace("&mdash;", "—")
        .replace("&ndash;", "–")
        .replace("&#160;", " ");
    decoded
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max_chars)
        .collect()
}

fn percent_encode_query(q: &str) -> String {
    q.bytes()
        .flat_map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => vec![b as char],
            b' ' => vec!['%', '2', '0'],
            _ => format!("%{b:02X}").chars().collect(),
        })
        .collect()
}

pub fn format_github_issue_matches(parsed: &serde_json::Value) -> Vec<String> {
    let mut lines = Vec::new();
    let Some(arr) = parsed.get("items").and_then(|v| v.as_array()) else {
        return lines;
    };
    for item in arr.iter().take(4) {
        let title = item.get("title").and_then(|v| v.as_str()).unwrap_or("").trim();
        let link = item.get("html_url").and_then(|v| v.as_str()).unwrap_or("").trim();
        let mut frags: Vec<String> = Vec::new();
        if let Some(matches) = item.get("text_matches").and_then(|v| v.as_array()) {
            for m in matches.iter().take(2) {
                if let Some(f) = m.get("fragment").and_then(|v| v.as_str()) {
                    let clean: String = f
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .chars()
                        .take(260)
                        .collect();
                    if !clean.is_empty() {
                        frags.push(clean);
                    }
                }
            }
        }
        if frags.is_empty() {
            if let Some(body) = item.get("body").and_then(|v| v.as_str()) {
                let clean: String = body
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(240)
                    .collect();
                if !clean.is_empty() {
                    frags.push(clean);
                }
            }
        }
        let snippet = frags.join(" | ");
        lines.push(format!("• [GitHub] {title} ({link})\n  {snippet}"));
    }
    lines
}

/// Information-Retrieval Query Relaxation: if a strict-AND technical search returns 0 hits,
/// drop bare numeric guesses and generic filler words, prioritizing technical identifiers
/// (CamelCase, snake_case, dotted names) and the longest specific content tokens (top 2-3).
pub fn relax_search_query(q: &str) -> Option<String> {
    const GENERIC_FILLERS: &[&str] = &[
        "registry", "key", "keys", "value", "values", "setting", "settings", "file", "config",
        "json", "option", "options", "cadence", "frequency", "schedule", "enable", "disable",
        "how", "to", "in", "for", "the", "of", "and",
    ];
    let tokens: Vec<&str> = q
        .split_whitespace()
        .map(|t| t.trim_matches(|c: char| matches!(c, ',' | '.' | ';' | ':' | '(' | ')' | '"' | '\'')))
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.len() <= 2 {
        return None;
    }
    let mut scored: Vec<(u8, usize, usize, &str)> = Vec::new();
    for (idx, t) in tokens.iter().enumerate() {
        let low = t.to_ascii_lowercase();
        if t.chars().all(|c| c.is_ascii_digit())
            || t.len() <= 1
            || GENERIC_FILLERS.contains(&low.as_str())
        {
            continue;
        }
        let has_inner_upper = t.chars().skip(1).any(|c| c.is_ascii_uppercase())
            && t.chars().any(|c| c.is_ascii_lowercase());
        let is_ident = t.contains('_') || t.contains('.') || has_inner_upper;
        scored.push((if is_ident { 0 } else { 1 }, usize::MAX - t.len(), idx, *t));
    }
    scored.sort_unstable();
    let chosen: Vec<&str> = scored.into_iter().take(3).map(|x| x.3).collect();
    if chosen.len() < 2 {
        return None;
    }
    let relaxed = chosen.join(" ");
    if relaxed.eq_ignore_ascii_case(q.trim()) {
        None
    } else {
        Some(relaxed)
    }
}

fn query_github_issues_once(q: &str) -> Result<Vec<String>, String> {
    let encoded = percent_encode_query(q);
    let gh_url = format!("https://api.github.com/search/issues?q={encoded}&per_page=4");
    let resp = shared_http_client()
        .get(&gh_url)
        .header("Accept", "application/vnd.github.text-match+json")
        .timeout(Duration::from_secs(8))
        .send()
        .map_err(|e| format!("GitHub: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("GitHub HTTP {}", resp.status().as_u16()));
    }
    let parsed: serde_json::Value = resp
        .json()
        .map_err(|e| format!("GitHub JSON: {e}"))?;
    Ok(format_github_issue_matches(&parsed))
}

fn search_official_docs(query: &str) -> Result<String, String> {
    let q = query.trim();
    if q.is_empty() {
        return Err("Пустой поисковый запрос `query`.".into());
    }
    // Concise 2-6 keyword queries rank dramatically better on full-text search APIs.
    let words: Vec<&str> = q.split_whitespace().collect();
    let effective_q = if words.len() > 6 {
        words[..6].join(" ")
    } else {
        q.to_string()
    };
    let encoded = percent_encode_query(&effective_q);
    let ms_url = format!(
        "https://learn.microsoft.com/api/search?search={encoded}&locale=en-us&%24top=4"
    );

    // Multi-source parallel search across official Microsoft Learn API & GitHub Issues text-match API
    // (covers both Windows/Microsoft docs AND cross-platform open-source configs/schemas in ~0.5s!).
    let (ms_res, gh_res) = std::thread::scope(|s| {
        let t_ms = s.spawn(|| -> Result<Vec<String>, String> {
            let resp = shared_http_client()
                .get(&ms_url)
                .timeout(Duration::from_secs(8))
                .send()
                .map_err(|e| format!("MS Learn: {e}"))?;
            if !resp.status().is_success() {
                return Err(format!("MS Learn HTTP {}", resp.status().as_u16()));
            }
            let parsed: serde_json::Value = resp
                .json()
                .map_err(|e| format!("MS Learn JSON: {e}"))?;
            let mut out = Vec::new();
            if let Some(arr) = parsed.get("results").and_then(|v| v.as_array()) {
                for item in arr.iter().take(4) {
                    let title = item.get("title").and_then(|v| v.as_str()).unwrap_or("");
                    let link = item.get("url").and_then(|v| v.as_str()).unwrap_or("");
                    let desc = item
                        .get("description")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .replace("&quot;", "\"")
                        .replace("&gt;", ">")
                        .replace("&lt;", "<")
                        .replace("&amp;", "&")
                        .replace("&nbsp;", " ");
                    let short_desc: String = desc.chars().take(520).collect();
                    out.push(format!("• [MS Learn] {title} ({link})\n  {short_desc}"));
                }
            }
            Ok(out)
        });
        let t_gh = s.spawn(|| -> Result<Vec<String>, String> {
            let first = query_github_issues_once(&effective_q)?;
            if !first.is_empty() {
                return Ok(first);
            }
            // Zero-hit IR query relaxation (only on HTTP 200 with 0 items; never retries on 403/429!)
            if let Some(relaxed) = relax_search_query(&effective_q) {
                if let Ok(second) = query_github_issues_once(&relaxed) {
                    if !second.is_empty() {
                        return Ok(second);
                    }
                }
            }
            Ok(first)
        });
        (
            t_ms.join().unwrap_or_else(|_| Err("MS Learn thread panic".into())),
            t_gh.join().unwrap_or_else(|_| Err("GitHub thread panic".into())),
        )
    });

    let mut combined = Vec::new();
    if let Ok(ms_lines) = &ms_res {
        combined.extend(ms_lines.iter().cloned());
    }
    if let Ok(gh_lines) = &gh_res {
        combined.extend(gh_lines.iter().cloned());
    }
    if combined.is_empty() {
        if let (Err(e1), Err(e2)) = (&ms_res, &gh_res) {
            return Err(format!("Ошибка поиска документации ({e1}; {e2})"));
        }
        Ok(format!("По запросу «{effective_q}» документация не найдена."))
    } else {
        Ok(combined.join("\n"))
    }
}

/// Normalizes source-hosting blob URLs (GitHub `/blob/` and Google Gitiles `*.googlesource.com/.../+/...`)
/// into their canonical raw-text endpoints so `fetch_web` returns clean source code instead of HTML chrome!
/// Returns `(effective_url, decode_base64)`.
pub fn normalize_raw_source_url(url: &str) -> (String, bool) {
    let trimmed = url.trim();
    if let Some(rest) = trimmed.strip_prefix("https://github.com/") {
        if let Some(pos) = rest.find("/blob/") {
            let repo = &rest[..pos];
            let file_tail = &rest[pos + 6..];
            if repo.contains('/') && !file_tail.is_empty() {
                return (
                    format!("https://raw.githubusercontent.com/{repo}/{file_tail}"),
                    false,
                );
            }
        }
    }
    let low = trimmed.to_ascii_lowercase();
    if low.contains(".googlesource.com/") && low.contains("/+/") {
        let base_part = trimmed.split('?').next().unwrap_or(trimmed);
        let has_file_ext = base_part
            .rsplit('/')
            .next()
            .map(|seg| seg.contains('.'))
            .unwrap_or(false);
        if has_file_ext {
            if low.contains("format=text") {
                return (trimmed.to_string(), true);
            }
            let sep = if trimmed.contains('?') { '&' } else { '?' };
            return (format!("{trimmed}{sep}format=TEXT"), true);
        }
    }
    (trimmed.to_string(), false)
}

fn fetch_web_text_ex(url: &str, search: Option<&str>) -> Result<String, String> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err("URL должен начинаться с https://".into());
    }
    let (effective_url, decode_b64) = normalize_raw_source_url(url);
    let mut attempt = 0u8;
    let resp = loop {
        match shared_http_client()
            .get(&effective_url)
            .timeout(Duration::from_secs(12))
            .send()
        {
            Ok(r) => break r,
            Err(_) if attempt == 0 => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(220));
                continue;
            }
            Err(e) => return Err(format!("Ошибка загрузки {url}: {e}")),
        }
    };
    if !resp.status().is_success() {
        return Err(format!("HTTP {} при загрузке {url}", resp.status().as_u16()));
    }
    let raw_resp = resp.text().unwrap_or_default();
    let raw = if decode_b64 {
        let compact: String = raw_resp
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .collect();
        match base64::engine::general_purpose::STANDARD.decode(compact.as_bytes()) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(_) => raw_resp,
        }
    } else {
        raw_resp
    };
    let trimmed = raw.trim();
    if let Some(needle) = search.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let needle_low = needle.to_lowercase();
        let all_lines: Vec<&str> = trimmed.lines().collect();
        let mut snippets = Vec::new();
        for (idx, line) in all_lines.iter().enumerate() {
            if line.to_lowercase().contains(&needle_low) {
                let lo = idx.saturating_sub(1);
                let hi = (idx + 2).min(all_lines.len());
                let ctx: String = all_lines[lo..hi]
                    .iter()
                    .enumerate()
                    .map(|(off, l)| format!("L{}: {}", lo + off + 1, l.chars().take(180).collect::<String>()))
                    .collect::<Vec<_>>()
                    .join("\n");
                snippets.push(ctx);
                if snippets.len() >= 15 {
                    break;
                }
            }
        }
        if snippets.is_empty() {
            return Ok(format!("В {url} (всего {} строк) совпадений «{needle}» не найдено.", all_lines.len()));
        }
        return Ok(snippets.join("\n---\n").chars().take(5500).collect());
    }
    let is_raw_text = decode_b64
        || trimmed.starts_with('{')
        || trimmed.starts_with('[')
        || effective_url.contains("raw.githubusercontent.com");
    if is_raw_text {
        let total_lines = trimmed.lines().count();
        let total_chars = trimmed.chars().count();
        let head: String = trimmed.chars().take(5500).collect();
        if total_chars > 5500 {
            Ok(format!(
                "[Исходный текст: {total_lines} строк, {total_chars} симв. Показаны первые 5500 симв; для поиска по всему файлу вызови fetch_web(url, search=\"...\")]\n{head}"
            ))
        } else {
            Ok(head)
        }
    } else {
        Ok(strip_html_to_text(trimmed, 5500))
    }
}

fn is_skydive_own_title(title: &str) -> bool {
    let low = title.to_ascii_lowercase();
    low.contains("ru-skydive")
        || low.contains("ru-open-skydive")
        || low.contains("skydive hud")
        || low.contains("skydive overlay")
}

/// Click `(px, py)` reliably even when our own always-on-top HUD sits directly over
/// bottom-screen targets (Telegram message box, 1C action buttons, browser chats).
fn click_avoiding_own_hud<FHide, FShow>(
    active_hwnd: isize,
    px: i32,
    py: i32,
    right: bool,
    double: bool,
    hide_hud: &mut FHide,
    show_hud: &mut FShow,
) -> Result<(), String>
where
    FHide: FnMut(),
    FShow: FnMut(),
{
    let hit_title = window_title_at_point(px, py);
    let covered_by_hud = is_skydive_own_title(&hit_title);
    if covered_by_hud {
        hide_hud();
        std::thread::sleep(Duration::from_millis(45));
    }
    let _ = restore_foreground_window(active_hwnd);
    std::thread::sleep(Duration::from_millis(55));
    let res = mouse_click(px, py, right, double);
    if covered_by_hud {
        std::thread::sleep(Duration::from_millis(25));
        show_hud();
    }
    res
}

/// Unified Desktop Action Executor (First-Principles: ONE clean actuator, zero duplicated switch code,
/// zero hardcoded tool-level confirmation popups — AI owns decision-making!).
#[allow(clippy::too_many_arguments)]
/// Converts web Telegram handles (`https://t.me/onec_neurofish`) to native `tg://resolve?domain=...`
/// deep links so Windows jumps directly into Telegram Desktop (~400ms) instead of opening a browser detour!
pub fn normalize_deep_link_url(url: &str) -> String {
    let trimmed = url.trim();
    for prefix in ["https://t.me/", "http://t.me/", "https://telegram.me/", "http://telegram.me/"] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            let slug = rest.trim_matches('/');
            if !slug.is_empty()
                && slug.len() <= 64
                && !slug.contains('/')
                && !slug.starts_with('+')
                && slug.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                return format!("tg://resolve?domain={slug}");
            }
        }
    }
    trimmed.to_string()
}

fn execute_desktop_action<FOverlay, FHide, FShow>(
    cfg: &AppConfig,
    guard: &PrivacyGuard,
    cua: &CuaSidecarManager,
    act: &serde_json::Value,
    uia_nodes: &[UiElementNode],
    mon: &MonitorGeometry,
    active_hwnd: isize,
    active_title: &str,
    use_cua_bg: bool,
    on_hidden_desktop: bool,
    emit_ov: &mut FOverlay,
    hide_hud: &mut FHide,
    show_hud: &mut FShow,
    recorded: &mut Vec<WorkflowStep>,
    artifacts: &mut Vec<String>,
    uno_session: Option<&mut Option<UnoSession>>,
) -> Result<(String, Option<(String, String, bool)>), String>
where
    FOverlay: FnMut(OverlayHighlight),
    FHide: FnMut(),
    FShow: FnMut(),
{
    // Defensive Schema Normalization: accept canonical `{"action":"foo","k":"v"}` as well as
    // `{"name":"foo",...}`, `{"tool":"foo",...}`, or `{"foo":{"k":"v"}}` emitted by any LLM!
    let normalized_act: serde_json::Value = if act.get("action").and_then(|v| v.as_str()).is_some() {
        act.clone()
    } else if let Some(obj) = act.as_object() {
        if let Some(alt_name) = obj
            .get("name")
            .or_else(|| obj.get("tool"))
            .or_else(|| obj.get("type"))
            .and_then(|v| v.as_str())
        {
            let mut m = obj.clone();
            if let Some(inner) = obj.get("arguments").or_else(|| obj.get("args")).and_then(|v| v.as_object()) {
                for (k, v) in inner {
                    m.entry(k.clone()).or_insert_with(|| v.clone());
                }
            }
            m.insert("action".into(), serde_json::json!(alt_name));
            serde_json::Value::Object(m)
        } else if obj.len() == 1 {
            let (k, v) = obj.iter().next().unwrap();
            let mut m = v.as_object().cloned().unwrap_or_default();
            m.insert("action".into(), serde_json::json!(k));
            serde_json::Value::Object(m)
        } else {
            act.clone()
        }
    } else {
        act.clone()
    };
    let act = &normalized_act;
    let kind = act.get("action").and_then(|v| v.as_str()).unwrap_or("");
    let reason = act.get("reason").and_then(|v| v.as_str()).unwrap_or("");
    let text = act.get("text").and_then(|v| v.as_str()).unwrap_or("");
    let combo = act.get("combo").and_then(|v| v.as_str()).unwrap_or("");
    let bg = cfg.background_mode;

    if kind == "done" {
        let reply = act
            .get("reply_ru")
            .and_then(|v| v.as_str())
            .unwrap_or("Задача выполнена.")
            .to_string();
        let low = reply.to_lowercase();
        let asks_followup = reply
            .lines()
            .last()
            .map(|l| l.contains('?'))
            .unwrap_or(false)
            || low.contains("не отправляя")
            || low.contains("предлагаю ")
            || low.contains("подтвердить");
        let tier = if asks_followup { "ask_user" } else { "agent_done" };
        return Ok(("done".into(), Some((tier.into(), reply, asks_followup))));
    }

    if kind == "ask_user" || kind == "pause_for_user" {
        let msg = act
            .get("message_ru")
            .or_else(|| act.get("reply_ru"))
            .and_then(|v| v.as_str())
            .unwrap_or("Уточните, пожалуйста, как продолжить.")
            .to_string();
        if let (Some(nx), Some(ny)) = (
            act.get("highlight_x").and_then(|v| v.as_i64()),
            act.get("highlight_y").and_then(|v| v.as_i64()),
        ) {
            let (px, py) = normalized_to_pixel(nx as i32, ny as i32, mon);
            let label = act
                .get("highlight_label")
                .and_then(|v| v.as_str())
                .unwrap_or("Подтвердите")
                .to_string();
            if cfg.enable_overlay && !bg {
                emit_ov(OverlayHighlight {
                    x: px,
                    y: py,
                    w: 150,
                    h: 48,
                    label,
                    color: "#34d399".into(),
                    duration_ms: 4200,
                });
            }
        }
        return Ok(("ask_user".into(), Some(("ask_user".into(), msg, true))));
    }

    if kind == "infeasible" {
        let msg = act
            .get("reason_ru")
            .or_else(|| act.get("reply_ru"))
            .or_else(|| act.get("message_ru"))
            .and_then(|v| v.as_str())
            .unwrap_or("Задача технически невыполнима штатными средствами указанного приложения.")
            .to_string();
        return Ok(("infeasible".into(), Some(("infeasible".into(), msg, false))));
    }

    if kind == "need_vision" {
        return Ok((format!("need_vision({reason})"), None));
    }

    match kind {
        "open_app" => {
            let app = act.get("app").and_then(|v| v.as_str()).unwrap_or("");
            recorded.push(WorkflowStep {
                action: "open_app".into(),
                app: app.into(),
                x: None,
                y: None,
                text: String::new(),
                combo: String::new(),
                url: String::new(),
                title: String::new(),
                delta: 0,
                reason: reason.into(),
                risky: false,
            });
            if bg {
                // Strict Hidden-Desktop Isolation Invariant: in Background Mode, NEVER touch/attach
                // the user's active windows on WinSta0\Default (e.g. user's VS Code/Chrome on Screen 1/2)!
                // 1. Check already-running window on isolated hidden desktop (WinSta0\SkydiveBg) ONLY!
                let raw_arg = act
                    .get("arg")
                    .or_else(|| act.get("path"))
                    .or_else(|| act.get("url"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty());
                if raw_arg.is_none() {
                    if let Ok((h, label)) =
                        with_desktop_context(true, || find_window_by_title_no_focus(app))
                    {
                        return Ok((format!("open_app_hidden({h}) -> {label}"), None));
                    }
                }
                // 2. Never pop up UWP AppX windows onto the user's active desktop in Background Mode!
                if is_uwp_only_app_name(app) {
                    return Err(format!(
                        "UWP-приложение «{app}» не может запускаться на скрытом рабочем столе Windows (CreateDesktopW) без перехвата фокуса. Выполните расчёт/задачу напрямую через встроенные инструменты (calculate/reg_set/write_file) или отключите «Фон · Вкл»."
                    ));
                }
                // 3. Launch Win32 app directly onto kernel-isolated WinSta0\SkydiveBg hidden desktop!
                let resolved_arg_owned: Option<String> = raw_arg.map(|a| {
                    if a.starts_with("http://") || a.starts_with("https://") || a.starts_with("about:") {
                        a.to_string()
                    } else {
                        resolve_user_file_path(a)
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|_| a.to_string())
                    }
                });
                if let Some((cmd_line, label_ru)) =
                    resolve_hidden_desktop_command(app, resolved_arg_owned.as_deref())
                {
                    let _pid = spawn_process_on_hidden_desktop(&cmd_line)?;
                    for _ in 0..26 {
                        std::thread::sleep(Duration::from_millis(100));
                        if let Ok((h, label)) =
                            with_desktop_context(true, || find_window_by_title_no_focus(app))
                        {
                            return Ok((format!("open_app_hidden({h}) -> {label}"), None));
                        }
                    }
                    return Ok((
                        format!("open_app_hidden(0) -> {label_ru} (WinSta0\\SkydiveBg)"),
                        None,
                    ));
                }
                return Err(format!(
                    "Приложение «{app}» не поддерживает запуск на скрытом рабочем столе Win32."
                ));
            } else {
                let msg = launch_windows_app(app)?;
                Ok((format!("open_app({app}) -> {msg}"), None))
            }
        }
        "open_url" => {
            let raw_url = act.get("url").and_then(|v| v.as_str()).unwrap_or("");
            let allowed_scheme = raw_url.starts_with("http://")
                || raw_url.starts_with("https://")
                || raw_url.starts_with("chrome://")
                || raw_url.starts_with("edge://")
                || raw_url.starts_with("tg://")
                || raw_url.starts_with("ms-settings:")
                || raw_url.starts_with("ms-clock:")
                || raw_url.starts_with("calculator:")
                || raw_url.starts_with("mailto:");
            if !allowed_scheme {
                return Err("URL должен начинаться с https://, chrome://, edge://, tg:// или ms-settings:".into());
            }
            let url = normalize_deep_link_url(raw_url);
            recorded.push(WorkflowStep {
                action: "open_url".into(),
                url: url.clone(),
                x: None,
                y: None,
                text: String::new(),
                combo: String::new(),
                app: String::new(),
                title: String::new(),
                delta: 0,
                reason: reason.into(),
                risky: false,
            });
            if url.starts_with("chrome://") || url.starts_with("edge://") {
                let target_app = if url.starts_with("edge://") { "msedge" } else { "chrome" };
                if bg {
                    if let Some((cmd_line, label_ru)) =
                        resolve_hidden_desktop_command(target_app, Some(&url))
                    {
                        let _pid = spawn_process_on_hidden_desktop(&cmd_line)?;
                        Ok((format!("open_url_hidden({label_ru}: {})", url.chars().take(60).collect::<String>()), None))
                    } else {
                        Err(format!("Не удалось открыть {url} в фоновом браузере {target_app}."))
                    }
                } else {
                    let exe = find_installed_app_exe(target_app)
                        .ok_or_else(|| format!("Браузер {target_app} не найден в системе."))?;
                    Command::new(&exe)
                        .arg(&url)
                        .spawn()
                        .map_err(|e| format!("Не удалось открыть {url}: {e}"))?;
                    Ok((format!("open_url({})", url.chars().take(72).collect::<String>()), None))
                }
            } else if bg {
                let res_note = open_url_on_hidden_desktop(&url)?;
                Ok((res_note, None))
            } else {
                open::that(&url).map_err(|e| format!("Не удалось открыть URL: {e}"))?;
                Ok((
                    format!("open_url({})", url.chars().take(72).collect::<String>()),
                    None,
                ))
            }
        }
        "focus_window" => {
            let title = act.get("title").and_then(|v| v.as_str()).unwrap_or("");
            recorded.push(WorkflowStep {
                action: "focus_window".into(),
                title: title.into(),
                x: None,
                y: None,
                text: String::new(),
                combo: String::new(),
                app: String::new(),
                url: String::new(),
                delta: 0,
                reason: reason.into(),
                risky: false,
            });
            if bg {
                let (hwnd, matched) =
                    with_desktop_context(true, || find_window_by_title_no_focus(title))?;
                Ok((format!("focus_window_hidden({hwnd}) -> {matched}"), None))
            } else {
                let matched = focus_window_by_title(title)?;
                Ok((format!("focus_window({title}) -> {matched}"), None))
            }
        }
        "wait" => {
            let ms = act
                .get("ms")
                .and_then(|v| v.as_u64())
                .unwrap_or(1000)
                .clamp(150, 4000);
            std::thread::sleep(Duration::from_millis(ms));
            Ok((format!("wait({ms}ms)"), None))
        }
        "create_report" => {
            let mut spec: ReportSpec = serde_json::from_value(
                act.get("report").cloned().unwrap_or(serde_json::Value::Null),
            )
            .map_err(|e| format!("Некорректный JSON отчёта: {e}"))?;
            if bg {
                spec.open_after = false;
            }
            let gen = generate_executive_report(&spec)?;
            artifacts.push(gen.xlsx_path.clone());
            artifacts.push(gen.html_path.clone());
            Ok((
                format!("create_report({}) -> xlsx={} | html={}", spec.title, gen.xlsx_path, gen.html_path),
                None,
            ))
        }
        "create_document" => {
            let mut spec: DocumentSpec = serde_json::from_value(
                act.get("document").cloned().unwrap_or(serde_json::Value::Null),
            )
            .map_err(|e| format!("Некорректный JSON Word-документа: {e}"))?;
            if bg {
                spec.open_after = false;
            }
            let gen = generate_word_document(&spec)?;
            artifacts.push(gen.docx_path.clone());
            artifacts.push(gen.html_path.clone());
            Ok((
                format!("create_document({}) -> docx={} | html={}", spec.title, gen.docx_path, gen.html_path),
                None,
            ))
        }
        "write_file" => {
            let raw_path = act.get("path").and_then(|v| v.as_str()).unwrap_or("skydive_note.txt");
            let content = act.get("content").and_then(|v| v.as_str()).unwrap_or("");
            let open_after = !bg && act.get("open_after").and_then(|v| v.as_bool()).unwrap_or(false);
            let full_path = resolve_user_file_path(raw_path)?;
            if let Some(parent) = full_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            std::fs::write(&full_path, content)
                .map_err(|e| format!("Не удалось записать файл {}: {e}", full_path.display()))?;
            if open_after {
                let _ = open::that(&full_path);
            }
            let p_str = full_path.display().to_string();
            artifacts.push(p_str.clone());
            Ok((format!("write_file({p_str}, {} симв)", content.chars().count()), None))
        }
        "read_file" => {
            let raw_path = act.get("path").and_then(|v| v.as_str()).unwrap_or("");
            let full_path = resolve_user_file_path(raw_path)?;
            let raw = std::fs::read_to_string(&full_path)
                .map_err(|e| format!("Не удалось прочитать файл {}: {e}", full_path.display()))?;
            let search = act
                .get("search")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if !search.is_empty() {
                let ci = act
                    .get("case_insensitive")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let (substr_cnt, whole_cnt) =
                    count_overlapping_or_nonoverlapping(&raw, search, ci);
                let mut sample_lines = Vec::new();
                let needle_low = search.to_lowercase();
                for (idx, line) in raw.lines().enumerate() {
                    let hit = if ci {
                        line.to_lowercase().contains(&needle_low)
                    } else {
                        line.contains(search)
                    };
                    if hit {
                        sample_lines.push(format!(
                            "L{}: {}",
                            idx + 1,
                            line.chars().take(120).collect::<String>()
                        ));
                        if sample_lines.len() >= 12 {
                            break;
                        }
                    }
                }
                return Ok((
                    format!(
                        "read_file({}, search=«{}», total_chars={}, total_lines={}) => substr_matches={} | whole_word_matches={}\n{}",
                        full_path.display(),
                        search,
                        raw.chars().count(),
                        raw.lines().count(),
                        substr_cnt,
                        whole_cnt,
                        sample_lines.join("\n")
                    ),
                    None,
                ));
            }
            let offset_lines = act
                .get("offset_lines")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            let max_lines = act
                .get("max_lines")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            if offset_lines > 0 || max_lines > 0 {
                let start = offset_lines.saturating_sub(1);
                let take_n = if max_lines == 0 { 200 } else { max_lines.min(500) };
                let lines: Vec<String> = raw
                    .lines()
                    .enumerate()
                    .skip(start)
                    .take(take_n)
                    .map(|(i, l)| format!("{}: {}", i + 1, l))
                    .collect();
                let joined: String = lines.join("\n").chars().take(6500).collect();
                return Ok((
                    format!(
                        "read_file({} lines {}..{}, total_lines={}) =>\n{}",
                        full_path.display(),
                        start + 1,
                        start + lines.len(),
                        raw.lines().count(),
                        joined
                    ),
                    None,
                ));
            }
            let cleaned = if full_path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"))
                .unwrap_or(false)
            {
                strip_html_to_text(&raw, 5500)
            } else {
                let total_chars = raw.chars().count();
                let slice: String = raw.chars().take(5500).collect();
                if total_chars > 5500 {
                    format!(
                        "{slice}\n...[обрезано: всего {total_chars} симв / {} строк; используйте read_file(search=...) или edit_text_file для работы со всем файлом!]",
                        raw.lines().count()
                    )
                } else {
                    slice
                }
            };
            Ok((format!("read_file({}) =>\n{}", full_path.display(), cleaned), None))
        }
        "list_files" => {
            let dir_key = act
                .get("dir")
                .or_else(|| act.get("path"))
                .and_then(|v| v.as_str())
                .unwrap_or("desktop");
            let ext = act.get("ext").and_then(|v| v.as_str());
            let recursive = act.get("recursive").and_then(|v| v.as_bool()).unwrap_or(false);
            let min_bytes = act.get("min_bytes").and_then(|v| v.as_u64()).unwrap_or(0);
            let include_empty_dirs = act
                .get("include_empty_dirs")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let listing =
                list_user_dir_summary(dir_key, ext, recursive, min_bytes, include_empty_dirs)?;
            Ok((format!("list_files({dir_key}) =>\n{listing}"), None))
        }
        "mkdir" => {
            let raw_path = act.get("path").and_then(|v| v.as_str()).unwrap_or("");
            let full_path = resolve_user_file_path(raw_path)?;
            std::fs::create_dir_all(&full_path)
                .map_err(|e| format!("Не удалось создать папку {}: {e}", full_path.display()))?;
            let p_str = full_path.display().to_string();
            artifacts.push(p_str.clone());
            Ok((format!("mkdir({p_str})"), None))
        }
        "move_path" => {
            let to_raw = act.get("to").and_then(|v| v.as_str()).unwrap_or("");
            let to_path = resolve_user_file_path(to_raw)?;
            let move_all = act.get("move_all").and_then(|v| v.as_bool()).unwrap_or(false);
            // Batch move ALL entries of `dir` into `to` (skipping `to` itself & preserving subfolder structure!)
            if move_all {
                let src_dir_raw = act
                    .get("dir")
                    .or_else(|| act.get("from"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let src_dir = resolve_user_file_path(src_dir_raw)?;
                std::fs::create_dir_all(&to_path)
                    .map_err(|e| format!("Не удалось создать {}: {e}", to_path.display()))?;
                let mut moved = 0usize;
                for entry in std::fs::read_dir(&src_dir)
                    .map_err(|e| format!("Не удалось прочитать {}: {e}", src_dir.display()))?
                    .flatten()
                {
                    let p = entry.path();
                    if p == to_path {
                        continue;
                    }
                    let dest = to_path.join(entry.file_name());
                    std::fs::rename(&p, &dest).map_err(|e| {
                        format!("Не удалось переместить {} -> {}: {e}", p.display(), dest.display())
                    })?;
                    moved += 1;
                }
                return Ok((
                    format!(
                        "move_path(all {} -> {}, перемещено элементов: {moved})",
                        src_dir.display(),
                        to_path.display()
                    ),
                    None,
                ));
            }
            // Batch extension move: `dir` + `ext` -> `to` directory
            if let (Some(src_dir_raw), Some(ext_raw)) = (
                act.get("dir").and_then(|v| v.as_str()),
                act.get("ext").and_then(|v| v.as_str()),
            ) {
                let src_dir = resolve_user_file_path(src_dir_raw)?;
                let ext_low = ext_raw.trim().trim_start_matches('*').to_ascii_lowercase();
                std::fs::create_dir_all(&to_path)
                    .map_err(|e| format!("Не удалось создать {}: {e}", to_path.display()))?;
                let mut moved = 0usize;
                for entry in std::fs::read_dir(&src_dir)
                    .map_err(|e| format!("Не удалось прочитать {}: {e}", src_dir.display()))?
                    .flatten()
                {
                    let p = entry.path();
                    if p.is_file() {
                        let fname = entry.file_name().to_string_lossy().to_string();
                        if fname.to_ascii_lowercase().ends_with(&ext_low) {
                            let dest = to_path.join(&fname);
                            std::fs::rename(&p, &dest).map_err(|e| {
                                format!("Не удалось переместить {}: {e}", p.display())
                            })?;
                            moved += 1;
                        }
                    }
                }
                return Ok((
                    format!(
                        "move_path({}/*{} -> {}, перемещено: {moved})",
                        src_dir.display(),
                        ext_low,
                        to_path.display()
                    ),
                    None,
                ));
            }
            // Single file or folder move: `from` -> `to`
            let from_raw = act.get("from").and_then(|v| v.as_str()).unwrap_or("");
            let from_path = resolve_user_file_path(from_raw)?;
            let dest_path = if to_path.is_dir() {
                if let Some(name) = from_path.file_name() {
                    to_path.join(name)
                } else {
                    to_path.clone()
                }
            } else {
                if let Some(parent) = to_path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                to_path.clone()
            };
            std::fs::rename(&from_path, &dest_path).map_err(|e| {
                format!(
                    "Не удалось переместить {} -> {}: {e}",
                    from_path.display(),
                    dest_path.display()
                )
            })?;
            artifacts.push(dest_path.display().to_string());
            Ok((
                format!("move_path({} -> {})", from_path.display(), dest_path.display()),
                None,
            ))
        }
        "copy_path" => {
            let from_raw = act.get("from").and_then(|v| v.as_str()).unwrap_or("");
            let to_raw = act.get("to").and_then(|v| v.as_str()).unwrap_or("");
            let from_path = resolve_user_file_path(from_raw)?;
            let to_path = resolve_user_file_path(to_raw)?;
            if from_path.is_dir() {
                let dest = if to_path.is_dir() {
                    from_path
                        .file_name()
                        .map(|n| to_path.join(n))
                        .unwrap_or_else(|| to_path.clone())
                } else {
                    to_path.clone()
                };
                let n = copy_dir_recursive(&from_path, &dest)?;
                artifacts.push(dest.display().to_string());
                Ok((
                    format!(
                        "copy_path(dir {} -> {}, файлов: {n})",
                        from_path.display(),
                        dest.display()
                    ),
                    None,
                ))
            } else {
                let dest = if to_path.is_dir() {
                    from_path
                        .file_name()
                        .map(|n| to_path.join(n))
                        .unwrap_or_else(|| to_path.clone())
                } else {
                    if let Some(parent) = to_path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    to_path.clone()
                };
                std::fs::copy(&from_path, &dest).map_err(|e| {
                    format!(
                        "Не удалось скопировать {} -> {}: {e}",
                        from_path.display(),
                        dest.display()
                    )
                })?;
                artifacts.push(dest.display().to_string());
                Ok((
                    format!("copy_path({} -> {})", from_path.display(), dest.display()),
                    None,
                ))
            }
        }
        "delete_path" => {
            let raw_path = act
                .get("path")
                .or_else(|| act.get("dir"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let target = resolve_user_file_path(raw_path)?;
            let empty_dirs_only = act
                .get("empty_dirs_only")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let recursive = act.get("recursive").and_then(|v| v.as_bool()).unwrap_or(false);
            if empty_dirs_only {
                let mut removed = Vec::new();
                remove_empty_subdirs_bottom_up(&target, true, &mut removed)?;
                return Ok((
                    format!(
                        "delete_path(empty_dirs_only in {}): удалено {} пустых папок [{}]",
                        target.display(),
                        removed.len(),
                        removed.join(", ")
                    ),
                    None,
                ));
            }
            // Protect user root folders from accidental deletion!
            let protected: Vec<PathBuf> = [
                dirs::home_dir(),
                dirs::desktop_dir(),
                dirs::document_dir(),
                dirs::download_dir(),
                dirs::picture_dir(),
            ]
            .into_iter()
            .flatten()
            .collect();
            if protected.iter().any(|p| *p == target) {
                return Err(format!(
                    "Удаление корневой пользовательской папки {} запрещено.",
                    target.display()
                ));
            }
            if target.is_dir() {
                if recursive {
                    std::fs::remove_dir_all(&target)
                        .map_err(|e| format!("Не удалось удалить папку {}: {e}", target.display()))?;
                } else {
                    std::fs::remove_dir(&target)
                        .map_err(|e| format!("Папка {} не пуста (или ошибка): {e}", target.display()))?;
                }
            } else {
                std::fs::remove_file(&target)
                    .map_err(|e| format!("Не удалось удалить файл {}: {e}", target.display()))?;
            }
            Ok((format!("delete_path({})", target.display()), None))
        }
        "zip_path" => {
            let from_raw = act
                .get("from")
                .or_else(|| act.get("dir"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let to_raw = act
                .get("to")
                .or_else(|| act.get("path"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let from_path = resolve_user_file_path(from_raw)?;
            let to_path = resolve_user_file_path(to_raw)?;
            if let Some(parent) = to_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let mut collected: Vec<(String, Vec<u8>)> = Vec::new();
            if from_path.is_dir() {
                collect_zip_files_recursive(&from_path, &from_path, &to_path, &mut collected)?;
            } else if from_path.is_file() {
                let name = from_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("file")
                    .to_string();
                let data = std::fs::read(&from_path)
                    .map_err(|e| format!("Не удалось прочитать {}: {e}", from_path.display()))?;
                collected.push((name, data));
            } else {
                return Err(format!("Источник для ZIP не найден: {}", from_path.display()));
            }
            let refs: Vec<(&str, &[u8])> = collected
                .iter()
                .map(|(n, d)| (n.as_str(), d.as_slice()))
                .collect();
            let zip_bytes = build_zip_store(&refs);
            std::fs::write(&to_path, &zip_bytes)
                .map_err(|e| format!("Не удалось записать ZIP {}: {e}", to_path.display()))?;
            artifacts.push(to_path.display().to_string());
            Ok((
                format!(
                    "zip_path({} -> {}, файлов: {}, {} Б)",
                    from_path.display(),
                    to_path.display(),
                    collected.len(),
                    zip_bytes.len()
                ),
                None,
            ))
        }
        "set_file_attributes" => {
            let raw_path = act.get("path").and_then(|v| v.as_str()).unwrap_or("");
            let hidden = act.get("hidden").and_then(|v| v.as_bool()).unwrap_or(true);
            let full_path = resolve_user_file_path(raw_path)?;
            set_file_hidden(&full_path, hidden)?;
            Ok((
                format!("set_file_attributes({}, hidden={hidden})", full_path.display()),
                None,
            ))
        }
        "create_shortcut" => {
            let target_raw = act
                .get("target")
                .or_else(|| act.get("from"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let link_raw = act
                .get("link_path")
                .or_else(|| act.get("to"))
                .or_else(|| act.get("path"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let created = create_windows_shortcut_file(target_raw, link_raw)?;
            artifacts.push(created.clone());
            Ok((format!("create_shortcut({target_raw} -> {created})"), None))
        }
        "edit_text_file" => {
            let raw_path = act.get("path").and_then(|v| v.as_str()).unwrap_or("");
            let op = act.get("op").and_then(|v| v.as_str()).unwrap_or("");
            let full_path = resolve_user_file_path(raw_path)?;
            let raw = std::fs::read_to_string(&full_path)
                .map_err(|e| format!("Не удалось прочитать {}: {e}", full_path.display()))?;
            match op {
                "count_matches" => {
                    let pattern = act
                        .get("pattern")
                        .or_else(|| act.get("find"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let ci = act
                        .get("case_insensitive")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true);
                    let (substr_cnt, whole_cnt) =
                        count_overlapping_or_nonoverlapping(&raw, pattern, ci);
                    Ok((
                        format!(
                            "edit_text_file(count_matches «{pattern}» in {}, ci={ci}) => substr_matches={substr_cnt} | whole_word_matches={whole_cnt}",
                            full_path.display()
                        ),
                        None,
                    ))
                }
                "replace_all" => {
                    let find = act
                        .get("find")
                        .or_else(|| act.get("pattern"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let replace = act.get("replace").and_then(|v| v.as_str()).unwrap_or("");
                    if find.is_empty() {
                        return Err("Пустая строка поиска `find` в edit_text_file.".into());
                    }
                    let count = raw.matches(find).count();
                    let updated = raw.replace(find, replace);
                    std::fs::write(&full_path, &updated)
                        .map_err(|e| format!("Не удалось записать {}: {e}", full_path.display()))?;
                    artifacts.push(full_path.display().to_string());
                    Ok((
                        format!(
                            "edit_text_file(replace_all «{find}» -> «{replace}» in {}): замен={count}",
                            full_path.display()
                        ),
                        None,
                    ))
                }
                "indent_lines" => {
                    let start_line = act
                        .get("start_line")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(1)
                        .max(1) as usize;
                    let end_line = act
                        .get("end_line")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(start_line as u64)
                        .max(start_line as u64) as usize;
                    let prefix = act.get("prefix").and_then(|v| v.as_str()).unwrap_or("\t");
                    let eol = if raw.contains("\r\n") { "\r\n" } else { "\n" };
                    let trailing_eol = raw.ends_with('\n');
                    let mut lines: Vec<String> = raw
                        .split('\n')
                        .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
                        .collect();
                    if trailing_eol && lines.last().map(|s| s.is_empty()).unwrap_or(false) {
                        lines.pop();
                    }
                    let mut changed = 0usize;
                    for (idx, line) in lines.iter_mut().enumerate() {
                        let line_no = idx + 1;
                        if line_no >= start_line && line_no <= end_line {
                            *line = format!("{prefix}{line}");
                            changed += 1;
                        }
                    }
                    let mut out = lines.join(eol);
                    if trailing_eol {
                        out.push_str(eol);
                    }
                    std::fs::write(&full_path, &out)
                        .map_err(|e| format!("Не удалось записать {}: {e}", full_path.display()))?;
                    artifacts.push(full_path.display().to_string());
                    Ok((
                        format!(
                            "edit_text_file(indent_lines {start_line}..{end_line} in {}): изменено строк={changed}",
                            full_path.display()
                        ),
                        None,
                    ))
                }
                "append" => {
                    let extra = act
                        .get("text")
                        .or_else(|| act.get("content"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let mut out = raw;
                    out.push_str(extra);
                    std::fs::write(&full_path, &out)
                        .map_err(|e| format!("Не удалось записать {}: {e}", full_path.display()))?;
                    artifacts.push(full_path.display().to_string());
                    Ok((
                        format!("edit_text_file(append {} симв в {})", extra.chars().count(), full_path.display()),
                        None,
                    ))
                }
                other => Err(format!("Неизвестная операция edit_text_file: {other}")),
            }
        }
        "patch_json_file" => {
            let raw_path = act.get("path").and_then(|v| v.as_str()).unwrap_or("");
            let full_path = resolve_user_file_path(raw_path)?;
            if let Some(parent) = full_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let array_append = act.get("array_append").filter(|v| !v.is_null());
            let array_remove = act.get("array_remove_where").filter(|v| v.is_object());
            let patch = act.get("patch").filter(|v| v.is_object());

            let mut root: serde_json::Value = if full_path.is_file() {
                let raw = std::fs::read_to_string(&full_path)
                    .map_err(|e| format!("Не удалось прочитать JSON {}: {e}", full_path.display()))?;
                let stripped = strip_jsonc_comments(&raw);
                let trimmed = stripped.trim();
                if trimmed.is_empty() {
                    if array_append.is_some() || array_remove.is_some() {
                        serde_json::json!([])
                    } else {
                        serde_json::json!({})
                    }
                } else {
                    serde_json::from_str(trimmed).map_err(|e| {
                        format!("Некорректный JSON в {}: {e}", full_path.display())
                    })?
                }
            } else if array_append.is_some() || array_remove.is_some() {
                serde_json::json!([])
            } else {
                serde_json::json!({})
            };

            if let Some(p) = patch {
                if !root.is_object() {
                    root = serde_json::json!({});
                }
                json_deep_merge(&mut root, p);
            }
            if let Some(rem) = array_remove.and_then(|v| v.as_object()) {
                if let Some(arr) = root.as_array_mut() {
                    arr.retain(|item| {
                        let Some(obj) = item.as_object() else {
                            return true;
                        };
                        !rem.iter().all(|(k, v)| obj.get(k) == Some(v))
                    });
                }
            }
            if let Some(item) = array_append {
                if !root.is_array() {
                    root = serde_json::json!([]);
                }
                if let Some(arr) = root.as_array_mut() {
                    if !arr.iter().any(|x| x == item) {
                        arr.push(item.clone());
                    }
                }
            }
            let pretty = serde_json::to_string_pretty(&root)
                .map_err(|e| format!("Ошибка сериализации JSON: {e}"))?;
            std::fs::write(&full_path, pretty)
                .map_err(|e| format!("Не удалось записать JSON {}: {e}", full_path.display()))?;
            artifacts.push(full_path.display().to_string());
            Ok((format!("patch_json_file({}) => OK", full_path.display()), None))
        }
        "sqlite_exec" => {
            let raw_path = act.get("path").and_then(|v| v.as_str()).unwrap_or("");
            let sql = act.get("sql").and_then(|v| v.as_str()).unwrap_or("").trim();
            if sql.is_empty() {
                return Err("Пустой SQL-запрос.".into());
            }
            let full_path = resolve_user_file_path(raw_path)?;
            if !full_path.is_file() {
                return Err(format!("Файл базы SQLite не найден: {}", full_path.display()));
            }
            let res = run_sqlite_on_user_file(&full_path, sql)?;
            Ok((format!("sqlite_exec({}) => {res}", full_path.display()), None))
        }
        "reg_query" => {
            let key = validate_safe_hkcu_key(act.get("key").and_then(|v| v.as_str()).unwrap_or(""))?;
            let name = act.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
            let mut cmd = Command::new("reg.exe");
            cmd.args(["query", &key]);
            if !name.is_empty() {
                cmd.args(["/v", name]);
            }
            #[cfg(windows)]
            cmd.creation_flags(CREATE_NO_WINDOW);
            let out = cmd.output().map_err(|e| format!("reg query ошибка: {e}"))?;
            let txt = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !out.status.success() {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                // First-Principles Registry Introspection: if a subkey doesn't exist, list real existing
                // sibling subkeys under its parent path so the agent never creates a typo'd parallel key!
                if let Some((parent, _)) = key.rsplit_once('\\') {
                    if validate_safe_hkcu_key(parent).is_ok() {
                        let mut pcmd = Command::new("reg.exe");
                        pcmd.args(["query", parent]);
                        #[cfg(windows)]
                        pcmd.creation_flags(CREATE_NO_WINDOW);
                        if let Ok(pout) = pcmd.output() {
                            if pout.status.success() {
                                let ptxt = String::from_utf8_lossy(&pout.stdout).trim().to_string();
                                return Err(format!(
                                    "reg_query({key}): {err}\nСуществующие подразделы в {parent}:\n{}",
                                    ptxt.chars().take(1200).collect::<String>()
                                ));
                            }
                        }
                    }
                }
                return Err(format!("reg_query({key}): {err}"));
            }
            Ok((format!("reg_query({key}) => {txt}"), None))
        }
        "reg_set" => {
            let key = validate_safe_hkcu_key(act.get("key").and_then(|v| v.as_str()).unwrap_or(""))?;
            let name = act.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
            let reg_type = act
                .get("reg_type")
                .and_then(|v| v.as_str())
                .unwrap_or("REG_DWORD")
                .trim();
            let value = act
                .get("value")
                .map(|v| match v {
                    serde_json::Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
                .unwrap_or_default();
            if name.is_empty() {
                return Err("Не указано имя параметра реестра `name`.".into());
            }
            let mut cmd = Command::new("reg.exe");
            cmd.args(["add", &key, "/v", name, "/t", reg_type, "/d", &value, "/f"]);
            #[cfg(windows)]
            cmd.creation_flags(CREATE_NO_WINDOW);
            let out = cmd.output().map_err(|e| format!("reg add ошибка: {e}"))?;
            if !out.status.success() {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                return Err(format!("reg_set({key}\\{name}): {err}"));
            }
            Ok((format!("reg_set({key}\\{name}={value} [{reg_type}]) => OK"), None))
        }
        "run_app_cli" => {
            let app = act
                .get("app")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let cli_args: Vec<String> = act
                .get("args")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            match app.as_str() {
                "code" | "vscode" => {
                    let allowed = cli_args.iter().any(|a| {
                        matches!(
                            a.as_str(),
                            "--list-extensions"
                                | "--install-extension"
                                | "--uninstall-extension"
                                | "--version"
                        )
                    });
                    if !allowed {
                        return Err("Для `run_app_cli(code)` разрешены операции расширений и версии (--list-extensions / --install-extension / --uninstall-extension / --version).".into());
                    }
                    let code_bin = find_installed_app_exe("code_cli")
                        .ok_or_else(|| "VS Code CLI (`code`) не найден в системе.".to_string())?;
                    let mut final_args = cli_args.clone();
                    if bg {
                        if !final_args.iter().any(|a| a == "--extensions-dir") {
                            let ext_dir = bg_isolated_profile_dir("vscode_ext", "SKYDIVE_BG_VSCODE_EXT_DIR");
                            final_args.push("--extensions-dir".into());
                            final_args.push(ext_dir.display().to_string());
                        }
                        if !final_args.iter().any(|a| a == "--user-data-dir") {
                            let usr_dir = bg_isolated_profile_dir("vscode", "SKYDIVE_BG_VSCODE_PROFILE");
                            final_args.push("--user-data-dir".into());
                            final_args.push(usr_dir.display().to_string());
                        }
                    }
                    let mut cmd = Command::new("cmd.exe");
                    cmd.arg("/c").arg(&code_bin).args(&final_args);
                    #[cfg(windows)]
                    cmd.creation_flags(CREATE_NO_WINDOW);
                    let out = cmd
                        .output()
                        .map_err(|e| format!("Ошибка запуска CLI ({app}): {e}"))?;
                    let code = out.status.code().unwrap_or(-1);
                    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    // Universal CLI observation: return exit code + stdout/stderr cleanly to the agent
                    // instead of crashing on non-zero exit codes (lets the agent observe missing packages/flags!).
                    Ok((
                        format!(
                            "run_app_cli(code {:?}, exit={code}) => stdout={} | stderr={}",
                            cli_args,
                            stdout.chars().take(1000).collect::<String>(),
                            stderr.chars().take(600).collect::<String>()
                        ),
                        None,
                    ))
                }
                "tzutil" => {
                    let mut cmd = Command::new("tzutil.exe");
                    cmd.args(&cli_args);
                    #[cfg(windows)]
                    cmd.creation_flags(CREATE_NO_WINDOW);
                    let out = cmd.output().map_err(|e| format!("tzutil ошибка: {e}"))?;
                    let code = out.status.code().unwrap_or(-1);
                    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    Ok((
                        format!("run_app_cli(tzutil {:?}, exit={code}) => stdout={stdout} | stderr={stderr}", cli_args),
                        None,
                    ))
                }
                "chrome_pdf" | "edge_pdf" => {
                    let url = act
                        .get("url")
                        .and_then(|v| v.as_str())
                        .or_else(|| cli_args.first().map(|s| s.as_str()))
                        .unwrap_or("");
                    let out_raw = act
                        .get("path")
                        .or_else(|| act.get("to"))
                        .and_then(|v| v.as_str())
                        .or_else(|| cli_args.get(1).map(|s| s.as_str()))
                        .unwrap_or("Desktop/page.pdf");
                    if !url.starts_with("http://") && !url.starts_with("https://") && !url.starts_with("file://") {
                        return Err("Для chrome_pdf/edge_pdf нужен URL (https:// или file://).".into());
                    }
                    let out_path = resolve_user_file_path(out_raw)?;
                    if let Some(parent) = out_path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let browser_exe = if app == "edge_pdf" {
                        find_installed_app_exe("msedge").or_else(|| find_installed_app_exe("chrome"))
                    } else {
                        find_installed_app_exe("chrome").or_else(|| find_installed_app_exe("msedge"))
                    }
                    .ok_or_else(|| "Браузер Chrome/Edge не найден для печати в PDF.".to_string())?;
                    let tmp_prof = bg_isolated_profile_dir("headless_pdf", "SKYDIVE_BG_PDF_PROFILE");
                    let mut cmd = Command::new(&browser_exe);
                    cmd.args([
                        "--headless=new",
                        "--disable-gpu",
                        "--no-first-run",
                        "--no-default-browser-check",
                        "--no-pdf-header-footer",
                        &format!("--user-data-dir={}", tmp_prof.display()),
                        &format!("--print-to-pdf={}", out_path.display()),
                        url,
                    ]);
                    #[cfg(windows)]
                    cmd.creation_flags(CREATE_NO_WINDOW);
                    let out = cmd
                        .output()
                        .map_err(|e| format!("Ошибка печати PDF: {e}"))?;
                    if !out_path.is_file() {
                        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                        return Err(format!("PDF не создан ({}): {err}", out_path.display()));
                    }
                    let sz = std::fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0);
                    artifacts.push(out_path.display().to_string());
                    Ok((
                        format!("run_app_cli({app}, {url} -> {}, {sz} Б)", out_path.display()),
                        None,
                    ))
                }
                "soffice" | "libreoffice" => {
                    let has_live_uno = uno_session
                        .as_ref()
                        .and_then(|s| s.as_ref())
                        .map(|s| s.is_alive())
                        .unwrap_or(false);
                    if !has_live_uno {
                        release_foreground_soffice_if_needed(cfg.background_mode || on_hidden_desktop);
                    }
                    let lo_bin = find_installed_app_exe("soffice")
                        .ok_or_else(|| "LibreOffice CLI (`soffice`) не найден в системе.".to_string())?;
                    let mut final_args = Vec::with_capacity(cli_args.len() + 3);
                    let mut cleanup_uniq_prof: Option<PathBuf> = None;
                    if !cli_args.iter().any(|a| a.starts_with("-env:UserInstallation=")) {
                        let warm_prof = bg_isolated_profile_dir("libreoffice_cli", "SKYDIVE_BG_LO_PROFILE");
                        let warm_lock = warm_prof.join(".lock");
                        let prof = if !warm_lock.exists() || std::fs::remove_file(&warm_lock).is_ok() {
                            seed_clean_libreoffice_profile(&warm_prof);
                            warm_prof
                        } else {
                            let nonce = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_nanos())
                                .unwrap_or(0);
                            let uniq = std::env::temp_dir().join(format!("skydive_lo_cli_{}_{}", std::process::id(), nonce));
                            let warm_user = warm_prof.join("user");
                            if warm_user.is_dir() {
                                let _ = copy_dir_recursive(&warm_user, &uniq.join("user"));
                            }
                            seed_clean_libreoffice_profile(&uniq);
                            cleanup_uniq_prof = Some(uniq.clone());
                            uniq
                        };
                        let uri = format!(
                            "file:///{}",
                            prof.display().to_string().replace('\\', "/").replace(' ', "%20")
                        );
                        final_args.push(format!("-env:UserInstallation={uri}"));
                    }
                    if !cli_args.iter().any(|a| a == "--norestore") {
                        final_args.push("--norestore".into());
                    }
                    final_args.extend(cli_args.iter().cloned());
                    let lo_envs = vec![("SAL_DISABLE_OPENCL".to_string(), "1".to_string())];
                    let is_convert = cli_args.iter().any(|a| a == "--convert-to");
                    let (mut code, mut stdout, mut stderr) = run_command_with_timeout_ex(
                        &lo_bin,
                        &final_args,
                        &lo_envs,
                        Duration::from_secs(45),
                        "soffice",
                        cfg.background_mode || on_hidden_desktop,
                    )?;
                    // LibreOffice 25 Windows cold-profile exit-81 guard: first invocation on an uninitialized
                    // isolated profile silently initializes `user/` and exits 0 with empty stdout (producing no
                    // converted file!); retrying once on the now-warm profile completes conversion cleanly!
                    if is_convert && code == 0 && stdout.trim().is_empty() {
                        let (c2, o2, e2) = run_command_with_timeout_ex(
                            &lo_bin,
                            &final_args,
                            &lo_envs,
                            Duration::from_secs(45),
                            "soffice",
                            cfg.background_mode || on_hidden_desktop,
                        )?;
                        code = c2;
                        stdout = o2;
                        stderr = e2;
                    }
                    if let Some(tmp_p) = cleanup_uniq_prof {
                        let _ = std::fs::remove_dir_all(&tmp_p);
                    }
                    Ok((
                        format!(
                            "run_app_cli(soffice {:?}, exit={code}) => stdout={} | stderr={}",
                            cli_args,
                            stdout.chars().take(1200).collect::<String>(),
                            stderr.chars().take(800).collect::<String>()
                        ),
                        None,
                    ))
                }
                "vlc" => {
                    let vlc_bin = find_installed_app_exe("vlc")
                        .ok_or_else(|| "VLC CLI (`vlc`) не найден в системе.".to_string())?;
                    let iso_bg = cfg.background_mode || on_hidden_desktop;
                    let mut final_args = Vec::with_capacity(cli_args.len() + 3);
                    if iso_bg && !cli_args.iter().any(|a| a == "--intf" || a == "-I" || a.starts_with("--intf=")) {
                        final_args.push("--intf".into());
                        final_args.push("dummy".into());
                        final_args.push("--dummy-quiet".into());
                    }
                    final_args.extend(cli_args.iter().cloned());
                    let (code, stdout, stderr) = run_command_with_timeout_ex(
                        &vlc_bin,
                        &final_args,
                        &[],
                        Duration::from_secs(60),
                        "vlc",
                        iso_bg,
                    )?;
                    Ok((
                        format!(
                            "run_app_cli(vlc {:?}, exit={code}) => stdout={} | stderr={}",
                            cli_args,
                            stdout.chars().take(1200).collect::<String>(),
                            stderr.chars().take(800).collect::<String>()
                        ),
                        None,
                    ))
                }
                "ffmpeg" | "ffprobe" => {
                    let ff_bin = find_installed_app_exe(&app)
                        .ok_or_else(|| format!("Медиа-CLI `{app}` не найден в системе."))?;
                    for a in &cli_args {
                        let al = a.to_lowercase();
                        if al.contains(".claude") || al.contains("c:\\windows\\system32") || al.contains("c:/windows/system32") {
                            return Err("Доступ к системному/закрытому каталогу запрещён политикой безопасности.".into());
                        }
                    }
                    let (code, stdout, stderr) = run_command_with_timeout_ex(
                        &ff_bin,
                        &cli_args,
                        &[],
                        Duration::from_secs(60),
                        &app,
                        cfg.background_mode || on_hidden_desktop,
                    )?;
                    Ok((
                        format!(
                            "run_app_cli({app} {:?}, exit={code}) => stdout={} | stderr={}",
                            cli_args,
                            stdout.chars().take(1200).collect::<String>(),
                            stderr.chars().take(1000).collect::<String>()
                        ),
                        None,
                    ))
                }
                other => Err(format!(
                    "Приложение «{other}» не входит в разрешённый список run_app_cli (code|tzutil|chrome_pdf|edge_pdf|soffice|vlc|ffmpeg|ffprobe)."
                )),
            }
        }
        "run_python" => {
            let code_str = act
                .get("code")
                .or_else(|| act.get("script"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let timeout_sec = act
                .get("timeout_sec")
                .and_then(|v| v.as_u64())
                .unwrap_or(30);
            let use_uno = act
                .get("use_libreoffice_uno")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let (exit_code, stdout, stderr) = validate_and_run_user_python_ex(
                code_str,
                timeout_sec,
                use_uno,
                cfg.background_mode || on_hidden_desktop,
                uno_session,
            )?;
            let out_snip: String = stdout.chars().take(4000).collect();
            let err_snip: String = stderr.chars().take(1500).collect();
            Ok((
                format!(
                    "run_python{}(exit={exit_code}) => stdout:\n{out_snip}{}",
                    if use_uno { "[uno]" } else { "" },
                    if err_snip.is_empty() {
                        String::new()
                    } else {
                        format!("\nstderr:\n{err_snip}")
                    }
                ),
                None,
            ))
        }
        "inspect_image" => {
            let path = act.get("path").and_then(|v| v.as_str()).unwrap_or("");
            let question = act
                .get("question")
                .or_else(|| act.get("query"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let answer = inspect_local_image_with_vision(cfg, path, question)?;
            Ok((answer, None))
        }
        "inspect_app_schema" => {
            let app = act.get("app").and_then(|v| v.as_str()).unwrap_or("");
            let search = act
                .get("search")
                .or_else(|| act.get("query"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let res = inspect_installed_app_schema(app, search, cfg.background_mode || on_hidden_desktop)?;
            Ok((res, None))
        }
        "calculate" => {
            let op = act.get("op").and_then(|v| v.as_str()).unwrap_or("expr");
            match op {
                "date_diff" => {
                    let from = act.get("from").and_then(|v| v.as_str()).unwrap_or("");
                    let to = act.get("to").and_then(|v| v.as_str()).unwrap_or("");
                    let (breakdown, total_days) = compute_date_diff_exact(from, to)?;
                    let day_word = if total_days == 1 { "day" } else { "days" };
                    Ok((
                        format!(
                            "calculate(date_diff {from}..{to}) => breakdown=\"{breakdown}\" | total_days=\"{total_days} {day_word}\""
                        ),
                        None,
                    ))
                }
                "date_add" => {
                    let from = act.get("from").and_then(|v| v.as_str()).unwrap_or("");
                    let add_days = act.get("days").and_then(|v| v.as_i64()).unwrap_or(0);
                    let (y, m, d) = parse_iso_date(from)?;
                    let target = days_from_civil(y, m, d) + add_days;
                    let (ty, tm, td) = civil_from_days(target);
                    Ok((
                        format!(
                            "calculate(date_add {from} + {add_days}d) => \"{ty:04}-{tm:02}-{td:02}\""
                        ),
                        None,
                    ))
                }
                _ => {
                    let expr = act
                        .get("expr")
                        .or_else(|| act.get("expression"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let val = eval_math_expr(expr)?;
                    let formatted = if (val - val.round()).abs() < 1e-9 {
                        format!("{}", val.round() as i64)
                    } else {
                        format!("{val:.6}")
                            .trim_end_matches('0')
                            .trim_end_matches('.')
                            .to_string()
                    };
                    Ok((format!("calculate({expr}) => {formatted}"), None))
                }
            }
        }
        "search_docs" => {
            let q = act
                .get("query")
                .or_else(|| act.get("q"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let body = search_official_docs(q)?;
            Ok((format!("search_docs(«{q}») =>\n{body}"), None))
        }
        "fetch_web" => {
            let url = act.get("url").and_then(|v| v.as_str()).unwrap_or("");
            let search = act.get("search").and_then(|v| v.as_str());
            let body = fetch_web_text_ex(url, search)?;
            Ok((format!("fetch_web({url}) =>\n{body}"), None))
        }
        "clipboard_set" => {
            set_clipboard_text(text)?;
            Ok((
                format!("clipboard_set(«{}»)", text.chars().take(48).collect::<String>()),
                None,
            ))
        }
        "uia_click" | "invoke_element" | "click_element" => {
            let elem_id = ["element_id", "id", "tag", "index", "target_id"]
                .iter()
                .find_map(|k| {
                    let v = act.get(*k)?;
                    v.as_u64().or_else(|| {
                        v.as_str().and_then(|s| {
                            s.trim()
                                .trim_matches(|c| c == '#' || c == '[' || c == ']')
                                .parse::<u64>()
                                .ok()
                        })
                    })
                })
                .unwrap_or(0) as usize;
            let elem_name = ["name", "label", "target", "element", "title"]
                .iter()
                .find_map(|k| act.get(*k).and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()))
                .unwrap_or("");
            let el = uia_nodes
                .iter()
                .find(|e| elem_id > 0 && e.id == elem_id)
                .or_else(|| {
                    if elem_name.is_empty() {
                        None
                    } else {
                        match_uia_element_locally(elem_name, uia_nodes)
                    }
                });
            let Some(el) = el else {
                // Graceful fallback: if model passed (x, y) alongside an out-of-range element_id, click (x, y)!
                if let (Some(nx), Some(ny)) = (
                    act.get("x").and_then(json_coord_i32),
                    act.get("y").and_then(json_coord_i32),
                ) {
                    if nx > 0 || ny > 0 {
                        let (px, py) = normalized_to_pixel(nx, ny, mon);
                        if cfg.enable_overlay && !bg {
                            emit_ov(OverlayHighlight {
                                x: px,
                                y: py,
                                w: 48,
                                h: 40,
                                label: if elem_name.is_empty() {
                                    "Клик".into()
                                } else {
                                    elem_name.into()
                                },
                                color: "#34d399".into(),
                                duration_ms: 900,
                            });
                        }
                        if bg {
                            if !on_hidden_desktop && is_uwp_frame_window(active_hwnd) {
                                return Err("Окно UWP (ApplicationFrameHost.exe) перехватывает фокус при клике; клик заблокирован в фоновом режиме для защиты вашего ввода.".into());
                            }
                            with_desktop_context(on_hidden_desktop, || {
                                bg_mouse_click(active_hwnd, px, py, false, false)
                            })?;
                        } else {
                            click_avoiding_own_hud(
                                active_hwnd,
                                px,
                                py,
                                false,
                                false,
                                hide_hud,
                                show_hud,
                            )?;
                        }
                        return Ok((format!("click_fallback({nx},{ny})"), None));
                    }
                }
                let max_id = uia_nodes.iter().map(|n| n.id).max().unwrap_or(0);
                return Err(format!(
                    "Элемент UIA #{elem_id} «{elem_name}» НЕ СУЩЕСТВУЕТ (в списке только id 1..{max_id}). Для иконок и элементов вне списка ОБЯЗАТЕЛЬНО используй click(x, y) по координатам скриншота (0..1000)!"
                ));
            };
            if cfg.enable_overlay && !bg {
                emit_ov(OverlayHighlight {
                    x: el.px_x,
                    y: el.px_y,
                    w: el.w.max(36),
                    h: el.h.max(28),
                    label: el.name.clone(),
                    color: "#34d399".into(),
                    duration_ms: 950,
                });
            }
            if bg && !on_hidden_desktop && is_uwp_frame_window(active_hwnd) {
                return Err("Окно UWP (ApplicationFrameHost.exe) при клике в Windows принудительно перехватывает фокус; в фоновом режиме клик заблокирован. Решите задачу через прямые инструменты/API или выключите «Фон · Вкл».".into());
            }
            let repeat = act
                .get("repeat")
                .and_then(|v| v.as_u64())
                .unwrap_or(1)
                .clamp(1, 12) as usize;
            for r in 0..repeat {
                let mut ok = if el.role == "ocr_text" {
                    false
                } else {
                    let name_ref = el.name.clone();
                    let px_pt = (el.px_x, el.px_y);
                    with_desktop_context(on_hidden_desktop, || {
                        try_uia_invoke_or_set_value_ex(
                            active_hwnd,
                            &name_ref,
                            Some(px_pt),
                            None,
                            bg && !on_hidden_desktop,
                        )
                    })
                };
                if !ok && !bg && el.role != "ocr_text" && use_cua_bg && !active_title.is_empty() {
                    ok = cua
                        .background_click_by_name(active_hwnd, active_title, guard, &el.name)
                        .is_ok();
                }
                if !ok {
                    if bg {
                        let px_x = el.px_x;
                        let px_y = el.px_y;
                        let _ = with_desktop_context(on_hidden_desktop, || {
                            bg_mouse_click(active_hwnd, px_x, px_y, false, false)
                        });
                    } else {
                        let _ = click_avoiding_own_hud(
                            active_hwnd,
                            el.px_x,
                            el.px_y,
                            false,
                            false,
                            hide_hud,
                            show_hud,
                        );
                    }
                }
                if r + 1 < repeat {
                    std::thread::sleep(Duration::from_millis(85));
                }
            }
            recorded.push(WorkflowStep {
                action: "click".into(),
                x: Some(el.x),
                y: Some(el.y),
                text: String::new(),
                combo: String::new(),
                app: String::new(),
                url: String::new(),
                title: String::new(),
                delta: 0,
                reason: el.name.clone(),
                risky: false,
            });
            if repeat > 1 {
                Ok((format!("uia_click({} x{repeat})", el.name), None))
            } else {
                Ok((format!("uia_click({})", el.name), None))
            }
        }
        "uia_set_value" | "set_value" => {
            let elem_id = ["element_id", "id", "tag", "index", "target_id"]
                .iter()
                .find_map(|k| {
                    let v = act.get(*k)?;
                    v.as_u64().or_else(|| {
                        v.as_str().and_then(|s| {
                            s.trim()
                                .trim_matches(|c| c == '#' || c == '[' || c == ']')
                                .parse::<u64>()
                                .ok()
                        })
                    })
                })
                .unwrap_or(0) as usize;
            let elem_name = ["name", "label", "target", "element", "title"]
                .iter()
                .find_map(|k| act.get(*k).and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()))
                .unwrap_or("");
            let el = uia_nodes
                .iter()
                .find(|e| e.id == elem_id)
                .or_else(|| {
                    if elem_name.is_empty() {
                        None
                    } else {
                        match_uia_element_locally(elem_name, uia_nodes)
                    }
                });
            let Some(el) = el else {
                return Err(format!("Поле UIA #{elem_id} «{elem_name}» не найдено."));
            };
            if cfg.enable_overlay && !bg {
                emit_ov(OverlayHighlight {
                    x: el.px_x,
                    y: el.px_y,
                    w: el.w.max(60),
                    h: el.h.max(28),
                    label: format!("Ввод: {}", text.chars().take(24).collect::<String>()),
                    color: "#38bdf8".into(),
                    duration_ms: 950,
                });
            }
            let set_ok = {
                let name_ref = el.name.clone();
                let px_pt = (el.px_x, el.px_y);
                let txt_owned = text.to_string();
                with_desktop_context(on_hidden_desktop, || {
                    try_uia_invoke_or_set_value_ex(
                        active_hwnd,
                        &name_ref,
                        Some(px_pt),
                        Some(&txt_owned),
                        bg && !on_hidden_desktop,
                    )
                })
            };
            if !set_ok {
                if bg {
                    let px_x = el.px_x;
                    let px_y = el.px_y;
                    let txt_owned = text.to_string();
                    let _ = with_desktop_context(on_hidden_desktop, || {
                        let _ = bg_mouse_click(active_hwnd, px_x, px_y, false, false);
                        std::thread::sleep(Duration::from_millis(40));
                        bg_type_text(active_hwnd, &txt_owned)
                    });
                } else {
                    let _ = click_avoiding_own_hud(
                        active_hwnd,
                        el.px_x,
                        el.px_y,
                        false,
                        false,
                        hide_hud,
                        show_hud,
                    );
                    std::thread::sleep(Duration::from_millis(40));
                    let _ = type_russian_text(text);
                }
            }
            recorded.push(WorkflowStep {
                action: "type_ru".into(),
                x: None,
                y: None,
                text: text.into(),
                combo: String::new(),
                app: String::new(),
                url: String::new(),
                title: String::new(),
                delta: 0,
                reason: reason.into(),
                risky: false,
            });
            Ok((format!("uia_set_value({})", el.name), None))
        }
        "click" | "double_click" | "right_click" => {
            let nx = act.get("x").and_then(json_coord_i32).unwrap_or(500);
            let ny = act.get("y").and_then(json_coord_i32).unwrap_or(500);
            let (px, py) = normalized_to_pixel(nx, ny, mon);
            if cfg.enable_overlay && !bg {
                emit_ov(OverlayHighlight {
                    x: px,
                    y: py,
                    w: 48,
                    h: 48,
                    label: if reason.is_empty() {
                        "Клик".into()
                    } else {
                        reason.chars().take(32).collect()
                    },
                    color: "#34d399".into(),
                    duration_ms: 900,
                });
            }
            if bg && !on_hidden_desktop && is_uwp_frame_window(active_hwnd) {
                return Err("Окно UWP (ApplicationFrameHost.exe) при клике перехватывает фокус; клик заблокирован в фоновом режиме.".into());
            }
            let repeat = act
                .get("repeat")
                .and_then(|v| v.as_u64())
                .unwrap_or(1)
                .clamp(1, 12) as usize;
            for r in 0..repeat {
                if bg {
                    let is_r = kind == "right_click";
                    let is_d = kind == "double_click";
                    with_desktop_context(on_hidden_desktop, || {
                        bg_mouse_click(active_hwnd, px, py, is_r, is_d)
                    })?;
                } else {
                    let mut done_bg = false;
                    if use_cua_bg && !active_title.is_empty()
                        && cua
                            .background_click(active_hwnd, active_title, guard, kind, px, py)
                            .is_ok()
                    {
                        done_bg = true;
                    }
                    if !done_bg {
                        let _ = click_avoiding_own_hud(
                            active_hwnd,
                            px,
                            py,
                            kind == "right_click",
                            kind == "double_click",
                            hide_hud,
                            show_hud,
                        );
                    }
                }
                if r + 1 < repeat {
                    std::thread::sleep(Duration::from_millis(85));
                }
            }
            recorded.push(WorkflowStep {
                action: kind.into(),
                x: Some(nx),
                y: Some(ny),
                text: String::new(),
                combo: String::new(),
                app: String::new(),
                url: String::new(),
                title: String::new(),
                delta: 0,
                reason: reason.into(),
                risky: false,
            });
            if repeat > 1 {
                Ok((format!("{kind}({nx},{ny} x{repeat})"), None))
            } else {
                Ok((format!("{kind}({nx},{ny})"), None))
            }
        }
        "drag" => {
            let nx1 = act.get("x1").and_then(json_coord_i32).unwrap_or(300);
            let ny1 = act.get("y1").and_then(json_coord_i32).unwrap_or(300);
            let nx2 = act.get("x2").and_then(json_coord_i32).unwrap_or(600);
            let ny2 = act.get("y2").and_then(json_coord_i32).unwrap_or(600);
            let drag_mod = act
                .get("modifier")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty());
            let (px1, py1) = normalized_to_pixel(nx1, ny1, mon);
            let (px2, py2) = normalized_to_pixel(nx2, ny2, mon);
            if cfg.enable_overlay && !bg {
                emit_ov(OverlayHighlight {
                    x: (px1 + px2) / 2,
                    y: (py1 + py2) / 2,
                    w: (px2 - px1).abs().max(44),
                    h: (py2 - py1).abs().max(44),
                    label: if reason.is_empty() {
                        "Перетаскивание".into()
                    } else {
                        reason.chars().take(28).collect()
                    },
                    color: "#34d399".into(),
                    duration_ms: 950,
                });
            }
            if bg {
                with_desktop_context(on_hidden_desktop, || {
                    bg_mouse_drag(active_hwnd, px1, py1, px2, py2)
                })?;
            } else {
                let _ = restore_foreground_window(active_hwnd);
                let hid_hud = is_skydive_own_title(&window_title_at_point(px1, py1))
                    || is_skydive_own_title(&window_title_at_point(px2, py2));
                if hid_hud {
                    hide_hud();
                    std::thread::sleep(Duration::from_millis(45));
                }
                let res = mouse_drag_with_modifier(px1, py1, px2, py2, drag_mod);
                if hid_hud {
                    std::thread::sleep(Duration::from_millis(40));
                    show_hud();
                }
                res?;
            }
            recorded.push(WorkflowStep {
                action: "drag".into(),
                x: Some(nx2),
                y: Some(ny2),
                text: format!("{nx1},{ny1}->{nx2},{ny2}"),
                combo: String::new(),
                app: String::new(),
                url: String::new(),
                title: String::new(),
                delta: 0,
                reason: reason.into(),
                risky: false,
            });
            Ok((format!("drag({nx1},{ny1}->{nx2},{ny2})"), None))
        }
        "type_ru" | "type_text" => {
            if bg {
                let txt_owned = text.to_string();
                with_desktop_context(on_hidden_desktop, || {
                    bg_type_text_ex(active_hwnd, &txt_owned, on_hidden_desktop)
                })?;
            } else {
                let _ = restore_foreground_window(active_hwnd);
                std::thread::sleep(Duration::from_millis(35));
                type_russian_text(text)?;
            }
            recorded.push(WorkflowStep {
                action: "type_ru".into(),
                x: None,
                y: None,
                text: text.into(),
                combo: String::new(),
                app: String::new(),
                url: String::new(),
                title: String::new(),
                delta: 0,
                reason: reason.into(),
                risky: false,
            });
            Ok((
                format!("type_ru(«{}»)", text.chars().take(40).collect::<String>()),
                None,
            ))
        }
        "hotkey" => {
            if bg {
                let combo_owned = combo.to_string();
                with_desktop_context(on_hidden_desktop, || {
                    bg_send_hotkey_ex(active_hwnd, &combo_owned, on_hidden_desktop)
                })?;
            } else {
                let _ = restore_foreground_window(active_hwnd);
                std::thread::sleep(Duration::from_millis(35));
                send_hotkey_combo(combo)?;
            }
            recorded.push(WorkflowStep {
                action: "hotkey".into(),
                x: None,
                y: None,
                text: String::new(),
                combo: combo.into(),
                app: String::new(),
                url: String::new(),
                title: String::new(),
                delta: 0,
                reason: reason.into(),
                risky: false,
            });
            Ok((format!("hotkey({combo})"), None))
        }
        "scroll" => {
            let d = act.get("delta").and_then(|v| v.as_i64()).unwrap_or(-240) as i32;
            if bg {
                let sx = mon.left + mon.width / 2;
                let sy = mon.top + mon.height / 2;
                with_desktop_context(on_hidden_desktop, || bg_mouse_scroll(active_hwnd, sx, sy, d))?;
            } else {
                mouse_scroll(d)?;
            }
            Ok((format!("scroll({d})"), None))
        }
        other => Err(format!("Неизвестное действие агента: {other}")),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn execute_command_pipeline<FHide, FShow, FOverlay, FStage, FDelta>(
    cfg: &AppConfig,
    guard: &PrivacyGuard,
    cua: &CuaSidecarManager,
    stt: &LocalSttManager,
    command_text: Option<&str>,
    audio_wav_bytes: Option<&[u8]>,
    forced_mode: Option<&str>,
    chat_history: &[ChatTurn],
    awaiting_user_reply: bool,
    snapshot: Option<PreCaptureSnapshot>,
    external_hwnd: isize,
    external_title: &str,
    abort: Arc<AtomicBool>,
    mut hide_hud: FHide,
    mut show_hud: FShow,
    mut emit_overlay: FOverlay,
    mut on_stage: FStage,
    mut on_delta: FDelta,
) -> ExecutionReport
where
    FHide: FnMut(),
    FShow: FnMut(),
    FOverlay: FnMut(OverlayHighlight),
    FStage: FnMut(&str),
    FDelta: FnMut(&str),
{
    let total_t0 = Instant::now();
    let mut stt_ms = 0u64;
    let mut from_voice = false;

    // 0. Local warm whisper.cpp Russian STT (~600ms, 0 tokens, 100% offline 152-FZ!)
    let effective_text: String = if let Some(wav) = audio_wav_bytes {
        from_voice = true;
        on_stage("🎙 Распознаю речь локально (0 токенов)…");
        match stt.transcribe_wav_ru(wav) {
            Ok((tr, ms)) => {
                stt_ms = ms;
                tr
            }
            Err(e) => {
                return error_report(e, total_t0, 0, 0, external_title);
            }
        }
    } else {
        command_text.unwrap_or("").trim().to_string()
    };

    if effective_text.is_empty() {
        return error_report("Пустая команда.".into(), total_t0, stt_ms, 0, external_title);
    }

    // Tier 0 (<15ms, 0 tokens): ONLY when NOT replying to an active AI question!
    if forced_mode.is_none() && !awaiting_user_reply {
        if let Some(mut rep) =
            try_tier0_local_command(&effective_text, external_hwnd, cfg.background_mode)
        {
            if rep.active_window.is_empty() {
                rep.active_window = external_title.to_string();
            }
            if from_voice {
                rep.tier = "voice_local_0tok".into();
                rep.capture_ms = stt_ms;
                rep.total_ms = total_t0.elapsed().as_millis() as u64;
                rep.trace
                    .insert(0, format!("whisper_local({stt_ms}ms): {effective_text}"));
            }
            return rep;
        }
    }

    // First-Principles Speculative Target Pre-Focus (t=0, ~45ms):
    // If the user explicitly named an ALREADY-OPEN safe window (e.g., Telegram, Notepad, Excel, Chrome),
    // bind & scan ITS live COM UIA tree right before Stage 1 so Stage 1 can execute in ONE 1.8s DeepSeek call!
    // In `background_mode`, bind the HWND silently WITHOUT stealing foreground focus!
    let mut target_hwnd = external_hwnd;
    let mut target_title = external_title.to_string();
    let mut target_prefocused = false;
    let mut target_on_hidden_desktop = cfg.background_mode && is_window_on_hidden_desktop(target_hwnd);
    if !awaiting_user_reply {
        // Strict Background Isolation Invariant: in background_mode, ONLY auto-match windows
        // running on isolated WinSta0\SkydiveBg — NEVER grab the user's real VS Code/Chrome on WinSta0\Default!
        if let Some((matched_win, is_hidden)) = if cfg.background_mode {
            with_desktop_context(true, || find_matching_open_window(&effective_text))
                .map(|w| (w, true))
        } else {
            find_matching_open_window(&effective_text).map(|w| (w, false))
        } {
            if matched_win.hwnd != 0
                && !is_skydive_own_title(&matched_win.title)
                && guard.can_capture(&matched_win.title).allowed
            {
                let bound = if cfg.background_mode {
                    on_stage(&format!("⚡ Фоновая привязка к {}…", matched_win.exe_name));
                    true
                } else {
                    on_stage(&format!("⚡ Переключаюсь на {}…", matched_win.exe_name));
                    if restore_foreground_window(matched_win.hwnd) {
                        std::thread::sleep(Duration::from_millis(55));
                        true
                    } else {
                        false
                    }
                };
                if bound {
                    target_hwnd = matched_win.hwnd;
                    target_on_hidden_desktop = is_hidden;
                    target_title = if matched_win.exe_name.is_empty() {
                        matched_win.title
                    } else {
                        format!("{} [{}]", matched_win.title, matched_win.exe_name)
                    };
                    target_prefocused = true;
                }
            }
        }
    }

    // Reuse speculative pre-capture if fresh (and we didn't just switch target window), otherwise scan COM UIA (~30ms)
    // In background_mode with target_hwnd == 0, NEVER scan WinSta0\Default's foreground window!
    on_stage("⚡ Сканирую Windows UIA…");
    let snap = if cfg.background_mode && target_hwnd == 0 {
        PreCaptureSnapshot {
            captured_at: Instant::now(),
            hwnd: 0,
            window_title: String::new(),
            uia_elements: Vec::new(),
            uia_ms: 0,
            screen: None,
            excel_summary: None,
        }
    } else {
        match snapshot {
            Some(s) if s.is_fresh() && !target_prefocused && !target_on_hidden_desktop => s,
            _ => {
                let t_title_ref = target_title.clone();
                let bg_mode = cfg.background_mode;
                with_desktop_context(target_on_hidden_desktop, || {
                    capture_speculative_snapshot(
                        target_hwnd,
                        &t_title_ref,
                        guard,
                        false,
                        bg_mode || target_on_hidden_desktop,
                    )
                })
            }
        }
    };
    let capture_ms = stt_ms + snap.uia_ms + snap.screen.as_ref().map(|s| s.capture_ms).unwrap_or(0);

    // Tier 0.5 (<90ms, 0 tokens): Direct local COM UIA button/tab/menu match (skip if replying to AI!)
    if forced_mode.is_none() && !awaiting_user_reply {
        if let Some(mut rep) = try_tier05_local_uia_action(
            cfg,
            cua,
            &effective_text,
            &snap,
            guard,
            &mut emit_overlay,
            &mut hide_hud,
            &mut show_hud,
        ) {
            if from_voice {
                rep.capture_ms += stt_ms;
                rep.total_ms = total_t0.elapsed().as_millis() as u64;
                rep.trace
                    .insert(0, format!("whisper_local({stt_ms}ms): {effective_text}"));
            }
            return rep;
        }
    }

    if !cfg.has_credentials() {
        return ExecutionReport {
            ok: false,
            tier: "setup_required".into(),
            transcript: effective_text,
            reply_ru: "Для автономных задач подключите Modelseed в 1 клик (200+ кр. бесплатно без VPN, пополнение по СБП / USDT), Свой API или локальный Ollama.\n\nБез ключа прямо сейчас работают: 0 ₽ офлайн-диктовка в любое окно (Alt+Shift+Space), 5/6 локальных инструментов MCP-сервера и быстрые локальные команды («открой калькулятор», «нажми Файл»)!".into(),
            needs_user_reply: false,
            capture_ms,
            ttft_ms: 0,
            llm_ms: 0,
            exec_ms: 0,
            total_ms: total_t0.elapsed().as_millis() as u64,
            active_window: external_title.to_string(),
            steps_count: 0,
            recorded_steps: Vec::new(),
            artifacts: Vec::new(),
            trace: Vec::new(),
        };
    }

    // Build compact desktop context + REAL multi-turn conversation messages!
    let mut ctx_parts = Vec::new();
    if !snap.window_title.is_empty() {
        ctx_parts.push(format!("Активное окно Windows: «{}»", snap.window_title));
    }
    let open_wins: Vec<String> = if cfg.background_mode {
        // Strict Background Isolation: ONLY expose windows on WinSta0\SkydiveBg so the LLM never
        // touches the user's real VS Code / Chrome / active windows on WinSta0\Default!
        with_desktop_context(true, || list_visible_windows(8))
            .into_iter()
            .filter(|w| !is_skydive_own_title(&w.title))
            .map(|w| {
                if w.exe_name.is_empty() {
                    format!("[Bg] {}", w.title)
                } else {
                    format!("[Bg:{}] {}", w.exe_name, w.title)
                }
            })
            .collect()
    } else {
        list_visible_windows(8)
            .into_iter()
            .filter(|w| !is_skydive_own_title(&w.title))
            .map(|w| {
                if w.exe_name.is_empty() {
                    w.title
                } else {
                    format!("[{}] {}", w.exe_name, w.title)
                }
            })
            .collect()
    };
    if !open_wins.is_empty() {
        ctx_parts.push(format!("Открытые окна: {}", open_wins.join(" | ")));
    }
    let uia_prompt = format_uia_tree_prompt(&snap.uia_elements, 64);
    if !uia_prompt.is_empty() {
        ctx_parts.push(uia_prompt);
    }
    if let Some(ref xl) = snap.excel_summary {
        ctx_parts.push(format!("Открытая таблица Excel (COM):\n{xl}"));
    }
    let context_block = ctx_parts.join("\n\n");

    // Zero-LLM Direct Screen Pre-Router (<0.1ms): bypasses Stage-1 DeepSeek (~1.7s) for unambiguous
    // screen-read / guide / post-Tier0.5 single-click commands so Vision answers in ONE single hop!
    let direct_screen_mode = if forced_mode.is_none() {
        detect_direct_screen_mode(&effective_text, &snap, awaiting_user_reply)
    } else {
        None
    };

    let llm_t0 = Instant::now();
    let mut stage1_ttft_ms: u64 = 0;
    let transcript = effective_text.clone();
    let mut plan = if let Some(forced) = forced_mode.or(direct_screen_mode) {
        on_stage(&format!(
            "👁 Прямой Vision ({})…",
            cfg.active_vision_model()
        ));
        serde_json::json!({
            "mode": forced,
            "goal": effective_text,
            "question": effective_text,
            "reply_ru": ""
        })
    } else {
        on_stage(&format!(
            "🧠 {} (UIA {} мс)…",
            cfg.active_fast_model(),
            snap.uia_ms
        ));
        let mut msg_list: Vec<serde_json::Value> = vec![serde_json::json!({
            "role": "system",
            "content": STAGE1_BRAIN_PROMPT
        })];
        // Include up to 10 recent dialogue turns so the AI naturally remembers previous questions & drafts!
        let keep_from = chat_history.len().saturating_sub(10);
        for turn in &chat_history[keep_from..] {
            msg_list.push(serde_json::json!({
                "role": turn.role,
                "content": turn.content
            }));
        }
        let user_msg = if context_block.is_empty() {
            effective_text.clone()
        } else {
            format!("{effective_text}\n\n[Текущий контекст Windows]\n{context_block}")
        };
        msg_list.push(serde_json::json!({
            "role": "user",
            "content": user_msg
        }));

        match post_openai_chat_streaming(
            cfg,
            cfg.active_fast_model(),
            serde_json::Value::Array(msg_list.clone()),
            true,
            2600,
            true,
            &abort,
            &mut on_delta,
        )
        .and_then(|(raw, ttft)| {
            stage1_ttft_ms = ttft;
            extract_json(&raw)
        }) {
            Ok(p) => p,
            Err(first_err) if !is_quota_error_msg(&first_err) && !abort.load(Ordering::Relaxed) => {
                // Resilient Stage-1 recovery: retry once non-streaming on SSE drop / malformed JSON;
                // if still transient, gracefully enter verified System-2 agent loop instead of dying at Step 0!
                std::thread::sleep(Duration::from_millis(600));
                match post_openai_chat_streaming_ex(
                    cfg,
                    cfg.active_fast_model(),
                    serde_json::Value::Array(msg_list),
                    true,
                    2600,
                    false,
                    false,
                    &abort,
                    |_| {},
                )
                .and_then(|(raw, ttft)| {
                    stage1_ttft_ms = ttft;
                    extract_json(&raw)
                }) {
                    Ok(p) => p,
                    Err(e2) if is_quota_error_msg(&e2) || abort.load(Ordering::Relaxed) => {
                        return error_report(
                            e2,
                            total_t0,
                            capture_ms,
                            llm_t0.elapsed().as_millis() as u64,
                            &snap.window_title,
                        );
                    }
                    Err(_) => serde_json::json!({
                        "mode": "agent",
                        "deep_think": true,
                        "goal": effective_text,
                        "exec_mode": "single",
                        "first_actions": [],
                        "reply_ru": ""
                    }),
                }
            }
            Err(e) => {
                return error_report(
                    e,
                    total_t0,
                    capture_ms,
                    llm_t0.elapsed().as_millis() as u64,
                    &snap.window_title,
                );
            }
        }
    };

    if abort.load(Ordering::Relaxed) {
        return error_report(
            "Остановлено пользователем.".into(),
            total_t0,
            capture_ms,
            llm_t0.elapsed().as_millis() as u64,
            &snap.window_title,
        );
    }

    if let Some(forced) = forced_mode {
        plan["mode"] = serde_json::json!(forced);
    }
    let mode = plan
        .get("mode")
        .and_then(|v| v.as_str())
        .unwrap_or("chat")
        .to_ascii_lowercase();
    let reply_hint = plan
        .get("reply_ru")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    if mode == "infeasible" {
        let llm_ms = llm_t0.elapsed().as_millis() as u64;
        return ExecutionReport {
            ok: true,
            tier: "infeasible".into(),
            transcript,
            reply_ru: if reply_hint.is_empty() {
                "Задача технически невыполнима штатными средствами указанного приложения.".into()
            } else {
                reply_hint
            },
            needs_user_reply: false,
            capture_ms,
            ttft_ms: stage1_ttft_ms,
            llm_ms,
            exec_ms: 0,
            total_ms: total_t0.elapsed().as_millis() as u64,
            active_window: snap.window_title,
            steps_count: 0,
            recorded_steps: Vec::new(),
            artifacts: Vec::new(),
            trace: vec!["brain: infeasible".into()],
        };
    }

    // ==================== CONVERSATIONAL MODES: ASK_USER & CHAT ====================
    if mode == "ask_user" {
        let llm_ms = llm_t0.elapsed().as_millis() as u64;
        return ExecutionReport {
            ok: true,
            tier: "ask_user".into(),
            transcript,
            reply_ru: if reply_hint.is_empty() {
                "Уточните, пожалуйста, детали — и я сразу выполню задачу.".into()
            } else {
                reply_hint
            },
            needs_user_reply: true,
            capture_ms,
            ttft_ms: stage1_ttft_ms,
            llm_ms,
            exec_ms: 0,
            total_ms: total_t0.elapsed().as_millis() as u64,
            active_window: snap.window_title,
            steps_count: 0,
            recorded_steps: Vec::new(),
            artifacts: Vec::new(),
            trace: vec!["brain: ask_user".into()],
        };
    }

    if mode == "chat" {
        let llm_ms = llm_t0.elapsed().as_millis() as u64;
        let final_reply = if reply_hint.is_empty() {
            "Готово! Чем ещё помочь?".into()
        } else {
            reply_hint
        };
        let asks_followup = final_reply
            .lines()
            .last()
            .map(|l| l.contains('?'))
            .unwrap_or(false);
        return ExecutionReport {
            ok: true,
            tier: if asks_followup { "ask_user".into() } else { "chat".into() },
            transcript,
            reply_ru: final_reply,
            needs_user_reply: asks_followup,
            capture_ms,
            ttft_ms: stage1_ttft_ms,
            llm_ms,
            exec_ms: 0,
            total_ms: total_t0.elapsed().as_millis() as u64,
            active_window: snap.window_title,
            steps_count: 0,
            recorded_steps: Vec::new(),
            artifacts: Vec::new(),
            trace: vec![if asks_followup { "brain: chat_followup".into() } else { "brain: chat".into() }],
        };
    }

    // ==================== WORD DOCUMENT ENGINE (.docx + A4 Print Preview) ====================
    if mode == "create_document" {
        let llm_ms = llm_t0.elapsed().as_millis() as u64;
        on_stage("📄 Собираю документ Word (.docx)…");
        let exec_t0 = Instant::now();
        let spec_val = plan
            .get("document")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let mut spec: DocumentSpec = match serde_json::from_value(spec_val) {
            Ok(s) => s,
            Err(e) => {
                return error_report(
                    format!("Не удалось разобрать структуру документа Word: {e}"),
                    total_t0,
                    capture_ms,
                    llm_ms,
                    &snap.window_title,
                );
            }
        };
        if cfg.background_mode {
            spec.open_after = false;
        }
        match generate_word_document(&spec) {
            Ok(gen) => {
                let exec_ms = exec_t0.elapsed().as_millis() as u64;
                return ExecutionReport {
                    ok: true,
                    tier: "word_docx_engine".into(),
                    transcript,
                    reply_ru: gen.summary_ru,
                    needs_user_reply: false,
                    capture_ms,
                    ttft_ms: stage1_ttft_ms,
                    llm_ms,
                    exec_ms,
                    total_ms: total_t0.elapsed().as_millis() as u64,
                    active_window: snap.window_title,
                    steps_count: 1,
                    recorded_steps: Vec::new(),
                    artifacts: vec![gen.docx_path.clone(), gen.html_path.clone()],
                    trace: vec![
                        format!("brain: create_document ({} sections)", gen.sections_count),
                        format!("docx: {}", gen.docx_path),
                    ],
                };
            }
            Err(e) => {
                return error_report(e, total_t0, capture_ms, llm_ms, &snap.window_title);
            }
        }
    }

    // ==================== REPORT ENGINE (.xlsx + Interactive HTML Dashboard) ====================
    if mode == "create_report" {
        let llm_ms = llm_t0.elapsed().as_millis() as u64;
        on_stage("📊 Собираю Excel (.xlsx) и дашборд…");
        let exec_t0 = Instant::now();
        let spec_val = plan.get("report").cloned().unwrap_or(serde_json::Value::Null);
        let mut spec: ReportSpec = match serde_json::from_value(spec_val) {
            Ok(s) => s,
            Err(e) => {
                return error_report(
                    format!("Не удалось разобрать структуру отчёта: {e}"),
                    total_t0,
                    capture_ms,
                    llm_ms,
                    &snap.window_title,
                );
            }
        };
        if cfg.background_mode {
            spec.open_after = false;
        }
        match generate_executive_report(&spec) {
            Ok(gen) => {
                let exec_ms = exec_t0.elapsed().as_millis() as u64;
                return ExecutionReport {
                    ok: true,
                    tier: "report_engine".into(),
                    transcript,
                    reply_ru: gen.summary_ru,
                    needs_user_reply: false,
                    capture_ms,
                    ttft_ms: stage1_ttft_ms,
                    llm_ms,
                    exec_ms,
                    total_ms: total_t0.elapsed().as_millis() as u64,
                    active_window: snap.window_title,
                    steps_count: 1,
                    recorded_steps: Vec::new(),
                    artifacts: vec![gen.xlsx_path.clone(), gen.html_path.clone()],
                    trace: vec![
                        format!("brain: create_report ({}x{})", gen.rows_count, gen.cols_count),
                        format!("xlsx: {}", gen.xlsx_path),
                        format!("html: {}", gen.html_path),
                    ],
                };
            }
            Err(e) => {
                return error_report(e, total_t0, capture_ms, llm_ms, &snap.window_title);
            }
        }
    }

    // ==================== UNIFIED AUTONOMOUS AGENT LOOP ====================
    // Structural safety invariant: NEVER run unverified blind `uia_fast` on browsers, office/editor/IDE/
    // system apps, or hotkey/right-click actions (which open context menus or mutate documents without
    // verification) — auto-promote directly into the verified multi-step `agent` loop!
    let promote_uia_fast_to_agent = mode == "uia_fast" && {
        let title_low = snap.window_title.to_ascii_lowercase();
        let is_complex_app_win = title_low.contains("chrome")
            || title_low.contains("edge")
            || title_low.contains("firefox")
            || title_low.contains("brave")
            || title_low.contains("opera")
            || title_low.contains("libreoffice")
            || title_low.contains("calc")
            || title_low.contains("writer")
            || title_low.contains("excel")
            || title_low.contains("word")
            || title_low.contains("visual studio")
            || title_low.contains("notepad")
            || title_low.contains("paint")
            || title_low.contains("clock")
            || title_low.contains("vlc")
            || title_low.contains("settings")
            || title_low.contains("параметры");
        let has_unverified_trigger = plan
            .get("actions")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter().any(|a| {
                    matches!(
                        a.get("action").and_then(|v| v.as_str()).unwrap_or(""),
                        "hotkey" | "right_click"
                    )
                })
            })
            .unwrap_or(false);
        is_complex_app_win || has_unverified_trigger
    };
    if mode == "agent" || promote_uia_fast_to_agent {
        let goal = plan
            .get("goal")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&transcript)
            .to_string();
        let mut initial_actions = if promote_uia_fast_to_agent {
            // Never blindly replay promoted `uia_fast` hotkeys/clicks before Step-1 observes
            // (prevents double-firing non-idempotent shortcuts like Ctrl+Shift+T!).
            Vec::new()
        } else {
            plan.get("first_actions")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default()
        };
        // Universal Observe-Before-Mutate Invariant (app-agnostic!):
        // Never allow Stage-1 fast routing to blindly mutate existing Windows Registry keys,
        // JSON configuration files, or non-idempotent browser hotkeys before Step-1 observes!
        let fg_low = snap.window_title.to_ascii_lowercase();
        let fg_is_browser = fg_low.contains("chrome")
            || fg_low.contains("edge")
            || fg_low.contains("firefox")
            || fg_low.contains("brave")
            || fg_low.contains("opera");
        initial_actions.retain(|a| {
            let act_k = a.get("action").and_then(|v| v.as_str()).unwrap_or("");
            if matches!(act_k, "patch_json_file" | "reg_set") {
                return false;
            }
            if fg_is_browser && act_k == "hotkey" {
                return false;
            }
            true
        });
        let deep_think = plan
            .get("deep_think")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        // Never let Stage 1 short-circuit an agent task with a lone `done`
        // before `run_autonomous_agent_loop` (full Batch Tool + OCR + Multi-Frame Vision) even runs!
        if initial_actions.len() == 1
            && initial_actions[0]
                .get("action")
                .and_then(|v| v.as_str())
                == Some("done")
        {
            initial_actions.clear();
        }
        let initial_exec_mode = plan
            .get("exec_mode")
            .and_then(|v| v.as_str())
            .unwrap_or(if initial_actions.len() <= 1 {
                "single"
            } else {
                "sequential"
            })
            .to_string();
        return run_autonomous_agent_loop(
            cfg,
            guard,
            cua,
            &goal,
            &transcript,
            chat_history,
            initial_actions,
            &initial_exec_mode,
            deep_think,
            snap.hwnd,
            &snap.window_title,
            total_t0,
            capture_ms,
            stage1_ttft_ms,
            llm_t0.elapsed().as_millis() as u64,
            abort,
            &mut hide_hud,
            &mut show_hud,
            &mut emit_overlay,
            &mut on_stage,
        );
    }

    // ==================== FAST SINGLE OS TOOL ====================
    if mode == "fast" {
        let llm_ms = llm_t0.elapsed().as_millis() as u64;
        let exec_t0 = Instant::now();
        let tool = plan.get("tool").and_then(|v| v.as_str()).unwrap_or("");
        let args = plan.get("args").cloned().unwrap_or(serde_json::json!({}));
        match execute_fast_tool(tool, &args, snap.hwnd, cfg.background_mode) {
            Ok((m, st)) => {
                let exec_ms = exec_t0.elapsed().as_millis() as u64;
                return ExecutionReport {
                    ok: true,
                    tier: if from_voice {
                        "voice_stage1".into()
                    } else {
                        "fast_stage1".into()
                    },
                    transcript,
                    reply_ru: if reply_hint.is_empty() { m } else { reply_hint },
                    needs_user_reply: false,
                    capture_ms,
                    ttft_ms: stage1_ttft_ms,
                    llm_ms,
                    exec_ms,
                    total_ms: total_t0.elapsed().as_millis() as u64,
                    active_window: snap.window_title,
                    steps_count: 1,
                    recorded_steps: st.into_iter().collect(),
                    artifacts: Vec::new(),
                    trace: vec![format!("brain: fast({tool})")],
                };
            }
            Err(fast_err) => {
                // First-Principles Self-Healing Escalation: if a 1-shot fast tool cannot complete
                // (e.g. non-HTTP URI scheme or background-mode UWP restriction), escalate seamlessly
                // to the autonomous agent loop so direct OS/Registry/API tools can solve the task!
                let escalated_goal = format!(
                    "{transcript} [Быстрый запуск fast({tool}) не применим: {fast_err}. Реши задачу напрямую через доступные системные/файловые/реестровые инструменты.]"
                );
                return run_autonomous_agent_loop(
                    cfg,
                    guard,
                    cua,
                    &escalated_goal,
                    &transcript,
                    chat_history,
                    Vec::new(),
                    "single",
                    true,
                    snap.hwnd,
                    &snap.window_title,
                    total_t0,
                    capture_ms,
                    stage1_ttft_ms,
                    llm_ms,
                    abort,
                    &mut hide_hud,
                    &mut show_hud,
                    &mut emit_overlay,
                    &mut on_stage,
                );
            }
        }
    }

    // ==================== EXCEL COM TURBO ====================
    if mode == "excel_turbo" {
        let llm_ms = llm_t0.elapsed().as_millis() as u64;
        let exec_t0 = Instant::now();
        let ops: Vec<ExcelOp> = plan
            .get("ops")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        let res = execute_excel_turbo(&ops);
        let exec_ms = exec_t0.elapsed().as_millis() as u64;
        let (ok, msg) = match res {
            Ok(summary) => (
                true,
                if reply_hint.is_empty() {
                    format!("📊 Excel Turbo: {summary}")
                } else {
                    format!("📊 {reply_hint} ({summary})")
                },
            ),
            Err(e) => (false, format!("Excel COM: {e}")),
        };
        return ExecutionReport {
            ok,
            tier: "excel_turbo".into(),
            transcript,
            reply_ru: msg,
            needs_user_reply: false,
            capture_ms,
            ttft_ms: stage1_ttft_ms,
            llm_ms,
            exec_ms,
            total_ms: total_t0.elapsed().as_millis() as u64,
            active_window: snap.window_title,
            steps_count: ops.len(),
            recorded_steps: Vec::new(),
            artifacts: Vec::new(),
            trace: vec![format!("excel_turbo: {} ops", ops.len())],
        };
    }

    // ==================== COM UIA FAST-CLICK (0 SCREENSHOTS) ====================
    // Structural invariant: NEVER allow `uia_fast` to prematurely finish a command that asks to READ
    // screen/chat messages when no readable OCR text was in UIA — escalate to `ask_screen` after actions!
    let mut escalate_uia_fast_to_ask_screen = false;
    if mode == "uia_fast" {
        let llm_ms = llm_t0.elapsed().as_millis() as u64;
        let exec_t0 = Instant::now();
        let verdict = guard.can_capture(&snap.window_title);
        if !verdict.allowed {
            return ExecutionReport {
                ok: false,
                tier: "privacy_blocked".into(),
                transcript,
                reply_ru: verdict.reason_ru,
                needs_user_reply: false,
                capture_ms,
                ttft_ms: stage1_ttft_ms,
                llm_ms,
                exec_ms: 0,
                total_ms: total_t0.elapsed().as_millis() as u64,
                active_window: snap.window_title,
                steps_count: 0,
                recorded_steps: Vec::new(),
                artifacts: Vec::new(),
                trace: vec!["privacy_blocked".into()],
            };
        }
        let actions = plan
            .get("actions")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mon = get_monitor_for_window(snap.hwnd);
        let use_cua_bg = !cfg.background_mode
            && (cfg.backend == "cua" || cfg.backend == "auto")
            && cua.status().available;
        let mut recorded = Vec::new();
        let mut artifacts = Vec::new();
        let mut executed_cnt = 0usize;
        for act in &actions {
            if abort.load(Ordering::Relaxed) {
                break;
            }
            if execute_desktop_action(
                cfg,
                guard,
                cua,
                act,
                &snap.uia_elements,
                &mon,
                snap.hwnd,
                &snap.window_title,
                use_cua_bg,
                target_on_hidden_desktop,
                &mut emit_overlay,
                &mut hide_hud,
                &mut show_hud,
                &mut recorded,
                &mut artifacts,
                None,
            )
            .is_ok()
            {
                executed_cnt += 1;
            }
            std::thread::sleep(Duration::from_millis(45));
        }
        let exec_ms = exec_t0.elapsed().as_millis() as u64;
        if command_needs_screen_reading(&effective_text)
            && !snap.uia_elements.iter().any(|n| n.role == "ocr_text")
        {
            std::thread::sleep(Duration::from_millis(260));
            escalate_uia_fast_to_ask_screen = true;
        } else {
            return ExecutionReport {
                ok: executed_cnt > 0,
                tier: if from_voice {
                    "voice_uia".into()
                } else {
                    "uia_fast".into()
                },
                transcript,
                reply_ru: if reply_hint.is_empty() {
                    format!("Выполнено по Windows UIA ({executed_cnt} действий · без скриншота).")
                } else {
                    reply_hint
                },
                needs_user_reply: false,
                capture_ms,
                ttft_ms: stage1_ttft_ms,
                llm_ms,
                exec_ms,
                total_ms: total_t0.elapsed().as_millis() as u64,
                active_window: snap.window_title,
                steps_count: executed_cnt,
                recorded_steps: recorded,
                artifacts,
                trace: vec![format!("uia_fast: {executed_cnt} actions")],
            };
        }
    }

    // ==================== ZERO-FLICKER VISION / GUIDE / ASK_SCREEN ====================
    let verdict = guard.can_capture(&snap.window_title);
    if !verdict.allowed {
        return ExecutionReport {
            ok: false,
            tier: "privacy_blocked".into(),
            transcript,
            reply_ru: verdict.reason_ru,
            needs_user_reply: false,
            capture_ms,
            ttft_ms: stage1_ttft_ms,
            llm_ms: llm_t0.elapsed().as_millis() as u64,
            exec_ms: 0,
            total_ms: total_t0.elapsed().as_millis() as u64,
            active_window: snap.window_title,
            steps_count: 0,
            recorded_steps: Vec::new(),
            artifacts: Vec::new(),
            trace: vec!["privacy_blocked".into()],
        };
    }

    let mut snap_uia = snap.uia_elements;
    let mut extra_ocr_ms: u64 = 0;

    if mode == "ask_screen" || escalate_uia_fast_to_ask_screen {
        let q = if !transcript.trim().is_empty() {
            transcript.as_str()
        } else {
            plan.get("question")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Объясни, что на экране.")
        };
        // Always run 1:1 native offline OCR when reading text/messages/chats OR when UIA lacks body content!
        // Never let sidebar UIA buttons (e.g. Telegram chat list, Chrome tabs) suppress 1:1 Cyrillic OCR!
        let needs_exact_text = asks_exact_text_reading(q);
        if needs_exact_text || uia_lacks_readable_body(&snap_uia) {
            let mon = get_monitor_for_window(snap.hwnd);
            if let Some((_added, ocr_ms)) = augment_uia_with_local_ocr(
                snap.hwnd,
                &mut snap_uia,
                &mon,
                160,
                true,
                cfg.background_mode,
            ) {
                extra_ocr_ms += ocr_ms;
            }
        }
        // Always pass clean unannotated pixels (no green SoM boxes obscuring text) for screen reading!
        let screen = match snap.screen {
            Some(s) if s.som_count == 0 && !escalate_uia_fast_to_ask_screen => s,
            _ => match capture_clean_screen(
                snap.hwnd,
                &[],
                cfg.background_mode,
                &mut hide_hud,
                &mut show_hud,
            ) {
                Ok(s) => s,
                Err(e) => {
                    return error_report(
                        e,
                        total_t0,
                        capture_ms + extra_ocr_ms,
                        llm_t0.elapsed().as_millis() as u64,
                        &snap.window_title,
                    );
                }
            },
        };
        let total_cap_ms = capture_ms + extra_ocr_ms + screen.capture_ms;
        let ocr_count = snap_uia.iter().filter(|n| n.role == "ocr_text").count();
        let ocr_digest = format_ocr_lines_for_vision(&snap_uia, 88);
        // Zero-Accuracy-Loss Adaptive Detail Rule:
        // - If window is tightly cropped AND (1:1 native OCR captured >=6 sharp text lines OR query is visual/overview) -> detail="low" (~216 tok, -690ms TTFT, 85% cheaper!)
        // - If query needs exact small-text reading AND OCR wasn't available (<6 lines), OR uncropped fullscreen -> detail="high"!
        let detail = if screen.window_scoped
            && (ocr_count >= 6 || (!needs_exact_text && !needs_high_detail_target(q)))
        {
            "low"
        } else {
            "high"
        };
        let user_prompt = if ocr_digest.is_empty() {
            format!("Запрос: {q}\nАктивное окно: «{}»", snap.window_title)
        } else {
            format!(
                "Запрос: {q}\nАктивное окно: «{}»\n\n{ocr_digest}",
                snap.window_title
            )
        };
        on_stage(&format!(
            "👁 Читаю экран ({} · {detail})…",
            cfg.active_vision_model()
        ));
        let (raw, vision_ttft) = match post_vision_model_ex(
            cfg,
            VISION_ASK_PROMPT,
            &user_prompt,
            &screen.jpeg_b64,
            VisionCallOptions {
                detail,
                max_tokens: 220,
                json_mode: false,
                stream: true,
            },
            &abort,
            &mut on_delta,
        ) {
            Ok(r) => r,
            Err(e) => {
                return error_report(
                    e,
                    total_t0,
                    total_cap_ms,
                    llm_t0.elapsed().as_millis() as u64,
                    &snap.window_title,
                )
            }
        };
        let answer = extract_json(&raw)
            .ok()
            .and_then(|v| v.get("answer_ru").and_then(|a| a.as_str()).map(|s| s.to_string()))
            .unwrap_or_else(|| raw.trim().to_string());
        let asks_followup = answer
            .lines()
            .last()
            .map(|l| l.contains('?'))
            .unwrap_or(false)
            || transcript.to_lowercase().contains("не отправляй")
            || transcript.to_lowercase().contains("предложи");
        let direct_tag = if direct_screen_mode.is_some() {
            "direct_0hop"
        } else {
            "stage2"
        };
        return ExecutionReport {
            ok: true,
            tier: "ask_screen".into(),
            transcript,
            reply_ru: answer,
            needs_user_reply: asks_followup,
            capture_ms: total_cap_ms,
            ttft_ms: if vision_ttft > 0 {
                vision_ttft
            } else {
                stage1_ttft_ms
            },
            llm_ms: llm_t0.elapsed().as_millis() as u64,
            exec_ms: 0,
            total_ms: total_t0.elapsed().as_millis() as u64,
            active_window: snap.window_title,
            steps_count: 1,
            recorded_steps: Vec::new(),
            artifacts: Vec::new(),
            trace: vec![format!(
                "ask_screen({direct_tag}, detail={detail}, ocr={ocr_count}, ttft={vision_ttft}ms)"
            )],
        };
    }

    let screen = if let Some(s) = snap.screen {
        s
    } else {
        match capture_clean_screen(
            snap.hwnd,
            &snap_uia,
            cfg.background_mode,
            &mut hide_hud,
            &mut show_hud,
        ) {
            Ok(s) => s,
            Err(e) => {
                return error_report(
                    e,
                    total_t0,
                    capture_ms,
                    llm_t0.elapsed().as_millis() as u64,
                    &snap.window_title,
                );
            }
        }
    };
    let total_cap_ms = capture_ms + screen.capture_ms;

    if mode == "guide" {
        let goal = plan
            .get("goal")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&transcript);
        let detail = if screen.window_scoped && !needs_high_detail_target(goal) {
            "low"
        } else {
            "high"
        };
        let user_prompt = format!(
            "Цель (только подсветить): {goal}\nОкно: «{}»\n{}",
            snap.window_title,
            format_uia_tree_prompt(&snap_uia, 20)
        );
        let (raw, vision_ttft) = match post_vision_model_ex(
            cfg,
            VISION_GUIDE_PROMPT,
            &user_prompt,
            &screen.jpeg_b64,
            VisionCallOptions {
                detail,
                max_tokens: 96,
                json_mode: true,
                stream: false,
            },
            &abort,
            |_| {},
        ) {
            Ok(r) => r,
            Err(e) => {
                return error_report(
                    e,
                    total_t0,
                    total_cap_ms,
                    llm_t0.elapsed().as_millis() as u64,
                    &snap.window_title,
                )
            }
        };
        let parsed = extract_json(&raw).unwrap_or_else(|_| serde_json::json!({}));
        let found = parsed
            .get("ok")
            .or_else(|| parsed.get("found"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let explanation = parsed
            .get("ru")
            .or_else(|| parsed.get("explanation_ru"))
            .and_then(|v| v.as_str())
            .unwrap_or("Элемент показан на экране.")
            .to_string();
        if found {
            let nx = parsed.get("x").and_then(json_coord_i32).unwrap_or(500);
            let ny = parsed.get("y").and_then(json_coord_i32).unwrap_or(500);
            let w = parsed
                .get("w")
                .or_else(|| parsed.get("width"))
                .and_then(json_coord_i32)
                .unwrap_or(140);
            let h = parsed
                .get("h")
                .or_else(|| parsed.get("height"))
                .and_then(json_coord_i32)
                .unwrap_or(48);
            let label = parsed
                .get("lbl")
                .or_else(|| parsed.get("label_ru"))
                .and_then(|v| v.as_str())
                .unwrap_or("Цель")
                .to_string();
            let (px, py) = normalized_to_pixel(nx, ny, &screen.monitor);
            if !cfg.background_mode {
                emit_overlay(OverlayHighlight {
                    x: px,
                    y: py,
                    w,
                    h,
                    label,
                    color: "#34d399".into(),
                    duration_ms: 4200,
                });
            }
        }
        return ExecutionReport {
            ok: found,
            tier: "guide".into(),
            transcript,
            reply_ru: format!("🎯 {explanation}"),
            needs_user_reply: false,
            capture_ms: total_cap_ms,
            ttft_ms: if vision_ttft > 0 {
                vision_ttft
            } else {
                stage1_ttft_ms
            },
            llm_ms: llm_t0.elapsed().as_millis() as u64,
            exec_ms: 0,
            total_ms: total_t0.elapsed().as_millis() as u64,
            active_window: snap.window_title,
            steps_count: usize::from(found),
            recorded_steps: Vec::new(),
            artifacts: Vec::new(),
            trace: vec![format!("guide(detail={detail})")],
        };
    }

    // Single-shot Vision action: Ultra-Compact Schema (~12-24 tok) + Adaptive detail="low"
    // with automatic <35ms Luma-Diff Closed-Loop Escalation to detail="high" if a low-detail click had no effect!
    let goal = plan
        .get("goal")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&transcript);
    let initial_detail = if screen.window_scoped && !needs_high_detail_target(goal) {
        "low"
    } else {
        "high"
    };
    let user_prompt = format!(
        "Цель: {goal}\nОкно: «{}»\n{}",
        snap.window_title,
        format_uia_tree_prompt(&snap_uia, 20)
    );
    let (raw, vision_ttft) = match post_vision_model_ex(
        cfg,
        VISION_CLICK_PROMPT,
        &user_prompt,
        &screen.jpeg_b64,
        VisionCallOptions {
            detail: initial_detail,
            max_tokens: 120,
            json_mode: true,
            stream: false,
        },
        &abort,
        |_| {},
    ) {
        Ok(r) => r,
        Err(e) => {
            return error_report(
                e,
                total_t0,
                total_cap_ms,
                llm_t0.elapsed().as_millis() as u64,
                &snap.window_title,
            )
        }
    };
    let parsed = match extract_json(&raw) {
        Ok(v) => v,
        Err(e) => {
            return error_report(
                e,
                total_t0,
                total_cap_ms,
                llm_t0.elapsed().as_millis() as u64,
                &snap.window_title,
            )
        }
    };
    let raw_actions = parsed
        .get("a")
        .or_else(|| parsed.get("actions"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_else(|| vec![parsed.clone()]);
    let actions: Vec<serde_json::Value> = raw_actions
        .iter()
        .map(normalize_vision_action)
        .collect();
    let use_cua_bg = !cfg.background_mode
        && (cfg.backend == "cua" || cfg.backend == "auto")
        && cua.status().available;
    let exec_t0 = Instant::now();
    let mut executed = 0usize;
    let mut recorded = Vec::new();
    let mut artifacts = Vec::new();
    let mut expected_cursor = get_cursor_pos();
    let mut trace_entries = vec![format!(
        "vision({}, detail={initial_detail}{})",
        if direct_screen_mode.is_some() {
            "direct_0hop"
        } else {
            "stage2"
        },
        if cfg.background_mode { ", bg" } else { "" }
    )];

    // Snapshot window luma before executing a detail="low" coordinate click for closed-loop auto-escalation!
    let single_coord_click = initial_detail == "low"
        && actions.len() == 1
        && matches!(
            actions[0].get("action").and_then(|v| v.as_str()).unwrap_or(""),
            "click" | "double_click" | "right_click"
        );
    let before_luma = if single_coord_click {
        capture_window_luma_thumb_ex(snap.hwnd, cfg.background_mode)
    } else {
        None
    };
    let (before_fg_h, before_fg_t) = get_foreground_window();
    let mut first_click_xy: Option<(i32, i32)> = None;

    for act in actions.iter().take(4) {
        if abort.load(Ordering::Relaxed) {
            break;
        }
        if !use_cua_bg && !cfg.background_mode {
            if let (Some((ex, ey)), Some((cx, cy))) = (expected_cursor, get_cursor_pos()) {
                let dist = (((cx - ex) as f64).hypot((cy - ey) as f64)) as i32;
                if dist > 85 && executed > 0 {
                    return ExecutionReport {
                        ok: true,
                        tier: "vision".into(),
                        transcript,
                        reply_ru: "✋ Вы перехватили мышь — агент уступил управление.".into(),
                        needs_user_reply: false,
                        capture_ms: total_cap_ms,
                        ttft_ms: if vision_ttft > 0 {
                            vision_ttft
                        } else {
                            stage1_ttft_ms
                        },
                        llm_ms: llm_t0.elapsed().as_millis() as u64,
                        exec_ms: exec_t0.elapsed().as_millis() as u64,
                        total_ms: total_t0.elapsed().as_millis() as u64,
                        active_window: snap.window_title,
                        steps_count: executed,
                        recorded_steps: recorded,
                        artifacts,
                        trace: vec!["vision: mouse_takeover".into()],
                    };
                }
            }
        }
        if first_click_xy.is_none() {
            if let (Some(x), Some(y)) = (
                act.get("x").and_then(json_coord_i32),
                act.get("y").and_then(json_coord_i32),
            ) {
                first_click_xy = Some((x, y));
            }
        }
        if let Ok((_, terminal)) = execute_desktop_action(
            cfg,
            guard,
            cua,
            act,
            &snap_uia,
            &screen.monitor,
            snap.hwnd,
            &snap.window_title,
            use_cua_bg,
            false,
            &mut emit_overlay,
            &mut hide_hud,
            &mut show_hud,
            &mut recorded,
            &mut artifacts,
            None,
        ) {
            executed += 1;
            expected_cursor = get_cursor_pos();
            if terminal.is_some() {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(60));
    }

    // Closed-Loop Coarse-to-Fine Protection: if a detail="low" coordinate click caused <0.25% visual delta
    // AND didn't switch window/title, automatically refine ONCE with detail="high" so accuracy never drops!
    if single_coord_click && executed == 1 && !abort.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(120));
        let window_changed = if cfg.background_mode {
            false
        } else {
            let (after_fg_h, after_fg_t) = get_foreground_window();
            after_fg_h != before_fg_h || after_fg_t != before_fg_t
        };
        let luma_changed = match (
            &before_luma,
            capture_window_luma_thumb_ex(snap.hwnd, cfg.background_mode),
        ) {
            (Some(b), Some(a)) => luma_diff_percent(b, &a) >= 0.25,
            _ => true,
        };
        if !window_changed && !luma_changed {
            if let Ok((hi_raw, _)) = post_vision_model_ex(
                cfg,
                VISION_CLICK_PROMPT,
                &user_prompt,
                &screen.jpeg_b64,
                VisionCallOptions {
                    detail: "high",
                    max_tokens: 120,
                    json_mode: true,
                    stream: false,
                },
                &abort,
                |_| {},
            ) {
                if let Ok(hi_parsed) = extract_json(&hi_raw) {
                    let hi_act = hi_parsed
                        .get("a")
                        .or_else(|| hi_parsed.get("actions"))
                        .and_then(|v| v.as_array())
                        .and_then(|arr| arr.first())
                        .unwrap_or(&hi_parsed);
                    let hi_norm = normalize_vision_action(hi_act);
                    let shifted = match (
                        first_click_xy,
                        hi_norm.get("x").and_then(json_coord_i32),
                        hi_norm.get("y").and_then(json_coord_i32),
                    ) {
                        (Some((ox, oy)), Some(nx), Some(ny)) => {
                            (ox - nx).abs() > 10 || (oy - ny).abs() > 10
                        }
                        _ => hi_norm.get("element_id").is_some(),
                    };
                    if shifted
                        && execute_desktop_action(
                            cfg,
                            guard,
                            cua,
                            &hi_norm,
                            &snap_uia,
                            &screen.monitor,
                            snap.hwnd,
                            &snap.window_title,
                            use_cua_bg,
                            false,
                            &mut emit_overlay,
                            &mut hide_hud,
                            &mut show_hud,
                            &mut recorded,
                            &mut artifacts,
                            None,
                        )
                        .is_ok()
                    {
                        executed += 1;
                        trace_entries.push("vision: low->high_refined".into());
                    }
                }
            }
        }
    }

    let llm_ms = llm_t0.elapsed().as_millis() as u64;
    let final_reply = parsed
        .get("reply_ru")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            if let Some((nx, ny)) = first_click_xy {
                format!("Выполнено Vision · нажал цель ({nx}, {ny}).")
            } else {
                format!("Выполнено Vision ({executed} действий).")
            }
        });

    ExecutionReport {
        ok: true,
        tier: if use_cua_bg {
            "vision_cua".into()
        } else {
            "vision".into()
        },
        transcript,
        reply_ru: final_reply,
        needs_user_reply: false,
        capture_ms: total_cap_ms,
        ttft_ms: if vision_ttft > 0 {
            vision_ttft
        } else {
            stage1_ttft_ms
        },
        llm_ms,
        exec_ms: exec_t0.elapsed().as_millis() as u64,
        total_ms: total_t0.elapsed().as_millis() as u64,
        active_window: snap.window_title,
        steps_count: executed,
        recorded_steps: recorded,
        artifacts,
        trace: trace_entries,
    }
}

/// Executes a batch of parallel-safe actions concurrently across threads via `std::thread::scope`,
/// returning results in deterministic index order `0..N` (latency = max(t_i) instead of sum(t_i)!).
#[allow(clippy::too_many_arguments)]
fn execute_parallel_batch(
    cfg: &AppConfig,
    guard: &PrivacyGuard,
    cua: &CuaSidecarManager,
    actions: &[serde_json::Value],
    uia_nodes: &[UiElementNode],
    mon: &MonitorGeometry,
    active_hwnd: isize,
    active_title: &str,
    on_hidden_desktop: bool,
) -> Vec<(
    usize,
    Result<(String, Option<(String, String, bool)>), String>,
    Vec<WorkflowStep>,
    Vec<String>,
)> {
    let mut results = std::thread::scope(|s| {
        let mut handles = Vec::with_capacity(actions.len());
        for (idx, act) in actions.iter().enumerate() {
            handles.push(s.spawn(move || {
                let mut local_rec = Vec::new();
                let mut local_art = Vec::new();
                let mut noop_ov = |_hl: OverlayHighlight| {};
                let mut noop_hide = || {};
                let mut noop_show = || {};
                let res = execute_desktop_action(
                    cfg,
                    guard,
                    cua,
                    act,
                    uia_nodes,
                    mon,
                    active_hwnd,
                    active_title,
                    false,
                    on_hidden_desktop,
                    &mut noop_ov,
                    &mut noop_hide,
                    &mut noop_show,
                    &mut local_rec,
                    &mut local_art,
                    None,
                );
                (idx, res, local_rec, local_art)
            }));
        }
        handles
            .into_iter()
            .filter_map(|h| h.join().ok())
            .collect::<Vec<_>>()
    });
    results.sort_by_key(|(idx, _, _, _)| *idx);
    results
}

/// Unified Multi-Step Autonomous Agent Loop (Observe -> Think -> Act -> Verify) with 3-Mode Batch Tool:
/// - `single`: 1 exploratory action
/// - `parallel`: true multi-threaded concurrent execution (`std::thread::scope`)
/// - `sequential`: ordered steps + optional `capture_each` multi-frame visual playback sent in ONE Vision call!
/// Progress-Gated Unlimited Horizon: stops only on `done`/`ask_user`, user `Esc`, 3 consecutive errors,
/// 4 consecutive zero-progress visual stalls, or an explicit `SKYDIVE_MAX_STEPS` env cap.
#[allow(clippy::too_many_arguments)]
fn run_autonomous_agent_loop<FHide, FShow, FOverlay, FStage>(
    cfg: &AppConfig,
    guard: &PrivacyGuard,
    cua: &CuaSidecarManager,
    goal: &str,
    transcript: &str,
    chat_history: &[ChatTurn],
    initial_actions: Vec<serde_json::Value>,
    initial_exec_mode: &str,
    deep_think: bool,
    initial_hwnd: isize,
    initial_title: &str,
    total_t0: Instant,
    mut total_capture_ms: u64,
    ttft_ms: u64,
    mut total_llm_ms: u64,
    abort: Arc<AtomicBool>,
    hide_hud: &mut FHide,
    show_hud: &mut FShow,
    emit_overlay: &mut FOverlay,
    on_stage: &mut FStage,
) -> ExecutionReport
where
    FHide: FnMut(),
    FShow: FnMut(),
    FOverlay: FnMut(OverlayHighlight),
    FStage: FnMut(&str),
{
    let step_limit: usize = std::env::var("SKYDIVE_MAX_STEPS")
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(usize::MAX);
    let mut total_exec_ms = 0u64;
    let mut steps_done = 0usize;
    let mut recorded: Vec<WorkflowStep> = Vec::new();
    let mut artifacts: Vec<String> = Vec::new();
    let mut uno_session: Option<UnoSession> = None;
    let mut trace: Vec<String> = Vec::new();
    let mut history: Vec<String> = Vec::new();
    let mut cur_hwnd = initial_hwnd;
    let mut cur_title = initial_title.to_string();
    let mut on_hidden_desktop = cfg.background_mode && is_window_on_hidden_desktop(cur_hwnd);
    let mut want_vision = false;
    let mut pending_step_frames: Vec<VisionFrame> = Vec::new();
    let mut consecutive_errors = 0u8;
    let mut consecutive_stalls = 0u8;
    let use_cua_bg = !cfg.background_mode
        && (cfg.backend == "cua" || cfg.backend == "auto")
        && cua.status().available;

    // Returns (hwnd, title, is_hidden_desktop)
    let parse_bg_focus = |note: &str| -> Option<(isize, String, bool)> {
        let (rest, is_hidden) = if let Some(r) = note.strip_prefix("open_app_hidden(") {
            (r, true)
        } else if let Some(r) = note.strip_prefix("focus_window_hidden(") {
            (r, true)
        } else if let Some(r) = note.strip_prefix("open_app_bg(") {
            (r, false)
        } else if let Some(r) = note.strip_prefix("focus_window_bg(") {
            (r, false)
        } else {
            return None;
        };
        let end_paren = rest.find(')')?;
        let hwnd = rest[..end_paren].parse::<isize>().ok()?;
        let title = rest[end_paren + 1..]
            .trim()
            .strip_prefix("->")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        Some((hwnd, title, is_hidden))
    };

    let dialogue_summary = if chat_history.is_empty() {
        String::new()
    } else {
        let recent: Vec<String> = chat_history
            .iter()
            .rev()
            .take(6)
            .rev()
            .map(|t| {
                let who = if t.role == "user" { "Пользователь" } else { "ИИ" };
                format!("{who}: {}", t.content.chars().take(180).collect::<String>())
            })
            .collect();
        format!("\nКонтекст диалога:\n{}\n", recent.join("\n"))
    };

    // Execute Stage 1's `first_actions` immediately (supports up to 5 compound UFO2 Hybrid GUI-API actions!)
    // First-Principles Dataflow & State-Transition Invariant:
    // If `first_actions` includes any observation/navigation primitive (`open_app`, `open_url`, `focus_window`,
    // `fetch_web`, `list_files`, `read_file`), NEVER execute downstream artifact writes or premature `done`
    // in the same init batch BEFORE the LLM observes the actual fetched data / window!
    if !initial_actions.is_empty() {
        on_stage("🤖 Шаг 1 · Запускаю сценарий…");
        let mon0 = get_monitor_for_window(cur_hwnd);
        let exec_t0 = Instant::now();
        let init_slice: Vec<serde_json::Value> = initial_actions.iter().take(6).cloned().collect();
        let init_can_parallel = initial_exec_mode.eq_ignore_ascii_case("parallel")
            && init_slice.len() >= 2
            && init_slice
                .iter()
                .all(|a| is_parallel_safe_action(a, cfg.background_mode));
        if init_can_parallel {
            let par_res = execute_parallel_batch(
                cfg,
                guard,
                cua,
                &init_slice,
                &[],
                &mon0,
                cur_hwnd,
                &cur_title,
                on_hidden_desktop,
            );
            let par_ms = exec_t0.elapsed().as_millis() as u64;
            trace.push(format!(
                "init_parallel: {} actions in {}ms",
                init_slice.len(),
                par_ms
            ));
            for (_idx, res, loc_rec, loc_art) in par_res {
                recorded.extend(loc_rec);
                artifacts.extend(loc_art);
                match res {
                    Ok((note, _)) => {
                        consecutive_errors = 0;
                        steps_done += 1;
                        history.push(format!("Старт [паралл]: {note}"));
                        trace.push(format!(
                            "init_par: {}",
                            note.lines().next().unwrap_or(&note)
                        ));
                    }
                    Err(err) => {
                        history.push(format!("Старт [паралл] ошибка: {err}"));
                        trace.push(format!("init_par_err: {err}"));
                    }
                }
            }
        } else {
            let mut produced_observation = false;
            for act in init_slice.iter() {
                if abort.load(Ordering::Relaxed) {
                    break;
                }
                let act_kind = act.get("action").and_then(|v| v.as_str()).unwrap_or("");
                if produced_observation
                    && matches!(
                        act_kind,
                        "done"
                            | "create_report"
                            | "create_document"
                            | "write_file"
                            | "clipboard_set"
                            | "type_ru"
                    )
                {
                    trace.push(format!(
                        "init: deferred `{act_kind}` until after observing data/window"
                    ));
                    break;
                }
                if matches!(
                    act_kind,
                    "open_app"
                        | "open_url"
                        | "focus_window"
                        | "hotkey"
                        | "click"
                        | "double_click"
                        | "right_click"
                        | "drag"
                        | "uia_click"
                        | "uia_set_value"
                        | "fetch_web"
                        | "search_docs"
                        | "inspect_app_schema"
                        | "inspect_image"
                        | "list_files"
                        | "read_file"
                        | "calculate"
                        | "sqlite_exec"
                        | "reg_query"
                        | "run_app_cli"
                        | "run_python"
                ) {
                    produced_observation = true;
                }
                let (prev_h, prev_t) = get_foreground_window();
                match execute_desktop_action(
                    cfg,
                    guard,
                    cua,
                    act,
                    &[],
                    &mon0,
                    cur_hwnd,
                    &cur_title,
                    use_cua_bg,
                    on_hidden_desktop,
                    emit_overlay,
                    hide_hud,
                    show_hud,
                    &mut recorded,
                    &mut artifacts,
                    Some(&mut uno_session),
                ) {
                    Ok((note, terminal)) => {
                        consecutive_errors = 0;
                        steps_done += 1;
                        history.push(format!("Старт: {note}"));
                        trace.push(format!("init: {}", note.lines().next().unwrap_or(&note)));
                        if let Some((tier, msg, needs_reply)) = terminal {
                            total_exec_ms += exec_t0.elapsed().as_millis() as u64;
                            return ExecutionReport {
                                ok: true,
                                tier,
                                transcript: transcript.to_string(),
                                reply_ru: msg,
                                needs_user_reply: needs_reply,
                                capture_ms: total_capture_ms,
                                ttft_ms,
                                llm_ms: total_llm_ms,
                                exec_ms: total_exec_ms,
                                total_ms: total_t0.elapsed().as_millis() as u64,
                                active_window: cur_title,
                                steps_count: steps_done,
                                recorded_steps: recorded,
                                artifacts,
                                trace,
                            };
                        }
                        if let Some((bg_h, bg_t, is_hidden)) = parse_bg_focus(&note) {
                            if bg_h != 0 {
                                cur_hwnd = bg_h;
                                on_hidden_desktop = is_hidden;
                                if !bg_t.is_empty() {
                                    cur_title = bg_t;
                                }
                            }
                            let (probe_nodes, _) = with_desktop_context(on_hidden_desktop, || {
                                collect_uia_tree(cur_hwnd, 20)
                            });
                            if probe_nodes.len() < 4 && !ocr_local::ocr_status().ready {
                                want_vision = true;
                            }
                        } else if note.starts_with("open_url") {
                            if !cfg.background_mode {
                                wait_for_window_change(prev_h, &prev_t, 1700, 180);
                                let (fg_h, fg_t) = get_foreground_window();
                                if fg_h != 0 && !fg_t.is_empty() && !is_skydive_own_title(&fg_t) {
                                    cur_hwnd = fg_h;
                                    cur_title = fg_t;
                                }
                            }
                            let settle_ms = with_desktop_context(on_hidden_desktop, || {
                                wait_for_visual_settle_ex(cur_hwnd, 1400, cfg.background_mode)
                            });
                            trace.push(format!("init_settle: {settle_ms}ms"));
                            let (probe_nodes, _) = with_desktop_context(on_hidden_desktop, || {
                                collect_uia_tree(cur_hwnd, 32)
                            });
                            if probe_nodes.len() < 5 && !ocr_local::ocr_status().ready {
                                want_vision = true;
                            }
                        } else if note.starts_with("open_app") || note.starts_with("focus_window") {
                            if !cfg.background_mode {
                                wait_for_window_change(prev_h, &prev_t, 1100, 180);
                                let (fg_h, fg_t) = get_foreground_window();
                                if fg_h != 0 && !fg_t.is_empty() && !is_skydive_own_title(&fg_t) {
                                    cur_hwnd = fg_h;
                                    cur_title = fg_t;
                                }
                            }
                            let (probe_nodes, _) = with_desktop_context(on_hidden_desktop, || {
                                collect_uia_tree(cur_hwnd, 20)
                            });
                            if probe_nodes.len() < 4 && !ocr_local::ocr_status().ready {
                                want_vision = true;
                            }
                        }
                    }
                    Err(err) => {
                        history.push(format!("Старт ошибка: {err}"));
                        trace.push(format!("init_err: {err}"));
                        break;
                    }
                }
            }
        }
        total_exec_ms += exec_t0.elapsed().as_millis() as u64;
    }

    // Track last typed text so we can verify via zero-ms COM UIA `val=` instead of a 4.6s Vision call!
    let mut pending_typed_verify: Option<String> = None;
    // Universal Anti-Paralysis Read-Only Streak Guard: counts consecutive steps without any state mutation
    // (file/config/DB/registry write or GUI interaction) to stop endless diagnostic or post-edit verification loops.
    let mut inspect_only_streak: u8 = 0;
    let mut has_mutated_ever: bool = false;
    let mut consecutive_llm_errs: u8 = 0;
    let mut empty_action_nudges: u8 = 0;
    // Timestamp right before the most recent GUI mutation, used to verify Chromium `ImportantFileWriter`
    // (~10s buffered flush) has committed `Preferences`/`Secure Preferences`/`Local State` to disk on `done`!
    let mut last_gui_action_sys_time: Option<std::time::SystemTime> = None;

    // Iterative Observe -> Think -> Act -> Verify loop (progress-gated unlimited horizon!)
    for step in 1..=step_limit {
        if abort.load(Ordering::Relaxed) {
            return ExecutionReport {
                ok: false,
                tier: "agent_aborted".into(),
                transcript: transcript.to_string(),
                reply_ru: "Агент остановлен пользователем (Esc / Стоп).".into(),
                needs_user_reply: false,
                capture_ms: total_capture_ms,
                ttft_ms,
                llm_ms: total_llm_ms,
                exec_ms: total_exec_ms,
                total_ms: total_t0.elapsed().as_millis() as u64,
                active_window: cur_title,
                steps_count: steps_done,
                recorded_steps: recorded,
                artifacts,
                trace,
            };
        }

        if !cfg.background_mode {
            let (fg_hwnd, fg_title) = get_foreground_window();
            if fg_hwnd != 0 && !fg_title.is_empty() && !is_skydive_own_title(&fg_title) {
                cur_hwnd = fg_hwnd;
                cur_title = fg_title;
            }
        }
        let verdict = guard.can_capture(&cur_title);
        if !verdict.allowed {
            return ExecutionReport {
                ok: false,
                tier: "privacy_blocked".into(),
                transcript: transcript.to_string(),
                reply_ru: verdict.reason_ru,
                needs_user_reply: false,
                capture_ms: total_capture_ms,
                ttft_ms,
                llm_ms: total_llm_ms,
                exec_ms: total_exec_ms,
                total_ms: total_t0.elapsed().as_millis() as u64,
                active_window: cur_title,
                steps_count: steps_done,
                recorded_steps: recorded,
                artifacts,
                trace,
            };
        }

        // Pure data steps (fetch_web / read_file / list_files / write_file / mkdir / move_path / create_report / create_document)
        // NEVER need screen OCR or Vision — skipping OCR here saves ~1.3–1.5s on every file/web/code workflow!
        let last_was_data_api = history
            .last()
            .map(|h| {
                h.contains("fetch_web(")
                    || h.contains("search_docs(")
                    || h.contains("read_file(")
                    || h.contains("list_files(")
                    || h.contains("write_file(")
                    || h.contains("edit_text_file(")
                    || h.contains("patch_json_file(")
                    || h.contains("mkdir(")
                    || h.contains("move_path(")
                    || h.contains("copy_path(")
                    || h.contains("delete_path(")
                    || h.contains("zip_path(")
                    || h.contains("set_file_attributes(")
                    || h.contains("create_shortcut(")
                    || h.contains("sqlite_exec(")
                    || h.contains("reg_query(")
                    || h.contains("reg_set(")
                    || h.contains("run_app_cli(")
                    || h.contains("run_python(")
                    || h.contains("create_report(")
                    || h.contains("create_document(")
                    || h.contains("clipboard_set(")
                    || h.contains("calculate(")
            })
            .unwrap_or(false);

        let (mut uia_nodes, uia_ms) = if last_was_data_api || (cfg.background_mode && cur_hwnd == 0) {
            (Vec::new(), 0)
        } else {
            with_desktop_context(on_hidden_desktop, || collect_uia_tree(cur_hwnd, 96))
        };
        total_capture_ms += uia_ms;
        let mon = with_desktop_context(on_hidden_desktop, || get_monitor_for_window(cur_hwnd));
        let goal_reads_screen = command_needs_screen_reading(goal)
            || command_needs_screen_reading(transcript)
            || asks_exact_text_reading(goal);
        // Never let Telegram/Chrome sidebar UIA buttons suppress 1:1 native OCR when reading screen/chat text!
        // And in background_mode with cur_hwnd == 0, NEVER capture WinSta0\Default's screen!
        let should_run_ocr = !last_was_data_api
            && !(cfg.background_mode && cur_hwnd == 0)
            && (count_content_uia_nodes(&uia_nodes) < 6
                || goal_reads_screen
                || (want_vision && uia_lacks_readable_body(&uia_nodes)));
        if should_run_ocr {
            let bg_flag = cfg.background_mode || on_hidden_desktop;
            let ocr_res = with_desktop_context(on_hidden_desktop, || {
                let mut nodes_clone = uia_nodes.clone();
                let res = augment_uia_with_local_ocr(
                    cur_hwnd,
                    &mut nodes_clone,
                    &mon,
                    160,
                    true,
                    bg_flag,
                );
                (nodes_clone, res)
            });
            uia_nodes = ocr_res.0;
            if let Some((added, ocr_ms)) = ocr_res.1 {
                total_capture_ms += ocr_ms;
                trace.push(format!("step{step}_ocr: +{added} boxes ({ocr_ms}ms)"));
            }
        }
        let focused_info = if last_was_data_api || cfg.background_mode {
            None
        } else {
            get_focused_element_info()
        };
        let focused_line = focused_info
            .as_ref()
            .map(|f| {
                if f.value.is_empty() {
                    format!("Текущий фокус клавиатуры: [{}] «{}»", f.role, f.name)
                } else {
                    format!(
                        "Текущий фокус клавиатуры: [{}] «{}» val=\"{}\"",
                        f.role, f.name, f.value
                    )
                }
            })
            .unwrap_or_default();
        let visible_wins: Vec<String> =
            with_desktop_context(on_hidden_desktop || cfg.background_mode, || list_visible_windows(10))
                .into_iter()
                .filter(|w| !is_skydive_own_title(&w.title))
                .map(|w| {
                    if w.exe_name.is_empty() {
                        w.title
                    } else {
                        format!("[{}] {}", w.exe_name, w.title)
                    }
                })
                .collect();
        let mut coord_frame = mon.clone();

        // First-Principles Hybrid UIA-Value / TextPattern / Offline-OCR Verification:
        // If previous step typed text and COM UIA `val=` (or offline OCR text) confirms it -> verified locally!
        // Only escalate to Vision if UIA+OCR still has <4 elements; otherwise let fast DeepSeek verify!
        if let Some(ref expected) = pending_typed_verify.take() {
            let needle: String = expected.chars().take(16).collect::<String>().to_lowercase();
            let uia_confirmed = !needle.is_empty()
                && uia_nodes.iter().any(|n| {
                    n.value.to_lowercase().contains(&needle)
                        || (n.role == "ocr_text" && n.name.to_lowercase().contains(&needle))
                });
            if uia_confirmed {
                want_vision = false;
                history.push(format!("UIA/OCR-проверка: текст «{expected}» подтверждён на экране!"));
            } else if uia_nodes.len() < 4 {
                want_vision = true;
            }
        }

        // Proactive Icon Vision: OCR can NEVER see unlabelled vector icons (gear, play, search, trash),
        // so attach Vision immediately on Step 1 when the goal targets a visual icon!
        let proactive_icon_vision = step == 1
            && !last_was_data_api
            && (needs_visual_icon_grounding(goal) || needs_visual_icon_grounding(transcript));
        let use_vision_now = !last_was_data_api
            && !(cfg.background_mode && cur_hwnd == 0)
            && (want_vision
                || !pending_step_frames.is_empty()
                || proactive_icon_vision
                || uia_nodes.len() < 4);
        want_vision = false;

        // Capture Active-Window-Scoped + Set-of-Mark (`1..N`) screenshot BEFORE prompting Vision
        // so `coord_frame` matches the exact captured physical RECT (zero coordinate drift!)
        let vision_cap = if use_vision_now {
            on_stage(&format!(
                "👁 Шаг {step} · SoM + Vision ({})…",
                cfg.active_vision_model()
            ));
            let cap_res = if on_hidden_desktop {
                let nodes_ref = uia_nodes.clone();
                with_desktop_context(true, || {
                    let dim = if cur_hwnd != 0 { 640 } else { 800 };
                    capture_region_with_som_jpeg_b64_ex(cur_hwnd, &nodes_ref, dim, 58, true)
                })
            } else {
                capture_clean_screen(
                    cur_hwnd,
                    &uia_nodes,
                    cfg.background_mode,
                    hide_hud,
                    show_hud,
                )
            };
            match cap_res {
                Ok(cap) => {
                    total_capture_ms += cap.capture_ms;
                    coord_frame = cap.monitor.clone();
                    trace.push(format!(
                        "step{step}_som: {}ms scoped={} tags={}",
                        cap.capture_ms, cap.window_scoped, cap.som_count
                    ));
                    Ok(Some(cap))
                }
                Err(e) => Err(e),
            }
        } else {
            Ok(None)
        };

        let vision_note = match &vision_cap {
            Ok(Some(cap)) => {
                let scope_txt = if cap.window_scoped {
                    "активного окна"
                } else {
                    "монитора"
                };
                if cap.som_count > 0 {
                    let max_id = uia_nodes.iter().map(|n| n.id).max().unwrap_or(cap.som_count);
                    format!(
                        "\n[Скриншот {scope_txt} с Set-of-Mark метками 1..{} УЖЕ приложен! ВАЖНО: uia_click разрешён ТОЛЬКО для номеров из списка 1..{max_id} (не придумывай чужие id!). Для любых иконок без текста (шестерёнка, треугольник, лупа, дискета и т.п.) и элементов без рамки ОБЯЗАТЕЛЬНО вызывай click(x, y) в 0..1000 относительно этого скриншота. НЕ вызывай need_vision повторно!]\n",
                        cap.som_count
                    )
                } else {
                    format!(
                        "\n[Скриншот {scope_txt} УЖЕ приложен — анализируй его напрямую, координаты x,y в 0..1000 относительно этого изображения. НЕ вызывай need_vision повторно!]\n"
                    )
                }
            }
            _ => String::new(),
        };
        // Sliding-window history compression for multi-step trajectories:
        // Keeps full details of the most recent 12 entries + single-line 280-char digests (flattening newlines
        // rather than taking only line 1, so `run_python(exit=0) => stdout:\n...` & `list_files` payloads NEVER vanish!)
        let history_block = if history.is_empty() {
            "(пока нет)".to_string()
        } else if history.len() <= 14 {
            history.join("\n")
        } else {
            let split = history.len() - 12;
            let mut lines = Vec::with_capacity(history.len());
            for h in &history[..split] {
                let flat = h
                    .lines()
                    .map(|l| l.trim())
                    .filter(|l| !l.is_empty())
                    .collect::<Vec<_>>()
                    .join(" | ");
                lines.push(flat.chars().take(280).collect::<String>());
            }
            for h in &history[split..] {
                lines.push(h.clone());
            }
            lines.join("\n")
        };
        let goal_header = if goal.trim() == transcript.trim() || transcript.trim().is_empty() {
            format!("Запрос пользователя (дословно — соблюдай точные пути, даты, форматы и язык вывода): «{goal}»")
        } else {
            format!(
                "Оригинальный запрос пользователя (дословно — соблюдай точные пути, даты, форматы и язык вывода): «{transcript}»\nПлан задачи: «{goal}»"
            )
        };
        let state_prompt = format!(
            "Шаг {step}.{vision_note}\n{goal_header}{dialogue_summary}\nИстория шагов:\n{history_block}\n\nАктивное окно Windows: «{cur_title}»\n{}\nОткрытые окна: {}\n\n{}",
            focused_line,
            visible_wins.join(" | "),
            format_uia_tree_prompt(&uia_nodes, 128)
        );

        let llm_step_t0 = Instant::now();
        let raw_res = match vision_cap {
            Ok(Some(cap)) => {
                let ocr_count = uia_nodes.iter().filter(|n| n.role == "ocr_text").count();
                let had_prev_err = history.last().map(|h| h.contains("ошибка:")).unwrap_or(false);
                let step_detail = if cap.window_scoped
                    && !had_prev_err
                    && !needs_high_detail_target(goal)
                    && (ocr_count >= 6 || !asks_exact_text_reading(goal))
                {
                    "low"
                } else {
                    "high"
                };
                let mut all_frames: Vec<VisionFrame> = pending_step_frames.drain(..).collect();
                let seq_cnt = all_frames.len();
                all_frames.push(VisionFrame {
                    label: if seq_cnt > 0 {
                        "Текущий финальный кадр (SoM, используй его для координат 0..1000):".into()
                    } else {
                        String::new()
                    },
                    jpeg_b64: cap.jpeg_b64,
                    detail: step_detail,
                });
                trace.push(format!(
                    "step{step}_vision_multi: {} frames (seq={seq_cnt}, final={step_detail})",
                    all_frames.len()
                ));
                post_vision_model_multi(
                    cfg,
                    AGENT_STEP_PROMPT,
                    &state_prompt,
                    &all_frames,
                    VisionCallOptions {
                        detail: step_detail,
                        max_tokens: 900,
                        json_mode: true,
                        stream: false,
                    },
                    &abort,
                    |_| {},
                )
                .map(|(txt, _)| txt)
            }
            Err(e) => Err(e),
            Ok(None) => {
                // First-Principles Dual-Brain Routing (System-1 Flash vs System-2 Reasoning):
                // Engage strong System-2 (`active_sys2_model`, default `claude-sonnet-5-6` on Modelseed)
                // whenever the task involves programmatic document/media/config engineering, schema lookups,
                // visual inspection, error recovery, or complex multi-clause planning; keep trivial UI/file
                // steps on ultra-fast System-1 (`active_fast_model`)!
                let last_had_err = history
                    .last()
                    .map(|h| {
                        h.contains("ошибка:")
                            || h.contains("Traceback")
                            || (h.contains("exit=") && !h.contains("exit=0"))
                    })
                    .unwrap_or(false);
                let involves_complex_engineering = history.iter().any(|h| {
                    let hl = h.to_ascii_lowercase();
                    h.contains("run_python")
                        || h.contains("run_app_cli(")
                        || h.contains("inspect_image(")
                        || h.contains("inspect_app_schema(")
                        || h.contains("reg_query(")
                        || h.contains("reg_set(")
                        || h.contains("patch_json_file(")
                        || h.contains("edit_text_file(")
                        || h.contains("search_docs(")
                        || h.contains("sqlite_exec(")
                        || hl.contains(".xlsx")
                        || hl.contains(".docx")
                        || hl.contains(".odt")
                        || hl.contains(".ods")
                        || hl.contains(".xcu")
                        || hl.contains("vlcrc")
                        || hl.contains(".json")
                });
                let use_sys2 = deep_think
                    || last_had_err
                    || involves_complex_engineering
                    || step >= 6
                    || (step <= 2 && goal.chars().count() > 55);
                let chosen_model: String = if use_sys2 {
                    cfg.active_sys2_model()
                } else {
                    cfg.active_fast_model().to_string()
                };
                let chosen_low = chosen_model.to_ascii_lowercase();
                let enable_ds_thinking = use_sys2 && chosen_low.contains("deepseek");
                on_stage(&format!(
                    "🧠 Шаг {step} · {}{}…",
                    chosen_model,
                    if use_sys2 { " [System-2]" } else { "" }
                ));
                let msgs = serde_json::json!([
                    { "role": "system", "content": AGENT_STEP_PROMPT },
                    { "role": "user", "content": state_prompt }
                ]);
                let is_thinking_model = enable_ds_thinking || chosen_low.contains("gemini");
                post_openai_chat_streaming_ex(
                    cfg,
                    &chosen_model,
                    msgs,
                    true,
                    if is_thinking_model {
                        8192
                    } else if use_sys2 {
                        4096
                    } else {
                        2200
                    },
                    false,
                    enable_ds_thinking,
                    &abort,
                    |_| {},
                )
                .map(|(txt, _)| txt)
            }
        };
        total_llm_ms += llm_step_t0.elapsed().as_millis() as u64;

        let parsed = match raw_res.and_then(|r| extract_json(&r)) {
            Ok(v) => {
                consecutive_llm_errs = 0;
                v
            }
            Err(first_err) if !is_quota_error_msg(&first_err) && !abort.load(Ordering::Relaxed) => {
                // Transient malformed JSON / HTTP 502 / empty stream recovery:
                // preserve System-2 reasoning IQ via `deepseek-v4-pro` on Modelseed when the step needed deep reasoning!
                trace.push(format!("step{step}_json_retry: {first_err}"));
                let retry_model: String = if cfg.provider == "modelseed" && (deep_think || step >= 4) {
                    "deepseek-v4-pro".into()
                } else {
                    cfg.active_fast_model().to_string()
                };
                let retry_msgs = serde_json::json!([
                    { "role": "system", "content": AGENT_STEP_PROMPT },
                    { "role": "user", "content": format!("{state_prompt}\n\n[Повтори ответ строго одним валидным JSON-объектом без лишнего текста.]") }
                ]);
                std::thread::sleep(Duration::from_millis(800));
                match post_openai_chat_streaming_ex(
                    cfg,
                    &retry_model,
                    retry_msgs,
                    true,
                    3200,
                    false,
                    false,
                    &abort,
                    |_| {},
                )
                .and_then(|(r, _)| extract_json(&r))
                {
                    Ok(v) => {
                        consecutive_llm_errs = 0;
                        v
                    }
                    Err(e) => {
                        trace.push(format!("step{step}_err: {e}"));
                        if !is_quota_error_msg(&e) && !abort.load(Ordering::Relaxed) && consecutive_llm_errs < 2 {
                            consecutive_llm_errs = consecutive_llm_errs.saturating_add(1);
                            let _ = cfg.switch_modelseed_fallback_origin();
                            std::thread::sleep(Duration::from_millis(2000));
                            continue;
                        }
                        let tier = if is_quota_error_msg(&e) {
                            "quota_exceeded"
                        } else {
                            "agent_error"
                        };
                        return ExecutionReport {
                            ok: false,
                            tier: tier.into(),
                            transcript: transcript.to_string(),
                            reply_ru: e,
                            needs_user_reply: false,
                            capture_ms: total_capture_ms,
                            ttft_ms,
                            llm_ms: total_llm_ms,
                            exec_ms: total_exec_ms,
                            total_ms: total_t0.elapsed().as_millis() as u64,
                            active_window: cur_title,
                            steps_count: steps_done,
                            recorded_steps: recorded,
                            artifacts,
                            trace,
                        };
                    }
                }
            }
            Err(e) => {
                trace.push(format!("step{step}_err: {e}"));
                let tier = if is_quota_error_msg(&e) {
                    "quota_exceeded"
                } else {
                    "agent_error"
                };
                return ExecutionReport {
                    ok: false,
                    tier: tier.into(),
                    transcript: transcript.to_string(),
                    reply_ru: e,
                    needs_user_reply: false,
                    capture_ms: total_capture_ms,
                    ttft_ms,
                    llm_ms: total_llm_ms,
                    exec_ms: total_exec_ms,
                    total_ms: total_t0.elapsed().as_millis() as u64,
                    active_window: cur_title,
                    steps_count: steps_done,
                    recorded_steps: recorded,
                    artifacts,
                    trace,
                };
            }
        };

        if let Some(st) = parsed.get("status_ru").and_then(|v| v.as_str()) {
            if !st.trim().is_empty() {
                on_stage(&format!("🤖 Шаг {step} · {st}"));
            }
        }
        let mut actions = parsed
            .get("actions")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        if actions.is_empty() && parsed.get("action").and_then(|v| v.as_str()).is_some() {
            actions.push(parsed.clone());
        }
        if actions.is_empty() {
            if steps_done == 0 && empty_action_nudges == 0 {
                empty_action_nudges = 1;
                history.push(
                    "⚠️ Ответ не содержал массив `actions`: укажи конкретное действие в `\"actions\":[{\"action\":\"...\"}]` (или вызови `done`/`infeasible`)."
                        .into(),
                );
                continue;
            }
            wait_for_chromium_prefs_flush_if_needed(&cur_title, &history, last_gui_action_sys_time);
            let reply = parsed
                .get("thought_ru")
                .and_then(|v| v.as_str())
                .unwrap_or("Задача завершена.")
                .to_string();
            return ExecutionReport {
                ok: true,
                tier: "agent_done".into(),
                transcript: transcript.to_string(),
                reply_ru: reply,
                needs_user_reply: false,
                capture_ms: total_capture_ms,
                ttft_ms,
                llm_ms: total_llm_ms,
                exec_ms: total_exec_ms,
                total_ms: total_t0.elapsed().as_millis() as u64,
                active_window: cur_title,
                steps_count: steps_done,
                recorded_steps: recorded,
                artifacts,
                trace,
            };
        }

        // 3-Mode Batch Tool Dispatcher: "single" | "parallel" | "sequential" (+ optional `capture_each` multi-frame capture!)
        let actions_batch: Vec<serde_json::Value> = actions.iter().take(8).cloned().collect();
        let raw_exec_mode = parsed
            .get("exec_mode")
            .and_then(|v| v.as_str())
            .unwrap_or(if actions_batch.len() <= 1 {
                "single"
            } else {
                "sequential"
            })
            .to_ascii_lowercase();
        let capture_each = parsed
            .get("capture_each")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let run_parallel = raw_exec_mode == "parallel"
            && actions_batch.len() >= 2
            && actions_batch
                .iter()
                .all(|a| is_parallel_safe_action(a, cfg.background_mode));
        if raw_exec_mode == "parallel" && !run_parallel && actions_batch.len() >= 2 {
            trace.push(format!("step{step}: parallel->sequential (safety)"));
        }

        // Universal Anti-Paralysis Guard: track consecutive read-only/inspection steps with zero state mutations
        let batch_mutates_state = actions_batch.iter().any(|a| {
            let k = a
                .get("action")
                .or_else(|| a.get("name"))
                .or_else(|| a.get("tool"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            match k {
                "write_file" | "edit_text_file" | "patch_json_file" | "mkdir" | "move_path"
                | "copy_path" | "delete_path" | "zip_path" | "set_file_attributes"
                | "create_shortcut" | "reg_set" | "run_app_cli" | "create_report"
                | "create_document" | "open_app" | "open_url" | "uia_click" | "uia_set_value"
                | "click" | "double_click" | "right_click" | "drag" | "type_ru" | "hotkey"
                | "scroll" | "done" | "infeasible" | "ask_user" => true,
                "sqlite_exec" => {
                    let sql = a.get("sql").and_then(|v| v.as_str()).unwrap_or("").to_ascii_uppercase();
                    sql.contains("INSERT") || sql.contains("UPDATE") || sql.contains("DELETE") || sql.contains("CREATE") || sql.contains("DROP")
                }
                "run_python" => {
                    let code = a.get("code").or_else(|| a.get("script")).and_then(|v| v.as_str()).unwrap_or("");
                    let cl = code.to_ascii_lowercase();
                    cl.contains(".save(")
                        || cl.contains("save_doc(")
                        || cl.contains("write_text(")
                        || cl.contains("write_bytes(")
                        || cl.contains(".write(")
                        || cl.contains("to_excel(")
                        || cl.contains("to_csv(")
                        || cl.contains("json.dump(")
                        || cl.contains("shutil.")
                        || cl.contains("os.remove")
                        || cl.contains("os.rename")
                        || cl.contains("os.replace")
                        || cl.contains("unlink(")
                        || cl.contains("writestr(")
                        || (cl.contains("zipfile(")
                            && (cl.contains("'w'")
                                || cl.contains("\"w\"")
                                || cl.contains("'a'")
                                || cl.contains("\"a\"")))
                        || cl.contains("setvalue")
                        || cl.contains("create_pivot_table")
                        || cl.contains("create_chart")
                        || cl.contains("add_conditional_format")
                        || cl.contains("set_cell_style")
                        || (cl.contains("subprocess.")
                            && (cl.contains("taskkill")
                                || cl.contains("soffice")
                                || cl.contains("ffmpeg")
                                || cl.contains("7z")
                                || cl.contains("--install")))
                }
                _ => false,
            }
        });
        if batch_mutates_state {
            has_mutated_ever = true;
            inspect_only_streak = 0;
        } else {
            inspect_only_streak = inspect_only_streak.saturating_add(1);
            if has_mutated_ever && inspect_only_streak == 5 {
                history.push(
                    "⚠️ Вы уже внесли изменения и провели 5 проверок подряд. Если файл/настройка уже соответствует всем пунктам запроса — немедленно вызовите done(reply_ru); если найдена ошибка — исправьте её прямо сейчас!"
                        .into(),
                );
            } else if !has_mutated_ever && inspect_only_streak == 4 {
                history.push(
                    "⚠️ Анти-паралич (4 шага только чтение/диагностика без изменений): данных уже достаточно. На ЭТОМ шаге прими решение: либо выполни реальное изменение/действие, либо (если нужного файла/медиа нет или нативной функции/настройки не существует) немедленно вызови infeasible(reason_ru). Не повторяй повторный поиск тех же файлов и схем!"
                        .into(),
                );
            } else if inspect_only_streak >= 6 {
                history.push(
                    "⚠️ КРИТИЧЕСКИЙ ЛИМИТ ИССЛЕДОВАНИЯ (6+ шагов без действий): прекрати диагностические скрипты! Прямо сейчас либо внеси финальное изменение, либо заверши через infeasible(reason_ru) / done(reply_ru)."
                        .into(),
                );
            }
        }
        let exec_step_t0 = Instant::now();
        if run_parallel {
            let par_res = execute_parallel_batch(
                cfg,
                guard,
                cua,
                &actions_batch,
                &uia_nodes,
                &coord_frame,
                cur_hwnd,
                &cur_title,
                on_hidden_desktop,
            );
            let par_ms = exec_step_t0.elapsed().as_millis() as u64;
            trace.push(format!(
                "step{step}_parallel: {} actions in {par_ms}ms",
                actions_batch.len()
            ));
            let mut par_err = false;
            for (_idx, res, loc_rec, loc_art) in par_res {
                recorded.extend(loc_rec);
                artifacts.extend(loc_art);
                match res {
                    Ok((note, _)) => {
                        consecutive_errors = 0;
                        steps_done += 1;
                        history.push(format!("Шаг {step} [паралл]: {note}"));
                        trace.push(format!(
                            "step{step}_par: {}",
                            note.lines().next().unwrap_or(&note)
                        ));
                    }
                    Err(err) => {
                        par_err = true;
                        consecutive_errors = consecutive_errors.saturating_add(1);
                        history.push(format!("Шаг {step} [паралл] ошибка: {err}"));
                        trace.push(format!("step{step}_par_err: {err}"));
                    }
                }
            }
            if !par_err {
                consecutive_stalls = 0;
            }
            total_exec_ms += par_ms;
            continue;
        }

        // Single / Sequential execution with optional per-step lightweight frame capture & early-abort!
        let has_gui_action = actions_batch.iter().any(|a| {
            matches!(
                a.get("action").and_then(|v| v.as_str()).unwrap_or(""),
                "uia_click"
                    | "click"
                    | "double_click"
                    | "right_click"
                    | "drag"
                    | "type_ru"
                    | "hotkey"
                    | "scroll"
            )
        });
        let bg_cap = cfg.background_mode || on_hidden_desktop;
        let before_luma = if has_gui_action {
            with_desktop_context(on_hidden_desktop, || {
                capture_window_luma_thumb_ex(cur_hwnd, bg_cap)
            })
        } else {
            None
        };
        let before_focus = if has_gui_action {
            focused_info.clone()
        } else {
            None
        };
        let (before_batch_hwnd, before_batch_title) = get_foreground_window();
        let mut batch_had_error = false;
        let batch_had_typing = actions_batch.iter().any(|a| {
            matches!(
                a.get("action").and_then(|v| v.as_str()).unwrap_or(""),
                "type_ru" | "type_text"
            )
        });
        let min_diff = if cfg.background_mode || on_hidden_desktop {
            0.08
        } else {
            0.40
        };
        let seq_multi = actions_batch.len() >= 2;
        let mut seq_frames: Vec<VisionFrame> = Vec::new();
        let mut seq_early_aborted = false;

        for (act_idx, act) in actions_batch.iter().enumerate() {
            if abort.load(Ordering::Relaxed) {
                break;
            }
            // Defensive Schema Normalization: accept canonical `{"action":"foo","k":"v"}` as well as
    // `{"name":"foo",...}`, `{"tool":"foo",...}`, or `{"foo":{"k":"v"}}` emitted by any LLM!
    let normalized_act: serde_json::Value = if act.get("action").and_then(|v| v.as_str()).is_some() {
        act.clone()
    } else if let Some(obj) = act.as_object() {
        if let Some(alt_name) = obj
            .get("name")
            .or_else(|| obj.get("tool"))
            .or_else(|| obj.get("type"))
            .and_then(|v| v.as_str())
        {
            let mut m = obj.clone();
            if let Some(inner) = obj.get("arguments").or_else(|| obj.get("args")).and_then(|v| v.as_object()) {
                for (k, v) in inner {
                    m.entry(k.clone()).or_insert_with(|| v.clone());
                }
            }
            m.insert("action".into(), serde_json::json!(alt_name));
            serde_json::Value::Object(m)
        } else if obj.len() == 1 {
            let (k, v) = obj.iter().next().unwrap();
            let mut m = v.as_object().cloned().unwrap_or_default();
            m.insert("action".into(), serde_json::json!(k));
            serde_json::Value::Object(m)
        } else {
            act.clone()
        }
    } else {
        act.clone()
    };
    let act = &normalized_act;
    let kind = act.get("action").and_then(|v| v.as_str()).unwrap_or("");
            if kind == "need_vision" {
                want_vision = true;
                history.push(format!("Шаг {step}: запросил визуальный анализ экрана"));
                trace.push(format!("step{step}: need_vision"));
                break;
            }
            // First-Principles No-Blind-Click/Drag Invariant:
            // NEVER let a text-only LLM step execute raw pixel `click(x, y)` or `drag` without ever seeing a screenshot!
            if !use_vision_now && matches!(kind, "click" | "double_click" | "right_click" | "drag") {
                want_vision = true;
                history.push(format!(
                    "Шаг {step}: запрещён слепой клик/drag без скриншота — прикладываю скриншот для точных координат."
                ));
                trace.push(format!("step{step}: blocked_blind_{kind} -> need_vision"));
                break;
            }
            let act_is_gui = matches!(
                kind,
                "uia_click"
                    | "click"
                    | "double_click"
                    | "right_click"
                    | "drag"
                    | "type_ru"
                    | "type_text"
                    | "hotkey"
                    | "scroll"
            );
            let sub_before_luma = if seq_multi && act_is_gui && (capture_each || act_idx + 1 < actions_batch.len()) {
                with_desktop_context(on_hidden_desktop, || {
                    capture_window_luma_thumb_ex(cur_hwnd, cfg.background_mode || on_hidden_desktop)
                })
            } else {
                None
            };
            let (prev_h, prev_t) = get_foreground_window();
            let pre_gui_ts = if act_is_gui { Some(std::time::SystemTime::now()) } else { None };
            match execute_desktop_action(
                cfg,
                guard,
                cua,
                act,
                &uia_nodes,
                &coord_frame,
                cur_hwnd,
                &cur_title,
                use_cua_bg,
                on_hidden_desktop,
                emit_overlay,
                hide_hud,
                show_hud,
                &mut recorded,
                &mut artifacts,
                Some(&mut uno_session),
            ) {
                Ok((note, terminal)) => {
                    consecutive_errors = 0;
                    steps_done += 1;
                    if let Some(ts) = pre_gui_ts {
                        last_gui_action_sys_time = Some(ts);
                    }
                    history.push(format!("Шаг {step}: {note}"));
                    trace.push(format!("step{step}: {}", note.lines().next().unwrap_or(&note)));
                    if let Some((tier, msg, needs_reply)) = terminal {
                        if tier == "agent_done" {
                            wait_for_chromium_prefs_flush_if_needed(&cur_title, &history, last_gui_action_sys_time);
                        }
                        total_exec_ms += exec_step_t0.elapsed().as_millis() as u64;
                        return ExecutionReport {
                            ok: true,
                            tier,
                            transcript: transcript.to_string(),
                            reply_ru: msg,
                            needs_user_reply: needs_reply,
                            capture_ms: total_capture_ms,
                            ttft_ms,
                            llm_ms: total_llm_ms,
                            exec_ms: total_exec_ms,
                            total_ms: total_t0.elapsed().as_millis() as u64,
                            active_window: cur_title,
                            steps_count: steps_done,
                            recorded_steps: recorded,
                            artifacts,
                            trace,
                        };
                    }
                    if let Some((bg_h, bg_t, is_hidden)) = parse_bg_focus(&note) {
                        if bg_h != 0 {
                            cur_hwnd = bg_h;
                            on_hidden_desktop = is_hidden;
                            if !bg_t.is_empty() {
                                cur_title = bg_t;
                            }
                        }
                    } else if note.starts_with("open_url") {
                        if !cfg.background_mode {
                            wait_for_window_change(prev_h, &prev_t, 1700, 180);
                            let (fg_h, fg_t) = get_foreground_window();
                            if fg_h != 0 && !fg_t.is_empty() && !is_skydive_own_title(&fg_t) {
                                cur_hwnd = fg_h;
                                cur_title = fg_t;
                            }
                        }
                        let _ = with_desktop_context(on_hidden_desktop, || {
                            wait_for_visual_settle_ex(
                                cur_hwnd,
                                1400,
                                cfg.background_mode || on_hidden_desktop,
                            )
                        });
                    } else if note.starts_with("open_app") {
                        if !cfg.background_mode {
                            wait_for_window_change(prev_h, &prev_t, 1200, 200);
                        }
                    } else if note.starts_with("focus_window") {
                        if !cfg.background_mode {
                            wait_for_window_change(prev_h, &prev_t, 600, 120);
                            let (fg_h, fg_t) = get_foreground_window();
                            if fg_h != 0 && !fg_t.is_empty() && !is_skydive_own_title(&fg_t) {
                                cur_hwnd = fg_h;
                                cur_title = fg_t;
                            }
                        }
                    } else if note.starts_with("type_ru") {
                        if let Some(t) = act.get("text").and_then(|v| v.as_str()) {
                            pending_typed_verify = Some(t.to_string());
                        }
                    }

                    // Per-step lightweight capture & early-abort in `sequential` mode!
                    if seq_multi && act_is_gui && (capture_each || sub_before_luma.is_some()) {
                        std::thread::sleep(Duration::from_millis(65));
                        let sub_bg = cfg.background_mode || on_hidden_desktop;
                        let sub_after = with_desktop_context(on_hidden_desktop, || {
                            capture_window_luma_thumb_ex(cur_hwnd, sub_bg)
                        });
                        let sub_diff = match (&sub_before_luma, &sub_after) {
                            (Some(b), Some(a)) => luma_diff_percent(b, a),
                            _ => 1.0,
                        };
                        let micro_gui_step = (kind == "hotkey"
                            && matches!(
                                act.get("combo")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_ascii_lowercase()
                                    .as_str(),
                                "ctrl+a"
                                    | "ctrl+c"
                                    | "ctrl+v"
                                    | "tab"
                                    | "shift+tab"
                                    | "backspace"
                                    | "delete"
                                    | "shift"
                                    | "ctrl"
                                    | "alt"
                            ))
                            || matches!(kind, "uia_click" | "uia_set_value")
                            || (matches!(kind, "type_ru" | "type_text")
                                && act
                                    .get("text")
                                    .and_then(|v| v.as_str())
                                    .map(|t| t.chars().count() <= 8)
                                    .unwrap_or(false));
                        let seq_stall_thresh = 0.02f32;
                        let stalled_mid = !micro_gui_step
                            && sub_diff < seq_stall_thresh
                            && act_idx + 1 < actions_batch.len();
                        if (capture_each || stalled_mid) && seq_frames.len() < 4 {
                            if let Ok(sub_cap) = with_desktop_context(on_hidden_desktop, || {
                                capture_region_with_som_jpeg_b64_ex(
                                    cur_hwnd,
                                    &[],
                                    480,
                                    52,
                                    sub_bg,
                                )
                            }) {
                                total_capture_ms += sub_cap.capture_ms;
                                let short_note: String =
                                    note.lines().next().unwrap_or(&note).chars().take(42).collect();
                                seq_frames.push(VisionFrame {
                                    label: format!(
                                        "Кадр {}/{} после `{short_note}` (diff={sub_diff:.1}%):",
                                        act_idx + 1,
                                        actions_batch.len()
                                    ),
                                    jpeg_b64: sub_cap.jpeg_b64,
                                    detail: "low",
                                });
                            }
                        }
                        if stalled_mid {
                            seq_early_aborted = true;
                            trace.push(format!(
                                "step{step}_seq_early_abort: sub-step {} stalled (diff={sub_diff:.1}%), captured {} frames",
                                act_idx + 1,
                                seq_frames.len()
                            ));
                            history.push(format!(
                                "⚡ Цепочка прервана на подшаге #{} (diff={sub_diff:.1}%): передаю все {} снятых кадров в Vision для мгновенной коррекции.",
                                act_idx + 1,
                                seq_frames.len()
                            ));
                            break;
                        }
                    }
                }
                Err(err) => {
                    batch_had_error = true;
                    consecutive_errors = consecutive_errors.saturating_add(1);
                    history.push(format!("Шаг {step} ошибка: {err}"));
                    trace.push(format!("step{step}_act_err: {err}"));
                    want_vision = err.contains("НЕ СУЩЕСТВУЕТ")
                        || err.contains("не найден")
                        || consecutive_errors >= 2;
                    if consecutive_errors >= 3 {
                        return ExecutionReport {
                            ok: false,
                            tier: "agent_stuck".into(),
                            transcript: transcript.to_string(),
                            reply_ru: format!("Остановился после 3 ошибок подряд: {err}"),
                            needs_user_reply: true,
                            capture_ms: total_capture_ms,
                            ttft_ms,
                            llm_ms: total_llm_ms,
                            exec_ms: total_exec_ms + exec_step_t0.elapsed().as_millis() as u64,
                            total_ms: total_t0.elapsed().as_millis() as u64,
                            active_window: cur_title,
                            steps_count: steps_done,
                            recorded_steps: recorded,
                            artifacts,
                            trace,
                        };
                    }
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(55));
        }

        if (capture_each || seq_early_aborted) && !seq_frames.is_empty() {
            trace.push(format!(
                "step{step}_seq_frames_queued: {} frames -> next Vision",
                seq_frames.len()
            ));
            pending_step_frames = seq_frames;
            want_vision = true;
        }

        // Local Dual-Signal Post-Action Verification (<15ms, 0 cloud tokens, universal across ALL apps!)
        if has_gui_action && !batch_had_error && !want_vision {
            std::thread::sleep(Duration::from_millis(75));
            let after_luma = with_desktop_context(on_hidden_desktop, || {
                capture_window_luma_thumb_ex(cur_hwnd, cfg.background_mode || on_hidden_desktop)
            });
            let diff_pct = match (&before_luma, &after_luma) {
                (Some(b), Some(a)) => luma_diff_percent(b, a),
                _ => 1.0,
            };
            let (window_changed, focus_changed) = if cfg.background_mode || on_hidden_desktop {
                (false, false)
            } else {
                let (after_hwnd, after_title) = get_foreground_window();
                let after_focus = get_focused_element_info();
                (
                    after_hwnd != before_batch_hwnd || after_title != before_batch_title,
                    after_focus != before_focus,
                )
            };
            if window_changed || focus_changed || diff_pct >= min_diff {
                consecutive_stalls = 0;
                trace.push(format!(
                    "step{step}_local_verify: ok (diff={diff_pct:.1}%, win_chg={window_changed}, foc_chg={focus_changed})"
                ));
                history.push(format!(
                    "Локальная проверка (<35 мс): действие сработало (экран изменился на {diff_pct:.1}%)."
                ));
            } else {
                consecutive_stalls = consecutive_stalls.saturating_add(1);
                trace.push(format!(
                    "step{step}_local_verify: STALL #{consecutive_stalls} (diff={diff_pct:.1}%, typing={batch_had_typing}) -> escalating to SoM Vision"
                ));
                if batch_had_typing {
                    history.push(
                        "⚠️ Локальная проверка (Pixel-Diff 0.0%): ввод текста (type_ru) НЕ сработал — этот элемент НЕ принимает клавиатурный ввод. Переключись на клики по элементам или другой инструмент."
                            .into(),
                    );
                } else {
                    history.push(
                        "⚠️ Локальная проверка (Pixel-Diff 0.0%): экран и фокус НЕ изменились после действия! Прикладываю скриншот SoM для самокоррекции."
                            .into(),
                    );
                }
                want_vision = true;
                if consecutive_stalls >= 4 {
                    total_exec_ms += exec_step_t0.elapsed().as_millis() as u64;
                    return ExecutionReport {
                        ok: false,
                        tier: "agent_stalled".into(),
                        transcript: transcript.to_string(),
                        reply_ru: format!(
                            "Пауза на шаге {step}: экран не реагирует 4 шага подряд в окне «{cur_title}». Подскажите, как продолжить?"
                        ),
                        needs_user_reply: true,
                        capture_ms: total_capture_ms,
                        ttft_ms,
                        llm_ms: total_llm_ms,
                        exec_ms: total_exec_ms,
                        total_ms: total_t0.elapsed().as_millis() as u64,
                        active_window: cur_title,
                        steps_count: steps_done,
                        recorded_steps: recorded,
                        artifacts,
                        trace,
                    };
                }
            }
        } else if !batch_had_error {
            consecutive_stalls = 0;
        }
        // Cycle/Oscillation Guard: detect repeating ANY exact GUI action >=3 times in recent steps!
        if history.len() >= 4 {
            let recent_gui: Vec<&str> = history
                .iter()
                .rev()
                .filter_map(|h| {
                    for prefix in ["uia_click(", "click(", "double_click(", "hotkey("] {
                        if let Some(pos) = h.find(prefix) {
                            return Some(&h[pos..]);
                        }
                    }
                    None
                })
                .take(4)
                .collect();
            if recent_gui.len() >= 3
                && recent_gui[0] == recent_gui[1]
                && recent_gui[1] == recent_gui[2]
            {
                history.push(format!(
                    "⚠️ Анти-зацикливание: ты уже 3 раза подряд вызвал {}. Смени стратегию — выбери другой элемент, прямой файловый/CLI инструмент или проверь выполнимость (`infeasible`).",
                    recent_gui[0]
                ));
                want_vision = true;
            }
        }
        total_exec_ms += exec_step_t0.elapsed().as_millis() as u64;
    }

    ExecutionReport {
        ok: true,
        tier: "agent_done".into(),
        transcript: transcript.to_string(),
        reply_ru: format!(
            "🤖 Агент выполнил {steps_done} шагов. Проверьте окно «{cur_title}» или напишите, что сделать дальше."
        ),
        needs_user_reply: true,
        capture_ms: total_capture_ms,
        ttft_ms,
        llm_ms: total_llm_ms,
        exec_ms: total_exec_ms,
        total_ms: total_t0.elapsed().as_millis() as u64,
        active_window: cur_title,
        steps_count: steps_done,
        recorded_steps: recorded,
        artifacts,
        trace,
    }
}

/// Universal Chromium `ImportantFileWriter` Disk-Flush Guard:
/// Chromium-based browsers (Chrome, Edge) buffer UI settings changes in memory for ~10s before
/// committing `Preferences` / `Secure Preferences` / `Local State` to disk. If the process is later
/// killed abruptly, uncommitted settings are lost. When an agent finishes via `done` right after a GUI
/// interaction with a Chromium browser settings page, wait until disk mtime advances (capped at 12s).
fn wait_for_chromium_prefs_flush_if_needed(
    cur_title: &str,
    history: &[String],
    last_gui_ts: Option<std::time::SystemTime>,
) {
    let Some(gui_ts) = last_gui_ts else {
        return;
    };
    let tl = cur_title.to_ascii_lowercase();
    let hist_joined = history.join(" ").to_ascii_lowercase();
    let is_chrome = tl.contains("chrome") || hist_joined.contains("chrome://settings");
    let is_edge = tl.contains("edge") || hist_joined.contains("edge://settings");
    let is_settings_ctx = tl.contains("settings")
        || tl.contains("настройки")
        || tl.contains("customize")
        || hist_joined.contains("://settings");
    if !((is_chrome || is_edge) && is_settings_ctx) {
        return;
    }
    let Ok(local_app) = std::env::var("LOCALAPPDATA") else {
        return;
    };
    let mut watch_paths: Vec<PathBuf> = Vec::new();
    let mut add_chromium_user_data = |base: PathBuf| {
        watch_paths.push(base.join("Local State"));
        for prof in ["Default", "Profile 1", "Profile 2"] {
            let pdir = base.join(prof);
            if pdir.is_dir() {
                watch_paths.push(pdir.join("Preferences"));
                watch_paths.push(pdir.join("Secure Preferences"));
            }
        }
    };
    if is_chrome {
        add_chromium_user_data(PathBuf::from(&local_app).join(r"Google\Chrome\User Data"));
    }
    if is_edge {
        add_chromium_user_data(PathBuf::from(&local_app).join(r"Microsoft\Edge\User Data"));
    }
    if watch_paths.is_empty() {
        return;
    }
    let deadline = Instant::now() + Duration::from_secs(12);
    while Instant::now() < deadline {
        let flushed = watch_paths.iter().any(|p| {
            std::fs::metadata(p)
                .and_then(|m| m.modified())
                .map(|mt| mt > gui_ts)
                .unwrap_or(false)
        });
        if flushed {
            std::thread::sleep(Duration::from_millis(650));
            return;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

fn execute_fast_tool(
    tool: &str,
    args: &serde_json::Value,
    external_hwnd: isize,
    background_mode: bool,
) -> Result<(String, Option<WorkflowStep>), String> {
    let on_hidden = background_mode && is_window_on_hidden_desktop(external_hwnd);
    match tool {
        "open_app" => {
            let app = args.get("app").and_then(|v| v.as_str()).unwrap_or("");
            let raw_arg = args
                .get("arg")
                .or_else(|| args.get("path"))
                .or_else(|| args.get("url"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty());
            let resolved_arg_owned: Option<String> = raw_arg.map(|a| {
                if a.starts_with("http://") || a.starts_with("https://") || a.starts_with("about:") {
                    a.to_string()
                } else {
                    resolve_user_file_path(a)
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|_| a.to_string())
                }
            });
            let msg = if background_mode {
                if let Some((cmd_line, label_ru)) =
                    resolve_hidden_desktop_command(app, resolved_arg_owned.as_deref())
                {
                    let _ = spawn_process_on_hidden_desktop(&cmd_line)?;
                    let wait_query = resolved_arg_owned
                        .as_deref()
                        .and_then(|p| std::path::Path::new(p).file_name())
                        .and_then(|n| n.to_str())
                        .unwrap_or(app);
                    for _ in 0..26 {
                        std::thread::sleep(Duration::from_millis(100));
                        let found = with_desktop_context(true, || {
                            find_window_by_title_no_focus(wait_query)
                                .or_else(|_| find_window_by_title_no_focus(app))
                                .is_ok()
                        });
                        if found {
                            break;
                        }
                    }
                    format!("Запустил {label_ru} на скрытом рабочем столе (0 перехвата фокуса)")
                } else {
                    return Err(format!("Приложение «{app}» не поддерживает фоновый запуск без перехвата фокуса."));
                }
            } else if let Some(ref extra) = resolved_arg_owned {
                if let Some((bin, base_args, label)) = resolve_standard_windows_app(app) {
                    let mut cmd = Command::new(bin);
                    cmd.args(base_args);
                    cmd.arg(extra);
                    #[cfg(windows)]
                    if bin == "cmd.exe" {
                        cmd.creation_flags(CREATE_NO_WINDOW);
                    }
                    cmd.spawn()
                        .map_err(|e| format!("Не удалось открыть {label}: {e}"))?;
                    format!("Открыл {label} ({extra})")
                } else {
                    launch_windows_app(app)?
                }
            } else {
                launch_windows_app(app)?
            };
            Ok((
                msg,
                Some(WorkflowStep {
                    action: "open_app".into(),
                    app: app.into(),
                    x: None,
                    y: None,
                    text: String::new(),
                    combo: String::new(),
                    url: String::new(),
                    title: String::new(),
                    delta: 0,
                    reason: format!("Открыть {app}"),
                    risky: false,
                }),
            ))
        }
        "open_url" => {
            let raw_url = args.get("url").and_then(|v| v.as_str()).unwrap_or("");
            let allowed_scheme = raw_url.starts_with("http://")
                || raw_url.starts_with("https://")
                || raw_url.starts_with("chrome://")
                || raw_url.starts_with("edge://")
                || raw_url.starts_with("tg://")
                || raw_url.starts_with("ms-settings:")
                || raw_url.starts_with("ms-clock:")
                || raw_url.starts_with("calculator:")
                || raw_url.starts_with("mailto:");
            if !allowed_scheme {
                return Err("URL должен начинаться с https://, chrome://, edge://, tg:// или ms-settings:".into());
            }
            let url = normalize_deep_link_url(raw_url);
            if url.starts_with("chrome://") || url.starts_with("edge://") {
                let target_app = if url.starts_with("edge://") { "msedge" } else { "chrome" };
                if background_mode {
                    if let Some((cmd_line, _)) = resolve_hidden_desktop_command(target_app, Some(&url)) {
                        let _ = spawn_process_on_hidden_desktop(&cmd_line)?;
                    } else {
                        return Err(format!("Не удалось открыть {url} в фоновом браузере {target_app}."));
                    }
                } else {
                    let exe = find_installed_app_exe(target_app)
                        .ok_or_else(|| format!("Браузер {target_app} не найден в системе."))?;
                    Command::new(&exe)
                        .arg(&url)
                        .spawn()
                        .map_err(|e| e.to_string())?;
                }
            } else if background_mode {
                let _ = open_url_on_hidden_desktop(&url)?;
            } else {
                open::that(&url).map_err(|e| e.to_string())?;
            }
            Ok((
                format!("Открыл {url}"),
                Some(WorkflowStep {
                    action: "open_url".into(),
                    url: url.clone(),
                    x: None,
                    y: None,
                    text: String::new(),
                    combo: String::new(),
                    app: String::new(),
                    title: String::new(),
                    delta: 0,
                    reason: format!("Открыть {url}"),
                    risky: false,
                }),
            ))
        }
        "web_search" => {
            let engine = args
                .get("engine")
                .and_then(|v| v.as_str())
                .unwrap_or("yandex");
            let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
            let msg = open_search_url(engine, query, background_mode)?;
            Ok((msg, None))
        }
        "type_text" => {
            let text = args.get("text").and_then(|v| v.as_str()).unwrap_or("");
            if background_mode {
                let owned = text.to_string();
                with_desktop_context(on_hidden, || bg_type_text_ex(external_hwnd, &owned, on_hidden))?;
            } else {
                let _ = restore_foreground_window(external_hwnd);
                std::thread::sleep(Duration::from_millis(45));
                type_russian_text(text)?;
            }
            Ok((
                format!(
                    "Напечатал: «{}»",
                    text.chars().take(48).collect::<String>()
                ),
                Some(WorkflowStep {
                    action: "type_ru".into(),
                    text: text.into(),
                    x: None,
                    y: None,
                    combo: String::new(),
                    app: String::new(),
                    url: String::new(),
                    title: String::new(),
                    delta: 0,
                    reason: "Ввод текста".into(),
                    risky: false,
                }),
            ))
        }
        "press_hotkey" => {
            let combo = args.get("combo").and_then(|v| v.as_str()).unwrap_or("");
            if background_mode {
                let owned = combo.to_string();
                with_desktop_context(on_hidden, || bg_send_hotkey_ex(external_hwnd, &owned, on_hidden))?;
            } else {
                let _ = restore_foreground_window(external_hwnd);
                std::thread::sleep(Duration::from_millis(35));
                send_hotkey_combo(combo)?;
            }
            Ok((
                format!("Нажал {combo}"),
                Some(WorkflowStep {
                    action: "hotkey".into(),
                    combo: combo.into(),
                    x: None,
                    y: None,
                    text: String::new(),
                    app: String::new(),
                    url: String::new(),
                    title: String::new(),
                    delta: 0,
                    reason: format!("Горячая клавиша {combo}"),
                    risky: false,
                }),
            ))
        }
        "focus_window" => {
            let title = args.get("title").and_then(|v| v.as_str()).unwrap_or("");
            let matched = if background_mode {
                find_window_any_desktop_no_focus(title)?.1
            } else {
                focus_window_by_title(title)?
            };
            Ok((
                if background_mode {
                    format!("Фоново привязал окно «{matched}»")
                } else {
                    format!("Переключился на «{matched}»")
                },
                Some(WorkflowStep {
                    action: "focus_window".into(),
                    title: title.into(),
                    x: None,
                    y: None,
                    text: String::new(),
                    combo: String::new(),
                    app: String::new(),
                    url: String::new(),
                    delta: 0,
                    reason: format!("Окно {title}"),
                    risky: false,
                }),
            ))
        }
        "window_control" => {
            let act = args
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("switch");
            let combo = match act {
                "minimize_all" => "win+d",
                "close" => "alt+f4",
                "snap_left" => "win+left",
                "snap_right" => "win+right",
                _ => "alt+tab",
            };
            if background_mode {
                let owned = combo.to_string();
                with_desktop_context(on_hidden, || bg_send_hotkey_ex(external_hwnd, &owned, on_hidden))?;
            } else {
                let _ = restore_foreground_window(external_hwnd);
                send_hotkey_combo(combo)?;
            }
            Ok((format!("Окно: {act}"), None))
        }
        "media_control" => {
            let c = args
                .get("command")
                .and_then(|v| v.as_str())
                .unwrap_or("play_pause");
            send_hotkey_combo(c)?;
            Ok((format!("Медиа: {c}"), None))
        }
        _ => Err(format!("Неизвестный быстрый инструмент: {tool}")),
    }
}

fn error_report(
    msg: String,
    total_t0: Instant,
    capture_ms: u64,
    llm_ms: u64,
    window: &str,
) -> ExecutionReport {
    let tier = if is_quota_error_msg(&msg) {
        "quota_exceeded"
    } else {
        "error"
    };
    ExecutionReport {
        ok: false,
        tier: tier.into(),
        transcript: String::new(),
        reply_ru: msg,
        needs_user_reply: false,
        capture_ms,
        ttft_ms: 0,
        llm_ms,
        exec_ms: 0,
        total_ms: total_t0.elapsed().as_millis() as u64,
        active_window: window.to_string(),
        steps_count: 0,
        recorded_steps: Vec::new(),
        artifacts: Vec::new(),
        trace: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn norm_ru_strips_whisper_trailing_punctuation() {
        assert_eq!(norm_ru("Открой калькулятор."), "открой калькулятор");
        assert_eq!(
            norm_ru("Найди на Озон беспроводные наушники!"),
            "найди на озон беспроводные наушники"
        );
        assert_eq!(norm_ru("  Создай отчёт? "), "создай отчет");
    }

    #[test]
    fn ambiguous_writing_requests_go_to_conversational_brain_not_tier0() {
        assert!(try_tier0_local_command("Помоги опубликовать пост в X", 0, false).is_none());
        assert!(try_tier0_local_command("Напиши пост в X про ru-skydive", 0, false).is_none());
        assert!(try_tier0_local_command("Напиши сообщение в Telegram", 0, false).is_none());
        assert!(try_tier0_local_command("Создай отчёт о продажах", 0, false).is_none());
    }

    #[test]
    fn extracts_and_matches_russian_to_english_uia_controls() {
        assert_eq!(
            extract_local_uia_target_phrase("Нажми кнопку Файл").as_deref(),
            Some("файл")
        );
        assert_eq!(
            extract_local_uia_target_phrase("кликни по Настройки").as_deref(),
            Some("настройки")
        );
        assert_eq!(
            extract_local_uia_target_phrase("Открой вкладку Загрузки").as_deref(),
            Some("загрузки")
        );

        let nodes = vec![
            UiElementNode {
                id: 1,
                role: "menu".into(),
                name: "File".into(),
                value: String::new(),
                x: 20,
                y: 15,
                px_x: 30,
                px_y: 20,
                w: 40,
                h: 24,
            },
            UiElementNode {
                id: 2,
                role: "button".into(),
                name: "Minimize".into(),
                value: String::new(),
                x: 940,
                y: 15,
                px_x: 1800,
                px_y: 20,
                w: 40,
                h: 24,
            },
            UiElementNode {
                id: 3,
                role: "button".into(),
                name: "Settings".into(),
                value: String::new(),
                x: 50,
                y: 900,
                px_x: 50,
                px_y: 900,
                w: 40,
                h: 40,
            },
        ];
        assert_eq!(match_uia_element_locally("файл", &nodes).unwrap().name, "File");
        assert_eq!(
            match_uia_element_locally("свернуть", &nodes).unwrap().name,
            "Minimize"
        );
        assert_eq!(
            match_uia_element_locally("настройки", &nodes).unwrap().name,
            "Settings"
        );
    }

    #[test]
    fn reply_ru_stream_extractor_handles_chunked_cyrillic_and_escapes() {
        let mut ext = ReplyRuStreamExtractor::new();
        let chunks = [
            "{\"mode\":\"ask_",
            "user\",\"reply_ru\":\"При",
            "вет!\\nО чём пост",
            " с \\\"ссылкой\\\" и \\u0420",
            "Ф?\"}",
        ];
        let mut out = String::new();
        let mut non_empty_chunks = 0usize;
        for c in chunks {
            let piece = ext.push(c);
            if !piece.is_empty() {
                non_empty_chunks += 1;
                out.push_str(&piece);
            }
        }
        assert_eq!(out, "Привет!\nО чём пост с \"ссылкой\" и РФ?");
        assert!(non_empty_chunks >= 3, "expected incremental streaming chunks, got {non_empty_chunks}");

        // Must stay silent for agent/tool JSON responses
        let mut agent_ext = ReplyRuStreamExtractor::new();
        let agent_out = agent_ext.push("{\"mode\":\"agent\",\"goal\":\"open\",\"reply_ru\":\"Открываю...\"}");
        assert!(agent_out.is_empty());
    }

    #[test]
    fn strip_html_removes_scripts_styles_and_decodes_russian_entities() {
        let html = "<html><head><style>body{color:red}</style></head><body><script>var x=1;</script><h1>Курс &laquo;ЦБ РФ&raquo;</h1><p>USD&nbsp;&mdash;&nbsp;79,85</p></body></html>";
        let txt = strip_html_to_text(html, 500);
        assert!(!txt.contains("color:red"));
        assert!(!txt.contains("var x=1"));
        assert!(txt.contains("Курс «ЦБ РФ»"));
        assert!(txt.contains("USD — 79,85"));
    }

    #[test]
    fn resolve_windows_app_handles_exe_suffixes_and_aliases() {
        assert_eq!(resolve_standard_windows_app("calc.exe").unwrap().0, "calc.exe");
        assert_eq!(resolve_standard_windows_app("Calculator").unwrap().0, "calc.exe");
        assert_eq!(resolve_standard_windows_app("notepad.exe").unwrap().0, "notepad.exe");
        assert_eq!(resolve_standard_windows_app("winword.exe").unwrap().2, "Microsoft Word");
        assert_eq!(resolve_standard_windows_app("mspaint.exe").unwrap().2, "Paint");
        assert_eq!(resolve_standard_windows_app("msedge.exe").unwrap().2, "Microsoft Edge");
    }

    #[test]
    fn resolve_user_file_path_blocks_traversal_and_system_paths() {
        assert!(resolve_user_file_path("../../../Windows/System32/evil.txt").is_err());
        assert!(resolve_user_file_path(r"C:\Windows\System32\drivers\etc\hosts").is_err());
        assert!(resolve_user_file_path("").is_err());
        let ok = resolve_user_file_path("Desktop/test_brief.txt").unwrap();
        assert!(ok.to_string_lossy().ends_with("test_brief.txt"));
        let pic = resolve_user_file_path("Pictures/shot.png").unwrap();
        assert!(pic.to_string_lossy().ends_with("shot.png"));
        let tilde_doc = resolve_user_file_path("~/Documents/waa/draft.txt").unwrap();
        assert!(tilde_doc.to_string_lossy().contains("Documents"));
        assert_eq!(resolve_standard_windows_app("clock").unwrap().2, "Часы Windows");
        let drag_norm = normalize_vision_action(&serde_json::json!({"x1":200,"y1":200,"x2":500,"y2":500}));
        assert_eq!(drag_norm["action"], "drag");
    }

    #[test]
    fn direct_screen_router_shortcuts_only_safe_single_hop_commands() {
        let snap = PreCaptureSnapshot {
            captured_at: Instant::now(),
            hwnd: 1234,
            window_title: "1С:Бухгалтерия 8.3".into(),
            uia_elements: Vec::new(),
            uia_ms: 15,
            screen: None,
            excel_summary: None,
        };
        assert_eq!(
            detect_direct_screen_mode("Что сейчас открыто на экране? Объясни кратко.", &snap, false),
            Some("ask_screen")
        );
        assert_eq!(
            detect_direct_screen_mode("Прочитай последнее сообщение и предложи ответ, не отправляй", &snap, false),
            Some("ask_screen")
        );
        assert_eq!(
            detect_direct_screen_mode("Нажми кнопку Выгрузить в Excel", &snap, false),
            Some("vision")
        );
        assert_eq!(
            detect_direct_screen_mode("Подсвети кнопку Сохранить", &snap, false),
            Some("guide")
        );
        assert_eq!(
            detect_direct_screen_mode("Нажми зелёный значок запуска треугольник в правом верхнем углу", &snap, false),
            Some("vision")
        );
        assert_eq!(
            detect_direct_screen_mode("В окне DataForge Studio Pro нажми значок шестерёнки настроек", &snap, false),
            Some("vision")
        );
        // Must NEVER shortcut multi-step navigation, form filling, sending, reports, or active user-reply turns!
        assert_eq!(
            detect_direct_screen_mode("Заполни форму и нажми Подать заявку", &snap, false),
            None
        );
        assert_eq!(
            detect_direct_screen_mode("Открой группу t.me/onec_neurofish в Telegram, прочитай последнее сообщение", &snap, false),
            None
        );
        assert_eq!(
            detect_direct_screen_mode("Прочитай последнее сообщение и отправь ответ", &snap, false),
            None
        );
        assert_eq!(
            detect_direct_screen_mode("Что на экране?", &snap, true),
            None
        );
    }

    #[test]
    fn normalize_vision_action_maps_compact_and_verbose_schemas() {
        let compact = serde_json::json!({"t":"c","x":522,"y":853});
        let norm = normalize_vision_action(&compact);
        assert_eq!(norm["action"], "click");
        assert_eq!(norm["x"], 522);
        assert_eq!(norm["y"], 853);

        let uia_compact = serde_json::json!({"t":"u","id":7});
        let norm_u = normalize_vision_action(&uia_compact);
        assert_eq!(norm_u["action"], "uia_click");
        assert_eq!(norm_u["element_id"], 7);

        let bare_xy = serde_json::json!({"x":423,"y":146});
        let norm_xy = normalize_vision_action(&bare_xy);
        assert_eq!(norm_xy["action"], "click");

        // Float & string coordinate parsing must NEVER silently snap to (500, 500)!
        assert_eq!(json_coord_i32(&serde_json::json!(812.6)), Some(813));
        assert_eq!(json_coord_i32(&serde_json::json!(" 35.2 ")), Some(35));
        let pos_arr = normalize_vision_action(&serde_json::json!({"t":"c","pos":[812.4, 34.8]}));
        assert_eq!(pos_arr["x"], 812);
        assert_eq!(pos_arr["y"], 35);
    }

    #[test]
    fn uia_lacks_readable_body_detects_qt_canvas_chat_with_toolbar_buttons() {
        // 8 toolbar buttons with short labels (like Telegram Qt chrome) -> still lacks readable body!
        let nodes: Vec<UiElementNode> = (1..=8)
            .map(|i| UiElementNode {
                id: i,
                role: "button".into(),
                name: format!("Btn{i}"),
                value: String::new(),
                x: 50,
                y: 50,
                px_x: 50,
                px_y: 50,
                w: 40,
                h: 32,
            })
            .collect();
        assert!(uia_lacks_readable_body(&nodes));
    }

    #[test]
    fn batch_tool_classifies_parallel_safe_and_unsafe_actions() {
        assert!(is_parallel_safe_action(&serde_json::json!({"action": "fetch_web", "url": "https://a.com"}), false));
        assert!(is_parallel_safe_action(&serde_json::json!({"action": "read_file", "path": "a.txt"}), false));
        assert!(is_parallel_safe_action(&serde_json::json!({"action": "write_file", "path": "b.txt"}), false));
        assert!(is_parallel_safe_action(&serde_json::json!({"action": "uia_set_value", "element_id": 2, "text": "x"}), true));
        assert!(!is_parallel_safe_action(&serde_json::json!({"action": "uia_set_value", "element_id": 2, "text": "x"}), false));
        assert!(!is_parallel_safe_action(&serde_json::json!({"action": "click", "x": 100, "y": 100}), true));
        assert!(!is_parallel_safe_action(&serde_json::json!({"action": "hotkey", "combo": "ctrl+s"}), true));
        assert!(is_parallel_safe_action(&serde_json::json!({"action": "calculate", "op": "date_diff"}), false));
        let (b1, d1) = compute_date_diff_exact("2024-01-03", "2024-08-20").unwrap();
        assert_eq!(d1, 230);
        assert_eq!(b1, "7 months, 2 weeks, 3 days");
        let (b2, d2) = compute_date_diff_exact("1980-10-08", "2024-08-02").unwrap();
        assert_eq!(d2, 16004);
        assert_eq!(b2, "43 years, 9 months, 3 weeks, 4 days");
        // Unambiguous DD/MM/YYYY date parsing (official WAA windows_calc task #3!)
        let (_b3, d3) = compute_date_diff_exact("13/01/2023", "20/08/2024").unwrap();
        assert_eq!(d3, 585);
        assert!((eval_math_expr("(1200 + 850 + 450) / 2").unwrap() - 1250.0).abs() < 1e-9);
    }

    #[test]
    fn json_merge_jsonc_and_claude_guard_work_cleanly() {
        assert!(resolve_user_file_path(".claude/settings.json").is_err());
        assert!(resolve_user_file_path("~/.claude/memory.md").is_err());
        assert!(resolve_user_file_path("%APPDATA%/Code/User/settings.json").is_ok());
        assert!(validate_safe_hkcu_key(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced").is_ok());
        assert!(validate_safe_hkcu_key(r"HKLM\SYSTEM\CurrentControlSet\Control").is_err());

        let jsonc = "{\n  // comment\n  \"a\": \"https://example.com\",\n  \"nested\": { \"x\": 1, \"y\": 2 }\n}";
        let mut parsed: serde_json::Value = serde_json::from_str(&strip_jsonc_comments(jsonc)).unwrap();
        json_deep_merge(&mut parsed, &serde_json::json!({ "nested": { "y": 99, "z": true }, "editor.rulers": [100] }));
        assert_eq!(parsed["a"], "https://example.com");
        assert_eq!(parsed["nested"]["x"], 1);
        assert_eq!(parsed["nested"]["y"], 99);
        assert_eq!(parsed["nested"]["z"], true);
        assert_eq!(parsed["editor.rulers"][0], 100);

        let (sub, whole) = count_overlapping_or_nonoverlapping("Example example examples myexample.", "example", true);
        assert_eq!(sub, 4);
        assert_eq!(whole, 2);
        assert!(resolve_hidden_desktop_command("notepad", None).is_some());
        assert!(resolve_hidden_desktop_command("chrome", Some("https://example.com")).is_some());
        let (exp_cmd, _) = resolve_hidden_desktop_command("File Explorer", Some(r"C:\Temp")).unwrap();
        assert!(exp_cmd.contains("/separate,\"C:\\Temp\""));
        let (gh_raw, gh_b64) = normalize_raw_source_url("https://github.com/org/repo/blob/main/src/lib.rs");
        assert_eq!(gh_raw, "https://raw.githubusercontent.com/org/repo/main/src/lib.rs");
        assert!(!gh_b64);
        let (gt_raw, gt_b64) = normalize_raw_source_url("https://example.googlesource.com/repo/+/main/src/defs.h");
        assert_eq!(gt_raw, "https://example.googlesource.com/repo/+/main/src/defs.h?format=TEXT");
        assert!(gt_b64);
        if let Some(home) = dirs::home_dir() {
            let low_home = home.join("Desktop").join("sample.txt").to_string_lossy().to_lowercase();
            assert!(resolve_user_file_path(&low_home).is_ok());
            assert_eq!(resolve_user_file_path("%USERPROFILE%").unwrap(), home);
            assert_eq!(resolve_user_file_path("~").unwrap(), home);
        }
        assert!(resolve_user_file_path("%APPDATA%").is_ok());
        assert!(resolve_user_file_path("%LOCALAPPDATA%").is_ok());
        let gh_sample = serde_json::json!({
            "items": [{
                "title": "Sample config issue",
                "html_url": "https://github.com/org/repo/issues/1",
                "text_matches": [{"fragment": "key_a = true\nkey_b = false"}]
            }]
        });
        let gh_fmt = format_github_issue_matches(&gh_sample);
        assert_eq!(gh_fmt.len(), 1);
        assert!(gh_fmt[0].contains("key_a = true key_b = false"));
        let relaxed = relax_search_query("MyWidget 9999 registry settings FooBar cadence").unwrap();
        assert!(relaxed.contains("MyWidget") && relaxed.contains("FooBar") && !relaxed.contains("9999"));
        assert!(validate_and_run_user_python("open('.claude/x')", 5).is_err());
        assert!(validate_and_run_user_python("open('C:/Windows/System32/x')", 5).is_err());
        if find_installed_app_exe("python").is_some() {
            let (rc, out, _err) = validate_and_run_user_python("print(6 * 7)", 10).unwrap();
            assert_eq!(rc, 0);
            assert_eq!(out, "42");
        }
        assert!(is_uwp_only_app_name("calc.exe"));
        assert!(!is_uwp_only_app_name("notepad.exe"));
    }

    #[test]
    fn normalize_deep_link_converts_public_tme_handles_only() {
        assert_eq!(
            normalize_deep_link_url("https://t.me/onec_neurofish"),
            "tg://resolve?domain=onec_neurofish"
        );
        assert_eq!(
            normalize_deep_link_url("https://t.me/+AbCdEf123"),
            "https://t.me/+AbCdEf123"
        );
        assert_eq!(
            normalize_deep_link_url("https://ru.wikipedia.org/wiki/Test"),
            "https://ru.wikipedia.org/wiki/Test"
        );
    }
}
