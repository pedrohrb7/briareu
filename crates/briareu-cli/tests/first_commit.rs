//! End to end: `briareu first-commit` on plain folders, its exit codes, the refusals of `run`
//! and `lead`, and what `show` prints about a first commit, with the real binary and real
//! temporary folders (spec 17.9).
#![cfg(unix)]

#[path = "../../briareu-core/tests/support/mod.rs"]
mod support;

mod cli_support;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

use cli_support::{Env, assert_exit, assert_success, output, task, text};
use serde_json::{Value, json};
use support::repo::{tree_snapshot, unborn_repo};

/// A plain folder with a few files and no `.git`.
fn plain_folder() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("plain folder");
    std::fs::write(dir.path().join("README.md"), "hello\n").unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/main.rs"), "fn main() {}\n").unwrap();
    dir
}

/// `briareu first-commit <folder> ...` with no git identity anywhere unless `--name` and
/// `--email` (or the variables the test sets) give one.
fn first_commit(env: &Env, folder: &Path, args: &[&str]) -> Command {
    let mut command = env.briareu(&["first-commit", &folder.display().to_string()]);
    command
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("GIT_AUTHOR_NAME")
        .env_remove("GIT_AUTHOR_EMAIL")
        .env_remove("EMAIL");
    command
}

const WHO: [&str; 4] = ["--name", "Sam Rivera", "--email", "sam@example.com"];

fn git(folder: &Path, args: &[&str]) -> Output {
    Command::new("git")
        .args(args)
        .current_dir(folder)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("git runs")
}

fn commit_count(folder: &Path) -> usize {
    let out = git(folder, &["rev-list", "--count", "HEAD"]);
    if !out.status.success() {
        return 0;
    }
    text(&out.stdout).trim().parse().unwrap()
}

#[test]
fn without_yes_it_previews_and_writes_nothing() {
    let env = Env::new();
    let folder = plain_folder();
    let before = tree_snapshot(folder.path());

    let out = output(first_commit(&env, folder.path(), &WHO));

    assert_success(&out);
    let stdout = text(&out.stdout);
    assert!(stdout.contains("Briareu will run `git init` here and make the first commit."));
    assert!(stdout.contains("Branch: "), "{stdout}");
    assert!(stdout.contains("Message: Initial commit"), "{stdout}");
    assert!(
        stdout.contains(
            "Author and committer: Sam Rivera <sam@example.com>   (used for this commit only)"
        ),
        "{stdout}"
    );
    assert!(stdout.contains("2 files"), "{stdout}");
    assert!(stdout.contains("No .gitignore in this folder"), "{stdout}");
    assert!(stdout.contains("  src/"), "{stdout}");
    assert!(stdout.contains("README.md"), "{stdout}");
    assert!(stdout.contains("As of "), "{stdout}");
    assert!(
        stdout
            .trim_end()
            .ends_with("Nothing was written. Add --yes to make this commit."),
        "{stdout}"
    );
    assert_eq!(tree_snapshot(folder.path()), before);
    assert!(!folder.path().join(".git").exists());
}

#[test]
fn all_lists_every_file_and_a_control_character_is_escaped() {
    let env = Env::new();
    let folder = plain_folder();
    std::fs::write(folder.path().join("evil\u{1b}[2Jname.txt"), "x").unwrap();

    let out = output(first_commit(
        &env,
        folder.path(),
        &["--all", "--name", "S", "--email", "s@e.x"],
    ));

    assert_success(&out);
    let stdout = text(&out.stdout);
    assert!(stdout.contains("  src/main.rs"), "{stdout}");
    assert!(stdout.contains("evil\\u{1b}[2Jname.txt"), "{stdout}");
    assert!(!stdout.contains('\u{1b}'), "{stdout:?}");
}

