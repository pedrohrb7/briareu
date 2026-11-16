//! The words of `briareu first-commit` and of the first commit in `run`, `lead` and `show`
//! (spec 17.9, rules 58, 59, 76 to 79). Every function returns plain lines; paths, names and
//! git's output go through `terminal_safe` before they are printed (`print_lines` and the error
//! report do it, and the names are escaped here as well, because a file name can hold a line
//! break that `terminal_safe` leaves alone).

use briareu_core::api::{
    EntryKind, FirstCommitAction, FirstCommitBlocker, FirstCommitBrief, FirstCommitEntry,
    FirstCommitFailure, FirstCommitOffer, FirstCommitPreview, FirstCommitStage, FlagKind,
    FlaggedEntry, ProtectedFolder,
};

use crate::format::{self, terminal_safe};

/// What the field says of a folder inside a repository with no commits (rule 59).
fn inside_repository(root: &str) -> String {
    format!(
        "This folder is inside the git repository at {}, which has no commits yet. Choose that folder to make its first commit.",
        name(root)
    )
}

/// What the field says of the folders Briareu never commits in (rule 59).
const PROTECTED: &str =
    "Briareu does not make a repository of this folder. Choose your project's folder.";

/// A path or a name on one line: line breaks and tabs escaped, then `terminal_safe`.
fn name(text: &str) -> String {
    terminal_safe(&text.replace('\n', "\\n").replace('\t', "\\t")).into_owned()
}

/// The first seven characters of a commit id.
pub fn short_commit(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

fn files(count: u32) -> String {
    if count == 1 {
        "1 file".to_owned()
    } else {
        format!("{} files", format::number(u64::from(count)))
    }
}

/// The folder as an argument of the command: quoted when the shell would split it.
fn argument(folder: &str) -> String {
    let plain = !folder.is_empty()
        && folder
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '+' | ':' | '@'));
    if plain {
        folder.to_owned()
    } else {
        format!("'{}'", folder.replace('\'', "'\\''"))
    }
}

/// The lines a `run`, `lead` or other refusal adds for the offer of a `repo_not_git` or
/// `repo_no_commits` error (rule 79): the command that makes the first commit, or the reason it
/// is not offered (rule 59).
pub fn offer_lines(offer: &FirstCommitOffer) -> Vec<String> {
    match offer {
        FirstCommitOffer::Offered { folder, .. } => vec![format!(
            "Make its first commit with: briareu first-commit {}",
            argument(folder)
        )],
        FirstCommitOffer::InsideRepository { root } => vec![inside_repository(root)],
        FirstCommitOffer::ProtectedFolder { .. } => vec![PROTECTED.to_owned()],
    }
}

/// The sentence of a refused first commit (`first_commit_blocked`).
pub fn blocker_sentence(blocker: &FirstCommitBlocker) -> String {
    match blocker {
        FirstCommitBlocker::HasCommits => {
            "This folder already has a commit: Briareu only makes the first one.".to_owned()
        }
        FirstCommitBlocker::InsideRepository { root } => inside_repository(root),
        FirstCommitBlocker::ProtectedFolder { reason } => match reason {
            ProtectedFolder::Home
            | ProtectedFolder::FilesystemRoot
            | ProtectedFolder::DriveRoot => PROTECTED.to_owned(),
        },
        FirstCommitBlocker::BareRepository => {
            "This is a bare repository: it has no folder of files to commit.".to_owned()
        }
    }
}

fn stage_reason(stage: FirstCommitStage) -> &'static str {
    match stage {
        FirstCommitStage::Read => "Briareu could not read the folder",
        FirstCommitStage::Init => "git init failed",
        FirstCommitStage::Stage => "Briareu could not stage the files",
        FirstCommitStage::Commit => {
            "git did not make the commit (a hook, signing or git itself refused it)"
        }
        FirstCommitStage::HookChangedFiles => {
            "a hook changed the staged files, so Briareu removed its commit"
        }
        FirstCommitStage::Verify => "Briareu could not check the commit it made",
    }
}

