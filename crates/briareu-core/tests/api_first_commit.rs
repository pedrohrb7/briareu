//! The first commit through the public API only (spec 17.8 and 17.11): the offer of a refusal,
//! preview, entries, cancel and commit on plain folders, the errors, and the rule that Briareu's
//! later work never adds a commit to the user's branch.

mod api_support;
mod support;

use std::path::Path;

use api_support::{
    Env, call, end_turn, plan_subtask, planning, scenario_task, wait_detail, wait_finished,
    wait_for, writes,
};
use briareu_core::api::{
    ApiErrorCode, ApiErrorDetails, ApiRequest, ApiResponse, ApplyOutcome,
    CancelFirstCommitPreviewParams, EntryKind, FirstCommitAction, FirstCommitBlocker,
    FirstCommitOffer, FirstCommitOutcome, FirstCommitStage, FlagKind, GetFirstCommitEntriesParams,
    MakeFirstCommitParams, OrchestrationStage, PreviewFirstCommitParams, ProtectedFolder,
    SubtaskStatus, WorkerState,
};
use serde_json::json;
use support::repo::{git_env, tree_snapshot, unborn_repo};
use tempfile::TempDir;

/// A folder that is not a git repository, with a few files and a secret.
fn plain_folder() -> TempDir {
    let dir = tempfile::tempdir().expect("temporary directory");
    let write = |rel: &str, text: &str| {
        let path = dir.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("README.md", "# project\n");
    write("src/main.rs", "fn main() {}\n");
    write("src/lib.rs", "pub fn f() {}\n");
    write(".env", "TOKEN=1\n");
    dir
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = git_env(dir, args, &[], None);
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn confirm(folder: &Path, token: &str, checked: bool) -> MakeFirstCommitParams {
    MakeFirstCommitParams {
        folder: folder.display().to_string(),
        token: token.to_owned(),
        name: "Sam Rivera".to_owned(),
        email: "sam@example.com".to_owned(),
        files_checked: checked,
    }
}

fn offer_of(error: &briareu_core::api::ApiError) -> &FirstCommitOffer {
    match &error.details {
        Some(ApiErrorDetails::FirstCommitOffer { offer }) => offer,
        other => panic!("no offer in the details: {other:?} ({error:?})"),
    }
}

fn canonical(path: &Path) -> String {
    std::fs::canonicalize(path).unwrap().display().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_carries_the_offer_in_all_three_places() {
    let env = Env::new().await;
    let folder = plain_folder();
    let path = folder.path().display().to_string();
    let offered = FirstCommitOffer::Offered {
        folder: canonical(folder.path()),
        init: true,
    };

    let preflight = env.core.preflight_repository(&path).await.unwrap_err();
    assert_eq!(preflight.code, ApiErrorCode::RepoNotGit);
    assert_eq!(offer_of(&preflight), &offered);

    let mut manual = env.input(vec![scenario_task("a", &writes("a.txt", "a"))], 1);
    manual.repo_path = path.clone();
    let created = env.core.create_orchestration(manual).await.unwrap_err();
    assert_eq!(created.code, ApiErrorCode::RepoNotGit);
    assert_eq!(offer_of(&created), &offered);

    let mut leader = env.leader_input(&planning(json!([]), vec![]));
    leader.repo_path = path;
    let created = env
        .core
        .create_leader_orchestration(leader)
        .await
        .unwrap_err();
    assert_eq!(created.code, ApiErrorCode::RepoNotGit);
    assert_eq!(offer_of(&created), &offered);

    // An unborn repository: git is already there, no `init`; a folder inside it names its root.
    let unborn = unborn_repo();
    let error = env
        .core
        .preflight_repository(&unborn.path().display().to_string())
        .await
        .unwrap_err();
    assert_eq!(error.code, ApiErrorCode::RepoNoCommits);
    assert_eq!(
        offer_of(&error),
        &FirstCommitOffer::Offered {
            folder: canonical(unborn.path()),
            init: false
        }
    );
    std::fs::create_dir(unborn.path().join("sub")).unwrap();
    let error = env
        .core
        .preflight_repository(&unborn.path().join("sub").display().to_string())
        .await
        .unwrap_err();
    assert_eq!(
        offer_of(&error),
        &FirstCommitOffer::InsideRepository {
            root: canonical(unborn.path())
        }
    );

    // The home folder is never offered a commit.
    if let Some(home) = std::env::home_dir().filter(|home| home.is_dir()) {
        let error = env
            .core
            .preflight_repository(&home.display().to_string())
            .await
            .unwrap_err();
        if matches!(
            error.code,
            ApiErrorCode::RepoNotGit | ApiErrorCode::RepoNoCommits
        ) {
            assert_eq!(
                offer_of(&error),
                &FirstCommitOffer::ProtectedFolder {
                    reason: ProtectedFolder::Home
                }
            );
        }
    }
    // A repository with a commit has nothing to offer.
    let committed = env.repo.path().display().to_string();
    assert!(env.core.preflight_repository(&committed).await.is_ok());
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plain_folder_is_previewed_listed_and_committed() {
    let env = Env::new().await;
    let folder = plain_folder();
    let path = folder.path().display().to_string();
    let before = tree_snapshot(folder.path());

    let preview = env.core.preview_first_commit(&path).await.unwrap();
    assert_eq!(
        tree_snapshot(folder.path()),
        before,
        "the preview writes nothing in the folder"
    );
    assert!(!preview.token.is_empty());
    assert_eq!(preview.action, FirstCommitAction::InitAndCommit);
    assert_eq!(preview.message, "Initial commit");
    assert_eq!(preview.files, 4);
    assert!(!preview.folder_empty && !preview.top_gitignore);
    assert_eq!(preview.staged, 0);
    assert!(preview.nested_repositories.is_empty());
    let flagged: Vec<_> = preview
        .flagged
        .iter()
        .map(|f| (f.kind, f.path.as_deref()))
        .collect();
    assert_eq!(flagged, vec![(FlagKind::Secret, Some(".env"))]);
    let top: Vec<_> = preview
        .top
        .iter()
        .map(|e| (e.name.as_str(), e.kind, e.files))
        .collect();
    assert!(top.contains(&("src", EntryKind::Folder, 2)), "{top:?}");
    assert!(top.contains(&("README.md", EntryKind::File, 1)), "{top:?}");

    // Entries come from the preview: one level, then every file.
    let src = env
        .core
        .get_first_commit_entries(&path, &preview.token, "src", false)
        .await
        .unwrap();
    assert_eq!(src.dir, "src");
    let names: Vec<_> = src.entries.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(names, vec!["src/lib.rs", "src/main.rs"]);
    let all = env
        .core
        .get_first_commit_entries(&path, &preview.token, "", true)
        .await
        .unwrap();
    assert_eq!(all.entries.len(), 4);
    assert!(all.entries.iter().all(|e| e.kind != EntryKind::Folder));
    let stale = env
        .core
        .get_first_commit_entries(&path, "other-token", "", false)
        .await
        .unwrap_err();
    assert_eq!(stale.code, ApiErrorCode::PreviewExpired);
    let missing = env
        .core
        .get_first_commit_entries(&path, &preview.token, "nope", false)
        .await
        .unwrap_err();
    assert_eq!(missing.code, ApiErrorCode::NotFound);
    let cancelled = env.core.cancel_first_commit_preview(&path).await.unwrap();
    assert!(!cancelled.cancelled, "nothing was running");

    // The confirmation checks: the flagged files, then the identity.
    let unchecked = env
        .core
        .make_first_commit(confirm(folder.path(), &preview.token, false))
        .await
        .unwrap_err();
    assert_eq!(unchecked.code, ApiErrorCode::InvalidInput);
    assert_eq!(unchecked.fields[0].field, "files_checked");
    let mut bad = confirm(folder.path(), &preview.token, true);
    bad.name = "  ".into();
    bad.email = "a b@c".into();
    let invalid = env.core.make_first_commit(bad).await.unwrap_err();
    assert_eq!(invalid.code, ApiErrorCode::InvalidInput);
    let fields: Vec<_> = invalid.fields.iter().map(|f| f.field.as_str()).collect();
    assert_eq!(fields, vec!["name", "email"]);
    assert!(!folder.path().join(".git").exists(), "nothing was done");

    let outcome = env
        .core
        .make_first_commit(confirm(folder.path(), &preview.token, true))
        .await
        .unwrap();
    let FirstCommitOutcome::Committed { first_commit } = outcome else {
        panic!("the commit must be made: {outcome:?}");
    };
    assert_eq!(first_commit.files, 4);
    assert_eq!(first_commit.branch, preview.branch);
    assert_eq!(
        git(folder.path(), &["rev-parse", "HEAD"]),
        first_commit.commit
    );
    assert_eq!(git(folder.path(), &["rev-list", "--count", "HEAD"]), "1");
    assert_eq!(
        git(
            folder.path(),
            &["log", "-1", "--format=%an <%ae>|%cn <%ce>|%s"]
        ),
        "Sam Rivera <sam@example.com>|Sam Rivera <sam@example.com>|Initial commit"
    );
    assert_eq!(git(folder.path(), &["status", "--porcelain"]), "");

    // The folder has a commit now: nothing to preview, nothing offered, and the preview is gone.
    let blocked = env.core.preview_first_commit(&path).await.unwrap_err();
    assert_eq!(blocked.code, ApiErrorCode::FirstCommitBlocked);
    assert_eq!(
        blocked.details,
        Some(ApiErrorDetails::FirstCommitBlocked {
            blocker: FirstCommitBlocker::HasCommits
        })
    );
    let gone = env
        .core
        .get_first_commit_entries(&path, &preview.token, "", false)
        .await
        .unwrap_err();
    assert_eq!(gone.code, ApiErrorCode::PreviewExpired);
    assert!(env.core.preflight_repository(&path).await.is_ok());
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn argument_and_folder_errors_and_the_method_tags() {
    let env = Env::new().await;
    let empty = env.core.preview_first_commit("  ").await.unwrap_err();
    assert_eq!(empty.code, ApiErrorCode::InvalidInput);
    assert_eq!(empty.fields[0].field, "folder");
    let missing = env
        .core
        .preview_first_commit("/nonexistent-briareu-folder")
        .await
        .unwrap_err();
    assert_eq!(missing.code, ApiErrorCode::RepoNotFound);
    let committed = env
        .core
        .preview_first_commit(&env.repo.path().display().to_string())
        .await
        .unwrap_err();
    assert_eq!(committed.code, ApiErrorCode::FirstCommitBlocked);

    // Inside another repository without a commit: blocked, naming the root.
    let unborn = unborn_repo();
    std::fs::create_dir(unborn.path().join("sub")).unwrap();
    let inside = env
        .core
        .preview_first_commit(&unborn.path().join("sub").display().to_string())
        .await
        .unwrap_err();
    assert_eq!(
        inside.details,
        Some(ApiErrorDetails::FirstCommitBlocked {
            blocker: FirstCommitBlocker::InsideRepository {
                root: canonical(unborn.path())
            }
        })
    );

    // Every method answers with its own method.
    let folder = plain_folder();
    let path = folder.path().display().to_string();
    let response = env
        .core
        .dispatch(ApiRequest::PreviewFirstCommit(PreviewFirstCommitParams {
            folder: path.clone(),
        }))
        .await
        .unwrap();
    let ApiResponse::PreviewFirstCommit(preview) = response else {
        panic!("wrong response");
    };
    let response = env
        .core
        .dispatch(ApiRequest::CancelFirstCommitPreview(
            CancelFirstCommitPreviewParams {
                folder: path.clone(),
            },
        ))
        .await
        .unwrap();
    assert!(matches!(response, ApiResponse::CancelFirstCommitPreview(_)));
    let response = env
        .core
        .dispatch(ApiRequest::GetFirstCommitEntries(
            GetFirstCommitEntriesParams {
                folder: path.clone(),
                token: preview.token.clone(),
                dir: String::new(),
                recursive: true,
            },
        ))
        .await
        .unwrap();
    assert!(matches!(response, ApiResponse::GetFirstCommitEntries(_)));
    let response = env
        .core
        .dispatch(ApiRequest::MakeFirstCommit(confirm(
            folder.path(),
            &preview.token,
            true,
        )))
        .await
        .unwrap();
    assert!(matches!(
        response,
        ApiResponse::MakeFirstCommit(FirstCommitOutcome::Committed { .. })
    ));
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_folder_or_a_foreign_commit_does_nothing() {
    let env = Env::new().await;
    let folder = plain_folder();
    let path = folder.path().display().to_string();

    let preview = env.core.preview_first_commit(&path).await.unwrap();
    std::fs::write(folder.path().join("new.txt"), "new\n").unwrap();
    let outcome = env
        .core
        .make_first_commit(confirm(folder.path(), &preview.token, true))
        .await
        .unwrap();
    let FirstCommitOutcome::Changed { preview: fresh } = outcome else {
        panic!("a changed folder must not be committed: {outcome:?}");
    };
    assert_ne!(fresh.token, preview.token);
    assert_eq!(fresh.files, 5);
    assert!(!folder.path().join(".git").exists(), "not even git init");
    // The new preview's entries are readable with its token.
    let entries = env
        .core
        .get_first_commit_entries(&path, &fresh.token, "", true)
        .await
        .unwrap();
    assert_eq!(entries.entries.len(), 5);

    // Somebody commits meanwhile.
    git(folder.path(), &["init", "--quiet"]);
    git(folder.path(), &["add", "README.md"]);
    git(
        folder.path(),
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@localhost",
            "commit",
            "--quiet",
            "-m",
            "mine",
        ],
    );
    let mine = git(folder.path(), &["rev-parse", "HEAD"]);
    let outcome = env
        .core
        .make_first_commit(confirm(folder.path(), &fresh.token, true))
        .await
        .unwrap();
    let FirstCommitOutcome::AlreadyHasCommit { head_commit, .. } = outcome else {
        panic!("another commit exists: {outcome:?}");
    };
    assert_eq!(head_commit, mine);
    assert_eq!(git(folder.path(), &["rev-list", "--count", "HEAD"]), "1");
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_hook_gives_first_commit_failed_with_its_output() {
    use std::os::unix::fs::PermissionsExt;
    let env = Env::new().await;
    let folder = unborn_repo();
    std::fs::write(folder.path().join("a.txt"), "a\n").unwrap();
    let hook = folder.path().join(".git/hooks/pre-commit");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\necho hook says no >&2\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = folder.path().display().to_string();

    let preview = env.core.preview_first_commit(&path).await.unwrap();
    assert_eq!(preview.action, FirstCommitAction::Commit);
    let error = env
        .core
        .make_first_commit(confirm(folder.path(), &preview.token, true))
        .await
        .unwrap_err();
    assert_eq!(error.code, ApiErrorCode::FirstCommitFailed);
    let Some(ApiErrorDetails::FirstCommitFailed { failure }) = &error.details else {
        panic!("no failure in the details: {error:?}");
    };
    assert_eq!(failure.stage, FirstCommitStage::Commit);
    assert!(failure.output.contains("hook says no"), "{failure:?}");
    assert!(!failure.initialized, "the repository existed already");
    let head = git_env(folder.path(), &["rev-parse", "--verify", "HEAD"], &[], None);
    assert!(!head.status.success(), "no commit was made");
    env.shutdown().await;
}

/// Cancelling a preview that is running (Design 17.3, "Cancellation and concurrency"): the API
/// answers `cancelled: true` and the preview call itself fails with the `cancelled` code.
///
/// The preview is made slow without a timing guess: a commit of the same folder holds the
/// folder's pinned repository lock while its `pre-commit` hook waits for a release file, and a
/// preview needs that lock first, so it stays in flight until it is cancelled or the hook ends.
/// The driver below only polls for conditions (the hook started, the preview registered), each
/// with a deadline, and the hook is released at the end, so a failure cannot hang the test.
#[tokio::test(flavor = "multi_thread")]
async fn cancelling_a_running_preview_answers_true_and_the_preview_fails_cancelled() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;
    use tokio::time::{Instant, sleep};

    async fn until(what: &str, mut ready: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !ready() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            sleep(Duration::from_millis(10)).await;
        }
    }

    let env = Env::new().await;
    let folder = unborn_repo();
    std::fs::write(folder.path().join("a.txt"), "a\n").unwrap();
    let signals = tempfile::tempdir().expect("signals dir");
    let started = signals.path().join("started");
    let release = signals.path().join("release");
    let hook = folder.path().join(".git/hooks/pre-commit");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    // The hook announces itself, then waits (bounded) for the release file.
    std::fs::write(
        &hook,
        format!(
            "#!/bin/sh\ntouch '{}'\ni=0\nwhile [ ! -e '{}' ] && [ $i -lt 3000 ]; do\n  sleep 0.01\n  i=$((i+1))\ndone\nexit 0\n",
            started.display(),
            release.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = folder.path().display().to_string();

    let preview = env.core.preview_first_commit(&path).await.unwrap();
    let commit = env
        .core
        .make_first_commit(confirm(folder.path(), &preview.token, true));
    let blocked_preview = env.core.preview_first_commit(&path);
    let driver = async {
        until("the hook to start", || started.exists()).await;
        // The second preview registers itself before it waits for the lock: cancel until the
        // API reports that it found one running.
        let deadline = Instant::now() + Duration::from_secs(30);
        let cancelled = loop {
            let answer = env.core.cancel_first_commit_preview(&path).await.unwrap();
            if answer.cancelled {
                break answer;
            }
            assert!(Instant::now() < deadline, "the preview never registered");
            sleep(Duration::from_millis(10)).await;
        };
        // Cancelled again, nothing is running any more.
        let again = env.core.cancel_first_commit_preview(&path).await.unwrap();
        std::fs::write(&release, "").unwrap();
        (cancelled, again)
    };
    // The preview future is polled only once the hook runs, so the commit holds the lock first.
    let blocked_preview = async {
        until("the hook to start", || started.exists()).await;
        blocked_preview.await
    };
    let (commit, blocked_preview, (cancelled, again)) =
        tokio::join!(commit, blocked_preview, driver);

    assert!(cancelled.cancelled, "a preview was running");
    assert!(
        !again.cancelled,
        "the cancelled preview is not running any more"
    );
    let error = blocked_preview.unwrap_err();
    assert_eq!(error.code, ApiErrorCode::Cancelled, "{error:?}");
    // The commit that held the lock is not disturbed by the cancelled preview.
    assert!(
        matches!(commit.unwrap(), FirstCommitOutcome::Committed { .. }),
        "the commit finishes after the release"
    );
    assert_eq!(git(folder.path(), &["rev-list", "--count", "HEAD"]), "1");
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn later_orchestrations_add_no_commit_and_only_the_first_shows_the_note() {
    let env = Env::new().await;
    let folder = plain_folder();
    let path = folder.path().display().to_string();
    let preview = env.core.preview_first_commit(&path).await.unwrap();
    let FirstCommitOutcome::Committed { first_commit } = env
        .core
        .make_first_commit(confirm(folder.path(), &preview.token, true))
        .await
        .unwrap()
    else {
        panic!("the commit must be made");
    };
    let assert_one_commit = || {
        assert_eq!(git(folder.path(), &["rev-list", "--count", "HEAD"]), "1");
        assert_eq!(
            git(folder.path(), &["rev-parse", "HEAD"]),
            first_commit.commit
        );
    };

    // A manual orchestration: the creation answer, the list and the detail show the note.
    let mut input = env.input(
        vec![scenario_task("hello", &writes("hello.txt", "hi\n"))],
        1,
    );
    input.repo_path = path.clone();
    let created = env.core.create_orchestration(input).await.unwrap();
    let manual = created.summary.id;
    assert_eq!(created.summary.first_commit.as_ref(), Some(&first_commit));
    assert_eq!(created.summary.base_commit, first_commit.commit);
    let done = wait_finished(&env.core, manual).await;
    assert_eq!(done.workers[0].state, WorkerState::Succeeded);
    assert_eq!(done.summary.first_commit.as_ref(), Some(&first_commit));
    let listed = env.core.list_orchestrations().await.unwrap();
    let listed = listed.items.iter().find(|s| s.id == manual).unwrap();
    assert_eq!(listed.first_commit.as_ref(), Some(&first_commit));

    // Apply and Undo write files, never a commit.
    let worker = done.workers[0].id;
    let applying = env.core.preview_apply(manual, Some(worker)).await.unwrap();
    let ApplyOutcome::Applied { apply } = env
        .core
        .apply(manual, Some(worker), applying.token, None)
        .await
        .unwrap()
    else {
        panic!("the result must apply");
    };
    assert!(folder.path().join("hello.txt").exists());
    assert_one_commit();
    env.core.undo_apply(manual, apply.id).await.unwrap();
    assert!(!folder.path().join("hello.txt").exists());
    assert_one_commit();

    // A leader orchestration through its approval: the note was claimed already.
    let scenario = planning(
        json!([plan_subtask(
            "a",
            "Add model",
            &writes("model.txt", "m\n"),
            &[]
        )]),
        vec![
            wait_for("worker_succeeded"),
            call("accept_result", json!({"subtask": "s1"})),
            end_turn(),
            wait_for("all_accepted"),
            call(
                "submit_summary",
                json!({
                    "subtasks": [{"subtask": "s1", "summary": "model added"}],
                    "checks": [],
                    "known_issues": "none",
                    "verdict": "ready",
                    "recommendation": "apply",
                }),
            ),
            end_turn(),
        ],
    );
    let mut leader = env.leader_input(&scenario);
    leader.repo_path = path;
    let created = env.core.create_leader_orchestration(leader).await.unwrap();
    assert_eq!(created.summary.first_commit, None);
    let id = created.summary.id;
    wait_detail(&env.core, id, "a pending plan", |d| {
        d.summary.needs_user.plan_version.is_some()
    })
    .await;
    env.core.approve_plan(id, 1, None).await.unwrap();
    let review = wait_detail(&env.core, id, "the review", |d| {
        d.summary.needs_user.review.is_some()
            && d.subtasks
                .iter()
                .all(|s| s.status == SubtaskStatus::Accepted)
    })
    .await;
    assert_eq!(review.summary.first_commit, None);
    assert_one_commit();
    let summary = review.summary.needs_user.review.unwrap();
    let done = env.core.approve_result(id, summary).await.unwrap();
    assert_eq!(done.summary.stage, Some(OrchestrationStage::Completed));
    assert_eq!(done.summary.first_commit, None);
    assert_one_commit();
    env.shutdown().await;
}
