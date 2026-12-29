//! `launch`, `limit` and `send` on the API road: a fake GitHub command, a fake approval command and a fake API that
//! records every request. No network, no real key, no real GitHub token: both are made at run time and must never show
//! up in an output, an error, a state file or a process argument.
mod support;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use support::{leaks, merge_config, scratch, script, serve, with_key, Request, Seen};

#[derive(Default)]
struct Fake {
    sessions: Vec<Value>,
    messages: Vec<String>,
    budgets: Vec<String>,
    agents: usize,
    agent_bodies: Vec<Value>,
    /// Per "METHOD path": answers to give before the normal one (500, or 0 for "do it, then cut the answer").
    plan: HashMap<String, VecDeque<u16>>,
}
type Shared = Arc<Mutex<Fake>>;

fn fake_api() -> (String, Seen, Shared) {
    let shared: Shared = Arc::default();
    let fake = shared.clone();
    let (base, seen) = serve(move |r: &Request| {
        let mut f = fake.lock().unwrap();
        let key = format!("{} {}", r.method, r.path);
        let planned = f.plan.get_mut(&key).and_then(VecDeque::pop_front);
        if planned == Some(500) {
            return (500, r#"{"error":{"message":"boom"}}"#.into());
        }
        let cut = |answer: String| {
            if planned == Some(0) {
                (0, answer)
            } else {
                (200, answer)
            }
        };
        let body: Value = serde_json::from_str(&r.body).unwrap_or(Value::Null);
        match (r.method.as_str(), r.path.as_str()) {
            ("GET", "/v1/sessions?limit=100") => (200, json!({"data": f.sessions}).to_string()),
            ("POST", "/v1/agents") => { f.agents += 1; f.agent_bodies.push(body.clone()); cut(json!({"id": "agent_01Fake"}).to_string()) }
            ("POST", "/v1/sessions") => {
                let id = format!("sesn_01Launch{}", f.sessions.len() + 1);
                f.budgets.push(body["budget"]["max_list_cost"]["amount"].as_str().unwrap_or("").into());
                let s = json!({"id": id, "agent": body["agent"], "status": "idle", "usage": {"list_cost": {"amount": "0", "currency": "USD"}}, "created_at": "2027-01-15T10:00:00Z"});
                f.sessions.push(s.clone());
                cut(s.to_string())
            }
            ("GET", p) if p.starts_with("/v1/sessions/sesn_01Done") && !p.contains("/events") => (200, json!({"id": "sesn_01Done", "status": "running", "usage": {"list_cost": {"amount": "1200", "currency": "USD"}}, "budget": {"type": "limit", "max_list_cost": {"amount": "2000", "currency": "USD"}}}).to_string()),
            ("POST", "/v1/sessions/sesn_01Done") => { f.budgets.push(body["budget"]["max_list_cost"]["amount"].as_str().unwrap_or("").into()); (200, "{}".into()) }
            ("POST", "/v1/sessions/sesn_01Done/events") => { f.messages.push(body["events"][0]["content"][0]["text"].as_str().unwrap_or("").into()); (200, "{}".into()) }
            ("POST", p) if p.ends_with("/events") => {
                f.messages.push(body["events"][0]["content"][0]["text"].as_str().unwrap_or("").into());
                cut(json!({"data": []}).to_string())
            }
            ("POST", p) if p.starts_with("/v1/sessions/sesn_01Launch") => { f.budgets.push(body["budget"]["max_list_cost"]["amount"].as_str().unwrap_or("").into()); cut("{}".into()) }
            ("GET", p) if p.ends_with("/events?order=desc") => {
                let rows: Vec<Value> = f.messages.iter().enumerate().rev().map(|(i, m)| json!({"id": format!("u{i}"), "type": "user.message", "content": [{"type": "text", "text": m}]})).collect();
                (200, json!({"data": rows}).to_string())
            }
            _ => (404, r#"{"error":{"message":"not found"}}"#.into()),
        }
    });
    (base, seen, shared)
}

struct World {
    dir: PathBuf,
    home: PathBuf,
    repo: PathBuf,
    gnupg: PathBuf,
    base: String,
    seen: Seen,
    fake: Shared,
    key: String,
    token: String,
    signed: String,
    unsigned: String,
    task: PathBuf,
    /// The uid the approver key file must belong to (root in a real build; the file's owner here, behind the test door).
    root_uid: std::cell::Cell<u32>,
}

fn gitconfig(gnupg: &Path) -> PathBuf {
    let file = gnupg.with_extension("gitconfig");
    if !file.exists() {
        std::fs::write(&file, "").unwrap();
    }
    file
}
fn sh(dir: &Path, gnupg: &Path, args: &[&str]) -> String {
    let out = Command::new(args[0])
        .args(&args[1..])
        .current_dir(dir)
        .env("GNUPGHOME", gnupg)
        .env("GIT_CONFIG_GLOBAL", gitconfig(gnupg))
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn world(name: &str) -> World {
    let dir = scratch(name);
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    // A short path (gpg-agent sockets have a length limit), unique per test in this process.
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let gnupg = PathBuf::from(format!(
        "/tmp/csg{}-{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::SeqCst),
        name.len()
    ));
    let _ = std::fs::remove_dir_all(&gnupg);
    std::fs::create_dir_all(&gnupg).unwrap();
    std::fs::set_permissions(&gnupg, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    sh(
        &dir,
        &gnupg,
        &[
            "gpg",
            "--batch",
            "--pinentry-mode",
            "loopback",
            "--passphrase",
            "",
            "--quick-gen-key",
            "Lane Test <lane@example.invalid>",
            "ed25519",
            "sign",
            "never",
        ],
    );
    let fpr = sh(
        &dir,
        &gnupg,
        &["gpg", "--list-secret-keys", "--with-colons"],
    )
    .lines()
    .find(|l| l.starts_with("fpr"))
    .unwrap()
    .split(':')
    .nth(9)
    .unwrap()
    .to_string();
    let repo = dir.join("src");
    std::fs::create_dir_all(&repo).unwrap();
    sh(&repo, &gnupg, &["git", "init", "-q", "-b", "main"]);
    std::fs::write(repo.join("a.txt"), "a").unwrap();
    std::fs::write(repo.join("b.txt"), "b").unwrap();
    sh(&repo, &gnupg, &["git", "add", "."]);
    sh(
        &repo,
        &gnupg,
        &[
            "git",
            "-c",
            "gpg.format=openpgp",
            "-c",
            &format!("user.signingkey={fpr}"),
            "commit",
            "-q",
            "-S",
            "-m",
            "signed",
        ],
    );
    let signed = sh(&repo, &gnupg, &["git", "rev-parse", "HEAD"]);
    std::fs::write(repo.join("c.txt"), "c").unwrap();
    sh(&repo, &gnupg, &["git", "add", "."]);
    sh(
        &repo,
        &gnupg,
        &[
            "git",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "unsigned",
        ],
    );
    let unsigned = sh(&repo, &gnupg, &["git", "rev-parse", "HEAD"]);
    let (base, seen, fake) = fake_api();
    let key = with_key(&home, 0o600);
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let token = format!("ghp_{n}{}", std::process::id());
    let d = dir.display();
    let gh = script(
        &dir,
        "fake-gh",
        &format!(
            r#"printf '%s\n' "$*" >> {d}/gh-argv.log
echo "github-delegate run: you -> lane-bot"
echo "... back to you" >&2
case "$1 $2 $3" in
  "gh repo view") if [ -f {d}/repo-exists ]; then cat {d}/visibility; exit 0; else echo "GraphQL: Could not resolve to a Repository" >&2; exit 1; fi;;
  "gh repo create") touch {d}/repo-exists; echo create >> {d}/creates; exit 0;;
  "gh auth token") printf '%s\n' "{token}"; exit 0;;
esac
if [ "$1" = git ]; then
  if [ -f {d}/push-fails ]; then rm {d}/push-fails; echo "github-delegate run: back to you" >&2; echo "error: RPC failed; HTTP 400 curl 22 The requested URL returned error: 400" >&2; exit 1; fi
  echo push >> {d}/pushes; exit 0
fi
exit 3"#
        ),
    );
    std::fs::write(dir.join("visibility"), "PRIVATE\n").unwrap();
    let approver = script(
        &dir,
        "fake-approve",
        &format!(
            r#"printf '%s\n' "$*" >> {d}/approver-argv.log
echo call >> {d}/approver-calls
input=$(cat)
printf '%s\n' "$input" > {d}/approver-input
sha=$(printf '%s\n' "$input" | sed -n 's/^sha256 //p')
at=$(date +%s)
key={d}/key.pem
mode=$(cat {d}/approve-mode)
case $mode in
  no) exit 1;;
  echo) echo "$sha"; exit 0;;
  otherkey) key={d}/other.pem;;
  otherdigest) sha=0000000000000000000000000000000000000000000000000000000000000000;;
  old) at=$((at - 700));;
  once) if [ -f {d}/used ]; then exit 1; fi; touch {d}/used;;
  replay) if [ -f {d}/approved ]; then cat {d}/approved; exit 0; fi;;
