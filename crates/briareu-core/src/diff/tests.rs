//! Unit tests of the diff module: pure, table-driven.

use super::*;

fn file(text: &str) -> Version {
    Version::file(false, text.as_bytes().to_vec(), false)
}

fn raw(bytes: &[u8]) -> Version {
    Version::file(false, bytes.to_vec(), false)
}

fn diff(old: &Version, new: &Version) -> CodeDiff {
    compute("a.txt", None, old, new, &Options::default())
}

fn numbered(n: usize) -> String {
    (1..=n).map(|i| format!("line {i}\n")).collect()
}

/// The text body's parts, panicking on any other body.
fn hunks_of(d: &CodeDiff) -> (&[CodeHunk], u32) {
    match &d.body {
        CodeDiffBody::Text {
            hunks,
            folded_after,
            ..
        } => (hunks, *folded_after),
        other => panic!("not a text body: {other:?}"),
    }
}

#[test]
fn body_rows_in_order() {
    let gitlink = Version::Gitlink {
        oid: "a".repeat(40),
    };
    let link = Version::Symlink { target: "x".into() };
    let big = Version::TooLarge {
        size: MAX_VERSION_BYTES + 1,
        exec: false,
    };
    let bin = raw(b"a\0b");
    let text = file("a\n");

    assert!(matches!(
        diff(&gitlink, &link).body,
        CodeDiffBody::Submodule {
            old_commit: Some(_),
            new_commit: None
        }
    ));
    assert!(matches!(
        diff(&Version::Absent, &link).body,
        CodeDiffBody::Symlink {
            old_target: None,
            new_target: Some(_)
        }
    ));
    assert!(matches!(
        diff(&big, &bin).body,
        CodeDiffBody::TooLarge {
            reason: TooLargeReason::VersionSize,
            ..
        }
    ));
    assert_eq!(diff(&text, &bin).body, CodeDiffBody::Binary);
    assert_eq!(diff(&bin, &Version::Absent).body, CodeDiffBody::Binary);
    let attr = Version::file(false, b"a\n".to_vec(), true);
    assert_eq!(diff(&text, &attr).body, CodeDiffBody::Binary);
    assert_eq!(diff(&text, &text).body, CodeDiffBody::NoTextChange);
    assert!(matches!(
        diff(&text, &file("b\n")).body,
        CodeDiffBody::Text { .. }
    ));
}

#[test]
fn a_file_over_the_limit_is_too_large() {
    let v = Version::file(true, vec![b'a'; MAX_VERSION_BYTES as usize + 1], false);
    assert_eq!(
        v,
        Version::TooLarge {
            size: MAX_VERSION_BYTES + 1,
            exec: true
        }
    );
    let exact = Version::file(false, vec![b'a'; MAX_VERSION_BYTES as usize], false);
    assert!(matches!(exact, Version::File { .. }));
    let d = diff(&Version::Absent, &v);
    assert_eq!(d.new.unwrap().size, MAX_VERSION_BYTES + 1);
}

#[test]
fn line_endings_only() {
    let cases = [
        ("a\nb\n", "a\r\nb\r\n", LineEnding::Lf, LineEnding::Crlf),
        ("a\r\nb\r\n", "a\nb\n", LineEnding::Crlf, LineEnding::Lf),
        ("a\r\nb\n", "a\nb\n", LineEnding::Mixed, LineEnding::Lf),
    ];
    for (old, new, from, to) in cases {
        assert_eq!(
            diff(&file(old), &file(new)).body,
            CodeDiffBody::LineEndings { from, to },
            "{old:?} -> {new:?}"
        );
    }
    // A change besides the endings is a text diff.
    let d = diff(&file("a\nb\n"), &file("a\r\nc\r\n"));
    assert!(matches!(d.body, CodeDiffBody::Text { .. }));
}

