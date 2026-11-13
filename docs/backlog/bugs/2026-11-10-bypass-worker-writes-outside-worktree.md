# A worker in bypass mode writes files outside its worktree

- **Status:** Open
- **Planning note:** brought into v1.1 on 2026-11-12. It will be fixed together with the Apply to my folder spec ([plan](../../features/apply-to-my-folder/plan.md)), because it breaks that plan's rule 1 (nothing Briareu creates appears in the user's folder except what the user applies).
- **Spec:** [Apply to my folder spec](../../features/apply-to-my-folder/spec.md) (Draft, 2026-11-12). The fix is designed there: skip-prompts runs only inside Claude Code's sandbox, writes are confined to the worktree, with a private `TMPDIR` and the standard package caches; the worker footer gets matching guidance.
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

With `bypass_permissions`, the adapter passes `--permission-mode=bypassPermissions` (`crates/briareu-core/src/adapter/claude_code.rs`, launch arguments). That mode skips every permission check, and the worktree is only the working directory, not a boundary, so Bash can write anywhere. Nothing in the launch confines the file system, and the worker footer does not tell the worker to keep temporary files inside the worktree.

## Fix

Not fixed yet. Directions to evaluate in a spec:

- Confine the worker process so writes outside its worktree fail (the CLI's own sandbox if it can restrict writes to the worktree, or an OS-level sandbox), and keep bypass only inside that boundary as CONSTRAINTS.md requires.
- Give each worker a private temporary directory (for example `TMPDIR` pointing to a git-ignored folder of its worktree or a per-worker folder Briareu cleans up), so tools that use the temporary directory do not collide.
- Tell the worker in the footer to keep scratch files inside the worktree's temporary folder (see [Worker footer working rules](../refactor/2026-11-10-worker-footer-working-rules.md)).
