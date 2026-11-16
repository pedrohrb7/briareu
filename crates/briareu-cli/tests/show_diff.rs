//! End to end: `briareu show --diff` on manual orchestrations, with the real binary, fake
//! agents and real temporary git repositories.

#[path = "../../briareu-core/tests/support/mod.rs"]
mod support;

mod cli_support;

use briareu_core::api::{ChangeDiff, CodeDiffBody, OrchestrationDetail, WorkerView};
use cli_support::{Env, assert_exit, assert_success, lines, output, task, text};
use serde_json::{Value, json};

/// A worker that writes `files` (path, content); the runner commits them as the leftover.
fn writes(title: &str, files: &[(&str, &str)]) -> Value {
    let files: Vec<Value> = files
        .iter()
        .map(|(path, content)| json!({ "path": path, "content": content }))
        .collect();
    task(
        title,
        &json!({
            "write_files": files,
            "steps": [{ "say": { "text": "done" } }, { "end_turn": {} }],
        }),
    )
}

fn finished(env: &Env, tasks: &[Value]) -> (String, OrchestrationDetail) {
    let file = env.orchestration(tasks);
    let run = env.run(&file, &[]);
    assert!(
        run.status.code().is_some_and(|code| code <= 1),
        "{}",
        text(&run.stderr)
    );
    let detail = env.only_orchestration();
    (detail.summary.short_id.clone(), detail)
}

fn worker<'a>(detail: &'a OrchestrationDetail, title: &str) -> &'a WorkerView {
    detail
        .workers
        .iter()
        .find(|w| w.title == title)
        .expect("the worker")
}

#[test]
fn a_manual_result_is_shown_by_slug_position_and_worker_id() {
    let env = Env::new();
    let (short, detail) = finished(
        &env,
        &[
            writes("Hello", &[("hello.txt", "hello\n")]),
            writes(
                "Docs",
                &[("a.txt", "first\n"), ("b.txt", "second\nthird\n")],
            ),
        ],
    );
    let hello_id = worker(&detail, "Hello").id.to_string();

    for what in ["hello", "1", hello_id.as_str()] {
        let shown = output(env.briareu(&["show", &short, "--diff", what]));
        assert_success(&shown);
        let shown = text(&shown.stdout);
        assert!(
            shown.contains("=== hello.txt (added, +1 -0)"),
            "{what}: {shown}"
        );
        assert!(shown.contains("+ hello"), "{what}: {shown}");
        assert!(!shown.contains("a.txt"), "{what}: {shown}");
    }

    // Every file of the list, in order, then one file, then the whole file.
    let all = text(&output(env.briareu(&["show", &short, "--diff", "docs"])).stdout);
    let (a, b) = (all.find("=== a.txt"), all.find("=== b.txt"));
    assert!(matches!((a, b), (Some(a), Some(b)) if a < b), "{all}");
    assert!(
        all.contains("\n\n=== b.txt"),
        "a blank line between files: {all}"
    );
    let one = output(env.briareu(&["show", &short, "--diff", "docs", "--file", "b.txt"]));
    assert_success(&one);
    let one = text(&one.stdout);
    assert!(one.contains("=== b.txt (added, +2 -0)"), "{one}");
    assert!(one.contains("+ third"), "{one}");
    assert!(!one.contains("a.txt"), "{one}");
    let whole = output(env.briareu(&[
        "show", &short, "--diff", "docs", "--file", "b.txt", "--whole",
    ]));
    assert_success(&whole);
    assert!(text(&whole.stdout).contains("+ second"));

    // --json: one ChangeDiff per file.
    let json = output(env.briareu(&["show", &short, "--diff", "docs", "--json"]));
    assert_success(&json);
    let paths: Vec<String> = lines(&json.stdout)
        .iter()
        .map(|line| {
            serde_json::from_str::<ChangeDiff>(line)
                .expect("a ChangeDiff per line")
                .diff
                .path
        })
        .collect();
    assert_eq!(paths, ["a.txt", "b.txt"]);
}

#[test]
fn what_that_matches_nothing_and_flags_without_diff_are_input_errors() {
    let env = Env::new();
    let (short, _) = finished(&env, &[writes("Hello", &[("hello.txt", "hello\n")])]);

    let unknown = output(env.briareu(&["show", &short, "--diff", "nope"]));
    assert_exit(&unknown, 2);
    assert!(
        text(&unknown.stderr).contains("matches `nope`"),
        "{}",
        text(&unknown.stderr)
    );
    let branch = output(env.briareu(&["show", &short, "--diff", "branch"]));
    assert_exit(&branch, 2);
    assert!(
        text(&branch.stderr).contains(
            "there is no final review yet; the branch diff comes with the leader's summary"
        ),
        "{}",
        text(&branch.stderr)
    );
    let missing = output(env.briareu(&["show", &short, "--diff", "hello", "--file", "nope.txt"]));
    assert_exit(&missing, 2);
    // clap refuses --file and --whole without --diff.
    assert_exit(
        &output(env.briareu(&["show", &short, "--file", "hello.txt"])),
        2,
    );
    assert_exit(&output(env.briareu(&["show", &short, "--whole"])), 2);
}

#[test]
fn control_and_bidi_characters_in_a_file_are_escaped() {
    let env = Env::new();
    let (short, _) = finished(
        &env,
        &[writes("Sneaky", &[("evil.txt", "x\u{1b}[2Jy\u{202e}z\n")])],
    );
    let shown = output(env.briareu(&["show", &short, "--diff", "sneaky"]));
    assert_success(&shown);
    let shown = text(&shown.stdout);
    assert!(shown.contains("\\u{1b}[2J"), "{shown}");
    assert!(shown.contains("\\u{202e}"), "{shown}");
    assert!(
        !shown
            .chars()
            .any(|c| (c.is_control() && c != '\n' && c != '\t') || c == '\u{202e}'),
        "{shown:?}"
    );
}

#[test]
fn a_file_too_large_to_show_says_where_to_open_it() {
    let env = Env::new();
    let big = "line\n".repeat(5_001);
    let (short, detail) = finished(&env, &[writes("Big", &[("big.txt", &big)])]);
    let worktree = worker(&detail, "Big").worktree_path.clone();

    let shown = output(env.briareu(&["show", &short, "--diff", "big"]));
    assert_success(&shown);
    let shown = text(&shown.stdout);
    assert!(shown.contains("Too large to show"), "{shown}");
    assert!(shown.contains("Open it in `"), "{shown}");
    assert!(shown.contains(&worktree), "{shown}");

    let json = output(env.briareu(&["show", &short, "--diff", "big", "--json"]));
    let change: ChangeDiff = serde_json::from_slice(&json.stdout).expect("a ChangeDiff");
    assert!(matches!(change.diff.body, CodeDiffBody::TooLarge { .. }));
}
