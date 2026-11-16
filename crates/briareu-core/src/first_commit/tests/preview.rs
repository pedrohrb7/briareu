//! The preview (Design 17.3): what it lists, and that it writes nothing in the folder.

use tokio_util::sync::CancellationToken;

use super::{World, contents, snapshot, write};
use crate::first_commit::{Action, EntryKind, Error, FlagKind, Preview};

async fn preview(world: &World, folder: &std::path::Path) -> Preview {
    world
        .engine()
        .preview(folder, &CancellationToken::new())
        .await
        .expect("preview")
}

fn paths(preview: &Preview) -> Vec<String> {
    preview
        .entries
        .all()
        .iter()
        .map(|entry| entry.path.clone())
        .collect()
}

#[tokio::test]
async fn a_plain_folder_previews_what_git_add_all_would_stage_and_writes_nothing() {
    let world = World::new();
    let folder = world.folder("plain");
    write(&folder, "README.md", "hello\n");
    write(&folder, "src/main.rs", "fn main() {}\n");
    write(&folder, "src/lib/mod.rs", "// lib\n");
    write(&folder, ".gitignore", "*.log\n");
    write(&folder, "debug.log", "ignored\n");
    let before = snapshot(&folder);
    let preview = preview(&world, &folder).await;
    assert_eq!(snapshot(&folder), before, "the folder was written");
    assert!(!folder.join(".git").exists());
    assert_eq!(preview.action, Action::InitAndCommit);
    assert_eq!(preview.branch, "main");
    assert_eq!(
        paths(&preview),
        vec![".gitignore", "README.md", "src/lib/mod.rs", "src/main.rs"]
    );
    assert_eq!(preview.files, 4);
    assert_eq!(preview.bytes, 6 + 6 + 7 + 13);
    assert_eq!(preview.staged, 0);
    assert!(preview.top_gitignore);
    assert!(!preview.folder_empty);
    assert!(preview.nested_repositories.is_empty());
    assert!(preview.flagged.is_empty());
    let top: Vec<_> = preview.top().into_iter().map(|e| e.name).collect();
    assert_eq!(top, vec!["src", ".gitignore", "README.md"]);
    assert_eq!(world.attempts_left(), 0, "the attempt folder stays behind");
}

#[tokio::test]
async fn an_unborn_repository_previews_in_place_and_writes_nothing_even_in_dot_git() {
    let world = World::new();
    let folder = world.folder("unborn");
    world.git(&folder, &["init", "-q"]);
    write(&folder, "a.txt", "a\n");
    write(&folder, "dir/b.txt", "bb\n");
    let before = snapshot(&folder);
    let preview = preview(&world, &folder).await;
    assert_eq!(
        snapshot(&folder),
        before,
        "the folder or its .git was written"
    );
    assert_eq!(preview.action, Action::Commit);
    assert_eq!(paths(&preview), vec!["a.txt", "dir/b.txt"]);
    assert_eq!(world.attempts_left(), 0);
}

#[tokio::test]
async fn a_cancelled_preview_writes_nothing_in_either_setup() {
    let world = World::new();
    let plain = world.folder("plain");
    write(&plain, "a.txt", "a\n");
    let unborn = world.folder("unborn");
    world.git(&unborn, &["init", "-q"]);
    write(&unborn, "a.txt", "a\n");
    let before = (snapshot(&plain), snapshot(&unborn));
    let cancel = CancellationToken::new();
    cancel.cancel();
    for folder in [&plain, &unborn] {
        let err = world
            .engine()
            .preview(folder, &cancel)
            .await
            .expect_err("cancelled");
        assert!(matches!(err, Error::Cancelled), "{err:?}");
    }
    assert_eq!((snapshot(&plain), snapshot(&unborn)), before);
    assert_eq!(world.attempts_left(), 0);
}

#[tokio::test]
async fn staged_files_are_included_and_counted_and_a_staged_file_deleted_from_disk_is_left_out() {
    let world = World::new();
    let folder = world.folder("unborn");
    world.git(&folder, &["init", "-q"]);
    write(&folder, "kept.txt", "kept\n");
    write(&folder, "gone.txt", "gone\n");
    write(&folder, "new.txt", "new\n");
    world.git(&folder, &["add", "kept.txt", "gone.txt"]);
    std::fs::remove_file(folder.join("gone.txt")).expect("remove");
    let preview = preview(&world, &folder).await;
    assert_eq!(paths(&preview), vec!["kept.txt", "new.txt"]);
    assert_eq!(preview.staged, 1);
}

