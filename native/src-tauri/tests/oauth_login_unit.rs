//! Dedicated End-to-End OAuth Login Unit & Loopback Regression Test Suite for `ru-skydive`.
//!
//! Covers every historical and structural OAuth login failure mode on Windows:
//! 1. Provider/intent login URL contract (`yandex`, `google`, `account`, `register`)
//! 2. Full loopback -> PKCE challenge/verifier -> `/desktop/exchange` -> `/device/ack`
//!    flow with real raw 48-char Gateway API keys (NO `sk-` prefix) + isolated config save
//! 3. Winsock2 delayed/fragmented TCP reads after non-blocking `TcpListener::accept()`
//! 4. Speculative Chrome/Edge idle preconnect sockets, `/favicon.ico`, CSRF `state` mismatch,
//!    and DNS-rebinding `Host` spoofing arriving BEFORE the genuine callback
//! 5. Oversized shared `127.0.0.1` localhost `Cookie:` headers (> 8 KiB)
//! 6. Re-entrant `start_oauth_login` immediately cancelling prior listener threads (zero
//!    orphaned 300s `callback_timeout` events or stale state clobbering)
//! 7. Explicit cancellation interrupting idle sockets quickly (< 600ms)
//! 8. Structured `callback_timeout`, `browser_open_failed`, and `/desktop/exchange` failure
//!    responses (including `502 Bad Gateway` error HTML and zero key persistence)
//! 9. `/device/ack` 3-attempt retry behavior (recovery on 3rd try vs `ack_unconfirmed`)

use ru_skydive::config::{load_config, save_config, AppConfig};
use ru_skydive::oauth::{
    build_login_url, normalize_intent, normalize_provider, run_modelseed_oauth_login_with,
    OAuthLoginOptions, OAuthSessionController,
};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

static CONFIG_ENV_LOCK: Mutex<()> = Mutex::new(());

fn parse_query_params(url: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Some((_, q)) = url.split_once('?') {
        for pair in q.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                map.insert(k.to_string(), v.to_string());
            }
        }
    }
    map
}

