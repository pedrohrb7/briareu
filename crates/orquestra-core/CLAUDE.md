# CLAUDE.md - orquestra-core

Project-wide conventions are in the root `CLAUDE.md`; this file covers working in the core crates (`orquestra-core` and `orquestra-cli`).

## Conventions

- No Tauri, no UI types. If the desktop shell needs something, expose it from the core and wrap it in `src-tauri/`.
- `event.rs` is the provider-neutral vocabulary. A new event kind must make sense for every provider; provider details stay inside the adapter.
- One module per CLI under `adapter/`. An adapter only builds the launch (`LaunchSpec`) and parses lines (`StreamParser`). Spawning, cancelling, storing and batching belong to the runner and orchestrator, not to adapters.
- Parsers tolerate change: unknown line types and unknown fields yield nothing, never an error. A known line type with an unexpected shape is a `ParseError`, so format drift is visible.
- Wire structs (the CLI's JSON) are private to their adapter and separate from canonical types, even when they look alike.
- Errors: `thiserror` enums in library code. No `unwrap` or `expect` outside tests and `main`, except to document a real invariant.
- `unsafe` is forbidden workspace-wide.

## Testing

- Unit tests in `#[cfg(test)]` modules next to the code (launch specs, edge cases with small inline JSON).
- Integration tests in `tests/` use only the public API, against real recorded streams in `tests/fixtures/<provider>/`. Record new ones as described in `docs/concepts/agent-cli-contracts.md`; never hand-write a fixture that claims to be real output.
- `crates/orquestra-cli/tests/` runs the real binary end to end.

## Gotchas

- Claude Code's `result.is_error` can be true while `subtype` is `"success"`; always use `is_error`.
- Usage on `assistant` lines is not final; only the `result` line has totals.
- `serde_json` needs the `float_roundtrip` feature (enabled in the workspace) or costs parse one unit in the last place off.
- Workers must not see the user's global Claude Code config: keep the isolation flags in `launch_spec` and the test that asserts them.

## Reference

`docs/concepts/architecture.md` · `docs/concepts/agent-cli-contracts.md` · root `CONSTRAINTS.md`
