use crate::config::{emit_skydive_telemetry, normalize_modelseed_api_key};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const CONSOLE_ORIGIN: &str = "https://console.modelseed.dev";
const LOGIN_TIMEOUT_SECS: u64 = 300;
const CALLBACK_HEADER_BUF_BYTES: usize = 32_768;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthLoginOptions {
    pub provider: String,
    pub intent: String,
    pub language: String,
}

impl Default for OAuthLoginOptions {
    fn default() -> Self {
        Self {
            provider: "account".to_string(),
            intent: "login".to_string(),
            language: "ru".to_string(),
        }
    }
}

pub fn normalize_provider(raw: Option<&str>) -> &'static str {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("yandex") => "yandex",
        Some("google") => "google",
        Some("telegram") => "telegram",
        Some("github") => "github",
        _ => "account",
    }
}

pub fn normalize_intent(raw: Option<&str>) -> &'static str {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("register") => "register",
        _ => "login",
    }
}

pub fn normalize_language(raw: Option<&str>) -> &'static str {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("en") => "en",
        _ => "ru",
    }
}

pub fn build_login_url(
    origin: &str,
    opts: &OAuthLoginOptions,
    port: u16,
    state: &str,
    challenge: &str,
) -> String {
    let origin = origin.trim_end_matches('/');
    let provider = normalize_provider(Some(&opts.provider));
    let intent = normalize_intent(Some(&opts.intent));
    let lng = normalize_language(Some(&opts.language));
    format!(
        "{origin}/api/installer/desktop/login?provider={provider}&intent={intent}&app=skydive&platform=windows-x64&port={port}&state={state}&challenge={challenge}&lng={lng}"
    )
}

#[derive(Debug)]
struct ActiveOAuthAttempt {
    id: u64,
    cancel: Arc<AtomicBool>,
}

/// Coordinates concurrent / re-entrant OAuth login attempts so starting a new login
/// ALWAYS cancels any previous in-flight loopback listener immediately (preventing
/// orphaned 300s `callback_timeout` threads and stale state overwrites).
#[derive(Debug, Default)]
pub struct OAuthSessionController {
    next_id: AtomicU64,
    active: Mutex<Option<ActiveOAuthAttempt>>,
}

