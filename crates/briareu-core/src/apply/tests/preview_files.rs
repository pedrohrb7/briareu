//! The file versions a preview keeps (spec 16.2): what the diffs of the apply dialog compare.

use super::{LABEL, Scene, applied, run};
use crate::apply::preview_files::{PreviewItem, PreviewResolution};
use crate::apply::{CommitOutcome, ConflictKind, ConflictResolution, Prepared};
use crate::diff::{MAX_VERSION_BYTES, Version};
use crate::git::ConflictStyle;
use crate::store::rows::ApplyMode;

fn item<'a>(prepared: &'a Prepared, path: &str) -> &'a PreviewItem {
    prepared
        .files
        .items
        .iter()
        .find(|i| i.path == path)
        .unwrap_or_else(|| panic!("no item for {path}"))
}

fn text(bytes: &[u8]) -> Version {
    Version::File {
        exec: false,
        bytes: bytes.to_vec(),
        binary_attribute: false,
    }
}

fn file_bytes(version: &Version) -> Vec<u8> {
    match version {
        Version::File { bytes, .. } => bytes.clone(),
        other => panic!("not a file: {other:?}"),
    }
}

#[tokio::test]
async fn after_equals_the_bytes_written_for_every_written_path() {
    let s = Scene::new(&[
        ("plain.txt", "a\n"),
        ("merged.txt", "a\nb\nc\nd\ne\nf\ng\n"),
        ("gone.txt", "bye\n"),
    ]);
    let tip = s.agent("agent", "main", |r| {
        r.write("plain.txt", b"agent\n");
        r.write("merged.txt", b"A\nb\nc\nd\ne\nf\ng\n");
        r.write("added.txt", b"new\n");
        r.git(&["rm", "-q", "gone.txt"]);
    });
    s.repo.write("merged.txt", b"a\nb\nc\nd\ne\nf\nG\n");
    let (engine, target) = (s.engine(), s.target(&tip));
    let prepared = engine.prepare(&target).await.unwrap();
    let (outcome, _) = run(&s, &engine, &target, ApplyMode::Clean).await;
    applied(outcome);
    for path in ["plain.txt", "merged.txt", "added.txt", "gone.txt"] {
        let PreviewResolution::Write { after, combined } = &item(&prepared, path).resolution else {
            panic!("{path} is not a write");
        };
        if path == "gone.txt" {
            assert_eq!(*after, Version::Absent);
            assert!(!s.exists(path));
        } else {
            assert_eq!(
                file_bytes(after),
                std::fs::read(s.path().join(path)).unwrap()
            );
        }
        assert_eq!(*combined, path == "merged.txt");
    }
    let plain = item(&prepared, "plain.txt");
    assert_eq!(plain.base, text(b"a\n"));
    assert_eq!(plain.user, text(b"a\n"));
    assert_eq!(plain.agent, text(b"agent\n"));
    assert_eq!(item(&prepared, "added.txt").base, Version::Absent);
    assert_eq!(prepared.files.marker_label, LABEL);
    assert!(prepared.files.bytes() > 0);
}

