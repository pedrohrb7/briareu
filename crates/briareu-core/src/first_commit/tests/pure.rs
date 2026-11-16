//! The pure modules: guard, flags, entries and identity.

use std::path::Path;

use crate::first_commit::entries::{Entries, EntryKind, FileEntry, MODE_GITLINK, MODE_SYMLINK};
use crate::first_commit::flags::{
    FLAGGED_LIMIT, FlagKind, LARGE_COMMIT_BYTES, LARGE_FILE_BYTES, flag,
};
use crate::first_commit::guard::{Protected, is_windows_drive_root, protected};
use crate::first_commit::identity::{
    Field, FieldError, IdentityDefaults, Problem, Sources, check, defaults,
};

fn nowhere(_: &Path) -> Option<u64> {
    None
}

// ---- guard ----

#[test]
fn the_home_folder_is_protected() {
    let home = Path::new("/home/ana");
    assert_eq!(protected(home, Some(home), &nowhere), Some(Protected::Home));
    assert_eq!(
        protected(Path::new("/home/ana/project"), Some(home), &nowhere),
        None
    );
}

#[test]
fn every_folder_above_home_is_protected_but_a_sibling_is_not() {
    let home = Path::new("/home/ana");
    for above in ["/home", "/Users"] {
        let home = if above == "/home" {
            home
        } else {
            Path::new("/Users/ana")
        };
        assert_eq!(
            protected(Path::new(above), Some(home), &nowhere),
            Some(Protected::Home),
            "{above}"
        );
    }
    assert_eq!(
        protected(Path::new("/home/anaconda"), Some(home), &nowhere),
        None,
        "whole components only"
    );
    assert_eq!(
        protected(Path::new("/home/bob"), Some(home), &nowhere),
        None
    );
    assert_eq!(
        protected(Path::new("/"), Some(home), &nowhere),
        Some(Protected::FilesystemRoot)
    );
}

#[test]
fn the_filesystem_root_is_protected() {
    assert_eq!(
        protected(Path::new("/"), None, &nowhere),
        Some(Protected::FilesystemRoot)
    );
}

#[test]
fn a_mount_point_is_the_root_of_a_drive() {
    let device = |path: &Path| match path.to_str() {
        Some("/mnt/data") => Some(2),
        Some("/mnt/data/project") => Some(2),
        _ => Some(1),
    };
    assert_eq!(
        protected(Path::new("/mnt/data"), None, &device),
        Some(Protected::DriveRoot)
    );
    assert_eq!(
        protected(Path::new("/mnt/data/project"), None, &device),
        None
    );
    assert_eq!(protected(Path::new("/srv/project"), None, &device), None);
    // A path whose device cannot be read is not guessed to be a mount point.
    assert_eq!(protected(Path::new("/srv/project"), None, &nowhere), None);
}

#[test]
fn windows_drive_and_share_roots_are_recognized_on_every_platform() {
    for root in [
        r"C:\",
        "C:/",
        r"d:\",
        r"\\server\share",
        r"\\server\share\",
        r"\\?\C:\",
        r"\\?\UNC\server\share\",
    ] {
        assert!(is_windows_drive_root(root), "{root}");
    }
    for not_root in [
        "C:",
        r"C:\Users",
        r"\\server",
        r"\\server\share\folder",
        r"\\?\C:\Users",
        "/home/ana",
        "",
    ] {
        assert!(!is_windows_drive_root(not_root), "{not_root}");
    }
}

// ---- flags ----

fn file(path: &str, size: u64) -> FileEntry {
    FileEntry {
        mode: 0o100_644,
        oid: "0".repeat(40),
        path: path.to_owned(),
        size,
    }
}

fn flagged(paths: &[(&str, u64)]) -> Vec<(FlagKind, Option<String>)> {
    let entries: Vec<FileEntry> = paths.iter().map(|(p, s)| file(p, *s)).collect();
    flag(&entries)
        .0
        .into_iter()
        .map(|f| (f.kind, f.path))
        .collect()
}

