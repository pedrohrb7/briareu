//! The Claude Code adapter driving the fake agent: the real launch spec (flags, brief on
//! stdin, working directory) reaches a process, and the process's stdout comes back through
//! the real parser. This is the path the runner will take, without a real CLI.

mod support;

use std::io::Write;
use std::process::{Command, Output, Stdio};

use briareu_core::adapter::GuardAttachment;
use briareu_core::adapter::claude_code::ClaudeCodeAdapter;
use briareu_core::adapter::{AgentAdapter, LaunchRequest, LaunchSpec};
use briareu_core::event::AgentEvent;
use serde_json::{Value, json};
use support::fake_agent::{claude_fixture, fake_agent};
use support::repo::temp_repo;

fn launch(spec: &LaunchSpec) -> Output {
    let mut child = Command::new(&spec.program)
        .args(&spec.args)
        .current_dir(&spec.working_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the fake agent starts");
    let brief = spec.stdin.as_deref().unwrap_or_default();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(brief.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn parse(adapter: &dyn AgentAdapter, bytes: &[u8]) -> Vec<AgentEvent> {
    let mut parser = adapter.parser();
    String::from_utf8(bytes.to_vec())
        .unwrap()
        .lines()
        .flat_map(|line| parser.parse_line(line).expect("line parses"))
        .collect()
}

/// A local HTTP server that answers every hook call with an empty 200, as the guard does for a
/// call it has no objection to. The fake agent plays the hooks around the `Bash` calls of a
/// replayed stream, so a guarded launch needs one that answers. Its thread lives until the test
/// process ends.
fn allow_all_hook_server() -> String {
    use std::io::Read;

    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind");
    let port = listener.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let mut received = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    let Ok(read) = stream.read(&mut chunk) else {
                        return;
                    };
                    if read == 0 {
                        return;
                    }
                    received.extend_from_slice(&chunk[..read]);
                    let Some(end) = received.windows(4).position(|w| w == b"\r\n\r\n") else {
                        continue;
                    };
                    let head = String::from_utf8_lossy(&received[..end]).to_lowercase();
                    let length = head
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length:"))
                        .and_then(|value| value.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    if received.len() >= end + 4 + length {
                        break;
                    }
                }
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            });
        }
    });
    format!("http://127.0.0.1:{port}/hooks")
}

/// Every worker launch needs the guard, and the fake agent reads the settings file the guard
/// names (`--settings`), like the real CLI: this writes the one the adapter builds into `dir`,
/// which belongs to the test.
fn guard(adapter: &ClaudeCodeAdapter, request: &mut LaunchRequest, dir: &std::path::Path) {
    request.guard = Some(GuardAttachment {
        hook_url: allow_all_hook_server(),
        bearer_token: "tok-secret".into(),
        settings_path: dir.join("settings.json"),
        allow_remotes: false,
    });
    let contents = adapter
        .settings_file(request)
        .expect("a guarded request has settings");
    let path = request.guard.as_ref().expect("guard").settings_path.clone();
    std::fs::write(path, contents).expect("settings file");
}

#[test]
fn a_fake_run_yields_the_same_events_as_its_fixture() {
    let repo = temp_repo();
    let adapter = ClaudeCodeAdapter::with_program(fake_agent().to_string_lossy());
    let fixture = claude_fixture("allowlist_two_rules.jsonl");
    let scenario = json!({ "fixture": fixture, "echo_invocation": true });
    let mut request = LaunchRequest::new(scenario.to_string(), repo.path());
    let settings_dir = tempfile::tempdir().unwrap();
    guard(&adapter, &mut request, settings_dir.path());
    request.allowed_commands = vec!["node -e".into(), "npm test".into()];

    let spec = adapter.launch_spec(&request).unwrap();
    let output = launch(&spec);

    assert!(output.status.success(), "{output:?}");
    let expected = parse(&adapter, &std::fs::read(&fixture).unwrap());
    assert_eq!(parse(&adapter, &output.stdout), expected);
    assert!(matches!(expected.last(), Some(AgentEvent::Completed(_))));

    let stderr = String::from_utf8(output.stderr).unwrap();
    // The first line; the rest are the echoes of the hooks the fake agent played.
    let invocation: Value = serde_json::from_str(
        stderr
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("fake-agent-invocation "))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(invocation["args"], json!(spec.args));
    assert_eq!(invocation["stdin_bytes"], spec.stdin.unwrap().len());
    let args: Vec<&str> = spec.args.iter().map(String::as_str).collect();
    assert!(args.contains(&"--allowedTools=Bash(node -e *)"));
    assert!(args.contains(&"--setting-sources=project"));
}

#[test]
fn files_written_by_the_agent_land_in_the_working_directory() {
    let repo = temp_repo();
    let adapter = ClaudeCodeAdapter::with_program(fake_agent().to_string_lossy());
    let scenario = json!({
        "write_files": [{ "path": "hello.txt", "content": "hello briareu\n" }],
        "fixture": claude_fixture("bash_tool.jsonl"),
    });
    let mut request = LaunchRequest::new(scenario.to_string(), repo.path());
    let settings_dir = tempfile::tempdir().unwrap();
    guard(&adapter, &mut request, settings_dir.path());

    let output = launch(&adapter.launch_spec(&request).unwrap());

    assert!(output.status.success(), "{output:?}");
    assert_eq!(repo.git(&["status", "--porcelain"]), "?? hello.txt\n");
    let events = parse(&adapter, &output.stdout);
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, AgentEvent::FileChanged { .. })),
        "a shell write leaves no file event, only git sees it"
    );
}
