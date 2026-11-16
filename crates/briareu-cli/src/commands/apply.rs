//! `briareu apply` and `briareu undo`: put an orchestration's finished work into the user's
//! folder, or take the latest apply back, for any orchestration (manual or leader, running or
//! completed). Both go through the core's preview, token and apply, like the desktop app.

use std::path::PathBuf;

use briareu_core::api::{
    ApplyOutcome, Briareu, MarkersConfirmation, OrchestrationDetail, OrchestrationMode, WorkerId,
    WorkerRole, WorkerState, WorkerView,
};

use super::{print_json, print_lines, show};
use crate::apply_text::{self, Confirm};
use crate::error::CliError;
use crate::session;

pub struct ApplyArgs {
    /// The orchestration id, or its 8-character short id.
    pub id: String,
    /// Manual orchestrations: the result to apply (a task slug, a worker id or the task's
    /// 1-based position).
    pub worker: Option<String>,
    /// Write the changes; without it the command only previews.
    pub yes: bool,
    /// Write conflict markers instead of refusing when there are conflicts.
    pub conflict_markers: bool,
    pub json: bool,
    pub data_dir: PathBuf,
}

/// Previews the apply and, with `--yes`, writes it. Exit 0 when previewed or applied, 2 when
/// conflicts stayed unapplied, with the usual codes for refusals and failures.
pub async fn apply(args: ApplyArgs) -> Result<(), CliError> {
    let core = session::open(&args.data_dir, None).await?;
    let result = run_apply(&core, &args).await;
    core.shutdown().await;
    result
}

async fn run_apply(core: &Briareu, args: &ApplyArgs) -> Result<(), CliError> {
    let id = show::resolve(core, &args.id).await?;
    let detail = core.get_orchestration(id).await?;
    let worker = pick_worker(&detail, args.worker.as_deref())?;
    let preview = core.preview_apply(id, worker).await?;

    if !args.yes {
        if args.json {
            print_json(&preview)?;
        } else if args.conflict_markers && !preview.conflicts.is_empty() {
            // The flag alone confirms nothing: it needs `--yes` beside it.
            let mut lines = apply_text::preview_lines(&preview, Confirm::None);
            lines.push("Nothing was written: add --yes to apply with conflict markers.".to_owned());
            print_lines(&lines)?;
        } else {
            print_lines(&apply_text::preview_lines(&preview, Confirm::Command))?;
        }
        return Ok(());
    }
    if !args.json {
        print_lines(&apply_text::preview_lines(&preview, Confirm::None))?;
    }
    // Markers need the explicit flag and the counts of the preview printed above.
    let confirmation = args
        .conflict_markers
        .then(|| MarkersConfirmation::of(&preview.conflicts));
    let outcome = core.apply(id, worker, preview.token, confirmation).await?;
    if args.json {
        print_json(&outcome)?;
    }
    match outcome {
        ApplyOutcome::Applied { apply } => {
            if !args.json {
                print_lines(&apply_text::applied_lines(&apply, Confirm::Command))?;
            }
            Ok(())
        }
        ApplyOutcome::Conflicts { preview } => Err(CliError::ConflictsLeft {
            count: preview.conflicts.len(),
        }),
        ApplyOutcome::Changed { preview } => {
            if !args.json {
                print_lines(&apply_text::preview_lines(&preview, Confirm::Command))?;
            }
            Err(CliError::Input(
                "your folder or the work changed while the apply was confirmed; nothing was written. The preview above is current: run the command again to apply it"
                    .to_owned(),
            ))
        }
    }
}

/// The worker whose result a manual apply carries; `None` for a leader orchestration.
fn pick_worker(
    detail: &OrchestrationDetail,
    spec: Option<&str>,
) -> Result<Option<WorkerId>, CliError> {
    let short = &detail.summary.short_id;
    if detail.summary.mode == OrchestrationMode::Leader {
        return match spec {
            None => Ok(None),
            Some(_) => Err(CliError::Input(format!(
                "orchestration {short} has a leader: apply carries its accepted subtasks, so --worker does not apply"
            ))),
        };
    }
    let workers: Vec<&WorkerView> = detail
        .workers
        .iter()
        .filter(|worker| worker.role == WorkerRole::Worker)
        .collect();
    let Some(spec) = spec else {
        let waiting: Vec<String> = workers
            .iter()
            .filter(|w| w.state == WorkerState::Succeeded && w.applied_by.is_none())
            .map(|w| apply_text::subject(detail, w.id))
            .collect();
        return Err(CliError::Input(if waiting.is_empty() {
            format!("orchestration {short} has no succeeded result waiting to be applied")
        } else {
            format!(
                "name the result to apply with --worker <task slug, worker id or position>; waiting: {}",
                waiting.join(", ")
            )
        }));
    };
    find_worker(detail, spec, &workers).map(|worker| Some(worker.id))
}

fn find_worker<'a>(
    detail: &OrchestrationDetail,
    spec: &str,
    workers: &[&'a WorkerView],
) -> Result<&'a WorkerView, CliError> {
    let spec = spec.trim();
    let by_task = |task_id| workers.iter().copied().find(|w| w.task_id == Some(task_id));
    let found = detail
        .tasks
        .iter()
        .find(|task| task.slug.eq_ignore_ascii_case(spec))
        .and_then(|task| by_task(task.id))
        .or_else(|| {
            let id = spec.parse::<WorkerId>().ok()?;
            workers.iter().copied().find(|w| w.id == id)
        })
        .or_else(|| {
            let position = spec.parse::<u32>().ok()?.checked_sub(1)?;
            detail
                .tasks
                .iter()
                .find(|task| task.position == position)
                .and_then(|task| by_task(task.id))
        });
    found.ok_or_else(|| {
        CliError::Input(format!(
            "no worker of orchestration {} matches `{spec}`; use a task slug, a worker id or the task's position (`briareu show` lists them)",
            detail.summary.short_id
        ))
    })
}

/// Shows (without `--yes`) or performs the undo of the latest apply.
pub async fn undo(
    data_dir: &std::path::Path,
    id: &str,
    yes: bool,
    json: bool,
) -> Result<(), CliError> {
    let core = session::open(data_dir, None).await?;
    let result = run_undo(&core, id, yes, json).await;
    core.shutdown().await;
    result
}

async fn run_undo(core: &Briareu, id: &str, yes: bool, json: bool) -> Result<(), CliError> {
    let id = show::resolve(core, id).await?;
    let detail = core.get_orchestration(id).await?;
    let target = apply_text::undo_target(&detail.summary.apply).map_err(CliError::Input)?;
    if !yes {
        let apply = detail
            .applies
            .iter()
            .find(|apply| apply.id == target)
            .ok_or_else(|| CliError::Internal(format!("apply {target} is not in the list")))?;
        if json {
            print_json(apply)?;
        } else {
            print_lines(&apply_text::undo_preview_lines(apply))?;
        }
        return Ok(());
    }
    let undone = core.undo_apply(id, target).await?;
    if json {
        print_json(&undone)?;
    } else {
        print_lines(&apply_text::undone_lines(&undone))?;
    }
    Ok(())
}