#[tokio::test]
async fn markers_equal_the_bytes_written_in_every_conflict_style() {
    for (config, style) in [
        (None, ConflictStyle::Merge),
        (Some("diff3"), ConflictStyle::Diff3),
        (Some("zdiff3"), ConflictStyle::Zdiff3),
    ] {
        let s = Scene::new(&[("a.txt", "a\nb\nc\n"), ("n.txt", "x\n")]);
        if let Some(value) = config {
            s.repo.git(&["config", "merge.conflictStyle", value]);
        }
        let tip = s.agent("agent", "main", |r| {
            r.write("a.txt", b"a\nagent\nc\n");
            r.write("both.txt", b"agent added\n");
        });
        s.repo.write("a.txt", b"a\nuser\nc\n");
        s.repo.write("both.txt", b"user added\n");
        let (engine, target) = (s.engine(), s.target(&tip));
        let prepared = engine.prepare(&target).await.unwrap();
        assert_eq!(prepared.files.style, style);
        let (outcome, _) = run(&s, &engine, &target, ApplyMode::ConflictMarkers).await;
        applied(outcome);
        for (path, kind) in [
            ("a.txt", ConflictKind::SameLines),
            ("both.txt", ConflictKind::BothAdded),
        ] {
            let PreviewResolution::Conflict {
                kind: got,
                markers: Some(markers),
                merge: Some(inputs),
            } = &item(&prepared, path).resolution
            else {
                panic!("{path} has no markers");
            };
            assert_eq!(*got, kind);
            assert_eq!(
                file_bytes(markers),
                std::fs::read(s.path().join(path)).unwrap(),
                "{path} under {style:?}"
            );
            assert_eq!(inputs.both_added, kind == ConflictKind::BothAdded);
            assert_eq!(text(&inputs.ours), item(&prepared, path).user);
        }
        let text = s.read("a.txt");
        assert!(text.contains(&format!(">>>>>>> {LABEL}")), "{text}");
        assert_eq!(text.contains("||||||| "), style != ConflictStyle::Merge);
    }
}

#[tokio::test]
async fn the_token_follows_the_conflict_style_and_the_label() {
    let s = Scene::new(&[("a.txt", "a\nb\nc\n")]);
    let tip = s.agent("agent", "main", |r| r.write("a.txt", b"a\nagent\nc\n"));
    s.repo.write("a.txt", b"a\nuser\nc\n");
    let (engine, target) = (s.engine(), s.target(&tip));
    let first = engine.prepare(&target).await.unwrap().preview.token;
    assert_eq!(engine.prepare(&target).await.unwrap().preview.token, first);
    let mut other = target.clone();
    other.marker_label = "Briareu 0123abcd other-task".to_owned();
    assert_ne!(engine.prepare(&other).await.unwrap().preview.token, first);
    s.repo.git(&["config", "merge.conflictStyle", "diff3"]);
    assert_ne!(engine.prepare(&target).await.unwrap().preview.token, first);
    // A stale token is rejected with the new versions.
    let slot = s.slot();
    let outcome = engine
        .commit(&target, &first, ApplyMode::Clean, &slot)
        .await
        .unwrap();
    let CommitOutcome::Changed(new) = outcome else {
        panic!("expected changed");
    };
    assert_eq!(new.files.style, ConflictStyle::Diff3);
    assert!(matches!(
        item(&new, "a.txt").resolution,
        PreviewResolution::Conflict {
            markers: Some(_),
            ..
        }
    ));
}

#[tokio::test]
async fn a_conflicts_outcome_carries_the_versions() {
    let s = Scene::new(&[("a.txt", "a\nb\nc\n")]);
    let tip = s.agent("agent", "main", |r| r.write("a.txt", b"a\nagent\nc\n"));
    s.repo.write("a.txt", b"a\nuser\nc\n");
    let (engine, target) = (s.engine(), s.target(&tip));
    let (outcome, _) = run(&s, &engine, &target, ApplyMode::Clean).await;
    let CommitOutcome::Conflicts(prepared) = outcome else {
        panic!("expected conflicts");
    };
    let it = item(&prepared, "a.txt");
    assert_eq!(it.user, text(b"a\nuser\nc\n"));
    assert_eq!(it.agent, text(b"a\nagent\nc\n"));
    assert_eq!(it.base, text(b"a\nb\nc\n"));
}

