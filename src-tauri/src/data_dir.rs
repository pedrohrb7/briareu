//! Where the data directory is (spec 3.1): `BRIAREU_DATA_DIR`, else Tauri's local data
//! directory for the app, which is `<local data dir>/dev.briareu.desktop`: the folder the
//! CLI falls back to, so a headless run shows up in the app.

use std::ffi::OsString;
use std::path::PathBuf;

/// The environment variable the desktop app and the CLI both honor.
pub const ENV_VAR: &str = "BRIAREU_DATA_DIR";

/// The environment variable that moves the folder of the workers' private temporary folders
/// (`TMPDIR`); the CLI honors it too.
pub const TMP_ROOT_ENV_VAR: &str = "BRIAREU_TMP_ROOT";

/// `BRIAREU_TMP_ROOT` is set but cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{TMP_ROOT_ENV_VAR} must be an absolute path, got `{}`", .0.display())]
pub struct RelativeTmpRoot(PathBuf);

/// The temporary root from `env` (the value of [`TMP_ROOT_ENV_VAR`]): `None`, the core's
/// default, when it is unset or empty. It must be absolute, because every child process
/// resolves `TMPDIR` from its own working directory.
pub fn resolve_tmp_root(env: Option<OsString>) -> Result<Option<PathBuf>, RelativeTmpRoot> {
    let Some(value) = env.filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let path = PathBuf::from(value);
    if path.is_absolute() {
        Ok(Some(path))
    } else {
        Err(RelativeTmpRoot(path))
    }
}

/// `env` is the value of [`ENV_VAR`]; an empty one counts as unset. `fallback` is only called
/// when it is needed, so a failure to find the default never hides a valid override.
pub fn resolve<E>(
    env: Option<OsString>,
    fallback: impl FnOnce() -> Result<PathBuf, E>,
) -> Result<PathBuf, E> {
    match env.filter(|value| !value.is_empty()) {
        Some(value) => Ok(PathBuf::from(value)),
        None => fallback(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_environment_beats_the_tauri_default() {
        let dir = resolve::<()>(Some("/env".into()), || {
            panic!("the default must not be looked up when the override is set")
        });
        assert_eq!(dir, Ok(PathBuf::from("/env")));
    }

    #[test]
    fn an_unset_or_empty_variable_uses_the_tauri_default() {
        let default = || Ok::<_, ()>(PathBuf::from("/local/dev.briareu.desktop"));
        let expected = Ok(PathBuf::from("/local/dev.briareu.desktop"));
        assert_eq!(resolve(None, default), expected);
        assert_eq!(resolve(Some(OsString::new()), default), expected);
    }

    #[test]
    fn the_tmp_root_variable_beats_the_default() {
        assert_eq!(
            resolve_tmp_root(Some("/var/tmp/briareu".into())),
            Ok(Some(PathBuf::from("/var/tmp/briareu")))
        );
    }

    #[test]
    fn an_unset_or_empty_tmp_root_is_the_core_default() {
        assert_eq!(resolve_tmp_root(None), Ok(None));
        assert_eq!(resolve_tmp_root(Some(OsString::new())), Ok(None));
    }

    #[test]
    fn a_relative_tmp_root_is_refused_naming_the_variable() {
        let error = resolve_tmp_root(Some("relative/tmp".into())).expect_err("relative");
        assert!(error.to_string().contains("BRIAREU_TMP_ROOT"));
        assert!(error.to_string().contains("relative/tmp"));
    }

    #[test]
    fn a_failing_default_is_reported() {
        assert_eq!(
            resolve(None, || Err::<PathBuf, _>("no data dir")),
            Err("no data dir")
        );
    }
}
