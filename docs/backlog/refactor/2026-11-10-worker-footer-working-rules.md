# Give workers working rules: edit in place and stay inside the brief

- **Status:** Proposed (planned for after v1)
- **Opened:** 2026-11-10
- **Partly covered by a spec (2026-11-12):** the scratch-file line (keep scratch and log files inside the worktree's temporary folder) is handled by the [Apply to my folder spec](../../features/apply-to-my-folder/spec.md) (Draft), together with the [bypass bug](../bugs/2026-11-10-bypass-worker-writes-outside-worktree.md). The rest of this refactor stays out of that spec's scope.
- **Scope:** `worker_footer` in `crates/briareu-core/src/orchestrator/leader/prompts.rs`, its snapshots (`worker_footer.txt`, `worker_footer_rerun.txt`), and the brief guidance in the leader brief

## Motivation

In the end-to-end run `8249fe0c` (worker `s1` on Haiku 5.5, 33 turns, 33.6k output tokens, about 5 minutes) the worker spent turns and tokens on work that a short set of rules would have avoided:

1. **Whole-file rewrite instead of an edit.** It wrote `src/App.test.tsx` (7,364 characters), noticed its matchers needed `jest-dom`, read the whole file back, and wrote it again in full (7,502 characters) to change a few lines. That doubled the output for the largest file and added one full read to the context.
2. **Work outside the brief.** After lint, build and tests passed, it ran `npm audit`, then `npm audit fix` (which failed with exit 1), then lint, build and tests again, then `npm install` again: about 3 extra turns and one extra install, none of it asked for. The brief's "no errors or warnings" line, read against the vulnerability notice `npm install` prints, partly invited it.

Both cost little on Haiku but scale with the model: the same behavior on Opus (as in run `b4fb8680`, where `s2` produced 18.7k output tokens for $0.64) is where most of the spend goes.

## Current state

The worker gets the leader's brief followed by `worker_footer`. The footer covers only the worktree and git, not merging, `ask_leader`, and the final message. It says nothing about how to work: no guidance on editing in place, on staying within the brief's "done when", on where to put scratch files, or on reporting optional follow-ups instead of doing them. The leader brief does not ask the leader to scope "done when" precisely (for example, which warnings count).

## Proposed change

Add a short "How to work" block to the worker footer, provider-neutral and kept in the snapshot tests:

- Change existing files with targeted edits; rewrite a whole file only when most of it changes. Do not read back a file you just wrote.
- Do what the brief asks and stop when its "done when" holds. Report optional improvements you noticed (audits, upgrades, refactors) in the final message instead of doing them.
- Keep scratch and log files inside the worktree's temporary folder, never in shared paths such as `/tmp` (ties to [the bypass bug](../bugs/2026-11-10-bypass-worker-writes-outside-worktree.md)).
- Batch related read-only commands into one call.

In the leader brief, ask the leader to write a precise "done when" in each brief (the commands and what counts as passing) and to say which follow-ups are out of scope.

Measure before and after with the same goal and models: turns, output tokens and wall time per worker, from `workers.usage_*` and the raw lines.

## Risks

- Rules that are too strict could stop a worker from fixing something it must touch to finish. Keep them as defaults ("unless the brief says otherwise").
- A longer footer is paid on every worker start; keep it to a few lines.
- Prompt changes alter the snapshot files and can change leader and worker behavior in other runs; check against recorded runs.

## Out of scope

- Running the brief's checks for the worker (see [Run a worker's done checks in Briareu](2026-11-10-worker-done-checks-run-by-briareu.md)).
- Choosing the worker's model per subtask (covered by the agents configuration plan).
- Confining the file system (the bypass bug).
