# Features

One folder per feature or technical change, named `<slug>/` (kebab-case, no date - the date lives in each file and in the Index). Everything about a feature stays together:

| File | Side | Written by | Read by |
| --- | --- | --- | --- |
| `plan.md` | product: goal, scope, **business rules**, edge cases, flows | `planner` | `specker`, `/implement` (precondition) |
| `spec.md` | technical: design, contracts, tests, **structured tasks**, verification | `specker` | `/implement`, the stack agents, reviewers |
| `log.md` | implementation log: per task, files, decisions, assumptions, approved scope | `/implement` only | the stack agents (before coding), reviewers, the documentation pass |

- Start every new file from `_template/`. A refactor without product impact gets a folder with only `spec.md` and `log.md`; its spec points to the backlog entry it came from.
- Plan status: `Draft` -> `Approved` -> `Implemented`, or `Superseded` (link what replaced it).
- Spec status: `Draft` -> `Approved` -> `In progress` -> `Implemented`, or `Superseded`.
- Plans and specs are a record of intent: once `Approved`, change them with a dated addendum, not a silent rewrite. The log is append-only.
- Keep the Index below in sync whenever a feature is created or a status changes.
- Features implemented before 2026-11-12 were migrated from `docs/plans/` and `docs/specs/`; their implementation history is in the dated addenda of their `spec.md`.

## Index

| Feature | Plan | Spec | Updated |
| --- | --- | --- | --- |
| [Phase 1 - Workers with hand-written subtasks](phase-1-workers/) | Implemented | Implemented | 2026-11-08 |
| [Phase 2a - Leader with Claude Code](phase-2a-leader/) | Implemented | Implemented | 2026-11-10 |
| [Context providers](context-providers/) | Draft | - | 2026-11-08 |
| [Rename to Briareu](briareu-rename/) | Implemented | Implemented | 2026-11-09 |
| [Briareu brand and themes](briareu-theme/) | Implemented | Implemented | 2026-11-09 |
| [Apply the work to my folder](apply-to-my-folder/) | Implemented | Implemented | 2026-11-16 |
| [Agent configuration](agent-configuration/) | Implemented | Implemented | 2026-12-02 |
| [Protection settings](protection-settings/) | Approved | In progress | 2026-12-10 |
| [Leader with editing tools](leader-editing/) | Approved | - | 2026-11-16 |
