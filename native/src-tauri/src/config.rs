use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

static MODELSEED_USE_FALLBACK_ORIGIN: AtomicBool = AtomicBool::new(false);

pub const MODELSEED_RU_ORIGIN: &str = "https://ruapi.modelseed.dev";
pub const MODELSEED_GLOBAL_ORIGIN: &str = "https://api.modelseed.dev";
pub const DEFAULT_OLLAMA_URL: &str = "http://localhost:11434";

// Verified live on console.modelseed.dev/api/pricing & 7-image benchmarked via Modelseed:
// - DeepSeek-V4.1-Flash-1214 (thinking disabled + SSE stream): ~0.164/0.658 (off-peak 0.082/0.329) fast planning & Russian JSON
// - Doubao-Seed-2.1-lite (detail=high, thinking=disabled, effort=minimal @ 640px q58): ~0.155/0.525 (~0.019 RUB/shot, ~2.5s, ±3.5/1000 px!)
pub const DEFAULT_FAST_MODEL: &str = "DeepSeek-V4.1-Flash-1214";
pub const DEFAULT_SYS2_MODEL: &str = "gemini-4-hydrogen";
pub const DEFAULT_VISION_MODEL: &str = "Doubao-Seed-2.1-lite";
pub const DEFAULT_AUDIO_MODEL: &str = "gemini-4-hydrogen";

pub const MODELSEED_FAST_MODELS: &[(&str, &str)] = &[
    ("DeepSeek-V4.1-Flash-1214", "Новейший и самый быстрый DeepSeek V4.1 (рек.)"),
    ("deepseek-v4-1-flash", "Стабильный DeepSeek V4.1 Flash (~0,02 ₽)"),
    ("gemini-4-hydrogen", "Сверхбыстрый мультимодальный Gemini"),
    ("qwen3.8-flash", "Быстрый Qwen 3.8 Flash"),
    ("gpt-6.3-astra", "Флагман OpenAI"),
    ("deepseek-v4-pro", "Глубокое рассуждение DeepSeek V4 Pro"),
];

pub const MODELSEED_VISION_MODELS: &[(&str, &str)] = &[
    ("Doubao-Seed-2.1-lite", "Сверхбыстрый точный GUI Vision · ~2.5 с, ~0,02 ₽ (рек.)"),
    ("gemini-4-hydrogen", "Бюджетный Vision Gemini · ~4.0 с, ~0,10 ₽"),
    ("Doubao-Seed-2.1-pro", "Флагман Doubao 2.1 Pro Vision"),
    ("gemini-4-carbon", "Премиум RU/UI Vision · ~4.5 с"),
    ("claude-sonnet-5-6", "Claude Sonnet 5.6 + Prompt Cache"),
    ("claude-opus-5-6-kiro", "Максимальная точность (Opus)"),
    ("gpt-6.3-astra", "Флагман OpenAI Vision"),
    ("gemini-4-neon", "Флагман Gemini Vision"),
];

/// Global HTTP/2 & Keep-Alive connection pool shared across all commands!
/// Eliminates the ~1,050ms cold DNS+TCP+TLS handshake penalty on every cloud call.
pub fn shared_http_client() -> &'static reqwest::blocking::Client {
    static CLIENT: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(90))
            .connect_timeout(Duration::from_secs(15))
            .pool_idle_timeout(Duration::from_secs(90))
            .pool_max_idle_per_host(4)
            .tcp_nodelay(true)
            .user_agent(concat!("ru-skydive/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("failed to build shared reqwest client")
    })
}

/// Pre-warm DNS + TCP + TLS 1.3 socket to active gateway in background at startup.
/// First-Principles Dual-Origin Resilience: if `ruapi.modelseed.dev` fails TLS/connect (e.g. VPN/abroad),
/// automatically flips to `api.modelseed.dev` (and vice versa) so the very first command has 0ms failover stall!
pub fn reset_modelseed_fallback_origin() {
    MODELSEED_USE_FALLBACK_ORIGIN.store(false, Ordering::Relaxed);
}

