# Two roads: claude.ai/code sessions and Claude Platform API sessions

One mod, one list, the same verbs. The id decides the road: `sesn_…` (or a `https://platform.claude.com/…/sessions/sesn_…`
link) goes to the Claude Platform API (Managed Agents); everything else goes where it went in 0.2.5. The user never says which.

| Verb | claude.ai/code | Claude Platform API (`sesn_…`) |
| --- | --- | --- |
| credential | Claude Code's login after `auth use-claude-login` (typed yes), or a 0600 token file / keychain | an API key in a file of the user's, mode 600 or 400, named by `auth set-api-key-file <path>` typed at a terminal; never an argument, never the environment alone |
| `list` | account sessions and routines (or tracked ones): title, state, repo, last activity, link | in the same table: title, state, cost used / limit in dollars, last activity, link (`GET /v1/sessions?limit=N`) |
| `events` | `GET /v1/code/sessions/<id>/events`, client-side cursor `--after` | `GET /v1/sessions/<id>/events?order=desc`, pages read only until the cursor `--after` is found |
| `report` (new) | last assistant message, `result` status, turns, time, cost, VERDICT line | last `agent.message` whole, `stop_reason` of the last `session.status_idle` (end_turn, budget_reached, …), VERDICT line, cost used / limit, time |
| `watch` | until a `result` event or the time limit (unchanged) | until the session is `idle` or `terminated`, then the report; or the time limit |
| `send` | `claude -p … --cloud <id>` with the user's login (unchanged) | `POST /v1/sessions/<id>/events` (UNVERIFIED shape) after the person's approval |
| `limit` (new) | not available (refused) | `POST /v1/sessions/<id>` with the new TOTAL; refused at or below what is used and above `limit_ceiling_dollars` (default 50); after the person's approval |
| `launch` (new) | not available (use `start`) | signed commit → main of a PRIVATE GitHub repo (via `github_command`), agent (once per repo), session, limit, task; one approval for all of it |
| `start` | `claude --cloud` (unchanged) | not available (use `launch`) |
| `stop`, `cast`, `collect`, `track`, `untrack`, `mark` | as in 0.2.5 | refused with a sentence that names the verbs that work |
| page for a person | `https://claude.ai/code/<id>` | `https://platform.claude.com/workspaces/default/sessions/<id>` |
| MCP | `cloud_list`, `cloud_events`, `cloud_report`, `cloud_start`, `cloud_send`, … | `cloud_list`, `cloud_events`, `cloud_report`, `cloud_launch` (asks only); `cloud_limit` and `cloud_send` only with `mcp_spending_tools: true` |

## Where the key goes, and who approves

- In a normal build the `sesn_…` road always talks to `https://api.anthropic.com`, without a proxy from the environment.
  `CLOUD_SESSIONS_API` and every config are ignored on this road; only a build with the off-by-default cargo feature
  `test-server` (the integration tests turn it on) can point it at a loopback fake server.
- Spending or changing needs the person: a signature of the key in `/etc/cloud-sessions/approver.pem` when that file
  exists, else a typed yes at a real terminal. Details and limits: docs/for-guards.md.

## What is proven, and against what

No call to the Claude Platform API was made by this program while it was built (no key). Its code is proven only
against a fake HTTP server in `crates/cloud-sessions-cli/tests/`, which answers in the shapes below.

- From the API documentation: base `https://api.anthropic.com`; headers `x-api-key`, `anthropic-version: 2023-06-01`,
  `anthropic-beta: managed-agents-2026-04-01`, `content-type: application/json`; the page link.
- Seen by the owner against the real API on 2026-12-28 (taken as written; not called by this program):
  `POST /v1/agents` (model, system, `agent_toolset_20260401` with `always_allow` and web_fetch/web_search off) → `agent_…`;
  `POST /v1/sessions` (agent, environment_id, budget, a `github_repository` resource with `authorization_token`,
  `mount_path` and `checkout`) → `sesn_…`; `POST /v1/sessions/{id}/events` with a `user.message` → 200 while running
  or idle; `GET /v1/sessions/{id}` → status, `usage.list_cost` (cents as a string), budget, `stats.active_seconds`,
  `stats.duration_seconds`; `GET /v1/sessions/{id}/events?order=desc` → `{"data":[…]}` newest first, with
  `session.status_idle` / `session.thread_status_idle` (`stop_reason.type`) and `agent.message` with `processed_at`;
  `POST /v1/sessions/{id}` with the budget body; `github-delegate run --user <account> -- <command>` (its own two lines
  are dropped from the command's output); a large push needs `git -c http.postBuffer=157286400 push`.
- UNVERIFIED (used, never seen): paging (`next_page` in the answer, `page=` in the query); `title`, `created_at`,
  `updated_at` and `agent` on a listed session (the `agent` field is used only to adopt a session after a cut answer);
  the event type `session.status_terminated`.

The agent model and the environment are not built in: `agent_model` and `environment_id` stand in the config, and
`launch` refuses and says so when either is missing.
