//! The words of Apply to my folder: the preview, the result, Undo, the `show` sections and the
//! two repository notices (Design 8.2, "Copy"). Every function returns plain lines; the caller
//! prints them through `print_lines`, which escapes control characters. Text that comes from
//! the user's repository or an agent (paths, branch and ref names, commands) is escaped here as
//! well, so a function's result is safe on its own.

use briareu_core::api::{
    AppliedFile, AppliedSubtask, ApplyConflict, ApplyId, ApplyPreview, ApplyState, ApplyStatus,
    ApplyView, ConflictKind, ConflictResolution, FileOutcome, GitReach, HeadChange, NoticeKind,
    NoticeView, OrchestrationDetail, RefChange, RefChangeKind, SideAction, SideChange,
    UndoLeftReason, WorkerId, WorkerRole,
};

use crate::format::{self, terminal_safe};

/// Where the next step is typed: the leader loop takes `apply yes`, the command takes flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirm {
    /// The leader loop: `apply yes` and `apply markers` follow.
    Loop,
    /// `briareu apply`: `--yes` and `--conflict-markers` follow.
    Command,
    /// The preview is part of a command that applies right after it.
    None,
}

fn safe(text: &str) -> String {
    terminal_safe(text).into_owned()
}

/// The first ten characters of a commit id.
pub fn commit(id: &str) -> String {
    id.chars().take(10).collect()
}

/// A full ref name without `refs/heads/`; other names stay whole.
pub fn short_ref(name: &str) -> &str {
    name.strip_prefix("refs/heads/").unwrap_or(name)
}

/// An object id cut to 7 characters.
fn short_oid(oid: Option<&str>) -> String {
    safe(&oid.unwrap_or_default().chars().take(7).collect::<String>())
}

// ---- the preview ---------------------------------------------------------------------------------

fn subtask_label(subtask: &AppliedSubtask) -> String {
    let title = format::one_line(&subtask.title, 80);
    match &subtask.reference {
        Some(reference) => format!("{reference} {title}"),
        None => title,
    }
}

fn folder_line(folder: &str, branch: Option<&str>, head: Option<&str>) -> String {
    let on = match (branch, head) {
        (Some(branch), _) => format!("on branch {branch}"),
        (None, Some(head)) => format!("on a detached HEAD at {}", commit(head)),
        (None, None) => "with no commit yet".to_owned(),
    };
    format!("{folder} ({on})")
}

/// What an apply would do now: folder, branch, subtasks, files, conflicts and what to type next.
pub fn preview_lines(preview: &ApplyPreview, confirm: Confirm) -> Vec<String> {
    let mut lines = preview_body(preview, confirm);
    lines.extend(next_step(preview, confirm));
    lines
}

/// The paths of a preview in the order the loop numbers them (`[1]`, `[2]`, ...): the files
/// written, those already in the folder, the conflicts that get markers, then the ones that
/// keep the user's version. `diff <number>` takes the path at that position.
pub fn numbered_paths(preview: &ApplyPreview) -> Vec<&str> {
    let (with_markers, keep_yours) = conflict_groups(preview);
    preview
        .files
        .iter()
        .map(|file| file.path.as_str())
        .chain(preview.unchanged.iter().map(String::as_str))
        .chain(with_markers.into_iter().map(|c| c.path.as_str()))
        .chain(keep_yours.into_iter().map(|c| c.path.as_str()))
        .collect()
}

/// The conflicts that get markers, then the ones that keep the user's version.
fn conflict_groups(preview: &ApplyPreview) -> (Vec<&ApplyConflict>, Vec<&ApplyConflict>) {
    preview
        .conflicts
        .iter()
        .partition(|conflict| conflict.resolution == ConflictResolution::Markers)
}

