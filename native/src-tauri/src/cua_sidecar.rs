//! Persistent MIT `cua-driver.exe` (v0.87.0) Sidecar Manager with 152-FZ PrivacyGuard.
//! Keeps ONE warm `cua-driver mcp` child process alive, locks onto the exact HWND,
//! parses exact window `bounds`, and translates global pixels into scaled `cua-driver` image coords!

use crate::privacy::PrivacyGuard;
use serde::Serialize;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone, Serialize)]
pub struct CuaStatus {
    pub available: bool,
    pub running: bool,
    pub binary_path: String,
    pub version: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowBounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

struct LiveCua {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
    selected_pid: Option<u64>,
}

pub struct CuaSidecarManager {
    binary_path: Option<PathBuf>,
    version: Mutex<String>,
    live: Mutex<Option<LiveCua>>,
}

impl CuaSidecarManager {
    pub fn discover() -> Self {
        let binary_path = find_cua_binary();
        let initial_ver = if binary_path.is_some() {
            "cua-driver 0.87.0".to_string()
        } else {
            String::new()
        };
        Self {
            binary_path,
            version: Mutex::new(initial_ver),
            live: Mutex::new(None),
        }
    }

    pub fn status(&self) -> CuaStatus {
        let running = self.live.lock().ok().map(|g| g.is_some()).unwrap_or(false);
        let version = self.version.lock().map(|v| v.clone()).unwrap_or_default();
        CuaStatus {
            available: self.binary_path.is_some(),
            running,
            binary_path: self
                .binary_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            version,
        }
    }