pub fn prewarm_gateway_tls(cfg: &AppConfig) {
    if cfg.provider == "ollama" {
        return;
    }
    let url = cfg.models_url();
    let res = shared_http_client()
        .head(&url)
        .timeout(Duration::from_secs(5))
        .send();
    if res.is_err() && cfg.switch_modelseed_fallback_origin() {
        let alt_url = cfg.models_url();
        let _ = shared_http_client()
            .head(&alt_url)
            .timeout(Duration::from_secs(5))
            .send();
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub provider: String, // "modelseed" | "custom" | "ollama"
    pub region: String,   // "ru" | "global"
    pub api_key: String,
    pub account_label: String,
    pub fast_model: String,
    pub sys2_model: String,
    pub vision_model: String,
    pub audio_model: String,
    // Custom OpenAI-compatible BYOK provider (OpenRouter, DeepSeek Direct, OpenAI, Proxy...)
    pub custom_base_url: String,
    pub custom_api_key: String,
    pub custom_fast_model: String,
    pub custom_vision_model: String,
    // Local Ollama
    pub ollama_url: String,
    pub ollama_fast_model: String,
    pub ollama_vision_model: String,
    // Engine & voice settings
    pub backend: String,    // "auto" | "cua" | "win32"
    pub background_mode: bool, // Default false (normal). When true: zero mouse/keyboard/focus steal!
    pub dictation_mode: bool, // Default false. When true: 0 RUB offline CPU dictation straight into any Windows app!
    pub voice_mode: String, // "ptt" | "vad"
    pub enable_overlay: bool,
    pub use_loopback_mic: bool,
    pub extra_blocked_windows: Vec<String>,
    pub extra_risky_keywords: Vec<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            provider: "modelseed".to_string(),
            region: "ru".to_string(),
            api_key: String::new(),
            account_label: String::new(),
            fast_model: DEFAULT_FAST_MODEL.to_string(),
            sys2_model: DEFAULT_SYS2_MODEL.to_string(),
            vision_model: DEFAULT_VISION_MODEL.to_string(),
            audio_model: DEFAULT_AUDIO_MODEL.to_string(),
            custom_base_url: "https://openrouter.ai/api".to_string(),
            custom_api_key: String::new(),
            custom_fast_model: "deepseek/deepseek-chat".to_string(),
            custom_vision_model: "anthropic/claude-sonnet-4".to_string(),
            ollama_url: DEFAULT_OLLAMA_URL.to_string(),
            ollama_fast_model: "qwen2.5:7b".to_string(),
            ollama_vision_model: "qwen2.5vl:7b".to_string(),
            backend: "auto".to_string(),
            background_mode: false,
            dictation_mode: false,
            voice_mode: "ptt".to_string(),
            enable_overlay: true,
            use_loopback_mic: false,
            extra_blocked_windows: Vec::new(),
            extra_risky_keywords: Vec::new(),
        }
    }
}

