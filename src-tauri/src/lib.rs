//! Orquestra desktop shell. Keeps only window setup, Tauri commands and the event bridge; the
//! orchestration logic lives in `orquestra-core`.

use std::ffi::OsString;

/// Why the desktop app could not start.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error(
        "no graphical display found: DISPLAY and WAYLAND_DISPLAY are unset. \
         Run Orquestra from a desktop session, or over SSH with X11 forwarding (ssh -X)."
    )]
    NoDisplay,
    #[error("the window system failed to start: {0}")]
    Tauri(#[from] tauri::Error),
}

/// Starts the desktop app and blocks until it quits.
pub fn run() -> Result<(), StartError> {
    if !display_available(|name| std::env::var_os(name)) {
        return Err(StartError::NoDisplay);
    }
    tauri::Builder::default().run(tauri::generate_context!())?;
    Ok(())
}

/// On Linux, GTK needs an X11 or Wayland display and panics deep inside the window library
/// without one (for example in a plain SSH session). Checked up front to fail with a clear
/// message instead. `GDK_BACKEND` counts as configured, since other backends need no display.
fn display_available(var: impl Fn(&str) -> Option<OsString>) -> bool {
    if !cfg!(target_os = "linux") {
        return true;
    }
    ["DISPLAY", "WAYLAND_DISPLAY", "GDK_BACKEND"]
        .iter()
        .any(|name| var(name).is_some_and(|value| !value.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| OsString::from(value))
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn no_display_variables_means_no_display() {
        assert!(!display_available(env(&[])));
        assert!(!display_available(env(&[("DISPLAY", "")])));
    }

    #[test]
    fn x11_wayland_or_an_explicit_backend_is_enough() {
        assert!(display_available(env(&[("DISPLAY", ":0")])));
        assert!(display_available(env(&[("WAYLAND_DISPLAY", "wayland-1")])));
        assert!(display_available(env(&[("GDK_BACKEND", "broadway")])));
    }
}
