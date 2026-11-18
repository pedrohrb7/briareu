//! Helpers of the end-to-end tests: a real git repository, a data directory, orchestration
//! files whose briefs are fake agent scenarios, and the real `briareu` binary.
//! Include with `mod support; mod cli_support;`.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use briareu_core::api::{
    LogEntryView, OrchestrationDetail, OrchestrationList, StreamMessage, WorkerId,
};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::support::fake_agent::{claude_fixture, fake_agent};
use crate::support::repo::{TempRepo, temp_repo};

/// Generous: the tests wait for conditions, never for a fixed time.
pub const WAIT: Duration = Duration::from_secs(60);

pub struct Env {
    pub data: TempDir,
    pub repo: TempRepo,
    pub files: TempDir,
}

impl Env {
    pub fn new() -> Self {
        Self {
            data: tempfile::tempdir().expect("data dir"),
            repo: temp_repo(),
            files: tempfile::tempdir().expect("scratch dir"),
        }
    }

    pub fn data_dir(&self) -> PathBuf {
        self.data.path().canonicalize().expect("data dir exists")
    }

    /// The `briareu` binary with the data directory and the fake agent as the CLI.
    pub fn briareu(&self, args: &[&str]) -> Command {
        let mut command = bare();
        command.args(args).arg("--data-dir").arg(self.data.path());
        command
    }

    pub fn run_command(&self, file: &Path, extra: &[&str]) -> Command {
        let mut command = self.briareu(&["run", &file.display().to_string()]);
        command
            .args(extra)
            .arg("--claude-program")
            .arg(fake_agent());
        command
    }

    /// Runs the orchestration to the end and returns the finished process output.
    pub fn run(&self, file: &Path, extra: &[&str]) -> Output {
        output(self.run_command(file, extra))
    }

    /// Writes an orchestration file for this repository.
    pub fn orchestration(&self, tasks: &[Value]) -> PathBuf {
        self.orchestration_with(json!({}), tasks)
    }

    pub fn orchestration_with(&self, extra: Value, tasks: &[Value]) -> PathBuf {
        let mut body = json!({
            "goal": "an end to end goal",
            "repo_path": self.repo.path().display().to_string(),
            "concurrency": 2,
            "tasks": tasks,
        });
        if let (Some(body), Some(extra)) = (body.as_object_mut(), extra.as_object()) {
            body.extend(extra.clone());
        }
        let path = self.files.path().join("orchestration.json");
        std::fs::write(&path, body.to_string()).expect("orchestration file");
        path
    }

    pub fn list(&self) -> OrchestrationList {
        let output = output(self.briareu(&["list", "--json"]));
        assert_success(&output);
        serde_json::from_slice(&output.stdout).expect("list --json prints an OrchestrationList")
    }

    /// The only orchestration of the data directory, with its workers.
    pub fn only_orchestration(&self) -> OrchestrationDetail {
        let list = self.list();
        assert_eq!(list.items.len(), 1);
        self.show(&list.items[0].id.to_string())
    }

    pub fn show(&self, id: &str) -> OrchestrationDetail {
        let output = output(self.briareu(&["show", id, "--json"]));
        assert_success(&output);
        serde_json::from_slice(&output.stdout).expect("show --json prints an OrchestrationDetail")
    }

    pub fn log_entries(&self, worker: WorkerId) -> Vec<LogEntryView> {
        let output = output(self.briareu(&["log", &worker.to_string(), "--json"]));
        assert_success(&output);
        lines(&output.stdout)
            .iter()
            .map(|line| serde_json::from_str(line).expect("a LogEntryView per line"))
            .collect()
    }
}

/// A scenario as a brief: in the fenced block Briareu's footer leaves intact (every worker's
/// brief now ends with notes, so the whole text is no longer JSON).
pub fn fenced(scenario: &Value) -> String {
    format!("```fake-agent-scenario\n{scenario}\n```")
}

/// The folder every spawned `briareu` takes its workers' private temporary folders from, so no
/// test writes under the real home. Inside cargo's per-package scratch folder.
pub fn tmp_root() -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("briareu-tmp-root")
}

