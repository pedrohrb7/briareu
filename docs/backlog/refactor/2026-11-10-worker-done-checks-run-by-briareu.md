# Run a worker's done checks in Briareu instead of ad hoc shell scripts

- **Status:** Proposed (planned for after v1)
- **Opened:** 2026-11-10
- **Scope:** worker tools (`mcp__briareu__*` exposed to workers), the check runner used by the leader's `run_checks`, the worker footer and the plan's subtask shape

## Motivation

Every worker verifies its own work by writing shell one-liners, and gets the exit codes wrong. In the end-to-end run `8249fe0c` (worker `s1`), the first check was:

```
npm run lint 2>&1 | tail -40; echo "EXIT lint=$?"; npm run build 2>&1 | tail -40; echo "---"; npm test 2>&1 | tail -80
```

`$?` after the pipe is the exit code of `tail`, not of the command. The worker noticed and ran lint, build and tests a second time with redirects to `/tmp/*.log` to get the real codes, then a third time after its `npm audit fix`. A full lint, build and test pass was run three times where one was needed, and the redirects wrote outside the worktree (see [the bypass bug](../bugs/2026-11-10-bypass-worker-writes-outside-worktree.md)).

The leader then could not run checks at all on the merged result, because `allowed_commands` was empty, and asked the user to run them. So the only verification in the run came from the worker's own hand-written scripts.

## Current state

- The leader has `run_checks { commands }`, which runs allowlisted commands in the orchestration worktree and reports each command's real exit code and output as a message.
- Workers have only `ask_leader`. They verify by running commands through Bash, in whatever form the model writes, and report the outcome in prose in their final message.
- The brief's "done when" is free text; Briareu does not know which commands define done for a subtask, and the leader's review cannot see the worker's real results.

## Proposed change

- Let a subtask declare its done checks as data (a list of commands, from the allowlist) next to its brief in `propose_plan`.
- Give workers a check tool (for example `mcp__briareu__run_checks` scoped to their own worktree) that runs those commands with Briareu's existing runner and returns per-command exit code and a bounded output tail, so the worker never parses exit codes itself.
- Run the declared checks once more when the worker finishes and attach the results to `worker_succeeded`, so the leader reviews real results instead of the worker's prose, and a failing check can be reported before acceptance.
- Point the worker footer at the tool instead of ad hoc scripts.

This needs a spec (plan shape, tool contract, how results appear in the board and the event log), so write one in a new `docs/features/<slug>/spec.md` before implementing and link it here.

## Risks

- Checks run twice (by the worker while iterating and by Briareu at the end); limit the end-of-run pass to the declared commands and reuse the existing 30-minute limit.
- Commands outside the allowlist still need a way through: keep Bash for them, and only make the declared checks structured.
- Changes the plan format and the worker tool set, which touches the leader brief, the MCP server and the bindings.

## Out of scope

- Installing dependencies in the orchestration worktree before the leader's checks (run `b4fb8680` needed an extra `npm ci` round).
- The worker footer's general working rules (see [Give workers working rules](2026-11-10-worker-footer-working-rules.md)).