    pub fn ensure_warm(&self) -> Result<(), String> {
        let mut guard = self.live.lock().map_err(|_| "cua lock poisoned".to_string())?;
        if let Some(ref mut proc) = *guard {
            if proc.child.try_wait().ok().flatten().is_none() {
                return Ok(());
            }
            *guard = None;
        }
        let Some(ref bin) = self.binary_path else {
            return Err("Встроенный cua-driver.exe не найден.".into());
        };

        let mut cmd = Command::new(bin);
        cmd.arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Не удалось запустить cua-driver mcp: {e}"))?;
        crate::win_native::assign_child_pid_to_cleanup_job(child.id());
        let stdin = child.stdin.take().ok_or("No cua stdin")?;
        let stdout = BufReader::new(child.stdout.take().ok_or("No cua stdout")?);

        let mut live = LiveCua {
            child,
            stdin,
            stdout,
            next_id: 1,
            selected_pid: None,
        };
        let init_res = rpc_call(
            &mut live,
            "initialize",
            serde_json::json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "ru-skydive", "version": "1.0.0" }
            }),
        )?;
        if let Some(srv) = init_res.get("serverInfo") {
            let name = srv.get("name").and_then(|v| v.as_str()).unwrap_or("cua-driver");
            let ver = srv.get("version").and_then(|v| v.as_str()).unwrap_or("");
            if !ver.is_empty() {
                if let Ok(mut slot) = self.version.lock() {
                    *slot = format!("{name} {ver}");
                }
            }
        }
        let _ = rpc_notify(&mut live, "notifications/initialized", serde_json::json!({}));
        *guard = Some(live);
        Ok(())
    }

    pub fn call_tool(&self, name: &str, arguments: serde_json::Value) -> Result<serde_json::Value, String> {
        self.ensure_warm()?;
        let mut guard = self.live.lock().map_err(|_| "cua lock poisoned".to_string())?;
        let live = guard.as_mut().ok_or("cua not running")?;
        let res = rpc_call(
            live,
            "tools/call",
            serde_json::json!({ "name": name, "arguments": arguments }),
        );
        if res.is_err() {
            if let Some(mut dead) = guard.take() {
                let _ = dead.child.kill();
            }
        }
        res
    }

    /// Safe 152-FZ filtered list of visible desktop apps exposed by `cua-driver 0.87.0`.
    pub fn list_safe_apps(&self, privacy: &PrivacyGuard) -> Result<Vec<serde_json::Value>, String> {
        let res = self.call_tool("apps", serde_json::json!({}))?;
        let text = extract_mcp_text(&res);
        let items = extract_apps_array_from_text(&text);

        let safe = items
            .into_iter()
            .filter(|item| {
                let title = item
                    .get("title")
                    .or_else(|| item.get("app"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if !privacy.can_capture(title).allowed {
                    return false;
                }
                if let Some(wins) = item.get("windows").and_then(|w| w.as_array()) {
                    for w in wins {
                        let wt = w.get("title").and_then(|v| v.as_str()).unwrap_or("");
                        if !privacy.can_capture(wt).allowed {
                            return false;
                        }
                    }
                }
                true
            })
            .collect();
        Ok(safe)
    }

    fn select_target_app(
        &self,
        target_hwnd: isize,
        window_title: &str,
        privacy: &PrivacyGuard,
    ) -> Result<(u64, Option<u64>), String> {
        let apps = self.list_safe_apps(privacy)?;
        let title_low = window_title.to_lowercase();
        let matched = apps.iter().find_map(|item| {
            let pid = item.get("pid").and_then(|v| v.as_u64())?;
            let wid = item.get("window_id").and_then(|v| v.as_i64()).unwrap_or(0);
            if target_hwnd != 0 && wid == target_hwnd as i64 {
                return Some((pid, Some(wid as u64)));
            }
            if let Some(wins) = item.get("windows").and_then(|w| w.as_array()) {
                for w in wins {
                    if target_hwnd != 0
                        && w.get("window_id").and_then(|v| v.as_i64()) == Some(target_hwnd as i64)
                    {
                        return Some((pid, Some(target_hwnd as u64)));
                    }
                }
            }
            let t = item.get("title").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
            if !title_low.is_empty() && !t.is_empty() && (t.contains(&title_low) || title_low.contains(&t)) {
                return Some((pid, if wid > 0 { Some(wid as u64) } else { None }));
            }
            None
        });
        let Some((pid, matched_wid)) = matched else {
            return Err("Целевое окно не найдено в списке cua-driver.".into());
        };

        let need_select = self
            .live
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|l| l.selected_pid != Some(pid)))
            .unwrap_or(true);
        if need_select {
            let _ = self.call_tool("apps", serde_json::json!({ "select": pid }))?;
            if let Ok(mut g) = self.live.lock() {
                if let Some(ref mut l) = *g {
                    l.selected_pid = Some(pid);
                }
            }
        }
        Ok((pid, matched_wid))
    }

    fn acquire_view(
        &self,
        matched_wid: Option<u64>,
        max_width: u32,
    ) -> Result<(u64, Option<WindowBounds>), String> {
        let mut args = serde_json::json!({
            "image_only": true,
            "format": "jpeg",
            "max_width": max_width,
            "quality": 60
        });
        if let Some(wid) = matched_wid {
            args["window"] = serde_json::json!(wid);
        }
        let view_res = self.call_tool("computer", args)?;
        let view_id = view_res
            .pointer("/_meta/ai.cua~1live/view")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| "cua-driver не вернул view id.".to_string())?;
        let active_wid = view_res
            .pointer("/_meta/ai.cua~1live/window")
            .and_then(|v| v.as_u64())
            .or(matched_wid);
        let text = extract_mcp_text(&view_res);
        let bounds = extract_window_bounds(&text, active_wid);
        Ok((view_id, bounds))
    }

    /// Real `cua-driver v0.87.0` background click with accurate window-bounds coordinate translation!
    pub fn background_click(
        &self,
        target_hwnd: isize,
        window_title: &str,
        privacy: &PrivacyGuard,
        click_kind: &str,
        px_x: i32,
        px_y: i32,
    ) -> Result<serde_json::Value, String> {
        let verdict = privacy.can_capture(window_title);
        if !verdict.allowed {
            return Err(verdict.reason_ru);
        }
        const MAX_W: u32 = 1280;
        let (_pid, matched_wid) = self.select_target_app(target_hwnd, window_title, privacy)?;
        let (view_id, bounds) = self.acquire_view(matched_wid, MAX_W)?;
        let Some(b) = bounds else {
            return Err("Не удалось получить границы окна cua-driver для пересчёта координат.".into());
        };
        let (img_x, img_y) = screen_px_to_cua_image_point(px_x, px_y, b, MAX_W)
            .ok_or_else(|| "Точка клика вне границ окна cua-driver.".to_string())?;

        let op_key = match click_kind {
            "double_click" => "double_click",
            "right_click" => "right_click",
            _ => "click",
        };
        let res = self.call_tool(
            "computer",
            serde_json::json!({
                "view": view_id,
                "wait_ms": 180,
                "actions": [{ op_key: { "point": [img_x, img_y] } }]
            }),
        )?;
        if res.get("isError").and_then(|v| v.as_bool()).unwrap_or(false) {
            return Err(extract_mcp_text(&res));
        }
        Ok(res)
    }

    /// Real `cua-driver v0.87.0` background click by semantic control name (zero mouse movement!).
    pub fn background_click_by_name(
        &self,
        target_hwnd: isize,
        window_title: &str,
        privacy: &PrivacyGuard,
        element_name: &str,
    ) -> Result<serde_json::Value, String> {
        let verdict = privacy.can_capture(window_title);
        if !verdict.allowed {
            return Err(verdict.reason_ru);
        }
        let (_pid, matched_wid) = self.select_target_app(target_hwnd, window_title, privacy)?;
        let (view_id, _) = self.acquire_view(matched_wid, 1280)?;
        let res = self.call_tool(
            "computer",
            serde_json::json!({
                "view": view_id,
                "wait_ms": 180,
                "actions": [{ "click": { "name": element_name } }]
            }),
        )?;
        if res.get("isError").and_then(|v| v.as_bool()).unwrap_or(false) {
            return Err(extract_mcp_text(&res));
        }
        Ok(res)
    }

    pub fn shutdown(&self) {
        if let Ok(mut guard) = self.live.lock() {
            if let Some(mut live) = guard.take() {
                let _ = live.child.kill();
            }
        }
    }
}

