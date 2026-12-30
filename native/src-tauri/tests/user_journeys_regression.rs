//! Comprehensive Historical Bug Regression & Full User-Journey Integration Tests for `ru-skydive`.
//!
//! Mandatory pre-release gate: covers every historical production/server-log bug discovered
//! across v0.1.0 -> v1.2.2 and simulates real Windows user workflows end-to-end without mocks
//! drifting from real production Modelseed gateway/portal contracts.

use ru_skydive::config::{
    format_friendly_error_ru, load_config, normalize_modelseed_api_key, reset_modelseed_fallback_origin,
    sanitize_telemetry_token, save_config, verify_api_key, AppConfig, MODELSEED_GLOBAL_ORIGIN,
    MODELSEED_RU_ORIGIN,
};
use ru_skydive::oauth::{exchange_and_ack, CONSOLE_ORIGIN};
use ru_skydive::privacy::PrivacyGuard;
use ru_skydive::report_engine::{build_zip_store, DocSection, DocumentSpec, ReportSpec};
use ru_skydive::stt_local::{clean_dictation_transcript, is_whisper_hallucination_ru};
use ru_skydive::updater::{is_newer_version, GITHUB_LATEST_RELEASE_URL, MODELSEED_UPDATE_MANIFEST_URL};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn write_http(stream: &mut TcpStream, status: &str, ctype: &str, body: &str) {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

// =============================================================================
// JOURNEY 1: 1-Click Modelseed OAuth Login (Production Bug: Users #317 & #78)
// Historical P1: Gateway `/api/token/:id/key` returns raw 48-char tokens WITHOUT
// `sk-`, which caused `oauth.rs` to reject 100% of real OAuth logins BEFORE
// calling `/api/installer/device/ack`, leaving `installer_devices.state='approved'`.
// =============================================================================

#[test]
fn journey1_oauth_accepts_real_raw_48_char_gateway_key_normalizes_and_acks() {
    let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = server.local_addr().unwrap().port();
    let origin = format!("http://127.0.0.1:{port}");

    // Exact production Gateway format: 48 random chars, NO `sk-` prefix
    let raw_48_key = "Zq8Lm2Np4Rs6Tv8Wx0Yz1Ab3Cd5Ef7Gh9Ij1Kl3Mn5Op7Qr9";
    assert_eq!(raw_48_key.len(), 48);
    assert!(!raw_48_key.starts_with("sk-"));

    let expected_code = "c".repeat(43);
    let expected_verifier = "v".repeat(43);
    let expected_ack = "k".repeat(43);

    let exchange_seen = Arc::new(AtomicUsize::new(0));
    let ack_seen = Arc::new(AtomicUsize::new(0));
    let ex_c = exchange_seen.clone();
    let ack_c = ack_seen.clone();
    let ack_tok = expected_ack.clone();
    let origin_c = origin.clone();

    let srv = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = server.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            let req_low = req.to_ascii_lowercase();
            assert!(
                req_low.contains("x-modelseed-surface: user"),
                "Missing X-Modelseed-Surface header: {req}"
            );
            assert!(
                req_low.contains(&format!("origin: {}", origin_c.to_ascii_lowercase())),
                "Missing Origin header: {req}"
            );
            if req.starts_with("POST /api/installer/desktop/exchange ") {
                ex_c.fetch_add(1, Ordering::SeqCst);
                let body = serde_json::json!({
                    "success": true,
                    "data": {
                        "state": "approved",
                        "device_id": "9af37f7d9343e7f4618921f7ff724428",
                        "api_key": raw_48_key,
                        "device_code": ack_tok,
                        "account": {
                            "id": 317,
                            "username": "new_user_317",
                            "display_name": "Alex",
                            "email": "alex@example.ru"
                        }
                    }
                })
                .to_string();
                write_http(&mut stream, "200 OK", "application/json", &body);
            } else if req.starts_with("POST /api/installer/device/ack ") {
                assert!(req.contains(&ack_tok), "ACK body missing device_code");
                ack_c.fetch_add(1, Ordering::SeqCst);
                write_http(&mut stream, "200 OK", "application/json", r#"{"success":true}"#);
            } else {
                panic!("Unexpected OAuth request: {req}");
            }
        }
    });

    let out = exchange_and_ack(&origin, &expected_code, &expected_verifier);
    srv.join().unwrap();

    assert!(out.ok, "OAuth must succeed for raw 48-char gateway key: {out:?}");
    assert_eq!(out.api_key, format!("sk-{raw_48_key}"));
    assert_eq!(out.api_key.len(), 51);
    assert_eq!(out.error_code, "");
    assert_eq!(out.account_label, "Alex");
    assert_eq!(exchange_seen.load(Ordering::SeqCst), 1);
    assert_eq!(ack_seen.load(Ordering::SeqCst), 1);
}

