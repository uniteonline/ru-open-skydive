use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const CONSOLE_ORIGIN: &str = "https://console.modelseed.dev";

#[derive(Debug, Clone, Serialize)]
pub struct OAuthLoginOutcome {
    pub ok: bool,
    pub api_key: String,
    pub account_label: String,
    pub email: String,
    pub message_ru: String,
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

fn parse_query_param(request_line: &str, name: &str) -> Option<String> {
    let path = request_line.split_whitespace().nth(1)?;
    let query = path.split_once('?')?.1;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == name {
                return Some(v.to_string());
            }
        }
    }
    None
}

pub fn run_modelseed_oauth_login(cancel: Arc<AtomicBool>) -> OAuthLoginOutcome {
    let state = match random_secret_43() {
        Ok(s) => s,
        Err(e) => {
            return OAuthLoginOutcome {
                ok: false,
                api_key: String::new(),
                account_label: String::new(),
                email: String::new(),
                message_ru: e,
            }
        }
    };
    let verifier = match random_secret_43() {
        Ok(v) => v,
        Err(e) => {
            return OAuthLoginOutcome {
                ok: false,
                api_key: String::new(),
                account_label: String::new(),
                email: String::new(),
                message_ru: e,
            }
        }
    };
    let challenge = sha256_hex(&verifier);

    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(l) => l,
        Err(e) => {
            return OAuthLoginOutcome {
                ok: false,
                api_key: String::new(),
                account_label: String::new(),
                email: String::new(),
                message_ru: format!("Не удалось открыть локальный порт OAuth: {e}"),
            }
        }
    };
    let _ = listener.set_nonblocking(true);
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);

    let login_url = format!(
        "{CONSOLE_ORIGIN}/api/installer/desktop/login?provider=account&app=skydive&platform=windows-x64&port={port}&state={state}&challenge={challenge}&lng=ru"
    );
    if let Err(e) = open::that(&login_url) {
        return OAuthLoginOutcome {
            ok: false,
            api_key: String::new(),
            account_label: String::new(),
            email: String::new(),
            message_ru: format!("Не удалось открыть браузер: {e}"),
        };
    }

    let deadline = Instant::now() + Duration::from_secs(180);
    let mut auth_code: Option<String> = None;

    let success_html = concat!(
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
    );

    while Instant::now() < deadline {
        if cancel.load(Ordering::Relaxed) {
            return OAuthLoginOutcome {
                ok: false,
                api_key: String::new(),
                account_label: String::new(),
                email: String::new(),
                message_ru: "Вход через браузер отменён.".into(),
            };
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                if first_line.contains("/modelseed/callback") {
                    let cb_state = parse_query_param(first_line, "state").unwrap_or_default();
                    let cb_code = parse_query_param(first_line, "code").unwrap_or_default();
                    if cb_state == state && !cb_code.is_empty() {
                        let body = success_html.as_bytes();
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.write_all(body);
                        let _ = stream.flush();
                        auth_code = Some(cb_code);
                        break;
                    }
                }
                let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n");
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(80));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(120)),
        }
    }

    let Some(code) = auth_code else {
        return OAuthLoginOutcome {
            ok: false,
            api_key: String::new(),
            account_label: String::new(),
            email: String::new(),
            message_ru: "Время ожидания входа истекло (3 мин). Повторите попытку или вставьте ключ sk-...".into(),
        };
    };

    let client = match reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent("ru-skydive/1.0.0")
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            return OAuthLoginOutcome {
                ok: false,
                api_key: String::new(),
                account_label: String::new(),
                email: String::new(),
                message_ru: format!("Ошибка HTTP-клиента: {e}"),
            }
        }
    };

    let exchanged = match client
        .post(format!("{CONSOLE_ORIGIN}/api/installer/desktop/exchange"))
        .header("Origin", CONSOLE_ORIGIN)
        .json(&serde_json::json!({ "code": code, "verifier": verifier }))
        .send()
    {
        Ok(r) => match r.json::<serde_json::Value>() {
            Ok(v) => v,
            Err(e) => {
                return OAuthLoginOutcome {
                    ok: false,
                    api_key: String::new(),
                    account_label: String::new(),
                    email: String::new(),
                    message_ru: format!("Некорректный ответ обмена OAuth: {e}"),
                }
            }
        },
        Err(e) => {
            return OAuthLoginOutcome {
                ok: false,
                api_key: String::new(),
                account_label: String::new(),
                email: String::new(),
                message_ru: format!("Сетевая ошибка при обмене OAuth: {e}"),
            }
        }
    };

    let Some(data) = exchanged.get("data") else {
        return OAuthLoginOutcome {
            ok: false,
            api_key: String::new(),
            account_label: String::new(),
            email: String::new(),
            message_ru: "Сервер Modelseed не вернул данные авторизации. Повторите вход.".into(),
        };
    };
    let api_key = data
        .get("api_key")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if !api_key.starts_with("sk-") {
        return OAuthLoginOutcome {
            ok: false,
            api_key: String::new(),
            account_label: String::new(),
            email: String::new(),
            message_ru: "Не получен корректный API-ключ Modelseed.".into(),
        };
    }

    if let Some(device_code) = data.get("device_code").and_then(|v| v.as_str()) {
        let _ = client
            .post(format!("{CONSOLE_ORIGIN}/api/installer/device/ack"))
            .header("Origin", CONSOLE_ORIGIN)
            .json(&serde_json::json!({ "device_code": device_code }))
            .send();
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
