//! Briareu desktop shell. Keeps only window setup, Tauri commands and the event bridge; the
//! orchestration logic lives in `briareu-core`.

mod commands;
mod data_dir;
mod desktop;
mod logging;
mod messages;
mod subscriptions;

use std::ffi::OsString;

use briareu_core::api::{Briareu, CoreConfig};
use tauri::{App, AppHandle, Manager, RunEvent, Window, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tokio::sync::oneshot;

use self::desktop::Desktop;

/// Exit code when the core could not be opened.
const EXIT_OPEN_FAILED: i32 = 1;

/// Why the desktop app could not start.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error(
        "no graphical display found: DISPLAY and WAYLAND_DISPLAY are unset. \
         Run Briareu from a desktop session, or over SSH with X11 forwarding (ssh -X)."
    )]
    NoDisplay,
    #[error("the window system failed to start: {0}")]
    Tauri(#[from] tauri::Error),
}

/// Starts the desktop app and blocks until it quits. Returns the process exit code: 0 after a
/// normal quit, non-zero when the core could not be opened.
pub fn run() -> Result<i32, StartError> {
    if !display_available(|name| std::env::var_os(name)) {
        return Err(StartError::NoDisplay);
    }
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            commands::api_call,
            commands::api_subscribe,
            commands::api_unsubscribe,
            commands::pick_directory,
            commands::notify_user,
            commands::set_window_theme,
            commands::open_worktree,
            commands::open_repository_folder,
        ])
        .setup(|app| {
            #[cfg(unix)]
            watch_signals(app.handle().clone());
            setup(app);
            Ok(())
        })
        .on_window_event(window_event)
        .build(tauri::generate_context!())?;
    Ok(app.run_return(run_event))
}

/// Keeps the log writer alive for the whole run.
struct LogGuard(#[allow(dead_code)] tracing_appender::non_blocking::WorkerGuard);

/// Opens the core. Failure is not an error of the setup hook (Tauri would print it and leave
/// no window explanation): the user gets a dialog, then the app exits non-zero.
fn setup(app: &mut App) {
    let data_dir = match data_dir::resolve(std::env::var_os(data_dir::ENV_VAR), || {
        app.path().app_local_data_dir()
    }) {
        Ok(dir) => dir,
        Err(error) => {
            app.manage(Desktop::new(None));
            fail_startup(
                app.handle(),
                &format!("Briareu cannot find a place to keep its data.\n\n{error}"),
            );
            return;
        }
    };

    let temp_root = match data_dir::resolve_tmp_root(std::env::var_os(data_dir::TMP_ROOT_ENV_VAR)) {
        Ok(root) => root,
        Err(error) => {
            app.manage(Desktop::new(None));
            fail_startup(app.handle(), &format!("Briareu cannot start.\n\n{error}"));
            return;
        }
    };
    // `open_worktree` opens only paths under this folder.
    app.manage(commands::DataDir(data_dir.clone()));

    let filter = std::env::var(logging::ENV_VAR).ok();
    match logging::init(&data_dir, filter.as_deref()) {
        Ok(guard) => {
            app.manage(LogGuard(guard));
        }
        Err(error) => eprintln!("briareu: logging is off: {error}"),
    }
    tracing::info!(data_dir = %data_dir.display(), "starting");

    let runtime = tauri::async_runtime::handle().inner().clone();
    let mut config = CoreConfig::new(&data_dir);
    if let Some(root) = temp_root {
        config.temp_root = root;
    }
    config.claude_config_dir =
        match claude_config_dir(std::env::var_os("CLAUDE_CONFIG_DIR"), std::env::home_dir()) {
            Ok(dir) => dir,
            Err(error) => {
                app.manage(Desktop::new(None));
                fail_startup(app.handle(), &format!("Briareu cannot start.\n\n{error}"));
                return;
            }
        };
    match tauri::async_runtime::block_on(Briareu::open(config, runtime)) {
        Ok(core) => {
            app.manage(Desktop::new(Some(core)));
            show_window_later(app.handle().clone());
        }
        Err(error) => {
            tracing::error!(%error, "cannot open the core");
            app.manage(Desktop::new(None));
            let hint = format!("Details: {}", data_dir.join("logs").display());
            fail_startup(
                app.handle(),
                &messages::open_failed(&data_dir, &error, &hint),
            );
        }
    }
}

/// The user's Claude Code folder: `CLAUDE_CONFIG_DIR` when set and not empty, else
/// `<home>/.claude`; `None` when neither is known. The core never reads the environment. A
/// relative `CLAUDE_CONFIG_DIR` is refused, like `BRIAREU_TMP_ROOT`: the agent resolves it from
/// its own working directory (a worktree), not from this process's.
fn claude_config_dir(
    env: Option<std::ffi::OsString>,
    home: Option<std::path::PathBuf>,
) -> Result<Option<std::path::PathBuf>, String> {
    match env.filter(|value| !value.is_empty()) {
        Some(value) => {
            let path = std::path::PathBuf::from(value);
            if path.is_absolute() {
                Ok(Some(path))
            } else {
                Err(format!(
                    "CLAUDE_CONFIG_DIR must be an absolute path, got `{}`",
                    path.display()
                ))
            }
        }
        None => Ok(home.map(|home| home.join(".claude"))),
    }
}

/// How long the window may stay hidden at startup if the frontend never shows it.
const SHOW_FALLBACK: std::time::Duration = std::time::Duration::from_secs(3);

/// The window starts hidden and the frontend shows it once the page is themed
/// (`set_window_theme`). If that never happens (a frontend that failed to start), the window is
/// shown anyway after [`SHOW_FALLBACK`], so the app is never invisible.
fn show_window_later(app: AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(SHOW_FALLBACK);
        if let Some(window) = app.get_webview_window("main")
            && !window.is_visible().unwrap_or(true)
        {
            tracing::warn!("the frontend did not show the window; showing it now");
            commands::show_window(&window);
        }
    });
}

