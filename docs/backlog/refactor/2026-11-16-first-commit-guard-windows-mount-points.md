# Detect Windows volume mount points as drive roots in the first commit guard

- **Status:** Proposed
- **Opened:** 2026-11-16
- **Scope:** `crates/briareu-core/src/first_commit/guard.rs`

## Motivation

A folder that is a Windows volume mount point is not recognized as a drive root, so the first commit guard does not refuse it. Source: apply-to-my-folder task 36 review, user decision.

## Current state

Detection is path-only. Real detection needs windows-sys and an unsafe block, and the workspace forbids unsafe.

## Proposed change

Needs a decision (a safe alternative, or an explicit unsafe exception) and probably a spec.

## Risks

An unsafe exception widens the workspace's unsafe policy.

## Out of scope

Other guard checks.
