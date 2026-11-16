//! When the first commit is offered (Design 17.2), against real folders.

use super::{World, write};
use crate::first_commit::{Blocker, Check, Error, Protected};

#[tokio::test]
async fn a_plain_folder_is_offered_with_init() {
    let world = World::new();
    let folder = world.folder("plain");
    let check = world.engine().check(&folder).await.expect("check");
    assert_eq!(check, Check::Offered { folder, init: true });
}

#[tokio::test]
async fn the_top_folder_of_a_repository_with_no_commits_is_offered_without_init() {
    let world = World::new();
    let folder = world.folder("unborn");
    world.git(&folder, &["init", "-q"]);
    let check = world.engine().check(&folder).await.expect("check");
    assert_eq!(
        check,
        Check::Offered {
            folder,
            init: false
        }
    );
}

#[tokio::test]
async fn a_subfolder_of_a_repository_with_no_commits_names_the_top_folder() {
    let world = World::new();
    let top = world.folder("unborn");
    world.git(&top, &["init", "-q"]);
    let sub = top.join("sub");
    std::fs::create_dir(&sub).expect("subfolder");
    let check = world.engine().check(&sub).await.expect("check");
    assert_eq!(check, Check::InsideRepository { root: top });
}

#[tokio::test]
async fn a_repository_with_a_commit_has_commits() {
    let world = World::new();
    let folder = world.folder("repo");
    world.git(&folder, &["init", "-q"]);
    let commit = world.user_commit(&folder, "first");
    let check = world.engine().check(&folder).await.expect("check");
    assert_eq!(
        check,
        Check::HasCommits {
            folder,
            head_ref: Some("main".to_owned()),
            head_commit: commit
        }
    );
}

#[tokio::test]
async fn the_home_folder_is_protected() {
    let world = World::new();
    let check = world.engine().check(&world.home).await.expect("check");
    assert_eq!(
        check,
        Check::Protected {
            folder: world.home.clone(),
            reason: Protected::Home
        }
    );
}

#[tokio::test]
async fn the_home_folder_is_protected_with_no_commits_too() {
    let world = World::new();
    world.git(&world.home, &["init", "-q"]);
    let check = world.engine().check(&world.home).await.expect("check");
    assert!(matches!(
        check,
        Check::Protected {
            reason: Protected::Home,
            ..
        }
    ));
}

#[tokio::test]
async fn the_filesystem_root_is_protected() {
    let world = World::new();
    let check = world
        .engine()
        .check(std::path::Path::new("/"))
        .await
        .expect("check");
    assert!(
        matches!(
            check,
            Check::Protected {
                reason: Protected::FilesystemRoot,
                ..
            }
        ),
        "{check:?}"
    );
}

#[tokio::test]
async fn a_missing_folder_and_a_file_are_not_found() {
    let world = World::new();
    let missing = world.folder("a").join("missing");
    let err = world.engine().check(&missing).await.expect_err("missing");
    assert!(matches!(err, Error::NotFound(_)), "{err:?}");
    let folder = world.folder("b");
    write(&folder, "file.txt", "x");
    let err = world
        .engine()
        .check(&folder.join("file.txt"))
        .await
        .expect_err("a file");
    assert!(
        matches!(err, Error::NotFound(_) | Error::Failed(_)),
        "{err:?}"
    );
}

#[tokio::test]
async fn a_bare_repository_is_blocked() {
    let world = World::new();
    let folder = world.folder("bare");
    world.git(&folder, &["init", "-q", "--bare"]);
    let err = world.engine().check(&folder).await.expect_err("bare");
    assert!(
        matches!(err, Error::Blocked(Blocker::BareRepository)),
        "{err:?}"
    );
}

#[tokio::test]
async fn the_folder_is_canonicalized() {
    let world = World::new();
    let folder = world.folder("real");
    let link = world.folder("links").join("alias");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&folder, &link).expect("symlink");
    #[cfg(unix)]
    {
        let check = world.engine().check(&link).await.expect("check");
        assert_eq!(check, Check::Offered { folder, init: true });
    }
    #[cfg(not(unix))]
    let _ = link;
}