/// Shows `message` in a native dialog without blocking the event loop, then exits non-zero.
/// The window is hidden meanwhile: it has nothing to show without a core.
fn fail_startup(app: &AppHandle, message: &str) {
    for window in app.webview_windows().values() {
        let _ = window.hide();
    }
    let handle = app.clone();
    app.dialog()
        .message(message)
        .title(messages::OPEN_FAILED_TITLE)
        .kind(MessageDialogKind::Error)
        .show(move |_| handle.exit(EXIT_OPEN_FAILED));
}

fn window_event(window: &Window, event: &WindowEvent) {
    match event {
        WindowEvent::CloseRequested { api, .. } => {
            // Whether workers run is a database read: decided off the main thread, so the
            // close is always held back first.
            api.prevent_close();
            confirm_then_quit(window.app_handle().clone());
        }
        WindowEvent::Destroyed => {
            if let Some(desktop) = window.try_state::<Desktop>() {
                desktop.subscriptions.stop_window(window.label());
            }
        }
        _ => {}
    }
}

fn run_event(app: &AppHandle, event: RunEvent) {
    match event {
        // A quit the user asked for outside the window (for example Cmd+Q) takes the same
        // confirmation. `app.exit` carries a code and is never held back.
        RunEvent::ExitRequested {
            api, code: None, ..
        } => {
            api.prevent_exit();
            confirm_then_quit(app.clone());
        }
        // The last chance: stops workers (they end `interrupted`) and releases the data
        // directory. A no-op when the quit flow already did it.
        RunEvent::Exit => {
            if let Some(desktop) = app.try_state::<Desktop>() {
                tauri::async_runtime::block_on(desktop.shutdown());
            }
        }
        _ => {}
    }
}

/// Quits after confirmation when workers are active, at once when none are. Never blocks the
/// calling (main) thread.
fn confirm_then_quit(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let Some(desktop) = app.try_state::<Desktop>() else {
            app.exit(0);
            return;
        };
        if !desktop.begin_asking() {
            return;
        }
        let quit = quit_allowed(&app, &desktop).await;
        desktop.end_asking();
        if quit {
            desktop.shutdown().await;
            app.exit(0);
        }
    });
}

