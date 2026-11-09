# Phase 1 - Workers with hand-written subtasks

> Written when the product was called Orquestra (codename); read it as Briareu.

- **Date:** 2026-11-08
- **Delivery:** [Phase 1 plan](../plans/2026-11-07-phase-1-workers-plan.md), marked implemented ([spec](../specs/2026-11-07-phase-1-workers-design.md))
- **Commits measured:** every part (core, CLI, fake agent, desktop shell, frontend): `a9f8282`

## Gate

The Verification block of the phase 1 spec, run on Void Linux. All passed:

- `cargo fmt --all --check`: ok
- `cargo clippy -p orquestra-core -p orquestra-cli -p orquestra-fake-agent --all-targets --locked -- -D warnings`: 0 warnings
- `cargo clippy -p orquestra-desktop --all-targets --locked -- -D warnings`: 0 warnings
- `cargo test --locked` per crate: 412 passed, 0 failed
- Bindings: regenerated into a temporary directory with `TS_RS_EXPORT_DIR`, identical to `src/bindings/` (62 export tests)
- `npm run lint` (ESLint `strictTypeChecked` plus the design token check), `npm run typecheck`, `npm test`, `npm run build`: ok

Manual checks of the same delivery, recorded in the spec's addenda for step 17: the headless scenario and the manual desktop scenario with real Claude Code (haiku), in both themes.

## Tests

| Service | Suites | Tests | Duration |
| --- | --- | --- | --- |
| orquestra-core | 10 test binaries | 344 | 11.9 s (wall, `cargo test`) |
| orquestra-cli | 4 test binaries | 36 | 1.6 s |
| orquestra-fake-agent | 2 test binaries | 14 | 1.9 s |
| orquestra-desktop | 3 test binaries | 18 | 0.5 s |
| frontend (Vitest) | 31 files | 270 | 16.4 s |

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

None: a desktop app, so web page audits such as Lighthouse do not apply. The UI was checked by eye in the real WebKitGTK WebView (light and dark, 1440x900 and 960x600), and `npm run check:tokens` verifies WCAG AA contrast for 172 color pairs.

| Page | Performance | Accessibility | Best practices | SEO |
| --- | --- | --- | --- | --- |
| - | not applicable | not applicable | not applicable | not applicable |

## Changes since the previous snapshot

First snapshot. Candidates for the next one: coverage for the core and the frontend, and WebDriver end-to-end tests of the desktop app (`TASKS.md`).
