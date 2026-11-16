# Re-verify the Claude Code Launch and Stream-format contracts on the newer version

- **Status:** Proposed
- **Opened:** 2026-11-16
- **Scope:** `docs/concepts/agent-cli-contracts.md` (Claude Code section, Launch and Stream-format items) and the fixtures in `crates/briareu-core/tests/fixtures/` that those items rely on
- **Source:** documentation pass of 2026-11-16 (docs-writer), feature `apply-to-my-folder`

## Motivation

The contracts file is the reference for how workers are launched and how their output is parsed. Its Claude Code section opens with "Verified locally with Claude Code 2.1.319" (line 9), while later sections were verified on 2.1.323 and 2.1.325. A reader cannot tell whether the older Launch and Stream-format facts still hold on the version now in use.

## Current state

- Line 9: Launch and Stream-format items say 2.1.319.
- Hooks, deny rules, write block, auto mode and sandbox (lines 5 and 88): verified on 2.1.323 and 2.1.325.
- The older items were not re-run on the newer version. Only the numbers and shapes recorded under 2.1.319 are documented.

## Proposed change

Re-record the Launch and Stream-format items on the installed Claude Code version, following the recording steps in `docs/concepts/agent-cli-contracts.md`. Then update the version line, the "Last verified" date and any fixture or test that takes recorded values. If nothing changed, only the version statement moves.

## Risks

- Small cost for the haiku probe runs.
- A changed stream shape would need adapter and fixture updates, so the work may grow into a code change.

## Out of scope

The newer-version items (hooks, write block, sandbox, auto mode), which are already verified on 2.1.323 and 2.1.325.
