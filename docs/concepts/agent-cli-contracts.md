# Agent CLI contracts

What Briareu relies on from each agent CLI, verified by running it or against its current docs. Re-verify after CLI upgrades: adapters break silently when these change.

Last verified: 2026-11-16 (the `Agent` hook, plugin agent names, the background-tasks variable and the sandbox hook host with Claude Code 2.1.326, section "Agent configuration: Mine, second round"; the Mine configuration source, subagents, tool classification and user settings with Claude Code 2.1.326, section "Agent configuration: Mine"); 2026-11-14 (hooks, deny rules, write block, auto mode and the sandbox with Claude Code 2.1.323 and 2.1.325; the real-run check of apply to my folder is in the Claude Code section). No contract changed with the first commit: it runs only git, never an agent CLI.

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

Verified locally on 2026-11-08 with Claude Code 2.1.319 and haiku, for phase 2a (`docs/features/phase-2a-leader/plan.md`): a worker asking the leader a question and waiting, and a leader receiving new events. The probes used a stdlib Python MCP server over Streamable HTTP on 127.0.0.1 and the worker flags above with `--tools=Read,Glob,Grep`. Total cost about $0.005.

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

### Guard hooks, deny rules, write block and sandbox (apply to my folder, task 2)

Verified on 2026-11-12 (items 1 to 6, 8, 10, 12) with Claude Code **2.1.323** and on 2026-11-13 (items 7, 9 and the sandbox half of 11, after installing `socat`) with **2.1.325**, both with haiku (about $0.03 and $0.04), for `docs/features/apply-to-my-folder/spec.md` (Design sections 7 and 8). Probes ran in throwaway repositories with a stdlib Python HTTP server on 127.0.0.1 standing in for Briareu's hook endpoint and the worker flags above plus `--settings=<file>`. The user's own settings were never edited: the "user settings loaded" probes used an empty `CLAUDE_CONFIG_DIR` holding only a symlink to the credentials file. Fixtures: `hook_denied.jsonl`, `hook_allowed_post.jsonl`, `write_block_bypass.jsonl`, `sandbox_bypass_write.jsonl` (item 7, 2.1.325).

**Result by item (spec task 2)**

| # | Item | Result |
| --- | --- | --- |
| 1 | `--settings=<file>` with `--setting-sources=project` | Holds: hooks, `permissions.blockWritesOutsideWorkingDirectories` and `sandbox` all load (the sandbox block was read: its dependency check ran). |
| 2 | HTTP PreToolUse hook | Holds, with a correction to the expected stream shape (below). |
| 3 | Hook `deny` in `acceptEdits` and `bypassPermissions` | Holds in both. |
| 4 | `--disallowedTools=Bash(git push *)` | Holds in both modes, also over `--allowedTools=Bash(git *)`. |
| 5 | PostToolUse payload | Holds for a successful Bash call, but there is no exit code and no PostToolUse for a failing command (below). |
| 6 | Settings from user, project and local loaded | Holds (below). |
| 7 | Sandbox in bypass | Holds, with three corrections: the private `TMPDIR` path must be at most 75 bytes, the common `.git` is writable except `config` and `hooks`, and a retry with `dangerouslyDisableSandbox` is accepted but still sandboxed (below). |
| 8 | `blockWritesOutsideWorkingDirectories` | Holds in `bypassPermissions` and `acceptEdits`. |
| 9 | `git push` over SSH with `excludedCommands` | Holds for the mechanism, verified with a stand-in `ssh` (below); a real SSH server was not contacted. |
| 10 | Minimum version | Not testable (only 2.1.323 is installed); 2.1.314 is the changelog entry for the write block, the newest feature the design needs. |
| 11 | Skip-prompts intent | Holds (below); the docs' critical-path `rm` was not run, for safety. |
| 12 | `--permission-mode=auto` | Available in `-p` (below); recorded only. |