/// SIGTERM, SIGINT and SIGHUP (a `kill`, Ctrl-C in the terminal that started the app, the end of
/// the session) would otherwise end the process without `RunEvent::Exit`, leaving the workers
/// running in their own process groups. They take the quit path without the confirmation: the
/// workers are stopped (they end `interrupted`), then the app exits with 128 plus the signal
/// number. A second signal while the workers stop exits at once.
#[cfg(unix)]
fn watch_signals(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut signals = Signals::new();
        let first = signals.next().await;
        let code = 128 + first;
        tracing::info!(signal = first, "signal received: stopping the workers");
        let stop = async {
            if let Some(desktop) = app.try_state::<Desktop>() {
                desktop.shutdown().await;
            }
        };
        tokio::select! {
            () = stop => app.exit(code),
            again = signals.next() => {
                tracing::warn!(signal = again, "second signal: exiting at once");
                std::process::exit(code);
            }
        }
    });
}

/// The watched signals. One that cannot be watched is logged and never fires.
#[cfg(unix)]
struct Signals {
    terminate: Option<tokio::signal::unix::Signal>,
    interrupt: Option<tokio::signal::unix::Signal>,
    hangup: Option<tokio::signal::unix::Signal>,
}

#[cfg(unix)]
impl Signals {
    fn new() -> Self {
        use tokio::signal::unix::SignalKind;
        Self {
            terminate: Self::watch(SignalKind::terminate()),
            interrupt: Self::watch(SignalKind::interrupt()),
            hangup: Self::watch(SignalKind::hangup()),
        }
    }

    fn watch(kind: tokio::signal::unix::SignalKind) -> Option<tokio::signal::unix::Signal> {
        tokio::signal::unix::signal(kind)
            .inspect_err(|error| {
                tracing::warn!(%error, signal = kind.as_raw_value(), "cannot watch a signal");
            })
            .ok()
    }

    /// The raw number of the next signal received.
    async fn next(&mut self) -> i32 {
        use tokio::signal::unix::SignalKind;
        tokio::select! {
            Some(()) = Self::recv(self.terminate.as_mut()) => SignalKind::terminate().as_raw_value(),
            Some(()) = Self::recv(self.interrupt.as_mut()) => SignalKind::interrupt().as_raw_value(),
            Some(()) = Self::recv(self.hangup.as_mut()) => SignalKind::hangup().as_raw_value(),
            // Every stream ended: the runtime is shutting down, nothing more will arrive.
            else => std::future::pending().await,
        }
    }

    /// Pending forever for a signal that is not watched.
    async fn recv(signal: Option<&mut tokio::signal::unix::Signal>) -> Option<()> {
        match signal {
            Some(signal) => signal.recv().await,
            None => std::future::pending().await,
        }
    }
}

/// Whether the user may quit: no active worker, or they confirmed stopping them.
async fn quit_allowed(app: &AppHandle, desktop: &Desktop) -> bool {
    let prompt = match desktop.running().await {
        Ok(running) if running.is_idle() => return true,
        Ok(running) => messages::quit_prompt(running.leader, running.workers),
        // No core means nothing to stop.
        Err(error) if error.code == briareu_core::api::ApiErrorCode::ShuttingDown => {
            return true;
        }
        Err(error) => {
            tracing::warn!(%error, "cannot count the running workers");
            messages::QUIT_PROMPT_UNKNOWN.to_owned()
        }
    };
    let (tx, rx) = oneshot::channel();
    app.dialog()
        .message(prompt)
        .title(messages::QUIT_TITLE)
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            messages::QUIT_CONFIRM.to_owned(),
            messages::QUIT_CANCEL.to_owned(),
        ))
        .show(move |confirmed| {
            let _ = tx.send(confirmed);
        });
    rx.await.unwrap_or(false)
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
    fn the_claude_folder_is_the_variable_else_the_home_folder() {
        let home = Some(std::path::PathBuf::from("/home/user"));
        assert_eq!(
            claude_config_dir(Some("/cfg".into()), home.clone()),
            Ok(Some(std::path::PathBuf::from("/cfg")))
        );
        for unset in [None, Some(OsString::new())] {
            assert_eq!(
                claude_config_dir(unset, home.clone()),
                Ok(Some(std::path::PathBuf::from("/home/user/.claude")))
            );
        }
        assert_eq!(claude_config_dir(None, None), Ok(None));
    }

    #[test]
    fn a_relative_claude_config_dir_is_refused() {
        let error = claude_config_dir(Some("rel/cfg".into()), None).expect_err("relative");
        assert!(error.contains("CLAUDE_CONFIG_DIR must be an absolute path"));
        assert!(error.contains("rel/cfg"));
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