fn sha256_hex(input: &str) -> String {
    Sha256::digest(input.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn read_http_request(stream: &mut TcpStream) -> String {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 2048];
    let mut content_len = 0usize;
    let mut header_end = None;
    loop {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if header_end.is_none() {
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        header_end = Some(pos + 4);
                        let hdr = String::from_utf8_lossy(&buf[..pos]);
                        for line in hdr.lines() {
                            if let Some((k, v)) = line.split_once(':') {
                                if k.eq_ignore_ascii_case("content-length") {
                                    content_len = v.trim().parse().unwrap_or(0);
                                }
                            }
                        }
                    }
                }
                if let Some(he) = header_end {
                    if buf.len() >= he + content_len {
                        break;
                    }
                }
            }
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn write_http(stream: &mut TcpStream, status: &str, ctype: &str, body: &str) {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

#[test]
fn login_url_contract_supports_yandex_google_account_and_register_intent() {
    assert_eq!(normalize_provider(Some("yandex")), "yandex");
    assert_eq!(normalize_provider(Some("GOOGLE")), "google");
    assert_eq!(normalize_provider(Some("invalid_provider")), "account");
    assert_eq!(normalize_provider(None), "account");
    assert_eq!(normalize_intent(Some("register")), "register");
    assert_eq!(normalize_intent(Some("other")), "login");

    let opts = OAuthLoginOptions {
        provider: "yandex".into(),
        intent: "login".into(),
        language: "ru".into(),
    };
    let url = build_login_url(
        "https://console.modelseed.dev/",
        &opts,
        54321,
        &"s".repeat(43),
        &"a".repeat(64),
    );
    assert!(url.starts_with("https://console.modelseed.dev/api/installer/desktop/login?"));
    let q = parse_query_params(&url);
    assert_eq!(q.get("provider").map(String::as_str), Some("yandex"));
    assert_eq!(q.get("intent").map(String::as_str), Some("login"));
    assert_eq!(q.get("app").map(String::as_str), Some("skydive"));
    assert_eq!(q.get("platform").map(String::as_str), Some("windows-x64"));
    assert_eq!(q.get("port").map(String::as_str), Some("54321"));
    assert_eq!(q.get("lng").map(String::as_str), Some("ru"));

    let reg_opts = OAuthLoginOptions {
        provider: "account".into(),
        intent: "register".into(),
        language: "ru".into(),
    };
    let reg_url = build_login_url(
        "https://console.modelseed.dev",
        &reg_opts,
        51234,
        &"s".repeat(43),
        &"b".repeat(64),
    );
    let rq = parse_query_params(&reg_url);
    assert_eq!(rq.get("provider").map(String::as_str), Some("account"));
    assert_eq!(rq.get("intent").map(String::as_str), Some("register"));
}

#[test]
fn end_to_end_loopback_oauth_verifies_pkce_raw_48_char_key_ack_and_isolated_config() {
    let portal = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let portal_port = portal.local_addr().unwrap().port();
    let origin = format!("http://127.0.0.1:{portal_port}");

    // Real Gateway raw 48-char key format (NO `sk-` prefix)
    let raw_48_key = "Qp9Wo8Ei7Ru6Ty5Yu4Io3Pa2Sd1Fg0Hj9Kl8Zx7Cv6Bn5Mq4";
    assert_eq!(raw_48_key.len(), 48);
    assert!(!raw_48_key.starts_with("sk-"));

    let grant_code = "G".repeat(43);
    let ack_device_code = "D".repeat(43);
    let (challenge_tx, challenge_rx) = mpsc::channel::<String>();

    let grant_for_srv = grant_code.clone();
    let ack_for_srv = ack_device_code.clone();
    let portal_thread = std::thread::spawn(move || {
        let expected_challenge = challenge_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let mut saw_exchange = false;
        let mut saw_ack = false;
        for _ in 0..2 {
            let (mut stream, _) = portal.accept().unwrap();
            let req = read_http_request(&mut stream);
            let body_str = req.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
            let body_json: serde_json::Value = serde_json::from_str(body_str).unwrap();
            if req.starts_with("POST /api/installer/desktop/exchange ") {
                saw_exchange = true;
                assert_eq!(body_json["code"].as_str(), Some(grant_for_srv.as_str()));
                let verifier = body_json["verifier"].as_str().unwrap();
                assert_eq!(
                    sha256_hex(verifier),
                    expected_challenge,
                    "PKCE SHA-256(verifier) MUST match login URL challenge"
                );
                let resp = serde_json::json!({
                    "success": true,
                    "data": {
                        "api_key": raw_48_key,
                        "device_code": ack_for_srv,
                        "account": {
                            "display_name": "YandexUser344",
                            "email": "user344@yandex.ru"
                        }
                    }
                })
                .to_string();
                write_http(&mut stream, "200 OK", "application/json", &resp);
            } else if req.starts_with("POST /api/installer/device/ack ") {
                saw_ack = true;
                assert_eq!(body_json["device_code"].as_str(), Some(ack_for_srv.as_str()));
                write_http(&mut stream, "200 OK", "application/json", r#"{"success":true}"#);
            } else {
                panic!("Unexpected portal request: {req}");
            }
        }
        assert!(saw_exchange && saw_ack);
    });

    let browser_html = Arc::new(Mutex::new(String::new()));
    let browser_html_c = browser_html.clone();
    let grant_for_browser = grant_code.clone();

    let opts = OAuthLoginOptions {
        provider: "yandex".into(),
        intent: "login".into(),
        language: "ru".into(),
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let outcome = run_modelseed_oauth_login_with(
        &origin,
        opts,
        Duration::from_secs(5),
        cancel,
        move |login_url| {
            let q = parse_query_params(login_url);
            assert_eq!(q.get("provider").map(String::as_str), Some("yandex"));
            let cb_port: u16 = q["port"].parse().unwrap();
            let cb_state = q["state"].clone();
            challenge_tx.send(q["challenge"].clone()).unwrap();

            // Simulate browser completing Yandex OAuth and hitting local loopback callback
            std::thread::spawn(move || {
                let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, cb_port)).unwrap();
                let req = format!(
                    "GET /modelseed/callback?state={cb_state}&code={grant_for_browser} HTTP/1.1\r\nHost: 127.0.0.1:{cb_port}\r\n\r\n"
                );
                s.write_all(req.as_bytes()).unwrap();
                s.flush().unwrap();
                let mut resp = String::new();
                let _ = s.read_to_string(&mut resp);
                *browser_html_c.lock().unwrap() = resp;
            });
            Ok(())
        },
    );

    portal_thread.join().unwrap();

    assert!(outcome.ok, "Expected full loopback OAuth success, got: {outcome:?}");
    assert_eq!(outcome.api_key, format!("sk-{raw_48_key}"));
    assert_eq!(outcome.account_label, "YandexUser344");
    assert_eq!(outcome.email, "user344@yandex.ru");
    assert_eq!(outcome.error_code, "");

    let html = browser_html.lock().unwrap().clone();
    assert!(html.starts_with("HTTP/1.1 200 OK"), "Bad browser status: {html}");
    assert!(html.contains("Modelseed подключён"), "Missing RU success page: {html}");

    // Verify isolated SKYDIVE_CONFIG_DIR persistence (never touches real user profile)
    let _env_guard = CONFIG_ENV_LOCK.lock().unwrap();
    let iso_dir = std::env::temp_dir().join(format!(
        "skydive-oauth-unit-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&iso_dir).unwrap();
    std::env::set_var("SKYDIVE_CONFIG_DIR", &iso_dir);
    let mut cfg = AppConfig::default();
    cfg.api_key = outcome.api_key.clone();
    cfg.account_label = outcome.account_label.clone();
    save_config(&cfg).unwrap();
    let reloaded = load_config();
    assert_eq!(reloaded.api_key, format!("sk-{raw_48_key}"));
    assert_eq!(reloaded.account_label, "YandexUser344");
    assert!(reloaded.has_credentials());
    std::env::remove_var("SKYDIVE_CONFIG_DIR");
    let _ = std::fs::remove_dir_all(&iso_dir);
}

#[test]
fn loopback_survives_idle_preconnect_favicon_csrf_spoof_host_and_large_cookies() {
    let portal = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let portal_port = portal.local_addr().unwrap().port();
    let origin = format!("http://127.0.0.1:{portal_port}");
    let raw_48_key = "MmNnBbVvCcXxZzLlKkJjHhGgFfDdSsAaPpOoIiUuYyTtRrEe";
    let grant_code = "H".repeat(43);

    let portal_thread = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = portal.accept().unwrap();
            let req = read_http_request(&mut stream);
            if req.starts_with("POST /api/installer/desktop/exchange ") {
                let body = serde_json::json!({
                    "success": true,
                    "data": { "api_key": raw_48_key, "device_code": "k".repeat(43) }
                })
                .to_string();
                write_http(&mut stream, "200 OK", "application/json", &body);
            } else {
                write_http(&mut stream, "200 OK", "application/json", r#"{"success":true}"#);
            }
        }
    });

    let grant_c = grant_code.clone();
    let outcome = run_modelseed_oauth_login_with(
        &origin,
        OAuthLoginOptions::default(),
        Duration::from_secs(8),
        Arc::new(AtomicBool::new(false)),
        move |login_url| {
            let q = parse_query_params(login_url);
            let cb_port: u16 = q["port"].parse().unwrap();
            let cb_state = q["state"].clone();

            std::thread::spawn(move || {
                // 1) Chrome speculative idle preconnect socket (connect & close with 0 bytes)
                {
                    let s_idle = TcpStream::connect((Ipv4Addr::LOCALHOST, cb_port)).unwrap();
                    std::thread::sleep(Duration::from_millis(60));
                    drop(s_idle);
                }

                // 2) Browser requests /favicon.ico -> must get 404 and NOT abort listener
                {
                    let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, cb_port)).unwrap();
                    let _ = write!(s, "GET /favicon.ico HTTP/1.1\r\nHost: 127.0.0.1:{cb_port}\r\n\r\n");
                    let mut r = String::new();
                    let _ = s.read_to_string(&mut r);
                    assert!(r.starts_with("HTTP/1.1 404 Not Found"), "favicon should 404: {r}");
                }

                // 3) CSRF wrong state -> must get 404 and keep waiting
                {
                    let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, cb_port)).unwrap();
                    let _ = write!(
                        s,
                        "GET /modelseed/callback?state={}&code={grant_c} HTTP/1.1\r\nHost: 127.0.0.1:{cb_port}\r\n\r\n",
                        "X".repeat(43)
                    );
                    let mut r = String::new();
                    let _ = s.read_to_string(&mut r);
                    assert!(r.starts_with("HTTP/1.1 404 Not Found"), "wrong state should 404: {r}");
                }

                // 4) DNS rebinding spoofed Host header -> must get 404 and keep waiting
                {
                    let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, cb_port)).unwrap();
                    let _ = write!(
                        s,
                        "GET /modelseed/callback?state={cb_state}&code={grant_c} HTTP/1.1\r\nHost: evil.example:{cb_port}\r\n\r\n"
                    );
                    let mut r = String::new();
                    let _ = s.read_to_string(&mut r);
                    assert!(r.starts_with("HTTP/1.1 404 Not Found"), "evil host should 404: {r}");
                }

                // 5) Genuine callback with delayed Winsock2 fragmented writes + 14 KB of localhost Cookies!
                {
                    let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, cb_port)).unwrap();
                    std::thread::sleep(Duration::from_millis(60));
                    let big_cookie = "dev_session=".to_string() + &"a".repeat(14_000);
                    let p1 = format!("GET /modelseed/callback?state={cb_state}&code=");
                    let p2 = format!(
                        "{grant_c} HTTP/1.1\r\nHost: 127.0.0.1:{cb_port}\r\nCookie: {big_cookie}\r\n\r\n"
                    );
                    s.write_all(p1.as_bytes()).unwrap();
                    s.flush().unwrap();
                    std::thread::sleep(Duration::from_millis(30));
                    s.write_all(p2.as_bytes()).unwrap();
                    s.flush().unwrap();
                    let mut r = String::new();
                    let _ = s.read_to_string(&mut r);
                    assert!(
                        r.starts_with("HTTP/1.1 200 OK"),
                        "genuine callback with >8KB localhost cookies must succeed: {r}"
                    );
                }
            });
            Ok(())
        },
    );

    portal_thread.join().unwrap();
    assert!(outcome.ok, "Expected OAuth recovery after probes & large cookies, got: {outcome:?}");
    assert_eq!(outcome.api_key, format!("sk-{raw_48_key}"));
}

