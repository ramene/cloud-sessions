//! The condensed event log of a cloud session as clean, bounded text entries. All of it is untrusted.
use serde::Serialize;
use serde_json::Value;

pub const EVENT_TEXT: usize = 8 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Event {
    /// The event's own id (`uuid`, `id` or `event_id`), or a stable hash when it has none.
    pub id: String,
    /// The raw `type`: user, assistant, tool_use, tool_result, result, …
    pub kind: String,
    /// A message the user sent (as opposed to the remote run's own output).
    pub user: bool,
    /// Plain text, control and bidi characters removed, capped at 8 KB. Never executed.
    pub text: String,
    /// Milliseconds since the epoch, when the event carries a timestamp.
    pub at: Option<i64>,
}

fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf29ce484222325, |hash, byte| (hash ^ byte as u64).wrapping_mul(0x100000001b3))
}
/// Days since 1970-01-01 of a civil date (proleptic Gregorian; H. Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}
/// `YYYY-MM` (UTC) of a unix time in seconds.
pub fn month_of(unix_secs: u64) -> String {
    let z = (unix_secs / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}")
}
/// An RFC 3339 time (`2026-11-05T10:00:00Z`, `…T10:00:00.123+02:00`) as milliseconds since the epoch; standard
/// library only. None for anything else.
pub fn rfc3339_ms(text: &str) -> Option<i64> {
    let t = text.trim();
    let b = t.as_bytes();
    let num = |from: usize, to: usize| -> Option<i64> { let s = t.get(from..to)?; if !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()) { s.parse().ok() } else { None } };
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') || b[13] != b':' || b[16] != b':' { return None; }
    let (y, mo, d, h, mi, s) = (num(0, 4)?, num(5, 7)?, num(8, 10)?, num(11, 13)?, num(14, 16)?, num(17, 19)?);
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let month_days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !(1..=12).contains(&mo) || d < 1 || d > month_days[(mo - 1) as usize] || h > 23 || mi > 59 || s > 60 { return None; }
    let mut i = 19;
    let mut ms = 0;
    if b.get(i) == Some(&b'.') {
        let start = i + 1;
        i = start;
        while i < b.len() && b[i].is_ascii_digit() { i += 1; }
        if i == start { return None; }
        ms = format!("{:0<3}", &t[start..(start + 3).min(i)]).parse::<i64>().ok()?;
    }
    let offset = match *b.get(i)? {
        b'Z' | b'z' if i + 1 == b.len() => 0,
        sign @ (b'+' | b'-') if i + 6 == b.len() && b[i + 3] == b':' => {
            let o = num(i + 1, i + 3)? * 3600 + num(i + 4, i + 6)? * 60;
            if sign == b'-' { -o } else { o }
        }
        _ => return None,
    };
    Some((days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + s - offset) * 1000 + ms)
}

pub fn clean(text: &str, limit: usize) -> String {
    let text: String = text.chars().filter(|c| !(c.is_control() && *c != '\n' && *c != '\t') && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).collect();
    if text.len() > limit { text.chars().take(limit / 4).collect::<String>() + "\n…" } else { text }
}
pub fn one_line(text: &str, limit: usize) -> String {
    let line = clean(text, limit * 4).split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() > limit { line.chars().take(limit).collect::<String>() + "…" } else { line }
}
/// The first non-empty line of a tool's output, capped, with how many more lines there were.
fn first_line(text: &str, limit: usize) -> String {
    let text = clean(text, limit * 40);
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = one_line(lines.next().unwrap_or(""), limit);
    match lines.count() { 0 => first, more => format!("{first} (+{more} lines)") }
}
/// Plain text of a message `content`: a string, or blocks (text, tool_use, tool_result).
fn content_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks.iter().map(|block| match block["type"].as_str().unwrap_or("text") {
            "tool_use" => format!("▸ {}: {}", block["name"].as_str().unwrap_or("tool"), one_line(&block["input"].to_string(), 160)),
            "tool_result" => format!("◂ {}: {}", if block["is_error"] == true { "error" } else { "result" }, first_line(&content_text(&block["content"]), 200)),
            "thinking" => String::new(),
            _ => block["text"].as_str().unwrap_or("").to_string(),
        }).filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}
