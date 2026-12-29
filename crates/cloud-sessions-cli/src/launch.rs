//! `launch`: one verb from a signed commit to a running Claude Platform API session.
//!
//! `launch --name <lane> --source <git bundle | local repository> --commit <40 hex> --repo <owner/name> --task <file>
//! --limit <dollars>`. Steps, each checked and each safe to run again after a crash (progress is kept in the state
//! file under `launches.<lane>`):
//! a. five plain lines: the code, the PRIVATE repository, the task's first line, the limit, this month's spending;
//! b. ONE approval of the person for all of it (`approve`); without it nothing leaves the machine;
//! c. the repository is made private when missing (a public one stops everything) and the one commit goes to `main`,
//!    fast-forward only; an unsigned commit stops before anything is asked or sent;
//! d. the agent (once per repository, kept in the state; model from `agent_model` in the config, none built in), the
//!    session with its total limit in the environment `environment_id` from the config, the task as first message;
//! e. the link is printed and the session remembered. The same lane name again says so and starts nothing.
//!
//! GitHub is reached only through `github_command` from the config (default `github-delegate run --user
//! <github_account> --`). The GitHub token comes from `gh auth token` run through that command, over a pipe, and goes
//! only into the body of the one request that needs it; never into an argument, a file, a log, an output or an error.
use crate::approve::{self, run_program};
use crate::{config, platform as road, state, Args, Ctx, Result};
use cloud_sessions_core::{events, platform, policy};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const GH_TIMEOUT: Duration = Duration::from_secs(300);

fn lane_ok(name: &str) -> bool {
    (1..=40).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && !name.starts_with(['.', '-'])
}

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .map_err(|_| "Could not run git.".to_string())?;
    if !out.status.success() {
        return Err(format!("git {} failed.", args.first().unwrap_or(&"")));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// The repository to read the commit from: a local repository as is, a bundle cloned once under the config folder.
fn source_repo(home: &Path, lane: &str, source: &Path) -> Result<PathBuf> {
    if source.is_dir() {
        return Ok(source.to_path_buf());
    }
    if !source.is_file() {
        return Err("--source must be a git bundle or a local repository.".into());
    }
    let dir = home.join("launches").join(lane).join("source.git");
    if !dir.join("HEAD").is_file() {
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.parent().unwrap_or(home))
            .map_err(|e| format!("Could not create the launch folder: {e}"))?;
        let ok = Command::new("git")
            .args(["clone", "--mirror", "--quiet"])
            .arg(source)
            .arg(&dir)
            .output()
            .is_ok_and(|o| o.status.success());
        if !ok {
            return Err("The bundle could not be read with git.".into());
        }
    }
    Ok(dir)
}

/// The prefix that runs a GitHub program with the person's GitHub login.
fn github(home: &Path) -> Result<Vec<String>> {
    if let Some(prefix) = config::argv(home, "github_command")? {
        return Ok(prefix);
    }
    let account = config::load(home)?["github_account"].as_str().filter(|a| !a.is_empty()).map(str::to_string)
        .ok_or("Set github_account (or github_command) in the config; GitHub is reached only through github-delegate.")?;
    Ok(vec![
        "github-delegate".into(),
        "run".into(),
        "--user".into(),
        account,
        "--".into(),
    ])
}
fn gh(prefix: &[String], args: &[&str], hide: &[&str]) -> Result<approve::Ran> {
    let mut argv = prefix.to_vec();
    argv.extend(args.iter().map(|a| a.to_string()));
    run_program(&argv, "", GH_TIMEOUT).map_err(|e| platform::redact(&e, hide))
}
fn first_line(text: &str, hide: &[&str]) -> String {
    events::one_line(
        &platform::redact(
            own_lines(text).lines().find(|l| !l.trim().is_empty()).unwrap_or(""),
            hide,
        ),
        200,
    )
}