/// The preview without its closing "what to type next" lines. In the loop every file and
/// conflict carries its number.
pub fn preview_body(preview: &ApplyPreview, confirm: Confirm) -> Vec<String> {
    let numbered = confirm == Confirm::Loop;
    let mut number = 0usize;
    let mut label = |text: String| -> String {
        if numbered {
            number += 1;
            format!("  [{number}] {text}")
        } else {
            format!("  {text}")
        }
    };
    let mut lines = vec![format!(
        "Apply to your folder: {}",
        safe(&folder_line(
            &preview.folder,
            preview.folder_branch.as_deref(),
            preview.folder_head.as_deref()
        ))
    )];
    if preview.branch_differs {
        lines.push(format!(
            "  The orchestration started on {}; your folder is on another branch.",
            preview
                .start_branch
                .as_deref()
                .map_or_else(|| "a detached HEAD".to_owned(), safe)
        ));
    }
    if preview.included_uncommitted {
        lines.push(
            "  The worker's worktree holds files beyond its branch; they are included.".to_owned(),
        );
    }
    lines.push("Subtasks:".to_owned());
    if preview.subtasks.is_empty() {
        lines.push("  (none)".to_owned());
    }
    lines.extend(
        preview
            .subtasks
            .iter()
            .map(|subtask| format!("  {}", safe(&subtask_label(subtask)))),
    );
    lines.push(format!("Files to write: {}", preview.files.len()));
    for file in &preview.files {
        let mut text = format!(
            "{:<10}{}",
            file.change.to_string(),
            path_with_old(&file.path, file.old_path.as_deref())
        );
        if file.combined {
            text.push_str(" (combined with your edits)");
        }
        lines.push(label(text));
    }
    if !preview.unchanged.is_empty() {
        lines.push(format!(
            "Already in your folder: {}",
            preview.unchanged.len()
        ));
        lines.extend(preview.unchanged.iter().map(|path| label(safe(path))));
    }
    if !preview.conflicts.is_empty() {
        let (with_markers, keep_yours) = conflict_groups(preview);
        lines.push(format!("Conflicts: {}", preview.conflicts.len()));
        for (title, group) in [
            ("Get conflict markers", with_markers),
            ("Keep your version", keep_yours),
        ] {
            if group.is_empty() {
                continue;
            }
            lines.push(format!("{title} ({})", group.len()));
            for conflict in group {
                lines.extend(conflict_lines(conflict, &mut label));
            }
        }
    }
    lines
}

fn path_with_old(path: &str, old_path: Option<&str>) -> String {
    match old_path {
        Some(old) => safe(&format!("{old} -> {path}")),
        None => safe(path),
    }
}

/// The two groups of a preview's conflicts, as the sentence the next step names them.
fn group_counts(preview: &ApplyPreview) -> (usize, usize) {
    let (with_markers, keep_yours) = conflict_groups(preview);
    (with_markers.len(), keep_yours.len())
}

fn next_step(preview: &ApplyPreview, confirm: Confirm) -> Vec<String> {
    let has_conflicts = !preview.conflicts.is_empty();
    let (with_markers, keep_yours) = group_counts(preview);
    match (confirm, has_conflicts) {
        (Confirm::None, _) => Vec::new(),
        (Confirm::Loop, false) => vec![
            "Type `apply yes` to apply these changes as uncommitted changes in your folder. \
             Type `diff <number or path>` to see the changes of a file. Anything else leaves \
             your folder as it is."
                .to_owned(),
        ],
        (Confirm::Loop, true) => vec![format!(
            "Type `apply markers` to apply with conflict markers: {with_markers} file(s) get \
             markers, {keep_yours} keep your version. `apply yes` writes nothing while conflicts \
             remain. Type `diff <number or path>` to see the changes of a file. Anything else \
             leaves your folder as it is."
        )],
        (Confirm::Command, false) => vec![
            "Nothing was written. Run again with --yes to apply these changes as uncommitted \
             changes in your folder."
                .to_owned(),
        ],
        (Confirm::Command, true) => vec![format!(
            "Nothing was written. Run again with --yes --conflict-markers to apply with conflict \
             markers: {with_markers} file(s) get markers, {keep_yours} keep your version."
        )],
    }
}

/// What `apply yes` and `--yes` answer when conflicts remain: nothing was written, and the way
/// to write markers is its own command.
pub fn conflicts_left_line(count: usize) -> String {
    let (noun, verb) = if count == 1 {
        ("file", "conflicts")
    } else {
        ("files", "conflict")
    };
    format!(
        "Nothing was written: {count} {noun} {verb} with your folder. Type `apply markers` to \
         write conflict markers, or leave your folder as it is."
    )
}

fn conflict_lines(
    conflict: &ApplyConflict,
    label: &mut impl FnMut(String) -> String,
) -> Vec<String> {
    let mut lines = vec![
        label(format!(
            "{} - {}",
            path_with_old(&conflict.path, conflict.old_path.as_deref()),
            conflict_kind(conflict.kind)
        )),
        format!(
            "      you: {}; the agent: {}",
            side(&conflict.yours),
            side(&conflict.agent)
        ),
    ];
    if conflict.resolution == ConflictResolution::KeepYours
        && let Some(version) = &conflict.agent_version
    {
        lines.push(format!("      the agent's version: {}", safe(version)));
    }
    lines
}

