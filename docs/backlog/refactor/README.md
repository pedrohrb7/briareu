# Refactor backlog

Planned refactors that aren't urgent bugs but are worth doing deliberately, one file per refactor.

- File name: `YYYY-MM-DD-short-slug.md` (date opened, slug describing the refactor).
- Start every new entry from `TEMPLATE.md`.
- Update `Status` as it moves through `Proposed` -> `In progress` -> `Done` (link the PR) or `Dropped` (say why).
- If a refactor is large enough to need a design decision, write a spec in `../../features/<slug>/spec.md` first and link it here instead of duplicating the reasoning.
- Keep the index below in sync whenever an entry is created or its status changes.

## Index

| Entry | Status |
| --- | --- |
| [Update the lint tooling past the minimatch advisory](2026-11-07-minimatch-advisory-in-lint-tooling.md) | Done (2026-11-12) |
| [Give workers working rules: edit in place and stay inside the brief](2026-11-10-worker-footer-working-rules.md) | Proposed (after v1) |
| [Run a worker's done checks in Briareu instead of ad hoc shell scripts](2026-11-10-worker-done-checks-run-by-briareu.md) | Proposed (after v1) |