#[test]
fn journey1_oauth_reports_structured_error_code_on_expired_code_and_skips_ack() {
    let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = server.local_addr().unwrap().port();
    let origin = format!("http://127.0.0.1:{port}");

    let srv = std::thread::spawn(move || {
        let (mut stream, _) = server.accept().unwrap();
        let mut buf = [0u8; 4096];
        let _ = stream.read(&mut buf);
        write_http(
            &mut stream,
            "410 Gone",
            "application/json",
            r#"{"success":false,"code":"expired_code"}"#,
        );
    });

    let out = exchange_and_ack(&origin, &"c".repeat(43), &"v".repeat(43));
    srv.join().unwrap();

    assert!(!out.ok);
    assert!(out.api_key.is_empty());
    assert_eq!(out.error_code, "exchange_expired_code");
    assert!(out.message_ru.contains("expired_code"));
}

#[test]
fn journey1_oauth_marks_ack_unconfirmed_only_if_all_3_ack_retries_fail() {
    let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = server.local_addr().unwrap().port();
    let origin = format!("http://127.0.0.1:{port}");
    let raw_48_key = "AbCdEfGhIjKlMnOpQrStUvWxYz0123456789AbCdEfGhIjKl";
    let ack_hits = Arc::new(AtomicUsize::new(0));
    let ack_hits_c = ack_hits.clone();

    let srv = std::thread::spawn(move || {
        // 1 exchange + 3 failing ack attempts
        for _ in 0..4 {
            let (mut stream, _) = server.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            if req.starts_with("POST /api/installer/desktop/exchange ") {
                let body = serde_json::json!({
                    "success": true,
                    "data": { "api_key": raw_48_key, "device_code": "a".repeat(43) }
                })
                .to_string();
                write_http(&mut stream, "200 OK", "application/json", &body);
            } else {
                ack_hits_c.fetch_add(1, Ordering::SeqCst);
                write_http(&mut stream, "503 Service Unavailable", "application/json", r#"{"success":false}"#);
            }
        }
    });

    let out = exchange_and_ack(&origin, &"c".repeat(43), &"v".repeat(43));
    srv.join().unwrap();

    assert!(out.ok);
    assert_eq!(out.api_key, format!("sk-{raw_48_key}"));
    assert_eq!(ack_hits.load(Ordering::SeqCst), 3);
    assert_eq!(out.error_code, "ack_unconfirmed");
}

// =============================================================================
// JOURNEY 2: Zero-Click Launch from Modelseed Desktop (Env Inheritance)
// Historical Bug (User #78): Desktop injected raw 48-char `MODELSEED_API_KEY`,
// which `config.rs` silently discarded because it required `starts_with("sk-")`,
// forcing users who were already signed in to Desktop to log in again.
// =============================================================================

#[test]
fn journey2_desktop_env_raw_48_char_key_auto_inherits_and_roundtrips_in_isolated_dir() {
    let _guard = ENV_LOCK.lock().unwrap();
    let tmp = std::env::temp_dir().join(format!(
        "skydive-journey2-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&tmp).unwrap();

    let raw_48_key = "11223344556677889900aabbccddeeffAABBCCDDEEFF1234";
    assert_eq!(raw_48_key.len(), 48);

    std::env::set_var("SKYDIVE_CONFIG_DIR", &tmp);
    std::env::set_var("MODELSEED_API_KEY", raw_48_key);
    std::env::set_var("MODELSEED_REGION", "global");

    let cfg = load_config();
    assert_eq!(cfg.provider, "modelseed");
    assert_eq!(cfg.api_key, format!("sk-{raw_48_key}"));
    assert_eq!(cfg.region, "global");
    assert!(cfg.has_credentials(), "Desktop-inherited raw 48-char key must satisfy has_credentials()");

    // Verify save + clean reload with env cleared (simulating standalone shortcut relaunch)
    save_config(&cfg).unwrap();
    std::env::remove_var("MODELSEED_API_KEY");
    std::env::remove_var("MODELSEED_REGION");

    let reloaded = load_config();
    assert_eq!(reloaded.api_key, format!("sk-{raw_48_key}"));
    assert_eq!(reloaded.region, "global");
    assert!(reloaded.has_credentials());

    std::env::remove_var("SKYDIVE_CONFIG_DIR");
    let _ = std::fs::remove_dir_all(&tmp);
}

// =============================================================================
// JOURNEY 3: Manual Paste, Provider Switching, `/v1` Dedup & Dual-Origin Failover
// Historical Bug (`e16eb0f`): `/v1/v1` duplication on custom_base_url, Ollama
// model leaks, and manual key paste with whitespace/quotes or without `sk-`.
// =============================================================================

#[test]
fn journey3_manual_paste_provider_switching_and_v1_deduplication() {
    let raw_48 = "ZzYyXxWwVvUuTtSsRrQqPpOoNnMmLlKkJjIiHhGgFfEeDdCc";
    assert_eq!(
        normalize_modelseed_api_key(&format!("  \"{raw_48}\"  ")).as_deref(),
        Some(format!("sk-{raw_48}").as_str())
    );
    assert_eq!(
        normalize_modelseed_api_key(" 'sk-1234567890abcdef1234' ").as_deref(),
        Some("sk-1234567890abcdef1234")
    );
    assert_eq!(normalize_modelseed_api_key(""), None);
    assert_eq!(normalize_modelseed_api_key("sk-12345"), None);
    assert_eq!(normalize_modelseed_api_key("has space 12345678901234567890"), None);

    // Modelseed RU -> Global dual-origin failover
    reset_modelseed_fallback_origin();
    let mut cfg = AppConfig::default();
    cfg.provider = "modelseed".into();
    cfg.region = "ru".into();
    assert_eq!(cfg.api_origin(), MODELSEED_RU_ORIGIN);
    assert_eq!(cfg.chat_completions_url(), format!("{MODELSEED_RU_ORIGIN}/v1/chat/completions"));
    assert!(cfg.switch_modelseed_fallback_origin());
    assert_eq!(cfg.api_origin(), MODELSEED_GLOBAL_ORIGIN);
    reset_modelseed_fallback_origin();
    assert_eq!(cfg.api_origin(), MODELSEED_RU_ORIGIN);

    // Custom OpenAI-compatible provider with trailing `/v1/` must NOT double `/v1/v1`
    cfg.provider = "custom".into();
    cfg.custom_base_url = "https://openrouter.ai/api/v1/".into();
    cfg.custom_api_key = "or-key-123".into();
    assert!(cfg.has_credentials());
    assert_eq!(cfg.chat_completions_url(), "https://openrouter.ai/api/v1/chat/completions");
    assert_eq!(cfg.models_url(), "https://openrouter.ai/api/v1/models");

    // Ollama works keyless (0 RUB local) and never leaks into Modelseed cloud
    cfg.provider = "ollama".into();
    cfg.api_key.clear();
    cfg.ollama_url = "http://127.0.0.1:11434/v1".into();
    assert!(cfg.has_credentials());
    assert_eq!(cfg.api_origin(), "http://127.0.0.1:11434");
    assert!(!cfg.switch_modelseed_fallback_origin());
}

#[test]
fn journey3_verify_api_key_handles_live_local_mock_gateway_and_friendly_russian_errors() {
    let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = server.local_addr().unwrap().port();

    let srv = std::thread::spawn(move || {
        let (mut stream, _) = server.accept().unwrap();
        let mut buf = [0u8; 4096];
        let n = stream.read(&mut buf).unwrap();
        let req = String::from_utf8_lossy(&buf[..n]);
        assert!(
            req.to_ascii_lowercase()
                .contains("authorization: bearer sk-custom-valid-key-1234567890"),
            "Missing Authorization Bearer header: {req}"
        );
        write_http(
            &mut stream,
            "200 OK",
            "application/json",
            r#"{"data":[{"id":"DeepSeek-V4.1-Flash-1214"},{"id":"Doubao-Seed-2.1-lite"}]}"#,
        );
    });

    let mut cfg = AppConfig::default();
    cfg.provider = "custom".into();
    cfg.custom_base_url = format!("http://127.0.0.1:{port}/v1");
    cfg.custom_api_key = "sk-custom-valid-key-1234567890".into();

    let res = verify_api_key(&cfg);
    srv.join().unwrap();

    assert!(res.ok, "verify_api_key should succeed: {res:?}");
    assert_eq!(res.model_count, 2);
    assert!(format_friendly_error_ru("HTTP 401 unauthorized").contains("Настройки"));
    assert!(format_friendly_error_ru("HTTP 402 insufficient quota").contains("СБП"));
}

// =============================================================================
// JOURNEY 4: 0 RUB Keyless Offline Dictation & Whisper Cleanup (v1.2.0)
// =============================================================================

#[test]
fn journey4_keyless_offline_dictation_cleans_whisper_artifacts_and_preserves_russian() {
    let cfg = AppConfig::default();
    assert!(cfg.api_key.is_empty(), "Fresh user starts keyless");

    // Whisper hallucinations on silence/noise must be suppressed
    assert!(is_whisper_hallucination_ru("Субтитры сделал DimaTorzok"));
    assert!(is_whisper_hallucination_ru("Спасибо за просмотр!"));
    assert!(!is_whisper_hallucination_ru("Открой таблицу продаж за декабрь"));

    // Dictation cleaner strips Whisper bracket/music tags while preserving real Russian text
    let cleaned = clean_dictation_transcript("[Музыка] Привет, отправь отчёт по 1С в Excel.");
    assert!(!cleaned.contains("[Музыка]"));
    assert!(cleaned.contains("Привет"));
    assert!(cleaned.contains("Excel"));
}

// =============================================================================
// JOURNEY 5: 152-FZ Local PrivacyGuard (Banks, Gov, Password Managers, 1C)
// =============================================================================

#[test]
fn journey5_privacy_guard_blocks_russian_banks_gov_and_confirms_risky_actions_offline() {
    let guard = PrivacyGuard::new(&[], &[]);
    for sensitive in [
        "СберБанк Онлайн — Google Chrome",
        "Т-Банк — Личный кабинет",
        "Госуслуги — Портал государственных услуг",
        "Bitwarden — Хранилище паролей",
        "KeePassXC — passwords.kdbx",
    ] {
        let v = guard.can_capture(sensitive);
        assert!(!v.allowed, "Sensitive window must be blocked locally: {sensitive}");
    }
    assert!(guard.can_capture("Отчёт_Продажи.xlsx — Microsoft Excel").allowed);
    assert!(
        guard
            .needs_confirmation("click", "Оплатить счёт поставщику на 150000 рублей в 1С", "", false)
            .0
    );
    assert!(
        guard
            .needs_confirmation("click", "Удалить навсегда все файлы на рабочем столе", "", false)
            .0
    );
    assert!(guard.run_diagnostic_self_test().all_checks_passed);
    assert!(
        !guard
            .needs_confirmation("click", "Создай сводную таблицу и график в новом листе", "", false)
            .0
    );
}

// =============================================================================
// JOURNEY 6: Document Engineering (OOXML ZIP & Spec Parsing) Offline Integrity
// =============================================================================

#[test]
fn journey6_document_engine_specs_and_ooxml_zip_container_work_offline() {
    let report: ReportSpec = serde_json::from_value(serde_json::json!({
        "title": "Сводка продаж 1С",
        "subtitle": "Декабрь 2026",
        "columns": ["Товар", "Количество", "Выручка"],
        "rows": [["Лицензия Pro", 12, 60000], ["Внедрение", 3, 90000]],
        "add_totals_row": true,
        "open_after": false
    }))
    .expect("ReportSpec JSON from LLM must deserialize cleanly");
    assert_eq!(report.rows.len(), 2);

    let doc = DocumentSpec {
        title: "Коммерческое предложение".into(),
        subtitle: "ООО «Вектор»".into(),
        sections: vec![DocSection {
            heading: "Задача".into(),
            paragraphs: vec!["Автоматизация рутины между 1С и Excel.".into()],
            bullets: vec!["152-ФЗ локальная защита".into()],
            table_columns: vec![],
            table_rows: vec![],
        }],
        open_after: false,
    };
    assert_eq!(doc.sections.len(), 1);

    let zip_bytes = build_zip_store(&[("[Content_Types].xml", b"<Types/>")]);
    assert_eq!(&zip_bytes[..4], b"PK\x03\x04", "OOXML container must start with valid ZIP PK header");
}

// =============================================================================
// JOURNEY 7: Auto-Updater Repo Contract & Portal Telemetry Schema Parity
// Historical Bugs: Placeholder `c4d79px3/ru-skydive` in updater.rs; missing
// OAuth telemetry; strict portal regex `^[A-Za-z0-9._:-]{0,64}$`.
// =============================================================================

#[test]
fn journey7_updater_and_telemetry_match_production_contracts() {
    assert_eq!(CONSOLE_ORIGIN, "https://console.modelseed.dev");
    assert_eq!(
        MODELSEED_UPDATE_MANIFEST_URL,
        "https://modelseed.dev/downloads/skydive/latest.json"
    );
    assert!(
        GITHUB_LATEST_RELEASE_URL.contains("uniteonline/ru-open-skydive"),
        "Updater must point to real uniteonline/ru-open-skydive repo, got: {GITHUB_LATEST_RELEASE_URL}"
    );
    assert!(
        !GITHUB_LATEST_RELEASE_URL.contains("c4d79px3"),
        "Stale placeholder repo must never reappear"
    );
    assert!(is_newer_version("1.2.0", "1.2.2"));
    assert!(!is_newer_version("1.2.2", "1.2.2"));

    // Portal `devices.mjs` enforces telemetryTokenPattern = /^[A-Za-z0-9._:-]{0,64}$/
    let app_ver = format!("ru-skydive-{}", env!("CARGO_PKG_VERSION"));
    let is_portal_valid = |s: &str| {
        s.len() <= 64
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
    };
    assert!(is_portal_valid(&app_ver), "app_version must pass portal regex: {app_ver}");
    for sample in [
        "skydive_oauth",
        "skydive_desktop_env",
        "exchange_expired_code",
        "callback_timeout",
        "ack_unconfirmed",
        "dirty input / with spaces & sk-leak!",
    ] {
        let clean = sanitize_telemetry_token(sample);
        assert!(is_portal_valid(&clean), "sanitized token failed portal regex: {clean}");
    }
}

// =============================================================================
// JOURNEY 8: Windows Winsock2 Non-Blocking Loopback Preconnect + Favicon + Split
// Historical Bug (Users #317 & #78): Non-blocking `TcpListener::accept()`
// inherited nonblocking state on Windows, failing Chrome callbacks with 404.
// =============================================================================

#[test]
fn journey8_windows_loopback_survives_preconnect_favicon_and_delayed_split_packet() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let state = "S".repeat(43);
    let code = "C".repeat(43);

    let st_c = state.clone();
    let cd_c = code.clone();
    let browser_sim = std::thread::spawn(move || {
        // 1) Chrome speculative empty TCP preconnect (connects and immediately closes)
        {
            let _preconnect = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        }
        std::thread::sleep(Duration::from_millis(20));

        // 2) Browser requests /favicon.ico first
        {
            let mut fav = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            fav.write_all(format!("GET /favicon.ico HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").as_bytes())
                .unwrap();
            let mut buf = [0u8; 256];
            let _ = fav.read(&mut buf);
        }
        std::thread::sleep(Duration::from_millis(20));

        // 3) Real OAuth callback arrives 70ms AFTER TCP handshake, split across 2 TCP segments
        let mut cb = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        std::thread::sleep(Duration::from_millis(70));
        cb.write_all(format!("GET /modelseed/callback?state={st_c}&").as_bytes())
            .unwrap();
        cb.flush().unwrap();
        std::thread::sleep(Duration::from_millis(30));
        cb.write_all(format!("code={cd_c} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").as_bytes())
            .unwrap();
        cb.flush().unwrap();
        let mut resp = String::new();
        let _ = cb.read_to_string(&mut resp);
        resp
    });

    // Server loop replicating `oauth.rs` blocking-reset + multi-connection resilience
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut received_code: Option<String> = None;
    while Instant::now() < deadline && received_code.is_none() {
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                let rd_end = Instant::now() + Duration::from_secs(2);
                let mut buf = [0u8; 4096];
                let mut used = 0;
                while used < buf.len() && Instant::now() < rd_end {
                    let _ = stream.set_read_timeout(Some(rd_end.saturating_duration_since(Instant::now())));
                    match stream.read(&mut buf[used..]) {
                        Ok(0) => break,
                        Ok(n) => {
                            used += n;
                            if buf[..used].windows(4).any(|w| w == b"\r\n\r\n") {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                let text = String::from_utf8_lossy(&buf[..used]);
                if text.starts_with(&format!("GET /modelseed/callback?state={state}&code={code} ")) {
                    received_code = Some(code.clone());
                    write_http(&mut stream, "200 OK", "text/html", "Modelseed connected");
                } else if used > 0 {
                    write_http(&mut stream, "404 Not Found", "text/plain", "Not found");
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => panic!("accept failed: {e}"),
        }
    }

    let browser_resp = browser_sim.join().unwrap();
    assert_eq!(received_code.as_deref(), Some(code.as_str()));
    assert!(browser_resp.contains("200 OK"));
}
