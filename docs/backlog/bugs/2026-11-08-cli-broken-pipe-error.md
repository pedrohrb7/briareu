# The CLI reports an error when its output is piped into a command that stops reading

- **Status:** Fixed (2026-11-12)
- **Reported:** 2026-11-08
- **Severity:** low
- **Environment:** local, headless CLI (`briareu`), Linux

## Steps to reproduce

Reproduced 2026-11-12: `briareu replay --provider claude-code crates/briareu-core/tests/fixtures/claude_code/leader_multi_turn.jsonl | head -1` printed `briareu: Broken pipe (os error 32)` and exited 1 (replay's own error path).

1. Run any orchestration headless so a data directory has one, for example `briareu run orchestration.json --data-dir /tmp/orq-data` (the step 17 headless scenario).
2. `briareu show <short id> --data-dir /tmp/orq-data | head -5`

## Expected behavior

The first five lines, and nothing else: the reader went away on purpose, which is not an error. In a script with `set -o pipefail`, the pipeline does not fail because of `head`.

## Actual behavior

The five lines, then `briareu: cannot write the output: Broken pipe (os error 32)` on stderr, and exit code 4 (internal error). `list`, `show` and `log` print `cannot write the output: Broken pipe (os error 32)` and exit 4; `replay` prints `briareu: Broken pipe (os error 32)` and exits 1.

## Root cause

Rust ignores `SIGPIPE`, so a write to a closed pipe returns `EPIPE`. `CliError::Output` (`crates/briareu-cli/src/error.rs`) treats every output error alike: it reports it and maps it to `EXIT_INTERNAL`.

## Fix

Fixed 2026-11-12; validated by the user on their local run on 2026-11-12.

- `CliError::OutputClosed`, produced by a manual `From<io::Error>` that matches `BrokenPipe` only. Other write errors keep their message and exit 4.
- `list`, `show`, `log` and `replay` exit 0 silently, in human and `--json` modes.
- `run`, `lead` and `resume` behave like Ctrl-C while work can still run: shutdown stops the leader and workers (marked interrupted), one stderr notice `briareu: output closed; running workers were stopped and are marked interrupted`, the `briareu resume <id>` hint for `lead` and `resume`, exit 130. If the work (including a leader orchestration's clean-up) had already ended, they finish with their normal code.
- All stderr writes go through a `notice()` helper that ignores write errors, so a closed stderr never panics (no `eprintln!`/`println!`/`print!` left in the CLI). SIGPIPE stays ignored.
- `--help` and the README.md exit code tables updated.
- Files: `crates/briareu-cli/src/error.rs`, `src/commands/replay.rs`, `src/commands/run.rs`, `src/leader/mod.rs`, `src/main.rs`, `README.md`.
- Regression tests: `crates/briareu-cli/tests/broken_pipe.rs` (replay, list, list --json, show, log exit 0 silent; run exits 130 with the exact notice in both modes; run with stdout and stderr closed exits 130 without panicking), `crates/briareu-cli/tests/lead.rs` (lead and resume with a closed stdout exit 130 with the resume hint), unit tests in `error.rs`, `run.rs` and `leader/mod.rs`.
- After the fix the same replay command prints nothing on stderr and exits 0.
