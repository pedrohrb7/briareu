# Phase 1 - Workers with hand-written subtasks

- **Date:** 2026-11-07
- **Status:** Draft
- **Related spec:** not written yet (`docs/specs/2026-11-07-phase-1-workers-design.md` once written)

## Goal

The user writes the subtasks of a goal by hand, Orquestra runs each one as a Claude Code worker in its own git worktree, in parallel, and the user watches every worker live on a board and in a worker panel. Every run is recorded in the event log.

## Context

Phase 1 of `PRD.md` (requirements O1-O5 and O16). It deliberately has no leader: it solves the hard parts first (launching CLIs, reading their streams, isolating worktrees, showing it all live), so the phase 2 leader becomes just another client of the orchestrator. It builds on the scaffold from 2026-11-07: the Claude Code adapter (`crates/orquestra-core/src/adapter/claude_code.rs`), tested on recorded streams, and the verified CLI contract (`docs/concepts/agent-cli-contracts.md`).

## Scope

**In scope:**

- Create an orchestration: goal, repository, and the list of subtasks (title and brief).
- Run the subtasks as Claude Code workers in parallel, each in a new worktree, with a concurrency limit.
- Board of worker cards and a worker panel with the live event stream.
- Persist orchestrations, workers, raw lines and canonical events locally, and show them again after a restart.
- Cancel a running worker.
- Per-orchestration command allowlist for workers (pending the decision in `OPEN_QUESTIONS.md`).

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
20. Commands that the worker is not allowed to run are denied, never prompted. The number of denials and the denied commands are shown on the card and in the panel.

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

- **Workers cannot run tests or builds** because commands are denied: per-orchestration allowlist (open question in `OPEN_QUESTIONS.md`).
- **Claude Code stream format changes:** raw lines stored, adapter tested on recorded fixtures, parse failures visible instead of silent.
- **Too many events for the UI with 8 workers:** batching about every 16 ms, and virtualized lists in the panel.
- **Worktrees fill the disk:** paths always visible; automatic cleanup is a phase 3 decision.

## Open questions

Blocking this phase (tracked in `OPEN_QUESTIONS.md`): how workers get approval for commands, how Rust event types reach TypeScript, and which SQLite library to use.
