# Apply the work to my folder: technical design

- **Date:** 2026-11-12
- **Status:** Draft
- **Plan:** [plan.md](plan.md)
- **Implementation log:** [log.md](log.md)
- **Also fixes:** [A worker in bypass mode writes files outside its worktree](../../backlog/bugs/2026-11-10-bypass-worker-writes-outside-worktree.md) (brought into this feature by the user on 2026-11-12)

## Summary

Accepted work reaches the user's folder only through **Apply**, as uncommitted changes, and **Undo last apply** puts the touched files back. Briareu stops committing on the user's branch: the final "Merge into `<branch>`" step goes away. Agents' git commands that reach beyond their worktree are refused by default in every permission mode, and a worker that skips permission prompts is confined to its worktree by Claude Code's sandbox.

Layers that change:

| Layer | Change |
|---|---|
| Core `git.rs` | Read-only plumbing for the apply engine (raw diffs, filtered blob reads, `merge-file`, ignore and index checks, in-progress operations). The `Hooks::Run` merge into the user's branch is removed. |
| Core `apply/` (new) | The apply engine: plan, three-way combination, conflict detection, journaled writer, snapshot, undo, crash recovery. |
| Core `git_guard.rs` (new) | Classifies a command (argv or shell text) as reaching beyond the worktree. Shared by the hook endpoint and by checks. |
| Core `orchestrator/` | `preview_apply`, `apply`, `undo_apply`, `dismiss_notice`; pending-work computation; recovery of applies in flight; `merge_into_base` removed; worker launch with the guard, the per-worker temporary folder and the sandbox. |
| Core `mcp/` | A second route, `POST /hooks/pre-tool-use` and `POST /hooks/post-tool-use`, behind the same bearer tokens; started for manual orchestrations too. |
| Core `adapter/claude_code.rs` | `--settings=<file>` (hooks, write block, sandbox), `--disallowedTools` git rules, a worker environment (`TMPDIR`), a minimum CLI version. |
| Core `store/` | Migration `0004_apply.sql`: `applies`, `notices`, `orchestrations.allow_git_remotes`. |
| Core `api/` | New methods and types, ts-rs bindings; `get_merge_status` and `merge_into_base` removed. |
| `crates/briareu-cli` | `apply` and `undo` in the leader loop, top-level `briareu apply` and `briareu undo`, `show` lists applies; `merge` removed. |
| `crates/briareu-fake-agent` | Plays Claude Code's HTTP hooks from `--settings`. |
| `src-tauri/` | `open_worktree` command (Rust-side `tauri-plugin-opener`). |
| `src/` | Apply dialog, header, toasts with an action, Needs you notices, final review without merge, manual Apply this result, Open folder, form changes. |

## Background

The plan's decisions 1 to 10 and rules 1 to 24 are implemented as written. In short: workers and the leader keep their worktrees in the data folder; the leader keeps merging accepted results into the orchestration branch; Apply is never automatic, writes uncommitted changes only, combines with the user's edits or stops on a conflict (all or nothing, with an opt-in conflict-marker mode); Undo restores the touched files; Briareu never commits on the user's branch or pushes.

What exists today and is reused:

- **Worktrees and branches** (`git.rs`, `slug.rs`): `<data dir>/worktrees/<short id>/<slug>` on `briareu/<short id>/<slug>`, `_orchestration` for the orchestration branch. Every git call goes through `Git::command`, which removes the repository-selection variables (`REPOSITORY_ENV`), sets `GIT_TERMINAL_PROMPT=0` and `LC_ALL=C`, and `GIT_OPTIONAL_LOCKS=0` for reads.
- **Accepted work** (`orchestrator/leader/accept.rs`): `tasks.accept_commit` is the merge commit on the orchestration branch; `orchestrations.orchestration_tip` is the last commit Briareu put there.
- **Final merge** (`orchestrator/leader/review.rs`, `merge_status`, `merge_into_base`, `MergeBlocker`, `OrchestratorRecord::MergeIntoBase`, `orchestrations.merged_at/merge_commit`, `MergeAction.tsx`, `mergeBlocker.ts`, the CLI `merge` command): removed by this spec, except the two columns, kept as history for orchestrations merged before.
- **Repository lock** (`registry().repo_lock(&repo)`): serializes every write Briareu does in one repository. Apply and Undo take it.
- **Worker launch** (`adapter/claude_code.rs::launch_spec`): `--setting-sources=project --strict-mcp-config --permission-prompts=none --tools=... --permission-mode=...`, one `--allowedTools=Bash(<prefix> *)` per allowlist entry, `--mcp-config` for Briareu's MCP server. Manual workers get no MCP server today (`orchestrator/dispatch.rs::launch_request`).
- **Checks** (`orchestrator/leader/checks.rs`): commands are split with `shlex`, matched against the allowlist by tokens, and run without a shell.
- **MCP server** (`mcp/`): axum on `127.0.0.1`, one bearer token per agent run resolving to a `Caller`.
- **Pre-migration backup** (`store/mod.rs::backup_before_migrating`): `briareu.sqlite3.bak-v<old>`.

What the bug entry found, and what the documentation says (sources at the end of Background):

- In `bypassPermissions`, Claude Code skips every prompt; the worktree is only the working directory. A worker wrote `/tmp/lint.log` and two workers could collide on it.
- Claude Code's **sandbox** confines Bash commands and their children: writes go only to the working directory, `$TMPDIR` and `allowWrite` paths. In a linked worktree it allows writes to the shared `.git` directory except `hooks/` and `config`. `failIfUnavailable` makes the CLI exit instead of running unsandboxed, and `allowUnsandboxedCommands: false` ignores the `dangerouslyDisableSandbox` retry, which `bypassPermissions` would otherwise run without a prompt. It needs `bubblewrap` and `socat` on Linux, uses Seatbelt on macOS, and does not run on native Windows. It does not cover the file tools, hooks or MCP servers.
- `permissions.blockWritesOutsideWorkingDirectories` (Claude Code 2.1.314 and later) makes `Write`, `Edit` and `NotebookEdit` refuse paths outside the working directories **in every permission mode, including `bypassPermissions`**.
- **Deny rules match command text only**: `Bash(git push *)` stops `git push origin main` but not `git -C . push` or `git -c x=y push`. The docs point to sandboxing or a PreToolUse hook for anything stronger.
- **PreToolUse hooks** can be HTTP hooks (`type: "http"`, `url`, `headers`, `timeout`, `onFailure: "block"` since 2.1.295, which fails closed on connection errors, non-2xx, timeouts and invalid output). A hook's `allow` never overrides a deny rule; a `deny` blocks the call. Hooks from settings run inside subagents.
- **Settings precedence**: managed settings, then command-line arguments (`--settings`, `--allowedTools`, `--disallowedTools`), then local, project and user. A deny at any level cannot be allowed by another level. `disableAllHooks` takes the value left after precedence, so a `false` in `--settings` wins over a `true` in project or user settings. Managed `allowManagedHooksOnly` drops every non-managed hook.
- **Mods** (plugins that handle `tool.check`) can approve a call that a deny rule refused or a hook blocked when the session has no managed settings. This matters once the user's configuration loads (the later agent configuration plan) and is handled in Design section 7.4.