pub(crate) const fn conflict_kind(kind: ConflictKind) -> &'static str {
    match kind {
        ConflictKind::SameLines => "both of you changed the same lines",
        ConflictKind::BothAdded => "both of you added this file",
        ConflictKind::DeletedByYou => "you deleted it and the agent changed it",
        ConflictKind::DeletedByAgent => "the agent deleted it and you changed it",
        ConflictKind::RenamedByYou => "you renamed it and the agent changed it",
        ConflictKind::RenamedByAgent => "the agent renamed it and you changed it",
        ConflictKind::Binary => "a binary file both of you changed",
        ConflictKind::Mode => "both of you changed its permissions",
        ConflictKind::Submodule => "it is a submodule",
        ConflictKind::FileDirectory => "a file and a folder clash",
        ConflictKind::IgnoredFile => "git ignores this path in your folder",
        ConflictKind::SymlinkInPath => "a symbolic link is in the way",
        ConflictKind::CaseClash => "its name differs only by case from a path in your folder",
        ConflictKind::OutsideSparse => "your sparse checkout leaves it out",
    }
}

fn side(change: &SideChange) -> String {
    let action = match change.action {
        SideAction::Modified => "changed it",
        SideAction::Deleted => "deleted it",
        SideAction::Renamed => "renamed it",
        SideAction::Added => "added it",
        SideAction::IgnoredFile => "it is an ignored file",
        SideAction::Directory => "it is a folder",
        SideAction::File => "it is a file",
        SideAction::SymlinkDir => "it is a symbolic link",
        SideAction::CaseVariant => "it has another case",
        SideAction::Sparse => "it is outside the sparse checkout",
        SideAction::None => "left it alone",
    };
    match &change.to {
        Some(to) => safe(&format!("{action} (to {to})")),
        None => action.to_owned(),
    }
}

// ---- results -------------------------------------------------------------------------------------

/// What an apply wrote: the counts, then one line per path.
pub fn applied_lines(apply: &ApplyView, confirm: Confirm) -> Vec<String> {
    let count = |outcome: FileOutcome| apply.files.iter().filter(|f| f.outcome == outcome).count();
    let written = count(FileOutcome::Written);
    let combined = count(FileOutcome::Combined);
    let markers = count(FileOutcome::ConflictMarkers);
    let kept = count(FileOutcome::KeptYours);
    let mut lines = vec![format!(
        "Applied #{} to your folder{}: {written} written, {combined} combined with your edits, \
         {markers} with conflict markers, {kept} kept yours",
        apply.seq,
        apply
            .folder_branch
            .as_deref()
            .map_or_else(String::new, |branch| safe(&format!(" (branch {branch})")))
    )];
    lines.extend(apply.files.iter().map(applied_file_line));
    if let Some(at) = apply.conflicts_confirmed_at {
        lines.push(format!(
            "Conflict markers confirmed at {}",
            format::hour_minute(at)
        ));
    }
    lines.push(
        "These are uncommitted changes in your folder; your branch and index were not touched."
            .to_owned(),
    );
    if markers > 0 {
        lines.push(
            "Files with conflict markers hold <<<<<<< and >>>>>>> lines: resolve them in your \
             editor."
                .to_owned(),
        );
    }
    if kept > 0 {
        lines.push(
            "Files marked `kept yours` were left as they are; the agent's version is named next \
             to them."
                .to_owned(),
        );
    }
    match confirm {
        Confirm::Loop => lines.push("Type `undo` to put your folder back as it was.".to_owned()),
        Confirm::Command => lines.push("Run `briareu undo` to put your folder back.".to_owned()),
        Confirm::None => {}
    }
    lines
}

fn applied_file_line(file: &AppliedFile) -> String {
    let outcome = match file.outcome {
        FileOutcome::Written => "written",
        FileOutcome::Combined => "combined",
        FileOutcome::ConflictMarkers => "markers",
        FileOutcome::KeptYours => "kept yours",
        FileOutcome::Unchanged => "unchanged",
    };
    let mut line = format!(
        "  {outcome:<11}{:<10}{}",
        file.change.to_string(),
        path_with_old(&file.path, file.old_path.as_deref())
    );
    if let Some(version) = &file.agent_version {
        line.push_str(&safe(&format!(" (the agent's version: {version})")));
    }
    line
}