esac
sig=$(printf 'cloud-sessions approval 1\n%s\n%s\n' "$sha" "$at" | openssl dgst -sha256 -sign "$key" | base64 -w0)
out=$(printf 'approved by the test key\nat %s\nsig %s' "$at" "$sig")
if [ "$mode" = replay ]; then printf '%s\n' "$out" > {d}/approved; fi
printf '%s\n' "$out""#
        ),
    );
    std::fs::write(dir.join("approve-mode"), "yes").unwrap();
    let approver_dir = dir.join("approver");
    std::fs::create_dir_all(&approver_dir).unwrap();
    for (name, args) in [
        (
            "key",
            vec![
                "ecparam",
                "-name",
                "prime256v1",
                "-genkey",
                "-noout",
                "-out",
                "key.pem",
            ],
        ),
        (
            "other",
            vec![
                "ecparam",
                "-name",
                "prime256v1",
                "-genkey",
                "-noout",
                "-out",
                "other.pem",
            ],
        ),
    ] {
        let ok = Command::new("openssl")
            .args(&args)
            .current_dir(&dir)
            .status()
            .unwrap()
            .success();
        assert!(ok, "openssl {name}");
    }
    let ok = Command::new("openssl")
        .args([
            "ec",
            "-in",
            "key.pem",
            "-pubout",
            "-out",
            "approver/approver.pem",
        ])
        .current_dir(&dir)
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success();
    assert!(ok);
    std::fs::set_permissions(
        &approver_dir,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    std::fs::set_permissions(
        approver_dir.join("approver.pem"),
        std::os::unix::fs::PermissionsExt::from_mode(0o644),
    )
    .unwrap();
    let root_uid = std::os::unix::fs::MetadataExt::uid(
        &std::fs::metadata(approver_dir.join("approver.pem")).unwrap(),
    );
    merge_config(
        &home,
        json!({"github_command": [gh], "approve_command": [approver], "limit_ceiling_dollars": 50, "agent_model": "claude-opus-5-5", "environment_id": "env_01Fake"}),
    );
    let task = dir.join("task.md");
    std::fs::write(&task, "Add a README section\n\nMore detail here.\n").unwrap();
    World {
        dir,
        home,
        repo,
        gnupg,
        base,
        seen,
        fake,
        key,
        token,
        signed,
        unsigned,
        task,
        root_uid: std::cell::Cell::new(root_uid),
    }
}