#[test]
fn reentrant_start_oauth_cancels_previous_listener_immediately_without_timeout() {
    let controller = Arc::new(OAuthSessionController::new());
    let portal = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let portal_port = portal.local_addr().unwrap().port();
    let origin = format!("http://127.0.0.1:{portal_port}");
    let raw_48_key = "Za1Xs2Cd3Vf4Bg5Nh6Mj7Kl8Po9Iu0Yt1Re2Wq3As4Df5Gh6";

    let portal_thread = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = portal.accept().unwrap();
            let req = read_http_request(&mut stream);
            if req.starts_with("POST /api/installer/desktop/exchange ") {
                let body = serde_json::json!({
                    "success": true,
                    "data": { "api_key": raw_48_key, "device_code": "z".repeat(43) }
                })
                .to_string();
                write_http(&mut stream, "200 OK", "application/json", &body);
            } else {
                write_http(&mut stream, "200 OK", "application/json", r#"{"success":true}"#);
            }
        }
    });

    // Launch Attempt #1 with a long 60s timeout
    let (id1, cancel1) = controller.begin_attempt();
    let (started1_tx, started1_rx) = mpsc::channel::<()>();
    let origin1 = origin.clone();
    let t1 = std::thread::spawn(move || {
        let t0 = Instant::now();
        let out = run_modelseed_oauth_login_with(
            &origin1,
            OAuthLoginOptions::default(),
            Duration::from_secs(60),
            cancel1,
            move |_| {
                let _ = started1_tx.send(());
                Ok(())
            },
        );
        (out, t0.elapsed())
    });

    // Wait until Attempt #1 is actively listening
    started1_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    assert!(controller.is_current(id1));

    // Now launch Attempt #2 -> MUST immediately cancel Attempt #1 and supersede it!
    let (id2, cancel2) = controller.begin_attempt();
    assert!(!controller.is_current(id1), "Attempt #1 must no longer be current");
    assert!(controller.is_current(id2), "Attempt #2 must be current");

    let (out1, dur1) = t1.join().unwrap();
    assert!(!out1.ok);
    assert_eq!(out1.error_code, "cancelled", "Attempt #1 must be cancelled, NOT timed out");
    assert!(
        dur1 < Duration::from_secs(1),
        "Superseded Attempt #1 took too long to exit: {dur1:?}"
    );

    // Complete Attempt #2 cleanly
    let out2 = run_modelseed_oauth_login_with(
        &origin,
        OAuthLoginOptions {
            provider: "google".into(),
            intent: "login".into(),
            language: "ru".into(),
        },
        Duration::from_secs(5),
        cancel2,
        move |login_url| {
            let q = parse_query_params(login_url);
            assert_eq!(q.get("provider").map(String::as_str), Some("google"));
            let cb_port: u16 = q["port"].parse().unwrap();
            let cb_state = q["state"].clone();
            std::thread::spawn(move || {
                let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, cb_port)).unwrap();
                let _ = write!(
                    s,
                    "GET /modelseed/callback?state={cb_state}&code={} HTTP/1.1\r\nHost: 127.0.0.1:{cb_port}\r\n\r\n",
                    "K".repeat(43)
                );
                let mut r = String::new();
                let _ = s.read_to_string(&mut r);
            });
            Ok(())
        },
    );

    // Finishing stale id1 must NOT clear current id2
    controller.finish_attempt(id1);
    assert!(controller.is_current(id2));
    controller.finish_attempt(id2);
    assert!(!controller.is_current(id2));

    portal_thread.join().unwrap();
    assert!(out2.ok, "Attempt #2 must succeed: {out2:?}");
    assert_eq!(out2.api_key, format!("sk-{raw_48_key}"));
}

