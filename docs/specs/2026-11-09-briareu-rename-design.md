# Rename to Briareu: technical design

- **Date:** 2026-11-09
- **Status:** Implemented (2026-11-09)
- **Related plan:** [`docs/plans/2026-11-09-briareu-rename-plan.md`](../plans/2026-11-09-briareu-rename-plan.md)

## Summary

Every place the product name appears as text or as an identifier changes from Orquestra to Briareu, in one change, with no behavior change. Measured on 2026-11-09: 1269 case-insensitive matches in 204 tracked files.

| Layer | Path after the change | Change |
| --- | --- | --- |
| Core | `crates/briareu-core/` (was `crates/orquestra-core/`) | Crate `briareu-core` / `briareu_core`; API handle `Orquestra` becomes `Briareu`; MCP server `briareu`; branch prefix `briareu/`; leader notice header `[briareu <kind> #<n>]`; database `briareu.sqlite3` and lock `briareu.lock`; writer thread `briareu-writer`; fallback git identity `Briareu <briareu@localhost>`; commit messages `Briareu: ...`; prompt wording; `BRIAREU_GIT_PROBE`. Three MCP fixtures re-recorded. |
| Headless CLI | `crates/briareu-cli/` | Package `briareu-cli`, binary `briareu`; `BRIAREU_DATA_DIR`; default folder `dev.briareu.desktop`; every `orquestra:` message prefix and every hint that names the command. |
| Fake agent | `crates/briareu-fake-agent/` | Package and binary `briareu-fake-agent`; its MCP `clientInfo`, user agent and commit identity. |
| Desktop shell | `src-tauri/` (folder unchanged) | Package `briareu-desktop`, lib `briareu_desktop`; `productName`, window title and identifier `dev.briareu.desktop` in `tauri.conf.json`; dialog copy; `BRIAREU_LOG`, log files `briareu.<date>.log`, default filter `briareu_core=debug`. |
| Frontend | `src/` | npm package `briareu`; `index.html` title; sidebar brand "Briareu" with a "B" mark; copy that names the product; the MCP tool prefix constant; tests and test fixtures. |
| CI | `.github/workflows/` | `-p` flags and comments. Path filters already use `crates/**` and need no change. |
| Docs | root docs, every `CLAUDE.md`, `docs/` | Living docs renamed; closed dated records get the codename note (plan rule 12). |
| Generated | `Cargo.lock`, `package-lock.json`, `src/bindings/`, `crates/briareu-core/tests/snapshots/prompts/` | Regenerated with their tools. |

## Background

This spec implements the approved plan: business rules 1 to 14 and its edge cases. Decisions it builds on:

- `OPEN_QUESTIONS.md`, Resolved, "Final name" (2026-11-09): Briareu, bundle identifier `dev.briareu.desktop`, no data migration, two deliveries (this rename, then `docs/plans/2026-11-09-briareu-theme-plan.md`).
- Root `CLAUDE.md`: adapters are tested against real recorded output, never hand-written JSON; generated files are regenerated with their tools.
- `crates/orquestra-core/CLAUDE.md`: "never edit a shipped migration" (see Design, section 4, for why the migration comments still change).

What the code forces:

