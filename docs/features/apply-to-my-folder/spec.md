# Apply the work to my folder: technical design

- **Date:** 2026-11-12
- **Status:** Implemented (2026-11-16)
- **Plan:** [plan.md](plan.md)
- **Implementation log:** [log.md](log.md)
- **Also fixes:** [A worker in bypass mode writes files outside its worktree](../../backlog/bugs/2026-11-10-bypass-worker-writes-outside-worktree.md) (brought into this feature by the user on 2026-11-12)
- **Addenda:** [2026-11-13: sandbox findings of task 2](#addendum-2026-11-13-sandbox-findings-of-task-2-worker-tmpdir-shared-git-retry-ssh-ask-rules), [2026-11-14: see the code of the changes](#addendum-2026-11-14-see-the-code-of-the-changes), [2026-11-15: start from a plain folder](#addendum-2026-11-15-start-from-a-plain-folder) (with its [implementation notes 2026-11-16](#implementation-notes-2026-11-16))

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

Addendum 2026-11-15 (start from a plain folder, Design 17): a new core module `first_commit/` makes the first commit of a folder that is not a git repository or has no commits, on the user's explicit action only: a preview computed with git's own staging in throwaway places under the data dir, then `git init` when needed and one verified `git commit` through a private index, journaled for crash recovery. The repository check's two refusals carry the offer; the store gains migration `0007` (the notes of first commits made); the API gains four methods; the CLI gains `briareu first-commit` and names it in the `run` and `lead` refusals; the frontend gains the first commit dialog, the repository field's new states and the first commit line in the activity and the header.

## Background

Addendum 2026-11-15: the plan's addendum "start from a plain folder" adds decisions 17 to 22 and rules 58 to 79, and narrows decision 4 by one exception: the first commit of a folder that has none, made only when the user asks for it. They are implemented in Design 17. Where this spec says Briareu never commits on the user's branch, that exception applies, and nothing else changes.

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

Modules: `mod.rs` (public crate API: `prepare`, `commit`, `undo`, `recover`), `source.rs` (the three sides), `plan.rs` (per-path decisions, pure), `merge.rs` (`git merge-file` on temporary files), `write.rs` (journaled writer), `snapshot.rs` (manifest, before and after copies), `paths.rs` (path safety), `tests.rs` (unit tests on in-memory sides). (implemented 2026-11-12, task 6) Also `checks.rs` (the folder checks of 2.2); the API is the crate-private, store-free `Engine::new(Git)` with `prepare`, `stage` + `write` (`commit` = both, now test-only), `undo`, `recover_applying`, `recover_undoing` and `prune`; the orchestrator holds the lock, inserts the row between `stage` and `write` and patches it after. The tests are lib unit tests in `src/apply/tests/` on real repositories with the real git CLI (the engine is crate-private), not `tests/apply_*.rs`; they use the machine's git configuration, like the other core git tests.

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

(implemented 2026-11-12, tasks 3, 5 and 6; supersedes the single `--batch --filters` stream above)

- Agent and base files are read in working-tree form with **one `git cat-file --filters --path=<path> <oid>` per file**, read to EOF (`Git::filtered_blob`). With `--batch --filters` the header carries the stored blob size, not the converted size, so a framed reader desyncs on the first converted (for example CRLF) file (task 3).
- Raw diffs pass **`--no-abbrev`** (`git diff-tree -r -z --raw --no-abbrev <B> <A>` and `git diff --raw -z --no-abbrev <B> --`), or blob ids come back abbreviated; each takes a `renames` flag (`--no-renames` or `-M`).
- A mode-only change in the user's folder is read from the working tree (the bit on disk), not the index: `update-index --chmod` alone is invisible to a diff against the working tree. Unstaged edits have the all-zero new blob id.
- Rename pairs found with `-M` fold into one `renamed` row of the preview; a user rename is paired only when it is staged (an untracked new name shows as a deletion and an addition).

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

(implemented 2026-11-12, task 6) A directory at a write target is `file_directory` unless the apply deletes every file in it: a file the apply does not delete, **an empty directory** (the target itself or one inside it: a deletion never removes it, and a file cannot replace it) make it a conflict. A tracked path that matches an ignore rule is not `ignored_file` (a force-added file). `symlink_in_path` is found on disk; git is not asked. The checks run in the table's order and the first that applies wins.

Path safety (`paths.rs`): every path is relative, has no empty, `.` or `..` component, no component equal to `.git` in any case, and on Windows no reserved name or `:`; anything else refuses the whole apply as `unsafe_path` (git itself refuses such trees; this is defense in depth).

#### 2.3 Modes and results

- **Clean apply** (default): when there is any conflict, nothing is written and the result is `conflicts` with the list (rule 9).
- **Conflict markers** (`conflict_markers: true`): text conflicts (`same_lines`, `both_added`) are written with `git merge-file -L "your folder" -L "base" -L "Briareu <short id>"`, honoring `merge.conflictStyle` (`diff3`, `zdiff3`) read with `git config --get` in the folder. Every other conflict kind keeps the user's version, and the result names the agent's version: `git show <to_commit>:<path>` for a leader orchestration, the file in the worker's worktree (or `git show <branch>:<path>`) for a manual one (rule 9).

Each file of the result has an outcome: `written`, `combined`, `conflict_markers`, `kept_yours`, `unchanged`.

Addendum 2026-11-14: the third label becomes deterministic so the preview can show the exact file: `Briareu <orchestration short id>` for a leader orchestration and `Briareu <orchestration short id> <task slug>` for **Apply this result** (it was `Briareu <apply short id>`, unknown until the apply). `prepare` now reads `merge.conflictStyle` and uses the same label, so the markers it computes are byte for byte what `stage` writes (Design 16.2). Conflict markers are written only after the confirmation of Design 16.6.

#### 2.4 Preview and token (rule 6)

`prepare` returns a preview and a **token**: SHA-256 of `B`, the agent identity (`to_commit`, or for a manual worktree the sorted `(path, sha256)` of `P_A`), the folder's `HEAD`, the sorted `P_U` paths, and the content hash of every path in `P_A` that is also in `P_U` or checked in the folder. `apply` recomputes everything under the repository lock; a different token returns `changed` with the new preview, so the user always confirms what will happen (edits to unrelated files do not invalidate it).

(implemented 2026-11-12, task 6) The token's scope as built (`apply::token_of`): `B`; the conflict style and the marker label (addendum 2026-11-14); the agent identity (`commit:<tip>`, or for a manual worktree the sorted `(path, fingerprint of the agent entry)` of every agent path); the folder's `HEAD` (`unborn` when there is none); the sorted user-changed paths **that the agent also changes** (not every `P_U` path); and, per agent path, the fingerprint of the user's version and the verdict (`write`, `unchanged` or the conflict kind). A fingerprint is the entry kind with the SHA-256 of the bytes (or link target) and the exec bit. So an edit to a file the agent does not touch, or a new untracked file elsewhere, never invalidates a preview.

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
2. Re-check each target just before its write: its current content hash must equal the manifest's `before`. Then write `after` to `.<name>.briareu-<apply short id>.tmp` in the target's directory, fsync, rename over the target, set the mode; deletions remove the file, then any directory left empty that the base had files in (as git does). Directories the apply creates are recorded. On Unix the parent directory is fsynced after each rename. (implemented 2026-11-12, task 6) The re-check runs **twice** per file: before the temporary file is written and again right before the rename (a fault point between them is tested). Deletions run first, then writes, each sorted by path, so a directory a deletion empties can take a file. Existing permission bits are kept and only the exec bits change; new files are 0644 or 0755.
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

(implemented 2026-11-13, tasks 6 and 7) An apply is undoable only while it is `applied` and no later apply of the orchestration is `applied` or `undone` (a later undone apply still blocks with `not_last_apply`: its snapshot was pruned). A `rolled_back` apply answers `not_last_apply`. Undo checks `committed` before `staged`; an unborn `HEAD` reads as the empty tree; a file removed after the apply is `changed_after`. An append-only `undo-progress.log` in the snapshot lets a rerun after a crash report what the first run restored; an undo that fails midway stays `undoing` and is finished at the next start.

#### 2.8 Pending work (rules 3, 16, 19)

Computed from the database only (no git call on reads):

- Leader: a subtask is **pending** when it has an `accept_commit` and the pair `(task_id, accept_commit)` is not in the `subtasks` of any apply in state `applied`. A rerun accepted after an apply has a new `accept_commit`, so it is pending again. `pending_subtasks` counts them; Apply is offered when it is above zero and no apply is in flight.
- Manual: a succeeded worker is **pending** unless an apply in state `applied` has `worker_id` equal to it (rule 19: at most once unless undone).
- (implemented 2026-11-13, task 7) Leader subtasks removed by a replan are not pending.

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

Addendum 2026-11-15: migration `0007_first_commits.sql` adds the `first_commits` table, the notes of the first commits Briareu made (folder, commit, branch, file count, time, never the identity), claimed by the first orchestration created on that folder afterwards (Design 17.6).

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
- `PlannedFile { path, old_path: Option<String>, change: added | modified | deleted | renamed | mode_changed, combined: bool }` (implemented 2026-11-12: the change type is `ApplyChange`, because `FileChange` already exists in the TypeScript bindings)
- `ApplyConflict { path, old_path: Option<String>, kind: ConflictKind, yours: SideChange, agent: SideChange }`; `ConflictKind`: `same_lines`, `both_added`, `deleted_by_you`, `deleted_by_agent`, `renamed_by_you`, `renamed_by_agent`, `binary`, `mode`, `submodule`, `file_directory`, `ignored_file`, `symlink_in_path`, `case_clash`, `outside_sparse`; `SideChange { action: modified | deleted | renamed | added | ignored_file | directory | file | symlink_dir | case_variant | sparse | none, to: Option<String> }` (what each side did, rule 9).
- `ApplyView { id, seq, source, worker_id, state, mode, folder, folder_branch, folder_head, from_commit, to_commit, included_uncommitted, subtasks: AppliedSubtask[], files: AppliedFile[], rollback: Option<RollbackReport>, undo: Option<UndoReport>, created_at, applied_at, undone_at, undoable: bool }`
- `AppliedSubtask { task_id, ref: Option<String>, title, accept_commit: Option<String> }`; `AppliedFile { path, old_path, change, outcome: written | combined | conflict_markers | kept_yours | unchanged, agent_version: Option<String> }`; `UndoReport { restored: string[], left: UndoLeft[] }`, `UndoLeft { path, reason: changed_after | committed | staged }`.
- `NoticeView { id, kind, worker_id, apply_id, files: string[], command: Option<String>, reach: Option<GitReach>, created_at, dismissed_at }`. Addendum 2026-11-13: `kind` gains `repository_changed` and `repository_unchecked`, and the view gains `refs: RefChange[]`, `head: Option<HeadChange>`, `message: Option<String>` (section 8.2).
- `OrchestrationSummary` gains `allow_git_remotes: bool`, `orchestration_worktree: Option<String>` (until the clean-up removes it), `apply: ApplyStatus { pending_subtasks: u32, pending_results: u32, in_flight: bool, last: Option<ApplyBrief>, undoable_apply_id: Option<ApplyId> }`; `NeedsUser` gains `notices: u32` (also in manual mode, where it was always empty). `merge: Option<MergeRecord>` stays, documented as history. (implemented 2026-11-14, task 13) `ApplyStatus.last` is the newest apply in any state; `pending_subtasks` is filled in leader mode and `pending_results` in manual mode; `NeedsUser.notices` keeps counting open notices after completion or cancellation, until they are dismissed. `apply_failed` carries the `ApplyView` in its details.
- `OrchestrationDetail` gains `applies: ApplyView[]` (newest last) and `notices: NoticeView[]` (open ones and the last 50 dismissed).
- `WorkerView` gains `applied_by: Option<ApplyId>` (manual), `worktree_exists: bool` (a stat on read, for Open folder).
- Addendum 2026-11-14: `ApplyPreview` gains `as_of: u64` (when the preview was computed, rule 41); `ApplyConflict` gains `resolution: markers | keep_yours` and `agent_version: Option<String>` (where the agents' version can be taken from, rule 53); `ApplyView` gains `conflicts_confirmed_at: Option<u64>` (rule 56); the diff types are in Design 16.7; new error code `preview_expired`.

Subscriptions: `applies` and `notices` rows change only with an entry, so the cursor catch-up already covers them; `subscription.rs` recomputes the summary of an orchestration when one of its applies or notices changes (as for workers). JSON round-trip tests for every new type (`tests/api_wire.rs`). Bindings: `cargo test -p briareu-core export_bindings`, committed under `src/bindings/`.

Addendum 2026-11-15: `preview_first_commit`, `get_first_commit_entries`, `cancel_first_commit_preview` and `make_first_commit`; `repo_not_git` and `repo_no_commits` carry the first commit offer in their details (from `preflight_repository` and both creation methods); `OrchestrationSummary` gains `first_commit`; new error codes `first_commit_blocked`, `first_commit_failed` and `cancelled` (Design 17.8).

### 5. Orchestrator (`orchestrator/apply.rs`, new)

- `preview_apply`, `apply`, `undo_apply`, `dismiss_notice` on `Orchestrator`, working straight from the database and git (like today's `merge_status`), so they work with or without a conductor and after completion. Each takes `registry().repo_lock(repo)` for the whole prepare, commit or undo, so two orchestrations on one repository never write at once (edge case "Two orchestrations"). (implemented 2026-11-13, task 7) They take `registry().pinned_repo_lock(repo)`, the same mutex, never pruned once an apply used it (the end of another orchestration could otherwise drop a held mutex and the next apply would create a second one); conductors keep the plain `repo_lock`. `apply` and `undo_apply` **`try_lock`** it and answer `apply_blocked { apply_in_progress }` when it is held (an accept merge included); `preview_apply` **waits** for it. `repo_missing` is checked before any git call. Git calls are bounded by `timing.git_timeout`; the file writes are not (they are local I/O).
- `recovery.rs`: `apply::recover` for rows in `applying` and `undoing` before the conductors resume; recovery entries go through the writer like other recovery records. (implemented 2026-11-13, task 7) `recover_applies` runs at the end of `recover`, before `resume_cleanups`; `RecoveryReport` gains `rolled_back_applies` and `finished_undos`. Records and notices go to the leader row's log (leader mode) or the applied worker's log (manual mode). The previous apply's snapshot is marked pruned in the same change set as the new `applied` row; its files are deleted after the commit.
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
| `briareu apply <orchestration> [--worker <ref or position>] [--yes] [--conflict-markers] [--json]` | the same for any orchestration, manual included (rule 18) and after completion (decision 4); without `--yes` it prints the preview and writes nothing; exit 0 applied or previewed, 2 conflicts left unapplied, 1 error (implemented 2026-11-14, tasks 12 to 14 and 28: `apply_blocked`, `bypass_unavailable`, `preview_expired` and a `changed` outcome under `--yes` exit 2; `apply_failed` and `git_timeout` exit 4) |
| `briareu undo <orchestration> [--yes] [--json]` | the same as the loop's `undo` |
| `briareu show` | gains "Git remotes: allowed/blocked" and an "Applied" section: each apply with its number, time, folder branch, `to_commit`, subtasks, file counts, markers, and `undone` or `rolled back`; then "Not applied: N accepted subtasks" (leader) or the succeeded workers not applied (manual) |
| `lead.json`, `run.json` | gain `allow_git_remotes` (default `false`) |
| leader loop `diff <number or path> [whole]` (addendum 2026-11-14) | one file of the last printed preview, from that preview (rule 57): for a conflict, your change, the agents' change and, for a text conflict, the file with conflict markers; keeps the preview, so `apply yes` or `apply markers` still confirm it (Design 16.8) |
| `briareu show <orchestration> --diff <what> [--file <path>] [--whole] [--json]` (addendum 2026-11-14) | the diff of a worker's result, an accepted subtask or the orchestration branch, one file or all of them (rule 57, Design 16.8) |
| `briareu first-commit <folder> [--all] [--json] [--yes] [--name] [--email] [--files-checked]` (addendum 2026-11-15) | the first commit of a plain folder or a repository with no commits: the preview by default, the commit with `--yes` (rules 77 and 78, Design 17.9) |
| `run`, `lead` refusals and `show` (addendum 2026-11-15) | a refusal for a folder with no commit names `briareu first-commit` (rule 79); `show` prints the first commit line (rule 76) |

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

(implemented 2026-11-13, tasks 2, 10 and 11) A failing Bash command fires `PostToolUseFailure` instead of `PostToolUse` (task 2), so the settings file has a `PostToolUseFailure` entry too; both post to the **same route** `/hooks/post-tool-use` (told apart by `hook_event_name`), and a failed remote command is also recorded as `git_remote_command`. Hook routes sit at `<base>/hooks/pre-tool-use` and `<base>/hooks/post-tool-use` of the MCP server; an unreadable pre payload is a 400 (which blocks), and the pre hook fails closed for an unknown run and for a classification failure. Leader-mode workers reuse their MCP token for the hooks.

#### 7.3 Launch changes (`adapter/claude_code.rs`, `runner.rs`)

- `LaunchRequest` gains `guard: Option<GuardAttachment { hook_url, bearer_token, settings_path, allow_remotes }>`, `sandbox: Option<SandboxSpec { allow_write: Vec<PathBuf>, exclude_remote_commands: bool }>`, `env: Vec<(String, String)>`; `LaunchSpec` gains `env`. A worker without `guard` is refused by validation (`LaunchError::WorkerWithoutGuard`), so no code path launches an unguarded worker.
- New adapter hook `settings_file(&LaunchRequest) -> Option<String>`: the JSON the runner writes at `settings_path` (0600, deleted with the run) and passes as `--settings=<path>`:

  ```json
  {
    "disableAllHooks": false,
    "hooks": {
      "PreToolUse":  [{ "matcher": "Bash", "hooks": [{ "type": "http", "url": "<hook_url>/pre-tool-use",  "headers": { "Authorization": "Bearer <token>" }, "timeout": 10, "onFailure": "block" }] }],
      "PostToolUse": [{ "matcher": "Bash", "hooks": [{ "type": "http", "url": "<hook_url>/post-tool-use", "headers": { "Authorization": "Bearer <token>" }, "timeout": 10, "onFailure": "continue" }] }],
      "PostToolUseFailure": [{ "matcher": "Bash", "hooks": [{ "type": "http", "url": "<hook_url>/post-tool-use", "headers": { "Authorization": "Bearer <token>" }, "timeout": 10, "onFailure": "continue" }] }]
    },
    "permissions": { "blockWritesOutsideWorkingDirectories": true },
    "sandbox": { "enabled": true, "failIfUnavailable": true, "allowUnsandboxedCommands": false,
                 "autoAllowBashIfSandboxed": true,
                 "filesystem": { "allowWrite": ["<existing package caches>"],
                                 "denyWrite": ["<the deny-list of section 8.2>"] },
                 "excludedCommands": ["git push *", "git pull *", "git fetch *", "git clone *", "git ls-remote *", "git submodule *"] }
  }
  ```

  `sandbox` is present only with `bypass_permissions`; `excludedCommands` only when remotes are allowed (SSH remotes cannot pass the sandbox proxy; excluded commands still go through the hook and the permission flow). `blockWritesOutsideWorkingDirectories` is set for every worker. (implemented 2026-11-13, task 10) The `PostToolUseFailure` entry was added after task 2 (see 7.2); the file is `<data dir>/run/<worker id>-<attempt>.settings.json`, deleted when the run ends, and the startup sweep of `run/` removes leftover `*.settings.json` files. Addendum 2026-11-13: `SandboxSpec` gains `deny_write: Vec<PathBuf>`, filled by the runner at launch from section 8.2 and written as `sandbox.filesystem.denyWrite`. `excludedCommands` was verified with a stand-in `ssh` only (task 2 item 9): a plain `git push origin wk` left the sandbox; an env-prefixed or compound command (`FOO=1 git push`, `cd x && git push`) may not match the pattern and then stays sandboxed and fails closed (the proxy refuses SSH).
- `env` (addendum 2026-11-13, replaces `<data dir>/tmp/<short id>/<worker id>/`): `TMPDIR`, `TMP` and `TEMP` = `<temp root>/<8-char orchestration id>/<8-char worker id>/`, where `<temp root>` is `OrchestratorConfig.temp_root` (`CoreConfig.temp_root`), default `<home>/.config/briareu/tmp` (implemented 2026-11-13: `<data dir>/tmp` when no home folder is known) (the user's choice, the same path on Linux and macOS; `<home>` from `std::env::home_dir`; on Windows `%USERPROFILE%\.config\briareu\tmp`). It is outside the worktree, so scratch files never show up as changes, and private per worker, so two workers never share `/tmp/lint.log`. The sandbox's writable `$TMPDIR` is this folder (inside the sandbox the CLI uses `<TMPDIR>/claude-<uid>`).
  - **Length check, sandboxed workers only.** The sandbox opens unix sockets under `$TMPDIR`; a path longer than the limit makes every Bash call fail (task 2: 75 bytes works, 76 fails on Linux). The limit is a constant in `orchestrator/sandbox.rs`: **75 bytes on Linux** (measured), **71 on macOS** (derived from its 104-byte `sun_path` against Linux's 108, not measured). The suffix after the home folder is 38 bytes, so a home folder of up to 37 bytes fits. When the home path is too long, the runner falls back, in order, to `$XDG_RUNTIME_DIR/briareu/<orch8>/<worker8>/` (only when the variable is set, absolute, a directory owned by the user) and `/tmp/briareu-<uid>/<orch8>/<worker8>/` (`/tmp/briareu-<uid>` created 0700 when missing; when present it must be a real directory, not a symlink (`lstat`), owned by the user's uid, mode 0700, else it is not used). (implemented 2026-11-13, task 10) The effective uid is read from the owner of a temporary file the process just created, so no extra dependency is needed. If no root fits, the worker fails at start with `sandbox_unavailable` and the message "The private temporary folder path is too long for Claude Code's sandbox (`<path>`, limit `<n>` bytes)". Non-sandboxed workers always use `<temp root>`.
  - **Lifecycle.** The runner creates both levels 0700 before launch, writes `<temp root>/<orch8>/.owner` (the canonical data dir, so several data dirs, tests included, never sweep each other's folders), and removes the worker folder (`remove_dir_all`, which does not follow symlinks) after the final transition. The orchestration folder is not removed at worker end (a sibling may be creating its folder); the startup sweep removes, under each of the three roots that exists, a worker folder whose `.owner` is this data dir and whose worker is not active, an orchestration folder left empty, and an orchestration folder whose `.owner` names a data dir that no longer holds `briareu.sqlite3`. Folders owned by another live data dir are left alone.
  - **`BRIAREU_TMP_ROOT`** (the user's answer, 2026-11-13): the CLI and the desktop app honor it like `BRIAREU_DATA_DIR` and pass it as `CoreConfig.temp_root`; unset or empty means the default above. Unlike the data dir, the value must be an absolute path (a `TMPDIR` is resolved by every child process, whatever its working directory): a relative one is refused at start, by the CLI with an input error naming the variable (exit 1) and by the desktop app through the same startup error path as an unusable data dir. The CLI reads it in `data_dir.rs` (`resolve_tmp_root`) and sets it in `session.rs::open`, which every command that opens the core goes through; the desktop app reads it in `src-tauri/src/data_dir.rs` and sets it in `lib.rs` before `Briareu::open`. The core itself never reads the environment.
  - No test touches the real home: core test helpers (`orchestrator/tests.rs`, `orchestrator/leader/tests.rs`, `runner/tests.rs`, `tests/api_support/`) set `temp_root` under their own temporary directory, and the CLI test support (`crates/briareu-cli/tests/cli_support/`) sets `BRIAREU_TMP_ROOT` to a temporary folder on every spawned `briareu` command, next to its handling of `BRIAREU_DATA_DIR`.
- Minimum version: the parser reads `claude_code_version` from `init`; below **2.1.314** (the write block) the runner stops the worker with `cli_too_old` and a message naming the floor. (implemented 2026-11-13, task 10) The floor applies to **workers only** (the leader has no Bash and no guard); a missing or unparsable version does not stop the worker. The stop goes through the runner's self-stop path (`SelfStop`), like the sandbox's bridge-socket failure. Verified versions are recorded in `agent-cli-contracts.md` (task 2).
- The leader keeps no shell and gets no guard settings (it has no Bash); its launch is unchanged.
- (implemented 2026-11-13, tasks 10 and 12) Task 10 launched every worker with a constant `ALLOW_GIT_REMOTES = false` in `orchestrator/sandbox.rs` until task 12 stored the opt-in; that placeholder is gone, and every launch site (manual and leader dispatch, recovery's repository check, the leader's checks) reads `orchestrations.allow_git_remotes`. `WorkerWithoutGuard`, `BypassWithoutSandbox` and an invalid `env` are checked in `LaunchRequest::validate_for`.
- Footers (rule 2e and the bug): the leader-mode worker footer (`prompts.rs::worker_footer`) keeps "Do not merge, rebase, push or change any other branch." and adds two lines: "Keep scratch and log files in the folder named by `$TMPDIR`, which is yours alone; never write to `/tmp` or outside your worktree." and, by the opt-in, "Git commands that reach a remote, another folder or another branch are refused in this orchestration." or "You may use git remotes when the subtask needs it; every such command is shown to the user." Manual workers, which get no footer today, get these two lines only (`orchestrator/dispatch.rs`). Snapshot files `worker_footer*.txt` are updated; the rest of the footer refactor entry stays out of scope.

#### 7.4 Holding when the user's settings load later (agent configuration plan, "My rules too")

Every Briareu restriction is passed on the command line (`--settings`, `--disallowedTools`), which ranks above user, project and local settings; only managed settings rank higher. When "My rules too" loads the user's settings (`--setting-sources user,project,local`), per the docs:

- a user `allow` rule such as `Bash(git push *)` cannot override Briareu's deny rules (a deny at any level wins);
- a user PreToolUse hook answering `allow` cannot override a deny rule, and Briareu's hook `deny` blocks the call whatever the other hooks answer (to verify, task 2);
- a user or project `disableAllHooks: true` loses to the `false` in `--settings`;
- the permission mode stays the orchestration's (agent configuration rule 13), passed as `--permission-mode`.

Two ways remain in which the block could be lost silently: managed `allowManagedHooksOnly` (drops Briareu's hook), and a **mod** that approves a call a hook or deny rule refused (possible when the session has no managed settings). Both are closed by **observation**, which does not depend on Claude Code honoring anything: the runner reports every `Bash` `tool_use` and its `tool_result` to the orchestrator's guard registry (`runner::ToolObserver`, implemented in `orchestrator/guard.rs`). When a `Bash` tool result arrives that is not a denial and the hook never saw its `tool_use_id`, or that the hook had refused, the worker is stopped at once with `guard_bypassed`, a `guard_bypassed` entry, and the failure text "Briareu's git command guard was not active for this agent; nothing more runs in it". (bug fix 2026-11-16, [bug entry](../../backlog/bugs/2026-11-16-standalone-sleep-stops-worker-as-guard-bypassed.md)) A `Bash` call that Claude Code rejects before execution (such as a standalone `sleep N`) never reaches the hook and is not judged: the Claude Code parser flags its call id in `StreamParser::pre_execution_blocks` (reset on every line; other providers return an empty list) only when the `tool_result` has `is_error`, its content is exactly `<tool_use_error>Blocked: ...</tool_use_error>`, and the line's top-level `tool_use_result` is the string `"Error: "` followed by that body; the runner's `StreamWatch` then skips the observer for it. Every other unseen or refused result still stops the worker (fail closed; `InputValidationError` and other rejection kinds are not exempt). The command has already run once by then, so observation is detection with an immediate stop, not prevention; it turns a silent bypass into a visible failure. The agent configuration spec must keep these three things: the settings file and deny rules on the command line, `disableAllHooks: false` in it, and the observer; its "to verify" list gains the checks of task 2 with the user's settings loaded.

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
| First commit (addendum 2026-11-15) | `src/lib/firstCommit.ts`, `src/hooks/useRepositoryPreflight.ts`, `src/components/first-commit/**`, `src/ui/Checkbox.tsx`, `src/components/new-orchestration/**`, `src/components/activity/**`, `src/components/board/OrchestrationHeader.tsx` | the store calls, the first commit dialog, the repository field's states and action, the first commit line in the activity and the header (Design 17.10) |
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
- Addendum 2026-11-15 (first commit, Design 17): the identity typed for the first commit reaches git only through the commit's environment; it is never written to a git config, the store, the journal, `tracing` or any file (rule 70). The preview and the commit read the folder only through git, which commits symbolic links as links and never reads their targets. Nothing in the folder is written except `.git` (and whatever the user's own hooks do, as for any commit of theirs; rule 66). Rule 59 refuses the home folder, filesystem and drive roots, and a folder inside a repository with no commits. Paths, hook output and git output are untrusted text, escaped in the CLI (`terminal_safe`) and the UI (the mapping of Design 16.9). Everything runs locally; nothing leaves the computer.

### 12. Observability

- `tracing` spans `apply` and `undo` with `orchestration_id`, `apply_id`, counts, durations and the rollback reason; paths at `debug` only; file contents never.
- Hook decisions at `info` with `worker_id`, `tool_use_id` and the reach kind, without the command text (it can hold tokens); the full command is in the local event log, which is the user's own data.
- `guard_bypassed` and `sandbox_unavailable` at `warn`.
- Addendum 2026-11-13: the repository check at `info` with `worker_id` and the change counts, at `warn` when it found changes or could not finish (ref names at `debug`); the `TMPDIR` fallback at `info` with the root used and the length; the deny-list size at `debug`.
- Addendum 2026-11-14: a `diff` span with `orchestration_id`, the subject kind (`apply_preview`, `worker`, `branch`), the body kind, the version sizes and the duration; paths at `debug` only, contents never. The preview cache logs its size and evictions at `debug`; a confirmation whose counts do not match the preview at `warn`.
- Addendum 2026-11-15: a `first_commit` span with the action (`init_and_commit`, `commit`), the file count, the bytes, the flagged counts, each step's duration and the failure stage; the folder and paths at `debug` only, the identity never. A rollback after the verification (a parent appeared, a hook changed the files) and recovery leaving a repository as it is log at `warn`; a cancelled preview at `debug`.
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

Addendum 2026-11-15 (task 34, approved by the user before tasks 18, 42 and 43; both themes and both modes, 1440 by 900 and 960 by 600). The story gains a plain folder, `/home/user/projects/invoices` (no `.git`, 128 files, 4.2 MB, `init.defaultBranch` unset so the branch is `main`), and the identity "Sam Rivera <sam@example.com>":

| File | Change |
|---|---|
| `screens/first-commit.html` (new) | the first commit dialog in every state of the plan addendum's Approach: loading ("Reading the folder", **Cancel**); preview (what will happen, folder, branch, message, Name and Email with the note, the summary with "No .gitignore in this folder: every file goes into the commit", the top-level list with `src/` expanded, a nested repository "Has its own git repository: left out", "As of 14:03" and **Refresh**, **Cancel** and "Commit 128 files"); flagged ("Check these first" with `.env`, `node_modules/` with its count and size, a 72 MiB file and the large-commit line; "I checked these files" unticked, the button off); empty folder; identity incomplete (Email empty, its error); committing; changed since the preview; error (a hook's output, **Try again**) |
| `screens/new.html`, `screens/new-manual.html` | the repository field on the plain folder: "This folder is not a git repository yet." and **Make the first commit...**, Start unavailable |
| `screens/states.html` | the field's other states (no commits yet, inside another repository with no commits, the home folder), the success toast "First commit made on `main`: `1a2b3c4`, 128 files", the toast "This folder already has a commit" |
| `screens/activity.html` | the first line "First commit `1a2b3c4` made at your request on `main` at 14:03: 128 files" |
| `screens/running.html`, `screens/manual.html` | the header's base commit with "your first commit, made with Briareu" (leader and manual; in the manual header the label carries the whole line of rule 76 as its tooltip, decided 2026-11-15, open question 9) |
| `assets/app.css` | the dialog's classes (tree list, flagged group, checkbox) and any proposed token as a mockup variable (for example the dialog width, if neither `--measure-dialog-apply` nor `--measure-dialog-diff` fits) |
| `index.html`, `README.md` | the new screen and the 2026-11-15 states |

### 14. Rollout

- No feature flag: a single-user desktop app; the change ships as one release.
- Migration `0004` runs at start after the automatic backup `briareu.sqlite3.bak-v3`.
- Revert: install the previous build and restore the backup. Applies made meanwhile stay in the user's folders as uncommitted changes (they are the user's files); snapshots in `<data dir>/applies/` can be deleted by hand.
- Addendum 2026-11-14: migration `0006` runs at start after the automatic backup `briareu.sqlite3.bak-v5`; revert as above. The `apply` parameter `conflict_markers` changes from a boolean to an optional confirmation: the CLI and the frontend ship in the same release as the core, so no old client remains.
- Addendum 2026-11-15: migration `0007` runs at start after the automatic backup `briareu.sqlite3.bak-v6`; revert as above. First commits made meanwhile stay in the users' repositories (they are the users' history); leftover attempt folders under `<data dir>/first-commit/` can be deleted by hand.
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
| `CONSTRAINTS.md` (addendum 2026-11-15) | the plan's sentence of "Docs of the first commit" replaces the rule of the first row: "Briareu never pushes and never commits on the user's branch, with one exception: the first commit of a folder that has none (running `git init` first when needed), made only on the user's explicit action, with the identity the user confirms for that commit. ..." |
| `docs/features/phase-1-workers/plan.md` (addendum 2026-11-15) | the dated note on rule 2 and its edge case "Repository without commits", as the plan addendum words it |
| `README.md` (addendum 2026-11-15) | the quick start's "it needs at least one commit" and the exit table's "no commits" point to **Make the first commit...** and `briareu first-commit`; the command in the Headless CLI list with its flags and exit codes (0 previewed or committed, 2 nothing written: refused, identity missing, flagged files not checked, changed since the preview, already has a commit; 3 data directory in use; 4 the commit failed and nothing was committed); the first commit is local, Briareu never pushes it |
| `DESIGN_SYSTEM.md` (addendum 2026-11-15) | Components: the first commit dialog, its tree list, the "Check these first" group and the checkbox (`ui/Checkbox`); any token approved with task 34 is written by the main session before task 42 |
| `PRD.md` (addendum 2026-11-15) | wherever it says the repository must already have a commit, if anywhere (the plan addendum) |
| `docs/concepts/architecture.md` (addendum 2026-11-15) | the `first_commit` module, the attempt folder and its journal, migration `0007`, the four methods, the offer in the repository refusals |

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

(implemented 2026-11-16, task 31, approved by the user) `check:tokens` composites the tints (`tint@base`) over `--color-background` only, the surface the viewer, the file list and the gutters render on (context gutters on `--color-sidebar`), and checks only the pairs the viewer renders, at 4.5:1: `--color-text-primary` and `--color-text-tertiary` on the added, removed and marker tints; `--color-success` (the `+` sign) on added and marker; `--color-danger` (the `-` sign) on removed. `--color-surface-overlay`, `--color-surface` and `--color-info` pairs are not checked. The one failing pair (success on marker, Briareu light, 4.49:1) was fixed by `--color-marker-subtle` Briareu light `rgb(91 45 112 / 0.11)` (4.56:1) instead of `0.12`.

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

### 17. Start from a plain folder (addendum 2026-11-15)

Implements the plan addendum "start from a plain folder": decisions 17 to 22, rules 58 to 79, and decision 4 as narrowed. The first commit is the only commit Briareu ever makes on a user's branch; it lives in one core module and one git call, so the exception cannot spread (17.11).

#### 17.1 Shape

```
user folder F (top folder)              data dir
  .git/   created only by `git init`,     first-commit/<attempt id>/   (0700, one per preview or commit)
          on the user's confirmation        scratch/       preview: a throwaway repository, or an object dir and an index
  files   never written, moved or deleted   index          the commit's private index
                                            journal.json   the commit's steps, for crash recovery (no identity)
```

Core modules: `crates/briareu-core/src/first_commit/` (new): `mod.rs` (crate API: `offer`, `preview`, `commit`, `recover`, the constants), `guard.rs` (rule 59), `stage.rs` (git's staging in throwaway places, 17.3, and the commit's staging, 17.4), `entries.rs` (pure: the summary tree, counts, sizes, one level or every file), `flags.rs` (pure: rule 71), `identity.rs` (defaults and checks, rule 70), `commit.rs` (17.4), `journal.rs` (17.5), `tests.rs`. (implemented 2026-11-16) The crate API is `FirstCommitEngine::{check, preview, commit, recover}` (crate-private, store-free; `check` returns the offer of 17.2), and the tests are lib unit tests in `first_commit/tests/{mod.rs,check.rs,preview.rs,commit.rs,hooks.rs,pure.rs,recover.rs}` (the engine is crate-private, as the apply engine in task 6), with git isolated from the user's and the system config. `orchestrator/first_commit.rs` (new) adds the lock, the preview cache, cancellation and the store. Every git call goes through `Git` (`Git::command`'s scrubbing included); the calls that need `GIT_INDEX_FILE`, `GIT_OBJECT_DIRECTORY` or `GIT_ALTERNATE_OBJECT_DIRECTORIES` set them explicitly after the scrub, through a `StageEnv` argument of the new methods.

#### 17.2 When it is offered (rules 58 and 59)

`preflight_repository` keeps its checks; its two refusals gain `offer: FirstCommitOffer`:

| The folder F (canonicalized) | Error | `offer` |
|---|---|---|
| inside no repository, not protected | `repo_not_git` | `offered { folder, init: true }` |
| the top folder of a repository with no commits (canonical `show-toplevel` equals F), not protected | `repo_no_commits` | `offered { folder, init: false }` |
| inside a repository with no commits whose top folder is another folder | `repo_no_commits` | `inside_repository { root }` |
| protected (below), either of the first two cases | `repo_not_git` or `repo_no_commits` | `protected_folder { reason: home \| filesystem_root \| drive_root }` |
| bare, missing, or git cannot run | unchanged | none |

Protected (`guard.rs`, on the canonical path; a stat each, no git call): `home` equals the canonical `std::env::home_dir()`; `filesystem_root` has no parent (`/`); `drive_root` is, on Windows, a path with only a prefix and a root (`C:\`, `\\server\share\`) and, on Unix, a mount point (its `st_dev` differs from its parent's: `/mnt/data`, `/media/usb`, `/Volumes/X`), so a project folder that is itself a mount point is refused (decided by the user on 2026-11-15, open question 11). F is canonicalized with `std::fs::canonicalize`, so the lock key and the note match the `show-toplevel` path every later orchestration uses.

(implemented 2026-11-16, from the review)

- `home` also covers every ancestor of the home folder (`/home`, `/Users`): any of them is `protected_folder { reason: home }`. The wire is unchanged; the "home" wording covers them.
- Windows volume mount points (a volume mounted on an NTFS folder) are not detected: drive and UNC roots are recognized by path logic only. Detecting them needs `windows-sys` and an `unsafe` call, and the workspace forbids `unsafe` (user decision, 2026-11-16; recorded in the backlog). A volume mounted on a folder is therefore offered like any folder on Windows.
- `OrchestratorError::RepoNotGit` and `RepoNoCommits` carry `offer: Option<FirstCommitOffer>`, `None` when the engine cannot tell (for instance git fails while checking); the wire then has no `first_commit_offer`.

Wire: `ApiErrorDetails::FirstCommitOffer { offer }` on those two codes, from `preflight_repository`, `create_orchestration` and `create_leader_orchestration` alike (creation still refuses, rule 58).

#### 17.3 The preview (rules 60, 61, 63, 64, 68 to 71 and 73)

The preview asks git itself what `git add --all` would stage, and writes nothing in F or in its `.git`:

| F | Where git works |
|---|---|
| not a repository | `git init -q <attempt>/scratch`: a throwaway repository with the user's config and `init.templateDir`, so its `info/exclude`, default branch and object format are what `git init` in F would give. Every call runs with `--git-dir=<scratch>/.git --work-tree=F`. |
| a repository with no commits | in F, with `GIT_INDEX_FILE=<attempt>/scratch/index`, `GIT_OBJECT_DIRECTORY=<attempt>/scratch/objects` and `GIT_ALTERNATE_OBJECT_DIRECTORIES=<F's git dir>/objects`: F's config, attributes, `info/exclude` and filters apply, and new objects land in the data dir |

Steps (`stage.rs`, each git call bounded by `git_timeout`):

1. Staged files: `git ls-files -s -z` in F (read-only) piped into `git update-index -z --index-info` on the private index (none for a plain folder). The index file itself is never copied, so split indexes and other extensions of F's index do not matter.
2. `git add --all`. Its "adding embedded git repository" warnings are expected. An unreadable file fails the command: the preview ends with `first_commit_failed { stage: read }` and git's output, which names the file (edge case "A file cannot be read").
3. Nested repositories (rule 61): gitlinks (mode `160000`) that step 1 did not bring are removed with `git update-index -z --force-remove --stdin` and listed in `nested_repositories`. A gitlink the user had staged stays, like any staged entry (rule 60). (implemented 2026-11-16) A nested repository with no commit makes `git add --all` fail ("'sub/' does not have a commit checked out"): the engine then retries `git add --all` with one `:(exclude,literal)<path>` pathspec per such folder and lists it in `nested_repositories` too. Entry paths have no trailing slash (`sub`, not `sub/`). Nested repositories left out stay untracked in F after the first commit, so `git status` lists them and `run` (CLI) and Start (app) warn about a dirty working tree; that is expected (accepted by the user on 2026-11-16).
4. `git ls-files -s -z` gives the entries `(mode, oid, path)`; `git cat-file --batch-check='%(objectname) %(objectsize)'` gives each blob's size as git stores it (after clean filters, so an LFS pointer counts as a pointer). `staged` counts the entries step 1 brought that are still there.
5. The branch: `git symbolic-ref --short HEAD` in the scratch repository or in F (rule 64).
6. The identity defaults (below), the two ignore sources for the token (the content of `core.excludesFile`, default `$XDG_CONFIG_HOME/git/ignore`, and of `info/exclude`), `top_gitignore` (a `.gitignore` entry at the top) and `folder_empty` (F holds nothing but, possibly, `.git`). (implemented 2026-11-16, defect found by task 22) `top_gitignore` is file-system based: `symlink_metadata` of `F/.gitignore` succeeds (a symlink counts, even a dangling one), whether or not the file is staged or ignores itself. The wire field keeps its name and type; its doc comment says "a `.gitignore` exists at the folder's top level". "No .gitignore in this folder" shows only when `files > 0` and `top_gitignore` is false. An empty commit has `files == 0`: `folder_empty` true is an empty folder, false is a folder whose every file is ignored.
7. The scratch folder is deleted; only the entries stay, in memory (17.7).

**Entries** (`entries.rs`, pure): folders come from the paths; a folder's `files` and `bytes` sum everything under it; a gitlink is one entry of kind `submodule` and size 0; a symbolic link is kind `symlink`, its size the target's length. A level lists folders first, then the other entries, by name in byte order. `files` of the preview counts every entry.

**Flags** (`flags.rs`, pure, rule 71). Names are matched ASCII case-insensitively, on the entries only (an ignored file is never an entry, so it is never flagged):

| Kind | Match | Reported as |
|---|---|---|
| `secret` | a file whose name is `.env` or `.env.*` other than `.env.example`, `.env.sample`, `.env.template`; ends with `.pem`, `.key`, `.p12`, `.pfx`, `.jks`, `.keystore`; is exactly `id_rsa`, `id_dsa`, `id_ecdsa`, `id_ed25519` (so `.pub` files never match), `.netrc`, `.npmrc`, `.pypirc`, `credentials`; or starts with `credentials.` | the file |
| `build_output` | a folder component named `node_modules`, `target`, `dist`, `build`, `out`, `.next`, `.venv`, `venv`, `__pycache__`, `coverage` or `.gradle` | the outermost such folder of each subtree, with its files and bytes (a `node_modules` inside `dist` shows `dist` only) |
| `large_file` | a blob over `LARGE_FILE_BYTES` = 52,428,800 (50 MiB) | the file and its size |
| `large_commit` | the sum of blob sizes over `LARGE_COMMIT_BYTES` = 1,073,741,824 (1 GiB: the plan's "1 GB", read as Design 16.1 reads "1 MB") | one line with the total |

A file inside a flagged build folder is not listed again as a secret or a large file. Order: secrets, build output, large files, then the large-commit line, each by path. At most 1,000 items go on the wire (`flagged_omitted` counts the rest, "and N more in the list"); the tick of rule 72 covers them all.

(implemented 2026-11-16, from the review) The secret match runs on every entry: a secret inside a build folder is listed on its own (and still counted in its folder's group); a large file inside one is not. The secret names also include `.git-credentials`, `.pgpass`, `.htpasswd` and `.dockercfg`. The `large_commit` line is kept when the list is cut at 1,000 items.

(implemented 2026-11-16, from the review) **Clean filters.** For a repository with no commits, the preview sets `lfs.storage` to the scratch folder through `StageEnv.config` (`GIT_CONFIG_COUNT`, git 2.31 or later), so git LFS writes its objects there instead of under F's `.git/lfs`. Other clean filters cannot be redirected and may write into F's `.git` during the preview, as they would during `git add` (documented in `stage.rs`; tested with an LFS-like filter, git-lfs itself is not installed in CI).

**Identity defaults** (`identity.rs`, rule 70): the name is the first set of `GIT_AUTHOR_NAME` (the core's environment), `git config --get author.name`, `git config --get user.name`; the email the first set of `GIT_AUTHOR_EMAIL`, `author.email`, `user.email`, `EMAIL`. Config is read in F (repository, global and system levels, and `GIT_CONFIG_*`) or, for a plain folder, in the scratch repository (global and system). Git's guessed identity (`user@host`) is never used: a part nobody configured is `None`. The values go to the client in the preview and are never stored or logged.

**Identity checks** (the core is authoritative; the CLI uses them, the frontend mirrors them in `lib/firstCommit.ts`): each value trimmed; not empty; no control character (line breaks included); no `<` or `>`; the email has no whitespace. Errors are `FieldError`s on `name` and `email`. Git gets the trimmed values.

**Token**: SHA-256 of a version tag, the canonical F, the `init` flag, the branch, the sorted entries `(mode, oid, path)`, the nested repositories and the content of the two ignore sources. The same token means the same files with the same content, from the same ignore rules, in a folder still without a commit (rule 73).

**Cancellation and concurrency**: one preview per folder at a time; a new preview of F cancels the one running; `cancel_first_commit_preview { folder }` cancels it (a `CancellationToken`; git processes are killed on drop and the attempt folder removed); the cancelled call answers `cancelled`. A preview holds F's pinned repository lock (17.7), so it never overlaps a commit of F.

#### 17.4 The commit (rules 60, 62 to 67 and 72 to 75)

`make_first_commit { folder, token, name, email, files_checked }`, under F's pinned repository lock for the whole call:

1. Identity checks; any error is `invalid_input`, nothing done.
2. F checked again (17.2): it got a commit, `already_has_commit`; no longer offered, `first_commit_blocked`.
3. The preview of 17.3 again; another token, `changed { preview }` with the new preview: nothing done, not even `git init` (rule 73).
4. Anything flagged and `files_checked` false: `invalid_input` on `files_checked` (rule 72; same token, same flags).
5. Journal `started` (17.5).
6. Plain folder: `git init -q` in F, with no other option (the user's `init.defaultBranch` and templates apply). Journal `initialized`. If `HEAD` names another branch than the preview, roll back as `changed`.
7. The commit's private index `<attempt>/index`: the staged entries (step 1 of 17.3; none after a fresh `git init`), `git add --all` (objects into F's `.git`, as for any commit), nested gitlinks removed, entries read. The token recomputed from them must equal the confirmed one; otherwise roll back and answer `changed` with a new preview (a change between step 3 and this point).
8. `git write-tree` gives the tree T. Journal `committing { tree: T, index_before }` (`index_before`: SHA-256 of F's `.git/index`, or `absent`).
9. `Git::commit_first`: `git commit -q -m "Initial commit"` (with `--allow-empty` when there are no entries, rule 63), environment `GIT_INDEX_FILE=<attempt>/index`, `GIT_AUTHOR_NAME`, `GIT_AUTHOR_EMAIL`, `GIT_COMMITTER_NAME`, `GIT_COMMITTER_EMAIL` set to the typed identity (rule 66), and `GIT_EDITOR=:` so no editor can ever wait. No `--no-verify`, no `-c commit.gpgSign=false`: the user's hooks and signing apply (rule 66). Spawned with `process-wrap` in its own process group (a job object on Windows), bounded by `Timing.first_commit_timeout` (10 minutes, room for hooks and a signing prompt); at the limit the group is killed and the attempt fails. Its stdout and stderr (hooks included) are kept up to 64 KiB. A non-zero exit rolls back with stage `commit` and that output.
10. Verification: `HEAD^{commit}` is a commit C with no parent and `C^{tree}` equals T.
    - C has a parent (someone committed in F while a hook ran): `git update-ref refs/heads/<branch> <parent> <C>` puts back the user's commit; the answer is `already_has_commit`. Briareu's commit never stays on top of someone's history.
    - Another tree (a hook changed the staged files): `git update-ref -d refs/heads/<branch> <C>` (the old value makes it a no-op if the ref moved again), so the repository has no commits again; failure `hook_changed_files`, and the answer says a hook changed the files (decided by the user on 2026-11-15, open question 10).
    - The message is not checked: a `prepare-commit-msg` or `commit-msg` hook of the user's may add lines, as for any commit of theirs (rule 66); rule 65's message is what Briareu gives git.
11. The index: when F's `.git/index` still matches `index_before`, `git read-tree <C>` then `git update-index -q --refresh` (git's own lock; the index only, never the working tree), so `git status` is clean and the dirty-tree warning does not appear (rule 75). If the user staged something meanwhile, the index is left alone (logged). (implemented 2026-11-16) Nested repositories left out (17.3 step 3) stay untracked, so with one of them `git status` lists its folder and `run` and Start warn about a dirty tree.
12. The note (17.6), `made_at` now. 13. The attempt folder deleted. Answer `committed { first_commit: { commit, branch, files, made_at } }`.

**Rollback** (any failure from step 6 to step 10): the attempt folder is deleted; F's index was never written; a `.git` created by step 6 stays (it holds no history), so the next attempt finds a repository with no commits and does not run `git init`; objects written by step 7 stay as unreachable objects for git's own clean-up. The answer is `first_commit_failed { failure: { stage, message, output, initialized } }`, `stage` one of `read`, `init`, `stage`, `commit`, `hook_changed_files`, `verify`. No step writes F's files (rule 62): every command above writes only `.git` and the data dir; step 9 also runs the user's hooks.

**Implementation notes (implemented 2026-11-16, from the review and the user's decisions)**

- **Full ref.** The full HEAD ref is read once with `git symbolic-ref HEAD` (`Git::head_symbolic_ref`) before the commit, and step 10's `update-ref` and `update-ref -d` use it, so an unborn HEAD outside `refs/heads/` is rolled back correctly. `Made.branch` (the wire's `branch`) stays the short name.
- **Locale.** `Git::commit_first` runs `git commit` (and so the user's hooks and signing) in the user's inherited locale: nothing parses its output, and its messages reach the user. Every plumbing call keeps `LC_ALL=C`.
- **A `git commit` error with a commit present** (a failing or slow `post-commit` hook, the timeout). Step 10 runs the same checks instead of trusting the exit code:

| After the error, `HEAD` is | Answer |
|---|---|
| no commit | `first_commit_failed { stage: commit }` with the output (timeout: the same stage, "did not finish in N seconds") |
| a commit with a parent | `already_has_commit`; nothing rolled back (someone committed meanwhile, not Briareu's to touch) |
| a parentless commit with step 8's tree T | completed as on success: step 11, the note, `committed` |
| a parentless commit with another tree, author equal to the typed name and email and subject "Initial commit" | Briareu's commit with a hook's change: removed as in step 10, `hook_changed_files` (approved by the user) |
| a parentless commit with another tree and another author or subject | `already_has_commit`; left as it is |

Without an error, step 10 is as written (a parent: ref put back, `already_has_commit`; another tree: removed, `hook_changed_files`). If `update-ref -d` fails because the ref moved again to another commit, the answer is `already_has_commit`. Git reporting success with no commit is `first_commit_failed { stage: verify }`.
- **Step 11** failing after the commit exists is logged (`warn`) and the answer stays `committed`; the orchestrator never turns a made commit into an error (a failed note write is logged too).
- **The attempt folder after step 8.** Once the journal is in the `committing` state (`Attempt::mark_committing`), the attempt folder is kept until the call finishes (`finish()`); a dropped commit future no longer deletes the journal, and the next start's `recover` settles it (17.5).
- `git init` naming another branch than the preview (step 6), and a token mismatch at step 7, answer `changed` with a fresh preview, `.git` kept. Preview and commit share one staging function (`stage_all`).

#### 17.5 Crash recovery (rule 74)

`journal.json`: `{ version: 1, attempt_id, folder, init, branch, token, state: started | initialized | committing, tree, index_before, started_at }`, fsynced before the step it names; never the identity. At startup `first_commit::recover` runs with the other recoveries, before commands are accepted, for every `<data dir>/first-commit/*/`:

| Found | Action |
|---|---|
| no journal | a preview's leftover: delete the folder |
| F's `HEAD` has no commit | nothing was committed: delete the folder (a `.git` from step 6 stays, as rule 74 says) |
| `HEAD` is a commit C with no parent and `C^{tree}` equals the journal's `tree` | the commit completed: step 11 (only when F's index still matches `index_before`), the note when no note has C, then delete the folder |
| anything else (a parent, another tree, F gone) | leave the repository as it is, delete the folder, `warn` |

So after a restart the field shows either no commit or the complete commit (edge case "The app closes during the action"). The last row covers a crash between a hook's change and the rollback of step 10 (Trade-offs).

(implemented 2026-11-16)

- The journal also holds `files` (the commit's file count), so a recovered commit's note and answer carry it.
- Recovery claims a commit only when the journal reached `committing` (user decision, 2026-11-16): a journal in `started` or `initialized` with a commit in F is left as it is (`warn`), because a tree that happens to match proves nothing before the commit started. The third row of the table therefore reads "the journal is `committing`, `HEAD` is a commit C with no parent and `C^{tree}` equals the journal's `tree`".
- Recovery runs in `orchestrator/recovery.rs` after the worker and apply recoveries and before the conductors resume; it writes a note per completed commit (`ON CONFLICT (folder, commit_id) DO NOTHING`, so re-noting is idempotent) and reports them in `RecoveryReport.completed_first_commits`.

#### 17.6 Store: migration `0007_first_commits.sql` and the note (rule 76)

```sql
-- First commits Briareu made at the user's request (apply-to-my-folder, addendum 2026-11-15).
-- Never the identity. No down migration: restore briareu.sqlite3.bak-v6.
CREATE TABLE first_commits (
  id               TEXT PRIMARY KEY,
  folder           TEXT NOT NULL,                     -- canonical top folder
  commit_id        TEXT NOT NULL,
  branch           TEXT NOT NULL,
  files            INTEGER NOT NULL,
  made_at          INTEGER NOT NULL,
  orchestration_id TEXT REFERENCES orchestrations (id),  -- the first orchestration that shows it
  claimed_at       INTEGER,
  UNIQUE (folder, commit_id)
);
CREATE INDEX first_commits_unclaimed ON first_commits (folder) WHERE orchestration_id IS NULL;
```

Writes go through the writer thread. `InsertFirstCommit` has no log entry: a note belongs to no orchestration or worker until it is claimed and no client subscribes to it (the entry rule of `crates/briareu-core/CLAUDE.md` covers worker and orchestration rows; the migration comment says why this table is outside it). The claim rides on the creation batch: the orchestration insert message gains `claim_first_commit: Option<FirstCommitId>`, applied as `UPDATE first_commits SET orchestration_id = ?, claimed_at = ? WHERE id = ? AND orchestration_id IS NULL` in the same transaction as the orchestration's rows and entries; zero rows (another creation claimed it first) is not an error, and that orchestration has no note. Reads: `first_commit_candidates(folder)` (unclaimed, newest first) and `first_commit_of(orchestration_id)`. New id type `FirstCommitId` in `id.rs`.

(implemented 2026-11-16, task 37) The claim is not a field on the insert: adding `claim_first_commit` to `OrchestrationInsert` and `WriteMsg::CreateOrchestration` would have broken every literal of those types. Instead, manual creation sends `WriteMsg::CreateOrchestrationClaiming { orchestration, tasks, workers, claim, ack }` (the same transaction plus the claim), and leader creation adds `RowChange::ClaimFirstCommit(id)` after `InsertOrchestration` in its batch. The `UPDATE ... WHERE id = ? AND orchestration_id IS NULL` is as above; a failed set rolls the claim back; a failed claim lookup never refuses the creation. `InsertFirstCommit` writes no `CommittedBatch` rows and no broadcast, and uses `ON CONFLICT (folder, commit_id) DO NOTHING`. `FirstCommitRow.files` is `u32`, `made_at` unix milliseconds; candidates are ordered `made_at DESC, rowid DESC`; `first_commit(id)` exists for tests. The ancestry check is `Git::is_ancestor` (`merge-base --is-ancestor`, bounded by `git_timeout`).

Which note: in `create` and `leader/create.rs`, after the preflight, the newest unclaimed note of the repository's top folder whose commit is the base commit or one of its ancestors (`git merge-base --is-ancestor`, bounded by `git_timeout`). A note whose commit is not in the base's history (the user amended or replaced it) is not shown.

View: `OrchestrationSummary.first_commit: Option<FirstCommitBrief { commit, branch, files, made_at }>`, read with `first_commit_of`. It is fixed at creation, so the summary's `last_event_id` rule is unaffected.

#### 17.7 Orchestrator (`orchestrator/first_commit.rs`, new)

- `preview_first_commit`, `first_commit_entries`, `cancel_first_commit_preview` and `make_first_commit` on `Orchestrator`, working from git and the store only, with or without a conductor.
- Lock: `registry().pinned_repo_lock(<canonical F>)` for a preview and for the whole commit. It is the key every later orchestration of that repository uses, so a first commit never overlaps anything else Briareu does in that folder.
- Preview cache, in `Inner` behind a `std::sync::Mutex` never held across an await: key the canonical F, value `{ token, as_of, entries: Arc<Entries>, last_used }`; replaced by the next preview of F, removed by a commit of F, dropped after 30 minutes unused, at most 8 folders (least recently used out). Paths, modes and sizes only, never content, never persisted. `first_commit_entries` with another token, or after expiry, answers `preview_expired`. `make_first_commit` does not need the cache: it recomputes (17.4).
- In-flight previews: `HashMap<PathBuf, CancellationToken>` in the same mutex.
- `Timing.first_commit_timeout` (10 minutes) next to `git_timeout`.
- `recovery.rs` calls `first_commit::recover` before the conductors resume.
- The note's claim in `create` and `leader/create.rs` (17.6).
- (implemented 2026-11-16) `make_first_commit` cancels the folder's in-flight preview before waiting for the lock. `changed` caches the fresh preview (its entries readable with the new token); `committed` and `already_has_commit` drop the cache entry; invalid input keeps it. Errors: `FirstCommitError { Engine, PreviewExpired, DirNotFound, Orchestrator }`. Orchestrator tests isolate git through a `cfg(test)` engine config override.

#### 17.8 API and wire types (`api/`, ts-rs)

| Method | Params | Result | Errors |
|---|---|---|---|
| `preview_first_commit` | `{ folder }` | `FirstCommitPreview` | `repo_not_found`, `first_commit_blocked { blocker }`, `first_commit_failed { failure }` (stage `read`), `cancelled`, `git_unavailable`, `git_timeout` |
| `get_first_commit_entries` | `{ folder, token, dir, recursive: bool }` (`dir` `""` is the top) | `FirstCommitEntries` | `preview_expired`, `not_found` (no folder `dir` in that preview) |
| `cancel_first_commit_preview` | `{ folder }` | `CancelledPreview { cancelled: bool }` | none |
| `make_first_commit` | `{ folder, token, name, email, files_checked: bool }` | `FirstCommitOutcome` | `invalid_input` (fields `name`, `email`, `files_checked`), `repo_not_found`, `first_commit_blocked { blocker }`, `first_commit_failed { failure }`, `git_unavailable`, `git_timeout` |
| `preflight_repository`, `create_orchestration`, `create_leader_orchestration` | unchanged | unchanged | `repo_not_git` and `repo_no_commits` carry `first_commit_offer { offer }` |

| Type | Shape |
|---|---|
| `FirstCommitOffer` (tag `kind`) | `offered { folder, init: bool }`, `inside_repository { root }`, `protected_folder { reason: ProtectedFolder }`; `ProtectedFolder`: `home`, `filesystem_root`, `drive_root` |
| `FirstCommitBlocker` (tag `kind`) | `has_commits`, `inside_repository { root }`, `protected_folder { reason }`, `bare_repository` |
| `FirstCommitPreview` | `{ token, folder, as_of: u64, action: FirstCommitAction (init_and_commit, commit), branch, message, identity: IdentityDefaults { name: Option<String>, email: Option<String> }, files: u32, bytes: u64, staged: u32, top_gitignore: bool, folder_empty: bool, nested_repositories: string[], top: FirstCommitEntry[], flagged: FlaggedEntry[], flagged_omitted: u32 }` |
| `FirstCommitEntry` | `{ path, name, kind: EntryKind (folder, file, symlink, submodule), files: u32, bytes: u64 }` |
| `FlaggedEntry` | `{ kind: FlagKind (secret, build_output, large_file, large_commit), path: Option<String>, files: u32, bytes: u64 }` |
| `FirstCommitEntries` | `{ dir, entries: FirstCommitEntry[] }` (with `recursive`, every file under `dir`, folders left out) |
| `FirstCommitOutcome` (tag `outcome`) | `committed { first_commit: FirstCommitBrief }`, `changed { preview: FirstCommitPreview }`, `already_has_commit { head_ref: Option<String>, head_commit }` |
| `FirstCommitBrief` | `{ commit, branch, files: u32, made_at: u64 }` |
| `FirstCommitFailure` | `{ stage: FirstCommitStage (read, init, stage, commit, hook_changed_files, verify), message, output: String (cut at 64 KiB), initialized: bool }` |
| `OrchestrationSummary` | gains `first_commit: Option<FirstCommitBrief>` |

`ApiErrorCode` gains `FirstCommitBlocked`, `FirstCommitFailed` and `Cancelled`; `ApiErrorDetails` gains `FirstCommitOffer { offer }`, `FirstCommitBlocked { blocker }` and `FirstCommitFailed { failure }`. The CLI maps `first_commit_blocked` and `cancelled` to exit 2 and `first_commit_failed` to exit 4. Every method goes through `ApiRequest`/`ApiResponse`, typed methods on `Briareu`, and Tauri's `api_call` unchanged (no Tauri change: the folder picker exists). JSON round-trips for every type in `tests/api_wire.rs`; bindings regenerated. Auth as every method; only the local transport exists, and phase 2.5's remote transport decides in its own spec whether these methods cross it (they act on a folder of the host).

(implemented 2026-11-16) `FirstCommitPreview.top` holds the top level only; deeper levels come through `get_first_commit_entries`. `top_gitignore` means "a `.gitignore` exists at the folder's top level" (17.3). An empty `folder` parameter is `invalid_input` on `folder`; identity problems are `invalid_input` on `name` and `email` with plain English messages (the app words its own). The two creation answers read the note separately (`CreatedOrchestration` does not carry it); list, detail and stream fill `OrchestrationSummary.first_commit` (a required field, `null` without a note).

#### 17.9 CLI (rules 77 to 79, `crates/briareu-cli`)

`briareu first-commit <folder> [--all] [--json] [--yes] [--name <name>] [--email <email>] [--files-checked] [--data-dir D]` (`commands/first_commit.rs`, text in `first_commit_text.rs`):

| Case | Output | Exit |
|---|---|---|
| no `--yes` | the preview; "Nothing was written. Add --yes to make this commit." | 0 |
| `--all` | every file (`get_first_commit_entries { dir: "", recursive: true }`) instead of the top-level summary | as above |
| `--yes`, a part of the identity missing after `--name` and `--email` replace the defaults (rule 70 checks) | "Nothing was written: add --name <name>" (or `--email`) | 2 |
| `--yes`, something flagged, no `--files-checked` | "Nothing was written: check the files under Check these first, then add --files-checked." | 2 |
| `--yes`, outcome `changed` | "The folder changed since the preview; nothing was written." and the new preview | 2 |
| `--yes`, outcome `already_has_commit` | "This folder already has a commit." | 2 |
| `--yes`, committed | "First commit made on main: 1a2b3c4, 128 files" | 0 |
| `first_commit_failed` | the reason, then git's or the hook's output | 4 |
| refused (rule 59) | the field's sentence of rule 59 | 2 |

`--yes` sends the token of the preview printed in the same run, so it commits exactly what it printed (rule 78). `--files-checked` is never implied by `--yes`, `--json` or any setting. `--json` prints one object `{ "preview": ..., "outcome": ... }` (`outcome` only with `--yes`); errors go to stderr. The command opens the core like `apply` (the note goes to the store), so it exits 3 while the desktop app has the data directory.

Preview format (one value per line, paths and names through `terminal_safe`, sizes through `format.rs`):

```
Folder: /home/user/projects/invoices
Briareu will run `git init` here and make the first commit.
Branch: main
Message: Initial commit
Author and committer: Sam Rivera <sam@example.com>   (used for this commit only)
128 files, 4.2 MB. No .gitignore in this folder: every file goes into the commit.
Has its own git repository, left out: vendor/pdfkit
Check these first:
  ! .env                                   May hold a secret
  ! node_modules/ (12,034 files, 210 MB)   Usually build or dependency output
Files:
  src/       (96 files, 3.1 MB)
  README.md  (2.1 KB)
As of 14:03 UTC.
```

A missing identity part prints "Author and committer: not configured; add --name and --email".

`run` and `lead` refusals (`error.rs::api_lines`, rule 79): `offered` adds "Make its first commit with: briareu first-commit <folder>"; `inside_repository` and `protected_folder` print the sentences of rule 59. `show`: with `summary.first_commit`, the first activity line "First commit 1a2b3c4 made at your request on main at 14:03: 128 files", and the base line adds "(your first commit, made with Briareu)" when the base is that commit (rule 76).

(implemented 2026-11-16, tasks 40 and 22, and the review)

- Times print as "HH:MM UTC" (`format::hour_minute`), like every timestamp of the CLI: "As of 14:03 UTC.", "... on main at 14:03 UTC: 128 files". The app shows local time.
- Errors on stderr carry the CLI's `briareu: ` prefix on their first line.
- `show` prints the first commit line indented under `Base:`, not as a first activity line: `Base:        <base commit> on main (your first commit, made with Briareu)` (followed by " (started on a dirty working tree)" when it was, as with a nested repository left out), then, aligned under it, "First commit 1a2b3c4 made at your request on main at 14:03 UTC: 128 files". The base label shows only when the base commit is the note's commit; the line shows whenever the orchestration has a note.
- `--json` prints one object `{ "preview": ..., "outcome": ... }`, plus `"entries"` (the `FirstCommitEntries` of the whole folder) with `--all`, because `preview.top` holds the top level only; with `--yes` the object is printed once, at the end.
- Empty commits (`files == 0`): "This folder is empty: the first commit will hold no files." when `folder_empty`, otherwise "Every file in this folder is ignored: the first commit will hold no files."; "No .gitignore in this folder" only when `files > 0` and `top_gitignore` is false (17.3).
- The `hook_changed_files` reason reads "a hook changed the staged files, so Briareu removed its commit"; the `commit` stage reads "git did not make the commit (a hook, signing or git itself refused it)", followed by "Output of git and the hooks:".
- The preview shows the effective identity (`--name` and `--email` over the defaults). Symbolic links and nested repositories in the file list print "(link)" and "(nested repository)". Relative folders are made absolute (`std::path::absolute`). File names also escape line breaks and tabs.
- Sizes: `format::size`, 1024-based "bytes", "KB", "MB", "GB" with one decimal and half-up rounding, in parity with the app's `formatFileSize`.
- A missing identity part or an unticked flagged list exits 2 before the core is called. Exit codes: `first_commit_blocked`, `cancelled`, `changed` and `already_has_commit` 2, `first_commit_failed` 4.

#### 17.10 Frontend (`src/`)

| Area | Files | What changes |
|---|---|---|
| Store, libs and the field's check (task 41) | `src/lib/{appStore.ts,transport.ts,firstCommit.ts}`, `src/hooks/useRepositoryPreflight.ts`, tests, `src/test/{fakeTransport.ts,fixtures.ts}` | `previewFirstCommit`, `getFirstCommitEntries`, `cancelFirstCommitPreview`, `makeFirstCommit` (results returned to the caller, never kept in the global state); the three new error codes in the error map; `firstCommit.ts`: the identity checks of 17.3 returning error kinds (no copy in `lib/`) and `offerOf(error)`; `useRepositoryPreflight(path, delayMs, recheck = 0)` checks again when `recheck` changes (existing callers unchanged); fixtures gain `first_commit: null` |
| First commit dialog (task 42) | `src/components/first-commit/{FirstCommitDialog.tsx,FirstCommitDialog.module.css,firstCommitModel.ts,EntryTree.tsx,EntryTree.module.css,FlaggedGroup.tsx,IdentityFields.tsx,messages.ts}` and tests; `src/ui/{Checkbox.tsx,Checkbox.module.css,Checkbox.test.tsx}` | below |
| Repository field (task 18) | `src/components/new-orchestration/{RepositoryField.tsx,RepositoryField.module.css,messages.ts}`, `src/pages/NewOrchestrationPage.tsx` | the state sentences of rules 58 and 59 replace "Make a first commit, then try again."; **Make the first commit...** for `offered`, in both forms; Start unavailable while the folder has no commit; after `committed` the toast of rule 75 and a recheck; after `already_has_commit` the toast "This folder already has a commit" and a recheck |
| Activity and header (task 43) | `src/components/activity/{activityModel.ts,messages.ts}`, `src/components/board/{OrchestrationHeader.tsx,messages.ts}` | the first activity line of rule 76 (leader mode); the base commit's "your first commit, made with Briareu" when `first_commit.commit` equals `base_commit` (both modes) |

**Dialog** (`firstCommitModel.ts`, pure): states `loading`, `preview`, `committing`, `error { failure }`, with `changed: boolean` on `preview` (the banner "The folder changed since the preview") and the typed identity kept across previews. The tick resets to unticked on every preview. The confirmation is enabled only when both identity fields pass the checks and, when anything is flagged, the tick is on (rule 72).

- Loading: "Reading the folder" and **Cancel**, which calls `cancelFirstCommitPreview` and closes.
- Preview: what will happen ("Briareu will run `git init` here and make the first commit" or "Briareu will make the first commit of this repository"), the folder, the branch, the message; **Name** and **Email** (`TextField`), filled from `identity`, errors shown after the field loses focus or on a confirmation attempt, the note "Used for this commit only. To set them for every commit, use git config."; the summary ("N files, X MB", "No .gitignore in this folder: every file goes into the commit", "N files you already staged are included", one "Has its own git repository: left out" per nested repository); "Check these first" (`FlaggedGroup`, always expanded, with "and N more in the list" when `flagged_omitted`); the entry tree; "As of HH:MM" and **Refresh** (a new preview). Footer: "I checked these files" (`ui/Checkbox`) when anything is flagged, **Cancel**, and the confirmation "Commit N files" or "Make an empty first commit". The empty state says "This folder is empty: the first commit will hold no files" (`folder_empty`), or "Every file in this folder is ignored: the first commit will hold no files" (both shown when `files == 0`; implemented 2026-11-16, see the notes below).
- Committing: "Making the first commit"; no enabled action, and Escape does nothing.
- Error: the reason in plain words per `stage` (in `messages.ts`), git's or the hook's output in a scrollable monospace block, **Try again** (a new preview, rule 74's next attempt) and **Cancel**.
- `committed` closes the dialog; `changed` shows the new preview with the banner; `already_has_commit` closes it (the field's toast).
- Enter never confirms: every button is `type="button"` and the dialog has no default action (rule 72). Initial focus: the first empty identity field, otherwise **Cancel**. Escape closes the dialog except while committing.

**Entry tree** (`EntryTree.tsx`): `role="tree"`, one tab stop with `aria-activedescendant`; Up, Down, Home and End move; Right expands a folder or moves to its first child; Left collapses or moves to the parent; Enter toggles. Children load on expand through `getFirstCommitEntries` (a row "Loading" meanwhile; `preview_expired` offers **Refresh**). Rows are virtualized at a fixed row height (a folder can hold thousands of entries). A row reads "src, folder, 96 files, 3.1 MB, collapsed" for screen readers; flagged rows read their reason. Paths go through the control and bidirectional-override mapping of Design 16.9; counts through `formatNumber`, sizes through the byte formatter of `lib/format.ts`.

**Themes and tokens**: tokens only, both themes and modes; the dialog width and list height reuse `--measure-dialog-apply`, `--measure-dialog-diff` or `--size-dialog-list` unless the prototype proposes a token, which the main session writes to `DESIGN_SYSTEM.md` after the user's yes and task 42 mirrors in `tokens.css`. (implemented 2026-11-16: the prototype proposed its own tokens, listed in the notes below.)

**Manual orchestrations** have no Activity view: the header's base label "your first commit, made with Briareu" carries the whole line of rule 76 as its tooltip (`title`) and visually hidden text (decided by the user on 2026-11-15, open question 9; the task 34 prototype still confirms it).

**Implementation notes (implemented 2026-11-16, tasks 18, 34, 41 to 43 and the review)**

- **Tokens** (approved by the user with the prototype and the review, written to `DESIGN_SYSTEM.md` by the main session, mirrored in `tokens.css`): `--measure-dialog-first-commit` 680px (640px of content inside the `--space-5` padding; it shrinks to the window minus `--space-6` a side), `--size-dialog-tree` 224px (8 rows of 28px), `--size-dialog-first-commit-reading` 196px and `--size-dialog-first-commit-committing` 232px (the prototype's fixed heights while reading and committing), `--leading-note` 18px (12px notes, captions, summaries and field errors app-wide), `--size-col-parallel-manual` 90px (manual form's Parallel column, replacing `--size-col-parallel-wide`).
- **`ui/Dialog` sizes**: `default`, `wide`, `apply`, `diff`, `first-commit`, `first-commit-reading`, `first-commit-committing`. Components never size a dialog with their own rules: the `:has()` sizing rules of `ChangesDialog`, `ApplyDialog` and the first commit dialog were removed. The apply dialog is `apply` while loading, applying and on an error, `diff` for the preview, the conflicts and the confirmation.
- **Empty states**: with `files == 0` the sentence follows `folder_empty`: "This folder is empty: the first commit will hold no files. Agents start from nothing." or "Every file in this folder is ignored: the first commit will hold no files. Agents start from nothing.", and the button reads "Make an empty first commit". The summary (and so "No .gitignore in this folder") shows only when `files > 0`.
- **Focus ring in the scrolling body**: the body has 4px of padding on every side (8px on the right for the scrollbar) cancelled by an equal negative margin, so the first column's ring is not clipped; the entry tree draws its ring inset (`outline-offset: -2px`).
- **Dialog behavior**: `FirstCommitDialog({ open, folder, onClose, onCommitted(brief), onAlreadyHasCommit() })`; the page shows the toasts and the recheck. A preview failing with a `has_commits` blocker calls `onAlreadyHasCommit`; other blockers, an expired preview and unknown errors show the error step with **Try again**. During loading Escape and Cancel cancel the preview, then close. The tree's windowing is hand-written at `--size-row-sm`. Sizes in the tree and summary are 1024-based, MiB from the large-file threshold (50 MiB) up to 1 GiB, GB from 1 GiB, matching the prototype ("72 MiB", "1.2 GB").
- **Repository field** (task 18): offered, inside-repository and protected states are a quiet warning line with a dot (`role="status"`, part of the field hint, no `aria-invalid`); not found, bare, git unavailable and a refusal without an offer stay field errors. Start shows "Make the first commit to start" while an offer is open; Needs you reads "Make the first commit of this folder.". After `committed` or `already_has_commit` the page closes the dialog, shows the toast, rechecks and focuses the repository input. The manual form's rule 22 note spans both columns and is the Repository input's `describedBy` (`ui/Field` gains `describedBy`).
- **Header and Activity** (task 43): the label shows only when `first_commit.commit === base_commit`; a claimed ancestor note shows only the Activity line. The Activity line is the oldest entry, below "You started the orchestration", in the All filter only; time in the viewer's local time zone.
- `firstCommit.ts` also has `blockerOf` and `failureOf`; `useRepositoryPreflight` reports `checking` while a recheck is pending.

#### 17.11 The exception stays one commit

- `Git::commit_first` is the only git call of the core that commits outside a worktree in the data dir, and it runs only from step 9 of 17.4.
- A `git.rs` test scans `crates/briareu-core/src/**/*.rs` for the git subcommands that create a commit or move a ref (`commit`, `commit-tree`, `merge`, `cherry-pick`, `revert`, `rebase`, `reset`, `update-ref`, `branch -f`) and compares the functions that pass them with an allowlist kept in the test, each entry saying where it runs (worker worktree, orchestration worktree, the first commit and its verification). A new entry fails the test until the allowlist is changed in review.
- `tests/api_first_commit.rs`: after a first commit, a manual orchestration with the fake agent (**Apply this result**, then Undo) and a leader orchestration with the fake agent through its approval, the user's branch holds exactly one commit, the first, and no Briareu commit appears on it.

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

**What the first commit's preview lists (addendum 2026-11-15)**

| Option | Correctness | Simplicity and robustness | Verdict |
|---|---|---|---|
| A. Git's own `git add --all` in throwaway places (a scratch repository, or a private index and object dir), then `ls-files -s` | exactly what git would stage: every ignore source, attributes, clean filters, symbolic links as links, nested repositories as gitlinks; oids for the content check | writes compressed blob copies into the data dir while it runs | **chosen** |
| B. Our own walker with a gitignore crate | drifts from git (global excludes, `info/exclude`, negations, attributes, filters, nested repositories) | a second implementation of git's rules | rejected |
| C. `git add --dry-run` in F | needs a repository, so `git init` before the user confirms (against rule 72); no oids, so no content check | short | rejected |
| D. `ls-files --others` plus our own hashing | sizes and content before clean filters; symbolic links need special cases | medium | rejected |

**How the first commit is made (addendum 2026-11-15)**

| Option | Verdict |
|---|---|
| A. `git commit` through a private index, then verify (no parent, the previewed tree) and roll back the ref otherwise (chosen) | hooks and signing apply (rule 66); the user's index is untouched until the commit exists; exact by verification |
| B. `git commit-tree` plus `git update-ref` with an empty old value | atomic and exact, but skips the user's hooks (against rule 66) |
| C. `git add --all` and `git commit` on the user's own index | a crash between them leaves everything staged (against rule 74's "the staging area goes back to how it was") |

**A hook that changes the staged files (addendum 2026-11-15)**: remove Briareu's commit and say why (chosen: rule 74's "exactly the previewed files" and the plan's risk "the dialog and the commit disagree"), against keeping the commit as the hook left it and reporting the difference (rule 66 read widely). Decided by the user on 2026-11-15 (open question 10).

**Where the note of a first commit lives (addendum 2026-11-15)**: a `first_commits` table claimed in the orchestration's creation transaction (chosen), against a JSON file in the data dir (no transaction with the claim) or an orchestrator record only (no orchestration exists when the commit is made). The activity line and the header label read `summary.first_commit` (chosen: both modes, no new record kind), against an orchestrator record in the leader's log (manual orchestrations have no leader row).

**The dialog's file list (addendum 2026-11-15)**: top-level entries in the preview and each folder's children on demand from the cached preview (chosen), against the whole tree in the preview (megabytes for a folder with tens of thousands of files).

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
- Addendum 2026-11-15: the first commit's preview writes compressed copies of the folder's blobs into the data dir while it runs (deleted right after), and the confirmation runs it again before `git add` reads everything a third time: a 1 GB folder is read three times. Correctness over speed; "Reading the folder" has **Cancel**.
- Addendum 2026-11-15: a change landing between the confirmation's check and `git init` (milliseconds) leaves the new `.git` and shows the changed preview; rule 73's "not even git init" holds for every change before the check.
- Addendum 2026-11-15: on a filesystem where git's probe gives other core settings in F than in the data dir (`core.filemode` on FAT or NTFS), the first confirmation of a plain folder can end once in "The folder changed since the preview", with the new `.git` kept; the next preview runs in the real repository and matches.
- Addendum 2026-11-15: clean filters of the user's config (git LFS) run during the preview as they would during `git add`; LFS writes its objects under the scratch repository (plain folder) or under F's `.git/lfs` (a repository with no commits). (implemented 2026-11-16) For a repository with no commits, `lfs.storage` is redirected to the scratch folder, so LFS writes nothing in F's `.git`; other clean filters may still write there during the preview (Design 17.3).
- Addendum 2026-11-15, implemented 2026-11-16: Windows volume mount points are not detected as drive roots (path logic only; detection needs `unsafe`, which the workspace forbids). User decision, recorded in the backlog (Design 17.2).
- Addendum 2026-11-15, implemented 2026-11-16: nested repositories left out of the first commit stay untracked, so the first orchestration on such a folder starts on a dirty working tree (`run` asks for `--yes`, Start warns).
- Addendum 2026-11-15, implemented 2026-11-16: after a `git commit` error with a commit present, a parentless commit with another tree is removed only when its author and subject are Briareu's; a commit by another process at the same instant with the same identity and subject would be removed too (Design 17.4).
- Addendum 2026-11-15: a crash in the milliseconds between a hook changing the staged files and the rollback of 17.4 step 10 leaves that commit; recovery leaves it as it is and logs a warning instead of deleting a commit it cannot prove is its own.
- Addendum 2026-11-15: drive roots on Unix are detected as mount points, so a project folder that is itself a mount point is refused (the user can run `git init` and commit in a terminal). Decided by the user on 2026-11-15 (open question 11).
- Addendum 2026-11-15: `briareu first-commit` needs the data directory like every command, so it exits 3 while the desktop app is open.

## Testing

Suites: this project has no `Test suites` table; the commands are those of the root `CLAUDE.md` Testing section: `cargo fmt --all --check`, `cargo clippy -p briareu-core -p briareu-cli -p briareu-fake-agent --all-targets --locked -- -D warnings`, `cargo test --locked`, `npm run lint && npm run typecheck && npm test`, `cargo test -p briareu-core export_bindings`, and `cargo clippy -p briareu-desktop` after `npm run build`.

### Real-repository matrix (`crates/briareu-core/tests/apply_*.rs`, `temp_repo()` plus scripted commits)

(implemented 2026-11-12, task 6) The matrix lives in `crates/briareu-core/src/apply/tests/{mod.rs,folder.rs,conflicts.rs,faults.rs,undo.rs,manual.rs}` as lib unit tests (the engine is crate-private), on real repositories with the real git CLI and the machine's git configuration; no `tests/apply_*.rs` exists.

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

Addendum 2026-11-15:

- `tests/git_contracts.rs` (task 35, git version in the output): `ls-files --others` lists a nested repository as `dir/`; `git add --all` adds it as mode `160000` with a warning; with `--git-dir=<scratch> --work-tree=F` and with `GIT_INDEX_FILE`, `GIT_OBJECT_DIRECTORY` and `GIT_ALTERNATE_OBJECT_DIRECTORIES` in an unborn repository, `git add --all` writes nothing in F and nothing in F's `.git` (every file listed with size and mtime before and after); the scratch repository's `HEAD` follows `init.defaultBranch`; `core.excludesFile` and `info/exclude` apply in both setups; `ls-files -s` into `update-index --index-info` reproduces staged entries; `update-index --force-remove` drops a gitlink; a symbolic link is staged as `120000` and its target (mode 000) is never read; `git commit` with `GIT_INDEX_FILE` leaves `.git/index` absent or unchanged, hooks see `GIT_INDEX_FILE`, a `pre-commit` hook's `git add` changes the commit's tree; `commit --allow-empty` on an unborn branch; the identity variables set author and committer without touching any config; `update-ref -d refs/heads/<b> <old>` returns the repository to no commits and is a no-op with another old value; `read-tree <C>` plus `update-index -q --refresh` gives a clean `git status`; `show-toplevel` from a subfolder of an unborn repository names the parent.
- `first_commit/` unit tests (pure, table-driven): `guard.rs` every row of 17.2 (home and its ancestors (implemented 2026-11-16), `/`, a mount point via an injected `st_dev`, Windows drive and UNC roots by path logic on every platform); `flags.rs` every pattern and exception (`.env.example`, `id_rsa.pub`, `credentials.json`, upper case), a file that is a folder name, the outermost build folder, nothing flagged twice inside a build folder, 50 MiB and 1 GiB at the boundary, the 1,000-item cap (implemented 2026-11-16: a secret inside a build folder listed on its own, the new secret names, `large_commit` kept at the cap); `entries.rs` counts and sizes rolled up, order, one level and recursive, gitlinks and links; `identity.rs` every check (spaces, empty, line break, other control characters, `<`, `>`, a space in the email) and the defaults' order (environment over `author.*` over `user.*`, `EMAIL` last, nothing configured gives `None`); the token changes with a content change, a new file, a mode change, the branch, an ignore source's content, and not with an ignored file's content.
- The real-repository matrix (implemented 2026-11-16 as lib unit tests in `crates/briareu-core/src/first_commit/tests/`, because the engine is crate-private; planned as `tests/first_commit_*.rs`) (real repositories, isolated with `GIT_CONFIG_GLOBAL` and `GIT_CONFIG_NOSYSTEM`; F's tree, `.git` included, compared before and after, byte for byte and with mtimes): plain folder, `git init` and one commit; unborn top folder, no init; staged files included and counted; a staged file deleted from disk left out; a nested repository left out and named, a staged gitlink kept; a link pointing outside committed as a link; empty folder and only-ignored folder give an empty commit; only a `.gitignore` gives one file; `init.defaultBranch=trunk` and an unborn repository on `trunk`; global excludes respected; the preview and a cancelled preview write nothing in F (both setups); a change between preview and confirmation (edit, new file, new ignore rule) does nothing, not even `git init`; a commit made by the test meanwhile gives `already_has_commit`; a failing `pre-commit` hook gives no commit with its output, `.git` kept after a fresh init, the index as before, and the next attempt runs no `git init`; a `pre-commit` hook that stages a new file gives `hook_changed_files` and no commit; a hook that sleeps while the test commits gives the parent case (ref restored to the test's commit, `already_has_commit`); a `commit-msg` hook's added line kept; signing on with `gpg.program=false` fails with git's output; author and committer equal the typed identity and the global and repository config files are byte-identical afterwards; an unreadable file fails the preview naming it; a read-only folder fails at `init`; the commit at the timeout (a hanging hook, a short `first_commit_timeout`) kills the hook's process group and leaves no commit; after success `git status` is clean, the working tree byte-identical, the attempt folder gone; fault points (after `init`, after staging, after the commit, after the index) then `recover`: no commit, or the complete commit with the index installed and one note. Added 2026-11-16 (review and task 22): a `git commit` error with each `HEAD` case of 17.4's implementation notes (no commit, a parent, the step 8 tree, another tree with Briareu's author and subject, another tree with another author); the rollback through the full ref; a dropped commit future keeps the attempt folder after `committing`; recovery leaves a commit alone when the journal never reached `committing`; the LFS-like clean filter writes nothing in F's `.git` in the unborn preview; a nested repository with no commit left out through the pathspec retry; `a_gitignore_that_ignores_itself_is_still_reported`; `an_empty_commit_never_mentions_the_missing_gitignore` (CLI).
- `store/tests.rs`: migration `0007` from a v6 database with real rows (`bak-v6`); insert; claim in the creation batch once, a second claim of the same note updating nothing; candidates newest first and unclaimed only.
- `orchestrator/first_commit.rs` and `orchestrator/tests.rs`: the offer of each row of 17.2 in `preflight_repository` and in both creations; the cache (entries by dir, recursive, `preview_expired` for another token and after 30 minutes, 8 folders); cancellation answers `cancelled` and removes the attempt folder; a preview and a commit of one folder never overlap (the lock); the claim picks the newest note whose commit is in the base's history and skips an amended one; `summary.first_commit`; recovery runs before commands.
- `api`: wire round-trips for every type of 17.8 and the new details; `tests/api_first_commit.rs` end to end (plain folder, preview, entries, commit, then the orchestrations of 17.11 with the fake agent and `summary.first_commit` on the first one only).
- CLI (`tests/first_commit.rs`): each row of 17.9's table and its exit code; `--all`; `--json` (with and without `--yes`); `--files-checked` not implied by `--json`; escaped control characters in a file name; `run` and `lead` on a plain folder name `briareu first-commit`, inside another unborn repository name its root; `show` prints the first commit line and the base label.
- Frontend (Vitest): `firstCommit.test.ts` (checks and `offerOf`); `useRepositoryPreflight.test.tsx` (recheck); store tests for the four calls; `firstCommitModel.test.ts` (transitions, tick reset, identity kept, confirmation enabled only when valid and ticked); `FirstCommitDialog.test.tsx` (every state, initial focus, Enter never confirms, Escape, Cancel during loading cancels the preview, Try again, the changed banner, the two button texts, the summary lines); `EntryTree.test.tsx` (one tab stop, arrows, lazy children, `preview_expired`, screen-reader text); `Checkbox.test.tsx`; `RepositoryField` and `NewOrchestrationPage` tests (each field state, the action in both forms, Start unavailable, toast and recheck after success); `activityModel.test.ts` and `OrchestrationHeader.test.tsx` (the first line, the label in both modes, nothing without `first_commit`).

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
| Decision 4 as narrowed, 67 (addendum 2026-11-15) | the subcommand allowlist test and `tests/api_first_commit.rs` (17.11); the parent case of the real-repository matrix (`src/first_commit/tests/`) |
| 58, 59 | `guard.rs` table; orchestrator offer tests; `RepositoryField` states; CLI refusals; desktop check 17 |
| 60, 61, 62 | the real-repository matrix in `src/first_commit/tests/` (staged, deleted, nested, links, F byte-identical); git contracts of task 35 |
| 63 | empty and only-ignored cases; dialog empty state; headless check 12 |
| 64 | `init.defaultBranch` and `trunk` cases; preview `branch` |
| 65, 66 | `commit-msg` hook, signing, hooks running, identity as author and committer |
| 68, 69 | `entries.rs`; `EntryTree` and dialog tests; desktop check 18 |
| 70 | `identity.rs`; config files unchanged; `firstCommit.test.ts`; headless check 11 |
| 71, 72 | `flags.rs`; dialog confirmation tests; CLI `--files-checked`; desktop check 19 |
| 73 | token tests; change between preview and confirmation; `already_has_commit`; desktop check 20 |
| 74 | failing hook, read-only folder, timeout, fault points and `recover`; headless check 14 |
| 75 | clean `git status` after success; toast and recheck tests; desktop check 21 |
| 76 | claim tests; `summary.first_commit`; activity and header tests; CLI `show` |
| 77, 78, 79 | `tests/first_commit.rs`; headless checks 11 to 13 |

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
- **Files:** `crates/briareu-core/src/apply/**`, `crates/briareu-core/src/lib.rs`, `crates/briareu-core/tests/support/**`, `crates/briareu-core/Cargo.toml`, `Cargo.toml`, `Cargo.lock`; approved with the task: `crates/briareu-core/src/git.rs` (the task 5 `expect(dead_code)` attributes) (implemented 2026-11-12: the matrix is in `crates/briareu-core/src/apply/tests/**`, covered by the first glob; no `tests/apply_*.rs`)
- **Depends on:** Task 5
- **Done when:** the plan, path, writer and snapshot unit tests and the whole real-repository matrix of Testing (lib unit tests in `src/apply/tests/`, implemented 2026-11-12) pass (engine-level: prepare, commit, undo, recover called directly), with fault injection behind `#[cfg(test)]`.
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
- **Files:** `src/lib/{appStore.ts,appState.ts,transport.ts,bridge.ts,needsYou.ts,format.ts}`, `src/lib/*.test.ts`, `src/test/{fakeTransport.ts,fixtures.ts}`, `src/ui/{Toast.tsx,Toast.module.css,Toast.test.tsx,toastContext.ts}`; approved scope (user, 2026-11-15): `src/test/{planReview.tsx,render.tsx}`, `src/components/graph/GraphView.test.tsx`, `src/components/orchestrations/{OrchestrationList.test.tsx,status.test.ts}`, `src/components/plan/{PlanReview,ReplanReview}.test.tsx`, `src/hooks/useNeedsNotifications.test.tsx`, `src/pages/{HomePage,OrchestrationPage}.test.tsx` (test literals only)
- **Depends on:** Task 1, Task 13, Task 15, Task 23, Task 28, Task 30
- **Done when:** store and lib tests pass for apply, undo, preview, dismiss, notices (addendum 2026-11-13: both repository notice kinds included in `needsYou.ts`) and `openWorktree`; the toast action works by mouse and keyboard and keeps the toast while focused. Addendum 2026-11-14: the transport and store also offer `getApplyDiff` and `getChangeDiff` (results returned, never kept in the global state), `apply` takes the `MarkersConfirmation` (no boolean), `bridge.ts` has `openRepositoryFolder` with the codes of `openWorktree`, the error map has `preview_expired`, and `format.ts` formats byte sizes; tests cover each.
- **Status:** done

### Task 18 - New orchestration form

- **Stack:** frontend-react
- **Files:** `src/pages/{NewOrchestrationPage.tsx,NewOrchestrationPage.module.css,NewOrchestrationPage.test.tsx}`, `src/components/new-orchestration/**`, `src/lib/{newOrchestrationForm.ts,newOrchestrationForm.test.ts,validation.ts,validation.test.ts}`
- **Depends on:** Task 17, Task 42
- **Done when:** component tests pass for the repository note, the remotes switch (off by default, sent in the input, labelled as covering remote commands only), the skip-prompts text, and the disabled skip-prompts switch with each sandbox reason; the screen matches the approved mockups. Addendum 2026-11-15 (this task changed: Depends on gains task 42; plan rules 58, 59 and 75, Design 17.10): in both forms the repository field shows the state sentences of rules 58 and 59 instead of "Make a first commit, then try again.", offers **Make the first commit...** for an `offered` refusal and opens `FirstCommitDialog` (task 42) for it; Start stays unavailable while the folder has no commit; after `committed` the toast "First commit made on `main`: `1a2b3c4`, 128 files" shows and the field checks again (`recheck` of task 41) and shows the branch and a clean tree; after `already_has_commit` the toast "This folder already has a commit" and a recheck; the field tests of Testing (addendum 2026-11-15) pass and the field matches `new.html`, `new-manual.html` and `states.html` of task 34.
- **Status:** done

### Task 19 - Header, apply dialog, undo, Needs you, activity

- **Stack:** frontend-react
- **Files:** `src/components/apply/**`, `src/components/board/{OrchestrationHeader.tsx,OrchestrationHeader.module.css,OrchestrationHeader.test.tsx}`, `src/components/leader/{NeedsYou.tsx,NeedsYou.module.css,NeedsYou.test.tsx,needsRow.ts,notifications.ts,messages.ts}` (`notifications.ts` added 2026-11-16, as implemented), `src/components/activity/**`, `src/components/worker/{entryDisplay.ts,entryDisplay.test.ts,messages.ts}`, `src/pages/{OrchestrationPage.tsx,OrchestrationPage.module.css,OrchestrationPage.test.tsx}`, `src/styles/tokens.css`, `DESIGN_SYSTEM.md`
- **Depends on:** Task 17, Task 31
- **Done when:** component tests pass for every dialog state, the header actions, Undo from toast, activity and header, notice rows with Dismiss, and the activity lines (addendum 2026-11-13: the repository changed and repository not checked rows and lines, with the copy of Design 8.2); the screens match the approved mockups in both themes. Addendum 2026-11-14: the apply dialog is built as Design 16.9 says, from the components of task 31: the wider preview with the file list and the diff viewer, "As of HH:MM" and **Refresh**, Apply and Cancel enabled while a diff loads or fails; the conflicts state with the three views and only **Cancel** and **Review conflict markers**; the `confirm_markers` step (groups, the markers view of the first file open, focus on **Back**, Enter alone never confirms, Escape back, the named button sending the preview's counts, a `changed` outcome voiding the confirmation); `preview_expired` offers Refresh; the activity line of an apply with markers says when they were confirmed; the `ApplyDialog` tests of Testing (addendum 2026-11-14) pass and the dialog matches the mockups of task 23.
- **Status:** done

### Task 20 - Final review and completed view without merge

- **Stack:** frontend-react
- **Files:** `src/components/leader/{SummaryReview.tsx,SummaryReview.module.css,SummaryReview.test.tsx,CompletedView.tsx,CompletedView.module.css,CompletedView.test.tsx,MergeAction.tsx,mergeBlocker.ts,CleanupResult.tsx,messages.ts}`; approved scope (user, 2026-11-16): `src/components/leader/{resultTimeline.ts,resultTimeline.test.ts}`, `src/pages/OrchestrationPage.test.tsx` (the completed-view test and, at the gate, the card query)
- **Depends on:** Task 19, Task 31, Task 33
- **Done when:** Apply is the primary action while work is pending and Approve works without it; the completed view lists applies and offers Apply when work is pending; the old merge record shows read-only; `MergeAction.tsx` and `mergeBlocker.ts` are deleted; tests pass. Addendum 2026-11-14: each subtask of "what each subtask did" offers **View changes**, opening `ChangesDialog` on the accepted attempt (`worker { accepted_worker_id }`, its `changed_files`); each file of "files changed on the branch" opens `ChangesDialog` on `branch { summary_id }` with that file selected; tests cover both and the screen matches `summary.html` of task 23; a renamed file of the branch shows as Design 16.11 says (letter, words, both paths).
- **Status:** done

### Task 21 - Manual orchestration: Apply this result, Applied mark, Open folder

- **Stack:** frontend-react
- **Files:** `src/components/board/{BoardCard.tsx,BoardCard.module.css,BoardCard.test.tsx,cardModel.ts,cardModel.test.ts,messages.ts}`, `src/components/worker/{WorkerPanel.tsx,WorkerPanel.module.css,WorkerPanel.test.tsx}`, `src/test/workerPanel.tsx`, `src/components/worker/{ChangedFiles.tsx,ChangedFiles.module.css,ChangedFiles.test.tsx,messages.ts}` (addendum 2026-11-14); approved scope (user, 2026-11-16): `src/components/board/{OrchestrationHeader.test.tsx,Board.test.tsx}`, `src/components/worker/EventStream.test.tsx`, `src/ui/icons.tsx` (`FolderIcon`)
- **Depends on:** Task 19, Task 31, Task 33
- **Done when:** Apply this result shows only on succeeded, not-applied workers and opens the apply dialog for that worker; the Applied mark follows applies and undos; Open folder appears next to the worktree path while the worktree exists; tests pass. Addendum 2026-11-14: in every worker panel (leader and manual orchestrations), Changed files is a `DiffPane` over `get_change_diff { worker }`: selecting a file shows its diff with **Back to files**, the basis line stays, rule 30's texts stay, the rule 44 note shows when `uncommitted_unavailable`, and unavailable diffs show their reason; a renamed file shows as Design 16.11 says (letter "R", both paths, the words for screen readers); `ChangedFiles` tests pass and the panel matches `manual.html` and `running.html` of task 23.
- **Status:** done

### Task 22 - End-to-end check in the desktop app

- **Stack:** frontend-react
- **Files:** `crates/briareu-core/tests/fixtures/claude_code/**`; approved scope (user, 2026-11-16, the `top_gitignore` defect fix): `crates/briareu-core/src/first_commit/{stage.rs,tests/preview.rs}`, `crates/briareu-core/src/api/first_commit.rs` (doc comment), `src/bindings/FirstCommitPreview.ts` (regenerated), `crates/briareu-cli/src/first_commit_text.rs`, `src/components/first-commit/FirstCommitDialog.test.tsx`
- **Depends on:** Task 16, Task 18, Task 20, Task 21, Task 29, Task 30, Task 32, Task 40, Task 43
- **Done when:** every Verification command passes and the user confirms the manual desktop checks; a defect this check finds is fixed through a scope request on the files it needs (logged); the collected `needs_docs` go to `docs-writer` (Design section 15). Addendum 2026-11-14: including headless checks 7 to 10 and desktop checks 11 to 16 of Verification. Addendum 2026-11-15 (this task changed: Depends on gains tasks 40 and 43): also headless checks 11 to 14 (a plain folder with flagged files, an empty folder, the `run` refusal and the first orchestration on the new commit, the failing and the file-changing hook) and desktop checks 17 to 22 of Verification, and the `needs_docs` of the first commit (Design 15, rows of 2026-11-15).
- **Status:** done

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
- **Status:** done

### Task 29 - CLI: diffs and the explicit markers command (addendum 2026-11-14)

- **Stack:** backend-rust
- **Files:** `crates/briareu-cli/src/**`, `crates/briareu-cli/tests/**`
- **Depends on:** Task 28
- **Done when:** Design 16.6's CLI table and Design 16.8 hold: the numbered and grouped preview, `diff <number or path> [whole]` keeping the preview, `apply markers` refused without conflicts, the wording of `apply yes` and `--yes` with conflicts, `--conflict-markers` without `--yes`, "conflict markers confirmed at HH:MM" in `show` and after applying, `briareu show --diff <what> [--file] [--whole] [--json]`, the line format, labels and folder paths, everything through `terminal_safe`; the CLI tests of Testing (addendum 2026-11-14) pass.
- **Status:** done

### Task 30 - Tauri: open the user's folder (addendum 2026-11-14)

- **Stack:** backend-rust
- **Files:** `src-tauri/src/{commands.rs,lib.rs}`, `src-tauri/build.rs`, `src-tauri/capabilities/default.json`
- **Depends on:** -
- **Done when:** `open_repository_folder` opens the recorded repository path of an orchestration and refuses anything else and a removed folder (unit-tested resolution), as Design 9 says; `cargo clippy -p briareu-desktop --all-targets --locked -- -D warnings` passes after `npm run build`; reviewed by `security-reviewer`.
- **Status:** done

### Task 31 - Frontend: diff viewer components and tokens (addendum 2026-11-14)

- **Stack:** frontend-react
- **Files:** `src/components/diff/**`, `src/test/diffFixtures.ts`, `src/styles/tokens.css`; approved scope (user, 2026-11-16): `scripts/check-tokens.js` (alpha compositing, Design 16.10)
- **Depends on:** Task 17, Task 23
- **Done when:** the components of Design 16.9 (`diffModel.ts`, `DiffViewer`, `DiffFileList`, `DiffPane`, `ChangesDialog`, `useFileDiff`, `messages.ts`) render every body and state, keyboard and screen-reader behavior of rules 31 and 46 to 51; the diff tokens approved with task 23 are in `DESIGN_SYSTEM.md` (written by the main session after the user's yes, before this task) and mirrored in `tokens.css`, and `npm run check:tokens` passes with their contrast pairs; the frontend tests of Testing (addendum 2026-11-14) for these components pass; the viewer matches the mockups of task 23 in both themes and modes.
- **Status:** done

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

### Task 34 - Prototype: the repository field states and the first commit dialog (addendum 2026-11-15)

- **Stack:** frontend-react
- **Files:** `docs/concepts/ui-mockups/screens/{first-commit,new,new-manual,states,activity,running,manual}.html`, `docs/concepts/ui-mockups/index.html`, `docs/concepts/ui-mockups/README.md`, `docs/concepts/ui-mockups/assets/app.css`
- **Depends on:** -
- **Done when:** every mockup state of Design 13's 2026-11-15 table exists in both themes and both modes at 1440 by 900 (and the dialog at 960 by 600) with the story's plain folder, any proposed token shown as a mockup variable, and the user approved the states, the first commit line in manual orchestrations shown as the header's base label with the whole line as its tooltip and screen-reader text (decided 2026-11-15, open question 9; the prototype confirms it) and any proposed token (recorded in the log); tasks 18, 42 and 43 do not start before. Can start now.
- **Status:** done

### Task 35 - To verify: git facts the first commit relies on (addendum 2026-11-15)

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/tests/git_contracts.rs`, `crates/briareu-core/tests/support/repo.rs`
- **Depends on:** -
- **Done when:** the facts of Testing (addendum 2026-11-15, first item) are pinned as passing tests on real temporary repositories with the git version in the output; any fact that does not hold is reported before task 36 starts, with the design change it needs. Can start now.
- **Status:** done

### Task 36 - First commit engine: guards, preview, journaled commit, recovery (addendum 2026-11-15)

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/first_commit/**`, `crates/briareu-core/src/git.rs`, `crates/briareu-core/src/lib.rs`, `crates/briareu-core/tests/support/**` (implemented 2026-11-16: the matrix lives in `crates/briareu-core/src/first_commit/tests/**`, covered by the first glob; no `tests/first_commit_*.rs`)
- **Depends on:** Task 35
- **Done when:** Design 17.1 to 17.5 and 17.11 hold at engine level (called directly, without the orchestrator): the protected-folder checks (any mount point refused as a drive root, decided 2026-11-15), the preview in both setups (entries, sizes, nested repositories, staged count, branch, identity defaults, flags, token, `folder_empty`, `top_gitignore`) writing nothing in F, cancellation, the commit's thirteen steps with rollback (a hook that changed the staged files gets Briareu's commit removed and the failure `hook_changed_files`, decided 2026-11-15), `Git::commit_first` in its own process group with the timeout as a parameter, the journal and `recover`; fault points behind `#[cfg(test)]`; the `first_commit/` unit tests, the real-repository matrix (lib unit tests in `src/first_commit/tests/`, implemented 2026-11-16) and the subcommand allowlist test of Testing (addendum 2026-11-15) pass.
- **Status:** done

### Task 37 - Store: migration 0007 and the first commit notes (addendum 2026-11-15)

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/store/migrations/0007_first_commits.sql`, `crates/briareu-core/src/store/{mod.rs,rows.rs,read.rs,writer.rs,tests.rs}`, `crates/briareu-core/src/store/writer/**`, `crates/briareu-core/src/id.rs`
- **Depends on:** -
- **Done when:** Design 17.6's store part holds: the migration appended to `MIGRATIONS` (backup `bak-v6`), `FirstCommitId`, `InsertFirstCommit`, the claim applied in the same transaction as the orchestration insert (implemented 2026-11-16 as `WriteMsg::CreateOrchestrationClaiming` and `RowChange::ClaimFirstCommit`, not a field on the insert, Design 17.6; a second claim updates nothing), `first_commit_candidates` and `first_commit_of`; the store tests of Testing (addendum 2026-11-15) pass. Can start now.
- **Status:** done

### Task 38 - Orchestrator: first commit operations, the offer, the claim (addendum 2026-11-15)

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/orchestrator/{first_commit.rs,mod.rs,recovery.rs,registry.rs,tests.rs}`, `crates/briareu-core/src/orchestrator/leader/{create.rs,tests.rs}`, `crates/briareu-core/src/orchestrator/leader/tests/**`, `crates/briareu-core/src/runner.rs`, `crates/briareu-core/src/first_commit/mod.rs`, `crates/briareu-core/src/store/read.rs`; approved scope (user, 2026-11-16, removing task 37's `expect(dead_code)`): `crates/briareu-core/src/{id.rs,store/writer.rs,store/writer/apply.rs}`
- **Depends on:** Task 36, Task 37
- **Done when:** Design 17.2, 17.6 (claim) and 17.7 hold: `preflight_repository` and both creations return the offer of each row of 17.2; the four operations under the pinned lock; the preview cache and in-flight cancellation; `Timing.first_commit_timeout`; recovery before commands; the claim of the newest note whose commit is in the base's history; the orchestrator tests of Testing (addendum 2026-11-15) pass and the existing ones still pass.
- **Status:** done

### Task 39 - API: first commit methods, the offer, the summary field, bindings (addendum 2026-11-15)

- **Stack:** backend-rust
- **Files:** `crates/briareu-core/src/api/**`, `crates/briareu-core/tests/api_*.rs`, `crates/briareu-core/tests/api_support/**`, `src/bindings/**`, `crates/briareu-cli/src/error.rs`; approved scope (user, 2026-11-16, the dead-code cleanup): `crates/briareu-core/src/first_commit/{mod.rs,entries.rs}`, `crates/briareu-core/src/orchestrator/first_commit.rs`, `crates/briareu-core/src/store/read.rs`
- **Depends on:** Task 38
- **Done when:** the methods, types, error codes and details of Design 17.8 work end to end in `tests/api_first_commit.rs` (with the orchestrations of 17.11); `OrchestrationSummary.first_commit` is filled; wire round-trips pass; bindings regenerated; the CLI compiles with the new error codes mapped as 17.8 says (no other CLI change); the `npm run typecheck` errors left for task 41 are listed in the log.
- **Status:** done

### Task 40 - CLI: briareu first-commit, the run and lead refusals, show (addendum 2026-11-15)

- **Stack:** backend-rust
- **Files:** `crates/briareu-cli/src/**`, `crates/briareu-cli/tests/**`
- **Depends on:** Task 39
- **Done when:** Design 17.9 holds: the command with every row of its table and exit code, the preview format, `--all`, `--json`, `--files-checked` never implied, the refusals of `run` and `lead` naming the command or the root, the `show` line and base label, everything through `terminal_safe`; the CLI tests of Testing (addendum 2026-11-15) pass.
- **Status:** done

### Task 41 - Frontend: first commit store calls, identity checks, preflight recheck (addendum 2026-11-15)

- **Stack:** frontend-react
- **Files:** `src/lib/{appStore.ts,transport.ts,firstCommit.ts,firstCommit.test.ts}`, `src/lib/*.test.ts`, `src/test/{fakeTransport.ts,fixtures.ts}`, `src/hooks/{useRepositoryPreflight.ts,useRepositoryPreflight.test.tsx}`
- **Depends on:** Task 17, Task 39
- **Done when:** the store and transport offer `previewFirstCommit`, `getFirstCommitEntries`, `cancelFirstCommitPreview` and `makeFirstCommit` (results returned, never kept in the global state); the error map has `first_commit_blocked`, `first_commit_failed` and `cancelled`; `firstCommit.ts` has the identity checks of Design 17.3 and `offerOf`; `useRepositoryPreflight` takes `recheck`; fixtures carry `first_commit`; `npm run typecheck` has no error left from task 39; the tests of Testing (addendum 2026-11-15) for these files pass.
- **Status:** done

### Task 42 - Frontend: the first commit dialog (addendum 2026-11-15)

- **Stack:** frontend-react
- **Files:** `src/components/first-commit/**`, `src/ui/{Checkbox.tsx,Checkbox.module.css,Checkbox.test.tsx}`, `src/test/firstCommitFixtures.ts`, `src/styles/tokens.css`
- **Depends on:** Task 31, Task 34, Task 41
- **Done when:** the dialog of Design 17.10 renders every state (loading, preview, flagged, empty, identity incomplete, committing, changed, error) with the copy of the plan addendum, the entry tree with its keyboard and screen-reader behavior, the tick and confirmation rules of rule 72, Enter never confirming, and the control-character mapping of Design 16.9; any token approved with task 34 is in `DESIGN_SYSTEM.md` (written by the main session after the user's yes, before this task) and mirrored in `tokens.css`, and `npm run check:tokens` passes; the dialog, tree and checkbox tests of Testing (addendum 2026-11-15) pass; the dialog matches `first-commit.html` of task 34 in both themes and modes.
- **Status:** done

### Task 43 - Frontend: the first commit in the activity and the header (addendum 2026-11-15)

- **Stack:** frontend-react
- **Files:** `src/components/activity/{activityModel.ts,activityModel.test.ts,messages.ts,ActivityView.tsx,ActivityView.test.tsx}`, `src/components/board/{OrchestrationHeader.tsx,OrchestrationHeader.module.css,OrchestrationHeader.test.tsx,messages.ts}`, `src/test/fixtures.ts`
- **Depends on:** Task 19, Task 34, Task 41
- **Done when:** with `summary.first_commit`, the Activity view's first line reads "First commit `1a2b3c4` made at your request on `main` at 14:03: 128 files" (leader mode), and the header's base commit adds "your first commit, made with Briareu" when the base is that commit, in both modes; in a manual orchestration that label carries the whole line as its tooltip (`title`) and visually hidden text (open question 9, decided 2026-11-15, as confirmed by task 34); nothing changes without `first_commit`; the activity and header tests of Testing (addendum 2026-11-15) pass; the screens match `activity.html`, `running.html` and `manual.html` of task 34.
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

Addendum 2026-11-15, headless (task 22; throwaway folders outside any repository, `--data-dir` and `BRIAREU_TMP_ROOT` in a temporary folder; check each folder with `ls -a`, `git log --format='%an <%ae> %cn <%ce> %s'`, `git status --short`, and the global git config file's checksum before and after):

11. A plain folder with `src/`, `README.md`, a `.env`, `node_modules/` with a few files, a subfolder with its own `.git` and no `.gitignore`: `briareu first-commit <folder>` prints the preview with "No .gitignore in this folder", the nested repository left out and "Check these first" listing `.env` and `node_modules/`; the folder has no `.git` afterwards. `--yes --name "Sam Rivera" --email sam@example.com` writes nothing and asks for `--files-checked` (exit 2); with it the commit is made (exit 0): one commit "Initial commit", author and committer Sam Rivera, `git status` showing only the nested repository's folder, the files byte-identical, the global config unchanged.
12. An empty folder: the preview says "This folder is empty: the first commit will hold no files."; `--yes` with an identity makes an empty commit (`git ls-tree HEAD` prints nothing). A folder whose every file is ignored (for instance only a `.gitignore` that ignores everything, itself included): "Every file in this folder is ignored: ...", no "No .gitignore" line, and an empty commit (wording as implemented 2026-11-16).
13. `briareu run run.json` on another plain folder is refused and names `briareu first-commit` (exit 2); on a subfolder of an unborn repository it names that repository's root. On the folder of step 11, `briareu run` warns that the working tree is not clean, because the nested repositories left out stay untracked, and runs with `--yes`; `briareu show` prints the base line with "(your first commit, made with Briareu)" (and "(started on a dirty working tree)") and, under `Base:`, "First commit ... made at your request on main at HH:MM UTC: N files"; a second orchestration on the same folder shows neither (wording as implemented 2026-11-16; errors on stderr start with `briareu: `).
14. An unborn repository with `core.hooksPath` pointing to a failing `pre-commit`: `--yes` makes no commit, prints the hook's output and exits 4; `git status` shows the index as before. With a `pre-commit` that stages a new file: no commit, exit 4, the reason "a hook changed the staged files, so Briareu removed its commit", and `git rev-parse --verify HEAD` fails (no commits).

Addendum 2026-11-15, desktop, by the user (both themes, both modes, 1440 by 900 and 960 by 600):

17. New orchestration (both forms) on a plain folder: "This folder is not a git repository yet." with **Make the first commit...**, Start unavailable; a repository with no commits: "This repository has no commits yet." with the action; a subfolder of it, the home folder and a mount point (for example a USB drive's root): the refusals of rule 59 without the action.
18. The dialog on a folder with many files: "Reading the folder" with **Cancel** (Cancel closes it, the folder unchanged); the preview: what will happen, folder, branch, "Initial commit", Name and Email filled from your git config with the note, the summary, the top-level list expanded and collapsed by keyboard only (one Tab stop, arrows), "As of HH:MM" and **Refresh**.
19. With a `.env` and `node_modules/`: "Check these first" at the top, expanded; the button stays off until both fields are valid and "I checked these files" is ticked; Enter in a field never commits; Refresh clears the tick and keeps the identity; add a `.gitignore` with `node_modules/` and Refresh: it leaves the list and the flags.
20. Edit a file in the folder, then confirm without Refresh: "The folder changed since the preview", the new preview, the tick cleared, the identity kept.
21. Confirm: the toast "First commit made on `main`: ...", the field shows the branch and a clean tree (no dirty-tree warning); on a folder with a nested repository left out, the dirty-tree warning shows instead, because that folder stays untracked (expected, accepted 2026-11-16); start a leader orchestration: the first Activity line and the header label; a manual orchestration on another new folder: the header label, whose tooltip and screen-reader text read the whole first commit line.
22. A repository with no commits and a failing `pre-commit` hook: the error state with the reason and the hook's output, **Try again** shows a new preview; with a screen reader, the tree rows, the flagged reasons and the states are read as text.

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

Addendum 2026-11-15: none open. Decided by the user on 2026-11-15:

9. **The first commit line in a manual orchestration** (rule 76; manual orchestrations have no Activity view): the header's base label "your first commit, made with Briareu" carries the whole line as its tooltip (`title`) and visually hidden text, in both modes; leader orchestrations also show the line first in the Activity view (Design 17.10). The task 34 prototype still confirms it.
10. **A user's hook that changes the staged files during the first commit**: Briareu removes its commit (`git update-ref -d` with the old value) and says a hook changed the files, so nothing is committed (Design 17.4, step 10, failure `hook_changed_files`).
11. **"The root of a drive" on Linux and macOS** (rule 59): any mount point counts (`/mnt/data`, `/media/usb`, `/Volumes/X`); a project folder that is itself a mount point is refused with the protected-folder sentence, and the user can commit it in a terminal (Design 17.2, `drive_root`).

Implementation 2026-11-16: none open; the user's decisions during the run are listed in [Implementation notes 2026-11-16](#implementation-notes-2026-11-16).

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

## Addendum 2026-11-15: start from a plain folder

Written on 2026-11-15 from the plan's addendum of the same name (decisions 17 to 22, rules 58 to 79, decision 4 as narrowed; approved by the user's request for this spec), the log (tasks 1 to 33) and the code (`preflight_repository`, `Git::command`, the repository lock, the store's migrations, `RepositoryField`, `useRepositoryPreflight`, the CLI's error mapping). Approved by the user on 2026-11-15; open questions 9 to 11 were answered by the user on 2026-11-15 (recorded under Open questions and as decisions 9 to 11 below). Tasks 34 to 43 start after the approval, with the prototype (task 34) before any screen. No done task changed. Two pending tasks changed, each saying so in its block: task 18 (Depends on gains task 42; Done when gains the repository field's states and the dialog) and task 22 (Depends on gains tasks 40 and 43; Done when gains headless checks 11 to 14 and desktop checks 17 to 22). Pending tasks 17, 19, 20, 21 and 31 are unchanged. The design is in Design 17.

Decisions:

1. **One core module, one commit call** (`first_commit/`, Design 17.1 and 17.11): the offer, the preview, the commit and its recovery; `Git::commit_first` is the only commit the core makes outside a worktree in the data dir, guarded by a source allowlist test and an end-to-end test.
2. **The offer travels with the existing refusals** (Design 17.2): `repo_not_git` and `repo_no_commits` keep their codes and gain `first_commit_offer { offer }` (offered, inside another repository, protected folder), so the form, creation and the CLI read one answer.
3. **The preview is git's own staging in throwaway places** (Design 17.3): a scratch repository for a plain folder, a private index and object directory for a repository with no commits; nothing is written in the folder or its `.git` before the user confirms. A token over the entries, the branch, the nested repositories and the ignore sources ties the confirmation to the preview.
4. **The commit is `git commit` through a private index, then verified** (Design 17.4): no parent and the previewed tree, or the ref is rolled back; the user's hooks and signing apply; the identity reaches git only through the commit's environment; bounded by a 10-minute timeout on its own process group; the user's index is replaced only once the commit exists.
5. **Journaled, recovered at start** (Design 17.5): after a crash the folder has no commit or the complete commit.
6. **The note in migration `0007`** (Design 17.6), claimed in the creation transaction by the first orchestration whose base descends from it, shown through `OrchestrationSummary.first_commit` in the activity, the header and `briareu show`.
7. **CLI parity** (Design 17.9): `briareu first-commit` with the preview by default, `--yes`, `--name`, `--email`, `--files-checked`, `--all`, `--json`; the `run` and `lead` refusals name it.
8. **Frontend in four tasks** (Design 17.10): the store calls (41), the dialog as its own component task with a new `ui/Checkbox` (42), the field in task 18 as the plan asks, and the activity and header line (43).
9. **Manual orchestrations' first commit line** (the user's answer to open question 9, 2026-11-15): the header's base label carries the whole line as its tooltip and screen-reader text; confirmed by the task 34 prototype.
10. **A hook that changes the staged files** (the user's answer to open question 10, 2026-11-15): Briareu removes its commit and says a hook changed the files.
11. **Drive roots on Unix are mount points** (the user's answer to open question 11, 2026-11-15): a project folder that is itself a mount point is refused.

New tasks: 34 (prototype), 35 (git facts), 36 (engine), 37 (store), 38 (orchestrator), 39 (API), 40 (CLI), 41 (frontend store), 42 (dialog), 43 (activity and header). Order: 34, 35 and 37 can start now; 36 after 35; 38 after 36 and 37; 39 after 38; 40 after 39; 41 after 17 and 39; 42 after 31, 34 and 41; 18 after 17 and 42; 43 after 19, 34 and 41; 22 after 40 and 43 (and its earlier dependencies).

Sections changed: header (Addenda); Summary; Background; Design 3, 4, 6 (two rows), 10 (one row), 11, 12, 13 (the task 34 table), 14, 15 (six rows); Design 17 (new); Alternatives considered (five comparisons); Trade-offs; Testing (per module, rule coverage); Implementation order: Depends on and Done when of tasks 18 and 22, new tasks 34 to 43; Verification (headless 11 to 14, desktop 17 to 22); Open questions 9 to 11 (decided by the user on 2026-11-15).

### Implementation notes 2026-11-16

Source: the log, run 2026-11-15 (from task 29 to the end: tasks 34 to 43, the reviews, the review fixes and task 22). What was built differs from the text above in the points below; each is also written inline, tagged "(implemented 2026-11-16)", in the section named. No task status and no status line changed here.

User decisions (2026-11-16):

1. **Ancestors of the home folder are protected** (`protected_folder { reason: home }`, wire unchanged) (Design 17.2).
2. **Windows volume mount points are not detected**: path-only drive and UNC roots, because detection needs `unsafe`, which the workspace forbids; recorded in the backlog (Design 17.2, Trade-offs).
3. **The commit-error verification path** (Design 17.4): after a `git commit` error with a commit present, a parentless commit with step 8's tree is completed; a parentless commit with another tree is removed (`hook_changed_files`) only when its author equals the typed identity and its subject is "Initial commit"; otherwise `already_has_commit`, nothing touched.
4. **Recovery claims a commit only when the journal reached `committing`** (Design 17.5).
5. **`git commit`, hooks and signing run in the user's locale**; plumbing stays `LC_ALL=C` (Design 17.4).
6. **Nested repositories stay untracked after the first commit**, so `run` asks for `--yes` and Start warns about a dirty tree: correct as it is (Design 17.3, 17.4; Verification headless 13 and desktop 21).
7. **The app matches the approved prototype exactly**, with the tokens `--leading-note`, `--size-dialog-first-commit-reading`, `--size-dialog-first-commit-committing`, `--size-col-parallel-manual`, `--measure-dialog-first-commit` 680px and `--size-dialog-tree`, and sizes in `ui/Dialog` instead of `:has()` rules (Design 17.10).
8. **Contrast pairs**: only the pairs the viewer renders, over `--color-background`; `--color-marker-subtle` Briareu light at `0.11` (Design 16.10).

Deviations found while building:

- `first_commit/` tests are lib unit tests in `src/first_commit/tests/`, not `tests/first_commit_*.rs` (Design 17.1, Testing, task 36).
- The claim travels as `WriteMsg::CreateOrchestrationClaiming` and `RowChange::ClaimFirstCommit`, not as a field on the insert (Design 17.6, task 37).
- The journal holds `files`; the attempt folder is kept once the journal is `committing`; step 10 rolls back through the full ref read with `symbolic-ref HEAD` (Design 17.4, 17.5).
- A nested repository with no commit is excluded by a pathspec retry of `git add --all` (Design 17.3, step 3).
- `lfs.storage` is redirected to scratch in the unborn preview; other clean filters may still write into F's `.git` (Design 17.3, Trade-offs).
- `top_gitignore` is file-system based (a defect task 22 found: an empty commit and a self-ignoring `.gitignore` printed "No .gitignore") (Design 17.3, 17.8, 17.9).
- Secrets are matched on every entry, also inside build folders, with four more names; `large_commit` survives the 1,000-item cap (Design 17.3).
- CLI: "HH:MM UTC", the `briareu: ` prefix, the first commit line under `Base:` in `show`, `entries` in `--all --json`, the empty-commit sentences by `folder_empty` (Design 17.9).
- App: empty and all-ignored sentences by `folder_empty` when `files == 0`; the `ui/Dialog` sizes and the new tokens (Design 17.10).
- Task blocks: Files of tasks 17, 19, 20, 21, 22, 31, 36, 38 and 39 now list the scope the user approved during the run; Done when of tasks 36 and 37 follow the deviations above.

Earlier tasks (1 to 33): the "Docs pending" items of the log that named the spec, checked against the code on 2026-11-16 and written inline, tagged "(implemented 2026-11-12)", "(implemented 2026-11-13)" or "(implemented 2026-11-14)" by the date the task was done:

- Design 2.1: one `cat-file --filters --path` per file instead of the `--batch --filters` stream; `--no-abbrev` on the raw diffs; mode-only changes from the working tree; renames folded into one row (tasks 3, 5, 6).
- Design 2 and Testing: the apply matrix is lib unit tests in `src/apply/tests/`, not `tests/apply_*.rs` (task 6 Files and Done when follow).
- Design 2.2: an empty directory at a write target is `file_directory`; a tracked file matching an ignore rule is not `ignored_file` (task 6).
- Design 2.4: the token hashes only the user-changed paths the agent also changes, with per-path fingerprints and verdicts (task 6).
- Design 2.6: the second re-check right before the rename; deletions first (task 6).
- Design 2.7 and 2.8: the undo rule, `rolled_back` answering `not_last_apply`; replanned-away subtasks are not pending (task 7).
- Design 4: `ApplyChange`; `ApplyStatus.last`; notices counted after completion (tasks 4, 13).
- Design 5: the pinned lock, `try_lock` for apply and undo, preview waits; recovery order; where records go (task 7).
- Design 6: exit codes 2 and 4 (tasks 12 to 14, 28).
- Design 7.2 and 7.3: the `PostToolUseFailure` hook entry on the shared post route; the settings file path; the `<data dir>/tmp` default without a home; uid detection; the version floor for workers only; the `ALLOW_GIT_REMOTES` placeholder of task 10, gone since task 12 (tasks 2, 10 to 12).
- Design 7.3 and 8 "per the user's decision" (task 2, `TMPDIR` under `~/.config/briareu/` and "restrict + check" for `.git`) were already written by the addendum of 2026-11-13; nothing changed.