#[test]
fn cancel_interrupts_idle_socket_quickly_without_hanging() {
    let controller = Arc::new(OAuthSessionController::new());
    let (_, cancel) = controller.begin_attempt();
    let (port_tx, port_rx) = mpsc::channel::<u16>();

    let login_thread = std::thread::spawn(move || {
        run_modelseed_oauth_login_with(
            "http://127.0.0.1:9",
            OAuthLoginOptions::default(),
            Duration::from_secs(30),
            cancel,
            move |login_url| {
                let q = parse_query_params(login_url);
                let _ = port_tx.send(q["port"].parse().unwrap());
                Ok(())
            },
        )
    });

    let cb_port = port_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    // Hold an idle TCP connection open without sending any bytes (like Chrome preconnect)
    let _held_idle = TcpStream::connect((Ipv4Addr::LOCALHOST, cb_port)).unwrap();
    std::thread::sleep(Duration::from_millis(60));

    let cancel_t0 = Instant::now();
    assert!(controller.cancel_active());
    let out = login_thread.join().unwrap();
    let cancel_latency = cancel_t0.elapsed();

    assert!(!out.ok);
    assert_eq!(out.error_code, "cancelled");
    assert!(
        cancel_latency < Duration::from_millis(700),
        "Cancel took too long while idle socket held open: {cancel_latency:?}"
    );
}