#[test]
fn secrets_match_by_name_and_extension_ignoring_case() {
    for name in [
        ".env",
        ".ENV",
        ".env.local",
        "config/.env.production",
        "a/server.pem",
        "b/PRIVATE.KEY",
        "c.p12",
        "d.pfx",
        "e.jks",
        "f.keystore",
        "id_rsa",
        "sub/id_ed25519",
        ".netrc",
        ".npmrc",
        ".pypirc",
        ".git-credentials",
        "sub/.GIT-CREDENTIALS",
        ".pgpass",
        ".htpasswd",
        ".dockercfg",
        "credentials",
        "credentials.json",
        "Credentials.JSON",
    ] {
        assert_eq!(
            flagged(&[(name, 1)]),
            vec![(FlagKind::Secret, Some(name.to_owned()))],
            "{name}"
        );
    }
}

#[test]
fn the_exceptions_are_not_secrets() {
    for name in [
        ".env.example",
        ".env.SAMPLE",
        ".env.template",
        "id_rsa.pub",
        "id_ed25519.pub",
        "environment",
        "credentials-notes.txt",
        "keyboard.txt",
    ] {
        assert!(flagged(&[(name, 1)]).is_empty(), "{name}");
    }
}

#[test]
fn a_file_named_like_a_build_folder_is_not_build_output() {
    assert!(flagged(&[("build", 1), ("src/target", 1), ("dist", 1)]).is_empty());
}

#[test]
fn build_output_is_reported_once_as_its_outermost_folder() {
    let entries = vec![
        file("dist/a.js", 10),
        file("dist/node_modules/x/index.js", 20),
        file("src/main.rs", 5),
        file("target/debug/app", 100),
        file("target/release/app", 200),
        file("web/Node_Modules/y.js", 7),
    ];
    let (flagged, omitted) = flag(&entries);
    assert_eq!(omitted, 0);
    let rows: Vec<_> = flagged
        .iter()
        .map(|f| (f.kind, f.path.as_deref(), f.files, f.bytes))
        .collect();
    assert_eq!(
        rows,
        vec![
            (FlagKind::BuildOutput, Some("dist"), 2, 30),
            (FlagKind::BuildOutput, Some("target"), 2, 300),
            (FlagKind::BuildOutput, Some("web/Node_Modules"), 1, 7),
        ]
    );
}

#[test]
fn a_secret_inside_a_build_folder_is_listed_on_its_own_and_a_large_file_there_is_not() {
    let entries = vec![
        file("dist/.env", 5),
        file("dist/big.bin", LARGE_FILE_BYTES + 1),
        file("node_modules/pkg/.git-credentials", 1),
    ];
    let (flagged, _) = flag(&entries);
    let rows: Vec<_> = flagged
        .iter()
        .map(|f| (f.kind, f.path.as_deref(), f.files))
        .collect();
    assert_eq!(
        rows,
        vec![
            (FlagKind::Secret, Some("dist/.env"), 1),
            (
                FlagKind::Secret,
                Some("node_modules/pkg/.git-credentials"),
                1
            ),
            (FlagKind::BuildOutput, Some("dist"), 2),
            (FlagKind::BuildOutput, Some("node_modules"), 1),
        ]
    );
}

#[test]
fn the_large_commit_line_survives_the_cap() {
    let mut entries: Vec<FileEntry> = (0..FLAGGED_LIMIT + 5)
        .map(|n| file(&format!("k{n:05}.pem"), 1))
        .collect();
    entries.push(file("huge.bin", LARGE_COMMIT_BYTES));
    let (flagged, omitted) = flag(&entries);
    assert_eq!(flagged.len(), FLAGGED_LIMIT);
    assert_eq!(flagged.last().expect("a flag").kind, FlagKind::LargeCommit);
    // 1005 secrets and the large file, in 999 places: the last place is the large-commit line.
    assert_eq!(omitted, 7);
    assert_eq!(
        flagged
            .iter()
            .filter(|f| f.kind == FlagKind::Secret)
            .count(),
        FLAGGED_LIMIT - 1
    );
}

