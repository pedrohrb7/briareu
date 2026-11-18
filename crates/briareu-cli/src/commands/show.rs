//! `briareu show`: one orchestration with its workers.

use std::path::Path;

use briareu_core::api::{
    Briareu, ChangeSource, ConfigSource, EntryBody, OrchestrationDetail, OrchestrationId,
    OrchestrationMode, OrchestratorRecord, SubtaskView, WorkerId, WorkerRole,
};

use super::{print_json, print_lines};
use crate::diff_text::{self, Folders};
use crate::error::CliError;
use crate::format::terminal_safe;
use crate::render;
use crate::session;

/// `--diff <what> [--file <path>] [--whole]`: the code changes instead of the summary.
pub struct DiffArgs {
    /// `branch`, a subtask ref, a task slug, a worker id or a 1-based position.
    pub what: String,
    /// Only this file of the list.
    pub file: Option<String>,
    /// The whole file instead of the changes with their context.
    pub whole: bool,
}

pub async fn execute(
    data_dir: &Path,
    id: &str,
    json: bool,
    diff: Option<DiffArgs>,
) -> Result<(), CliError> {
    let core = session::open(data_dir, None).await?;
    let result = run(&core, id, json, diff).await;
    core.shutdown().await;
    result
}

async fn run(core: &Briareu, id: &str, json: bool, diff: Option<DiffArgs>) -> Result<(), CliError> {
    let detail = fetch(core, id).await?;
    if let Some(args) = diff {
        return print_diffs(core, &detail, &args, json).await;
    }
    if json {
        print_json(&detail)?;
    } else {
        let refusals = refusals(core, &detail).await?;
        print_lines(&render::show(&detail, &refusals))?;
    }
    Ok(())
}

/// The subagents the guard refused, from the logs of the agents that loaded the user's
/// configuration (only they can have any).
async fn refusals(
    core: &Briareu,
    detail: &OrchestrationDetail,
) -> Result<Vec<render::Refusal>, CliError> {
    let mut found = Vec::new();
    for worker in detail
        .workers
        .iter()
        .filter(|worker| worker.config_source == ConfigSource::Mine)
    {
        let mut after_seq = 0;
        loop {
            let page = core.get_worker_log(worker.id, after_seq, 500).await?;
            for entry in page.entries {
                if let EntryBody::Orchestrator {
                    record: OrchestratorRecord::SubagentRefused { agent, reason, .. },
                } = entry.body
                {
                    found.push(render::Refusal {
                        worker: worker.id,
                        agent,
                        reason,
                    });
                }
            }
            after_seq = page.last_seq;
            if !page.more {
                break;
            }
        }
    }
    Ok(found)
}

/// What `--diff` names: where to read from and the files of its list.
struct Target {
    source: ChangeSource,
    files: Vec<String>,
}

/// The diff of every file of the result (or of `--file`), in the list's order, read when asked.
async fn print_diffs(
    core: &Briareu,
    detail: &OrchestrationDetail,
    args: &DiffArgs,
    json: bool,
) -> Result<(), CliError> {
    let target = resolve_target(detail, &args.what)?;
    let files = match &args.file {
        Some(file) => vec![file.clone()],
        None => target.files,
    };
    let folders = Folders::of(detail);
    if files.is_empty() && !json {
        print_lines(&["No changed files.".to_owned()])?;
        return Ok(());
    }
    for (index, path) in files.into_iter().enumerate() {
        let change = core
            .get_change_diff(detail.summary.id, target.source, path, args.whole)
            .await?;
        if json {
            print_json(&change)?;
        } else {
            let mut lines = Vec::new();
            if index > 0 {
                lines.push(String::new());
            }
            lines.extend(diff_text::change_diff_lines(&change, &folders, args.whole));
            print_lines(&lines)?;
        }
    }
    Ok(())
}

