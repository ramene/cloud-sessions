# Changelog: cloud-sessions mod

The Cloud sessions mod (`cloud-sessions-core`, the `cloud-sessions` CLI and the Claude Code plugin) is versioned
together and released on tags named `cloud-sessions-vX.Y.Z`.

## 0.3.0

Lane MOD1: one mod reads both kinds of cloud session, claude.ai/code sessions and Claude Platform API (Managed Agents) sessions (ids `sesn_…`). One list, the same verbs; the id decides the road.

- API key: from a file named by `cloud-sessions auth set-api-key-file <path>` (typed at a terminal, with a typed yes); the file must be the user's with mode 600 or 400, else refused with the fix. Never from an argument or the environment alone; never printed, logged or in an error. `auth api-key-status`, `auth clear-api-key-file`. Off until set.
- Reading, free: `list` shows API sessions in the same table (cost used / limit in dollars); `events <sesn_…>` with a cursor (pages are read only until the cursor); new verb `report <session>` for both kinds (last message whole, stop reason, VERDICT line, cost, time); `watch <sesn_…>` ends at idle or terminated and prints the report. New MCP tool `cloud_report`.
- Spending or changing, each approved by the person: `limit <sesn_…> <dollars>` (the TOTAL; refused at or below what is used and above `limit_ceiling_dollars`, default 50), `send` to an API session, and `launch` (signed commit → main of a private GitHub repo through `github_command`, agent once per repo, session, limit, task; resumable after a crash; the same lane name twice starts nothing). The approval is `approve_command` (five lines and a sha256 over all facts; it must print the same sha256; one launch, 10 minutes) or a typed yes at a terminal.
- MCP: `cloud_launch` asks only (it takes no yes). `cloud_limit` and `cloud_send` for `sesn_…` are offered only with `mcp_spending_tools: true` in the config.
- Docs: `docs/two-roads.md` (verb by verb, and which API facts are proven only against the fake server), `docs/for-guards.md` (command forms that only read, and those that spend or change). Plugin: `/cloud-report`, `/cloud-launch`, `/cloud-limit`; `/cloud-read`, `/cloud-watch`, `/cloud-send`, `/cloud-list` know `sesn_…`.
- Unchanged: every 0.2.5 verb answers byte for byte as before (a golden test recorded from 0.2.5). The MCP tool list grows by `cloud_report` and `cloud_launch`.
- `launch` uses the request shapes the owner saw on the real API on 2026-12-28; `agent_model` and `environment_id` come from the config (none built in); a push uses `git -c http.postBuffer=157286400` for that command only; github-delegate's own lines are never taken as output.
- cargo deny: url 2.5.9 and serde_json 1.0.157 (RUSTSEC-2026-0592, -0649, -0650, -0659); chrono (unmaintained, RUSTSEC-2026-0543, no fixed version) is replaced by a small RFC 3339 parser on the standard library; one licence exception for webpki-roots (CDLA-Permissive-2.0, every version; look again 2027-06-30).
- Review fixes: the `sesn_…` road is fixed to `https://api.anthropic.com` with no proxy (a loopback fake server only with the off-by-default `test-server` feature); approvals count only as an ECDSA P-256 signature by `/etc/cloud-sessions/approver.pem` (root's), within ten minutes, once each; with that file a typed yes is no longer accepted. Verified with ring, already in the tree.
- Not called by this program against the real API (no key was available): see docs/two-roads.md for what is proven only against the fake server and what is still UNVERIFIED.

## 0.2.5

- s589 (M8ven grade): the seven tools keep their title and the four hints as booleans; the MCP tool-annotations schema of revision 2025-06-18 is the reference; the test checks each tool.
- The release image is tested before the push: the workflow pipes `initialize` and `tools/list` into `docker run -i` on the built image and fails when there is no answer or a tool lacks a hint.
- Version is a constant (`VERSION`) in `cloud-sessions-cli` and `cloud-sessions-core`, checked against `Cargo.toml`; no `CARGO_PKG_VERSION` environment read is left.
- Publisher files: SECURITY.md, dependabot, a pinned toolchain, `deny.toml`, and a CI workflow for the tests and `cargo deny`.
- `server.json` and the plugin manifests name 0.2.5 (image `ghcr.io/ramene/cloud-sessions:0.2.5`).

## 0.2.4

Release of the MCP registry work. The released 0.2.3 binary did not carry the tool hints that main already had; 0.2.4 ships them.

- Tool hints: all seven MCP tools declare the four hints (`readOnlyHint`, `destructiveHint`, `idempotentHint`, `openWorldHint`). The released 0.2.3 binary lacked `destructiveHint` on all seven and `idempotentHint` on most.
- Clean start: with an empty HOME and no login, `tools/list` answers every tool with its four hints (`clean_env` test; s554).
- Registry image: `server.json` moves to the 2025-12-11 schema (`registryType`; the obsolete package `version` is dropped); its image is `ghcr.io/ramene/cloud-sessions:0.2.4`. The Dockerfile copies the CA bundle from its build stage and carries the labels `io.modelcontextprotocol.server.name` and `org.opencontainers.image.source`. New `.github/workflows/ghcr.yml` publishes that image (`:0.2.4` and `:latest`) on a `cloud-sessions-v*` tag or by hand.
- Version places set to 0.2.4: both marketplace manifests, the plugin manifest, `claude-mod/cloud-sessions/VERSION` (the launcher's pin), `cloud-sessions-cli` and `cloud-sessions-core` Cargo.toml (the CLI's dependency pin too), `Cargo.lock`, `server.json`.

## 0.2.3

Fixes #1: `list` showed only the sessions tracked on this computer, and an empty first run gave no guidance.

- `list` (and `/cloud-list`, MCP `cloud_list`) now shows the sessions of your account by default when you allowed the Claude Code login (`cloud-sessions auth use-claude-login`): title, state, repository, last activity and link, newest first. The routines of the account, with their newest runs, are a second section (`routines`).
- `list --tracked` keeps the old view: only the sessions tracked on this computer, with no request to the API. `list --unofficial` stays accepted: the account view plus the raw API body (`remote`); it still fails when the account list fails.
- Each state says what to do next, in a `hint` field and in the text output. Login not allowed: "cloud-sessions auth use-claude-login (asks for a typed yes)". No sessions: how to start one (`/cloud-start`, `claude --cloud`) or track one (`/cloud-track`).
- When the account list cannot be read, `list` shows the tracked sessions and one `fallback` line with the reason and the fix. A routines failure is `routines_error`; it does not fail the list.
- The account list reads every page: the API sends 20 sessions a page with `next_cursor`, and `list` follows it (`?cursor=`) up to a safety cap of 50 pages or 1000 sessions (`truncated` says when the cap was reached). An error on a later page keeps the pages read so far and adds one `partial` line. `routines` and the routines section follow pages the same way. `list --unofficial` returns all pages in `remote.data`.
- A tracked session that is also in the account list shows once, with its title. A tracked session without a title shows its short id (`session_` plus 10 characters), never "(untitled)".
- At a terminal, `list` prints text for a person; scripts, pipes and `--json` get JSON. The JSON keeps `tracked` (and `remote` with `--unofficial`) for existing callers, and adds `view`, `sessions`, `routines`, `hint` and `fallback`.
- No change to the login guarantees: without the opt-in, `list` reads no token and makes no request. The token goes only to `https://api.anthropic.com` (or a loopback test server). `/cloud-start`, `/cloud-send`, `/cloud-allow` and `/cloud-stop` stay user-only (`disable-model-invocation`).

## 0.2.2

- Fix (login): reading with Claude Code's login now honours `CLAUDE_CONFIG_DIR`. The login file is `$CLAUDE_CONFIG_DIR/.credentials.json` when that is set (and not empty), else `~/.claude/.credentials.json`.
- Fix (login, macOS): when the keychain has no Claude Code login (no item, or a locked keychain over `ssh`), the login file is read instead. The keychain still comes first. The expiry check applies to both; an expired login is not sent and no token is printed.
- The lookup order is the same as in 0.2.1: Claude Code's login (after your opt-in), then the 0600 token file, then the keychain item of cloud-sessions.
- Docs: a "Control room" section. The control room that shows cloud sessions is in [remote-sessions](https://github.com/ramene/remote-sessions) (`remote-sessions control`, from remote-sessions 0.3.0), with an image at `docs/images/control-room.svg` (placeholder data). The same paragraph is in README.zh-CN.md.

## 0.2.1

privacy: examples, fixtures and defaults no longer name the authors' machines, sessions or private repositories.

## 0.2.0

Since 0.1.1: new verbs (routines, cast, collect, start --batch), a cloud-event decoder that fixes "· event" output, an asciicast and MP4 export with an optional end card, one canonical id per session, and a detailed README. Prebuilt archives now ship for macOS (universal), Linux x86_64 and Linux arm64.

- New: collect (a session result plus its PR, branch and REPORT files, with an INDEX) and start --batch; sessions have one canonical id (bare ids and routines-API cse_ ids map to session_<id>).
- New: cast output can end with a styleable 5 s end card (tool, cast sha256, sponsor box, CTA) in exported MP4s.

- New (s299): `routines [--runs N]` lists the account's routines (`GET /v1/code/triggers`, unofficial) with each one's newest N runs
  (`GET /v1/code/sessions?trigger_id=`), as `{ok, unofficial, routines:[{id,name,enabled,schedule:{kind,cron,run_once_at},next_run_at,last_fired_at,url,runs:[{id,title,status,worker_status,created_at,last_event_at,url}]}]}`;
  a routine whose runs cannot be read gets `runs_error` instead of failing the call. MCP tool `cloud_routines`.
- `list --unofficial` now says `routine_runs_hidden: true`: runs started by a routine are not in the main sessions list.

- Fix: events from cloud sessions (envelope with event_type and payload) were all shown as "· event". The decoder now reads the envelope: user prompt, assistant text, tool_use (name and compact input), tool_result (first line), result (status, turns, duration, cost), provisioning (env[level]) and system notices; unknown types keep a "· <type>" label. Events are put in order by sequence_num (the API returns newest first), so a finished run is recognized.
- New: cast <session> [--out <file>] [--idle-max <s>] [--mp4 <file>] writes the session as an asciicast v2 recording (the events own timestamps, idle gaps capped, default 2 s) for asciinema play. Read-only on the session. --mp4 renders it with cast2mp4 (agg and ffmpeg) where they exist.
- New: events --raw prints the unparsed API body (untrusted data).

## 0.1.1

- **Stop** (`cloud-sessions stop <id>`, `/cloud-stop`): stops a Remote Control session running on this machine with one
  SIGINT to its local worker (`claude --print --sdk-url …/sessions/cse_<id>`). The turn is interrupted, the
  worker exits, the server logs `Session completed` and the session is **archived** (later sends are refused); the
  result says so and gives the session's page to unarchive it. A cloud session has no local worker: `stop` returns its
  page, where the Stop button is the only interrupt. From another machine, run it on the host (e.g. over ssh).
- **Ids**: every form of one session (claude.ai `session_<x>`, API `cse_<x>`, a bare id, a URL) maps to the same id.
- **Track**: `track --repo`, titles and repos kept; `mark` stores the newest event already journaled (`last_seen`).
- **/cloud-journal**: reads only events newer than `last_seen`, runs readers on Sonnet, and can run a user-configured
  sync command afterwards (`CLOUD_SESSIONS_JOURNAL_SYNC`).
- **Launcher**: prefers an installed `cloud-sessions` on PATH over a download; the plugin-root fallback picks the newest
  install; the MCP server loads by default through the launcher.

## 0.1.0

First release. MIT licensed (`LICENSE` in the plugin and in each crate). **No prerequisites beyond Claude Code**: install is
`claude plugin marketplace add ramene/cloud-sessions` then `claude plugin install cloud-sessions@cloud-sessions`.

- **Core** (`cloud-sessions-core`, no Tauri): start a session with `claude --cloud` in a pseudo-terminal (the
  trust prompt is surfaced, never answered); send with `claude -p … --cloud <id> --output-format json`; read
  events from `GET /v1/code/sessions/<id>/events` with a client-side cursor; repository allowlist, session-id
  validation and a send rate limit. Opt-in, unofficial: `list` (`GET /v1/code/sessions`) and the SSE `stream`
  (`…/events/stream`), both falling back to polling or erroring cleanly.
- **CLI** (`cloud-sessions start|send|events|watch|list|auth|mcp`): JSON output, allowlist only from `CLOUD_SESSIONS_REPOS` or the config file, persisted
  daily start cap and per-session send limit, MCP server over stdio. Standalone reading uses a token from the
  keychain (macOS, Windows) or a private 0600 file (`auth set [--file]`; the file is the only store on Linux, so the Linux binary needs no libdbus, and it works where an ssh login keychain is locked), or,
  only after a terminal-only opt-in (`auth use-claude-login`), Claude Code's own login credential (read at use,
  never printed or stored).
- **Plugin** (`cloud-sessions`): `/cloud-start`, `/cloud-allow`, `/cloud-track`, `/cloud-send`, `/cloud-read`, `/cloud-watch`, `/cloud-list`, a
  skill with the rules, and MCP configuration. The plugin's launcher fetches the prebuilt `cloud-sessions` program on first use (bundled copy, else a download for macOS universal / Linux x86_64 / Linux arm64 whose SHA-256 must match the published checksum; one plain-sentence error otherwise); only the optional commands (`/cloud-start`, `/cloud-allow`, `/cloud-track`, `/cloud-list`) need it. `/cloud-send` uses the user's own `claude -p … --cloud`. Reading (`/cloud-read`, `/cloud-watch`) uses Claude Code's built-in
  `RemoteTrigger` tool (`get_run_log`), which works with your own login and needs no token. `/cloud-start` and `/cloud-send` cannot be invoked by the model.
- **Track**: `cloud-sessions track <link|id> [--title t]`, `track --from-file <path>` (every `https://claude.ai/code/session_…` link, deduplicated and validated) and `untrack`, as CLI commands, MCP tools and `/cloud-track`; `/cloud-list` shows titles and links.
- **Release tooling**: `cloud/release/build-all.sh` builds every target the machine can and writes `SHA256SUMS`; `cloud/release/RELEASE.md` describes the 0.1.0 tag (not pushed).
- **Known limits**: a `claude
  setup-token` token is inference-only and is refused by the events endpoint (HTTP 401), so it cannot be used to read;
  standalone reading with Claude Code's own login is covered by fixtures only; the
  unofficial endpoints may change without notice.
