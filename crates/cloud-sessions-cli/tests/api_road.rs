//! The Claude Platform API road (ids that begin with sesn_) against a fake HTTP server that records every request.
//! No network, no real key: the key is made at run time and must never show up in any output.
mod support;
use cloud_sessions_cli::{list_text, mcp, run, watch, Ctx};
use serde_json::{json, Value};
use support::{leaks, merge_config, scratch, serve, with_key, Request, Seen};

fn ev_page(rows: Value, next: Option<&str>) -> String {
    json!({"data": rows, "next_page": next}).to_string()
}
fn session(id: &str, status: &str, used: &str, limit: Option<&str>) -> Value {
    let mut s = json!({"id": id, "title": format!("Title of {id}"), "status": status, "usage": {"list_cost": {"amount": used, "currency": "USD"}},
                       "created_at": "2026-11-05T10:00:00Z", "updated_at": "2026-11-05T10:20:00Z", "stats": {"active_seconds": 120, "duration_seconds": 960}});
    if let Some(l) = limit {
        s["budget"] = json!({"type": "limit", "max_list_cost": {"amount": l, "currency": "USD"}});
    }
    s
}
fn msg(id: &str, text: &str) -> Value {
    json!({"id": id, "type": "agent.message", "content": [{"type": "text", "text": text}], "processed_at": "2026-11-05T10:15:00Z"})
}
fn idle(id: &str, why: &str) -> Value {
    json!({"id": id, "type": "session.status_idle", "stop_reason": {"type": why}, "processed_at": "2026-11-05T10:16:00Z"})
}