impl Drop for CuaSidecarManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Translate global multi-monitor pixel `(px_x, px_y)` to `cua-driver` window-image coordinates.
pub fn screen_px_to_cua_image_point(
    px_x: i32,
    px_y: i32,
    b: WindowBounds,
    max_width: u32,
) -> Option<(i32, i32)> {
    if b.width <= 0 || b.height <= 0 {
        return None;
    }
    let rel_x = px_x - b.x;
    let rel_y = px_y - b.y;
    if rel_x < 0 || rel_y < 0 || rel_x > b.width || rel_y > b.height {
        return None;
    }
    let scale = if b.width as u32 > max_width && max_width > 0 {
        max_width as f64 / b.width as f64
    } else {
        1.0
    };
    let ix = (rel_x as f64 * scale).round() as i32;
    let iy = (rel_y as f64 * scale).round() as i32;
    Some((ix.max(0), iy.max(0)))
}

/// Extract window bounds from `cua-driver v0.87.0` text (`Windows: {"19926712":{"bounds":{"height":748,"width":1910,"x":2565,"y":104},...}}`).
pub fn extract_window_bounds(text: &str, target_wid: Option<u64>) -> Option<WindowBounds> {
    let marker = "Windows:";
    let pos = text.find(marker)?;
    let rest = &text[pos + marker.len()..];
    let brace = rest.find('{')?;
    let json_slice = extract_balanced_object(&rest[brace..])?;
    let map: serde_json::Value = serde_json::from_str(json_slice).ok()?;
    let obj = map.as_object()?;
    let entry = target_wid
        .and_then(|wid| obj.get(&wid.to_string()))
        .or_else(|| obj.values().next())?;
    let b = entry.get("bounds")?;
    Some(WindowBounds {
        x: b.get("x")?.as_i64()? as i32,
        y: b.get("y")?.as_i64()? as i32,
        width: b.get("width")?.as_i64()? as i32,
        height: b.get("height")?.as_i64()? as i32,
    })
}

fn extract_balanced_object(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut escaped = false;
    for (idx, &b) in bytes.iter().enumerate() {
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&text[..=idx]);
                }
            }
            _ => {}
        }
    }
    None
}