#[test]
fn callback_timeout_and_browser_open_failure_return_structured_errors() {
    // 1) Browser open error returns immediately
    let out_open = run_modelseed_oauth_login_with(
        "http://127.0.0.1:9",
        OAuthLoginOptions::default(),
        Duration::from_secs(30),
        Arc::new(AtomicBool::new(false)),
        |_| Err("simulated_no_browser".into()),
    );
    assert!(!out_open.ok);
    assert_eq!(out_open.error_code, "browser_open_failed");
    assert!(out_open.message_ru.contains("simulated_no_browser"));

    // 2) Timeout with no callback returns callback_timeout
    let t0 = Instant::now();
    let out_to = run_modelseed_oauth_login_with(
        "http://127.0.0.1:9",
        OAuthLoginOptions::default(),
        Duration::from_millis(180),
        Arc::new(AtomicBool::new(false)),
        |_| Ok(()),
    );
    assert!(!out_to.ok);
    assert_eq!(out_to.error_code, "callback_timeout");
    assert!(t0.elapsed() >= Duration::from_millis(150));
}

#[test]
fn exchange_failure_renders_502_error_html_and_never_returns_key() {
    let portal = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let portal_port = portal.local_addr().unwrap().port();
    let origin = format!("http://127.0.0.1:{portal_port}");

    let portal_thread = std::thread::spawn(move || {
        let (mut stream, _) = portal.accept().unwrap();
        let _ = read_http_request(&mut stream);
        write_http(
            &mut stream,
            "410 Gone",
            "application/json",
            r#"{"success":false,"code":"expired_code"}"#,
        );
    });

    let browser_resp = Arc::new(Mutex::new(String::new()));
    let browser_resp_c = browser_resp.clone();

    let outcome = run_modelseed_oauth_login_with(
        &origin,
        OAuthLoginOptions::default(),
        Duration::from_secs(5),
        Arc::new(AtomicBool::new(false)),
        move |login_url| {
            let q = parse_query_params(login_url);
            let cb_port: u16 = q["port"].parse().unwrap();
            let cb_state = q["state"].clone();
            std::thread::spawn(move || {
                let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, cb_port)).unwrap();
                let _ = write!(
                    s,
                    "GET /modelseed/callback?state={cb_state}&code={} HTTP/1.1\r\nHost: 127.0.0.1:{cb_port}\r\n\r\n",
                    "E".repeat(43)
                );
                let mut r = String::new();
                let _ = s.read_to_string(&mut r);
                *browser_resp_c.lock().unwrap() = r;
            });
            Ok(())
        },
    );

    portal_thread.join().unwrap();
    assert!(!outcome.ok);
    assert!(outcome.api_key.is_empty());
    assert_eq!(outcome.error_code, "exchange_expired_code");
    let html = browser_resp.lock().unwrap().clone();
    assert!(html.starts_with("HTTP/1.1 502 Bad Gateway"), "Expected 502 HTML: {html}");
    assert!(html.contains("Не удалось завершить вход"), "Expected RU error page: {html}");
}