- **Rule 4 names one variable that is not an environment variable.** `ORQUESTRA_TOOL` is a constant in `src/components/activity/activityModel.ts` (`/^mcp__orquestra__/`), not something the app reads from the environment. The app and its tests read three variables: `ORQUESTRA_DATA_DIR` (CLI and desktop), `ORQUESTRA_LOG` (desktop) and `ORQUESTRA_GIT_PROBE` (one opt-in core test). All three become `BRIAREU_*`; the constant becomes `BRIAREU_TOOL` as an identifier. No other variable exists, so no fallback reads an old name.
- **The data folder comes from two places.** The desktop app takes Tauri's `app_local_data_dir()`, which is derived from `identifier` in `tauri.conf.json`. The CLI builds the same path itself from `APP_FOLDER` in `crates/orquestra-cli/src/data_dir.rs`. Both change together or a headless run stops showing in the app.
- **Four fixtures contain the name; three of them must be re-recorded.** `leader_multi_turn.jsonl`, `leader_resumed_stream.jsonl` and `worker_ask_progress.jsonl` carry `mcp__orquestra__*` tool names in `init` lines, `tool_use` blocks and `tool_progress` lines. They were recorded on 2026-11-08 with a throwaway stdlib probe MCP server named `orquestra` (phase 2a spec, step 1 addendum); the probe is not in the repository. `bash_tool.jsonl` contains the text `hello orquestra`, a file the agent wrote, not the product name: it stays as recorded (Design, section 6).
- **Tests assert exact recorded totals.** `tests/claude_code_adapter.rs` checks token counts and costs of the leader fixtures (`output: 801`, `cost_usd: 0.001661`, `0.00199904`, ...). A new recording has new numbers, so those expected values are updated to the new recording. The properties they prove must still hold; a property that no longer holds is a contract change (plan, edge cases).
- **Prompts are snapshot-tested.** `tests/snapshots/prompts/*.txt` hold the exact leader brief, worker footer and notices. They are rewritten with `UPDATE_SNAPSHOTS=1 cargo test -p briareu-core prompts`, and the diff must contain only the name.
- **Claude Code 2.1.319 is installed**, the version the fixtures were recorded with, so the re-recording can keep the same version.

## Design

### 1. Replacement rules

One mapping, applied by case:

| Old | New | Where |
| --- | --- | --- |
| `Orquestra` | `Briareu` | Prose, UI copy, CLI and dialog messages, doc comments, the API handle type, test names |
| `orquestra` | `briareu` | Crate and package names, the binary, the branch prefix, the MCP server and tool prefix, the bundle identifier, file names, the notice header, log prefixes, identifiers (`orquestra_core`, `env.orquestra(...)`, `self.orquestra`, the `orquestra: true` test helper field) |
| `ORQUESTRA_` | `BRIAREU_` | Environment variables and the frontend constant |

There are no other spellings in the code. Abbreviations such as `orq/w/a` (test branch names) and `/tmp/orq-demo` (a doc example) are not the product name and stay.

### 2. Rust workspace

**Folders and manifests.** `crates/orquestra-core`, `crates/orquestra-cli` and `crates/orquestra-fake-agent` move to `crates/briareu-*` with their history (`git mv`). In `Cargo.toml` (workspace): `members`, `default-members`, the comment about `-p briareu-desktop`, and the workspace dependency `briareu-core = { path = "crates/briareu-core" }`. In each crate manifest: `name`, `description` ("Headless Briareu: ..."), `[[bin]] name = "briareu"` for the CLI, `briareu-core.workspace = true`. In `src-tauri/Cargo.toml`: `name = "briareu-desktop"`, `[lib] name = "briareu_desktop"`, description, dependency.

**Paths between crates.** `#[path = "../../briareu-core/tests/support/mod.rs"]` in the CLI and fake agent tests, `CARGO_BIN_EXE_briareu`, the fake agent's binary name in `tests/support/fake_agent.rs`.

**Core identifiers and strings** (`crates/briareu-core/src/`):

