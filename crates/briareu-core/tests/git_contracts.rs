//! Pins the git behaviours the apply engine relies on (spec "apply-to-my-folder", design 2),
//! on real temporary repositories. The installed git version is printed by every test run
//! (`cargo test -- --nocapture` or on failure) through `git_version()`.

mod support;

use std::path::Path;

use support::repo::{TempRepo, git_env, git_output, temp_repo, tree_snapshot, unborn_repo};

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

// ---------------------------------------------------------------------------------------
// Facts of the first commit (Design 17, addendum 2026-11-15, task 35).
// ---------------------------------------------------------------------------------------

/// Runs git in `dir` with the isolated environment and returns stdout; panics on failure.
fn g(dir: &Path, args: &[&str], envs: &[(&str, &str)]) -> String {
    let out = git_env(dir, args, envs, None);
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        stderr(&out)
    );
    stdout(&out)
}

/// A folder with a regular file and a nested repository (one commit) in `sub/`.
fn folder_with_nested_repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("folder");
    std::fs::write(dir.path().join("a.txt"), "a\n").expect("file");
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).expect("sub");
    g(&sub, &["init", "--quiet", "--initial-branch=main"], &[]);
    std::fs::write(sub.join("b.txt"), "b\n").expect("file");
    g(&sub, &["add", "b.txt"], &[]);
    g(
        &sub,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@localhost",
            "commit",
            "--quiet",
            "-m",
            "nested",
        ],
        &[],
    );
    dir
}

/// A throwaway repository for a plain folder and the `--git-dir` / `--work-tree` arguments.
fn scratch_args(scratch: &Path, work: &Path) -> [String; 2] {
    [
        format!("--git-dir={}", scratch.join(".git").display()),
        format!("--work-tree={}", work.display()),
    ]
}

fn commit_envs(index: &str) -> [(&str, &str); 5] {
    [
        ("GIT_INDEX_FILE", index),
        ("GIT_AUTHOR_NAME", "Ada Author"),
        ("GIT_AUTHOR_EMAIL", "ada@example.test"),
        ("GIT_COMMITTER_NAME", "Carl Committer"),
        ("GIT_COMMITTER_EMAIL", "carl@example.test"),
    ]
}

// Fact 16.
#[test]
fn ls_files_others_lists_a_nested_repository_as_a_directory_and_add_all_makes_it_a_gitlink() {
    git_version();
    let folder = folder_with_nested_repo();
    let f = folder.path();
    let scratch = tempfile::tempdir().expect("scratch");
    g(scratch.path(), &["init", "--quiet", "."], &[]);
    let [git_dir, work] = scratch_args(scratch.path(), f);

    let others = g(
        f,
        &[
            &git_dir,
            &work,
            "ls-files",
            "--others",
            "--exclude-standard",
        ],
        &[],
    );
    assert_eq!(
        others.lines().collect::<Vec<_>>(),
        vec!["a.txt", "sub/"],
        "a nested repository is listed as `dir/`"
    );

    let added = git_env(f, &[&git_dir, &work, "add", "--all"], &[], None);
    assert!(added.status.success(), "{}", stderr(&added));
    assert!(
        stderr(&added).contains("embedded git repository"),
        "the warning is expected: {}",
        stderr(&added)
    );
    let staged = g(f, &[&git_dir, &work, "ls-files", "-s"], &[]);
    assert!(
        staged
            .lines()
            .any(|l| l.starts_with("160000 ") && l.ends_with("\tsub")),
        "the nested repository is a gitlink: {staged}"
    );
    assert!(
        staged
            .lines()
            .any(|l| l.starts_with("100644 ") && l.ends_with("\ta.txt"))
    );
}