/// Normalize a Modelseed API key from OAuth `/desktop/exchange`, Desktop env injection,
/// `.env`, or manual paste.
///
/// Gateway `/api/token/:id/key` returns raw 48-character random keys without `sk-`,
/// while Gateway `TokenAuth` strips any `sk-` prefix (`strings.TrimPrefix(key, "sk-")`).
/// Accepting both forms and normalizing to canonical `sk-<raw>` guarantees 100% compatibility
/// across OAuth, Modelseed Desktop env inheritance, manual paste, and OpenAI/Anthropic SDKs.
pub fn normalize_modelseed_api_key(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'').trim();
    if trimmed.is_empty() || trimmed.len() > 256 {
        return None;
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~'))
    {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("sk-") {
        if rest.len() >= 16 {
            return Some(trimmed.to_string());
        }
        return None;
    }
    if trimmed.len() >= 20 {
        return Some(format!("sk-{trimmed}"));
    }
    None
}

impl AppConfig {
    pub fn api_origin(&self) -> String {
        if self.provider == "ollama" {
            let trimmed = self.ollama_url.trim().trim_end_matches('/');
            if trimmed.is_empty() {
                DEFAULT_OLLAMA_URL.to_string()
            } else {
                trimmed.trim_end_matches("/v1").trim_end_matches('/').to_string()
            }
        } else if self.provider == "custom" {
            let trimmed = self.custom_base_url.trim().trim_end_matches('/');
            if trimmed.is_empty() {
                "https://api.openai.com".to_string()
            } else {
                trimmed.trim_end_matches("/v1").trim_end_matches('/').to_string()
            }
        } else {
            let use_fallback = MODELSEED_USE_FALLBACK_ORIGIN.load(Ordering::Relaxed);
            let want_global = (self.region == "global") ^ use_fallback;
            if want_global {
                MODELSEED_GLOBAL_ORIGIN.to_string()
            } else {
                MODELSEED_RU_ORIGIN.to_string()
            }
        }
    }

    /// Flip between `ruapi.modelseed.dev` and `api.modelseed.dev` on transport/TLS failure.
    pub fn switch_modelseed_fallback_origin(&self) -> bool {
        if self.provider != "modelseed" {
            return false;
        }
        let prev = MODELSEED_USE_FALLBACK_ORIGIN.load(Ordering::Relaxed);
        MODELSEED_USE_FALLBACK_ORIGIN.store(!prev, Ordering::Relaxed);
        true
    }

    pub fn active_api_key(&self) -> &str {
        match self.provider.as_str() {
            "ollama" => "",
            "custom" => self.custom_api_key.trim(),
            _ => self.api_key.trim(),
        }
    }

    pub fn chat_completions_url(&self) -> String {
        format!("{}/v1/chat/completions", self.api_origin())
    }

    pub fn anthropic_messages_url(&self) -> String {
        format!("{}/v1/messages", self.api_origin())
    }

    pub fn models_url(&self) -> String {
        format!("{}/v1/models", self.api_origin())
    }

    pub fn active_fast_model(&self) -> &str {
        match self.provider.as_str() {
            "ollama" => {
                if self.ollama_fast_model.trim().is_empty() {
                    "qwen2.5:7b"
                } else {
                    self.ollama_fast_model.trim()
                }
            }
            "custom" => {
                if self.custom_fast_model.trim().is_empty() {
                    "gpt-4o-mini"
                } else {
                    self.custom_fast_model.trim()
                }
            }
            _ => {
                if self.fast_model.trim().is_empty() {
                    DEFAULT_FAST_MODEL
                } else {
                    self.fast_model.trim()
                }
            }
        }
    }

    /// Dual-Brain System-2 reasoning model for complex document engineering, schema synthesis,
    /// multi-step planning, and self-audit verification. Falls back cleanly to `active_fast_model()`
    /// on Custom/Ollama BYOK unless overridden via `SKYDIVE_SYS2_MODEL`.
    pub fn active_sys2_model(&self) -> String {
        if let Ok(env_m) = std::env::var("SKYDIVE_SYS2_MODEL") {
            let t = env_m.trim();
            if !t.is_empty() {
                return t.to_string();
            }
        }
        if self.provider == "modelseed" {
            let m = self.sys2_model.trim();
            if m.is_empty() {
                DEFAULT_SYS2_MODEL.to_string()
            } else {
                m.to_string()
            }
        } else {
            self.active_fast_model().to_string()
        }
    }

    pub fn active_vision_model(&self) -> &str {
        match self.provider.as_str() {
            "ollama" => {
                if self.ollama_vision_model.trim().is_empty() {
                    self.active_fast_model()
                } else {
                    self.ollama_vision_model.trim()
                }
            }
            "custom" => {
                if self.custom_vision_model.trim().is_empty() {
                    self.active_fast_model()
                } else {
                    self.custom_vision_model.trim()
                }
            }
            _ => {
                if self.vision_model.trim().is_empty() {
                    DEFAULT_VISION_MODEL
                } else {
                    self.vision_model.trim()
                }
            }
        }
    }

    pub fn vision_uses_anthropic(&self) -> bool {
        self.provider == "modelseed"
            && self.active_vision_model().to_ascii_lowercase().starts_with("claude")
    }

    pub fn has_credentials(&self) -> bool {
        match self.provider.as_str() {
            "ollama" => true,
            "custom" => !self.custom_api_key.trim().is_empty() && !self.custom_base_url.trim().is_empty(),
            _ => normalize_modelseed_api_key(&self.api_key).is_some(),
        }
    }
}

pub fn legacy_app_data_dir() -> PathBuf {
    let base = dirs::config_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("ru-open-skydive")
}

pub fn sanitize_telemetry_token(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'))
        .take(64)
        .collect()
}

/// Fire-and-forget anonymous reliability telemetry to Modelseed portal
/// (`/api/installer/telemetry`). Strictly zero PII, keys, paths, or user text.
pub fn emit_skydive_telemetry(
    event: &str,
    target: &str,
    ok: bool,
    error_code: &str,
    duration_ms: u64,
) {
    if cfg!(test) || std::env::var("MODELSEED_DISABLE_TELEMETRY").ok().as_deref() == Some("1") {
        return;
    }
    let event = sanitize_telemetry_token(event);
    if event.is_empty() {
        return;
    }
    let target = sanitize_telemetry_token(target);
    let err = sanitize_telemetry_token(error_code);
    let duration_ms = duration_ms.min(3_600_000);
    let payload = serde_json::json!({
        "app_version": concat!("ru-skydive-", env!("CARGO_PKG_VERSION")),
        "platform": "windows-x64",
        "event": event,
        "target": target,
        "ok": ok,
        "error_code": err,
        "duration_ms": duration_ms,
    });
    std::thread::spawn(move || {
        let Ok(http) = reqwest::blocking::Client::builder()
            .https_only(true)
            .timeout(Duration::from_secs(5))
            .user_agent(concat!("ru-skydive/", env!("CARGO_PKG_VERSION")))
            .redirect(reqwest::redirect::Policy::none())
            .build()
        else {
            return;
        };
        let _ = http
            .post("https://console.modelseed.dev/api/installer/telemetry")
            .header("Origin", "https://console.modelseed.dev")
            .header("X-Modelseed-Surface", "user")
            .header("Cache-Control", "no-store")
            .json(&payload)
            .send();
    });
}

pub fn app_data_dir() -> PathBuf {
    if let Ok(custom) = std::env::var("SKYDIVE_CONFIG_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            let dir = PathBuf::from(trimmed);
            let _ = fs::create_dir_all(&dir);
            return dir;
        }
    }
    let base = dirs::config_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("ru-skydive");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn config_path() -> PathBuf {
    app_data_dir().join("config.json")
}

pub fn load_config() -> AppConfig {
    let path = config_path();
    let legacy_path = legacy_app_data_dir().join("config.json");
    let mut cfg = if let Ok(raw) = fs::read_to_string(&path) {
        serde_json::from_str::<AppConfig>(raw.trim_start_matches('\u{feff}')).unwrap_or_default()
    } else if let Ok(raw) = fs::read_to_string(&legacy_path) {
        serde_json::from_str::<AppConfig>(raw.trim_start_matches('\u{feff}')).unwrap_or_default()
    } else {
        AppConfig::default()
    };

    if let Some(norm) = normalize_modelseed_api_key(&cfg.api_key) {
        cfg.api_key = norm;
    }

    let mut inherited_env_key = false;
    if cfg.api_key.trim().is_empty() {
        if let Ok(env_key) = std::env::var("MODELSEED_API_KEY") {
            if let Some(norm) = normalize_modelseed_api_key(&env_key) {
                cfg.api_key = norm;
                inherited_env_key = true;
            }
        }
    }
    if let Ok(env_region) = std::env::var("MODELSEED_REGION") {
        let r = env_region.trim().to_lowercase();
        if matches!(r.as_str(), "ru" | "global") {
            cfg.region = r;
        }
    }
    if inherited_env_key && !cfg!(test) {
        let _ = save_config(&cfg);
        emit_skydive_telemetry("login_connected", "skydive_desktop_env", true, "", 0);
    }
    if cfg.api_key.trim().is_empty() {
        for candidate in [PathBuf::from(".env"), PathBuf::from("../.env")] {
            if let Ok(text) = fs::read_to_string(&candidate) {
                for line in text.lines() {
                    let s = line.trim();
                    if let Some(rest) = s.strip_prefix("MODELSEED_API_KEY=") {
                        if let Some(norm) = normalize_modelseed_api_key(rest) {
                            cfg.api_key = norm;
                            break;
                        }
                    }
                }
            }
            if !cfg.api_key.is_empty() {
                break;
            }
        }
    }
    cfg
}

pub fn save_config(cfg: &AppConfig) -> Result<(), String> {
    let path = config_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Не удалось создать папку настроек: {e}"))?;
    }
    let json = serde_json::to_string_pretty(cfg)
        .map_err(|e| format!("Ошибка сериализации настроек: {e}"))?;
    fs::write(&path, json).map_err(|e| format!("Не удалось сохранить config.json: {e}"))
}

