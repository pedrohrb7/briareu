//! The commit's steps and rollbacks (Design 17.4), without hooks (see `hooks.rs`).

use tokio_util::sync::CancellationToken;

use super::{World, contents, write};
use crate::first_commit::{
    Blocker, CommitOutcome, CommitRequest, Error, FirstCommitEngine, Made, Preview, Stage,
};

pub(super) async fn preview(engine: &FirstCommitEngine, folder: &std::path::Path) -> Preview {
    engine
        .preview(folder, &CancellationToken::new())
        .await
        .expect("preview")
}

pub(super) fn request(preview: &Preview) -> CommitRequest {
    CommitRequest {
        folder: preview.folder.clone(),
        token: preview.token.clone(),
        name: "Ana Souza".to_owned(),
        email: "ana@example.com".to_owned(),
        files_checked: false,
    }
}

pub(super) async fn commit_ok(engine: &FirstCommitEngine, request: &CommitRequest) -> Made {
    match engine.commit(request).await.expect("commit") {
        CommitOutcome::Committed(made) => made,
        other => panic!("not committed: {other:?}"),
    }
}

#[tokio::test]
async fn a_plain_folder_gets_git_init_and_one_commit_with_no_parent() {
    let world = World::new();
    let folder = world.folder("plain");
    write(&folder, "README.md", "hello\n");
    write(&folder, "src/main.rs", "fn main() {}\n");
    let before = contents(&folder);
    let engine = world.engine();
    let preview = preview(&engine, &folder).await;
    let made = commit_ok(&engine, &request(&preview)).await;

    assert_eq!(made.branch, "main");
    assert_eq!(made.files, 2);
    assert_eq!(
        world.git(&folder, &["rev-parse", "HEAD"]).trim(),
        made.commit
    );
    assert_eq!(
        world.git(&folder, &["rev-list", "--count", "HEAD"]).trim(),
        "1"
    );
    assert_eq!(
        world.git(&folder, &["log", "-1", "--format=%P"]).trim(),
        "",
        "the commit has a parent"
    );
    assert_eq!(
        world.git(&folder, &["log", "-1", "--format=%s"]).trim(),
        "Initial commit"
    );
    assert_eq!(
        world.git(&folder, &["ls-tree", "-r", "--name-only", "HEAD"]),
        "README.md\nsrc/main.rs\n"
    );
    // The index is installed: git status is clean, the working tree untouched, no leftovers.
    assert_eq!(world.git(&folder, &["status", "--porcelain"]), "");
    assert_eq!(contents(&folder), before);
    assert_eq!(world.attempts_left(), 0);
}

#[tokio::test]
async fn an_unborn_repository_is_committed_without_init_and_staged_files_are_included() {
    let world = World::new();
    let folder = world.folder("unborn");
    world.git(&folder, &["init", "-q", "--initial-branch=trunk"]);
    write(&folder, "staged.txt", "staged\n");
    write(&folder, "plain.txt", "plain\n");
    world.git(&folder, &["add", "staged.txt"]);
    let engine = world.engine();
    let preview = preview(&engine, &folder).await;
    assert_eq!(preview.staged, 1);
    let made = commit_ok(&engine, &request(&preview)).await;
    assert_eq!(made.branch, "trunk");
    assert_eq!(made.files, 2);
    assert_eq!(world.git(&folder, &["status", "--porcelain"]), "");
    assert_eq!(
        world.git(&folder, &["rev-list", "--count", "HEAD"]).trim(),
        "1"
    );
}

#[tokio::test]
async fn an_empty_folder_gets_an_empty_commit() {
    let world = World::new();
    let folder = world.folder("empty");
    let engine = world.engine();
    let preview = preview(&engine, &folder).await;
    assert!(preview.folder_empty);
    let made = commit_ok(&engine, &request(&preview)).await;
    assert_eq!(made.files, 0);
    assert_eq!(world.git(&folder, &["ls-tree", "-r", "HEAD"]), "");
    assert_eq!(
        world.git(&folder, &["rev-list", "--count", "HEAD"]).trim(),
        "1"
    );
}