// Fact 17 (a plain folder: a throwaway repository with --git-dir and --work-tree).
#[test]
fn add_all_with_a_scratch_git_dir_writes_nothing_in_the_plain_folder() {
    git_version();
    let folder = folder_with_nested_repo();
    let f = folder.path();
    std::fs::write(f.join("c.txt"), "c\n").expect("file");
    let scratch = tempfile::tempdir().expect("scratch");
    g(scratch.path(), &["init", "--quiet", "."], &[]);
    let [git_dir, work] = scratch_args(scratch.path(), f);

    let before = tree_snapshot(f);
    g(f, &[&git_dir, &work, "add", "--all"], &[]);
    let staged = g(f, &[&git_dir, &work, "ls-files", "-s"], &[]);
    let after = tree_snapshot(f);
    assert_eq!(before, after, "nothing in the folder changed (size, mtime)");
    assert!(
        !f.join(".git").exists(),
        "no .git was created in the folder"
    );
    assert!(staged.contains("a.txt") && staged.contains("c.txt"));
    assert!(scratch.path().join(".git/index").exists());
}

// Fact 17 (a repository with no commits: private index and object directory).
#[test]
fn add_all_with_a_private_index_and_object_dir_writes_nothing_in_an_unborn_folder() {
    git_version();
    let repo = unborn_repo();
    let f = repo.path();
    std::fs::write(f.join("a.txt"), "a\n").expect("file");
    std::fs::create_dir(f.join("d")).expect("dir");
    std::fs::write(f.join("d/b.txt"), "b\n").expect("file");
    let attempt = tempfile::tempdir().expect("attempt");
    let index = attempt.path().join("index");
    let objects = attempt.path().join("objects");
    std::fs::create_dir(&objects).expect("objects");
    let alternates = f.join(".git/objects");
    let envs = [
        ("GIT_INDEX_FILE", index.to_str().expect("path")),
        ("GIT_OBJECT_DIRECTORY", objects.to_str().expect("path")),
        (
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            alternates.to_str().expect("path"),
        ),
    ];

    let before = tree_snapshot(f);
    g(f, &["add", "--all"], &envs);
    let staged = g(f, &["ls-files", "-s", "-z"], &envs);
    let after = tree_snapshot(f);
    assert_eq!(before, after, "nothing in the folder or its .git changed");
    assert!(!f.join(".git/index").exists(), "F's own index not created");
    assert_eq!(fields(&staged).len(), 2);
    assert!(index.exists(), "the private index holds the entries");
    let in_private = std::fs::read_dir(&objects).expect("objects").count();
    assert!(
        in_private > 0,
        "new objects landed in the private directory"
    );
}

// Fact 18.
#[test]
fn a_scratch_repository_head_follows_init_default_branch() {
    git_version();
    let cfg_dir = tempfile::tempdir().expect("cfg");
    let cfg = cfg_dir.path().join("gitconfig");
    std::fs::write(&cfg, "[init]\n\tdefaultBranch = trunk\n").expect("config");
    let cfg = cfg.to_str().expect("path");
    let scratch = tempfile::tempdir().expect("scratch");
    g(
        scratch.path(),
        &["init", "--quiet", "."],
        &[("GIT_CONFIG_GLOBAL", cfg)],
    );
    let branch = g(scratch.path(), &["symbolic-ref", "--short", "HEAD"], &[]);
    assert_eq!(branch.trim(), "trunk");
}

