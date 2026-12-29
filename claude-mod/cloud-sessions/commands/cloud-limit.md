---
description: Change the TOTAL spending limit of a Claude Platform API session (sesn_…); the user approves it
argument-hint: <sesn_… id> <dollars>
allowed-tools: Bash(*/scripts/cloud-sessions limit:*)
disable-model-invocation: true
---
The user asked to change the total spending limit of an API session. The first word below is the session (`sesn_…`), the second the new TOTAL in dollars (digits, at most two decimals); if either is malformed, stop and say so. Run once:

```bash
CS="${CLAUDE_PLUGIN_ROOT:-$(ls -td "$HOME"/.claude/plugins/cache/*/cloud-sessions/*/ 2>/dev/null | head -1)}"
"$CS/scripts/cloud-sessions" limit <SESSION> <DOLLARS>
```

Arguments: $ARGUMENTS

The program refuses a limit at or below what the session has used and above the ceiling in the config (50 dollars unless the user set `limit_ceiling_dollars`), and asks the user for approval itself (their `approve_command`, or a typed yes at a terminal). Report the JSON result. Never retry a refused or unapproved change.