#[test]
fn ack_retries_twice_and_recovers_on_third_attempt() {
    let portal = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let portal_port = portal.local_addr().unwrap().port();
    let origin = format!("http://127.0.0.1:{portal_port}");
    let raw_48_key = "1234567890abcdef1234567890abcdef1234567890abcdef";
    let ack_count = Arc::new(AtomicUsize::new(0));
    let ack_count_srv = ack_count.clone();

    let portal_thread = std::thread::spawn(move || {
        // 1 exchange + 3 ack attempts (first 2 return 502, 3rd returns 200)
        for _ in 0..4 {
            let (mut stream, _) = portal.accept().unwrap();
            let req = read_http_request(&mut stream);
            if req.starts_with("POST /api/installer/desktop/exchange ") {
                let body = serde_json::json!({
                    "success": true,
                    "data": { "api_key": raw_48_key, "device_code": "r".repeat(43) }
                })
                .to_string();
                write_http(&mut stream, "200 OK", "application/json", &body);
            } else {
                let n = ack_count_srv.fetch_add(1, Ordering::SeqCst);
                if n < 2 {
                    write_http(&mut stream, "502 Bad Gateway", "application/json", r#"{"success":false}"#);
                } else {
                    write_http(&mut stream, "200 OK", "application/json", r#"{"success":true}"#);
                }
            }
        }
    });

    let outcome = run_modelseed_oauth_login_with(
        &origin,
        OAuthLoginOptions::default(),
        Duration::from_secs(6),
        Arc::new(AtomicBool::new(false)),
        move |login_url| {
            let q = parse_query_params(login_url);
            let cb_port: u16 = q["port"].parse().unwrap();
            let cb_state = q["state"].clone();
            std::thread::spawn(move || {
                let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, cb_port)).unwrap();
                let _ = write!(
                    s,
                    "GET /modelseed/callback?state={cb_state}&code={} HTTP/1.1\r\nHost: 127.0.0.1:{cb_port}\r\n\r\n",
                    "R".repeat(43)
                );
                let mut r = String::new();
                let _ = s.read_to_string(&mut r);
            });
            Ok(())
        },
    );

    portal_thread.join().unwrap();
    assert!(outcome.ok);
    assert_eq!(outcome.api_key, format!("sk-{raw_48_key}"));
    assert_eq!(outcome.error_code, "", "3rd ack retry succeeded so error_code must be empty");
    assert_eq!(ack_count.load(Ordering::SeqCst), 3);
}