fn has_block(content: &Value, kind: &str) -> bool {
    content.as_array().is_some_and(|blocks| blocks.iter().any(|b| b["type"] == kind))
}
fn secs(ms: &Value) -> Option<String> { ms.as_f64().map(|m| format!("{:.1}s", m / 1000.0)) }

/// The list inside an API response: a bare array, `{data: […]}` or `{events: […]}`. Cloud sessions return the
/// newest event first; when every event has a `sequence_num` the list is put back in order, oldest first.
pub fn event_list(body: &Value) -> Vec<Value> {
    let mut list: Vec<Value> = body.as_array().or_else(|| body["data"].as_array()).or_else(|| body["events"].as_array()).cloned().unwrap_or_default();
    let seq = |e: &Value| e["sequence_num"].as_u64().or_else(|| e["sequence_num"].as_str().and_then(|s| s.parse().ok()));
    if !list.is_empty() && list.iter().all(|e| seq(e).is_some()) { list.sort_by_key(|e| seq(e)); }
    list
}

/// What a non-conversation event says, in one short line: provisioning logs, system notices, results.
fn notice(kind: &str, e: &Value) -> Option<String> {
    Some(match kind {
        "env_manager_log" => format!("env[{}] {}", e["data"]["level"].as_str().unwrap_or("info"), e["data"]["content"].as_str()?),
        "system" => {
            let sub = e["subtype"].as_str().unwrap_or("notice");
            match sub {
                "init" => format!("system init: {} · {} · claude {}", e["model"].as_str().unwrap_or("?"), e["cwd"].as_str().unwrap_or("?"), e["claude_code_version"].as_str().unwrap_or("?")),
                _ => format!("system {sub}{}", e["status"].as_str().map(|s| format!(": {s}")).unwrap_or_default()),
            }
        }
        "rate_limit_event" => format!("rate_limit: {} ({})", e["rate_limit_info"]["status"].as_str().unwrap_or("?"), e["rate_limit_info"]["rateLimitType"].as_str().unwrap_or("?")),
        "autocompact_state" => format!("autocompact: {}, threshold {}", if e["value"]["enabled"] == true { "on" } else { "off" }, e["value"]["threshold"]),
        "control_request" => format!("control_request: {} {}", e["request"]["subtype"].as_str().unwrap_or("?"), e["request"]["mode"].as_str().unwrap_or("")).trim_end().to_string(),
        "control_response" => format!("control_response: {}", e["response"]["subtype"].as_str().unwrap_or("?")),
        _ => return None,
    })
}

