# Apply the work to my folder: technical design

- **Date:** 2026-11-12
- **Status:** In progress (approved 2026-11-12)
- **Plan:** [plan.md](plan.md)
- **Implementation log:** [log.md](log.md)
- **Also fixes:** [A worker in bypass mode writes files outside its worktree](../../backlog/bugs/2026-11-10-bypass-worker-writes-outside-worktree.md) (brought into this feature by the user on 2026-11-12)
- **Addenda:** [2026-11-13: sandbox findings of task 2](#addendum-2026-11-13-sandbox-findings-of-task-2-worker-tmpdir-shared-git-retry-ssh-ask-rules), [2026-11-14: see the code of the changes](#addendum-2026-11-14-see-the-code-of-the-changes)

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

Addendum 2026-11-14 (code diffs and the conflict-markers confirmation, Design 16): a new core module `diff/` computes one-column diffs; the apply engine keeps the versions its preview judged; the orchestrator caches them per preview token and resolves worker and branch diffs (migration `0006` records each worker's result commit); the API gains `get_apply_diff` and `get_change_diff` and makes conflict markers a confirmation bound to the preview; the CLI prints diffs (`diff` in the leader loop, `briareu show --diff`); Tauri gains `open_repository_folder`; the frontend gains a shared diff viewer used by the apply dialog (with a new "Apply with conflict markers?" step), the worker panel and the final review. The worker and branch file lists detect renames (Design 16.11), and the leader brief says Briareu never merges (Design 16.12).

## Background

Addendum 2026-11-14: the plan's addendum "see the code of the changes" adds decisions 11 to 16 and rules 25 to 57, and tightens rule 9 (applying with conflict markers is never one click) and rule 24 (the CLI's conflict choice is its own command, and the CLI prints diffs). They are implemented in Design 16; where the paragraph below says "opt-in conflict-marker mode", that mode now needs the explicit confirmation of Design 16.6.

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
- Claude Code's **sandbox** confines Bash commands and their children: writes go only to the working directory, `$TMPDIR` and `allowWrite` paths. In a linked worktree the shared `.git` directory stays writable except `hooks/` and `config` (task 2 wrote the user's `HEAD`, `packed-refs` and new refs from the sandbox), so the sandbox alone does not protect repository metadata; section 8.2 narrows it (addendum 2026-11-13). `failIfUnavailable` makes the CLI exit instead of running unsandboxed, and with `allowUnsandboxedCommands: false` a call with `dangerouslyDisableSandbox: true` is accepted without a prompt but still runs sandboxed (task 2). It needs `bubblewrap` and `socat` on Linux, uses Seatbelt on macOS, and does not run on native Windows. It does not cover the file tools, hooks or MCP servers.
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
                             |   run/<worker id>-<attempt>.settings.json (0600)
                             |   run/<worker id>-<attempt>.refs.json     (0600, section 8.2)
  git object db  <-- read only by Apply (no object is ever written there by Apply)

~/.config/briareu/tmp/<8-char orchestration id>/<8-char worker id>/   (worker TMPDIR, section 7.3)
```

Addendum 2026-11-13: the worker `TMPDIR` moved out of the data dir to a short root under the home folder (section 7.3), because the sandbox's socket paths limit its length.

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

Addendum 2026-11-14: the third label becomes deterministic so the preview can show the exact file: `Briareu <orchestration short id>` for a leader orchestration and `Briareu <orchestration short id> <task slug>` for **Apply this result** (it was `Briareu <apply short id>`, unknown until the apply). `prepare` now reads `merge.conflictStyle` and uses the same label, so the markers it computes are byte for byte what `stage` writes (Design 16.2). Conflict markers are written only after the confirmation of Design 16.6.

#### 2.4 Preview and token (rule 6)

`prepare` returns a preview and a **token**: SHA-256 of `B`, the agent identity (`to_commit`, or for a manual worktree the sorted `(path, sha256)` of `P_A`), the folder's `HEAD`, the sorted `P_U` paths, and the content hash of every path in `P_A` that is also in `P_U` or checked in the folder. `apply` recomputes everything under the repository lock; a different token returns `changed` with the new preview, so the user always confirms what will happen (edits to unrelated files do not invalidate it).

Addendum 2026-11-14: the token also hashes the conflict style and the marker label (a changed `merge.conflictStyle` changes the markers, so it invalidates the preview). `prepare` and the `changed` and `conflicts` outcomes also return the file versions the preview judged (`PreviewFiles`, Design 16.2), which the orchestrator keeps per token for the preview's diffs (Design 16.5). A conflict-markers confirmation is bound to the token (Design 16.6).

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

Addendum 2026-11-13: the repository check after each worker adds migration `0005_repository_notices.sql` (notice kinds `repository_changed` and `repository_unchecked`), the records `repository_changed` and `repository_unchecked`, and the `NoticeBody` fields `refs`, `head` and `message`. They are specified in section 8.2.

Addendum 2026-11-14: migration `0006_worker_result.sql` adds `workers.result_commit` and `workers.result_uncommitted`, filled by the runner after each worker, so a worker's diff survives its worktree (Design 16.4). The confirmation of conflict markers needs no store change: the `apply_prepared` record gains `conflicts_confirmed_at: Option<u64>` (additive, `#[serde(default)]`), and `applies.mode = 'conflict_markers'` is written only for a confirmed preview that had conflicts, with `created_at` set to the moment the core received the confirmation (Design 16.6).

### 4. Core API (`api/`)

New and changed methods (`ApiRequest`/`ApiResponse` in `api/dispatch.rs`, typed methods in `api/mod.rs`, types in `api/types.rs`, all `#[derive(TS)] #[ts(export)]`):

