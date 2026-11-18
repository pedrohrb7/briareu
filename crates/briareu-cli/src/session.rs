//! Opening the core for a command.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use briareu_core::api::{Briareu, CoreConfig};
use tokio::runtime::Handle;

use crate::error::CliError;

/// The user's Claude Code folder: `CLAUDE_CONFIG_DIR` when set and not empty, else
/// `<home>/.claude`; `None` when neither is known. The core never reads the environment. A
/// relative value is refused, like `BRIAREU_TMP_ROOT`: the agent resolves it from its own
/// working directory (a worktree), not from this process's.
fn claude_config_dir(
    env: Option<OsString>,
    home: Option<PathBuf>,
) -> Result<Option<PathBuf>, CliError> {
    match env.filter(|value| !value.is_empty()) {
        Some(value) => {
            let path = PathBuf::from(value);
            if path.is_absolute() {
                Ok(Some(path))
            } else {
                Err(CliError::Input(format!(
                    "CLAUDE_CONFIG_DIR must be an absolute path, got `{}`",
                    path.display()
                )))
            }
        }
        None => Ok(home.map(|home| home.join(".claude"))),
    }
}

/// Opens the core on `data_dir` with the current runtime. Opening takes the directory's lock
/// and recovers what a crash left behind, so a worker that was running when a previous
/// process died is `interrupted` from here on.
pub async fn open(data_dir: &Path, claude_program: Option<&str>) -> Result<Briareu, CliError> {
    let mut config = CoreConfig::new(data_dir);
    if let Some(root) = crate::data_dir::resolve_tmp_root()? {
        config.temp_root = root;
    }
    config.claude_config_dir =
        claude_config_dir(std::env::var_os("CLAUDE_CONFIG_DIR"), std::env::home_dir())?;
    if let Some(program) = claude_program {
        program.clone_into(&mut config.claude_program);
    }
    Briareu::open(config, Handle::current())
        .await
        .map_err(|error| CliError::open(data_dir.to_path_buf(), error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variable_wins_and_the_home_folder_is_the_fallback() {
        let home = Some(PathBuf::from("/home/user"));
        assert_eq!(
            claude_config_dir(Some("/cfg".into()), home.clone()).unwrap(),
            Some(PathBuf::from("/cfg"))
        );
        for unset in [None, Some(OsString::new())] {
            assert_eq!(
                claude_config_dir(unset, home.clone()).unwrap(),
                Some(PathBuf::from("/home/user/.claude"))
            );
        }
        assert_eq!(claude_config_dir(None, None).unwrap(), None);
    }

    #[test]
    fn a_relative_claude_config_dir_is_refused() {
        let error = claude_config_dir(Some("rel/cfg".into()), None).expect_err("relative");
        let text = error.to_string();
        assert!(
            text.contains("CLAUDE_CONFIG_DIR must be an absolute path"),
            "{text}"
        );
        assert!(text.contains("rel/cfg"), "{text}");
    }
}