/// One event object → an entry (None when it has no text). Two shapes are understood: the cloud-sessions envelope
/// `{event_id, event_type, created_at, sequence_num, payload: {…}}` and the bare event (`type`, `message`, …).
pub fn parse_event(envelope: &Value) -> Option<Event> {
    let event = if envelope["payload"].is_object() { &envelope["payload"] } else { envelope };
    let mut kind = envelope["event_type"].as_str().or(event["type"].as_str()).unwrap_or("event");
    let raw = ["uuid", "id", "event_id"].iter().find_map(|key| event[*key].as_str().or(envelope[*key].as_str())).map(str::to_string).unwrap_or_else(|| format!("h{:016x}", fnv(&envelope.to_string())));
    let id: String = raw.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(*c, '_' | '-' | ':' | '.')).take(100).collect();
    let id = if id.is_empty() { format!("h{:016x}", fnv(&envelope.to_string())) } else { id };
    let body_text = [&event["text"], &event["message"]["content"], &event["content"], &event["result"]].into_iter().map(content_text).find(|t| !t.trim().is_empty()).unwrap_or_default();
    // A "user" event made only of tool output is the tool's answer, not something a person said.
    if kind == "user" && has_block(&event["message"]["content"], "tool_result") { kind = "tool_result"; }
    let text = match kind {
        "user" | "assistant" => body_text,
        "tool_use" => format!("▸ {}: {}", event["name"].as_str().or(event["tool_name"].as_str()).unwrap_or("tool"), one_line(&event["input"].to_string(), 160)),
        "tool_result" if event["message"]["content"].is_array() => body_text,
        "tool_result" => format!("◂ result: {}", first_line(&body_text, 200)),
        "result" => {
            let head: Vec<String> = [event["subtype"].as_str().map(str::to_string), event["num_turns"].as_u64().map(|n| format!("{n} turns")), secs(&event["duration_ms"]), event["total_cost_usd"].as_f64().map(|c| format!("${c:.3}"))].into_iter().flatten().collect();
            let answer = event["result"].as_str().unwrap_or("").trim();
            match (head.is_empty(), answer.is_empty()) {
                (true, _) => format!("· result{}", if body_text.is_empty() { String::new() } else { format!(": {}", one_line(&body_text, 300)) }),
                (false, true) => format!("· result: {}", head.join(" · ")),
                (false, false) => format!("· result: {}\n{}", head.join(" · "), answer),
            }
        }
        other => match notice(other, event) {
            Some(line) => format!("· {line}"),
            None => format!("· {other}{}", if body_text.is_empty() { String::new() } else { format!(": {}", one_line(&body_text, 300)) }),
        },
    };
    let text = clean(text.trim(), EVENT_TEXT);
    if text.is_empty() { return None; }
    let at = [&envelope["created_at"], &event["timestamp"], &event["created_at"], &event["ts"]].into_iter().find_map(|t| t.as_str()).and_then(rfc3339_ms);
    Some(Event { id, kind: clean(kind, 40), user: kind == "user", text, at })
}

/// A response body → entries, oldest first.
pub fn parse_events(body: &Value) -> Vec<Event> {
    event_list(body).iter().filter_map(parse_event).collect()
}

/// Whether the log's last event is a `result` (the run is over until someone sends again).
pub fn finished(body: &Value) -> bool {
    event_list(body).last().is_some_and(|e| e["event_type"] == "result" || e["type"] == "result")
}

#[cfg(test)]
pub(crate) mod tests {
    #[test]
    fn rfc3339_and_months_without_chrono() {
        assert_eq!(super::rfc3339_ms("2026-11-05T10:00:00Z"), Some(1_793_872_800_000));
        assert_eq!(super::rfc3339_ms("2026-01-01T10:23:19.652185Z"), super::rfc3339_ms("2026-01-01T10:23:19Z").map(|v| v + 652));
        assert_eq!(super::rfc3339_ms("2026-11-05T12:00:00+02:00"), Some(1_793_872_800_000));
        assert_eq!(super::rfc3339_ms("1970-01-01T00:00:00.5Z"), Some(500));
        assert_eq!(super::rfc3339_ms("2024-02-29T00:00:00Z"), Some(1_709_164_800_000));
        for bad in ["", "2026-13-01T00:00:00Z", "2025-02-29T00:00:00Z", "2026-11-05T10:00:00", "2026-11-05 10:00", "x026-11-05T10:00:00Z"] {
            assert_eq!(super::rfc3339_ms(bad), None, "{bad}");
        }
        assert_eq!(super::month_of(1_793_872_800), "2026-11");
        assert_eq!(super::month_of(0), "1970-01");
        assert_eq!(super::month_of(1_709_164_800), "2024-02");
    }
    use super::*;
    use serde_json::json;