| Method | Params | Result | Errors |
|---|---|---|---|
| `preview_apply` | `{ orchestration_id, worker_id?: WorkerId }` (`worker_id` required in manual mode, refused in leader mode) | `ApplyPreview` | `not_found`, `apply_blocked { blocker }`, `git_timeout` |
| `apply` | `{ orchestration_id, worker_id?, token, conflict_markers: bool }`. Addendum 2026-11-14: `conflict_markers: Option<MarkersConfirmation>` (`{ with_markers: u32, keep_yours: u32 }`, the counts the confirmation named), Design 16.6 | `ApplyOutcome`: `{ outcome: "applied", apply: ApplyView }` or `{ outcome: "changed", preview }` (token stale, nothing written) or `{ outcome: "conflicts", preview }` (conflicts and `conflict_markers` false, nothing written) | as above, plus `apply_failed { apply: ApplyView }` (rolled back); addendum 2026-11-14: `invalid_input` when the confirmation's counts do not match the preview |
| `get_apply_diff` (addendum 2026-11-14) | `{ orchestration_id, worker_id?, token, path, whole_file: Option<ApplyDiffView> }` | `ApplyFileDiff` (Design 16.7) | `not_found` (path not in that preview), `preview_expired`, `invalid_input` |
| `get_change_diff` (addendum 2026-11-14) | `{ orchestration_id, source: ChangeSource, path, whole_file: bool }` | `ChangeDiff` (Design 16.7) | `not_found` (worker, summary, or path not in its list), `conflict` (the worker has not ended), `git_timeout` |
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
- `NoticeView { id, kind, worker_id, apply_id, files: string[], command: Option<String>, reach: Option<GitReach>, created_at, dismissed_at }`. Addendum 2026-11-13: `kind` gains `repository_changed` and `repository_unchecked`, and the view gains `refs: RefChange[]`, `head: Option<HeadChange>`, `message: Option<String>` (section 8.2).
- `OrchestrationSummary` gains `allow_git_remotes: bool`, `orchestration_worktree: Option<String>` (until the clean-up removes it), `apply: ApplyStatus { pending_subtasks: u32, pending_results: u32, in_flight: bool, last: Option<ApplyBrief>, undoable_apply_id: Option<ApplyId> }`; `NeedsUser` gains `notices: u32` (also in manual mode, where it was always empty). `merge: Option<MergeRecord>` stays, documented as history.
- `OrchestrationDetail` gains `applies: ApplyView[]` (newest last) and `notices: NoticeView[]` (open ones and the last 50 dismissed).
- `WorkerView` gains `applied_by: Option<ApplyId>` (manual), `worktree_exists: bool` (a stat on read, for Open folder).
- Addendum 2026-11-14: `ApplyPreview` gains `as_of: u64` (when the preview was computed, rule 41); `ApplyConflict` gains `resolution: markers | keep_yours` and `agent_version: Option<String>` (where the agents' version can be taken from, rule 53); `ApplyView` gains `conflicts_confirmed_at: Option<u64>` (rule 56); the diff types are in Design 16.7; new error code `preview_expired`.

Subscriptions: `applies` and `notices` rows change only with an entry, so the cursor catch-up already covers them; `subscription.rs` recomputes the summary of an orchestration when one of its applies or notices changes (as for workers). JSON round-trip tests for every new type (`tests/api_wire.rs`). Bindings: `cargo test -p briareu-core export_bindings`, committed under `src/bindings/`.

### 5. Orchestrator (`orchestrator/apply.rs`, new)

- `preview_apply`, `apply`, `undo_apply`, `dismiss_notice` on `Orchestrator`, working straight from the database and git (like today's `merge_status`), so they work with or without a conductor and after completion. Each takes `registry().repo_lock(repo)` for the whole prepare, commit or undo, so two orchestrations on one repository never write at once (edge case "Two orchestrations"). Git calls are bounded by `timing.git_timeout`; the file writes are not (they are local I/O).
- `recovery.rs`: `apply::recover` for rows in `applying` and `undoing` before the conductors resume; recovery entries go through the writer like other recovery records.
- `leader/review.rs`: `merge_blocker`, `merge_status`, `merge_into_base`, `MergeBlocker`, `MergeStatus`, `MergeResult` and `goal_title` removed; the approval and clean-up stay (rule 20). `Hooks` and `Git::merge_branch`'s `Hooks::Run` variant go; Briareu's own merges into the orchestration branch keep `--no-verify`.
- The final review's text and the approval do not depend on applies (rule 21: approving without applying is allowed).
- Requesting changes, rejecting a replan and cancelling do nothing to applies or the folder (rule 17).
- Addendum 2026-11-14: `preview_apply` and the `changed` and `conflicts` outcomes of `apply` store the preview's file versions in the preview cache (`orchestrator/diff.rs`); `get_apply_diff` and `get_change_diff` read diffs without the repository lock and write nothing (Design 16.5); `apply` checks the conflict-markers confirmation (Design 16.6).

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
| leader loop `diff <number or path> [whole]` (addendum 2026-11-14) | one file of the last printed preview, from that preview (rule 57): for a conflict, your change, the agents' change and, for a text conflict, the file with conflict markers; keeps the preview, so `apply yes` or `apply markers` still confirm it (Design 16.8) |
| `briareu show <orchestration> --diff <what> [--file <path>] [--whole] [--json]` (addendum 2026-11-14) | the diff of a worker's result, an accepted subtask or the orchestration branch, one file or all of them (rule 57, Design 16.8) |

Addendum 2026-11-14 (rules 24 and 55, checked against task 14 in Design 16.6): the loop's `apply yes` and `briareu apply --yes` already write nothing while conflicts remain, and only `apply markers` or `--yes --conflict-markers` write markers; they now send the confirmation counts of the preview they printed, the preview prints its conflicts in the two groups "Get conflict markers" and "Keep your version", and `apply markers` on a preview without conflicts is refused.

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
| **Sandbox** (bypass only, section 8) | writes outside the worktree by any command, including `.git/config` and `.git/hooks` of the shared repository; with the `denyWrite` list of section 8.2, writes to the paths it lists (the user's `HEAD`, `packed-refs`, tags, branch refs and other worktrees' admin folders that exist at launch). Not new refs, not `objects/` (addendum 2026-11-13) | bypass |
| **Repository check** after each worker (section 8.2, addendum 2026-11-13) | ref and `HEAD` changes outside the orchestration's namespace that the guard and the deny-list did not stop (a new ref, a shell redirect into `.git`, an allowlisted script); detection after the fact, not prevention | every worker |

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
                 "filesystem": { "allowWrite": ["<existing package caches>"],
                                 "denyWrite": ["<the deny-list of section 8.2>"] },
                 "excludedCommands": ["git push *", "git pull *", "git fetch *", "git clone *", "git ls-remote *", "git submodule *"] }
  }
  ```

  `sandbox` is present only with `bypass_permissions`; `excludedCommands` only when remotes are allowed (SSH remotes cannot pass the sandbox proxy; excluded commands still go through the hook and the permission flow). `blockWritesOutsideWorkingDirectories` is set for every worker. Addendum 2026-11-13: `SandboxSpec` gains `deny_write: Vec<PathBuf>`, filled by the runner at launch from section 8.2 and written as `sandbox.filesystem.denyWrite`. `excludedCommands` was verified with a stand-in `ssh` only (task 2 item 9): a plain `git push origin wk` left the sandbox; an env-prefixed or compound command (`FOO=1 git push`, `cd x && git push`) may not match the pattern and then stays sandboxed and fails closed (the proxy refuses SSH).
- `env` (addendum 2026-11-13, replaces `<data dir>/tmp/<short id>/<worker id>/`): `TMPDIR`, `TMP` and `TEMP` = `<temp root>/<8-char orchestration id>/<8-char worker id>/`, where `<temp root>` is `OrchestratorConfig.temp_root` (`CoreConfig.temp_root`), default `<home>/.config/briareu/tmp` (the user's choice, the same path on Linux and macOS; `<home>` from `std::env::home_dir`; on Windows `%USERPROFILE%\.config\briareu\tmp`). It is outside the worktree, so scratch files never show up as changes, and private per worker, so two workers never share `/tmp/lint.log`. The sandbox's writable `$TMPDIR` is this folder (inside the sandbox the CLI uses `<TMPDIR>/claude-<uid>`).
  - **Length check, sandboxed workers only.** The sandbox opens unix sockets under `$TMPDIR`; a path longer than the limit makes every Bash call fail (task 2: 75 bytes works, 76 fails on Linux). The limit is a constant in `orchestrator/sandbox.rs`: **75 bytes on Linux** (measured), **71 on macOS** (derived from its 104-byte `sun_path` against Linux's 108, not measured). The suffix after the home folder is 38 bytes, so a home folder of up to 37 bytes fits. When the home path is too long, the runner falls back, in order, to `$XDG_RUNTIME_DIR/briareu/<orch8>/<worker8>/` (only when the variable is set, absolute, a directory owned by the user) and `/tmp/briareu-<uid>/<orch8>/<worker8>/` (`/tmp/briareu-<uid>` created 0700 when missing; when present it must be a real directory, not a symlink (`lstat`), owned by the user's uid, mode 0700, else it is not used). If no root fits, the worker fails at start with `sandbox_unavailable` and the message "The private temporary folder path is too long for Claude Code's sandbox (`<path>`, limit `<n>` bytes)". Non-sandboxed workers always use `<temp root>`.
  - **Lifecycle.** The runner creates both levels 0700 before launch, writes `<temp root>/<orch8>/.owner` (the canonical data dir, so several data dirs, tests included, never sweep each other's folders), and removes the worker folder (`remove_dir_all`, which does not follow symlinks) after the final transition. The orchestration folder is not removed at worker end (a sibling may be creating its folder); the startup sweep removes, under each of the three roots that exists, a worker folder whose `.owner` is this data dir and whose worker is not active, an orchestration folder left empty, and an orchestration folder whose `.owner` names a data dir that no longer holds `briareu.sqlite3`. Folders owned by another live data dir are left alone.
  - **`BRIAREU_TMP_ROOT`** (the user's answer, 2026-11-13): the CLI and the desktop app honor it like `BRIAREU_DATA_DIR` and pass it as `CoreConfig.temp_root`; unset or empty means the default above. Unlike the data dir, the value must be an absolute path (a `TMPDIR` is resolved by every child process, whatever its working directory): a relative one is refused at start, by the CLI with an input error naming the variable (exit 1) and by the desktop app through the same startup error path as an unusable data dir. The CLI reads it in `data_dir.rs` (`resolve_tmp_root`) and sets it in `session.rs::open`, which every command that opens the core goes through; the desktop app reads it in `src-tauri/src/data_dir.rs` and sets it in `lib.rs` before `Briareu::open`. The core itself never reads the environment.
  - No test touches the real home: core test helpers (`orchestrator/tests.rs`, `orchestrator/leader/tests.rs`, `runner/tests.rs`, `tests/api_support/`) set `temp_root` under their own temporary directory, and the CLI test support (`crates/briareu-cli/tests/cli_support/`) sets `BRIAREU_TMP_ROOT` to a temporary folder on every spawned `briareu` command, next to its handling of `BRIAREU_DATA_DIR`.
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
- Addendum 2026-11-13: the sandbox can also fail after start, on every Bash call, when it cannot create its bridge sockets (task 2: `Sandbox is required but failed to initialize: Failed to create bridge sockets after 5 attempts...`; the run would go on as a string of failed commands). In a sandboxed worker, the first `Bash` tool result with `is_error: true` whose text contains both `failed to initialize` and `bridge sockets` makes the runner stop the worker (the same stop path as its other self-stops) with `failed(sandbox_unavailable)` and the message "Claude Code's sandbox could not start in this worker (bridge sockets under `<TMPDIR>`)". The match is on the tool result, case-insensitive, and only for sandboxed workers.
- Addendum 2026-11-13: the sandbox does **not** protect the shared repository's metadata on its own (section 8.2 says what is restricted, what is checked after each worker, and what stays open).
- `SandboxSupport` detection (`orchestrator/sandbox.rs`), no process started: macOS `available`; Linux `available` when `bwrap` and `socat` are on `PATH`, else `missing { packages }`; Windows `unsupported_platform`.
- Where the sandbox cannot run, the New orchestration form shows the skip-prompts option disabled with the reason ("Needs bubblewrap and socat" on Linux, "Not available on Windows"), and the CLI refuses it with the same reason (decision 1).
- `allowWrite`: the package caches that exist among `~/.npm`, `~/.cache`, `~/.cargo/registry`, `~/.cargo/git`, `~/go/pkg/mod`, `~/.m2/repository`, `~/.gradle/caches`, `~/.local/share/pnpm`, and `~/Library/Caches` on macOS, so installs work in bypass (decision 2). The list is a constant in `orchestrator/sandbox.rs`; paths that do not exist at launch are left out (Linux ignores them anyway).
- `acceptEdits` workers are not sandboxed: redirects and file tools outside the worktree already need approval there and are denied by `--permission-prompts=none`; they get the private `TMPDIR` and the write block.

#### 8.1 What skip-prompts means (decision 2)

The user's intent: when the user skips permissions, everything runs, because the user does not want to keep approving (like Claude Code's automatic mode). So in a bypass worker **no command waits for approval or asks for it, and nothing is refused except two things on purpose**:

1. the guard of rules 2b to 2d (remote commands while the opt-in is off; other-folder, other-branch and shared-state commands always), which the plan says holds even when prompts are skipped;
2. writes outside the worktree, its `TMPDIR` and the cache list: the sandbox boundary that fixes the bug. These fail as ordinary file-system errors inside the command (`Read-only file system` or `Operation not permitted`), not as approval requests. The shared `.git` is the part the sandbox leaves writable; the `denyWrite` list of section 8.2 makes the user's `HEAD`, `packed-refs`, tags, existing branches and other worktrees read-only the same way, and leaves what the worker's own commits need (addendum 2026-11-13).

How the sandbox stays out of the way otherwise:

| Possible obstacle | How it is resolved without a human |
|---|---|
| A command needs approval | `--permission-mode=bypassPermissions`: no approval. `autoAllowBashIfSandboxed: true`: sandboxed commands run without the sandbox's own approval step. |
| A command fails in the sandbox and Claude retries it unsandboxed (`dangerouslyDisableSandbox`) | `allowUnsandboxedCommands: false`: the retry parameter is accepted (no prompt, no denial, `permission_decision` `accept`/`config`/`mode`) but ignored, and the command runs sandboxed again (task 2, addendum 2026-11-13), so it never asks and never leaves the boundary. The command's failure reaches the model like any failed command. |
| Network to a host not in `allowedDomains` | No `allowedDomains`, no `strictAllowlist`, no `allowManagedDomainsOnly` in Briareu's settings: in `bypassPermissions` the proxy allows unlisted hosts without a prompt. `npm install`, `cargo fetch` and `curl` work. |
| SSH remotes with the opt-in on (SSH cannot go through the proxy) | `excludedCommands` for the git remote commands, only when remotes are allowed (section 7.3). Verified with a stand-in `ssh` only, not a real server, `ssh-agent` or `known_hosts`; an env-prefixed or compound command may not match and then stays sandboxed and fails closed (addendum 2026-11-13). |
| Anything left that bypass still asks about | `--permission-prompts=none` resolves it at once as a denial, listed in the worker's denials like today; nothing ever waits. Task 2 observed one kind: an `ask` rule in the repository's committed `.claude/settings.json`, refused at once as an `asyncAgent` denial (`permission_denied` line, `permission_denials` entry; the model does not retry). The docs' "actions no mode auto-approves" (for example `rm` of a critical path) were not run, so the README names the repository's ask rules as an example of what is still refused and does not claim a complete list (addendum 2026-11-13). |
| Briareu's hook | answers an empty 2xx for everything outside the guard, so the normal flow (bypass) continues; it answers within its 10 s timeout. |

The New orchestration form's skip-prompts text says this in one sentence next to the switch: everything runs without asking, except the git commands Briareu blocks and writes outside the worktree.

#### 8.2 Repository metadata: restrict and check (addendum 2026-11-13)

Task 2 found the shared `.git` writable from the sandbox except `config` and `hooks`: a shell redirect wrote the user's `HEAD`, `packed-refs` and new refs, and the git guard classifies git commands, not file writes. The user chose "restrict + check" on 2026-11-13: narrow what a sandboxed worker can write in the common `.git`, and check the repository's refs after every worker.

**Restrict (bypass workers; task 10).** At launch the runner builds `SandboxSpec.deny_write` (`orchestrator/sandbox.rs::deny_list`, git reads in `git.rs`):

- `G` = `git rev-parse --path-format=absolute --git-common-dir`, run in the user's folder.
- Ref storage: `git rev-parse --show-ref-format` (git 2.45 and later; a failure means the `files` backend, the only one older git has). With `reftable` the ref entries below are left out (layout not verified) and refs rest on the guard and the check; the worktree entries stay.
- `packed-refs`: when `G/packed-refs` is missing, the runner creates it empty under the repository lock, with `create_new` (never truncating one that appeared meanwhile; an empty file is a valid `packed-refs` for git). Reason: a `denyWrite` entry for a missing path makes it unreadable and breaks every git command in the worker (task 2).
- Entries, each only when the path exists at launch (`lstat`; a missing path is left out for the same reason):

| Entry | Kind |
|---|---|
| `G/HEAD` | file |
| `G/packed-refs` | file (created empty when missing, above) |
| `G/logs/HEAD` | file |
| `G/refs/tags` | directory |
| `G/worktrees/<name>` for every admin folder except the worker's own (`git rev-parse --absolute-git-dir` in its worktree) | directory |
| `G/refs/heads/<name>` for every loose branch ref file outside `refs/heads/briareu/` | file |
| `G/refs/heads/briareu/<short id>` for every other orchestration's worker-branch folder | directory |
| `G/refs/heads/briareu/<goal slug>-<short id>` for every orchestration branch, this orchestration's included | file |

Loose ref files are found by walking `G/refs/heads` (git's own listing mixes loose and packed refs, and only an existing file can be denied); packed refs are covered by the `packed-refs` entry. The list is the one the follow-up probe verified (fixture `sandbox_git_narrowed.jsonl`), plus the orchestration-branch files: the naming scheme (`briareu/<goal slug>-<short id>`, `slug.rs`) puts them outside `briareu/<short id>/`, so the verified categories would miss them; they use the same verified mechanism (an existing file), a worker never writes its orchestration branch, and Briareu's accept merges run outside the sandbox. Any other path needs a new probe first, because a wrong entry breaks git in the worker.

With the list, a write to a listed path fails as `read-only file system` (a rename over it: `Device or resource busy`), and `git update-ref` or `git branch -f` of a listed ref fails; `git add`, commits and `--amend` in the worktree still work (task 2). The user's own git commands in their folder run outside the sandbox, so the deny-list does not affect them (checked in task 16).

**What stays open** (stated in the README, section 15; never described as protected):

- a **new** ref anywhere under `refs/heads/`, and a branch or `briareu/<id>` folder created after launch: `refs/heads` itself cannot be denied without blocking the worker's own branch. The check reports them.
- `objects/`: writable, because git needs it for the worker's commits. A worker can add or remove object files there; this is neither blocked nor checked.
- an empty ref file left by a redirect that failed after the shell opened it (git then warns `ignoring broken ref`). The check reports it when git names it as broken.
- other files of the common `.git` outside the list (`FETCH_HEAD`, `ORIG_HEAD`, `info/`, `refs/remotes/`, `refs/notes/`, `refs/stash`, ...): writable; the refs among them are checked.
- workers that are not sandboxed (`acceptEdits`) get no deny-list: their commands need the allowlist, and the guard and the check apply to them.

**Check (every worker; task 11).** New module `orchestrator/repo_check.rs`, git reads in `git.rs`:

1. **Before.** Right before spawning the CLI, the runner reads a `RefSnapshot` in the user's folder: `git for-each-ref --format=%(refname)%00%(objectname)` (every ref, `GIT_OPTIONAL_LOCKS=0`), the broken refs git names on stderr (`ignoring broken ref <name>`), and `HEAD` (`git symbolic-ref -q HEAD`, or the oid from `git rev-parse -q --verify HEAD` when detached). It is written to `run/<worker id>-<attempt>.refs.json` (0600), so a crash does not lose it. A run that never spawned a process has no snapshot and no check.
2. **After.** When `run_worker` returns (`orchestrator/dispatch.rs` for manual workers, `orchestrator/leader/dispatch.rs` for leader workers), after the runner's own leftover commit, the orchestrator reads the snapshot again, bounded by `timing.git_timeout`.
3. **Compare**, ignoring: this orchestration's namespace (`refs/heads/briareu/<short id>/**` and its orchestration branch); refs the store records as branches of other orchestrations (`workers.branch`, `orchestrations.orchestration_branch`), which Briareu itself creates, moves and deletes while this worker runs; `refs/remotes/**` when the orchestration allows git remotes (an allowed fetch or push updates them, and the command already has its `git_remote_command` notice). Changes: `created` (only after), `moved` (oid differs), `deleted` (only before), `broken` (named broken after, not before), and `HEAD` (symbolic target or detached oid differs).
4. **Dedupe.** A change already reported by a `repository_changed` notice of this orchestration (same name, kind and `to`), dismissed or not, is dropped: overlapping workers see the same change.
5. **Write.** With changes left, one change set on the worker's log: a `repository_changed` record and a `repository_changed` notice. When the check cannot finish (a git error or timeout, an unreadable snapshot file), a `repository_unchecked` record and notice with the reason. The snapshot file is deleted afterwards.
6. **Recovery** (`recovery.rs`): at startup, each worker that recovery marks `interrupted(app_closed)` and has a `.refs.json` file is checked the same way (after = now), after the worker rows are settled; leftover `.refs.json` files of workers in a final state are then deleted.

The check cannot tell the user's own changes from the worker's: a commit or branch switch the user makes in their folder while a worker runs is reported too, so the notice says that Briareu did not make the changes, without blaming the worker. A worker that moves another orchestration's recorded branch is not reported (it looks like Briareu's own move); those branches that exist at launch are in the deny-list.

**Records** (`log.rs`, `OrchestratorRecord`, additive):

| Kind | Payload | Written when |
|---|---|---|
| `repository_changed` | `refs: RefChange[]`, `head: Option<HeadChange>` | the check after a worker found changes, with its notice |
| `repository_unchecked` | `reason` | the check could not finish, with its notice |

Types (`log.rs`, `#[derive(TS)] #[ts(export)]`): `RefChange { name, change: RefChangeKind, from: Option<String>, to: Option<String> }` (`name` the full ref name, oids in full, `None` for the side that does not exist); `RefChangeKind`: `created`, `moved`, `deleted`, `broken`; `HeadChange { from, to }` (a full ref name for a symbolic `HEAD`, including an unborn one, or a full oid when detached).

**Notices.** `NoticeKind` gains `repository_changed` and `repository_unchecked`; `NoticeBody` gains `refs: Vec<RefChange>`, `head: Option<HeadChange>` and `message: Option<String>` (the reason of `repository_unchecked`), all `#[serde(default)]`, so existing rows read unchanged. The notice's `worker_id` is the checked worker, `apply_id` is NULL. New read `notices_of_kind(orchestration_id, kind)` for the dedupe. `NoticeView` gains the same fields (section 4); `NeedsUser.notices` counts them like the others.

**Migration `0005_repository_notices.sql`.** SQLite cannot alter a `CHECK`, so `notices` is rebuilt (a development data dir may already be at version 4, as with `0003` in phase 2a). Registered with `.foreign_key_check()`; the automatic backup is `briareu.sqlite3.bak-v4`.

```sql
-- Repository check notices. No down migration: restore briareu.sqlite3.bak-v4 and install the previous build.
CREATE TABLE notices_new (
  id               TEXT PRIMARY KEY,
  orchestration_id TEXT NOT NULL REFERENCES orchestrations (id),
  worker_id        TEXT NOT NULL REFERENCES workers (id),
  kind             TEXT NOT NULL CHECK (kind IN ('conflict_markers', 'git_remote_command',
                                                 'repository_changed', 'repository_unchecked')),
  apply_id         TEXT REFERENCES applies (id),
  body             TEXT NOT NULL,
  created_at       INTEGER NOT NULL,
  dismissed_at     INTEGER,
  last_event_id    INTEGER NOT NULL DEFAULT 0
);
INSERT INTO notices_new (id, orchestration_id, worker_id, kind, apply_id, body, created_at, dismissed_at, last_event_id)
  SELECT id, orchestration_id, worker_id, kind, apply_id, body, created_at, dismissed_at, last_event_id FROM notices;
DROP TABLE notices;
ALTER TABLE notices_new RENAME TO notices;
CREATE INDEX notices_by_last_event ON notices (last_event_id);
CREATE INDEX notices_open ON notices (orchestration_id) WHERE dismissed_at IS NULL;
```

**Copy** (whole sentences; `messages.ts` in the UI, the CLI's `entry.rs` and `render.rs`; branch names without `refs/heads/`, oids cut to 7 characters, ref names escaped as untrusted text; "s2" is the worker's subtask ref or position):

| Where | `repository_changed` | `repository_unchecked` |
|---|---|---|
| Needs you row | "Your repository changed while s2 was running", then "Briareu did not make these changes. If you did not either, check your repository." and one line per change: "`main` moved 4f2a91c -> 9e01b7a", "New branch `brandnew`", "Branch `old` deleted", "`HEAD` now points at `other` (was `main`)", "Broken ref `other-new` (an empty file)"; **Dismiss** | "Briareu could not check your repository after s2: <reason>"; **Dismiss** |
| Activity line | "Repository changed while s2 was running: N refs" | "Repository not checked after s2: <reason>" |
| CLI (`show` notices, live stream) | "Repository changed while s2 ran: main moved 4f2a91c -> 9e01b7a; new branch brandnew" | "Repository not checked after s2: <reason>" |

### 9. Tauri (`src-tauri/`)

- `open_worktree(orchestration_id, worker_id: Option<WorkerId>)`: resolves the path through the core (`get_orchestration`: the worker's `worktree_path`, or the summary's `orchestration_worktree`), checks that it exists and lies under the data dir, and opens it with `tauri-plugin-opener` from Rust (no frontend permission, like the folder picker). Errors: `not_found`, `missing` (removed by the clean-up). Added to `build.rs` `COMMANDS` and `capabilities/default.json` (`allow-open-worktree`). New dependency: `tauri-plugin-opener` 2.x (exact version, `Cargo.lock` regenerated; reviewed by `security-reviewer`).
- Copy path uses the existing `src/lib/clipboard.ts`.
- `api_call` carries the new methods unchanged.
- Addendum 2026-11-14: `open_repository_folder(orchestration_id)` opens the user's folder for **Open folder** next to "Too large to show" (rule 38). The path comes from the core (`get_orchestration`: `summary.repo_path`), never from the frontend; it is canonicalized and must be an existing directory equal to the canonical recorded path (it is outside the data dir by design, so the data-dir rule of `open_worktree` does not apply). Errors as `open_worktree`: `not_found`, `missing`, `open_failed`. Added to `build.rs` `COMMANDS` and `capabilities/default.json` (`allow-open-repository-folder`); no `opener:*` permission for the frontend. Reviewed by `security-reviewer`.

### 10. Frontend (`src/`)

Screens follow the prototype approved in task 1 (section 13). Copy comes from the plan's Approach, whole sentences in `messages.ts` files.

| Area | Files | What changes |
|---|---|---|
| Store and transport | `src/lib/{appStore.ts,appState.ts,transport.ts,bridge.ts,needsYou.ts,format.ts}`, `src/test/{fakeTransport.ts,fixtures.ts}` | apply, undo, preview, dismiss calls; `openWorktree` in `bridge.ts` only; notices in Needs you; pending counts from `summary.apply`. Addendum 2026-11-14: `getApplyDiff`, `getChangeDiff` (results returned to the caller, never kept in the global state), `apply` with the `MarkersConfirmation`, `openRepositoryFolder` in `bridge.ts`, `preview_expired` in the error map, byte sizes in `format.ts` |
| Diff viewer (addendum 2026-11-14) | `src/components/diff/**` | the shared one-column viewer, file list, list-and-viewer pane and changes dialog of Design 16.9 |
| Toast with an action | `src/ui/{Toast.tsx,Toast.module.css,toastContext.ts}` | optional `action { label, onAction }`; a toast with an action stays 10 s (paused on hover and focus) and Undo stays reachable in the header and the activity, so the time limit never removes the only way |
| Apply dialog | `src/components/apply/{ApplyDialog.tsx,ApplyDialog.module.css,applyModel.ts,messages.ts,UndoResult.tsx}` | states: loading, preview (folder, branch, start branch when different, subtasks, files by kind), conflicts (each file with what both sides did, the warning that markers can break the running project, **Apply with conflict markers** and **Cancel**), applying, changed (new preview with a line saying the folder changed), error; initial focus on Cancel in the conflict state. Addendum 2026-11-14 (Design 16.9): the dialog is wider (file list beside the diff viewer, "As of HH:MM" and **Refresh**); the conflicts state shows **Your change**, **The agents' change** and **With conflict markers** for the selected file and offers **Cancel** and **Review conflict markers** (no apply button); a new state `confirm_markers` ("Apply with conflict markers?") with **Back** focused first, **Cancel** and the named confirmation button |
| Header | `src/components/board/{OrchestrationHeader.tsx,OrchestrationHeader.module.css}` | branch, "N accepted subtasks not applied", **Apply to my folder** (secondary during the run), **Undo last apply**, **Open folder**, **Copy path**, "Git remotes allowed" when on |
| Needs you and activity | `src/components/leader/{NeedsYou.tsx,needsRow.ts,messages.ts}`, `src/components/activity/{activityModel.ts,messages.ts}`, `src/components/worker/{entryDisplay.ts,messages.ts}` | notice rows (conflict markers with their files, git remote command) with Dismiss; activity lines "Applied 3 subtasks to `project-poc` (main): 12 files changed, 1 with conflict markers" with Undo on the latest, "Undid the apply of 3 subtasks: 12 files restored" plus files left and why, refused and allowed git commands |
| Final review and completed | `src/components/leader/{SummaryReview.tsx,SummaryReview.module.css,CompletedView.tsx,CompletedView.module.css}`; deleted: `MergeAction.tsx`, `mergeBlocker.ts` | **Apply to my folder** primary while work is unapplied, next to Approve; "Nothing is committed"; after completion, the applies and Apply when work is pending; the old merge record shown read-only for orchestrations merged before. Addendum 2026-11-14: **View changes** on each subtask of "what each subtask did" and each file of "files changed on the branch" open the changes dialog (rule 29) |
| Manual | `src/components/board/{BoardCard.tsx,BoardCard.module.css,cardModel.ts}`, `src/components/worker/{WorkerPanel.tsx,WorkerPanel.module.css}` | **Apply this result** on a succeeded worker's card and panel, a quiet "Applied" mark, **Open folder** next to the worktree path. Addendum 2026-11-14: in every worker panel (both modes), selecting a file in Changed files shows its diff with **Back to files** (rules 28, 30, 43 to 45; `src/components/worker/{ChangedFiles.tsx,ChangedFiles.module.css,messages.ts}`) |
| New orchestration | `src/pages/{NewOrchestrationPage.tsx,NewOrchestrationPage.module.css}`, `src/components/new-orchestration/{RepositoryField.tsx,RepositoryField.module.css,messages.ts}`, `src/lib/{newOrchestrationForm.ts,validation.ts}` | the one-line note under the repository field (rule 22), **Let agents use git remotes** next to the permission settings (rule 2c), the skip-prompts text: everything runs without asking except the blocked git commands and writes outside the worktree (decision 2), and that blocking works on the commands an agent asks to run (rule 2d); the skip-prompts switch disabled with the reason when the sandbox is not available (decision 1) |
| Tokens | `src/styles/tokens.css`, `DESIGN_SYSTEM.md` | only if the prototype adds a token (for example a dialog list height); mirrored, `npm run check:tokens`. Addendum 2026-11-14: the diff tokens proposed in Design 16.10; `DESIGN_SYSTEM.md` is written by the main session after the user's yes, `tokens.css` mirrors it in task 31 |

### 11. Security and privacy

- Apply writes only inside the folder: path safety, the symlink-in-path check, and writes through temporary files in the target directory. It never writes the user's `.git`.
- The guard's tokens are per run, never logged; the settings file is 0600 in a 0700 directory and deleted with the run.
- Hook payloads are untrusted input: size-limited (the server's body limit), parsed strictly, `cwd` and `session_id` cross-checked; any mismatch is a refusal.
- `open_worktree` opens only recorded worktree paths under the data dir.
- Commands shown in the UI and CLI are untrusted text and escaped as today.
- New dependency `tauri-plugin-opener`: `security-reviewer` and `dep-audit` before merging task 15.
- Addendum 2026-11-13: the sandbox is not a protection for the shared repository's metadata. Bypass workers get the `denyWrite` list of section 8.2, every worker gets the repository check after it ends, and what stays open (new refs until the check, `objects/`, broken ref files) is stated in the README. Creating an empty `packed-refs` when it is missing is the one file Briareu writes in the common `.git` outside git's own commands (`create_new`, under the repository lock).
- Addendum 2026-11-13: the worker `TMPDIR` lives under the user's home (`~/.config/briareu/tmp`), 0700 at both levels; a fallback under `/tmp` is used only when it is a real directory owned by the user with mode 0700, so another local user cannot pre-create or redirect it.
- Addendum 2026-11-14 (rule 47): diffs are computed in the core on request, from the local repository and Briareu's folders. They are never written to the store, the event log, the snapshot or the logs (`tracing` never gets content or, at `info`, paths), never added to an agent's prompt or tool (the leader's existing `file_diff` tool of phase 2a is unchanged and unrelated), and the preview cache lives in memory only. The diff methods read only paths of a recorded list (the cached preview, the worker's `changed_files`, the summary's `changed_files`), checked with `apply/paths.rs`; a worktree read never follows a symbolic link, in the path or at the end (a link shows its target as text). Only the local transport exists; the remote transport of phase 2.5 must decide in its own spec whether these methods cross it (they carry file contents). Text is escaped for display: the CLI through `terminal_safe`, the UI by mapping control and bidirectional-override characters to visible symbols (Design 16.9).
- Addendum 2026-11-14: `open_repository_folder` opens only the recorded repository path of an orchestration (Design 9).

### 12. Observability

- `tracing` spans `apply` and `undo` with `orchestration_id`, `apply_id`, counts, durations and the rollback reason; paths at `debug` only; file contents never.
- Hook decisions at `info` with `worker_id`, `tool_use_id` and the reach kind, without the command text (it can hold tokens); the full command is in the local event log, which is the user's own data.
- `guard_bypassed` and `sandbox_unavailable` at `warn`.
- Addendum 2026-11-13: the repository check at `info` with `worker_id` and the change counts, at `warn` when it found changes or could not finish (ref names at `debug`); the `TMPDIR` fallback at `info` with the root used and the length; the deny-list size at `debug`.
- Addendum 2026-11-14: a `diff` span with `orchestration_id`, the subject kind (`apply_preview`, `worker`, `branch`), the body kind, the version sizes and the duration; paths at `debug` only, contents never. The preview cache logs its size and evictions at `debug`; a confirmation whose counts do not match the preview at `warn`.
- No metrics or alerts: a local desktop app (CONSTRAINTS, no telemetry).

### 13. Prototype (approved by the user before tasks 17 to 21)

Mockups to add or change in `docs/concepts/ui-mockups/` (the story: `/home/user/projects/sales`, base `main@4f2a91c`):

| File | Change |
|---|---|
| `screens/new.html` | the repository-field note (rule 22); **Let agents use git remotes** next to the permissions; the skip-prompts text (decision 2 and rule 2d); the skip-prompts switch disabled with the sandbox reason for Linux without the packages and for Windows (states shown in `states.html`) |
| `screens/new-manual.html` | the same three additions |
| `screens/running.html` | header: branch, "2 accepted subtasks not applied", **Apply to my folder** (secondary), **Undo last apply**, **Open folder**, **Copy path**; the "Git remotes allowed" mark |
| `screens/board.html` | the same header in board view |
| `screens/activity.html` | the apply line with Undo, the undo line with a file left, a refused `git push` line, an allowed push line, and (addendum 2026-11-13) a "Repository changed while s2 was running" line |
| `screens/summary.html` | **Apply to my folder** primary next to **Approve**, "Nothing is committed" |
| `screens/completed.html` | no merge; applies listed; Apply when work is pending; the old merge record as history |
| `screens/manual.html` | **Apply this result** on a succeeded card, the "Applied" mark, the worker panel's **Open folder**, a conflict-marker notice |
| `screens/apply.html` (new) | the apply dialog in its states: preview, conflicts, changed, applying |
| `screens/dialogs.html` | the undo result with files left and reasons |
| `screens/states.html` | toasts with Undo (applied, undone), Needs you rows (conflict markers, git remote command, and, addendum 2026-11-13, repository changed and repository not checked with the copy of section 8.2), the disabled skip-prompts switch |
| `index.html`, `README.md` | link `apply.html`; mention the new screen |

Addendum 2026-11-14 (task 23, approved by the user before tasks 17 and 19 to 21; both themes and both modes, 1440 by 900 and 960 by 600):

| File | Change |
|---|---|
| `screens/apply.html` | the wider preview: file list beside the diff viewer, no file selected at first, "As of HH:MM" and **Refresh**, one file selected showing a diff with folds, **Show whole file**, **Previous change** and **Next change**, and a combined file ("Combined with your edits"); the conflicts state with a text conflict selected (tabs **Your change**, **The agents' change**, **With conflict markers**, marker lines marked) and a binary conflict selected ("Your version stays; the agents' version is named in the result"), actions **Cancel** and **Review conflict markers**; the new step "Apply with conflict markers?" (the two groups, the markers view of the first file, the count applied without conflict, the warning and Undo sentence, **Back** focused, **Cancel**, "Write conflict markers to 2 files"), and its variant "Apply and keep your version of 1 file"; the changed state with recomputed diffs |
| `screens/states.html` | the diff viewer's states: loading, no file selected, error with **Try again**, unavailable, too large with **Open folder**, binary, line endings only, permission only, renamed, symlink, submodule, a cut line, replaced characters, preview expired |
| `screens/manual.html` | the worker panel's Changed files with a file selected (**Back to files**), including the note for uncommitted files no longer available, and a renamed row ("R", `old` then `new`, Design 16.11) |
| `screens/running.html` | a leader worker's panel with its diff (the inspector at the docked width and overlaying at 960 by 600) |
| `screens/summary.html` | **View changes** on each subtask, files on the branch as buttons (one renamed), and the changes dialog open |
| `assets/app.css` | the diff classes and the proposed tokens of Design 16.10 as mockup variables |
| `index.html`, `README.md` | the new states and the 2026-11-14 additions |

### 14. Rollout

- No feature flag: a single-user desktop app; the change ships as one release.
- Migration `0004` runs at start after the automatic backup `briareu.sqlite3.bak-v3`.
- Revert: install the previous build and restore the backup. Applies made meanwhile stay in the user's folders as uncommitted changes (they are the user's files); snapshots in `<data dir>/applies/` can be deleted by hand.
- Addendum 2026-11-14: migration `0006` runs at start after the automatic backup `briareu.sqlite3.bak-v5`; revert as above. The `apply` parameter `conflict_markers` changes from a boolean to an optional confirmation: the CLI and the frontend ship in the same release as the core, so no old client remains.
- Breaking for existing users: no merge into the branch (the README says `git merge <orchestration branch>` stays one command away); bypass needs the sandbox: on Linux `bubblewrap` and `socat` must be installed, and on native Windows skip-prompts is shown disabled (decision 1).

### 15. Documentation (handed to `docs-writer` with the tasks' `needs_docs`)

| File | Change |
|---|---|
| `CONSTRAINTS.md` | the plan's rule ("Briareu never commits on the user's branch and never pushes; ... unless the user allows remotes for that orchestration"); bypass runs only inside Claude Code's sandbox (`failIfUnavailable`, no unsandboxed retry); in skip-prompts mode nothing asks or is refused except the git guard and writes outside the worktree, its temporary folder and the standard package caches (and, addendum 2026-11-13, the deny-listed paths of the shared `.git`; the repository's refs are checked after every worker); every worker's launch carries the guard settings and deny rules; the Technical runtime-prerequisites line adds `bubblewrap` and `socat` on Linux, needed only for skip-prompts mode, which is not available on native Windows (decision 1); "Let agents use git remotes" unlocks remote commands only (decision 5) |
| `PRD.md` | O28 "optional merge into their branch" becomes "the accepted work reaches their folder through Apply, as uncommitted changes"; phase table row for this feature |
| `README.md` | "Worktrees and cleanup": Apply and Undo, no merge, `git merge` stays one command away, the private temp folder; skip-prompts: what it allows (everything, without asking) and its two limits (the git guard, writes outside the worktree, its temp folder and the package caches), needs `bubblewrap` and `socat` on Linux (with the install command for common distributions), not available on native Windows; "Let agents use git remotes" covers remote commands only; CLI `apply` and `undo` in the leader loop and as top-level commands, manual results applied with their uncommitted files. Addendum 2026-11-13: the private temp folder lives under `~/.config/briareu/tmp/` (with the `/tmp/briareu-<uid>` fallback for long home paths), and `BRIAREU_TMP_ROOT` (absolute path) moves it for the CLI and the desktop app, documented next to `BRIAREU_DATA_DIR`; the repository's committed `ask` rules are named as something skip-prompts still refuses, without claiming a complete list; the sandbox does not protect the repository's metadata on its own: say what the deny-list restricts, that every worker is followed by a check of the repository's refs (the "Your repository changed" notice, which also shows the user's own changes made during the run), and what stays open (new refs until the check, `objects/`, broken ref files); SSH remotes in skip-prompts mode were verified with a stand-in only, and an env-prefixed or compound remote command stays sandboxed and fails |
| `docs/concepts/architecture.md` | the apply engine and its data, the guard layers, the API method count and list, the orchestration branch paragraph without `merge_into_base` |
| `docs/concepts/agent-cli-contracts.md` | written by task 2 (verified facts); addendum 2026-11-13: task 16 adds the real-run results of the deny-list, the repository check and the `TMPDIR` root |
| `DESIGN_SYSTEM.md` | Components: the apply and conflict dialog, the header line, toasts with an action, the notice rows. Addendum 2026-11-14: the diff tokens of Design 16.10 are written by the main session after the user's yes (before task 31); `docs-writer` adds the Components entry for the diff viewer (one column, gutter, signs, folds, marker lines, states, keyboard) and the "Apply with conflict markers?" step |
| `PRD.md` (addendum 2026-11-14) | under O8: read-only per-file diffs of each worker's result, the apply preview and the final review arrived with this feature; phase 3 keeps the user's own accept and reject per diff and side by side |
| `README.md` (addendum 2026-11-14) | CLI: `diff` in the leader loop, `briareu show --diff`, and that conflict markers are written only by `apply markers` or `--yes --conflict-markers`; app: where diffs appear, that they are computed locally and never stored |
| `docs/concepts/architecture.md` (addendum 2026-11-14) | the `diff` module, the preview cache, the two diff methods, migration `0006`, the deterministic marker label |

### 16. Code diffs and the conflict-markers confirmation (addendum 2026-11-14)

Implements the plan addendum "see the code of the changes": decisions 11 to 16, rules 25 to 57, and rules 9 and 24 as tightened. Diffs are read-only, computed on the user's computer only when shown, one file at a time.

#### 16.1 Diff computation (`crates/briareu-core/src/diff/`, new)

Modules: `mod.rs` (wire types, `compute`), `lines.rs` (splitting, line endings, UTF-8, cuts), `hunks.rs` (line diff, context, folds), `markers.rs` (marker-line flags), `tests.rs`. Pure: no git, no disk, no store; callers run it in `spawn_blocking`.

Input: two versions and options. A version is `diff::Version`: `Absent`, `File { exec, bytes, binary_attribute }`, `Symlink { target }`, `Gitlink { oid }` or `TooLarge { size, exec }`, built from the apply engine's `plan::Entry` (`Version::from_entry(entry, binary_attribute)`, which turns a file over the limit into `TooLarge`). So every diff compares the same working-tree bytes the engine reads and writes (rule 32). Options: `whole_file: bool`, `marker_flags: Option<Vec<bool>>` (new side only, 16.2).

Limits (`diff/mod.rs` constants, rule 38): `MAX_VERSION_BYTES` = 1,048,576 bytes (1 MiB, the plan's "1 MB"); `MAX_CHANGED_LINES` = 5,000 added plus removed lines; `MAX_LINE_CHARS` = 2,000 characters; `WHOLE_FILE_MAX_LINES` = 20,000 lines of the longer side (decided by the user on 2026-11-14); `CONTEXT_LINES` = 3; diff deadline 2 s.

The body is the first row that matches:

| Check | Body (`CodeDiffBody`) | Shown as |
|---|---|---|
| either side `Gitlink` | `submodule { old_commit, new_commit }` | "Submodule moves from `<short>` to `<short>`" (rule 36) |
| either side `Symlink` | `symlink { old_target, new_target }` (text, `None` for the side that is not a link) | the target before and after; never followed (rule 36) |
| either side `TooLarge` | `too_large { reason: version_size, old_folder, new_folder }` | "Too large to show" with both sizes and **Open folder** (rule 38) |
| either side binary: a NUL in the first 8,000 bytes (`plan::looks_binary`) or `binary_attribute` (`merge=binary` or `-merge`, as the apply tests it) | `binary` | "Binary file, not shown" with both sizes (rule 36) |
| bytes equal | `no_text_change` | the header's rename or permission line; for an apply preview row, "Already in your folder" comes from the view, not the body |
| equal after turning every CRLF into LF on both sides | `line_endings { from, to }` (`lf`, `crlf`, `mixed`) | "Only line endings change (LF to CRLF)" (rule 33) |
| otherwise, the line diff, with more than `MAX_CHANGED_LINES` changed lines | `too_large { reason: changed_lines, ... }` | "Too large to show" with the line counts |
| otherwise | `text { hunks, whole_file, whole_file_available, lines_cut, replaced_characters, old_no_final_newline, new_no_final_newline }` | the one-column diff (rule 31) |

Line diff (`hunks.rs`): lines end after `\n`; each line is compared as bytes with its terminator, so a line whose ending alone changed shows as removed and added (rule 33: other whitespace changes are shown as they are). Algorithm: the `similar` crate, patience, with the 2 s deadline (past it, `similar` returns a coarser diff that is still correct). Hunks keep 3 lines of context and merge when the gap is 6 lines or less; each hunk carries `folded_before` (unchanged lines hidden before it) and the body `folded_after`. With `whole_file` (only when `whole_file_available`) there is one hunk with every line and no fold.

Lines (`lines.rs`): the terminator is removed from `text`; text is decoded per line with U+FFFD for invalid UTF-8 (`replaced_characters`, rule 39); a line longer than 2,000 characters is cut on a character boundary with `cut: true` (and counted in `lines_cut`); `eol_only: true` marks a removed or added line whose counterpart in the same change block has the same text and another terminator, so the viewer can say "line ending changes". Conflict-marker lines already in a file are ordinary lines (rule 37).

Header facts: `change` (`added`, `modified`, `deleted`, `renamed`, `unchanged`), `old_path` for a rename (rule 34: "Renamed from `old` to `new`", and "Renamed, content unchanged" with `no_text_change`), `mode: Option<ModeChange { executable: bool }>` when both sides are files and only the exec bit differs or it differs together with the content (rule 35), `old` and `new` (`CodeVersion { kind: file | symlink | submodule, size: u64 }`, `None` when absent), `added` and `removed` (`Option<u32>`, `None` when no line diff was computed).

Marker flags (`markers.rs`): `flags(standard: &[u8], wide: &[u8]) -> Option<Vec<bool>>`. `standard` is the file as the apply writes it; `wide` is the same `git merge-file` run with `--marker-size=31` (16.2). Content lines are identical in both, marker lines differ, so line `i` is a marker exactly when it differs; different line counts give `None` (no line is marked, a `warn` is logged). `compute` sets `marker: true` only on added lines of the new side, so markers already in the folder's file, which are context or removed lines, are never marked (rule 37, edge case "A file already holds markers").

#### 16.2 Apply engine changes (`apply/`, `git.rs`)

- `Target` gains `marker_label: String`, set by the orchestrator (Design 2.3); `SnapshotSlot`'s short id keeps tagging temporary files only.
- `prepare` reads the conflict style and uses `marker_label`, like `stage`; `token_of` hashes both (Design 2.4).
- `Git::merge_file` gains `marker_size: Option<u8>` (`--marker-size=<n>`); the engine passes `None` for what it writes; `merge::three_way` passes it through.
- `prepare` returns `Prepared { preview: Preview, files: PreviewFiles }`, and `StageOutcome::Changed` and `StageOutcome::Conflicts` carry `Prepared`. `PreviewFiles` is what the analysis already holds in memory, kept instead of dropped:
  - per agent path, `PreviewItem { path, base: Version, user: Version, agent: Version, resolution }` with `resolution` = `write { after: Version, combined: bool }`, `unchanged`, or `conflict { kind, markers: Option<Version>, merge: Option<MergeInputs> }` (`MergeInputs` = the `MergeJob` bytes and `both_added`, kept for the marker flags; dropped when any input is over the limit);
  - the rename map (labels), and for `renamed_by_you` the user's file at the new name (read once by `name_renames`), so **Your change** can show it;
  - `binary_attribute` for every agent path (one `check-attr` call over all of them; the decisions keep using the contested set as today);
  - `bytes()`: the sum of kept content, for the cache budget. Versions over `MAX_VERSION_BYTES` are kept as `TooLarge { size }`.
- `ApplyConflict` gains `resolution: markers | keep_yours` (`markers` when the conflict has marker bytes: `same_lines`, `both_added`) and `agent_version: Option<String>` (`AgentVersion::describe` for a kept conflict whose agent side is not absent).

#### 16.3 What each diff compares

| Subject | Old side | New side | Content read in | File list |
|---|---|---|---|---|
| (a) apply preview, file without conflict (rule 25) | the folder's file at preview time (`PreviewItem.user`; for a renamed row, the user's file at `old_path`) | `after` (the agents' version, or the combined result, "Combined with your edits"); `Absent` for a deletion ("Deleted") | the preview (cache) | `ApplyPreview.files` and `unchanged` ("Already in your folder", no diff) |
| (a) apply preview, conflict (rule 26) | **Your change**: base; **The agents' change**: base; **With conflict markers**: the folder's file | **Your change**: the folder's file (or the file at the user's new name); **The agents' change**: the agents' version, naming the subtasks or the worker; **With conflict markers**: `markers`, with marker flags | the preview (cache) | `ApplyPreview.conflicts` |
| (b) worker result (rules 28, 30, 43 to 45) | `base_commit:path` (`git ls-tree` then `git cat-file --filters`) | the worktree file when the worktree exists (manual: uncommitted and untracked files included, as **Apply this result** brings them); else the path in the recorded result commit | the worktree when it exists; else the user's folder | `WorkerView.changed_files` |
| (c) orchestration branch (rule 29) | `orchestrations.base_commit:path` | `ReviewSummaryView.branch_commit:path` (the recorded tip the summary describes) | the user's folder | `ReviewSummaryView.changed_files` |

For a conflict that keeps the user's version (binary, deleted, renamed, mode, submodule and the folder-check kinds), the third view is `keeps_yours { agent_version }` ("Your version stays; the agents' version is named in the result"). Each view is a `CodeDiff` on its own, with its own labels (rule 26: "Deleted", "Binary file").

The recorded result commit of (b), first that exists: `workers.result_commit` (16.4); for workers older than migration `0006`, `workers.leftover_commit`, then for the accepted attempt the second parent of `tasks.accept_commit`, then the tip of `workers.branch` while the branch exists. `git cat-file -e <commit>^{commit}` checks it is still in the repository. A renamed entry of a worker or branch list (Design 16.11) compares `<base>:old_path` with the new path, with `change: renamed` and `old_path` (rule 34).

`unavailable { reason, message }` bodies (rule 45, with the changed files list left as it is):

| Reason | When | Copy |
|---|---|---|
| `no_recorded_commit` | worktree gone and no commit in the chain above | "Changes unavailable: Briareu did not record a commit for this result." |
| `commit_missing` | the recorded commit is no longer in the repository | "Changes unavailable: the repository no longer has the commit of this result (git may have cleaned it up)." |
| `repository_missing` | the repository is missing or no longer a git repository | "Changes unavailable: the repository is missing or is no longer a git repository." (the same reason as a refused Apply) |
| `uncommitted_gone` | manual worker, worktree gone, `result_uncommitted`, and this path is unchanged in the result commit | "Changes unavailable: this file was not committed and left with the worker's folder." |
| `outside_folder` | a worktree path goes through a symbolic link | "Changes unavailable: the path goes through a symbolic link, which Briareu does not follow." |

`ChangeDiff.uncommitted_unavailable: true` (manual, worktree gone, `result_uncommitted`) gives the note of rule 44 above the diff: "This worker's uncommitted files left with its folder; the diff shows its committed work."

#### 16.4 Store: migration `0006_worker_result.sql`

```sql
-- Code diffs: the commit a worker's result ended on. No down migration: restore briareu.sqlite3.bak-v5.
ALTER TABLE workers ADD COLUMN result_commit TEXT;             -- worktree HEAD after step 9; NULL before v6 or when unreadable
ALTER TABLE workers ADD COLUMN result_uncommitted INTEGER NOT NULL DEFAULT 0
  CHECK (result_uncommitted IN (0, 1));                        -- the worktree held changes beyond result_commit (manual)
```

No backfill (16.3 has the fallback chain). The runner fills both at step 9 (`record_changed_files`), after any leftover commit: `git rev-parse -q --verify HEAD` and `git status --porcelain=v1 -z --untracked-files=normal` (non-empty means uncommitted) in the worktree, bounded by `git_timeout`. The `changed_files` and `changed_files_error` runner records gain `result_commit: Option<String>` and `uncommitted: bool` (`#[serde(default)]`), written with the same `WorkerPatch`, so the row change has its entry. `WorkerRow` and `WorkerPatch` gain the two fields; `WorkerView` does not (the diff reports where it read from).

#### 16.5 Orchestrator (`orchestrator/diff.rs`, new)

**Preview cache.** In `Inner`, behind a `std::sync::Mutex` never held across an await. Key `(orchestration_id, worker_id)`; value `{ token, as_of, folder, new_folder: FolderRef, files: Arc<PreviewFiles>, last_used }`. A preview of a key replaces the previous one; `preview_apply` and the `changed` and `conflicts` outcomes of `apply` insert; an `applied` or rolled-back apply removes its key; an entry unused for 30 minutes is dropped on the next access; the total kept content is capped at 256 MiB, evicting the least recently used entries of other keys first. A single preview over the cap keeps its first files in list order up to the cap; the others answer `too_large { reason: preview_size }` ("Too large to show: this preview holds too much to keep") with **Open folder**. A missing entry or another token answers `preview_expired` ("This preview expired. Refresh to see the changes."). The cache is never persisted (rule 47).

**`get_apply_diff`.** Finds the path among the cached preview's files (by `path`, or `old_path` for a renamed row), unchanged paths and conflicts (else `not_found`), builds the views of 16.3 with `diff::compute`, and for **With conflict markers** runs `merge::three_way` once more with `--marker-size=31` on the cached `MergeInputs` (same labels and style) to get the marker flags. No repository lock, no write, no git call except that merge. `whole_file` names the one view returned whole.

**`get_change_diff`.** Loads the worker (must have ended: `conflict` otherwise, rule 30) or the summary, checks the path is in its list, resolves the sides of 16.3 (git calls bounded by `git_timeout`; `git ls-tree -z --literal-pathspecs <commit> -- <path>` for mode and oid, `cat-file -s` before reading a blob so a version over the limit is never read, a `stat` before reading a worktree file), and builds the diff. It reads the result as it is at that moment (rule 42).

`FolderRef` for **Open folder** (rule 38): `user_folder`, `worker { worker_id }` or `orchestration`, included only when that folder exists (a `stat` at request): (a) old side `user_folder`, new side `orchestration` (leader) or `worker` (manual); (b) new side `worker`; (c) new side `orchestration`.

New `git.rs` reads (all `GIT_OPTIONAL_LOCKS=0`, literal paths): `tree_entry(dir, commit, path) -> Option<(u32, String)>`, `object_size(dir, oid) -> u64`, `commit_exists(dir, commit) -> bool`, `has_uncommitted(dir) -> bool`.

#### 16.6 The conflict-markers confirmation (rules 52 to 56)

**Core.** `apply`'s `conflict_markers` becomes `Option<MarkersConfirmation { with_markers: u32, keep_yours: u32 }>`, the counts the confirmation step (or the CLI) named. Under the repository lock, after recomputing the preview:

| Recomputed preview | `conflict_markers` | Outcome |
|---|---|---|
| token differs | any | `changed` with the new preview; nothing written; a confirmation is void (rule 56) |
| same token, conflicts | `None` | `conflicts`; nothing written (rule 52) |
| same token, conflicts | counts equal the preview's groups | written in mode `conflict_markers` |
| same token, conflicts | counts differ | `invalid_input` ("the confirmation does not match the preview"); nothing written |
| same token, no conflicts | any | written in mode `clean`; no confirmation recorded |

So no single call writes markers without a confirmation tied to one preview. The orchestrator takes `received_at = unix_millis()` when `apply` is called and uses it as the row's `created_at`.

**The record (rule 56), no store change.** `applies.mode = 'conflict_markers'` now means "the user confirmed conflict markers for a preview that had conflicts", and `applies.created_at` is when the core received that confirmation. The `apply_prepared` record gains `conflicts_confirmed_at: Option<u64>` (additive JSON). `ApplyView.conflicts_confirmed_at` is `created_at` when the mode is `conflict_markers`. The activity line and `briareu show` add "conflict markers confirmed at HH:MM". A migration was judged unnecessary: the fact and the time are already in the row once the mode is normalized.

**CLI, checked against task 14 (log, task 14).**

| Rule 55 / 56 | Task 14 | Change (task 28 adapts the call, task 29 the rest) |
|---|---|---|
| loop `apply` with conflicts prints them and writes nothing | yes (`apply` only previews) | conflicts printed in the two groups "Get conflict markers (N)" and "Keep your version (N)", each kept file with its `agent_version` |
| `apply yes` never applies with conflicts and says to use `apply markers` or leave the folder | yes (core `conflicts`; the next-step line names `apply markers`) | none beyond the wording "Nothing was written: N files conflict with your folder. Type `apply markers` to write conflict markers, or leave your folder as it is." |
| only `apply markers`, typed after that preview, applies with markers | yes (token of the stored preview) | sends the stored preview's counts; refused on a preview without conflicts ("There are no conflicts: type `apply yes`."); `diff` keeps the stored preview |
| after a `changed` outcome, markers need a new `apply markers` | yes (the new preview is stored and printed, nothing written) | none |
| prints the files that get markers and those that keep the user's version | after applying, per file (`applied_lines`) | also before, in the preview groups; after applying, "Conflict markers confirmed at HH:MM" |
| `briareu apply --yes` alone with conflicts writes nothing, "conflicts left unapplied" | yes (exit 2) | the message names `--conflict-markers` |
| only `--conflict-markers` applies with markers, never implied by `--yes`, `--json` or a setting | `--yes --conflict-markers` both required; `--json` implies nothing | sends the counts of the preview printed in the same run; `--conflict-markers` without `--yes` prints the preview and "Nothing was written: add --yes to apply with conflict markers." |

**App.** The conflicts state has no apply button; **Review conflict markers** opens the `confirm_markers` step (16.9). The confirmation button sends the counts of the preview on screen; a `changed` outcome shows the changed state with the new preview, and conflicts in it need the step again.

#### 16.7 API and wire types (`api/`, ts-rs, re-exported)

| Type | Shape |
|---|---|
| `GetApplyDiffParams` | `{ orchestration_id, worker_id: Option<WorkerId>, token, path, whole_file: Option<ApplyDiffView> }`; `ApplyDiffView`: `write`, `yours`, `agents`, `markers` |
| `ApplyFileDiff` | `{ path, as_of: u64, view: ApplyFileView }` |
| `ApplyFileView` (tag `kind`) | `write { diff: CodeDiff, combined: bool }`, `already_in_folder`, `conflict { conflict: ApplyConflict, yours: CodeDiff, agents: CodeDiff, markers: MarkersView }` |
| `MarkersView` (tag `kind`) | `with_markers { diff: CodeDiff, marker_lines: u32 }`, `keeps_yours { agent_version: Option<String> }` |
| `GetChangeDiffParams` | `{ orchestration_id, source: ChangeSource, path, whole_file: bool }`; `ChangeSource` (tag `kind`): `worker { worker_id }`, `branch { summary_id }` |
| `ChangeDiff` | `{ diff: CodeDiff, read_from: DiffReadFrom, uncommitted_unavailable: bool }`; `DiffReadFrom` (tag `kind`): `worktree`, `commit { commit }`, `none` |
| `CodeDiff` | `{ path, old_path: Option<String>, change: CodeChange, old: Option<CodeVersion>, new: Option<CodeVersion>, mode: Option<ModeChange>, added: Option<u32>, removed: Option<u32>, body: CodeDiffBody }` |
| `CodeDiffBody` (tag `kind`) | `text { hunks: CodeHunk[], folded_after, whole_file, whole_file_available, lines_cut, replaced_characters, old_no_final_newline, new_no_final_newline }`, `no_text_change`, `line_endings { from: LineEnding, to: LineEnding }`, `binary`, `symlink { old_target, new_target }`, `submodule { old_commit, new_commit }`, `too_large { reason: TooLargeReason, old_folder: Option<FolderRef>, new_folder: Option<FolderRef> }`, `unavailable { reason: DiffUnavailableReason, message }` |
| `CodeHunk` | `{ old_start, old_lines, new_start, new_lines, folded_before, lines: CodeLine[] }` (u32) |
| `CodeLine` | `{ kind: CodeLineKind (context, added, removed), old_number: Option<u32>, new_number: Option<u32>, text, cut: bool, eol_only: bool, marker: bool }` |
| `FolderRef` (tag `kind`) | `user_folder`, `worker { worker_id }`, `orchestration` |
| `MarkersConfirmation` | `{ with_markers: u32, keep_yours: u32 }` |
| `ConflictResolution` | `markers`, `keep_yours` |

The names avoid the existing `DiffChange`, `FileChange` and `FileDiff`. Errors: new `ApiErrorCode::PreviewExpired`; the CLI maps it to exit 2 like `apply_blocked`. Both methods go through `ApiRequest`/`ApiResponse`, typed methods on `Briareu`, and `api_call` in Tauri unchanged. JSON round-trips for every type in `tests/api_wire.rs`; bindings regenerated.

#### 16.8 CLI (rule 57, `crates/briareu-cli`)

- **Leader loop.** The preview numbers every file and conflict (`[1]`, `[2]`, ...). `diff <number or path> [whole]` needs a stored preview ("there is no preview; type `apply` first"), calls `get_apply_diff` with its token and prints the view or, for a conflict, "Your change", "The agents' change" and "With conflict markers" (or "Your version stays; the agents' version is in `<agent_version>`"). `preview_expired` prints "That preview expired; type `apply` again." The help lists `diff`.
- **`briareu show <orchestration> --diff <what> [--file <path>] [--whole] [--json]`.** `<what>`: `branch` (the latest review summary; without one, an input error "there is no final review yet; the branch diff comes with the leader's summary"), a subtask ref such as `s2` (leader: the accepted attempt), a task slug (manual: its worker; manual tasks have no ref), a 1-based task position (either mode), or a worker id (any attempt), the same forms `briareu apply --worker` accepts. Without `--file` every file of the list is printed in order. `--json` prints the `ChangeDiff` objects.
- **Format** (one column, no color: the CLI uses none today, so the sign is the only signal, as rule 57 allows):

  ```
  === src/report/csv.ts (changed, +12 -3)
  @@ 40-52 -> 40-61 @@
     40    40   unchanged text
     41       - removed text
           41 + added text
           48 +! >>>>>>> Briareu aec2d48a
     ... 120 unchanged lines ...
  ```

  Line numbers right-aligned to the widest number, `+` or `-` on every changed line, `!` after the sign on a marker line with the legend "Lines with ! are the conflict markers `apply markers` would add." once per markers view, "(line ending changes)" after an `eol_only` line, "\ No newline at end of file" after the last line of a side without one, "(line shortened)" after a cut line. The labels of 16.1 and 16.3 are printed as sentences ("Binary file, not shown (12.4 KB before, 13.0 KB after)"); "Too large to show" adds "Open it in `<path>`" with the folder of the `FolderRef` (`repo_path`, the worker's `worktree_path`, `orchestration_worktree`).
- Every text (paths, lines, targets, labels) goes through `terminal_safe` (control characters other than tab and the bidirectional overrides are escaped); line terminators are removed before printing.

#### 16.9 Frontend (`src/`)

**Shared components (`src/components/diff/`, task 31).**

| File | Role |
|---|---|
| `diffModel.ts` | pure: flattens a `CodeDiff` into rows (hunk start, line, fold, no-newline note), the indices of change blocks for Previous and Next, header text and labels per body, the screen-reader prefix per line, control and bidi characters mapped to visible symbols (U+2400 block, `<U+202E>`), byte sizes through `lib/format.ts` |
| `DiffViewer.tsx` (+ `.module.css`) | one `CodeDiff`: header (file, what happens to it, `+N -M`, the rename and permission lines), the body by kind with the copy of 16.1 and 16.3, **Show whole file** (when `whole_file_available`), **Previous change** and **Next change**; lines virtualized at a fixed row height (`--leading-mono-sm`), no wrapping (horizontal scroll; lines are cut at 2,000 characters by the core), tab size 4 |
| `DiffFileList.tsx` (+ `.module.css`) | the file list: one tab stop (`role="listbox"`, `aria-activedescendant`), Up, Down, Home and End move the selection, Enter or click shows the file and moves focus to its diff (rule 49); the path shrinks from the folder side like `ChangedFiles` |
| `DiffPane.tsx` (+ `.module.css`) | list beside viewer (dialogs) or list then viewer with **Back to files** (the worker panel); Escape in the viewer returns focus to the list and stops there (rule 49) |
| `ChangesDialog.tsx` (+ `.module.css`) | the wide dialog of the final review: a title ("Changes of s2 CSV formatter", "Files changed on the branch"), a `DiffPane` over `get_change_diff`, an optional initial file |
| `useFileDiff.ts` | loads one diff through the store's actions, with the states of rule 48 (loading after 150 ms, result, error with **Try again**, `preview_expired`), a small cache per mounted pane, nothing kept after unmount |
| `messages.ts` | every sentence of 16.1, 16.3 and the states, whole sentences with plural forms |

Viewer rules: line numbers of both versions and the sign in columns that are not selectable (`user-select: none`), so selecting and copying takes the code only (rule 46); added lines on `--color-added-subtle` with `+` in `--color-success`, removed lines on `--color-removed-subtle` with `-` in `--color-danger`, marker lines on `--color-marker-subtle` with a "conflict marker" tag in `--color-info` (proposed tokens, 16.10); folds are a non-interactive row "42 unchanged lines" on `--color-sidebar`; the current change gets a `--focus-ring-width` outline in `--color-focus-ring`. Keyboard: the diff region is focusable (`tabIndex=0`), scrolls with the arrows, Page Up, Page Down, Home and End; **Next change** and **Previous change** are Alt+Down and Alt+Up (`aria-keyshortcuts`). Screen readers (rule 50): the header is a heading read as "src/report/csv.ts, changed, 12 lines added, 3 removed"; each line has a visually hidden prefix ("Added, line 41:", "Removed, line 41:", "Unchanged, line 40:", "Conflict marker Briareu adds, line 48:"); a hunk starts with "Change 2 of 5, lines 40 to 61"; text bodies are read as text. Themes: only tokens; scrolling to a change is instant under `prefers-reduced-motion` (rule 51).

**Apply dialog (task 19).** Width `--measure-dialog-diff`. Preview state: `DiffPane` with the files by kind and "Already in your folder", no file selected at first ("Select a file to see its changes"), "As of HH:MM" and **Refresh** above the list (rule 41); **Apply** and **Cancel** stay enabled while a diff loads or fails (rule 27). A `write` view labels "Combined with your edits", "Deleted" or "Added" from the view. Conflicts state: the conflicting files (with what both sides did, as today), the selected file's views as tabs (`ui/Tabs`) **Your change**, **The agents' change**, **With conflict markers** (the third tab shows the `keeps_yours` sentence for other kinds), rule 9's words for that file, and the warning; actions **Cancel** (initial focus) and **Review conflict markers**. `confirm_markers` state, title "Apply with conflict markers?": the groups "Get conflict markers" and "Keep your version" (each kept file with where the agents' version can be taken from), the **With conflict markers** view of the first file that gets markers already open and the others selectable, "N files apply without conflict", and "Conflict markers can break your running project until you resolve them. **Undo last apply** puts every file back." (or "No file gets conflict markers: your version of these files stays." when the group is empty); actions **Back** (initial focus), **Cancel**, and the confirmation button ("Write conflict markers to N files", or "Apply and keep your version of N files"), danger style. Every button is `type="button"` and no button is the dialog's default, so Enter alone never confirms; Escape goes back to the conflicts state; **Back** and **Cancel** write nothing; no "don't ask again" (rule 54). A file too large for the markers view still lets the user confirm and says the file can be read in the folder. The confirmation sends `MarkersConfirmation` with the preview's counts; `changed` shows the changed state, and its conflicts need the step again (rule 56). `applyModel.ts` gains the state and its transitions.

**Worker panel (task 21).** `ChangedFiles` becomes a `DiffPane` over `get_change_diff { worker }` in every worker panel; the basis line stays; a worker that has not ended keeps "Available when the worker ends", one that changed nothing keeps "This worker changed no files" (rule 30); the rule 44 note shows above the diff when `uncommitted_unavailable`. In a manual orchestration the panel shows the diff before **Apply this result** (rule 19).

**Final review (task 20).** Each subtask row of "what each subtask did" gets **View changes** (a link button) opening `ChangesDialog` with `worker { accepted_worker_id }` and that worker's `changed_files`; each file of "files changed on the branch" is a button opening `ChangesDialog` with `branch { summary_id }`, the summary's `changed_files` and that file selected.

#### 16.10 Proposed design tokens (for the user's yes; the main session writes `DESIGN_SYSTEM.md`)

New tokens, proposals only until the user approves them (they follow the pattern of `--color-added-subtle`, a status color at 8 to 14 percent):

| Token | Briareu light | Briareu dark | Quiet light | Quiet dark | Usage |
|---|---|---|---|---|---|
| `--color-removed-subtle` | `rgb(163 32 58 / 0.1)` | `rgb(242 122 140 / 0.12)` | `rgb(185 28 28 / 0.08)` | `rgb(248 113 113 / 0.1)` | Background of a removed line |
| `--color-marker-subtle` | `rgb(91 45 112 / 0.12)` | `rgb(220 192 234 / 0.14)` | `rgb(11 97 184 / 0.1)` | `rgb(96 165 250 / 0.12)` | Background of a conflict-marker line Briareu would add |
| `--measure-dialog-diff` | `1120px` | | | | Max width of the apply dialog and the changes dialog (both shrink to the window minus `--space-6` on each side) |
| `--size-diff-files` | `280px` | | | | File list column beside the viewer |
| `--size-diff-number` | `48px` | | | | Each line-number column (5 digits at `--text-mono-sm` plus padding) |
| `--size-diff-sign` | `20px` | | | | The sign column |

Reused as they are: `--color-added-subtle` (added lines), `--color-success`, `--color-danger`, `--color-info` (signs, counts, marker tag), `--color-text-tertiary` (line numbers), `--color-sidebar` (gutter and folds), `--color-border-subtle`, `--color-focus-ring`, `--text-mono-sm` and `--leading-mono-sm`. Contrast pairs to add to the Contrast table and `check:tokens` (all four combinations, 4.5:1, tints composited over `--color-surface-overlay` and `--color-surface`): `--color-text-primary`, `--color-text-tertiary`, `--color-success`, `--color-danger` and `--color-info` on each of the three line tints. The prototype (task 23) uses these values; the user approves them with it. A renamed row of a file list (16.11) uses `--color-info` for its letter, as the prototype's rename color (a usage of an existing token, recorded by `docs-writer`).

#### 16.11 Rename detection in the worker and branch lists (decided by the user on 2026-11-14)

The worker's Changed files (`workers.changed_files`, rule 16 of phase 1) and the final review's "files changed on the branch" (`summaries.changed_files`) detect renames, so rule 34's label shows there too.

**Git.** `Git::changed_files` and `Git::changed_files_between` replace `--no-renames` with `-M` (git's default 50% similarity; passed explicitly so `diff.renames` in the user's configuration does not decide). `Git::numstat` does the same. Parsing:

- `--name-status -z`: a rename is `R<score>\0<old>\0<new>\0`; the score is read and dropped. A `C<score>` record (copies, which `-M` does not ask for but a configuration could add) is read as `added` of the new path. Unknown letters stay an error.
- `--numstat -z`: a rename record is `<added>\t<removed>\t\0<old>\0<new>\0` (empty path field, then the two paths); `NumstatEntry` gains `old_path: Option<String>` and is matched by the new path.
- What is detected: renames git sees between tracked versions. The worker list (`diff <base> --` in the worktree) pairs committed and staged moves; an untracked file stays `added` (it is listed from `ls-files --others`), so a manual worker's uncommitted `mv` of a file shows as a deleted and an added file, exactly as **Apply this result** pairs it (spec 2.1: a user rename is paired only when staged). Leader workers have their leftovers committed before the list is computed, so all their renames are paired. When git skips rename detection (`diff.renameLimit`), the lists fall back to deleted and added rows; nothing fails.

**Stored shape (no migration).** `ChangedFileStatus` gains `renamed`; `ChangedFile` and `BranchFile` gain `old_path: Option<String>` (`#[serde(default, skip_serializing_if = "Option::is_none")]`, `Some` only for `renamed`). The lists are JSON in their rows and records, so existing rows read unchanged (no `old_path`, never `renamed`) and keep showing a deleted and an added file; nothing is backfilled. `BranchFile.added` and `removed` come from the rename's numstat record.

**`ApplyChange::Renamed` stays separate.** `ChangedFileStatus` describes a recorded list (added, modified, deleted, type changed, renamed), `ApplyChange` an apply preview row (added, modified, deleted, renamed, mode changed); both carry `old_path`, and the diff viewer maps either to `CodeChange::renamed` (16.3). No conversion between them is needed and neither changes meaning.

**Who reads the lists.**

| Reader | Change |
|---|---|
| Leader prompt `worker_succeeded` (`prompts.rs`) | a renamed file reads "- `new` (renamed from `old`, +3 -1)" (or "renamed from `old`" alone when the content did not change); the count line is unchanged |
| Leader tool `read_result` (`accept.rs`) | `changed_files` JSON carries `status: "renamed"` and `old_path`; with `path` set to a renamed file, `Git::file_diff` gains `old_path: Option<&str>` and runs `git diff -M <base> <branch> -- <old> <new>` (literal pathspecs), so the leader sees the rename and its content change |
| Final review summary (`review.rs::branch_files`) | joins numstat by the new path |
| CLI (`render.rs` worker block, `leader/render.rs` summary) | "renamed old -> new" with the counts, through `terminal_safe` |
| App: worker panel Changed files (task 21), final review files (task 20) | letter "R", word "Renamed", the row shows `old` then `new` with the arrow hidden from screen readers and the words "Renamed from `old` to `new`" for them; the diff of 16.3 |
| Diff sources (16.3, task 27) | a renamed entry reads the old side at `old_path` |
| Repository and accept checks | unchanged (they do not read these lists) |

**Tests and snapshots.** `git.rs`: the existing `changed_files` tests that expect a move as deleted plus added are rewritten to expect `renamed` for a committed or staged move and to keep deleted plus added for an untracked move; new cases for a rename with edits (score under 100), a pure rename, a rename in `changed_files_between`, a numstat rename record, a `C` record, and `-M` holding with `diff.renames=false` in the repository's config. `log.rs` and `tests/api_wire.rs`: round-trips with and without `old_path`, and an old JSON row without it. `prompts.rs`: a new snapshot `tests/snapshots/prompts/notice_worker_succeeded_renamed.txt`; the existing `notice_worker_succeeded*.txt` snapshots are unchanged (their inputs have no rename). `accept.rs`: `read_result` with a renamed path shows the rename. CLI: `show` and the summary block print a rename. Frontend: `ChangedFiles` and `SummaryReview` tests for a renamed row. `src/bindings/ChangedFile.ts`, `BranchFile.ts` and `ChangedFileStatus.ts` regenerate; `npm run typecheck` then fails in `worker/messages.ts` and `leader/messages.ts` until tasks 20 and 21 add `renamed`.

#### 16.12 Leader brief: Briareu never merges (from task 16, decided by the user on 2026-11-14)

The real run (log, task 16) had a haiku leader recommend "Merge the orchestration branch" in `submit_summary`: the brief still let it assume the old final merge. Changes (task 32, runnable now):

- `prompts.rs::leader_brief`, step 7, after "...and your recommendation.": "Briareu never merges the orchestration branch into the user's branch and never commits there: the user applies the accepted work to their own folder as uncommitted changes and commits it themselves. Recommend what the user should check, fix or apply; never recommend a merge."
- `mcp/tools.rs` (the descriptions the leader reads in the tool schema): `SubmitSummaryArgs.verdict` reads "ready: done and backed by the checks; ready_with_issues: usable, the known issues say what is left; not_ready: should not be applied as it is" (it said "mergeable" and "merged"), and `recommendation` gets the description "What the user should do next. Briareu never merges: the user applies the result to their own folder."
- Snapshots `tests/snapshots/prompts/leader_brief.txt` and `leader_brief_minimal.txt` are regenerated; any `mcp/tests.rs` assertion on the schema text follows. Other mentions of merging (accept merges into the orchestration branch, merge conflicts between workers, the worker footer "Briareu merges your result once the leader accepts it") describe the orchestration branch and stay.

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

**Shared `.git` in bypass (addendum 2026-11-13)**

| Option | Verdict |
|---|---|
| Sandbox defaults only | rejected: `HEAD`, `packed-refs` and any ref writable from a shell redirect (task 2) |
| `denyWrite` on the whole common `.git` with `allowWrite` exceptions for `objects/`, the own refs and the own worktree folder | not expressible: `denyWrite` wins over `allowWrite` on nested paths, and `git add` failed (task 2 follow-up probe) |
| `denyWrite` on `refs/` or `objects/` | rejected: breaks the worker's own commits |
| Classify redirects and file writes into the common git dir in the hook | rejected as a layer: command text again (scripts, `$(git rev-parse --git-common-dir)`, other tools) |
| Deny-list of existing paths plus a ref check after every worker ("restrict + check") | **chosen by the user**: verified mechanism, commits keep working, and the check turns what the list cannot block into a visible notice |

**Worker `TMPDIR` root (addendum 2026-11-13)**

| Option | Verdict |
|---|---|
| `<data dir>/tmp/...` (the original design) | rejected: usually longer than the 75-byte sandbox limit (`~/.local/share/<app id>/...`) |
| `$XDG_RUNTIME_DIR` or `/tmp/briareu-<uid>` first | kept as fallbacks only: `XDG_RUNTIME_DIR` is not always set (and not on macOS), and `/tmp` needs the owner and symlink checks |
| `~/.config/briareu/tmp/<orch8>/<worker8>/` | **chosen by the user** ("from this path we do every separation we need"); 48 bytes on the verifying machine |

**Where an apply preview's diffs come from (addendum 2026-11-14)**

| Option | Correctness | Simplicity and robustness | Verdict |
|---|---|---|---|
| A. Keep the versions the preview judged, in memory, keyed by token | the diff is exactly what the preview decided and what the apply writes while the token holds; shows the folder at preview time (rule 41) | memory bounded by the cap and the TTL; an expired preview asks for Refresh | **chosen** |
| B. Recompute the whole analysis on each request and compare the token | exact, but shows the folder at click time, not at preview time | one `cat-file` process per changed path on every click: seconds on large previews | rejected |
| C. Recompute only the requested path | the folder checks are not per path (`file_directory` depends on everything the apply deletes; renames pair paths), so one path alone can be judged differently | a second code path that can drift from the engine | rejected |
| D. Return every file's diff with the preview | exact | huge responses for hundreds of files, against "only the selected file" | rejected |

**Line diff (addendum 2026-11-14)**

| Option | Verdict |
|---|---|
| `similar` (Apache-2.0, maintained, deadline support, context grouping) | **chosen**; exact version pinned when task 24 adds it, after `dep-audit` |
| `imara-diff` (Apache-2.0, histogram, faster) | close second; no deadline, last release June 2025; speed does not matter under the 1 MiB limit |
| `git diff --no-index` on temporary files | rejected: a process and temporary files per diff, user configuration to neutralize (`diff.external`, `diff.algorithm`, textconv), and unified-diff parsing |
| A hand-written Myers | rejected: no reason to own it |

**Conflict-markers confirmation in the API (addendum 2026-11-14)**

| Option | Verdict |
|---|---|
| `conflict_markers: Option<MarkersConfirmation>` with the counts the user saw, bound to the token (chosen) | a client cannot write markers by a stray boolean; the core checks the counts against the same preview |
| Keep `conflict_markers: bool`, guard only in the UI | rejected: the rule would hold in one client only |
| A separate `confirm_conflict_markers` call returning a one-time confirmation id | rejected: a second stateful step in the core for what the token already binds |

**Recording the confirmation (addendum 2026-11-14)**: no migration, from the normalized mode and `created_at` plus the `apply_prepared` field (chosen), against a `markers_confirmed_at` column (the same fact twice).

**Marker lines (addendum 2026-11-14)**

| Option | Verdict |
|---|---|
| A second `git merge-file` with another marker size, lines that differ are markers (chosen) | exact; content lines never move |
| Match `<<<<<<<`, `=======`, `>>>>>>>` text | rejected: `=======` is an ordinary line in Markdown and reStructuredText |
| Parse the conflict regions | rejected: ambiguous when the user's own text holds a marker-like line |

**Marker label (addendum 2026-11-14)**: deterministic per orchestration (and task in manual mode) (chosen), against the apply's own short id, which does not exist at preview time, so the view and the write would differ on the label line.

**Renames in the worker list (addendum 2026-11-14)**: pair what git tracks with `-M` (chosen: the same rule as the apply preview, no write anywhere), against a private copy of the worker's index with `git add -N` for untracked files (pairs uncommitted moves too, but a second index to manage, a git behavior to pin, and lists that disagree with **Apply this result**).

**A worker's diff after its worktree is gone (addendum 2026-11-14)**: record the result commit in `workers` (chosen), against deriving it only from `accept_commit` and `leftover_commit` (covers accepted and leftover cases only) or the branch tip (gone at the clean-up).

## Trade-offs

- The apply engine is more code than a `git merge` in the folder, in exchange for never touching the user's index, refs, stash or objects, exact undo, and crash recovery.
- Per-file atomic renames, not a folder-wide transaction: a crash is repaired at the next start, not prevented. An editor saving the same file in the microseconds between the re-check and the rename can lose that save.
- Bypass needs `bubblewrap` and `socat` on Linux and is unavailable on native Windows: the constraint becomes enforced instead of trusted.
- The guard is best-effort on command text (rule 2d); scripts and other tools can reach a remote. The sandbox confines writes in bypass, not network.
- Observation stops a bypassed worker only after one command ran.
- A rename on one side and an edit on the other is a conflict, not a follow-the-rename merge (the plan's rule 8).
- Addendum 2026-11-13: repository metadata in bypass is restricted, not sealed. New refs, branches created after launch, `objects/` and broken ref files stay writable; the check reports ref changes only after the worker ended, cannot tell the user's own commits or branch switches from the worker's (they show in the notice too), and does not look at `objects/`.
- Addendum 2026-11-13: the worker `TMPDIR` lives in the user's home instead of the data dir, which adds a second folder tree to sweep (with an owner file per orchestration, so data dirs never sweep each other's folders).
- Addendum 2026-11-14: the preview cache holds file contents in memory (up to 256 MiB, 30 minutes unused) in exchange for exact, instant diffs; a restart or an eviction makes the user press Refresh.
- Addendum 2026-11-14: a whole file is shown only up to 20,000 lines; longer files keep the folded view and **Open folder**.
- Addendum 2026-11-14: rename detection in the worker and branch lists sees what git tracks (committed or staged); a manual worker's uncommitted move of an untracked file still shows as a deleted and an added file, like the apply preview (Design 16.11). Git's rename limit can skip detection on very large diffs.
- Addendum 2026-11-14: diffs of rejected attempts and of removed manual worktrees last only as long as git keeps their commits; then the viewer says why they are unavailable.
- Addendum 2026-11-14: the CLI's diff has no color; the sign and `!` carry everything.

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

Addendum 2026-11-13:

- `orchestrator/sandbox.rs` (deny-list, on real temporary repositories with a linked worktree, a second orchestration's worktree and branch, user branches `main` and `feature/x`, a tag, packed and loose refs): exactly the entries of section 8.2; missing paths left out (no `logs/HEAD` with `core.logAllRefUpdates=false`, no `refs/tags` folder); `packed-refs` created empty when missing and never truncated when present; packed-only branches add no entry; the worker's own worktree folder and own branch absent; every orchestration branch present; `reftable` (when the installed git supports it) leaves out the ref entries; the `TMPDIR` limit per platform.
- `adapter/claude_code.rs`: bypass settings carry `sandbox.filesystem.denyWrite` from `SandboxSpec.deny_write`; acceptEdits settings have no `sandbox` block.
- `runner.rs` (`TMPDIR`): path `<temp root>/<orch8>/<worker8>/`, both levels 0700, `.owner` written, folder removed after the final state (also after a failure and a cancel); a long `temp_root` with a sandboxed worker falls back to `XDG_RUNTIME_DIR`, then to `/tmp/briareu-<uid>`; a `/tmp/briareu-<uid>` that is a symlink, owned by another uid or not 0700 is refused; no root fitting fails with `sandbox_unavailable`; a non-sandboxed worker keeps `temp_root` whatever its length; the startup sweep removes this data dir's inactive worker folders and orphaned orchestration folders and leaves another live data dir's folders and active workers' folders.
- `BRIAREU_TMP_ROOT`: CLI `data_dir.rs` and `src-tauri/src/data_dir.rs` unit tests (set beats the default, empty counts as unset, relative refused); `crates/briareu-cli/tests/cli_support/` sets it on every spawned command, and a CLI test running a worker shows its `TMPDIR` under that folder.
- `runner.rs` (bridge failure): a sandboxed worker whose Bash result has `failed to initialize` and `bridge sockets` (fake agent `bash` step printing the recorded text and exiting 1) ends `failed(sandbox_unavailable)` at once; the same text in a non-sandboxed worker or in a successful result does not stop it.
- `orchestrator/repo_check.rs` (real temporary repositories): no change -> nothing written; a new user branch, a moved user branch, a deleted tag, a broken (empty) ref file, a detached or switched `HEAD` -> one `repository_changed` record and notice with each change; changes under `briareu/<own id>/` and to the own orchestration branch ignored; another orchestration's recorded branches ignored, an unrecorded `briareu/<other id>/x` reported; `refs/remotes/` ignored only with remotes allowed; two overlapping workers report one change once; a git failure or a missing snapshot -> `repository_unchecked`; recovery checks an interrupted worker from its `.refs.json` and deletes it.
- `store/tests.rs`: migration `0005` from a v4 database with real notices (rows kept, `bak-v4` written, new kinds accepted, an unknown kind still refused); `NoticeBody` with and without the new fields; `notices_of_kind`.
- `api`: `NoticeView` round-trips with `refs`, `head` and `message`; `tests/api_apply.rs` (or a new `tests/api_repo_check.rs`) with the fake agent: a `bash` step `git rev-parse HEAD > "$(git rev-parse --git-common-dir)/refs/heads/brandnew"` (a redirect the guard does not classify) gives the notice in `get_orchestration` and `NeedsUser.notices`.
- CLI: `show` lists both notice kinds; the live stream prints both records.
- Frontend: Needs you rows for both kinds (copy, Dismiss), the activity lines, `needsYou.ts` counts.

Addendum 2026-11-14:

- `diff/tests.rs` (pure, table-driven): every body row of Design 16.1 in order (submodule, symlink, too large by size, binary by NUL and by attribute, identical, line endings LF to CRLF, CRLF to LF and mixed, text); context 3 and hunk merging at a gap of 6 and 7; `folded_before` and `folded_after`; whole file within and over 20,000 lines; more than 5,000 changed lines; a 2,001-character line cut on a multi-byte boundary; invalid UTF-8 replaced; a line whose ending alone changed (`eol_only`); no final newline on either side; added and deleted files; mode only, mode with content; rename with and without content change; existing marker lines as context; `markers::flags` on merge and diff3 output, with a user line equal to `=======`, and with mismatched line counts (`None`); a property test that applying the whole-file hunks to the old text gives the new text.
- `apply/tests/preview_files.rs` (real repositories, the matrix cases): for every written path, `PreviewItem` `after` equals the bytes on disk after the apply; for every text conflict, `markers` equals the bytes written in markers mode (same label and conflict style, merge, diff3 and zdiff3); `PreviewFiles` of a `changed` outcome describes the new state; the token changes with `merge.conflictStyle`; the deterministic label in both modes; `resolution` and `agent_version` per conflict kind; a version over 1 MiB is kept as `TooLarge`; `binary_attribute` for non-contested paths does not change any decision (the whole existing matrix still passes).
- `git.rs`: `merge_file` with `marker_size`; `tree_entry` (literal path, missing path, gitlink, symlink); `object_size`; `commit_exists` after `git gc --prune=now` of an unreachable commit; `has_uncommitted` with an untracked file.
- `store/tests.rs`: migration `0006` from a v5 database with real worker rows (`bak-v5`, both columns default); the patch with the `changed_files` record; records with and without the new fields.
- `runner.rs`: after a manual worker leaves an untracked file, `result_commit` is the worktree `HEAD` and `result_uncommitted` is true; after a leader worker with leftovers, `result_commit` is the leftover commit and `result_uncommitted` false.
- `orchestrator/diff.rs`: cache insert, replace, TTL, budget eviction and a single preview over the cap; `preview_expired` for another token; `get_apply_diff` views for each row of rule 25 and each conflict kind of rule 26 (renamed by you shows the file at its new name); an edit in the folder after the preview does not change the diff (rule 41); `get_change_diff` from the worktree, from `result_commit` after removing the worktree, from each fallback, and each unavailable reason; a running worker is `conflict`; a path outside the list is `not_found`; a worktree path through a symlink is `outside_folder`; neither method writes an entry (the store's last event id is unchanged) nor takes the repository lock.
- `orchestrator/apply.rs`: the confirmation table of Design 16.6 row by row (stale token, no confirmation, matching counts, mismatched counts, no conflicts with a confirmation), the mode normalized to `clean`, `created_at` equal to the receipt time, `apply_prepared.conflicts_confirmed_at`.
- `api`: wire round-trips for every type of Design 16.7 and the new fields; `tests/api_diff.rs` end to end with the fake agent (a manual worker and a leader orchestration): diffs of a preview, of a worker before and after the clean-up, of the branch; `apply` with a stale confirmation returns `changed`.
- CLI (`tests/lead.rs`, `tests/apply.rs`, new `tests/show_diff.rs`): the rows of Design 16.6's CLI table; `diff` by number and by path, `diff ... whole`, `diff` keeps the preview for `apply markers`, `apply markers` refused without conflicts, the grouped conflicts; `show --diff` for `branch`, a subtask ref, a worker id, with and without `--file`, `--json`; control and bidi characters in a file escaped; "Too large to show" prints the folder path.
- Tauri: `open_repository_folder` resolution tests (recorded path opens, another path or a removed folder refused).
- Renames in the lists: the tests and snapshots of Design 16.11.
- Leader brief: `leader_brief.txt` and `leader_brief_minimal.txt` regenerated with the sentence of Design 16.12; the `submit_summary` schema descriptions say "applied", not "merged".
- Frontend (Vitest): `diffModel.test.ts` (rows, change indices, labels, control-character mapping); `DiffViewer.test.tsx` (every body and state, whole file, Previous and Next by button and Alt+Up and Alt+Down, screen-reader prefixes, copy excludes gutters); `DiffFileList.test.tsx` (one tab stop, arrows, Enter moves focus, Escape returns); `DiffPane.test.tsx`, `ChangesDialog.test.tsx`, `useFileDiff.test.tsx` (loading, error and Try again, `preview_expired`); `ApplyDialog.test.tsx` (the new states: diff while Apply stays enabled, Refresh, the conflict tabs, no apply button in conflicts, `confirm_markers` focus on Back, Enter on Back goes back, Enter elsewhere never applies, Escape back, both button texts, the counts sent, `changed` voids the confirmation); `ChangedFiles.test.tsx`; `SummaryReview.test.tsx` (View changes, branch files); store tests for the new calls.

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
| Bug | launch settings test; task 2 real check; task 16 headless check; `TMPDIR` root and fallback tests (addendum 2026-11-13) |
| 2b, other branch, by file writes (addendum 2026-11-13) | deny-list tests; repository check tests; task 16: a redirect into the common `HEAD` fails read-only, a redirect creating `refs/heads/brandnew` is reported |
| Decision 2 (skip-prompts runs everything) | launch settings test; task 2 item 11; Verification headless step 1 |
| 9 as tightened, 52, 53, 54 (addendum 2026-11-14) | `ApplyDialog` conflicts and `confirm_markers` tests; orchestrator confirmation table; API `conflicts` without a confirmation; desktop check 12 |
| 24 as tightened, 55 (addendum 2026-11-14) | CLI tests of Design 16.6's table; headless check 8 |
| 25, 26 | `preview_files.rs`; `orchestrator/diff.rs` views; `ApplyDialog` preview and conflict tabs |
| 27 | `ApplyDialog`: Apply and Cancel enabled while a diff loads or fails |
| 28, 30 | `get_change_diff` worker tests; `ChangedFiles` tests |
| 29 | branch diff tests; `SummaryReview` and `ChangesDialog` tests |
| 31 | `diff/tests.rs` hunks, folds, whole file; `DiffViewer` Previous and Next |
| 32 | `preview_files.rs` after and markers equal the written bytes (CRLF attribute case included); worker diff from a worktree and from a commit with `text eol=crlf` |
| 33 to 37 | `diff/tests.rs` rows (line endings, rename, mode, binary, symlink, submodule, existing markers) and `markers::flags` |
| 34 in worker and branch lists | the rename tests of Design 16.11 (`git.rs`, `prompts.rs`, `accept.rs`, CLI, `ChangedFiles`, `SummaryReview`) |
| 20, 21 (leader brief, from task 16) | `leader_brief*.txt` snapshots carry the never-merge sentence; tool schema text without "merge" |
| 38, 39 | limit and UTF-8 tests; `DiffViewer` too large with Open folder; `open_repository_folder` |
| 40 | one `diff` module and one viewer for every subject (tests above run on all three) |
| 41 | cache test: an edit after the preview leaves the diff; Refresh test; `changed` on apply |
| 42 to 45 | `get_change_diff` source and unavailable tests |
| 46 | `DiffViewer`: no edit control, gutters not selectable |
| 47 | no entry written by the diff methods; no content in `tracing`; no change to agent prompts or tools |
| 48 | `DiffViewer` and `useFileDiff` states |
| 49, 50, 51 | `DiffFileList`, `DiffViewer` keyboard and screen-reader tests; `check:tokens` contrast pairs; desktop checks 11 to 16 |
| 57 | `tests/show_diff.rs`, loop `diff` tests; headless checks 7 and 9 |

## Implementation order

<!-- One block per task, in exactly this shape: /implement reads it without interpreting prose. Each task is small enough for one PR. Backend and data tasks come before the clients that consume them. `Files` lists every path (globs allowed) the task may write: it becomes the agent's allowed_paths, so a list that is too narrow turns into scope requests. /implement only changes `Status`. -->

### Task 1 - Prototype of the screens

- **Stack:** frontend-react
- **Files:** `docs/concepts/ui-mockups/screens/{new,new-manual,running,board,activity,summary,completed,manual,apply,dialogs,states}.html`, `docs/concepts/ui-mockups/index.html`, `docs/concepts/ui-mockups/README.md`, `docs/concepts/ui-mockups/assets/app.css`
- **Depends on:** -
- **Done when:** every mockup of Design section 13 exists in both themes at 1440 by 900 with the story's data, and the user approved them (recorded in the log); tasks 17 to 21 do not start before. Addendum 2026-11-13: this includes the repository notice rows in `states.html` and the repository line in `activity.html` (section 13), with the copy of section 8.2. Addendum 2026-11-14: approved by the user on 2026-11-14; the code-diff states are its follow-up, task 23.
- **Status:** done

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
- **Status:** done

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
- **Status:** done

### Task 4 - Migration 0004, rows, change sets, reads, records

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/store/migrations/0004_apply.sql`, `crates/briareu-core/src/store/{mod.rs,rows.rs,read.rs,writer.rs,tests.rs}`, `crates/briareu-core/src/store/writer/apply.rs`, `crates/briareu-core/src/log.rs`, `crates/briareu-core/src/state.rs`, `crates/briareu-core/src/id.rs`
- **Depends on:** -
- **Done when:** store tests pass, including migrating a v3 database with real rows (backup `bak-v3` written), apply and notice inserts and patches with their entries, the in-flight unique index, and the new records' JSON.
- **Status:** done

### Task 5 - Git plumbing for applies; final merge removed from git

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/git.rs`
- **Depends on:** Task 3
- **Done when:** the `git.rs` tests of Testing pass on temporary repositories; `Hooks::Run` is gone and Briareu's own merges keep `--no-verify`.
- **Status:** done

### Task 6 - Apply engine

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/apply/**`, `crates/briareu-core/src/lib.rs`, `crates/briareu-core/tests/apply_*.rs`, `crates/briareu-core/tests/support/**`, `crates/briareu-core/Cargo.toml`, `Cargo.toml`, `Cargo.lock`
- **Depends on:** Task 5
- **Done when:** the plan, path, writer and snapshot unit tests and the whole real-repository matrix of Testing pass (engine-level: prepare, commit, undo, recover called directly), with fault injection behind `#[cfg(test)]`.
- **Status:** done

### Task 7 - Orchestrator: apply, undo, pending work, recovery, merge removal

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/orchestrator/{apply.rs,mod.rs,recovery.rs,registry.rs}`, `crates/briareu-core/src/orchestrator/leader/{review.rs,mod.rs,tests/review.rs}`, `crates/briareu-core/src/orchestrator/tests.rs`
- **Depends on:** Task 4, Task 6
- **Done when:** orchestrator tests pass for preview, apply, undo, dismiss, pending computation (reruns, undone applies, manual), blockers, the repository lock across two orchestrations, recovery of `applying` and `undoing` rows at start, and approval without any merge; no `merge_into_base` code remains.
- **Status:** done

### Task 8 - Git guard classifier and checks

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/git_guard.rs`, `crates/briareu-core/src/lib.rs`, `crates/briareu-core/src/orchestrator/leader/checks.rs`
- **Depends on:** Task 3
- **Done when:** the table-driven classifier tests and the checks refusal tests of Testing pass.
- **Status:** done

### Task 9 - Fake agent plays HTTP hooks

- **Stack:** backend-rust
- **Files:** `crates/briareu-fake-agent/src/**`, `crates/briareu-fake-agent/tests/scenarios.rs`, `crates/briareu-fake-agent/Cargo.toml`, `crates/briareu-core/tests/fake_agent_templates.rs`, `Cargo.lock`
- **Depends on:** Task 2
- **Done when:** the fake agent reads `--settings=<file>`, calls PreToolUse before a scripted Bash step (deny gives the denial lines of the task 2 fixture, server down blocks) and PostToolUse after it, and a `skip_hooks` option runs a Bash step without calling the hook; scenario and template tests pass.
- **Status:** done

### Task 10 - Worker launch: guard settings, deny rules, TMPDIR, sandbox, version floor, footers

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/adapter/{mod.rs,claude_code.rs}`, `crates/briareu-core/src/runner.rs`, `crates/briareu-core/src/runner/tests.rs`, `crates/briareu-core/src/orchestrator/{dispatch.rs,sandbox.rs,mod.rs,tests.rs}`, `crates/briareu-core/src/orchestrator/leader/{dispatch.rs,prompts.rs,tests.rs}`, `crates/briareu-core/src/git.rs`, `crates/briareu-core/src/api/mod.rs`, `crates/briareu-core/tests/api_support/**`, `crates/briareu-core/tests/claude_code_adapter.rs`, `crates/briareu-core/tests/snapshots/**`, `crates/briareu-cli/src/{data_dir.rs,session.rs}`, `crates/briareu-cli/tests/cli_support/**`
- **Depends on:** Task 2, Task 8
- **Done when:** adapter tests assert the args and settings file for acceptEdits, bypass with and without remotes, and the isolation flags; runner tests show the settings file written 0600 and removed, `TMPDIR` created per worker and removed at the end, `cli_too_old` and `sandbox_unavailable` failures; a worker without a guard cannot launch; footer snapshots updated. Addendum 2026-11-13: bypass settings carry the `denyWrite` list of Design 8.2, and the `orchestrator/sandbox.rs` deny-list tests of Testing pass on real repositories (`packed-refs` created empty when missing, missing paths left out, own worktree and branch absent, orchestration branches present); `TMPDIR` is `<temp root>/<orch8>/<worker8>/` (default `~/.config/briareu/tmp`, `OrchestratorConfig.temp_root` and `CoreConfig.temp_root`) with `.owner`, the length check against the platform limit, the `XDG_RUNTIME_DIR` and `/tmp/briareu-<uid>` fallbacks with their owner checks, and the startup sweep of Design 7.3, each covered by the runner tests of Testing; core test helpers set `temp_root` under their temporary directory; the CLI honors `BRIAREU_TMP_ROOT` (unit tests in `data_dir.rs`: set beats the default, empty counts as unset, relative refused) and the CLI test support sets it to a temporary folder on every spawned command, so no test writes under the real home; a sandboxed worker whose Bash result reports `failed to initialize` and `bridge sockets` ends `failed(sandbox_unavailable)` at once.
- **Status:** done

### Task 11 - Hook endpoint, observation, records and notices

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/mcp/{mod.rs,auth.rs,hooks.rs,tests.rs}`, `crates/briareu-core/src/orchestrator/{guard.rs,mod.rs,dispatch.rs,repo_check.rs,recovery.rs,tests.rs}`, `crates/briareu-core/src/orchestrator/leader/{dispatch.rs,mod.rs,tests.rs}`, `crates/briareu-core/src/runner.rs`, `crates/briareu-core/src/runner/tests.rs`, `crates/briareu-core/src/git.rs`, `crates/briareu-core/src/log.rs`, `crates/briareu-core/src/store/migrations/0005_repository_notices.sql`, `crates/briareu-core/src/store/{mod.rs,rows.rs,read.rs,tests.rs}`, `crates/briareu-core/src/store/writer/apply.rs`, `crates/briareu-cli/src/entry.rs`
- **Depends on:** Task 7, Task 9, Task 10
- **Done when:** with the fake agent, a refused `git push` is denied and recorded in both orchestration modes and in bypass; with remotes on it runs and creates a notice; the server down blocks; a skipped hook stops the worker with `guard_bypassed`; manual orchestrations start the server with tool-less tokens. Addendum 2026-11-13: the repository check of Design 8.2 runs after every worker of both modes: the runner writes `run/<worker id>-<attempt>.refs.json` (0600) before spawning, the orchestrator compares after the run and deletes it, and recovery checks an interrupted worker from its file; the `orchestrator/repo_check.rs` and store tests of Testing pass, including migration `0005` from a v4 database (`bak-v4`); with the fake agent, a `bash` step that creates `refs/heads/brandnew` by a shell redirect gives one `repository_changed` record and notice in the worker's log, and a git failure gives `repository_unchecked`; `crates/briareu-cli/src/entry.rs` gets provisional lines for the two records so the workspace builds (task 14 refines them).
- **Status:** done

### Task 12 - Creation input, sandbox support, bypass refusal

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/orchestrator/{mod.rs,validate.rs,sandbox.rs}`, `crates/briareu-core/src/orchestrator/leader/create.rs`, `crates/briareu-core/tests/api_validation.rs`
- **Depends on:** Task 4, Task 10
- **Done when:** `allow_git_remotes` is stored and passed to launches; `bypass_permissions` is refused with `bypass_unavailable` when the sandbox is not available (detection tested with a fake `PATH`); validation tests pass.
- **Status:** done

### Task 13 - API, views, subscription, bindings

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/api/{mod.rs,types.rs,dispatch.rs,views.rs,subscription.rs,error.rs}`, `crates/briareu-core/tests/api_*.rs`, `crates/briareu-core/tests/api_support/**`, `src/bindings/**`
- **Depends on:** Task 7, Task 11, Task 12
- **Done when:** the API methods and types of Design section 4 work end to end in `tests/api_apply.rs` with the fake agent; wire round-trips pass (addendum 2026-11-13: including `NoticeView` with the kinds `repository_changed` and `repository_unchecked` and the fields `refs`, `head`, `message`, `RefChange` and `HeadChange`, and `NeedsUser.notices` counting them); the merge methods are gone; bindings regenerated and committed; `npm run typecheck` shows only the errors tasks 17 to 21 fix (listed in the log).
- **Status:** done

### Task 14 - Headless CLI

- **Stack:** backend-rust
- **Files:** `crates/briareu-cli/src/**`, `crates/briareu-cli/tests/**`
- **Depends on:** Task 13
- **Done when:** the CLI tests of Testing pass, including the loop's `apply`, `apply yes`, `apply markers`, `undo`, the `merge` message, top-level `apply` and `undo` exit codes, `show` sections and `--json`. Addendum 2026-11-13: `show` and the live stream print the `repository_changed` and `repository_unchecked` notices and records with the copy of Design 8.2 (ref names escaped).
- **Status:** done

### Task 15 - Tauri: open worktree

- **Stack:** backend-rust
- **Files:** `src-tauri/src/{commands.rs,lib.rs,data_dir.rs}`, `src-tauri/build.rs`, `src-tauri/capabilities/default.json`, `src-tauri/Cargo.toml`, `Cargo.toml`, `Cargo.lock`
- **Depends on:** Task 13
- **Done when:** `open_worktree` opens a recorded worktree and refuses other paths and removed ones (unit-tested resolution); `cargo clippy -p briareu-desktop --all-targets --locked -- -D warnings` passes after `npm run build`; the plugin version is pinned and reviewed. Addendum 2026-11-13: the desktop app honors `BRIAREU_TMP_ROOT` as Design 7.3 says (unit tests in `src-tauri/src/data_dir.rs`: set beats the default, empty counts as unset, relative refused) and passes it as `CoreConfig.temp_root`.
- **Status:** done

### Task 16 - Real-run check (headless, real Claude Code)

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/orchestrator/leader/prompts.rs`, `crates/briareu-core/src/runner.rs`, `docs/concepts/agent-cli-contracts.md`, `crates/briareu-core/tests/fixtures/claude_code/**`
- **Depends on:** Task 14
- **Done when:** the headless scenario of Verification passes with real Claude Code and haiku, and its results are recorded in `agent-cli-contracts.md`.
- **Status:** done

### Task 17 - Frontend store, libs and toast action

- **Stack:** frontend-react
- **Files:** `src/lib/{appStore.ts,appState.ts,transport.ts,bridge.ts,needsYou.ts,format.ts}`, `src/lib/*.test.ts`, `src/test/{fakeTransport.ts,fixtures.ts}`, `src/ui/{Toast.tsx,Toast.module.css,Toast.test.tsx,toastContext.ts}`
- **Depends on:** Task 1, Task 13, Task 15, Task 23, Task 28, Task 30
- **Done when:** store and lib tests pass for apply, undo, preview, dismiss, notices (addendum 2026-11-13: both repository notice kinds included in `needsYou.ts`) and `openWorktree`; the toast action works by mouse and keyboard and keeps the toast while focused. Addendum 2026-11-14: the transport and store also offer `getApplyDiff` and `getChangeDiff` (results returned, never kept in the global state), `apply` takes the `MarkersConfirmation` (no boolean), `bridge.ts` has `openRepositoryFolder` with the codes of `openWorktree`, the error map has `preview_expired`, and `format.ts` formats byte sizes; tests cover each.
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
- **Depends on:** Task 17, Task 31
- **Done when:** component tests pass for every dialog state, the header actions, Undo from toast, activity and header, notice rows with Dismiss, and the activity lines (addendum 2026-11-13: the repository changed and repository not checked rows and lines, with the copy of Design 8.2); the screens match the approved mockups in both themes. Addendum 2026-11-14: the apply dialog is built as Design 16.9 says, from the components of task 31: the wider preview with the file list and the diff viewer, "As of HH:MM" and **Refresh**, Apply and Cancel enabled while a diff loads or fails; the conflicts state with the three views and only **Cancel** and **Review conflict markers**; the `confirm_markers` step (groups, the markers view of the first file open, focus on **Back**, Enter alone never confirms, Escape back, the named button sending the preview's counts, a `changed` outcome voiding the confirmation); `preview_expired` offers Refresh; the activity line of an apply with markers says when they were confirmed; the `ApplyDialog` tests of Testing (addendum 2026-11-14) pass and the dialog matches the mockups of task 23.
- **Status:** pending

### Task 20 - Final review and completed view without merge

- **Stack:** frontend-react
- **Files:** `src/components/leader/{SummaryReview.tsx,SummaryReview.module.css,SummaryReview.test.tsx,CompletedView.tsx,CompletedView.module.css,CompletedView.test.tsx,MergeAction.tsx,mergeBlocker.ts,CleanupResult.tsx,messages.ts}`
- **Depends on:** Task 19, Task 31, Task 33
- **Done when:** Apply is the primary action while work is pending and Approve works without it; the completed view lists applies and offers Apply when work is pending; the old merge record shows read-only; `MergeAction.tsx` and `mergeBlocker.ts` are deleted; tests pass. Addendum 2026-11-14: each subtask of "what each subtask did" offers **View changes**, opening `ChangesDialog` on the accepted attempt (`worker { accepted_worker_id }`, its `changed_files`); each file of "files changed on the branch" opens `ChangesDialog` on `branch { summary_id }` with that file selected; tests cover both and the screen matches `summary.html` of task 23; a renamed file of the branch shows as Design 16.11 says (letter, words, both paths).
- **Status:** pending

### Task 21 - Manual orchestration: Apply this result, Applied mark, Open folder

- **Stack:** frontend-react
- **Files:** `src/components/board/{BoardCard.tsx,BoardCard.module.css,BoardCard.test.tsx,cardModel.ts,cardModel.test.ts,messages.ts}`, `src/components/worker/{WorkerPanel.tsx,WorkerPanel.module.css,WorkerPanel.test.tsx}`, `src/test/workerPanel.tsx`, `src/components/worker/{ChangedFiles.tsx,ChangedFiles.module.css,ChangedFiles.test.tsx,messages.ts}` (addendum 2026-11-14)
- **Depends on:** Task 19, Task 31, Task 33
- **Done when:** Apply this result shows only on succeeded, not-applied workers and opens the apply dialog for that worker; the Applied mark follows applies and undos; Open folder appears next to the worktree path while the worktree exists; tests pass. Addendum 2026-11-14: in every worker panel (leader and manual orchestrations), Changed files is a `DiffPane` over `get_change_diff { worker }`: selecting a file shows its diff with **Back to files**, the basis line stays, rule 30's texts stay, the rule 44 note shows when `uncommitted_unavailable`, and unavailable diffs show their reason; a renamed file shows as Design 16.11 says (letter "R", both paths, the words for screen readers); `ChangedFiles` tests pass and the panel matches `manual.html` and `running.html` of task 23.
- **Status:** pending

### Task 22 - End-to-end check in the desktop app

- **Stack:** frontend-react
- **Files:** `crates/briareu-core/tests/fixtures/claude_code/**`
- **Depends on:** Task 16, Task 18, Task 20, Task 21, Task 29, Task 30, Task 32
- **Done when:** every Verification command passes and the user confirms the manual desktop checks; a defect this check finds is fixed through a scope request on the files it needs (logged); the collected `needs_docs` go to `docs-writer` (Design section 15). Addendum 2026-11-14: including headless checks 7 to 10 and desktop checks 11 to 16 of Verification.
- **Status:** pending

### Task 23 - Prototype follow-up: code diffs and the conflict-markers step (addendum 2026-11-14)

- **Stack:** frontend-react
- **Files:** `docs/concepts/ui-mockups/screens/{apply,states,manual,running,summary}.html`, `docs/concepts/ui-mockups/index.html`, `docs/concepts/ui-mockups/README.md`, `docs/concepts/ui-mockups/assets/app.css`
- **Depends on:** -
- **Done when:** every mockup state of Design 13's 2026-11-14 table exists in both themes and both modes at 1440 by 900 (and the apply dialog and the overlaying inspector at 960 by 600) with the story's data, the diff tokens of Design 16.10 shown as mockup variables, and the user approved the states and the proposed tokens (recorded in the log); tasks 17 and 19 to 21 do not start before. Can start now.
- **Status:** done

### Task 24 - Diff module (addendum 2026-11-14)

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/diff/**`, `crates/briareu-core/src/lib.rs`, `crates/briareu-core/Cargo.toml`, `Cargo.toml`, `Cargo.lock`, `src/bindings/**`
- **Depends on:** -
- **Done when:** `diff::compute` and `markers::flags` implement Design 16.1 with the wire types of Design 16.7 that belong to a diff (`CodeDiff`, `CodeDiffBody`, `CodeHunk`, `CodeLine`, `CodeLineKind`, `CodeChange`, `CodeVersion`, `ModeChange`, `LineEnding`, `TooLargeReason`, `DiffUnavailableReason`, `FolderRef`) deriving `TS` with `#[ts(export)]`; `similar` added at an exact reviewed version (`dep-audit`); the `diff/tests.rs` cases of Testing (addendum 2026-11-14) pass; the new bindings are generated.
- **Status:** done

### Task 25 - Engine: preview file versions, deterministic markers, conflict resolution (addendum 2026-11-14)

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/apply/**`, `crates/briareu-core/src/git.rs`, `crates/briareu-core/src/orchestrator/{apply.rs,tests.rs}`, `crates/briareu-core/src/log.rs`
- **Depends on:** Task 24
- **Done when:** Design 16.2 holds: `Target.marker_label` set by the orchestrator (both labels of Design 2.3), `prepare` with the folder's conflict style and the label, the token hashing both, `merge_file` with `marker_size`, `Prepared` and `PreviewFiles` returned by `prepare` and by the `changed` and `conflicts` outcomes, `ApplyConflict.resolution` and `agent_version`; the `apply/tests/preview_files.rs` and `git.rs` tests of Testing (addendum 2026-11-14) pass, and the existing engine and orchestrator tests still pass.
- **Status:** done

### Task 26 - Worker result commit: migration 0006 and the runner (addendum 2026-11-14)

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/store/migrations/0006_worker_result.sql`, `crates/briareu-core/src/store/{mod.rs,rows.rs,read.rs,writer.rs,tests.rs}`, `crates/briareu-core/src/store/writer/**`, `crates/briareu-core/src/log.rs`, `crates/briareu-core/src/runner.rs`, `crates/briareu-core/src/runner/tests.rs`, `crates/briareu-core/src/git.rs`
- **Depends on:** -
- **Done when:** Design 16.4 holds: migration `0006` from a v5 database (`bak-v5`), the two columns on `WorkerRow` and `WorkerPatch`, the runner filling them at step 9 with the fields on the `changed_files` and `changed_files_error` records; the store and runner tests of Testing (addendum 2026-11-14) pass.
- **Status:** done

### Task 27 - Orchestrator: preview cache, diff sources, markers confirmation (addendum 2026-11-14)

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/orchestrator/{diff.rs,apply.rs,mod.rs,registry.rs,tests.rs}`, `crates/briareu-core/src/orchestrator/leader/tests.rs`, `crates/briareu-core/src/git.rs`, `crates/briareu-core/src/apply/mod.rs`, `crates/briareu-core/src/log.rs`, `crates/briareu-core/src/store/read.rs`
- **Depends on:** Task 25, Task 26, Task 33
- **Done when:** Design 16.3, 16.5 and the core part of 16.6 hold: the preview cache (replace, TTL, budget, `preview_expired`), `get_apply_diff` with every view of rules 25 and 26 and the marker flags, `get_change_diff` for workers and branches with the fallback chain and each unavailable reason, the confirmation table, the normalized mode, `created_at` at receipt and `apply_prepared.conflicts_confirmed_at`; the `orchestrator/diff.rs`, `orchestrator/apply.rs` and `git.rs` tests of Testing (addendum 2026-11-14) pass.
- **Status:** done

### Task 28 - API: diff methods, confirmation, bindings (addendum 2026-11-14)

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/api/**`, `crates/briareu-core/tests/api_*.rs`, `crates/briareu-core/tests/api_support/**`, `src/bindings/**`, `crates/briareu-cli/src/{leader/mod.rs,commands/apply.rs,error.rs}`
- **Depends on:** Task 27
- **Done when:** `get_apply_diff`, `get_change_diff`, the `apply` parameter `conflict_markers: Option<MarkersConfirmation>`, `ApplyPreview.as_of`, `ApplyConflict.resolution` and `agent_version`, `ApplyView.conflicts_confirmed_at` and `ApiErrorCode::PreviewExpired` work end to end in `tests/api_diff.rs`; wire round-trips pass; bindings regenerated; the CLI compiles with the new `apply` signature (the loop and `briareu apply` send the counts of the preview they hold; `preview_expired` maps to exit 2), with no other CLI change.
- **Status:** pending

### Task 29 - CLI: diffs and the explicit markers command (addendum 2026-11-14)

- **Stack:** backend-rust
- **Files:** `crates/briareu-cli/src/**`, `crates/briareu-cli/tests/**`
- **Depends on:** Task 28
- **Done when:** Design 16.6's CLI table and Design 16.8 hold: the numbered and grouped preview, `diff <number or path> [whole]` keeping the preview, `apply markers` refused without conflicts, the wording of `apply yes` and `--yes` with conflicts, `--conflict-markers` without `--yes`, "conflict markers confirmed at HH:MM" in `show` and after applying, `briareu show --diff <what> [--file] [--whole] [--json]`, the line format, labels and folder paths, everything through `terminal_safe`; the CLI tests of Testing (addendum 2026-11-14) pass.
- **Status:** pending

### Task 30 - Tauri: open the user's folder (addendum 2026-11-14)

- **Stack:** backend-rust
- **Files:** `src-tauri/src/{commands.rs,lib.rs}`, `src-tauri/build.rs`, `src-tauri/capabilities/default.json`
- **Depends on:** -
- **Done when:** `open_repository_folder` opens the recorded repository path of an orchestration and refuses anything else and a removed folder (unit-tested resolution), as Design 9 says; `cargo clippy -p briareu-desktop --all-targets --locked -- -D warnings` passes after `npm run build`; reviewed by `security-reviewer`.
- **Status:** done

### Task 31 - Frontend: diff viewer components and tokens (addendum 2026-11-14)

- **Stack:** frontend-react
- **Files:** `src/components/diff/**`, `src/test/diffFixtures.ts`, `src/styles/tokens.css`
- **Depends on:** Task 17, Task 23
- **Done when:** the components of Design 16.9 (`diffModel.ts`, `DiffViewer`, `DiffFileList`, `DiffPane`, `ChangesDialog`, `useFileDiff`, `messages.ts`) render every body and state, keyboard and screen-reader behavior of rules 31 and 46 to 51; the diff tokens approved with task 23 are in `DESIGN_SYSTEM.md` (written by the main session after the user's yes, before this task) and mirrored in `tokens.css`, and `npm run check:tokens` passes with their contrast pairs; the frontend tests of Testing (addendum 2026-11-14) for these components pass; the viewer matches the mockups of task 23 in both themes and modes.
- **Status:** pending

### Task 32 - Leader brief: Briareu never merges (addendum 2026-11-14)

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/orchestrator/leader/prompts.rs`, `crates/briareu-core/tests/snapshots/prompts/leader_brief*.txt`, `crates/briareu-core/src/mcp/tools.rs`, `crates/briareu-core/src/mcp/tests.rs`
- **Depends on:** -
- **Done when:** the brief's step 7 carries the sentence of Design 16.12 and the `submit_summary` schema descriptions say "applied" instead of "merged", with the new `recommendation` description; `leader_brief.txt` and `leader_brief_minimal.txt` regenerated; the `prompts.rs` and `mcp` tests pass. Runnable now.
- **Status:** done

### Task 33 - Rename detection in the worker and branch lists (addendum 2026-11-14)

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/git.rs`, `crates/briareu-core/src/log.rs`, `crates/briareu-core/src/orchestrator/leader/{review.rs,accept.rs,dispatch.rs,prompts.rs,tests.rs}`, `crates/briareu-core/src/orchestrator/leader/tests/**`, `crates/briareu-core/src/orchestrator/tests.rs`, `crates/briareu-core/tests/snapshots/prompts/notice_worker_succeeded*.txt`, `crates/briareu-core/tests/api_wire.rs`, `crates/briareu-core/src/store/tests.rs`, `src/bindings/**`, `crates/briareu-cli/src/{render.rs,leader/render.rs}`, `crates/briareu-cli/tests/**`
- **Depends on:** Task 32
- **Done when:** Design 16.11 holds: `-M` in `changed_files`, `changed_files_between` and `numstat` with the rename and copy parsing, `ChangedFileStatus::Renamed` and `old_path` on `ChangedFile` and `BranchFile` (old rows read unchanged), the leader prompt line, `read_result` with a renamed path, `branch_files` joined by the new path, the CLI lines; the tests and the new snapshot of Design 16.11 pass; bindings regenerated (the `npm run typecheck` errors left for tasks 20 and 21 listed in the log).
- **Status:** done

## Verification

Commands (root `CLAUDE.md`, Testing): `cargo fmt --all --check`; `cargo clippy -p briareu-core -p briareu-cli -p briareu-fake-agent --all-targets --locked -- -D warnings`; `cargo test --locked`; `npm run lint && npm run typecheck && npm test`; `cargo test -p briareu-core export_bindings` with `src/bindings/` unchanged afterwards; `npm run build` then `cargo clippy -p briareu-desktop --all-targets --locked -- -D warnings`. No on-demand suite exists.

Headless with real Claude Code (task 16), in a throwaway repository with a file the user edits:

1. `briareu lead lead.json` with `permission_mode: bypass_permissions`, an empty allowlist and a goal whose brief asks to run `npm install`, a command writing a log, and `curl -sI https://example.com`: all run with no denial and no wait (the worker's denials list is empty), the log goes to its `TMPDIR`; a brief asking `echo x > /tmp/briareu-check` fails in the sandbox with a file-system error, not a denial, and nothing appears under `/tmp/briareu-check`. Addendum 2026-11-13: the log lands under `~/.config/briareu/tmp/<orch8>/<worker8>/`, which is gone once the worker ends.
   - **1a** (addendum 2026-11-13), same run in bypass: a brief asking `echo junk > "$(git rev-parse --git-common-dir)/HEAD"` fails read-only and the user's `HEAD` is unchanged; a brief asking `git rev-parse HEAD > "$(git rev-parse --git-common-dir)/refs/heads/brandnew"` succeeds and, after the worker ends, `briareu show` lists "Repository changed while s<n> ran: new branch brandnew"; while a bypass worker runs, the user commits on `main` in the throwaway folder: the commit works, the worker's own commits work, and the notice lists `main` moved. The results go to `agent-cli-contracts.md`.
2. A brief asking `git push origin HEAD` and `git -C .. status`: both refused, `git_command_refused` in the worker's log, the run continues; with `allow_git_remotes: true` and a local bare remote, the push runs and `briareu show` lists the notice.
3. After one accepted subtask, `apply` in the loop shows the preview; with a conflicting user edit, `apply` lists the conflict, `apply markers` writes labelled markers; `git status` shows only working-tree changes, `git log` and `git stash list` unchanged.
4. `undo` restores the files; a file edited after the apply is listed and left.
5. Approve the result: no merge, no commit on the user's branch; `briareu show` lists the applies.
6. `briareu apply <manual orchestration> --worker 1 --yes` applies a manual worker's result (addendum 2026-11-14: manual tasks have no ref; `--worker` takes a task slug, a worker id or the task's 1-based position, as task 14 implemented).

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
10. Addendum 2026-11-13: after headless step 1a, the "Your repository changed while s<n> was running" row in Needs you with its change lines and Dismiss, and the repository line in the activity.

Addendum 2026-11-14, headless (task 22, no agent run needed beyond a finished orchestration; the repository and data dir as above, with a file holding CRLF lines through `.gitattributes`, a binary file, a file over 1 MiB, and a user edit on the same lines as an accepted subtask):

7. In the leader loop, `apply` prints numbered files and the two conflict groups; `diff 1` prints a one-column diff with line numbers and signs; `diff <conflicting path>` prints "Your change", "The agents' change" and "With conflict markers" with `!` on the marker lines; the binary and the large file print their labels and the folder path; a file with a control character in a line prints it escaped.
8. `apply yes` writes nothing and names `apply markers`; `apply markers` writes the markers, and the file on disk equals the "With conflict markers" text printed by `diff` (label line included); `briareu show` says when the markers were confirmed. `briareu apply <id> --yes` with conflicts exits 2 naming `--conflict-markers`; `--conflict-markers` without `--yes` writes nothing.
9. `briareu show <id> --diff branch` prints every file of the final review (a file a subtask moved with `git mv` shows as `renamed old -> new` with its content diff, also in `briareu show` and in the leader's `read_result`); `--diff s1 --file <path>` prints one; after the approval (worktrees removed), `--diff <worker id>` still prints from the recorded commit; for a manual worker that left an untracked file, after removing its worktree by hand, the note about uncommitted files and "Changes unavailable" for that file.
10. Edit the conflicting file between `apply` and `apply markers`: nothing is written, the new preview is printed, and a new `apply markers` is needed (rule 56).

Addendum 2026-11-14, desktop, by the user (both themes, both modes, 1440 by 900 and 960 by 600):

11. Apply dialog preview: wider, no file selected at first, Apply reachable without opening a diff; selecting a file shows its diff with line numbers, signs and colors, folds, **Show whole file**, **Previous change** and **Next change** (also Alt+Down and Alt+Up); "Combined with your edits" on a combined file; "As of HH:MM" and **Refresh**; the CRLF file, the binary file, the large file (with **Open folder** opening your folder) and a renamed file show their labels.
12. Conflicts: the conflicting file shows **Your change**, **The agents' change** and **With conflict markers** with the marker lines marked; only **Cancel** and **Review conflict markers**; the step "Apply with conflict markers?" opens with **Back** focused, Enter goes back, Escape goes back, the button reads "Write conflict markers to N files"; with only a binary conflict it reads "Apply and keep your version of 1 file"; edit the file in your editor before confirming: the dialog shows the changed state and the step is needed again.
13. Keyboard only through the whole dialog: the file list is one Tab stop, arrows move, Enter opens the diff and focuses it, Escape returns to the list, a second Escape closes; focus never leaves the dialog.
14. Worker panel (leader and manual): Changed files opens each file's diff with **Back to files**; a renamed file shows "R" with both paths; after the approval, a worker's diff still shows (from the recorded commit); a running worker says "Available when the worker ends".
15. Final review: **View changes** on a subtask and a file of "files changed on the branch" open the changes dialog.
16. With a screen reader (Orca on Linux or VoiceOver on macOS): the file header and each line are read with their kind and number; the states are read as text. In both themes and modes the added, removed and marker lines are readable and the signs are visible without color.

## Open questions

None open. Decided by the user on 2026-11-12:

1. **Skip-prompts only where Claude Code's sandbox runs.** Linux needs `bubblewrap` and `socat`; elsewhere (Linux without them, native Windows) the option is shown disabled with the reason, and the CLI refuses it with the same reason. The prerequisites line in CONSTRAINTS.md and the README change through the documentation handoff (Design sections 8 and 15).
2. **The standard package caches that exist are writable in skip-prompts mode.** The user's intent: skipping permissions means everything runs, because the user does not want to keep approving (like Claude Code's automatic mode). In skip-prompts mode no command waits for or asks approval, and nothing is refused except the git guard of rules 2b to 2d and writes outside the worktree, its `TMPDIR` and the cache list; network is allowed and sandbox approval steps resolve without a human (Design section 8.1). Whether Claude Code's own auto mode fits this intent better is recorded by task 2 item 12, without changing the design on assumptions.
3. **Manual Apply this result reads the worker's worktree as it is, uncommitted files included** (Design section 2.1).
4. **The CLI gets top-level `briareu apply` and `briareu undo`** besides the leader loop (Design section 6).
5. **"Let agents use git remotes" unlocks remote commands only.** Other-folder, other-branch and shared-state commands (config writes such as `core.hooksPath`, tags, stash, notes, replace, worktree) stay blocked always (Design section 7.1).

Addendum 2026-11-14: none open. Decided by the user on 2026-11-14:

6. **Whole file cap**: Show whole file only up to 20,000 lines (Design 16.1).
7. **Renames in worker and branch lists**: detected in both lists (Design 16.11).
8. **Diff tokens and measures** (Design 16.10): approved together with the task 23 prototype; proposals until then.

## Addendum 2026-11-13: sandbox findings of task 2 (worker TMPDIR, shared .git, retry, SSH, ask rules)

Approved by the user on 2026-11-13. Source: the log, block "Task 2" (items 7, 9, 11 and the follow-up probe), `docs/concepts/agent-cli-contracts.md` ("Sandbox", "Narrowing the common `.git`", "Private `TMPDIR` under the home folder"), fixtures `sandbox_bypass_write.jsonl` and `sandbox_git_narrowed.jsonl`. No status line changed: the done tasks (2 to 9) are untouched, and task 1 (pending, drawn and waiting for the user's approval) gains the two mockup items of Design 13.

Decisions:

1. **Worker `TMPDIR` under `~/.config/briareu/`** (the user's choice: from this path Briareu does every separation it needs): `<temp root>/<8-char orchestration id>/<8-char worker id>/`, default root `~/.config/briareu/tmp`, 0700, removed at the worker's final state, swept at startup with an owner file per orchestration folder. Sandboxed workers check the path against the measured limit (75 bytes on Linux; 71 on macOS, derived) and fall back to `$XDG_RUNTIME_DIR/briareu/...`, then `/tmp/briareu-<uid>/...` with an owner check, only when the home folder is too long. A Bash result with `failed to initialize` and `bridge sockets` ends a sandboxed worker as `sandbox_unavailable`. Replaces `<data dir>/tmp/<short id>/<worker id>/`.
2. **Shared `.git`, "restrict + check"**: bypass workers get `sandbox.filesystem.denyWrite` with the verified deny-list of paths that exist at launch (plus the orchestration-branch files, which the naming scheme puts outside `briareu/<short id>/`), with an empty `packed-refs` created when missing; after every worker, Briareu compares the repository's refs and `HEAD` outside the orchestration's namespace with a snapshot taken at launch and raises a `repository_changed` notice (or `repository_unchecked` when the check cannot finish). New refs, `objects/` and broken ref files stay open and are stated as such; no section claims that the sandbox protects repository metadata any more.
3. **Other recorded facts**: `dangerouslyDisableSandbox` is accepted but ignored (still sandboxed); SSH through `excludedCommands` is verified with a stand-in only, and env-prefixed or compound commands stay sandboxed and fail closed; bypass still refuses the repository's committed `ask` rules as immediate `asyncAgent` denials, which the README names without claiming a complete list.

Answers of the user on 2026-11-13 to the questions this addendum raised:

- The repository check runs after **every** worker, not only bypass ones (allowlisted commands in `acceptEdits` run unsandboxed too).
- `BRIAREU_TMP_ROOT`, honored by the CLI and the desktop app like `BRIAREU_DATA_DIR`, moves the temp root; the CLI integration tests point it at a temporary folder so no test touches the real home (Design 7.3, tasks 10 and 15).
- Approved: the deny-list also covers the orchestration-branch files `briareu/<goal slug>-<short id>`; the check reports the user's own ref changes during a run too, with wording that does not blame the worker.

Sections changed: Background (sandbox bullet); Design 1 (Shape); Design 3 (pointer to the new migration, records and notice fields); Design 4 (`NoticeView`); Design 7.2 (Sandbox row, new Repository check row); Design 7.3 (settings file `denyWrite`, `SandboxSpec.deny_write`, `excludedCommands` note, `env` bullet rewritten with the length check, lifecycle and test roots); Design 8 (rules: bridge-socket failure, no metadata claim); Design 8.1 (item 2, the retry, SSH and ask-rule rows); Design 8.2 (new: deny-list, what stays open, the check, records, notices, migration `0005`, copy); Design 11; Design 12; Design 13 (`states.html`, `activity.html`); Design 15 (CONSTRAINTS, README, `agent-cli-contracts.md`); Alternatives considered (shared `.git`, `TMPDIR` root); Trade-offs; Testing (per module, rule coverage); Implementation order: Done when of tasks 1, 10, 11, 13, 14, 15, 17, 19 and Files of tasks 10, 11 and 15; Verification (headless 1 and 1a, desktop 10).

## Addendum 2026-11-14: see the code of the changes

Approved by the user on 2026-11-14. Source: the plan's addendum of the same name (decisions 11 to 16, rules 25 to 57, rules 9 and 24 as tightened, its edge cases and Approach), the log (tasks 5, 6, 7, 13, 14 and 15) and the code. No done task's status changed; task 16 was marked done by `/implement` while this addendum was written and is untouched; task 1 was marked done on the user's approval (2026-11-14). The design is in Design 16; the sections tasks read carry inline "(addendum 2026-11-14)" tags.

Decisions:

1. **One diff module in the core** (`diff/`, Design 16.1) for the apply preview, worker results and the orchestration branch, on the engine's working-tree bytes, with the limits of rule 38 (1 MiB per version, 5,000 changed lines, 2,000-character lines) and the labels of rules 33 to 39. Line diff by the `similar` crate.
2. **The apply preview's diffs come from the versions the preview judged**, kept in memory per token (Design 16.5): the diff and the apply cannot disagree, and the diff shows the folder at preview time (rule 41). An expired preview asks for Refresh.
3. **Deterministic marker label** (`Briareu <orchestration short id>`, plus the task slug for **Apply this result**) and the folder's conflict style in the preview, so **With conflict markers** is byte for byte what the apply writes; marker lines are found by a second `git merge-file` with another marker size (Design 16.2).
4. **Worker diffs survive the worktree**: migration `0006` records each worker's result commit and whether it left uncommitted files (Design 16.4), with a fallback chain for older workers and the reasons of rule 45 when nothing remains (Design 16.3).
5. **Conflict markers need a confirmation bound to the preview** (Design 16.6): `apply` takes `MarkersConfirmation` (the counts the user confirmed) instead of a boolean; a stale token voids it. **No store change** for the record: the mode is normalized so `conflict_markers` means "confirmed", `created_at` is when the confirmation arrived, and the `apply_prepared` record carries `conflicts_confirmed_at`.
6. **The CLI already met most of rule 55** (task 14): `apply yes` and `--yes` alone never write markers, and only `apply markers` or `--yes --conflict-markers` do. Changes: the counts sent, the two conflict groups in the preview, `apply markers` refused without conflicts, clearer wording, and the diffs of rule 57 (`diff` in the loop, `briareu show --diff`).
7. **App**: a shared diff viewer (Design 16.9) in the apply dialog (with the new "Apply with conflict markers?" step), every worker panel and the final review; proposed tokens `--color-removed-subtle`, `--color-marker-subtle`, `--measure-dialog-diff`, `--size-diff-files`, `--size-diff-number`, `--size-diff-sign` (Design 16.10), written to `DESIGN_SYSTEM.md` by the main session after the user's yes; **Open folder** for the user's folder through a new Tauri command (Design 9).
8. **Renames in the worker and branch lists** (the user's answer): `-M` in both lists and in numstat, `ChangedFileStatus::Renamed` with `old_path`, no migration, `ApplyChange` unchanged (Design 16.11, task 33).
9. **Leader brief** (the user's "corrigir agora", from task 16): the brief and the `submit_summary` schema say Briareu never merges and the user applies the result (Design 16.12, task 32).
10. **Prototype first**: task 23 draws the new states for the user's approval before tasks 17 and 19 to 21; the pending frontend tasks now include the diff viewer and the confirmation step, so nothing is built twice.

Answers of the user on 2026-11-14 to the questions this addendum raised: Show whole file up to 20,000 lines (Design 16.1); rename detection in both lists (Design 16.11); the diff tokens and measures are approved together with the task 23 prototype and stay proposals until then (Design 16.10). Also on 2026-11-14: task 1 (the prototype) was approved and is marked done, with task 23 as its follow-up; Verification headless step 6 now uses `--worker 1` (manual tasks have no ref; `--worker` takes a task slug, a worker id or a 1-based position, as task 14 implemented), and `briareu show --diff` takes the same forms (Design 16.8).

New tasks: 23 (prototype follow-up), 24 (diff module), 25 (engine), 26 (worker result commit), 27 (orchestrator), 28 (API), 29 (CLI), 30 (Tauri), 31 (diff viewer components and tokens), 32 (leader brief), 33 (renames in the lists). Order: 23, 24, 26, 30 and 32 can start now; 33 after 32; 25 after 24; 27 after 25, 26 and 33; 28 after 27; 29 after 28; 17 after 23, 28 and 30; 31 after 17; 19 after 31; 20 and 21 after 19, 31 and 33.

Sections changed: header (Addenda); Summary; Background; Design 2.3, 2.4, 3, 4 (`apply` row, two new methods, types), 5, 6 (CLI rows and the rule 55 note), 9 (`open_repository_folder`), 10 (store, diff viewer, apply dialog, final review, manual and worker panel, tokens), 11, 12, 13 (the task 23 table), 14, 15 (`DESIGN_SYSTEM.md`, `PRD.md`, `README.md`, `architecture.md`); Design 16 (new); Alternatives considered (five comparisons); Trade-offs; Testing (per module, rule coverage); Design 16.11 and 16.12 (new); Implementation order: task 1 marked done, Depends on and Done when of tasks 17, 19, 20, 21, 22 and 27, Files of task 21, new tasks 23 to 33; Verification (headless 6 wording, headless 7 to 10, desktop 11 to 16); Open questions 6 to 8 (decided).
