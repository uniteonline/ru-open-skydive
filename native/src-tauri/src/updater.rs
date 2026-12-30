//! Server Version Checker & Manual/Auto Update Prompt for `ru-skydive`.
//! Checks Modelseed CDN manifest first (works in Russia without VPN), falling back to GitHub Releases.

use crate::config::shared_http_client;
use serde::Serialize;
use std::time::Duration;

pub const MODELSEED_UPDATE_MANIFEST_URL: &str =
    "https://modelseed.dev/downloads/skydive/latest.json";
pub const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/uniteonline/ru-open-skydive/releases/latest";

#[derive(Debug, Clone, Serialize)]
pub struct UpdateCheckResult {
    pub ok: bool,
    pub has_update: bool,
    pub current_version: String,
    pub latest_version: String,
    pub release_notes_ru: String,
    pub download_url: String,
    pub source: String,
    pub message_ru: String,
}

/// Parse `v1.2.3` or `1.2.3-beta` into `(major, minor, patch)`.
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let cleaned = raw.trim().trim_start_matches('v').trim_start_matches('V');
    let core = cleaned.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major: u64 = parts.next()?.parse().ok()?;
    let minor: u64 = parts.next().unwrap_or("0").parse().ok()?;
    let patch: u64 = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(c), Some(n)) => n > c,
        _ => false,
    }
}

fn fetch_manifest_json(url: &str) -> Result<serde_json::Value, String> {
    let client = shared_http_client();
    let resp = client
        .get(url)
        .timeout(Duration::from_secs(6))
        .header("Accept", "application/json")
        .send()
        .map_err(|e| format!("Сетевая ошибка: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    resp.json::<serde_json::Value>()
        .map_err(|e| format!("Некорректный JSON обновления: {e}"))
}

fn extract_update_fields(val: &serde_json::Value) -> Option<(String, String, String)> {
    // Format A: Modelseed manifest { "version": "1.1.0", "notes_ru": "...", "download_url": "..." }
    if let Some(ver) = val.get("version").and_then(|v| v.as_str()) {
        let notes = val
            .get("notes_ru")
            .or_else(|| val.get("notes"))
            .and_then(|v| v.as_str())
            .unwrap_or("Улучшения скорости и стабильности ru-skydive.")
            .trim()
            .to_string();
        let url = val
            .get("download_url")
            .or_else(|| val.get("url"))
            .and_then(|v| v.as_str())
            .unwrap_or("https://modelseed.dev/skydive/")
            .trim()
            .to_string();
        return Some((ver.trim().to_string(), notes, url));
    }

    // Format B: GitHub Releases API { "tag_name": "v1.1.0", "body": "...", "html_url": "...", "assets": [...] }
    if let Some(tag) = val.get("tag_name").and_then(|v| v.as_str()) {
        let notes = val
            .get("body")
            .and_then(|v| v.as_str())
            .unwrap_or("Вышла новая версия ru-skydive.")
            .lines()
            .take(4)
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string();
        let asset_url = val
            .get("assets")
            .and_then(|a| a.as_array())
            .and_then(|arr| {
                arr.iter().find_map(|item| {
                    let name = item.get("name").and_then(|n| n.as_str()).unwrap_or("");
                    if name.ends_with(".exe") || name.ends_with(".msi") {
                        item.get("browser_download_url")
                            .and_then(|u| u.as_str())
                            .map(|s| s.to_string())
                    } else {
                        None
                    }
                })
            });
        let html_url = val
            .get("html_url")
            .and_then(|v| v.as_str())
            .unwrap_or("https://github.com/uniteonline/ru-open-skydive/releases/latest")
            .to_string();
        return Some((tag.trim().to_string(), notes, asset_url.unwrap_or(html_url)));
    }

    None
}

pub fn check_for_updates(current_version: &str) -> UpdateCheckResult {
    let mut sources: Vec<(&str, String)> = Vec::new();
    if let Ok(override_url) = std::env::var("SKYDIVE_UPDATE_URL") {
        let trimmed = override_url.trim().to_string();
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            sources.push(("custom", trimmed));
        }
    }
    sources.push(("modelseed", MODELSEED_UPDATE_MANIFEST_URL.to_string()));
    sources.push(("github", GITHUB_LATEST_RELEASE_URL.to_string()));

    let mut last_err = String::new();
    for (label, url) in sources {
        match fetch_manifest_json(&url) {
            Ok(val) => {
                if let Some((latest, notes, download_url)) = extract_update_fields(&val) {
                    let clean_latest = latest.trim_start_matches('v').to_string();
                    let has_update = is_newer_version(current_version, &clean_latest);
                    let message_ru = if has_update {
                        format!("Доступна новая версия v{clean_latest} (установлена v{current_version}).")
                    } else {
                        format!("У вас актуальная версия v{current_version}.")
                    };
                    return UpdateCheckResult {
                        ok: true,
                        has_update,
                        current_version: current_version.to_string(),
                        latest_version: clean_latest,
                        release_notes_ru: notes,
                        download_url,
                        source: label.to_string(),
                        message_ru,
                    };
                }
            }
            Err(e) => {
                last_err = e;
            }
        }
    }

    UpdateCheckResult {
        ok: false,
        has_update: false,
        current_version: current_version.to_string(),
        latest_version: current_version.to_string(),
        release_notes_ru: String::new(),
        download_url: "https://github.com/uniteonline/ru-open-skydive/releases".to_string(),
        source: "none".to_string(),
        message_ru: format!(
            "Не удалось проверить обновления ({}). Текущая версия: v{current_version}.",
            if last_err.is_empty() { "сервер недоступен" } else { &last_err }
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_v_prefix_and_ordering() {
        assert!(is_newer_version("1.0.0", "1.0.1"));
        assert!(is_newer_version("1.0.0", "v1.1.0"));
        assert!(is_newer_version("1.9.9", "2.0.0"));
        assert!(!is_newer_version("1.0.0", "1.0.0"));
        assert!(!is_newer_version("1.2.0", "1.1.9"));
    }

    #[test]
    fn parses_modelseed_and_github_manifests() {
        let ms = serde_json::json!({
            "version": "1.1.0",
            "notes_ru": "Добавлен DeepSeek-V4.1-Flash-1214 и локальный UIA за 45 мс",
            "download_url": "https://modelseed.dev/downloads/skydive/ru-skydive-1.1.0-setup.exe"
        });
        let (v, n, u) = extract_update_fields(&ms).unwrap();
        assert_eq!(v, "1.1.0");
        assert!(n.contains("1214"));
        assert!(u.ends_with(".exe"));

        let gh = serde_json::json!({
            "tag_name": "v1.2.0",
            "body": "Новая версия",
            "html_url": "https://github.com/uniteonline/ru-open-skydive/releases/tag/v1.2.0",
            "assets": [{ "name": "ru-skydive-setup.exe", "browser_download_url": "https://example.com/setup.exe" }]
        });
        let (v2, _, u2) = extract_update_fields(&gh).unwrap();
        assert_eq!(v2, "v1.2.0");
        assert_eq!(u2, "https://example.com/setup.exe");
    }
}