impl World {
    fn program(&self, args: &[&str]) -> (i32, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_cloud-sessions"))
            .args(args)
            .env("CLOUD_SESSIONS_HOME", &self.home)
            .env("CLOUD_SESSIONS_API", &self.base)
            .env("GNUPGHOME", &self.gnupg)
            .env("GIT_CONFIG_GLOBAL", gitconfig(&self.gnupg))
            .env(
                "CLOUD_SESSIONS_TEST_APPROVER_PEM",
                self.dir.join("approver/approver.pem"),
            )
            .env(
                "CLOUD_SESSIONS_TEST_ROOT_UID",
                self.root_uid.get().to_string(),
            )
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            !leaks(&text, &self.key) && !text.contains(&self.token),
            "a secret in the output of {args:?}: {text}"
        );
        (out.status.code().unwrap_or(-1), text)
    }
    fn launch(&self, lane: &str, commit: &str, limit: &str) -> (i32, String) {
        let repo = self.repo.display().to_string();
        let task = self.task.display().to_string();
        self.program(&[
            "launch",
            "--name",
            lane,
            "--source",
            &repo,
            "--commit",
            commit,
            "--repo",
            "acme/lane-repo",
            "--task",
            &task,
            "--limit",
            limit,
        ])
    }
    fn count(&self, file: &str) -> usize {
        std::fs::read_to_string(self.dir.join(file))
            .map(|t| t.lines().count())
            .unwrap_or(0)
    }
    fn mode(&self, m: &str) {
        std::fs::write(self.dir.join("approve-mode"), m).unwrap();
    }
    fn posts(&self) -> usize {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.method == "POST")
            .count()
    }
    /// No secret in any state file, log, process argument or request other than the one that needs the GitHub token.
    fn no_secret_anywhere(&self) {
        for file in [
            "home/state.json",
            "home/config.json",
            "gh-argv.log",
            "approver-argv.log",
            "approver-input",
        ] {
            let text = std::fs::read_to_string(self.dir.join(file)).unwrap_or_default();
            assert!(
                !text.contains(&self.token) && !leaks(&text, &self.key),
                "{file} holds a secret"
            );
        }
        for r in self.seen.lock().unwrap().iter() {
            assert!(!leaks(&r.path, &self.key) && !leaks(&r.body, &self.key));
            let may_hold_token = r.method == "POST" && r.path == "/v1/sessions";
            assert!(
                may_hold_token || !r.body.contains(&self.token),
                "{} {} carries the GitHub token",
                r.method,
                r.path
            );
            if may_hold_token {
                let body: Value = serde_json::from_str(&r.body).unwrap();
                assert_eq!(
                    body["resources"][0]["authorization_token"],
                    self.token.as_str(),
                    "the token goes only into that one field"
                );
            }
        }
    }
}

