//! Where the data directory is (spec 3.1): `--data-dir`, else `ORQUESTRA_DATA_DIR`, else the
//! desktop app's folder, so a headless run shows up in the app.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::error::CliError;

/// The environment variable the desktop app and the CLI both honor.
pub const ENV_VAR: &str = "ORQUESTRA_DATA_DIR";

/// The folder name the desktop app uses under the local data directory.
const APP_FOLDER: &str = "dev.orquestra.desktop";

/// Resolves the directory from the process environment.
pub fn resolve(flag: Option<PathBuf>) -> Result<PathBuf, CliError> {
    pick(
        flag,
        std::env::var_os(ENV_VAR),
        dirs::data_local_dir().map(|dir| dir.join(APP_FOLDER)),
    )
}

fn pick(
    flag: Option<PathBuf>,
    env: Option<OsString>,
    default: Option<PathBuf>,
) -> Result<PathBuf, CliError> {
    if let Some(flag) = flag {
        return Ok(flag);
    }
    if let Some(value) = env.filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(value));
    }
    default.ok_or_else(|| {
        CliError::Input(format!(
            "cannot find the default data directory on this system; pass --data-dir or set {ENV_VAR}"
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flag_beats_the_environment_beats_the_default() {
        let default = Some(PathBuf::from("/default"));
        assert_eq!(
            pick(Some("/flag".into()), Some("/env".into()), default.clone()).unwrap(),
            PathBuf::from("/flag")
        );
        assert_eq!(
            pick(None, Some("/env".into()), default.clone()).unwrap(),
            PathBuf::from("/env")
        );
        assert_eq!(
            pick(None, Some("".into()), default.clone()).unwrap(),
            PathBuf::from("/default")
        );
        assert_eq!(
            pick(None, None, default).unwrap(),
            PathBuf::from("/default")
        );
    }

    #[test]
    fn no_default_is_an_input_error() {
        assert!(matches!(pick(None, None, None), Err(CliError::Input(_))));
    }
}
