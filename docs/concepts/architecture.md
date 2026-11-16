# Architecture

How Briareu fits together. What exists today is marked **built**; the rest is the target design, refined by each phase's spec.

## Shape

```
+--------------------------------------------------------------+
| Desktop app (one process)                                    |
|                                                              |
|  React UI (src/)  <-- Tauri channel / commands -->  Tauri    |
|   board, worker panel, activity, plan and           shell    |
|   final review, apply, graph [built]          (src-tauri/)   |
|   timeline                                           |       |
|                           briareu-core (crates/)     v       |
|   +------------------------------------------------------+   |
|   | api: commands + resumable event stream       [built] |   |
|   | orchestrator: orchestrations, tasks, queue   [built] |   |
|   |   leader conductor: plans, inbox, checks     [built] |   |
|   | runner: spawns agents, reads stdout/stderr   [built] |   |
|   | adapters: launch spec + line parser per CLI  [built] |   |
|   | event log: raw lines + log entries (SQLite)  [built] |   |
|   | git: worktrees, changed files, plumbing      [built] |   |
|   | apply: your folder, undo, code diffs         [built] |   |
|   | first_commit: first commit of a folder       [built] |   |
|   | mcp: leader and worker tools (HTTP)          [built] |   |
|   | budgets                                              |   |
|   +------------------------------------------------------+   |
+-----------|-------------------------------|------------------+
            | spawn, stdin brief            | spawn, stream-json stdin
            v                               v
   worker CLIs in worktrees           leader CLI (Claude Code)
   claude -p ..., codex exec ...            |
            |  MCP over 127.0.0.1 (ask_leader; leader tools) back to the core
```

The orchestrator is the only place where state changes. The UI (through Tauri commands) and the leader (through MCP tools) are both clients of it, so every action is recorded and shows up in every view.

## Crates

- **`briareu-core`** (**built**: events, adapter trait, Claude Code adapter, store, git, runner, orchestrator, price table and the public API `briareu_core::api` in phase 1; the leader conductor in `orchestrator/leader/` and the MCP server in `mcp/` in phase 2a; apply to my folder: `apply/`, `diff/`, `git_guard.rs` and `first_commit/`). No Tauri dependency, so it builds and tests anywhere, including CI runners without WebKit. Only `api`, `adapter` and `event` are public; everything else is crate-private.
- **`briareu-cli`** (**built**: `briareu run`, `lead`, `resume`, `apply`, `undo`, `first-commit`, `list`, `show`, `log`, `replay`). Headless entry point on the same API and data directory as the app; also how the core gets end-to-end tests.
- **`briareu-fake-agent`** (**built**, tests only, never shipped). Stands in for an agent CLI: replays recorded streams with delays, hangs, exits with a code, writes files and commits, prints long or invalid lines, and plays scripted multi-turn sessions with an MCP client and `--resume`. It also plays the guard hooks: a `bash` step runs a real command through the PreToolUse and PostToolUse (or PostToolUseFailure) HTTP hooks named in `--settings`, and a replayed Bash call does the same.
- **`src-tauri`** (**built**). Window setup, eight Tauri commands (`api_call`, `api_subscribe`, `api_unsubscribe`, `pick_directory`, `notify_user` for system notifications, `set_window_theme` for the window frame, `open_worktree` and `open_repository_folder`, below), the quit confirmation (it counts a running leader), and a clean shutdown on quit and on SIGTERM, SIGINT and SIGHUP.

## Event log

The log is the product: every view, total and replay is computed from it.

1. The runner reads each worker's stdout line by line and stores the **raw line** first, with a per-worker sequence number.
2. The worker's adapter parser turns the line into zero or more **canonical events** (`AgentEvent`, see `crates/briareu-core/src/event.rs`). Each event references the raw line it came from.
3. A line that fails to parse is stored as a parse error with the raw line. It never stops the run. Since raw lines are kept, a run can be re-parsed after the adapter is fixed.
4. The runner adds lifecycle records that adapters cannot see: spawned (pid), stderr output, exit code, cancellation.
5. Entries go to the UI through one subscription that catches up from a cursor, then follows live; the writer commits in batches (about every 16 ms) and the store applies updates once per frame, which keeps up with 8 parallel streams.

Canonical event kinds (**built**): `session_started`, `message`, `tool_call`, `command`, `tool_result`, `file_changed`, `usage`, `permission_denied`, `error`, `completed`. `completed` carries the run's `permission_denials` (tool, summary, input). Three rules matter for consumers:

- **`usage` is a live estimate.** Claude Code repeats and grows the usage of one model call across lines, so consumers keep the latest `usage` per `message_id`. The authoritative totals and cost are in `completed`.
- **`permission_denied` is the live signal, `completed.permission_denials` the record.** Both describe the same denials; count them from one or the other, never both.
- **`file_changed` is a hint.** A shell command can write files without any structured trace (verified: `printf ... > hello.txt` produced no file event). The worktree's git status is the source of truth for what changed.