#[test]
fn a_launch_survives_a_crash_after_each_step_and_nothing_is_doubled() {
    let w = world("crash");
    {
        let mut f = w.fake.lock().unwrap();
        f.plan
            .insert("POST /v1/agents".into(), VecDeque::from([500])); // crash after c
        f.plan
            .insert("POST /v1/sessions".into(), VecDeque::from([500, 0])); // after the agent; then after the session was made
        f.plan.insert(
            "POST /v1/sessions/sesn_01Launch1/events".into(),
            VecDeque::from([0]),
        ); // after the task was sent
    }
    let signed = w.signed.clone();
    for round in 1..=4 {
        let (code, out) = w.launch("lane-one", &signed, "12.50");
        assert_ne!(code, 0, "round {round} must stop: {out}");
    }
    let (code, out) = w.launch("lane-one", &signed, "12.50");
    assert_eq!(code, 0, "{out}");
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(
        v["url"],
        "https://platform.claude.com/workspaces/default/sessions/sesn_01Launch1"
    );
    let (code, out) = w.launch("lane-one", &signed, "12.50");
    assert_ne!(code, 0);
    assert!(out.contains("launched already"), "{out}");
    let f = w.fake.lock().unwrap();
    assert_eq!(
        (w.count("creates"), w.count("pushes")),
        (1, 1),
        "the repository is made once and the commit sent once"
    );
    assert_eq!(
        (f.agents, f.sessions.len(), f.messages.len()),
        (1, 1, 1),
        "one agent (one attempt failed), one session, one task"
    );
    assert_eq!(f.agent_bodies[0]["model"], "claude-opus-5-5");
    assert_eq!(
        f.agent_bodies[0]["tools"],
        json!([{"type": "agent_toolset_20260401", "default_config": {"permission_policy": {"type": "always_allow"}}, "configs": [{"name": "web_fetch", "enabled": false}, {"name": "web_search", "enabled": false}]}])
    );
    assert_eq!(f.messages[0], "Add a README section\n\nMore detail here.\n");
    assert!(f.budgets.iter().all(|b| b == "1250") && !f.budgets.is_empty());
    drop(f);
    let made = w
        .seen
        .lock()
        .unwrap()
        .iter()
        .rfind(|r| r.method == "POST" && r.path == "/v1/sessions")
        .map(|r| serde_json::from_str::<Value>(&r.body).unwrap())
        .unwrap();
    assert_eq!(
        (made["agent"].as_str(), made["environment_id"].as_str()),
        (Some("agent_01Fake"), Some("env_01Fake"))
    );
    assert_eq!(
        made["budget"],
        json!({"type": "limit", "max_list_cost": {"amount": "1250", "currency": "USD"}})
    );
    assert_eq!(
        (
            made["resources"][0]["mount_path"].as_str(),
            made["resources"][0]["checkout"]["name"].as_str(),
            made["resources"][0]["url"].as_str()
        ),
        (
            Some("/workspace/lane-repo"),
            Some("main"),
            Some("https://github.com/acme/lane-repo")
        )
    );
    assert!(
        made.get("title").is_none(),
        "only the fields the real API was seen to take"
    );
    assert_eq!(
        w.count("approver-calls"),
        1,
        "one approval for the whole launch, reused within ten minutes"
    );
    let input = std::fs::read_to_string(w.dir.join("approver-input")).unwrap();
    assert_eq!(
        input.lines().count(),
        6,
        "five plain lines and the sha256: {input}"
    );
    assert!(
        input.contains("(2 files)")
            && input.contains("PRIVATE GitHub repository acme/lane-repo")
            && input.contains("Task: Add a README section")
            && input.contains("$12.50")
    );
    let push = std::fs::read_to_string(w.dir.join("gh-argv.log")).unwrap();
    assert!(
        push.contains("git -c http.postBuffer=157286400 -C "),
        "{push}"
    );
    assert!(
        push.contains(&format!(
            "push --porcelain https://github.com/acme/lane-repo.git {signed}:refs/heads/main"
        )),
        "{push}"
    );
    let state: Value =
        serde_json::from_str(&std::fs::read_to_string(w.home.join("state.json")).unwrap()).unwrap();
    assert_eq!(state["agents"]["acme/lane-repo"], "agent_01Fake");
    assert!(
        state["api_sessions"]["sesn_01Launch1"].is_object(),
        "remembered for list, report and watch"
    );
    w.no_secret_anywhere();
    // A second lane with the same facts needs a new approval: the first one was used.
    w.mode("no");
    let (code, out) = w.launch("lane-two", &signed, "12.50");
    assert_ne!(code, 0);
    assert!(out.contains("did not approve"), "{out}");
    assert_eq!(w.fake.lock().unwrap().sessions.len(), 1);
}