#[tokio::test]
async fn the_typed_identity_is_author_and_committer_and_no_config_is_written() {
    let world = World::new();
    let folder = world.folder("plain");
    write(&folder, "a.txt", "a\n");
    let engine = world.engine();
    let preview = preview(&engine, &folder).await;
    let global_before = std::fs::read(&world.gitconfig).expect("global config");
    let mut req = request(&preview);
    req.name = "  Ana  Souza ".to_owned();
    req.email = " ana@example.com ".to_owned();
    commit_ok(&engine, &req).await;
    assert_eq!(
        world
            .git(&folder, &["log", "-1", "--format=%an <%ae> | %cn <%ce>"])
            .trim(),
        "Ana  Souza <ana@example.com> | Ana  Souza <ana@example.com>"
    );
    assert_eq!(
        std::fs::read(&world.gitconfig).expect("global config"),
        global_before
    );
    let repo_config = std::fs::read_to_string(folder.join(".git/config")).expect("repo config");
    assert!(
        !repo_config.contains("Ana") && !repo_config.contains("ana@example.com"),
        "{repo_config}"
    );
    let leftovers = std::fs::read_dir(world.data.join("first-commit"))
        .map(Iterator::count)
        .unwrap_or(0);
    assert_eq!(leftovers, 0);
}

#[tokio::test]
async fn an_invalid_identity_is_refused_before_anything_is_done() {
    let world = World::new();
    let folder = world.folder("plain");
    write(&folder, "a.txt", "a\n");
    let engine = world.engine();
    let preview = preview(&engine, &folder).await;
    let mut req = request(&preview);
    req.email = "not an email".to_owned();
    let err = engine.commit(&req).await.expect_err("invalid");
    assert!(matches!(err, Error::InvalidInput(_)), "{err:?}");
    assert!(!folder.join(".git").exists());
}

#[tokio::test]
async fn flagged_files_need_the_tick_and_the_commit_keeps_them() {
    let world = World::new();
    let folder = world.folder("plain");
    write(&folder, "deploy.pem", "key\n");
    let engine = world.engine();
    let preview = preview(&engine, &folder).await;
    assert!(!preview.flagged.is_empty());
    let mut req = request(&preview);
    let err = engine.commit(&req).await.expect_err("not checked");
    assert!(matches!(err, Error::FilesNotChecked), "{err:?}");
    assert!(
        !folder.join(".git").exists(),
        "nothing may be done without the tick"
    );
    req.files_checked = true;
    commit_ok(&engine, &req).await;
    assert_eq!(
        world.git(&folder, &["ls-tree", "-r", "--name-only", "HEAD"]),
        "deploy.pem\n"
    );
}

#[tokio::test]
async fn a_change_after_the_preview_does_nothing_not_even_git_init() {
    let world = World::new();
    let engine = world.engine();
    for (name, change) in [
        ("edit", "edit"),
        ("new file", "new"),
        ("new ignore rule", "ignore"),
    ] {
        let folder = world.folder(&name.replace(' ', "-"));
        write(&folder, "a.txt", "one\n");
        write(&folder, "b.log", "log\n");
        let preview = preview(&engine, &folder).await;
        match change {
            "edit" => write(&folder, "a.txt", "two\n"),
            "new" => write(&folder, "c.txt", "new\n"),
            _ => write(&folder, ".gitignore", "*.log\n"),
        }
        let outcome = engine.commit(&request(&preview)).await.expect("outcome");
        let CommitOutcome::Changed(new) = outcome else {
            panic!("{name}: {outcome:?}");
        };
        assert_ne!(new.token, preview.token, "{name}");
        assert!(!folder.join(".git").exists(), "{name}: git init ran");
        assert_eq!(world.attempts_left(), 0, "{name}");
    }
}

