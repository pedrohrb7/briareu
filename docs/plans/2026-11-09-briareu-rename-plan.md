# Rename to Briareu

- **Date:** 2026-11-09
- **Status:** Implemented (2026-11-09)
- **Related spec:** [`docs/specs/2026-11-09-briareu-rename-design.md`](../specs/2026-11-09-briareu-rename-design.md)

## Goal

Briareu becomes the product's final name everywhere a user or a developer meets it: the desktop app, the CLI command, the git branches the app creates, the MCP server agents see, the crates, the environment variables and the docs. Nothing else changes: same features, same behavior, same tests.

This is the first of two deliveries. The second, the brand identity (logo, app icon, fonts, voice) and the Briareu color theme, is `docs/plans/2026-11-09-briareu-theme-plan.md`.

## Context

"Orquestra" was a codename and `dev.orquestra.desktop` a placeholder bundle identifier (`OPEN_QUESTIONS.md`, "Final name and license"). On 2026-11-09 Pedro chose **Briareu**, after the hundred-handed giant of Greek myth: "a hundred arms, one mind", the orchestrator being the mind and the agents the arms. The brand identity was drafted in a Design System artifact (claude.ai, 2026-11-09). The repository folder is already `briareu`.

Decisions taken on 2026-11-09:

- The bundle identifier changes with the name, without a data migration: there is no release yet, so the only existing data is development data.
- The work ships in two deliveries: this rename first (it touches the core, the CLI and CI), the brand visuals second (UI only).
- UI copy stays in English; Brazilian Portuguese comes with PRD O25.

Size measured on 2026-11-09: the name appears 1252 times in 203 tracked files, mostly in `crates/` (114 files) and `docs/` (40).

## Scope

**In scope:**