/// What Undo restored and what it left, with the reason for each.
pub fn undone_lines(apply: &ApplyView) -> Vec<String> {
    let (restored, left) = apply.undo.as_ref().map_or((&[][..], &[][..]), |undo| {
        (&undo.restored[..], &undo.left[..])
    });
    let mut lines = vec![format!(
        "Undid apply #{}: {} restored, {} left as they are",
        apply.seq,
        restored.len(),
        left.len()
    )];
    lines.extend(
        restored
            .iter()
            .map(|path| format!("  restored  {}", safe(path))),
    );
    lines.extend(left.iter().map(|item| {
        format!(
            "  left      {} ({})",
            safe(&item.path),
            match item.reason {
                UndoLeftReason::ChangedAfter => "you changed it after the apply",
                UndoLeftReason::Committed => "you committed it",
                UndoLeftReason::Staged => "you staged it",
            }
        )
    }));
    lines
}

/// What an Undo would revert, for `briareu undo` without `--yes`.
pub fn undo_preview_lines(apply: &ApplyView) -> Vec<String> {
    let mut lines = vec![format!(
        "Undo would revert apply #{} ({} path(s)):",
        apply.seq,
        apply.files.len()
    )];
    lines.extend(apply.files.iter().map(applied_file_line));
    lines.push(
        "Nothing was changed. Run again with --yes to undo; files you changed after the apply \
         are left as they are."
            .to_owned(),
    );
    lines
}

/// The apply Undo targets, from the orchestration's apply status.
pub fn undo_target(status: &ApplyStatus) -> Result<ApplyId, String> {
    if let Some(id) = status.undoable_apply_id {
        return Ok(id);
    }
    match &status.last {
        None => Err("there is no apply to undo".to_owned()),
        Some(last) => match last.state {
            ApplyState::RolledBack => Err(format!(
                "apply #{} was rolled back: your folder was not changed, so there is nothing to undo",
                last.seq
            )),
            ApplyState::Undone => Err(format!("apply #{} was already undone", last.seq)),
            // Still running, or blocked by something else: the core says what.
            _ => Ok(last.id),
        },
    }
}

// ---- show ----------------------------------------------------------------------------------------

/// The label of a worker for a sentence: its subtask ref (`s2`), else its task slug, else
/// `the worker`; `the leader` for the leader.
pub fn subject(detail: &OrchestrationDetail, worker_id: WorkerId) -> String {
    let Some(worker) = detail.workers.iter().find(|w| w.id == worker_id) else {
        return "the worker".to_owned();
    };
    if worker.role == WorkerRole::Leader {
        return "the leader".to_owned();
    }
    let Some(task_id) = worker.task_id else {
        return "the worker".to_owned();
    };
    detail
        .subtasks
        .iter()
        .find(|subtask| subtask.id == task_id)
        .map(|subtask| subtask.reference.clone())
        .or_else(|| {
            detail
                .tasks
                .iter()
                .find(|task| task.id == task_id)
                .map(|task| task.slug.clone())
        })
        .map_or_else(|| "the worker".to_owned(), |label| safe(&label))
}

/// `Git remotes: allowed` or `blocked`.
pub const fn git_remotes(allowed: bool) -> &'static str {
    if allowed { "allowed" } else { "blocked" }
}

const fn state_word(state: ApplyState) -> &'static str {
    match state {
        ApplyState::Applying => "applying",
        ApplyState::Applied => "applied",
        ApplyState::RolledBack => "rolled back",
        ApplyState::Undoing => "undoing",
        ApplyState::Undone => "undone",
    }
}

