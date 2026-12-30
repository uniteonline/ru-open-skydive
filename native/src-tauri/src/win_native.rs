use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::time::Instant;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorGeometry {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiElementNode {
    pub id: usize,
    pub role: String,
    pub name: String,
    #[serde(default)]
    pub value: String,
    pub x: i32, // normalized 0..1000
    pub y: i32, // normalized 0..1000
    pub px_x: i32,
    pub px_y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct VisibleWindow {
    pub hwnd: isize,
    pub title: String,
    pub exe_name: String,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FocusedElementInfo {
    pub role: String,
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone)]
pub struct ScreenCapture {
    pub jpeg_b64: String,
    pub monitor: MonitorGeometry,
    pub capture_ms: u64,
    pub window_scoped: bool,
    pub som_count: usize,
}

/// First-Principles Viewport-Prioritized UIA Ranking (solves Chrome toolbar/bookmarks, Word Ribbon,
/// and WinUI CalendarView / DataGrid truncation!):
/// Ensures main-viewport inputs, buttons, calendar/grid DataItems, and links ALWAYS outrank top chrome,
/// keeps up to 14 distinct read-only `[text]` readouts (calculator answers, totals, status) without
/// evicting interactive controls, then re-assigns sequential IDs 1..=N.
pub fn prioritize_uia_nodes(
    mut candidates: Vec<UiElementNode>,
    win_rect: &MonitorGeometry,
    max_elements: usize,
) -> Vec<UiElementNode> {
    if candidates.len() <= max_elements {
        candidates.sort_by(|a, b| (a.y / 24).cmp(&(b.y / 24)).then_with(|| a.x.cmp(&b.x)));
        for (idx, n) in candidates.iter_mut().enumerate() {
            n.id = idx + 1;
        }
        return candidates;
    }

    let mut interactive = Vec::new();
    let mut text_nodes = Vec::new();
    for el in candidates {
        if el.role == "text" {
            text_nodes.push(el);
        } else {
            interactive.push(el);
        }
    }

    let text_quota = if text_nodes.is_empty() {
        0
    } else {
        text_nodes.len().min(14).min(max_elements / 5)
    };
    let inter_cap = max_elements.saturating_sub(text_quota);

    let win_h = win_rect.height.max(1) as f64;
    let mut scored: Vec<(i32, bool, UiElementNode)> = interactive
        .into_iter()
        .map(|el| {
            let rel_y = (el.px_y - win_rect.top) as f64 / win_h;
            let is_top_chrome = rel_y < 0.14;
            let mut score = if is_top_chrome {
                match el.role.as_str() {
                    "input" => 78, // Browser address/search bar
                    "menu" | "tab" => 22,
                    "button" => 16,
                    _ => 10,
                }
            } else {
                // Main content viewport (web page, document, chat, form, dialog, calendar, grid!)
                60 + match el.role.as_str() {
                    "input" | "select" => 42,
                    "button" => 30,
                    "data_item" | "calendar" => 28,
                    "checkbox" | "radio" | "slider" => 24,
                    "tree_item" | "link" | "list_item" => 18,
                    "document" => 14,
                    _ => 8,
                }
            };
            if !el.value.is_empty() {
                score += 12;
            }
            if !el.name.starts_with('[') && el.name.chars().count() >= 2 {
                score += 6;
            }
            (score, is_top_chrome, el)
        })
        .collect();

    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.2.y.cmp(&b.2.y))
            .then_with(|| a.2.x.cmp(&b.2.x))
    });

    let mut out = Vec::with_capacity(max_elements);
    let mut chrome_kept = 0usize;
    let max_chrome = (inter_cap / 4).clamp(6, 10);
    for (_score, is_top_chrome, el) in scored {
        if out.len() >= inter_cap {
            break;
        }
        if is_top_chrome && el.role != "input" {
            if chrome_kept >= max_chrome {
                continue;
            }
            chrome_kept += 1;
        }
        out.push(el);
    }

    // Append distinct informative read-only `[text]` readouts (result banners, totals, errors)
    if text_quota > 0 {
        let existing_names: HashSet<String> = out
            .iter()
            .map(|n| n.name.trim().to_lowercase())
            .collect();
        let mut t_scored: Vec<(i32, UiElementNode)> = text_nodes
            .into_iter()
            .filter(|t| {
                let norm = t.name.trim().to_lowercase();
                norm.chars().count() >= 2 && !existing_names.contains(&norm)
            })
            .map(|t| {
                let mut sc = 10i32;
                if t.name.chars().any(|c| c.is_ascii_digit()) {
                    sc += 20; // Calculated numbers, dates, totals, error codes
                }
                if t.name.chars().count() >= 6 {
                    sc += 8;
                }
                (sc, t)
            })
            .collect();
        t_scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.y.cmp(&b.1.y)));
        for (_, t) in t_scored.into_iter().take(text_quota) {
            if out.len() >= max_elements {
                break;
            }
            out.push(t);
        }
    }

    // Sort kept elements in natural reading order (top->bottom, left->right) for clean LLM reasoning & SoM tags
    out.sort_by(|a, b| (a.y / 24).cmp(&(b.y / 24)).then_with(|| a.x.cmp(&b.x)));
    for (idx, n) in out.iter_mut().enumerate() {
        n.id = idx + 1;
    }
    out
}

/// Fast `<0.05 ms` percentage of pixels in a 128x72 grayscale thumbnail whose luma shifted by >14 levels.
/// Powers our universal `<35 ms` local closed-loop verifier across Chrome, Word, Canvas, 1C, and every app!
pub fn luma_diff_percent(before: &[u8], after: &[u8]) -> f32 {
    let len = before.len().min(after.len());
    if len == 0 {
        return 0.0;
    }
    let changed = before
        .iter()
        .zip(after.iter())
        .filter(|(&a, &b)| a.abs_diff(b) > 14)
        .count();
    (changed as f32 * 100.0) / (len as f32)
}

/// Crisp 3x5 pixel-bitmap font for pure-Rust <1.5ms Set-of-Mark (`1..32`) visual tags.
const BITMAP_DIGITS_3X5: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111], // 0
    [0b010, 0b110, 0b010, 0b010, 0b111], // 1
    [0b111, 0b001, 0b111, 0b100, 0b111], // 2
    [0b111, 0b001, 0b111, 0b001, 0b111], // 3
    [0b101, 0b101, 0b111, 0b001, 0b001], // 4
    [0b111, 0b100, 0b111, 0b001, 0b111], // 5
    [0b111, 0b100, 0b111, 0b101, 0b111], // 6
    [0b111, 0b001, 0b010, 0b010, 0b010], // 7
    [0b111, 0b101, 0b111, 0b101, 0b111], // 8
    [0b111, 0b101, 0b111, 0b001, 0b111], // 9
];

fn paint_px(img: &mut image::RgbImage, x: i32, y: i32, rgb: [u8; 3]) {
    if x >= 0 && y >= 0 && (x as u32) < img.width() && (y as u32) < img.height() {
        img.put_pixel(x as u32, y as u32, image::Rgb(rgb));
    }
}

fn fill_rect(img: &mut image::RgbImage, x0: i32, y0: i32, w: i32, h: i32, rgb: [u8; 3]) {
    for dy in 0..h {
        for dx in 0..w {
            paint_px(img, x0 + dx, y0 + dy, rgb);
        }
    }
}

fn draw_rect_outline(img: &mut image::RgbImage, x0: i32, y0: i32, x1: i32, y1: i32, rgb: [u8; 3]) {
    for x in x0..=x1 {
        paint_px(img, x, y0, rgb);
        paint_px(img, x, y1, rgb);
    }
    for y in y0..=y1 {
        paint_px(img, x0, y, rgb);
        paint_px(img, x1, y, rgb);
    }
}

fn draw_som_badge(img: &mut image::RgbImage, x0: i32, y0: i32, id: usize, accent: [u8; 3]) {
    let label = id.to_string();
    let digits: Vec<usize> = label
        .bytes()
        .filter(|b| b.is_ascii_digit())
        .map(|b| (b - b'0') as usize)
        .collect();
    if digits.is_empty() {
        return;
    }
    let scale = 2i32; // Crisp 6x10px glyphs, effortlessly legible at 1024px JPEG q68!
    let glyph_w = 3 * scale;
    let glyph_h = 5 * scale;
    let gap = 2i32;
    let pad_x = 3i32;
    let pad_y = 2i32;
    let bw = pad_x * 2 + (digits.len() as i32) * glyph_w + ((digits.len() as i32) - 1) * gap;
    let bh = pad_y * 2 + glyph_h;
    let bx = x0.clamp(1, (img.width() as i32 - bw - 1).max(1));
    let by = y0.clamp(1, (img.height() as i32 - bh - 1).max(1));

    fill_rect(img, bx, by, bw, bh, [12, 17, 21]);
    draw_rect_outline(img, bx, by, bx + bw - 1, by + bh - 1, accent);

    let mut cx = bx + pad_x;
    for d in digits {
        let rows = BITMAP_DIGITS_3X5[d];
        for (ry, &bits) in rows.iter().enumerate() {
            for rx in 0..3 {
                if (bits & (1 << (2 - rx))) != 0 {
                    fill_rect(
                        img,
                        cx + rx * scale,
                        by + pad_y + (ry as i32) * scale,
                        scale,
                        scale,
                        accent,
                    );
                }
            }
        }
        cx += glyph_w + gap;
    }
}

/// Pure-Rust Set-of-Mark (SoM) overlay (<1.5ms): paints crisp numbered `[1]..[N]` bounding boxes
/// matching COM UIA `element_id`s directly onto the downscaled screenshot so ultra-cheap Vision
/// models (`gemini-4-hydrogen`) can select discrete element IDs with zero coordinate drift!
pub fn draw_som_annotations(
    img: &mut image::RgbImage,
    capture_rect: &MonitorGeometry,
    uia_nodes: &[UiElementNode],
) -> usize {
    if uia_nodes.is_empty() || capture_rect.width <= 0 || capture_rect.height <= 0 {
        return 0;
    }
    let dst_w = img.width() as f64;
    let dst_h = img.height() as f64;
    let src_w = capture_rect.width as f64;
    let src_h = capture_rect.height as f64;
    let mut painted = 0usize;

    let ocr_count = uia_nodes.iter().filter(|n| n.role == "ocr_text").count();
    for el in uia_nodes.iter().take(48) {
        if painted >= 32 {
            break;
        }
        // Never clutter screenshots with boxes over read-only text labels or dense OCR prose!
        if el.role == "text" || (el.role == "ocr_text" && ocr_count > 16) {
            continue;
        }
        let left_phys = el.px_x - el.w / 2;
        let top_phys = el.px_y - el.h / 2;
        let right_phys = left_phys + el.w;
        let bottom_phys = top_phys + el.h;

        // Skip elements outside the captured window/monitor rect
        if right_phys <= capture_rect.left
            || left_phys >= capture_rect.left + capture_rect.width
            || bottom_phys <= capture_rect.top
            || top_phys >= capture_rect.top + capture_rect.height
        {
            continue;
        }
        // Skip full-window container wrappers that add visual clutter without helping targeting
        if el.w as f64 > src_w * 0.72 && el.h as f64 > src_h * 0.72 {
            continue;
        }

        let sx0 = (((left_phys - capture_rect.left) as f64 / src_w) * dst_w).round() as i32;
        let sy0 = (((top_phys - capture_rect.top) as f64 / src_h) * dst_h).round() as i32;
        let sx1 = (((right_phys - capture_rect.left) as f64 / src_w) * dst_w).round() as i32;
        let sy1 = (((bottom_phys - capture_rect.top) as f64 / src_h) * dst_h).round() as i32;

        let cx0 = sx0.clamp(0, img.width() as i32 - 1);
        let cy0 = sy0.clamp(0, img.height() as i32 - 1);
        let cx1 = sx1.clamp(0, img.width() as i32 - 1);
        let cy1 = sy1.clamp(0, img.height() as i32 - 1);
        if cx1 - cx0 < 8 || cy1 - cy0 < 8 {
            continue;
        }

        let accent = match el.role.as_str() {
            "input" | "document" | "select" => [84, 216, 255], // Cyan for text/input fields
            _ => [182, 237, 87],                               // Lime for clickable buttons/links/tabs
        };
        draw_rect_outline(img, cx0, cy0, cx1, cy1, accent);
        draw_som_badge(img, cx0, cy0.saturating_sub(14).max(1), el.id, accent);
        painted += 1;
    }
    painted
}

pub fn normalized_to_pixel(nx: i32, ny: i32, mon: &MonitorGeometry) -> (i32, i32) {
    let cx = nx.clamp(0, 1000) as f64;
    let cy = ny.clamp(0, 1000) as f64;
    let px = mon.left + ((cx / 1000.0) * (mon.width.max(1) as f64)).round() as i32;
    let py = mon.top + ((cy / 1000.0) * (mon.height.max(1) as f64)).round() as i32;
    (px, py)
}

pub fn format_uia_tree_prompt(elements: &[UiElementNode], max_items: usize) -> String {
    if elements.is_empty() {
        return String::new();
    }
    let mut lines = Vec::with_capacity(elements.len().min(max_items) + 1);
    lines.push("Интерактивные элементы активного окна (Windows COM UIAutomation, 0..1000):".to_string());
    for el in elements.iter().take(max_items) {
        let short_name: String = el.name.chars().take(54).collect();
        if el.value.is_empty() {
            lines.push(format!("#{} [{}] \"{}\" ({},{})", el.id, el.role, short_name, el.x, el.y));
        } else {
            let short_val: String = el.value.chars().take(64).collect();
            lines.push(format!("#{} [{}] \"{}\" val=\"{}\" ({},{})", el.id, el.role, short_name, short_val, el.x, el.y));
        }
    }
    lines.join("\n")
}

