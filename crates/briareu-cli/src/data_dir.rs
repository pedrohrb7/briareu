//! Where the data directory is (spec 3.1): `--data-dir`, else `BRIAREU_DATA_DIR`, else the
//! desktop app's folder, so a headless run shows up in the app.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::error::CliError;

/// The environment variable the desktop app and the CLI both honor.
pub const ENV_VAR: &str = "BRIAREU_DATA_DIR";

/// The environment variable that moves the folder of the workers' private temporary folders
/// (`TMPDIR`), honored by the desktop app and the CLI.
pub const TMP_ROOT_ENV_VAR: &str = "BRIAREU_TMP_ROOT";

/// The folder name the desktop app uses under the local data directory.
const APP_FOLDER: &str = "dev.briareu.desktop";

/// Resolves the directory from the process environment.
pub fn resolve(flag: Option<PathBuf>) -> Result<PathBuf, CliError> {
    pick(
        flag,
        std::env::var_os(ENV_VAR),
        dirs::data_local_dir().map(|dir| dir.join(APP_FOLDER)),
    )
}

/// The temporary root from the process environment: `None` (the core's default) when the
/// variable is unset or empty. Unlike the data directory it must be absolute, because every
/// child process resolves `TMPDIR` from its own working directory.
pub fn resolve_tmp_root() -> Result<Option<PathBuf>, CliError> {
    pick_tmp_root(std::env::var_os(TMP_ROOT_ENV_VAR))
}

fn pick_tmp_root(env: Option<OsString>) -> Result<Option<PathBuf>, CliError> {
    let Some(value) = env.filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let path = PathBuf::from(value);
    if !path.is_absolute() {
        return Err(CliError::Input(format!(
            "{TMP_ROOT_ENV_VAR} must be an absolute path, got `{}`",
            path.display()
        )));
    }
    Ok(Some(path))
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
    fn the_tmp_root_variable_beats_the_default_and_empty_counts_as_unset() {
        assert_eq!(
            pick_tmp_root(Some("/var/tmp/briareu".into())).unwrap(),
            Some(PathBuf::from("/var/tmp/briareu"))
        );
        assert_eq!(pick_tmp_root(Some("".into())).unwrap(), None);
        assert_eq!(pick_tmp_root(None).unwrap(), None);
    }

    #[test]
    fn a_relative_tmp_root_is_an_input_error_naming_the_variable() {
        let error = pick_tmp_root(Some("relative/tmp".into())).unwrap_err();
        assert!(matches!(&error, CliError::Input(text) if text.contains("BRIAREU_TMP_ROOT")));
    }

    #[test]
    fn no_default_is_an_input_error() {
        assert!(matches!(pick(None, None, None), Err(CliError::Input(_))));
    }
}
