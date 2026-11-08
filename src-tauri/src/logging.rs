//! Desktop logging (spec 11): `<data>/logs/orquestra.<date>.log`, rotated daily, the 7 newest
//! files kept. `ORQUESTRA_LOG` takes a `RUST_LOG`-style filter.

use std::path::Path;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{InitError, RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;

/// The environment variable holding the filter.
pub const ENV_VAR: &str = "ORQUESTRA_LOG";

/// Used when [`ENV_VAR`] is unset or invalid.
const DEFAULT_FILTER: &str = "info";

/// Log files kept next to the current one.
const FILES_KEPT: usize = 7;

/// Why logging could not start. The app runs without a log file rather than not at all.
#[derive(Debug, thiserror::Error)]
pub enum LogError {
    #[error("cannot create the log directory {path}: {source}")]
    CreateDir {
        path: String,
        source: std::io::Error,
    },
    #[error("cannot open the log file: {0}")]
    Appender(#[from] InitError),
    #[error("a logger is already installed: {0}")]
    Install(#[from] tracing_subscriber::util::TryInitError),
}

/// Starts logging to `<data_dir>/logs`. Keep the guard alive: dropping it flushes and stops the
/// background writer.
pub fn init(data_dir: &Path, filter: Option<&str>) -> Result<WorkerGuard, LogError> {
    let dir = data_dir.join("logs");
    create_private_dir(&dir).map_err(|source| LogError::CreateDir {
        path: dir.display().to_string(),
        source,
    })?;
    let appender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("orquestra")
        .filename_suffix("log")
        .max_log_files(FILES_KEPT)
        .build(&dir)?;
    let (writer, guard) = tracing_appender::non_blocking(appender);
    {
        use tracing_subscriber::layer::SubscriberExt;
        use tracing_subscriber::util::SubscriberInitExt;
        tracing_subscriber::registry()
            .with(
                tracing_subscriber::fmt::layer()
                    .with_writer(writer)
                    .with_ansi(false),
            )
            .with(env_filter(filter))
            .try_init()?;
    }
    Ok(guard)
}

fn env_filter(value: Option<&str>) -> EnvFilter {
    value
        .and_then(|value| EnvFilter::try_new(value).ok())
        .unwrap_or_else(|| EnvFilter::new(DEFAULT_FILTER))
}

/// The data directory holds everything workers printed, so it and its logs are owner-only
/// (spec 3.1). The core applies the same mode when it creates the directory itself.
fn create_private_dir(path: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_valid_filter_is_used_and_an_invalid_one_falls_back_to_the_default() {
        assert_eq!(
            env_filter(Some("orquestra_core=debug")).to_string(),
            "orquestra_core=debug"
        );
        assert_eq!(env_filter(Some("=[")).to_string(), DEFAULT_FILTER);
        assert_eq!(env_filter(None).to_string(), DEFAULT_FILTER);
    }

    #[test]
    #[cfg(unix)]
    fn the_log_directory_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("data").join("logs");
        create_private_dir(&dir).unwrap();
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
}
