//! Opening the core for a command.

use std::path::Path;

use briareu_core::api::{Briareu, CoreConfig};
use tokio::runtime::Handle;

use crate::error::CliError;

/// Opens the core on `data_dir` with the current runtime. Opening takes the directory's lock
/// and recovers what a crash left behind, so a worker that was running when a previous
/// process died is `interrupted` from here on.
pub async fn open(data_dir: &Path, claude_program: Option<&str>) -> Result<Briareu, CliError> {
    let mut config = CoreConfig::new(data_dir);
    if let Some(root) = crate::data_dir::resolve_tmp_root()? {
        config.temp_root = root;
    }
    if let Some(program) = claude_program {
        program.clone_into(&mut config.claude_program);
    }
    Briareu::open(config, Handle::current())
        .await
        .map_err(|error| CliError::open(data_dir.to_path_buf(), error))
}