/// `branch`, a subtask ref (leader: its accepted attempt), a task slug (manual), a worker id
/// or a 1-based position: the same forms `briareu apply --worker` accepts, plus the branch.
fn resolve_target(detail: &OrchestrationDetail, what: &str) -> Result<Target, CliError> {
    let what = what.trim();
    if what.eq_ignore_ascii_case("branch") {
        let summary = detail
            .summaries
            .iter()
            .max_by_key(|summary| summary.round)
            .ok_or_else(|| {
                CliError::Input(
                    "there is no final review yet; the branch diff comes with the leader's summary"
                        .to_owned(),
                )
            })?;
        return Ok(Target {
            source: ChangeSource::Branch {
                summary_id: summary.id,
            },
            files: summary
                .changed_files
                .iter()
                .map(|file| file.path.clone())
                .collect(),
        });
    }
    let worker_id = find_worker(detail, what)?;
    let worker = detail
        .workers
        .iter()
        .find(|worker| worker.id == worker_id)
        .ok_or_else(|| CliError::Internal(format!("worker {worker_id} is not in the list")))?;
    let files = worker.changed_files.as_ref().ok_or_else(|| {
        CliError::Input(format!(
            "worker {worker_id} has no changed files yet: it has not ended"
        ))
    })?;
    Ok(Target {
        source: ChangeSource::Worker { worker_id },
        files: files.iter().map(|file| file.path.clone()).collect(),
    })
}

fn find_worker(detail: &OrchestrationDetail, what: &str) -> Result<WorkerId, CliError> {
    let workers: Vec<_> = detail
        .workers
        .iter()
        .filter(|worker| worker.role == WorkerRole::Worker)
        .collect();
    let by_task = |task_id| {
        workers
            .iter()
            .find(|w| w.task_id == Some(task_id))
            .map(|w| w.id)
    };
    let leader = detail.summary.mode == OrchestrationMode::Leader;
    let accepted = |subtask: &SubtaskView| {
        subtask
            .accepted
            .as_ref()
            .map(|accepted| accepted.worker_id)
            .ok_or_else(|| {
                CliError::Input(format!(
                    "subtask {} has no accepted attempt; name a worker id from `briareu show`",
                    terminal_safe(&subtask.reference)
                ))
            })
    };
    if let Some(subtask) = detail.subtasks.iter().find(|subtask| {
        subtask.reference.eq_ignore_ascii_case(what) || subtask.slug.eq_ignore_ascii_case(what)
    }) {
        return accepted(subtask);
    }
    if let Some(task) = detail
        .tasks
        .iter()
        .find(|task| task.slug.eq_ignore_ascii_case(what))
        && let Some(id) = by_task(task.id)
    {
        return Ok(id);
    }
    if let Ok(id) = what.parse::<WorkerId>()
        && workers.iter().any(|worker| worker.id == id)
    {
        return Ok(id);
    }
    if let Some(position) = what.parse::<u32>().ok().and_then(|n| n.checked_sub(1)) {
        if leader {
            if let Some(subtask) = detail
                .subtasks
                .iter()
                .find(|subtask| subtask.position == position)
            {
                return accepted(subtask);
            }
        } else if let Some(id) = detail
            .tasks
            .iter()
            .find(|task| task.position == position)
            .and_then(|task| by_task(task.id))
        {
            return Ok(id);
        }
    }
    Err(CliError::Input(format!(
        "nothing of orchestration {} matches `{}`; use `branch`, a subtask ref such as s2, a task slug, a worker id or a 1-based position (`briareu show` lists them)",
        detail.summary.short_id,
        terminal_safe(what)
    )))
}

async fn fetch(
    core: &Briareu,
    id: &str,
) -> Result<briareu_core::api::OrchestrationDetail, CliError> {
    let id = resolve(core, id).await?;
    Ok(core.get_orchestration(id).await?)
}

/// A full id, or the 8-character short id `list` prints (found through `list_orchestrations`).
pub(super) async fn resolve(core: &Briareu, text: &str) -> Result<OrchestrationId, CliError> {
    let text = text.trim();
    if let Ok(id) = text.parse::<OrchestrationId>() {
        return Ok(id);
    }
    let short = text.to_ascii_lowercase();
    let list = core.list_orchestrations().await?;
    let mut matches = list.items.iter().filter(|item| item.short_id == short);
    match (matches.next(), matches.next()) {
        (Some(item), None) => Ok(item.id),
        (None, _) => Err(CliError::Input(format!(
            "no orchestration with id {text}; use the full id or the 8-character short id from `briareu list`"
        ))),
        (Some(_), Some(_)) => Err(CliError::Input(format!(
            "the short id {text} matches several orchestrations; use the full id"
        ))),
    }
}
