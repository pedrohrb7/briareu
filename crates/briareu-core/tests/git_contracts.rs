//! Pins the git behaviours the apply engine relies on (spec "apply-to-my-folder", design 2),
//! on real temporary repositories. The installed git version is printed by every test run
//! (`cargo test -- --nocapture` or on failure) through `git_version()`.

mod support;

use std::path::Path;

use support::repo::{TempRepo, git_output, temp_repo};

const NUL: char = '\0';

fn git_version() -> String {
    let out = git_output(Path::new("."), &["--version"], None);
    let version = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    println!("{version}");
    version
}

fn stdout(out: &std::process::Output) -> String {
    String::from_utf8(out.stdout.clone()).expect("UTF-8 output")
}

fn stderr(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// Splits `git ... -z` output into its NUL-terminated fields.
fn fields(raw: &str) -> Vec<&str> {
    raw.split(NUL).filter(|f| !f.is_empty()).collect()
}

// Fact 1.
#[test]
fn diff_raw_against_a_commit_reports_the_working_tree_staged_changes_and_index_deletions() {
    git_version();
    let repo = temp_repo();
    repo.write("edited.txt", b"one\n");
    repo.write("staged.txt", b"one\n");
    repo.write("script.sh", b"echo\n");
    repo.write("dropped.txt", b"one\n");
    repo.write("untouched.txt", b"one\n");
    let base = repo.commit_all("base");

    repo.write("edited.txt", b"two\n"); // unstaged edit
    repo.write("staged.txt", b"two\n");
    repo.git(&["add", "staged.txt"]); // staged edit
    // Mode-only change: the working tree decides, so the bit must change on disk (an index-only
    // `update-index --chmod` is invisible to a diff against the working tree).
    repo.git(&["update-index", "--chmod=+x", "script.sh"]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            repo.path().join("script.sh"),
            std::fs::Permissions::from_mode(0o755),
        )
        .expect("chmod");
    }
    repo.git(&["rm", "--cached", "--quiet", "dropped.txt"]); // out of the index, still on disk
    assert!(repo.path().join("dropped.txt").exists());

    let out = git_output(
        repo.path(),
        &[
            "diff",
            "--raw",
            "-z",
            "--no-renames",
            "--no-abbrev",
            &base,
            "--",
        ],
        None,
    );
    assert!(out.status.success(), "{}", stderr(&out));
    let raw = stdout(&out);
    let parts = fields(&raw);
    // Records alternate: ":<old mode> <new mode> <old oid> <new oid> <status>" then the path.
    let mut records = std::collections::BTreeMap::new();
    for pair in parts.chunks(2) {
        records.insert(pair[1].to_owned(), pair[0].to_owned());
    }
    assert_eq!(
        records.keys().map(String::as_str).collect::<Vec<_>>(),
        ["dropped.txt", "edited.txt", "script.sh", "staged.txt"]
    );
    assert!(!records.contains_key("untouched.txt"));

    let head_oid = |path: &str| {
        repo.git(&["rev-parse", &format!("{base}:{path}")])
            .trim()
            .to_owned()
    };
    let meta = |path: &str| -> Vec<String> {
        records[path]
            .trim_start_matches(':')
            .split(' ')
            .map(str::to_owned)
            .collect()
    };

    // Unstaged edit: both modes, the old blob id is the commit's, the new side is the working
    // tree (not hashed, so the all-zero id).
    let edited = meta("edited.txt");
    assert_eq!(&edited[..2], ["100644", "100644"]);
    assert_eq!(edited[2], head_oid("edited.txt"));
    assert!(edited[3].chars().all(|c| c == '0'), "{edited:?}");
    assert_eq!(edited[4], "M");

    // Staged edit: same, and the diff is against the commit, so staging does not hide it.
    let staged = meta("staged.txt");
    assert_eq!(staged[2], head_oid("staged.txt"));
    assert_eq!(staged[4], "M");

    // Mode-only change on disk keeps the content id and changes the mode.
    let script = meta("script.sh");
    assert_eq!(&script[..2], ["100644", "100755"]);
    assert_eq!(script[4], "M");

    // Deleted from the index but present on disk: reported as deleted against the commit, and
    // `ls-files --others` lists it, which is how the engine sees it in both lists.
    let dropped = meta("dropped.txt");
    assert_eq!(dropped[4], "D");
    assert_eq!(dropped[2], head_oid("dropped.txt"));
    let others = git_output(
        repo.path(),
        &["ls-files", "--others", "--exclude-standard", "-z"],
        None,
    );
    assert!(fields(&stdout(&others)).contains(&"dropped.txt"));
}

