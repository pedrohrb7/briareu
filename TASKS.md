# Tasks - Orquestra

## In progress

- [ ] Nothing in progress.

## Up next

- [ ] Validate phase 1 in the desktop app (`npm run tauri dev`, README "Running") and decide what changes before phase 2.
- [ ] Push the repository to GitHub so CI runs.

## Backlog

- [ ] Codex adapter (phase 2): install the Codex CLI, record fixtures, map `thread.*` / `turn.*` / `item.*` events, price tokens (Codex reports no USD cost).
- [ ] Research agent CLIs that run on local models with a headless JSON stream (Codex `--oss`, OpenCode, aider, Goose, Claude Code with a local base URL) before the phase 2 plan (`OPEN_QUESTIONS.md`, offline orchestration).
- [ ] Leader MCP server with `rmcp` (phase 2).
- [ ] Service and clients (phase 2.5): `orquestra serve` locally and remotely, desktop app attaching to it, SSH relay, host switcher, then the TUI client and the web client; decide the wire protocol, the service lifecycle, web authentication and multi-client needs first (`OPEN_QUESTIONS.md`), then write the phase 2.5 plan.
- [ ] Example task per orchestration pattern in `examples/`.
- [ ] Choose the final name and license.
- [ ] Fix the CLI's broken pipe error (`docs/backlog/bugs/2026-11-08-cli-broken-pipe-error.md`).
- [ ] WebDriver end-to-end tests of the desktop app (`tauri-driver`, `test/e2e/`), once the screens settle.
- [ ] Interface languages (PRD O25): English, Brazilian Portuguese, Spanish and French; decide the approach first (`OPEN_QUESTIONS.md`).

## Done