#[test]
fn a_refused_or_mismatched_approval_sends_nothing() {
    let w = world("refuse");
    let signed = w.signed.clone();
    w.mode("no");
    let (code, out) = w.launch("lane-r", &signed, "10");
    assert!(code != 0 && out.contains("did not approve"), "{out}");
    assert_eq!(
        (w.count("gh-argv.log"), w.posts()),
        (0, 0),
        "nothing went to GitHub or the API"
    );
    // Approved for a limit of $10; asked again for $20: the sha256 that comes back is the old one.
    w.mode("replay");
    std::fs::remove_file(w.dir.join("approved")).ok();
    let _ = w.program(&[
        "launch",
        "--name",
        "lane-r",
        "--source",
        "/nonexistent",
        "--commit",
        &signed,
        "--repo",
        "acme/lane-repo",
        "--task",
        &w.task.display().to_string(),
        "--limit",
        "10",
    ]);
    let other = w.dir.join("approved");
    let _ = &other;
    w.mode("otherdigest");
    let (code, out) = w.launch("lane-r", &signed, "20");
    assert!(code != 0 && out.contains("does not match"), "{out}");
    // Another task text: the same.
    std::fs::write(&w.task, "Something else\n").unwrap();
    let (code, out) = w.launch("lane-r", &signed, "10");
    assert!(code != 0 && out.contains("does not match"), "{out}");
    assert_eq!((w.count("gh-argv.log"), w.posts()), (0, 0));
    w.no_secret_anywhere();
}

