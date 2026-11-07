# CLAUDE.md - Orquestra

## Overview

Local-first desktop app where a leader agent delegates coding subtasks to CLI worker agents in isolated git worktrees, and the UI shows the run live from one event log. See `PRD.md` for the full product context and `docs/concepts/architecture.md` for how it fits together.

## Layout

This is one desktop app, not a services monorepo: no `services/`, Docker or compose.

| Part | Stack | Path | Conventions |
|---|---|---|---|
| Core | Rust library, no Tauri | `crates/orquestra-core/` | `crates/orquestra-core/CLAUDE.md` |
| Headless CLI | Rust binary `orquestra` | `crates/orquestra-cli/` | same as core |
| Desktop shell | Tauri 2 | `src-tauri/` | thin: windows, commands, event bridge only |
| Frontend | React 19 + TypeScript + Vite | `src/` | `src/CLAUDE.md` |

## Running locally

```
npm install
npm run tauri dev        # desktop app (needs the Tauri system libraries, see README.md)
cargo test               # core + CLI only, no WebKit needed
```

## CI

Two GitHub Actions workflows, path-filtered: `.github/workflows/core.yml` (crates: fmt, clippy, tests) and `.github/workflows/desktop.yml` (frontend lint, typecheck, tests, build; Tauri shell clippy and release build). No images, no publishing. Actions are pinned by commit SHA and updated by Dependabot; never replace a SHA with a tag. See `DEPLOY.md`.

## Docs

`docs/` follows the project-docs structure: `plans/` (product side, business rules) and `specs/` (technical side, implementation order), written with `@planner` and executed with `/implement`. Bugs and refactors go to `docs/backlog/`. `docs/concepts/` holds the architecture, the verified CLI contracts and the market review.

## Documentation language

- Docs: English

## Cross-cutting conventions

- The core never depends on Tauri. Anything the UI needs goes through a Tauri command or event in `src-tauri/` that calls the core.
- Adapters are tested against real recorded CLI output (`crates/orquestra-core/tests/fixtures/`), never against hand-written JSON only. Recording steps are in `docs/concepts/agent-cli-contracts.md`.
- Before changing how a worker is launched, re-check `CONSTRAINTS.md`: the isolation flags are mandatory.
- Generated files are never edited by hand: `Cargo.lock`, `package-lock.json`, `src-tauri/gen/`, `src-tauri/icons/` (regenerate with `npx tauri icon src-tauri/icons/app-icon.svg -o src-tauri/icons`, then delete the `android/` and `ios/` folders), and any future Rust-to-TypeScript bindings.
- Exact dependency versions in `package.json` (`npm install --save-exact`).

## Testing

```
cargo fmt --all --check
cargo clippy -p orquestra-core -p orquestra-cli --all-targets --locked -- -D warnings
cargo test --locked
npm run lint && npm run typecheck && npm test
```

The Tauri shell (`cargo clippy -p orquestra-desktop`) needs the system libraries and a built frontend (`npm run build`) first.

## Reference

`PRD.md` - what and why · `CONSTRAINTS.md` - hard limits · `DESIGN_SYSTEM.md` - UI tokens/conventions · `TASKS.md` - current work · `OPEN_QUESTIONS.md` - unresolved decisions · `DEPLOY.md` - how this ships
