# Tasks - Briareu

## Workflow

One feature at a time, carried end to end before the next: plan, spec, prototype, implementation, local end-to-end test, delivery (`CLAUDE.md`, Workflow). Bugs and refactors are delivered the same way, one or a small batch at a time.

## In progress

- Nothing in progress. Next: the plan Agents with the user's own configuration (`docs/features/agent-configuration/plan.md`, Draft): it needs the user's approval, then the spec.

## v1.1 - close the open work

v1 is what is delivered (phases 1 and 2a). v1.1 closes what was open before it, in this order.

1. Bugs (`docs/backlog/bugs/`):
   - [x] The CLI reports an error when its output is piped into a command that stops reading (`2026-11-08-cli-broken-pipe-error.md`), fixed 2026-11-12.
   - [x] The board's sideways scrollbar is drawn over the overlaying inspector (`2026-11-09-board-scrollbar-over-inspector.md`), fixed 2026-11-12.
   - [x] The cancel orchestration dialog puts the whole goal in its title (`2026-11-09-cancel-dialog-title-whole-goal.md`), fixed 2026-11-12.
   - [x] Succeeded, failed and interrupted dots have the same shape (`2026-11-09-dot-shapes-not-distinct.md`), fixed 2026-11-12.
   - [x] The remove control of a command chip covers the end of the command (`2026-11-10-command-chip-remove-covers-text.md`), fixed 2026-11-12.
   - [x] Cancelled and queued dots have the same shape (`2026-11-12-cancelled-queued-dots-same-shape.md`), found in the review of the dot fix, fixed 2026-11-12.
   - [x] A worker in bypass mode writes files outside its worktree (`2026-11-10-bypass-worker-writes-outside-worktree.md`): moved into v1.1 on 2026-11-12, it breaks `CONSTRAINTS.md`; fixed 2026-11-16 with the Apply to my folder feature.
2. Refactors (`docs/backlog/refactor/`):
   - [x] Update the lint tooling past the minimatch advisory (`2026-11-07-minimatch-advisory-in-lint-tooling.md`), done 2026-11-12 with a `minimatch` override until eslint and typescript-eslint move to minimatch 11.
3. Plans, each through spec, prototype, implementation and test before the next:
   - [x] Apply the work to my folder (`docs/features/apply-to-my-folder/plan.md` and `spec.md`, both Implemented 2026-11-16): worktrees stay outside the repository, an **Apply to my folder** button brings accepted work into the user's folder as uncommitted changes, never a commit or a push; Undo last apply; agents' remote git commands blocked by default. Includes the first commit of a plain folder (addendum 2026-11-15) and the code diffs (addendum 2026-11-14). End-to-end checks passed by the user.
   - [ ] Agents with the user's own configuration (`docs/features/agent-configuration/plan.md`, Draft, questions answered): per agent CLI and per orchestration, Isolated or My configuration, with a per-CLI default and a permission choice; changes `CONSTRAINTS.md`.
   - [ ] Context providers (`docs/features/context-providers/plan.md`, Draft): answer its open questions first. Builds on the phase 2a MCP server.

## v2

- [ ] The improvement points the user found testing the app; the user brings them when v2 starts.
- [ ] The backlog entries marked "(after v1)" in `docs/backlog/bugs/` and `docs/backlog/refactor/`.

## Other tasks

- [ ] Push the repository to GitHub so CI runs.
- [ ] Check the appearance on a real desktop session: System mode following a live switch of the platform's dark preference (rule 15), and the window frame following Light and Dark on macOS and Windows (rule 20). Not verifiable under Xvfb; see the addendum of `docs/features/briareu-theme/spec.md`.

## Later phases

Not scheduled in a version yet; each becomes a plan when its turn comes.

