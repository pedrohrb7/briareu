<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="src/assets/brand/briareu-assinatura-negativo.svg">
    <img alt="Briareu" src="src/assets/brand/briareu-assinatura.svg" height="48">
  </picture>
</h1>

Local-first desktop app for observable multi-agent coding: a leader agent splits a task, worker agents (Claude Code, Codex, other CLIs) run the parts in parallel in isolated git worktrees, and the UI shows who is doing what, what it costs and what changed, live and replayable from one event log.

**Status:** pre-alpha. Phase 1 is built: you write the subtasks of a goal by hand, Briareu runs each one as a Claude Code worker in its own git worktree (up to 8 at once), and the desktop app shows every worker live on a board, with its events, raw output, tokens, cost, denied commands and changed files. The same runs work headless with the `briareu` CLI. The automatic leader comes in phase 2a (plan: `docs/plans/2026-11-08-phase-2a-leader-plan.md`). Plan: `docs/plans/2026-11-07-phase-1-workers-plan.md`; product context: `PRD.md`.

## Stack

Tauri 2 desktop shell, Rust core (`crates/briareu-core`, no Tauri dependency), React 19 + TypeScript + Vite frontend.

## Prerequisites

- Rust stable (`rustup`; `rust-toolchain.toml` selects the channel and components).
- Node 24 (`.nvmrc`) and npm.
- [Claude Code](https://code.claude.com) on `PATH`, logged in (run `claude` once). Briareu never stores credentials.
- Tauri system libraries, only for the desktop app (the core and CLI build without them):
  - Void Linux:
    ```
    sudo xbps-install -S base-devel pkg-config libwebkit2gtk41-devel gtk+3-devel libsoup3-devel librsvg-devel openssl-devel libayatana-appindicator-devel
    ```
  - Debian / Ubuntu:
    ```
    sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev
    ```
  - macOS, Windows and other distributions: [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/).

## Setup

```
npm install
```

Upgrading from a build made before the rename to Briareu (2026-11-09; the codename was Orquestra): the app now keeps its data in `dev.briareu.desktop` under the local data directory, reads only `BRIAREU_*` environment variables and creates `briareu/*` branches. Orchestrations recorded under the codename stay in the old folder and are not shown. To clean them up by hand, delete the old `dev.orquestra.desktop` folder, then in each repository run `git worktree prune` and delete the `orquestra/*` branches (`git branch --list 'orquestra/*'` lists them). An `ORQUESTRA_DATA_DIR` or `ORQUESTRA_LOG` left in a shell profile is ignored; rename it to `BRIAREU_DATA_DIR` or `BRIAREU_LOG`.

## Running

```
npm run tauri dev
```

Opens the desktop window with hot reload of the frontend. `npm run dev` serves only the frontend at `http://localhost:1420`, without the Rust side.

On Linux the window needs a graphical session (X11 or Wayland). Over SSH, connect with X11 forwarding (`ssh -Y`, with `X11Forwarding yes` in the server's `sshd_config` and an X server on your client); without a display the app exits with `no graphical display found`. A shell inside a tmux server started without a display does not get one either.

In the app: **New orchestration**, pick a git repository (it needs at least one commit), write the goal and one subtask per worker (title and brief), optionally a model (for example `claude-haiku-5-5`), the concurrency and the commands workers may run (for example `npm test`), then **Start**. Click a card to open the worker panel. Quitting while workers run asks first, and stops them; so do Ctrl-C in the terminal and SIGTERM. Workers stopped this way, or by a crash, end `interrupted` and are not resumed.

Headless, to see how an adapter reads a recorded worker stream:

```
cargo run -p briareu-cli -- replay --provider claude-code crates/briareu-core/tests/fixtures/claude_code/write_edit.jsonl
```

## Headless CLI

`briareu` runs orchestrations without the desktop app, on the same core and the same data directory, so a headless run shows up in the app.

```
cargo run -p briareu-cli -- run orchestration.json [--yes] [--json] [--data-dir D] [--claude-program P]
cargo run -p briareu-cli -- list [--json] [--data-dir D]
cargo run -p briareu-cli -- show <orchestration id or 8-character short id> [--json] [--data-dir D]
cargo run -p briareu-cli -- log <worker id> [--raw] [--json] [--data-dir D]
cargo run -p briareu-cli -- replay --provider claude-code <file>
```

- `run` creates the orchestration, prints one line per worker state change and per change of a worker's last step (prefixed with the task slug), then a summary with state, tokens, cost (`est.` while not final), changed files and denials per worker, the total and the worktree root. `--yes` starts on a repository with uncommitted changes. `--json` prints one stream message per line on stdout and nothing else (errors go to stderr). Ctrl-C or SIGTERM stops the workers (they end `interrupted`) and exits 130.
- `list` prints one line per orchestration, newest first. `show` prints the base commit, permissions, every worker with branch, worktree path, tokens, cost, changed files and denials, and the totals. `log` prints every entry of a worker in full; `--raw` prints the agent's raw stdout lines.
- `list`, `show` and `log` open the data directory like the app does: a worker left running by a crashed process is marked `interrupted` and its leftover process is stopped.

The orchestration file is the API's `NewOrchestration` as JSON; only `goal`, `repo_path` and `tasks` are required:

```json
{
  "goal": "Add a greeting",
  "repo_path": "/path/to/a/git/repository",
  "concurrency": 2,
  "model": "haiku",
  "allowed_commands": ["node -e"],
  "tasks": [
    { "title": "Write the file", "brief": "Create hello.txt containing hello." },
    { "title": "Check node", "brief": "Run node -e \"console.log(7)\" and report the output." }
  ]
}
```

A relative `repo_path` is resolved against the directory you run `briareu` from, not the file's folder. Optional: `concurrency` (1 to 8, default 4), `model`, `allowed_commands`, `bypass_permissions` (default false), `confirm_dirty` (what `--yes` sets). Workers run in `<data dir>/worktrees/<short id>/<task slug>/` on the branch `briareu/<short id>/<task slug>`; the repository's own checkout is never touched.

Data directory: `--data-dir`, else `BRIAREU_DATA_DIR`, else `dev.briareu.desktop` under the local data directory (`~/.local/share` on Linux, `~/Library/Application Support` on macOS, `%LOCALAPPDATA%` on Windows), the folder the desktop app uses. Only one Briareu process can use a data directory at a time.

Exit codes:

| Code | Meaning |
| --- | --- |
| 0 | Success: every worker succeeded (`list`, `show`, `log`: printed) |
| 1 | `run`: at least one worker did not succeed (failed, cancelled or interrupted). `replay`: a line did not parse |
| 2 | Invalid input: unreadable or invalid file, rejected fields, repository not found or not a git repository, no commits, uncommitted changes without `--yes`, unknown id |
| 3 | The data directory is in use by another Briareu process (the desktop app or another `briareu`) |
| 4 | The data directory cannot be opened, or an internal error |
| 130 | `run` was interrupted by Ctrl-C or SIGTERM |

## Worktrees and cleanup

Every worker runs in `<data dir>/worktrees/<short id>/<task slug>/` on its own branch `briareu/<short id>/<task slug>`, created from the orchestration's base commit. Your checked-out branch, index and working tree are never touched. Phase 1 never deletes worktrees or branches, whatever the worker's state, so you can inspect, diff and merge the work yourself (the worker panel and `briareu show` print both). To remove them:

```
git -C /path/to/repo worktree remove <data dir>/worktrees/<short id>/<task slug>   # one worktree
git -C /path/to/repo branch -D briareu/<short id>/<task slug>                      # its branch
git -C /path/to/repo worktree prune                                                # after deleting worktree folders by hand
```

## Known limitations (phase 1)

- Claude Code is the only agent CLI; workers get hand-written subtasks (no leader yet).
- Commands a worker needs beyond file edits must be in the orchestration's allowlist; anything else is denied and listed (live approval from the UI is not planned yet). Bypassing permissions is an explicit, flagged opt-in.
- A stopped or interrupted worker is not resumed; start a new orchestration to rerun it.
- Worktrees and branches are kept until you remove them (above).
- Submodules are not initialized in worktrees. The repository's `post-checkout` hook runs during `git worktree add`, as it would for you.
- Live tokens and cost are estimates (marked `est.`) until the worker ends; the final numbers come from Claude Code. A model missing from the price table shows no live cost.
- One process per data directory: the app and a headless `briareu run` need different data directories to run at the same time.
- If the app is killed outright (SIGKILL, power loss), its workers keep running until they finish or until the next start, which stops leftover processes on Linux and marks the workers `interrupted`. Other platforms are not built or tested yet.
- English only; Portuguese, Spanish and French come later (PRD O25).

## Testing

```
cargo test                                   # core + CLI
cargo clippy -p briareu-core -p briareu-cli --all-targets -- -D warnings
cargo fmt --all --check
npm run lint && npm run typecheck && npm test
cargo test -p briareu-core export_bindings  # regenerate src/bindings/ after changing a bridge type
```

The desktop shell needs the system libraries and a built frontend: `npm run build && cargo clippy -p briareu-desktop --all-targets -- -D warnings`.

## Building

```
npm run tauri build
```

Produces installers for the current platform under `target/release/bundle/`. See `DEPLOY.md`.

## Layout

```
crates/briareu-core/     canonical events, adapters (Claude Code), store, git, runner, orchestrator, API; later MCP
crates/briareu-cli/      `briareu` binary: headless runs, list/show/log, replay of recorded streams
crates/briareu-fake-agent/  test-only stand-in for an agent CLI (replays recorded streams)
src-tauri/               Tauri shell: window, commands, event bridge
src/                     React app: orchestrations list, new orchestration form, board, worker panel
docs/                    concepts, plans, specs, backlog, quality
```

Conventions for contributors and agents: `CLAUDE.md`.

## Environment variables

`BRIAREU_DATA_DIR` (optional) selects the data directory of the CLI and of the desktop app. `BRIAREU_LOG` (optional) is a `RUST_LOG`-style log filter for both; the desktop app writes `<data dir>/logs/briareu.<date>.log` (daily rotation, 7 files kept). `TAURI_DEV_HOST` is read by `vite.config.ts` only when developing against a device on the network.