#[test]
fn context_and_hunk_merging() {
    // Two changes with a gap of 6 unchanged lines merge; a gap of 7 does not.
    for (gap, hunk_count) in [(6usize, 1usize), (7, 2)] {
        let total = 20 + gap;
        let old = numbered(total);
        let mut new_lines: Vec<String> = (1..=total).map(|i| format!("line {i}\n")).collect();
        new_lines[9] = "changed a\n".into();
        new_lines[9 + gap + 1] = "changed b\n".into();
        let d = diff(&file(&old), &file(&new_lines.concat()));
        let (hunks, folded_after) = hunks_of(&d);
        assert_eq!(hunks.len(), hunk_count, "gap {gap}");
        // Changes at lines 10 and 10 + gap + 1: 9 lines before the first, 3 of them kept.
        assert_eq!(hunks[0].folded_before, 6, "gap {gap}");
        assert_eq!(hunks[0].old_start, 7);
        if hunk_count == 2 {
            assert_eq!(hunks[1].folded_before, 1);
        }
        let shown: u32 = hunks.iter().map(|h| h.old_lines).sum();
        let folded: u32 = hunks.iter().map(|h| h.folded_before).sum::<u32>() + folded_after;
        assert_eq!(shown + folded, total as u32);
        assert_eq!(d.added, Some(2));
        assert_eq!(d.removed, Some(2));
    }
}

#[test]
fn folded_after_and_numbers() {
    let old = numbered(30);
    let new = old.replacen("line 2\n", "two\n", 1);
    let d = diff(&file(&old), &file(&new));
    let (hunks, folded_after) = hunks_of(&d);
    assert_eq!(hunks.len(), 1);
    let h = &hunks[0];
    assert_eq!(
        (h.old_start, h.old_lines, h.new_start, h.new_lines),
        (1, 5, 1, 5)
    );
    assert_eq!(h.folded_before, 0);
    assert_eq!(folded_after, 25);
    let removed = h
        .lines
        .iter()
        .find(|l| l.kind == CodeLineKind::Removed)
        .unwrap();
    assert_eq!((removed.old_number, removed.new_number), (Some(2), None));
    let added = h
        .lines
        .iter()
        .find(|l| l.kind == CodeLineKind::Added)
        .unwrap();
    assert_eq!((added.old_number, added.new_number), (None, Some(2)));
}

#[test]
fn whole_file_within_and_over_the_limit() {
    let within = numbered(100);
    let changed = within.replacen("line 50\n", "x\n", 1);
    let opts = Options {
        whole_file: true,
        ..Options::default()
    };
    let d = compute("a", None, &file(&within), &file(&changed), &opts);
    let CodeDiffBody::Text {
        hunks,
        whole_file,
        whole_file_available,
        folded_after,
        ..
    } = &d.body
    else {
        panic!("text expected")
    };
    assert!(*whole_file && *whole_file_available);
    assert_eq!(
        (hunks.len(), hunks[0].lines.len(), *folded_after),
        (1, 101, 0)
    );
    assert_eq!(hunks[0].folded_before, 0);

    let big = numbered(WHOLE_FILE_MAX_LINES + 1);
    let big_changed = big.replacen("line 5\n", "x\n", 1);
    let d = compute("a", None, &file(&big), &file(&big_changed), &opts);
    let CodeDiffBody::Text {
        whole_file,
        whole_file_available,
        hunks,
        ..
    } = &d.body
    else {
        panic!("text expected")
    };
    assert!(!*whole_file && !*whole_file_available);
    assert_eq!(hunks.len(), 1);
    assert!(hunks[0].lines.len() < 20);
}

#[test]
fn too_many_changed_lines() {
    let n = MAX_CHANGED_LINES as usize / 2 + 1;
    let new = numbered(n);
    let old: String = (1..=n).map(|i| format!("old {i}\n")).collect();
    let d = diff(&file(&old), &file(&new));
    assert!(matches!(
        d.body,
        CodeDiffBody::TooLarge {
            reason: TooLargeReason::ChangedLines,
            ..
        }
    ));
    assert!(d.added.unwrap() + d.removed.unwrap() > MAX_CHANGED_LINES);
    // Exactly the limit still shows.
    let n = MAX_CHANGED_LINES as usize / 2;
    let a: String = (1..=n).map(|i| format!("old {i}\n")).collect();
    let b: String = (1..=n).map(|i| format!("new {i}\n")).collect();
    assert!(matches!(
        diff(&file(&a), &file(&b)).body,
        CodeDiffBody::Text { .. }
    ));
}