/// The "Applied" section of `show`: each apply, then what is not applied yet.
pub fn applied_section(detail: &OrchestrationDetail) -> Vec<String> {
    let mut lines = vec!["Applied:".to_owned()];
    if detail.applies.is_empty() {
        lines.push("  (nothing yet)".to_owned());
    }
    for apply in &detail.applies {
        let markers = apply
            .files
            .iter()
            .filter(|f| f.outcome == FileOutcome::ConflictMarkers)
            .count();
        let subtasks = if apply.subtasks.is_empty() {
            "no subtasks".to_owned()
        } else {
            apply
                .subtasks
                .iter()
                .map(subtask_label)
                .collect::<Vec<_>>()
                .join(", ")
        };
        lines.push(safe(&format!(
            "  #{} {} on {} to {}: {subtasks}; {} file(s), {markers} with markers [{}]",
            apply.seq,
            apply
                .applied_at
                .map_or_else(|| "not applied".to_owned(), format::timestamp),
            apply.folder_branch.as_deref().unwrap_or("a detached HEAD"),
            apply.to_commit.as_deref().map_or("-".to_owned(), commit),
            apply.files.len(),
            state_word(apply.state)
        )));
        if let Some(at) = apply.conflicts_confirmed_at {
            lines.push(format!(
                "      conflict markers confirmed at {}",
                format::hour_minute(at)
            ));
        }
        if let Some(rollback) = &apply.rollback {
            lines.push(safe(&format!(
                "      rolled back ({}): {}",
                rollback.reason,
                format::one_line(&rollback.message, 160)
            )));
        }
    }
    lines.push(not_applied(detail));
    lines
}

fn not_applied(detail: &OrchestrationDetail) -> String {
    let status = &detail.summary.apply;
    if detail.summary.mode == briareu_core::api::OrchestrationMode::Leader {
        return if status.pending_subtasks == 0 {
            "Not applied: nothing".to_owned()
        } else {
            format!(
                "Not applied: {} accepted subtask(s)",
                status.pending_subtasks
            )
        };
    }
    let names: Vec<String> = detail
        .workers
        .iter()
        .filter(|w| {
            w.role == WorkerRole::Worker
                && w.state == briareu_core::api::WorkerState::Succeeded
                && w.applied_by.is_none()
        })
        .map(|w| subject(detail, w.id))
        .collect();
    if names.is_empty() {
        "Not applied: nothing".to_owned()
    } else {
        format!(
            "Not applied: {} succeeded worker(s): {}",
            names.len(),
            names.join(", ")
        )
    }
}

/// The "Notices" section of `show`: what stays in Needs you until dismissed, then the dismissed
/// ones. Empty when there are none.
pub fn notices_section(detail: &OrchestrationDetail) -> Vec<String> {
    if detail.notices.is_empty() {
        return Vec::new();
    }
    let mut lines = vec!["Notices:".to_owned()];
    for notice in &detail.notices {
        let state = if notice.dismissed_at.is_some() {
            "dismissed"
        } else {
            "open"
        };
        let subject = subject(detail, notice.worker_id);
        lines.push(format!("  {state:<10}{}", notice_text(notice, &subject)));
        if notice.kind == NoticeKind::RepositoryChanged {
            lines.push(
                "            Briareu did not make these changes. If you did not either, check \
                 your repository."
                    .to_owned(),
            );
        }
    }
    lines
}

fn notice_text(notice: &NoticeView, subject: &str) -> String {
    match notice.kind {
        NoticeKind::RepositoryChanged => {
            repository_changed(subject, &notice.refs, notice.head.as_ref())
        }
        NoticeKind::RepositoryUnchecked => repository_unchecked(
            subject,
            notice
                .message
                .as_deref()
                .unwrap_or("no reason was recorded"),
        ),
        NoticeKind::ConflictMarkers => format!(
            "Conflict markers in {}: {}",
            notice
                .apply_id
                .map_or_else(|| "an apply".to_owned(), |_| "your last apply".to_owned()),
            safe(&notice.files.join(", "))
        ),
        NoticeKind::GitRemoteCommand => format!(
            "{subject} ran a git command that {}: {}",
            notice
                .reach
                .as_ref()
                .map_or_else(|| "reaches beyond its worktree".to_owned(), reach),
            safe(notice.command.as_deref().unwrap_or("(no command recorded)"))
        ),
    }
}

fn reach(reach: &GitReach) -> String {
    match reach {
        GitReach::Remote { op } => safe(&format!("uses a remote ({op})")),
        GitReach::OtherRepository { path } => safe(&format!("reaches another repository ({path})")),
        GitReach::OtherBranch { name } => safe(&format!("touches another branch ({name})")),
        GitReach::SharedState { op } => safe(&format!("changes shared repository state ({op})")),
    }
}

// ---- the repository notices (Design 8.2, "Copy") -----------------------------------------------

/// `Repository changed while s2 ran: main moved 4f2a91c -> 9e01b7a; new branch brandnew`.
/// `subject` is `s2` (the worker's subtask ref or task slug) or `the worker`.
pub fn repository_changed(subject: &str, refs: &[RefChange], head: Option<&HeadChange>) -> String {
    let mut parts: Vec<String> = refs.iter().map(ref_change).collect();
    if let Some(head) = head {
        parts.push(head_change(head));
    }
    if parts.is_empty() {
        parts.push("no ref changes were recorded".to_owned());
    }
    format!(
        "Repository changed while {} ran: {}",
        safe(subject),
        parts.join("; ")
    )
}

