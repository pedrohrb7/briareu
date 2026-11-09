# The CLI reports an error when its output is piped into a command that stops reading

- **Status:** Open
- **Reported:** 2026-11-08
- **Severity:** low
- **Environment:** local, headless CLI (`briareu`), Linux

## Steps to reproduce

1. Run any orchestration headless so a data directory has one, for example `briareu run orchestration.json --data-dir /tmp/orq-data` (the step 17 headless scenario).
2. `briareu show <short id> --data-dir /tmp/orq-data | head -5`

## Expected behavior

The first five lines, and nothing else: the reader went away on purpose, which is not an error. In a script with `set -o pipefail`, the pipeline does not fail because of `head`.

## Actual behavior

The five lines, then `briareu: cannot write the output: Broken pipe (os error 32)` on stderr, and exit code 4 (internal error).

## Root cause

Rust ignores `SIGPIPE`, so a write to a closed pipe returns `EPIPE`. `CliError::Output` (`crates/briareu-cli/src/error.rs`) treats every output error alike: it reports it and maps it to `EXIT_INTERNAL`.

## Fix

Not fixed yet. Suggested: when the `io::Error` kind is `BrokenPipe`, print nothing and exit 0 for `list`, `show`, `log` and `replay`, as tools such as ripgrep do. Decide separately what `run` does when its reader goes away mid-run: it should still stop the workers (they end `interrupted`) and exit like an interrupted run. Add a CLI test that closes the read end of stdout early.