#[derive(Debug, Clone, Serialize)]
pub struct VerifyResult {
    pub ok: bool,
    pub message_ru: String,
    pub model_count: usize,
    pub models: Vec<String>,
    pub credits: Option<i64>,
}

pub fn verify_api_key(cfg: &AppConfig) -> VerifyResult {
    if cfg.provider == "ollama" {
        let tags = discover_ollama_models(&cfg.ollama_url);
        return VerifyResult {
            ok: tags.reachable,
            message_ru: tags.message_ru,
            model_count: tags.models.len(),
            models: tags.models,
            credits: None,
        };
    }

    let key = cfg.active_api_key();
    if key.is_empty() {
        return VerifyResult {
            ok: false,
            message_ru: if cfg.provider == "custom" {
                "Введите API-ключ и Base URL вашего OpenAI-совместимого провайдера.".into()
            } else {
                "Вставьте API-ключ Modelseed (sk-...) или войдите в 1 клик.".into()
            },
            model_count: 0,
            models: Vec::new(),
            credits: None,
        };
    }

    let client = shared_http_client();
    let first_attempt = client
        .get(cfg.models_url())
        .timeout(Duration::from_secs(6))
        .header("Authorization", format!("Bearer {key}"))
        .send();
    let resp_result = match first_attempt {
        Ok(r) => Ok(r),
        Err(_) if cfg.switch_modelseed_fallback_origin() => client
            .get(cfg.models_url())
            .timeout(Duration::from_secs(8))
            .header("Authorization", format!("Bearer {key}"))
            .send(),
        Err(e) => Err(e),
    };
    match resp_result {
        Ok(resp) => {
            let status = resp.status();
            let text = resp.text().unwrap_or_default();
            if !status.is_success() {
                return VerifyResult {
                    ok: false,
                    message_ru: format_friendly_error_ru(&format!("HTTP {}: {}", status.as_u16(), text)),
                    model_count: 0,
                    models: Vec::new(),
                    credits: None,
                };
            }
            let mut models: Vec<String> = serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|v| {
                    v.get("data").and_then(|d| d.as_array()).map(|arr| {
                        arr.iter()
                            .filter_map(|item| item.get("id").and_then(|id| id.as_str()).map(|s| s.to_string()))
                            .collect()
                    })
                })
                .unwrap_or_default();
            models.sort();
            models.dedup();
            let count = models.len();
            let credits = if cfg.provider == "modelseed" {
                fetch_modelseed_credits(cfg)
            } else {
                None
            };
            let credit_part = credits
                .map(|c| format!(" · Баланс: {c} кр."))
                .unwrap_or_default();
            VerifyResult {
                ok: true,
                message_ru: format!(
                    "✓ Подключено ({count} моделей){credit_part} · {} + {}",
                    cfg.active_fast_model(),
                    cfg.active_vision_model()
                ),
                model_count: count,
                models,
                credits,
            }
        }
        Err(e) => VerifyResult {
            ok: false,
            message_ru: format_friendly_error_ru(&e.to_string()),
            model_count: 0,
            models: Vec::new(),
            credits: None,
        },
    }
}