// Fact 19.
#[test]
fn core_excludes_file_and_info_exclude_apply_in_both_setups() {
    git_version();
    let cfg_dir = tempfile::tempdir().expect("cfg");
    let global_ignore = cfg_dir.path().join("global-ignore");
    std::fs::write(&global_ignore, "*.globalignored\n").expect("ignore");
    let cfg = cfg_dir.path().join("gitconfig");
    std::fs::write(
        &cfg,
        format!("[core]\n\texcludesFile = {}\n", global_ignore.display()),
    )
    .expect("config");
    let cfg = cfg.to_str().expect("path");
    let envs = [("GIT_CONFIG_GLOBAL", cfg)];

    let files = |f: &Path| {
        std::fs::write(f.join("keep.txt"), "k\n").expect("file");
        std::fs::write(f.join("x.globalignored"), "x\n").expect("file");
        std::fs::write(f.join("y.infoignored"), "y\n").expect("file");
    };

    // A plain folder with a scratch repository.
    let plain = tempfile::tempdir().expect("plain");
    files(plain.path());
    let scratch = tempfile::tempdir().expect("scratch");
    g(scratch.path(), &["init", "--quiet", "."], &envs);
    std::fs::write(scratch.path().join(".git/info/exclude"), "*.infoignored\n").expect("exclude");
    let [git_dir, work] = scratch_args(scratch.path(), plain.path());
    g(plain.path(), &[&git_dir, &work, "add", "--all"], &envs);
    let staged = g(plain.path(), &[&git_dir, &work, "ls-files"], &envs);
    assert_eq!(staged.lines().collect::<Vec<_>>(), vec!["keep.txt"]);

    // A repository with no commits and a private index.
    let repo = unborn_repo();
    files(repo.path());
    std::fs::write(repo.path().join(".git/info/exclude"), "*.infoignored\n").expect("exclude");
    let attempt = tempfile::tempdir().expect("attempt");
    let index = attempt.path().join("index");
    let envs2 = [
        ("GIT_CONFIG_GLOBAL", cfg),
        ("GIT_INDEX_FILE", index.to_str().expect("path")),
    ];
    g(repo.path(), &["add", "--all"], &envs2);
    let staged = g(repo.path(), &["ls-files"], &envs2);
    assert_eq!(staged.lines().collect::<Vec<_>>(), vec!["keep.txt"]);
}

// Fact 20.
#[test]
fn ls_files_stage_piped_into_update_index_index_info_reproduces_the_staged_entries() {
    git_version();
    let repo = unborn_repo();
    let f = repo.path();
    std::fs::write(f.join("a.txt"), "a\n").expect("file");
    std::fs::write(f.join("run.sh"), "#!/bin/sh\n").expect("file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(f.join("run.sh"), std::fs::Permissions::from_mode(0o755))
            .expect("chmod");
    }
    g(f, &["add", "a.txt", "run.sh"], &[]);
    let original = git_output(f, &["ls-files", "-s", "-z"], None);
    assert!(original.status.success());

    let attempt = tempfile::tempdir().expect("attempt");
    let index = attempt.path().join("index");
    let envs = [("GIT_INDEX_FILE", index.to_str().expect("path"))];
    let fed = git_env(
        f,
        &["update-index", "-z", "--index-info"],
        &envs,
        Some(&original.stdout),
    );
    assert!(fed.status.success(), "{}", stderr(&fed));
    let copy = git_env(f, &["ls-files", "-s", "-z"], &envs, None);
    assert_eq!(stdout(&copy), stdout(&original));
}

// Fact 21.
#[test]
fn update_index_force_remove_drops_a_gitlink() {
    git_version();
    let folder = folder_with_nested_repo();
    let f = folder.path();
    let scratch = tempfile::tempdir().expect("scratch");
    g(scratch.path(), &["init", "--quiet", "."], &[]);
    let [git_dir, work] = scratch_args(scratch.path(), f);
    g(f, &[&git_dir, &work, "add", "--all"], &[]);
    let before = g(f, &[&git_dir, &work, "ls-files", "-s", "-z"], &[]);
    assert!(before.contains("160000"));

    let out = git_env(
        f,
        &[
            &git_dir,
            &work,
            "update-index",
            "-z",
            "--force-remove",
            "--stdin",
        ],
        &[],
        Some(b"sub\0"),
    );
    assert!(out.status.success(), "{}", stderr(&out));
    let after = g(f, &[&git_dir, &work, "ls-files", "-s", "-z"], &[]);
    assert!(!after.contains("160000"));
    assert!(after.contains("a.txt"), "the other entries stay");
    assert!(f.join("sub/.git").exists(), "the nested repository stays");
}

