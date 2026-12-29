# For guards: which command forms only read, and which spend or change

A guard (a permission allow list, a policy hook) can allow the first list by name. Everything in the second list
spends money or changes something: never pre-approve it. `<session>` is a `session_…`/`cse_…` id or claude.ai link,
or a `sesn_…` id or platform.claude.com link; the id decides the road, the forms are the same.

## Only read (free; safe to allow by name)

```
cloud-sessions list
cloud-sessions list --json
cloud-sessions list --tracked
cloud-sessions list --tracked --json
cloud-sessions list --unofficial
cloud-sessions events <session>
cloud-sessions events <session> --after <event id>
cloud-sessions events <session> --raw
cloud-sessions report <session>
cloud-sessions watch <session> [--after <event id>] [--interval <s>] [--max-seconds <s>] [--stream]
cloud-sessions routines [--runs <n>]
cloud-sessions auth status
cloud-sessions auth api-key-status
cloud-sessions --help
cloud-sessions --version
```

MCP tools that only read: `cloud_list`, `cloud_events`, `cloud_report`, `cloud_routines`.

(`cast` and `collect` only read the session too, but they write files on this computer; `track`, `untrack` and
`mark` change only the local list. Allow them only if writing those local files is fine for you.)

## Spends or changes, always asks the person

Each of these asks the person before anything leaves the machine; do not pre-approve them.

- **With `/etc/cloud-sessions/approver.pem`** (an ECDSA P-256 public key; the file and its folder belong to root and are
  writable by nobody else, else refused with the `chown`/`chmod` that mends it): only a SIGNED approval counts.
  `approve_command` gets the five lines and a sha256 over all facts (for `launch` also the account, the model and the
  environment id) and must end its output with `at <unix time>` and `sig <base64>`: a DER ECDSA P-256 / SHA-256
  signature by that key over `"cloud-sessions approval 1\n<sha256>\n<unix time>\n"`, at most ten minutes old, each used
  once. Echoing the sha256 proves nothing and is refused. When this file exists, a typed yes is NOT accepted. No
  variable and no config moves the path.
- **Without that file:** only a typed yes at a real terminal; no terminal = refused; `approve_command` is not used.
  **Limit:** a pseudo terminal that an agent opens can type yes too. On a machine where an agent can run programs,
  install the approver key, so that only a signature (from a device the agent cannot use) counts.

```
cloud-sessions launch --name <lane> --source <bundle|repo> --commit <40 hex> --repo <owner/name> --task <file> --limit <dollars>
cloud-sessions limit <sesn_…> <dollars>
cloud-sessions send <sesn_…> --message <text|->
```

MCP: `cloud_launch` (always listed; it only asks, the person approves outside the tool), `cloud_limit` and
`cloud_send` for `sesn_…` ids (offered only when `mcp_spending_tools` is true in the config).

## Spends or changes on the claude.ai/code road (unchanged since 0.2.5)

These run cloud work or change state; they are user-only commands in the plugin (`disable-model-invocation`):

```
cloud-sessions start --dir <checkout> --prompt <text|->
cloud-sessions start --batch <name> --dir <checkout> --prompts <file.jsonl>
cloud-sessions send <session_…> --message <text|->
cloud-sessions stop <session>
cloud-sessions allow --dir <checkout>
cloud-sessions auth set [--file] | clear | use-claude-login | revoke-claude-login | set-api-key-file <path> | clear-api-key-file
```

MCP: `cloud_start`, `cloud_send` (claude.ai sessions).
