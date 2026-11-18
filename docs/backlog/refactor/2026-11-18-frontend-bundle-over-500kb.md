# Split the frontend index bundle that Vite warns about

- **Status:** Proposed
- **Opened:** 2026-11-18
- **Scope:** `vite.config.ts`, `src/` entry and lazy-loaded screens

## Motivation

`npm run build` warns about a chunk above 500 kB. Source: agent-configuration final gate, test-runner. Low priority.

## Current state

The index bundle is 583.81 kB.

## Proposed change

Not decided: lazy-load heavy screens or add manual chunks. Needs a look at what makes the bundle large.

## Risks

Load-time regressions in a desktop app are small; chunk splitting may affect the Tauri asset loading.

## Out of scope

Raising the warning limit to hide it.
