//! The Claude Platform API road (`sesn_…` ids): the same verbs as the claude.ai road, read with the API key from
//! the file named in the config. Reading is free; `limit` and `send` change or spend and ask the person first
//! (see `approve`). Session text is untrusted data and every output that carries it says so.
use crate::{approve, collect, config, state, Args, Ctx, Result, UNTRUSTED};
use cloud_sessions_core::{
    credentials, events,
    platform::{self, Platform},
};
use serde_json::{json, Value};
use std::time::Duration;

pub const OFF: &str = "The Claude Platform API is off. To turn it on, a person types at a terminal: cloud-sessions auth set-api-key-file <path> (a file of theirs with mode 600 that holds the API key).";

/// The client, with the key read now from the configured file (never from an argument or the environment).
pub fn client(ctx: &Ctx) -> Result<Platform> {
    let file = config::api_key_file(&ctx.home).ok_or(OFF)?;
    let key = credentials::api_key_file(&file)?;
    Platform::new(ctx.api.as_deref(), &key)
}
pub fn enabled(ctx: &Ctx) -> bool {
    config::api_key_file(&ctx.home).is_some()
}

fn money(v: &Value) -> Option<String> {
    platform::cents(v).map(platform::dollars)
}
fn text_of(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}
/// `$used / $limit` (`-` for what is not known).
pub fn cost_line(session: &Value) -> String {
    format!(
        "{} / {}",
        money(&session["usage"]["list_cost"]).unwrap_or_else(|| "-".into()),
        money(&session["budget"]["max_list_cost"]).unwrap_or_else(|| "no limit".into())
    )
}
/// One row of the shared `sessions` list for an API session.
pub fn row(session: &Value) -> Option<Value> {
    let id = platform::parse_platform_id(session["id"].as_str()?).ok()?;
    let title = text_of(&session["title"]).map(|t| events::one_line(&t, 120));
    let label = title
        .clone()
        .unwrap_or_else(|| id.chars().take(15).collect());
    let last = text_of(&session["updated_at"]).or_else(|| text_of(&session["created_at"]));
    Some(
        json!({"session_id": id, "title": title, "label": label, "state": text_of(&session["status"]), "repo": null, "last_activity": last,
                "url": platform::session_url(&id), "tracked": false, "in_account": true, "kind": "api",
                "cost_used": money(&session["usage"]["list_cost"]), "cost_limit": money(&session["budget"]["max_list_cost"]), "cost": cost_line(session)}),
    )
}

/// The API sessions as list rows (newest first), at most 200; a failure is a sentence for `api_error`.
pub fn list_rows(ctx: &Ctx) -> std::result::Result<(Vec<Value>, bool), String> {
    let (rows, more) = client(ctx)?.list(200)?;
    Ok((rows.iter().filter_map(row).collect(), more))
}

fn finished_type(t: &str) -> bool {
    t == "session.status_idle" || t == "session.status_terminated"
}

/// `events <sesn_…> [--after <event id>] [--raw]`: oldest first, only events after the cursor.
pub fn events(ctx: &Ctx, args: &Args, id: &str) -> Result<Value> {
    let client = client(ctx)?;
    let after = args.values.get("after").map(String::as_str);
    let rows = client.events_desc(id, after, |_| false)?;
    if args.switch("raw") {
        return Ok(
            json!({"ok": true, "session_id": id, "untrusted": UNTRUSTED, "raw": {"data": rows}}),
        );
    }
    let finished = rows
        .first()
        .and_then(|e| e["type"].as_str())
        .is_some_and(finished_type);
    let mut list: Vec<_> = rows
        .iter()
        .take_while(|e| after.is_none_or(|a| e["id"] != a))
        .filter_map(platform::parse_event)
        .collect();
    list.reverse();
    let cursor = list
        .last()
        .map(|e| e.id.clone())
        .or_else(|| after.map(str::to_string));
    Ok(
        json!({"ok": true, "session_id": id, "kind": "api", "untrusted": UNTRUSTED, "events": list, "cursor": cursor, "finished": finished, "url": platform::session_url(id)}),
    )
}