| File | Change |
| --- | --- |
| `api/mod.rs`, `api/dispatch.rs`, every user of the handle | `pub struct Orquestra` becomes `pub struct Briareu`; doc links `[`Briareu::open`]` and so on |
| `mcp/mod.rs` | `SERVER_NAME = "briareu"`; module docs `mcp__briareu__<tool>` |
| `adapter/claude_code.rs` | `--allowedTools=mcp__briareu` comes from `SERVER_NAME` where it is built; test expectations and the inline MCP config JSON in tests |
| `slug.rs` | `briareu/<goal slug>-<short id>` and `briareu/<short id>/<slug>[.<n>]`, docs and tests |
| `orchestrator/leader/prompts.rs` | Brief, worker footer and notices say Briareu; the header becomes `[briareu <kind> #<seq>]`, including the quoting rule that neutralizes a forged header line (`> [briareu ...]`) |
| `git.rs` | `FALLBACK_NAME = "Briareu"`, `FALLBACK_EMAIL = "briareu@localhost"`; `BRIAREU_GIT_PROBE`; test branch names |
| `runner.rs` | `LEFTOVER_COMMIT_MESSAGE = "Briareu: commit the files the agent left uncommitted"` |
| `orchestrator/leader/{accept,review,dispatch,tools,mod}.rs`, `state.rs`, `store/mod.rs`, `api/error.rs` | Commit messages (`Briareu: accept ...`, `Briareu: <goal> (<short id>)`), errors and recorded messages ("changed outside Briareu", "another Briareu instance is using this data directory", "update Briareu") |
| `store/mod.rs` | `DB_FILE = "briareu.sqlite3"`, `LOCK_FILE = "briareu.lock"`; the pre-migration backup follows (`briareu.sqlite3.bak-v<n>`) |
| `store/writer.rs` | Thread name `briareu-writer` |
| Doc comments everywhere | Briareu |

**CLI** (`crates/briareu-cli/src/`): `#[command(name = "briareu")]`, `data_dir.rs` (`ENV_VAR = "BRIAREU_DATA_DIR"`, `APP_FOLDER = "dev.briareu.desktop"`), every `eprintln!("orquestra: ...")` prefix, every hint naming a command (`briareu show`, `briareu list`, `briareu resume <id>`), the help text in `leader/input.rs`, module docs.

**Fake agent:** `clientInfo.name` and the user agent `briareu-fake-agent`, commit identity `user.name=briareu-fake-agent`, its error prefix, module docs.

### 3. Desktop shell (`src-tauri/`)

- `tauri.conf.json`: `"productName": "Briareu"`, `"identifier": "dev.briareu.desktop"`, window `"title": "Briareu"`. The CSP and everything else stay.
- `src/data_dir.rs`: `ENV_VAR = "BRIAREU_DATA_DIR"`, doc and test paths `/local/dev.briareu.desktop`.
- `src/logging.rs`: `ENV_VAR = "BRIAREU_LOG"`, `filename_prefix("briareu")`, default filter `briareu_core=debug`.
- `src/messages.rs`, `src/lib.rs`, `src/main.rs`: dialog titles and bodies ("Briareu cannot start", "Quit Briareu?", "Another Briareu, the desktop app or the briareu command line, ..."), the `briareu:` stderr prefix, `briareu_desktop::run()`, `briareu_core` imports.
- `capabilities/default.json` has no name in it. `permissions/autogenerated/` and `gen/` are rewritten by the build.

### 4. Migrations

`store/migrations/0001_initial.sql` and `0002_leader.sql` mention the name only in SQL comments (`-- orquestra/<short id>/<slug>`, `-- restore orquestra.sqlite3.bak-v1 ...`, `-- everything Orquestra tells the leader`). The comments are updated and no statement changes. This is not the edit the "never edit a shipped migration" rule forbids: nothing has shipped (there is no release), `rusqlite_migration` tracks only `PRAGMA user_version` (no checksum), and the comments would otherwise name a backup file that no longer exists. The store tests that apply every migration prove the SQL is unchanged in effect.

### 5. Frontend (`src/`, root web files)