#[test]
fn a_missing_identity_is_named_and_nothing_is_written() {
    let env = Env::new();
    let folder = plain_folder();

    let preview = output(first_commit(&env, folder.path(), &[]));
    assert_success(&preview);
    assert!(
        text(&preview.stdout)
            .contains("Author and committer: not configured; add --name and --email")
    );

    let out = output(first_commit(&env, folder.path(), &["--yes"]));

    assert_exit(&out, 2);
    assert!(
        text(&out.stderr).contains("Nothing was written: add --name <name> and --email <email>"),
        "{}",
        text(&out.stderr)
    );
    assert!(!folder.path().join(".git").exists());

    let half = output(first_commit(
        &env,
        folder.path(),
        &["--yes", "--name", "Sam"],
    ));
    assert_exit(&half, 2);
    assert!(text(&half.stderr).contains("Nothing was written: add --email <email>"));
    assert!(!folder.path().join(".git").exists());
}

#[test]
fn flagged_files_need_files_checked_and_nothing_else_implies_it() {
    let env = Env::new();
    let folder = plain_folder();
    std::fs::write(folder.path().join(".env"), "TOKEN=1\n").unwrap();

    let preview = output(first_commit(&env, folder.path(), &WHO));
    assert_success(&preview);
    let stdout = text(&preview.stdout);
    assert!(stdout.contains("Check these first:"), "{stdout}");
    assert!(stdout.contains("! .env"), "{stdout}");
    assert!(stdout.contains("May hold a secret"), "{stdout}");

    for extra in [&["--yes"][..], &["--yes", "--json"][..]] {
        let mut args = WHO.to_vec();
        args.extend_from_slice(extra);
        let out = output(first_commit(&env, folder.path(), &args));
        assert_exit(&out, 2);
        assert!(
            text(&out.stderr).contains(
                "Nothing was written: check the files under Check these first, then add --files-checked."
            ),
            "{}",
            text(&out.stderr)
        );
        assert!(!folder.path().join(".git").exists());
    }

    let mut args = WHO.to_vec();
    args.extend_from_slice(&["--yes", "--files-checked"]);
    let committed = output(first_commit(&env, folder.path(), &args));
    assert_success(&committed);
    assert_eq!(commit_count(folder.path()), 1);
}

#[test]
fn yes_makes_exactly_one_commit_with_the_given_identity() {
    let env = Env::new();
    let folder = plain_folder();
    let mut args = WHO.to_vec();
    args.push("--yes");

    let out = output(first_commit(&env, folder.path(), &args));

    assert_success(&out);
    let stdout = text(&out.stdout);
    // The preview of the same run comes first, then the result.
    let preview_at = stdout.find("Folder: ").expect("preview");
    let branch = text(&git(folder.path(), &["branch", "--show-current"]).stdout);
    let made_at = stdout
        .find(&format!("First commit made on {}: ", branch.trim()))
        .expect("result");
    assert!(preview_at < made_at, "{stdout}");
    assert!(stdout.contains(", 2 files"), "{stdout}");
    assert_eq!(commit_count(folder.path()), 1);
    let author = text(&git(folder.path(), &["log", "-1", "--format=%an <%ae>|%cn|%s"]).stdout);
    assert_eq!(
        author.trim(),
        "Sam Rivera <sam@example.com>|Sam Rivera|Initial commit"
    );
    let id = text(&git(folder.path(), &["rev-parse", "--short=7", "HEAD"]).stdout);
    assert!(stdout.contains(id.trim()), "{stdout} vs {id}");
    assert!(
        git(folder.path(), &["status", "--porcelain"])
            .stdout
            .is_empty()
    );

    // A second run is refused: the folder has a commit.
    let again = output(first_commit(&env, folder.path(), &args));
    assert_exit(&again, 2);
    assert!(
        text(&again.stderr).contains("already has a commit"),
        "{}",
        text(&again.stderr)
    );
    assert_eq!(commit_count(folder.path()), 1);
}

