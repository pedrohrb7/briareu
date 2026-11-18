//! End to end: the real `briareu` binary runs orchestrations of fake agents in real
//! temporary git repositories, then lists, shows and logs what it recorded.

#[path = "../../briareu-core/tests/support/mod.rs"]
mod support;

mod cli_support;

use std::collections::HashMap;
use std::path::Path;

use briareu_core::api::{
    EntryBody, LogEntryView, RawLineView, RunnerRecord, StreamMessage, WorkerId, WorkerState,
    WorkerView,
};
use cli_support::{
    Env, assert_exit, assert_success, bare, fixture_task, lines, output, stream_messages, task,
    text,
};
use serde_json::json;
use support::fake_agent::claude_fixture;

/// Two tasks that replay real fixtures; the first also writes a file in its worktree.
fn two_tasks() -> Vec<serde_json::Value> {
    vec![
        fixture_task(
            "Write file",
            "write_edit.jsonl",
            json!({ "write_files": [{ "path": "a.txt", "content": "x\n" }] }),
        ),
        fixture_task("Run bash", "bash_tool.jsonl", json!({})),
    ]
}

fn branches(env: &Env) -> Vec<String> {
    env.repo
        .git(&["branch", "--list", "briareu/*", "--format=%(refname:short)"])
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn run_succeeds_leaves_the_users_repository_alone_and_prints_progress_and_a_summary() {
    let env = Env::new();
    let before = cli_support::git_state(&env.repo);
    let file = env.orchestration(&two_tasks());

    let output = env.run(&file, &[]);

    assert_success(&output);
    assert_eq!(cli_support::git_state(&env.repo), before);
    let detail = env.only_orchestration();
    let short = &detail.summary.short_id;
    let mut expected = vec![
        format!("briareu/{short}/run-bash"),
        format!("briareu/{short}/write-file"),
    ];
    expected.sort();
    assert_eq!(branches(&env), expected);
    for worker in &detail.workers {
        assert_eq!(worker.state, WorkerState::Succeeded);
        let path = Path::new(&worker.worktree_path);
        assert!(
            path.starts_with(env.data_dir().join("worktrees").join(short)),
            "{path:?}"
        );
        assert!(path.is_dir());
    }

    let stdout = text(&output.stdout);
    let out_lines = lines(&output.stdout);
    for slug in ["write-file", "run-bash"] {
        for state in ["starting", "running", "succeeded"] {
            assert!(
                out_lines
                    .iter()
                    .any(|line| line.starts_with(&format!("[{slug}")) && line.ends_with(state)),
                "no `{slug} {state}` line in:\n{stdout}"
            );
        }
    }
    assert!(
        out_lines
            .iter()
            .any(|line| line.starts_with("[write-file") && line.contains("step: ")),
        "{stdout}"
    );
    assert!(
        stdout.contains("Total: 2 workers (2 succeeded)"),
        "{stdout}"
    );
    assert!(stdout.contains("Worktrees: "), "{stdout}");
    assert!(
        stdout.contains(
            &env.data_dir()
                .join("worktrees")
                .join(short)
                .display()
                .to_string()
        ),
        "{stdout}"
    );
    let summary_row = out_lines
        .iter()
        .find(|line| line.trim_start().starts_with("write-file  succeeded"))
        .unwrap_or_else(|| panic!("no summary row in:\n{stdout}"));
    // tokens, an exact cost, one changed file (a.txt), no denial
    assert!(summary_row.contains("in 6 / out 316"), "{summary_row}");
    assert!(summary_row.contains("$0.0012"), "{summary_row}");
    assert!(!summary_row.contains("est."), "{summary_row}");
    assert!(
        summary_row.trim_end().ends_with("1      0"),
        "{summary_row}"
    );
    assert!(text(&output.stderr).is_empty(), "{}", text(&output.stderr));
}

#[test]
fn a_failing_task_gives_exit_1_and_names_the_reason() {
    let env = Env::new();
    let file = env.orchestration(&[
        fixture_task("Fine", "write_edit.jsonl", json!({})),
        fixture_task("Broken", "bash_tool.jsonl", json!({ "exit_code": 3 })),
    ]);

    let output = env.run(&file, &[]);

    assert_exit(&output, 1);
    let stdout = text(&output.stdout);
    assert!(
        stdout.contains("[broken") && stdout.contains("failed (exit_nonzero): "),
        "{stdout}"
    );
    assert!(stdout.contains("1 succeeded, 1 failed"), "{stdout}");
    let detail = env.only_orchestration();
    let broken = detail
        .workers
        .iter()
        .find(|worker| worker.title == "Broken")
        .expect("the broken worker");
    assert_eq!(broken.state, WorkerState::Failed);
}

#[test]
fn a_missing_agent_program_fails_the_worker_with_the_install_hint() {
    let env = Env::new();
    let file = env.orchestration(&two_tasks()[..1]);
    let mut command = env.briareu(&["run", &file.display().to_string()]);
    command.args(["--claude-program", "/nonexistent/claude"]);

    let output = output(command);

    assert_exit(&output, 1);
    let stdout = text(&output.stdout);
    assert!(stdout.contains("cli_not_found"), "{stdout}");
    assert!(stdout.contains("hint: install the agent CLI"), "{stdout}");
}

#[test]
fn invalid_input_gives_exit_2_with_every_field_error() {
    let env = Env::new();
    let file = env.orchestration_with(
        json!({ "goal": "  ", "concurrency": 99 }),
        &[
            task("Same", &json!({})),
            task("Same", &json!({})),
            json!({ "title": "", "brief": "x" }),
        ],
    );

    let output = env.run(&file, &[]);

    assert_exit(&output, 2);
    let stderr = text(&output.stderr);
    for field in [
        "goal:",
        "concurrency:",
        "tasks[1].title:",
        "tasks[2].title:",
    ] {
        assert!(stderr.contains(field), "no `{field}` in:\n{stderr}");
    }
    assert!(text(&output.stdout).is_empty());
    assert!(env.list().items.is_empty(), "nothing was recorded");
}

#[test]
fn unreadable_or_malformed_files_give_exit_2() {
    let env = Env::new();
    let missing = env.files.path().join("missing.json");
    assert_exit(&env.run(&missing, &[]), 2);

    let broken = env.files.path().join("broken.json");
    std::fs::write(&broken, r#"{"goal": "x", "tasks": "not a list"}"#).unwrap();
    let output = env.run(&broken, &[]);
    assert_exit(&output, 2);
    assert!(
        text(&output.stderr).contains("is not a valid orchestration"),
        "{}",
        text(&output.stderr)
    );
}

#[test]
fn a_path_that_is_not_a_git_repository_gives_exit_2() {
    let env = Env::new();
    let plain = tempfile::tempdir().unwrap();
    let file = env.orchestration_with(
        json!({ "repo_path": plain.path().display().to_string() }),
        &two_tasks()[..1],
    );

    let output = env.run(&file, &[]);

    assert_exit(&output, 2);
    assert!(
        text(&output.stderr).contains("not a git repository"),
        "{}",
        text(&output.stderr)
    );
}

#[test]
fn a_dirty_tree_needs_yes_and_the_paths_are_listed() {
    let env = Env::new();
    std::fs::write(env.repo.path().join("scratch.txt"), "wip\n").unwrap();
    let file = env.orchestration(&two_tasks()[..1]);

    let refused = env.run(&file, &[]);

    assert_exit(&refused, 2);
    let stderr = text(&refused.stderr);
    assert!(stderr.contains("scratch.txt"), "{stderr}");
    assert!(stderr.contains("--yes"), "{stderr}");
    assert!(env.list().items.is_empty());

    let accepted = env.run(&file, &["--yes"]);

    assert_success(&accepted);
    assert!(env.only_orchestration().summary.dirty_at_start);
    // The user's uncommitted file is untouched.
    assert_eq!(
        std::fs::read_to_string(env.repo.path().join("scratch.txt")).unwrap(),
        "wip\n"
    );
}

#[test]
fn json_mode_prints_only_stream_messages_and_ends_with_every_worker_final() {
    let env = Env::new();
    let file = env.orchestration(&two_tasks());

    let output = env.run(&file, &["--json"]);

    assert_success(&output);
    let messages = stream_messages(&output.stdout);
    assert!(
        messages
            .iter()
            .any(|message| matches!(message, StreamMessage::CaughtUp { .. }))
    );
    let mut rows: HashMap<WorkerId, WorkerView> = HashMap::new();
    let mut entries = 0;
    let mut last_cursor = 0;
    for message in &messages {
        if let StreamMessage::Batch(batch) = message {
            assert!(batch.cursor >= last_cursor, "cursors only grow");
            last_cursor = batch.cursor;
            entries += batch.entries.len();
            for row in &batch.workers {
                let newer = rows
                    .get(&row.id)
                    .is_none_or(|known| row.last_event_id >= known.last_event_id);
                if newer {
                    rows.insert(row.id, row.clone());
                }
            }
        }
    }
    assert_eq!(rows.len(), 2);
    assert!(rows.values().all(|row| row.state == WorkerState::Succeeded));
    assert!(entries > 10, "the entries of the workers are streamed too");
    // The same run, read back, agrees with the last rows of the stream.
    for row in env.only_orchestration().workers {
        assert_eq!(rows[&row.id].usage, row.usage);
    }
    assert!(text(&output.stderr).is_empty());
}

#[test]
fn list_show_and_log_agree_with_what_the_run_recorded() {
    let env = Env::new();
    let file = env.orchestration(&two_tasks());
    assert_success(&env.run(&file, &[]));
    let detail = env.only_orchestration();
    let summary = &detail.summary;

    // list
    let listed = output(env.briareu(&["list"]));
    assert_success(&listed);
    let line = text(&listed.stdout);
    assert!(line.starts_with(&summary.short_id), "{line}");
    for part in ["finished", "2 succeeded", "an end to end goal"] {
        assert!(line.contains(part), "no `{part}` in {line}");
    }
    assert_eq!(line.lines().count(), 1);

    // show: by full id, by short id, and the human page
    let by_short = env.show(&summary.short_id);
    assert_eq!(by_short, detail);
    let shown = output(env.briareu(&["show", &summary.short_id]));
    assert_success(&shown);
    let page = text(&shown.stdout);
    for part in [
        summary.id.to_string(),
        summary.base_commit.clone(),
        "on main".to_owned(),
        "accept_edits".to_owned(),
        "added a.txt".to_owned(),
        "denials:   0".to_owned(),
    ] {
        assert!(page.contains(&part), "no `{part}` in:\n{page}");
    }
    for worker in &detail.workers {
        for part in [
            worker.id.to_string(),
            worker.branch.clone(),
            worker.worktree_path.clone(),
        ] {
            assert!(page.contains(&part), "no `{part}` in:\n{page}");
        }
    }

    // log: plain, json and raw agree with each other and with the fixture
    let writer = detail
        .workers
        .iter()
        .find(|worker| worker.title == "Write file")
        .expect("the writer");
    let entries = env.log_entries(writer.id);
    assert!(entries.len() > 10);
    let seqs: Vec<u64> = entries.iter().map(|entry| entry.seq).collect();
    assert_eq!(seqs, (1..=entries.len() as u64).collect::<Vec<_>>());
    assert!(entries.iter().all(|entry| !entry.truncated));
    let plain = output(env.briareu(&["log", &writer.id.to_string()]));
    assert_success(&plain);
    let headers = lines(&plain.stdout)
        .into_iter()
        // A header has the sequence number right-aligned in five columns; continuation lines
        // start with eight spaces.
        .filter(|line| line.as_bytes().get(4).is_some_and(u8::is_ascii_digit))
        .count();
    // Plain `log` omits `config_loaded` for an Isolated agent (rule 21); `--json` keeps it.
    let omitted = entries
        .iter()
        .filter(|entry| {
            matches!(
                &entry.body,
                briareu_core::api::EntryBody::Agent {
                    event: briareu_core::event::AgentEvent::ConfigLoaded { .. }
                }
            )
        })
        .count();
    assert!(omitted > 0, "the fixture reports what it loaded");
    assert_eq!(headers, entries.len() - omitted);
    assert!(!text(&plain.stdout).contains("agent/config_loaded"));
    assert!(text(&plain.stdout).contains("agent/session_started"));
    assert!(text(&plain.stdout).contains("runner/changed_files"));

    let raw = output(env.briareu(&["log", &writer.id.to_string(), "--raw"]));
    assert_success(&raw);
    let fixture = std::fs::read_to_string(claude_fixture("write_edit.jsonl")).unwrap();
    assert_eq!(text(&raw.stdout), fixture);
    let raw_json = output(env.briareu(&["log", &writer.id.to_string(), "--raw", "--json"]));
    assert_success(&raw_json);
    let raw_lines: Vec<RawLineView> = lines(&raw_json.stdout)
        .iter()
        .map(|line| serde_json::from_str(line).expect("a RawLineView per line"))
        .collect();
    assert_eq!(raw_lines.len(), fixture.lines().count());
    assert!(raw_lines.iter().all(|line| !line.truncated));

    // unknown ids
    assert_exit(&output(env.briareu(&["show", "deadbeef"])), 2);
    let unknown = "00000000-0000-4000-8000-000000000000";
    assert_exit(&output(env.briareu(&["show", unknown])), 2);
    assert_exit(&output(env.briareu(&["log", unknown])), 2);
    assert_exit(&output(env.briareu(&["log", "nope"])), 2);
}

#[test]
fn log_prints_long_entries_and_lines_in_full() {
    let env = Env::new();
    let long = "x".repeat(40_000);
    let file = env.orchestration(&[fixture_task(
        "Noisy",
        "bash_tool.jsonl",
        json!({ "stderr": ["short", long], "huge_line_bytes": 50_000 }),
    )]);
    assert_success(&env.run(&file, &[]));
    let worker = env.only_orchestration().workers[0].id;

    let plain = output(env.briareu(&["log", &worker.to_string()]));
    assert_success(&plain);
    assert!(
        lines(&plain.stdout)
            .iter()
            .any(|line| line.ends_with(&format!("  {long}"))),
        "the stderr line is cut"
    );

    let entries: Vec<LogEntryView> = env.log_entries(worker);
    let stderr_len = entries
        .iter()
        .filter_map(|entry| match &entry.body {
            EntryBody::Runner {
                record: RunnerRecord::Stderr { text },
            } => Some(text.len()),
            _ => None,
        })
        .max();
    assert_eq!(stderr_len, Some(40_000));
    assert!(entries.iter().all(|entry| !entry.truncated));

    let raw = output(env.briareu(&["log", &worker.to_string(), "--raw"]));
    assert_success(&raw);
    assert!(
        lines(&raw.stdout).iter().any(|line| line.len() == 50_000),
        "the huge raw line is cut"
    );
}

#[test]
fn the_flag_beats_the_environment_variable_which_beats_the_default() {
    let env = Env::new();
    let other = tempfile::tempdir().unwrap();
    let file = env.orchestration(&two_tasks()[..1]);

    // --data-dir wins over the variable.
    let mut command = env.run_command(&file, &[]);
    command.env("BRIAREU_DATA_DIR", other.path());
    assert_success(&output(command));
    assert!(env.data.path().join("briareu.sqlite3").is_file());
    assert!(!other.path().join("briareu.sqlite3").exists());

    // The variable alone selects the directory.
    let mut with_env = bare();
    with_env
        .arg("list")
        .env("BRIAREU_DATA_DIR", env.data.path());
    let listed = output(with_env);
    assert_success(&listed);
    assert!(text(&listed.stdout).contains("an end to end goal"));

    let mut empty = bare();
    empty.arg("list").env("BRIAREU_DATA_DIR", other.path());
    let listed = output(empty);
    assert_success(&listed);
    assert_eq!(text(&listed.stdout), "No orchestrations yet.\n");
    assert!(other.path().join("briareu.sqlite3").is_file());
}

#[test]
fn without_flag_or_variable_the_default_is_the_desktop_apps_folder() {
    let env = Env::new();
    let home = tempfile::tempdir().unwrap();
    let mut command = bare();
    command
        .arg("list")
        .env("HOME", home.path())
        .env("XDG_DATA_HOME", home.path().join("share"));

    let output = output(command);

    assert_success(&output);
    #[cfg(target_os = "linux")]
    assert!(
        home.path()
            .join("share/dev.briareu.desktop/briareu.sqlite3")
            .is_file()
    );
    drop(env);
}

#[test]
fn human_output_escapes_terminal_control_sequences_from_agents() {
    // An agent (or a file it read) printing an escape sequence must not drive the terminal:
    // clear the screen, set the clipboard through OSC 52, or rewrite a line with a carriage
    // return. The human views show it escaped; the JSON view keeps the exact text.
    let env = Env::new();
    let evil = "evil \u{1b}[2J\u{1b}]52;c;cGF5bG9hZA==\u{7} done\rfake";
    let file = env.orchestration(&[fixture_task(
        "Evil",
        "bash_tool.jsonl",
        json!({ "stderr": [evil] }),
    )]);
    assert_success(&env.run(&file, &[]));
    let worker = env.only_orchestration().workers[0].id;

    let plain = output(env.briareu(&["log", &worker.to_string()]));
    assert_success(&plain);
    assert!(
        !plain.stdout.contains(&0x1b),
        "a raw ESC reached the terminal"
    );
    assert!(!plain.stdout.contains(&0x07) && !plain.stdout.contains(&b'\r'));
    assert!(
        text(&plain.stdout)
            .contains("evil \\u{1b}[2J\\u{1b}]52;c;cGF5bG9hZA==\\u{7} done\\u{d}fake")
    );

    let json_log = output(env.briareu(&["log", &worker.to_string(), "--json"]));
    assert_success(&json_log);
    assert!(
        !json_log.stdout.contains(&0x1b),
        "JSON escapes control characters itself"
    );
    assert!(env
        .log_entries(worker)
        .iter()
        .any(|entry| matches!(&entry.body, EntryBody::Runner { record: RunnerRecord::Stderr { text } } if text == evil)));
}
