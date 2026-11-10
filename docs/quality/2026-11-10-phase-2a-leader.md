# Phase 2a - Leader with Claude Code

- **Date:** 2026-11-10
- **Delivery:** [Phase 2a plan](../plans/2026-11-08-phase-2a-leader-plan.md), marked implemented ([spec](../specs/2026-11-08-phase-2a-leader-design.md))
- **Commits measured:** every part (core, CLI, fake agent, desktop shell, frontend): `4949933` plus the step 22 changes in the working tree (the example, two fixes and the docs), measured before they were committed

## Gate

The Verification block of the phase 2a spec, run on Void Linux. All passed:

- `cargo fmt --all --check`: ok
- `cargo clippy -p briareu-core -p briareu-cli -p briareu-fake-agent --all-targets --locked -- -D warnings`: 0 warnings
- `cargo clippy -p briareu-desktop --all-targets --locked -- -D warnings`: 0 warnings
- `cargo test --locked`: 797 passed, 0 failed (774 in the core, CLI and fake agent; 23 in the desktop shell)
- Bindings: `src/bindings/` deleted and regenerated (122 export tests), identical to the committed files
- `npm run lint` (ESLint `strictTypeChecked` plus the design token check: 168 tokens, 288 contrast and 8 separation checks), `npm run typecheck`, `npm test`, `npm run build`: ok
- No `briareu-fake-agent` or `claude --print` process left after the suites

Manual checks of the same delivery, recorded in the spec's addendum for step 22: the headless scenario with real Claude Code (haiku, about $0.05 over four orchestrations) and the desktop scenario with real Claude Code (about $0.03), in light and dark themes.

## Tests

Durations are wall time of `cargo test -p <crate>` and include its incremental build.

| Service | Suites | Tests | Duration |
| --- | --- | --- | --- |
| briareu-core | 14 test binaries | 682 | 48.1 s |
| briareu-cli | 5 test binaries | 46 | 5.1 s |
| briareu-fake-agent | 2 test binaries | 46 | 4.6 s |
| briareu-desktop | 3 test binaries | 23 | 33.9 s |
| frontend (Vitest) | 61 files | 696 | 64.7 s |

## Coverage

Not measured: no coverage tool is configured yet (neither `cargo llvm-cov` nor `@vitest/coverage-v8`).

| Service | Statements | Branches | Functions | Lines | Lowest file |
| --- | --- | --- | --- | --- | --- |
| all | not measured | not measured | not measured | not measured | - |

## Mutation

Not set up.

| Service | Score | Survived | Thresholds (break) |
| --- | --- | --- | --- |
| all | not set up | - | - |

## Audits

Not applicable: a desktop app with no web pages to audit.

| Page | Performance | Accessibility | Best practices | SEO |
| --- | --- | --- | --- | --- |
| - | not applicable | not applicable | not applicable | not applicable |

## Changes since the previous snapshot

Tests went from 682 (Rust 412, frontend 270) at phase 1 to 1493 (Rust 797, frontend 696): the leader's conductor, MCP server, plans, questions, checks, review and merge in the core; `briareu lead` and `resume` in the CLI; scripted multi-turn sessions and an MCP client in the fake agent; the leader screens in the frontend. No threshold exists to ratchet yet.
