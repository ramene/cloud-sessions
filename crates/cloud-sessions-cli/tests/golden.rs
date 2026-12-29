//! The verbs that worked before 0.3.0 answer byte for byte as they did (outputs recorded from 0.2.5 into
//! tests/fixtures/golden/). A loopback mock of the claude.ai road; no network, no keychain, no real token.
//! Record again (only on purpose) with `GOLDEN_RECORD=1 cargo test --test golden`.
use cloud_sessions_cli::{mcp, run, watch, Ctx};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};

const LOG: &str = r#"{"data":[{"uuid":"e1","type":"user","message":{"content":"Fix it"}},{"uuid":"e2","type":"assistant","message":{"content":"Done. VERDICT: PASS"},"timestamp":"2026-11-05T10:00:00Z"},{"uuid":"e3","type":"result","result":"PR opened"}]}"#;

fn mock() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
            loop {
                let mut h = String::new();
                reader.read_line(&mut h).unwrap();
                if h.trim().is_empty() {
                    break;
                }
            }
            let (status, body) = match path.as_str() {
                "/v1/code/sessions/session_01Gold12345/events" => (200, LOG.to_string()),
                "/v1/code/sessions/session_01Denied999/events" => (401, r#"{"error":{"message":"no"}}"#.to_string()),
                "/v1/code/sessions" => (200, json!({"data": [{"id": "session_01Gold12345", "title": "Gold", "status": "idle", "last_event_at": "2026-11-05T10:00:00Z"}]}).to_string()),
                "/v1/code/triggers" => (200, json!({"data": [{"id": "trig_g", "name": "Nightly", "enabled": true, "cron_expression": "0 3 * * *"}]}).to_string()),
                "/v1/code/sessions?trigger_id=trig_g" => (200, json!({"data": [{"id": "cse_01Run0", "title": "run", "status": "completed", "created_at": "2026-11-07T03:00:00Z"}]}).to_string()),
                _ => (404, r#"{"error":"nope"}"#.to_string()),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    base
}

fn home() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cs-golden-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
fn ctx(home: &Path, api: &str) -> Ctx {
    Ctx {
        home: home.into(),
        claude: None,
        api: Some(api.into()),
        token: Box::new(|| Ok("sk-ant-oat-test".into())),
        now: || 1_800_000_000,
        repos: vec![],
        daily_cap: 5,
    }
}
fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}
fn answer(c: &Ctx, verb: &str, a: &[&str]) -> String {
    match run(c, verb, &args(a), &mut std::io::empty()) {
        Ok(v) => v.to_string(),
        Err(e) => json!({"ok": false, "error": e}).to_string(),
    }
}

#[test]
fn old_verbs_answer_byte_for_byte_as_in_0_2_5() {
    let base = mock();
    let home = home();
    let c = ctx(&home, &base);
    let mut out: Vec<(String, String)> = Vec::new();
    let mut put = |name: &str, text: String| out.push((name.to_string(), text));
    put("events", answer(&c, "events", &["session_01Gold12345"]));
    put(
        "events_after",
        answer(
            &c,
            "events",
            &[
                "https://claude.ai/code/session_01Gold12345",
                "--after",
                "e1",
            ],
        ),
    );
    put(
        "events_raw",
        answer(&c, "events", &["session_01Gold12345", "--raw"]),
    );
    put("events_401", answer(&c, "events", &["session_01Denied999"]));
    put("events_404", answer(&c, "events", &["session_01Missing99"]));
    put("events_bad_id", answer(&c, "events", &["../etc"]));
    put("list_no_login", answer(&c, "list", &[]));
    put(
        "track",
        answer(
            &c,
            "track",
            &[
                "session_01Gold12345",
                "--title",
                "Gold",
                "--repo",
                "acme/widgets",
            ],
        ),
    );
    put("list_tracked", answer(&c, "list", &["--tracked"]));
    std::fs::write(home.join("claude-login-consent"), "allowed\n").unwrap();
    put("list_account", answer(&c, "list", &[]));
    put(
        "list_text",
        cloud_sessions_cli::list_text(&run(&c, "list", &[], &mut std::io::empty()).unwrap()),
    );
    put("routines", answer(&c, "routines", &[]));
    put(
        "mark",
        answer(
            &c,
            "mark",
            &["session_01Gold12345", "--seen", "2026-01-01T00:00:00Z"],
        ),
    );
    put("untrack", answer(&c, "untrack", &["session_01Gold12345"]));
    put(
        "start_no_allowlist",
        answer(&c, "start", &["--dir", "/nonexistent", "--prompt", "x"]),
    );
    put(
        "send_empty",
        answer(&c, "send", &["session_01Gold12345", "--message", ""]),
    );
    put("unknown_verb", answer(&c, "frobnicate", &[]));
    put(
        "unknown_flag",
        answer(&c, "events", &["session_01Gold12345", "--nope"]),
    );
    let mut lines = Vec::new();
    let end = watch(
        &c,
        &args(&[
            "session_01Gold12345",
            "--interval",
            "1",
            "--max-seconds",
            "5",
        ]),
        &mut |v| lines.push(v.to_string()),
    )
    .unwrap();
    lines.push(end.to_string());
    put("watch", lines.join("\n"));
    let reply = mcp::handle(&c, &json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "cloud_events", "arguments": {"session": "session_01Gold12345"}}})).unwrap();
    put("mcp_cloud_events", reply.to_string());
    let reply = mcp::handle(&c, &json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "cloud_list", "arguments": {"tracked": true}}})).unwrap();
    put("mcp_cloud_list_tracked", reply.to_string());
    let status = cloud_sessions_cli::auth::auth(
        &home,
        &args(&["status"]),
        &mut std::io::empty(),
        false,
        &mut std::io::sink(),
    )
    .unwrap();
    put("auth_status", status.to_string());
    let refused = cloud_sessions_cli::auth::auth(
        &home,
        &args(&["use-claude-login"]),
        &mut std::io::empty(),
        false,
        &mut std::io::sink(),
    )
    .unwrap_err();
    put("auth_use_claude_login_no_tty", refused);

    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/golden");
    let record = std::env::var("GOLDEN_RECORD").is_ok_and(|v| v == "1");
    if record {
        std::fs::create_dir_all(&dir).unwrap();
    }
    for (name, text) in out {
        let text = text.replace(&home.display().to_string(), "<home>");
        let file = dir.join(format!("{name}.txt"));
        if record {
            std::fs::write(&file, &text).unwrap();
        } else {
            let want =
                std::fs::read_to_string(&file).unwrap_or_else(|_| panic!("missing golden {name}"));
            assert_eq!(text, want, "{name} changed");
        }
    }
    let _ = Value::Null;
}
