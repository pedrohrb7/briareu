//! Every scenario option, exercised through the real binary.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const FAKE_AGENT: &str = env!("CARGO_BIN_EXE_orquestra-fake-agent");

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../orquestra-core/tests/fixtures/claude_code")
        .join(name)
}

fn spawn(scenario: &Value, cwd: &Path, args: &[&str]) -> Child {
    let mut child = Command::new(FAKE_AGENT)
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("fake agent starts");
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(scenario.to_string().as_bytes()).unwrap();
    drop(stdin);
    child
}

fn run(scenario: &Value) -> Output {
    let dir = tempfile::tempdir().unwrap();
    spawn(scenario, dir.path(), &[]).wait_with_output().unwrap()
}

fn stdout_lines(output: &Output) -> Vec<&[u8]> {
    output
        .stdout
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .collect()
}

#[test]
fn replays_a_fixture_byte_for_byte() {
    let path = fixture("write_edit.jsonl");

    let output = run(&json!({ "fixture": path }));

    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, std::fs::read(path).unwrap());
}

#[test]
fn waits_between_fixture_lines() {
    let path = fixture("bash_tool.jsonl");
    let lines = std::fs::read_to_string(&path).unwrap().lines().count();
    let started = Instant::now();

    let output = run(&json!({ "fixture": path, "delay_ms": 30 }));

    assert!(output.status.success());
    let expected = Duration::from_millis(30 * (lines as u64 - 1));
    assert!(started.elapsed() >= expected, "{:?}", started.elapsed());
}

#[test]
fn writes_raw_and_huge_lines_before_the_fixture() {
    let output = run(&json!({
        "stdout_before": ["not json", "<bytes:ff fe>"],
        "huge_line_bytes": 1_000_000,
        "fixture": fixture("model_error.jsonl"),
    }));

    let lines = stdout_lines(&output);
    assert_eq!(lines[0], b"not json");
    assert_eq!(lines[1], [0xff, 0xfe]);
    assert_eq!(lines[2].len(), 1_000_000);
    assert!(lines[3].starts_with(br#"{"type":"system""#));
}

#[test]
fn writes_stderr_lines_and_exits_with_the_requested_code() {
    let output = run(&json!({ "stderr": ["warning: one", "warning: two"], "exit_code": 7 }));

    assert_eq!(output.status.code(), Some(7));
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "warning: one\nwarning: two\n"
    );
    assert!(output.stdout.is_empty());
}

#[test]
fn echoes_its_arguments_and_the_brief_size() {
    let dir = tempfile::tempdir().unwrap();
    let scenario = json!({ "echo_invocation": true });

    let output = spawn(&scenario, dir.path(), &["--print", "--model=haiku"])
        .wait_with_output()
        .unwrap();

    let stderr = String::from_utf8(output.stderr).unwrap();
    let echoed = stderr
        .strip_prefix("fake-agent-invocation ")
        .expect("invocation line first");
    let invocation: Value = serde_json::from_str(echoed.trim_end()).unwrap();
    assert_eq!(invocation["args"], json!(["--print", "--model=haiku"]));
    assert_eq!(invocation["stdin_bytes"], scenario.to_string().len());
}

#[test]
fn writes_files_without_any_stdout_and_can_commit_them() {
    let dir = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .args(args)
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    git(&["init", "--quiet"]);
    git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit",
        "--quiet",
        "--allow-empty",
        "-m",
        "init",
    ]);
    let scenario = json!({
        "write_files": [{ "path": "src/out.txt", "content": "hello" }],
        "commit": true,
    });

    let output = spawn(&scenario, dir.path(), &[])
        .wait_with_output()
        .unwrap();

    assert!(output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("src/out.txt")).unwrap(),
        "hello"
    );
    assert_eq!(
        git(&["log", "--format=%s", "-1"]).trim(),
        "fake agent commit"
    );
    assert!(git(&["status", "--porcelain"]).is_empty());
}

#[test]
fn rejects_a_brief_that_is_not_a_scenario() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new(FAKE_AGENT)
        .current_dir(dir.path())
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"Add a test for the parser")
        .unwrap();

    let output = child.wait_with_output().unwrap();

    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("not a scenario"));
}

#[test]
fn a_missing_fixture_fails_with_exit_code_3() {
    let output = run(&json!({ "fixture": "/nonexistent/stream.jsonl" }));

    assert_eq!(output.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&output.stderr).contains("cannot read fixture"));
}

#[test]
fn hangs_until_killed() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = spawn(&json!({ "hang": true }), dir.path(), &[]);

    thread::sleep(Duration::from_millis(300));
    assert!(child.try_wait().unwrap().is_none(), "still running");

    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
}

#[cfg(unix)]
fn send_signal(pid: u32, signal: &str) {
    let status = Command::new("kill")
        .args([&format!("-{signal}"), &pid.to_string()])
        .status()
        .unwrap();
    assert!(status.success());
}

#[cfg(unix)]
#[test]
fn sigterm_stops_a_hanging_agent_unless_it_ignores_it() {
    use std::os::unix::process::ExitStatusExt;

    let dir = tempfile::tempdir().unwrap();

    let mut polite = spawn(&json!({ "hang": true }), dir.path(), &[]);
    thread::sleep(Duration::from_millis(200));
    send_signal(polite.id(), "TERM");
    assert_eq!(polite.wait().unwrap().signal(), Some(15));

    let mut stubborn = spawn(
        &json!({ "hang": true, "ignore_term": true }),
        dir.path(),
        &[],
    );
    thread::sleep(Duration::from_millis(200));
    send_signal(stubborn.id(), "TERM");
    thread::sleep(Duration::from_millis(300));
    assert!(
        stubborn.try_wait().unwrap().is_none(),
        "SIGTERM was ignored"
    );
    stubborn.kill().unwrap();
    assert_eq!(stubborn.wait().unwrap().signal(), Some(9));
}

#[cfg(unix)]
#[test]
fn a_background_child_keeps_stdout_open_after_the_agent_exits() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = spawn(
        &json!({ "spawn_background_child": true, "stdout_before": ["first"] }),
        dir.path(),
        &[],
    );
    let mut stdout = agent.stdout.take().unwrap();
    let mut stderr = BufReader::new(agent.stderr.take().unwrap());

    assert!(agent.wait().unwrap().success());
    let mut line = String::new();
    stderr.read_line(&mut line).unwrap();
    let pid: u32 = line
        .trim()
        .strip_prefix("fake-agent-background-child ")
        .expect("child pid line")
        .parse()
        .unwrap();

    let (done, eof) = mpsc::channel();
    thread::spawn(move || {
        let mut all = Vec::new();
        stdout.read_to_end(&mut all).unwrap();
        done.send(all).unwrap();
    });
    assert!(
        eof.recv_timeout(Duration::from_millis(400)).is_err(),
        "stdout must stay open while the child lives"
    );

    send_signal(pid, "KILL");
    let all = eof
        .recv_timeout(Duration::from_secs(5))
        .expect("stdout closes once the child is gone");
    assert_eq!(all, b"first\n");
}
