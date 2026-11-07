# Tasks - Orquestra

## In progress

- [ ] Nothing in progress.

## Up next

- [ ] `git init`, first commit, push to GitHub (CI runs from there).
- [ ] Resolve the three open questions that block phase 1: worker command approval, Rust-to-TypeScript types, SQLite library (`OPEN_QUESTIONS.md`).
- [ ] Write the phase 1 spec from `docs/plans/2026-11-07-phase-1-workers-plan.md` with `@planner`.
- [ ] Fill `DESIGN_SYSTEM.md` with the `design-system` skill and align `src/styles/tokens.css` (provisional today). Decide whether to bundle a UI font: `system-ui` resolves to Cantarell in WebKitGTK and to DejaVu Sans in Chromium on the same machine, and to other fonts on macOS and Windows.

## Backlog

- [ ] Codex adapter (phase 2): install the Codex CLI, record fixtures, map `thread.*` / `turn.*` / `item.*` events, price tokens (Codex reports no USD cost).
- [ ] Leader MCP server with `rmcp` (phase 2).
- [ ] Example task per orchestration pattern in `examples/`.
- [ ] Choose the final name and license.

## Done

- [x] Idea validation: technical feasibility and market review (2026-11-07) - `docs/concepts/agent-cli-contracts.md`, `docs/concepts/market-landscape.md`.
- [x] Project scaffold (2026-11-07): Cargo workspace, Claude Code adapter tested on recorded streams, `orquestra replay` CLI, React shell, Tauri shell, CI.
- [x] Desktop window opens on Linux (2026-11-07): Tauri system libraries installed, `npm run tauri dev` over SSH with X11 forwarding; clear error instead of a GTK panic when there is no display.