// Fact 2. `git cat-file --filters` appeared in git 2.11 (2016); the check below confirms the
// installed git has it.
#[test]
fn cat_file_batch_filters_applies_eol_conversion_from_gitattributes() {
    let version = git_version();
    let repo = temp_repo();
    repo.write(".gitattributes", b"*.txt text eol=crlf\n");
    repo.write("note.txt", b"line one\nline two\n");
    repo.write("raw.bin", b"line one\nline two\n");
    repo.commit_all("attributes");
    let txt_oid = repo.git(&["rev-parse", "HEAD:note.txt"]).trim().to_owned();
    let raw_oid = repo.git(&["rev-parse", "HEAD:raw.bin"]).trim().to_owned();
    // The blob keeps LF.
    assert_eq!(
        git_output(repo.path(), &["cat-file", "blob", &txt_oid], None).stdout,
        b"line one\nline two\n"
    );

    let input = format!("{txt_oid} note.txt\n{raw_oid} raw.bin\n");
    let out = git_output(
        repo.path(),
        &["cat-file", "--batch", "--filters"],
        Some(input.as_bytes()),
    );
    assert!(out.status.success(), "{version}: {}", stderr(&out));
    let expected_txt: &[u8] = b"line one\r\nline two\r\n";
    let expected_raw: &[u8] = b"line one\nline two\n";
    // FINDING (git 2.55.0): with `--batch --filters` the header size is the size of the stored
    // blob (18), not of the converted content (20, CRLF). A reader that trusts the header to
    // delimit the content desyncs on the first converted file. The converted bytes are followed
    // by the usual newline.
    let stored_len = b"line one\nline two\n".len();
    assert_ne!(stored_len, expected_txt.len());
    let mut expected = Vec::new();
    expected.extend(format!("{txt_oid} blob {stored_len}\n").as_bytes());
    expected.extend(expected_txt);
    expected.push(b'\n');
    expected.extend(format!("{raw_oid} blob {stored_len}\n").as_bytes());
    expected.extend(expected_raw);
    expected.push(b'\n');
    assert_eq!(out.stdout, expected);

    // The single-object form has no framing: it prints the converted content to EOF, so it is
    // the reliable way to read one file in working-tree form.
    let single = git_output(
        repo.path(),
        &["cat-file", "--filters", "--path=note.txt", &txt_oid],
        None,
    );
    assert!(single.status.success(), "{}", stderr(&single));
    assert_eq!(single.stdout, expected_txt);
}

fn merge_file(
    dir: &Path,
    extra: &[&str],
    ours: &[u8],
    base: &[u8],
    theirs: &[u8],
) -> std::process::Output {
    std::fs::write(dir.join("ours"), ours).expect("ours");
    std::fs::write(dir.join("base"), base).expect("base");
    std::fs::write(dir.join("theirs"), theirs).expect("theirs");
    let mut args = vec!["merge-file", "-p", "-L", "a", "-L", "b", "-L", "c"];
    args.extend_from_slice(extra);
    args.extend_from_slice(&["ours", "base", "theirs"]);
    git_output(dir, &args, None)
}