/// A failed first commit: the reason in plain words, then git's or the hook's output.
pub fn failure_lines(failure: &FirstCommitFailure) -> Vec<String> {
    let mut lines = vec![format!(
        "the first commit failed: {}. No commit was made.",
        stage_reason(failure.stage)
    )];
    if !failure.message.trim().is_empty() {
        lines.push(failure.message.trim_end().to_owned());
    }
    if failure.initialized {
        lines.push(
            "git init ran: the new .git stays and holds no history. The next attempt does not run it again."
                .to_owned(),
        );
    }
    if !failure.output.trim().is_empty() {
        lines.push("Output of git and the hooks:".to_owned());
        lines.extend(
            failure
                .output
                .trim_end()
                .lines()
                .map(|line| format!("  {line}")),
        );
    }
    lines
}

/// The author and committer line of the preview: what the commit will use.
fn identity_line(name_: Option<&str>, email: Option<&str>) -> String {
    match (name_, email) {
        (Some(name_), Some(email)) => format!(
            "Author and committer: {} <{}>   (used for this commit only)",
            name(name_),
            name(email)
        ),
        (None, None) => "Author and committer: not configured; add --name and --email".to_owned(),
        (None, Some(email)) => format!(
            "Author and committer: not configured, with email {}; add --name",
            name(email)
        ),
        (Some(name_), None) => format!(
            "Author and committer: {}, without an email; add --email",
            name(name_)
        ),
    }
}

fn flag_reason(kind: FlagKind) -> &'static str {
    match kind {
        FlagKind::Secret => "May hold a secret",
        FlagKind::BuildOutput => "Usually build or dependency output",
        FlagKind::LargeFile => "Large file",
        FlagKind::LargeCommit => "Very large commit",
    }
}

fn flagged_subject(flagged: &FlaggedEntry) -> String {
    let path = flagged.path.as_deref().map(name);
    match flagged.kind {
        FlagKind::Secret => path.unwrap_or_default(),
        FlagKind::BuildOutput => format!(
            "{}/ ({}, {})",
            path.unwrap_or_default().trim_end_matches('/'),
            files(flagged.files),
            format::size(flagged.bytes)
        ),
        FlagKind::LargeFile => format!(
            "{} ({})",
            path.unwrap_or_default(),
            format::size(flagged.bytes)
        ),
        FlagKind::LargeCommit => format!(
            "The whole commit ({}, {})",
            files(flagged.files),
            format::size(flagged.bytes)
        ),
    }
}

/// `src/       (96 files, 3.1 MB)`: the entry's label and its detail, aligned by the caller.
fn entry_parts(entry: &FirstCommitEntry, recursive: bool) -> (String, String) {
    let shown = if recursive { &entry.path } else { &entry.name };
    let label = match entry.kind {
        EntryKind::Folder => format!("{}/", name(shown).trim_end_matches('/')),
        _ => name(shown),
    };
    let detail = match entry.kind {
        EntryKind::Folder => format!("({}, {})", files(entry.files), format::size(entry.bytes)),
        EntryKind::File => format!("({})", format::size(entry.bytes)),
        EntryKind::Symlink => "(link)".to_owned(),
        EntryKind::Submodule => "(nested repository)".to_owned(),
    };
    (label, detail)
}