- `package.json` `"name": "briareu"`; `package-lock.json` regenerated with `npm install --package-lock-only` (only its two `name` fields change).
- `index.html` `<title>Briareu</title>`.
- `pages/AppShell.tsx`: sidebar `aria-label="Briareu"`, the mark shows `B` (rule 13), the brand text "Briareu". Nothing else in the layout changes; the symbol comes with the theme plan.
- Copy: `components/new-orchestration/{LeaderField.tsx,messages.ts}` ("cannot use Briareu's tools").
- `components/activity/activityModel.ts`: `const BRIAREU_TOOL = /^mcp__briareu__/`, its doc comments.
- Tests and helpers: `App.test.tsx`, `pages/*.test.tsx`, `components/**/*.test.tsx`, `lib/appStore.leader.test.ts`, `test/fixtures.ts` (branch names, `mcp__briareu__`, the `briareu?: boolean` step field), `test/planReview.tsx`.
- Comments naming crate paths: `lib/format.ts`, `lib/validation.ts`.
- `src/bindings/` regenerated (three doc comments change).

### 6. Fixtures

The three MCP fixtures are re-recorded, following `docs/concepts/agent-cli-contracts.md`, "Recording fixtures", and the phase 2a step 1 procedure, with Claude Code 2.1.319 and haiku:

1. A stdlib Python probe MCP server (Streamable HTTP on 127.0.0.1, bearer token header) named **`briareu`**, offering `get_status`, `propose_plan` and `ask_leader` to every caller. `ask_leader` blocks about 70 s, sending `notifications/progress` every 15 s.
2. `leader_multi_turn.jsonl`: leader flags (`--tools=Read,Glob,Grep --permission-mode=acceptEdits --input-format=stream-json --allowedTools=mcp__briareu --strict-mcp-config --mcp-config=<file>`), a turn that reads files, calls `get_status` then `propose_plan`, then a second turn after a `[briareu plan_approved #1]` message.
3. `leader_resumed_stream.jsonl`: the same session with `--resume=<id>` and stream-json input, one turn calling `get_status`.
4. `worker_ask_progress.jsonl`: worker flags plus the MCP server; `ask_leader` blocks with progress (two `tool_progress` lines), then edits.
5. Sanitized like the originals: paths to `/work/repo`, home to `/home/user`, `rate_limit_info` reset, `credential_expires_at` dropped, long lists trimmed; then grep for the username, email and temp path prefixes.

The tests keep what they prove and take the new numbers: in `tests/claude_code_adapter.rs`, `mcp__briareu__*` names, and the expected `TokenUsage` and `cost_usd` values read from the new `result` lines. Each property must still hold on the new recording: two `init` and two `result` lines in one session; `modelUsage` cumulative across turns while `result.usage` covers the turn; the resumed run continues the session totals; exactly two `tool_progress` lines that parse to nothing; no edit tool in the leader's `init`. `tests/fake_agent_templates.rs` must still pass unchanged apart from names: it checks that the fake agent's lines use only keys present in the recordings.

`bash_tool.jsonl` is not re-recorded: `hello orquestra` is content the agent wrote in a throwaway repository, and the rule for fixtures (rule 9) covers the MCP server name only. Its two assertions in `tests/claude_code_adapter.rs` stay. In `tests/fake_agent_adapter.rs` the same text is a scenario the test writes itself, so it becomes `hello briareu`.

`docs/concepts/agent-cli-contracts.md` records the re-recording: date, version, the probe named `briareu`, and any difference found.

### 7. Docs

Living docs are renamed with the mapping of section 1: `README.md`, `PRD.md`, `CONSTRAINTS.md`, `DEPLOY.md`, `DESIGN_SYSTEM.md`, `TASKS.md`, `OPEN_QUESTIONS.md`, the root `CLAUDE.md`, `src/CLAUDE.md` (including `./target/debug/briareu-desktop`), `crates/briareu-core/CLAUDE.md`, `docs/concepts/` (including the prototype in `ui-mockups/`: brand text, titles, and the `localStorage` keys in `assets/proto.js`), the phase 2a plan and spec (Approved), the context providers plan (Draft), the open bugs in `docs/backlog/bugs/`.

Kept as written:

| Where | Why |
| --- | --- |
| `PRD.md`, the line naming the Portuguese draft file ("orquestração") | A Portuguese word in a file name (plan, out of scope) |
| The Portuguese PRD draft at the root (`PRD*Visualizador*.md`) | Out of scope |
| `OPEN_QUESTIONS.md`, Resolved, "Final name": "Orquestra" was a codename | The codename note |
| `docs/plans/2026-11-09-briareu-rename-plan.md` and this spec | They describe the rename |
| `docs/plans/2026-11-07-phase-1-workers-plan.md`, `docs/specs/2026-11-07-phase-1-workers-design.md`, `docs/quality/2026-11-08-phase-1-workers.md`, `docs/backlog/bugs/2026-11-09-mcp-session-idle-timeout.md` (Fixed) | Closed dated records (rule 12). Each gets one line under its title: "Written when the product was called Orquestra (codename); read it as Briareu." |
| `docs/backlog/bugs/README.md`, the index row of the fixed MCP bug | It repeats that closed entry's title |

`README.md` gains, under the install notes, the cleanup for a machine with codename data (plan, edge cases): delete the old `dev.orquestra.desktop` data folder, run `git worktree prune` and delete the `orquestra/*` branches in each repository. It also lists the renamed variables. This note is one more kept occurrence, by design.

### 8. CI

`.github/workflows/core.yml`: the header comment and the `-p briareu-core -p briareu-cli -p briareu-fake-agent` flags of clippy, test and `export_bindings`. `.github/workflows/desktop.yml`: `-p briareu-desktop` for fmt and clippy. Path filters use `crates/**`, `src-tauri/**` and `src/**`, so they keep matching. Pinned action SHAs are not touched.

### 9. The name check

A repository-wide search, run before the change (inventory) and after it (proof of rule 2 and rule 4):

```
# 1. Everything but the kept records: prints nothing after the change.
git grep --untracked -n -i orquestra -- . ':!PRD*Visualizador*' ':!README.md' \
  ':!docs/plans/2026-11-07-phase-1-workers-plan.md' ':!docs/specs/2026-11-07-phase-1-workers-design.md' \
  ':!docs/quality/2026-11-08-phase-1-workers.md' ':!docs/backlog/bugs/2026-11-09-mcp-session-idle-timeout.md' \
  ':!docs/plans/2026-11-09-briareu-rename-plan.md' ':!docs/specs/2026-11-09-briareu-rename-design.md' \
  ':!crates/briareu-core/tests/fixtures/claude_code/bash_tool.jsonl' \
  | grep -v -e 'PRD.md:.*orquestração' -e 'OPEN_QUESTIONS.md:.*"Orquestra" was a codename' \
            -e 'claude_code_adapter.rs:.*hello orquestra' -e "bugs/README.md:.*call Orquestra's tools"

# 2. The README: shows only the lines of the codename cleanup note.
git grep -n -i orquestra -- README.md
```

Each allowed line is matched together with its file, so the same text anywhere else still fails the check.

## Alternatives considered

- **Keep internal identifiers (`orquestra_core`, `mcp__orquestra__`) and rename only what the user sees.** Smaller diff, but the MCP tool names, branch names and the CLI command are user-visible, and a codebase with two names misleads every reader. Rejected by plan rules 1, 8 and 10.
- **Edit the three fixtures by hand** (`sed s/mcp__orquestra__/mcp__briareu__/`). Cheap and deterministic, but the root `CLAUDE.md` forbids fixtures that claim to be real output without being it, and plan rule 9 requires re-recording.
- **A data migration from `dev.orquestra.desktop`.** No release exists; the plan decided against it (rule 6).
- **An `orquestra` alias for the CLI or a fallback to `ORQUESTRA_*`.** Keeps old scripts working, but there are no users yet, and the alias would live forever. Rejected by rules 3 and 4.
- **A permanent CI check for the old name.** It would need a permanent allowlist for the records rule 12 keeps, for a one-time change. The check runs once in Verification instead.
- **Several smaller changes (core first, then UI).** Each intermediate state would have mismatched names across the bridge (the frontend matching `mcp__orquestra__` while the core sends `mcp__briareu__`). One change, as the plan says.