- The product name in the desktop app: window title, sidebar brand, accessible names, dialogs, the Tauri `productName`.
- The bundle identifier `dev.briareu.desktop`, and with it the default data folder.
- The CLI command `briareu`, its help and its messages.
- Git branches the app creates in the user's repository.
- The name of the MCP server agents see, and the recorded fixtures that contain it.
- Crate names and folders, Rust identifiers that carry the name, the npm package name, `index.html`.
- Environment variables read by the app, the CLI and the tests.
- CI workflows: job names, crate flags, path filters.
- Living docs: `README.md`, `PRD.md`, `CONSTRAINTS.md`, `DEPLOY.md`, `DESIGN_SYSTEM.md`, `TASKS.md`, `OPEN_QUESTIONS.md`, every `CLAUDE.md`, `docs/concepts/`, and plans and specs that are still Draft or Approved.
- Regenerating the generated files that carry the name (`Cargo.lock`, `src/bindings/`, Tauri's generated permissions).

**Out of scope:**

- Logo, app icon, fonts, palette, themes, the Settings screen: the theme plan.
- Moving, reading or deleting data in the old `dev.orquestra.desktop` folder.
- Renaming `orquestra/*` branches that already exist in the user's repositories.
- The license (stays open in `OPEN_QUESTIONS.md`).
- The original Portuguese PRD draft at the repo root: "orquestração" there is a Portuguese word, not the product name.

## Business rules

1. In prose and UI text the name is **Briareu**, capital B. Wherever it is an identifier (command, crate, branch prefix, MCP server, bundle identifier, environment variable prefix in lowercase form) it is `briareu` in lowercase.
2. After the change, no user-visible string says "Orquestra": not the UI, the window title, the CLI help, errors and output, the native dialogs, nor the app's own log messages.
3. The CLI command is `briareu`. There is no `orquestra` alias.
4. The environment variables are `BRIAREU_DATA_DIR`, `BRIAREU_LOG`, `BRIAREU_TOOL` and `BRIAREU_GIT_PROBE`. The old `ORQUESTRA_*` names are no longer read, and there is no fallback to them.
5. The bundle identifier is `dev.briareu.desktop`. The default data folder is the platform's local data folder plus `dev.briareu.desktop`, shared by the desktop app and the CLI as today.
6. The old data folder is never read, moved or deleted. Orchestrations created under the codename do not appear in the renamed app.
7. Branches created by the app use the `briareu/` prefix: `briareu/<goal-slug>-<short id>` for the orchestration branch and `briareu/<short id>/<subtask slug>` for a worker branch. Everything else about branch naming stays the same.
8. The MCP server agents see is named `briareu`, so its tools reach the agent as `mcp__briareu__<tool>`. The leader brief and the worker brief call it by that name.
9. Fixtures that contain the MCP server name are re-recorded with the real agent CLI, following `docs/concepts/agent-cli-contracts.md`. They are never edited by hand (root `CLAUDE.md`, adapters are tested against real recorded output).
10. The crates are `briareu-core`, `briareu-cli` (binary `briareu`), `briareu-fake-agent` and `briareu-desktop`, in `crates/briareu-*` and `src-tauri/`. Rust identifiers that carry the name follow it: the public API handle `Orquestra` becomes `Briareu`, `orquestra_core` becomes `briareu_core`.
11. Generated files are regenerated with their tools, never edited by hand.
12. Living docs use the new name. Dated records that are already Implemented or closed (plans, specs, quality snapshots, backlog entries) keep their text as written and get one line under their title: "Written when the product was called Orquestra (codename); read it as Briareu."
13. Until the theme plan lands the symbol, the sidebar mark shows the letter "B" in place of "O".
14. Behavior is otherwise unchanged: every existing test passes with only names updated, and no feature, screen or flow changes.

## Edge cases

- **A developer machine with codename data.** Orchestrations, worktrees and logs stay in the old folder, invisible to the renamed app. Their `orquestra/*` branches stay in the repositories. Clean up by hand: delete the old data folder, then run `git worktree prune` and delete the `orquestra/*` branches in each repository. The README says this once, under the install notes.
- **An `ORQUESTRA_DATA_DIR` left in a shell profile.** It is ignored and the CLI uses the default folder. The README lists the renamed variables.
- **Phase 2a in progress.** The rename lands at a step boundary as one change, so steps 20 to 22 start on the new names. The phase 2a plan and spec are living docs (Approved) and are updated.
- **Re-recording with a newer Claude Code.** A new recording can differ in fields unrelated to the name. A difference the adapter must handle is a contract change, recorded in `docs/concepts/agent-cli-contracts.md`, not hidden in the rename.
- **CI path filters.** A filter still pointing at `crates/orquestra-*` would stop a workflow from running without failing. Every filter is checked against the new folders.
- **A user-facing string built from the crate or package name** (version banner, `--version`, user agent of a request). It shows `briareu` after the change.

## Approach

One change, invisible except for names. After it:

- The desktop app opens a window titled "Briareu". The sidebar brand reads "Briareu" with a "B" mark. Its data lives under `dev.briareu.desktop`.
- `briareu --help`, `briareu run`, `briareu list`, `briareu show`, `briareu log` work as `orquestra ...` did.
- A new orchestration creates `briareu/...` branches. The leader and the workers see the `briareu` MCP server.
- A check over the repository finds "orquestra" only where rule 12 keeps it (closed dated records), in the codename note itself, and in the Portuguese word "orquestração".

The real check closes it: the full test suite, the desktop app started in the WebView, and one real orchestration with a leader (Claude Code, haiku) that creates `briareu/*` branches and calls `mcp__briareu__*` tools.

## Risks & mitigations

- **A missed occurrence.** Rule 2 is checked by a repository-wide search with an explicit list of allowed matches, run before and after the real check.
- **Merge conflicts with in-flight work.** The rename lands between phase 2a steps, as one change.
- **Re-recorded fixtures fail for reasons other than the name.** Recorded with the same Claude Code version when possible. Otherwise each difference is handled as a contract change (edge cases).
- **CI that silently stops running.** Path filters and `-p` flags are checked, and both workflows run on the change before it is called done.

## Open questions

None open. The license stays a separate open question in `OPEN_QUESTIONS.md`.