/// `report <sesn_…>`: the last agent message whole, the stop reason, the verdict line, cost and time.
pub fn report(ctx: &Ctx, id: &str) -> Result<Value> {
    let client = client(ctx)?;
    let session = client.session(id)?;
    let has = |rows: &[Value], t: &str| rows.iter().any(|e| e["type"] == t);
    let rows = client.events_desc(id, None, |rows| {
        has(rows, "agent.message") && has(rows, "session.status_idle")
    })?;
    Ok(report_from(id, &session, &rows))
}
pub fn report_from(id: &str, session: &Value, rows_desc: &[Value]) -> Value {
    let message = rows_desc.iter().find(|e| e["type"] == "agent.message");
    let text = message.map(|m| events::clean(&platform::message_text(m), usize::MAX));
    let stop = rows_desc
        .iter()
        .find(|e| e["type"] == "session.status_idle" || e["type"] == "session.thread_status_idle")
        .and_then(|e| text_of(&e["stop_reason"]["type"]));
    let verdict = text.as_deref().and_then(collect::verdict_line);
    let created = text_of(&session["created_at"]);
    let last = message
        .and_then(|m| text_of(&m["processed_at"]))
        .or_else(|| text_of(&session["updated_at"]));
    let seconds = match (&created, &last) {
        (Some(a), Some(b)) => platform::time_ms(b)
            .zip(platform::time_ms(a))
            .map(|(b, a)| (b - a) / 1000),
        _ => None,
    };
    json!({"ok": true, "session_id": id, "kind": "api", "status": text_of(&session["status"]), "title": text_of(&session["title"]).map(|t| events::one_line(&t, 120)),
           "stop_reason": stop, "budget_reached": stop.as_deref() == Some("budget_reached"), "verdict": verdict, "last_message": text,
           "note": if message.is_none() { json!("The session has no agent message yet.") } else { Value::Null },
           "cost_used": money(&session["usage"]["list_cost"]), "cost_limit": money(&session["budget"]["max_list_cost"]),
           "created_at": created, "last_activity": last, "seconds": session["stats"]["duration_seconds"].as_i64().or(seconds), "active_seconds": session["stats"]["active_seconds"].as_i64(), "url": platform::session_url(id), "untrusted": UNTRUSTED})
}

/// `watch <sesn_…>`: print new events until the session is idle or terminated (then the report) or time runs out.
pub fn watch(ctx: &Ctx, args: &Args, id: &str, emit: &mut dyn FnMut(Value)) -> Result<Value> {
    let client = client(ctx)?;
    let (interval, max) = (
        args.number("interval", 5)?.clamp(1, 300),
        args.number("max-seconds", 600)?.min(6 * 3600),
    );
    let mut after = args.values.get("after").cloned();
    let started = std::time::Instant::now();
    let mut seen = 0usize;
    loop {
        let rows = client.events_desc(id, after.as_deref(), |_| false)?;
        let mut fresh: Vec<_> = rows
            .iter()
            .take_while(|e| after.as_deref().is_none_or(|a| e["id"] != a))
            .filter_map(platform::parse_event)
            .collect();
        fresh.reverse();
        for event in &fresh {
            emit(json!({"event": event, "untrusted": true}));
        }
        seen += fresh.len();
        after = fresh.last().map(|e| e.id.clone()).or(after);
        let session = client.session(id)?;
        let status = session["status"].as_str().unwrap_or("");
        if status == "idle" || status == "terminated" {
            return Ok(
                json!({"ok": true, "done": true, "reason": status, "events": seen, "cursor": after, "report": report_from(id, &session, &rows)}),
            );
        }
        if started.elapsed().as_secs() + interval > max {
            return Ok(
                json!({"ok": true, "done": true, "reason": "timeout", "events": seen, "cursor": after, "status": status}),
            );
        }
        std::thread::sleep(Duration::from_secs(interval));
    }
}

