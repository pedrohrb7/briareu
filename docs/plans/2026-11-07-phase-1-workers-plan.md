# Phase 1 - Workers with hand-written subtasks

> Written when the product was called Orquestra (codename); read it as Briareu.

- **Date:** 2026-11-07
- **Status:** Implemented (2026-11-08); approved 2026-11-07
- **Related spec:** [`docs/specs/2026-11-07-phase-1-workers-design.md`](../specs/2026-11-07-phase-1-workers-design.md)

## Goal

The user writes the subtasks of a goal by hand, Orquestra runs each one as a Claude Code worker in its own git worktree, in parallel, and the user watches every worker live on a board and in a worker panel. Every run is recorded in the event log.

## Context

Phase 1 of `PRD.md` (requirements O1-O5 and O16). It deliberately has no leader: it solves the hard parts first (launching CLIs, reading their streams, isolating worktrees, showing it all live), so the phase 2 leader becomes just another client of the orchestrator. It builds on the scaffold from 2026-11-07: the Claude Code adapter (`crates/orquestra-core/src/adapter/claude_code.rs`), tested on recorded streams, and the verified CLI contract (`docs/concepts/agent-cli-contracts.md`).

**Addendum 2026-11-07 (after approval):** remote mode was decided for a later phase (PRD O18: the core as a daemon on the user's server, reached over SSH). Phase 1 therefore also lays the transport-independent core API (PRD O17): the UI talks to the core only through commands and an event stream that resumes from a sequence number. This changes no screen or business rule in this plan; the technical detail is in the spec.

**Addendum 2026-11-07 (spec review):** decisions that refine the rules below, recorded in `OPEN_QUESTIONS.md` ("Phase 1 product details left open by the spec"):

- Rule 4: untracked, non-ignored files make the working tree dirty.
- Rule 19: queued workers also become `interrupted` after a restart; nothing starts on its own.
- Closing the app while workers run asks for confirmation, naming how many are running; confirming stops them as `interrupted`.
- The "draft" orchestration state is not persisted: a new orchestration exists only in the form until Start.
- The board shows five columns: Queued, Running, Succeeded, Failed, Stopped (cancelled and interrupted).
- The repository's hooks run when a worktree is created; a failing hook fails the worker with the hook's output.
- Submodules are not initialized in worktrees (known limitation).

**Addendum 2026-11-08 (visual direction 2):** rule 12 is relaxed by the approved UI prototype (`docs/concepts/ui-mockups/`): a card shows the subtask title and ref, model, elapsed time, cost and the state in words or the last step; provider, tokens and the other fields move to the worker inspector. The board shows only non-empty lanes (Queued, Running, Done, Problems) instead of five fixed columns.

**Addendum 2026-11-09 (phase 2a step 18):** rule 13 is relaxed the same way, by the user's decision: the header totals, cards and Home show an estimated cost as the prototype draws it, without a visible label, and say it is an estimate in a tooltip; the worker inspector keeps the "(est.)" label on its Tokens and Cost rows.

## Scope

**In scope:**

- Create an orchestration: goal, repository, and the list of subtasks (title and brief).
- Run the subtasks as Claude Code workers in parallel, each in a new worktree, with a concurrency limit.
- Board of worker cards and a worker panel with the live event stream.
- Persist orchestrations, workers, raw lines and canonical events locally, and show them again after a restart.
- Cancel a running worker.
- Per-orchestration command allowlist for workers (decided 2026-11-07, see `OPEN_QUESTIONS.md`).

**Out of scope:** the leader and plans (phase 2), the graph (phase 2), Codex (phase 2), diff review and merge (phase 3), pause/reassign/rerun (phase 3), budgets with automatic stop (phase 3), timeline and replay (phase 3), playbooks (phase 3; phase 1 uses built-in defaults), resuming interrupted workers (phase 3).

## Business rules

1. An orchestration needs a goal (non-empty text), a repository path and at least one subtask before it can start.
2. The repository must be a git repository with at least one commit. Otherwise creation is refused with a message saying why.
3. When the orchestration starts, Orquestra records the repository's current `HEAD` commit as its base commit. Every worktree branches from that commit.
4. Uncommitted changes in the user's working tree are not part of the base commit. If the working tree is dirty at start, the user is warned and must confirm.
5. Each subtask has a title (non-empty, unique within the orchestration) and a brief (non-empty). The brief is the worker's whole prompt.
6. Each subtask runs as exactly one worker in a new worktree on a new branch named `orquestra/<orchestration short id>/<subtask slug>`. Orquestra never checks out, commits to or modifies the user's current branch or working tree.
7. Worktrees live outside the repository's working tree, in Orquestra's data directory, one folder per worker.
8. At most N workers run at once; N defaults to 4 and can be set from 1 to 8 per orchestration. Subtasks beyond the limit wait in the order they were written.
9. Workers launch with the isolation flags in `CONSTRAINTS.md` and permission mode `acceptEdits`. `bypassPermissions` is available only through an explicit per-orchestration opt-in, shown with a warning on the orchestration and on every card.
9a. Each orchestration has a command allowlist: a list of command patterns (for example `npm test`, `cargo test`) that every worker of that orchestration may run. It starts empty and is set when the orchestration is created. Read-only commands such as `git status` and `ls` need no entry. The allowlist is shown on the orchestration and cannot change while workers run.
10. A worker is in exactly one state: `queued`, `starting`, `running`, `succeeded`, `failed`, `cancelled` or `interrupted`.
11. A worker is `succeeded` when its process exits with code 0 and its final result is not an error. It is `failed` when the process exits non-zero, the result is an error, the process ends without a result, or it cannot be started (for example `claude` is not installed).
12. Each card shows: subtask title, state, provider, model, elapsed time, input and output tokens, cost in USD and the last step (latest message, command or tool call).
13. While a worker runs, tokens and cost are live estimates and are labeled as such. When it ends, the provider's final totals replace them. The orchestration total is the sum of its workers.
14. The worker panel shows the worker's events in order: messages, commands with their output, tool calls with their results, reported file changes, stderr output and parse warnings. A raw view shows the original lines.
15. Every line a worker prints is stored before it is interpreted. A line that cannot be interpreted is shown as a warning in the panel and never stops the worker.
16. When a worker ends, the panel lists the files changed in its worktree compared to the base commit, including uncommitted changes, taken from git and not from the agent's own reports.
17. Cancelling a worker stops its process (gracefully first, forcibly after 5 seconds) and marks it `cancelled`. A queued worker that is cancelled never starts.
18. Worktrees and branches are kept after a worker ends, whatever its state, and the panel shows their path. Cleanup is manual in phase 1.
19. If the app closes or crashes while workers run, those workers are `interrupted` when the app starts again, and everything recorded before is shown as it was.
20. Commands outside the allowlist that would need approval are denied, never prompted, and the worker continues. The number of denials and the denied commands are shown on the card and in the panel, so the user can add them to the allowlist of a next run.

## Edge cases

- **`claude` missing or not logged in:** the worker fails right away; the panel shows the CLI's error output and a hint to run `claude` once to log in.
- **Repository without commits:** creation refused (rule 2).
- **Dirty working tree:** warning and confirmation (rule 4).
- **Two subtasks with titles that produce the same slug:** the second slug gets a numeric suffix; titles themselves must differ (rule 5).
- **Branch or worktree path already exists** (for example left over from a deleted orchestration): the worker fails with a message naming the path; nothing existing is overwritten.
- **Worker hits the provider-side budget** (`--max-budget-usd`, if set): it ends as `failed` with the provider's message.
- **Very long output lines** (large file contents in tool results): stored in full, truncated in the panel with a way to see the full line.
- **Process killed from outside:** `failed` with the exit status, unless the user cancelled it.
- **CLI prints non-JSON text** on stdout: stored and shown as a parse warning (rule 15).
- **The repository is deleted or moved while workers run:** running workers fail; the orchestration shows the missing path.

## Approach

Screens:

- **Orchestrations list:** sidebar with past and running orchestrations (goal, state, total cost). Empty state when there are none (exists today).
- **New orchestration:** goal, repository picker, subtasks editor (add, edit, reorder, remove), concurrency, model, command allowlist, permission opt-in. Start button enabled only when rules 1, 2 and 5 hold.
- **Orchestration view:** header with goal, base commit, state and totals; board of worker cards grouped by state; selecting a card opens the worker panel.
- **Worker panel:** event stream (default), raw lines, changed files, and the worktree path; cancel button while running.

States per orchestration: draft, running (at least one worker queued, starting or running), finished (all workers ended). A finished orchestration still opens with all its data.

## Risks & mitigations

- **Workers cannot run tests or builds** because commands are denied: per-orchestration allowlist (rule 9a), with denials visible so the list can be fixed for the next run.
- **Claude Code stream format changes:** raw lines stored, adapter tested on recorded fixtures, parse failures visible instead of silent.
- **Too many events for the UI with 8 workers:** batching about every 16 ms, and virtualized lists in the panel.
- **Worktrees fill the disk:** paths always visible; automatic cleanup is a phase 3 decision.

## Open questions

None blocking. The three that blocked this phase (command approval, Rust-to-TypeScript types, SQLite library) were resolved on 2026-11-07; see `OPEN_QUESTIONS.md`, Resolved.