#[test]
fn a_large_file_is_over_fifty_mebibytes_exactly() {
    assert!(flagged(&[("a.bin", LARGE_FILE_BYTES)]).is_empty());
    assert_eq!(
        flagged(&[("a.bin", LARGE_FILE_BYTES + 1)]),
        vec![(FlagKind::LargeFile, Some("a.bin".to_owned()))]
    );
}

#[test]
fn a_large_commit_is_over_a_gibibyte_exactly() {
    let at = vec![
        file("a", LARGE_COMMIT_BYTES / 2),
        file("b", LARGE_COMMIT_BYTES / 2),
    ];
    // Two files of half a GiB are large files, not a large commit, at the boundary.
    assert!(flag(&at).0.iter().all(|f| f.kind != FlagKind::LargeCommit));
    let over = vec![
        file("a", LARGE_COMMIT_BYTES / 2),
        file("b", LARGE_COMMIT_BYTES / 2 + 1),
    ];
    let (flagged, _) = flag(&over);
    let last = flagged.last().expect("a flag");
    assert_eq!(last.kind, FlagKind::LargeCommit);
    assert_eq!(last.path, None);
    assert_eq!(last.files, 2);
    assert_eq!(last.bytes, LARGE_COMMIT_BYTES + 1);
}

#[test]
fn flags_come_in_order_and_are_capped() {
    let mut entries = vec![
        file("z.pem", 1),
        file("a.pem", 1),
        file("dist/x", 1),
        file("big.bin", LARGE_FILE_BYTES + 1),
    ];
    let (flagged, _) = flag(&entries);
    let kinds: Vec<FlagKind> = flagged.iter().map(|f| f.kind).collect();
    assert_eq!(
        kinds,
        vec![
            FlagKind::Secret,
            FlagKind::Secret,
            FlagKind::BuildOutput,
            FlagKind::LargeFile
        ]
    );
    assert_eq!(flagged[0].path.as_deref(), Some("a.pem"));
    entries = (0..FLAGGED_LIMIT + 5)
        .map(|n| file(&format!("k{n:05}.pem"), 1))
        .collect();
    let (flagged, omitted) = flag(&entries);
    assert_eq!(flagged.len(), FLAGGED_LIMIT);
    assert_eq!(omitted, 5);
}

// ---- entries ----

fn sample() -> Entries {
    let mut link = file("link", 9);
    link.mode = MODE_SYMLINK;
    let mut sub = file("vendor/lib", 0);
    sub.mode = MODE_GITLINK;
    Entries::new(vec![
        file("src/b.rs", 20),
        file("README.md", 5),
        file("src/a/deep.rs", 7),
        file("src-extra/x", 1),
        file("src/a.rs", 3),
        link,
        sub,
        file(".gitignore", 2),
    ])
}

#[test]
fn counts_and_sizes_roll_up() {
    let entries = sample();
    assert_eq!(entries.count(), 8);
    assert_eq!(entries.total_bytes(), 47);
    let src = entries
        .level("")
        .expect("top")
        .into_iter()
        .find(|e| e.name == "src")
        .expect("src");
    assert_eq!((src.kind, src.files, src.bytes), (EntryKind::Folder, 3, 30));
}

#[test]
fn a_level_lists_folders_first_then_the_rest_by_byte_order() {
    let top: Vec<(String, EntryKind)> = sample()
        .level("")
        .expect("top")
        .into_iter()
        .map(|e| (e.name, e.kind))
        .collect();
    assert_eq!(
        top,
        vec![
            ("src".to_owned(), EntryKind::Folder),
            ("src-extra".to_owned(), EntryKind::Folder),
            ("vendor".to_owned(), EntryKind::Folder),
            (".gitignore".to_owned(), EntryKind::File),
            ("README.md".to_owned(), EntryKind::File),
            ("link".to_owned(), EntryKind::Symlink),
        ]
    );
    let src: Vec<String> = sample()
        .level("src")
        .expect("src")
        .into_iter()
        .map(|e| e.path)
        .collect();
    assert_eq!(src, vec!["src/a", "src/a.rs", "src/b.rs"]);
}