## Trade-offs

- The re-recorded fixtures change exact token and cost numbers in three tests. The tests still prove the same contract facts, but a reviewer must read those value changes as "new recording", not as "behavior change".
- Migration comments change in shipped-looking files. Justified in section 4; after the first release the convention applies without exception.
- Development data under the codename folder is abandoned (plan rule 6). Cleanup is documented, not automated.
- The git history of moved crates is kept by `git mv`, but `git log` on a moved file needs `--follow`.
- The WebView keeps its own storage under the bundle identifier too, so any WebView state of the codename build is left behind like the data folder. None is used today, and the theme plan's remembered appearance starts clean.

## Testing

No new behavior, so no new test cases. Every existing test runs with names updated, and these existing tests are the proof of the rules:

| Rule | Proved by |
| --- | --- |
| 1, 2 | The name check (section 9); `App.test.tsx` and `pages/HomePage.test.tsx` (sidebar landmark and brand button named "Briareu") |
| 3 | `crates/briareu-cli/tests/` run the binary through `CARGO_BIN_EXE_briareu`; `briareu --help` in Verification |
| 4 | The name check finds no `ORQUESTRA_`; `data_dir.rs` tests in the CLI and in `src-tauri/`; `src-tauri/src/logging.rs` tests |
| 5 | `data_dir.rs` tests (`dev.briareu.desktop`); the desktop check in Verification creates the folder |
| 6 | Nothing reads the old folder: the name check finds no `dev.orquestra.desktop` outside the README note |
| 7 | `slug.rs` tests, `orchestrator/tests.rs` (worker branches), `orchestrator/leader/tests.rs` (orchestration branch), `git.rs` tests |
| 8 | `mcp/tests.rs` (`serverInfo.name`, tool prefix, attachment server name), `adapter/claude_code.rs` launch tests (`--allowedTools=mcp__briareu`), prompt snapshots |
| 9 | Re-recorded fixtures; `tests/claude_code_adapter.rs`; `tests/fake_agent_templates.rs` |
| 10 | The build itself; `cargo test -p briareu-core` |
| 11 | Bindings check and `--locked` in Verification |
| 12 | The name check's exclusions are exactly the records of section 7 |
| 13 | `pages/HomePage.test.tsx`, plus the WebView check |
| 14 | The whole suite green; the prompt snapshot diff contains only the name |

## Implementation order

The steps land together as one change (plan: "One change, invisible except for names"), at a phase 2a step boundary.

1. **Inventory.** Stack: docs. Run the name check of section 9 without the exclusions and keep the output as the baseline. Done when: the baseline lists every file with the name (204 tracked files on 2026-11-09), and each one is covered by sections 2 to 8.
2. **Re-record the MCP fixtures.** Stack: backend-rust. Files: `crates/orquestra-core/tests/fixtures/claude_code/{leader_multi_turn,leader_resumed_stream,worker_ask_progress}.jsonl`, `docs/concepts/agent-cli-contracts.md`. Depends on: none. Done when: the three recordings are sanitized, use the server `briareu`, and the properties listed in section 6 hold (checked by reading the files; the tests follow in step 3).
3. **Rust workspace rename.** Stack: backend-rust. Files: `Cargo.toml`, `crates/` (moved to `crates/briareu-*`), `Cargo.lock` (regenerated), prompt snapshots (regenerated), `src/bindings/` (regenerated). Depends on: 2. Done when: `cargo fmt --all --check`, clippy on the three crates and `cargo test --locked` pass; the snapshot diff shows only the name; the bindings check is clean.
4. **Frontend.** Stack: frontend-react. Files: `package.json`, `package-lock.json` (regenerated), `index.html`, `src/` per section 5. Depends on: 3 (bindings). Done when: `npm run lint && npm run typecheck && npm test && npm run build` pass.
5. **Desktop shell.** Stack: backend-rust. Files: `src-tauri/` per section 3. Depends on: 3, 4 (a built frontend for clippy). Done when: `cargo clippy -p briareu-desktop --all-targets --locked -- -D warnings` passes.
6. **CI.** Stack: backend-rust. Files: `.github/workflows/{core,desktop}.yml`. Depends on: 3, 5. Done when: every `-p` flag names an existing package (`cargo metadata` lists them) and the path filters match the new folders.
7. **Docs.** Stack: docs. Files: section 7. Depends on: 3 to 6. Done when: the name check prints nothing.
8. **Real check.** Stack: backend-rust. Depends on: all. Done when: Verification passes, including the desktop app in the WebView and one real orchestration with a leader.