// Fact 3.
#[test]
fn merge_file_exit_codes_markers_and_conflict_styles() {
    git_version();
    let dir = tempfile::tempdir().expect("temporary directory");
    let d = dir.path();
    let base = b"a\nb\nc\nd\ne\nf\ng\n";

    // Clean: changes in different places, exit 0, merged text on stdout.
    let clean = merge_file(
        d,
        &[],
        b"A\nb\nc\nd\ne\nf\ng\n",
        base,
        b"a\nb\nc\nd\ne\nf\nG\n",
    );
    assert_eq!(clean.status.code(), Some(0), "{}", stderr(&clean));
    assert_eq!(stdout(&clean), "A\nb\nc\nd\ne\nf\nG\n");

    // Two conflicts: the exit status is their number, markers use the three labels.
    let two = merge_file(
        d,
        &[],
        b"X\nb\nc\nd\ne\nf\nY\n",
        base,
        b"P\nb\nc\nd\ne\nf\nQ\n",
    );
    assert_eq!(two.status.code(), Some(2));
    let text = stdout(&two);
    assert!(
        text.contains("<<<<<<< a\nX\n=======\nP\n>>>>>>> c\n"),
        "{text}"
    );
    assert!(
        !text.contains("||||||| b"),
        "default style has no base section"
    );

    let one = merge_file(
        d,
        &[],
        b"X\nb\nc\nd\ne\nf\ng\n",
        base,
        b"P\nb\nc\nd\ne\nf\ng\n",
    );
    assert_eq!(one.status.code(), Some(1));

    // diff3 adds the base section under the base label.
    let diff3 = merge_file(
        d,
        &["--diff3"],
        b"X\nb\nc\nd\ne\nf\ng\n",
        base,
        b"P\nb\nc\nd\ne\nf\ng\n",
    );
    assert_eq!(diff3.status.code(), Some(1));
    assert!(
        stdout(&diff3).contains("<<<<<<< a\nX\n||||||| b\na\n=======\nP\n>>>>>>> c\n"),
        "{}",
        stdout(&diff3)
    );

    // zdiff3 (git 2.35+) is accepted and moves common lines out of the conflict.
    let zdiff3 = merge_file(
        d,
        &["--zdiff3"],
        b"a\nX\nc\nd\ne\nf\ng\n",
        b"a\nb\nc\nd\ne\nf\ng\n",
        b"a\nP\nc\nd\ne\nf\ng\n",
    );
    assert_eq!(zdiff3.status.code(), Some(1), "{}", stderr(&zdiff3));
    assert!(stdout(&zdiff3).contains("||||||| b\nb\n=======\n"));

    // Binary input: exit 255 (an error, not a conflict count), nothing merged on stdout.
    let binary = merge_file(d, &[], b"x\0one\n", b"x\0base\n", b"x\0two\n");
    assert_eq!(binary.status.code(), Some(255), "{}", stderr(&binary));
    assert!(binary.stdout.is_empty());
    assert!(stderr(&binary).to_lowercase().contains("binary"));
}

fn repo_with_worktree(branch: &str) -> (TempRepo, tempfile::TempDir) {
    let repo = temp_repo();
    repo.write("a.txt", b"one\n");
    repo.commit_all("second");
    let holder = tempfile::tempdir().expect("worktree holder");
    let wt = holder.path().join("wt");
    repo.git(&[
        "worktree",
        "add",
        "--quiet",
        "-b",
        branch,
        wt.to_str().expect("path"),
    ]);
    (repo, holder)
}

// Fact 4.
#[test]
fn branch_force_is_refused_for_a_branch_checked_out_in_a_worktree_but_update_ref_is_not() {
    git_version();
    let (repo, holder) = repo_with_worktree("feature");
    let wt = holder.path().join("wt");
    let before = repo.git(&["rev-parse", "feature"]).trim().to_owned();
    let target = repo.git(&["rev-parse", "HEAD~1"]).trim().to_owned();

    let forced = git_output(repo.path(), &["branch", "-f", "feature", &target], None);
    assert!(!forced.status.success(), "branch -f must be refused");
    assert!(
        stderr(&forced).contains("used by worktree"),
        "{}",
        stderr(&forced)
    );
    assert_eq!(repo.git(&["rev-parse", "feature"]).trim(), before);

    let moved = git_output(
        repo.path(),
        &["update-ref", "refs/heads/feature", &target, &before],
        None,
    );
    assert!(moved.status.success(), "{}", stderr(&moved));
    assert_eq!(repo.git(&["rev-parse", "feature"]).trim(), target);
    drop(wt);
}

// Fact 5.
#[test]
fn checkout_in_a_worktree_is_refused_for_a_branch_checked_out_in_the_users_folder() {
    git_version();
    let (repo, holder) = repo_with_worktree("feature");
    let wt = holder.path().join("wt");

    let out = git_output(&wt, &["checkout", "main"], None);
    assert!(!out.status.success(), "checkout of main must be refused");
    let err = stderr(&out);
    assert!(
        err.contains("already used by worktree") || err.contains("is already checked out"),
        "{err}"
    );
    assert_eq!(
        git_output(&wt, &["symbolic-ref", "--short", "HEAD"], None).stdout,
        b"feature\n"
    );
    assert_eq!(
        repo.git(&["symbolic-ref", "--short", "HEAD"]).trim(),
        "main"
    );
}