Each canonical event and each runner record is stored as one log entry (**built**, `crates/briareu-core/src/log.rs`):

```rust
struct LogEntry {
    id: u64,                   // global cursor: commit order, never reused
    orchestration_id: OrchestrationId,
    worker_id: WorkerId,
    seq: u64,                  // per worker, 1-based, gapless
    ts: u64,                   // Unix milliseconds
    raw_line_seq: Option<u64>, // the raw stdout line it came from, if any
    body: EntryBody,           // Agent { event } | Runner { record } | Orchestrator { record }
}
```

Runner records cover what adapters cannot see: `state_changed`, `spawned`, `stderr`, `parse_error`, `cancel_requested`, `exited`, `changed_files`, `changed_files_error`, `orphan_terminated`, `orphan_unverified`, `internal_error`. Orchestrator records (phase 2a) cover the conductor's side, in the leader row's log for orchestration-level ones and in the worker's log for subtask-level ones: stage changes, what the leader was told, plans (proposed, refused, edited, approved, rejected), questions, messages, accepted results and merge conflicts, checks, the summary and the review decision, clean-up and, for orchestrations made before apply existed, the merge into the user's branch (`OrchestratorRecord` in `crates/briareu-core/src/log.rs`). Apply to my folder adds `applied`, `apply_rolled_back`, `undone`, `git_command_refused`, `git_remote_command`, `guard_bypassed`, `repository_changed` and `repository_unchecked`; an apply's records go to the leader row's log (leader mode) or to the applied worker's log (manual mode), and the guard's to the log of the worker that ran. The runner's `changed_files` record also carries the worker's `result_commit` and `uncommitted` flag. Every change to a row the UI shows (orchestration, worker) is written together with a log entry, so following the log from a cursor is enough to stay current. Entries larger than 16 KiB reach the UI cut, with `truncated` set; `get_log_entry` and `get_raw_line` return the full content.

## Storage

SQLite through `rusqlite` with the bundled SQLite (decided 2026-11-07), so every platform runs the same SQLite version (**built**).

- **Tables:** `orchestrations`, `tasks`, `workers`, `raw_lines` (exact bytes, stored before parsing) and `events` (the log entries), plus for leader orchestrations (migration 0002) `plan_versions`, `questions`, `leader_inbox`, `checks` and `review_summaries`. Apply to my folder adds `applies` and `notices` (0004, rebuilt by 0005 to add the repository notice kinds), `orchestrations.allow_git_remotes` (0004), `workers.result_commit` and `workers.result_uncommitted` (0006) and `first_commits` (0007). Schema in `crates/briareu-core/src/store/migrations/`, currently version 7.
- **One writer.** A dedicated thread owns the only write connection. The runner and orchestrator send it records over a channel; it commits them in batched transactions (about every 16 ms), which keeps up with 8 streams without one transaction per line.
- **Many readers.** Views and replay read through separate connections; WAL mode lets them read while the writer commits.
- **Migrations** with `rusqlite_migration`, embedded in the binary and applied at startup, after a backup of the database (`briareu.sqlite3.bak-v<old version>`). Migrations 0004 to 0007 have no down migration: the way back is to restore the backup and install the previous build.
- **Notes outside the log.** `applies` and `notices` follow the log rule (every change comes with a log entry and sets `last_event_id`). `first_commits` does not, on purpose: a note belongs to no orchestration or worker until the first orchestration on its folder claims it, and no client subscribes to it. It is written with no entry, no broadcast and `ON CONFLICT (folder, commit_id) DO NOTHING`, so recovery can note a commit twice safely. The writer's `CreateOrchestrationClaiming` message (manual creation) and `RowChange::ClaimFirstCommit` (leader creation) set the claim in the same transaction as the orchestration, and a claim that matches no unclaimed row is not an error.
- **One process per data directory**, enforced with a lock file; a second app or CLI on the same directory gets a clear "in use" error.
- **Recovery at startup:** workers left `starting` or `running` by a crash become `interrupted`; on Linux a leftover process whose working directory is the worker's worktree is stopped.

## Bridge to the UI