## Verification

Commands (all green):

```
cargo fmt --all --check
cargo clippy -p briareu-core -p briareu-cli -p briareu-fake-agent --all-targets --locked -- -D warnings
cargo test --locked
rm -rf src/bindings && cargo test -p briareu-core export_bindings --locked \
  && git diff --exit-code -- src/bindings
npm run lint && npm run typecheck && npm test && npm run build
cargo clippy -p briareu-desktop --all-targets --locked -- -D warnings
pgrep -fc 'briareu-fake-agent|claude --print' || true   # 0 after the suites
```

Then the name check of section 9 prints nothing.

Headless, with real Claude Code (haiku, a few cents):

1. `briareu --help` shows `briareu` and the renamed variables; `orquestra` is not on `PATH` from this build.
2. In a throwaway repository, `briareu lead lead.json --data-dir /tmp/briareu-data` with a small goal: the orchestration branch is `briareu/<goal slug>-<short id>`, worker branches are `briareu/<short id>/<slug>`, `briareu log` of the leader shows `mcp__briareu__propose_plan` and the other tool calls, and a notice reaches the leader as `[briareu plan_approved #1]`. Approve the plan and the result; the merge commit message starts with `Briareu:`.
3. Without `--data-dir` and with no `BRIAREU_DATA_DIR`, `briareu list` uses `<local data dir>/dev.briareu.desktop` and creates `briareu.sqlite3` there; with `ORQUESTRA_DATA_DIR` set, it is ignored.

Desktop, in the real WebView (Xvfb, as in `src/CLAUDE.md`, `./target/debug/briareu-desktop`), light and dark, 1440x900 and 960x600:

1. The window title is "Briareu"; the sidebar shows the "B" mark and "Briareu", with the same size and alignment as the "O" mark before (compare with a screenshot taken before the change).
2. The run from the headless check above shows up in the app when both use the default folder.
3. The quit dialog with a worker running says "Quit Briareu?".

## Open questions

**Decided at approval (2026-11-09):** question 1, keep the probe as `scripts/mcp-probe.py`.

1. **Keep the probe MCP server in the repository?** The step 1 probe was thrown away and has to be written again for step 2 of this spec. Recommendation: keep it this time, as `scripts/mcp-probe.py` (stdlib only, documented in `docs/concepts/agent-cli-contracts.md`, "Recording fixtures"), so the next contract re-check, for example on a new Claude Code version, does not rewrite it. Alternative: keep it out of the repository, as in step 1.

## Addendum 2026-11-09: implementation of steps 1 to 8