impl OAuthSessionController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn begin_attempt(&self) -> (u64, Arc<AtomicBool>) {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst) + 1;
        let cancel = Arc::new(AtomicBool::new(false));
        if let Ok(mut guard) = self.active.lock() {
            if let Some(prev) = guard.replace(ActiveOAuthAttempt {
                id,
                cancel: cancel.clone(),
            }) {
                prev.cancel.store(true, Ordering::SeqCst);
            }
        }
        (id, cancel)
    }

    pub fn cancel_active(&self) -> bool {
        if let Ok(mut guard) = self.active.lock() {
            if let Some(prev) = guard.take() {
                prev.cancel.store(true, Ordering::SeqCst);
                return true;
            }
        }
        false
    }

    pub fn is_current(&self, attempt_id: u64) -> bool {
        self.active
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|a| a.id == attempt_id))
            .unwrap_or(false)
    }

    pub fn finish_attempt(&self, attempt_id: u64) {
        if let Ok(mut guard) = self.active.lock() {
            if guard.as_ref().map(|a| a.id) == Some(attempt_id) {
                *guard = None;
            }
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct OAuthLoginOutcome {
    pub ok: bool,
    pub api_key: String,
    pub account_label: String,
    pub email: String,
    pub message_ru: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error_code: String,
}

fn fail_outcome(error_code: impl Into<String>, message_ru: impl Into<String>) -> OAuthLoginOutcome {
    OAuthLoginOutcome {
        ok: false,
        api_key: String::new(),
        account_label: String::new(),
        email: String::new(),
        message_ru: message_ru.into(),
        error_code: error_code.into(),
    }
}

fn random_secret_43() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| format!("CSPRNG error: {e}"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn sha256_hex(input: &str) -> String {
    let digest = Sha256::digest(input.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn is_valid_token_43(s: &str) -> bool {
    s.len() == 43
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn grant_from_headers(headers: &str, port: u16, expected_state: &str) -> Option<String> {
    let mut lines = headers.split("\r\n");
    let mut req_parts = lines.next()?.split_ascii_whitespace();
    if req_parts.next()? != "GET" {
        return None;
    }
    let target = req_parts.next()?;
    let version = req_parts.next()?;
    if !(version == "HTTP/1.1" || version == "HTTP/1.0") || req_parts.next().is_some() {
        return None;
    }
    let (path, query) = target.split_once('?')?;
    if path != "/modelseed/callback" {
        return None;
    }

    // Validate exact loopback Host header (prevents DNS rebinding).
    let expected_host = format!("127.0.0.1:{port}");
    let mut host_matches = false;
    let mut host_count = 0usize;
    for line in lines {
        if let Some((name, val)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("host") {
                host_count += 1;
                host_matches = val.trim().eq_ignore_ascii_case(&expected_host);
            }
        }
    }
    if host_count != 1 || !host_matches {
        return None;
    }

    let mut cb_state: Option<String> = None;
    let mut cb_code: Option<String> = None;
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=')?;
        let val = percent_decode(v);
        match k {
            "state" if cb_state.is_none() => cb_state = Some(val),
            "code" if cb_code.is_none() => cb_code = Some(val),
            _ => return None,
        }
    }
    let st = cb_state?;
    let code = cb_code?;
    if st == expected_state && is_valid_token_43(&code) {
        Some(code)
    } else {
        None
    }
}

/// Read an HTTP request header block from an accepted loopback socket.
///
/// Critical on Windows (Winsock2): sockets accepted from a non-blocking `TcpListener`
/// inherit non-blocking mode, which makes `set_read_timeout` a no-op and causes an
/// immediate `WSAEWOULDBLOCK` before the browser sends its GET request. We explicitly
/// switch the accepted stream back to blocking mode, poll with short 200ms slices so
/// cancellation interrupts idle speculative browser preconnect sockets fast, and allow
/// up to 32 KiB of headers (handling large shared `127.0.0.1` localhost cookies).
fn read_callback_grant(
    stream: &mut TcpStream,
    port: u16,
    expected_state: &str,
    cancel: &AtomicBool,
) -> (usize, Option<String>) {
    if stream.set_nonblocking(false).is_err() {
        return (0, None);
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut buf = vec![0u8; CALLBACK_HEADER_BUF_BYTES];
    let mut used = 0usize;
    while used < buf.len() {
        if cancel.load(Ordering::SeqCst) {
            return (used, None);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let slice = remaining.min(Duration::from_millis(200));
        if stream.set_read_timeout(Some(slice)).is_err() {
            break;
        }
        match stream.read(&mut buf[used..]) {
            Ok(0) => break,
            Ok(n) => {
                used += n;
                if let Some(end) = buf[..used].windows(4).position(|w| w == b"\r\n\r\n") {
                    let grant = std::str::from_utf8(&buf[..end])
                        .ok()
                        .and_then(|hdrs| grant_from_headers(hdrs, port, expected_state));
                    return (used, grant);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e)
                if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut =>
            {
                if cancel.load(Ordering::SeqCst) {
                    return (used, None);
                }
                continue;
            }
            Err(_) => break,
        }
    }
    // Fallback: if oversized localhost cookies filled the 32 KiB buffer before `\r\n\r\n`,
    // check complete header lines received so far (request line + `Host:` appear first).
    if used > 0 {
        if let Some(last_crlf) = buf[..used].windows(2).rposition(|w| w == b"\r\n") {
            let grant = std::str::from_utf8(&buf[..last_crlf])
                .ok()
                .and_then(|hdrs| grant_from_headers(hdrs, port, expected_state));
            if grant.is_some() {
                return (used, grant);
            }
        }
    }
    (used, None)
}

fn write_http_response(stream: &mut TcpStream, status: &str, content_type: &str, body: &str) {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let bytes = body.as_bytes();
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        bytes.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(bytes);
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Write);
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn render_callback_html(outcome: &OAuthLoginOutcome) -> String {
    if outcome.ok {
        concat!(
            "<!doctype html><html lang='ru'><meta charset='utf-8'>",
            "<title>ru-skydive · Modelseed</title>",
            "<style>body{background:#101215;color:#eef1f5;font:15px/1.6 system-ui,-apple-system,sans-serif;",
            "max-width:440px;margin:12vh auto;padding:24px;text-align:center}",
            ".card{background:#16191e;border:1px solid rgba(255,255,255,.10);border-radius:14px;padding:28px;",
            "box-shadow:0 20px 48px rgba(0,0,0,.45)}.ok{color:#34d399;font-size:34px;margin-bottom:8px}",
            "h1{font-size:19px;font-weight:600;margin:0 0 8px}p{color:#9ca3af;font-size:14px;margin:0 0 18px}",
            ".btn{display:inline-block;padding:9px 18px;border-radius:8px;background:#eef1f5;",
            "color:#101215;font-weight:600;text-decoration:none;font-size:13.5px}</style>",
            "<div class='card'><div class='ok'>✓</div><h1>Modelseed подключён</h1>",
            "<p>API-ключ автоматически сохранён в ru-skydive. Новым пользователям доступно 200+ бесплатных кредитов — можно вернуться в окно или пополнить баланс через СБП / USDT.</p>",
            "<a class='btn' href='https://console.modelseed.dev/wallet?utm_source=ru-skydive&utm_campaign=oauth_done'>Пополнить баланс (СБП / USDT)</a></div></html>"
        )
        .to_string()
    } else {
        let msg = html_escape(&outcome.message_ru);
        format!(
            concat!(
                "<!doctype html><html lang='ru'><meta charset='utf-8'>",
                "<title>ru-skydive · Ошибка входа</title>",
                "<style>body{{background:#101215;color:#eef1f5;font:15px/1.6 system-ui,-apple-system,sans-serif;",
                "max-width:440px;margin:12vh auto;padding:24px;text-align:center}}",
                ".card{{background:#16191e;border:1px solid rgba(248,113,113,.35);border-radius:14px;padding:28px;",
                "box-shadow:0 20px 48px rgba(0,0,0,.45)}}.err{{color:#f87171;font-size:34px;margin-bottom:8px}}",
                "h1{{font-size:19px;font-weight:600;margin:0 0 8px}}p{{color:#9ca3af;font-size:14px;margin:0}}</style>",
                "<div class='card'><div class='err'>!</div><h1>Не удалось завершить вход</h1>",
                "<p>{msg}</p></div></html>"
            ),
            msg = msg
        )
    }
}

pub fn exchange_and_ack(origin: &str, code: &str, verifier: &str) -> OAuthLoginOutcome {
    let origin = origin.trim_end_matches('/');
    let client = match reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("ru-skydive/", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::none())
        .build()
    {
        Ok(c) => c,
        Err(e) => return fail_outcome("http_client_init", format!("Ошибка HTTP-клиента: {e}")),
    };

    let exchanged_resp = match client
        .post(format!("{origin}/api/installer/desktop/exchange"))
        .header("Origin", origin)
        .header("X-Modelseed-Surface", "user")
        .header("Cache-Control", "no-store")
        .json(&serde_json::json!({ "code": code, "verifier": verifier }))
        .send()
    {
        Ok(r) => r,
        Err(e) => {
            return fail_outcome(
                "exchange_network",
                format!("Сетевая ошибка при обмене OAuth: {e}"),
            );
        }
    };

    let status = exchanged_resp.status();
    let exchanged: serde_json::Value = match exchanged_resp.json() {
        Ok(v) => v,
        Err(e) => {
            return fail_outcome(
                format!("exchange_bad_json_{}", status.as_u16()),
                format!(
                    "Некорректный ответ обмена OAuth (HTTP {}): {e}",
                    status.as_u16()
                ),
            );
        }
    };

    if !status.is_success() || exchanged.get("success").and_then(|v| v.as_bool()) != Some(true) {
        let code_str = exchanged
            .get("code")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown");
        return fail_outcome(
            format!("exchange_{code_str}"),
            format!(
                "Сервер Modelseed отклонил обмен OAuth ({code_str}, HTTP {}). Повторите вход.",
                status.as_u16()
            ),
        );
    }

    let Some(data) = exchanged.get("data") else {
        return fail_outcome(
            "exchange_missing_data",
            "Сервер Modelseed не вернул данные авторизации. Повторите вход.",
        );
    };

    let raw_key = data.get("api_key").and_then(|v| v.as_str()).unwrap_or("");
    let Some(api_key) = normalize_modelseed_api_key(raw_key) else {
        return fail_outcome(
            "exchange_invalid_key",
            "Не получен корректный API-ключ Modelseed.",
        );
    };

    // Acknowledge device receipt so portal marks installer_devices.state = 'active'
    // and clears encrypted_key immediately (retry up to 3x on transient errors).
    let mut ack_ok = true;
    if let Some(device_code) = data.get("device_code").and_then(|v| v.as_str()) {
        ack_ok = false;
        for attempt in 0..3 {
            let ack_res = client
                .post(format!("{origin}/api/installer/device/ack"))
                .header("Origin", origin)
                .header("X-Modelseed-Surface", "user")
                .header("Cache-Control", "no-store")
                .json(&serde_json::json!({ "device_code": device_code }))
                .send();
            match ack_res {
                Ok(resp) if resp.status().is_success() => {
                    ack_ok = true;
                    break;
                }
                _ if attempt < 2 => std::thread::sleep(Duration::from_millis(300)),
                _ => break,
            }
        }
    }

    let account = data.get("account");
    let label = account
        .and_then(|a| {
            a.get("display_name")
                .or_else(|| a.get("username"))
                .and_then(|v| v.as_str())
        })
        .unwrap_or("")
        .trim()
        .to_string();
    let email = account
        .and_then(|a| a.get("email").and_then(|v| v.as_str()))
        .unwrap_or("")
        .trim()
        .to_string();

    OAuthLoginOutcome {
        ok: true,
        api_key,
        account_label: label.clone(),
        email,
        message_ru: if label.is_empty() {
            "Аккаунт Modelseed подключён! Ключ сохранён автоматически.".into()
        } else {
            format!("Аккаунт {label} подключён! Ключ сохранён автоматически.")
        },
        error_code: if ack_ok {
            String::new()
        } else {
            "ack_unconfirmed".into()
        },
    }
}

pub fn run_modelseed_oauth_login(cancel: Arc<AtomicBool>) -> OAuthLoginOutcome {
    run_modelseed_oauth_login_opts(OAuthLoginOptions::default(), cancel)
}

pub fn run_modelseed_oauth_login_opts(
    opts: OAuthLoginOptions,
    cancel: Arc<AtomicBool>,
) -> OAuthLoginOutcome {
    run_modelseed_oauth_login_with(
        CONSOLE_ORIGIN,
        opts,
        Duration::from_secs(LOGIN_TIMEOUT_SECS),
        cancel,
        |url| open::that(url).map_err(|e| e.to_string()),
    )
}

pub fn run_modelseed_oauth_login_with<F>(
    origin: &str,
    opts: OAuthLoginOptions,
    timeout: Duration,
    cancel: Arc<AtomicBool>,
    open_browser: F,
) -> OAuthLoginOutcome
where
    F: FnOnce(&str) -> Result<(), String>,
{
    let started = Instant::now();
    let report = |outcome: OAuthLoginOutcome| -> OAuthLoginOutcome {
        let elapsed_ms = started.elapsed().as_millis().min(3_600_000) as u64;
        emit_skydive_telemetry(
            "login_connected",
            "skydive_oauth",
            outcome.ok,
            &outcome.error_code,
            elapsed_ms,
        );
        outcome
    };

    if cancel.load(Ordering::SeqCst) {
        return report(fail_outcome("cancelled", "Вход через браузер отменён."));
    }

    let state = match random_secret_43() {
        Ok(s) => s,
        Err(e) => return report(fail_outcome("csprng_failed", e)),
    };
    let verifier = match random_secret_43() {
        Ok(v) => v,
        Err(e) => return report(fail_outcome("csprng_failed", e)),
    };
    let challenge = sha256_hex(&verifier);

    let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, 0)) {
        Ok(l) => l,
        Err(e) => {
            return report(fail_outcome(
                "port_bind_failed",
                format!("Не удалось открыть локальный порт OAuth: {e}"),
            ));
        }
    };
    if let Err(e) = listener.set_nonblocking(true) {
        return report(fail_outcome(
            "port_nonblocking_failed",
            format!("Не удалось настроить локальный порт OAuth: {e}"),
        ));
    }
    let port = match listener.local_addr() {
        Ok(addr) => addr.port(),
        Err(e) => {
            return report(fail_outcome(
                "port_addr_failed",
                format!("Не удалось определить локальный порт OAuth: {e}"),
            ));
        }
    };

    let login_url = build_login_url(origin, &opts, port, &state, &challenge);
    if let Err(e) = open_browser(&login_url) {
        return report(fail_outcome(
            "browser_open_failed",
            format!("Не удалось открыть браузер: {e}"),
        ));
    }

    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if cancel.load(Ordering::SeqCst) {
            return report(fail_outcome("cancelled", "Вход через браузер отменён."));
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                let (bytes_read, grant) = read_callback_grant(&mut stream, port, &state, &cancel);
                if cancel.load(Ordering::SeqCst) {
                    return report(fail_outcome("cancelled", "Вход через браузер отменён."));
                }
                if let Some(code) = grant {
                    // Complete `/desktop/exchange` + `/device/ack` BEFORE responding to
                    // the browser so the user only sees "Modelseed подключён" when the
                    // key was genuinely retrieved and acknowledged.
                    let outcome = exchange_and_ack(origin, &code, &verifier);
                    let html = render_callback_html(&outcome);
                    let status = if outcome.ok {
                        "200 OK"
                    } else {
                        "502 Bad Gateway"
                    };
                    write_http_response(&mut stream, status, "text/html; charset=utf-8", &html);
                    return report(outcome);
                }
                if bytes_read > 0 {
                    write_http_response(
                        &mut stream,
                        "404 Not Found",
                        "text/plain; charset=utf-8",
                        "Invalid sign-in link.",
                    );
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(35));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }

    report(fail_outcome(
        "callback_timeout",
        "Время ожидания входа истекло (5 мин). Повторите попытку или вставьте ключ sk-...",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn pkce_tokens_match_portal_contract() {
        let state = random_secret_43().unwrap();
        let verifier = random_secret_43().unwrap();
        let challenge = sha256_hex(&verifier);
        assert_eq!(state.len(), 43);
        assert_eq!(verifier.len(), 43);
        assert_eq!(challenge.len(), 64);
        assert!(challenge.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn nonblocking_listener_handles_delayed_fragmented_windows_loopback_callback() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = random_secret_43().unwrap();
        let code = random_secret_43().unwrap();

        let state_c = state.clone();
        let code_c = code.clone();
        let client_handle = std::thread::spawn(move || {
            let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            // Sleep AFTER TCP handshake BEFORE sending HTTP bytes: on Windows Winsock2,
            // this reliably triggers WSAEWOULDBLOCK if the accepted stream stayed non-blocking.
            std::thread::sleep(Duration::from_millis(80));
            let part1 = format!("GET /modelseed/callback?state={state_c}&code=");
            let part2 = format!("{code_c} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
            s.write_all(part1.as_bytes()).unwrap();
            s.flush().unwrap();
            std::thread::sleep(Duration::from_millis(40));
            s.write_all(part2.as_bytes()).unwrap();
            s.flush().unwrap();
            let mut resp = String::new();
            let _ = s.read_to_string(&mut resp);
            resp
        });

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut got_code = None;
        let cancel = AtomicBool::new(false);
        while Instant::now() < deadline {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let (_, grant) = read_callback_grant(&mut stream, port, &state, &cancel);
                    got_code = grant;
                    write_http_response(&mut stream, "200 OK", "text/plain; charset=utf-8", "OK");
                    break;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => panic!("accept error: {e}"),
            }
        }
        let resp = client_handle.join().unwrap();
        assert_eq!(got_code.as_deref(), Some(code.as_str()));
        assert!(resp.starts_with("HTTP/1.1 200 OK"));
    }

    #[test]
    fn grant_validation_rejects_wrong_host_and_state() {
        let state = "s".repeat(43);
        let code = "c".repeat(43);
        let req = |host: &str, path: &str| format!("GET {path} HTTP/1.1\r\nHost: {host}");
        let ok_path = format!("/modelseed/callback?state={state}&code={code}");
        assert_eq!(
            grant_from_headers(&req("127.0.0.1:49152", &ok_path), 49152, &state).as_deref(),
            Some(code.as_str())
        );
        assert!(grant_from_headers(&req("evil.example:49152", &ok_path), 49152, &state).is_none());
        assert!(grant_from_headers(&req("127.0.0.1:9999", &ok_path), 49152, &state).is_none());
        assert!(grant_from_headers(&req("127.0.0.1:49152", &ok_path), 49152, &"x".repeat(43)).is_none());
    }

    #[test]
    fn exchange_and_ack_accepts_raw_48_char_gateway_key_and_retries_ack() {
        let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = server.local_addr().unwrap().port();
        let ack_attempts = Arc::new(AtomicUsize::new(0));
        let ack_attempts_srv = ack_attempts.clone();
        let raw_48_key = "AbCdEfGhIjKlMnOpQrStUvWxYz0123456789AbCdEfGhIjKl";
        assert_eq!(raw_48_key.len(), 48);
        assert!(!raw_48_key.starts_with("sk-"));
        let expected_ack_code = "k".repeat(43);
        let expected_ack_srv = expected_ack_code.clone();

        let srv_handle = std::thread::spawn(move || {
            // Expect 1 exchange + 2 ack requests (first returns 503, second returns 200)
            for _ in 0..3 {
                let (mut stream, _) = server.accept().unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let first_line = req.lines().next().unwrap_or("");
                if first_line.starts_with("POST /api/installer/desktop/exchange ") {
                    let body = serde_json::json!({
                        "success": true,
                        "data": {
                            "state": "approved",
                            "device_id": "9af37f7d9343e7f4618921f7ff724428",
                            "api_key": raw_48_key,
                            "device_code": expected_ack_srv,
                            "account": {
                                "id": 78,
                                "username": "user78",
                                "display_name": "Ivan",
                                "email": "ivan@example.ru"
                            }
                        }
                    })
                    .to_string();
                    write_http_response(&mut stream, "200 OK", "application/json", &body);
                } else if first_line.starts_with("POST /api/installer/device/ack ") {
                    assert!(req.contains(&expected_ack_srv));
                    let attempt = ack_attempts_srv.fetch_add(1, Ordering::SeqCst);
                    if attempt == 0 {
                        write_http_response(
                            &mut stream,
                            "503 Service Unavailable",
                            "application/json",
                            r#"{"success":false,"code":"service_unavailable"}"#,
                        );
                    } else {
                        write_http_response(
                            &mut stream,
                            "200 OK",
                            "application/json",
                            r#"{"success":true}"#,
                        );
                    }
                } else {
                    panic!("Unexpected request: {first_line}");
                }
            }
        });

        let origin = format!("http://127.0.0.1:{port}");
        let outcome = exchange_and_ack(&origin, &"c".repeat(43), &"v".repeat(43));
        srv_handle.join().unwrap();

        assert!(outcome.ok, "Expected ok outcome, got: {:?}", outcome);
        assert_eq!(outcome.api_key, format!("sk-{raw_48_key}"));
        assert_eq!(outcome.account_label, "Ivan");
        assert_eq!(outcome.email, "ivan@example.ru");
        assert_eq!(ack_attempts.load(Ordering::SeqCst), 2);
    }
}