/// The folder every spawned `briareu` takes as the user's Claude Code folder, so no test reads
/// the real `~/.claude`.
pub fn claude_config_dir() -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("briareu-claude-config")
}

/// The binary without any data directory argument, and without the variable the tests must
/// never inherit. `BRIAREU_TMP_ROOT` always points at [`tmp_root`].
pub fn bare() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_briareu"));
    command
        .env_remove("BRIAREU_DATA_DIR")
        .env("BRIAREU_TMP_ROOT", tmp_root())
        .env("CLAUDE_CONFIG_DIR", claude_config_dir())
        .stdin(Stdio::null());
    command
}

/// Runs the command, waits for it and captures its output.
pub fn output(mut command: Command) -> Output {
    command.output().expect("briareu can be started")
}

pub fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

pub fn lines(bytes: &[u8]) -> Vec<String> {
    text(bytes).lines().map(str::to_owned).collect()
}

pub fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "exit {:?}\nstdout:\n{}\nstderr:\n{}",
        output.status.code(),
        text(&output.stdout),
        text(&output.stderr)
    );
}

pub fn assert_exit(output: &Output, code: i32) {
    assert_eq!(
        output.status.code(),
        Some(code),
        "stdout:\n{}\nstderr:\n{}",
        text(&output.stdout),
        text(&output.stderr)
    );
}

/// A task that replays a recorded fixture, with extra scenario fields.
pub fn fixture_task(title: &str, fixture: &str, extra: Value) -> Value {
    let mut scenario = json!({ "fixture": claude_fixture(fixture) });
    if let (Some(scenario), Some(extra)) = (scenario.as_object_mut(), extra.as_object()) {
        scenario.extend(extra.clone());
    }
    task(title, &scenario)
}

/// A task whose brief is a fake agent scenario.
pub fn task(title: &str, scenario: &Value) -> Value {
    json!({ "title": title, "brief": fenced(scenario) })
}

/// A task that replays a fixture and then hangs until killed.
pub fn hanging_task(title: &str) -> Value {
    fixture_task(title, "write_edit.jsonl", json!({ "hang": true }))
}

/// Polls until `check` returns a value, failing after [`WAIT`].
pub fn wait_for<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Every stdout line as a stream message; panics on a line that is not one.
pub fn stream_messages(stdout: &[u8]) -> Vec<StreamMessage> {
    lines(stdout)
        .iter()
        .map(|line| {
            serde_json::from_str(line)
                .unwrap_or_else(|error| panic!("not a StreamMessage ({error}): {line}"))
        })
        .collect()
}

/// `git` in the repository, as one string of stdout.
pub fn git_state(repo: &TempRepo) -> [String; 4] {
    [
        repo.git(&["rev-parse", "HEAD"]),
        repo.git(&["symbolic-ref", "--short", "HEAD"]),
        repo.git(&["ls-files", "--stage"]),
        repo.git(&["status", "--porcelain", "--untracked-files=all"]),
    ]
}

#[cfg(target_os = "linux")]
fn is_zombie(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .map(|stat| {
            stat.rsplit(')')
                .next()
                .unwrap_or("")
                .trim_start()
                .starts_with('Z')
        })
        .unwrap_or(true)
}

/// Whether the process exists and is not a zombie (Linux). Elsewhere: whether it exists.
#[cfg(unix)]
pub fn process_alive(pid: u32) -> bool {
    use nix::sys::signal::kill;
    use nix::unistd::Pid;
    let Ok(raw) = i32::try_from(pid) else {
        return false;
    };
    if kill(Pid::from_raw(raw), None).is_err() {
        return false;
    }
    #[cfg(target_os = "linux")]
    if is_zombie(pid) {
        return false;
    }
    true
}

/// The pid the runner recorded for a worker's process.
pub fn spawned_pid(entries: &[LogEntryView]) -> Option<u32> {
    use briareu_core::api::{EntryBody, RunnerRecord};
    entries.iter().find_map(|entry| match &entry.body {
        EntryBody::Runner {
            record: RunnerRecord::Spawned { pid, .. },
        } => Some(*pid),
        _ => None,
    })
}
