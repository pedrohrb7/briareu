//! The API refuses bad input with typed errors: the validation table of spec 5.4, repository
//! errors, the dirty working tree, unknown ids and bad limits.

mod api_support;
mod support;

use api_support::{Env, fixture_task, id_of};
use briareu_core::api::{
    ApiError, ApiErrorCode, ApiErrorDetails, ApiRequest, EntryScope, NewOrchestration, NewTask,
    OrchestrationId, SubscribeRequest,
};

fn task(title: &str, brief: &str) -> NewTask {
    NewTask {
        title: title.into(),
        brief: brief.into(),
    }
}

fn fields(error: &ApiError) -> Vec<&str> {
    error.fields.iter().map(|f| f.field.as_str()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_invalid_field_is_reported_at_once() {
    let env = Env::new().await;
    let input = NewOrchestration {
        goal: "  ".into(),
        repo_path: String::new(),
        tasks: vec![task("a", "x"), task(" a ", "y"), task("", "  ")],
        concurrency: Some(9),
        model: Some("  ".into()),
        allowed_commands: vec!["ok".into(), "bad(".into(), "ok".into()],
        bypass_permissions: false,
        allow_git_remotes: false,
        confirm_dirty: false,
        workers_config: briareu_core::adapter::ConfigSource::Isolated,
    };

    let error = env.core.create_orchestration(input).await.unwrap_err();

    assert_eq!(error.code, ApiErrorCode::InvalidInput);
    let got = fields(&error);
    for expected in [
        "goal",
        "repo_path",
        "tasks[1].title",
        "tasks[2].title",
        "tasks[2].brief",
        "concurrency",
        "model",
        "allowed_commands[1]",
        "allowed_commands[2]",
    ] {
        assert!(got.contains(&expected), "{expected} missing from {got:?}");
    }
    assert!(got.len() >= 9);
    // Nothing was recorded.
    assert!(
        env.core
            .list_orchestrations()
            .await
            .unwrap()
            .items
            .is_empty()
    );
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn limits_on_sizes_and_counts() {
    let env = Env::new().await;
    let limits = env.core.app_info().await.unwrap().limits;
    let mut input = env.input(vec![], 1);
    input.goal = "g".repeat(limits.goal_max + 1);

    let error = env
        .core
        .create_orchestration(input.clone())
        .await
        .unwrap_err();
    assert_eq!(fields(&error), ["goal", "tasks"]);

    input.goal = "ok".into();
    input.tasks = (0..=limits.tasks_max)
        .map(|i| task(&format!("t{i}"), "b"))
        .collect();
    input.tasks[0].title = "t".repeat(limits.title_max + 1);
    input.tasks[1].brief = "b".repeat(limits.brief_max + 1);
    input.allowed_commands = vec!["c".repeat(limits.allowed_command_max + 1)];
    let error = env.core.create_orchestration(input).await.unwrap_err();
    for expected in [
        "tasks",
        "tasks[0].title",
        "tasks[1].brief",
        "allowed_commands[0]",
    ] {
        assert!(fields(&error).contains(&expected), "{:?}", error.fields);
    }
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn repository_errors_have_their_own_codes() {
    let env = Env::new().await;
    let tasks = || vec![task("a", "x")];
    let code = |path: &std::path::Path| {
        let mut input = env.input(tasks(), 1);
        input.repo_path = path.display().to_string();
        let core = &env.core;
        async move { core.create_orchestration(input).await.unwrap_err().code }
    };

    assert_eq!(
        code(&env.data.path().join("missing")).await,
        ApiErrorCode::RepoNotFound
    );
    let plain = tempfile::tempdir().unwrap();
    assert_eq!(code(plain.path()).await, ApiErrorCode::RepoNotGit);
    let bare = tempfile::tempdir().unwrap();
    git(bare.path(), &["init", "--quiet", "--bare"]);
    assert_eq!(code(bare.path()).await, ApiErrorCode::RepoBare);
    let empty = tempfile::tempdir().unwrap();
    git(empty.path(), &["init", "--quiet"]);
    assert_eq!(code(empty.path()).await, ApiErrorCode::RepoNoCommits);

    // The preflight gives the same answers.
    let error = env
        .core
        .preflight_repository(&plain.path().display().to_string())
        .await
        .unwrap_err();
    assert_eq!(error.code, ApiErrorCode::RepoNotGit);
    let error = env.core.preflight_repository("  ").await.unwrap_err();
    assert_eq!(error.code, ApiErrorCode::InvalidInput);
    env.shutdown().await;
}

fn git(dir: &std::path::Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(status.success());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dirty_tree_needs_confirmation_and_is_remembered() {
    let env = Env::new().await;
    std::fs::write(env.repo.path().join("scratch.txt"), "x").unwrap();
    std::fs::write(env.repo.path().join("README.md"), "changed\n").unwrap();
    let tasks = || vec![fixture_task("a", "write_edit.jsonl")];

    let error = env
        .core
        .create_orchestration(env.input(tasks(), 1))
        .await
        .unwrap_err();

    assert_eq!(error.code, ApiErrorCode::DirtyTreeUnconfirmed);
    let Some(ApiErrorDetails::DirtyTree {
        dirty_count,
        dirty_paths,
    }) = error.details
    else {
        panic!("dirty details expected");
    };
    assert_eq!(dirty_count, 2);
    assert!(dirty_paths.contains(&"scratch.txt".to_owned()));
    assert!(dirty_paths.contains(&"README.md".to_owned()));
    assert!(
        env.core
            .list_orchestrations()
            .await
            .unwrap()
            .items
            .is_empty()
    );

    let preflight = env
        .core
        .preflight_repository(&env.repo.path().display().to_string())
        .await
        .unwrap();
    assert_eq!(preflight.dirty_count, 2);
    assert_eq!(preflight.head_ref.as_deref(), Some("main"));

    let mut input = env.input(tasks(), 1);
    input.confirm_dirty = true;
    let detail = env.core.create_orchestration(input).await.unwrap();
    assert!(detail.summary.dirty_at_start);
    let listed = env.core.list_orchestrations().await.unwrap();
    assert!(listed.items[0].dirty_at_start);
    api_support::wait_finished(&env.core, detail.summary.id).await;
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_ids_and_bad_limits() {
    let env = Env::new().await;
    let unknown_worker = id_of("00000000-0000-4000-8000-000000000001");
    let unknown_orchestration: OrchestrationId =
        "00000000-0000-4000-8000-000000000002".parse().unwrap();

    let not_found = |error: ApiError| assert_eq!(error.code, ApiErrorCode::NotFound, "{error}");
    not_found(
        env.core
            .get_orchestration(unknown_orchestration)
            .await
            .unwrap_err(),
    );
    not_found(
        env.core
            .get_worker_log(unknown_worker, 0, 10)
            .await
            .unwrap_err(),
    );
    not_found(env.core.get_log_entry(unknown_worker, 1).await.unwrap_err());
    not_found(
        env.core
            .get_raw_lines(unknown_worker, 0, 10)
            .await
            .unwrap_err(),
    );
    not_found(env.core.get_raw_line(unknown_worker, 1).await.unwrap_err());
    not_found(env.core.cancel_worker(unknown_worker).await.unwrap_err());

    for limit in [0, 1001] {
        let error = env
            .core
            .get_worker_log(unknown_worker, 0, limit)
            .await
            .unwrap_err();
        assert_eq!(error.code, ApiErrorCode::InvalidInput);
        assert_eq!(fields(&error), ["limit"]);
        let error = env
            .core
            .get_raw_lines(unknown_worker, 0, limit)
            .await
            .unwrap_err();
        assert_eq!(fields(&error), ["limit"]);
    }

    // A real worker with a missing entry or line.
    let detail = env
        .create(vec![fixture_task("a", "bash_tool.jsonl")], 1)
        .await;
    let worker = detail.workers[0].id;
    not_found(env.core.get_log_entry(worker, 9999).await.unwrap_err());
    not_found(env.core.get_raw_line(worker, 9999).await.unwrap_err());
    api_support::wait_finished(&env.core, detail.summary.id).await;
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn subscribe_refuses_a_cursor_ahead_of_the_log_and_unknown_scopes() {
    let env = Env::new().await;

    let ahead = env
        .core
        .subscribe(SubscribeRequest {
            from: 1000,
            entries: EntryScope::None,
        })
        .await
        .unwrap_err();
    assert_eq!(ahead.code, ApiErrorCode::InvalidInput);
    assert_eq!(fields(&ahead), ["from"]);

    let unknown = env
        .core
        .subscribe(SubscribeRequest {
            from: 0,
            entries: EntryScope::Worker {
                id: id_of("00000000-0000-4000-8000-000000000003"),
            },
        })
        .await
        .unwrap_err();
    assert_eq!(unknown.code, ApiErrorCode::NotFound);

    // The dispatcher also reports validation errors through ApiRequest.
    let response = env
        .core
        .dispatch(ApiRequest::PreflightRepository(
            briareu_core::api::PreflightRepositoryParams {
                path: String::new(),
            },
        ))
        .await;
    assert_eq!(response.unwrap_err().code, ApiErrorCode::InvalidInput);
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_handle_on_the_same_data_dir_is_refused() {
    // A second handle on the same data directory is refused while the first runs.
    let env = Env::new().await;
    let other = briareu_core::api::Briareu::open(
        api_support::core_config(env.data.path()),
        tokio::runtime::Handle::current(),
    )
    .await;
    assert!(matches!(
        other,
        Err(briareu_core::api::OpenError::AlreadyRunning { .. })
    ));
    env.shutdown().await;
}