#[test]
fn the_identity_defaults_come_from_the_environment() {
    let env = Env::new();
    let folder = plain_folder();
    let mut command = first_commit(&env, folder.path(), &["--yes"]);
    command
        .env("GIT_AUTHOR_NAME", "Env Author")
        .env("GIT_AUTHOR_EMAIL", "env@example.com");

    assert_success(&output(command));

    let author = text(&git(folder.path(), &["log", "-1", "--format=%an <%ae>"]).stdout);
    assert_eq!(author.trim(), "Env Author <env@example.com>");
}

#[test]
fn json_prints_one_object_with_the_outcome_only_for_yes() {
    let env = Env::new();
    let folder = plain_folder();

    let preview = output(first_commit(
        &env,
        folder.path(),
        &[&WHO[..], &["--json"]].concat(),
    ));
    assert_success(&preview);
    let value: Value = serde_json::from_str(&text(&preview.stdout)).expect("one JSON object");
    assert!(value["preview"]["branch"].is_string());
    assert_eq!(value["preview"]["files"], 2);
    assert!(value.get("outcome").is_none());
    assert!(!folder.path().join(".git").exists());

    let made = output(first_commit(
        &env,
        folder.path(),
        &[&WHO[..], &["--json", "--yes"]].concat(),
    ));
    assert_success(&made);
    let value: Value = serde_json::from_str(&text(&made.stdout)).expect("one JSON object");
    assert_eq!(value["outcome"]["outcome"], "committed");
    assert_eq!(value["outcome"]["first_commit"]["files"], 2);
    assert_eq!(commit_count(folder.path()), 1);
}

#[test]
fn a_folder_that_is_refused_says_why_and_exits_2() {
    let env = Env::new();

    // A repository with commits.
    let out = output(first_commit(&env, env.repo.path(), &WHO));
    assert_exit(&out, 2);
    assert!(
        text(&out.stderr).contains("already has a commit"),
        "{}",
        text(&out.stderr)
    );

    // Inside a repository that has no commits: the message names its root.
    let unborn = unborn_repo();
    let inside = unborn.path().join("sub");
    std::fs::create_dir(&inside).unwrap();
    std::fs::write(inside.join("a.txt"), "a").unwrap();
    let out = output(first_commit(&env, &inside, &WHO));
    assert_exit(&out, 2);
    let stderr = text(&out.stderr);
    let root = unborn
        .path()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(stderr.contains("which has no commits yet"), "{stderr}");
    assert!(stderr.contains(&root), "{stderr}");

    // The home folder.
    let home = tempfile::tempdir().unwrap();
    let mut command = first_commit(&env, home.path(), &WHO);
    command.env("HOME", home.path());
    let out = output(command);
    assert_exit(&out, 2);
    assert!(
        text(&out.stderr).contains("Briareu does not make a repository of this folder"),
        "{}",
        text(&out.stderr)
    );
    assert!(!home.path().join(".git").exists());
}