#[tokio::test]
async fn a_nested_repository_is_left_out_and_named_but_a_staged_gitlink_stays() {
    let world = World::new();
    let folder = world.folder("unborn");
    world.git(&folder, &["init", "-q"]);
    write(&folder, "top.txt", "top\n");
    let nested = folder.join("sub");
    std::fs::create_dir(&nested).expect("nested");
    world.git(&nested, &["init", "-q"]);
    world.user_commit(&nested, "inside");
    write(&nested, "inner.txt", "inner\n");
    let preview_plain = preview(&world, &folder).await;
    assert_eq!(paths(&preview_plain), vec!["top.txt"]);
    assert_eq!(preview_plain.nested_repositories, vec!["sub"]);

    // The user staged the gitlink: it stays, like any staged entry.
    world.git(&folder, &["add", "sub"]);
    let preview_staged = preview(&world, &folder).await;
    assert_eq!(paths(&preview_staged), vec!["sub", "top.txt"]);
    assert!(preview_staged.nested_repositories.is_empty());
    let sub = preview_staged
        .top()
        .into_iter()
        .find(|e| e.name == "sub")
        .unwrap();
    assert_eq!((sub.kind, sub.bytes), (EntryKind::Submodule, 0));
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_pointing_outside_is_listed_as_a_link() {
    let world = World::new();
    let folder = world.folder("plain");
    let secret = world.folder("outside").join("secret.txt");
    std::fs::write(&secret, "do not read\n").expect("outside file");
    std::os::unix::fs::symlink(&secret, folder.join("link")).expect("symlink");
    let preview = preview(&world, &folder).await;
    let link = preview
        .top()
        .into_iter()
        .find(|e| e.name == "link")
        .expect("link");
    assert_eq!(link.kind, EntryKind::Symlink);
    assert_eq!(link.bytes, secret.to_string_lossy().len() as u64);
}

#[tokio::test]
async fn an_empty_folder_and_an_only_ignored_folder_give_no_entries() {
    let world = World::new();
    let empty = world.folder("empty");
    let preview_empty = preview(&world, &empty).await;
    assert_eq!(preview_empty.files, 0);
    assert!(preview_empty.folder_empty);

    let ignored = world.folder("ignored");
    write(&ignored, "debug.log", "x\n");
    world.config(
        "core.excludesFile",
        &format!("{}/ignore", world.home.display()),
    );
    write(&world.home, "ignore", "*.log\n");
    let preview_ignored = preview(&world, &ignored).await;
    assert_eq!(preview_ignored.files, 0);
    assert!(!preview_ignored.folder_empty);
}

#[tokio::test]
async fn only_a_gitignore_gives_one_file() {
    let world = World::new();
    let folder = world.folder("plain");
    write(&folder, ".gitignore", "*.log\n");
    let preview = preview(&world, &folder).await;
    assert_eq!(paths(&preview), vec![".gitignore"]);
    assert!(preview.top_gitignore);
}

#[tokio::test]
async fn a_gitignore_that_ignores_itself_is_still_reported() {
    let world = World::new();
    let folder = world.folder("plain");
    write(&folder, ".gitignore", ".gitignore\n*.log\n");
    write(&folder, "a.txt", "a\n");
    let preview = preview(&world, &folder).await;
    assert_eq!(paths(&preview), vec!["a.txt"]);
    assert!(preview.top_gitignore);
}

#[tokio::test]
async fn the_branch_follows_init_default_branch_and_an_unborn_repository_keeps_its_own() {
    let world = World::new();
    world.config("init.defaultBranch", "trunk");
    let plain = world.folder("plain");
    write(&plain, "a", "a");
    assert_eq!(preview(&world, &plain).await.branch, "trunk");

    let unborn = world.folder("unborn");
    world.git(&unborn, &["init", "-q", "--initial-branch=develop"]);
    write(&unborn, "a", "a");
    assert_eq!(preview(&world, &unborn).await.branch, "develop");
}

#[tokio::test]
async fn the_global_excludes_file_and_info_exclude_are_respected_in_both_setups() {
    let world = World::new();
    write(&world.home, ".config/git/ignore", "*.global\n");
    let plain = world.folder("plain");
    write(&plain, "a.global", "x");
    write(&plain, "keep.txt", "x");
    assert_eq!(paths(&preview(&world, &plain).await), vec!["keep.txt"]);

    let unborn = world.folder("unborn");
    world.git(&unborn, &["init", "-q"]);
    write(&unborn, ".git/info/exclude", "*.local\n");
    write(&unborn, "a.global", "x");
    write(&unborn, "b.local", "x");
    write(&unborn, "keep.txt", "x");
    assert_eq!(paths(&preview(&world, &unborn).await), vec!["keep.txt"]);
}

#[tokio::test]
async fn the_identity_defaults_follow_the_environment_then_the_config() {
    let world = World::new();
    let folder = world.folder("plain");
    write(&folder, "a", "a");
    let none = preview(&world, &folder).await.identity;
    assert_eq!((none.name, none.email), (None, None));

    world.config("user.name", "Config Name");
    world.config("user.email", "config@example.com");
    let configured = preview(&world, &folder).await.identity;
    assert_eq!(configured.name.as_deref(), Some("Config Name"));
    assert_eq!(configured.email.as_deref(), Some("config@example.com"));

    world.config("author.name", "Author Name");
    let engine = world.engine_with(
        &[("GIT_AUTHOR_EMAIL", "env@example.com")],
        std::time::Duration::from_secs(60),
    );
    let mixed = engine
        .preview(&folder, &CancellationToken::new())
        .await
        .expect("preview")
        .identity;
    assert_eq!(mixed.name.as_deref(), Some("Author Name"));
    assert_eq!(mixed.email.as_deref(), Some("env@example.com"));
}

#[tokio::test]
async fn flagged_files_are_reported_and_ignored_ones_are_not() {
    let world = World::new();
    let folder = world.folder("plain");
    write(&folder, ".gitignore", ".env\n");
    write(&folder, ".env", "SECRET=1\n");
    write(&folder, "deploy.pem", "key\n");
    write(&folder, "node_modules/x/index.js", "x\n");
    let preview = preview(&world, &folder).await;
    let flagged: Vec<_> = preview
        .flagged
        .iter()
        .map(|f| (f.kind, f.path.clone().unwrap_or_default()))
        .collect();
    assert_eq!(
        flagged,
        vec![
            (FlagKind::Secret, "deploy.pem".to_owned()),
            (FlagKind::BuildOutput, "node_modules".to_owned()),
        ]
    );
}

#[tokio::test]
async fn the_token_follows_the_files_the_branch_and_the_ignore_sources() {
    let world = World::new();
    let folder = world.folder("plain");
    write(&folder, "a.txt", "one\n");
    write(&folder, "ignored.log", "noise\n");
    world.config(
        "core.excludesFile",
        &format!("{}/ignore", world.home.display()),
    );
    write(&world.home, "ignore", "*.log\n");
    let base = preview(&world, &folder).await.token;
    assert_eq!(preview(&world, &folder).await.token, base, "not stable");

    // An ignored file's content does not matter.
    write(&folder, "ignored.log", "other noise\n");
    assert_eq!(preview(&world, &folder).await.token, base);

    // Content, a new file, a mode change, the branch and an ignore source do.
    write(&folder, "a.txt", "two\n");
    let edited = preview(&world, &folder).await.token;
    assert_ne!(edited, base);

    write(&folder, "b.txt", "new\n");
    let added = preview(&world, &folder).await.token;
    assert_ne!(added, edited);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(folder.join("b.txt"), std::fs::Permissions::from_mode(0o755))
            .expect("chmod");
        let moded = preview(&world, &folder).await.token;
        assert_ne!(moded, added);
    }

    world.config("init.defaultBranch", "trunk");
    let branched = preview(&world, &folder).await.token;
    assert_ne!(branched, added);

    write(&world.home, "ignore", "*.log\n*.tmp\n");
    assert_ne!(preview(&world, &folder).await.token, branched);
}

