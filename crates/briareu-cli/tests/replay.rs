//! End-to-end: run the real `briareu` binary on recorded streams.

use std::path::PathBuf;
use std::process::Command;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../briareu-core/tests/fixtures/claude_code")
        .join(name)
}

fn briareu(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_briareu"))
        .args(args)
        .output()
        .expect("briareu runs")
}

#[test]
fn replay_prints_one_json_event_per_line() {
    let path = fixture("write_edit.jsonl");

    let output = briareu(&[
        "replay",
        "--provider",
        "claude-code",
        path.to_str().unwrap(),
    ]);

    assert!(output.status.success(), "{output:?}");
    let kinds: Vec<String> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| {
            let event: serde_json::Value = serde_json::from_str(line).expect("valid JSON line");
            event["kind"].as_str().unwrap().to_owned()
        })
        .filter(|kind| kind != "usage")
        .collect();
    assert_eq!(
        kinds,
        [
            "session_started",
            "config_loaded",
            "tool_call",
            "tool_result",
            "file_changed",
            "tool_call",
            "tool_result",
            "file_changed",
            "message",
            "completed",
        ]
    );
}

#[test]
fn replay_reports_bad_lines_keeps_going_and_fails() {
    let dir = std::env::temp_dir().join(format!("briareu-replay-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("broken.jsonl");
    let mut content = b"{\"type\":\"rate_limit_event\"}\nnot json\n".to_vec();
    content.extend_from_slice(b"\xff\xfe\n");
    content.extend_from_slice(b"{\"type\":\"result\",\"is_error\":false,\"result\":\"done\"}\r\n");
    std::fs::write(&path, content).unwrap();

    let output = briareu(&[
        "replay",
        "--provider",
        "claude-code",
        path.to_str().unwrap(),
    ]);

    std::fs::remove_dir_all(&dir).unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("broken.jsonl:2: line is not valid JSON"),
        "{stderr}"
    );
    assert!(
        stderr.contains("broken.jsonl:3: line is not valid UTF-8"),
        "{stderr}"
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains(r#""kind":"completed""#), "{stdout}");
}