#[test]
fn a_too_old_approval_is_asked_again() {
    let w = world("old");
    let signed = w.signed.clone();
    w.mode("once");
    w.fake
        .lock()
        .unwrap()
        .plan
        .insert("POST /v1/agents".into(), VecDeque::from([500]));
    let (code, _) = w.launch("lane-o", &signed, "10");
    assert_ne!(code, 0);
    let posts = w.posts();
    let path = w.home.join("state.json");
    let mut state: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let at = state["approvals"]["lane-o"]["at"].as_u64().unwrap();
    state["approvals"]["lane-o"]["at"] = json!(at - 601);
    std::fs::write(&path, state.to_string()).unwrap();
    let (code, out) = w.launch("lane-o", &signed, "10");
    assert!(
        code != 0 && out.contains("did not approve"),
        "an approval older than ten minutes is not used: {out}"
    );
    assert_eq!(w.count("approver-calls"), 2);
    assert_eq!(w.posts(), posts, "nothing more was sent");
}

#[test]
fn a_public_repository_or_an_unsigned_commit_stops_everything() {
    let w = world("public");
    let signed = w.signed.clone();
    let unsigned = w.unsigned.clone();
    let (code, out) = w.launch("lane-u", &unsigned, "10");
    assert!(code != 0 && out.contains("no good signature"), "{out}");
    assert_eq!(
        (w.count("approver-calls"), w.count("gh-argv.log"), w.posts()),
        (0, 0, 0),
        "refused before anything is asked or sent"
    );
    std::fs::write(w.dir.join("repo-exists"), "").unwrap();
    std::fs::write(w.dir.join("visibility"), "PUBLIC\n").unwrap();
    let (code, out) = w.launch("lane-p", &signed, "10");
    assert!(code != 0 && out.contains("not private"), "{out}");
    assert_eq!(
        (w.count("pushes"), w.count("creates"), w.posts()),
        (0, 0, 0)
    );
    let (code, out) = w.launch("lane-c", &signed, "51");
    assert!(code != 0 && out.contains("at most $50.00"), "{out}");
    w.no_secret_anywhere();
}

#[test]
fn without_an_approve_command_and_without_a_terminal_it_is_refused() {
    let w = world("notty");
    std::fs::remove_file(w.dir.join("approver/approver.pem")).unwrap();
    let signed = w.signed.clone();
    let (code, out) = w.launch("lane-t", &signed, "10");
    assert!(code != 0 && out.contains("no terminal"), "{out}");
    assert_eq!((w.count("gh-argv.log"), w.posts()), (0, 0));
    let (code, out) = w.program(&["limit", "sesn_01Done", "15"]);
    assert!(code != 0 && out.contains("no terminal"), "{out}");
    assert_eq!(w.posts(), 0);
}

