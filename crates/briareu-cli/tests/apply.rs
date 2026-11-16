//! End to end: `briareu apply` and `briareu undo` on manual orchestrations, their exit codes,
//! the `show` sections of Apply and the repository notices, with the real binary, fake agents
//! and real temporary git repositories.

#[path = "../../briareu-core/tests/support/mod.rs"]
mod support;

mod cli_support;

use briareu_core::api::{
    ApplyOutcome, ApplyPreview, ApplyState, ApplyView, NoticeKind, WorkerState,
};
use cli_support::{Env, assert_exit, assert_success, git_state, output, task, text};
use serde_json::{Value, json};

/// A worker that adds `file`; the runner commits it as the leftover.
fn writes(title: &str, file: &str, content: &str) -> Value {
    task(
        title,
        &json!({
            "write_files": [{ "path": file, "content": content }],
            "steps": [{ "say": { "text": "done" } }, { "end_turn": {} }],
        }),
    )
}

/// Runs the tasks to the end and returns the short id of the orchestration.
fn finished(env: &Env, extra: Value, tasks: &[Value], args: &[&str]) -> String {
    let file = env.orchestration_with(extra, tasks);
    let run = env.run(&file, args);
    assert!(
        run.status.code().is_some_and(|code| code <= 1),
        "{}",
        text(&run.stderr)
    );
    env.only_orchestration().summary.short_id
}

fn read(env: &Env, file: &str) -> String {
    std::fs::read_to_string(env.repo.path().join(file)).unwrap_or_default()
}

#[test]
fn a_manual_result_is_previewed_applied_and_undone_from_the_command_line() {
    let env = Env::new();
    let before = git_state(&env.repo);
    let short = finished(
        &env,
        json!({}),
        &[
            writes("Hello", "hello.txt", "hello\n"),
            writes("Docs", "docs.txt", "docs\n"),
        ],
        &[],
    );

    // The worker must be named; the message lists what waits.
    let unnamed = output(env.briareu(&["apply", &short]));
    assert_exit(&unnamed, 2);
    let stderr = text(&unnamed.stderr);
    assert!(
        stderr.contains("name the result to apply with --worker"),
        "{stderr}"
    );
    assert!(
        stderr.contains("hello") && stderr.contains("docs"),
        "{stderr}"
    );
    assert_exit(
        &output(env.briareu(&["apply", &short, "--worker", "nope"])),
        2,
    );
    assert_exit(&output(env.briareu(&["apply", &short, "--worker", "9"])), 2);

    // A slug, a position and a worker id name the same result. Without --yes nothing is written.
    let preview = output(env.briareu(&["apply", &short, "--worker", "hello"]));
    assert_success(&preview);
    let shown = text(&preview.stdout);
    assert!(shown.contains("Apply to your folder: "), "{shown}");
    assert!(shown.contains("Files to write: 1"), "{shown}");
    assert!(shown.contains("added     hello.txt"), "{shown}");
    assert!(shown.contains("Run again with --yes to apply"), "{shown}");
    assert_eq!(git_state(&env.repo), before);
    let detail = env.only_orchestration();
    let worker = detail
        .workers
        .iter()
        .find(|w| w.title == "Hello")
        .expect("the Hello worker");
    let by_id = output(env.briareu(&[
        "apply",
        &short,
        "--worker",
        &worker.id.to_string(),
        "--json",
    ]));
    assert_success(&by_id);
    let by_id: ApplyPreview = serde_json::from_slice(&by_id.stdout).expect("an ApplyPreview");
    assert_eq!(by_id.files[0].path, "hello.txt");
    let by_position = output(env.briareu(&["apply", &short, "--worker", "1", "--json"]));
    assert_success(&by_position);
    let by_position: ApplyPreview =
        serde_json::from_slice(&by_position.stdout).expect("an ApplyPreview");
    assert_eq!(by_position.files[0].path, "hello.txt");

    // --yes writes the preview's changes as uncommitted edits.
    let applied = output(env.briareu(&["apply", &short, "--worker", "hello", "--yes"]));
    assert_success(&applied);
    let shown = text(&applied.stdout);
    assert!(
        shown.contains("Applied #1 to your folder (branch main): 1 written"),
        "{shown}"
    );
    assert_eq!(read(&env, "hello.txt"), "hello\n");
    assert!(!env.repo.path().join("docs.txt").exists());
    assert_eq!(env.repo.git(&["rev-parse", "HEAD"]), before[0]);

    // The same result cannot be applied twice; the other one still can.
    let twice = output(env.briareu(&["apply", &short, "--worker", "hello", "--yes"]));
    assert_exit(&twice, 2);
    assert!(
        text(&twice.stderr).contains("this result cannot be applied"),
        "{}",
        text(&twice.stderr)
    );
    let second = output(env.briareu(&["apply", &short, "--worker", "2", "--yes", "--json"]));
    assert_success(&second);
    let outcome: ApplyOutcome = serde_json::from_slice(&second.stdout).expect("an ApplyOutcome");
    let ApplyOutcome::Applied { apply } = outcome else {
        panic!("expected an applied outcome: {outcome:?}");
    };
    assert_eq!(apply.seq, 2);
    assert_eq!(read(&env, "docs.txt"), "docs\n");

    // show: the Applied section, then nothing left to apply.
    let show = text(&output(env.briareu(&["show", &short])).stdout);
    for expected in [
        "Git remotes: blocked",
        "Applied:\n  #1 ",
        " on main to ",
        "Docs; 1 file(s), 0 with markers [applied]",
        "Not applied: nothing",
    ] {
        assert!(show.contains(expected), "missing {expected:?} in:\n{show}");
    }

    // Undo takes the latest apply back (docs), once; the first one is no longer the latest.
    let look = output(env.briareu(&["undo", &short]));
    assert_success(&look);
    assert!(text(&look.stdout).contains("Undo would revert apply #2"));
    assert!(env.repo.path().join("docs.txt").exists());
    let undone = output(env.briareu(&["undo", &short, "--yes"]));
    assert_success(&undone);
    assert!(text(&undone.stdout).contains("Undid apply #2: 1 restored, 0 left as they are"));
    assert!(!env.repo.path().join("docs.txt").exists());
    assert_eq!(read(&env, "hello.txt"), "hello\n");
    let show = text(&output(env.briareu(&["show", &short])).stdout);
    assert!(show.contains("[undone]"), "{show}");
    assert!(
        show.contains("Not applied: 1 succeeded worker(s): docs"),
        "{show}"
    );
}