// Fact 22.
#[cfg(unix)]
#[test]
fn a_symbolic_link_is_staged_as_a_link_and_its_target_is_never_read() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    git_version();
    let repo = unborn_repo();
    let f = repo.path();
    let target = f.join("secret.txt");
    std::fs::write(&target, "do not read\n").expect("secret");
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    symlink("secret.txt", f.join("link")).expect("symlink");
    let outside = tempfile::tempdir().expect("outside");
    symlink(outside.path(), f.join("dir-link")).expect("symlink to a folder");

    let attempt = tempfile::tempdir().expect("attempt");
    let index = attempt.path().join("index");
    let envs = [("GIT_INDEX_FILE", index.to_str().expect("path"))];
    // Only the links are staged: the unreadable target is not needed.
    g(f, &["add", "--", "link", "dir-link"], &envs);
    let staged = g(f, &["ls-files", "-s"], &envs);
    let link_line = staged
        .lines()
        .find(|l| l.ends_with("\tlink"))
        .expect("link");
    assert!(link_line.starts_with("120000 "), "{link_line}");
    assert!(
        staged
            .lines()
            .any(|l| l.starts_with("120000 ") && l.ends_with("\tdir-link")),
        "a link to a folder is a link too: {staged}"
    );
    let oid = link_line.split_whitespace().nth(1).expect("oid");
    assert_eq!(g(f, &["cat-file", "blob", oid], &envs), "secret.txt");
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).expect("restore");
}

// Facts 23 and 25.
#[test]
fn commit_with_a_private_index_leaves_the_index_absent_and_takes_the_identity_from_the_environment()
{
    git_version();
    let repo = unborn_repo();
    let f = repo.path();
    std::fs::write(f.join("a.txt"), "a\n").expect("file");
    let attempt = tempfile::tempdir().expect("attempt");
    let index = attempt.path().join("index");
    let envs = commit_envs(index.to_str().expect("path"));
    g(f, &["add", "--all"], &envs);
    assert!(!f.join(".git/index").exists());

    g(f, &["commit", "-q", "-m", "Initial commit"], &envs);
    assert!(!f.join(".git/index").exists(), ".git/index stays absent");
    let line = g(f, &["log", "-1", "--format=%an <%ae>|%cn <%ce>|%P"], &[]);
    assert_eq!(
        line.trim(),
        "Ada Author <ada@example.test>|Carl Committer <carl@example.test>|",
        "author and committer come from the environment, no parent"
    );
    let config = std::fs::read_to_string(f.join(".git/config")).expect("config");
    assert!(!config.contains("Ada") && !config.contains("[user]"));
}

// Fact 23 (an existing index stays unchanged).
#[test]
fn commit_with_a_private_index_leaves_an_existing_repository_index_unchanged() {
    git_version();
    let repo = unborn_repo();
    let f = repo.path();
    std::fs::write(f.join("staged.txt"), "s\n").expect("file");
    std::fs::write(f.join("other.txt"), "o\n").expect("file");
    g(f, &["add", "staged.txt"], &[]);
    let before = std::fs::read(f.join(".git/index")).expect("index");

    let attempt = tempfile::tempdir().expect("attempt");
    let index = attempt.path().join("index");
    let envs = commit_envs(index.to_str().expect("path"));
    g(f, &["add", "other.txt"], &envs);
    g(f, &["commit", "-q", "-m", "Initial commit"], &envs);
    let after = std::fs::read(f.join(".git/index")).expect("index");
    assert_eq!(before, after, ".git/index is byte-identical");
}