#[test]
fn gitlinks_and_links_are_single_entries() {
    let entries = sample();
    let vendor = entries.level("vendor").expect("vendor");
    assert_eq!(vendor.len(), 1);
    assert_eq!((vendor[0].kind, vendor[0].bytes), (EntryKind::Submodule, 0));
    let link = entries
        .level("")
        .expect("top")
        .into_iter()
        .find(|e| e.name == "link")
        .expect("link");
    assert_eq!((link.kind, link.bytes), (EntryKind::Symlink, 9));
}

#[test]
fn recursive_lists_every_file_under_a_folder_and_a_missing_folder_is_none() {
    let entries = sample();
    let paths: Vec<String> = entries
        .recursive("src")
        .expect("src")
        .into_iter()
        .map(|e| e.path)
        .collect();
    assert_eq!(paths, vec!["src/a.rs", "src/a/deep.rs", "src/b.rs"]);
    assert_eq!(entries.recursive("").expect("top").len(), 8);
    assert!(entries.level("nope").is_none());
    assert!(entries.level("README.md").is_none());
    assert!(entries.recursive("src/a/deep.rs").is_none());
    assert!(Entries::default().level("").expect("empty top").is_empty());
}

// ---- identity ----

#[test]
fn every_identity_check_fails_on_its_own() {
    let err = |name: &str, email: &str| check(name, email).expect_err("must fail");
    assert_eq!(
        err("  ", "a@b.c"),
        vec![FieldError {
            field: Field::Name,
            problem: Problem::Empty
        }]
    );
    assert_eq!(
        err("Ana", ""),
        vec![FieldError {
            field: Field::Email,
            problem: Problem::Empty
        }]
    );
    for bad in ["A\nna", "A\rna", "A\tna", "A\u{7f}na", "A\u{0}na"] {
        assert_eq!(
            err(bad, "a@b.c")[0].problem,
            Problem::ControlCharacter,
            "{bad:?}"
        );
    }
    assert_eq!(err("A<na", "a@b.c")[0].problem, Problem::AngleBracket);
    assert_eq!(err("Ana", "a@b>.c")[0].problem, Problem::AngleBracket);
    assert_eq!(err("Ana", "a @b.c")[0].problem, Problem::Whitespace);
    assert_eq!(err("", "")[0].field, Field::Name);
    assert_eq!(err("", "").len(), 2);
}

#[test]
fn valid_values_are_trimmed_and_a_name_may_hold_spaces() {
    assert_eq!(
        check("  Ana  Maria ", " ana@example.com\n").expect("valid"),
        ("Ana  Maria".to_owned(), "ana@example.com".to_owned())
    );
}

#[test]
fn defaults_prefer_the_environment_then_author_then_user_then_email() {
    let all = Sources {
        env_name: Some("EnvName".into()),
        author_name: Some("AuthorName".into()),
        user_name: Some("UserName".into()),
        env_email: Some("env@x".into()),
        author_email: Some("author@x".into()),
        user_email: Some("user@x".into()),
        email_variable: Some("var@x".into()),
    };
    assert_eq!(
        defaults(all.clone()),
        IdentityDefaults {
            name: Some("EnvName".into()),
            email: Some("env@x".into())
        }
    );
    let no_env = Sources {
        env_name: None,
        env_email: None,
        ..all.clone()
    };
    assert_eq!(defaults(no_env).name.as_deref(), Some("AuthorName"));
    let user_only = Sources {
        env_name: None,
        author_name: Some("  ".into()),
        env_email: None,
        author_email: None,
        ..all.clone()
    };
    let got = defaults(user_only);
    assert_eq!(got.name.as_deref(), Some("UserName"));
    assert_eq!(got.email.as_deref(), Some("user@x"));
    let last = Sources {
        email_variable: Some("var@x".into()),
        ..Sources::default()
    };
    assert_eq!(defaults(last).email.as_deref(), Some("var@x"));
    assert_eq!(defaults(Sources::default()), IdentityDefaults::default());
}