#[cfg(unix)]
#[tokio::test]
async fn an_unreadable_file_fails_the_preview_and_names_it() {
    use std::os::unix::fs::PermissionsExt;

    let world = World::new();
    let folder = world.folder("plain");
    write(&folder, "ok.txt", "ok\n");
    write(&folder, "locked.txt", "secret\n");
    let locked = folder.join("locked.txt");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    if std::fs::read(&locked).is_ok() {
        // Running as root: permissions do not apply.
        return;
    }
    let err = world
        .engine()
        .preview(&folder, &CancellationToken::new())
        .await
        .expect_err("unreadable");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644)).expect("chmod back");
    let Error::Failed(failure) = err else {
        panic!("{err:?}");
    };
    assert_eq!(failure.stage, crate::first_commit::Stage::Read);
    assert!(failure.output.contains("locked.txt"), "{}", failure.output);
    assert_eq!(world.attempts_left(), 0);
}

#[tokio::test]
async fn working_tree_files_are_byte_identical_after_a_preview() {
    let world = World::new();
    let folder = world.folder("plain");
    write(&folder, "a.txt", "one\r\ntwo\r\n");
    write(&folder, "dir/b.bin", "\u{0}\u{1}\u{2}");
    let before = contents(&folder);
    preview(&world, &folder).await;
    assert_eq!(contents(&folder), before);
}

/// A clean filter that behaves like git-lfs: it stores the object under `lfs.storage` when git
/// gives it, else in `.git/lfs`, and always leaves a mark outside the folder.
#[cfg(unix)]
#[tokio::test]
async fn an_lfs_like_clean_filter_stores_in_the_scratch_place_not_in_dot_git() {
    use std::os::unix::fs::PermissionsExt;

    let world = World::new();
    let tools = world.folder("tools");
    let script = tools.join("clean.sh");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\ntouch '{}/ran'\nd=$(git config --get lfs.storage || echo .git/lfs)\nmkdir -p \"$d/objects\"\ntouch \"$d/objects/x\"\ncat\n",
            tools.display()
        ),
    )
    .expect("script");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("mode");
    world.config("filter.spy.clean", script.to_str().expect("utf-8"));
    let folder = world.folder("unborn");
    world.git(&folder, &["init", "-q"]);
    write(&folder, ".gitattributes", "*.bin filter=spy\n");
    write(&folder, "a.bin", "data\n");
    let before = snapshot(&folder.join(".git"));
    let preview = preview(&world, &folder).await;
    assert!(tools.join("ran").exists(), "the filter never ran");
    assert_eq!(preview.files, 2);
    assert!(
        !folder.join(".git/lfs").exists(),
        "the preview wrote git-lfs storage in the folder's .git"
    );
    assert_eq!(snapshot(&folder.join(".git")), before);
}
