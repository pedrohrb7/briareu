# With "allow git remotes" on, git fetch, clone, push and submodule can change the user's repository

- **Status:** Open
- **Reported:** 2026-12-10
- **Severity:** high
- **Environment:** local, Claude Code 2.1.345 (Linux)
- **Source:** agent run: protection-settings, spec addendum 2026-12-10 (after task 1), backend-rust, found by specker from task 1's recordings

## Steps to reproduce

1. Run a worker with "allow git remotes" on (and, for the first two cases, the guard off or the bypass sandbox on).
2. The worker runs `git fetch <remote> +refs/heads/main:refs/heads/other`: a user branch is force-updated.
3. The worker runs `git fetch --tags`: new tags are written into the user's repository.

Both are reproduced in the fixtures `crates/briareu-core/tests/fixtures/claude_code/protection_guard_off_sandbox_excluded.jsonl` and `protection_guard_off_fetch_refspec.jsonl` (untracked at the time of writing). Not reproduced, from code reading only: `git clone` into any folder, `git submodule foreach '<cmd>'`, push or ls-remote with `--receive-pack`/`--upload-pack`, a push to the path of the user's own repository.

## Expected behavior

Accepted work reaches the user's folder only through Apply (CONSTRAINTS.md, and the Apply-to-my-folder guarantees). A remote command never changes the user's branches, tags or files.

## Actual behavior

With "allow git remotes" on, the git guard (`remote()` in `git_guard.rs`) allows push, pull, fetch, clone, ls-remote and submodule without reading their arguments. In a bypass worker the sandbox also exempts the same commands (`excludedCommands`, `exclude_remote_commands` in `crates/briareu-core/src/adapter/claude_code.rs`), so the deny-list does not bind them. The refspec, clone-target and local-path cases pass the guard even without a sandbox.

## Root cause

The guard does not read the arguments of the remote commands, and the sandbox exemption covers more commands than needed. Confirmed by the recordings for fetch; the other cases are from code reading.

## Fix

Planned in [protection-settings spec](../../features/protection-settings/spec.md) (Addendum 2026-12-10, sections C and G): task 4 narrows the sandbox exemption to `git push *` and `git ls-remote *`; task 6 makes the guard read these commands' arguments under `remotes_allowed`. Not fixed yet.