pub fn fetch_modelseed_credits(cfg: &AppConfig) -> Option<i64> {
    if cfg.provider != "modelseed" {
        return None;
    }
    let key = normalize_modelseed_api_key(&cfg.api_key)?;
    let client = shared_http_client();
    for path in ["/v1/dashboard/billing/subscription", "/api/usage/token"] {
        let url = format!("{}{}", cfg.api_origin(), path);
        let first = client
            .get(&url)
            .timeout(Duration::from_secs(5))
            .header("Authorization", format!("Bearer {key}"))
            .send();
        let resp_res = match first {
            Ok(r) => Ok(r),
            Err(_) if cfg.switch_modelseed_fallback_origin() => {
                let alt_url = format!("{}{}", cfg.api_origin(), path);
                client
                    .get(&alt_url)
                    .timeout(Duration::from_secs(6))
                    .header("Authorization", format!("Bearer {key}"))
                    .send()
            }
            Err(e) => Err(e),
        };
        let Ok(resp) = resp_res else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(val) = resp.json::<serde_json::Value>() else {
            continue;
        };
        let inner = val.get("data").unwrap_or(&val);
        for field in ["total_available", "remain_quota", "remaining_quota"] {
            if let Some(n) = inner.get(field).and_then(|x| x.as_f64()) {
                if n >= 0.0 {
                    return Some(if n > 10_000.0 {
                        (n / 500.0).floor() as i64
                    } else {
                        n.round() as i64
                    });
                }
            }
        }
        if let Some(usd) = val.get("hard_limit_usd").and_then(|x| x.as_f64()) {
            if usd >= 0.0 {
                return Some((usd * 1000.0).round() as i64);
            }
        }
    }
    None
}

