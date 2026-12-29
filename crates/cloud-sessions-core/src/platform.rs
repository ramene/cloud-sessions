//! The Claude Platform API road: Managed Agents sessions, whose ids begin with `sesn_`. An API key (the caller
//! reads it; this crate stores none) goes in the `x-api-key` header to `https://api.anthropic.com` only (or a
//! loopback test server). The key is never in a `Debug` print, an error text or an output.
//!
//! From the API documentation and from the owner's calls against the real API on 2026-12-28 (checked here only
//! against a fake server): `GET /v1/sessions?limit=N`, `GET /v1/sessions/{id}` (status, usage.list_cost, budget,
//! stats.active_seconds, stats.duration_seconds), `GET /v1/sessions/{id}/events?order=desc` (`{"data":[…]}`, newest first;
//! session.status_idle and session.thread_status_idle with stop_reason; agent.message with processed_at),
//! `POST /v1/sessions/{id}` (budget), `POST /v1/sessions/{id}/events` (user.message; also while running or idle),
//! `POST /v1/agents` and `POST /v1/sessions` with the bodies `launch` sends. UNVERIFIED where used: paging
//! (`next_page` / `page=`), `title`, `created_at`, `updated_at` and `agent` on a listed session, and the event type
//! `session.status_terminated`.
use crate::events::{self, Event};
use crate::Result;
use serde_json::{json, Value};
use std::io::Read;
use std::time::Duration;

pub const API: &str = "https://api.anthropic.com";
pub const BETA: &str = "managed-agents-2026-04-01";
pub const VERSION_HEADER: &str = "2023-06-01";
const SERVICE: &str = "The Claude Platform API";
const LIMIT: u64 = 16 * 1024 * 1024;
/// Safety cap on pages followed by one call.
pub const MAX_PAGES: usize = 20;

/// An API key. Its `Debug` form never shows the value.
#[derive(Clone)]
pub struct ApiKey(String);
impl std::fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ApiKey(<hidden>)")
    }
}

/// True when the text names a Claude Platform API session: a `sesn_…` id or a platform.claude.com session page.
pub fn is_platform_id(input: &str) -> bool {
    let text = input.trim();
    text.starts_with("sesn_") || text.starts_with("https://platform.claude.com/")
}

/// `sesn_…` or `https://platform.claude.com/workspaces/<ws>/sessions/sesn_…` → the id.
pub fn parse_platform_id(input: &str) -> Result<String> {
    let text = input.trim();
    let last = match text.strip_prefix("https://platform.claude.com/") {
        Some(path) => path
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or(""),
        None => text,
    };
    let rest = last.strip_prefix("sesn_").unwrap_or("");
    if (4..=100).contains(&rest.len())
        && rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        Ok(last.to_string())
    } else {
        Err("That is not a valid API session id (sesn_…) or link.".into())
    }
}

/// The page of a session for a person.
pub fn session_url(id: &str) -> String {
    format!("https://platform.claude.com/workspaces/default/sessions/{id}")
}

/// US cents from `{"amount":"1234","currency":"USD"}` (the amount is cents, as a string).
pub fn cents(money: &Value) -> Option<u64> {
    match &money["amount"] {
        Value::String(s) => s.trim().parse().ok(),
        Value::Number(n) => n.as_u64(),
        _ => None,
    }
}
/// Milliseconds since the epoch from an RFC 3339 time.
pub fn time_ms(text: &str) -> Option<i64> {
    events::rfc3339_ms(text)
}
/// `YYYY-MM` (UTC) of a unix time.
pub fn month_of(unix_secs: u64) -> String {
    events::month_of(unix_secs)
}
/// `1234` → `$12.34`.
pub fn dollars(cents: u64) -> String {
    format!("${}.{:02}", cents / 100, cents % 100)
}
/// `"12.5"` or `"12"` or `"$12.50"` → 1250 cents; at most two decimals, at most 1 000 000 dollars.
pub fn parse_dollars(text: &str) -> Result<u64> {
    let t = text.trim().trim_start_matches('$');
    let (whole, frac) = t.split_once('.').unwrap_or((t, ""));
    let ok = !whole.is_empty()
        && whole.len() <= 7
        && whole.bytes().all(|b| b.is_ascii_digit())
        && frac.len() <= 2
        && frac.bytes().all(|b| b.is_ascii_digit());
    if !ok {
        return Err("Give the amount in dollars, like 40 or 12.50.".into());
    }
    let frac = format!("{frac:0<2}");
    Ok(whole.parse::<u64>().unwrap_or(0) * 100 + frac.parse::<u64>().unwrap_or(0))
}

