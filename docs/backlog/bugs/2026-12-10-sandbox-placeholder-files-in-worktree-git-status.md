# Sandbox placeholder files show up in the worktree's git status

- **Status:** Open
- **Reported:** 2026-12-10
- **Severity:** medium (untested, severity not confirmed)
- **Environment:** local, Claude Code sandbox (Linux, bwrap)
- **Source:** agent run: protection-settings, spec addendum 2026-12-10 (after task 1), backend-rust, found by specker from task 1's recordings

## Steps to reproduce

1. Run a worker with the Claude Code sandbox on.
2. Read the worktree's `git status`: placeholder files (`.bashrc`, `.gitconfig`, `.gitmodules` ...) appear.

Evidence: seen in task 1's recordings. The effects below were not tested.

## Expected behavior

The worktree has only the agent's own changes. The agent's `git add -A` works and stages only its work.

## Actual behavior

Placeholders appear in `git status`. Not tested: an agent's own `git add -A` inside the sandbox probably fails or stages them while they exist, and after a mid-command kill they can stay behind as empty files.

## Root cause

Not diagnosed yet. The sandbox (bwrap) creates the placeholders.

## Fix

Planned in [protection-settings spec](../../features/protection-settings/spec.md) (Addendum 2026-12-10, section D): task 7 leaves them out of the changes (`SANDBOX_PLACEHOLDERS`, listed in `left_out`), and task 13 checks `git add -A` against real Claude Code. Not fixed yet.
