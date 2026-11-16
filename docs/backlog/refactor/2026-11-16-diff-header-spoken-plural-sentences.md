# Build the diff header spoken text from whole plural sentences

- **Status:** Proposed
- **Opened:** 2026-11-16
- **Scope:** `src/components/diff/messages.ts`

## Motivation

Sentences built from fragments do not pluralize or translate well. Source: apply-to-my-folder complementary review fixes (task 31), frontend-react.

## Current state

`headerSpoken` builds "{n} removed" from fragments.

## Proposed change

Use whole plural sentences per count.

## Risks

Screen reader wording changes; update the tests.

## Out of scope

Other messages.
