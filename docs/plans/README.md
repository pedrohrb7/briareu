# Plans

Plans written before starting non-trivial work, one file per plan. A plan describes **what** will be built and the **business rules** it must follow - the product side of the work.

- File name: `YYYY-MM-DD-topic-plan.md` (date written, topic describing the work).
- Start every new entry from `TEMPLATE.md`.
- A plan covers goal, context, scope, business rules, edge cases and the product-level approach (screens, flows, expected API behavior). The **technical implementation** - data model, contracts, components, tests, implementation order - goes in a matching file under `../specs/`, linked in **Related spec**.
- Plans are a record of intent at the time, not living documents - if the approach changes significantly mid-work, note the change in the plan rather than silently rewriting history.
- Keep **Status** up to date: `Draft` -> `Approved` -> `Implemented`, or `Superseded` (link what replaced it). Partial states are fine when true (e.g. "Implemented in the API only").
- Keep the index below in sync whenever an entry is created or its status changes.

## Index

| Plan | Status |
| --- | --- |
| [Phase 1 - Workers with hand-written subtasks](2026-11-07-phase-1-workers-plan.md) | Implemented |
| [Phase 2a - Leader with Claude Code](2026-11-08-phase-2a-leader-plan.md) | Implemented |
| [Context providers](2026-11-08-context-providers-plan.md) | Draft |
| [Rename to Briareu](2026-11-09-briareu-rename-plan.md) | Implemented |
| [Briareu brand and themes](2026-11-09-briareu-theme-plan.md) | Implemented |
| [Apply the work to my folder](2026-11-09-apply-to-my-folder-plan.md) | Draft |
| [Agents with the user's own configuration](2026-11-10-agent-configuration-plan.md) | Draft |