    pub fn sample() -> Value {
        json!({"data": [
            {"uuid": "e1", "type": "user", "message": {"role": "user", "content": "Fix the flaky test"}},
            {"uuid": "e2", "type": "assistant", "message": {"content": [{"type": "text", "text": "On it."}, {"type": "tool_use", "name": "Bash", "input": {"command": "npm test"}}]}},
            {"uuid": "e3", "type": "tool_result", "content": "1 failing\u{202e}"},
            {"uuid": "e4", "type": "result", "result": "Opened a pull request"},
        ]})
    }
    #[test]
    fn events_become_clean_one_line_entries() {
        let parsed = parse_events(&sample());
        assert_eq!(parsed.len(), 4);
        assert!(parsed[0].user && parsed[0].text == "Fix the flaky test");
        assert_eq!(parsed[1].text, "On it.\n▸ Bash: {\"command\":\"npm test\"}");
        assert_eq!(parsed[2].text, "◂ result: 1 failing");
        assert!(parsed[3].text.starts_with("· result: Opened"));
        assert!(finished(&sample()));
        assert!(parse_events(&json!({"nope": 1})).is_empty());
    }
    const CLOUD: &str = include_str!("../tests/fixtures/cloud-events-session.json");
    fn cloud() -> Value { serde_json::from_str(CLOUD).unwrap() }

    #[test]
    fn cloud_envelopes_decode_to_real_lines_in_order_and_never_to_a_bare_event_label() {
        let parsed = parse_events(&cloud());
        assert_eq!(parsed.len(), 13);
        assert!(parsed.iter().all(|e| e.text != "· event" && e.kind != "event"));
        let kinds: Vec<&str> = parsed.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(kinds[..3], ["control_request", "user", "env_manager_log"], "sorted oldest first by sequence_num");
        assert_eq!(*kinds.last().unwrap(), "result");
        assert!(finished(&cloud()));
        let by = |k: &str| parsed.iter().find(|e| e.kind == k).unwrap();
        assert!(by("user").user && by("user").text.starts_with("Test only."));
        assert_eq!(by("env_manager_log").text, "· env[info] Allocating sandbox");
        assert_eq!(by("control_request").text, "· control_request: set_permission_mode auto");
        assert_eq!(by("rate_limit_event").text, "· rate_limit: allowed (seven_day)");
        assert!(by("tool_result").text.starts_with("◂ result: uname: Linux") && !by("tool_result").user);
        assert!(parsed.iter().any(|e| e.text.starts_with("▸ Bash: {\"command\":\"echo")));
        assert!(parsed.iter().any(|e| e.kind == "assistant" && e.text.starts_with("tmux is present")));
        assert!(parsed.iter().any(|e| e.text.starts_with("· system init: claude-sonnet-5-5 · /home/user/your-repo · claude 2.1.319")));
        assert!(parsed.iter().any(|e| e.text == "· system permission_check_status: checking"));
        let result = by("result");
        assert!(result.text.starts_with("· result: success · 3 turns · 27.3s · $0.155\n**Step 1 facts**"), "{}", result.text);
        assert_eq!(result.at, Some(1767262999652), "the envelope's created_at is the time");
    }
    #[test]
    fn unknown_types_keep_their_own_label_and_tool_errors_say_so() {
        let odd = parse_event(&json!({"event_type": "brand_new_thing", "created_at": "2026-01-01T10:00:00Z", "payload": {"type": "brand_new_thing", "x": 1}})).unwrap();
        assert_eq!(odd.text, "· brand_new_thing");
        let err = parse_event(&json!({"type": "user", "message": {"content": [{"type": "tool_result", "is_error": true, "content": "nope\nsecond"}]}})).unwrap();
        assert_eq!((err.kind.as_str(), err.text.as_str()), ("tool_result", "◂ error: nope (+1 lines)"));
    }
    #[test]
    fn ids_are_stable_without_an_id_and_hostile_text_is_capped() {
        let event = json!({"type": "assistant", "text": "x".repeat(100_000)});
        let (a, b) = (parse_event(&event).unwrap(), parse_event(&event).unwrap());
        assert_eq!(a.id, b.id);
        assert!(a.text.len() < 4000);
    }
}
