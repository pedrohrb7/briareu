# Share the claude_config_dir resolution between the CLI and the desktop shell

- **Status:** Proposed
- **Opened:** 2026-11-18
- **Scope:** `crates/briareu-cli/src/session.rs`, `src-tauri/src/lib.rs`, `crates/briareu-core/`

## Motivation

Duplicated code, tests included. Source: agent-configuration review round 2, code-reviewer. Low priority.

## Current state

`claude_config_dir` resolution (env `CLAUDE_CONFIG_DIR`, else `<home>/.claude`, relative paths refused) is copied word for word in both files.

## Proposed change

A shared core helper that takes the values as arguments (env value, home), used by both. Needs a spec only if the signature is contested.

## Risks

The core must stay free of Tauri and of direct env reads in the helper, hence the arguments.

## Out of scope

Other path resolution.
