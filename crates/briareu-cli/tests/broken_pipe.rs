//! Regression: a closed stdout pipe (`briareu ... | head -1`) is not an error. The read
//! commands exit 0 silently; a run stops its workers like Ctrl-C and exits 130.

#[path = "../../briareu-core/tests/support/mod.rs"]
mod support;

mod cli_support;

use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use briareu_core::api::WorkerState;
use cli_support::{Env, fixture_task, hanging_task, text};
use serde_json::json;

const TIMEOUT: Duration = Duration::from_secs(30);

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../briareu-core/tests/fixtures/claude_code")
        .join(name)
}

/// Runs the command with a stdout whose reader is already closed. Killed after [`TIMEOUT`]
/// so a regression can never hang the suite.
fn run_with_closed_stdout(mut command: Command) -> Output {
    let (reader, writer) = std::io::pipe().expect("pipe");
    drop(reader);
    let mut child = command
        .stdout(writer)
        .stderr(Stdio::piped())
        .spawn()
        .expect("briareu can be started");
    let deadline = Instant::now() + TIMEOUT;
    while child.try_wait().expect("wait").is_none() {
        if Instant::now() >= deadline {
            child.kill().ok();
            let output = child.wait_with_output().expect("output");
            panic!(
                "briareu hung on a closed stdout\nstderr:\n{}",
                text(&output.stderr)
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    child.wait_with_output().expect("output")
}

fn assert_silent_success(output: &Output) {
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr:\n{}",
        text(&output.stderr)
    );
    assert_eq!(text(&output.stderr), "", "stderr must be empty");
}

/// An environment with one finished orchestration: (env, short id, worker id).
fn finished() -> (Env, String, String) {
    let env = Env::new();
    let file = env.orchestration(&[fixture_task("t", "write_edit.jsonl", json!({}))]);
    let run = env.run(&file, &[]);
    cli_support::assert_success(&run);
    let detail = env.only_orchestration();
    let short = detail.summary.short_id.clone();
    let worker = detail.workers[0].id.to_string();
    (env, short, worker)
}

#[test]
fn replay_with_a_closed_stdout_exits_zero_and_silent() {
    let path = fixture("leader_multi_turn.jsonl");
    let mut command = cli_support::bare();
    command
        .args(["replay", "--provider", "claude-code"])
        .arg(path);

    let output = run_with_closed_stdout(command);

    assert_silent_success(&output);
}

#[test]
fn list_with_a_closed_stdout_exits_zero_and_silent() {
    let (env, _, _) = finished();

    let output = run_with_closed_stdout(env.briareu(&["list"]));

    assert_silent_success(&output);
}

#[test]
fn list_json_with_a_closed_stdout_exits_zero_and_silent() {
    let (env, _, _) = finished();

    let output = run_with_closed_stdout(env.briareu(&["list", "--json"]));

    assert_silent_success(&output);
}

#[test]
fn show_with_a_closed_stdout_exits_zero_and_silent() {
    let (env, short, _) = finished();

    let output = run_with_closed_stdout(env.briareu(&["show", &short]));

    assert_silent_success(&output);
}

#[test]
fn log_with_a_closed_stdout_exits_zero_and_silent() {
    let (env, _, worker) = finished();

    let output = run_with_closed_stdout(env.briareu(&["log", &worker]));

    assert_silent_success(&output);
}

const CLOSED_NOTICE: &str =
    "briareu: output closed; running workers were stopped and are marked interrupted";

fn assert_workers_interrupted(env: &Env) {
    let detail = env.only_orchestration();
    assert!(
        !detail.workers.is_empty()
            && detail
                .workers
                .iter()
                .all(|worker| worker.state == WorkerState::Interrupted),
        "workers: {:?}",
        detail.workers.iter().map(|w| &w.state).collect::<Vec<_>>()
    );
}

#[test]
fn run_with_a_closed_stdout_stops_the_workers_and_exits_130() {
    for extra in [&["--json"][..], &[][..]] {
        let env = Env::new();
        let file = env.orchestration(&[hanging_task("Stuck")]);

        let output = run_with_closed_stdout(env.run_command(&file, extra));

        let stderr = text(&output.stderr);
        assert_eq!(
            output.status.code(),
            Some(130),
            "{extra:?}\nstderr:\n{stderr}"
        );
        assert_eq!(
            stderr.trim_end_matches('\n'),
            CLOSED_NOTICE,
            "{extra:?}: stderr must be exactly the one notice line"
        );
        assert_workers_interrupted(&env);
    }
}

#[test]
fn run_with_a_closed_stdout_and_stderr_exits_130_without_panicking() {
    for extra in [&["--json"][..], &[][..]] {
        let env = Env::new();
        let file = env.orchestration(&[hanging_task("Stuck")]);
        let mut command = env.run_command(&file, extra);
        // Both streams are the same pipe whose reader is gone.
        let (reader, writer) = std::io::pipe().expect("pipe");
        drop(reader);
        let writer_err = writer.try_clone().expect("clone");
        let mut child = command
            .stdout(writer)
            .stderr(writer_err)
            .spawn()
            .expect("briareu can be started");
        drop(command);
        let deadline = Instant::now() + TIMEOUT;
        let status = loop {
            if let Some(status) = child.try_wait().expect("wait") {
                break status;
            }
            if Instant::now() >= deadline {
                child.kill().ok();
                child.wait().ok();
                panic!("briareu hung on closed stdout and stderr {extra:?}");
            }
            std::thread::sleep(Duration::from_millis(20));
        };

        assert_eq!(status.code(), Some(130), "{extra:?}");
        assert_workers_interrupted(&env);
    }
}