fn route(r: &Request) -> (u16, String) {
    let p = r.path.as_str();
    match p {
        "/v1/sessions/sesn_01Done" => (200, session("sesn_01Done", "idle", "1234", Some("4000")).to_string()),
        "/v1/sessions/sesn_01Done/events?order=desc" => (200, ev_page(json!([idle("ev3", "end_turn"), msg("ev2", "Line one\nVERDICT: PASS all good\nlast line"), {"id": "ev1", "type": "user.message", "content": [{"type": "text", "text": "Do it"}]}]), None)),
        "/v1/sessions/sesn_01Empty" => (200, session("sesn_01Empty", "running", "0", None).to_string()),
        "/v1/sessions/sesn_01Empty/events?order=desc" => (200, ev_page(json!([{"id": "u1", "type": "user.message", "content": [{"type": "text", "text": "Start"}]}]), None)),
        "/v1/sessions/sesn_01Budget" => (200, session("sesn_01Budget", "idle", "2000", Some("2000")).to_string()),
        "/v1/sessions/sesn_01Budget/events?order=desc" => (200, ev_page(json!([idle("b3", "budget_reached"), msg("b2", "Half way there")]), None)),
        "/v1/sessions/sesn_01Paged/events?order=desc" => (200, ev_page(json!([msg("p6", "six"), msg("p5", "five")]), Some("pg2"))),
        "/v1/sessions/sesn_01Paged/events?order=desc&page=pg2" => (200, ev_page(json!([msg("p4", "four"), msg("p3", "three")]), Some("pg3"))),
        "/v1/sessions/sesn_01Paged/events?order=desc&page=pg3" => (200, ev_page(json!([msg("p2", "two"), msg("p1", "one")]), None)),
        "/v1/sessions?limit=100" => (200, ev_page(json!([session("sesn_01Done", "idle", "1234", Some("4000"))]), Some("l2"))),
        "/v1/sessions?limit=100&page=l2" => (200, ev_page(json!([session("sesn_01Budget", "idle", "2000", Some("2000"))]), None)),
        "/v1/sessions/sesn_01E401/events?order=desc" | "/v1/sessions/sesn_01E401" => (401, r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#.into()),
        "/v1/sessions/sesn_01E429/events?order=desc" | "/v1/sessions/sesn_01E429" => (429, r#"{"error":{"message":"slow down"}}"#.into()),
        "/v1/sessions/sesn_01E500/events?order=desc" | "/v1/sessions/sesn_01E500" => (500, "<html>oops</html>".into()),
        "/v1/sessions/sesn_01ECut/events?order=desc" | "/v1/sessions/sesn_01ECut" => (0, r#"{"data":[{"id":"x""#.into()),
        "/v1/code/sessions/session_01Code1234/events" => (200, r#"{"data":[{"uuid":"c1","type":"assistant","message":{"content":"VERDICT: PASS from code"}},{"uuid":"c2","type":"result","subtype":"success","result":"done","num_turns":2,"duration_ms":3000,"total_cost_usd":0.5}]}"#.into()),
        _ => (404, r#"{"error":{"message":"not found"}}"#.into()),
    }
}

fn ctx(home: &std::path::Path, base: &str) -> Ctx {
    Ctx {
        home: home.into(),
        claude: None,
        api: Some(base.into()),
        token: Box::new(|| Ok("code-road-token".into())),
        now: || 1_800_000_000,
        repos: vec![],
        daily_cap: 5,
    }
}
fn a(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}
fn call(c: &Ctx, verb: &str, args: &[&str]) -> Result<Value, String> {
    run(c, verb, &a(args), &mut std::io::empty())
}
fn paths(seen: &Seen) -> Vec<String> {
    seen.lock()
        .unwrap()
        .iter()
        .map(|r| r.path.clone())
        .collect()
}

#[test]
fn the_id_decides_the_road() {
    let (base, seen) = serve(route);
    let home = scratch("roads");
    let key = with_key(&home, 0o600);
    let c = ctx(&home, &base);
    let code = call(&c, "events", &["session_01Code1234"]).unwrap();
    assert_eq!(code["events"][0]["id"], "c1");
    let api = call(&c, "events", &["sesn_01Done"]).unwrap();
    assert_eq!(
        api["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["ev1", "ev2", "ev3"],
        "oldest first"
    );
    assert_eq!(
        (api["finished"].as_bool(), api["cursor"].as_str()),
        (Some(true), Some("ev3"))
    );
    let link = call(
        &c,
        "events",
        &["https://platform.claude.com/workspaces/default/sessions/sesn_01Done"],
    )
    .unwrap();
    assert_eq!(link["session_id"], "sesn_01Done");
    let log = seen.lock().unwrap().clone();
    assert_eq!(log[0].path, "/v1/code/sessions/session_01Code1234/events");
    assert!(
        log[0].header("x-api-key").is_none(),
        "the API key never goes to the claude.ai road"
    );
    assert_eq!(
        log[0].header("authorization"),
        Some("Bearer code-road-token")
    );
    let api_req = &log[1];
    assert_eq!(api_req.path, "/v1/sessions/sesn_01Done/events?order=desc");
    assert_eq!(api_req.header("x-api-key"), Some(key.as_str()));
    assert_eq!(api_req.header("anthropic-version"), Some("2023-06-01"));
    assert_eq!(
        api_req.header("anthropic-beta"),
        Some("managed-agents-2026-04-01")
    );
    assert_eq!(api_req.header("content-type"), Some("application/json"));
    assert!(
        api_req.header("authorization").is_none(),
        "the claude.ai token never goes to the API road"
    );
}

#[test]
fn the_api_road_is_off_until_the_person_sets_the_key_file() {
    let (base, seen) = serve(route);
    let home = scratch("off");
    let c = ctx(&home, &base);
    let err = call(&c, "report", &["sesn_01Done"]).unwrap_err();
    assert!(err.contains("auth set-api-key-file"), "{err}");
    assert!(
        seen.lock().unwrap().is_empty(),
        "no request without the key file"
    );
    let list = call(&c, "list", &[]).unwrap();
    assert!(
        list.get("api_error").is_none(),
        "list without the API is as before"
    );
    let refused = cloud_sessions_cli::auth::auth(
        &home,
        &a(&["set-api-key-file", "/tmp/x"]),
        &mut std::io::empty(),
        false,
        &mut std::io::sink(),
    )
    .unwrap_err();
    assert!(refused.contains("at a terminal"));
}

#[test]
fn a_key_file_with_mode_644_is_refused_with_how_to_mend_it() {
    let (base, seen) = serve(route);
    let home = scratch("644");
    let key = with_key(&home, 0o644);
    let c = ctx(&home, &base);
    let err = call(&c, "report", &["sesn_01Done"]).unwrap_err();
    assert!(err.contains("chmod 600") && !leaks(&err, &key), "{err}");
    let list = call(&c, "list", &[]).unwrap();
    assert!(list["api_error"].as_str().unwrap().contains("chmod 600"));
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn events_follow_pages_and_the_cursor_stops_early() {
    let (base, seen) = serve(route);
    let home = scratch("paging");
    with_key(&home, 0o600);
    let c = ctx(&home, &base);
    let all = call(&c, "events", &["sesn_01Paged"]).unwrap();
    assert_eq!(all["events"].as_array().unwrap().len(), 6);
    assert_eq!(all["events"][0]["text"], "one");
    assert_eq!(paths(&seen).len(), 3);
    seen.lock().unwrap().clear();
    let newer = call(&c, "events", &["sesn_01Paged", "--after", "p5"]).unwrap();
    assert_eq!(
        newer["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["p6"]
    );
    assert_eq!(
        paths(&seen).len(),
        1,
        "the cursor was on page 1: no more pages are read"
    );
    let none = call(&c, "events", &["sesn_01Paged", "--after", "p6"]).unwrap();
    assert_eq!(
        (
            none["events"].as_array().unwrap().len(),
            none["cursor"].as_str()
        ),
        (0, Some("p6"))
    );
}

#[test]
fn list_shows_both_kinds_in_one_table_with_cost() {
    let (base, _) = serve(route);
    let home = scratch("list");
    with_key(&home, 0o600);
    let c = ctx(&home, &base);
    call(&c, "track", &["session_01Code1234", "--title", "Code work"]).unwrap();
    let list = call(&c, "list", &[]).unwrap();
    let rows = list["sessions"].as_array().unwrap();
    assert_eq!(
        rows.len(),
        3,
        "one tracked claude.ai session and two API sessions over two pages"
    );
    assert_eq!(rows[1]["kind"], "api");
    assert_eq!(rows[1]["cost"], "$12.34 / $40.00");
    assert_eq!(
        rows[1]["url"],
        "https://platform.claude.com/workspaces/default/sessions/sesn_01Done"
    );
    let text = list_text(&list);
    assert!(
        text.contains("Cloud sessions (3: 1 claude.ai/code, 2 Claude Platform API):"),
        "{text}"
    );
    assert!(
        text.contains("Title of sesn_01Done  [idle]  $12.34 / $40.00  2026-11-05T10:20:00Z"),
        "{text}"
    );
    assert!(text.contains("Code work"));
    let tracked = call(&c, "list", &["--tracked"]).unwrap();
    assert_eq!(
        tracked["sessions"].as_array().unwrap().len(),
        1,
        "--tracked makes no API request"
    );
}

#[test]
fn report_gives_the_last_message_whole_the_stop_reason_and_the_verdict() {
    let (base, _) = serve(route);
    let home = scratch("report");
    with_key(&home, 0o600);
    let c = ctx(&home, &base);
    let r = call(&c, "report", &["sesn_01Done"]).unwrap();
    assert_eq!(
        r["last_message"],
        "Line one\nVERDICT: PASS all good\nlast line"
    );
    assert_eq!(
        (r["stop_reason"].as_str(), r["verdict"].as_str()),
        (Some("end_turn"), Some("VERDICT: PASS all good"))
    );
    assert_eq!(
        (
            r["cost_used"].as_str(),
            r["cost_limit"].as_str(),
            r["seconds"].as_i64()
        ),
        (Some("$12.34"), Some("$40.00"), Some(960))
    );
    assert_eq!(r["active_seconds"].as_i64(), Some(120));
    assert!(r["untrusted"].is_string());
    let empty = call(&c, "report", &["sesn_01Empty"]).unwrap();
    assert!(
        empty["last_message"].is_null()
            && empty["verdict"].is_null()
            && empty["stop_reason"].is_null()
    );
    assert_eq!(empty["note"], "The session has no agent message yet.");
    assert_eq!(empty["cost_limit"], Value::Null);
    let code = call(&c, "report", &["session_01Code1234"]).unwrap();
    assert_eq!(
        (
            code["kind"].as_str(),
            code["verdict"].as_str(),
            code["turns"].as_u64()
        ),
        (Some("code"), Some("VERDICT: PASS from code"), Some(2))
    );
    let budget = call(&c, "report", &["sesn_01Budget"]).unwrap();
    assert_eq!(
        (
            budget["stop_reason"].as_str(),
            budget["budget_reached"].as_bool()
        ),
        (Some("budget_reached"), Some(true))
    );
}

#[test]
fn watch_ends_when_the_session_is_idle_and_prints_the_report() {
    let (base, _) = serve(route);
    let home = scratch("watch");
    with_key(&home, 0o600);
    let c = ctx(&home, &base);
    let mut lines = Vec::new();
    let end = watch(
        &c,
        &a(&["sesn_01Budget", "--interval", "1", "--max-seconds", "30"]),
        &mut |v| lines.push(v),
    )
    .unwrap();
    assert_eq!(lines.len(), 2);
    assert_eq!(
        (
            end["reason"].as_str(),
            end["report"]["stop_reason"].as_str()
        ),
        (Some("idle"), Some("budget_reached"))
    );
}

#[test]
fn mcp_cloud_report_reads_both_roads() {
    let (base, _) = serve(route);
    let home = scratch("mcp");
    with_key(&home, 0o600);
    let c = ctx(&home, &base);
    let reply = mcp::handle(&c, &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "cloud_report", "arguments": {"session": "sesn_01Done"}}})).unwrap();
    assert_eq!(reply["result"]["isError"], false);
    assert!(reply["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("VERDICT: PASS all good"));
    let list = mcp::handle(
        &c,
        &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    )
    .unwrap();
    for t in list["result"]["tools"].as_array().unwrap() {
        if ["cloud_list", "cloud_events", "cloud_report"].contains(&t["name"].as_str().unwrap()) {
            assert!(
                t["description"].as_str().unwrap().contains("untrusted"),
                "{}",
                t["name"]
            );
        }
    }
}

/// Run the real program; (exit code, stdout + stderr).
pub fn program(home: &std::path::Path, base: &str, args: &[&str]) -> (i32, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_cloud-sessions"))
        .args(args)
        .env("CLOUD_SESSIONS_HOME", home)
        .env("CLOUD_SESSIONS_API", base)
        .env_remove("CLOUD_SESSIONS_USE_CLAUDE_LOGIN")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

#[test]
fn http_errors_and_a_cut_answer_are_one_plain_sentence_and_a_non_zero_exit() {
    let (base, _) = serve(route);
    let home = scratch("errors");
    let key = with_key(&home, 0o600);
    for (id, needle) in [
        ("sesn_01E401", "refused the API key (HTTP 401)"),
        ("sesn_01Nope", "does not know that session (HTTP 404)"),
        ("sesn_01E429", "rate limiting"),
        ("sesn_01E500", "server error (HTTP 500)"),
        ("sesn_01ECut", "cut off"),
    ] {
        for verb in ["events", "report", "watch"] {
            let (code, out) = program(
                &home,
                &base,
                &[verb, id, "--max-seconds", "1"]
                    .iter()
                    .take(if verb == "watch" { 4 } else { 2 })
                    .copied()
                    .collect::<Vec<_>>(),
            );
            assert_ne!(code, 0, "{verb} {id}: {out}");
            let v: Value = serde_json::from_str(out.trim())
                .unwrap_or_else(|_| panic!("{verb} {id}: one JSON line: {out}"));
            let error = v["error"].as_str().unwrap();
            assert!(error.contains(needle), "{verb} {id}: {error}");
            assert!(
                !error.contains("<html") && !error.contains('{') && error.ends_with('.'),
                "{verb} {id}: a plain sentence: {error}"
            );
            assert!(!leaks(&out, &key), "{verb} {id} leaked the key");
        }
    }
}

#[test]
fn no_verb_ever_shows_the_key() {
    let (base, seen) = serve(route);
    let home = scratch("leak");
    let key = with_key(&home, 0o600);
    merge_config(&home, json!({"mcp_spending_tools": true}));
    let mut outputs = Vec::new();
    for args in [
        vec!["events", "sesn_01Done"],
        vec!["events", "sesn_01Done", "--raw"],
        vec!["events", "sesn_01Paged", "--after", "p3"],
        vec!["report", "sesn_01Done"],
        vec!["report", "sesn_01Empty"],
        vec!["watch", "sesn_01Done", "--max-seconds", "2"],
        vec!["list"],
        vec!["list", "--json"],
        vec!["auth", "status"],
        vec!["auth", "api-key-status"],
        vec!["auth", "set-api-key-file", "/tmp/nothing"],
        vec!["events", "sesn_01E401"],
        vec!["report", "sesn_01ECut"],
        vec!["limit", "sesn_01Done", "30"],
        vec!["limit", "sesn_01Done", "5"],
        vec!["send", "sesn_01Done", "--message", "hello"],
        vec!["cast", "sesn_01Done"],
        vec!["events", "sesn_bad/../x"],
        vec!["--help"],
    ] {
        outputs.push(program(&home, &base, &args).1);
    }
    for (i, out) in outputs.iter().enumerate() {
        assert!(!leaks(out, &key), "output {i} leaked the key: {out}");
    }
    let client = cloud_sessions_core::platform::Platform::new(Some(&base), &key).unwrap();
    assert!(!leaks(&format!("{client:?}"), &key), "Debug print");
    assert!(
        seen.lock()
            .unwrap()
            .iter()
            .all(|r| !leaks(&r.path, &key) && !leaks(&r.body, &key)),
        "the key rides only in its header"
    );
    for entry in std::fs::read_dir(&home).unwrap() {
        let path = entry.unwrap().path();
        if path.file_name().unwrap() != "api-key" {
            assert!(
                !leaks(&std::fs::read_to_string(&path).unwrap_or_default(), &key),
                "{} holds the key",
                path.display()
            );
        }
    }
}