#[test]
fn limit_refuses_below_used_and_above_the_ceiling_and_each_change_is_approved_once() {
    let w = world("limit");
    let (code, out) = w.program(&["limit", "sesn_01Done", "12"]);
    assert!(
        code != 0 && out.contains("must be above what the session has used ($12.00)"),
        "{out}"
    );
    let (code, out) = w.program(&["limit", "sesn_01Done", "50.01"]);
    assert!(
        code != 0 && out.contains("above the ceiling of $50.00"),
        "{out}"
    );
    let (code, out) = w.program(&["limit", "session_01Code1234", "20"]);
    assert!(
        code != 0 && out.contains("only for Claude Platform API sessions"),
        "{out}"
    );
    assert_eq!(
        (w.count("approver-calls"), w.posts()),
        (0, 0),
        "refused before the person is asked"
    );
    w.mode("no");
    let (code, out) = w.program(&["limit", "sesn_01Done", "30"]);
    assert!(code != 0 && out.contains("did not approve"), "{out}");
    assert_eq!(w.posts(), 0);
    w.mode("once");
    let (code, out) = w.program(&["limit", "sesn_01Done", "30"]);
    assert_eq!(code, 0, "{out}");
    let input = std::fs::read_to_string(w.dir.join("approver-input")).unwrap();
    assert!(
        input.contains("New total limit: $30.00") && input.contains("Used so far: $12.00"),
        "{input}"
    );
    let (code, out) = w.program(&["limit", "sesn_01Done", "30"]);
    assert!(
        code != 0 && out.contains("did not approve"),
        "one approval is good for one change: {out}"
    );
    assert_eq!(w.fake.lock().unwrap().budgets, ["3000"]);
    let posted: Vec<String> = w
        .seen
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.method == "POST")
        .map(|r| r.body.clone())
        .collect();
    assert_eq!(
        posted,
        [r#"{"budget":{"max_list_cost":{"amount":"3000","currency":"USD"},"type":"limit"}}"#]
    );
    w.mode("yes");
    let (code, out) = w.program(&[
        "send",
        "sesn_01Done",
        "--message",
        "Please also update the docs",
    ]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(
        w.fake.lock().unwrap().messages,
        ["Please also update the docs"]
    );
    w.no_secret_anywhere();
}

#[test]
fn spending_tools_are_not_offered_over_mcp_unless_the_config_says_so() {
    use cloud_sessions_cli::{mcp, Ctx};
    let w = world("mcp");
    let ctx = Ctx {
        home: w.home.clone(),
        claude: None,
        api: Some(w.base.clone()),
        token: Box::new(|| Err("none".into())),
        now: || 1_800_000_000,
        repos: vec![],
        daily_cap: 5,
    };
    let names = |c: &Ctx| -> Vec<String> {
        mcp::handle(
            c,
            &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
        )
        .unwrap()["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect()
    };
    let call = |c: &Ctx, name: &str, args: Value| {
        mcp::handle(c, &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": name, "arguments": args}})).unwrap()["result"]["content"][0]["text"].as_str().unwrap().to_string()
    };
    assert!(!names(&ctx).contains(&"cloud_limit".to_string()));
    assert!(call(
        &ctx,
        "cloud_send",
        json!({"session": "sesn_01Done", "message": "hi"})
    )
    .contains("mcp_spending_tools"));
    assert!(call(
        &ctx,
        "cloud_limit",
        json!({"session": "sesn_01Done", "dollars": "30"})
    )
    .contains("Unknown tool"));
    let launch = mcp::handle(
        &ctx,
        &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
    )
    .unwrap()["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "cloud_launch")
        .unwrap()
        .clone();
    assert!(launch["description"]
        .as_str()
        .unwrap()
        .contains("takes no yes"));
    assert!(launch["inputSchema"]["properties"]
        .as_object()
        .unwrap()
        .keys()
        .all(|k| !k.contains("approv") && !k.contains("yes")));
    assert_eq!(w.posts(), 0);
    merge_config(&w.home, json!({"mcp_spending_tools": true}));
    assert!(names(&ctx).contains(&"cloud_limit".to_string()));
}

#[test]
fn a_launched_session_is_remembered_for_list() {
    let w = world("remember");
    let signed = w.signed.clone();
    let (code, out) = w.launch("lane-m", &signed, "10");
    assert_eq!(code, 0, "{out}");
    let (_, out) = w.program(&["list", "--tracked", "--json"]);
    assert!(
        out.contains("sesn_01Launch1") && out.contains("lane-m"),
        "{out}"
    );
    let (_, out) = w.program(&["list", "--json"]);
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    let row = v["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["session_id"] == "sesn_01Launch1")
        .unwrap()
        .clone();
    assert_eq!(
        (row["kind"].as_str(), row["tracked"].as_bool()),
        (Some("api"), Some(true))
    );
}

#[test]
fn a_failed_push_is_one_sentence_and_the_same_launch_goes_on() {
    let w = world("push");
    let signed = w.signed.clone();
    std::fs::write(w.dir.join("push-fails"), "").unwrap();
    let (code, out) = w.launch("lane-push", &signed, "10");
    assert_ne!(code, 0);
    let error = serde_json::from_str::<Value>(out.trim()).unwrap()["error"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        error.contains("could not be sent to main of acme/lane-repo")
            && error.contains("HTTP 400")
            && error.contains("the same launch again goes on"),
        "{error}"
    );
    assert!(
        !error.contains("github-delegate") && !error.contains('\n'),
        "{error}"
    );
    assert_eq!(w.posts(), 0, "nothing went to the API after a failed push");
    let (code, out) = w.launch("lane-push", &signed, "10");
    assert_eq!(code, 0, "{out}");
    assert_eq!(
        (
            w.count("creates"),
            w.count("pushes"),
            w.count("approver-calls")
        ),
        (1, 1, 1)
    );
    assert!(
        !std::fs::read_to_string(gitconfig(&w.gnupg))
            .unwrap()
            .contains("postBuffer"),
        "nothing is written into a git config"
    );
    assert!(!std::fs::read_to_string(w.repo.join(".git/config"))
        .unwrap()
        .contains("postBuffer"));
}

#[test]
fn without_a_model_or_an_environment_in_the_config_launch_says_so() {
    let w = world("model");
    let signed = w.signed.clone();
    merge_config(&w.home, json!({"agent_model": null}));
    let (code, out) = w.launch("lane-m1", &signed, "10");
    assert!(code != 0 && out.contains("agent_model"), "{out}");
    merge_config(
        &w.home,
        json!({"agent_model": "claude-opus-5-5", "environment_id": null}),
    );
    let (code, out) = w.launch("lane-m2", &signed, "10");
    assert!(code != 0 && out.contains("environment_id"), "{out}");
    assert_eq!(
        (w.count("approver-calls"), w.count("gh-argv.log"), w.posts()),
        (0, 0, 0)
    );
}

#[test]
fn an_ssh_signature_git_cannot_check_names_the_setting() {
    let w = world("ssh");
    let raw = sh(
        &w.repo,
        &w.gnupg,
        &["git", "cat-file", "commit", &w.unsigned],
    );
    let mut lines: Vec<String> = raw.lines().map(str::to_string).collect();
    let at = lines
        .iter()
        .position(|l| l.starts_with("committer "))
        .unwrap()
        + 1;
    lines.insert(
        at,
        "gpgsig -----BEGIN SSH SIGNATURE-----\n U1NIU0lHAAAAAQ==\n -----END SSH SIGNATURE-----"
            .into(),
    );
    let mut child = Command::new("git")
        .args(["hash-object", "-t", "commit", "-w", "--stdin"])
        .current_dir(&w.repo)
        .env("GIT_CONFIG_GLOBAL", gitconfig(&w.gnupg))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(
        child.stdin.as_mut().unwrap(),
        (lines.join("\n") + "\n").as_bytes(),
    )
    .unwrap();
    let ssh = String::from_utf8(child.wait_with_output().unwrap().stdout)
        .unwrap()
        .trim()
        .to_string();
    let (code, out) = w.launch("lane-ssh", &ssh, "10");
    assert!(
        code != 0 && out.contains("gpg.ssh.allowedSignersFile"),
        "{out}"
    );
    assert_eq!((w.count("approver-calls"), w.posts()), (0, 0));
}

#[test]
fn only_a_signature_of_the_approver_key_over_these_facts_counts() {
    let w = world("sig");
    for (mode, needle) in [
        ("echo", "signed approval"),
        ("otherkey", "does not match"),
        ("otherdigest", "does not match"),
        ("old", "too old"),
    ] {
        w.mode(mode);
        let (code, out) = w.program(&["limit", "sesn_01Done", "30"]);
        assert!(code != 0 && out.contains(needle), "{mode}: {out}");
        let signed = w.signed.clone();
        let (code, out) = w.launch(&format!("lane-{mode}"), &signed, "10");
        assert!(code != 0 && out.contains(needle), "launch {mode}: {out}");
    }
    assert_eq!(
        (w.posts(), w.count("gh-argv.log")),
        (0, 0),
        "nothing sent for a refused approval"
    );
    w.mode("replay");
    let (code, out) = w.program(&["limit", "sesn_01Done", "30"]);
    assert_eq!(code, 0, "{out}");
    let (code, out) = w.program(&["limit", "sesn_01Done", "30"]);
    assert!(
        code != 0 && out.contains("used already"),
        "the same signed approval a second time: {out}"
    );
    w.mode("yes");
    assert_eq!(w.fake.lock().unwrap().budgets, ["3000"]);
    let posts = w.posts();
    w.root_uid.set(w.root_uid.get() + 1);
    let (code, out) = w.program(&["limit", "sesn_01Done", "31"]);
    assert!(
        code != 0 && out.contains("must belong to root") && out.contains("chown root"),
        "{out}"
    );
    w.root_uid.set(w.root_uid.get() - 1);
    merge_config(&w.home, json!({"approve_command": null}));
    let (code, out) = w.program(&["limit", "sesn_01Done", "32"]);
    assert!(
        code != 0 && out.contains("approve_command") && out.contains("typed yes is not accepted"),
        "{out}"
    );
    assert_eq!(w.posts(), posts, "nothing more was sent");
}
