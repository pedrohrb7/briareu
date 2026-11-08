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
- `store/` is the only code that touches SQLite. One writer thread (`orquestra-writer`) owns the write connection and assigns `line_seq`, per-worker `seq` and the global event id; nothing else writes. The thread never uses a tokio runtime (`blocking_recv` plus `try_recv`), so the store works under any runtime flavor. Schema changes are new numbered files in `store/migrations/` appended to `MIGRATIONS`; never edit a shipped one. The `store` tests are unit tests in `store/tests.rs` because the module is crate-private.
- `rusqlite` is pinned to 0.40.x because `rusqlite_migration` 2.6.0 depends on it; move both together.
- Every change to a worker or orchestration row is written together with at least one log entry, and sets the row's `last_event_id` to it. Cursor catch-up (and so remote mode) depends on it: a row change without an entry is invisible to a client resubscribing from a cursor.
- `orchestrator/` is the engine `api/` wraps (crate-private; only `api` is public besides `adapter` and `event`). It spawns nothing but runner tasks, on the `Handle` it is given, and writes only through the store's sender. A queued worker is claimed in memory (`registry::WorkerSlot`): exactly one of the dispatcher (`claim_start`) and cancel, shutdown or the repository check (`claim_settle`) may write its next transition, because `starting -> cancelled` is also legal in the state table. Never hold the registry's `std::sync::Mutex` across an await.
- A store lock can stay held for a few milliseconds after the `Store` was dropped when the same process spawns children concurrently (a fork duplicates the lock descriptor until its exec). `Store::open` therefore retries the lock for 250 ms before reporting `AlreadyRunning`; tests that reopen a data directory right after a shutdown rely on it.
- `api/` is the only way a client reaches the core. Its types are the wire messages of any transport: keep them plain and stable, with JSON round-trip tests. A summary aggregates its workers, so its `last_event_id` is the newest of the orchestration row and its workers, and subscriptions recompute the summary of every orchestration with a changed worker (the store's `CommittedBatch` only lists rows that changed themselves). Internal types shown to clients (ids, states, `EntryBody`) are `pub` inside crate-private modules and re-exported by `api`. The `api_*` integration tests use `tests/api_support/` (not `tests/support/`, which the lib also compiles).
- Every type that crosses the Tauri bridge derives `ts_rs::TS` with `#[ts(export)]`. After changing one, run `cargo test -p orquestra-core export_bindings` and commit `src/bindings/`; CI fails otherwise. `u64` becomes `number` through `TS_RS_LARGE_INT` in `.cargo/config.toml`, so no per-field attribute is needed.

## Testing

- Unit tests in `#[cfg(test)]` modules next to the code (launch specs, edge cases with small inline JSON).
- Integration tests in `tests/` use only the public API, against real recorded streams in `tests/fixtures/<provider>/`. Record new ones as described in `docs/concepts/agent-cli-contracts.md`; never hand-write a fixture that claims to be real output.
- Tests that need a process never call the real CLI. They point the adapter at `crates/orquestra-fake-agent` (`ClaudeCodeAdapter::with_program(fake_agent())`) and send a JSON scenario as the brief: a fixture to replay, delays, extra or invalid lines, file writes and commits, hanging, ignoring SIGTERM, a background child holding the pipes, the exit code, and an echo of the arguments. Since phase 2a it also plays scripted sessions: `steps` (`wait`, `call`, `say`, `end_turn`, `exit`, `hang`) over multi-turn stream-json stdin (`--input-format=stream-json`), an MCP client for `--mcp-config=<file>` (tool calls, progress, `mcp_token_override`, `mcp_origin`) and `--resume=<id>` with `session_id` and `state_dir`. The scenario then goes in a fenced `fake-agent-scenario` block of the first message instead of being the whole stdin, and a `wait` never matches that block. The scenario fields are documented in `crates/orquestra-fake-agent/src/main.rs`; `tests/fake_agent_templates.rs` checks its output lines against the recordings.
- Shared helpers live in `tests/support/`: `fake_agent()` builds and locates the binary (once per test process, same cargo and target dir), `claude_fixture(name)`, and `temp_repo()` (a git repository with one commit, identity set per command). Other crates include them with `#[path = "../../orquestra-core/tests/support/mod.rs"] mod support;`.
- `crates/orquestra-cli/tests/` runs the real binary end to end.

## Gotchas

- Claude Code's `result.is_error` can be true while `subtype` is `"success"`; always use `is_error`.
- Usage on `assistant` lines is not final; only the `result` line has totals.
- `serde_json` needs the `float_roundtrip` feature (enabled in the workspace) or costs parse one unit in the last place off.
- Workers must not see the user's global Claude Code config: keep the isolation flags in `launch_spec` and the test that asserts them.

## Reference

`docs/concepts/architecture.md` · `docs/concepts/agent-cli-contracts.md` · root `CONSTRAINTS.md`
