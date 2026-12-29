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

## What is proven, and against what

No real call to the Claude Platform API was possible while this was built (no key). Everything on the API road is
proven only against a fake HTTP server in `crates/cloud-sessions-cli/tests/`. The routes, headers and fields marked
"documented" below were taken from the API documentation as given; the others were not in it and are UNVERIFIED:

- documented: base `https://api.anthropic.com`; headers `x-api-key`, `anthropic-version: 2023-06-01`,
  `anthropic-beta: managed-agents-2026-04-01`, `content-type: application/json`; `GET /v1/sessions?limit=N`,
  `GET /v1/sessions/{id}`, `GET /v1/sessions/{id}/events?order=desc` → `{"data":[…]}`; `agent.message` with
  `content[{type:"text",text}]` and `processed_at`; `session.status_idle` with `stop_reason.type`; session `status`,
  `usage.list_cost` and `budget.max_list_cost` (cents as a string); `POST /v1/sessions/{id}` with the budget body; the page link.
- UNVERIFIED: paging (`next_page` in the answer, `page=` in the query); `title`, `created_at`, `updated_at` on a
  session; `POST /v1/sessions/{id}/events` with `{"events":[{"type":"user.message",…}]}`; `POST /v1/environments`,
  `POST /v1/agents` (`agent_toolset_20260401`, default model `claude-sonnet-4-5`), `POST /v1/sessions` with
  `agent`, `environment_id`, `title` and a `github_repository` resource carrying `authorization_token`; the event type
  `session.status_terminated`.
