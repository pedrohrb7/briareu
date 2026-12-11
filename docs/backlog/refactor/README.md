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
| [Detect Windows volume mount points as drive roots in the first commit guard](2026-11-16-first-commit-guard-windows-mount-points.md) | Proposed |
| [Remove the unused .warning class in ApplyDialog.module.css](2026-11-16-apply-dialog-unused-warning-class.md) | Proposed |
| [Build the diff header spoken text from whole plural sentences](2026-11-16-diff-header-spoken-plural-sentences.md) | Proposed |
| [Audit the crates added by apply-to-my-folder and trace the first commit Tauri commands](2026-11-16-audit-new-crates-and-first-commit-commands.md) | Proposed |
| [Re-verify the Claude Code Launch and Stream-format contracts on the newer version](2026-11-16-reverify-claude-code-contracts-on-newer-version.md) | Proposed |
| [Run a worker's done checks in Briareu instead of ad hoc shell scripts](2026-11-10-worker-done-checks-run-by-briareu.md) | Proposed (after v1) |
| [Share the claude_config_dir resolution between the CLI and the desktop shell](2026-11-18-claude-config-dir-duplicated-cli-and-shell.md) | Proposed |
| [Split the frontend index bundle that Vite warns about](2026-11-18-frontend-bundle-over-500kb.md) | Proposed |
| [Keep the UI mockups prototype out of the app lint run](2026-12-11-eslint-lints-ui-mockups-prototype.md) | Done |
