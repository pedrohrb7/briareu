//! Where the data directory is (spec 3.1): `ORQUESTRA_DATA_DIR`, else Tauri's local data
//! directory for the app, which is `<local data dir>/dev.orquestra.desktop`: the folder the
//! CLI falls back to, so a headless run shows up in the app.

use std::ffi::OsString;
use std::path::PathBuf;

/// The environment variable the desktop app and the CLI both honor.
pub const ENV_VAR: &str = "ORQUESTRA_DATA_DIR";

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
        let default = || Ok::<_, ()>(PathBuf::from("/local/dev.orquestra.desktop"));
        let expected = Ok(PathBuf::from("/local/dev.orquestra.desktop"));
        assert_eq!(resolve(None, default), expected);
        assert_eq!(resolve(Some(OsString::new()), default), expected);
    }

    #[test]
    fn a_failing_default_is_reported() {
        assert_eq!(
            resolve(None, || Err::<PathBuf, _>("no data dir")),
            Err("no data dir")
        );
    }
}
