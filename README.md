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
crates/orquestra-cli/    `orquestra` binary: replay recorded streams, later headless runs
crates/orquestra-fake-agent/  test-only stand-in for an agent CLI (replays recorded streams)
src-tauri/               Tauri shell: window, commands, event bridge
src/                     React app
docs/                    concepts, plans, specs, backlog, quality
```

Conventions for contributors and agents: `CLAUDE.md`.

## Environment variables

None required. `TAURI_DEV_HOST` is read by `vite.config.ts` only when developing against a device on the network.