/// The preview (spec 17.9). `identity` is what the commit would use: the defaults of the preview
/// with `--name` and `--email` laid over them. `all` lists every file instead of the top level.
pub fn preview_lines(
    preview: &FirstCommitPreview,
    identity: (Option<&str>, Option<&str>),
    all: Option<&[FirstCommitEntry]>,
) -> Vec<String> {
    let mut lines = vec![
        format!("Folder: {}", name(&preview.folder)),
        match preview.action {
            FirstCommitAction::InitAndCommit => {
                "Briareu will run `git init` here and make the first commit.".to_owned()
            }
            FirstCommitAction::Commit => {
                "Briareu will make the first commit of this repository.".to_owned()
            }
        },
        format!("Branch: {}", name(&preview.branch)),
        format!("Message: {}", name(&preview.message)),
        identity_line(identity.0, identity.1),
    ];
    let mut summary = if preview.files == 0 {
        if preview.folder_empty {
            "This folder is empty: the first commit will hold no files.".to_owned()
        } else {
            "Every file in this folder is ignored: the first commit will hold no files.".to_owned()
        }
    } else {
        format!("{}, {}.", files(preview.files), format::size(preview.bytes))
    };
    if preview.files > 0 && !preview.top_gitignore {
        summary.push_str(" No .gitignore in this folder: every file goes into the commit.");
    }
    if preview.staged > 0 {
        summary.push_str(&format!(
            " {} you already staged {} included.",
            files(preview.staged),
            if preview.staged == 1 { "is" } else { "are" }
        ));
    }
    lines.push(summary);
    for nested in &preview.nested_repositories {
        lines.push(format!(
            "Has its own git repository, left out: {}",
            name(nested)
        ));
    }
    if !preview.flagged.is_empty() {
        lines.push("Check these first:".to_owned());
        let subjects: Vec<String> = preview.flagged.iter().map(flagged_subject).collect();
        let width = subjects
            .iter()
            .map(|s| s.chars().count())
            .max()
            .unwrap_or(0);
        for (flagged, subject) in preview.flagged.iter().zip(&subjects) {
            lines.push(format!(
                "  ! {subject:<width$}   {}",
                flag_reason(flagged.kind)
            ));
        }
        if preview.flagged_omitted > 0 {
            lines.push(format!(
                "  ... and {} more not shown",
                preview.flagged_omitted
            ));
        }
    }
    let (entries, recursive) = match all {
        Some(entries) => (entries, true),
        None => (preview.top.as_slice(), false),
    };
    if !entries.is_empty() {
        lines.push("Files:".to_owned());
        let parts: Vec<(String, String)> = entries
            .iter()
            .map(|entry| entry_parts(entry, recursive))
            .collect();
        let width = parts
            .iter()
            .map(|(label, _)| label.chars().count())
            .max()
            .unwrap_or(0);
        for (label, detail) in parts {
            lines.push(format!("  {label:<width$}  {detail}"));
        }
    }
    lines.push(format!("As of {}.", format::hour_minute(preview.as_of)));
    lines
}

/// The line of a made first commit.
pub fn committed_line(brief: &FirstCommitBrief) -> String {
    format!(
        "First commit made on {}: {}, {}",
        name(&brief.branch),
        short_commit(&brief.commit),
        files(brief.files)
    )
}

/// The first activity line of an orchestration made on a folder whose first commit Briareu made
/// (rule 76).
pub fn activity_line(brief: &FirstCommitBrief) -> String {
    format!(
        "First commit {} made at your request on {} at {}: {}",
        short_commit(&brief.commit),
        name(&brief.branch),
        format::hour_minute(brief.made_at),
        files(brief.files)
    )
}

/// What the base line of `show` adds when the base is the first commit Briareu made.
pub const BASE_LABEL: &str = " (your first commit, made with Briareu)";

#[cfg(test)]
mod tests {
    use super::*;

    fn preview() -> FirstCommitPreview {
        FirstCommitPreview {
            token: "t".into(),
            folder: "/home/user/projects/invoices".into(),
            as_of: 1_794_690_180_000, // 2026-11-14 21:03 UTC
            action: FirstCommitAction::InitAndCommit,
            branch: "main".into(),
            message: "Initial commit".into(),
            identity: briareu_core::api::IdentityDefaults {
                name: None,
                email: None,
            },
            files: 128,
            bytes: 4_404_019,
            staged: 0,
            top_gitignore: false,
            folder_empty: false,
            nested_repositories: vec!["vendor/pdfkit".into()],
            top: vec![
                FirstCommitEntry {
                    path: "src".into(),
                    name: "src".into(),
                    kind: EntryKind::Folder,
                    files: 96,
                    bytes: 3_250_000,
                },
                FirstCommitEntry {
                    path: "README.md".into(),
                    name: "README.md".into(),
                    kind: EntryKind::File,
                    files: 1,
                    bytes: 2150,
                },
            ],
            flagged: vec![
                FlaggedEntry {
                    kind: FlagKind::Secret,
                    path: Some(".env".into()),
                    files: 1,
                    bytes: 10,
                },
                FlaggedEntry {
                    kind: FlagKind::BuildOutput,
                    path: Some("node_modules".into()),
                    files: 12_034,
                    bytes: 220_200_960,
                },
            ],
            flagged_omitted: 0,
        }
    }