#[cfg(windows)]
mod imp {
    use super::*;
    use image::codecs::jpeg::JpegEncoder;
    use image::{DynamicImage, RgbImage};
    use std::ffi::c_void;
    use std::mem::size_of;
    use windows::core::{BSTR, VARIANT};
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Dwm::{
        DwmGetWindowAttribute, DwmSetWindowAttribute, DWMSBT_TRANSIENTWINDOW,
        DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    };
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
        GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, ReleaseDC, SelectObject,
        BitBlt, SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        HALFTONE, MONITORINFO, MONITOR_DEFAULTTONEAREST, SRCCOPY,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationCondition, IUIAutomationExpandCollapsePattern,
        IUIAutomationInvokePattern, IUIAutomationScrollItemPattern,
        IUIAutomationSelectionItemPattern, IUIAutomationTextPattern, IUIAutomationTogglePattern,
        IUIAutomationValuePattern, TreeScope_Descendants, UIA_BoundingRectanglePropertyId,
        UIA_ButtonControlTypeId, UIA_CalendarControlTypeId, UIA_CheckBoxControlTypeId,
        UIA_ComboBoxControlTypeId, UIA_ControlTypePropertyId, UIA_DataItemControlTypeId,
        UIA_DocumentControlTypeId, UIA_EditControlTypeId, UIA_ExpandCollapsePatternId,
        UIA_HelpTextPropertyId, UIA_HyperlinkControlTypeId, UIA_InvokePatternId,
        UIA_IsEnabledPropertyId, UIA_IsOffscreenPropertyId, UIA_ListItemControlTypeId,
        UIA_MenuItemControlTypeId, UIA_NamePropertyId, UIA_RadioButtonControlTypeId,
        UIA_ScrollItemPatternId, UIA_SelectionItemPatternId, UIA_SliderControlTypeId,
        UIA_TabItemControlTypeId, UIA_TextControlTypeId, UIA_TextPatternId, UIA_TogglePatternId,
        UIA_TreeItemControlTypeId, UIA_ValuePatternId, UIA_ValueValuePropertyId,
    };
    use windows::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
        KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MOUSEINPUT,
        MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
        MOUSEEVENTF_WHEEL, VIRTUAL_KEY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetAncestor, GetClassNameW, GetCursorPos, GetForegroundWindow,
        GetSystemMetrics, GetWindowLongW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
        IsIconic, IsWindow, IsWindowVisible, SendMessageTimeoutW, SetCursorPos,
        SetForegroundWindow, SetWindowDisplayAffinity, ShowWindow, WindowFromPoint, GA_ROOT,
        GWL_STYLE, SMTO_ABORTIFHUNG, SM_CXSCREEN, SM_CYSCREEN, SW_RESTORE, WDA_EXCLUDEFROMCAPTURE,
        WM_SETTEXT,
    };

    pub fn enable_dpi_awareness() {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
    }

    #[repr(C)]
    struct JobBasicLimitInfo {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    struct JobExtendedLimitInfo {
        basic: JobBasicLimitInfo,
        io_info: [u64; 6],
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    #[repr(C)]
    struct StartupInfoW {
        cb: u32,
        lp_reserved: *mut u16,
        lp_desktop: *mut u16,
        lp_title: *mut u16,
        dw_x: u32,
        dw_y: u32,
        dw_x_size: u32,
        dw_y_size: u32,
        dw_x_count_chars: u32,
        dw_y_count_chars: u32,
        dw_fill_attribute: u32,
        dw_flags: u32,
        w_show_window: u16,
        cb_reserved2: u16,
        lp_reserved2: *mut u8,
        h_std_input: isize,
        h_std_output: isize,
        h_std_error: isize,
    }

    #[repr(C)]
    #[repr(C)]
    struct SecurityAttributes {
        n_length: u32,
        lp_security_descriptor: *mut c_void,
        b_inherit_handle: i32,
    }

    #[repr(C)]
    struct ProcessInformation {
        h_process: isize,
        h_thread: isize,
        dw_process_id: u32,
        dw_thread_id: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateJobObjectW(lp_job_attributes: *const c_void, lp_name: *const u16) -> isize;
        fn SetInformationJobObject(
            h_job: isize,
            info_class: u32,
            lp_info: *const c_void,
            cb_info_length: u32,
        ) -> i32;
        fn AssignProcessToJobObject(h_job: isize, h_process: isize) -> i32;
        fn TerminateJobObject(h_job: isize, u_exit_code: u32) -> i32;
        fn OpenProcess(dw_desired_access: u32, b_inherit_handle: i32, dw_process_id: u32) -> isize;
        fn CloseHandle(h_object: isize) -> i32;
        fn CreatePipe(
            h_read_pipe: *mut isize,
            h_write_pipe: *mut isize,
            lp_pipe_attributes: *const SecurityAttributes,
            n_size: u32,
        ) -> i32;
        fn SetHandleInformation(h_object: isize, dw_mask: u32, dw_flags: u32) -> i32;
        fn WaitForSingleObject(h_handle: isize, dw_milliseconds: u32) -> u32;
        fn GetExitCodeProcess(h_process: isize, lp_exit_code: *mut u32) -> i32;
        fn TerminateProcess(h_process: isize, u_exit_code: u32) -> i32;
        fn QueryFullProcessImageNameW(
            h_process: isize,
            dw_flags: u32,
            lp_exe_name: *mut u16,
            lpdw_size: *mut u32,
        ) -> i32;
        fn GetCurrentThreadId() -> u32;
        fn CreateProcessW(
            lp_application_name: *const u16,
            lp_command_line: *mut u16,
            lp_process_attributes: *const c_void,
            lp_thread_attributes: *const c_void,
            b_inherit_handles: i32,
            dw_creation_flags: u32,
            lp_environment: *const c_void,
            lp_current_directory: *const u16,
            lp_startup_info: *const StartupInfoW,
            lp_process_information: *mut ProcessInformation,
        ) -> i32;
        fn GetFileAttributesW(lp_file_name: *const u16) -> u32;
        fn SetFileAttributesW(lp_file_name: *const u16, dw_file_attributes: u32) -> i32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetWindowThreadProcessId(hwnd: isize, lpdw_process_id: *mut u32) -> u32;
        fn BringWindowToTop(hwnd: isize) -> i32;
        fn AttachThreadInput(id_attach: u32, id_attach_to: u32, f_attach: i32) -> i32;
        fn GetKeyboardState(lp_key_state: *mut u8) -> i32;
        fn SetKeyboardState(lp_key_state: *const u8) -> i32;
        fn PrintWindow(hwnd: isize, hdc_blt: isize, n_flags: u32) -> i32;
        fn ScreenToClient(hwnd: isize, lp_point: *mut POINT) -> i32;
        fn ChildWindowFromPointEx(hwnd_parent: isize, pt: POINT, u_flags: u32) -> isize;
        fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
        fn SetWindowPos(
            hwnd: isize,
            hwnd_insert_after: isize,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            u_flags: u32,
        ) -> i32;
        fn CreateDesktopW(
            lpsz_desktop: *const u16,
            lpsz_device: *const u16,
            p_devmode: *const c_void,
            dw_flags: u32,
            dw_desired_access: u32,
            lpsa: *const c_void,
        ) -> isize;
        fn OpenDesktopW(
            lpsz_desktop: *const u16,
            dw_flags: u32,
            f_inherit: i32,
            dw_desired_access: u32,
        ) -> isize;
        fn SetThreadDesktop(h_desktop: isize) -> i32;
    }

    const HIDDEN_DESKTOP_NAME: &str = "SkydiveBg";
    const HIDDEN_DESKTOP_FULL: &str = "WinSta0\\SkydiveBg";
    const GENERIC_ALL_ACCESS: u32 = 0x1000_0000;
    const STARTF_USESHOWWINDOW_RAW: u32 = 0x0000_0001;
    const SW_SHOWNORMAL_RAW: u16 = 1;

    /// Ensures our kernel-isolated hidden Win32 desktop (`WinSta0\SkydiveBg`) exists.
    /// Processes running on `SkydiveBg` have a physically separate foreground focus queue and Z-order,
    /// making it 100% impossible for them to steal focus, keyboard, or mouse from `WinSta0\Default`!
    pub fn ensure_hidden_desktop() -> Result<isize, String> {
        use std::sync::OnceLock;
        static HDESK: OnceLock<isize> = OnceLock::new();
        let h = *HDESK.get_or_init(|| {
            let wide: Vec<u16> = HIDDEN_DESKTOP_NAME
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            unsafe {
                let existing = OpenDesktopW(wide.as_ptr(), 0, 0, GENERIC_ALL_ACCESS);
                if existing != 0 {
                    return existing;
                }
                CreateDesktopW(
                    wide.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    0,
                    GENERIC_ALL_ACCESS,
                    std::ptr::null(),
                )
            }
        });
        if h == 0 {
            Err("Не удалось создать изолированный фоновый рабочий стол Win32 (CreateDesktopW).".into())
        } else {
            Ok(h)
        }
    }

    /// Runs `f` on a fresh worker thread bound to `WinSta0\SkydiveBg` when `use_hidden == true`,
    /// or directly on the caller's thread (`WinSta0\Default`) when `use_hidden == false`.
    pub fn with_desktop_context<F, R>(use_hidden: bool, f: F) -> R
    where
        F: FnOnce() -> R + Send,
        R: Send,
    {
        if !use_hidden {
            return f();
        }
        let Ok(hdesk) = ensure_hidden_desktop() else {
            return f();
        };
        std::thread::scope(|s| {
            let handle = s.spawn(move || {
                unsafe {
                    let _ = SetThreadDesktop(hdesk);
                }
                f()
            });
            match handle.join() {
                Ok(v) => v,
                Err(payload) => std::panic::resume_unwind(payload),
            }
        })
    }

    /// Sets or clears the Windows `FILE_ATTRIBUTE_HIDDEN` flag on a file/directory via native Win32 API.
    pub fn set_file_hidden(path: &std::path::Path, hidden: bool) -> Result<(), String> {
        const INVALID_FILE_ATTRIBUTES: u32 = 0xFFFF_FFFF;
        const FILE_ATTRIBUTE_HIDDEN: u32 = 0x0000_0002;
        let wide: Vec<u16> = path
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            let cur = GetFileAttributesW(wide.as_ptr());
            if cur == INVALID_FILE_ATTRIBUTES {
                return Err(format!("Файл не найден: {}", path.display()));
            }
            let next = if hidden {
                cur | FILE_ATTRIBUTE_HIDDEN
            } else {
                cur & !FILE_ATTRIBUTE_HIDDEN
            };
            if SetFileAttributesW(wide.as_ptr(), next) == 0 {
                return Err(format!(
                    "Не удалось изменить атрибут скрытости для {}",
                    path.display()
                ));
            }
        }
        Ok(())
    }

    /// Checks whether a top-level window handle truly resides on `WinSta0\SkydiveBg` (NOT `WinSta0\Default`).
    /// Note: Win32 `IsWindow()` is Window-Station-global (returns true across desktops!), whereas
    /// `EnumWindows()` strictly enumerates ONLY windows belonging to the calling thread's desktop.
    pub fn is_window_on_hidden_desktop(hwnd_raw: isize) -> bool {
        if hwnd_raw == 0 {
            return false;
        }
        with_desktop_context(true, || unsafe {
            struct Ctx {
                target: isize,
                found: bool,
            }
            unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
                let ctx = &mut *(lparam.0 as *mut Ctx);
                if hwnd.0 as isize == ctx.target {
                    ctx.found = true;
                    return BOOL(0);
                }
                BOOL(1)
            }
            let mut ctx = Ctx {
                target: hwnd_raw,
                found: false,
            };
            let _ = EnumWindows(Some(enum_cb), LPARAM(&mut ctx as *mut Ctx as isize));
            ctx.found
        })
    }

    /// Finds an open window by title/exe across BOTH `WinSta0\SkydiveBg` (checked first) and `WinSta0\Default`
    /// WITHOUT stealing foreground focus. Returns `(hwnd, label, on_hidden_desktop)`.
    pub fn find_window_any_desktop_no_focus(query: &str) -> Result<(isize, String, bool), String> {
        let q_owned = query.to_string();
        if let Ok((h, label)) = with_desktop_context(true, || find_window_by_title_no_focus(&q_owned)) {
            if h != 0 {
                return Ok((h, label, true));
            }
        }
        let (h, label) = find_window_by_title_no_focus(query)?;
        Ok((h, label, false))
    }

    /// Spawns a Win32 executable directly inside the isolated hidden desktop (`WinSta0\SkydiveBg`).
    /// Zero focus steal, zero window flash, zero cursor movement on the user's active desktop!
    pub fn spawn_process_on_hidden_desktop(command_line: &str) -> Result<u32, String> {
        let _ = ensure_hidden_desktop()?;
        let mut desk_wide: Vec<u16> = HIDDEN_DESKTOP_FULL
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut cmd_wide: Vec<u16> = command_line
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut si: StartupInfoW = unsafe { std::mem::zeroed() };
        si.cb = size_of::<StartupInfoW>() as u32;
        si.lp_desktop = desk_wide.as_mut_ptr();
        si.dw_flags = STARTF_USESHOWWINDOW_RAW;
        si.w_show_window = SW_SHOWNORMAL_RAW;
        let mut pi: ProcessInformation = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            CreateProcessW(
                std::ptr::null(),
                cmd_wide.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                0,
                std::ptr::null(),
                std::ptr::null(),
                &si,
                &mut pi,
            )
        };
        if ok == 0 {
            return Err(format!(
                "Не удалось запустить «{command_line}» на изолированном фоновом рабочем столе."
            ));
        }
        unsafe {
            if pi.h_thread != 0 {
                CloseHandle(pi.h_thread);
            }
            if pi.h_process != 0 {
                CloseHandle(pi.h_process);
            }
        }
        Ok(pi.dw_process_id)
    }

    const STARTF_USESTDHANDLES_RAW: u32 = 0x0000_0100;
    const SW_HIDE_RAW: u16 = 0;
    const CREATE_NO_WINDOW_RAW: u32 = 0x0800_0000;
    const CREATE_UNICODE_ENVIRONMENT_RAW: u32 = 0x0000_0400;
    const HANDLE_FLAG_INHERIT_RAW: u32 = 0x0000_0001;
    const WAIT_TIMEOUT_RAW: u32 = 0x0000_0102;
    const JOB_OBJECT_EXTENDED_LIMIT_INFO_CLASS: u32 = 9;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE_RAW: u32 = 0x2000;

    fn quote_win_arg(arg: &str) -> String {
        if !arg.is_empty() && !arg.chars().any(|c| c == ' ' || c == '\t' || c == '"') {
            return arg.to_string();
        }
        let mut out = String::with_capacity(arg.len() + 2);
        out.push('"');
        let mut bs = 0usize;
        for ch in arg.chars() {
            if ch == '\\' {
                bs += 1;
            } else if ch == '"' {
                for _ in 0..(bs * 2 + 1) {
                    out.push('\\');
                }
                out.push('"');
                bs = 0;
            } else {
                for _ in 0..bs {
                    out.push('\\');
                }
                bs = 0;
                out.push(ch);
            }
        }
        for _ in 0..(bs * 2) {
            out.push('\\');
        }
        out.push('"');
        out
    }

    fn build_windows_cmdline(exe: &std::path::Path, args: &[String]) -> Vec<u16> {
        let mut parts = Vec::with_capacity(args.len() + 1);
        parts.push(quote_win_arg(&exe.display().to_string()));
        for a in args {
            parts.push(quote_win_arg(a));
        }
        parts
            .join(" ")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect()
    }

    fn build_unicode_env_block(extra_envs: &[(String, String)]) -> Vec<u16> {
        let mut merged: Vec<(String, String)> = std::env::vars().collect();
        for (k, v) in extra_envs {
            if let Some(slot) = merged.iter_mut().find(|(ek, _)| ek.eq_ignore_ascii_case(k)) {
                slot.1 = v.clone();
            } else {
                merged.push((k.clone(), v.clone()));
            }
        }
        merged.sort_by(|a, b| a.0.to_ascii_uppercase().cmp(&b.0.to_ascii_uppercase()));
        let mut block: Vec<u16> = Vec::new();
        for (k, v) in merged {
            if k.is_empty() || k.contains('=') {
                continue;
            }
            block.extend(k.encode_utf16());
            block.push('=' as u16);
            block.extend(v.encode_utf16());
            block.push(0);
        }
        if block.is_empty() {
            block.push(0);
        }
        block.push(0);
        block
    }

    fn create_kill_on_close_job() -> isize {
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job != 0 {
                let mut info: JobExtendedLimitInfo = std::mem::zeroed();
                info.basic.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE_RAW;
                let _ = SetInformationJobObject(
                    job,
                    JOB_OBJECT_EXTENDED_LIMIT_INFO_CLASS,
                    &info as *const _ as *const c_void,
                    size_of::<JobExtendedLimitInfo>() as u32,
                );
            }
            job
        }
    }

    /// RAII handle for an ephemeral background daemon isolated on `WinSta0\SkydiveBg`
    /// with a `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Job Object so its entire process tree is reaped on drop.
    pub struct HiddenDesktopChild {
        h_process: isize,
        h_job: isize,
    }

    impl Drop for HiddenDesktopChild {
        fn drop(&mut self) {
            unsafe {
                if self.h_job != 0 {
                    let _ = TerminateJobObject(self.h_job, 1);
                    let _ = CloseHandle(self.h_job);
                    self.h_job = 0;
                }
                if self.h_process != 0 {
                    let _ = TerminateProcess(self.h_process, 1);
                    let _ = CloseHandle(self.h_process);
                    self.h_process = 0;
                }
            }
        }
    }

    /// Launches an ephemeral daemon executable with `CREATE_NO_WINDOW`, `SW_HIDE`, and a
    /// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Job Object so its entire process tree is reaped on drop.
    /// When `hidden_desktop` is true, isolates it on `WinSta0\SkydiveBg`; when false (foreground mode),
    /// inherits the active desktop (`lp_desktop = NULL`) so headless VCL/GUI libraries initialize cleanly.
    pub fn spawn_job_daemon(
        exe: &std::path::Path,
        args: &[String],
        extra_envs: &[(String, String)],
        hidden_desktop: bool,
    ) -> Result<HiddenDesktopChild, String> {
        let mut desk_wide: Vec<u16> = if hidden_desktop {
            let _ = ensure_hidden_desktop()?;
            HIDDEN_DESKTOP_FULL
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect()
        } else {
            Vec::new()
        };
        let mut cmd_wide = build_windows_cmdline(exe, args);
        let env_block = build_unicode_env_block(extra_envs);
        let mut si: StartupInfoW = unsafe { std::mem::zeroed() };
        si.cb = size_of::<StartupInfoW>() as u32;
        if hidden_desktop {
            si.lp_desktop = desk_wide.as_mut_ptr();
        }
        si.dw_flags = STARTF_USESHOWWINDOW_RAW;
        si.w_show_window = SW_HIDE_RAW;
        let mut pi: ProcessInformation = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            CreateProcessW(
                std::ptr::null(),
                cmd_wide.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                CREATE_NO_WINDOW_RAW | CREATE_UNICODE_ENVIRONMENT_RAW,
                env_block.as_ptr() as *const c_void,
                std::ptr::null(),
                &si,
                &mut pi,
            )
        };
        if ok == 0 {
            return Err(format!(
                "Не удалось запустить фоновый процесс «{}».",
                exe.display()
            ));
        }
        let job = create_kill_on_close_job();
        unsafe {
            if job != 0 {
                let _ = AssignProcessToJobObject(job, pi.h_process);
            }
            if pi.h_thread != 0 {
                let _ = CloseHandle(pi.h_thread);
            }
        }
        Ok(HiddenDesktopChild {
            h_process: pi.h_process,
            h_job: job,
        })
    }

    /// Launches an ephemeral daemon executable directly inside kernel-isolated `WinSta0\SkydiveBg`
    /// with `CREATE_NO_WINDOW` and Job Object cleanup.
    #[allow(dead_code)]
    pub fn spawn_hidden_desktop_daemon(
        exe: &std::path::Path,
        args: &[String],
        extra_envs: &[(String, String)],
    ) -> Result<HiddenDesktopChild, String> {
        spawn_job_daemon(exe, args, extra_envs, true)
    }

    /// Kernel-isolated CLI / Python runner: spawns `exe` and its entire descendant tree on
    /// `WinSta0\SkydiveBg` with piped stdout/stderr, hard wall-clock timeout, and Job Object teardown.
    /// Guarantees ZERO focus steals and ZERO stray GUI windows on the user's active desktop!
    pub fn run_process_on_hidden_desktop_with_output(
        exe: &std::path::Path,
        args: &[String],
        extra_envs: &[(String, String)],
        timeout: std::time::Duration,
        label: &str,
    ) -> Result<(i32, String, String), String> {
        use std::io::Read;
        use std::os::windows::io::FromRawHandle;

        let _ = ensure_hidden_desktop()?;
        let sa = SecurityAttributes {
            n_length: size_of::<SecurityAttributes>() as u32,
            lp_security_descriptor: std::ptr::null_mut(),
            b_inherit_handle: 1,
        };
        let (mut out_r, mut out_w, mut err_r, mut err_w) = (0isize, 0isize, 0isize, 0isize);
        unsafe {
            if CreatePipe(&mut out_r, &mut out_w, &sa, 0) == 0 {
                return Err(format!("Ошибка создания stdout pipe для {label}."));
            }
            if CreatePipe(&mut err_r, &mut err_w, &sa, 0) == 0 {
                let _ = CloseHandle(out_r);
                let _ = CloseHandle(out_w);
                return Err(format!("Ошибка создания stderr pipe для {label}."));
            }
            let _ = SetHandleInformation(out_r, HANDLE_FLAG_INHERIT_RAW, 0);
            let _ = SetHandleInformation(err_r, HANDLE_FLAG_INHERIT_RAW, 0);
        }

        let mut desk_wide: Vec<u16> = HIDDEN_DESKTOP_FULL
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut cmd_wide = build_windows_cmdline(exe, args);
        let env_block = build_unicode_env_block(extra_envs);
        let mut si: StartupInfoW = unsafe { std::mem::zeroed() };
        si.cb = size_of::<StartupInfoW>() as u32;
        si.lp_desktop = desk_wide.as_mut_ptr();
        si.dw_flags = STARTF_USESTDHANDLES_RAW | STARTF_USESHOWWINDOW_RAW;
        si.w_show_window = SW_HIDE_RAW;
        si.h_std_input = 0;
        si.h_std_output = out_w;
        si.h_std_error = err_w;

        let mut pi: ProcessInformation = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            CreateProcessW(
                std::ptr::null(),
                cmd_wide.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
                CREATE_NO_WINDOW_RAW | CREATE_UNICODE_ENVIRONMENT_RAW,
                env_block.as_ptr() as *const c_void,
                std::ptr::null(),
                &si,
                &mut pi,
            )
        };
        // Parent must close write ends immediately so EOF fires when child closes them.
        unsafe {
            let _ = CloseHandle(out_w);
            let _ = CloseHandle(err_w);
        }
        if ok == 0 {
            unsafe {
                let _ = CloseHandle(out_r);
                let _ = CloseHandle(err_r);
            }
            return Err(format!("Ошибка запуска {label} на изолированном рабочем столе."));
        }
        let job = create_kill_on_close_job();
        unsafe {
            if job != 0 {
                let _ = AssignProcessToJobObject(job, pi.h_process);
            }
            if pi.h_thread != 0 {
                let _ = CloseHandle(pi.h_thread);
            }
        }

        let t_out = std::thread::spawn(move || {
            let mut f = unsafe { std::fs::File::from_raw_handle(out_r as *mut c_void) };
            let mut buf = Vec::new();
            let _ = f.read_to_end(&mut buf);
            String::from_utf8_lossy(&buf).into_owned()
        });
        let t_err = std::thread::spawn(move || {
            let mut f = unsafe { std::fs::File::from_raw_handle(err_r as *mut c_void) };
            let mut buf = Vec::new();
            let _ = f.read_to_end(&mut buf);
            String::from_utf8_lossy(&buf).into_owned()
        });

        let wait_ms = timeout.as_millis().min(u32::MAX as u128) as u32;
        let wait_res = unsafe { WaitForSingleObject(pi.h_process, wait_ms) };
        if wait_res == WAIT_TIMEOUT_RAW {
            unsafe {
                if job != 0 {
                    let _ = TerminateJobObject(job, 1);
                    let _ = CloseHandle(job);
                }
                let _ = TerminateProcess(pi.h_process, 1);
                let _ = CloseHandle(pi.h_process);
            }
            let _ = t_out.join();
            let _ = t_err.join();
            return Err(format!(
                "Превышен таймаут выполнения {label} ({} с).",
                timeout.as_secs()
            ));
        }

        let mut exit_code: u32 = 0;
        unsafe {
            let _ = GetExitCodeProcess(pi.h_process, &mut exit_code);
            // Reap any detached child GUI/helper processes spawned inside the job so pipes close cleanly & zero orphans remain!
            if job != 0 {
                let _ = TerminateJobObject(job, 0);
                let _ = CloseHandle(job);
            }
            let _ = CloseHandle(pi.h_process);
        }
        let stdout = t_out.join().unwrap_or_default().trim().to_string();
        let stderr = t_err.join().unwrap_or_default().trim().to_string();
        Ok((exit_code as i32, stdout, stderr))
    }

    /// True if `hwnd` is hosted inside Windows UWP `ApplicationFrameHost.exe` (e.g. Calculator, Settings, Clock),
    /// whose XAML Flyout `InvokePattern` internally forces `SetForegroundWindow` on `WinSta0\Default`.
    pub fn is_uwp_frame_window(hwnd_raw: isize) -> bool {
        if hwnd_raw == 0 {
            return false;
        }
        get_window_exe_name(hwnd_raw).eq_ignore_ascii_case("applicationframehost.exe")
    }

    const HWND_BOTTOM_RAW: isize = 1;
    const SWP_NOSIZE_RAW: u32 = 0x0001;
    const SWP_NOMOVE_RAW: u32 = 0x0002;
    const SWP_NOACTIVATE_RAW: u32 = 0x0010;

    /// Pushes `hwnd` behind the user's active window without activating it (for Background Mode app launches).
    #[allow(dead_code)]
    pub fn demote_window_to_background(hwnd: isize) {
        if hwnd == 0 {
            return;
        }
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                HWND_BOTTOM_RAW,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE_RAW | SWP_NOMOVE_RAW | SWP_NOSIZE_RAW,
            );
        }
    }

    const PW_RENDERFULLCONTENT: u32 = 0x0000_0002;
    const CWP_SKIPINVISIBLE: u32 = 0x0001;
    const CWP_SKIPTRANSPARENT: u32 = 0x0004;
    const WM_KEYDOWN: u32 = 0x0100;
    const WM_KEYUP: u32 = 0x0101;
    const WM_CHAR: u32 = 0x0102;
    const WM_MOUSEMOVE: u32 = 0x0200;
    const WM_LBUTTONDOWN: u32 = 0x0201;
    const WM_LBUTTONUP: u32 = 0x0202;
    const WM_LBUTTONDBLCLK: u32 = 0x0203;
    const WM_RBUTTONDOWN: u32 = 0x0204;
    const WM_RBUTTONUP: u32 = 0x0205;
    const WM_MOUSEWHEEL: u32 = 0x020A;
    const BM_CLICK: u32 = 0x00F5;
    const BS_GROUPBOX: i32 = 0x0007;
    const WM_CUT: u32 = 0x0300;
    const WM_COPY: u32 = 0x0301;
    const WM_PASTE: u32 = 0x0302;
    const WM_UNDO: u32 = 0x0304;
    const EM_SETSEL: u32 = 0x00B1;
    const MK_LBUTTON: usize = 0x0001;
    const MK_RBUTTON: usize = 0x0002;

    static LAST_BG_CHILD: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

    fn resolve_bg_typing_target(target_hwnd: isize) -> isize {
        let last = LAST_BG_CHILD.load(std::sync::atomic::Ordering::Relaxed);
        if last != 0 && target_hwnd != 0 {
            unsafe {
                let h = HWND(last as *mut c_void);
                if IsWindow(h).as_bool() {
                    let root = GetAncestor(h, GA_ROOT);
                    if root.0 as isize == target_hwnd || last == target_hwnd {
                        return last;
                    }
                }
            }
        }
        target_hwnd
    }

    fn pack_client_xy(x: i32, y: i32) -> isize {
        let lx = (x as i16 as u16) as usize;
        let ly = (y as i16 as u16) as usize;
        ((ly << 16) | lx) as isize
    }

    /// Walks from `root_hwnd` down to the deepest visible child control under screen `(px_x, px_y)`,
    /// returning `(child_hwnd, client_x, client_y)` WITHOUT activating or stealing focus!
    fn resolve_bg_child_point(root_hwnd: isize, px_x: i32, px_y: i32) -> (isize, i32, i32) {
        if root_hwnd == 0 {
            return (0, px_x, px_y);
        }
        unsafe {
            let mut cur = root_hwnd;
            for _ in 0..12 {
                let mut pt = POINT { x: px_x, y: px_y };
                if ScreenToClient(cur, &mut pt) == 0 {
                    break;
                }
                let child = ChildWindowFromPointEx(
                    cur,
                    pt,
                    CWP_SKIPINVISIBLE | CWP_SKIPTRANSPARENT,
                );
                if child == 0 || child == cur {
                    return (cur, pt.x, pt.y);
                }
                cur = child;
            }
            let mut pt = POINT { x: px_x, y: px_y };
            let _ = ScreenToClient(cur, &mut pt);
            (cur, pt.x, pt.y)
        }
    }

    /// Zero-Steal Background Mouse Click (`PostMessageW`): NEVER moves cursor or steals focus!
    pub fn bg_mouse_click(
        target_hwnd: isize,
        px_x: i32,
        px_y: i32,
        right: bool,
        double: bool,
    ) -> Result<(), String> {
        if target_hwnd == 0 {
            return Err("Нет целевого окна для фонового клика.".into());
        }
        let (child, cx, cy) = resolve_bg_child_point(target_hwnd, px_x, px_y);
        LAST_BG_CHILD.store(child, std::sync::atomic::Ordering::Relaxed);
        // First-Principles Background Win32 Button Dispatch:
        // Native Win32/WinForms Button controls rely on `SetCapture()` during WM_LBUTTONDOWN -> WM_LBUTTONUP,
        // which drops clicks intermittently when the parent window is inactive in the background.
        // For left single-clicks on non-GroupBox Button controls, `BM_CLICK` triggers BN_CLICKED 100%
        // deterministically without SetCapture races and without stealing foreground focus!
        if !right && !double && child != 0 && child != target_hwnd {
            unsafe {
                let mut cls_buf = [0u16; 128];
                let n = GetClassNameW(HWND(child as *mut c_void), &mut cls_buf);
                if n > 0 {
                    let cls = String::from_utf16_lossy(&cls_buf[..n as usize]).to_ascii_lowercase();
                    let is_button_cls = cls == "button" || cls.contains(".button.");
                    if is_button_cls {
                        let style = GetWindowLongW(HWND(child as *mut c_void), GWL_STYLE);
                        if (style & 0x0F) != BS_GROUPBOX {
                            let mut lres: usize = 0;
                            let ok = SendMessageTimeoutW(
                                HWND(child as *mut c_void),
                                BM_CLICK,
                                WPARAM(0),
                                LPARAM(0),
                                SMTO_ABORTIFHUNG,
                                1200,
                                Some(&mut lres),
                            );
                            if ok.0 != 0 {
                                return Ok(());
                            }
                        }
                    }
                }
            }
        }
        let lp = pack_client_xy(cx, cy);
        unsafe {
            let _ = PostMessageW(child, WM_MOUSEMOVE, 0, lp);
            std::thread::sleep(std::time::Duration::from_millis(12));
            if right {
                let _ = PostMessageW(child, WM_RBUTTONDOWN, MK_RBUTTON, lp);
                std::thread::sleep(std::time::Duration::from_millis(28));
                let _ = PostMessageW(child, WM_RBUTTONUP, 0, lp);
            } else {
                let _ = PostMessageW(child, WM_LBUTTONDOWN, MK_LBUTTON, lp);
                std::thread::sleep(std::time::Duration::from_millis(28));
                let _ = PostMessageW(child, WM_LBUTTONUP, 0, lp);
                if double {
                    std::thread::sleep(std::time::Duration::from_millis(45));
                    let _ = PostMessageW(child, WM_LBUTTONDBLCLK, MK_LBUTTON, lp);
                    std::thread::sleep(std::time::Duration::from_millis(24));
                    let _ = PostMessageW(child, WM_LBUTTONUP, 0, lp);
                }
            }
        }
        Ok(())
    }

    /// Zero-Steal 16-Step Smooth Background Drag (`PostMessageW`): drags sliders / draws on canvases
    /// completely behind covered windows WITHOUT moving the user's cursor or stealing focus!
    pub fn bg_mouse_drag(
        target_hwnd: isize,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
    ) -> Result<(), String> {
        if target_hwnd == 0 {
            return Err("Нет целевого окна для фонового перетаскивания.".into());
        }
        let (child, cx1, cy1) = resolve_bg_child_point(target_hwnd, x1, y1);
        let mut pt2 = POINT { x: x2, y: y2 };
        unsafe {
            let _ = ScreenToClient(child, &mut pt2);
            let cx2 = pt2.x;
            let cy2 = pt2.y;
            let lp1 = pack_client_xy(cx1, cy1);
            let _ = PostMessageW(child, WM_MOUSEMOVE, 0, lp1);
            std::thread::sleep(std::time::Duration::from_millis(16));
            let _ = PostMessageW(child, WM_LBUTTONDOWN, MK_LBUTTON, lp1);
            std::thread::sleep(std::time::Duration::from_millis(24));
            let steps = 16i32;
            for s in 1..=steps {
                let t = s as f64 / steps as f64;
                let ix = (cx1 as f64 + (cx2 - cx1) as f64 * t).round() as i32;
                let iy = (cy1 as f64 + (cy2 - cy1) as f64 * t).round() as i32;
                let _ = PostMessageW(child, WM_MOUSEMOVE, MK_LBUTTON, pack_client_xy(ix, iy));
                std::thread::sleep(std::time::Duration::from_millis(12));
            }
            std::thread::sleep(std::time::Duration::from_millis(24));
            let _ = PostMessageW(child, WM_LBUTTONUP, 0, pack_client_xy(cx2, cy2));
        }
        Ok(())
    }

    /// Zero-Steal Background Scroll (`WM_MOUSEWHEEL`) directly to target window!
    pub fn bg_mouse_scroll(target_hwnd: isize, px_x: i32, px_y: i32, delta: i32) -> Result<(), String> {
        if target_hwnd == 0 {
            return Err("Нет целевого окна для фоновой прокрутки.".into());
        }
        let (child, _, _) = resolve_bg_child_point(target_hwnd, px_x, px_y);
        let wp = ((delta as i16 as u16) as usize) << 16;
        let lp = pack_client_xy(px_x, px_y);
        unsafe {
            let _ = PostMessageW(child, WM_MOUSEWHEEL, wp, lp);
        }
        Ok(())
    }

    /// Zero-Steal Background Unicode Typing (`WM_CHAR`) — NEVER touches clipboard or user focus on Default!
    /// When running inside kernel-isolated `WinSta0\SkydiveBg`, focuses `target_hwnd` on THAT hidden desktop
    /// so Chromium/Electron/Notepad editors receive `WM_CHAR` cleanly with 0 steals on `WinSta0\Default`.
    pub fn bg_type_text_ex(
        target_hwnd: isize,
        text: &str,
        on_hidden_desktop: bool,
    ) -> Result<usize, String> {
        if target_hwnd == 0 {
            return Err("Нет целевого окна для фонового ввода текста.".into());
        }
        if on_hidden_desktop {
            unsafe {
                let _ = SetForegroundWindow(HWND(target_hwnd as *mut c_void));
            }
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
        let dest = resolve_bg_typing_target(target_hwnd);
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        let mut count = 0usize;
        unsafe {
            for ch in normalized.chars() {
                if ch == '\n' {
                    let _ = PostMessageW(dest, WM_KEYDOWN, 0x0D, 1);
                    let _ = PostMessageW(dest, WM_CHAR, 0x0D, 1);
                    let _ = PostMessageW(dest, WM_KEYUP, 0x0D, 0xC000_0001u32 as isize);
                    count += 1;
                } else {
                    let mut buf = [0u16; 2];
                    for unit in ch.encode_utf16(&mut buf).iter().copied() {
                        let _ = PostMessageW(dest, WM_CHAR, unit as usize, 1);
                        count += 1;
                    }
                }
            }
        }
        Ok(count)
    }

    pub fn bg_type_text(target_hwnd: isize, text: &str) -> Result<usize, String> {
        bg_type_text_ex(target_hwnd, text, false)
    }

    /// Zero-Steal Background Key / Hotkey (`WM_KEYDOWN`/`WM_KEYUP`) directly to `target_hwnd`!
    /// On kernel-isolated `WinSta0\SkydiveBg`, attaches to the target window's isolated desktop input queue
    /// and sets modifier keyboard state (`Ctrl`/`Shift`/`Alt`) via `SetKeyboardState` so real Chromium/Edge/
    /// VS Code/Notepad hotkeys (`Ctrl+Shift+T`, `Ctrl+D`, `Ctrl+S`, `Ctrl+L`, `Ctrl+W`) execute 100% natively
    /// with ZERO focus steal on the user's active `WinSta0\Default` desktop!
    pub fn bg_send_hotkey_ex(
        target_hwnd: isize,
        combo: &str,
        on_hidden_desktop: bool,
    ) -> Result<(), String> {
        if target_hwnd == 0 {
            return Err("Нет целевого окна для фоновой клавиши.".into());
        }
        let dest = if on_hidden_desktop {
            target_hwnd
        } else {
            resolve_bg_typing_target(target_hwnd)
        };
        let norm_combo = combo.trim().to_ascii_lowercase();
        if !on_hidden_desktop {
            // First-Principles Background Edit Hotkey Dispatch:
            // On WinSta0\Default, physical Ctrl is not held, so posting raw WM_KEYDOWN('A'/'C'/'V'/'X'/'Z')
            // would be translated by TranslateMessage into literal WM_CHAR('a'/'c'/'v'/'x'/'z')!
            // Dispatch native Win32 Edit clipboard/selection messages directly and return immediately.
            let direct_msg: Option<(u32, usize, isize)> = match norm_combo.as_str() {
                "ctrl+a" => Some((EM_SETSEL, 0, -1)),
                "ctrl+c" => Some((WM_COPY, 0, 0)),
                "ctrl+x" => Some((WM_CUT, 0, 0)),
                "ctrl+v" => Some((WM_PASTE, 0, 0)),
                "ctrl+z" => Some((WM_UNDO, 0, 0)),
                _ => None,
            };
            if let Some((msg, wp, lp)) = direct_msg {
                unsafe {
                    let mut lres: usize = 0;
                    let _ = SendMessageTimeoutW(
                        HWND(dest as *mut c_void),
                        msg,
                        WPARAM(wp),
                        LPARAM(lp),
                        SMTO_ABORTIFHUNG,
                        1500,
                        Some(&mut lres),
                    );
                }
                return Ok(());
            }
        }
        let mut vks = Vec::new();
        for part in combo.split('+').filter(|p| !p.trim().is_empty()) {
            let vk = key_name_to_vk(part)
                .ok_or_else(|| format!("Неизвестная клавиша «{part}» в комбинации «{combo}»"))?;
            vks.push(vk);
        }
        if vks.is_empty() {
            return Err("Пустая комбинация клавиш.".into());
        }
        unsafe {
            let mut attached = false;
            let mut cur_tid = 0u32;
            let mut target_tid = 0u32;
            let mut old_kb = [0u8; 256];
            if on_hidden_desktop {
                let _ = SetForegroundWindow(HWND(target_hwnd as *mut c_void));
                target_tid = GetWindowThreadProcessId(target_hwnd, std::ptr::null_mut());
                cur_tid = GetCurrentThreadId();
                if target_tid != 0 && target_tid != cur_tid {
                    attached = AttachThreadInput(cur_tid, target_tid, 1) != 0;
                }
                let _ = GetKeyboardState(old_kb.as_mut_ptr());
                let mut new_kb = old_kb;
                for &vk in &vks {
                    if (vk as usize) < 256 {
                        new_kb[vk as usize] = 0x80;
                    }
                }
                let _ = SetKeyboardState(new_kb.as_ptr());
            }
            for &vk in &vks {
                let _ = PostMessageW(dest, WM_KEYDOWN, vk as usize, 1);
                if vks.len() == 1 && (vk == 0x08 || vk == 0x0D) {
                    let _ = PostMessageW(dest, WM_CHAR, vk as usize, 1);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(if on_hidden_desktop { 45 } else { 16 }));
            for &vk in vks.iter().rev() {
                let _ = PostMessageW(dest, WM_KEYUP, vk as usize, 0xC000_0001u32 as isize);
            }
            if on_hidden_desktop {
                std::thread::sleep(std::time::Duration::from_millis(35));
                let _ = SetKeyboardState(old_kb.as_ptr());
                if attached {
                    let _ = AttachThreadInput(cur_tid, target_tid, 0);
                }
            }
        }
        Ok(())
    }

    pub fn bg_send_hotkey(target_hwnd: isize, combo: &str) -> Result<(), String> {
        bg_send_hotkey_ex(target_hwnd, combo, false)
    }

    fn get_window_exe_name(hwnd_raw: isize) -> String {
        if hwnd_raw == 0 {
            return String::new();
        }
        unsafe {
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd_raw, &mut pid);
            if pid == 0 {
                return String::new();
            }
            // PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
            let h = OpenProcess(0x1000, 0, pid);
            if h == 0 {
                return String::new();
            }
            let mut buf = [0u16; 260];
            let mut sz = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut sz);
            CloseHandle(h);
            if ok == 0 || sz == 0 {
                return String::new();
            }
            let full = String::from_utf16_lossy(&buf[..sz as usize]);
            full.rsplit(['\\', '/']).next().unwrap_or("").to_string()
        }
    }

    /// Bind internal sidecar processes (`cua-driver`, `whisper-server`) to a kernel Job Object
    /// with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` so Windows automatically kills them if our app exits or is force-killed!
    pub fn assign_child_pid_to_cleanup_job(pid: u32) {
        use std::sync::OnceLock;
        static JOB_HANDLE: OnceLock<isize> = OnceLock::new();
        let job = *JOB_HANDLE.get_or_init(|| unsafe {
            let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if h == 0 {
                return 0;
            }
            let mut info: JobExtendedLimitInfo = std::mem::zeroed();
            info.basic.limit_flags = 0x0000_2000; // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            let ok = SetInformationJobObject(
                h,
                9, // JobObjectExtendedLimitInformation
                &info as *const _ as *const c_void,
                size_of::<JobExtendedLimitInfo>() as u32,
            );
            if ok == 0 {
                CloseHandle(h);
                return 0;
            }
            h
        });
        if job == 0 {
            return;
        }
        unsafe {
            // PROCESS_SET_QUOTA (0x0100) | PROCESS_TERMINATE (0x0001)
            let proc_h = OpenProcess(0x0101, 0, pid);
            if proc_h != 0 {
                let _ = AssignProcessToJobObject(job, proc_h);
                CloseHandle(proc_h);
            }
        }
    }

    pub fn apply_liquid_glass_acrylic(hwnd_raw: isize) {
        if hwnd_raw == 0 {
            return;
        }
        let hwnd = HWND(hwnd_raw as *mut c_void);
        unsafe {
            let dark: BOOL = BOOL(1);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark as *const _ as *const c_void,
                size_of::<BOOL>() as u32,
            );
            let corner = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &corner as *const _ as *const c_void,
                size_of::<i32>() as u32,
            );
            // Windows 11 22H2+ native Acrylic real-time background blur!
            let backdrop = DWMSBT_TRANSIENTWINDOW;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                &backdrop as *const _ as *const c_void,
                size_of::<i32>() as u32,
            );
        }
    }

    /// Skydive-grade OS-level capture exclusion (`WDA_EXCLUDEFROMCAPTURE`):
    /// HUD & Overlay stay 100% visible to the user with ZERO flicker while BitBlt/WGC sees straight through them!
    pub fn apply_exclude_from_capture(hwnd_raw: isize) {
        if hwnd_raw == 0 || std::env::var_os("SKYDIVE_ALLOW_CAPTURE").is_some() {
            return;
        }
        unsafe {
            let _ = SetWindowDisplayAffinity(HWND(hwnd_raw as *mut c_void), WDA_EXCLUDEFROMCAPTURE);
        }
    }

    pub fn get_primary_monitor() -> MonitorGeometry {
        unsafe {
            let w = GetSystemMetrics(SM_CXSCREEN).max(1);
            let h = GetSystemMetrics(SM_CYSCREEN).max(1);
            MonitorGeometry {
                left: 0,
                top: 0,
                width: w,
                height: h,
            }
        }
    }

    pub fn get_monitor_for_window(hwnd_raw: isize) -> MonitorGeometry {
        unsafe {
            let hwnd = if hwnd_raw != 0 {
                HWND(hwnd_raw as *mut c_void)
            } else {
                GetForegroundWindow()
            };
            if hwnd.0.is_null() {
                return get_primary_monitor();
            }
            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(hmon, &mut info).as_bool() {
                let r = info.rcMonitor;
                let w = (r.right - r.left).max(1);
                let h = (r.bottom - r.top).max(1);
                return MonitorGeometry {
                    left: r.left,
                    top: r.top,
                    width: w,
                    height: h,
                };
            }
            get_primary_monitor()
        }
    }

    pub fn get_monitor_for_point(x: i32, y: i32) -> MonitorGeometry {
        unsafe {
            let hmon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(hmon, &mut info).as_bool() {
                let r = info.rcMonitor;
                let w = (r.right - r.left).max(1);
                let h = (r.bottom - r.top).max(1);
                return MonitorGeometry {
                    left: r.left,
                    top: r.top,
                    width: w,
                    height: h,
                };
            }
            get_primary_monitor()
        }
    }

    pub fn get_foreground_window() -> (isize, String) {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.0.is_null() {
                return (0, String::new());
            }
            let title = get_window_title(hwnd.0 as isize);
            (hwnd.0 as isize, title)
        }
    }

    pub fn get_window_title(hwnd_raw: isize) -> String {
        if hwnd_raw == 0 {
            return String::new();
        }
        unsafe {
            let hwnd = HWND(hwnd_raw as *mut c_void);
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 {
                return String::new();
            }
            let mut buf = vec![0u16; (len + 1) as usize];
            let copied = GetWindowTextW(hwnd, &mut buf);
            String::from_utf16_lossy(&buf[..copied as usize])
        }
    }

    /// Returns the top-level window title physically located beneath `(px_x, px_y)` on screen.
    /// Used to detect when our own always-on-top HUD overlaps a target click point!
    pub fn window_title_at_point(px_x: i32, px_y: i32) -> String {
        unsafe {
            let h = WindowFromPoint(POINT { x: px_x, y: px_y });
            if h.0.is_null() {
                return String::new();
            }
            let root = GetAncestor(h, GA_ROOT);
            let target = if root.0.is_null() { h } else { root };
            let len = GetWindowTextLengthW(target);
            if len <= 0 {
                return String::new();
            }
            let mut buf = vec![0u16; (len + 1) as usize];
            let copied = GetWindowTextW(target, &mut buf);
            String::from_utf16_lossy(&buf[..copied as usize])
        }
    }

    pub fn restore_foreground_window(hwnd_raw: isize) -> bool {
        if hwnd_raw == 0 {
            return false;
        }
        let hwnd = HWND(hwnd_raw as *mut c_void);
        unsafe {
            if !IsWindow(hwnd).as_bool() {
                return false;
            }
            let was_minimized = IsIconic(hwnd).as_bool();
            if was_minimized {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            if SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd {
                let _ = BringWindowToTop(hwnd_raw);
                if was_minimized {
                    std::thread::sleep(std::time::Duration::from_millis(180));
                }
                return true;
            }
            // Standard Windows 11 foreground-lock unlock (Alt tap + dual AttachThreadInput for fg & target threads)
            let alt_inputs = [
                INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VIRTUAL_KEY(0x12), // VK_MENU
                            wScan: 0,
                            dwFlags: KEYEVENTF_EXTENDEDKEY,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                },
                INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VIRTUAL_KEY(0x12),
                            wScan: 0,
                            dwFlags: KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                },
            ];
            SendInput(&alt_inputs, size_of::<INPUT>() as i32);

            let fg = GetForegroundWindow();
            let fg_tid = if !fg.0.is_null() {
                GetWindowThreadProcessId(fg.0 as isize, std::ptr::null_mut())
            } else {
                0
            };
            let target_tid = GetWindowThreadProcessId(hwnd_raw, std::ptr::null_mut());
            let cur_tid = GetCurrentThreadId();
            let att_fg = fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, 1) != 0;
            let att_tg = target_tid != 0 && target_tid != cur_tid && target_tid != fg_tid && AttachThreadInput(cur_tid, target_tid, 1) != 0;

            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = BringWindowToTop(hwnd_raw);
            let _ = SetForegroundWindow(hwnd);

            if att_tg {
                let _ = AttachThreadInput(cur_tid, target_tid, 0);
            }
            if att_fg {
                let _ = AttachThreadInput(cur_tid, fg_tid, 0);
            }
            let ok = GetForegroundWindow() == hwnd;
            if was_minimized && ok {
                std::thread::sleep(std::time::Duration::from_millis(180));
            }
            ok
        }
    }

    pub fn list_visible_windows(limit: usize) -> Vec<VisibleWindow> {
        struct Ctx {
            out: Vec<VisibleWindow>,
            limit: usize,
        }
        unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let ctx = &mut *(lparam.0 as *mut Ctx);
            if ctx.out.len() >= ctx.limit {
                return BOOL(0);
            }
            if !IsWindowVisible(hwnd).as_bool() {
                return BOOL(1);
            }
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 {
                return BOOL(1);
            }
            let mut buf = vec![0u16; (len + 1) as usize];
            let copied = GetWindowTextW(hwnd, &mut buf);
            let title = String::from_utf16_lossy(&buf[..copied as usize]).trim().to_string();
            if title.is_empty() {
                return BOOL(1);
            }
            let iconic = IsIconic(hwnd).as_bool();
            let mut rect = RECT::default();
            if GetWindowRect(hwnd, &mut rect).is_err() {
                return BOOL(1);
            }
            let w = rect.right - rect.left;
            let h = rect.bottom - rect.top;
            if !iconic && (w < 40 || h < 30) {
                return BOOL(1);
            }
            let exe_name = get_window_exe_name(hwnd.0 as isize);
            ctx.out.push(VisibleWindow {
                hwnd: hwnd.0 as isize,
                title,
                exe_name,
                width: w,
                height: h,
            });
            BOOL(1)
        }
        let mut ctx = Ctx {
            out: Vec::new(),
            limit,
        };
        unsafe {
            let _ = EnumWindows(Some(cb), LPARAM(&mut ctx as *mut Ctx as isize));
        }
        ctx.out
    }

    fn query_exe_aliases(q: &str) -> Vec<&'static str> {
        let mut out = Vec::new();
        if q.contains("telegram") || q.contains("телеграм") || q == "tg" {
            out.push("telegram.exe");
        }
        if q.contains("chrome") || q.contains("хром") {
            out.push("chrome.exe");
        }
        if q.contains("edge") || q.contains("эдж") {
            out.push("msedge.exe");
        }
        if q.contains("yandex") || q.contains("яндекс") {
            out.push("browser.exe");
        }
        if q.contains("excel") || q.contains("эксель") {
            out.push("excel.exe");
        }
        if q.contains("word") || q.contains("ворд") {
            out.push("winword.exe");
        }
        if q.contains("notepad") || q.contains("блокнот") {
            out.push("notepad.exe");
        }
        if q.contains("vscode") || q.contains("vs code") || q.contains("вскод") {
            out.push("code.exe");
        }
        if q.contains("explorer") || q.contains("проводник") {
            out.push("explorer.exe");
        }
        if q.contains("калькулятор") || q.contains("calculator") || q == "calc" || q == "calc.exe" {
            out.push("calculatorapp.exe");
        }
        out
    }

    /// Generalized First-Principles App-Target Pre-Matcher:
    /// Checks if the user's utterance explicitly references an ALREADY-OPEN Windows application
    /// (by executable alias like `Telegram.exe`/`notepad.exe`/`EXCEL.EXE` OR by distinctive open window title!)
    /// so we can pre-focus & scan its live COM UIA tree at t=0 (eliminating an entire LLM round-trip!).
    pub fn find_matching_open_window(utterance: &str) -> Option<VisibleWindow> {
        let q = utterance.trim().to_lowercase().replace('ё', "е");
        if q.is_empty() {
            return None;
        }
        let wins = list_visible_windows(32);
        let exe_aliases = query_exe_aliases(&q);
        if !exe_aliases.is_empty() {
            // Pick the largest matching window by area so small Chrome/app popup bubbles
            // (e.g. "Translate this page?", tooltips) never steal focus from the real main window!
            if let Some(by_exe) = wins
                .iter()
                .filter(|win| {
                    let low_exe = win.exe_name.to_lowercase();
                    !low_exe.is_empty() && exe_aliases.iter().any(|&a| low_exe == a)
                })
                .max_by_key(|w| (w.width.max(0) as i64) * (w.height.max(0) as i64))
                .cloned()
            {
                return Some(by_exe);
            }
        }
        // Dynamic title-prefix matcher for ANY custom/enterprise app (e.g. "DataForge Studio Pro", "Photoshop", "Figma"):
        wins.into_iter()
            .filter_map(|win| {
                let low_t = win.title.to_lowercase().replace('ё', "е");
                let seg = low_t
                    .split(['—', '–', '|'])
                    .next()
                    .unwrap_or(&low_t)
                    .split(" - ")
                    .next()
                    .unwrap_or(&low_t)
                    .trim();
                let seg_len = seg.chars().count();
                if seg_len >= 5
                    && !matches!(seg, "windows" | "desktop" | "google" | "settings" | "chrome" | "новая вкладка")
                    && q.contains(seg)
                {
                    let area = (win.width.max(0) as i64) * (win.height.max(0) as i64);
                    Some((seg_len, area, win))
                } else {
                    None
                }
            })
            .max_by_key(|(seg_len, area, _)| (*seg_len, *area))
            .map(|(_, _, win)| win)
    }

    /// Finds an open window by title/exe WITHOUT stealing foreground focus (for Background Mode!).
    pub fn find_window_by_title_no_focus(query: &str) -> Result<(isize, String), String> {
        let q = query.trim().to_lowercase().replace('ё', "е");
        if q.is_empty() {
            return Err("Пустой заголовок окна.".into());
        }
        let exe_aliases = query_exe_aliases(&q);
        let title_aliases: Vec<&str> = if q == "calc" || q == "calc.exe" || q.contains("калькулятор") || q.contains("calculator") {
            vec!["calculator", "калькулятор", "计算器"]
        } else {
            Vec::new()
        };
        let wins = list_visible_windows(64);
        let matched = wins
            .iter()
            .filter(|win| {
                let low_title = win.title.to_lowercase().replace('ё', "е");
                let low_exe = win.exe_name.to_lowercase();
                let exe_hit = !low_exe.is_empty()
                    && (low_exe.contains(&q) || exe_aliases.iter().any(|&a| low_exe == a));
                let title_hit = low_title.contains(&q)
                    || title_aliases.iter().any(|&ta| low_title.contains(ta));
                title_hit || exe_hit
            })
            .max_by_key(|win| {
                let title_hit = win.title.to_lowercase().replace('ё', "е").contains(&q);
                let area = (win.width.max(0) as i64) * (win.height.max(0) as i64);
                (title_hit, area)
            });
        if let Some(win) = matched {
            let label = if win.exe_name.is_empty() {
                win.title.clone()
            } else {
                format!("{} [{}]", win.title, win.exe_name)
            };
            return Ok((win.hwnd, label));
        }
        Err(format!("Окно «{query}» не найдено среди открытых окон."))
    }

    pub fn focus_window_by_title(query: &str) -> Result<String, String> {
        let (hwnd, label) = find_window_by_title_no_focus(query)?;
        restore_foreground_window(hwnd);
        Ok(label)
    }

    pub fn get_cursor_pos() -> Option<(i32, i32)> {
        unsafe {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_ok() {
                Some((pt.x, pt.y))
            } else {
                None
            }
        }
    }

    pub fn is_vk_down(vk: i32) -> bool {
        unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
    }

    pub fn get_clipboard_text() -> Option<String> {
        const CF_UNICODETEXT: u32 = 13;
        unsafe {
            if OpenClipboard(HWND::default()).is_err() {
                return None;
            }
            let out = GetClipboardData(CF_UNICODETEXT).ok().and_then(|h| {
                if h.0.is_null() {
                    return None;
                }
                let hglob = windows::Win32::Foundation::HGLOBAL(h.0);
                let ptr = GlobalLock(hglob) as *const u16;
                if ptr.is_null() {
                    return None;
                }
                let mut len = 0usize;
                while len < 65_536 && *ptr.add(len) != 0 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(ptr, len);
                let text = String::from_utf16_lossy(slice);
                let _ = GlobalUnlock(hglob);
                Some(text)
            });
            let _ = CloseClipboard();
            out
        }
    }

    pub fn set_clipboard_text(text: &str) -> Result<(), String> {
        const CF_UNICODETEXT: u32 = 13;
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        wide.push(0);
        let bytes_len = wide.len() * 2;
        unsafe {
            if OpenClipboard(HWND::default()).is_err() {
                return Err("Не удалось открыть буфер обмена Windows.".into());
            }
            let _ = EmptyClipboard();
            let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, bytes_len) else {
                let _ = CloseClipboard();
                return Err("Не удалось выделить память под буфер обмена.".into());
            };
            let ptr = GlobalLock(hmem) as *mut u16;
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                let _ = GlobalUnlock(hmem);
            }
            let set_res = SetClipboardData(CF_UNICODETEXT, windows::Win32::Foundation::HANDLE(hmem.0));
            let _ = CloseClipboard();
            set_res.map_err(|e| format!("Ошибка записи в буфер обмена: {e}"))?;
        }
        Ok(())
    }

    /// First-Principles Layout- & IME-Immune Russian/Emoji/Multi-line Typing:
    /// Uses clipboard-preserving atomic `CF_UNICODETEXT` + `Ctrl+V` paste whenever text has
    /// emojis (non-BMP UTF-16 surrogate pairs), newlines, or >12 chars — guaranteeing 100% exact
    /// character order in Telegram Qt / Electron / Chrome / Word / 1C (zero `удивля🙂ют` surrogate
    /// reordering & zero CJK/RU IME collision!) while restoring the user's original clipboard!
    /// Falls back cleanly to surrogate-safe chunked `KEYEVENTF_UNICODE` if clipboard is unavailable.
    pub fn type_russian_text(text: &str) -> Result<usize, String> {
        if text.is_empty() {
            return Ok(0);
        }
        let has_emoji = text.chars().any(|c| (c as u32) > 0xFFFF);
        let has_nl = text.contains('\n') || text.contains('\r');
        let char_count = text.chars().count();

        if has_emoji || has_nl || char_count > 12 {
            let prev_clip = get_clipboard_text();
            let clip_text = text.replace("\r\n", "\n").replace('\r', "\n").replace('\n', "\r\n");
            if set_clipboard_text(&clip_text).is_ok() {
                std::thread::sleep(std::time::Duration::from_millis(18));
                let paste_res = send_hotkey_combo("ctrl+v");
                std::thread::sleep(std::time::Duration::from_millis(75));
                if let Some(old) = prev_clip {
                    let _ = set_clipboard_text(&old);
                }
                if paste_res.is_ok() {
                    return Ok(char_count);
                }
            }
        }

        // Fallback: surrogate-pair-safe chunked KEYEVENTF_UNICODE (never splits UTF-16 surrogates!)
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        let lines: Vec<&str> = normalized.split('\n').collect();
        let mut total_units = 0usize;

        for (line_idx, line) in lines.iter().enumerate() {
            if line_idx > 0 {
                let _ = send_hotkey_combo("shift+enter");
                std::thread::sleep(std::time::Duration::from_millis(12));
                total_units += 1;
            }
            if line.is_empty() {
                continue;
            }
            let units: Vec<u16> = line.encode_utf16().collect();
            let mut pos = 0usize;
            while pos < units.len() {
                let mut end = (pos + 32).min(units.len());
                // Never split a UTF-16 high surrogate (0xD800..=0xDBFF) from its low surrogate!
                if end < units.len() && (0xD800..=0xDBFF).contains(&units[end - 1]) {
                    end -= 1;
                }
                let chunk = &units[pos..end];
                let mut inputs = Vec::with_capacity(chunk.len() * 2);
                for &code_unit in chunk {
                    inputs.push(INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: VIRTUAL_KEY(0),
                                wScan: code_unit,
                                dwFlags: KEYEVENTF_UNICODE,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    });
                    inputs.push(INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: VIRTUAL_KEY(0),
                                wScan: code_unit,
                                dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    });
                }
                unsafe {
                    SendInput(&inputs, size_of::<INPUT>() as i32);
                }
                total_units += chunk.len();
                pos = end;
                if units.len() > 32 {
                    std::thread::sleep(std::time::Duration::from_millis(4));
                }
            }
        }
        Ok(total_units)
    }

    fn key_name_to_vk(name: &str) -> Option<u16> {
        let k = name.trim().to_ascii_lowercase();
        let vk = match k.as_str() {
            "shift" => 0x10,
            "ctrl" | "control" => 0x11,
            "alt" => 0x12,
            "win" | "lwin" | "super" | "meta" => 0x5B,
            "backspace" => 0x08,
            "tab" => 0x09,
            "enter" | "return" => 0x0D,
            "esc" | "escape" => 0x1B,
            "space" => 0x20,
            "pageup" | "pgup" => 0x21,
            "pagedown" | "pgdn" => 0x22,
            "end" => 0x23,
            "home" => 0x24,
            "left" => 0x25,
            "up" => 0x26,
            "right" => 0x27,
            "down" => 0x28,
            "insert" => 0x2D,
            "delete" | "del" => 0x2E,
            "volume_mute" | "mute" => 0xAD,
            "volume_down" => 0xAE,
            "volume_up" => 0xAF,
            "media_next" | "next" => 0xB0,
            "media_prev" | "prev" => 0xB1,
            "media_play_pause" | "play_pause" => 0xB3,
            _ => {
                let bytes = k.as_bytes();
                if bytes.len() == 1 && bytes[0].is_ascii_lowercase() {
                    (bytes[0] - b'a') as u16 + 0x41
                } else if bytes.len() == 1 && bytes[0].is_ascii_digit() {
                    (bytes[0] - b'0') as u16 + 0x30
                } else if let Some(rest) = k.strip_prefix('f') {
                    let num: u16 = rest.parse().ok()?;
                    if (1..=12).contains(&num) {
                        0x6F + num
                    } else {
                        return None;
                    }
                } else {
                    return None;
                }
            }
        };
        Some(vk)
    }

    fn is_extended_vk(vk: u16) -> bool {
        matches!(
            vk,
            0x21..=0x28 | 0x2D | 0x2E | 0x5B | 0xAD..=0xB3
        )
    }

    pub fn send_hotkey_combo(combo: &str) -> Result<(), String> {
        let mut vks = Vec::new();
        for part in combo.split('+').filter(|p| !p.trim().is_empty()) {
            let vk = key_name_to_vk(part)
                .ok_or_else(|| format!("Неизвестная клавиша «{part}» в комбинации «{combo}»"))?;
            vks.push(vk);
        }
        if vks.is_empty() {
            return Err("Пустая комбинация клавиш.".into());
        }
        let mut inputs = Vec::with_capacity(vks.len() * 2);
        for &vk in &vks {
            let flags = if is_extended_vk(vk) {
                KEYEVENTF_EXTENDEDKEY
            } else {
                KEYBD_EVENT_FLAGS(0)
            };
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(vk),
                        wScan: 0,
                        dwFlags: flags,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        for &vk in vks.iter().rev() {
            let flags = if is_extended_vk(vk) {
                KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP
            } else {
                KEYEVENTF_KEYUP
            };
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(vk),
                        wScan: 0,
                        dwFlags: flags,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        unsafe {
            SendInput(&inputs, size_of::<INPUT>() as i32);
        }
        Ok(())
    }

    pub fn mouse_click(px_x: i32, px_y: i32, right: bool, double: bool) -> Result<(), String> {
        unsafe {
            let _ = SetCursorPos(px_x, px_y);
            std::thread::sleep(std::time::Duration::from_millis(16));
            let (down, up) = if right {
                (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP)
            } else {
                (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP)
            };
            let clicks = if double { 2 } else { 1 };
            for i in 0..clicks {
                let down_in = [INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dwFlags: down,
                            ..Default::default()
                        },
                    },
                }];
                let up_in = [INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dwFlags: up,
                            ..Default::default()
                        },
                    },
                }];
                SendInput(&down_in, size_of::<INPUT>() as i32);
                std::thread::sleep(std::time::Duration::from_millis(28));
                SendInput(&up_in, size_of::<INPUT>() as i32);
                if double && i == 0 {
                    std::thread::sleep(std::time::Duration::from_millis(55));
                }
            }
        }
        Ok(())
    }

    /// Smooth 16-step interpolated mouse drag-and-drop with optional held modifier (`shift`|`ctrl`|`alt`).
    #[allow(dead_code)]
    pub fn mouse_drag(x1: i32, y1: i32, x2: i32, y2: i32) -> Result<(), String> {
        mouse_drag_with_modifier(x1, y1, x2, y2, None)
    }

    pub fn mouse_drag_with_modifier(
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        modifier: Option<&str>,
    ) -> Result<(), String> {
        let mod_vk: Option<u16> = modifier.and_then(|m| match m.trim().to_ascii_lowercase().as_str() {
            "shift" | "lshift" => Some(0x10),
            "ctrl" | "control" => Some(0x11),
            "alt" | "menu" => Some(0x12),
            _ => None,
        });
        unsafe {
            let _ = SetCursorPos(x1, y1);
            std::thread::sleep(std::time::Duration::from_millis(24));
            if let Some(vk) = mod_vk {
                let kd = [INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VIRTUAL_KEY(vk),
                            dwFlags: KEYBD_EVENT_FLAGS(0),
                            ..Default::default()
                        },
                    },
                }];
                SendInput(&kd, size_of::<INPUT>() as i32);
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let down_in = [INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dwFlags: MOUSEEVENTF_LEFTDOWN,
                        ..Default::default()
                    },
                },
            }];
            SendInput(&down_in, size_of::<INPUT>() as i32);
            std::thread::sleep(std::time::Duration::from_millis(28));
            let steps = 16i32;
            for s in 1..=steps {
                let t = s as f64 / steps as f64;
                let cx = (x1 as f64 + (x2 - x1) as f64 * t).round() as i32;
                let cy = (y1 as f64 + (y2 - y1) as f64 * t).round() as i32;
                let _ = SetCursorPos(cx, cy);
                std::thread::sleep(std::time::Duration::from_millis(12));
            }
            std::thread::sleep(std::time::Duration::from_millis(28));
            let up_in = [INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dwFlags: MOUSEEVENTF_LEFTUP,
                        ..Default::default()
                    },
                },
            }];
            SendInput(&up_in, size_of::<INPUT>() as i32);
            if let Some(vk) = mod_vk {
                std::thread::sleep(std::time::Duration::from_millis(20));
                let ku = [INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VIRTUAL_KEY(vk),
                            dwFlags: KEYEVENTF_KEYUP,
                            ..Default::default()
                        },
                    },
                }];
                SendInput(&ku, size_of::<INPUT>() as i32);
            }
        }
        Ok(())
    }

    pub fn mouse_scroll(delta: i32) -> Result<(), String> {
        unsafe {
            let input = [INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        mouseData: delta as u32,
                        dwFlags: MOUSEEVENTF_WHEEL,
                        ..Default::default()
                    },
                },
            }];
            SendInput(&input, size_of::<INPUT>() as i32);
        }
        Ok(())
    }

    fn uia_role_label(control_type: i32) -> Option<&'static str> {
        if control_type == UIA_ButtonControlTypeId.0 {
            Some("button")
        } else if control_type == UIA_EditControlTypeId.0 {
            Some("input")
        } else if control_type == UIA_ComboBoxControlTypeId.0 {
            Some("select")
        } else if control_type == UIA_TabItemControlTypeId.0 {
            Some("tab")
        } else if control_type == UIA_MenuItemControlTypeId.0 {
            Some("menu")
        } else if control_type == UIA_ListItemControlTypeId.0 {
            Some("list_item")
        } else if control_type == UIA_DataItemControlTypeId.0 {
            Some("data_item")
        } else if control_type == UIA_CalendarControlTypeId.0 {
            Some("calendar")
        } else if control_type == UIA_TreeItemControlTypeId.0 {
            Some("tree_item")
        } else if control_type == UIA_SliderControlTypeId.0 {
            Some("slider")
        } else if control_type == UIA_HyperlinkControlTypeId.0 {
            Some("link")
        } else if control_type == UIA_CheckBoxControlTypeId.0 {
            Some("checkbox")
        } else if control_type == UIA_RadioButtonControlTypeId.0 {
            Some("radio")
        } else if control_type == UIA_DocumentControlTypeId.0 {
            Some("document")
        } else if control_type == UIA_TextControlTypeId.0 {
            Some("text")
        } else {
            None
        }
    }

    unsafe fn build_interactive_uia_condition(
        automation: &IUIAutomation,
    ) -> Option<IUIAutomationCondition> {
        let types = [
            UIA_ButtonControlTypeId.0,
            UIA_EditControlTypeId.0,
            UIA_ComboBoxControlTypeId.0,
            UIA_TabItemControlTypeId.0,
            UIA_MenuItemControlTypeId.0,
            UIA_ListItemControlTypeId.0,
            UIA_DataItemControlTypeId.0,
            UIA_CalendarControlTypeId.0,
            UIA_TreeItemControlTypeId.0,
            UIA_SliderControlTypeId.0,
            UIA_HyperlinkControlTypeId.0,
            UIA_CheckBoxControlTypeId.0,
            UIA_RadioButtonControlTypeId.0,
            UIA_DocumentControlTypeId.0,
            UIA_TextControlTypeId.0,
        ];
        let mut combined: Option<IUIAutomationCondition> = None;
        for ct in types {
            let v = VARIANT::from(ct);
            let Ok(cond) = automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &v) else {
                continue;
            };
            combined = match combined {
                None => Some(cond),
                Some(prev) => automation.CreateOrCondition(&prev, &cond).ok().or(Some(prev)),
            };
        }
        combined
    }

    fn clean_uia_text(raw: &str) -> String {
        raw.chars()
            .filter(|&c| !matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{FEFF}'))
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Real native Windows COM `IUIAutomation` single-IPC tree crawl (~20-60 ms!).
    /// Scans up to 1,200 cached nodes & applies Viewport-Prioritized Ranking so Chrome web pages
    /// and Word document/dialog controls are NEVER truncated by browser toolbars or Office ribbons!
    pub fn collect_uia_tree(target_hwnd: isize, max_elements: usize) -> (Vec<UiElementNode>, u64) {
        let t0 = Instant::now();
        let mon = get_monitor_for_window(target_hwnd);
        let win_rect = get_window_rect_physical(target_hwnd).unwrap_or_else(|| mon.clone());
        let mut raw_nodes = Vec::new();
        let mut seen: HashSet<(String, i32, i32)> = HashSet::new();

        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let Ok(automation): Result<IUIAutomation, _> =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
            else {
                return (raw_nodes, t0.elapsed().as_millis() as u64);
            };
            let hwnd = if target_hwnd != 0 {
                HWND(target_hwnd as *mut c_void)
            } else {
                GetForegroundWindow()
            };
            if hwnd.0.is_null() {
                return (raw_nodes, t0.elapsed().as_millis() as u64);
            }
            let Ok(root) = automation.ElementFromHandle(hwnd) else {
                return (raw_nodes, t0.elapsed().as_millis() as u64);
            };
            let Ok(cache_req) = automation.CreateCacheRequest() else {
                return (raw_nodes, t0.elapsed().as_millis() as u64);
            };
            let _ = cache_req.AddProperty(UIA_NamePropertyId);
            let _ = cache_req.AddProperty(UIA_ControlTypePropertyId);
            let _ = cache_req.AddProperty(UIA_BoundingRectanglePropertyId);
            let _ = cache_req.AddProperty(UIA_IsEnabledPropertyId);
            let _ = cache_req.AddProperty(UIA_IsOffscreenPropertyId);
            let _ = cache_req.AddProperty(UIA_ValueValuePropertyId);
            let _ = cache_req.AddProperty(UIA_HelpTextPropertyId);

            let Some(filter_cond) = build_interactive_uia_condition(&automation) else {
                return (raw_nodes, t0.elapsed().as_millis() as u64);
            };
            let Ok(found) = root.FindAllBuildCache(TreeScope_Descendants, &filter_cond, &cache_req)
            else {
                return (raw_nodes, t0.elapsed().as_millis() as u64);
            };
            let total = found.Length().unwrap_or(0).min(1500);
            let mut text_pat_probes = 0usize;
            for i in 0..total {
                if raw_nodes.len() >= 420 {
                    break;
                }
                let Ok(el) = found.GetElement(i) else {
                    continue;
                };
                if el.CachedIsOffscreen().map(|b| b.as_bool()).unwrap_or(false) {
                    continue;
                }
                if !el.CachedIsEnabled().map(|b| b.as_bool()).unwrap_or(true) {
                    continue;
                }
                let ct = el.CachedControlType().map(|c| c.0).unwrap_or(0);
                let Some(role) = uia_role_label(ct) else {
                    continue;
                };
                let name = clean_uia_text(
                    &el.CachedName().map(|b| b.to_string()).unwrap_or_default(),
                );
                if name.is_empty() && role != "input" && role != "document" {
                    continue;
                }
                let Ok(rect) = el.CachedBoundingRectangle() else {
                    continue;
                };
                let w = rect.right - rect.left;
                let h = rect.bottom - rect.top;
                if w < 10 || h < 10 {
                    continue;
                }
                let px_x = (rect.left + rect.right) / 2;
                let px_y = (rect.top + rect.bottom) / 2;
                let nx = (((px_x - mon.left) as f64 / mon.width as f64) * 1000.0).round() as i32;
                let ny = (((px_y - mon.top) as f64 / mon.height as f64) * 1000.0).round() as i32;
                if !(0..=1000).contains(&nx) || !(0..=1000).contains(&ny) {
                    continue;
                }
                let label = if name.is_empty() {
                    format!("[{role}]")
                } else {
                    name.chars().take(64).collect()
                };
                let key = (label.to_lowercase(), nx / 8, ny / 8);
                if !seen.insert(key) {
                    continue;
                }
                let value = if matches!(
                    role,
                    "input" | "select" | "document" | "button" | "calendar" | "slider" | "data_item"
                ) {
                    let v_prop = clean_uia_text(
                        &el.GetCachedPropertyValue(UIA_ValueValuePropertyId)
                            .ok()
                            .map(|v| v.to_string())
                            .unwrap_or_default(),
                    );
                    if !v_prop.is_empty() {
                        v_prop.chars().take(80).collect::<String>()
                    } else if matches!(role, "button" | "calendar" | "data_item") {
                        let help = clean_uia_text(
                            &el.CachedHelpText().map(|b| b.to_string()).unwrap_or_default(),
                        );
                        if !help.is_empty() && help.to_lowercase() != name.to_lowercase() {
                            help.chars().take(80).collect::<String>()
                        } else {
                            String::new()
                        }
                    } else if matches!(role, "input" | "select" | "document") && text_pat_probes < 10 {
                        text_pat_probes += 1;
                        el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
                            .ok()
                            .and_then(|tp| tp.DocumentRange().ok())
                            .and_then(|r| r.GetText(96).ok())
                            .map(|b| {
                                b.to_string()
                                    .split_whitespace()
                                    .collect::<Vec<_>>()
                                    .join(" ")
                                    .chars()
                                    .take(80)
                                    .collect::<String>()
                            })
                            .unwrap_or_default()
                    } else {
                        String::new()
                    }
                } else {
                    String::new()
                };
                raw_nodes.push(UiElementNode {
                    id: raw_nodes.len() + 1,
                    role: role.to_string(),
                    name: label,
                    value,
                    x: nx,
                    y: ny,
                    px_x,
                    px_y,
                    w,
                    h,
                });
            }
        }
        let ranked = prioritize_uia_nodes(raw_nodes, &win_rect, max_elements);
        (ranked, t0.elapsed().as_millis() as u64)
    }

    /// Ultra-fast `<2 ms` query of whichever Windows UIA control currently holds keyboard focus!
    pub fn get_focused_element_info() -> Option<FocusedElementInfo> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
            let el = automation.GetFocusedElement().ok()?;
            let ct = el.CurrentControlType().map(|c| c.0).unwrap_or(0);
            let role = uia_role_label(ct).unwrap_or("control").to_string();
            let name = el
                .CurrentName()
                .map(|b| b.to_string())
                .unwrap_or_default()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(64)
                .collect::<String>();
            let mut value = el
                .GetCurrentPropertyValue(UIA_ValueValuePropertyId)
                .ok()
                .map(|v| v.to_string())
                .unwrap_or_default()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(80)
                .collect::<String>();
            if value.is_empty() {
                if let Ok(tp) = el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) {
                    if let Ok(rng) = tp.DocumentRange() {
                        if let Ok(txt) = rng.GetText(96) {
                            value = txt
                                .to_string()
                                .split_whitespace()
                                .collect::<Vec<_>>()
                                .join(" ")
                                .chars()
                                .take(80)
                                .collect();
                        }
                    }
                }
            }
            if name.is_empty() && value.is_empty() {
                return None;
            }
            Some(FocusedElementInfo { role, name, value })
        }
    }

    /// Ultra-fast `<10 ms` 128x72 grayscale thumbnail of the target window.
    /// In `background_only` mode uses `PrintWindow(PW_RENDERFULLCONTENT)` so covered windows verify accurately!
    pub fn capture_window_luma_thumb_ex(target_hwnd: isize, background_only: bool) -> Option<Vec<u8>> {
        const TW: i32 = 128;
        const TH: i32 = 72;
        let rect = get_window_rect_physical(target_hwnd).unwrap_or_else(|| {
            if target_hwnd != 0 {
                get_monitor_for_window(target_hwnd)
            } else {
                get_primary_monitor()
            }
        });
        let src_w = rect.width.max(1);
        let src_h = rect.height.max(1);
        let mut bgra = vec![0u8; (TW * TH * 4) as usize];
        unsafe {
            let screen_dc = GetDC(HWND::default());
            if screen_dc.is_invalid() {
                return None;
            }
            let mem_dc = CreateCompatibleDC(screen_dc);
            let bmp = CreateCompatibleBitmap(screen_dc, TW, TH);
            let old = SelectObject(mem_dc, bmp);
            let _ = SetStretchBltMode(mem_dc, HALFTONE);
            let mut ok = false;
            if background_only && target_hwnd != 0 {
                let mut wr = RECT::default();
                if GetWindowRect(HWND(target_hwnd as *mut c_void), &mut wr).is_ok() {
                    let full_w = (wr.right - wr.left).max(1);
                    let full_h = (wr.bottom - wr.top).max(1);
                    let full_dc = CreateCompatibleDC(screen_dc);
                    let full_bmp = CreateCompatibleBitmap(screen_dc, full_w, full_h);
                    let full_old = SelectObject(full_dc, full_bmp);
                    if PrintWindow(target_hwnd, full_dc.0 as isize, PW_RENDERFULLCONTENT) != 0 {
                        let dx = (rect.left - wr.left).clamp(0, full_w - 1);
                        let dy = (rect.top - wr.top).clamp(0, full_h - 1);
                        let cw = src_w.min(full_w - dx).max(1);
                        let ch = src_h.min(full_h - dy).max(1);
                        ok = StretchBlt(mem_dc, 0, 0, TW, TH, full_dc, dx, dy, cw, ch, SRCCOPY).as_bool();
                    }
                    SelectObject(full_dc, full_old);
                    let _ = DeleteObject(full_bmp);
                    let _ = DeleteDC(full_dc);
                }
            }
            if !ok {
                ok = StretchBlt(
                    mem_dc,
                    0,
                    0,
                    TW,
                    TH,
                    screen_dc,
                    rect.left,
                    rect.top,
                    src_w,
                    src_h,
                    SRCCOPY,
                )
                .as_bool();
            }
            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: TW,
                    biHeight: -TH,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let lines = GetDIBits(
                mem_dc,
                bmp,
                0,
                TH as u32,
                Some(bgra.as_mut_ptr() as *mut c_void),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            SelectObject(mem_dc, old);
            let _ = DeleteObject(bmp);
            let _ = DeleteDC(mem_dc);
            ReleaseDC(HWND::default(), screen_dc);
            if !ok || lines == 0 {
                return None;
            }
        }
        let mut luma = Vec::with_capacity((TW * TH) as usize);
        for px in bgra.chunks_exact(4) {
            let y = ((77u32 * px[2] as u32 + 150u32 * px[1] as u32 + 29u32 * px[0] as u32) >> 8) as u8;
            luma.push(y);
        }
        Some(luma)
    }

    #[allow(dead_code)]
    pub fn capture_window_luma_thumb(target_hwnd: isize) -> Option<Vec<u8>> {
        capture_window_luma_thumb_ex(target_hwnd, false)
    }

    /// Adaptive Visual-Settle Wait (replaces blind fixed sleeps after page loads / UI transitions!):
    /// Exits immediately once the window visually changes AND stabilizes for 2 consecutive 90ms frames!
    pub fn wait_for_visual_settle_ex(target_hwnd: isize, max_ms: u64, background_only: bool) -> u64 {
        let t0 = Instant::now();
        let Some(mut prev) = capture_window_luma_thumb_ex(target_hwnd, background_only) else {
            std::thread::sleep(std::time::Duration::from_millis(max_ms.min(500)));
            return t0.elapsed().as_millis() as u64;
        };
        let mut saw_change = false;
        let mut stable_ticks = 0u8;
        while t0.elapsed().as_millis() < max_ms as u128 {
            std::thread::sleep(std::time::Duration::from_millis(90));
            let Some(cur) = capture_window_luma_thumb_ex(target_hwnd, background_only) else {
                break;
            };
            let diff = luma_diff_percent(&prev, &cur);
            if diff >= 0.6 {
                saw_change = true;
                stable_ticks = 0;
            } else if saw_change {
                stable_ticks += 1;
                if stable_ticks >= 2 {
                    break;
                }
            }
            prev = cur;
        }
        t0.elapsed().as_millis() as u64
    }

    #[allow(dead_code)]
    pub fn wait_for_visual_settle(target_hwnd: isize, max_ms: u64) -> u64 {
        wait_for_visual_settle_ex(target_hwnd, max_ms, false)
    }

    /// Direct COM UIA InvokePattern / SelectionItemPattern / TogglePattern / ExpandCollapsePattern / ValuePattern
    /// execution (background-capable, zero mouse steal!). When `near_px` is supplied, disambiguates duplicate
    /// labels (e.g. two DatePickers or two calendar cells) by picking the control closest to `(px_x, px_y)`!
    pub fn try_uia_invoke_or_set_value_ex(
        target_hwnd: isize,
        element_name: &str,
        near_px: Option<(i32, i32)>,
        set_value: Option<&str>,
        background_only: bool,
    ) -> bool {
        if target_hwnd == 0 || element_name.trim().is_empty() {
            return false;
        }
        // Unbreakable Zero-Steal Invariant: on WinSta0\Default, Windows UWP XAML (`ApplicationFrameHost.exe`)
        // internally calls SetForegroundWindow inside InvokePattern/ExpandCollapsePattern on popups!
        // Refuse activating UWP invocations in background_only mode so the user's keyboard focus is NEVER stolen.
        if background_only && set_value.is_none() && is_uwp_frame_window(target_hwnd) {
            return false;
        }
        let target_norm = clean_uia_text(element_name).to_lowercase();
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let Ok(automation): Result<IUIAutomation, _> =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
            else {
                return false;
            };
            let Ok(root) = automation.ElementFromHandle(HWND(target_hwnd as *mut c_void)) else {
                return false;
            };
            let Some(filter_cond) = build_interactive_uia_condition(&automation) else {
                return false;
            };
            let Ok(found) = root.FindAll(TreeScope_Descendants, &filter_cond) else {
                return false;
            };
            let total = found.Length().unwrap_or(0).min(600);
            let mut best_el: Option<(i64, windows::Win32::UI::Accessibility::IUIAutomationElement)> =
                None;
            for i in 0..total {
                let Ok(el) = found.GetElement(i) else {
                    continue;
                };
                if el.CurrentControlType().map(|c| c.0).unwrap_or(0) == UIA_TextControlTypeId.0 {
                    continue;
                }
                let name = clean_uia_text(
                    &el.CurrentName().map(|b| b.to_string()).unwrap_or_default(),
                )
                .to_lowercase();
                if name != target_norm {
                    continue;
                }
                let dist = if let Some((tx, ty)) = near_px {
                    if let Ok(r) = el.CurrentBoundingRectangle() {
                        let cx = (r.left + r.right) / 2;
                        let cy = (r.top + r.bottom) / 2;
                        ((cx - tx).abs() as i64) + ((cy - ty).abs() as i64)
                    } else {
                        10_000
                    }
                } else {
                    0
                };
                if best_el.as_ref().map(|(d, _)| dist < *d).unwrap_or(true) {
                    best_el = Some((dist, el));
                    if near_px.is_none() || dist <= 16 {
                        break;
                    }
                }
            }
            let Some((_, el)) = best_el else {
                return false;
            };
            if el.CurrentIsOffscreen().map(|b| b.as_bool()).unwrap_or(false) {
                if let Ok(sp) =
                    el.GetCurrentPatternAs::<IUIAutomationScrollItemPattern>(UIA_ScrollItemPatternId)
                {
                    let _ = sp.ScrollIntoView();
                }
            }
            let mut acted = false;
            if let Some(val) = set_value {
                // First-Principles Zero-Focus-Steal Invariant: Windows UIA's built-in `EditProxy::SetValue`
                // internally calls `SetFocus()` which activates the parent window on `WinSta0\Default`!
                // When `background_only` is true and the UIA control owns a native Win32 child HWND
                // (Win32/WinForms/MFC/Delphi/1C Edit controls), deliver UTF-16LE text directly via
                // `SendMessageTimeoutW(WM_SETTEXT)` so the user's active IDE/terminal focus is NEVER stolen.
                if background_only {
                    let mut child_raw = el
                        .CurrentNativeWindowHandle()
                        .map(|h| h.0 as isize)
                        .unwrap_or(0);
                    if child_raw == 0 || child_raw == target_hwnd {
                        if let Ok(r) = el.CurrentBoundingRectangle() {
                            let cx = (r.left + r.right) / 2;
                            let cy = (r.top + r.bottom) / 2;
                            let (resolved, _, _) = resolve_bg_child_point(target_hwnd, cx, cy);
                            if resolved != 0 && resolved != target_hwnd {
                                child_raw = resolved;
                            }
                        }
                    }
                    if child_raw != 0 && child_raw != target_hwnd {
                        let mut wide: Vec<u16> = val.encode_utf16().collect();
                        wide.push(0);
                        let mut lres: usize = 0;
                        let ok = SendMessageTimeoutW(
                            HWND(child_raw as *mut c_void),
                            WM_SETTEXT,
                            WPARAM(0),
                            LPARAM(wide.as_ptr() as isize),
                            SMTO_ABORTIFHUNG,
                            1500,
                            Some(&mut lres),
                        );
                        if ok.0 != 0 && lres != 0 {
                            acted = true;
                        }
                    }
                }
                if !acted {
                    if let Ok(pat) =
                        el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                    {
                        acted = pat.SetValue(&BSTR::from(val)).is_ok();
                    }
                }
            } else if let Ok(pat) =
                el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
            {
                acted = pat.Invoke().is_ok();
            } else if let Ok(pat) = el
                .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
            {
                acted = pat.Select().is_ok();
            } else if let Ok(pat) =
                el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
            {
                acted = pat.Toggle().is_ok();
            } else if let Ok(pat) = el
                .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
            {
                acted = pat.Expand().is_ok();
            }
            return acted;
        }
    }

    #[allow(dead_code)]
    pub fn try_uia_invoke_or_set_value(
        target_hwnd: isize,
        element_name: &str,
        set_value: Option<&str>,
    ) -> bool {
        try_uia_invoke_or_set_value_ex(target_hwnd, element_name, None, set_value, false)
    }

    /// Exact physical bounding rectangle of a visible window (`DWMWA_EXTENDED_FRAME_BOUNDS`
    /// excluding invisible Windows 11 drop-shadow borders, clamped to its monitor).
    pub fn get_window_rect_physical(hwnd_raw: isize) -> Option<MonitorGeometry> {
        if hwnd_raw == 0 {
            return None;
        }
        let hwnd = HWND(hwnd_raw as *mut c_void);
        unsafe {
            if !IsWindow(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                return None;
            }
            let mut rect = RECT::default();
            let dwm_ok = DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                &mut rect as *mut RECT as *mut c_void,
                size_of::<RECT>() as u32,
            )
            .is_ok()
                && (rect.right - rect.left) > 40
                && (rect.bottom - rect.top) > 40;
            if !dwm_ok && GetWindowRect(hwnd, &mut rect).is_err() {
                return None;
            }
            let mon = get_monitor_for_window(hwnd_raw);
            let left = rect.left.clamp(mon.left, mon.left + mon.width);
            let top = rect.top.clamp(mon.top, mon.top + mon.height);
            let right = rect.right.clamp(left, mon.left + mon.width);
            let bottom = rect.bottom.clamp(top, mon.top + mon.height);
            let width = right - left;
            let height = bottom - top;
            if width < 360 || height < 240 {
                return None;
            }
            Some(MonitorGeometry {
                left,
                top,
                width,
                height,
            })
        }
    }

    /// First-Principles Active-Window-Scoped Capture + Pure-Rust Set-of-Mark (`[1]..[N]`) Tagging!
    /// - Crops to the active window's exact physical `RECT` when it occupies <92% of the monitor,
    ///   giving ~2.5x sharper glyphs & eliminating ultrawide/4K coordinate rounding error.
    /// - Stores that exact physical `RECT` in `ScreenCapture.monitor`, so `normalized_to_pixel`
    ///   maps `0..1000` back to global physical pixels with mathematically ZERO DPI/multi-monitor drift!
    /// - Draws crisp numbered Set-of-Mark tags matching COM UIA `element_id`s in <1.5ms.
    pub fn capture_region_with_som_jpeg_b64_ex(
        target_hwnd: isize,
        uia_nodes: &[UiElementNode],
        max_dim: u32,
        jpeg_quality: u8,
        background_only: bool,
    ) -> Result<ScreenCapture, String> {
        let t0 = Instant::now();
        let mon = if target_hwnd != 0 {
            get_monitor_for_window(target_hwnd)
        } else {
            get_primary_monitor()
        };
        let (cap_rect, window_scoped) = if let Some(wr) = get_window_rect_physical(target_hwnd) {
            let mon_area = (mon.width as i64).saturating_mul(mon.height as i64).max(1);
            let win_area = (wr.width as i64).saturating_mul(wr.height as i64);
            // In background mode, ALWAYS scope to the target window so PrintWindow captures it cleanly!
            if background_only || (win_area * 100) / mon_area < 92 {
                (wr, true)
            } else {
                (mon, false)
            }
        } else {
            (mon, false)
        };

        let src_w = cap_rect.width.max(1);
        let src_h = cap_rect.height.max(1);

        let longest = (src_w as u32).max(src_h as u32);
        let (dst_w, dst_h) = if longest > max_dim && max_dim > 0 {
            let scale = max_dim as f64 / longest as f64;
            (
                ((src_w as f64 * scale).round() as i32).max(1),
                ((src_h as f64 * scale).round() as i32).max(1),
            )
        } else {
            (src_w, src_h)
        };

        let mut bgra = vec![0u8; (dst_w * dst_h * 4) as usize];
        unsafe {
            let screen_dc = GetDC(HWND::default());
            if screen_dc.is_invalid() {
                return Err("Не удалось получить контекст экрана Win32 GetDC.".into());
            }
            let mem_dc = CreateCompatibleDC(screen_dc);
            let bmp = CreateCompatibleBitmap(screen_dc, dst_w, dst_h);
            let old = SelectObject(mem_dc, bmp);
            let _ = SetStretchBltMode(mem_dc, HALFTONE);
            let mut blt_ok = false;
            if background_only && target_hwnd != 0 {
                let mut wr = RECT::default();
                if GetWindowRect(HWND(target_hwnd as *mut c_void), &mut wr).is_ok() {
                    let full_w = (wr.right - wr.left).max(1);
                    let full_h = (wr.bottom - wr.top).max(1);
                    let full_dc = CreateCompatibleDC(screen_dc);
                    let full_bmp = CreateCompatibleBitmap(screen_dc, full_w, full_h);
                    let full_old = SelectObject(full_dc, full_bmp);
                    if PrintWindow(target_hwnd, full_dc.0 as isize, PW_RENDERFULLCONTENT) != 0 {
                        let dx = (cap_rect.left - wr.left).clamp(0, full_w - 1);
                        let dy = (cap_rect.top - wr.top).clamp(0, full_h - 1);
                        let cw = src_w.min(full_w - dx).max(1);
                        let ch = src_h.min(full_h - dy).max(1);
                        blt_ok = StretchBlt(mem_dc, 0, 0, dst_w, dst_h, full_dc, dx, dy, cw, ch, SRCCOPY).as_bool();
                    }
                    SelectObject(full_dc, full_old);
                    let _ = DeleteObject(full_bmp);
                    let _ = DeleteDC(full_dc);
                }
            }
            if !blt_ok {
                blt_ok = StretchBlt(
                    mem_dc,
                    0,
                    0,
                    dst_w,
                    dst_h,
                    screen_dc,
                    cap_rect.left,
                    cap_rect.top,
                    src_w,
                    src_h,
                    SRCCOPY,
                )
                .as_bool();
            }
            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: dst_w,
                    biHeight: -dst_h, // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let lines = GetDIBits(
                mem_dc,
                bmp,
                0,
                dst_h as u32,
                Some(bgra.as_mut_ptr() as *mut c_void),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            SelectObject(mem_dc, old);
            let _ = DeleteObject(bmp);
            let _ = DeleteDC(mem_dc);
            ReleaseDC(HWND::default(), screen_dc);
            if !blt_ok || lines == 0 {
                return Err("Ошибка захвата экрана Win32 StretchBlt/GetDIBits.".into());
            }
        }

        let mut rgb = Vec::with_capacity((dst_w * dst_h * 3) as usize);
        for chunk in bgra.chunks_exact(4) {
            rgb.push(chunk[2]);
            rgb.push(chunk[1]);
            rgb.push(chunk[0]);
        }
        let mut img = RgbImage::from_raw(dst_w as u32, dst_h as u32, rgb)
            .ok_or_else(|| "Не удалось собрать RgbImage.".to_string())?;
        let som_count = draw_som_annotations(&mut img, &cap_rect, uia_nodes);
        let dyn_img = DynamicImage::ImageRgb8(img);

        let mut jpeg_bytes = Vec::with_capacity(64 * 1024);
        let mut encoder = JpegEncoder::new_with_quality(&mut jpeg_bytes, jpeg_quality.clamp(45, 92));
        encoder
            .encode_image(&dyn_img)
            .map_err(|e| format!("Ошибка кодирования JPEG: {e}"))?;

        if let Ok(debug_path) = std::env::var("SKYDIVE_DEBUG_SOM_PATH") {
            let p = debug_path.trim();
            if !p.is_empty() {
                let _ = std::fs::write(p, &jpeg_bytes);
            }
        }

        Ok(ScreenCapture {
            jpeg_b64: STANDARD.encode(&jpeg_bytes),
            monitor: cap_rect,
            capture_ms: t0.elapsed().as_millis() as u64,
            window_scoped,
            som_count,
        })
    }

    #[allow(dead_code)]
    pub fn capture_region_with_som_jpeg_b64(
        target_hwnd: isize,
        uia_nodes: &[UiElementNode],
        max_dim: u32,
        jpeg_quality: u8,
    ) -> Result<ScreenCapture, String> {
        capture_region_with_som_jpeg_b64_ex(target_hwnd, uia_nodes, max_dim, jpeg_quality, false)
    }

    pub fn capture_screen_jpeg_b64(max_dim: u32, jpeg_quality: u8) -> Result<ScreenCapture, String> {
        capture_region_with_som_jpeg_b64_ex(0, &[], max_dim, jpeg_quality, false)
    }

    /// Native 1:1 RGB capture of the target window for offline PP-OCRv5.
    /// In `background_only` mode uses `PrintWindow(PW_RENDERFULLCONTENT)` so OCR reads covered windows!
    pub fn capture_window_rgb_ex(
        target_hwnd: isize,
        background_only: bool,
    ) -> Result<(RgbImage, MonitorGeometry, u64), String> {
        let t0 = Instant::now();
        let mon = if target_hwnd != 0 {
            get_monitor_for_window(target_hwnd)
        } else {
            get_primary_monitor()
        };
        let cap_rect = if let Some(wr) = get_window_rect_physical(target_hwnd) {
            let mon_area = (mon.width as i64).saturating_mul(mon.height as i64).max(1);
            let win_area = (wr.width as i64).saturating_mul(wr.height as i64);
            if background_only || (win_area * 100) / mon_area < 95 {
                wr
            } else {
                mon
            }
        } else {
            mon
        };

        let w = cap_rect.width.max(1);
        let h = cap_rect.height.max(1);
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        unsafe {
            let screen_dc = GetDC(HWND::default());
            if screen_dc.is_invalid() {
                return Err("GetDC failed".into());
            }
            let mem_dc = CreateCompatibleDC(screen_dc);
            let bmp = CreateCompatibleBitmap(screen_dc, w, h);
            let old = SelectObject(mem_dc, bmp);
            let mut blt_ok = false;
            if background_only && target_hwnd != 0 {
                let mut wr = RECT::default();
                if GetWindowRect(HWND(target_hwnd as *mut c_void), &mut wr).is_ok() {
                    let full_w = (wr.right - wr.left).max(1);
                    let full_h = (wr.bottom - wr.top).max(1);
                    let full_dc = CreateCompatibleDC(screen_dc);
                    let full_bmp = CreateCompatibleBitmap(screen_dc, full_w, full_h);
                    let full_old = SelectObject(full_dc, full_bmp);
                    if PrintWindow(target_hwnd, full_dc.0 as isize, PW_RENDERFULLCONTENT) != 0 {
                        let dx = (cap_rect.left - wr.left).clamp(0, full_w - 1);
                        let dy = (cap_rect.top - wr.top).clamp(0, full_h - 1);
                        let cw = w.min(full_w - dx).max(1);
                        let ch = h.min(full_h - dy).max(1);
                        blt_ok = BitBlt(mem_dc, 0, 0, cw, ch, full_dc, dx, dy, SRCCOPY).is_ok();
                    }
                    SelectObject(full_dc, full_old);
                    let _ = DeleteObject(full_bmp);
                    let _ = DeleteDC(full_dc);
                }
            }
            if !blt_ok {
                blt_ok = BitBlt(
                    mem_dc,
                    0,
                    0,
                    w,
                    h,
                    screen_dc,
                    cap_rect.left,
                    cap_rect.top,
                    SRCCOPY,
                )
                .is_ok();
            }
            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let lines = GetDIBits(
                mem_dc,
                bmp,
                0,
                h as u32,
                Some(bgra.as_mut_ptr() as *mut c_void),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            SelectObject(mem_dc, old);
            let _ = DeleteObject(bmp);
            let _ = DeleteDC(mem_dc);
            ReleaseDC(HWND::default(), screen_dc);
            if !blt_ok || lines == 0 {
                return Err("BitBlt/GetDIBits failed for OCR capture".into());
            }
        }

        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for chunk in bgra.chunks_exact(4) {
            rgb.push(chunk[2]);
            rgb.push(chunk[1]);
            rgb.push(chunk[0]);
        }
        let img = RgbImage::from_raw(w as u32, h as u32, rgb)
            .ok_or_else(|| "Failed to build RgbImage for OCR".to_string())?;
        Ok((img, cap_rect, t0.elapsed().as_millis() as u64))
    }

    #[allow(dead_code)]
    pub fn capture_window_rgb(target_hwnd: isize) -> Result<(RgbImage, MonitorGeometry, u64), String> {
        capture_window_rgb_ex(target_hwnd, false)
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn enable_dpi_awareness() {}
    pub fn assign_child_pid_to_cleanup_job(_pid: u32) {}
    pub fn apply_liquid_glass_acrylic(_hwnd_raw: isize) {}
    pub fn apply_exclude_from_capture(_hwnd_raw: isize) {}
    pub fn get_primary_monitor() -> MonitorGeometry {
        MonitorGeometry { left: 0, top: 0, width: 1920, height: 1080 }
    }
    pub fn get_monitor_for_window(_hwnd: isize) -> MonitorGeometry { get_primary_monitor() }
    pub fn get_monitor_for_point(_x: i32, _y: i32) -> MonitorGeometry { get_primary_monitor() }
    pub fn get_window_rect_physical(_hwnd: isize) -> Option<MonitorGeometry> { None }
    pub fn get_foreground_window() -> (isize, String) { (0, String::new()) }
    pub fn get_window_title(_hwnd: isize) -> String { String::new() }
    pub fn window_title_at_point(_x: i32, _y: i32) -> String { String::new() }
    pub fn restore_foreground_window(_hwnd: isize) -> bool { false }
    pub fn list_visible_windows(_limit: usize) -> Vec<VisibleWindow> { Vec::new() }
    pub fn find_matching_open_window(_u: &str) -> Option<VisibleWindow> { None }
    pub fn find_window_by_title_no_focus(_q: &str) -> Result<(isize, String), String> { Err("Windows only".into()) }
    pub fn focus_window_by_title(_q: &str) -> Result<String, String> { Err("Windows only".into()) }
    pub fn get_cursor_pos() -> Option<(i32, i32)> { None }
    pub fn is_vk_down(_vk: i32) -> bool { false }
    pub fn get_clipboard_text() -> Option<String> { None }
    pub fn set_clipboard_text(_text: &str) -> Result<(), String> { Err("Windows only".into()) }
    pub fn type_russian_text(_text: &str) -> Result<usize, String> { Err("Windows only".into()) }
    pub fn send_hotkey_combo(_combo: &str) -> Result<(), String> { Err("Windows only".into()) }
    pub fn mouse_click(_x: i32, _y: i32, _r: bool, _d: bool) -> Result<(), String> { Err("Windows only".into()) }
    pub fn mouse_drag(_x1: i32, _y1: i32, _x2: i32, _y2: i32) -> Result<(), String> { Err("Windows only".into()) }
    pub fn mouse_drag_with_modifier(_x1: i32, _y1: i32, _x2: i32, _y2: i32, _m: Option<&str>) -> Result<(), String> { Err("Windows only".into()) }
    pub fn mouse_scroll(_d: i32) -> Result<(), String> { Err("Windows only".into()) }
    pub fn bg_mouse_click(_h: isize, _x: i32, _y: i32, _r: bool, _d: bool) -> Result<(), String> { Err("Windows only".into()) }
    pub fn bg_mouse_drag(_h: isize, _x1: i32, _y1: i32, _x2: i32, _y2: i32) -> Result<(), String> { Err("Windows only".into()) }
    pub fn bg_mouse_scroll(_h: isize, _x: i32, _y: i32, _d: i32) -> Result<(), String> { Err("Windows only".into()) }
    pub fn bg_type_text(_h: isize, _t: &str) -> Result<usize, String> { Err("Windows only".into()) }
    pub fn bg_type_text_ex(_h: isize, _t: &str, _hidden: bool) -> Result<usize, String> { Err("Windows only".into()) }
    pub fn bg_send_hotkey(_h: isize, _c: &str) -> Result<(), String> { Err("Windows only".into()) }
    pub fn bg_send_hotkey_ex(_h: isize, _c: &str, _hidden: bool) -> Result<(), String> { Err("Windows only".into()) }
    pub fn collect_uia_tree(_hwnd: isize, _max: usize) -> (Vec<UiElementNode>, u64) { (Vec::new(), 0) }
    pub fn get_focused_element_info() -> Option<FocusedElementInfo> { None }
    pub fn capture_window_luma_thumb(_hwnd: isize) -> Option<Vec<u8>> { None }
    pub fn capture_window_luma_thumb_ex(_hwnd: isize, _bg: bool) -> Option<Vec<u8>> { None }
    pub fn wait_for_visual_settle(_hwnd: isize, _max: u64) -> u64 { 0 }
    pub fn wait_for_visual_settle_ex(_hwnd: isize, _max: u64, _bg: bool) -> u64 { 0 }
    pub fn try_uia_invoke_or_set_value(_hwnd: isize, _name: &str, _v: Option<&str>) -> bool { false }
    pub fn try_uia_invoke_or_set_value_ex(_hwnd: isize, _name: &str, _px: Option<(i32, i32)>, _v: Option<&str>, _bg: bool) -> bool { false }
    pub fn demote_window_to_background(_hwnd: isize) {}
    pub fn ensure_hidden_desktop() -> Result<isize, String> { Err("Windows only".into()) }
    pub fn with_desktop_context<F, R>(_use_hidden: bool, f: F) -> R where F: FnOnce() -> R + Send, R: Send { f() }
    pub fn set_file_hidden(_path: &std::path::Path, _hidden: bool) -> Result<(), String> { Err("Windows only".into()) }
    pub fn is_window_on_hidden_desktop(_hwnd: isize) -> bool { false }
    pub fn find_window_any_desktop_no_focus(_q: &str) -> Result<(isize, String, bool), String> { Err("Windows only".into()) }
    pub fn spawn_process_on_hidden_desktop(_cmd: &str) -> Result<u32, String> { Err("Windows only".into()) }
    pub struct HiddenDesktopChild;
    pub fn spawn_job_daemon(_exe: &std::path::Path, _args: &[String], _envs: &[(String, String)], _hidden: bool) -> Result<HiddenDesktopChild, String> { Err("Windows only".into()) }
    #[allow(dead_code)]
    pub fn spawn_hidden_desktop_daemon(_exe: &std::path::Path, _args: &[String], _envs: &[(String, String)]) -> Result<HiddenDesktopChild, String> { Err("Windows only".into()) }
    pub fn run_process_on_hidden_desktop_with_output(_exe: &std::path::Path, _args: &[String], _envs: &[(String, String)], _t: std::time::Duration, _l: &str) -> Result<(i32, String, String), String> { Err("Windows only".into()) }
    pub fn is_uwp_frame_window(_hwnd: isize) -> bool { false }
    pub fn capture_region_with_som_jpeg_b64(_h: isize, _n: &[UiElementNode], _m: u32, _q: u8) -> Result<ScreenCapture, String> { Err("Windows only".into()) }
    pub fn capture_region_with_som_jpeg_b64_ex(_h: isize, _n: &[UiElementNode], _m: u32, _q: u8, _bg: bool) -> Result<ScreenCapture, String> { Err("Windows only".into()) }
    pub fn capture_screen_jpeg_b64(_m: u32, _q: u8) -> Result<ScreenCapture, String> { Err("Windows only".into()) }
    pub fn capture_window_rgb(_h: isize) -> Result<(image::RgbImage, MonitorGeometry, u64), String> { Err("Windows only".into()) }
    pub fn capture_window_rgb_ex(_h: isize, _bg: bool) -> Result<(image::RgbImage, MonitorGeometry, u64), String> { Err("Windows only".into()) }
}

pub use imp::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_to_pixel_zero_drift_on_active_window_and_secondary_monitor() {
        let win_rect = MonitorGeometry {
            left: -1400,
            top: 120,
            width: 1000,
            height: 800,
        };
        assert_eq!(normalized_to_pixel(0, 0, &win_rect), (-1400, 120));
        assert_eq!(normalized_to_pixel(500, 500, &win_rect), (-900, 520));
        assert_eq!(normalized_to_pixel(1000, 1000, &win_rect), (-400, 920));
    }

    #[test]
    fn som_annotations_paint_boxes_and_badges_safely() {
        let mut img = image::RgbImage::from_pixel(640, 480, image::Rgb([10, 10, 10]));
        let rect = MonitorGeometry {
            left: 100,
            top: 50,
            width: 1280,
            height: 960,
        };
        let nodes = vec![
            UiElementNode {
                id: 1,
                role: "button".into(),
                name: "Send".into(),
                value: String::new(),
                x: 500,
                y: 500,
                px_x: 740,
                px_y: 530,
                w: 120,
                h: 48,
            },
            UiElementNode {
                id: 2,
                role: "input".into(),
                name: "Message".into(),
                value: String::new(),
                x: 300,
                y: 800,
                px_x: 420,
                px_y: 850,
                w: 400,
                h: 44,
            },
            UiElementNode {
                id: 3,
                role: "document".into(),
                name: "WholeWindow".into(),
                value: String::new(),
                x: 500,
                y: 500,
                px_x: 740,
                px_y: 530,
                w: 1200,
                h: 900,
            },
        ];
        let count = draw_som_annotations(&mut img, &rect, &nodes);
        assert_eq!(count, 2);
        let has_lime = img.pixels().any(|p| p.0 == [182, 237, 87]);
        let has_cyan = img.pixels().any(|p| p.0 == [84, 216, 255]);
        assert!(has_lime && has_cyan, "expected both lime button and cyan input SoM tags");
    }

    #[test]
    fn viewport_prioritized_uia_keeps_chrome_page_inputs_above_100_bookmarks() {
        let win = MonitorGeometry { left: 0, top: 0, width: 1920, height: 1080 };
        let mut nodes = Vec::new();
        // Simulate 100 Chrome top-bar bookmark/tab buttons at y=40..90 (<14% height)
        for i in 0..100 {
            nodes.push(UiElementNode {
                id: i + 1,
                role: "button".into(),
                name: format!("Bookmark {i}"),
                value: String::new(),
                x: (i as i32 * 10) % 1000,
                y: 55,
                px_x: (i as i32 * 18) % 1900,
                px_y: 60,
                w: 80,
                h: 24,
            });
        }
        // Real web-page search input & submit button deep at index 101 & 102
        nodes.push(UiElementNode {
            id: 101,
            role: "input".into(),
            name: "Поиск по сайту".into(),
            value: String::new(),
            x: 500,
            y: 350,
            px_x: 960,
            px_y: 380,
            w: 420,
            h: 44,
        });
        nodes.push(UiElementNode {
            id: 102,
            role: "button".into(),
            name: "Найти".into(),
            value: String::new(),
            x: 740,
            y: 350,
            px_x: 1420,
            px_y: 380,
            w: 96,
            h: 44,
        });
        let ranked = prioritize_uia_nodes(nodes, &win, 24);
        assert!(ranked.len() <= 10 && ranked.len() >= 2, "expected junk bookmarks capped while keeping viewport controls, got {}", ranked.len());
        assert!(ranked.iter().any(|n| n.name == "Поиск по сайту"), "viewport input must never be truncated by bookmarks");
        assert!(ranked.iter().any(|n| n.name == "Найти"), "viewport button must never be truncated by bookmarks");
    }

    #[test]
    fn prioritize_uia_keeps_calendar_data_items_and_result_text_readouts() {
        let win = MonitorGeometry { left: 0, top: 0, width: 800, height: 600 };
        let mut nodes = Vec::new();
        for i in 1..=31 {
            nodes.push(UiElementNode {
                id: i,
                role: "data_item".into(),
                name: format!("January {i}, 2024"),
                value: String::new(),
                x: 200 + ((i as i32 % 7) * 60),
                y: 300 + ((i as i32 / 7) * 60),
                px_x: 160 + ((i as i32 % 7) * 48),
                px_y: 180 + ((i as i32 / 7) * 36),
                w: 40,
                h: 32,
            });
        }
        nodes.push(UiElementNode {
            id: 32,
            role: "text".into(),
            name: "Difference is 230 days".into(),
            value: String::new(),
            x: 200,
            y: 780,
            px_x: 160,
            px_y: 468,
            w: 220,
            h: 28,
        });
        let ranked = prioritize_uia_nodes(nodes, &win, 36);
        assert!(ranked.iter().any(|n| n.name == "January 3, 2024"));
        assert!(ranked.iter().any(|n| n.role == "text" && n.name.contains("230 days")));
    }

    #[test]
    fn hidden_desktop_create_and_enumerate_never_steals_user_foreground() {
        let fg_before = get_foreground_window().0;
        let hdesk = ensure_hidden_desktop().expect("CreateDesktopW SkydiveBg should succeed without UAC");
        assert_ne!(hdesk, 0);
        let wins = with_desktop_context(true, || list_visible_windows(8));
        assert!(wins.len() <= 8);
        let (rc, out, _err) = run_process_on_hidden_desktop_with_output(
            std::path::Path::new("cmd.exe"),
            &["/c".into(), "echo".into(), "SKYDIVE_BG_ISO_OK".into()],
            &[("SKYDIVE_TEST_ENV".into(), "1".into())],
            std::time::Duration::from_secs(10),
            "cmd_test",
        )
        .expect("Hidden desktop process execution should succeed");
        assert_eq!(rc, 0);
        assert_eq!(out, "SKYDIVE_BG_ISO_OK");
        if fg_before != 0 {
            assert!(
                !is_window_on_hidden_desktop(fg_before),
                "A WinSta0\\Default window must NEVER be classified as residing on SkydiveBg!"
            );
        }
        assert_eq!(get_foreground_window().0, fg_before, "Hidden desktop must NEVER change foreground window!");
    }

    #[test]
    fn luma_diff_detects_real_screen_mutation_and_ignores_static_frames() {
        let a = vec![100u8; 128 * 72];
        assert_eq!(luma_diff_percent(&a, &a), 0.0);
        let mut b = a.clone();
        for p in b.iter_mut().take(460) {
            *p = 200; // ~5% of 9216 pixels changed
        }
        let pct = luma_diff_percent(&a, &b);
        assert!(pct > 4.5 && pct < 5.5, "expected ~5% diff, got {pct}");
    }
}
