//! The person's approval for anything that spends or changes (`launch`, `limit`, `send` to an API session).
//!
//! With `/etc/cloud-sessions/approver.pem` (root's, writable by nobody else), `approve_command` gets the plain lines and
//! a sha256 over ALL the facts on stdin and must answer with a signature of that key (see `ask`). Without that file,
//! the person types yes at a real terminal; with no terminal the action is refused. No flag, no
//! argument and no MCP tool argument can stand in for the approval.
use crate::{config, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::{IsTerminal, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long one approval is good for.
pub const WINDOW_SECS: u64 = 600;

/// sha256 (hex) over the facts as canonical JSON (keys sorted).
pub fn digest(facts: &Value) -> String {
    Sha256::digest(facts.to_string().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// What a finished program said.
pub struct Ran {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// Run `argv` without a shell, give it `input` on stdin, and wait at most `timeout`. Outputs are capped at 1 MB.
pub fn run_program(argv: &[String], input: &str, timeout: Duration) -> Result<Ran> {
    let (program, rest) = argv
        .split_first()
        .ok_or("The command in the config is empty.")?;
    let mut child = Command::new(program)
        .args(rest)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| format!("Could not start {program}."))?;
    let mut stdin = child.stdin.take().ok_or("No input pipe.")?;
    let input = input.to_string();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(p) = pipe {
                let _ = p.take(1024 * 1024).read_to_end(&mut bytes);
            }
            String::from_utf8_lossy(&bytes).to_string()
        })
    };
    let out = read(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let err = read(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) => break status,
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{program} did not finish in time."));
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let _ = writer.join();
    Ok(Ran {
        code: status.code(),
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
    })
}

/// Ask the person to approve `lines` (the plain facts) bound to `digest`. Ok only for a yes to exactly this digest.
///
/// With `/etc/cloud-sessions/approver.pem`: only `approve_command` counts, and only when its last lines are `at <unix
/// time>` and `sig <base64>`, a signature by that key over this digest and time, made within ten minutes and not used
/// before (each used digest with its time is kept in `st`; the caller saves it). Without the file: only a typed yes at a real terminal.
pub fn ask(
    home: &Path,
    st: &mut crate::state::State,
    lines: &[String],
    digest: &str,
    now: u64,
) -> Result<()> {
    use cloud_sessions_core::approval;
    match approval::approver_key()? {
        Some(key) => {
            let command = config::argv(home, "approve_command")?.ok_or("The approver key /etc/cloud-sessions/approver.pem exists, so a typed yes is not accepted: set approve_command in the config to the program that signs approvals. Nothing was sent.")?;
            let input = format!("{}\nsha256 {digest}\n", lines.join("\n"));
            let ran = run_program(&command, &input, Duration::from_secs(WINDOW_SECS))
                .map_err(|e| format!("No approval: {e} Nothing was sent."))?;
            if ran.code != Some(0) {
                return Err(
                    "The person did not approve (the approval command said no). Nothing was sent."
                        .into(),
                );
            }
            let (at, signature) = approval::parse_answer(&ran.stdout).ok_or("The approval command did not give a signed approval (its last lines must be `at <unix time>` and `sig <base64>`). Nothing was sent.")?;
            if now.abs_diff(at) > WINDOW_SECS {
                return Err(
                    "The approval is too old (more than ten minutes). Nothing was sent.".into(),
                );
            }
            if !approval::verify(&key, digest, at, &signature) {
                return Err("The approval does not match these facts (no signature of the approver key over this sha256). Nothing was sent.".into());
            }
            let id = format!("{digest}:{at}");
            if st.get("approvals_used")[&id].is_u64() {
                return Err(
                    "This approval was used already; each approval counts once. Nothing was sent."
                        .into(),
                );
            }
            let used = st.entry("approvals_used");
            if let Some(map) = used.as_object_mut() {
                map.retain(|_, t| {
                    t.as_u64()
                        .is_some_and(|t| now.saturating_sub(t) <= 24 * 3600)
                });
            }
            st.entry("approvals_used")[&id] = serde_json::json!(now);
            Ok(())
        }
        None => {
            if !std::io::stdin().is_terminal() {
                return Err("This needs the person's yes at a terminal (an approve_command counts only with a signing key in /etc/cloud-sessions/approver.pem). There is no terminal here, so nothing was sent.".into());
            }
            let mut err = std::io::stderr();
            let _ = write!(
                err,
                "{}\nsha256 {digest}\nType yes to go on: ",
                lines.join("\n")
            );
            let _ = err.flush();
            let mut answer = String::new();
            std::io::stdin()
                .read_line(&mut answer)
                .map_err(|e| e.to_string())?;
            if answer.trim() == "yes" {
                Ok(())
            } else {
                Err("Not approved (you did not type yes). Nothing was sent.".into())
            }
        }
    }
}
