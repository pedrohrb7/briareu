# Agent CLI contracts

What Briareu relies on from each agent CLI, verified by running it or against its current docs. Re-verify after CLI upgrades: adapters break silently when these change.

Last verified: 2026-11-07.

## Claude Code

Verified locally with Claude Code 2.1.319, plus the [CLI reference](https://code.claude.com/docs/en/cli-reference) and [headless docs](https://code.claude.com/docs/en/headless).

### Launch

```
claude --print --output-format=stream-json --verbose \
  --setting-sources=project --strict-mcp-config --permission-prompts=none \
  --tools=Read,Edit,Write,Glob,Grep,Bash --permission-mode=acceptEdits \
  [--model=<m>] [--max-budget-usd=<x>] [--resume=<session>] [--mcp-config=<file>]
```

The brief is written to stdin, then stdin is closed (verified: `printf 'brief' | claude -p ...` works). Values always use the `--flag=value` form (verified to work for every flag above), so a value that starts with `-` cannot be read as another flag.

| Flag | Why |
| --- | --- |
| `--output-format stream-json --verbose` | One JSON object per line, including tool calls |
| `--setting-sources project` | Without it, the user's global settings apply. Verified: a SessionStart hook from `~/.claude` ran inside the worker |
| `--strict-mcp-config` | Ignore the user's MCP servers; only `--mcp-config` ones load |
| `--tools <list>` | Without it, workers also get `Task`, `Workflow`, `SendMessage`, `EnterWorktree`, `CronCreate` and other tools that act outside the orchestrator (verified in the `init` line) |
| `--permission-mode` | Since v2.1.302, `-p` starts in Manual mode when nothing sets a mode |
| `--permission-prompts none` | Nothing answers prompts yet, so they are denied instead of blocking; denials are listed in the result's `permission_denials` |
| `--allowedTools=<rule>` | The orchestration's command allowlist, one argument per rule, in permission-rule syntax: `Bash(npm test *)` matches `npm test` and `npm test -- foo` (the older `Bash(npm test:*)` suffix also works). Verified with two repeated arguments: matching commands run, any other command that needs approval is denied without blocking |
| `--max-budget-usd` | Provider-side spend cap per run (client-side estimate; can overshoot slightly; print mode only) |
| `--resume <id>` | Continue a session, for "request changes" and restarts |
| `--mcp-config` | Connects the leader to Briareu's MCP server |

Also available and relevant later: `--permission-prompt-tool` (route permission prompts to an MCP tool), `--json-schema` (structured final output), `--input-format stream-json` (multi-turn over stdin), `--include-partial-messages`, `--fork-session`, `-w/--worktree`, and `claude agents --json` (lists sessions, useful for importing outside sessions).

**Do not use `--bare`:** it skips OAuth and keychain, so subscription users cannot authenticate. The docs say it will become the default for `-p`; see `OPEN_QUESTIONS.md`.

### Stream format

| Line | What Briareu reads |
| --- | --- |
| `system` / `init` | `session_id`, `model`, `tools`, `claude_code_version`, `cwd`, `permissionMode` |
| other `system` subtypes | ignored (`hook_started`, `hook_progress`, `hook_response`, `commands_changed`, ...) |
| `assistant` | `message.id`, `message.content[]` blocks (`text`, `tool_use` with `id`/`name`/`input`, `thinking`), `message.usage` |
| `user` | `message.content[]` `tool_result` blocks (`tool_use_id`, `is_error`, `content` as string or blocks) and top-level `tool_use_result` |
| `result` | `is_error`, `result`, `session_id`, `total_cost_usd`, `usage`, `modelUsage` (per model, with `costUSD`), `num_turns`, `duration_ms`, `permission_denials` |
| `rate_limit_event` | ignored for now (account-level quota status) |

Gotchas found in real output:

- **`result.is_error` is authoritative.** An unknown model produced `subtype: "success"` with `is_error: true` and `api_error_status: 404`.
- **API failures look like assistant messages.** The CLI writes an `assistant` line with `message.model: "<synthetic>"`, `is_api_error_message: true`, an `error` code (`model_not_found`) and zero usage under a made-up id. The adapter turns it into an `error` event, not a `message`.
- **Denied commands are reported four ways.** The `tool_result` has `is_error: true` and an explanation; the `user` line's `tool_result_meta` has `permission_decision.decision: "reject"`; a `system` line with `subtype: "permission_denied"` carries `tool_name`, `tool_use_id`, `decision_reason` and a message, but not the input; the `result` line lists `{tool_name, tool_use_id, tool_input}` in `permission_denials`. The run goes on. The adapter uses `tool_result_meta` for the live signal and `permission_denials` for the final list, so a denial is counted once. Read-only commands (`git status`, `ls`) and file operations under `acceptEdits` never need a rule.
- **Not logged in still starts a session.** With no credentials (recorded with an empty `CLAUDE_CONFIG_DIR`), the CLI prints its `init` line (`apiKeySource: "none"`), then a synthetic `assistant` line with `error: "authentication_failed"` and the text `Not logged in · Please run /login`, then a `result` with `is_error: true`, `subtype: "success"` and cost 0, and exits with code 1. The adapter tags that error as `authentication`, so the worker gets the log-in hint even though a session started. An unknown model gives `error: "model_not_found"` the same way (tagged `model_unavailable`).
- **`null` is everywhere** (`container`, `stop_details`, `diagnostics`, sometimes counts). The adapter treats `null` like a missing field.
- **Per-call usage is not final.** `assistant` lines carry usage from the start of the call (output tokens 16 and 1, against 218 in the result). Only `result.usage` and `total_cost_usd` are totals.
- **One call can span several `assistant` lines** sharing `message.id`.
- **Shell writes leave no file trace.** `printf ... > hello.txt` shows only as a `Bash` tool call. `Write`/`Edit` results have `tool_use_result.filePath`, and `Write` adds `type: "create" | "update"`.
- **Costs need exact float parsing.** `total_cost_usd` values such as `0.0018191000000000001` lose a unit in the last place with serde_json's default parser; the workspace enables `float_roundtrip`.
- **`system` / `thinking_tokens` lines** appear around model calls; the adapter ignores them like other unknown `system` subtypes.

### Briareu's MCP tools, long waits and resumed sessions

Verified locally on 2026-11-08 with Claude Code 2.1.319 and haiku, for phase 2a (`docs/plans/2026-11-08-phase-2a-leader-plan.md`): a worker asking the leader a question and waiting, and a leader receiving new events. The probes used a stdlib Python MCP server over Streamable HTTP on 127.0.0.1 and the worker flags above with `--tools=Read,Glob,Grep`. Total cost about $0.005.

- **HTTP MCP config works with the isolation flags.** `--strict-mcp-config --mcp-config=<file>` with `{"mcpServers":{"orq":{"type":"http","url":"http://127.0.0.1:<port>/mcp","headers":{"Authorization":"Bearer <token>"}}}}`: the header is sent on every request. The client sends `server/discover` (an unknown-method error is fine), `initialize`, `notifications/initialized`, a `GET` for a server stream (`405` is fine), `tools/list`, then `tools/call`.
- **MCP tools survive `--tools`.** With `--tools=Read,Glob,Grep` the `init` line lists `Glob, Grep, Read, mcp__orq__ask_leader`: `--tools` limits built-in tools only.
- **MCP tools need an allow rule.** Without `--allowedTools=mcp__orq` (a server-wide rule), `--permission-prompts=none` denies the call, reported like any denial (`permission_denied` line, `permission_denials` in the result).
- **The call is visible before it returns.** The `assistant` line with the `tool_use` is streamed when the call starts, so the UI can show the worker as waiting while the tool blocks.
- **Calls carry correlation ids.** `tools/call` params include `_meta.progressToken` and `_meta["claudecode/toolUseId"]`, the id of the `tool_use` block in the stream, so the server can tie a question to the worker event that asked it.
- **Long blocking calls need configuration.** A tool that answers with a plain JSON response after 7 minutes failed after about 60 s with the tool result `The operation timed out.`; with `MCP_TOOL_TIMEOUT=600000` in the environment a 90 s wait worked. A tool that answers with an SSE stream and sends only keep-alive comments was aborted after 300 s: `sent no response or progress for 300s; aborting. ... set a per-server "timeout" (ms) ... otherwise set CLAUDE_CODE_MCP_TOOL_IDLE_TIMEOUT (ms) globally (0 disables)`. With `"timeout": 3600000` on the server entry in the MCP config, an SSE call answered after 400 s worked. With no configuration at all, an SSE call that sends an MCP `notifications/progress` (with the call's `progressToken`) every 15 s and answers after 400 s worked: progress resets the idle timer. While such a call runs, the stream shows a `tool_progress` line every 30 s (`tool_use_id` `<id>-heartbeat-<n>`, `parent_tool_use_id`, `tool_name`, `elapsed_time_seconds`); the adapter ignores unknown line types today, but they can feed a "waiting for N min" display.
- **Ending the turn and resuming works.** A tool can return "question delivered, end your turn"; the run ends normally, and `--resume=<session_id>` with the answer on stdin continues with full context, under the same session id. The resumed run may use a different `--tools` list and, in 2.1.319, a different working directory.
- **Resumed runs report session totals.** In a resumed run, `result.usage` covers that run only, but `total_cost_usd` and `modelUsage` (tokens and `costUSD`) are cumulative for the whole session: the second run of a probe reported `total_cost_usd` 0.000444 against 0.000347 for the first, and `modelUsage` tokens equal to the sum of both runs. The cost of one run is the difference from the previous run's total. Phase 1 never resumes, so taking `total_cost_usd` as a worker's cost is correct there.
- **Multi-turn over stdin works.** With `--input-format=stream-json`, each `{"type":"user","message":{"role":"user","content":[{"type":"text","text":"..."}]}}` line on stdin is a new turn of the same process and session; each turn prints its own `init` line and `result` line, and `total_cost_usd` is cumulative across turns. A message written while a turn is still running (for example blocked in a tool call) is folded into that turn after its current step: the model answered both in one reply, with a single `result`. Closing stdin ends the process with code 0.

Phase 2a step 1 (same day, same version), recorded as fixtures:

- **Protocol and headers.** Claude Code's `initialize` asks for MCP protocol version `2025-11-25`, declares the client capabilities `roots` and `elicitation`, and sends `Host: 127.0.0.1:<port>` (with the port) and `User-Agent: claude-code/<version> (sdk-cli)`.
- **A leader launch lists no edit tool.** `--tools=Read,Glob,Grep --permission-mode=acceptEdits --input-format=stream-json --allowedTools=mcp__briareu` gives an `init` line with only `Glob`, `Grep`, `Read` and the `mcp__briareu__*` tools.
- **Totals in one multi-turn process.** `modelUsage` is cumulative across turns, like `total_cost_usd` (output tokens 801 after the first turn, 851 after the second), while `result.usage` covers the turn only (50).
- **`--resume` with `--input-format=stream-json` works.** The resumed process kept the session id and the context, and its totals continue the session's (`total_cost_usd` 0.00166 before, 0.00200 after; `modelUsage` output tokens 851 before, 1098 after).
- **`tool_progress` lines** carry `type`, `tool_use_id` (`<id>-heartbeat-<n>`), `parent_tool_use_id`, `tool_name`, `elapsed_time_seconds`, `heartbeat`, `session_id` and `uuid`, every 30 s of a blocked MCP call (two lines for a 70 s wait with progress every 15 s).
- **No absolute cap found up to 65 minutes.** A worker blocked in an MCP call that sent `notifications/progress` every 15 s got its answer after 3 900 s (259 notifications, 129 `tool_progress` lines) and finished normally, with no configuration.

## Codex

Not installed locally yet; from the [non-interactive docs](https://learn.chatgpt.com/docs/non-interactive-mode) and [`codex-rs/exec/src/cli.rs`](https://github.com/openai/codex/blob/main/codex-rs/exec/src/cli.rs).

- **Launch:** `codex exec --json --sandbox workspace-write [--model <m>] -` (the `-` reading the prompt from stdin is unverified; check when the adapter is built). `--full-auto` is no longer supported; the default sandbox is read-only. Other flags: `--output-schema`, `-o <file>`, `--ephemeral`, `--skip-git-repo-check`, `codex exec resume <id>|--last`.
- **Events:** `thread.started`, `turn.started`, `turn.completed` (usage: `input_tokens`, `cached_input_tokens`, `output_tokens`, `reasoning_output_tokens`), `turn.failed`, `item.started` / `item.updated` / `item.completed` (agent messages, reasoning, command executions, file changes, MCP calls, web search, plan updates), `error`.
- **Gaps:** no schema version, no USD cost and no budget flag. Briareu prices tokens itself and enforces budgets by stopping the process. `cached_input_tokens` is a subset of `input_tokens`, so the adapter subtracts it (see `TokenUsage`).

## Recording fixtures

Adapters are tested on real output. To record a new Claude Code fixture:

1. Create a throwaway repo outside the project: `git init` and one empty commit.
2. Run the worker command above in it with a cheap model (`--model haiku`) and a small `--max-budget-usd`, redirecting stdout to a `.jsonl` file.
3. Sanitize before committing: replace local paths and the home directory, blank hook output, reset `rate_limit_info`, drop `credential_expires_at`, and trim long `commands` / `slash_commands` lists. Match temp paths with a pattern, not the literal path: tool output can show them partly masked (for example `/tmp/claude-1000/<project>/***/scratchpad/...` inside an `npm` error). Then `grep` the file for your username, email and temp path prefixes.
4. Save it in `crates/briareu-core/tests/fixtures/<provider>/` and add a test in `crates/briareu-core/tests/`.
5. Check it end to end: `cargo run -p briareu-cli -- replay --provider claude-code <file>`.

Fixtures with MCP tool calls need an MCP server. `scripts/mcp-probe.py` (Python standard library only) serves one named `briareu` over Streamable HTTP on 127.0.0.1 with a bearer token, offers `get_status`, `propose_plan` and `ask_leader` to every caller (`ask_leader` blocks 70 s and sends `notifications/progress` every 15 s), writes the `--mcp-config` file (mode 0600) and logs every request to stderr: protocol version, client, `Host`, `User-Agent` and each call's `_meta`. Start it with `python3 scripts/mcp-probe.py --config <dir>/mcp.json`, then run the leader or worker command with `--mcp-config=<dir>/mcp.json` and `--allowedTools=mcp__briareu`. For several turns, use `--input-format=stream-json` and write each user message on stdin after the previous turn's `result` line, then close stdin.

Current Claude Code fixtures: `bash_tool.jsonl` (shell command), `write_edit.jsonl` (file tools), `model_error.jsonl` (failed run), `with_user_hooks.jsonl` (recorded without isolation flags, so it has hook lines), `permission_denied.jsonl` (allowlist `Bash(node -e:*)`: `node -e` runs, `python3 -c` is denied), `allowlist_two_rules.jsonl` (rules `Bash(node -e *)` and `Bash(npm test *)`: both run, `perl -e` is denied), `not_logged_in.jsonl` (empty `CLAUDE_CONFIG_DIR`). Phase 2a, recorded on 2026-11-08 with a probe MCP server that offered `get_status`, `propose_plan` and `ask_leader` to every caller (Briareu's own server gives workers only `ask_leader`), and re-recorded on 2026-11-09 with `scripts/mcp-probe.py` when the server was renamed `briareu`: `leader_multi_turn.jsonl` (leader flags with `--input-format=stream-json`: reads files, calls `get_status` and `propose_plan`, then a second turn after a `plan_approved` message; two `init` and two `result` lines), `leader_resumed_stream.jsonl` (the same session resumed with `--resume` and stream-json input: one turn calling `get_status`), `worker_ask_progress.jsonl` (worker flags plus the MCP server: `ask_leader` blocked 70 s with progress, two `tool_progress` lines, then edits).

Re-recording on 2026-11-09 (rename to Briareu, Claude Code 2.1.319, haiku, about $0.005 in total): every contract fact of phase 2a step 1 held. `initialize` asked for protocol `2025-11-25` with the capabilities `elicitation` and `roots`, `Host: 127.0.0.1:<port>` and `User-Agent: claude-code/2.1.319 (sdk-cli)`; each `tools/call` carried `_meta.progressToken` and `_meta["claudecode/toolUseId"]`; the leader's `init` listed only `Glob`, `Grep`, `Read` and the `mcp__briareu__*` tools; `modelUsage` was cumulative across turns (output tokens 670, then 719) and across `--resume` (951), while `result.usage` covered one turn (49 in the second); a 70 s `ask_leader` with progress every 15 s gave two `tool_progress` lines. Only the recorded numbers changed, and the tests took them.

End to end with the real CLI, leader mode (2026-11-08, phase 2a step 14): `briareu lead` with haiku as leader and workers ran the spec's whole headless scenario (plan, rejection, dependencies, a message to the leader, worker questions forwarded to the user, a check, request changes, approval, cleanup, merge, Ctrl-C and resume) for about $0.31. Without `--model` a worker uses the CLI's default model (opus at the time), so Briareu always passes the subtask's or the orchestration's model. Details in the phase 2a spec's step 14 addendum.

End to end with the real CLI (2026-11-07, phase 1 step 10): `briareu run` with three haiku workers at concurrency 2 (a `Write` tool write, a shell redirect, an allowed and a denied command) succeeded in under 9 seconds for $0.0031; the shell-written file appeared in the changed files, the denial was recorded live and in the result, the user's repository stayed untouched, Ctrl-C interrupted a running worker (exit 130, `interrupted` after the restart, no process left), and a missing CLI failed with `cli_not_found`.