/// The command's own output: github-delegate prints lines of its own ("github-delegate run: a -> b", "… back to
/// a") on stdout or stderr; they are never taken as output of the command.
fn own_lines(text: &str) -> String {
    text.lines()
        .filter(|l| {
            let l = l.trim_start();
            !l.starts_with("github-delegate") && !l.starts_with("...") && !l.starts_with('…')
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `PRIVATE`, `PUBLIC`, `INTERNAL`, or None when the repository does not exist.
fn visibility(prefix: &[String], repo: &str) -> Result<Option<String>> {
    let ran = gh(
        prefix,
        &[
            "gh",
            "repo",
            "view",
            repo,
            "--json",
            "visibility",
            "--jq",
            ".visibility",
        ],
        &[],
    )?;
    if ran.code == Some(0) {
        let seen = own_lines(&ran.stdout)
            .lines()
            .map(|l| l.trim().to_ascii_uppercase())
            .find(|l| ["PRIVATE", "PUBLIC", "INTERNAL"].contains(&l.as_str()));
        return Ok(Some(seen.unwrap_or_else(|| "UNKNOWN".into())));
    }
    if ran.stderr.contains("Could not resolve") || ran.stderr.contains("Not Found") {
        return Ok(None);
    }
    Err(format!(
        "GitHub could not be asked about {repo}: {}",
        first_line(&ran.stderr, &[])
    ))
}

fn save(ctx: &Ctx, st: &state::State) -> Result<()> {
    state::save(&ctx.home, st)
}
fn rec<'a>(st: &'a mut state::State, lane: &str) -> &'a mut Value {
    &mut st.entry("launches")[lane]
}

pub fn launch(ctx: &Ctx, args: &Args) -> Result<Value> {
    let need = |k: &str| {
        args.values
            .get(k)
            .cloned()
            .ok_or(format!("--{k} is required."))
    };
    let lane = need("name")?;
    if !lane_ok(&lane) {
        return Err("--name must be 1-40 characters of letters, digits, . _ - .".into());
    }
    let mut st = state::load(&ctx.home);
    let before = st.get("launches")[&lane].clone();
    if before["done"] == true {
        let url = before["url"].as_str().unwrap_or("");
        return Ok(
            json!({"ok": false, "lane": lane, "session_id": before["session_id"], "url": url, "error": format!("Lane {lane} was launched already ({url}). Nothing new was started.")}),
        );
    }
    let commit = need("commit")?.to_ascii_lowercase();
    if commit.len() != 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("--commit must be the full 40-character commit id.".into());
    }
    let repo = policy::repo_slug(&need("repo")?).ok_or("--repo must look like owner/name.")?;
    let task_file = need("task")?;
    let meta = std::fs::metadata(&task_file)
        .map_err(|_| "The task file could not be read.".to_string())?;
    if !meta.is_file() || meta.len() > 200 * 1024 {
        return Err("The task file must be a regular file under 200 KB.".into());
    }
    let task = std::fs::read_to_string(&task_file)
        .map_err(|_| "The task file is not text.".to_string())?;
    if task.trim().is_empty() {
        return Err("The task file is empty.".into());
    }
    let cents = platform::parse_dollars(&need("limit")?)?;
    let ceiling = config::ceiling_cents(&ctx.home);
    if cents == 0 || cents > ceiling {
        return Err(format!(
            "--limit must be above $0 and at most {} (limit_ceiling_dollars in the config).",
            platform::dollars(ceiling)
        ));
    }

    let cfg = config::load(&ctx.home)?;
    let model = cfg["agent_model"].as_str().filter(|m| !m.is_empty()).map(str::to_string)
        .ok_or("No agent model is set: put agent_model in the config (for example \"claude-opus-5-5\"); launch has none built in. Nothing was sent.")?;
    // The effort of the model (low, medium, high, xhigh, max); none set = the API's own default.
    let effort = match cfg["agent_effort"].as_str() {
        None => None,
        Some(e) if ["low", "medium", "high", "xhigh", "max"].contains(&e) => Some(e.to_string()),
        Some(e) => return Err(format!("agent_effort in the config is {e:?}; it must be low, medium, high, xhigh or max. Nothing was sent.")),
    };
    let model_said = format!("{model}{}", effort.as_deref().map(|e| format!(", effort {e}")).unwrap_or_default());
    let environment = cfg["environment_id"].as_str().filter(|e| !e.is_empty()).map(str::to_string)
        .ok_or("No environment is set: put environment_id (env_…) in the config; launch does not make one. Nothing was sent.")?;

    // a. The facts, checked locally first: the commit must exist and be signed.
    let source = PathBuf::from(need("source")?);
    let src = source_repo(&ctx.home, &lane, &source)?;
    git(&src, &["cat-file", "-e", &format!("{commit}^{{commit}}")])
        .map_err(|_| format!("The commit {commit} is not in the source."))?;
    let files = git(&src, &["ls-tree", "-r", "--name-only", &commit])?
        .lines()
        .count();
    let signature = git(&src, &["log", "-1", "--format=%G?", &commit])?
        .trim()
        .to_string();
    if signature != "G" && signature != "U" {
        let ssh = git(&src, &["cat-file", "commit", &commit])
            .is_ok_and(|c| c.contains("BEGIN SSH SIGNATURE"));
        let signers = git(&src, &["config", "gpg.ssh.allowedSignersFile"])
            .map(|v| v.trim().to_string())
            .unwrap_or_default();
        if ssh && signers.is_empty() {
            return Err(format!("The commit {commit} has an SSH signature that git cannot check: set `git config --global gpg.ssh.allowedSignersFile <file>` (a file of \"<email> <public key>\" lines you trust), then run launch again. Nothing was sent."));
        }
        return Err(format!("The commit {commit} has no good signature (git says {signature}); an unsigned commit is not sent. Nothing was sent."));
    }
    let client = road::client(ctx)?;
    let month = platform::month_of((ctx.now)());
    let spent = match client.list(100) {
        Ok((rows, _)) => {
            let this: Vec<&Value> = rows
                .iter()
                .filter(|s| {
                    s["created_at"]
                        .as_str()
                        .is_some_and(|t| t.starts_with(&month))
                })
                .collect();
            format!(
                "Spent this month ({month}): {} over {} API sessions the API listed.",
                platform::dollars(
                    this.iter()
                        .filter_map(|s| platform::cents(&s["usage"]["list_cost"]))
                        .sum()
                ),
                this.len()
            )
        }
        Err(_) => format!("Spent this month ({month}): the API did not tell."),
    };
    let source_name = source
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let lines = vec![
        format!("Code: lane {lane}, {source_name} at commit {commit} ({files} files)."),
        format!("To: the PRIVATE GitHub repository {repo}, branch main, fast-forward only (made private if missing). Model: {model_said}."),
        format!("Task: {}", events::one_line(task.lines().find(|l| !l.trim().is_empty()).unwrap_or(""), 120)),
        format!("Limit: {} in total for one new Claude Platform API session.", platform::dollars(cents)),
        spent,
    ];
    let digest = approve::digest(
        &json!({"commit": commit, "repo": repo, "task": task, "limit_cents": cents, "model": model_said, "environment_id": environment,
                "account": cfg["github_account"].as_str().map(str::to_string).or_else(|| cfg["github_command"].as_array().map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(" ")))}),
    );
    if before.is_object() && before["digest"] != digest.as_str() {
        return Err(format!("Lane {lane} has an unfinished launch with other facts. Run that same launch again, or pick a new name."));
    }

    // b. One approval for all of it, good for this lane for ten minutes.
    let now = (ctx.now)();
    let held = &st.get("approvals")[&lane];
    let fresh = held["digest"] == digest.as_str()
        && held["used"] != true
        && held["at"]
            .as_u64()
            .is_some_and(|at| now.saturating_sub(at) <= approve::WINDOW_SECS);
    if !fresh {
        approve::ask(&ctx.home, &mut st, &lines, &digest, now)?;
        st.entry("approvals")[&lane] = json!({"digest": digest, "at": now, "used": false});
    }
    if !before.is_object() {
        *rec(&mut st, &lane) =
            json!({"digest": digest, "repo": repo, "commit": commit, "limit_cents": cents});
    }
    save(ctx, &st)?;

    // c. The private repository and the one commit.
    let prefix = github(&ctx.home)?;
    let mut seen = visibility(&prefix, &repo)?;
    if seen.is_none() {
        if rec(&mut st, &lane)["repo_created"] != true {
            let ran = gh(&prefix, &["gh", "repo", "create", &repo, "--private"], &[])?;
            if ran.code != Some(0) {
                return Err(format!(
                    "The private repository {repo} could not be made: {}",
                    first_line(&ran.stderr, &[])
                ));
            }
            rec(&mut st, &lane)["repo_created"] = json!(true);
            save(ctx, &st)?;
        }
        seen = visibility(&prefix, &repo)?;
    }
    if seen.as_deref() != Some("PRIVATE") {
        return Err(format!(
            "{repo} is not private ({}); nothing was sent.",
            seen.unwrap_or_else(|| "missing".into())
                .to_ascii_lowercase()
        ));
    }
    if rec(&mut st, &lane)["pushed"] != true {
        let src_text = src.to_string_lossy().to_string();
        let url = format!("https://github.com/{repo}.git");
        let refspec = format!("{commit}:refs/heads/main");
        let keep_https = format!("url.{url}.insteadOf={url}");
        let ran = gh(
            &prefix,
            &[
                "git",
                "-c",
                "http.postBuffer=157286400",
                // A person's git config may turn https://github.com/ into ssh, which signs in as another account. The
                // longest match wins, so this rule keeps exactly this address as it is, for this one command.
                "-c",
                &keep_https,
                "-C",
                &src_text,
                "push",
                "--porcelain",
                &url,
                &refspec,
            ],
            &[],
        )?;
        if ran.code != Some(0) {
            return Err(format!("The commit could not be sent to main of {repo} ({}); nothing was forced, and the same launch again goes on from here.", first_line(&own_lines(&ran.stderr), &[]).trim_end_matches('.')));
        }
        rec(&mut st, &lane)["pushed"] = json!(true);
        save(ctx, &st)?;
    }

    // One agent per repository, model and effort: another model in the config never runs under an old agent.
    let agent_key = format!("{repo} {model_said}");
    // d. The agent (kept per repository), the session with its limit, the task.
    let agent = match st.get("agents")[&agent_key].as_str() {
        Some(id) => id.to_string(),
        None => {
            let made = client.create("/v1/agents", &json!({"name": format!("cloud-sessions {repo}"), "model": match &effort { Some(e) => json!({"id": model, "effort": e}), None => json!(model) },
                "system": "You work in the GitHub repository mounted in this session. Do the task in the first message. End your last message with one line that starts with VERDICT: PASS, VERDICT: PARTIAL or VERDICT: FAIL.",
                "tools": [{"type": "agent_toolset_20260401", "default_config": {"permission_policy": {"type": "always_allow"}},
                           "configs": [{"name": "web_fetch", "enabled": false}, {"name": "web_search", "enabled": false}]}]}), &[])?;
            let id = made["id"]
                .as_str()
                .ok_or("The API made an agent without an id.")?
                .to_string();
            st.entry("agents")[&agent_key] = json!(id);
            save(ctx, &st)?;
            id
        }
    };
    let session = match rec(&mut st, &lane)["session_id"]
        .as_str()
        .map(str::to_string)
    {
        Some(id) => id,
        None => {
            // After an answer that was cut off, the session may exist: adopt the one session of this agent that no
            // other lane knows (the `agent` field on a listed session is UNVERIFIED); several = stop, none = make it.
            let adopted = if rec(&mut st, &lane)["session_pending"] == true {
                let known: Vec<String> = st
                    .get("launches")
                    .as_object()
                    .map(|m| {
                        m.values()
                            .filter_map(|l| l["session_id"].as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let mine: Vec<String> = client
                    .list(100)?
                    .0
                    .iter()
                    .filter(|s| s["agent"] == agent.as_str() || s["agent"]["id"] == agent.as_str())
                    .filter_map(|s| s["id"].as_str().map(str::to_string))
                    .filter(|id| !known.contains(id))
                    .collect();
                if mine.len() > 1 {
                    return Err(format!("An earlier answer was cut off and {} sessions of this agent exist; pick the right one with `cloud-sessions list`. Nothing new was started.", mine.len()));
                }
                mine.into_iter().next()
            } else {
                None
            };
            let id = match adopted {
                Some(id) => id,
                None => {
                    rec(&mut st, &lane)["session_pending"] = json!(true);
                    save(ctx, &st)?;
                    let ran = gh(&prefix, &["gh", "auth", "token"], &[])?;
                    let own = own_lines(&ran.stdout);
                    let token = own
                        .lines()
                        .map(str::trim)
                        .rfind(|l| !l.is_empty())
                        .unwrap_or("")
                        .to_string();
                    if ran.code != Some(0)
                        || token.is_empty()
                        || token.len() > 255
                        || token.chars().any(|c| c.is_whitespace() || c.is_control())
                    {
                        return Err(
                            "The GitHub command did not give a GitHub token (gh auth token)."
                                .into(),
                        );
                    }
                    let name = repo.split('/').nth(1).unwrap_or("repo");
                    let body = json!({"agent": agent, "environment_id": environment,
                        "budget": {"type": "limit", "max_list_cost": {"amount": cents.to_string(), "currency": "USD"}},
                        "resources": [{"type": "github_repository", "url": format!("https://github.com/{repo}"), "authorization_token": token,
                                       "mount_path": format!("/workspace/{name}"), "checkout": {"type": "branch", "name": "main"}}]});
                    let made = match client.create("/v1/sessions", &body, &[&token]) {
                        Ok(made) => made,
                        Err(e) => {
                            // An HTTP status is a clear no: nothing was made. A cut answer keeps the mark for adoption.
                            if e.contains("(HTTP ") {
                                rec(&mut st, &lane)["session_pending"] = json!(false);
                                save(ctx, &st)?;
                            }
                            return Err(e);
                        }
                    };
                    drop(body);
                    made["id"]
                        .as_str()
                        .and_then(|i| platform::parse_platform_id(i).ok())
                        .ok_or("The API made a session without a sesn_ id.")?
                }
            };
            let r = rec(&mut st, &lane);
            r["session_id"] = json!(id);
            r["url"] = json!(platform::session_url(&id));
            save(ctx, &st)?;
            id
        }
    };
    if rec(&mut st, &lane)["task_sent"] != true {
        let already = rec(&mut st, &lane)["task_pending"] == true
            && client
                .events_desc(&session, None, |_| false)?
                .iter()
                .any(|e| e["type"] == "user.message");
        if !already {
            rec(&mut st, &lane)["task_pending"] = json!(true);
            save(ctx, &st)?;
            client.send_message(&session, &task)?;
        }
        rec(&mut st, &lane)["task_sent"] = json!(true);
        save(ctx, &st)?;
    }

    // e. Remember it and print the link.
    let url = platform::session_url(&session);
    rec(&mut st, &lane)["done"] = json!(true);
    st.entry("approvals")[&lane]["used"] = json!(true);
    st.entry("api_sessions")[&session] =
        json!({"lane": lane, "repo": repo, "commit": commit, "url": url, "started_at": now});
    save(ctx, &st)?;
    Ok(
        json!({"ok": true, "lane": lane, "session_id": session, "url": url, "repo": repo, "commit": commit, "limit": platform::dollars(cents),
              "note": format!("Follow it with: cloud-sessions watch {session}  (or report {session})")}),
    )
}

#[cfg(test)]
mod address_tests {
    /// The owner's Mac turned https://github.com/ into ssh, which signs in as another account (2026-12-28).
    #[test]
    fn the_address_stays_https_whatever_the_persons_git_config_says() {
        let dir = std::env::temp_dir().join(format!("cloud-sessions-address-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let config = dir.join("gitconfig");
        std::fs::write(&config, "[url \"git@github.com:\"]\n\tinsteadOf = https://github.com/\n").unwrap();
        let url = "https://github.com/someone/something.git";
        let seen = |rule: bool| {
            let mut git = std::process::Command::new("git");
            git.env("GIT_CONFIG_GLOBAL", &config).env("GIT_CONFIG_NOSYSTEM", "1").current_dir(&dir);
            if rule {
                git.arg("-c").arg(format!("url.{url}.insteadOf={url}"));
            }
            let out = git.args(["ls-remote", "--get-url", url]).output().unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        assert_eq!(seen(false), "git@github.com:someone/something.git", "the fault as it was");
        assert_eq!(seen(true), url, "mended");
    }
}