#[tokio::test]
async fn resolution_and_agent_version_per_conflict_kind() {
    let s = Scene::new(&[
        ("text.txt", "a\nb\nc\n"),
        ("del.txt", "a\n"),
        ("gone.txt", "g\n"),
    ]);
    let tip = s.agent("agent", "main", |r| {
        r.write("text.txt", b"a\nagent\nc\n");
        r.write("del.txt", b"agent\n");
        r.git(&["rm", "-q", "gone.txt"]);
    });
    s.repo.write("text.txt", b"a\nuser\nc\n");
    s.repo.write("gone.txt", b"user edit\n");
    s.remove("del.txt");
    let (engine, target) = (s.engine(), s.target(&tip));
    let prepared = engine.prepare(&target).await.unwrap();
    let by_path = |path: &str| {
        prepared
            .preview
            .conflicts
            .iter()
            .find(|c| c.path == path)
            .unwrap_or_else(|| panic!("no conflict for {path}"))
    };
    let text_conflict = by_path("text.txt");
    assert_eq!(text_conflict.resolution, ConflictResolution::Markers);
    assert_eq!(text_conflict.agent_version, None);
    let deleted = by_path("del.txt");
    assert_eq!(deleted.kind, ConflictKind::DeletedByYou);
    assert_eq!(deleted.resolution, ConflictResolution::KeepYours);
    assert_eq!(deleted.agent_version, Some(format!("{tip}:del.txt")));
    let agent_deleted = by_path("gone.txt");
    assert_eq!(agent_deleted.kind, ConflictKind::DeletedByAgent);
    assert_eq!(agent_deleted.resolution, ConflictResolution::KeepYours);
    assert_eq!(
        agent_deleted.agent_version, None,
        "the agent side is absent"
    );
    assert!(matches!(
        item(&prepared, "del.txt").resolution,
        PreviewResolution::Conflict {
            markers: None,
            merge: None,
            ..
        }
    ));
}

#[tokio::test]
async fn a_user_rename_keeps_the_file_at_the_new_name() {
    let s = Scene::new(&[("a.txt", "one\ntwo\nthree\nfour\n")]);
    let tip = s.agent("agent", "main", |r| {
        r.write("a.txt", b"one\ntwo\nthree\nFOUR\n");
    });
    s.repo.git(&["mv", "a.txt", "renamed.txt"]);
    let prepared = s.engine().prepare(&s.target(&tip)).await.unwrap();
    let rename = &prepared.files.user_renames["a.txt"];
    assert_eq!(rename.to, "renamed.txt");
    assert_eq!(rename.file, text(b"one\ntwo\nthree\nfour\n"));
    assert_eq!(item(&prepared, "a.txt").user, Version::Absent);
}

#[tokio::test]
async fn an_agent_rename_is_kept_for_the_labels() {
    let s = Scene::new(&[("a.txt", "one\ntwo\nthree\nfour\n")]);
    let tip = s.agent("agent", "main", |r| {
        r.git(&["mv", "a.txt", "moved.txt"]);
    });
    let prepared = s.engine().prepare(&s.target(&tip)).await.unwrap();
    assert_eq!(prepared.files.renames["a.txt"], "moved.txt");
}

#[tokio::test]
async fn a_version_over_the_limit_is_kept_as_too_large() {
    let s = Scene::new(&[("big.txt", "small\n")]);
    let big = vec![b'x'; usize::try_from(MAX_VERSION_BYTES).unwrap() + 1];
    let tip = s.agent("agent", "main", |r| r.write("big.txt", &big));
    let prepared = s.engine().prepare(&s.target(&tip)).await.unwrap();
    let it = item(&prepared, "big.txt");
    assert_eq!(
        it.agent,
        Version::TooLarge {
            size: MAX_VERSION_BYTES + 1,
            exec: false
        }
    );
    assert!(matches!(
        &it.resolution,
        PreviewResolution::Write {
            after: Version::TooLarge { .. },
            ..
        }
    ));
    assert!(
        prepared.files.bytes() < MAX_VERSION_BYTES,
        "no content kept"
    );
}

#[tokio::test]
async fn the_binary_attribute_is_kept_without_changing_a_decision() {
    let s = Scene::new(&[
        (".gitattributes", "*.dat merge=binary\n"),
        ("a.dat", "a\nb\n"),
    ]);
    let tip = s.agent("agent", "main", |r| r.write("a.dat", b"a\nagent\n"));
    let prepared = s.engine().prepare(&s.target(&tip)).await.unwrap();
    // Nobody else touched the path: it is written, as before, and the version carries the flag.
    assert!(prepared.preview.conflicts.is_empty());
    assert!(matches!(
        item(&prepared, "a.dat").agent,
        Version::File {
            binary_attribute: true,
            ..
        }
    ));
}