#[tokio::test]
async fn a_commit_made_meanwhile_gives_already_has_commit() {
    let world = World::new();
    let folder = world.folder("unborn");
    world.git(&folder, &["init", "-q"]);
    write(&folder, "a.txt", "a\n");
    let engine = world.engine();
    let preview = preview(&engine, &folder).await;
    let theirs = world.user_commit(&folder, "theirs");
    let outcome = engine.commit(&request(&preview)).await.expect("outcome");
    let CommitOutcome::AlreadyHasCommit {
        head_ref,
        head_commit,
    } = outcome
    else {
        panic!("{outcome:?}");
    };
    assert_eq!(head_ref.as_deref(), Some("main"));
    assert_eq!(head_commit, theirs);
    assert_eq!(world.git(&folder, &["rev-parse", "HEAD"]).trim(), theirs);
}

#[tokio::test]
async fn a_folder_inside_a_repository_or_a_protected_one_is_blocked() {
    let world = World::new();
    let engine = world.engine();
    let top = world.folder("unborn");
    world.git(&top, &["init", "-q"]);
    let sub = top.join("sub");
    std::fs::create_dir(&sub).expect("sub");
    let mut req = CommitRequest {
        folder: sub,
        token: "x".to_owned(),
        name: "Ana".to_owned(),
        email: "a@b.c".to_owned(),
        files_checked: true,
    };
    let err = engine.commit(&req).await.expect_err("inside");
    assert!(
        matches!(err, Error::Blocked(Blocker::InsideRepository { .. })),
        "{err:?}"
    );
    req.folder = world.home.clone();
    let err = engine.commit(&req).await.expect_err("home");
    assert!(
        matches!(err, Error::Blocked(Blocker::Protected { .. })),
        "{err:?}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_read_only_folder_fails_at_init() {
    use std::os::unix::fs::PermissionsExt;

    let world = World::new();
    let folder = world.folder("readonly");
    write(&folder, "a.txt", "a\n");
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555)).expect("chmod");
    let writable = std::fs::File::create(folder.join("probe")).is_ok();
    if writable {
        // Running as root: permissions do not apply.
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        return;
    }
    let engine = world.engine();
    let preview = preview(&engine, &folder).await;
    let err = engine
        .commit(&request(&preview))
        .await
        .expect_err("read only");
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).expect("chmod back");
    let Error::Failed(failure) = err else {
        panic!("{err:?}");
    };
    assert_eq!(failure.stage, Stage::Init);
    assert!(!failure.initialized);
    assert_eq!(world.attempts_left(), 0);
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_is_committed_as_a_link_and_a_nested_repository_is_left_out() {
    let world = World::new();
    let folder = world.folder("plain");
    let outside = world.folder("outside").join("secret.txt");
    std::fs::write(&outside, "do not read\n").expect("outside file");
    std::os::unix::fs::symlink(&outside, folder.join("link")).expect("symlink");
    write(&folder, "top.txt", "top\n");
    let nested = folder.join("sub");
    std::fs::create_dir(&nested).expect("nested");
    world.git(&nested, &["init", "-q"]);
    write(&nested, "inner.txt", "inner\n");
    let engine = world.engine();
    let preview = preview(&engine, &folder).await;
    assert_eq!(preview.nested_repositories, vec!["sub"]);
    commit_ok(&engine, &request(&preview)).await;
    let tree = world.git(&folder, &["ls-tree", "HEAD"]);
    assert!(tree.contains("120000 blob"), "{tree}");
    assert!(!tree.contains("sub"), "{tree}");
    assert_eq!(
        world.git(&folder, &["show", "HEAD:link"]).trim(),
        outside.to_string_lossy()
    );
    assert_eq!(world.git(&folder, &["status", "--porcelain"]), "?? sub/\n");
}
