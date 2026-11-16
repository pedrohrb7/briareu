# Audit the crates added by apply-to-my-folder and trace the first commit Tauri commands

- **Status:** Proposed
- **Opened:** 2026-11-16
- **Scope:** `process-wrap` and `sha2` dependencies; the Tauri commands and capabilities exposing make_first_commit and preview_first_commit (`src-tauri/`)

## Motivation

Source: apply-to-my-folder security review. Two gaps were left open.

## Current state

cargo-audit is not installed, so the new Rust crates were not audited. The Tauri commands and capabilities that expose make_first_commit and preview_first_commit were not traced in review (no src-tauri change in the feature).

## Proposed change

Install cargo-audit and run it (dep-audit skill), then trace those commands and capabilities in a security review.

## Risks

None; read-only work.

## Out of scope

Upgrading dependencies.