#[test]
fn a_failing_hook_exits_4_with_its_output_and_makes_no_commit() {
    let env = Env::new();
    let repo = unborn_repo();
    std::fs::write(repo.path().join("a.txt"), "a").unwrap();
    let hook = repo.path().join(".git/hooks/pre-commit");
    std::fs::write(&hook, "#!/bin/sh\necho 'hook says no' >&2\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut args = WHO.to_vec();
    args.push("--yes");

    let out = output(first_commit(&env, repo.path(), &args));

    assert_exit(&out, 4);
    let stderr = text(&out.stderr);
    assert!(stderr.contains("the first commit failed"), "{stderr}");
    assert!(stderr.contains("hook says no"), "{stderr}");
    assert_eq!(commit_count(repo.path()), 0);
}

fn run_file(env: &Env, folder: &Path) -> std::path::PathBuf {
    env.orchestration_with(
        json!({ "repo_path": folder.display().to_string() }),
        &[task(
            "Hello",
            &json!({
                "write_files": [{ "path": "hello.txt", "content": "hello\n" }],
                "steps": [{ "say": { "text": "done" } }, { "end_turn": {} }],
            }),
        )],
    )
}

fn lead_file(env: &Env, folder: &Path) -> std::path::PathBuf {
    let path = env.files.path().join("lead.json");
    let body = json!({
        "goal": "Build the thing.",
        "repo_path": folder.display().to_string(),
        "leader": {"provider": "claude_code"},
        "concurrency": 2,
    });
    std::fs::write(&path, body.to_string()).unwrap();
    path
}

#[test]
fn run_and_lead_on_a_plain_folder_name_the_command() {
    let env = Env::new();
    let folder = plain_folder();
    let run = run_file(&env, folder.path());
    let lead = lead_file(&env, folder.path());

    let ran = output(env.run_command(&run, &[]));
    assert_exit(&ran, 2);
    let stderr = text(&ran.stderr);
    assert!(
        stderr.contains(&format!("briareu first-commit {}", folder.path().display())),
        "{stderr}"
    );

    let led = output(env.briareu(&["lead", &lead.display().to_string()]));
    assert_exit(&led, 2);
    assert!(
        text(&led.stderr).contains("briareu first-commit"),
        "{}",
        text(&led.stderr)
    );
    assert!(!folder.path().join(".git").exists());
}

#[test]
fn run_on_a_repository_without_commits_names_the_command_and_inside_another_one_its_root() {
    let env = Env::new();
    let unborn = unborn_repo();
    let run = run_file(&env, unborn.path());

    let ran = output(env.run_command(&run, &[]));
    assert_exit(&ran, 2);
    assert!(
        text(&ran.stderr).contains("briareu first-commit"),
        "{}",
        text(&ran.stderr)
    );

    let inside = unborn.path().join("sub");
    std::fs::create_dir(&inside).unwrap();
    let run = run_file(&env, &inside);
    let ran = output(env.run_command(&run, &[]));
    assert_exit(&ran, 2);
    let stderr = text(&ran.stderr);
    let root = unborn
        .path()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(stderr.contains("which has no commits yet"), "{stderr}");
    assert!(stderr.contains(&root), "{stderr}");
    assert!(!stderr.contains("briareu first-commit"), "{stderr}");
}

#[test]
fn show_prints_the_first_commit_line_and_labels_a_base_that_is_that_commit() {
    let env = Env::new();
    let folder = plain_folder();
    let mut args = WHO.to_vec();
    args.push("--yes");
    assert_success(&output(first_commit(&env, folder.path(), &args)));

    let run = run_file(&env, folder.path());
    let ran = env.run(&run, &[]);
    assert_success(&ran);
    let short = env.only_orchestration().summary.short_id;

    let shown = output(env.briareu(&["show", &short]));

    assert_success(&shown);
    let stdout = text(&shown.stdout);
    let line = stdout
        .lines()
        .find(|line| line.contains("First commit "))
        .unwrap_or_else(|| panic!("{stdout}"));
    assert!(line.contains("made at your request on "), "{line}");
    assert!(line.contains(" UTC: 2 files"), "{line}");
    let base = stdout.lines().find(|l| l.starts_with("Base:")).unwrap();
    assert!(
        base.contains("(your first commit, made with Briareu)"),
        "{base}"
    );

    // A repository with no note prints neither.
    let plain = Env::new();
    let file = plain.orchestration(&[task(
        "Hello",
        &json!({ "steps": [{ "say": { "text": "done" } }, { "end_turn": {} }] }),
    )]);
    assert_success(&plain.run(&file, &[]));
    let short = plain.only_orchestration().summary.short_id;
    let shown = output(plain.briareu(&["show", &short]));
    assert!(!text(&shown.stdout).contains("First commit "));
    assert!(!text(&shown.stdout).contains("your first commit"));
}