- Every Rust type that crosses the Tauri bridge derives `ts_rs::TS`, and `ts-rs` writes the matching TypeScript into `src/bindings/`. Those files are committed and never edited by hand; CI regenerates them and fails on any difference.
- `u64` fields become `number`: JSON carries them as numbers, while `ts-rs` would otherwise declare `bigint`. Set once for every type with `TS_RS_LARGE_INT = "number"` in `.cargo/config.toml`, next to `TS_RS_EXPORT_DIR = "src/bindings"` (**built**).
- `src/lib/bridge.ts` is the only frontend module that imports `@tauri-apps/*` (enforced by ESLint): it implements the `Transport` interface of `src/lib/transport.ts` with `invoke` and a Tauri `Channel`, typed with the generated types. Everything else talks to the app store (`src/lib/appStore.ts`), which receives the transport by injection, so tests use a fake one and the phase 2.5 web UI can use a WebSocket one (**built**).
- The API has 30 methods and one subscription that catches up from a cursor and then follows live (**built**). Phase 1: `app_info`, `preflight_repository`, `create_orchestration`, `list_orchestrations`, `get_orchestration`, `get_worker_log`, `get_log_entry`, `get_raw_lines`, `get_raw_line`, `cancel_worker`. Phase 2a: `create_leader_orchestration`, `get_plan_version`, `approve_plan`, `reject_plan`, `answer_question`, `send_leader_message`, `approve_result`, `request_changes`, `restart_leader`, `cancel_orchestration`. Apply to my folder: `preview_apply`, `apply`, `undo_apply`, `dismiss_notice`, `get_apply_diff`, `get_change_diff`, `preview_first_commit`, `get_first_commit_entries`, `cancel_first_commit_preview`, `make_first_commit` (`ApiRequest` in `crates/briareu-core/src/api/dispatch.rs`). `get_merge_status` and `merge_into_base` were removed: Briareu no longer merges into the user's branch.
- Two Tauri commands open the system file manager, and the frontend never supplies a path. `open_worktree(orchestration_id, worker_id?)` takes the path from the core's `get_orchestration`, canonicalizes it and opens it only when it is a directory strictly inside the data directory. `open_repository_folder(orchestration_id)` opens the `repo_path` the core recorded, which must still be an existing directory (it is outside the data directory by design). Both fail as `{code, message}` with `not_found` (unknown, nothing recorded, or outside the data directory), `missing` (gone) or `open_failed`, and both go through `tauri-plugin-opener` from Rust: the capability grants only `allow-open-worktree` and `allow-open-repository-folder`, no `opener:*`, so the frontend cannot call the plugin itself. In the frontend they are `Transport.openWorktree` and `Transport.openRepositoryFolder` (`OpenFolderResult`, never thrown), used through the store.

## Workers