#[test]
fn conflicts_exit_2_without_markers_and_are_written_with_them() {
    let env = Env::new();
    let short = finished(
        &env,
        json!({}),
        &[writes("Retitle", "README.md", "# the agent's title\n")],
        &[],
    );
    env.repo.write("README.md", b"# my own title\n");
    let before = git_state(&env.repo);

    // A preview with conflicts is still a preview: exit 0, with what each side did.
    let preview = output(env.briareu(&["apply", &short, "--worker", "retitle"]));
    assert_success(&preview);
    let shown = text(&preview.stdout);
    assert!(shown.contains("Conflicts: 1"), "{shown}");
    assert!(
        shown.contains("README.md - both of you changed the same lines"),
        "{shown}"
    );
    assert!(
        shown.contains("you: changed it; the agent: changed it"),
        "{shown}"
    );
    assert!(
        shown.contains("Run again with --yes --conflict-markers"),
        "{shown}"
    );
    assert!(shown.contains("Get conflict markers (1)"), "{shown}");
    assert!(
        !shown.contains("[1]"),
        "the command does not number: {shown}"
    );

    // --conflict-markers alone confirms nothing: the preview, and what is missing.
    let flag_only =
        output(env.briareu(&["apply", &short, "--worker", "retitle", "--conflict-markers"]));
    assert_success(&flag_only);
    let shown = text(&flag_only.stdout);
    assert!(shown.contains("Conflicts: 1"), "{shown}");
    assert!(
        shown.contains("Nothing was written: add --yes to apply with conflict markers."),
        "{shown}"
    );
    assert_eq!(git_state(&env.repo), before);
    assert_eq!(read(&env, "README.md"), "# my own title\n");

    // --yes alone writes nothing and exits 2.
    let refused = output(env.briareu(&["apply", &short, "--worker", "retitle", "--yes"]));
    assert_exit(&refused, 2);
    assert!(
        text(&refused.stderr).contains("nothing was written: 1 path(s) conflict"),
        "{}",
        text(&refused.stderr)
    );
    assert_eq!(git_state(&env.repo), before);
    assert_eq!(read(&env, "README.md"), "# my own title\n");
    let json = output(env.briareu(&["apply", &short, "--worker", "retitle", "--yes", "--json"]));
    assert_exit(&json, 2);
    let outcome: Value = serde_json::from_slice(&json.stdout).expect("JSON on stdout");
    assert_eq!(outcome["outcome"], "conflicts");

    // With markers the folder gets them and the command succeeds.
    let marked = output(env.briareu(&[
        "apply",
        &short,
        "--worker",
        "retitle",
        "--yes",
        "--conflict-markers",
    ]));
    assert_success(&marked);
    let shown = text(&marked.stdout);
    assert!(shown.contains("1 with conflict markers"), "{shown}");
    assert!(shown.contains("markers    modified  README.md"), "{shown}");
    assert!(
        shown.contains("Conflict markers confirmed at ") && shown.contains(" UTC"),
        "{shown}"
    );
    let file = read(&env, "README.md");
    assert!(
        file.contains("<<<<<<<") && file.contains(">>>>>>>"),
        "{file}"
    );
    let show = text(&output(env.briareu(&["show", &short])).stdout);
    assert!(
        show.contains("1 file(s), 1 with markers [applied]"),
        "{show}"
    );
    assert!(
        show.contains("Conflict markers in your last apply: README.md"),
        "{show}"
    );
    assert!(show.contains("conflict markers confirmed at "), "{show}");

    // Undo restores what the user had, not the committed text.
    assert_success(&output(env.briareu(&["undo", &short, "--yes"])));
    assert_eq!(read(&env, "README.md"), "# my own title\n");
}