// Fact 24.
#[cfg(unix)]
#[test]
fn hooks_see_git_index_file_and_a_pre_commit_git_add_changes_the_commit_tree() {
    use std::os::unix::fs::PermissionsExt;
    git_version();
    let repo = unborn_repo();
    let f = repo.path();
    std::fs::write(f.join("a.txt"), "a\n").expect("file");
    std::fs::write(f.join("late.txt"), "late\n").expect("file");
    let attempt = tempfile::tempdir().expect("attempt");
    let index_path = attempt.path().join("index");
    let index = index_path.to_str().expect("path");
    let seen = attempt.path().join("seen");
    let hook = f.join(".git/hooks/pre-commit");
    std::fs::create_dir_all(hook.parent().expect("dir")).expect("hooks");
    std::fs::write(
        &hook,
        format!(
            "#!/bin/sh\necho \"$GIT_INDEX_FILE\" > '{}'\ngit add late.txt\n",
            seen.display()
        ),
    )
    .expect("hook");
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).expect("chmod");

    let envs = commit_envs(index);
    g(f, &["add", "a.txt"], &envs);
    let tree_before = g(f, &["write-tree"], &envs).trim().to_owned();
    g(f, &["commit", "-q", "-m", "Initial commit"], &envs);

    let hook_saw = std::fs::read_to_string(&seen).expect("hook ran");
    assert_eq!(hook_saw.trim(), index, "the hook sees GIT_INDEX_FILE");
    let tree_after = g(f, &["rev-parse", "HEAD^{tree}"], &[]).trim().to_owned();
    assert_ne!(
        tree_before, tree_after,
        "the hook's git add changed the tree"
    );
    let files = g(f, &["ls-tree", "-r", "--name-only", "HEAD"], &[]);
    assert_eq!(files.lines().collect::<Vec<_>>(), vec!["a.txt", "late.txt"]);
    assert!(
        !f.join(".git/index").exists(),
        "the folder's index stays absent"
    );
}

// Fact 26.
#[test]
fn commit_allow_empty_works_on_an_unborn_branch() {
    git_version();
    let repo = unborn_repo();
    let f = repo.path();
    let attempt = tempfile::tempdir().expect("attempt");
    let index = attempt.path().join("index");
    let envs = commit_envs(index.to_str().expect("path"));
    let plain = git_env(f, &["commit", "-q", "-m", "x"], &envs, None);
    assert!(
        !plain.status.success(),
        "no entries and no --allow-empty fails"
    );
    g(
        f,
        &["commit", "-q", "--allow-empty", "-m", "Initial commit"],
        &envs,
    );
    let tree = g(f, &["rev-parse", "HEAD^{tree}"], &[]);
    assert_eq!(tree.trim(), "4b825dc642cb6eb9a060e54bf8d69288fbee4904");
    assert_eq!(g(f, &["rev-list", "--count", "HEAD"], &[]).trim(), "1");
}

// Fact 27.
#[test]
fn update_ref_delete_with_the_old_value_returns_to_no_commits_and_another_value_is_refused() {
    git_version();
    let repo = unborn_repo();
    let f = repo.path();
    let attempt = tempfile::tempdir().expect("attempt");
    let index = attempt.path().join("index");
    let envs = commit_envs(index.to_str().expect("path"));
    g(
        f,
        &["commit", "-q", "--allow-empty", "-m", "Initial commit"],
        &envs,
    );
    let commit = g(f, &["rev-parse", "HEAD"], &[]).trim().to_owned();
    let wrong = "1".repeat(40);

    let refused = git_env(
        f,
        &["update-ref", "-d", "refs/heads/main", &wrong],
        &[],
        None,
    );
    assert!(
        !refused.status.success(),
        "another old value changes nothing"
    );
    assert_eq!(g(f, &["rev-parse", "HEAD"], &[]).trim(), commit);

    g(f, &["update-ref", "-d", "refs/heads/main", &commit], &[]);
    let head = git_env(f, &["rev-parse", "--verify", "-q", "HEAD"], &[], None);
    assert!(!head.status.success(), "HEAD is unborn again");
    assert_eq!(
        g(f, &["symbolic-ref", "--short", "HEAD"], &[]).trim(),
        "main"
    );
    assert!(g(f, &["for-each-ref"], &[]).is_empty(), "no refs are left");
}

