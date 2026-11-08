# Update the lint tooling past the minimatch advisory

- **Status:** Proposed
- **Opened:** 2026-11-07
- **Scope:** dev dependencies in `package.json` / `package-lock.json` (`typescript-eslint` and its `@typescript-eslint/*` packages, which pull `minimatch`)

## Motivation

`npm audit` reports 10 moderate findings, all one advisory: [GHSA-g3hv-75wg-m249](https://github.com/advisories/GHSA-g3hv-75wg-m249), a regular-expression denial of service in `minimatch` (versions `>=7.0.0 <11.0.1`), reached through `@typescript-eslint/typescript-estree`. It only affects the lint run on trusted local input: `npm audit --omit=dev` finds 0 vulnerabilities, so nothing in the shipped app is affected. It is noise that hides a future real finding.

## Current state

`typescript-eslint` 8.72.1 (pinned exactly, held below a TypeScript 7 upgrade it does not support yet) depends on a vulnerable `minimatch` range. `npm audit fix --force` proposes a breaking change.

## Proposed change

Move to the first `typescript-eslint` release that depends on `minimatch >= 11.0.1` (or add an `overrides` entry for `minimatch` if that release is not out yet and the override passes `npm run lint`), then confirm `npm audit` is clean. Dependabot will propose the update once the repository is on GitHub.

## Risks

A newer `typescript-eslint` can add lint rules to `strictTypeChecked` and fail `npm run lint`; fix those in the same change. An `overrides` entry can break the plugin if the major version changed its API; verify with a full lint run.

## Out of scope

The TypeScript 7 upgrade (blocked on `typescript-eslint` support, see `.github/dependabot.yml`).