/// One API event as the shared `Event` shape: `agent.message` gives its text, `session.status_idle` its stop reason,
/// `user.message` the prompt; other types keep a `· <type>` label. Text is cleaned and capped.
pub fn parse_event(value: &Value) -> Option<Event> {
    let id = value["id"].as_str()?.to_string();
    let kind = value["type"].as_str().unwrap_or("event").to_string();
    let text = match kind.as_str() {
        "agent.message" | "user.message" => message_text(value),
        "session.status_idle" | "session.thread_status_idle" => format!(
            "· idle: {}",
            value["stop_reason"]["type"].as_str().unwrap_or("unknown")
        ),
        other => format!("· {other}"),
    };
    let at = value["processed_at"]
        .as_str()
        .or(value["created_at"].as_str())
        .and_then(time_ms);
    Some(Event {
        id,
        user: kind.starts_with("user."),
        kind,
        text: events::clean(&text, 20_000),
        at,
    })
}
/// All `text` blocks of a message's `content`, joined by newlines (whole, uncapped; clean it before showing it).
pub fn message_text(value: &Value) -> String {
    value["content"]
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter(|b| b["type"] == "text")
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

/// The service's status as a plain sentence. The body's own message is kept only when short; nothing secret is in it
/// (the caller also strips its secrets with `redact`).
pub fn error_message(status: u16, body: &str) -> String {
    let parsed: Option<Value> = serde_json::from_str(body).ok();
    let detail = parsed
        .as_ref()
        .and_then(|v| v["error"]["message"].as_str().or(v["message"].as_str()))
        .map(|m| events::one_line(m, 200));
    match status {
        401 | 403 => format!("{SERVICE} refused the API key (HTTP {status}). Check the key in your key file, or set another with `cloud-sessions auth set-api-key-file <path>`."),
        404 => format!("{SERVICE} does not know that session (HTTP 404). Check the id with `cloud-sessions list`."),
        429 => format!("{SERVICE} is rate limiting these requests (HTTP 429). Wait a minute and try again."),
        500..=599 => format!("{SERVICE} had a server error (HTTP {status}). Try again later."),
        _ => match detail.filter(|d| !d.is_empty()) {
            Some(d) => format!("{SERVICE} answered HTTP {status}: {}.", d.trim_end_matches('.')),
            None => format!("{SERVICE} answered HTTP {status}."),
        },
    }
}

/// Remove every secret from a text (an error, a log line) before it is shown.
pub fn redact(text: &str, secrets: &[&str]) -> String {
    secrets
        .iter()
        .filter(|s| s.len() >= 8)
        .fold(text.to_string(), |t, s| t.replace(s, "<hidden>"))
}

fn loopback(base: &str) -> bool {
    ["http://127.0.0.1", "http://localhost", "http://[::1]"]
        .iter()
        .any(|p| {
            base.strip_prefix(p).is_some_and(|rest| {
                rest.is_empty() || rest.starts_with(':') || rest.starts_with('/')
            })
        })
}

#[derive(Debug)]
pub struct Platform {
    base: String,
    key: ApiKey,
}

/// The address of this road. In a normal build it is always `https://api.anthropic.com`: no variable, config or
/// argument moves it, a loopback address neither. Only a build with the `test-server` feature (off by default; the
/// integration tests turn it on) may point it at a loopback fake server.
pub fn base_for(hint: Option<&str>, test_server: bool) -> String {
    match hint.map(|h| h.trim_end_matches('/')) {
        Some(h) if test_server && loopback(h) => h.to_string(),
        _ => API.to_string(),
    }
}

impl Platform {
    /// `hint` (`CLOUD_SESSIONS_API`) is ignored unless this build has the `test-server` feature; see `base_for`.
    pub fn new(hint: Option<&str>, key: &str) -> Result<Self> {
        let base = base_for(hint, cfg!(feature = "test-server"));
        let key = key.trim();
        if key.is_empty()
            || key.len() > 4096
            || key.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err("The API key file does not hold a key.".into());
        }
        Ok(Self {
            base,
            key: ApiKey(key.to_string()),
        })
    }

    fn agent(&self) -> ureq::Agent {
        let builder = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout_connect(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .user_agent(&format!("cloud-sessions-core/{}", crate::VERSION));
        // No proxy from the environment on this road: the key goes straight to the API.
        builder.build()
    }

    /// One request; `body` makes it a POST. Every failure is one plain sentence without the key.
    pub fn call(&self, path: &str, body: Option<&Value>, secrets: &[&str]) -> Result<Value> {
        let url = format!("{}{path}", self.base);
        let agent = self.agent();
        let request = if body.is_some() {
            agent.post(&url)
        } else {
            agent.get(&url)
        };
        let request = request
            .set("x-api-key", &self.key.0)
            .set("anthropic-version", VERSION_HEADER)
            .set("anthropic-beta", BETA)
            .set("content-type", "application/json");
        let sent = match body {
            Some(b) => request.send_string(&b.to_string()),
            None => request.call(),
        };
        let mut hidden: Vec<&str> = vec![self.key.0.as_str()];
        hidden.extend_from_slice(secrets);
        let response = sent.map_err(|e| {
            redact(
                &match e {
                    ureq::Error::Status(code, response) => {
                        error_message(code, &response.into_string().unwrap_or_default())
                    }
                    ureq::Error::Transport(t)
                        if matches!(
                            t.kind(),
                            ureq::ErrorKind::Dns | ureq::ErrorKind::ConnectionFailed
                        ) =>
                    {
                        format!("Could not reach {SERVICE}. Check your connection.")
                    }
                    ureq::Error::Transport(_) => {
                        format!("{SERVICE} request failed or its answer was cut off.")
                    }
                },
                &hidden,
            )
        })?;
        let mut text = String::new();
        response
            .into_reader()
            .take(LIMIT + 1)
            .read_to_string(&mut text)
            .map_err(|_| format!("{SERVICE} answer was cut off."))?;
        if text.len() as u64 > LIMIT {
            return Err(format!("{SERVICE} sent an answer that is too large."));
        }
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text)
            .map_err(|_| format!("{SERVICE} answer was cut off or is not JSON."))
    }

    /// Follow pages from `path` (UNVERIFIED paging: `next_page` in the answer, `page=` in the query) until `stop`
    /// says enough, the pages end, or `MAX_PAGES`. Returns the rows and whether more were left unread.
    fn pages(
        &self,
        path: &str,
        mut stop: impl FnMut(&[Value]) -> bool,
    ) -> Result<(Vec<Value>, bool)> {
        let mut rows = Vec::new();
        let mut page: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let url = match &page {
                Some(p) => format!("{path}&page={}", crate::api::query_escape(p)),
                None => path.to_string(),
            };
            let body = self.call(&url, None, &[])?;
            let data = body["data"].as_array().cloned().unwrap_or_default();
            rows.extend(data);
            if stop(&rows) {
                return Ok((rows, false));
            }
            match body["next_page"].as_str().filter(|p| !p.is_empty()) {
                Some(next) if Some(next) != page.as_deref() => page = Some(next.to_string()),
                _ => return Ok((rows, false)),
            }
        }
        Ok((rows, true))
    }

    /// The sessions, newest first as the API sends them, up to `max` rows.
    pub fn list(&self, max: usize) -> Result<(Vec<Value>, bool)> {
        let per = max.clamp(1, 100);
        let (mut rows, more) = self.pages(&format!("/v1/sessions?limit={per}"), |rows| {
            rows.len() >= max
        })?;
        let cut = rows.len() > max;
        rows.truncate(max);
        Ok((rows, more || cut))
    }
    pub fn session(&self, id: &str) -> Result<Value> {
        self.call(
            &format!("/v1/sessions/{}", parse_platform_id(id)?),
            None,
            &[],
        )
    }
    /// Events newest first. With `until`, pages stop at the first page that holds that event id; `want` can stop
    /// earlier (it sees the rows so far).
    pub fn events_desc(
        &self,
        id: &str,
        until: Option<&str>,
        mut want: impl FnMut(&[Value]) -> bool,
    ) -> Result<Vec<Value>> {
        let id = parse_platform_id(id)?;
        let (rows, _) = self.pages(&format!("/v1/sessions/{id}/events?order=desc"), |rows| {
            until.is_some_and(|u| rows.iter().any(|r| r["id"] == u)) || want(rows)
        })?;
        Ok(rows)
    }
    /// Replace the TOTAL spending limit of a session (US cents). Documented; allowed while running.
    pub fn set_budget(&self, id: &str, cents: u64) -> Result<Value> {
        let id = parse_platform_id(id)?;
        self.call(&format!("/v1/sessions/{id}"), Some(&json!({"budget": {"type": "limit", "max_list_cost": {"amount": cents.to_string(), "currency": "USD"}}})), &[])
    }
    /// Create an agent (`/v1/agents`) or a session (`/v1/sessions`). `secrets` are stripped from any error text.
    pub fn create(&self, path: &str, body: &Value, secrets: &[&str]) -> Result<Value> {
        self.call(path, Some(body), secrets)
    }
    /// A user message into a session (answered 200 while it runs and while it is idle).
    pub fn send_message(&self, id: &str, text: &str) -> Result<Value> {
        let id = parse_platform_id(id)?;
        self.call(&format!("/v1/sessions/{id}/events"), Some(&json!({"events": [{"type": "user.message", "content": [{"type": "text", "text": text}]}]})), &[])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_money_and_debug() {
        assert!(is_platform_id(" sesn_01Abc ") && !is_platform_id("session_01Abc"));
        assert_eq!(
            parse_platform_id(
                "https://platform.claude.com/workspaces/default/sessions/sesn_01Abcd?x=1"
            )
            .unwrap(),
            "sesn_01Abcd"
        );
        for bad in [
            "sesn_",
            "sesn_../x",
            "session_01Abcd",
            "https://evil.example/sessions/sesn_01Abcd",
        ] {
            assert!(parse_platform_id(bad).is_err(), "{bad}");
        }
        assert_eq!(
            cents(&json!({"amount": "1234", "currency": "USD"})),
            Some(1234)
        );
        assert_eq!(dollars(1234), "$12.34");
        assert_eq!(parse_dollars("12.5").unwrap(), 1250);
        assert_eq!(parse_dollars("$40").unwrap(), 4000);
        assert!(
            parse_dollars("1.234").is_err()
                && parse_dollars("-1").is_err()
                && parse_dollars("").is_err()
        );
        let key = format!("{}-{}", "sk-ant-api03", "x".repeat(20));
        let p = Platform::new(Some("http://127.0.0.1:9"), &key).unwrap();
        assert!(!format!("{p:?}").contains(&key));
        for hint in [
            "https://evil.example",
            "http://example.com",
            "http://127.0.0.1:9",
            "http://localhost.evil.example",
        ] {
            assert_eq!(
                base_for(Some(hint), false),
                API,
                "a normal build ignores {hint}"
            );
        }
        assert_eq!(
            base_for(Some("https://evil.example"), true),
            API,
            "even the test door takes loopback only"
        );
        assert_eq!(
            base_for(Some("http://127.0.0.1:9/"), true),
            "http://127.0.0.1:9"
        );
        assert_eq!(base_for(None, true), API);
        let manifest = include_str!("../Cargo.toml");
        assert!(
            manifest.contains("default = []") && manifest.contains("test-server = []"),
            "test-server is a feature that is off by default"
        );
        assert_eq!(redact(&format!("a {key} b"), &[&key]), "a <hidden> b");
    }

    #[test]
    fn events_decode() {
        let m = parse_event(&json!({"id": "ev1", "type": "agent.message", "content": [{"type": "text", "text": "a"}, {"type": "text", "text": "b"}], "processed_at": "2026-01-01T00:00:00Z"})).unwrap();
        assert_eq!(
            (m.text.as_str(), m.user, m.at.is_some()),
            ("a\nb", false, true)
        );
        let i = parse_event(&json!({"id": "ev2", "type": "session.status_idle", "stop_reason": {"type": "budget_reached"}})).unwrap();
        assert_eq!(i.text, "· idle: budget_reached");
    }
}