Sources: [Configure permissions](https://code.claude.com/docs/en/permissions), [Sandboxing](https://code.claude.com/docs/en/sandboxing), [Hooks reference](https://code.claude.com/docs/en/hooks), and the CLI's own `claude --help` (2.1.323).

## Design

### 1. Shape

```
user folder (repo root)          data dir
  working tree  <-- Apply ---+   worktrees/<short id>/_orchestration  (orchestration branch)
  (never index, never refs)  |   worktrees/<short id>/<slug>          (workers)
                             |   applies/<apply id>/manifest.json, before/, after/
                             |   tmp/<short id>/<worker id>/           (worker TMPDIR)
                             |   run/<worker id>-<attempt>.settings.json (0600)
  git object db  <-- read only by Apply (no object is ever written there by Apply)
```

Apply reads three versions of every path: the **base** (where the last non-undone apply left the folder, or the orchestration's base commit), the **agent** version (the accepted work), and the **user's** version (the folder's working tree, read from disk). It never runs a command that writes the user's index, refs, stash, config or object database.

### 2. The apply engine (`crates/briareu-core/src/apply/`)

Modules: `mod.rs` (public crate API: `prepare`, `commit`, `undo`, `recover`), `source.rs` (the three sides), `plan.rs` (per-path decisions, pure), `merge.rs` (`git merge-file` on temporary files), `write.rs` (journaled writer), `snapshot.rs` (manifest, before and after copies), `paths.rs` (path safety), `tests.rs` (unit tests on in-memory sides).

#### 2.1 Sides

| Side | Leader orchestration | Manual orchestration (Apply this result, rule 18) |
|---|---|---|
| base `B` | `from_commit` = `to_commit` of the latest apply in state `applied`, else `orchestrations.base_commit` | the worker's `base_commit` |
| agent `A` | `to_commit` = `orchestrations.orchestration_tip` at preview time (the recorded tip, not the branch ref, so a hand-moved branch cannot inject commits) | the worker's worktree as it is on disk, untracked non-ignored files included, when the worktree exists (manual workers do not commit their leftovers, `leftover_commit: false`; decision 3); else the tip of the worker's branch; else `result_unavailable` |
| user `U` | the folder's working tree, read from disk | same |

Changed paths:

- `P_A` (agent changes): leader, `git diff-tree -r -z --raw --no-renames <B> <A>` (modes and blob ids for both sides). Manual with a worktree, `git diff --raw -z --no-renames <B> --` run in the worktree plus `git ls-files --others --exclude-standard -z` there.
- `P_U` (user changes against `B`, not against `HEAD`, so a user commit since the start counts as the user's change): `git diff --raw -z --no-renames <B> --` run in the folder (working tree against the commit, through the index, with `GIT_OPTIONAL_LOCKS=0`), plus `git ls-files --others --exclude-standard -z`. A path deleted from the index but present on disk shows in both lists and is the user's modification.
- Rename labels only: the same two diffs with `-M`, used to say "renamed to `x`" in conflicts and in the file list. Decisions never depend on rename detection.

Content is always compared and merged in **working-tree form** (smudged): agent and base blobs are read with `git cat-file --batch --filters` (input `<oid> <path>`, run in the folder, so the folder's `.gitattributes`, end-of-line settings and smudge filters apply); agent files of a manual worktree and user files are read from disk. Each version is an `Entry`: `Absent`, `File { exec: bool, bytes }`, `Symlink { target }` or `Gitlink { oid }`.

#### 2.2 Per-path decisions (`plan.rs`, pure)

For every path in `P_A`, with `b`, `a`, `u` its three entries:

| Case | Decision |
|---|---|
| path not in `P_U` (`u == b`) | **write** `a` (or delete when `a` is `Absent`) |
| `u == a` | nothing to do (the user already has it); listed as unchanged |
| text file on all sides present, both changed | `git merge-file -p` on three temporary files: exit 0 = **combine** (rule 7); exit > 0 = conflict `same_lines` |
| both added (`b` absent), different content | three-way with an empty base: exit 0 = combine, else conflict `both_added` |
| `u` absent, `a` changed | conflict `deleted_by_you` (or `renamed_by_you` with the new name when `-M` pairs it) |
| `a` absent, `u` changed | conflict `deleted_by_agent` (or `renamed_by_agent`) |
| binary on either side (NUL in the first 8000 bytes, as git does, or `merge=binary`/`-merge` from `git check-attr`), both changed | conflict `binary` |
| symlink on either side, both changed | conflict `binary` (targets cannot be merged) |
| gitlink (submodule) on the agent side | conflict `submodule` (worktrees have no submodules; the user updates it) |
| exec bit: one side changed only the mode | take that side's mode on the combined content |
| exec bit changed differently on both sides | conflict `mode` |

Folder checks, for every path the apply would write or delete (they turn a write into a conflict, so nothing is overwritten that `P_U` cannot see):

| Check | Conflict kind |
|---|---|
| an ignored file or directory exists at the path (`git check-ignore --no-index -z --stdin`, then a stat) | `ignored_file` |
| a parent component is a file, or the path is a directory with content | `file_directory` |
| a parent component is a symbolic link (writing would leave the folder) | `symlink_in_path` |
| `core.ignorecase` is true and another path differs only in case | `case_clash` |
| the index entry has the skip-worktree bit (sparse checkout) | `outside_sparse` |

Path safety (`paths.rs`): every path is relative, has no empty, `.` or `..` component, no component equal to `.git` in any case, and on Windows no reserved name or `:`; anything else refuses the whole apply as `unsafe_path` (git itself refuses such trees; this is defense in depth).

#### 2.3 Modes and results

- **Clean apply** (default): when there is any conflict, nothing is written and the result is `conflicts` with the list (rule 9).
- **Conflict markers** (`conflict_markers: true`): text conflicts (`same_lines`, `both_added`) are written with `git merge-file -L "your folder" -L "base" -L "Briareu <short id>"`, honoring `merge.conflictStyle` (`diff3`, `zdiff3`) read with `git config --get` in the folder. Every other conflict kind keeps the user's version, and the result names the agent's version: `git show <to_commit>:<path>` for a leader orchestration, the file in the worker's worktree (or `git show <branch>:<path>`) for a manual one (rule 9).

Each file of the result has an outcome: `written`, `combined`, `conflict_markers`, `kept_yours`, `unchanged`.

#### 2.4 Preview and token (rule 6)

`prepare` returns a preview and a **token**: SHA-256 of `B`, the agent identity (`to_commit`, or for a manual worktree the sorted `(path, sha256)` of `P_A`), the folder's `HEAD`, the sorted `P_U` paths, and the content hash of every path in `P_A` that is also in `P_U` or checked in the folder. `apply` recomputes everything under the repository lock; a different token returns `changed` with the new preview, so the user always confirms what will happen (edits to unrelated files do not invalidate it).

#### 2.5 Snapshot (rules 11 to 13)

Before the first write, for every path the apply touches:

- `before/<n>`: the exact bytes on disk (or "absent"), the exec bit or symlink target;
- `after/<n>`: the exact bytes the apply writes;
- `manifest.json`: version 1, the apply id, per path `{ n, path, before: { kind, sha256, exec } | absent, after: ..., index_oid }` where `index_oid` is the folder's index entry at that time (`git ls-files -s -z -- <paths>`), the folder's `HEAD` and branch, the full list of the folder's dirty paths at that time (record only), the directories the apply creates, the temporary file names.

Files are named by number, never by path. The folder's history, index and stash are never touched (rule 11): a snapshot is file copies in the data dir, not a stash or a commit. Only the files the apply touches need copies, because Undo only ever changes those (rules 12 and 13).

Retention: the snapshot of the latest `applied` apply of an orchestration is kept until its next apply succeeds or it is undone; then its `before/` and `after/` folders are deleted (the row stays). Snapshots of rolled-back applies are deleted after recovery.

#### 2.6 Writing, all or nothing (rule 10)

1. Prepare (no writes in the folder): compute the plan, write `before/`, `after/` and `manifest.json` (fsynced), and insert the `applies` row in state `applying` with a `apply_prepared` entry, acknowledged by the writer thread.
2. Re-check each target just before its write: its current content hash must equal the manifest's `before`. Then write `after` to `.<name>.briareu-<apply short id>.tmp` in the target's directory, fsync, rename over the target, set the mode; deletions remove the file, then any directory left empty that the base had files in (as git does). Directories the apply creates are recorded. On Unix the parent directory is fsynced after each rename.
3. Mark the row `applied` with the result, one `applied` entry, the notice for conflict markers if any, and prune the previous snapshot.

Failure at any point of step 2 (a re-check that differs, an I/O error, a file locked on Windows) rolls back in the same call: every path already written whose content equals `after` is restored from `before` (or deleted), temporary files and created empty directories are removed, and the row becomes `rolled_back` with the reason (`folder_changed`, `io_error`) and the paths that could not be restored (normally none).

**Crash.** At startup, `apply::recover` runs before the orchestrator accepts commands: every row in `applying` is rolled back by the same per-path rule (restore only where the content equals `after`; leave and list anything else), then marked `rolled_back` with reason `interrupted`. After a restart the record says that nothing was applied, and the user can apply again (edge case "The app closes during an apply"). Rolling back rather than forward is deliberate: the user never saw the result of an interrupted apply.

The remaining window is between the re-check and the rename of one file (microseconds); an editor writing the same file in that window can lose that write. This is stated in Trade-offs.

#### 2.7 Undo (rules 12 to 14)

Only the latest `applied` apply of an orchestration can be undone, until its next apply (rule 12). Under the repository lock, the row goes to `undoing` (with an `undo_started` entry), then for each manifest path:

| Current state of the path | Undo |
|---|---|
| content equals `after`, index entry equals `index_oid`, and `HEAD` either unchanged or its blob for the path differs from `after` | restore `before` (bytes, mode; delete when it was absent) |
| content equals `before` | nothing |
| content equals `after` but `HEAD` moved and `HEAD:<path>` equals `after` | left, reason `committed` (edge case "Undo after the user committed") |
| content equals `after` but the index entry changed since the apply | left, reason `staged` |
| anything else | left, reason `changed_after` (rule 13) |

Directories the apply created are removed when empty. The row becomes `undone` with the report `{ restored, left[] }` and an `undone` entry; the snapshot is deleted. Undo is idempotent, so a crash during it is finished at startup (rows in `undoing` are undone again by the same rule). Files the apply did not touch are never read or written.

Undoing changes only the folder (rule 14): the row stays, marked `undone`, and its subtasks count as not applied, so the base of the next apply is the previous `applied` apply's `to_commit`.

#### 2.8 Pending work (rules 3, 16, 19)

Computed from the database only (no git call on reads):

- Leader: a subtask is **pending** when it has an `accept_commit` and the pair `(task_id, accept_commit)` is not in the `subtasks` of any apply in state `applied`. A rerun accepted after an apply has a new `accept_commit`, so it is pending again. `pending_subtasks` counts them; Apply is offered when it is above zero and no apply is in flight.
- Manual: a succeeded worker is **pending** unless an apply in state `applied` has `worker_id` equal to it (rule 19: at most once unless undone).

Apply is allowed in every phase, completed and cancelled included (rules 17 and 21): it reads commits, and the orchestration branch is kept.

#### 2.9 Refusals (`ApplyBlocker`)

| Blocker | When |
|---|---|
| `repo_missing`, `not_a_repository`, `bare_repository` | as `preflight_repository` reports them (edge case "The repository is missing") |
| `operation_in_progress { operation }` | `MERGE_HEAD`, `CHERRY_PICK_HEAD`, `REVERT_HEAD`, `rebase-merge/` or `rebase-apply/` exists (`git rev-parse --git-path`) |
| `nothing_to_apply` | no pending work, or `P_A` is empty |
| `apply_in_progress` | another apply or undo of this repository is running (the repository lock is held) or this orchestration has a row in `applying` or `undoing` |
| `not_applicable { reason }` | manual: the worker is not `succeeded`, or its result is already applied |
| `result_unavailable` | the agent commit, branch and worktree are all gone |
| `unsafe_path { path }` | section 2.2 |
| `not_last_apply`, `already_undone` | undo of anything but the latest `applied` apply |

### 3. Data model and migration (`store/migrations/0004_apply.sql`)

```sql
-- Apply to my folder. No down migration: restore briareu.sqlite3.bak-v3 and install the previous build.
ALTER TABLE orchestrations ADD COLUMN allow_git_remotes INTEGER NOT NULL DEFAULT 0
  CHECK (allow_git_remotes IN (0, 1));                -- rule 2c, never updated
-- merged_at and merge_commit stay: history of orchestrations merged before this feature.

CREATE TABLE applies (
  id               TEXT PRIMARY KEY,
  orchestration_id TEXT NOT NULL REFERENCES orchestrations (id),
  seq              INTEGER NOT NULL,                  -- 1-based per orchestration
  source           TEXT NOT NULL CHECK (source IN ('orchestration', 'worker')),
  worker_id        TEXT REFERENCES workers (id),      -- the worker of a manual apply
  folder           TEXT NOT NULL,                     -- repo_path at apply time
  folder_head      TEXT,                              -- HEAD before the apply; NULL when unborn
  folder_branch    TEXT,                              -- NULL when detached
  from_commit      TEXT NOT NULL,
  to_commit        TEXT,                              -- NULL for a manual worktree snapshot without a branch commit
  included_uncommitted INTEGER NOT NULL DEFAULT 0,    -- manual: worktree files beyond the branch tip
  mode             TEXT NOT NULL CHECK (mode IN ('clean', 'conflict_markers')),
  state            TEXT NOT NULL CHECK (state IN ('applying', 'applied', 'rolled_back', 'undoing', 'undone')),
  subtasks         TEXT NOT NULL,                     -- JSON AppliedSubtask[]
  files            TEXT NOT NULL,                     -- JSON AppliedFile[]
  rollback         TEXT,                              -- JSON RollbackReport
  undo_report      TEXT,                              -- JSON UndoReport
  snapshot_dir     TEXT NOT NULL,
  snapshot_pruned  INTEGER NOT NULL DEFAULT 0,
  created_at       INTEGER NOT NULL,
  applied_at       INTEGER,
  undone_at        INTEGER,
  last_event_id    INTEGER NOT NULL DEFAULT 0,
  UNIQUE (orchestration_id, seq)
);
CREATE INDEX applies_by_last_event ON applies (last_event_id);
CREATE UNIQUE INDEX one_apply_in_flight ON applies (orchestration_id)
  WHERE state IN ('applying', 'undoing');

CREATE TABLE notices (                                -- items that stay in Needs you until dismissed
  id               TEXT PRIMARY KEY,
  orchestration_id TEXT NOT NULL REFERENCES orchestrations (id),
  worker_id        TEXT NOT NULL REFERENCES workers (id),  -- the row whose log has the entry
  kind             TEXT NOT NULL CHECK (kind IN ('conflict_markers', 'git_remote_command')),
  apply_id         TEXT REFERENCES applies (id),
  body             TEXT NOT NULL,                     -- JSON NoticeBody
  created_at       INTEGER NOT NULL,
  dismissed_at     INTEGER,
  last_event_id    INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX notices_by_last_event ON notices (last_event_id);
CREATE INDEX notices_open ON notices (orchestration_id) WHERE dismissed_at IS NULL;
```

No backfill: existing orchestrations have no applies; `allow_git_remotes` is 0 for them. Rows follow the store rules: every insert or patch goes with a log entry and sets `last_event_id` (new `RowChange::{InsertApply, PatchApply, InsertNotice, PatchNotice}` in `store/writer/apply.rs`; reads in `store/read.rs`). Entries of an orchestration-level apply go to the leader row's log; those of a manual apply to the applied worker's log; guard records to the worker's log.

New `OrchestratorRecord` variants (`log.rs`):

| Kind | Payload | Written when |
|---|---|---|
| `apply_prepared` | `apply_id`, `seq`, `source`, `mode`, `files` | row inserted in `applying` |
| `applied` | `apply_id`, `seq`, `folder_branch`, `to_commit`, counts (`changed`, `combined`, `with_markers`, `kept_yours`), subtask refs | row `applied` |
| `apply_rolled_back` | `apply_id`, `reason` (`folder_changed`, `io_error`, `interrupted`), `message`, `left[]` | row `rolled_back` |
| `undo_started` | `apply_id` | row `undoing` |
| `undone` | `apply_id`, `restored`, `left[] { path, reason }` | row `undone` |
| `notice_dismissed` | `notice_id` | notice patched |
| `git_command_refused` | `tool_use_id`, `command`, `reach`, `reason` | hook or check refusal (rule 2d) |
| `git_remote_command` | `tool_use_id`, `command`, `reach`, `summary` | a rule 2b command ran with the opt-in on (PostToolUse), with its notice |
| `guard_bypassed` | `tool_use_id`, `tool` | section 7.4; the worker is stopped |

`MergeIntoBase` stays in the enum for old entries (read-only); nothing writes it any more. New `WorkerFailureReason`s: `guard_bypassed`, `sandbox_unavailable`, `cli_too_old`.

### 4. Core API (`api/`)

New and changed methods (`ApiRequest`/`ApiResponse` in `api/dispatch.rs`, typed methods in `api/mod.rs`, types in `api/types.rs`, all `#[derive(TS)] #[ts(export)]`):

| Method | Params | Result | Errors |
|---|---|---|---|
| `preview_apply` | `{ orchestration_id, worker_id?: WorkerId }` (`worker_id` required in manual mode, refused in leader mode) | `ApplyPreview` | `not_found`, `apply_blocked { blocker }`, `git_timeout` |
| `apply` | `{ orchestration_id, worker_id?, token, conflict_markers: bool }` | `ApplyOutcome`: `{ outcome: "applied", apply: ApplyView }` or `{ outcome: "changed", preview }` (token stale, nothing written) or `{ outcome: "conflicts", preview }` (conflicts and `conflict_markers` false, nothing written) | as above, plus `apply_failed { apply: ApplyView }` (rolled back) |
| `undo_apply` | `{ orchestration_id, apply_id }` | `ApplyView` (state `undone`, `undo` filled) | `not_found`, `apply_blocked { not_last_apply \| already_undone \| apply_in_progress \| repo_* }` |
| `dismiss_notice` | `{ orchestration_id, notice_id }` | `NoticeView` | `not_found` |
| `create_orchestration`, `create_leader_orchestration` | gain `allow_git_remotes: bool` (`#[serde(default)]`) | unchanged | `bypass_unavailable { reason }` when `bypass_permissions` is asked and the sandbox is not available (section 8) |
| `app_info` | unchanged | `tools.sandbox: SandboxSupport` (`available`, `missing { packages: string[] }`, `unsupported_platform`) and `tools.claude_version: Option<String>` (not probed: filled from the last `init` line seen) | unchanged |
| `get_merge_status`, `merge_into_base` | removed | | |

Auth: the same as every API method (local transport; the remote transport of phase 2.5 inherits it).

Types:

- `ApplyPreview { token, source, folder, folder_branch: Option<String>, folder_head: Option<String>, start_branch: Option<String>, branch_differs: bool, subtasks: AppliedSubtask[], files: PlannedFile[], conflicts: ApplyConflict[] }`
- `PlannedFile { path, old_path: Option<String>, change: added | modified | deleted | renamed | mode_changed, combined: bool }`
- `ApplyConflict { path, old_path: Option<String>, kind: ConflictKind, yours: SideChange, agent: SideChange }`; `ConflictKind`: `same_lines`, `both_added`, `deleted_by_you`, `deleted_by_agent`, `renamed_by_you`, `renamed_by_agent`, `binary`, `mode`, `submodule`, `file_directory`, `ignored_file`, `symlink_in_path`, `case_clash`, `outside_sparse`; `SideChange { action: modified | deleted | renamed | added | ignored_file | directory | file | symlink_dir | case_variant | sparse | none, to: Option<String> }` (what each side did, rule 9).
- `ApplyView { id, seq, source, worker_id, state, mode, folder, folder_branch, folder_head, from_commit, to_commit, included_uncommitted, subtasks: AppliedSubtask[], files: AppliedFile[], rollback: Option<RollbackReport>, undo: Option<UndoReport>, created_at, applied_at, undone_at, undoable: bool }`
- `AppliedSubtask { task_id, ref: Option<String>, title, accept_commit: Option<String> }`; `AppliedFile { path, old_path, change, outcome: written | combined | conflict_markers | kept_yours | unchanged, agent_version: Option<String> }`; `UndoReport { restored: string[], left: UndoLeft[] }`, `UndoLeft { path, reason: changed_after | committed | staged }`.
- `NoticeView { id, kind, worker_id, apply_id, files: string[], command: Option<String>, reach: Option<GitReach>, created_at, dismissed_at }`.
- `OrchestrationSummary` gains `allow_git_remotes: bool`, `orchestration_worktree: Option<String>` (until the clean-up removes it), `apply: ApplyStatus { pending_subtasks: u32, pending_results: u32, in_flight: bool, last: Option<ApplyBrief>, undoable_apply_id: Option<ApplyId> }`; `NeedsUser` gains `notices: u32` (also in manual mode, where it was always empty). `merge: Option<MergeRecord>` stays, documented as history.
- `OrchestrationDetail` gains `applies: ApplyView[]` (newest last) and `notices: NoticeView[]` (open ones and the last 50 dismissed).
- `WorkerView` gains `applied_by: Option<ApplyId>` (manual), `worktree_exists: bool` (a stat on read, for Open folder).

Subscriptions: `applies` and `notices` rows change only with an entry, so the cursor catch-up already covers them; `subscription.rs` recomputes the summary of an orchestration when one of its applies or notices changes (as for workers). JSON round-trip tests for every new type (`tests/api_wire.rs`). Bindings: `cargo test -p briareu-core export_bindings`, committed under `src/bindings/`.

### 5. Orchestrator (`orchestrator/apply.rs`, new)

- `preview_apply`, `apply`, `undo_apply`, `dismiss_notice` on `Orchestrator`, working straight from the database and git (like today's `merge_status`), so they work with or without a conductor and after completion. Each takes `registry().repo_lock(repo)` for the whole prepare, commit or undo, so two orchestrations on one repository never write at once (edge case "Two orchestrations"). Git calls are bounded by `timing.git_timeout`; the file writes are not (they are local I/O).
- `recovery.rs`: `apply::recover` for rows in `applying` and `undoing` before the conductors resume; recovery entries go through the writer like other recovery records.
- `leader/review.rs`: `merge_blocker`, `merge_status`, `merge_into_base`, `MergeBlocker`, `MergeStatus`, `MergeResult` and `goal_title` removed; the approval and clean-up stay (rule 20). `Hooks` and `Git::merge_branch`'s `Hooks::Run` variant go; Briareu's own merges into the orchestration branch keep `--no-verify`.
- The final review's text and the approval do not depend on applies (rule 21: approving without applying is allowed).
- Requesting changes, rejecting a replan and cancelling do nothing to applies or the folder (rule 17).

### 6. Headless CLI (`crates/briareu-cli`)

| Command | Behavior |
|---|---|
| leader loop `apply` | calls `preview_apply`, prints the folder and branch (and the start branch when they differ), the subtasks, the files by kind, the conflicts with what each side did, then: `apply yes` to apply; with conflicts, `apply markers` to apply with conflict markers; anything else leaves the folder as it is. A `changed` outcome prints the new preview. |
| leader loop `undo` | undoes the latest apply; prints restored files and the files left with their reason |
| leader loop `merge` | removed; typing it prints "Briareu no longer merges into your branch: use `apply`" |
| `briareu apply <orchestration> [--worker <ref or position>] [--yes] [--conflict-markers] [--json]` | the same for any orchestration, manual included (rule 18) and after completion (decision 4); without `--yes` it prints the preview and writes nothing; exit 0 applied or previewed, 2 conflicts left unapplied, 1 error |
| `briareu undo <orchestration> [--yes] [--json]` | the same as the loop's `undo` |
| `briareu show` | gains "Git remotes: allowed/blocked" and an "Applied" section: each apply with its number, time, folder branch, `to_commit`, subtasks, file counts, markers, and `undone` or `rolled back`; then "Not applied: N accepted subtasks" (leader) or the succeeded workers not applied (manual) |
| `lead.json`, `run.json` | gain `allow_git_remotes` (default `false`) |

Untrusted text (paths, commands) goes through the existing escaping in `render.rs` (CONSTRAINTS, terminal-facing views).

### 7. Agents' git commands (rules 2a to 2e) and the git-remote block

#### 7.1 Classifier (`git_guard.rs`)

`classify(cmd: &Command, ctx: &GuardContext) -> Option<GitReach>` where `GuardContext { worktree, own_branch, allow_remotes }` and `GitReach` is `remote { op } | other_repository { path } | other_branch { name } | shared_state { op }`. Input is either an argv (checks) or Bash text (hooks). For Bash text, a small shell lexer splits on `&&`, `||`, `;`, `|`, `|&`, `&` and newlines, follows subshells, `$(...)` and backticks, recurses into `sh -c`, `bash -c`, `zsh -c`, strips `env` (and its assignments), `command`, `builtin`, `exec`, `nohup`, `nice`, `time`, `timeout`, `stdbuf`, `xargs`, `sudo`, and tracks `cd`/`pushd` within one command line. Text it cannot parse (`eval`, unbalanced quotes) that contains a `git` word is classified as `other_repository` (fail closed for git only).

A `git` word is any token whose basename is `git` (`/usr/bin/git` included). Global options are read: `-C <path>` and `--git-dir`/`--work-tree`/`GIT_DIR=`/`GIT_WORK_TREE=` resolving outside the worktree are `other_repository`; `-c alias.<x>=<v>` defines aliases for the rest of the command. An unknown subcommand is resolved as an alias (`git config --get alias.<name>` in the worktree, then `-c` ones); a `!` alias is parsed as shell.

| Subcommand | Reach |
|---|---|
| `push`, `pull`, `fetch`, `clone`, `ls-remote`, `remote` (any form but `remote -v`/`remote show` without network: all treated as reach for simplicity), `submodule update`/`add`/`sync`, `archive --remote`, `request-pull` | `remote` |
| `checkout`/`switch` of a branch other than `own_branch` (after `--` or an existing path it is a file checkout and allowed); `-b`/`-c`/`-B` creating or resetting a branch; `branch` with `-f`, `-d`, `-D`, `-m`, `-M`, `-c`, `-C` or a new name; `update-ref`; `symbolic-ref` writes; `worktree add/remove/move/prune`; `push .` | `other_branch` |
| `config` with a write option (`--add`, `--unset*`, `--replace-all`, `--rename-section`, `--remove-section`, `set`, a key and value), `tag` creating or deleting, `stash` except `list`/`show`, `notes` writes, `replace`, `reflog expire/delete`, `gc --prune=now`, `filter-branch`, `filter-repo` | `shared_state` (these change state the user's folder shares: config, refs, stash) |
| everything else (`status`, `diff`, `log`, `show`, `add`, `commit`, `restore`, `reset` on the own branch, `rebase`/`merge` of the own branch, `rev-parse`, ...) | none (rule 2a: committing on the own branch is always allowed) |

`allow_remotes` only lets `remote` through; `other_repository`, `other_branch` and `shared_state` stay refused whatever the opt-in (decision 5). The refusal reason names what was refused and, for `remote`, says that a new orchestration with **Let agents use git remotes** allows it (edge case "allowlists `git *` without remotes").

#### 7.2 Enforcement layers

| Layer | Holds against | Applies |
|---|---|---|
| **PreToolUse HTTP hook** to `http://127.0.0.1:<port>/hooks/pre-tool-use` (matcher `Bash`, `timeout` 10 s, `onFailure: "block"`) | every spelling the classifier understands; fails closed when Briareu does not answer | every worker, every permission mode (bypass included) |
| **Deny rules**, one `--disallowedTools` argument each: `Bash(git push *)`, `Bash(git pull *)`, `Bash(git fetch *)`, `Bash(git clone *)`, `Bash(git remote *)`, `Bash(git ls-remote *)`, `Bash(git submodule *)` (the `remote` set), and `Bash(git update-ref *)`, `Bash(git worktree *)`, `Bash(git symbolic-ref *)` (always). `config`, `checkout`, `branch`, `tag` and `stash` stay hook-only, because their read forms cannot be told apart in a text rule | the common spellings even if the hook were not loaded | every worker; the `remote` set only when the opt-in is off |
| **Observation** (section 7.4) | a hook or deny rule that was silently disabled or overridden | every worker |
| **Checks**: `validate_commands` calls `classify` on each argv before the allowlist match | the leader asking Briareu to run a blocked command | leader orchestrations |
| **Sandbox** (bypass only, section 8) | writes outside the worktree by any command, including writes to `.git/config` and `.git/hooks` of the shared repository | bypass |

The hook endpoint answers `{"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": "<reason>"}}` for a refusal, and an empty 2xx otherwise (the normal permission flow continues, so with the opt-in on the command follows the orchestration's allowlist or bypass, rule 2c). It records `git_command_refused` (rule 2d) and remembers every `tool_use_id` it saw. `POST /hooks/post-tool-use` (matcher `Bash`, `onFailure: "continue"`) records `git_remote_command` and a `git_remote_command` notice for a `remote` command that ran with the opt-in on (rule 2d: "s2 pushed `briareu/aec2d48a/scaffold` to `origin`" when the push's remote and refspec are parseable, else "s2 ran `git push ...`").

Both routes sit on the existing MCP server (`mcp/hooks.rs`), behind the same per-run bearer token (`Authorization: Bearer <token>` written literally in the settings file, mode 0600, like `mcp.json`), with the same `Origin` refusal. The token resolves to the `Caller`, and the payload's `session_id`, `cwd` and `tool_use_id` are cross-checked with the worker (a `cwd` outside the worktree is itself refused). Manual orchestrations start the server too and issue tokens with a new `Caller::ManualWorker` whose MCP tool list is empty; they get the hook settings but no `--mcp-config`.

#### 7.3 Launch changes (`adapter/claude_code.rs`, `runner.rs`)

- `LaunchRequest` gains `guard: Option<GuardAttachment { hook_url, bearer_token, settings_path, allow_remotes }>`, `sandbox: Option<SandboxSpec { allow_write: Vec<PathBuf>, exclude_remote_commands: bool }>`, `env: Vec<(String, String)>`; `LaunchSpec` gains `env`. A worker without `guard` is refused by validation (`LaunchError::WorkerWithoutGuard`), so no code path launches an unguarded worker.
- New adapter hook `settings_file(&LaunchRequest) -> Option<String>`: the JSON the runner writes at `settings_path` (0600, deleted with the run) and passes as `--settings=<path>`:

  ```json
  {
    "disableAllHooks": false,
    "hooks": {
      "PreToolUse":  [{ "matcher": "Bash", "hooks": [{ "type": "http", "url": "<hook_url>/pre-tool-use",  "headers": { "Authorization": "Bearer <token>" }, "timeout": 10, "onFailure": "block" }] }],
      "PostToolUse": [{ "matcher": "Bash", "hooks": [{ "type": "http", "url": "<hook_url>/post-tool-use", "headers": { "Authorization": "Bearer <token>" }, "timeout": 10, "onFailure": "continue" }] }]
    },
    "permissions": { "blockWritesOutsideWorkingDirectories": true },
    "sandbox": { "enabled": true, "failIfUnavailable": true, "allowUnsandboxedCommands": false,
                 "autoAllowBashIfSandboxed": true,
                 "filesystem": { "allowWrite": ["<existing package caches>"] },
                 "excludedCommands": ["git push *", "git pull *", "git fetch *", "git clone *", "git ls-remote *", "git submodule *"] }
  }
  ```

  `sandbox` is present only with `bypass_permissions`; `excludedCommands` only when remotes are allowed (SSH remotes cannot pass the sandbox proxy; excluded commands still go through the hook and the permission flow). `blockWritesOutsideWorkingDirectories` is set for every worker.
- `env`: `TMPDIR`, `TMP` and `TEMP` = `<data dir>/tmp/<short id>/<worker id>/` (created 0700 by the runner, removed when the worker reaches a final state, swept at startup for workers no longer active). It is outside the worktree, so scratch files never show up as changes, and private per worker, so two workers never share `/tmp/lint.log`. The sandbox's default writable `$TMPDIR` is this folder.
- Minimum version: the parser reads `claude_code_version` from `init`; below **2.1.314** (the write block) the runner stops the worker with `cli_too_old` and a message naming the floor. Verified versions are recorded in `agent-cli-contracts.md` (task 2).
- The leader keeps no shell and gets no guard settings (it has no Bash); its launch is unchanged.
- Footers (rule 2e and the bug): the leader-mode worker footer (`prompts.rs::worker_footer`) keeps "Do not merge, rebase, push or change any other branch." and adds two lines: "Keep scratch and log files in the folder named by `$TMPDIR`, which is yours alone; never write to `/tmp` or outside your worktree." and, by the opt-in, "Git commands that reach a remote, another folder or another branch are refused in this orchestration." or "You may use git remotes when the subtask needs it; every such command is shown to the user." Manual workers, which get no footer today, get these two lines only (`orchestrator/dispatch.rs`). Snapshot files `worker_footer*.txt` are updated; the rest of the footer refactor entry stays out of scope.

#### 7.4 Holding when the user's settings load later (agent configuration plan, "My rules too")

Every Briareu restriction is passed on the command line (`--settings`, `--disallowedTools`), which ranks above user, project and local settings; only managed settings rank higher. When "My rules too" loads the user's settings (`--setting-sources user,project,local`), per the docs:

- a user `allow` rule such as `Bash(git push *)` cannot override Briareu's deny rules (a deny at any level wins);
- a user PreToolUse hook answering `allow` cannot override a deny rule, and Briareu's hook `deny` blocks the call whatever the other hooks answer (to verify, task 2);
- a user or project `disableAllHooks: true` loses to the `false` in `--settings`;
- the permission mode stays the orchestration's (agent configuration rule 13), passed as `--permission-mode`.

Two ways remain in which the block could be lost silently: managed `allowManagedHooksOnly` (drops Briareu's hook), and a **mod** that approves a call a hook or deny rule refused (possible when the session has no managed settings). Both are closed by **observation**, which does not depend on Claude Code honoring anything: the runner reports every `Bash` `tool_use` and its `tool_result` to the orchestrator's guard registry (`runner::ToolObserver`, implemented in `orchestrator/guard.rs`). When a `Bash` tool result arrives that is not a denial and the hook never saw its `tool_use_id`, or that the hook had refused, the worker is stopped at once with `guard_bypassed`, a `guard_bypassed` entry, and the failure text "Briareu's git command guard was not active for this agent; nothing more runs in it". The command has already run once by then, so observation is detection with an immediate stop, not prevention; it turns a silent bypass into a visible failure. The agent configuration spec must keep these three things: the settings file and deny rules on the command line, `disableAllHooks: false` in it, and the observer; its "to verify" list gains the checks of task 2 with the user's settings loaded.

### 8. Confining bypass workers (the bug)

Directions from the bug entry, judged:

| Direction | Verdict |
|---|---|
| Claude Code's sandbox for Bash + `blockWritesOutsideWorkingDirectories` for the file tools | **Chosen** for bypass. OS-level (bubblewrap, Seatbelt), maintained by the CLI, covers child processes; the write block covers Write/Edit in every mode. |
| Briareu's own OS sandbox around the whole CLI process | Rejected: the CLI needs to write its own state (`~/.claude` sessions, used by `--resume`), would need a per-OS implementation in Briareu, and the plan keeps an OS sandbox around every command out of scope. |
| A per-worker private `TMPDIR` | **Chosen** for every worker: fixes the collision and gives the sandbox a writable temp folder. Not a boundary on its own. |
| Footer guidance | **Chosen** as a hint (section 7.3). Not a boundary on its own. |

Rules:

- `bypass_permissions` starts a worker only with the sandbox (`failIfUnavailable: true`, `allowUnsandboxedCommands: false`). `create_*orchestration` refuses `bypass_permissions` with `bypass_unavailable` when `app_info.tools.sandbox` is not `available`; a worker that still exits at start because the sandbox could not run fails with `sandbox_unavailable` (the stderr text is matched in the runner, as recorded in task 2). CONSTRAINTS.md ("permission-skipping modes ... only ever apply inside worktrees") then holds by enforcement.
- `SandboxSupport` detection (`orchestrator/sandbox.rs`), no process started: macOS `available`; Linux `available` when `bwrap` and `socat` are on `PATH`, else `missing { packages }`; Windows `unsupported_platform`.
- Where the sandbox cannot run, the New orchestration form shows the skip-prompts option disabled with the reason ("Needs bubblewrap and socat" on Linux, "Not available on Windows"), and the CLI refuses it with the same reason (decision 1).
- `allowWrite`: the package caches that exist among `~/.npm`, `~/.cache`, `~/.cargo/registry`, `~/.cargo/git`, `~/go/pkg/mod`, `~/.m2/repository`, `~/.gradle/caches`, `~/.local/share/pnpm`, and `~/Library/Caches` on macOS, so installs work in bypass (decision 2). The list is a constant in `orchestrator/sandbox.rs`; paths that do not exist at launch are left out (Linux ignores them anyway).
- `acceptEdits` workers are not sandboxed: redirects and file tools outside the worktree already need approval there and are denied by `--permission-prompts=none`; they get the private `TMPDIR` and the write block.

#### 8.1 What skip-prompts means (decision 2)

The user's intent: when the user skips permissions, everything runs, because the user does not want to keep approving (like Claude Code's automatic mode). So in a bypass worker **no command waits for approval or asks for it, and nothing is refused except two things on purpose**:

1. the guard of rules 2b to 2d (remote commands while the opt-in is off; other-folder, other-branch and shared-state commands always), which the plan says holds even when prompts are skipped;
2. writes outside the worktree, its `TMPDIR` and the cache list: the sandbox boundary that fixes the bug. These fail as ordinary file-system errors inside the command (`Read-only file system` or `Operation not permitted`), not as approval requests.

How the sandbox stays out of the way otherwise:

| Possible obstacle | How it is resolved without a human |
|---|---|
| A command needs approval | `--permission-mode=bypassPermissions`: no approval. `autoAllowBashIfSandboxed: true`: sandboxed commands run without the sandbox's own approval step. |
| A command fails in the sandbox and Claude retries it unsandboxed (`dangerouslyDisableSandbox`) | `allowUnsandboxedCommands: false`: the retry parameter is ignored, so it never asks and never leaves the boundary. The command's failure reaches the model like any failed command. |
| Network to a host not in `allowedDomains` | No `allowedDomains`, no `strictAllowlist`, no `allowManagedDomainsOnly` in Briareu's settings: in `bypassPermissions` the proxy allows unlisted hosts without a prompt. `npm install`, `cargo fetch` and `curl` work. |
| SSH remotes with the opt-in on (SSH cannot go through the proxy) | `excludedCommands` for the git remote commands, only when remotes are allowed (section 7.3). |
| Anything left that bypass still asks about (the docs' "actions no mode auto-approves", for example `rm` of a critical path; ask rules in the repository's committed `.claude/settings.json`) | `--permission-prompts=none` resolves it at once as a denial, listed in the worker's denials like today; nothing ever waits. Task 2 lists what is in that set for the recorded version, so the user can see exactly what still gets refused. |
| Briareu's hook | answers an empty 2xx for everything outside the guard, so the normal flow (bypass) continues; it answers within its 10 s timeout. |

The New orchestration form's skip-prompts text says this in one sentence next to the switch: everything runs without asking, except the git commands Briareu blocks and writes outside the worktree.

### 9. Tauri (`src-tauri/`)

- `open_worktree(orchestration_id, worker_id: Option<WorkerId>)`: resolves the path through the core (`get_orchestration`: the worker's `worktree_path`, or the summary's `orchestration_worktree`), checks that it exists and lies under the data dir, and opens it with `tauri-plugin-opener` from Rust (no frontend permission, like the folder picker). Errors: `not_found`, `missing` (removed by the clean-up). Added to `build.rs` `COMMANDS` and `capabilities/default.json` (`allow-open-worktree`). New dependency: `tauri-plugin-opener` 2.x (exact version, `Cargo.lock` regenerated; reviewed by `security-reviewer`).
- Copy path uses the existing `src/lib/clipboard.ts`.
- `api_call` carries the new methods unchanged.

### 10. Frontend (`src/`)

Screens follow the prototype approved in task 1 (section 13). Copy comes from the plan's Approach, whole sentences in `messages.ts` files.

| Area | Files | What changes |
|---|---|---|
| Store and transport | `src/lib/{appStore.ts,appState.ts,transport.ts,bridge.ts,needsYou.ts,format.ts}`, `src/test/{fakeTransport.ts,fixtures.ts}` | apply, undo, preview, dismiss calls; `openWorktree` in `bridge.ts` only; notices in Needs you; pending counts from `summary.apply` |
| Toast with an action | `src/ui/{Toast.tsx,Toast.module.css,toastContext.ts}` | optional `action { label, onAction }`; a toast with an action stays 10 s (paused on hover and focus) and Undo stays reachable in the header and the activity, so the time limit never removes the only way |
| Apply dialog | `src/components/apply/{ApplyDialog.tsx,ApplyDialog.module.css,applyModel.ts,messages.ts,UndoResult.tsx}` | states: loading, preview (folder, branch, start branch when different, subtasks, files by kind), conflicts (each file with what both sides did, the warning that markers can break the running project, **Apply with conflict markers** and **Cancel**), applying, changed (new preview with a line saying the folder changed), error; initial focus on Cancel in the conflict state |
| Header | `src/components/board/{OrchestrationHeader.tsx,OrchestrationHeader.module.css}` | branch, "N accepted subtasks not applied", **Apply to my folder** (secondary during the run), **Undo last apply**, **Open folder**, **Copy path**, "Git remotes allowed" when on |
| Needs you and activity | `src/components/leader/{NeedsYou.tsx,needsRow.ts,messages.ts}`, `src/components/activity/{activityModel.ts,messages.ts}`, `src/components/worker/{entryDisplay.ts,messages.ts}` | notice rows (conflict markers with their files, git remote command) with Dismiss; activity lines "Applied 3 subtasks to `project-poc` (main): 12 files changed, 1 with conflict markers" with Undo on the latest, "Undid the apply of 3 subtasks: 12 files restored" plus files left and why, refused and allowed git commands |
| Final review and completed | `src/components/leader/{SummaryReview.tsx,SummaryReview.module.css,CompletedView.tsx,CompletedView.module.css}`; deleted: `MergeAction.tsx`, `mergeBlocker.ts` | **Apply to my folder** primary while work is unapplied, next to Approve; "Nothing is committed"; after completion, the applies and Apply when work is pending; the old merge record shown read-only for orchestrations merged before |
| Manual | `src/components/board/{BoardCard.tsx,BoardCard.module.css,cardModel.ts}`, `src/components/worker/{WorkerPanel.tsx,WorkerPanel.module.css}` | **Apply this result** on a succeeded worker's card and panel, a quiet "Applied" mark, **Open folder** next to the worktree path |
| New orchestration | `src/pages/{NewOrchestrationPage.tsx,NewOrchestrationPage.module.css}`, `src/components/new-orchestration/{RepositoryField.tsx,RepositoryField.module.css,messages.ts}`, `src/lib/{newOrchestrationForm.ts,validation.ts}` | the one-line note under the repository field (rule 22), **Let agents use git remotes** next to the permission settings (rule 2c), the skip-prompts text: everything runs without asking except the blocked git commands and writes outside the worktree (decision 2), and that blocking works on the commands an agent asks to run (rule 2d); the skip-prompts switch disabled with the reason when the sandbox is not available (decision 1) |
| Tokens | `src/styles/tokens.css`, `DESIGN_SYSTEM.md` | only if the prototype adds a token (for example a dialog list height); mirrored, `npm run check:tokens` |

### 11. Security and privacy

- Apply writes only inside the folder: path safety, the symlink-in-path check, and writes through temporary files in the target directory. It never writes the user's `.git`.
- The guard's tokens are per run, never logged; the settings file is 0600 in a 0700 directory and deleted with the run.
- Hook payloads are untrusted input: size-limited (the server's body limit), parsed strictly, `cwd` and `session_id` cross-checked; any mismatch is a refusal.
- `open_worktree` opens only recorded worktree paths under the data dir.
- Commands shown in the UI and CLI are untrusted text and escaped as today.
- New dependency `tauri-plugin-opener`: `security-reviewer` and `dep-audit` before merging task 15.

### 12. Observability

- `tracing` spans `apply` and `undo` with `orchestration_id`, `apply_id`, counts, durations and the rollback reason; paths at `debug` only; file contents never.
- Hook decisions at `info` with `worker_id`, `tool_use_id` and the reach kind, without the command text (it can hold tokens); the full command is in the local event log, which is the user's own data.
- `guard_bypassed` and `sandbox_unavailable` at `warn`.
- No metrics or alerts: a local desktop app (CONSTRAINTS, no telemetry).

### 13. Prototype (approved by the user before tasks 17 to 21)

Mockups to add or change in `docs/concepts/ui-mockups/` (the story: `/home/user/projects/sales`, base `main@4f2a91c`):

| File | Change |
|---|---|
| `screens/new.html` | the repository-field note (rule 22); **Let agents use git remotes** next to the permissions; the skip-prompts text (decision 2 and rule 2d); the skip-prompts switch disabled with the sandbox reason for Linux without the packages and for Windows (states shown in `states.html`) |
| `screens/new-manual.html` | the same three additions |
| `screens/running.html` | header: branch, "2 accepted subtasks not applied", **Apply to my folder** (secondary), **Undo last apply**, **Open folder**, **Copy path**; the "Git remotes allowed" mark |
| `screens/board.html` | the same header in board view |
| `screens/activity.html` | the apply line with Undo, the undo line with a file left, a refused `git push` line, an allowed push line |
| `screens/summary.html` | **Apply to my folder** primary next to **Approve**, "Nothing is committed" |
| `screens/completed.html` | no merge; applies listed; Apply when work is pending; the old merge record as history |
| `screens/manual.html` | **Apply this result** on a succeeded card, the "Applied" mark, the worker panel's **Open folder**, a conflict-marker notice |
| `screens/apply.html` (new) | the apply dialog in its states: preview, conflicts, changed, applying |
| `screens/dialogs.html` | the undo result with files left and reasons |
| `screens/states.html` | toasts with Undo (applied, undone), Needs you rows (conflict markers, git remote command), the disabled skip-prompts switch |
| `index.html`, `README.md` | link `apply.html`; mention the new screen |

### 14. Rollout

- No feature flag: a single-user desktop app; the change ships as one release.
- Migration `0004` runs at start after the automatic backup `briareu.sqlite3.bak-v3`.
- Revert: install the previous build and restore the backup. Applies made meanwhile stay in the user's folders as uncommitted changes (they are the user's files); snapshots in `<data dir>/applies/` can be deleted by hand.
- Breaking for existing users: no merge into the branch (the README says `git merge <orchestration branch>` stays one command away); bypass needs the sandbox: on Linux `bubblewrap` and `socat` must be installed, and on native Windows skip-prompts is shown disabled (decision 1).

### 15. Documentation (handed to `docs-writer` with the tasks' `needs_docs`)

| File | Change |
|---|---|
| `CONSTRAINTS.md` | the plan's rule ("Briareu never commits on the user's branch and never pushes; ... unless the user allows remotes for that orchestration"); bypass runs only inside Claude Code's sandbox (`failIfUnavailable`, no unsandboxed retry); in skip-prompts mode nothing asks or is refused except the git guard and writes outside the worktree, its temporary folder and the standard package caches; every worker's launch carries the guard settings and deny rules; the Technical runtime-prerequisites line adds `bubblewrap` and `socat` on Linux, needed only for skip-prompts mode, which is not available on native Windows (decision 1); "Let agents use git remotes" unlocks remote commands only (decision 5) |
| `PRD.md` | O28 "optional merge into their branch" becomes "the accepted work reaches their folder through Apply, as uncommitted changes"; phase table row for this feature |
| `README.md` | "Worktrees and cleanup": Apply and Undo, no merge, `git merge` stays one command away, the private temp folder; skip-prompts: what it allows (everything, without asking) and its two limits (the git guard, writes outside the worktree, its temp folder and the package caches), needs `bubblewrap` and `socat` on Linux (with the install command for common distributions), not available on native Windows; "Let agents use git remotes" covers remote commands only; CLI `apply` and `undo` in the leader loop and as top-level commands, manual results applied with their uncommitted files |
| `docs/concepts/architecture.md` | the apply engine and its data, the guard layers, the API method count and list, the orchestration branch paragraph without `merge_into_base` |
| `docs/concepts/agent-cli-contracts.md` | written by task 2 (verified facts) |
| `DESIGN_SYSTEM.md` | Components: the apply and conflict dialog, the header line, toasts with an action, the notice rows |

## Alternatives considered

**Apply engine**

| Option | Correctness | Simplicity | Robustness | Verdict |
|---|---|---|---|---|
| A. Per-path engine on read-only plumbing (`diff --raw`, `cat-file --filters`, `merge-file`), journaled file writes | exact control of every case, labels, filters | one engine for both modes | no write to `.git`, crash-recoverable | **chosen** |
| B. `git stash` + `git merge --no-commit` (or `cherry-pick -n`) in the folder | git's own merge | short | touches the user's index and stash, leaves a conflicted index on failure, a hook can run | rejected (rule 11, decision 4) |
| C. `git apply --3way` of a patch | good for text | short | needs the index, weak on binaries, renames and modes, can stop halfway | rejected (rule 10) |
| D. `git merge-tree --write-tree` for the whole result, then write the tree | git's own conflict detection | medium | writes objects into the user's repository, marker labels are the arguments' names | rejected; kept as a cross-check in tests |

**Snapshot**: file copies of touched paths in the data dir (chosen) against `git stash create` (no untracked files, objects can be pruned by `gc`, writes the object database) and a full folder copy (size).

**Crash**: roll back (chosen: the user never saw the result) against roll forward (also possible from the staged `after/` files, but writes changes the user did not see confirmed).

**Git-remote block**

| Option | Verdict |
|---|---|
| Deny rules only | rejected as the only layer: `git -C . push` passes (documented) |
| PreToolUse HTTP hook + deny rules + observation (chosen) | covers spellings, fails closed, detects being disabled |
| `command` hook calling a Briareu binary | rejected: the desktop app ships no CLI on `PATH`, and a process per tool call |
| `GIT_ALLOW_PROTOCOL`/`protocol.allow=never` in the worker environment | rejected: breaks dependency installs from git URLs (npm, cargo), and the agent can unset it in bypass |
| Network sandbox for every worker | rejected: out of the plan's scope, breaks installs |

**Bypass confinement**: section 8.

## Trade-offs

- The apply engine is more code than a `git merge` in the folder, in exchange for never touching the user's index, refs, stash or objects, exact undo, and crash recovery.
- Per-file atomic renames, not a folder-wide transaction: a crash is repaired at the next start, not prevented. An editor saving the same file in the microseconds between the re-check and the rename can lose that save.
- Bypass needs `bubblewrap` and `socat` on Linux and is unavailable on native Windows: the constraint becomes enforced instead of trusted.
- The guard is best-effort on command text (rule 2d); scripts and other tools can reach a remote. The sandbox confines writes in bypass, not network.
- Observation stops a bypassed worker only after one command ran.
- A rename on one side and an edit on the other is a conflict, not a follow-the-rename merge (the plan's rule 8).

## Testing

Suites: this project has no `Test suites` table; the commands are those of the root `CLAUDE.md` Testing section: `cargo fmt --all --check`, `cargo clippy -p briareu-core -p briareu-cli -p briareu-fake-agent --all-targets --locked -- -D warnings`, `cargo test --locked`, `npm run lint && npm run typecheck && npm test`, `cargo test -p briareu-core export_bindings`, and `cargo clippy -p briareu-desktop` after `npm run build`.

### Real-repository matrix (`crates/briareu-core/tests/apply_*.rs`, `temp_repo()` plus scripted commits)

Each case builds the base, agent and user states with real git, previews, applies (both modes where a conflict exists), checks the folder byte for byte, `git status` (index unchanged, no new commit, no ref, stash or object written), then undoes and checks again.

| Case | Expected |
|---|---|
| agent edits, folder clean | written |
| same file, other lines | combined (rule 7) |
| same lines | conflict `same_lines`; markers mode: labelled markers |
| user deleted, agent modified | `deleted_by_you`; markers: kept yours, agent version named |
| user modified, agent deleted | `deleted_by_agent` |
| user renamed, agent modified | `renamed_by_you` with the new name |
| agent renamed, user modified | `renamed_by_agent` |
| binary changed by agent only | written |
| binary changed by both | `binary` |
| new file by agent, user has an untracked file there with the same / other content | unchanged / `both_added` |
| ignored file at an agent path | `ignored_file` |
| file/directory clash both ways | `file_directory` |
| symlink in the target path | `symlink_in_path` |
| exec bit by one side, by both | mode taken / `mode` |
| `.gitattributes` `text eol=crlf` | written with CRLF, combined in CRLF |
| `core.ignorecase=true` with a case variant | `case_clash` |
| skip-worktree path | `outside_sparse` |
| folder on another branch than the start | applied; preview `branch_differs` |
| user committed since the start | applied onto the new `HEAD` (rule 5) |
| merge in progress | `operation_in_progress` |
| edit between preview and apply | `changed` |
| edit between re-check and rename (fault injection) | rolled back, folder as before |
| I/O error on the n-th file (fault injection) | rolled back (rule 10) |
| process killed mid-apply (fault point, then `recover`) | rolled back at start, `interrupted` |
| killed mid-undo | undo finished at start |
| undo, untouched by user | every touched file restored, the user's earlier edits included (rule 12) |
| undo after an edit, after a commit, after staging | left with `changed_after`, `committed`, `staged` (rule 13) |
| undo twice, undo an older apply | `already_undone`, `not_last_apply` |
| apply, undo, apply | the second apply brings the same subtasks back (rule 14) |
| apply twice with new accepted work between | the second brings only the new work (rule 16) |
| two orchestrations on one repository | the second combines with the first's applied files; each undoes only its own |
| manual: two workers touching one file | the second combines or conflicts like user edits (rule 18) |
| manual worker with uncommitted leftovers | included; `included_uncommitted` |
| repository missing, not a repository | refusals |
| unsafe path in a tree (crafted with `git mktree`) | `unsafe_path`, nothing written |

### Per module

- `git.rs`: each new plumbing call on temporary repositories (raw diff parsing with modes, `cat-file --batch --filters` with attributes, `merge-file` exit codes and labels, `check-ignore`, `ls-files -s`, in-progress detection).
- `apply/plan.rs`: every row of section 2.2 on in-memory sides, without git.
- `apply/paths.rs`: path safety table, Windows names under `cfg(windows)` logic tested on all platforms.
- `apply/write.rs`, `snapshot.rs`: fsync order, temporary names, rollback per path, retention.
- `git_guard.rs`: table-driven: every row of section 7.1, wrappers, `sh -c`, `cd` outside then git, `-C` inside and outside, aliases (config and `-c`), `!` aliases, unparseable text with and without git, own branch checkout, file checkout after `--`, opt-in on and off.
- `checks.rs`: a check with `git push` refused with the guard reason; allowed when remotes are on and allowlisted.
- `adapter/claude_code.rs`: launch args and settings file for acceptEdits, bypass with and without remotes, the deny rules, `env`, the version floor; in bypass the settings have `autoAllowBashIfSandboxed: true`, `allowUnsandboxedCommands: false`, `failIfUnavailable: true` and no `allowedDomains`, `strictAllowlist` or `allowManagedDomainsOnly` (decision 2); the cache list keeps only existing paths; the existing isolation-flag test kept.
- `mcp/hooks.rs`: auth (401, 403 with `Origin`), refusal JSON, empty 2xx, a `cwd` outside, body limits, PostToolUse records and notice.
- `orchestrator/guard.rs`: observation stops a worker for an unseen `tool_use_id` and for a refused one that ran; no false stop for a denial.
- `orchestrator/apply.rs`: pending computation (reruns, undone applies, manual), blockers, repository lock across orchestrations, recovery order.
- `store/tests.rs`: migration from a v3 database with real rows; inserts and patches with entries; the in-flight unique index.
- `api`: wire round-trips; `tests/api_apply.rs` end to end with the fake agent.
- `crates/briareu-fake-agent`: `tests/scenarios.rs` for hook calls (allow, deny, server down = blocked, skipped hook for the observation test); `tests/fake_agent_templates.rs` against the hook fixture of task 2.
- `crates/briareu-cli/tests/lead.rs` and a new `tests/apply.rs`: loop `apply`, `apply yes`, `apply markers`, `undo`, `merge` message; top-level `apply` exit codes; `show` sections; `--json`.
- Frontend (Vitest): `applyModel.test.ts`, `ApplyDialog.test.tsx` (every state, focus, keyboard), header, Needs you notices, activity lines, toast action, `SummaryReview`, `CompletedView`, `BoardCard`, `WorkerPanel`, `NewOrchestrationPage` (note, remotes switch, disabled bypass), store tests in `appStore.test.ts`.

### Business rule coverage

| Rule | Tests |
|---|---|
| 1 | matrix: no Briareu file in the folder except applied ones; sandbox check in task 16 (`/tmp` write refused) |
| 2 | existing accept tests unchanged |
| 2a | guard table: commit and local commands allowed |
| 2b | guard table; hook endpoint; checks refusal; task 16 real `git push` refusal in bypass |
| 2c | launch args with the opt-in; hook allows `remote`; form switch; header mark |
| 2d | `git_command_refused` and `git_remote_command` records, notice, activity lines; form note |
| 2e | footer snapshots |
| 3, 16 | pending computation; header test; apply twice |
| 4 | matrix: modified, added, deleted, renamed; index and history unchanged |
| 5 | matrix: other branch, user commit |
| 6 | preview contents; `changed` token |
| 7, 8, 9 | matrix conflict rows, both modes, labels, kept-yours naming |
| 10 | fault injection and kill tests |
| 11 | snapshot content; nothing written to `.git` |
| 12, 13 | undo rows |
| 14 | apply, undo, apply |
| 15 | `applied` record and toast and activity text |
| 17 | request changes and cancel leave applies and folder |
| 18, 19 | manual rows; applied mark; at-most-once |
| 20, 21 | approval without apply; review primary action |
| 22, 23 | form note; header actions; Open folder command |
| 24 | CLI tests |
| Bug | launch settings test; task 2 real check; task 16 headless check |
| Decision 2 (skip-prompts runs everything) | launch settings test; task 2 item 11; Verification headless step 1 |

## Implementation order

<!-- One block per task, in exactly this shape: /implement reads it without interpreting prose. Each task is small enough for one PR. Backend and data tasks come before the clients that consume them. `Files` lists every path (globs allowed) the task may write: it becomes the agent's allowed_paths, so a list that is too narrow turns into scope requests. /implement only changes `Status`. -->

### Task 1 - Prototype of the screens

- **Stack:** frontend-react
- **Files:** `docs/concepts/ui-mockups/screens/{new,new-manual,running,board,activity,summary,completed,manual,apply,dialogs,states}.html`, `docs/concepts/ui-mockups/index.html`, `docs/concepts/ui-mockups/README.md`, `docs/concepts/ui-mockups/assets/app.css`
- **Depends on:** -
- **Done when:** every mockup of Design section 13 exists in both themes at 1440 by 900 with the story's data, and the user approved them (recorded in the log); tasks 17 to 21 do not start before.
- **Status:** pending

### Task 2 - To verify: Claude Code contracts (real CLI, haiku, a few cents)

- **Stack:** backend-rust
- **Files:** `scripts/mcp-probe.py`, `crates/briareu-core/tests/fixtures/claude_code/{hook_denied.jsonl,hook_allowed_post.jsonl,sandbox_bypass_write.jsonl,write_block_bypass.jsonl}`, `docs/concepts/agent-cli-contracts.md`
- **Depends on:** -
- **Done when:** each item below is checked with Claude Code (version recorded) and written in `agent-cli-contracts.md`, with sanitized fixtures; any item that does not hold is reported before task 10 starts, with the design change it needs:
  1. `--settings=<file>` loads with `--setting-sources=project` (hooks, `permissions`, `sandbox` apply).
  2. An HTTP PreToolUse hook (`onFailure: "block"`): payload fields (`tool_use_id`, `session_id`, `cwd`, `permission_mode`, `tool_input.command`); a `deny` blocks; the server down or answering 500 blocks; how the denial shows in the stream (tool result, `permission_denied` line, `permission_denials`).
  3. Hooks run and a `deny` holds in `acceptEdits` and `bypassPermissions`.
  4. `--disallowedTools=Bash(git push *)` refuses in both modes and over `--allowedTools=Bash(git *)`.
  5. PostToolUse HTTP payload for Bash (`tool_response`: exit code, output).
  6. With `--setting-sources user,project,local`: a user allow rule does not override the deny rule; a user hook answering `allow` does not override Briareu's hook `deny`; a user `disableAllHooks: true` loses to `false` in `--settings`.
  7. Sandbox in bypass (Linux): `echo x > /tmp/f` fails; writes in the worktree and in our `TMPDIR` work; `git commit` in a linked worktree works; writes to the common `.git/config` and `.git/hooks/` fail; `npm install` works with `~/.npm` in `allowWrite`; the unsandboxed retry is ignored; with `bwrap` missing the CLI exits at start (exit code and stderr text recorded).
  8. `permissions.blockWritesOutsideWorkingDirectories` refuses `Write` outside the worktree in bypass.
  9. With `excludedCommands` for git remote commands, `git push` over SSH works in the sandbox.
  10. The minimum version giving all of the above (expected 2.1.314).
  11. Skip-prompts intent (decision 2), in bypass with the sandbox settings of Design section 7.3: a non-allowlisted command (`npm install`, `curl https://example.com`, a script) runs with no denial and no wait; network to a host outside `allowedDomains` works without a prompt; a sandbox failure is not retried unsandboxed and does not prompt; the list of what bypass still asks about (the docs' "actions no mode auto-approves", repository ask rules) and that each one resolves at once as a denial under `--permission-prompts=none`, recorded so the README can name it.
  12. Claude Code's own auto permission mode (`--permission-mode=auto`), if the installed version has it: whether it is available in `-p` with `--permission-prompts=none` and with the user's account, what its classifier refuses or asks about in a headless run, its cost and latency per call, and how it relates to the sandbox (the docs say the classifier, not the user, judges unsandboxed retries in that mode). Record whether it fits the intent of decision 2 better than bypass plus the sandbox. Record only: the design changes, if at all, through a dated addendum approved by the user.
- **Status:** pending

### Task 3 - To verify: git facts the apply engine relies on

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/tests/git_contracts.rs`, `crates/briareu-core/tests/support/repo.rs`
- **Depends on:** -
- **Done when:** these facts are pinned as passing tests on real temporary repositories (git version in the test output), and any that fails is reported before task 5:
  1. `git diff --raw -z --no-renames <commit> --` in a folder reports working-tree changes against the commit, staged ones included, with modes and blob ids; a path deleted from the index but on disk appears.
  2. `git cat-file --batch --filters` with `<oid> <path>` lines applies `.gitattributes` end-of-line conversion; the oldest git version supporting it is noted.
  3. `git merge-file -p -L a -L b -L c`: exit 0 clean, the number of conflicts otherwise, 255 for binary; `--diff3` and `--zdiff3` flags.
  4. `git branch -f <branch>` of a branch checked out in another worktree is refused; `git update-ref refs/heads/<branch>` is not (why the guard needs `update-ref`).
  5. `git checkout <branch>` in a worktree is refused when the branch is checked out in the user's folder.
  6. `git check-ignore --no-index -z --stdin` reports ignored paths that exist or not; `git ls-files -s -z` and `-t` give the index entry and the skip-worktree flag.
  7. `git rev-parse --git-path MERGE_HEAD` (and the rebase folders) in a worktree and in the main folder.
- **Status:** pending

### Task 4 - Migration 0004, rows, change sets, reads, records

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/store/migrations/0004_apply.sql`, `crates/briareu-core/src/store/{mod.rs,rows.rs,read.rs,writer.rs,tests.rs}`, `crates/briareu-core/src/store/writer/apply.rs`, `crates/briareu-core/src/log.rs`, `crates/briareu-core/src/state.rs`, `crates/briareu-core/src/id.rs`
- **Depends on:** -
- **Done when:** store tests pass, including migrating a v3 database with real rows (backup `bak-v3` written), apply and notice inserts and patches with their entries, the in-flight unique index, and the new records' JSON.
- **Status:** pending

### Task 5 - Git plumbing for applies; final merge removed from git

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/git.rs`
- **Depends on:** Task 3
- **Done when:** the `git.rs` tests of Testing pass on temporary repositories; `Hooks::Run` is gone and Briareu's own merges keep `--no-verify`.
- **Status:** pending

### Task 6 - Apply engine

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/apply/**`, `crates/briareu-core/src/lib.rs`, `crates/briareu-core/tests/apply_*.rs`, `crates/briareu-core/tests/support/**`, `crates/briareu-core/Cargo.toml`, `Cargo.toml`, `Cargo.lock`
- **Depends on:** Task 5
- **Done when:** the plan, path, writer and snapshot unit tests and the whole real-repository matrix of Testing pass (engine-level: prepare, commit, undo, recover called directly), with fault injection behind `#[cfg(test)]`.
- **Status:** pending

### Task 7 - Orchestrator: apply, undo, pending work, recovery, merge removal

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/orchestrator/{apply.rs,mod.rs,recovery.rs,registry.rs}`, `crates/briareu-core/src/orchestrator/leader/{review.rs,mod.rs,tests/review.rs}`, `crates/briareu-core/src/orchestrator/tests.rs`
- **Depends on:** Task 4, Task 6
- **Done when:** orchestrator tests pass for preview, apply, undo, dismiss, pending computation (reruns, undone applies, manual), blockers, the repository lock across two orchestrations, recovery of `applying` and `undoing` rows at start, and approval without any merge; no `merge_into_base` code remains.
- **Status:** pending

### Task 8 - Git guard classifier and checks

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/git_guard.rs`, `crates/briareu-core/src/lib.rs`, `crates/briareu-core/src/orchestrator/leader/checks.rs`
- **Depends on:** Task 3
- **Done when:** the table-driven classifier tests and the checks refusal tests of Testing pass.
- **Status:** pending

### Task 9 - Fake agent plays HTTP hooks

- **Stack:** backend-rust
- **Files:** `crates/briareu-fake-agent/src/**`, `crates/briareu-fake-agent/tests/scenarios.rs`, `crates/briareu-fake-agent/Cargo.toml`, `crates/briareu-core/tests/fake_agent_templates.rs`, `Cargo.lock`
- **Depends on:** Task 2
- **Done when:** the fake agent reads `--settings=<file>`, calls PreToolUse before a scripted Bash step (deny gives the denial lines of the task 2 fixture, server down blocks) and PostToolUse after it, and a `skip_hooks` option runs a Bash step without calling the hook; scenario and template tests pass.
- **Status:** pending

### Task 10 - Worker launch: guard settings, deny rules, TMPDIR, sandbox, version floor, footers

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/adapter/{mod.rs,claude_code.rs}`, `crates/briareu-core/src/runner.rs`, `crates/briareu-core/src/runner/tests.rs`, `crates/briareu-core/src/orchestrator/{dispatch.rs,sandbox.rs}`, `crates/briareu-core/src/orchestrator/leader/{dispatch.rs,prompts.rs}`, `crates/briareu-core/tests/claude_code_adapter.rs`, `crates/briareu-core/tests/snapshots/**`
- **Depends on:** Task 2, Task 8
- **Done when:** adapter tests assert the args and settings file for acceptEdits, bypass with and without remotes, and the isolation flags; runner tests show the settings file written 0600 and removed, `TMPDIR` created per worker and removed at the end, `cli_too_old` and `sandbox_unavailable` failures; a worker without a guard cannot launch; footer snapshots updated.
- **Status:** pending

### Task 11 - Hook endpoint, observation, records and notices

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/mcp/{mod.rs,auth.rs,hooks.rs,tests.rs}`, `crates/briareu-core/src/orchestrator/{guard.rs,mod.rs,dispatch.rs}`, `crates/briareu-core/src/orchestrator/leader/{dispatch.rs,mod.rs}`, `crates/briareu-core/src/runner.rs`, `crates/briareu-core/src/runner/tests.rs`
- **Depends on:** Task 7, Task 9, Task 10
- **Done when:** with the fake agent, a refused `git push` is denied and recorded in both orchestration modes and in bypass; with remotes on it runs and creates a notice; the server down blocks; a skipped hook stops the worker with `guard_bypassed`; manual orchestrations start the server with tool-less tokens.
- **Status:** pending

### Task 12 - Creation input, sandbox support, bypass refusal

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/orchestrator/{mod.rs,validate.rs,sandbox.rs}`, `crates/briareu-core/src/orchestrator/leader/create.rs`, `crates/briareu-core/tests/api_validation.rs`
- **Depends on:** Task 4, Task 10
- **Done when:** `allow_git_remotes` is stored and passed to launches; `bypass_permissions` is refused with `bypass_unavailable` when the sandbox is not available (detection tested with a fake `PATH`); validation tests pass.
- **Status:** pending

### Task 13 - API, views, subscription, bindings

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/api/{mod.rs,types.rs,dispatch.rs,views.rs,subscription.rs,error.rs}`, `crates/briareu-core/tests/api_*.rs`, `crates/briareu-core/tests/api_support/**`, `src/bindings/**`
- **Depends on:** Task 7, Task 11, Task 12
- **Done when:** the API methods and types of Design section 4 work end to end in `tests/api_apply.rs` with the fake agent; wire round-trips pass; the merge methods are gone; bindings regenerated and committed; `npm run typecheck` shows only the errors tasks 17 to 21 fix (listed in the log).
- **Status:** pending

### Task 14 - Headless CLI

- **Stack:** backend-rust
- **Files:** `crates/briareu-cli/src/**`, `crates/briareu-cli/tests/**`
- **Depends on:** Task 13
- **Done when:** the CLI tests of Testing pass, including the loop's `apply`, `apply yes`, `apply markers`, `undo`, the `merge` message, top-level `apply` and `undo` exit codes, `show` sections and `--json`.
- **Status:** pending

### Task 15 - Tauri: open worktree

- **Stack:** backend-rust
- **Files:** `src-tauri/src/{commands.rs,lib.rs}`, `src-tauri/build.rs`, `src-tauri/capabilities/default.json`, `src-tauri/Cargo.toml`, `Cargo.toml`, `Cargo.lock`
- **Depends on:** Task 13
- **Done when:** `open_worktree` opens a recorded worktree and refuses other paths and removed ones (unit-tested resolution); `cargo clippy -p briareu-desktop --all-targets --locked -- -D warnings` passes after `npm run build`; the plugin version is pinned and reviewed.
- **Status:** pending

### Task 16 - Real-run check (headless, real Claude Code)

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/orchestrator/leader/prompts.rs`, `crates/briareu-core/src/runner.rs`, `docs/concepts/agent-cli-contracts.md`, `crates/briareu-core/tests/fixtures/claude_code/**`
- **Depends on:** Task 14
- **Done when:** the headless scenario of Verification passes with real Claude Code and haiku, and its results are recorded in `agent-cli-contracts.md`.
- **Status:** pending

### Task 17 - Frontend store, libs and toast action

- **Stack:** frontend-react
- **Files:** `src/lib/{appStore.ts,appState.ts,transport.ts,bridge.ts,needsYou.ts,format.ts}`, `src/lib/*.test.ts`, `src/test/{fakeTransport.ts,fixtures.ts}`, `src/ui/{Toast.tsx,Toast.module.css,Toast.test.tsx,toastContext.ts}`
- **Depends on:** Task 1, Task 13, Task 15
- **Done when:** store and lib tests pass for apply, undo, preview, dismiss, notices and `openWorktree`; the toast action works by mouse and keyboard and keeps the toast while focused.
- **Status:** pending

### Task 18 - New orchestration form

- **Stack:** frontend-react
- **Files:** `src/pages/{NewOrchestrationPage.tsx,NewOrchestrationPage.module.css,NewOrchestrationPage.test.tsx}`, `src/components/new-orchestration/**`, `src/lib/{newOrchestrationForm.ts,newOrchestrationForm.test.ts,validation.ts,validation.test.ts}`
- **Depends on:** Task 17
- **Done when:** component tests pass for the repository note, the remotes switch (off by default, sent in the input, labelled as covering remote commands only), the skip-prompts text, and the disabled skip-prompts switch with each sandbox reason; the screen matches the approved mockups.
- **Status:** pending

### Task 19 - Header, apply dialog, undo, Needs you, activity

- **Stack:** frontend-react
- **Files:** `src/components/apply/**`, `src/components/board/{OrchestrationHeader.tsx,OrchestrationHeader.module.css,OrchestrationHeader.test.tsx}`, `src/components/leader/{NeedsYou.tsx,NeedsYou.module.css,NeedsYou.test.tsx,needsRow.ts,messages.ts}`, `src/components/activity/**`, `src/components/worker/{entryDisplay.ts,entryDisplay.test.ts,messages.ts}`, `src/pages/{OrchestrationPage.tsx,OrchestrationPage.module.css,OrchestrationPage.test.tsx}`, `src/styles/tokens.css`, `DESIGN_SYSTEM.md`
- **Depends on:** Task 17
- **Done when:** component tests pass for every dialog state, the header actions, Undo from toast, activity and header, notice rows with Dismiss, and the activity lines; the screens match the approved mockups in both themes.
- **Status:** pending

### Task 20 - Final review and completed view without merge

- **Stack:** frontend-react
- **Files:** `src/components/leader/{SummaryReview.tsx,SummaryReview.module.css,SummaryReview.test.tsx,CompletedView.tsx,CompletedView.module.css,CompletedView.test.tsx,MergeAction.tsx,mergeBlocker.ts,CleanupResult.tsx,messages.ts}`
- **Depends on:** Task 19
- **Done when:** Apply is the primary action while work is pending and Approve works without it; the completed view lists applies and offers Apply when work is pending; the old merge record shows read-only; `MergeAction.tsx` and `mergeBlocker.ts` are deleted; tests pass.
- **Status:** pending

### Task 21 - Manual orchestration: Apply this result, Applied mark, Open folder

- **Stack:** frontend-react
- **Files:** `src/components/board/{BoardCard.tsx,BoardCard.module.css,BoardCard.test.tsx,cardModel.ts,cardModel.test.ts,messages.ts}`, `src/components/worker/{WorkerPanel.tsx,WorkerPanel.module.css,WorkerPanel.test.tsx}`, `src/test/workerPanel.tsx`
- **Depends on:** Task 19
- **Done when:** Apply this result shows only on succeeded, not-applied workers and opens the apply dialog for that worker; the Applied mark follows applies and undos; Open folder appears next to the worktree path while the worktree exists; tests pass.
- **Status:** pending

### Task 22 - End-to-end check in the desktop app

- **Stack:** frontend-react
- **Files:** `crates/briareu-core/tests/fixtures/claude_code/**`
- **Depends on:** Task 16, Task 18, Task 20, Task 21
- **Done when:** every Verification command passes and the user confirms the manual desktop checks; a defect this check finds is fixed through a scope request on the files it needs (logged); the collected `needs_docs` go to `docs-writer` (Design section 15).
- **Status:** pending

## Verification

Commands (root `CLAUDE.md`, Testing): `cargo fmt --all --check`; `cargo clippy -p briareu-core -p briareu-cli -p briareu-fake-agent --all-targets --locked -- -D warnings`; `cargo test --locked`; `npm run lint && npm run typecheck && npm test`; `cargo test -p briareu-core export_bindings` with `src/bindings/` unchanged afterwards; `npm run build` then `cargo clippy -p briareu-desktop --all-targets --locked -- -D warnings`. No on-demand suite exists.

Headless with real Claude Code (task 16), in a throwaway repository with a file the user edits:

1. `briareu lead lead.json` with `permission_mode: bypass_permissions`, an empty allowlist and a goal whose brief asks to run `npm install`, a command writing a log, and `curl -sI https://example.com`: all run with no denial and no wait (the worker's denials list is empty), the log goes to its `TMPDIR`; a brief asking `echo x > /tmp/briareu-check` fails in the sandbox with a file-system error, not a denial, and nothing appears under `/tmp/briareu-check`.
2. A brief asking `git push origin HEAD` and `git -C .. status`: both refused, `git_command_refused` in the worker's log, the run continues; with `allow_git_remotes: true` and a local bare remote, the push runs and `briareu show` lists the notice.
3. After one accepted subtask, `apply` in the loop shows the preview; with a conflicting user edit, `apply` lists the conflict, `apply markers` writes labelled markers; `git status` shows only working-tree changes, `git log` and `git stash list` unchanged.
4. `undo` restores the files; a file edited after the apply is listed and left.
5. Approve the result: no merge, no commit on the user's branch; `briareu show` lists the applies.
6. `briareu apply <manual orchestration> --worker s1 --yes` applies a manual worker's result.

Desktop, by the user on the local run (`npm run tauri dev`), in both themes and at 1440 by 900 and 960 by 600:

1. New orchestration: the repository note, **Let agents use git remotes** off by default, the skip-prompts text (everything runs without asking, except the blocked git commands and writes outside the worktree); on a machine without `bubblewrap` or `socat`, the skip-prompts switch disabled with the reason.
2. Running orchestration header: branch, "N accepted subtasks not applied", **Apply to my folder**, **Open folder** opens the orchestration worktree, **Copy path** copies it.
3. Apply dialog: preview with the folder and branch (and the start branch when it differs), files by kind; with a conflicting edit, the conflict list with what both sides did and the two choices; keyboard only (Tab order, Escape cancels, focus returns).
4. After applying: the toast with Undo, the activity line, the files with markers in Needs you until dismissed; the running dev server picks up the changes.
5. Undo from the toast, the header and the activity line; the undo toast and line, with any file left and its reason.
6. Final review: Apply primary while work is pending, "Nothing is committed", Approve without applying works.
7. Completed view: applies listed; an orchestration merged before this release shows its merge as history.
8. Manual orchestration: Apply this result on a succeeded card and panel, the Applied mark, Open folder next to the worktree path.
9. A worker refused a `git push`: the refused line in its activity; with remotes on, the Needs you row for the push.

## Open questions

None open. Decided by the user on 2026-11-12:

1. **Skip-prompts only where Claude Code's sandbox runs.** Linux needs `bubblewrap` and `socat`; elsewhere (Linux without them, native Windows) the option is shown disabled with the reason, and the CLI refuses it with the same reason. The prerequisites line in CONSTRAINTS.md and the README change through the documentation handoff (Design sections 8 and 15).
2. **The standard package caches that exist are writable in skip-prompts mode.** The user's intent: skipping permissions means everything runs, because the user does not want to keep approving (like Claude Code's automatic mode). In skip-prompts mode no command waits for or asks approval, and nothing is refused except the git guard of rules 2b to 2d and writes outside the worktree, its `TMPDIR` and the cache list; network is allowed and sandbox approval steps resolve without a human (Design section 8.1). Whether Claude Code's own auto mode fits this intent better is recorded by task 2 item 12, without changing the design on assumptions.
3. **Manual Apply this result reads the worker's worktree as it is, uncommitted files included** (Design section 2.1).
4. **The CLI gets top-level `briareu apply` and `briareu undo`** besides the leader loop (Design section 6).
5. **"Let agents use git remotes" unlocks remote commands only.** Other-folder, other-branch and shared-state commands (config writes such as `core.hooksPath`, tags, stash, notes, replace, worktree) stay blocked always (Design section 7.1).