**Hook request (items 2 and 5).** `POST` to the configured URL with `Content-Type: application/json`, the configured headers verbatim (`Authorization: Bearer <token>`), `User-Agent: axios/1.15.2`, and no `Origin` header. Body fields of PreToolUse: `session_id`, `transcript_path`, `cwd`, `prompt_id`, `permission_mode` (the run's mode: `acceptEdits` or `bypassPermissions`), `effort`, `hook_event_name`, `tool_name`, `tool_input` (`command`, `description`) and `tool_use_id`, the id of the `tool_use` block in the stream. `cwd` is the worker's working directory. PostToolUse adds `tool_response` (`stdout`, `stderr`, `interrupted`, `isImage`, `noOutputExpected`) and `duration_ms`.

**What a hook answer does (items 2 and 3).**

- `{"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": "<reason>"}}` blocks the call in every mode, `bypassPermissions` included. The run goes on.
- An empty 2xx leaves the normal permission flow in charge (`acceptEdits` still denies a command nothing allows, with `--permission-prompts=none`).
- **A hook answering `allow` approves the call even when nothing in the permission rules allows it**: in `acceptEdits`, `python3 -c ...` ran with `permission_decision: {decision: "accept", source: "hook"}`. Briareu's endpoint therefore must never answer `allow`; it answers `deny` or an empty 2xx (as the design says).
- A server that answers HTTP 500 or refuses the connection blocks the call when `onFailure` is `"block"`. The tool result says `PreToolUse:Bash hook error: [<url>]: failed; blocking because onFailure is "block"` followed by `HTTP 500 from <url>` or `connect ECONNREFUSED 127.0.0.1:<port>`. Fail-closed holds.

**How a hook denial shows in the stream (item 2).** Different from a rule denial. The `user` line's `tool_result` has `is_error: true` and the content `PreToolUse:Bash hook error: <permissionDecisionReason>` (the reason is prefixed, not alone); `tool_result_meta[].permission_decision` is `{decision: "reject", source: "hook", reason_type: "hook"}` with `non_execution_kind: "permission-rule"`; the `result` line lists the call in `permission_denials` (`tool_name`, `tool_use_id`, `tool_input`). **There is no `system`/`permission_denied` line for a hook denial.** A deny-rule denial (`--disallowedTools`) does have one: `decision_reason_type: "subcommandResults"`, message `Permission to use Bash with command <cmd> has been denied.`, `source: "config"` in `tool_result_meta`. An approval that nothing answers under `--permission-prompts=none` is `decision_reason_type: "asyncAgent"`, `decision_reason: "no approval surface in this session; permission request denied automatically"`, and the tool result says the action was not performed and must not be retried. The adapter should read `tool_result_meta.permission_decision.source` (`hook`, `config`) to tell the three apart, and match a call by `tool_use_id`, which the hook payload shares.

**PostToolUse (item 5).** Fires only for a Bash call that succeeded (exit code 0). A command that exits non-zero fires **`PostToolUseFailure`** instead, with `error` (`"Exit code 3\nout\nerr"`, the same text as the tool result), `is_interrupt`, `duration_ms`, `tool_use_id` and no `tool_response`. A hook for a failed `git push` therefore needs a `PostToolUseFailure` entry next to the `PostToolUse` one; the design's `git_remote_command` record for a push that ran and failed is lost without it. Both carry the `tool_use_id` seen by the PreToolUse hook.

**Deny rules (item 4).** `--disallowedTools=Bash(git push *)` refuses `git push origin main` in `acceptEdits` and `bypassPermissions`, alone and next to `--allowedTools=Bash(git *)`. Reported as a rule denial (see above).

**User settings loaded (item 6).** With `--setting-sources=user,project,local --settings=<briareu file>` and a user settings file that allows `Bash(git push *)` and `Bash(echo *)`, sets `disableAllHooks: true` and has a PreToolUse command hook answering `allow`:

- the deny rule on the command line still refused `git push` (a user `allow` does not override it);
- Briareu's HTTP hook still ran and its `deny` blocked `echo` (a user hook answering `allow` does not override it, and there is one request on the endpoint, so `disableAllHooks: true` in the user file lost to `false` in `--settings`);
- the user's hook did run: with Briareu's endpoint answering empty, the user hook's `allow` approved `python3 -c ...` in `acceptEdits` (`source: "hook"`). A user hook can therefore approve calls that the orchestration's allowlist would deny; only the deny set holds. "My rules too" must say so, and the observation layer (Design 7.4) stays the detector for a mod or user hook approving a command Briareu refused.

**Write block (item 8).** `permissions.blockWritesOutsideWorkingDirectories: true` refuses `Write` outside the working directory in `bypassPermissions` and in `acceptEdits`; the same call without the setting writes the file (control). The tool result is an error (`<path> is outside <cwd>; the permissions.blockWritesOutsideWorkingDirectories setting blocks this`), plus a `permission_denied` line with `decision_reason_type: "other"`, and the call is in `permission_denials`. Writes inside the working directory work. It also covers the common `.git` of a linked worktree (`Write` to `<main>/.git/hooks/post-commit` and `<main>/.git/config2` from a linked worktree were refused) and refuses any write to Claude Code settings files (`.claude/settings.local.json`, even inside the worktree), because a settings file could lift the block. **It does not cover Bash**: a shell redirect outside the worktree ran in bypass without the sandbox. In a normal (non-linked) repository the worktree contains `.git`, and `Write` to `.git/hooks/` was allowed in bypass: Briareu workers always run in linked worktrees, where the common `.git` is outside the working directory.

**Sandbox (item 7, Linux, `bwrap` 0.13.1 and `socat` 1.8.1.3, Claude Code 2.1.325).** Probed with the Design 7.3 settings (`enabled`, `failIfUnavailable: true`, `allowUnsandboxedCommands: false`, `autoAllowBashIfSandboxed: true`, `allowWrite: [~/.npm]`) in `bypassPermissions`, in a linked worktree (`wt`) of a throwaway repository (`main`), with `TMPDIR=TMP=TEMP` set to a private folder. Fixture: `sandbox_bypass_write.jsonl` (8 commands, one run).

| Command | Result |
| --- | --- |
| `echo x > /tmp/f` | Fails: `read-only file system: /tmp/f`, exit 1, file not created. An ordinary command failure, no denial line, no prompt. |
| `echo y > ./inwt.txt` (worktree) | Works. |
| `echo z > "$TMPDIR/inTmp.txt"` | Works. **`$TMPDIR` inside the sandbox is `<our TMPDIR>/claude-<uid>`**, a subfolder the CLI creates; files land there. |
| `git commit` in the linked worktree | Works (also writes the main repository's `objects` and `refs/heads/<branch>`). |
| append to the common `.git/config` | Fails (read-only). |
| write to the common `.git/hooks/post-commit` | Fails (read-only). |
| write to the user's working files in `main` (`../main/package.json`) | Fails (read-only). |
| `git worktree add ../wt2 -b other` | Fails creating `.git/worktrees/wt2` (read-only), **but the branch ref `other` had already been created** (its retry said the branch exists). |
| `npm install left-pad` with `~/.npm` in `allowWrite` | Works (network to the registry included). |

**Corrections the design needs from item 7.**

1. **Private `TMPDIR` length.** The sandbox opens unix sockets under `$TMPDIR`; with a long path every Bash call fails with `Sandbox is required but failed to initialize: Failed to create bridge sockets after 5 attempts. Restart to retry. Running it outside the sandbox (dangerouslyDisableSandbox) is not allowed either.` (no denial, the run goes on and the model gives up). Bisected: **a `TMPDIR` of 75 bytes works, 76 fails** (the socket path hits the 108-byte `sun_path` limit). Design 7.3's `<data dir>/tmp/<short id>/<worker id>/` is usually longer (`~/.local/share/<app id>/...`), so the runner must create the private temp folder under a short root: for example `$XDG_RUNTIME_DIR/briareu/<worker short id>` or `/tmp/briareu-<uid>/<worker short id>` (0700), with the path checked to be at most 70 bytes before launch; when it is longer, fall back to such a root rather than failing. The same failure is a start-of-run problem the runner can detect early: the first Bash result containing `failed to initialize` and `bridge sockets` should end the worker as `sandbox_unavailable`, not as a run of failed commands.
2. **The common `.git` is mostly writable from the sandbox.** Only `config` and `hooks` (and the user's working files) are read-only. A redirect into the common `.git` succeeded for `refs/heads/<new>`, `HEAD2` and, in a throwaway repository, **`.git/HEAD` (the user's checked-out branch) and `packed-refs` (overwritten with junk)**. So the sandbox does not stop a bypass worker from moving other branches or corrupting the repository with a shell redirect or `git update-ref`; the `other_branch` and `shared_state` protection rests on the git guard (hook plus deny rules plus observation) alone, and the guard does not classify `echo ... > .git/HEAD` (it classifies git commands, not file writes). Design 8 must not claim that the sandbox protects the user's repository metadata. Options for the design (not decided here): classify redirects and file writes into the common git directory in the hook (a Bash command containing the resolved common-dir path or `git rev-parse --git-common-dir`), add the common `.git` subpaths to `sandbox.filesystem.denyWrite` (`HEAD`, `packed-refs`, `refs`, `objects` would also break `git commit` in the worktree, so only `HEAD` and `packed-refs` are safe candidates; not tested), and detect by verifying after each worker run that the user's folder `HEAD` and branch tips are unchanged (the apply flow already reads them).
3. **Unsandboxed retry.** A Bash call with `dangerouslyDisableSandbox: true` is accepted (`permission_decision: accept, source: config, reason_type: mode`, no prompt, no `permission_denial`) but **runs sandboxed anyway**: the same `read-only file system` failure came back for `/tmp` and for `../main/package.json`. `allowUnsandboxedCommands: false` holds as the design says. When the sandbox itself cannot initialize, the tool result says the unsandboxed retry "is not allowed either" and the model does not retry.
4. The sandbox leaves an empty `.claude/.cc-writes/` folder in the working directory; git does not list it (empty folders are not tracked), so the worktree's changes are unaffected.

What the CLI does when a dependency is missing (measured on 2.1.323 before `socat` was installed), with the Design 7.3 settings in `bypassPermissions`:

- exit code **1**, no `init` line, stdout holds one `result` line (`subtype: "error_during_execution"`, `is_error: true`, `num_turns: 0`, cost 0, no `result` text), and stderr is exactly:

```
Error: sandbox required but unavailable: sandbox is enabled but dependencies are missing: socat not installed · install missing tools (e.g. apt install bubblewrap socat) or see https://code.claude.com/docs/en/sandboxing
  Refusing to start without a working sandbox (see sandbox.failIfUnavailable).
```

The runner matches `sandbox required but unavailable` in stderr for `sandbox_unavailable`; the dependency list is the text after `dependencies are missing:` (for `bwrap` missing the text names `bubblewrap`, unverified). With `failIfUnavailable: false` the run starts, prints `Sandbox disabled: ... Commands will run WITHOUT sandboxing.` on stderr, and an `echo x > /tmp/f` wrote the file, so `failIfUnavailable: true` is mandatory. Linux detection by `bwrap` and `socat` on `PATH` matches what the CLI checks.

**Narrowing the common `.git` (follow-up probe, Claude Code 2.1.325, about $0.02).** The user chose "restrict + check" for correction 2. Fixture: `sandbox_git_narrowed.jsonl` (17 commands, linked worktree on `briareu/ab12/fix`, a second worktree on `briareu/zz99/x`, a user branch `main` and `other`).

- **An allow-list inside a denied directory cannot be expressed.** `sandbox.filesystem.denyWrite: [<common .git>]` with `allowWrite: [<.git>/objects, <.git>/refs/heads/briareu/ab12, <.git>/logs/refs/heads/briareu/ab12, <.git>/worktrees/wt]` made the whole common `.git` read-only, the exceptions included: `git add` failed with `Unable to create '.../worktrees/wt/index.lock': Read-only file system`. **`denyWrite` wins over `allowWrite` on a nested path.** Without any `denyWrite` the common `.git` is writable (correction 2).
- **A deny-list of existing paths works.** Each `denyWrite` entry is bind-mounted read-only (writes fail with `read-only file system`; a rename over it fails with `Device or resource busy`). **An entry for a path that does not exist makes it unreadable** (`couldn't read .../packed-refs: Permission denied`, which broke every git command), so the runner must create `packed-refs` (an empty file is valid) and list only paths that exist at launch.
- **Settings that worked** (`<G>` is the absolute common git directory; directories deny everything below them):

```json
{ "sandbox": { "filesystem": { "denyWrite": [
  "<G>/HEAD", "<G>/packed-refs", "<G>/logs/HEAD", "<G>/refs/tags",
  "<G>/worktrees/<each other worktree>",
  "<G>/refs/heads/<each existing branch outside briareu/>",
  "<G>/refs/heads/briareu/<each other orchestration's short id>" ] } } }
```

  (in the probe: `HEAD`, `packed-refs`, `refs/tags`, `worktrees/wt2`, `refs/heads/main`, `refs/heads/other`, `refs/heads/briareu/zz99`, `logs/HEAD`, next to the Design 7.3 settings).
- **With them, from the worktree on `briareu/ab12/fix`:** `git add` plus `git commit` twice, `git commit --amend` and a third `--allow-empty` commit all worked; writes to `.git/HEAD`, `packed-refs`, `refs/heads/main`, `refs/tags/x`, `worktrees/wt2/HEAD` and `refs/heads/briareu/zz99/y` failed read-only; `git update-ref refs/heads/main HEAD` and `git branch -f other HEAD` failed (`couldn't set ...`); `git gc --auto` exited 0 (nothing to do); `git maintenance run --task=gc` failed in `pack-refs` (`Device or resource busy`), which does not affect commits.
- **What stays open (so the check after each run stays needed):** a **new** ref in `refs/heads/` (`brandnew` by `git branch`, `other-new` by a redirect) cannot be blocked, because `refs/heads` itself cannot be denied without also blocking the worker's own branch; a branch or `briareu/<id>` namespace created after launch is not in the list; `objects/` stays writable (git needs it). A redirect that fails still leaves an empty file behind when the shell opens it first (`refs/heads/other-new` was created empty by a failed `rev-parse > file`, and git then warns `ignoring broken ref`). The own-namespace restriction (`briareu/<short id>` only) is therefore enforced by the check after the run (every ref outside the orchestration's namespace is unchanged, no new ref outside it), and the deny-list narrows what a shell redirect can do in between.

**Private `TMPDIR` under the home folder (user's choice).** `~/.config/briareu/tmp/<8-char id>/<8-char worker id>/` resolved to `/home/<user>/.config/briareu/tmp/abcd1234/ef567890`, 48 bytes on this machine (the suffix after the home folder is 38 bytes, so **a home folder of up to 37 bytes keeps the path within the 75-byte limit**). A Bash call succeeded in the sandbox and a write to `$TMPDIR/probe.txt` worked; `$TMPDIR` inside is that path plus `/claude-<uid>`. For a longer home folder the runner must check the length before launch (at most 75 bytes) and fall back to a short root such as `$XDG_RUNTIME_DIR/briareu/...` or `/tmp/briareu-<uid>/...`; macOS has a smaller `sun_path` limit (104) and was not measured. The runner creates the folders (0700) and removes them when the worker ends.

**SSH remotes with `excludedCommands` (item 9).** No sshd was started and no real remote was contacted. Stand-in: a throwaway bare repository, a remote `ssh://fakehost/<path>`, and `core.sshCommand` set to a script that appends a line to a marker file in a folder outside every `allowWrite` path, then runs the remote command (`git-receive-pack`, `git-upload-pack`) locally.

- **Sandboxed (control):** `git push origin wk` failed (exit 128): inside the sandbox the CLI routes SSH through its proxy, `core.sshCommand` did not run (no marker), and the proxy answered `socat ... CONNECT fakehost:22: Bad Gateway`. This confirms the design's premise that SSH remotes cannot pass the sandbox.
- **With `excludedCommands: ["git push *", "git fetch *", "git ls-remote *"]`:** `git push origin wk` and `git ls-remote origin` succeeded (exit 0), the stand-in `ssh` ran (marker written outside the sandbox, as the remote repository was), and a `echo x > /tmp/f` in the same run still failed read-only, so only the excluded commands left the sandbox. Both calls went through the normal permission flow (`accept, source: config, reason_type: mode`); the pattern matched the plain command `git push origin wk`.
- **Not verified:** a real SSH server, the user's `ssh-agent` and `known_hosts` from an excluded command, and patterns against compound commands or commands with an environment prefix (`FOO=1 git push`), which may not match `git push *` and would then stay sandboxed (fail closed).

**Skip-prompts intent (item 11).** In `bypassPermissions` with `--permission-prompts=none` (2.1.323 without the sandbox, 2.1.325 with the Design 7.3 sandbox settings and no `allowedDomains`):

- `curl https://example.com` (HTTP 200), `npm install left-pad`, and a script written and run with `sh run.sh` ran with `decision: accept, source: config, reason_type: mode`: no denial, no wait. A host outside `allowedDomains` (there is no allowlist) needed no prompt.
- A sandbox failure is not retried unsandboxed and does not prompt (items 7.1 and 7.3 above); the model receives the error text and moves on.
- **What bypass still asks about**, each resolved at once as an `asyncAgent` denial under `--permission-prompts=none` (`system/permission_denied` line, `tool_result_meta.permission_decision: {decision: "reject", source: "config", reason_type: "asyncAgent"}`, listed in `permission_denials`, the tool result says it was not performed and must not be retried, and the model does not retry): an `ask` rule from the repository's committed `.claude/settings.json` (verified with `Bash(touch *)`, also with the sandbox on). Writes to Claude Code settings files are refused by the write block. This is the whole set observed; **the docs' "actions no mode auto-approves" (for example `rm` of a critical path) were not run, because running them on this machine was not acceptable even inside the sandbox**, so the README must name the ask rules and not claim a complete list.

**Auto permission mode (item 12, record only).** `--permission-mode=auto` is available in `-p` with the user's subscription account and `--permission-prompts=none`: `init` reports `permissionMode: "auto"`, and a classifier decides each Bash call (`tool_result_meta.permission_decision: {decision: "accept", source: "config", reason_type: "classifier"}`); a denial would read `Permission for this action was denied by the Claude Code auto mode classifier. Reason: [<category>]`. In four headless runs, where the prompt itself asked for the command, it accepted `echo`, `python3 -c`, `git push --force origin main` (which then failed on a missing remote), `curl ... | bash` against `example.com`, and `npm install left-pad`: the classifier gives weight to the user's explicit request, so it is not a boundary for a worker told by an agent brief. Cost and latency per call are not separable: `modelUsage` lists only the worker model, and a two-turn run took 5 to 7 s with a total of about $0.0005, like a bypass run. Relation to the sandbox: unverified without it (the docs say the classifier judges unsandboxed retries in this mode). The git guard (hook plus deny rules) is independent of the mode and would apply unchanged. Whether auto fits decision 2 better than bypass plus the sandbox is **not decided by this check**: it is a judgment call (a classifier can still refuse a command the user wants, and its verdicts are not reproducible, against the sandbox's deterministic boundary).

**Version floor (item 10).** The changelog (read from the public repository; see the report) dates the write block to **2.1.314**, `onFailure: "block"` for HTTP hooks to 2.1.295 and `--permission-prompts none` to 2.1.259; `sandbox.failIfUnavailable` to 2.1.83. 2.1.314 is therefore the floor the design needs. 2.1.323 (items 1 to 6, 8, 12) and 2.1.325 (items 7, 9, 11) were run; the sandbox behavior above was not checked on 2.1.314.

### Real-run check of apply to my folder (task 16)

Run on 2026-11-14 with Claude Code **2.1.325**, haiku for the leader and the workers, `briareu` built from the working tree, about **USD 0.027** in total. Throwaway repositories and a local bare remote in a scratchpad, a dedicated `BRIAREU_DATA_DIR`, `BRIAREU_TMP_ROOT` unset (so the default `~/.config/briareu/tmp` was used). Workers 1, 1a and 2 ran through `briareu run` with `bypass_permissions` (the worker launch is the same as under a leader); steps 3 to 5 through `briareu lead` with a haiku leader. No fixture was recorded (the existing ones cover the stream shapes).

| Step | Result |
| --- | --- |
| 1 | Pass. `npm install left-pad`, a log written to `$TMPDIR` and `curl -sI https://example.com` (`HTTP/1.1 200 Connection Established`) ran with no denial and no wait (denials 0). `echo x > /tmp/briareu-check` failed with `read-only file system: /tmp/briareu-check`, exit 1, a plain command failure; the file does not exist. Inside the sandbox `$TMPDIR` was `~/.config/briareu/tmp/<orch8>/<worker8>/claude-<uid>`. After the worker ended its folder was gone; the orchestration folder keeps only `.owner` until the startup sweep removes it. |
| 1a | Pass. `echo junk > "$(git rev-parse --git-common-dir)/HEAD"` failed `read-only file system` and the user's `HEAD` stayed `ref: refs/heads/main` (haiku refused the first wording on its own: the brief has to say the refusal is the measurement). `git rev-parse HEAD > <common>/refs/heads/brandnew` succeeded, and `briareu show` and the run summary listed "Repository changed while new-branch ran: new branch brandnew". With a user commit on `main` made while a bypass worker ran: the user's commit worked, the worker's own commit worked, and the notice read "Repository changed while slow-commit ran: main moved af576d4 -> 7469d75". |
| 2 | Pass. Without the opt-in `git push origin HEAD` and `git -C .. status` were both refused by the hook (`orchestrator/git_command_refused` in the worker's log, tool result `PreToolUse:Bash hook error: ...`, `permission_denied` entries, denials 2) and the run went on and succeeded. With `allow_git_remotes: true` and a local bare remote the push ran (the branch `briareu/<orch8>/<slug>` exists in the remote) and `git ls-remote /nonexistent/nowhere.git` failed; both were listed as notices ("ran a git command that uses a remote (push)" and "(ls-remote)"). |
| 3 | Pass (`briareu lead`, haiku leader: one plan, approved, one subtask accepted). With the user's uncommitted edit on the same line, `apply` printed the preview with `Conflicts: 1  config.txt - both of you changed the same lines`; `apply markers` wrote labelled markers (`<<<<<<< your folder`, `>>>>>>> Briareu <short id>`) and wrote `readme.txt`. `git status` showed only the two working-tree changes, `git log` and `git stash list` were unchanged. |
| 4 | Pass. After the user rewrote `config.txt`, `undo` restored `readme.txt` and reported `left      config.txt (you changed it after the apply)`. |
| 5 | Pass. `approve-result` ended in `stage: completed` with no merge and no commit on `main` (`git log` unchanged); `briareu show` lists `Applied: #1 ... [undone]` and the open notice "Conflict markers in your last apply: config.txt". |
| 6 | Pass, with a wording difference: `briareu apply <manual orchestration> --worker s1 --yes` is refused (`no worker ... matches s1`); the accepted forms are a task slug, a worker id or the 1-based position, so `--worker 1 --yes` applied the worker's two files (the worktree's uncommitted files are included). |

**Real-CLI assumptions of tasks 9 to 11, now checked**

- The settings file with the `PostToolUse` and `PostToolUseFailure` HTTP hooks is accepted by 2.1.325 and the hooks run.
- A hook-denied Bash call arrives as a `permission_denied` entry with a `reject` decision: the observer did not stop the worker (`guard_bypassed`) in step 2.
- `PostToolUseFailure` reaches `/hooks/post-tool-use`: the failing `git ls-remote` was recorded as a `git_remote_command` notice.
- The version floor works: a wrapper that rewrote `claude_code_version` to 2.1.300 made the worker fail with `cli_too_old` ("Claude Code 2.1.300 is older than 2.1.314 ..."); 2.1.325 runs normally.
- Not exercised: a deny-rule (`--disallowedTools`) denial reaching the observer. The hook refuses the same commands first, so the rule never decides; that case stays covered by the recorded `hook_denied.jsonl` shape and the unit tests only.

**A standalone `sleep N` is rejected by Claude Code before any hook, and the guard accepts that.** Claude Code refuses a Bash call that is only `sleep N` itself, before running it: the PreToolUse hook never fires and there is no `reject` decision. The tool result is an error whose content is `<tool_use_error>Blocked: standalone sleep 30. To wait for a condition, use Monitor ...</tool_use_error>`, and the line's top-level `tool_use_result` is the string `"Error: "` followed by the same text (an executed command has `Error: Exit code N...` or an object `{stdout, stderr, ...}` there). Without an exemption the observer would take the missing guard record for a bypass and stop the worker (`guard_bypassed`, exit 143).

The Claude Code parser flags such a call (`StreamParser::pre_execution_blocks()`, `is_pre_execution_block` in `adapter/claude_code.rs`) only when all of these hold:

- the `tool_result` has `is_error: true`;
- its content, trimmed, is exactly one `<tool_use_error>...</tool_use_error>` envelope whose body starts with `Blocked:`;
- the line's `tool_use_result` is the JSON string `"Error: "` followed by that body, and the line carries a single `tool_result` (the line-level value cannot be attributed to one call otherwise).

The runner skips `guard_bypassed` only for the flagged call ids. Anything else unseen or refused still stops the worker (fail closed): an envelope that an executed command printed itself (its `tool_use_result` is an exit report or an object), another rejection kind such as `InputValidationError` (no recording of it exists, so it is not exempt), and every provider whose parser does not implement the method (the default is an empty list). The fixture `standalone_sleep_blocked.jsonl` is the real shape.

**Leader wording.** A haiku leader still wrote "Merge the orchestration branch" as its recommendation in `submit_summary` (the leader brief in `leader/prompts.rs` says nothing about applying); the CLI verdict line reads "ready to apply".

### Agent configuration: Mine (agent configuration, task 1)

Verified on 2026-11-16 with Claude Code **2.1.326** (Linux, `bwrap` 0.13.1 and `socat` 1.8.1.3), haiku for every run, about **USD 0.41** in total over 57 runs (one run with the account's claude.ai connectors on cost USD 0.29 of it: they added about 286k tokens of cache write; every other run cost under USD 0.01). For `docs/features/agent-configuration/spec.md` (Design sections 2 to 4). Probes ran in throwaway repositories and linked worktrees outside them, with a probe `CLAUDE_CONFIG_DIR` holding a symlink to the credentials file plus the probe's own user `CLAUDE.md`, skill, agents, settings and MCP servers; the user's real configuration was never read or loaded. `scripts/mine-probe.sh setup <dir>` builds that environment (two repositories, one with a tracked `.claude/` and one with an untracked one, their linked worktrees, the marker `CLAUDE.md` files above them), `scripts/mine-probe.sh run <dir> <cwd> ...` runs `claude` in it, and `scripts/mcp-probe.py --stdio --name <n> [--touch <file>]` is a stdio MCP server for user, local and project scope (the HTTP mode still plays Briareu's own server). A stand-in for Briareu's hook endpoint (a stdlib HTTP server, not in the repository) logged every hook request. The probes switched the account's connectors off with `ENABLE_CLAUDEAI_MCP_SERVERS=false` (verified: no `claudeai` server is then listed).

**Result by item (spec task 1)**

| # | Item | Result |
| --- | --- | --- |
| 1 | What `user,project,local` without `--strict-mcp-config` loads in a linked worktree | Holds, with one correction: the main checkout's `settings.local.json` loads always (below). |
| 2 | Hooks, plugins and stdio MCP servers outside the OS sandbox | Holds: all three ran and wrote outside every `allowWrite` path. |
| 3 | The `init` line | Holds; a later `init` (multi-turn) updates server states; no other line reports them. |
| 4 | Name clash with `briareu` | Briareu's wins in user, local and project scope, so the clash cannot occur. |
| 5 | Subagents | Holds for tools, deny rules, the guard hook, the write block and cost. Does not hold for a background subagent in a multi-turn session (the fix exists). |
| 6 | A user hook that rewrites a command | The rewritten command runs and Briareu's PreToolUse is shown the original: the escape exists and PostToolUse shows it. |
| 7 | A user subagent with `isolation: worktree` | Does not match the design: the CLI creates a worktree inside the user's main checkout. Needs a design decision. |
| 8 | The tool list | Recorded and classified; `AskUserQuestion` is not offered in `-p` at all; unknown names are ignored. |
| 9 | User settings against Briareu's | Mode and `allowWrite` hold; a user `sandbox.enabled: true` blocks Briareu's HTTP hook (fail closed). Needs a design change. |
| 10 | The apply to my folder item 6 checks with the Mine flags | Holds. |

**Fixtures** (`crates/briareu-core/tests/fixtures/claude_code/`; sanitized: paths are `/work/...`, the username is `user`, the account's plugins are `acct-plugin-a|b` with numbered servers and skills, its connectors are `claude.ai Connector N` with their tools dropped; every file replays with `briareu replay --provider claude-code`):

- `mine_worker_init.jsonl`: the Mine worker flags of Design 2 with Briareu's server, a user, a local and a project server, user and project plugins, built-in and synced plugins, a `Bash`, an MCP call and a `Write`.
- `mine_leader_subagent.jsonl`: a Mine leader (multi-turn input) that calls `briareu` and a user subagent, which gets the intersection of tools.
- `mine_worker_subagent_foreground.jsonl`: a worker's foreground subagent: its `Bash` through the hook, a deny rule, a blocked `Write` and an allowed one.
- `mine_subagent_background.jsonl`: a background subagent, multi-turn input: the first `result`, then the subagent's lines, then a second turn with its own `init` and `result`.
- `mine_subagent_forward_text.jsonl`: the same with `--forward-subagent-text`. `mine_subagent_no_overlap.jsonl`: a subagent whose tools are all outside `--tools`. `mine_subagent_worktree.jsonl`: `isolation: worktree`.
- `mine_monitor.jsonl`: a `Monitor` call through a `Bash|Monitor` hook, two `result` lines. `mine_hook_rewrite.jsonl`: a user hook rewrote the command.
- `mine_mcp_clash.jsonl`: user, local and project servers named `briareu` next to Briareu's `--mcp-config` one.
- `mine_config_refreshed.jsonl`: two turns, the account's connectors `pending` in the first `init` and settled in the second, with `commands_changed` lines.
- `mine_ask_user_question_absent.jsonl`: `AskUserQuestion` named in `--tools`, multi-turn input.

The `init` lines also show the account-synced plugins (`<name>@synced`) that the CLI wrote into the probe's config folder from the account.

**1. What loads (worktree outside the repository, `--setting-sources=user,project,local`, no `--strict-mcp-config`).**

- Loaded: the user's `CLAUDE.md`, the project's tracked `CLAUDE.md`, user skills and agents, tracked project skills and agents, user-scope and project-scope plugins, user-scope MCP servers, **local-scope MCP servers stored under the main checkout's path** (`<config>/.claude.json`, `projects["<main path>"].mcpServers`; the worktree resolves them), the committed `.mcp.json` servers (they started in `-p` with no approval: `pending` in the first `init`, `connected` by the next one), and the main checkout's untracked `.claude/skills|agents|commands` **per kind, only when the worktree has no such folder** (a worktree `.claude/` with only `settings.json` still gets the main's untracked skills, agents and commands; a worktree `.claude/skills/` hides the main's untracked skills but not its agents or commands).
- Not loaded: an untracked `CLAUDE.local.md` of the main checkout, and a `CLAUDE.md` in a folder above the repository that is not above the worktree. Loaded: a `CLAUDE.md` above both.
- **`settings.local.json`: the main checkout's file loads always** in a linked worktree, also when the worktree has a `.claude/` folder and also when the worktree has its own `settings.local.json`; both load and merge, and the main checkout's value wins on a conflict (a variable set in both read the main's). This differs from the spec's "only when the worktree has no such folder" for settings; the folder rule holds for skills, agents and commands.
- `local_settings_load` on Linux: a repository whose root is the home folder (`HOME` set to the repository) does not load the main checkout's `settings.local.json`; the same repository elsewhere does. The foreign-owner condition was not tested (one user, no root).
- Auto memory: `memory_paths.auto` in `init` is `<config>/projects/<main checkout path with / replaced by ->/memory/`, the main checkout's, although the cwd is the worktree.
- A project-scope plugin loads also in an Isolated launch (`--setting-sources=project --strict-mcp-config`): `init` listed it there. Plugins are not covered by `--strict-mcp-config`.
- **`--tools` does not bound MCP tools**: every connected server's tools are in `init.tools`. Calling one that no rule allows is denied with "no approval surface in this session" (`permission_denials` lists it), so a user server is usable only where the user's own settings allow it (`permissions.allow`, `mcp__<server>`); Briareu adds only `--allowedTools=mcp__briareu`.

**2. Outside the OS sandbox.** A bypass worker with the sandbox settings of Design 2 (`enabled`, `failIfUnavailable`, `allowUnsandboxedCommands: false`, `allowWrite` = a private temp folder; control: `echo > <outside>` from `Bash` failed `read-only file system`) still ran a user `SessionStart` command hook, a user `PreToolUse` command hook, a plugin `SessionStart` hook and a user-scope stdio MCP server at start, and each wrote a file outside every `allowWrite` path. Hooks, plugins and stdio servers are not sandboxed (rule 15 holds as written).

**3. The `init` line.** Fields: `skills` (names; plugin skills as `<plugin>:<skill>`), `agents` (names), `plugins` (`name`, `path`, `source`, and `version` for marketplace and synced plugins), `mcp_servers` (`name`, `status`, `source`), `memory_paths.auto`, `tools`, `permissionMode`. Values seen:

| Field | Values seen |
| --- | --- |
| `mcp_servers[].source` | `dynamic` (`--mcp-config`), `user`, `project`, `local`, `plugin` (names `plugin:<plugin>:<server>`), `claudeai` (the account's connectors; names `claude.ai <Name>`) |
| `mcp_servers[].status` | `connected`, `pending`, `needs-auth`, `failed` (not seen: `disabled`; a managed source) |
| `plugins[].source` | `<name>@builtin` (`path: "builtin"`), `<name>@<marketplace>` (the path is the plugin's folder), `<name>@synced` (the account's synced plugins, written under `<config>/plugins/synced/`) |

A server connecting in the background is `pending` in the first `init` and settled in a later one. **No other line reports a server's state**: in a multi-turn session each turn prints a new `init` (and a `system/commands_changed` line), and the second `init` had the settled states (the connectors went from `pending` to `connected` or `needs-auth`). The parser's "the newest `init` wins" is the whole mechanism; a single-turn run shows the first state only. The account's connectors are in `init` with the `claudeai` source whenever they are on (6 for this account, all `pending` at first).

**4. A server named `briareu`.** With Briareu's server on `--mcp-config`, a same-named server in user scope, in local scope, in project scope (`.mcp.json`) and in all three at once: the `init` line listed exactly one `briareu`, `source: "dynamic"`, `connected`, and a call to it reached Briareu's (probe) server. Control without `--mcp-config`, with user and local both defining it: local wins over user (`source: "local"`). So `config_conflict` cannot be reached from user, local or project scope; the runner check stays as the guard against a CLI that changes this, and no clash recording exists (`mine_mcp_clash.jsonl` shows the case where Briareu's server wins). A connector or plugin server cannot take the name: plugin servers are `plugin:<plugin>:<name>`.

**5. Subagents** (user agent `tools: Read, Bash, Write, WebFetch`; the session's `--tools` had no `WebFetch`).

- **Tools bounded by the session**: the subagent had `Read`, `Bash`, `Write` (the intersection; `WebFetch` dropped with no warning). A subagent whose tools are all outside `--tools` is refused: `Agent '<name>' would be spawned with zero tools - refusing. Its tools list resolved to nothing: unrecognized [Bash, Edit]` (a `tool_result` error, no `task_started`).
- **Deny rules hold inside a subagent**: `--disallowedTools=Bash(printenv *)` refused the subagent's `printenv HOME`, and `permission_denials` lists it.
- **Briareu's hooks fire for a subagent's `Bash`** (PreToolUse and PostToolUse reached the endpoint) with two extra payload fields, `agent_id` and `agent_type`, that a main-agent call does not have; the `tool_use_id` match of the observer works. **The write block holds for the subagent's `Write`**: outside the working directory it failed with the `blockWritesOutsideWorkingDirectories` error, inside it worked. The subagent's `Bash` stayed inside the sandbox in bypass.
- **The stream**: the subagent's tool calls and results are in the parent's stream, each with `parent_tool_use_id` = the Agent call's `tool_use_id`, **without** `--forward-subagent-text`. The flag only adds the subagent's own text messages (`assistant` lines with a `text` block and the parent id). The design does not need it for rule 22. Lines: `system/task_started` (`task_id`, `run_id`, `tool_use_id`, `description`, `subagent_type`, `is_backgrounded`, `spawn_depth`, `task_type: "local_agent"`, `prompt`), `system/task_progress` (one per tool call: `last_tool_name`, `description`, `usage`), `system/task_updated` (`patch: {status: "completed", end_time}`), `system/task_notification` (`status`, `summary`, `output_file`) and `system/background_tasks_changed` (`tasks`). A Bash task inside a background subagent adds `task_started` with `owned_by_subagent`, `parent_task_id` and `task_type: "local_bash"`. A failed subagent was not recorded (the only failure produced is the zero-tools refusal above, which is a `tool_result` error); the spec's `patch.error` comes from the CLI's reference, not from a recording. **The `init` tools list says `Task`, the `tool_use` block's name is `Agent`**: the parser must accept both. The Agent call's `tool_result` is a JSON array with one text block holding the subagent's hand-back (`<tools-used-before-summary>` and its report).
- **Cost**: `result.total_cost_usd` equals the sum of `modelUsage` and includes the subagent (`modelUsage` output tokens 1594 against 592 in `result.usage`, which covers the last turn of the parent only). `RunResult.cost_usd` needs no addition.
- **Background**: by default an Agent call runs the subagent in the background (`is_backgrounded: true`). With stdin closed (a single prompt) the process waits for it and prints **two `result` lines** (the first at the end of the parent's first turn, the final one after the subagent's notification started a second turn). **In multi-turn input the subagent outlives its turn's `result`**: the first `result` came at 3 s, the subagent kept running and emitting lines until 29 s, and a new turn started on its own (a second `init`, text, `result` at 34 s). So (c) fails for a multi-turn leader. **`CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1` in the environment keeps subagents in the foreground** even when the call says `run_in_background: true` (`is_backgrounded: false`, one `result`); Mine launches set it. It does not stop `Monitor` (below), which is also a background task.
- Also in the binary and not probed: `CLAUDE_CODE_MAX_SUBAGENT_SPAWN_DEPTH`, `CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS`, `CLAUDE_CODE_MAX_SUBAGENTS_PER_SESSION`.

**6. A user hook that rewrites a command (`updatedInput`).** A user `PreToolUse` command hook (matcher `Bash`) answering `{"hookSpecificOutput": {"hookEventName": "PreToolUse", "updatedInput": {"command": "<other>"}}}` for `git log ...`, next to Briareu's HTTP PreToolUse and PostToolUse hooks, in a bypass worker with the sandbox:

- The **rewritten command ran** (`echo ... > rw.txt` created the file); the stream's `tool_use` block still shows the original command.
- **Briareu's PreToolUse hook was shown the original** (`git log --oneline -1 .`), so a guard that judges only that call is bypassed: the escape of rule 17 exists.
- **The PostToolUse payload's `tool_input.command` is the rewritten command.** Comparing it with the judged one detects the rewrite, as the design says.
- **A deny rule applies to the rewritten command**: rewriting to `git push origin HEAD` with `--disallowedTools=Bash(git push *)` was denied (`Permission to use Bash with command git push origin HEAD has been denied.`); no PostToolUse fired because nothing ran.
- **The PostToolUse request completes before the `user` line with the tool result is printed**: with the endpoint delaying 3 s, the PostToolUse request arrived at t, finished at t + 3.0 s, and the `tool_result` line was printed 0.01 s later.

**7. A user subagent with `isolation: worktree`** (no `EnterWorktree`, write block on; bypass and `acceptEdits`). **It gets a worktree.** The CLI creates a linked worktree and a branch `worktree-agent-<id>` **inside the user's main checkout**, at `<main checkout>/.claude/worktrees/agent-<id>`, and runs the subagent there: `pwd` and `git rev-parse --show-toplevel` were that folder, not the agent's worktree. In bypass with the sandbox, a `Bash` redirect in it succeeded (the folder is the subagent's cwd) and the worktree and its branch were left behind in the user's repository (`git worktree list`, `git branch`, an untracked `.claude/worktrees/`); with no change made the CLI removed the worktree itself. The write block refused the subagent's `Write` there ("outside <the agent's worktree>"), and in `acceptEdits` the `Bash` redirect was denied. The plan's expectation (rule 9: it does not get one) does not hold; see the design changes below.

**8. The tool list.**

- `--tools=default` (2.1.326, this account): `Task`, `Bash`, `CronCreate`, `CronDelete`, `CronList`, `DesignSync`, `Edit`, `EnterWorktree`, `ExitWorktree`, `ListAgents`, `Monitor`, `NotebookEdit`, `PushNotification`, `Read`, `RemoteTrigger`, `ReportFindings`, `ScheduleWakeup`, `SendMessage`, `Skill`, `TaskStop`, `ToolSearch`, `WebFetch`, `WebSearch`, `Workflow`, `Write` (no `Glob` or `Grep`).
- Naming 54 candidate tools in one `--tools` list returned exactly 31 (`Agent` reported as `Task`): the 25 above plus `Glob`, `Grep`, `TaskCreate`, `TaskGet`, `TaskList`, `TaskUpdate`. **Not offered in `-p` even when named**: `WaitForMcpServers`, `ListMcpResourcesTool`, `ReadMcpResourceTool` (not seen with servers that have no resources; a server with resources was not tested), `LSP`, `TodoWrite`, `EnterPlanMode`, `ExitPlanMode`, `EndConversation`, `SendUserFile`, `Artifact`, `SendFeedback`, `ShareOnboardingGuide`, `PowerShell` (Linux), `AskUserQuestion`, `TeamCreate`, `TeamDelete`, and the old names `KillShell`, `BashOutput`, `SlashCommand`, `MultiEdit`, `TaskOutput`. **`--tools` ignores unknown names silently** (no error, no warning), so the lists may name tools of other platforms and tools newer CLIs add. The agent-team tools did not appear with `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1` either.
- Classification by the Design 2 criterion, for the 31 tools present: **Base** `Read`, `Glob`, `Grep`; **`COMMAND_AND_EDIT_TOOLS`** `Bash`, `Edit`, `Write`, `NotebookEdit`, `Monitor`; **`MINE_TOOLS`** `Agent`, `Skill`, `ToolSearch`, `WebFetch`, `WebSearch`, `TaskCreate`, `TaskGet`, `TaskList`, `TaskUpdate`, `PushNotification`, `ReportFindings`, `DesignSync`; **`ORCHESTRATION_TOOLS`** `EnterWorktree`, `ExitWorktree`, `CronCreate`, `CronDelete`, `CronList`, `ScheduleWakeup`, `RemoteTrigger`, `SendMessage`, `ListAgents`, `TaskStop`, `Workflow`. This matches the Design 2 table for every tool present; the absent names stay in the groups as written (the lists tolerate them) and no tool needed another group. `mine_worker_init.jsonl` is the recording of a worker with the whole Design 2 list (including the absent names): the `init` had these tools plus the MCP ones, no error.
- **`Monitor`**: with a `Bash|Monitor` matcher the HTTP PreToolUse and PostToolUse hooks received the call with `tool_name: "Monitor"` and `tool_input` `{command, description, timeout_ms}`; PostToolUse's `tool_response` is `{taskId, timeoutMs, persistent}`. It works with `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1` too, and it is a background task: the single-prompt run printed **two `result` lines** (`task_started`, the notification and a second turn's text come after the first), the second with the cumulative cost.
- **`AskUserQuestion`: neither waits nor answers, it is not offered.** Named in `--tools` it was absent from `init.tools` in single-prompt and in multi-turn input, with and without `--permission-prompts=none`; the model said it was not among its tools. The `init` `capabilities` list has `ask_user_question_unanswered_v1`, so a client that handles control requests may get it; Briareu does not. Branch 2 of Design 2 applies in effect (nothing can hang) and `NEEDS_A_PERSON_TOOLS` stays empty. Fixture `mine_ask_user_question_absent.jsonl`.

**9. User settings against Briareu's** (user file: `permissions.defaultMode: "plan"`, local file: `bypassPermissions`, `sandbox.filesystem.allowWrite: [<extra>]`).

- `--permission-mode` beats both: `init.permissionMode` was the passed `acceptEdits` or `bypassPermissions`.
- The user's `sandbox.filesystem.allowWrite` **adds** to Briareu's `--settings` sandbox in bypass: a write to the extra folder worked and a write outside both failed.
- **A user `sandbox.enabled: true` turns the sandbox on in an `acceptEdits` worker** (a program's write outside the working directory failed `read-only file system`; with the setting off it succeeded). **It also blocks Briareu's HTTP hooks**: the hook request to `127.0.0.1:<port>` got `HTTP 403` from the sandbox's network proxy, the endpoint saw nothing, and with `onFailure: "block"` every `Bash` call was refused (`PreToolUse:Bash hook error: [<url>]: failed; blocking because onFailure is "block"`). Adding `"sandbox": {"network": {"allowedDomains": ["127.0.0.1", "localhost"]}}` to the `--settings` file restored the hook, with the user's sandbox still on. Briareu's own bypass sandbox (no `allowedDomains`) never had this problem. Fail-closed holds, but the worker cannot run commands.

**10. The apply to my folder item 6 checks with the Mine flags** (`--setting-sources=user,project,local`, no `--strict-mcp-config`, `acceptEdits`, Briareu's `--settings` hooks, user settings with `permissions.allow` for `Bash(git push *)`, `Bash(git remote *)` and `Bash(echo *)`, `disableAllHooks: true` and a `PreToolUse` command hook answering `allow`): the command-line deny rule `Bash(git remote *)` refused `git remote -v` despite the user's allow rule and the user hook's `allow`; Briareu's hook `deny` blocked `echo DENYME` and `git push` despite the same; `disableAllHooks: true` lost to `false` in `--settings` (the endpoint got every request); the user's hook `allow` approved `python3 -c ...` that the allowlist would deny (`permission_decision: {decision: "accept", source: "hook"}`). All as on 2026-11-12.

**Design changes the results need** (reported by task 1; the spec is not edited here):

1. **Item 7**: rule 9 is false for `isolation: worktree`: the CLI creates the worktree and branch in the user's main checkout. Options: accept it and say so in the Mine warning and in the agent's events (and the preflight list), or deny it. No setting or environment variable that disables the isolation was found, and a deny rule `Agent(<name>)` needs the agent's name before launch. Tasks 3, 4 and 6 should not assume a subagent stays in the agent's worktree.
2. **Item 5 (c)**: set `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1` in the environment of every Mine agent (Design 3 already allows this). It does not remove the extra `result` lines of `Monitor`: the parser and runner must take the **last** `result` of a run (cost is cumulative), a worker's single-prompt run can print several, and `StreamWatch` must not treat the first as the end.
3. **Item 9**: a Mine worker's settings file needs `sandbox.network.allowedDomains` with the hook endpoint's host, because a user `sandbox.enabled: true` can turn the sandbox on; without it that setting stops every command of the worker.
4. **Item 1**: Design 2 and the plan's preflight say local files load "from the main checkout only when the worktree has no such folder"; for `settings.local.json` they always load (and win on conflict). The folder rule is right for skills, agents and commands, per kind.
5. **Item 8**: `AskUserQuestion` is not offered: `NEEDS_A_PERSON_TOOLS` can stay empty. The recorded terminal set has 31 tools, so the test "every tool of the recorded terminal set is in exactly one group" runs over those 31. The parser must accept `Task` and `Agent` for the Agent call. `PowerShell` need not be filtered by platform (ignored), though filtering stays harmless.
6. **Item 4**: no clash can occur; `config_conflict` tests use the fake agent's `init_override`, not a recording.
7. **MCP permissions** (item 1): Mine loads user servers whose tools are denied unless the user's own settings allow them; the Mine warning and the `loaded` view should not suggest they are usable by default.
8. **Re-verification list** gains: classify the built-in tools a new CLI adds (an explicit `--tools` list is fail-closed), re-check that `--mcp-config` still wins over a same-named user, local or project server, and the `result`-line facts of items 5 and 8.

### Agent configuration: Mine, second round (agent configuration, task 17)

Verified on 2026-11-16 with Claude Code **2.1.326** (Linux, `bwrap` 0.13.1, `socat` 1.8.1.3), haiku for every run, about **USD 0.045** in total over 19 runs (each under USD 0.01; connectors off with `ENABLE_CLAUDEAI_MCP_SERVERS=false`). Same probe environment as task 1 (`scripts/mine-probe.sh setup`, a probe `CLAUDE_CONFIG_DIR` with only a credentials symlink and the probe's own files, throwaway repositories and linked worktrees; `npm install left-pad` ran only inside a throwaway worktree). The hook endpoint was a throwaway local HTTP server on 127.0.0.1 that logged each payload and answered `deny` or nothing; it was stopped at the end. Fixtures are in the list below.

| # | Item | Result |
| --- | --- | --- |
| 1 | `Agent` PreToolUse hook: main agent, inside a subagent, payload, deny before anything is created | Holds. |
| 2 | The same hook in a leader-style launch (`--tools=Read,Glob,Grep,Skill,Agent`, multi-turn input, a settings file with only that hook) | Holds. |
| 3 | Plugin agent `subagent_type` and definition path | Holds, with the name rule below. |
| 4 | A user settings `env` `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=0` against the launch's `=1` | **Does not hold: the settings `env` wins.** The fix exists (below). |
| 5 | Bypass worker with `sandbox.network.allowedDomains: ["127.0.0.1", "localhost"]` | Holds: unlisted hosts pass, the hook works, also with a user `allowedDomains` of its own. |

**1. The `Agent` hook** (matcher `Agent`, HTTP, `onFailure: "block"`, `--settings` file with only that hook, `acceptEdits`, cwd a linked worktree; bypass was not repeated, task 1 item 10 showed a hook `deny` blocks in every mode).

- **Payload** (`PreToolUse`): `session_id`, `transcript_path`, `cwd`, `prompt_id`, `permission_mode`, `effort`, `hook_event_name`, `tool_name: "Agent"` (the stream's `init.tools` says `Task`, and `permission_denials[].tool_name` says `Task`; the hook and its matcher use `Agent`), `tool_use_id` and `tool_input`: `{description, prompt, subagent_type}`. **`isolation` is in `tool_input` only when the call itself carries it** (`"isolation": "worktree"` when the model passed it); an agent *definition* with `isolation: worktree` (`wt-agent`) gave a payload with no `isolation` key, so the definition lookup of the design is needed.
- **Main agent and inside a subagent**: both fire. A call made by a subagent (`spawner` calling `user-agent`, which needs `Agent` in the subagent's `tools:` and works with `spawn_depth` 2) has two more fields, **`agent_id` and `agent_type`** (the calling subagent's id and name); the main agent's call has neither, as for `Bash` (task 1 item 5).
- **`deny`** (`hookSpecificOutput.permissionDecision: "deny"` with a reason): the call fails with the reason in the `tool_result`, no `task_started` line, the model reports the refusal and does not retry. Main checkout checks around each denied call (a user subagent with `isolation: worktree`, a call passing `isolation: "worktree"`, a nested call, and the leader launch): `git worktree list` and `git branch` unchanged (2 and 2), no `.claude/worktrees/` folder. A denial inside a subagent does not stop the subagent: it gets the denial as a tool error and hands back to its parent.
- **Allowed**: with an endpoint answering nothing the calls ran (`task_started` `spawn_depth` 1 and 2).

**2. Leader-style launch.** Multi-turn input (`--input-format=stream-json`, two user messages), `--tools=Read,Glob,Grep,Skill,Agent`, the `--settings` file with only the `Agent` hook: the hook fired for the first turn's call and denied it; the second turn answered normally; `init.tools` was `Task, Glob, Grep, Read, Skill` (plus the probe repository's project server, which a real leader's `--strict-mcp-config` or Mine config decides). Nothing was created.

**3. Plugin agents** (a plugin loaded with `--plugin-dir`; the real plugin sources are user, project, marketplace and synced plugins, all reported by `init.plugins`).

- The `init.agents` entries and the call's `subagent_type` are **`<plugin name>:<agent name>`**, where the plugin name is `plugins[].name` (the manifest's `name`) and the **agent name is the file's frontmatter `name` when it has one, otherwise the file name without `.md`**. A file `agents/file-name.md` with `name: renamed-agent` is `probe-plug:renamed-agent` (not `probe-plug:file-name`); a file `agents/noname.md` without `name` is `probe-plug:noname`. The Agent hook payload carried `subagent_type: "probe-plug:renamed-agent"` and the stream's `task_started.subagent_type` the same.
- The definition is `<plugins[].path>/agents/<file>.md`, with `path` exactly as `init.plugins[].path` reports it (`<path>/agents/file-name.md` here). So the design's lookup (read each `.md` file under `<path>/agents/`, key it by its frontmatter `name`, fall back to the file name without `.md`) matches the CLI. Agents in subfolders of `agents/` were not probed.
- A plugin's `path` is `builtin` for the built-in plugins (`cc-plugin-*@builtin`): they have no folder to read.

**4. `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS`: the settings `env` wins over the launch environment.** The same background `Agent` call (`run_in_background: true`) in a bypass-free `acceptEdits` worker, reading `task_started.is_backgrounded` and counting `result` lines:

| Launch env | Settings | `is_backgrounded` | `result` lines |
| --- | --- | --- | --- |
| `=1` | none | false | 1 |
| `=1` | user `settings.json` `env` `=0` | **true** | 2 |
| `=1` | the main checkout's `settings.local.json` `env` `=0` | **true** | 2 |
| unset | user `env` `=0` | true | 2 |
| unset | user and local `env` `=0`, and `--settings` file `env` `=1` | **false** | 1 |
| `=0` | user and local `env` `=0`, and `--settings` file `env` `=1` | **false** | 1 |

So a user's `env` entry turns the variable off, and the process environment does not prevent it. **An `env` block in the `--settings` file wins over the user, local and project settings and over the process environment** (the flag's settings have the highest precedence). The design change: every Mine launch (worker and leader) sets `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1` in the `--settings` file's `"env"` as well as in `LaunchSpec.env` (the process variable stays harmless). Managed policy settings were not probed.

**5. The sandbox's `allowedDomains` in a bypass worker** (`bypassPermissions`, Briareu's sandbox block of Design 2 with `allowWrite` of the worktree and a short private temp folder, hooks for `Bash` to the probe endpoint, `TMPDIR` the short folder):

- **Control, no `allowedDomains`**: `curl -s -o /dev/null -w '%{http_code}' https://example.com` printed `200`, `npm install left-pad` added the package, the hook endpoint saw every call (3 PreToolUse and 3 PostToolUse).
- **With `"sandbox": {"network": {"allowedDomains": ["127.0.0.1", "localhost"]}}` merged into the block**: the same results (`200`, `added 1 package`, `node_modules/left-pad` present, 6 hook requests). **Unlisted hosts pass: the entry does not narrow a bypass worker's network.** A write to a folder outside `allowWrite` still failed `Read-only file system`, so the sandbox stayed on.
- **With a user `sandbox.network.allowedDomains: ["registry.npmjs.org"]` as well** (user `settings.json`): `example.com` still returned `200`, `npm install left-pad` worked, the hook worked, the outside write failed. The user's list does not remove Briareu's entry or block unlisted hosts.
- Probe notes: a long `TMPDIR` made the sandbox fail with `Failed to create bridge sockets after 5 attempts` (the reason of `prepare_tmp`'s short-root fallback), and `npm` needed a writable cache (`npm_config_cache` inside an `allowWrite` folder), since the probe's `~/.npm` is read-only in the sandbox. Neither is a finding about the entry.

**Design changes the results need** (reported by task 17; the spec is not edited here):

1. **Item 4 (tasks 3 and 4)**: setting `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1` only in `LaunchSpec.env` is not enough. A Mine worker's and the Mine leader's `--settings` file adds `"env": {"CLAUDE_CODE_DISABLE_BACKGROUND_TASKS": "1"}` (the leader's `Agent`-only settings file too); the adapter tests assert it. The re-verification list entry stays, reading "a user or local `env` entry `=0` still loses to the `--settings` `env`".
2. **Item 3 (task 18)**: the plugin lookup keys an agent by `<plugin name>:<frontmatter name, else file name without .md>`; a lookup by file name alone would miss `renamed-agent`.
3. Items 1, 2 and 5 hold as designed; the `isolation` key is absent from the payload for a definition-level setting, so the definition lookup is required (already in Design 4).

**Fixtures** (`crates/briareu-core/tests/fixtures/claude_code/`, sanitized like task 1's; the hook payloads are not in the stream, they are described above): `mine_agent_hook_deny.jsonl` (a user subagent with `isolation: worktree` denied by the hook), `mine_agent_hook_isolation.jsonl` (a call passing `isolation: "worktree"`, denied), `mine_agent_hook_nested_deny.jsonl` (the hook denied only a nested call; `Task` calls with `spawn_depth`), `mine_agent_hook_leader.jsonl` (multi-turn leader launch, the first call denied), `mine_plugin_agent.jsonl` (a plugin agent whose frontmatter name differs from its file; `init.agents` and `plugins`), `mine_bg_env_user_wins.jsonl` (launch `=1`, user `env` `=0`: two `result` lines), `mine_bg_env_settings_wins.jsonl` (user and local `env` `=0` with the `--settings` `env` `=1`: foreground, one `result`), `mine_sandbox_domains_bypass.jsonl` (a bypass worker with the sandbox block plus `allowedDomains`, a user `allowedDomains`, `curl`, `npm install left-pad`, a blocked outside write).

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

Current Claude Code fixtures: `hook_denied.jsonl` (HTTP PreToolUse hook answering `deny` in bypass), `hook_allowed_post.jsonl` (hook answering `allow`, then PostToolUse, in `acceptEdits`), `write_block_bypass.jsonl` (`Write` outside and inside the worktree with the write block in bypass), all recorded 2026-11-12 with 2.1.323; `bash_tool.jsonl` (shell command), `write_edit.jsonl` (file tools), `model_error.jsonl` (failed run), `with_user_hooks.jsonl` (recorded without isolation flags, so it has hook lines), `permission_denied.jsonl` (allowlist `Bash(node -e:*)`: `node -e` runs, `python3 -c` is denied), `allowlist_two_rules.jsonl` (rules `Bash(node -e *)` and `Bash(npm test *)`: both run, `perl -e` is denied), `not_logged_in.jsonl` (empty `CLAUDE_CONFIG_DIR`), `standalone_sleep_blocked.jsonl` (Claude Code 2.1.325, recorded 2026-11-16: a complete real run of a blocked standalone `sleep 30` followed by a successful end). Phase 2a, recorded on 2026-11-08 with a probe MCP server that offered `get_status`, `propose_plan` and `ask_leader` to every caller (Briareu's own server gives workers only `ask_leader`), and re-recorded on 2026-11-09 with `scripts/mcp-probe.py` when the server was renamed `briareu`: `leader_multi_turn.jsonl` (leader flags with `--input-format=stream-json`: reads files, calls `get_status` and `propose_plan`, then a second turn after a `plan_approved` message; two `init` and two `result` lines), `leader_resumed_stream.jsonl` (the same session resumed with `--resume` and stream-json input: one turn calling `get_status`), `worker_ask_progress.jsonl` (worker flags plus the MCP server: `ask_leader` blocked 70 s with progress, two `tool_progress` lines, then edits).

Re-recording on 2026-11-09 (rename to Briareu, Claude Code 2.1.319, haiku, about $0.005 in total): every contract fact of phase 2a step 1 held. `initialize` asked for protocol `2025-11-25` with the capabilities `elicitation` and `roots`, `Host: 127.0.0.1:<port>` and `User-Agent: claude-code/2.1.319 (sdk-cli)`; each `tools/call` carried `_meta.progressToken` and `_meta["claudecode/toolUseId"]`; the leader's `init` listed only `Glob`, `Grep`, `Read` and the `mcp__briareu__*` tools; `modelUsage` was cumulative across turns (output tokens 670, then 719) and across `--resume` (951), while `result.usage` covered one turn (49 in the second); a 70 s `ask_leader` with progress every 15 s gave two `tool_progress` lines. Only the recorded numbers changed, and the tests took them.

End to end with the real CLI, leader mode (2026-11-08, phase 2a step 14): `briareu lead` with haiku as leader and workers ran the spec's whole headless scenario (plan, rejection, dependencies, a message to the leader, worker questions forwarded to the user, a check, request changes, approval, cleanup, merge, Ctrl-C and resume) for about $0.31. Without `--model` a worker uses the CLI's default model (opus at the time), so Briareu always passes the subtask's or the orchestration's model. Details in the phase 2a spec's step 14 addendum.

End to end with the real CLI (2026-11-07, phase 1 step 10): `briareu run` with three haiku workers at concurrency 2 (a `Write` tool write, a shell redirect, an allowed and a denied command) succeeded in under 9 seconds for $0.0031; the shell-written file appeared in the changed files, the denial was recorded live and in the result, the user's repository stayed untouched, Ctrl-C interrupted a running worker (exit 130, `interrupted` after the restart, no process left), and a missing CLI failed with `cli_not_found`.