- One worker = one subtask run = one CLI process in its own git worktree, on a branch created from the orchestration's base commit. A worker never touches the user's branch or working tree: only an apply the user confirms writes in their folder (below), and only the first commit of a plain folder writes a commit.
- The adapter builds the launch (`LaunchSpec`: program, args, working directory, stdin). The brief goes on stdin.
- Claude Code workers are isolated from the user's global configuration: `--setting-sources project`, `--strict-mcp-config`, `--tools Read,Edit,Write,Glob,Grep,Bash`, an explicit `--permission-mode`, and `--permission-prompts none` (anything that would prompt is denied and listed in the result). Rationale and verification: `agent-cli-contracts.md`. Since apply to my folder, workers also run under a git guard, a sandbox and a repository check ("Guard, sandbox and the repository check", below).
- Commands beyond edits come from the orchestration's allowlist, passed as `--allowedTools` rules (phase 1). Live approval from the UI through `--permission-prompt-tool` could use the MCP server built in phase 2a; it is a roadmap item, Ask in Briareu (`TASKS.md`), with no plan yet.
- Cancellation is generic (terminate the process group, then kill it after a grace period), so adapters do not implement it. Quitting the app, Ctrl-C in the CLI and SIGTERM to either stop every worker the same way; they end `interrupted` (**built**).
- What changed is computed from git after the worker ends (the worktree's status against the base commit), not from the agent's file events (**built**).

## Leader (phase 2a)

Product rules: `docs/features/phase-2a-leader/plan.md`; design: `docs/features/phase-2a-leader/spec.md`. **Built** in the core, the CLI and the desktop app.

- **Conductor.** `orchestrator/leader/` runs a leader orchestration: it starts the leader as one long Claude Code session (`--input-format=stream-json`, only the read-only `Read`, `Glob` and `Grep` built-in tools plus `--allowedTools=mcp__briareu`), writes everything the leader must know to its stdin as notices from an inbox (worker finished, plan approved, user message, ...), and dispatches the approved subtasks itself: a subtask starts once its dependencies are accepted into the orchestration branch. The leader never spawns processes.
- **Orchestration branch.** `briareu/<goal slug>-<short id>`, checked out in `<data>/worktrees/<short id>/_orchestration`. Workers branch from it; an accepted result is merged into it; the leader's checks run there. Approving the final result removes the worker and orchestration worktrees and keeps the branch. Briareu never merges it into the user's branch: the user applies the work to their folder (below) or merges the branch themselves.
- **MCP server.** `mcp/` is a Streamable HTTP endpoint (`rmcp` on `axum`) inside the core, bound to 127.0.0.1 on an OS-chosen port, serving the server `briareu` at `/mcp`. Each agent run gets its own bearer token, passed through a generated `--mcp-config` file; any `Origin` header is refused. Tools are per role:

| Role | Tool | Effect |
| --- | --- | --- |
| Leader | `get_status` | Phase, plan (each subtask's title, provider, model, dependencies and state; briefs on request), open questions, running checks, branch and concurrency |
| Leader | `propose_plan` | The full plan or a replan (subtasks, briefs, dependencies) for the user's approval; the decision arrives later as a notice |
| Leader | `ask_user` | A question to the user; the answer arrives later as a notice |
| Leader | `answer_worker` | Answers a worker's question |
| Leader | `read_result` | A finished worker's final message, changed files and diff stats, or one file's diff |
| Leader | `accept_result` | Merges a succeeded worker's branch into the orchestration branch |
| Leader | `cancel_worker` | Cancels a running worker, with the reason |
| Leader | `run_checks` | Runs allowlisted commands in the orchestration worktree; results arrive later as a notice |
| Leader | `submit_summary` | The final summary for the user's review: what each subtask did, the checks, known issues, a verdict (`ready`, `ready_with_issues`, `not_ready`) and a recommendation; Briareu adds the files changed on the branch with their line counts |
| Worker | `ask_leader` | A question to the leader; the call blocks until the answer, kept alive with progress notifications |

The same server can later answer worker permission prompts through `--permission-prompt-tool` (roadmap item Ask in Briareu, `TASKS.md`), and offer context providers' tools (`context-providers.md`).

## Applying results to your folder

Product rules: `docs/features/apply-to-my-folder/plan.md`; design: `docs/features/apply-to-my-folder/spec.md`. **Built** in the core, the CLI and the desktop app. Briareu does not merge into the user's branch. The user applies finished work to their own folder as uncommitted changes, previews it first and can undo it. An apply never commits; the only commit Briareu makes on a user's branch is the first commit of a plain folder (below).

- **Engine (`apply/`).** Crate-private and store-free: `Engine::prepare` (no writes), `stage`, `write`, `undo`, `recover_applying`, `recover_undoing`. Modules: `plan` (what to do per path), `paths` (unsafe paths, symlinks), `checks` (the folder's state), `source` (reads of the agent side), `merge` (`git merge-file`, deterministic conflict markers), `preview_files` (the file versions a preview diff shows), `snapshot` and `write`. Its tests are lib unit tests under `src/apply/tests/`, on real repositories with the machine's git, because the engine is crate-private.
- **What is applied.** A `Target` is the user's folder, a base and the agent side (a commit tip or a worker's worktree). The base is the last applied `to_commit`, else the orchestration's base commit (a manual worker's own `base_commit`). Each path is compared three ways (base, agent, your folder): paths you did not touch are written, paths you also changed are combined when git merges them cleanly, and the rest are conflicts (both changed the same lines, mode, binary, a symlink in the path, a directory where a file goes, a submodule, ...). Renames are paired with `-M`. Conflicts get conflict markers only when the user confirms them; otherwise nothing is written for them.
- **Preview token.** SHA-256 of the base, the agent side's identity, the folder's HEAD, the paths both sides changed, and per agent path your version's hash and the verdict, plus `merge.conflictStyle` and the marker label. Unrelated edits of yours do not invalidate a preview. A stale token answers `changed` with the fresh preview and writes nothing.
- **Writing.** Every target is re-checked right before its temp file and again right before the rename. Deletions go first, then writes, each sorted by path; existing permission bits are kept (only the exec bit changes). A failure inside the call rolls back the completed paths; after a crash, recovery restores every path that still holds its "after" content and lists the rest as `left`.
- **Snapshot.** `<data dir>/applies/<apply id>/` holds `manifest.json`, `before/<n>` (what the folder had), `after/<n>` (what Briareu wrote) and `undo-progress.log` (append-only, so a rerun after a crash reports what the first run restored). Only the latest apply keeps its snapshot: the previous one is marked `snapshot_pruned` in the same change set as the new `applied` row, and its files are deleted after the commit.
- **Undo.** Allowed only for the latest apply while it is `applied` (a later apply, even an undone one, blocks it with `not_last_apply`). A file changed or removed after the apply is left as it is and listed. An undo that fails midway stays `undoing` and is finished at the next start.
- **Orchestrator (`orchestrator/apply.rs`, `orchestrator/diff.rs`).** `preview_apply` waits for the repository lock; `apply` and `undo_apply` use `try_lock` and answer `apply_in_progress` when it is held (an accept merge included). The lock is pinned (`pinned_repo_lock`): once an apply used a repository's mutex it is never pruned, so another orchestration ending cannot drop a held mutex. A unique index (`one_apply_in_flight`) allows one `applying` or `undoing` row per orchestration. The row is inserted between `stage` and `write` and patched after; recovery at startup (`recover_applies`, after worker recovery and before the clean-ups resume) rolls back `applying` rows (reason `interrupted`) and finishes `undoing` ones. Pending work in leader mode is the accepted subtasks not yet applied (subtasks a replan removed do not count); in manual mode, the succeeded workers not yet applied.
- **Conflict markers are explicit.** `apply` takes `conflict_markers: MarkersConfirmation | null` (`with_markers` and `keep_yours` counts). Without it, a preview with conflicts answers `conflicts` and writes nothing. With it, the counts must equal the preview's two groups, else `invalid_input`; a confirmation for a preview without conflicts applies clean. The row's `mode` is `conflict_markers` only when a confirmation was needed, and `conflicts_confirmed_at` is the time the request was received. The label in the markers is `Briareu <orchestration short id>` (leader) or `Briareu <short id> <task slug>` (manual). To flag the marker lines in a diff, the orchestrator reruns the merge with a longer marker (size 31) so they cannot be confused with file content.
- **Preview cache.** The orchestrator keeps each preview's file versions in memory (256 MiB, 30 minutes idle, least recently used evicted) so the diff methods answer without recomputing; an apply that reaches the write step drops it. A preview over the cap keeps its first files in list order and answers `too_large` for the rest. A dropped or expired entry is `preview_expired`.
- **Diffs (`diff/`, `api/diff.rs`).** `diff::compute` builds a `CodeDiff` per file with a patience diff (the `similar` crate, pinned): hunks with context, a whole-file view up to 20,000 lines (`WHOLE_FILE_MAX_LINES`), a limit of 5,000 changed lines and 1 MiB per version (`TooLarge`, with a folder reference so the viewer can point at the file), and bodies for binary, symlink, submodule, line-ending-only and mode-only changes. `get_apply_diff` serves one file of the preview on screen, by token and path; a conflict returns its three views (yours, the agents', with markers) and `whole_file` names the one view to return whole. `get_change_diff` serves a worker's result or the orchestration branch of a review summary. Neither takes the repository lock or writes anything. A worker's result is read from `result_commit`, then the leftover commit, the accepted commit's second parent (accepted attempt only) and the branch tip, the first that still exists; none recorded is `no_recorded_commit`, none present `commit_missing`, and a manual worker's uncommitted file whose worktree is gone `uncommitted_gone`.
- **Renames in the worker lists.** `changed_files`, `changed_files_between`, `numstat` and `file_diff` pass `-M`; a rename carries `old_path`, a copy is read as an added file, and git's rename-limit fallback degrades to added plus deleted. A worker's end also records `result_commit` and `result_uncommitted` (a manual worker's worktree held changes beyond its commit).
- **API.** `preview_apply`, `apply`, `undo_apply`, `dismiss_notice`. `ApplyOutcome` is tagged by `outcome` (`applied`, `changed`, `conflicts`). `OrchestrationSummary` gains `apply` (`ApplyStatus`: the `last` apply in any state, `pending_subtasks` or `pending_results`, `undoable_apply_id`), `allow_git_remotes`, `orchestration_worktree` (absent once cleaned up) and `first_commit`; `WorkerView` gains `applied_by` and `worktree_exists`; `NeedsUser.notices` counts open notices of every kind, also after completion; `OrchestrationDetail` and `LogBatch` carry `applies` and `notices` in both modes. When any apply of an orchestration changes, the subscription sends all of its applies (an older apply's `undoable` depends on the newest), and a changed orchestration row resends all its worker views (`worktree_exists`). New error codes: `apply_blocked` (details carry the `ApplyBlocker`: `repo_missing`, `not_a_repository`, `bare_repository`, `operation_in_progress`, `nothing_to_apply`, `apply_in_progress`, `not_applicable`, `result_unavailable`, `unsafe_path`, `not_last_apply`, `already_undone`), `apply_failed` (details carry the rolled-back `ApplyView`), `git_timeout` and `preview_expired`.
- **Text of a diff in the CLI (`diff_text.rs`).** One column, no color, the sign as the only signal: two line-number columns (old, new), then ` ` for context, `+` added, `-` removed, and `+!` or `-!` for the lines of a conflict view that are conflict markers (a legend line says so). A hunk header reads `@@ 40-52 -> 40-61 @@` (a single line prints one number, an empty side `-`). A file that is too large to show names the folders to open it in; every path, line and label goes through `terminal_safe`.
- **Frontend.** `components/apply/` is the apply dialog (preview, conflicts, markers confirmation, applying, error), the header's folder line (`ApplyBar`) and the undo result. `ApplyActionsProvider` mounts the dialog once per orchestration page and owns undo and its toasts, so a dialog or a toast outlives the screen that opened it; screens call `useApplyActions().openApply(workerId?)` and `.undo(applyId)`. `components/diff/` is the viewer (`DiffPane` over `DiffFileList` and `DiffViewer`, `ChangesDialog`, `useFileDiff`, `useOpenFolder`); `useViewerFocus` keeps the keyboard rules shared by the viewer and the apply dialog. The store's `previewApply`, `apply`, `undoApply`, `dismissNotice`, `getApplyDiff` and `getChangeDiff` return what the core sends: previews, outcomes and diffs are never kept in the state, and only the rows of an applied outcome, an undo or a dismissal are merged into it.

## Guard, sandbox and the repository check

Workers must not change the user's repository outside their own branch, and Briareu must notice when something does. The verified behavior of the Claude Code side is in `agent-cli-contracts.md` ("Guard hooks, deny rules, write block and sandbox" and "Real-run check of apply to my folder"); this is how the core uses it.

- **Hooks.** Every worker (not the leader) gets a settings file, `<data dir>/run/<worker id>-<attempt>.settings.json` (mode 0600, deleted when the run ends and swept at startup), with HTTP hooks for PreToolUse, PostToolUse and PostToolUseFailure on the MCP server: `POST /hooks/pre-tool-use` and `POST /hooks/post-tool-use`, behind the same bearer token and `Origin` rule. The endpoint only ever answers `deny` or an empty 200 (never `allow`), and fails closed for an unknown run or a classification failure. `orchestrator/guard.rs` registers each running worker and classifies its Bash commands with `git_guard.rs`.
- **Classifier (`git_guard.rs`).** Reads Bash text (a shell lexer, wrappers, `sh -c`, `cd` tracking, `-C`, `--git-dir`, `GIT_DIR`, aliases, heredocs) and returns a `GitReach` (`remote`, `other_repository`, `other_branch`, `shared_state`) or nothing. Text it cannot parse but that names git fails closed; relative or unresolvable paths count as outside the worktree; `cd` and `-C` targets are resolved component by component against the real worktree, following symlinks. `classify` applies the orchestration's `allow_git_remotes` itself, so a remote command is allowed (and recorded as a notice) only under the opt-in. The leader's `run_checks` goes through the same classifier and refuses a missing or relative worktree.
- **Observation.** A Bash result that the hook never saw (or had refused) and that is not a denial stops the worker as `guard_bypassed`. One exemption: a call the CLI itself rejected before running (a standalone `sleep N`) never reaches a hook, so the adapter's `StreamParser::pre_execution_blocks()` names its call id and the runner skips `guard_bypassed` for it. The Claude Code parser flags only an `is_error` result whose content is exactly one `<tool_use_error>Blocked: ...</tool_use_error>` envelope and whose line-level `tool_use_result` is `"Error: "` plus the same body; anything else unseen still stops the worker (see the contracts file).
- **Deny rules and sandbox.** Every worker also gets deny rules for the git commands the guard refuses (remote commands only without the opt-in; `update-ref`, `worktree` and `symbolic-ref` always). A worker that skips permission prompts (`bypass_permissions`) additionally runs in Claude Code's sandbox, with `failIfUnavailable: true` and `allowUnsandboxedCommands: false`; the other permission modes get the hooks and the write block but no sandbox. The sandbox does not shield the whole repository: part of the common `.git` stays writable, so a deny list of the paths that exist at launch (HEAD, `packed-refs`, tags, other worktrees, branches outside `briareu/`) narrows it, and the repository check below is required, not optional. Linux needs `bwrap` and `socat` on `PATH` (`orchestrator/sandbox.rs`; `app_info.tools.sandbox` tells the UI); creating an orchestration with `bypass_permissions` while the sandbox is unavailable is refused as `bypass_unavailable`.
- **Temporary directory.** A worker's `TMPDIR`, `TMP` and `TEMP` point at `<temp root>/<orchestration short id>/<worker short id>`, where the temp root is `BRIAREU_TMP_ROOT` (CLI and desktop app), else `~/.config/briareu/tmp`, else `<data dir>/tmp`. The sandbox opens unix sockets under it, and a path of 76 bytes or more breaks every Bash call, so the path is limited (75 bytes on Linux, 71 on macOS), the runner falls back to a short root, and a sandboxed worker that cannot get one ends `sandbox_unavailable`. Each folder is removed when its worker ends; `.owner` marks them for the startup sweep.
- **Self-stops and version floor.** A worker ends `cli_too_old` when `session_started` reports Claude Code older than 2.1.314 (workers only; a missing or unparsable version does not stop it), `sandbox_unavailable` when the sandbox cannot start, and `guard_bypassed` as above.
- **Repository check (`orchestrator/repo_check.rs`).** Right before it spawns the agent, the runner snapshots the repository's refs and HEAD to `<data dir>/run/<worker id>-<attempt>.refs.json`; right after the run it compares. Refs under `briareu/<short id>/**`, the branches the store records and (only with remotes allowed) `refs/remotes/**` may change; anything else, or a moved user HEAD, becomes a `repository_changed` record and a notice in Needs you ("main moved af576d4 -> 7469d75"). A worker that spawned but left no snapshot gets a `repository_unchecked` notice, and a remote command that ran under the opt-in a `git_remote_command` notice. Notices stay until dismissed and go to the checked worker's log.

## First commit of a plain folder

Product rules: the plan addendum "start from a plain folder"; design: Design 17 of the spec. **Built** in the core, the CLI and the desktop app. A folder that is not a git repository, or has no commits, cannot start an orchestration (workers branch from a commit). Instead of only refusing, Briareu offers to make the first commit, on the user's explicit action, and it is the only commit Briareu ever makes on a user's branch. `git.rs` enforces that with a test (`commits_and_ref_moves_are_confined_to_the_allowlist`): the git subcommands that create a commit or move a ref may appear in non-test source only in a short list of named functions, and a new one fails the test until the list is changed in review.

- **Engine (`first_commit/`).** Crate-private, with no store and no lock. `guard.rs` decides when the commit is offered (`check`): not for a folder inside another repository that has no commits (the field names that repository's top folder), a bare repository, a folder that already has a commit, or a protected folder (the user's home folder and every folder above it, the filesystem root, a drive root, and any mount point, found by comparing `st_dev` with the parent's; Windows volume mount points are not detected, because that needs `unsafe`, which the workspace forbids). `stage.rs` computes the preview, `entries.rs` the file tree the dialog and the CLI read lazily, `flags.rs` the warnings (likely secrets, build or dependency output, files over 50 MiB, a commit over 1 GiB; at most 1,000 on the wire), `identity.rs` the name and email checks and defaults, `commit.rs` the commit and its recovery, `journal.rs` the journal.
- **Preview.** It never writes in the folder or its `.git`. For a plain folder it runs `git init -q scratch` in a throwaway attempt folder (`<data dir>/first-commit/<attempt id>/`, mode 0700) and stages with `GIT_DIR` there and `GIT_WORK_TREE` on the folder. For a repository with no commits it uses a scratch index and object directory with the repository's objects as an alternate, and sends git-lfs's storage to the scratch place (`StageEnv.config`, git 2.31 or later); any other clean filter is the user's own program and runs as it would for their `git add`. What git's own staging adds is the truth: `.gitignore`, `info/exclude` and the global excludes file apply. A nested repository (a `.git` inside) is left out and listed in `nested_repositories`; it stays untracked after the commit, so a following `run` warns about a dirty tree. `top_gitignore` says whether a `.gitignore` exists at the top level, read from the file system. The token hashes the folder, the action, the branch, the entries, the nested repositories and the ignore sources.
- **Commit (`FirstCommitEngine::commit`).** Thirteen steps, numbered in the code. 1 checks the identity; 2 checks the folder again; 3 previews again and, when the token differs, does nothing (not even `git init`) and returns `Changed` with the fresh preview; 4 requires `files_checked` when anything is flagged; 5 writes the journal; 6 runs `git init` for a plain folder; 7 builds a private index; 8 writes the tree and records it in the journal; 9 runs `git commit` (the user's hooks and signing apply: no `--no-verify`, `GIT_EDITOR=:`, its own process group, output capped at 64 KiB, the user's locale); 10 verifies that the commit has no parent and the previewed tree (a hook that changed the staged files gets Briareu's commit removed; a commit error with a commit present is `AlreadyHasCommit` unless the commit is Briareu's own, which is completed or removed; rollbacks use `update-ref` with the old value, on the full `HEAD` ref read before the commit); 11 installs the private index as the folder's, so `git status` is clean; 12 is the caller's note; 13 deletes the attempt folder. The identity reaches git only through the commit's environment (`GIT_AUTHOR_*`, `GIT_COMMITTER_*`), never a config file, the journal or a log. A `.git` made by `git init` stays after a failure (it holds no history), so the next attempt does not run `git init` again.
- **Journal and recovery.** `journal.json` (state `started`, `initialized` or `committing`; the tree, the folder's index hash before, the file count; never the identity) is written atomically and synced before the step it names. At startup `recover` completes a commit that a crash left whole (the journal reached `committing`, and the folder's commit has no parent and the journaled tree), writes its note, and leaves anything else alone. Tests inject crashes at four fault points (`Init`, `Staging`, `Commit`, `Index`).
- **Orchestrator (`orchestrator/first_commit.rs`).** Four operations under the folder's pinned repository lock (`pinned_repo_lock` on the canonical folder). Previews are cached by folder (30 minutes idle, at most 8 folders) and an in-flight preview is cancellable per folder; `make_first_commit` cancels the folder's in-flight preview before it waits for the lock. A `changed` outcome caches the fresh preview; `committed` and `already_has_commit` drop it. A commit that was made is never turned into an error: a failed note write is logged and the answer is still `committed`. `Timing.first_commit_timeout` (10 minutes) bounds the commit and its hooks; every other git call uses `git_timeout`. The two repository refusals (`repo_not_git`, `repo_no_commits`) carry the offer, filled by `preflight_repository`, so the field's check, `create_orchestration` and `create_leader_orchestration` all get it.
- **The note and the claim.** A made commit leaves a `first_commits` row (folder, commit, branch, file count, time). The first orchestration created on that folder claims the newest unclaimed note whose commit is its base commit or an ancestor of it (`Git::is_ancestor`); a failed lookup never refuses the creation. A claimed note is `OrchestrationSummary.first_commit`: the Activity shows its line, and the header says "your first commit, made with Briareu" only when the note's commit is the base commit.
- **API.** `preview_first_commit`, `get_first_commit_entries` (one folder level, or everything with the CLI's `--all`), `cancel_first_commit_preview`, `make_first_commit`. `FirstCommitOutcome` is tagged by `outcome` (`committed`, `changed`, `already_has_commit`); `FirstCommitOffer` and `FirstCommitBlocker` by `kind`. `FirstCommitPreview.top` holds the top level only. New codes: `first_commit_blocked`, `first_commit_failed` and `cancelled`, with details `first_commit_blocked` and `first_commit_failed` (the stage, the message, git's or the hook's output, and whether `git init` ran); `repo_not_git` and `repo_no_commits` carry `first_commit_offer`. An empty folder name is `invalid_input` on `folder`, identity problems are `invalid_input` on `name` or `email`, and an unchecked flagged list is `invalid_input` on `files_checked`.
- **Git helpers.** `Git::commit_first`, `update_ref_checked`, `delete_ref_checked`, `head_symbolic_ref`, `is_ancestor` and `run_staged` (with a `StageEnv`: `GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`, object directories and per-call config) are where the commit and the ref moves live.
- **Frontend.** `components/first-commit/` is the dialog (`FirstCommitDialog`), the lazily loaded `EntryTree` (`role="tree"`, one tab stop), `FlaggedGroup` and the identity fields. The new-orchestration form opens the dialog: `RepositoryField` shows the offer as a state line with its action. The store's `previewFirstCommit`, `getFirstCommitEntries`, `cancelFirstCommitPreview` and `makeFirstCommit` return what the core sends and keep nothing in the state (`changed` and `already_has_commit` are normal outcomes, not errors). `lib/firstCommit.ts` holds the name and email checks (it returns an error kind; the dialog owns the words) and `offerOf(error)`. `useRepositoryPreflight(path, delayMs, recheck)` takes a counter that the page bumps after a commit to check the same path again; it reports `checking` until the answer lands, so a stale offer is never shown twice.

## Service and clients (phase 2.5)

Decided 2026-11-07: the core runs as a service (`briareu serve`), locally and on the user's servers, and every interface is a client of it: the desktop app, a terminal UI (TUI), a web UI and the CLI. Until then the core runs inside the desktop app (or the `briareu` CLI); phase 2.5 moves it into the service without changing the API.

```
laptop                                          server (VPS), or the laptop itself
+----------------------+                        +------------------------------------+
| desktop app (Tauri)  |--+                     | briareu serve (core service)       |
+----------------------+  |  Unix socket        |   orchestrator, runner, SQLite,    |
| TUI (terminal)       |--+-- (local) --------->|   worktrees, worker CLIs           |
+----------------------+  |  or SSH relay       |                                    |
| CLI                  |--+  (remote)           |   loopback web server (token) -----+--> web UI
+----------------------+                        +------------------------------------+     (browser,
                                                                                         SSH tunnel)
```

- **The core API is the seam.** Every interface uses only commands and an event stream that resumes from a sequence number (PRD O17, built in phase 1 step 8). The messages are the `briareu_core::api` types; how they travel (JSON-RPC over the socket or the SSH relay, WebSocket for the browser) is an open question in `OPEN_QUESTIONS.md`.
- **Many clients, one service.** The data directory admits one process (its lock), and that process is the service, so the desktop app, a TUI and a browser can follow the same run at the same time. Closing an interface detaches it; the workers keep running.
- **Host-local things stay on their host:** repository paths, the data directory, worktrees, CLIs and their credentials. A remote orchestration points at a repository on the server, so pickers and paths in an interface are per host.
- **Reconnecting is catching up:** a client resubscribes from the last sequence number it saw and receives everything that happened while it was away.
- **No exposed ports:** the service listens on a Unix socket; the optional web server binds to loopback with a per-start token; remote access goes through SSH only.
- **The interfaces:** the desktop app (React in Tauri, phase 1); the TUI (Rust, same binary as the CLI, the first new client); the web UI (the same React code in a browser, through a WebSocket implementation of the `Transport` interface of `src/lib/bridge.ts`, right after the TUI).

## Data model (target)

The phase 1 schema that is built is in the phase 1 spec, section 3 (`docs/features/phase-1-workers/spec.md`). The target below adds playbooks, budgets and dependencies:

```rust
struct Orchestration { id: Uuid, repo_path: PathBuf, base_commit: String, goal: String,
                       playbook: String, status: Status, budget_usd: Option<f64>,
                       created_at: DateTime<Utc> }

struct Task { id: Uuid, orchestration_id: Uuid, title: String, brief: String,
              depends_on: Vec<Uuid>, status: Status }

struct Worker { id: Uuid, task_id: Uuid, provider: Provider, model: Option<String>,
                worktree: PathBuf, branch: String, pid: Option<u32>,
                session_id: Option<String>, usage: TokenUsage, cost_usd: f64,
                status: WorkerStatus }
```

## Why this shape

- **Tauri-free core:** the hard parts (processes, streams, git, state) are testable with plain `cargo test`, and a headless CLI comes for free.
- **Raw lines first:** CLI output formats change between versions (Codex has no schema version). Keeping raw lines turns a format change into a re-parse instead of lost history.
- **Leader as a client:** the leader uses the same orchestrator API as the UI, so the phase 2a leader adds no new execution path and stays fully visible.