#[test]
fn a_long_line_is_cut_on_a_character_boundary() {
    let long = "é".repeat(MAX_LINE_CHARS + 1);
    let d = diff(&Version::Absent, &file(&format!("{long}\nshort\n")));
    let CodeDiffBody::Text {
        hunks, lines_cut, ..
    } = &d.body
    else {
        panic!("text expected")
    };
    assert_eq!(*lines_cut, 1);
    let first = &hunks[0].lines[0];
    assert!(first.cut);
    assert_eq!(first.text.chars().count(), MAX_LINE_CHARS);
    assert!(!hunks[0].lines[1].cut);
    // Exactly the limit is not cut.
    let exact = "é".repeat(MAX_LINE_CHARS);
    let d = diff(&Version::Absent, &file(&format!("{exact}\n")));
    assert!(!hunks_of(&d).0[0].lines[0].cut);
}

#[test]
fn invalid_utf8_is_replaced_and_counted() {
    let d = diff(&Version::Absent, &raw(b"ok\nba\xFFd\xC3\n"));
    let CodeDiffBody::Text {
        hunks,
        replaced_characters,
        ..
    } = &d.body
    else {
        panic!("text expected")
    };
    assert_eq!(*replaced_characters, 2);
    assert_eq!(hunks[0].lines[1].text, "ba\u{FFFD}d\u{FFFD}");
}

#[test]
fn eol_only_lines() {
    let d = diff(&file("a\nb\nc\n"), &file("a\r\nb\nc\n"));
    // Only the endings differ for the whole file, so the line-ending body applies.
    assert!(matches!(d.body, CodeDiffBody::LineEndings { .. }));
    let d = diff(&file("a\nb\nc\nd\n"), &file("a\r\nB\nc\nd\n"));
    let (hunks, _) = hunks_of(&d);
    let lines = &hunks[0].lines;
    let by_text = |kind, text: &str| {
        lines
            .iter()
            .find(|l| l.kind == kind && l.text == text)
            .unwrap()
    };
    assert!(by_text(CodeLineKind::Removed, "a").eol_only);
    assert!(by_text(CodeLineKind::Added, "a").eol_only);
    assert!(!by_text(CodeLineKind::Removed, "b").eol_only);
    assert!(!by_text(CodeLineKind::Added, "B").eol_only);
}

#[test]
fn no_final_newline() {
    let d = diff(&file("a\nb"), &file("a\nb\nc"));
    let CodeDiffBody::Text {
        old_no_final_newline,
        new_no_final_newline,
        ..
    } = d.body
    else {
        panic!("text expected")
    };
    assert!(old_no_final_newline && new_no_final_newline);
    let d = diff(&file("a\n"), &file("a\nb\n"));
    let CodeDiffBody::Text {
        old_no_final_newline,
        new_no_final_newline,
        ..
    } = d.body
    else {
        panic!("text expected")
    };
    assert!(!old_no_final_newline && !new_no_final_newline);
    // The same last line gaining its newline is a change of that line.
    let d = diff(&file("a\nb"), &file("a\nb\n"));
    let (hunks, _) = hunks_of(&d);
    assert_eq!((d.added, d.removed), (Some(1), Some(1)));
    assert_eq!(hunks[0].lines.iter().filter(|l| l.eol_only).count(), 2);
}

