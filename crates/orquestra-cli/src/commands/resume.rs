//! `orquestra resume`: open an existing leader orchestration in the same loop as `lead`.

use std::path::Path;

use orquestra_core::api::{ApiResponse, OrchestrationMode};

use super::show;
use crate::error::CliError;
use crate::leader;
use crate::session;
use crate::signals::Interrupt;

pub async fn execute(
    data_dir: &Path,
    id: &str,
    json: bool,
    claude_program: Option<&str>,
) -> Result<(), CliError> {
    let mut interrupt = Interrupt::install()
        .map_err(|error| CliError::Internal(format!("cannot install signal handlers: {error}")))?;
    // Opening recovers what the earlier process left: its leader and workers are interrupted.
    let core = session::open(data_dir, claude_program).await?;

    let ended = async {
        let id = show::resolve(&core, id).await?;
        let detail = core.get_orchestration(id).await?;
        if detail.summary.mode != OrchestrationMode::Leader {
            return Err(CliError::Input(format!(
                "orchestration {} has no leader; `resume` works on leader orchestrations",
                detail.summary.short_id
            )));
        }
        let first = ApiResponse::GetOrchestration(detail.clone());
        leader::drive(&core, detail, first, json, &mut interrupt).await
    }
    .await;
    core.shutdown().await;
    leader::finish(&ended?)
}