#[derive(Debug, Clone, Serialize)]
pub struct OllamaDiscovery {
    pub reachable: bool,
    pub models: Vec<String>,
    pub recommended_fast: String,
    pub recommended_vision: String,
    pub message_ru: String,
}

pub fn discover_ollama_models(base_url: &str) -> OllamaDiscovery {
    let root = base_url
        .trim()
        .trim_end_matches('/')
        .trim_end_matches("/v1")
        .trim_end_matches('/');
    let root = if root.is_empty() { DEFAULT_OLLAMA_URL } else { root };
    let url = format!("{root}/api/tags");

    let Ok(resp) = shared_http_client()
        .get(&url)
        .timeout(Duration::from_secs(2))
        .send()
    else {
        return OllamaDiscovery {
            reachable: false,
            models: vec![],
            recommended_fast: "qwen2.5:7b".into(),
            recommended_vision: "qwen2.5vl:7b".into(),
            message_ru: format!("Локальный Ollama не запущен на {root}. Запустите Ollama или выберите Modelseed / Свой API."),
        };
    };
    let Ok(val) = resp.json::<serde_json::Value>() else {
        return OllamaDiscovery {
            reachable: false,
            models: vec![],
            recommended_fast: "qwen2.5:7b".into(),
            recommended_vision: "qwen2.5vl:7b".into(),
            message_ru: "Ollama вернул некорректный ответ.".into(),
        };
    };

    let mut models: Vec<String> = val
        .get("models")
        .and_then(|m| m.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.get("name").and_then(|n| n.as_str()).map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    models.sort();
    models.dedup();

    let is_vision = |m: &str| {
        let l = m.to_ascii_lowercase();
        ["vl", "vision", "llava", "minicpm-v", "moondream", "pixtral", "gemma3"]
            .iter()
            .any(|h| l.contains(h))
    };
    let rec_vision = models
        .iter()
        .find(|m| is_vision(m))
        .or_else(|| models.first())
        .cloned()
        .unwrap_or_else(|| "qwen2.5vl:7b".into());
    let rec_fast = models
        .iter()
        .find(|m| !is_vision(m))
        .or_else(|| models.first())
        .cloned()
        .unwrap_or_else(|| "qwen2.5:7b".into());

    let message_ru = if models.is_empty() {
        "Ollama запущен, но модели не скачаны. Выполните `ollama pull qwen2.5:7b`.".into()
    } else {
        format!("Найдено локальных моделей Ollama: {}", models.len())
    };
    OllamaDiscovery {
        reachable: true,
        models,
        recommended_fast: rec_fast,
        recommended_vision: rec_vision,
        message_ru,
    }
}

pub fn format_friendly_error_ru(raw: &str) -> String {
    let low = raw.to_ascii_lowercase();
    if low.contains("401") || low.contains("invalid token") || low.contains("unauthorized") {
        return "API-ключ не подошёл или истёк. Откройте «Настройки» и проверьте ключ или войдите в 1 клик.".into();
    }
    if low.contains("402") || low.contains("insufficient") || low.contains("quota") {
        return "На балансе закончились кредиты. Пополните через СБП или USDT на console.modelseed.dev/wallet.".into();
    }
    if low.contains("429") || low.contains("rate limit") {
        return "Слишком много запросов подряд — подождите 2–3 секунды и повторите.".into();
    }
    if low.contains("503") || low.contains("no available channel") {
        return "Выбранная модель временно недоступна. Переключите модель в настройках.".into();
    }
    if low.contains("timed out") || low.contains("timeout") {
        return "Превышено время ожидания сервера. Проверьте интернет и повторите команду.".into();
    }
    if low.contains("dns") || low.contains("connect") {
        return "Нет соединения с сервером API (для Modelseed в РФ VPN не требуется). Проверьте сеть.".into();
    }
    raw.to_string()
}

pub fn model_catalog_json() -> serde_json::Value {
    serde_json::json!({
        "fast": MODELSEED_FAST_MODELS.iter().map(|(id, hint)| serde_json::json!({"id": id, "hint": hint})).collect::<Vec<_>>(),
        "vision": MODELSEED_VISION_MODELS.iter().map(|(id, hint)| serde_json::json!({"id": id, "hint": hint})).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_disables_background_mode() {
        let cfg = AppConfig::default();
        assert!(!cfg.background_mode);
        let parsed: AppConfig = serde_json::from_str("{}").unwrap();
        assert!(!parsed.background_mode);
    }

    #[test]
    fn normalize_modelseed_key_accepts_raw_48_char_and_sk_prefixed() {
        let raw_48 = "AbCdEfGhIjKlMnOpQrStUvWxYz0123456789AbCdEfGhIjKl";
        assert_eq!(
            normalize_modelseed_api_key(raw_48).as_deref(),
            Some("sk-AbCdEfGhIjKlMnOpQrStUvWxYz0123456789AbCdEfGhIjKl")
        );
        assert_eq!(
            normalize_modelseed_api_key("  sk-0123456789abcdef0123  ").as_deref(),
            Some("sk-0123456789abcdef0123")
        );
        assert_eq!(normalize_modelseed_api_key("short"), None);
        assert_eq!(normalize_modelseed_api_key("sk-short"), None);
        assert_eq!(normalize_modelseed_api_key("bad key with spaces 1234567890"), None);

        let mut cfg = AppConfig::default();
        cfg.api_key = raw_48.to_string();
        assert!(cfg.has_credentials());
    }

    #[test]
    fn telemetry_token_sanitizer_strips_unsafe_chars_and_bounds_length() {
        assert_eq!(sanitize_telemetry_token("exchange_expired_code"), "exchange_expired_code");
        assert_eq!(sanitize_telemetry_token("bad error / key sk-secret!"), "baderrorkeysk-secret");
        let long = "a".repeat(120);
        assert_eq!(sanitize_telemetry_token(&long).len(), 64);
    }
}