#[test]
fn added_and_deleted_files() {
    let d = diff(&Version::Absent, &file("a\nb\n"));
    assert_eq!(d.change, CodeChange::Added);
    assert_eq!((d.added, d.removed), (Some(2), Some(0)));
    assert!(d.old.is_none());
    assert_eq!(d.new.as_ref().unwrap().size, 4);
    let (hunks, _) = hunks_of(&d);
    assert_eq!((hunks[0].old_start, hunks[0].old_lines), (0, 0));
    assert_eq!((hunks[0].new_start, hunks[0].new_lines), (1, 2));

    let d = diff(&file("a\nb\n"), &Version::Absent);
    assert_eq!(d.change, CodeChange::Deleted);
    assert_eq!((d.added, d.removed), (Some(0), Some(2)));

    // An empty file added has nothing to show.
    let d = diff(&Version::Absent, &file(""));
    assert_eq!(d.change, CodeChange::Added);
    assert!(hunks_of(&d).0.is_empty());
}

#[test]
fn mode_changes() {
    let old = Version::file(false, b"a\n".to_vec(), false);
    let exec_same = Version::file(true, b"a\n".to_vec(), false);
    let exec_changed = Version::file(true, b"b\n".to_vec(), false);
    let d = diff(&old, &exec_same);
    assert_eq!(d.mode, Some(ModeChange { executable: true }));
    assert_eq!(d.body, CodeDiffBody::NoTextChange);
    assert_eq!(d.change, CodeChange::Modified);
    let d = diff(&old, &exec_changed);
    assert_eq!(d.mode, Some(ModeChange { executable: true }));
    assert!(matches!(d.body, CodeDiffBody::Text { .. }));
    assert_eq!(diff(&old, &old).mode, None);
    assert_eq!(diff(&old, &old).change, CodeChange::Unchanged);
    assert_eq!(diff(&Version::Absent, &exec_same).mode, None);
}

#[test]
fn renames() {
    let a = file("same\n");
    let d = compute("new.txt", Some("old.txt"), &a, &a, &Options::default());
    assert_eq!(d.change, CodeChange::Renamed);
    assert_eq!(d.old_path.as_deref(), Some("old.txt"));
    assert_eq!(d.body, CodeDiffBody::NoTextChange);
    let d = compute(
        "new.txt",
        Some("old.txt"),
        &a,
        &file("other\n"),
        &Options::default(),
    );
    assert_eq!(d.change, CodeChange::Renamed);
    assert_eq!((d.added, d.removed), (Some(1), Some(1)));
}

#[test]
fn existing_marker_lines_are_never_marked() {
    let old = "a\n<<<<<<< ours\nx\n=======\ny\n>>>>>>> theirs\nz\n";
    let new = format!("{old}more\n");
    // Flags of the new side's lines: the existing marker lines are flagged, the added one is not.
    let mut flags = vec![false; 8];
    flags[1] = true;
    flags[3] = true;
    flags[5] = true;
    let opts = Options {
        marker_flags: Some(flags),
        ..Options::default()
    };
    let d = compute("a", None, &file(old), &file(&new), &opts);
    let (hunks, _) = hunks_of(&d);
    assert!(hunks[0].lines.iter().all(|l| !l.marker));
}

#[test]
fn marker_flags_follow_added_lines_of_the_new_side() {
    let new = "keep\n<<<<<<< ours\nx\n=======\ny\n>>>>>>> theirs\n";
    let wide = format!(
        "keep\n{} ours\nx\n{}\ny\n{} theirs\n",
        "<".repeat(31),
        "=".repeat(31),
        ">".repeat(31)
    );
    let flags = markers::flags(new.as_bytes(), wide.as_bytes()).unwrap();
    assert_eq!(flags, [false, true, false, true, false, true]);
    let opts = Options {
        marker_flags: Some(flags),
        ..Options::default()
    };
    let d = compute("a", None, &Version::Absent, &file(new), &opts);
    let marks: Vec<bool> = hunks_of(&d).0[0].lines.iter().map(|l| l.marker).collect();
    assert_eq!(marks, [false, true, false, true, false, true]);
}