- [ ] Worktree browser (idea, 2026-11-08): a sidebar with the file tree of a worker's worktree and of the orchestration branch, not only the changed files, with read-only file preview. Viewing only, so it stays clear of the "Code editor or IDE" non-goal (`PRD.md`). Candidate for phase 3, next to the diff review (O8); add it to the PRD when it is planned.
- [ ] Gemini CLI adapter (phase 2b, decided 2026-11-08): verify its headless JSON output, record fixtures, map its events; split into a multi-provider plan if many providers make phase 2b too big.
- [ ] Local profiles (PRD O31): profile picker and creation, per-profile data directory and agent CLI configuration directories (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`); plan it after phase 2a.
- [ ] Codex adapter (phase 2b): install the Codex CLI, record fixtures, map `thread.*` / `turn.*` / `item.*` events, price tokens (Codex reports no USD cost).
- [ ] Research agent CLIs that run on local models with a headless JSON stream (Codex `--oss`, OpenCode, aider, Goose, Claude Code with a local base URL) before the phase 2b plan (`OPEN_QUESTIONS.md`, offline orchestration).
- [ ] Service and clients (phase 2.5): `briareu serve` locally and remotely, desktop app attaching to it, SSH relay, host switcher, then the TUI client and the web client; decide the wire protocol, the service lifecycle, web authentication and multi-client needs first (`OPEN_QUESTIONS.md`), then write the phase 2.5 plan.
- [ ] Example task per orchestration pattern in `examples/` (the leader pattern has `examples/leader-feature/` since phase 2a).
- [ ] Choose the license (the name, Briareu, was chosen on 2026-11-09).
- [ ] WebDriver end-to-end tests of the desktop app (`tauri-driver`, `test/e2e/`), once the screens settle.
- [ ] Interface languages (PRD O25): English, Brazilian Portuguese, Spanish and French; decide the approach first (`OPEN_QUESTIONS.md`).

## Done

- [x] Standalone sleep no longer stops the worker (2026-11-16, commit 6b90d63): Claude Code 2.1.325 rejects a standalone `sleep N` Bash call before any hook runs, and the guard observer stopped the worker as `guard_bypassed`. Now only a call blocked before execution, recognized by its exact `<tool_use_error>Blocked:...` envelope, is exempt; anything else unseen or refused still stops the worker (fail closed). Verified with real Claude Code 2.1.325 before (exit 143) and after (succeeded). Bug entry `docs/backlog/bugs/2026-11-16-standalone-sleep-stops-worker-as-guard-bypassed.md`.
- [x] Apply the work to my folder (2026-11-16): plan and spec `docs/features/apply-to-my-folder/` implemented. Accepted work reaches the user's folder only through Apply, as uncommitted changes, with Undo last apply; Briareu no longer merges into the user's branch; agents' remote git commands are refused by default and a bypass worker is confined to its worktree (the bypass bug is fixed); read-only code diffs in the apply preview, the worker panel and the final review; first commit of a plain folder on the user's explicit action. Headless checks with real Claude Code and the desktop checks passed by the user.
- [x] Phase 2a - Leader with Claude Code (2026-11-10): all 22 steps of `docs/features/phase-2a-leader/spec.md`, plan and spec implemented. Step 22: `examples/leader-feature/`, every Verification command, the headless and desktop scenarios with real Claude Code (haiku, about $0.08), two fixes found there (a leader could not repeat an accepted subtask the user had edited; a refused merge did not list the dirty paths), one older visual bug logged. Quality snapshot `docs/quality/2026-11-10-phase-2a-leader.md`.
- [x] CI runs only when code changes (2026-11-10): both workflows ignore Markdown files (`!**/*.md`), so docs-only changes, including the `CLAUDE.md` and README files inside code folders, run no CI.
- [x] Docs checked against the code (2026-11-10): the Portuguese PRD draft removed; `README.md`, `PRD.md` and `docs/concepts/architecture.md` brought up to phase 2a steps 1-19 (leader, MCP server, `briareu lead` and `resume`, 22 API methods, six Tauri commands).
- [x] Briareu brand and themes (2026-11-09): plan and spec `docs/features/briareu-theme/spec.md` implemented: the brand symbol, app icon and README logo; Instrument Sans and Bricolage Grotesque; the Briareu and Quiet themes in light and dark with a four-way token check; the appearance choice applied before the first paint; the Settings screen (`Ctrl+,`). Checked in the WebView over both themes, both modes and both sizes. Two older bugs found on the way are in `docs/backlog/bugs/`.
- [x] Rename to Briareu (2026-11-09): plan and spec `docs/features/briareu-rename/spec.md` implemented as one change: crates `briareu-*`, CLI `briareu`, `BRIAREU_*` variables, data folder `dev.briareu.desktop`, branches `briareu/*`, MCP server `briareu`, three MCP fixtures re-recorded with the new `scripts/mcp-probe.py`, docs renamed (closed records keep a codename note). Verified with every suite, a real `briareu lead` run with haiku, and the desktop app in the WebView in both modes at both sizes.
- [x] Phase 2a contract checks (2026-11-08): Claude Code 2.1.319 against a probe MCP server over HTTP: tool calls blocking up to 400 s (with MCP progress notifications, or a per-server `timeout`), ending a turn and resuming with `--resume`, multi-turn over stdin with mid-turn messages, session-cumulative costs on resume. Recorded in `docs/concepts/agent-cli-contracts.md`.
- [x] Phase 2 shaped (2026-11-08): split into 2a (leader with Claude Code) and 2b (Codex, local models, other CLIs as leader); phase 2a product decisions recorded (`OPEN_QUESTIONS.md`) and its plan written and approved; `PRD.md` updated (O26 to O29).
- [x] Idea validation: technical feasibility and market review (2026-11-07) - `docs/concepts/agent-cli-contracts.md`, `docs/concepts/market-landscape.md`.
- [x] Project scaffold (2026-11-07): Cargo workspace, Claude Code adapter tested on recorded streams, `briareu replay` CLI, React shell, Tauri shell, CI.
- [x] Phase 1 blockers resolved (2026-11-07): command allowlist per orchestration, `ts-rs` + `src/lib/bridge.ts`, `rusqlite` bundled with a single writer (`OPEN_QUESTIONS.md`, Resolved).
- [x] Phase 1, step 17 (2026-11-08): end-to-end check. The headless scenario and the manual desktop scenario pass with real Claude Code (haiku, about $0.015 in total), in both themes. Fixed on the way: workers outliving a SIGTERM, SIGINT or SIGHUP to the desktop app (now stopped like a confirmed quit), the agent's own error as the failure detail, an honest log-in hint, a worker cancelled or interrupted while queued showing a worktree it never had, card height jumping as counts grow, five board columns fitting a 1440px window. Docs: architecture (built parts, `LogEntry`), README (usage, worktree cleanup, limitations), plan and spec marked implemented. Phase 1 is complete.
- [x] Phase 1, steps 15 and 16 (2026-11-07): orchestration view and board (header with goal, base commit, totals with estimate and partial markers, read-only allowlist, bypass and missing-repository notices; five columns; cards with every rule 12 field, ticking elapsed time from one shared clock) and the worker panel (docked from 1360px, overlay below; failure and hints, worktree and branch with copy, denials, Cancel with confirmation; Events, Raw and Changed files tabs over virtualized lists with tail following, "Jump to latest" and "Show full"); store additions (raw-line paging, full entry and raw line, clock, board selectors); 265 frontend tests; checked in the real WebView in light and dark, at 1440x900 and 960x600. Details in the spec's addendum.
- [x] Phase 1, steps 13 and 14 (2026-11-07): app shell with the orchestrations sidebar (states, cost markers, repository-missing badge), connection banner, and the new orchestration screen (repository preflight, subtasks with keyboard reordering, allowlist, bypass opt-in, dirty-tree dialog, field errors from client and core); 124 frontend tests; checked in the real app in both themes, creating orchestrations from the UI.
- [x] Phase 1, step 12 (2026-11-07): frontend data layer: `Transport` (with `tauriTransport` in the only module that imports Tauri, enforced by ESLint), the app store fed by snapshots and the catch-up stream (newer rows win in any order, per-frame batching, reconnect with backoff), client-side validation and formatting, a fake transport for tests; checked against the real app.
- [x] Design system (2026-11-07): `DESIGN_SYSTEM.md` filled and mirrored in `src/styles/tokens.css` (semantic colors, seven worker states with glyph plus label, type, spacing, layout, motion, component conventions), WCAG AA contrast measured in both themes by `npm run check:tokens`, Inter and JetBrains Mono bundled locally (about 89 kB); checked in the real WebView.
- [x] Phase 1, step 11 (2026-11-07): Tauri transport (`api_call`, `api_subscribe` over a Channel, `api_unsubscribe`, `pick_directory` from Rust), per-command capabilities, data dir shared with the CLI, logs with daily rotation, quit confirmation when workers run, a clear dialog when the data dir is in use; checked in the real app under Xvfb.
- [x] Phase 1, step 10 (2026-11-07): real Claude Code run of the spec's headless scenario passed; price table filled from the official page and checked against real costs; not-logged-in output recorded and the log-in hint fixed with error categories; CLI terminal output escapes control characters; a step 8 test race fixed.
- [x] Phase 1, step 9 (2026-11-07): headless CLI `briareu run`, `list`, `show`, `log` over the public API (human and `--json` output, Ctrl-C to interrupted with exit 130, distinct exit codes, short ids for `show`, data dir resolution); restart after a SIGKILL of `run` recovers and removes the orphan agent; review fix: totals flag tokens and cost estimates separately. 386 tests stable, no leaked processes.
- [x] Phase 1, step 8 (2026-11-07): public `briareu_core::api` (`Briareu` handle, typed `ApiRequest`/`ApiResponse` over 10 methods, `ApiError` with field errors, snapshots with cursors, subscription with catch-up, lag recovery and summaries recomputed when only workers change, 16 KiB cuts in pages and streams); 62 generated binding files in `src/bindings/`; 352 tests stable over repeated runs, frontend typecheck green.
- [x] Phase 1, step 7 (2026-11-07): `src/orchestrator/` (validation, create with base commit and dirty check, ordered dispatch under the concurrency limit, cancel with an in-memory claim against the dispatch race, repository watcher, restart recovery with Linux-verified orphan cleanup, shutdown); 265 tests stable over repeated runs with no leaked processes. Notes in the spec's addendum.
- [x] Phase 1, step 6 (2026-11-07): `runner.rs` (worktree under the repository lock with pre-checks, spawn in a process group, brief on stdin from its own task, capped line reading, stop with SIGTERM then SIGKILL, group always killed at the end, changed files from git, exit classification), `live.rs` (live usage, cost, last step, denials), `pricing.rs` (empty table until step 10) and `classify_exit`; 221 tests stable over repeated runs with no leaked processes. Windows paths designed but not built or tested.
- [x] Phase 1, step 5 (2026-11-07): `git.rs` (repository checks, dirty state, worktrees, changed files vs the base commit, inherited `GIT_DIR`-style variables scrubbed) and `slug.rs` (slugs, branch and worktree names); tested on real temporary repositories. Notes in the spec's addendum, including the branch `git worktree add` leaves behind on a non-empty path.
- [x] Phase 1, step 4 (2026-11-07): store in `crates/briareu-core/src/store/` (schema 0001, single writer thread with ~16 ms batches, per-data-dir lock, refusal of newer schemas, online backup before migrating, broadcast after commit, restart recovery in the database) plus the domain types it persists (`id`, `state`, `log`); 26 store tests, stable over repeated runs. Implementation notes in the spec's addendum.
- [x] Phase 1, step 3 (2026-11-07): `crates/briareu-fake-agent` (every scenario option tested through the real binary) and `crates/briareu-core/tests/support/` (`fake_agent()`, `claude_fixture()`, `temp_repo()`); the adapter drives the fake agent end to end; the helper works from an empty target dir; `core.yml` lints and tests the new crate.
- [x] Phase 1, step 2 (2026-11-07): ts-rs exports the core's bridge types to `src/bindings/` (`.cargo/config.toml`: export dir, `u64` as `number`); `core.yml` fails when the committed bindings are stale, missing or left over (all three cases checked in a scratch copy of the repo).
- [x] Phase 1, step 1 (2026-11-07): `LaunchRequest.allowed_commands` rendered as `--allowedTools=Bash(<prefix> *)`, `AgentEvent::PermissionDenied`, `RunResult.permission_denials`; tested on the recorded fixtures and checked end to end with real Claude Code.
- [x] Phase 1 spec written and approved (2026-11-07) - `docs/features/phase-1-workers/spec.md`; its unverified points (multi-rule allowlist, `TS_RS_LARGE_INT`, crate versions) checked the same day, and its product questions decided (`OPEN_QUESTIONS.md`).
- [x] Interfaces decided (2026-11-07): desktop, TUI and web as clients of one core service that always runs as a service, in phase 2.5 (TUI first).
- [x] Remote mode decided (2026-11-07): daemon on the server reached over SSH, phase 2.5; phase 1 lays the transport-independent API (PRD O17, O18).
- [x] Desktop window opens on Linux (2026-11-07): Tauri system libraries installed, `npm run tauri dev` over SSH with X11 forwarding; clear error instead of a GTK panic when there is no display.