fn extract_apps_array_from_text(text: &str) -> Vec<serde_json::Value> {
    if let Ok(serde_json::Value::Array(arr)) = serde_json::from_str::<serde_json::Value>(text.trim()) {
        return arr;
    }
    let Some(start) = text.find('[') else {
        return Vec::new();
    };
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut escaped = false;
    for (idx, &b) in bytes[start..].iter().enumerate() {
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    let slice = &text[start..=start + idx];
                    if let Ok(serde_json::Value::Array(arr)) = serde_json::from_str(slice) {
                        return arr;
                    }
                    break;
                }
            }
            _ => {}
        }
    }
    Vec::new()
}

fn rpc_notify(live: &mut LiveCua, method: &str, params: serde_json::Value) -> Result<(), String> {
    let msg = serde_json::json!({ "jsonrpc": "2.0", "method": method, "params": params });
    writeln!(live.stdin, "{msg}").map_err(|e| e.to_string())?;
    live.stdin.flush().map_err(|e| e.to_string())
}

fn rpc_call(live: &mut LiveCua, method: &str, params: serde_json::Value) -> Result<serde_json::Value, String> {
    let id = live.next_id;
    live.next_id += 1;
    let req = serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    });
    writeln!(live.stdin, "{req}").map_err(|e| format!("cua write err: {e}"))?;
    live.stdin.flush().map_err(|e| format!("cua flush err: {e}"))?;

    for _ in 0..32 {
        let mut line = String::new();
        let n = live
            .stdout
            .read_line(&mut line)
            .map_err(|e| format!("cua read err: {e}"))?;
        if n == 0 {
            return Err("cua-driver EOF".into());
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        if val.get("id").and_then(|v| v.as_u64()) == Some(id) {
            if let Some(err) = val.get("error") {
                return Err(format!("cua-driver error: {err}"));
            }
            return Ok(val.get("result").cloned().unwrap_or(serde_json::Value::Null));
        }
    }
    Err("cua-driver response timeout".into())
}

fn extract_mcp_text(res: &serde_json::Value) -> String {
    res.get("content")
        .and_then(|c| c.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.get("text").and_then(|t| t.as_str()))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

fn find_cua_binary() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for name in [
                "cua-driver.exe",
                "cua-driver-x86_64-pc-windows-msvc.exe",
                "binaries/cua-driver-x86_64-pc-windows-msvc.exe",
                "../../binaries/cua-driver-x86_64-pc-windows-msvc.exe",
            ] {
                let cand = dir.join(name);
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }
    let dev_cand = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("binaries")
        .join("cua-driver-x86_64-pc-windows-msvc.exe");
    if dev_cand.is_file() {
        return Some(dev_cand);
    }
    which::which("cua-driver").ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cua_087_apps_text_envelope() {
        let sample = r#"Apps with visible windows, frontmost first: [{"app":"chrome.exe","pid":123,"title":"Ozon [скидки]"},{"app":"Code.exe","pid":456,"title":"VS Code"}]. Selected: none."#;
        let arr = extract_apps_array_from_text(sample);
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["pid"], 123);
        assert_eq!(arr[1]["app"], "Code.exe");
    }

    #[test]
    fn translates_multi_monitor_screen_px_to_cua_image_coords() {
        let txt = r#"Windows: {"19926712":{"bounds":{"height":748,"width":1910,"x":2565,"y":104},"title":"Untitled - Notepad"}}"#;
        let b = extract_window_bounds(txt, Some(19926712)).unwrap();
        assert_eq!(b, WindowBounds { x: 2565, y: 104, width: 1910, height: 748 });
        // Center of the secondary-monitor Notepad window should map to ~ (640, 251) at max_width=1280
        let (ix, iy) = screen_px_to_cua_image_point(2565 + 955, 104 + 374, b, 1280).unwrap();
        assert_eq!(ix, 640);
        assert!((iy - 251).abs() <= 1);
        // Out-of-window point returns None
        assert!(screen_px_to_cua_image_point(100, 100, b, 1280).is_none());
    }
}
