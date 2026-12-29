---
description: Launch a Claude Platform API session from a signed commit, a private GitHub repo, a task file and a total limit; the user approves it
argument-hint: --name <lane> --source <bundle|repo> --commit <40 hex> --repo <owner/name> --task <file> --limit <dollars>
allowed-tools: Bash(*/scripts/cloud-sessions launch:*)
disable-model-invocation: true
---
The user asked for a launch. Pass their six options unchanged (each value only letters, digits and `/._-~`; otherwise stop and say so). Run once:

```bash
CS="${CLAUDE_PLUGIN_ROOT:-$(ls -td "$HOME"/.claude/plugins/cache/*/cloud-sessions/*/ 2>/dev/null | head -1)}"
"$CS/scripts/cloud-sessions" launch --name <LANE> --source <SOURCE> --commit <COMMIT> --repo <OWNER/NAME> --task <FILE> --limit <DOLLARS>
```

Arguments: $ARGUMENTS

The program shows the user five plain lines and asks for ONE approval for all of it (their `approve_command`, or a typed yes at a terminal); you cannot give it. It stops on an unsigned commit, a repository that is not private, or a limit above the ceiling. It is safe to run the same command again after a failure: done steps are not repeated, and the same lane name after a success starts nothing. Report the JSON result: the `url` on success, else the `error` as is.