#[test]
fn marker_flags_on_diff3_and_with_a_user_line_like_a_marker() {
    let standard = "<<<<<<< ours\n=======\nmine\n||||||| base\nb\n=======\ntheirs\n>>>>>>> t\n";
    let wide = format!(
        "{} ours\n=======\nmine\n{} base\nb\n{}\ntheirs\n{} t\n",
        "<".repeat(31),
        "|".repeat(31),
        "=".repeat(31),
        ">".repeat(31)
    );
    // Line 2 is a user line equal to a separator: identical in both runs, so not a marker.
    let flags = markers::flags(standard.as_bytes(), wide.as_bytes()).unwrap();
    assert_eq!(flags, [true, false, false, true, false, true, false, true]);
}

#[test]
fn marker_flags_with_mismatched_line_counts_are_none() {
    assert_eq!(markers::flags(b"a\nb\n", b"a\n"), None);
    assert_eq!(markers::flags(b"", b""), Some(vec![]));
}

/// Rebuilds one side's text from the lines of a whole-file hunk.
fn rebuild(d: &CodeDiff, side: CodeLineKind) -> String {
    let CodeDiffBody::Text {
        hunks,
        old_no_final_newline,
        new_no_final_newline,
        ..
    } = &d.body
    else {
        panic!("text expected")
    };
    let no_final = if side == CodeLineKind::Added {
        *new_no_final_newline
    } else {
        *old_no_final_newline
    };
    let lines: Vec<&str> = hunks
        .iter()
        .flat_map(|h| &h.lines)
        .filter(|l| l.kind == CodeLineKind::Context || l.kind == side)
        .map(|l| l.text.as_str())
        .collect();
    let mut out = lines.join("\n");
    if !lines.is_empty() && !no_final {
        out.push('\n');
    }
    out
}

fn make(len: u64, next: &mut impl FnMut(u64) -> u64) -> String {
    let mut text: String = (0..len).map(|_| format!("l{}\n", next(6))).collect();
    if next(4) == 0 && !text.is_empty() {
        text.pop();
    }
    text
}

#[test]
fn whole_file_hunks_rebuild_both_sides() {
    // A small deterministic generator, not a dependency.
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let opts = Options {
        whole_file: true,
        ..Options::default()
    };
    for _ in 0..200 {
        let la = next(30);
        let a = make(la, &mut next);
        let lb = next(30);
        let b = make(lb, &mut next);
        if a == b {
            continue;
        }
        let d = compute("a", None, &file(&a), &file(&b), &opts);
        if !matches!(d.body, CodeDiffBody::Text { .. }) {
            continue;
        }
        assert_eq!(
            rebuild(&d, CodeLineKind::Removed),
            a,
            "old of {a:?} -> {b:?}"
        );
        assert_eq!(rebuild(&d, CodeLineKind::Added), b, "new of {a:?} -> {b:?}");
        assert!(hunks_of(&d).0.len() <= 1);
    }
}

#[test]
fn unavailable_carries_the_sentence() {
    let d = CodeDiff::unavailable(
        "a",
        None,
        CodeChange::Modified,
        DiffUnavailableReason::CommitMissing,
    );
    let CodeDiffBody::Unavailable { reason, message } = d.body else {
        panic!("unavailable expected")
    };
    assert_eq!(reason, DiffUnavailableReason::CommitMissing);
    assert!(message.starts_with("Changes unavailable: the repository no longer has"));
}

#[test]
fn wire_shape() {
    let d = diff(&Version::Absent, &file("a\n"));
    let json = serde_json::to_value(&d).unwrap();
    assert_eq!(json["body"]["kind"], "text");
    assert_eq!(json["change"], "added");
    let back: CodeDiff = serde_json::from_value(json).unwrap();
    assert_eq!(back, d);
    let f = FolderRef::Worker {
        worker_id: WorkerId::new(),
    };
    let back: FolderRef = serde_json::from_str(&serde_json::to_string(&f).unwrap()).unwrap();
    assert_eq!(back, f);
}