// Fact 28.
#[test]
fn read_tree_plus_refresh_gives_a_clean_status_after_a_private_index_commit() {
    git_version();
    let repo = unborn_repo();
    let f = repo.path();
    std::fs::write(f.join("a.txt"), "a\n").expect("file");
    std::fs::create_dir(f.join("d")).expect("dir");
    std::fs::write(f.join("d/b.txt"), "b\n").expect("file");
    let attempt = tempfile::tempdir().expect("attempt");
    let index = attempt.path().join("index");
    let envs = commit_envs(index.to_str().expect("path"));
    g(f, &["add", "--all"], &envs);
    g(f, &["commit", "-q", "-m", "Initial commit"], &envs);
    let commit = g(f, &["rev-parse", "HEAD"], &[]).trim().to_owned();

    assert!(!g(f, &["status", "--porcelain"], &[]).is_empty());
    g(f, &["read-tree", &commit], &[]);
    g(f, &["update-index", "-q", "--refresh"], &[]);
    assert_eq!(g(f, &["status", "--porcelain"], &[]), "", "status is clean");
}

// Fact 29.
#[test]
fn show_toplevel_from_a_subfolder_of_an_unborn_repository_names_the_parent() {
    git_version();
    let repo = unborn_repo();
    let sub = repo.path().join("one/two");
    std::fs::create_dir_all(&sub).expect("subfolder");
    let top = g(&sub, &["rev-parse", "--show-toplevel"], &[]);
    let expected = std::fs::canonicalize(repo.path()).expect("canonical");
    assert_eq!(
        std::fs::canonicalize(top.trim()).expect("canonical top"),
        expected
    );
}

// Fact 30 (agent configuration, what Mine leaves out): `git ls-files --others -z -- <glob
// pathspecs>` lists the untracked and the ignored files that match, at any depth for `**/`
// (the root included), and nothing tracked; without `--others` it lists the tracked matches.
#[test]
fn ls_files_others_with_glob_pathspecs_lists_untracked_and_ignored_matches_and_nothing_tracked() {
    git_version();
    let repo = temp_repo();
    repo.write(".gitignore", b"CLAUDE.local.md\n");
    repo.write("CLAUDE.md", b"tracked root\n");
    repo.write("kept/CLAUDE.md", b"tracked deep\n");
    repo.write(".claude/skills/tracked/SKILL.md", b"tracked skill\n");
    repo.commit_all("tracked instructions");

    repo.write("CLAUDE.local.md", b"ignored\n");
    repo.write("sub/deeper/CLAUDE.md", b"untracked deep\n");
    repo.write(".claude/CLAUDE.md", b"untracked claude folder\n");
    repo.write(".claude/rules/style.md", b"rule\n");
    repo.write(".claude/skills/mine/SKILL.md", b"untracked skill\n");
    repo.write(".claude/settings.local.json", b"{}\n");
    repo.write("notes/README.md", b"not an instruction file\n");

    let specs = [
        ":(glob)**/CLAUDE.md",
        ":(glob)**/CLAUDE.local.md",
        ":(glob).claude/CLAUDE.md",
        ":(glob).claude/rules/**",
        ":(glob).claude/skills/**",
    ];
    let mut args = vec!["ls-files", "--others", "-z", "--"];
    args.extend(specs);
    let out = git_output(repo.path(), &args, None);
    assert!(out.status.success(), "{}", stderr(&out));
    let mut others: Vec<String> = fields(&stdout(&out))
        .into_iter()
        .map(str::to_owned)
        .collect();
    others.sort();
    assert_eq!(
        others,
        [
            ".claude/CLAUDE.md",
            ".claude/rules/style.md",
            ".claude/skills/mine/SKILL.md",
            "CLAUDE.local.md",
            "sub/deeper/CLAUDE.md",
        ],
        "untracked and ignored matches only; settings.local.json matches no pathspec"
    );

    let mut args = vec!["ls-files", "-z", "--"];
    args.extend(&specs[..1]);
    args.push(":(glob).claude/skills/**");
    let out = git_output(repo.path(), &args, None);
    assert!(out.status.success(), "{}", stderr(&out));
    let mut tracked: Vec<String> = fields(&stdout(&out))
        .into_iter()
        .map(str::to_owned)
        .collect();
    tracked.sort();
    assert_eq!(
        tracked,
        [
            ".claude/skills/tracked/SKILL.md",
            "CLAUDE.md",
            "kept/CLAUDE.md"
        ],
        "`**/` also matches the root"
    );
}
