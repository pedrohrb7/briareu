# Orquestra

Local-first desktop app for observable multi-agent coding: a leader agent splits a task, worker agents (Claude Code, Codex, other CLIs) run the parts in parallel in isolated git worktrees, and the UI shows who is doing what, what it costs and what changed, live and replayable from one event log.

**Status:** pre-alpha. The scaffold is in place (Claude Code adapter, headless replay CLI, empty desktop window); phase 1 is planned in `docs/plans/2026-11-07-phase-1-workers-plan.md`. Product context: `PRD.md`.

## Stack

Tauri 2 desktop shell, Rust core (`crates/orquestra-core`, no Tauri dependency), React 19 + TypeScript + Vite frontend.

## Prerequisites

- Rust stable (`rustup`; `rust-toolchain.toml` selects the channel and components).
- Node 24 (`.nvmrc`) and npm.
- [Claude Code](https://code.claude.com) on `PATH`, logged in (run `claude` once). Orquestra never stores credentials.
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

## Running

```
npm run tauri dev
```

Opens the desktop window with hot reload of the frontend. `npm run dev` serves only the frontend at `http://localhost:1420`, without the Rust side.

On Linux the window needs a graphical session (X11 or Wayland). Over SSH, connect with X11 forwarding (`ssh -Y`, with `X11Forwarding yes` in the server's `sshd_config` and an X server on your client); without a display the app exits with `no graphical display found`. A shell inside a tmux server started without a display does not get one either.

Headless, to see how an adapter reads a recorded worker stream:

```
cargo run -p orquestra-cli -- replay --provider claude-code crates/orquestra-core/tests/fixtures/claude_code/write_edit.jsonl
```

## Headless CLI

`orquestra` runs orchestrations without the desktop app, on the same core and the same data directory, so a headless run shows up in the app.

```
cargo run -p orquestra-cli -- run orchestration.json [--yes] [--json] [--data-dir D] [--claude-program P]
cargo run -p orquestra-cli -- list [--json] [--data-dir D]
cargo run -p orquestra-cli -- show <orchestration id or 8-character short id> [--json] [--data-dir D]
cargo run -p orquestra-cli -- log <worker id> [--raw] [--json] [--data-dir D]
cargo run -p orquestra-cli -- replay --provider claude-code <file>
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

A relative `repo_path` is resolved against the directory you run `orquestra` from, not the file's folder. Optional: `concurrency` (1 to 8, default 4), `model`, `allowed_commands`, `bypass_permissions` (default false), `confirm_dirty` (what `--yes` sets). Workers run in `<data dir>/worktrees/<short id>/<task slug>/` on the branch `orquestra/<short id>/<task slug>`; the repository's own checkout is never touched.

Data directory: `--data-dir`, else `ORQUESTRA_DATA_DIR`, else `dev.orquestra.desktop` under the local data directory (`~/.local/share` on Linux, `~/Library/Application Support` on macOS, `%LOCALAPPDATA%` on Windows), the folder the desktop app uses. Only one Orquestra process can use a data directory at a time.

Exit codes:

| Code | Meaning |
| --- | --- |
| 0 | Success: every worker succeeded (`list`, `show`, `log`: printed) |
| 1 | `run`: at least one worker did not succeed (failed, cancelled or interrupted). `replay`: a line did not parse |
| 2 | Invalid input: unreadable or invalid file, rejected fields, repository not found or not a git repository, no commits, uncommitted changes without `--yes`, unknown id |
| 3 | The data directory is in use by another Orquestra process (the desktop app or another `orquestra`) |
| 4 | The data directory cannot be opened, or an internal error |
| 130 | `run` was interrupted by Ctrl-C or SIGTERM |

## Testing

```
cargo test                                   # core + CLI
cargo clippy -p orquestra-core -p orquestra-cli --all-targets -- -D warnings
cargo fmt --all --check
npm run lint && npm run typecheck && npm test
cargo test -p orquestra-core export_bindings  # regenerate src/bindings/ after changing a bridge type
```

The desktop shell needs the system libraries and a built frontend: `npm run build && cargo clippy -p orquestra-desktop --all-targets -- -D warnings`.

## Building

```
npm run tauri build
```

Produces installers for the current platform under `target/release/bundle/`. See `DEPLOY.md`.

## Layout

```
crates/orquestra-core/   canonical events, adapters (Claude Code), later orchestrator, git, store, MCP
crates/orquestra-cli/    `orquestra` binary: headless runs, list/show/log, replay of recorded streams
crates/orquestra-fake-agent/  test-only stand-in for an agent CLI (replays recorded streams)
src-tauri/               Tauri shell: window, commands, event bridge
src/                     React app
docs/                    concepts, plans, specs, backlog, quality
```

Conventions for contributors and agents: `CLAUDE.md`.

## Environment variables

`ORQUESTRA_DATA_DIR` (optional) selects the data directory of the CLI and of the desktop app. `ORQUESTRA_LOG` (optional) is a `RUST_LOG`-style log filter for both; the desktop app writes `<data dir>/logs/orquestra.<date>.log` (daily rotation, 7 files kept). `TAURI_DEV_HOST` is read by `vite.config.ts` only when developing against a device on the network.