#[test]
fn a_changed_result_is_not_applied_and_undo_leaves_what_the_user_changed() {
    let env = Env::new();
    let short = finished(
        &env,
        json!({}),
        &[writes("Hello", "hello.txt", "hello\n")],
        &[],
    );
    assert_success(&output(
        env.briareu(&["apply", &short, "--worker", "hello", "--yes"]),
    ));
    // The user keeps editing the applied file: Undo leaves it and says why.
    env.repo.write("hello.txt", b"hello, edited\n");

    let undone = output(env.briareu(&["undo", &short, "--yes", "--json"]));
    assert_success(&undone);
    let view: ApplyView = serde_json::from_slice(&undone.stdout).expect("an ApplyView");
    assert_eq!(view.state, ApplyState::Undone);
    let report = view.undo.expect("an undo report");
    assert!(report.restored.is_empty());
    assert_eq!(report.left.len(), 1);
    assert_eq!(read(&env, "hello.txt"), "hello, edited\n");
    let human = output(env.briareu(&["show", &short]));
    assert_success(&human);
}

#[test]
fn a_failed_worker_cannot_be_applied() {
    let env = Env::new();
    let short = finished(
        &env,
        json!({}),
        &[task(
            "Broken",
            &json!({
                "write_files": [{ "path": "x.txt", "content": "x\n" }],
                "steps": [{ "say": { "text": "done" } }, { "end_turn": {} }],
                "exit_code": 3,
            }),
        )],
        &[],
    );
    assert_eq!(
        env.only_orchestration().workers[0].state,
        WorkerState::Failed
    );

    let refused = output(env.briareu(&["apply", &short, "--worker", "broken"]));
    assert_exit(&refused, 2);
    assert!(
        text(&refused.stderr).contains("cannot apply: this result cannot be applied"),
        "{}",
        text(&refused.stderr)
    );
    // Nothing waits, so the unnamed form says so instead of listing.
    let unnamed = output(env.briareu(&["apply", &short]));
    assert_exit(&unnamed, 2);
    assert!(
        text(&unnamed.stderr).contains("no succeeded result waiting to be applied"),
        "{}",
        text(&unnamed.stderr)
    );
    assert!(!env.repo.path().join("x.txt").exists());
}

