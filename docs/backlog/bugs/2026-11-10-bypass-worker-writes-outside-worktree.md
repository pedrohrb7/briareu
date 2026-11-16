# A worker in bypass mode writes files outside its worktree

- **Status:** Fixed (2026-11-16)
- **Planning note:** brought into v1.1 on 2026-11-12. It will be fixed together with the Apply to my folder spec ([plan](../../features/apply-to-my-folder/plan.md)), because it breaks that plan's rule 1 (nothing Briareu creates appears in the user's folder except what the user applies).
- **Spec:** [Apply to my folder spec](../../features/apply-to-my-folder/spec.md) ("Also fixes" line; Design 7.3, 8 and the 2026-11-13 addendum). Fixed by the Apply to my folder feature, implemented in commits 7538e84 and earlier on `develop`, and verified by the user in the real app (headless check 1/1a and desktop checks, 2026-11-16). The fix: skip-prompts runs only inside Claude Code's sandbox, writes are confined to the worktree, with a private `TMPDIR` and the standard package caches; the worker footer gets matching guidance.
- **Reported:** 2026-11-10
- **Severity:** medium
- **Environment:** local, desktop app, leader mode, `permission_mode = bypass_permissions`, `allowed_commands = []`; worker on Claude Code 2.1.321 with `claude-haiku-5-5`; orchestration `8249fe0c`, subtask `s1`

## Steps to reproduce

Observed in a recorded end-to-end run; not re-run before filing.

1. In the desktop app, start a leader-mode orchestration with "skip permissions" (bypass) turned on.
2. Approve a plan whose brief asks the worker to run lint, build and tests and report the results.
3. Read the worker's Bash commands in its raw lines (lines 144, 162 and 170).

## Expected behavior

CONSTRAINTS.md: "Permission-skipping modes ... only ever apply inside worktrees." Whatever the worker writes stays inside its own worktree.

## Actual behavior

The worker redirected command output to shared paths outside the worktree, with no denial:

```
npm run lint >/tmp/lint.log 2>&1; ... npm run build >/tmp/build.log 2>&1; ... npm test >/tmp/test.log 2>&1
npm audit fix >/tmp/audit.log 2>&1
npm install >/tmp/install.log 2>&1
```

The files are harmless here, but nothing confines the writes: the same mode would let a worker change any file the user can write. Two workers running at the same time (concurrency 2) would also overwrite each other's `/tmp/lint.log` and read the other's results.

## Root cause

With `bypass_permissions`, the adapter passed `--permission-mode=bypassPermissions` (`crates/briareu-core/src/adapter/claude_code.rs`, launch arguments). That mode skips every permission check, and the worktree is only the working directory, not a boundary, so Bash could write anywhere. Nothing in the launch confined the file system, and the worker footer did not tell the worker to keep temporary files inside the worktree.

## Fix

Fixed on 2026-11-16 by the [Apply to my folder feature](../../features/apply-to-my-folder/spec.md) (Design 7.3, 8 and the 2026-11-13 addendum):

- A bypass worker runs only inside Claude Code's sandbox. Writes are confined to its worktree, its private `TMPDIR` (`<temp root>/<orch8>/<worker8>/`, created per worker and removed at the end) and the standard package cache list. Writes elsewhere fail as ordinary file-system errors (`Read-only file system` or `Operation not permitted`) instead of succeeding.
- The `sandbox.filesystem.denyWrite` list narrows the shared `.git`: the user's `HEAD`, `packed-refs`, tags, existing branches and other worktrees' admin folders are read-only. New refs and `objects/` stay writable (the worker's own commits need them), and a repository check runs after each worker ends.
- The worker footer carries matching guidance on scratch files.

Verified by the user in the real app on 2026-11-16 (headless check 1/1a and the desktop checks of task 22).