- [x] Idea validation: technical feasibility and market review (2026-11-07) - `docs/concepts/agent-cli-contracts.md`, `docs/concepts/market-landscape.md`.
- [x] Project scaffold (2026-11-07): Cargo workspace, Claude Code adapter tested on recorded streams, `orquestra replay` CLI, React shell, Tauri shell, CI.
- [x] Phase 1 blockers resolved (2026-11-07): command allowlist per orchestration, `ts-rs` + `src/lib/bridge.ts`, `rusqlite` bundled with a single writer (`OPEN_QUESTIONS.md`, Resolved).
- [x] Phase 1, step 17 (2026-11-08): end-to-end check. The headless scenario and the manual desktop scenario pass with real Claude Code (haiku, about $0.015 in total), in both themes. Fixed on the way: workers outliving a SIGTERM, SIGINT or SIGHUP to the desktop app (now stopped like a confirmed quit), the agent's own error as the failure detail, an honest log-in hint, a worker cancelled or interrupted while queued showing a worktree it never had, card height jumping as counts grow, five board columns fitting a 1440px window. Docs: architecture (built parts, `LogEntry`), README (usage, worktree cleanup, limitations), plan and spec marked implemented. Phase 1 is complete.
- [x] Phase 1, steps 15 and 16 (2026-11-07): orchestration view and board (header with goal, base commit, totals with estimate and partial markers, read-only allowlist, bypass and missing-repository notices; five columns; cards with every rule 12 field, ticking elapsed time from one shared clock) and the worker panel (docked from 1360px, overlay below; failure and hints, worktree and branch with copy, denials, Cancel with confirmation; Events, Raw and Changed files tabs over virtualized lists with tail following, "Jump to latest" and "Show full"); store additions (raw-line paging, full entry and raw line, clock, board selectors); 265 frontend tests; checked in the real WebView in light and dark, at 1440x900 and 960x600. Details in the spec's addendum.
- [x] Phase 1, steps 13 and 14 (2026-11-07): app shell with the orchestrations sidebar (states, cost markers, repository-missing badge), connection banner, and the new orchestration screen (repository preflight, subtasks with keyboard reordering, allowlist, bypass opt-in, dirty-tree dialog, field errors from client and core); 124 frontend tests; checked in the real app in both themes, creating orchestrations from the UI.
- [x] Phase 1, step 12 (2026-11-07): frontend data layer: `Transport` (with `tauriTransport` in the only module that imports Tauri, enforced by ESLint), the app store fed by snapshots and the catch-up stream (newer rows win in any order, per-frame batching, reconnect with backoff), client-side validation and formatting, a fake transport for tests; checked against the real app.
- [x] Design system (2026-11-07): `DESIGN_SYSTEM.md` filled and mirrored in `src/styles/tokens.css` (semantic colors, seven worker states with glyph plus label, type, spacing, layout, motion, component conventions), WCAG AA contrast measured in both themes by `npm run check:tokens`, Inter and JetBrains Mono bundled locally (about 89 kB); checked in the real WebView.
- [x] Phase 1, step 11 (2026-11-07): Tauri transport (`api_call`, `api_subscribe` over a Channel, `api_unsubscribe`, `pick_directory` from Rust), per-command capabilities, data dir shared with the CLI, logs with daily rotation, quit confirmation when workers run, a clear dialog when the data dir is in use; checked in the real app under Xvfb.
- [x] Phase 1, step 10 (2026-11-07): real Claude Code run of the spec's headless scenario passed; price table filled from the official page and checked against real costs; not-logged-in output recorded and the log-in hint fixed with error categories; CLI terminal output escapes control characters; a step 8 test race fixed.
- [x] Phase 1, step 9 (2026-11-07): headless CLI `orquestra run`, `list`, `show`, `log` over the public API (human and `--json` output, Ctrl-C to interrupted with exit 130, distinct exit codes, short ids for `show`, data dir resolution); restart after a SIGKILL of `run` recovers and removes the orphan agent; review fix: totals flag tokens and cost estimates separately. 386 tests stable, no leaked processes.
- [x] Phase 1, step 8 (2026-11-07): public `orquestra_core::api` (`Orquestra` handle, typed `ApiRequest`/`ApiResponse` over 10 methods, `ApiError` with field errors, snapshots with cursors, subscription with catch-up, lag recovery and summaries recomputed when only workers change, 16 KiB cuts in pages and streams); 62 generated binding files in `src/bindings/`; 352 tests stable over repeated runs, frontend typecheck green.
- [x] Phase 1, step 7 (2026-11-07): `src/orchestrator/` (validation, create with base commit and dirty check, ordered dispatch under the concurrency limit, cancel with an in-memory claim against the dispatch race, repository watcher, restart recovery with Linux-verified orphan cleanup, shutdown); 265 tests stable over repeated runs with no leaked processes. Notes in the spec's addendum.
- [x] Phase 1, step 6 (2026-11-07): `runner.rs` (worktree under the repository lock with pre-checks, spawn in a process group, brief on stdin from its own task, capped line reading, stop with SIGTERM then SIGKILL, group always killed at the end, changed files from git, exit classification), `live.rs` (live usage, cost, last step, denials), `pricing.rs` (empty table until step 10) and `classify_exit`; 221 tests stable over repeated runs with no leaked processes. Windows paths designed but not built or tested.
- [x] Phase 1, step 5 (2026-11-07): `git.rs` (repository checks, dirty state, worktrees, changed files vs the base commit, inherited `GIT_DIR`-style variables scrubbed) and `slug.rs` (slugs, branch and worktree names); tested on real temporary repositories. Notes in the spec's addendum, including the branch `git worktree add` leaves behind on a non-empty path.
- [x] Phase 1, step 4 (2026-11-07): store in `crates/orquestra-core/src/store/` (schema 0001, single writer thread with ~16 ms batches, per-data-dir lock, refusal of newer schemas, online backup before migrating, broadcast after commit, restart recovery in the database) plus the domain types it persists (`id`, `state`, `log`); 26 store tests, stable over repeated runs. Implementation notes in the spec's addendum.
- [x] Phase 1, step 3 (2026-11-07): `crates/orquestra-fake-agent` (every scenario option tested through the real binary) and `crates/orquestra-core/tests/support/` (`fake_agent()`, `claude_fixture()`, `temp_repo()`); the adapter drives the fake agent end to end; the helper works from an empty target dir; `core.yml` lints and tests the new crate.
- [x] Phase 1, step 2 (2026-11-07): ts-rs exports the core's bridge types to `src/bindings/` (`.cargo/config.toml`: export dir, `u64` as `number`); `core.yml` fails when the committed bindings are stale, missing or left over (all three cases checked in a scratch copy of the repo).
- [x] Phase 1, step 1 (2026-11-07): `LaunchRequest.allowed_commands` rendered as `--allowedTools=Bash(<prefix> *)`, `AgentEvent::PermissionDenied`, `RunResult.permission_denials`; tested on the recorded fixtures and checked end to end with real Claude Code.
- [x] Phase 1 spec written and approved (2026-11-07) - `docs/specs/2026-11-07-phase-1-workers-design.md`; its unverified points (multi-rule allowlist, `TS_RS_LARGE_INT`, crate versions) checked the same day, and its product questions decided (`OPEN_QUESTIONS.md`).
- [x] Interfaces decided (2026-11-07): desktop, TUI and web as clients of one core service that always runs as a service, in phase 2.5 (TUI first).
- [x] Remote mode decided (2026-11-07): daemon on the server reached over SSH, phase 2.5; phase 1 lays the transport-independent API (PRD O17, O18).
- [x] Desktop window opens on Linux (2026-11-07): Tauri system libraries installed, `npm run tauri dev` over SSH with X11 forwarding; clear error instead of a GTK panic when there is no display.
