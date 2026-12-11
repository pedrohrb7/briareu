# Keep the UI mockups prototype out of the app lint run

- **Status:** Done (2026-12-11)
- **Opened:** 2026-12-11
- **Scope:** `eslint.config.js`, `docs/concepts/ui-mockups/assets/run.js`, `docs/concepts/ui-mockups/assets/vendor/three.min.js`, `docs/concepts/ui-mockups/assets/vendor/OrbitControls.js`

## Motivation

`npm run lint` fails with 353 eslint errors (no-undef `THREE`, no-unused-vars, no-useless-assignment, no-case-declarations), all in the map and services prototype added by commit 848644f. The lint script stops before `check:tokens`, and the desktop CI workflow (path-filtered, ignores only Markdown) fails on any change that triggers it. Not caused by the protection settings work.

Source: agent run: protection-settings, test-runner full gate (2026-12-10).

Classified as a refactor, not a bug: no product behavior is wrong. The prototype is throwaway reference code that must not be linted as app code, and the fix is a lint scope decision. It does break the gate, so it should be taken early.

## Current state

`eslint.config.js` `globalIgnores` covers only dist, coverage, src-tauri, target and src/bindings, so `docs/concepts/ui-mockups/` is linted as app code, including the vendored three.js files.

## Proposed change

Add `docs/concepts/ui-mockups/` (at least `assets/vendor/`) to `globalIgnores`. This is a config change that needs the user's approval.

## Risks

Ignoring the whole folder hides real issues in future mockup scripts; ignoring only `assets/vendor/` still leaves `run.js` errors to fix or ignore.

## Out of scope

Rewriting the prototype or changing the app's lint rules.

## Resolution

Done 2026-12-11, with the user's approval of the config change. `eslint.config.js` ignores `docs/concepts/ui-mockups/assets/vendor` (vendored three.js r128 and OrbitControls) and declares `THREE` read-only for `docs/concepts/ui-mockups/**/*.js`. The 13 real errors in `docs/concepts/ui-mockups/assets/run.js` were fixed without eslint-disable: function reassignment replaced by `*Impl` indirection, dead `server3d` and unused params removed, case block braced. The prototype stays linted. `npx eslint .` reports 0 problems and `npm run lint` (with check:tokens) passes.