// Fact 6.
#[test]
fn check_ignore_no_index_and_ls_files_report_ignore_index_entries_and_skip_worktree() {
    git_version();
    let repo = temp_repo();
    repo.write(".gitignore", b"*.log\nbuild/\n");
    repo.write("tracked.txt", b"one\n");
    repo.write("sparse.txt", b"one\n");
    repo.commit_all("base");
    repo.write("exists.log", b"x\n");
    repo.write("build/out.o", b"x\n");

    // Existing and absent paths, plus a path that is not ignored. Input and output are NUL
    // separated; only ignored paths come back, in input order.
    let input = "exists.log\0missing.log\0build/out.o\0build/never/created.o\0tracked.txt\0";
    let out = git_output(
        repo.path(),
        &["check-ignore", "--no-index", "-z", "--stdin"],
        Some(input.as_bytes()),
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        fields(&stdout(&out)),
        [
            "exists.log",
            "missing.log",
            "build/out.o",
            "build/never/created.o"
        ]
    );

    // --no-index also reports a tracked path that an ignore rule matches.
    repo.write("kept.log", b"x\n");
    repo.git(&["add", "--force", "kept.log"]);
    let tracked = git_output(
        repo.path(),
        &["check-ignore", "--no-index", "-z", "--stdin"],
        Some(b"kept.log\0"),
    );
    assert_eq!(fields(&stdout(&tracked)), ["kept.log"]);
    let without = git_output(
        repo.path(),
        &["check-ignore", "-z", "--stdin"],
        Some(b"kept.log\0"),
    );
    assert_eq!(
        without.status.code(),
        Some(1),
        "tracked path is not ignored without --no-index"
    );

    // Nothing ignored: exit 1, empty output.
    let none = git_output(
        repo.path(),
        &["check-ignore", "--no-index", "-z", "--stdin"],
        Some(b"tracked.txt\0"),
    );
    assert_eq!(none.status.code(), Some(1));
    assert!(none.stdout.is_empty());

    // Index entries: "<mode> <oid> <stage>\t<path>" NUL terminated.
    let oid = repo.git(&["rev-parse", ":tracked.txt"]).trim().to_owned();
    let stage = git_output(
        repo.path(),
        &["ls-files", "-s", "-z", "--", "tracked.txt"],
        None,
    );
    assert_eq!(stdout(&stage), format!("100644 {oid} 0\ttracked.txt\0"));

    // Tags: "H" cached, "S" skip-worktree.
    repo.git(&["update-index", "--skip-worktree", "sparse.txt"]);
    let tags = git_output(
        repo.path(),
        &["ls-files", "-t", "-z", "--", "tracked.txt", "sparse.txt"],
        None,
    );
    assert_eq!(stdout(&tags), "S sparse.txt\0H tracked.txt\0");
}

// Fact 7.
#[test]
fn rev_parse_git_path_locates_operation_files_in_a_worktree_and_in_the_main_folder() {
    git_version();
    let (repo, holder) = repo_with_worktree("feature");
    let wt = holder.path().join("wt");
    let names = [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-merge",
        "rebase-apply",
    ];

    let git_path = |dir: &Path, name: &str| -> std::path::PathBuf {
        let out = git_output(dir, &["rev-parse", "--git-path", name], None);
        assert!(out.status.success(), "{}", stderr(&out));
        let printed = stdout(&out).trim().to_owned();
        let path = std::path::PathBuf::from(&printed);
        // Relative output is relative to the directory git ran in.
        let joined = if path.is_absolute() {
            path
        } else {
            dir.join(path)
        };
        // The path need not exist; compare through the canonical parent.
        let parent = joined
            .parent()
            .expect("parent")
            .canonicalize()
            .expect("parent exists");
        parent.join(joined.file_name().expect("file name"))
    };

    let main_git = repo.path().join(".git").canonicalize().expect(".git");
    let wt_git = {
        let out = git_output(&wt, &["rev-parse", "--git-dir"], None);
        let p = std::path::PathBuf::from(stdout(&out).trim());
        let p = if p.is_absolute() { p } else { wt.join(p) };
        p.canonicalize().expect("worktree git dir")
    };
    assert_ne!(main_git, wt_git);
    assert!(wt_git.starts_with(main_git.join("worktrees")));

    for name in names {
        assert_eq!(
            git_path(repo.path(), name),
            main_git.join(name),
            "{name} main"
        );
        // The operation state is per worktree: it lives under .git/worktrees/<name>/.
        assert_eq!(git_path(&wt, name), wt_git.join(name), "{name} worktree");
    }

    // The path is computed, not probed: a real merge state shows up exactly there.
    std::fs::write(main_git.join("MERGE_HEAD"), "0000\n").expect("MERGE_HEAD");
    assert!(git_path(repo.path(), "MERGE_HEAD").exists());
    assert!(!git_path(&wt, "MERGE_HEAD").exists());
}
