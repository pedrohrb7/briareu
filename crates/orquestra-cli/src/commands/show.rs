//! `orquestra show`: one orchestration with its workers.

use std::path::Path;

use orquestra_core::api::{OrchestrationId, Orquestra};

use super::{print_json, print_lines};
use crate::error::CliError;
use crate::render;
use crate::session;

pub async fn execute(data_dir: &Path, id: &str, json: bool) -> Result<(), CliError> {
    let core = session::open(data_dir, None).await?;
    let detail = fetch(&core, id).await;
    core.shutdown().await;
    let detail = detail?;

    if json {
        print_json(&detail)?;
    } else {
        print_lines(&render::show(&detail))?;
    }
    Ok(())
}

async fn fetch(
    core: &Orquestra,
    id: &str,
) -> Result<orquestra_core::api::OrchestrationDetail, CliError> {
    let id = resolve(core, id).await?;
    Ok(core.get_orchestration(id).await?)
}

/// A full id, or the 8-character short id `list` prints (found through `list_orchestrations`).
pub(super) async fn resolve(core: &Orquestra, text: &str) -> Result<OrchestrationId, CliError> {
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
            "no orchestration with id {text}; use the full id or the 8-character short id from `orquestra list`"
        ))),
        (Some(_), Some(_)) => Err(CliError::Input(format!(
            "the short id {text} matches several orchestrations; use the full id"
        ))),
    }
}