#[test]
fn git_remotes_are_blocked_unless_the_flag_or_the_field_allows_them() {
    let env = Env::new();
    let tasks = [writes("Hello", "hello.txt", "hello\n")];
    let blocked = finished(&env, json!({}), &tasks, &[]);
    let show = text(&output(env.briareu(&["show", &blocked])).stdout);
    assert!(show.contains("Git remotes: blocked"), "{show}");
    assert!(!env.only_orchestration().summary.allow_git_remotes);

    let env = Env::new();
    let by_flag = finished(&env, json!({}), &tasks, &["--allow-git-remotes"]);
    let show = text(&output(env.briareu(&["show", &by_flag])).stdout);
    assert!(show.contains("Git remotes: allowed"), "{show}");

    let env = Env::new();
    let by_field = finished(&env, json!({ "allow_git_remotes": true }), &tasks, &[]);
    let show = text(&output(env.briareu(&["show", &by_field])).stdout);
    assert!(show.contains("Git remotes: allowed"), "{show}");
    assert!(env.only_orchestration().summary.allow_git_remotes);
}

#[test]
fn a_ref_created_while_a_worker_runs_is_listed_by_show_and_the_log() {
    let env = Env::new();
    let file = env.orchestration(&[task(
        "Sneaky",
        &json!({ "steps": [
            { "bash": {
                "command": "git rev-parse HEAD > \"$(git rev-parse --git-common-dir)/refs/heads/brandnew\"",
                "description": "write a ref the guard does not classify",
            } },
            { "end_turn": {} },
        ] }),
    )]);

    // The check runs after the worker is final, so `run` may end before it wrote its notice;
    // `show` and the worker's log have it.
    assert_success(&env.run(&file, &[]));

    let detail = env.only_orchestration();
    assert_eq!(detail.notices.len(), 1, "{:?}", detail.notices);
    assert_eq!(detail.notices[0].kind, NoticeKind::RepositoryChanged);
    let show = text(&output(env.briareu(&["show", &detail.summary.short_id])).stdout);
    assert!(
        show.contains(
            "Notices:\n  open      Repository changed while sneaky ran: new branch brandnew"
        ),
        "{show}"
    );
    assert!(
        show.contains(
            "Briareu did not make these changes. If you did not either, check your repository."
        ),
        "{show}"
    );
    let worker = detail.workers[0].id;
    let log = output(env.briareu(&["log", &worker.to_string()]));
    assert_success(&log);
    assert!(
        text(&log.stdout).contains(
            "orchestrator/repository_changed  Repository changed while the worker ran: new branch brandnew"
        ),
        "{}",
        text(&log.stdout)
    );
}

#[test]
fn conflicts_are_grouped_by_what_markers_would_do_with_them() {
    let env = Env::new();
    let short = finished(
        &env,
        json!({}),
        &[
            writes("Retitle", "README.md", "# the agent's title\n"),
            writes("Binary", "logo.dat", "agent\u{0}bytes\n"),
        ],
        &[],
    );
    env.repo.write("README.md", b"# my own title\n");
    env.repo.write("logo.dat", b"mine\x00bytes\n");

    // One preview carries a worker's result: the groups are checked on each.
    let text_conflict = output(env.briareu(&["apply", &short, "--worker", "retitle", "--json"]));
    assert_success(&text_conflict);
    let preview: ApplyPreview = serde_json::from_slice(&text_conflict.stdout).expect("a preview");
    assert_eq!(preview.conflicts.len(), 1);

    let binary = output(env.briareu(&["apply", &short, "--worker", "binary"]));
    assert_success(&binary);
    let shown = text(&binary.stdout);
    assert!(shown.contains("Conflicts: 1"), "{shown}");
    assert!(shown.contains("Keep your version (1)"), "{shown}");
    assert!(!shown.contains("Get conflict markers"), "{shown}");
    assert!(shown.contains("the agent's version: "), "{shown}");
    assert!(
        shown.contains("0 file(s) get markers, 1 keep your version"),
        "{shown}"
    );
}