/// `Repository not checked after s2: <reason>`.
pub fn repository_unchecked(subject: &str, reason: &str) -> String {
    format!(
        "Repository not checked after {}: {}",
        safe(subject),
        safe(reason)
    )
}

/// One ref change as a short phrase, the ref name escaped.
pub fn ref_change(change: &RefChange) -> String {
    let name = safe(short_ref(&change.name));
    let is_branch = change.name.starts_with("refs/heads/");
    match change.change {
        RefChangeKind::Created if is_branch => format!("new branch {name}"),
        RefChangeKind::Created => format!("new ref {name}"),
        RefChangeKind::Moved => format!(
            "{name} moved {} -> {}",
            short_oid(change.from.as_deref()),
            short_oid(change.to.as_deref())
        ),
        RefChangeKind::Deleted if is_branch => format!("branch {name} deleted"),
        RefChangeKind::Deleted => format!("ref {name} deleted"),
        RefChangeKind::Broken => format!("broken ref {name} (an empty file)"),
    }
}

fn head_change(head: &HeadChange) -> String {
    let side = |value: &str| {
        if value.starts_with("refs/") {
            safe(short_ref(value))
        } else {
            short_oid(Some(value))
        }
    };
    format!(
        "HEAD now points at {} (was {})",
        side(&head.to),
        side(&head.from)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(name: &str, kind: RefChangeKind, from: Option<&str>, to: Option<&str>) -> RefChange {
        RefChange {
            name: name.to_owned(),
            change: kind,
            from: from.map(str::to_owned),
            to: to.map(str::to_owned),
        }
    }

    #[test]
    fn the_changed_copy_names_each_kind_with_short_names_and_oids() {
        let refs = [
            change(
                "refs/heads/main",
                RefChangeKind::Moved,
                Some("4f2a91c0000000000000000000000000000000aa"),
                Some("9e01b7a0000000000000000000000000000000bb"),
            ),
            change(
                "refs/heads/brandnew",
                RefChangeKind::Created,
                None,
                Some("9e01b7a0000000000000000000000000000000bb"),
            ),
            change(
                "refs/heads/old",
                RefChangeKind::Deleted,
                Some("4f2a91c0000000000000000000000000000000aa"),
                None,
            ),
            change("refs/tags/v1", RefChangeKind::Created, None, Some("a")),
            change("refs/heads/other-new", RefChangeKind::Broken, None, None),
        ];
        let head = HeadChange {
            from: "refs/heads/main".to_owned(),
            to: "refs/heads/other".to_owned(),
        };

        let line = repository_changed("s2", &refs, Some(&head));

        assert_eq!(
            line,
            "Repository changed while s2 ran: main moved 4f2a91c -> 9e01b7a; new branch brandnew; \
             branch old deleted; new ref refs/tags/v1; broken ref other-new (an empty file); \
             HEAD now points at other (was main)"
        );
    }

    #[test]
    fn a_detached_head_shows_short_object_ids() {
        let head = HeadChange {
            from: "refs/heads/main".to_owned(),
            to: "4f2a91c0000000000000000000000000000000aa".to_owned(),
        };

        assert_eq!(head_change(&head), "HEAD now points at 4f2a91c (was main)");
    }

    #[test]
    fn ref_names_from_the_repository_are_escaped() {
        let refs = [change(
            "refs/heads/evil\u{1b}[2J",
            RefChangeKind::Created,
            None,
            Some("a"),
        )];

        let line = repository_changed("s1", &refs, None);

        assert_eq!(
            line,
            "Repository changed while s1 ran: new branch evil\\u{1b}[2J"
        );
        assert_eq!(
            repository_unchecked("s1", "git said \u{7}no"),
            "Repository not checked after s1: git said \\u{7}no"
        );
    }

    #[test]
    fn undo_has_a_target_only_when_something_can_be_undone() {
        let none = ApplyStatus {
            pending_subtasks: 0,
            pending_results: 0,
            in_flight: false,
            last: None,
            undoable_apply_id: None,
        };
        assert_eq!(undo_target(&none).unwrap_err(), "there is no apply to undo");
    }
}
