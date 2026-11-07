//! The Claude Code adapter driving the fake agent: the real launch spec (flags, brief on
//! stdin, working directory) reaches a process, and the process's stdout comes back through
//! the real parser. This is the path the runner will take, without a real CLI.

mod support;

use std::io::Write;
use std::process::{Command, Output, Stdio};

use orquestra_core::adapter::claude_code::ClaudeCodeAdapter;
use orquestra_core::adapter::{AgentAdapter, LaunchRequest, LaunchSpec};
use orquestra_core::event::AgentEvent;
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

#[test]
fn a_fake_run_yields_the_same_events_as_its_fixture() {
    let repo = temp_repo();
    let adapter = ClaudeCodeAdapter::with_program(fake_agent().to_string_lossy());
    let fixture = claude_fixture("allowlist_two_rules.jsonl");
    let scenario = json!({ "fixture": fixture, "echo_invocation": true });
    let mut request = LaunchRequest::new(scenario.to_string(), repo.path());
    request.allowed_commands = vec!["node -e".into(), "npm test".into()];

    let spec = adapter.launch_spec(&request).unwrap();
    let output = launch(&spec);

    assert!(output.status.success(), "{output:?}");
    let expected = parse(&adapter, &std::fs::read(&fixture).unwrap());
    assert_eq!(parse(&adapter, &output.stdout), expected);
    assert!(matches!(expected.last(), Some(AgentEvent::Completed(_))));

    let stderr = String::from_utf8(output.stderr).unwrap();
    let invocation: Value = serde_json::from_str(
        stderr
            .strip_prefix("fake-agent-invocation ")
            .unwrap()
            .trim_end(),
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
        "write_files": [{ "path": "hello.txt", "content": "hello orquestra\n" }],
        "fixture": claude_fixture("bash_tool.jsonl"),
    });
    let request = LaunchRequest::new(scenario.to_string(), repo.path());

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