    #[test]
    fn the_preview_follows_the_documented_format() {
        let lines = preview_lines(
            &preview(),
            (Some("Sam Rivera"), Some("sam@example.com")),
            None,
        );

        assert_eq!(lines[0], "Folder: /home/user/projects/invoices");
        assert_eq!(
            lines[1],
            "Briareu will run `git init` here and make the first commit."
        );
        assert_eq!(
            lines[4],
            "Author and committer: Sam Rivera <sam@example.com>   (used for this commit only)"
        );
        assert_eq!(
            lines[5],
            "128 files, 4.2 MB. No .gitignore in this folder: every file goes into the commit."
        );
        assert_eq!(
            lines[6],
            "Has its own git repository, left out: vendor/pdfkit"
        );
        assert_eq!(lines[7], "Check these first:");
        assert!(lines[8].starts_with("  ! .env "), "{}", lines[8]);
        assert!(lines[8].ends_with("May hold a secret"), "{}", lines[8]);
        assert!(
            lines[9].contains("node_modules/ (12,034 files, 210.0 MB)"),
            "{}",
            lines[9]
        );
        assert_eq!(lines[10], "Files:");
        assert!(lines[11].starts_with("  src/"), "{}", lines[11]);
        assert!(lines[11].ends_with("(96 files, 3.1 MB)"), "{}", lines[11]);
        assert!(lines[12].ends_with("(2.1 KB)"), "{}", lines[12]);
        assert_eq!(lines.last().unwrap(), "As of 21:03 UTC.");
    }

    #[test]
    fn an_empty_commit_never_mentions_the_missing_gitignore() {
        let mut p = preview();
        p.files = 0;
        p.bytes = 0;
        p.top_gitignore = false;
        for empty in [true, false] {
            p.folder_empty = empty;
            let line = &preview_lines(&p, (None, None), None)[5];
            assert!(!line.contains(".gitignore"), "{line}");
        }
    }

    #[test]
    fn an_empty_commit_says_why_it_is_empty() {
        let mut p = preview();
        p.files = 0;
        p.bytes = 0;
        p.top_gitignore = true;
        p.folder_empty = true;
        assert_eq!(
            preview_lines(&p, (None, None), None)[5],
            "This folder is empty: the first commit will hold no files."
        );
        p.folder_empty = false;
        assert_eq!(
            preview_lines(&p, (None, None), None)[5],
            "Every file in this folder is ignored: the first commit will hold no files."
        );
    }

    #[test]
    fn a_missing_identity_names_the_flags() {
        let lines = preview_lines(&preview(), (None, None), None);
        assert_eq!(
            lines[4],
            "Author and committer: not configured; add --name and --email"
        );
        assert!(identity_line(Some("Sam"), None).ends_with("add --email"));
    }

    #[test]
    fn names_are_escaped_even_for_line_breaks() {
        let mut p = preview();
        p.nested_repositories = vec!["a\nb\u{1b}[31m".into()];
        let lines = preview_lines(&p, (None, None), None);
        assert!(
            lines.iter().any(|l| l.ends_with("a\\nb\\u{1b}[31m")),
            "{lines:?}"
        );
    }

    #[test]
    fn refusals_name_the_command_or_the_root() {
        let offered = offer_lines(&FirstCommitOffer::Offered {
            folder: "/a b/c".into(),
            init: true,
        });
        assert_eq!(
            offered,
            ["Make its first commit with: briareu first-commit '/a b/c'"]
        );
        let inside = offer_lines(&FirstCommitOffer::InsideRepository { root: "/r".into() });
        assert!(inside[0].contains("at /r, which has no commits yet"));
    }

    #[test]
    fn the_activity_line_reads_like_the_plan() {
        let brief = FirstCommitBrief {
            commit: "1a2b3c4d5e6f".into(),
            branch: "main".into(),
            files: 128,
            made_at: 1_794_690_180_000,
        };
        assert_eq!(
            activity_line(&brief),
            "First commit 1a2b3c4 made at your request on main at 21:03 UTC: 128 files"
        );
        assert_eq!(
            committed_line(&brief),
            "First commit made on main: 1a2b3c4, 128 files"
        );
    }
}