/// `limit <sesn_…> <dollars>`: replace the TOTAL spending limit. Refused at or below what is used and above the ceiling
/// in the config (default $50); asks the person before the change.
pub fn limit(ctx: &Ctx, args: &Args, id: &str) -> Result<Value> {
    let given = args
        .positional
        .get(1)
        .ok_or("Give the new TOTAL limit in dollars: cloud-sessions limit <session> <dollars>.")?;
    let cents = platform::parse_dollars(given)?;
    let ceiling = config::ceiling_cents(&ctx.home);
    if cents > ceiling {
        return Err(format!("{} is above the ceiling of {} (limit_ceiling_dollars in the config). Nothing was changed.", platform::dollars(cents), platform::dollars(ceiling)));
    }
    let client = client(ctx)?;
    let session = client.session(id)?;
    let currency = session["usage"]["list_cost"]["currency"]
        .as_str()
        .unwrap_or("USD");
    if currency != "USD" {
        return Err(format!("This session counts its cost in {currency}; limit works in US dollars only. Nothing was changed."));
    }
    let used = platform::cents(&session["usage"]["list_cost"]).unwrap_or(0);
    if cents <= used {
        return Err(format!("The new total limit {} must be above what the session has used ({}). Nothing was changed.", platform::dollars(cents), platform::dollars(used)));
    }
    let lines = vec![
        format!("Change the TOTAL spending limit of the Claude Platform API session {id}."),
        format!(
            "Title: {}",
            text_of(&session["title"])
                .map(|t| events::one_line(&t, 120))
                .unwrap_or_else(|| "-".into())
        ),
        format!(
            "Used so far: {}; limit now: {}.",
            platform::dollars(used),
            money(&session["budget"]["max_list_cost"]).unwrap_or_else(|| "none".into())
        ),
        format!(
            "New total limit: {} (the ceiling in the config is {}).",
            platform::dollars(cents),
            platform::dollars(ceiling)
        ),
        format!(
            "The session may spend up to {} more.",
            platform::dollars(cents - used)
        ),
    ];
    let mut st = state::load(&ctx.home);
    approve::ask(
        &ctx.home,
        &mut st,
        &lines,
        &approve::digest(&json!({"action": "limit", "session": id, "limit_cents": cents})),
        (ctx.now)(),
    )?;
    state::save(&ctx.home, &st)?;
    client.set_budget(id, cents)?;
    Ok(
        json!({"ok": true, "session_id": id, "limit": platform::dollars(cents), "used": platform::dollars(used), "url": platform::session_url(id)}),
    )
}

/// `send <sesn_…> --message <text|->`: one message into an API session (it spends within the session's limit). Asks
/// the person first; the same rate limits as the claude.ai road.
pub fn send(ctx: &Ctx, args: &Args, id: &str, stdin: &mut dyn std::io::Read) -> Result<Value> {
    let message = args.text("message", stdin)?;
    if message.is_empty() || message.chars().count() > 20_000 {
        return Err("The message must be 1–20000 characters.".into());
    }
    let client = client(ctx)?;
    let session = client.session(id)?;
    let lines = vec![
        format!("Send a message into the Claude Platform API session {id}."),
        format!(
            "Title: {}",
            text_of(&session["title"])
                .map(|t| events::one_line(&t, 120))
                .unwrap_or_else(|| "-".into())
        ),
        format!(
            "Message: {}",
            events::one_line(
                message.lines().find(|l| !l.trim().is_empty()).unwrap_or(""),
                120
            )
        ),
        format!("Length: {} characters.", message.chars().count()),
        format!(
            "Cost so far: {}; the session works on it within its limit.",
            cost_line(&session)
        ),
    ];
    let mut st = state::load(&ctx.home);
    approve::ask(
        &ctx.home,
        &mut st,
        &lines,
        &approve::digest(&json!({"action": "send", "session": id, "message": message})),
        (ctx.now)(),
    )?;
    st.admit_send(id, (ctx.now)())?;
    state::save(&ctx.home, &st)?;
    client.send_message(id, &message)?;
    Ok(json!({"ok": true, "session_id": id, "url": platform::session_url(id)}))
}