- **All steps done.** Checks green: `cargo fmt --all --check`, clippy on the three core crates, `cargo test --locked` (every suite), the bindings check, `npm run lint`, `npm run typecheck`, `npm test` (599 tests), `npm run build`, `cargo fmt -p briareu-desktop --check`, `cargo clippy -p briareu-desktop --all-targets --locked -- -D warnings`, `cargo test -p briareu-desktop` (22 tests), and the name check of section 9 (nothing outside the kept records; the README shows only the cleanup note).
- **Desktop checks (step 8).** Run after the Tauri development packages and Xvfb were installed on this machine. In the real WebView under Xvfb, light and dark, 1440x900 and 960x600, with the headless run's data: the window title is "Briareu", the sidebar shows the "B" mark and "Briareu", and Home lists the merged orchestration. Compared with a build of the previous commit, the mark has the same size and position. The New button next to the brand is about 3px wider than before and its label is sharper: the longer "Orquestra" used to shrink the button by a fraction of a pixel, which blurred its text. With no `BRIAREU_DATA_DIR` the app opened `~/.local/share/dev.briareu.desktop` (the folder the CLI uses) and wrote `logs/briareu.<date>.log` there. The visual check found one miss: the mapping of section 1 does not touch the single letter of the mark, so `src/pages/AppShell.tsx` still showed "O"; fixed to "B" (rule 13). Light mode on a desktop that prefers dark needs the GTK and portal preference hidden from the app: an empty `XDG_CONFIG_HOME`, `GSETTINGS_BACKEND=memory` and a private session bus (`dbus-run-session`); `GTK_THEME=Adwaita` alone is not enough.
- **Fixtures (step 2).** Re-recorded with `scripts/mcp-probe.py` (decided at approval), Claude Code 2.1.319 and haiku, for about $0.005. Every property of section 6 held; the tests took the new totals (`TokenUsage` 10/670/29410/8042 after the first turn, 719 output tokens and $0.00237042 after the second, 16/951/53964/8474 and $0.0027115399999999997 after the resume). Findings recorded in `docs/concepts/agent-cli-contracts.md`.
- **Generated files.** `Cargo.lock` was rewritten by `cargo metadata`: compared with the old file after mapping the name, it is identical (no version moved). `package-lock.json` by `npm install --package-lock-only`: only its two `name` fields changed. The 25 prompt snapshots by `UPDATE_SNAPSHOTS=1`: each equals the old one with only the name mapped. `src/bindings/`: three doc comments.
- **Real headless check.** `briareu lead` in a throwaway Node repository with haiku as leader and worker ($0.0098): orchestration branch `briareu/add-a-subtract-function-to-calc-js-expor-bb3a73d4`, worker branch `briareu/bb3a73d4/add-subtract-to-calc-js-and-test-it`; the leader's log shows only `mcp__briareu__*` tools (`get_status`, `propose_plan`, `read_result`, `accept_result`, `run_checks`, `submit_summary`) and the notices `[briareu plan_approved #1]`, `[briareu worker_succeeded #2]`, `[briareu all_accepted #3]`, `[briareu check_finished #4]`; commits `Briareu: commit the files the agent left uncommitted`, `Briareu: accept s1 ...`, and the merge into `main` `Briareu: <goal> (bb3a73d4)`; no "orquestra" in the run's output, `show` or `log`. `briareu list` with no `--data-dir` and `ORQUESTRA_DATA_DIR` set created `briareu.sqlite3` and `briareu.lock` in `~/.local/share/dev.briareu.desktop` and left the folder named by the old variable empty.
- **Deviations.** The crate folders were moved with `mv`, not `git mv`; git records them as renames when the change is staged (`git add -A`), so the history is the same. Rule 4's `BRIAREU_TOOL` is the renamed frontend constant (Background). Beyond the mapping: aligned text that the shorter name shifted was padded again (the README layout and cleanup blocks, the diagrams in `docs/concepts/architecture.md` and `docs/concepts/context-providers.md`, the box of the phase 2a spec, two section comments in `crates/briareu-cli/tests/lead.rs` and `src/lib/validation.ts`); the prototype's sidebar marks show "B" like the app (rule 13); `PRD.md` no longer calls the name a codename, and the "codename" bullet left `CONSTRAINTS.md`, "Explicitly not a constraint", because the name is now final.

