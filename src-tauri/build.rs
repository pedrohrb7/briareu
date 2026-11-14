use tauri_build::{AppManifest, Attributes};

/// The commands the frontend may call. Each gets an `allow-<name>` permission (dashes) that
/// `capabilities/default.json` must grant; an app command is otherwise open to every window.
const COMMANDS: &[&str] = &[
    "api_call",
    "api_subscribe",
    "api_unsubscribe",
    "pick_directory",
    "notify_user",
    "set_window_theme",
    "open_worktree",
    "open_repository_folder",
];

fn main() {
    if let Err(error) = tauri_build::try_build(
        Attributes::new().app_manifest(AppManifest::new().commands(COMMANDS)),
    ) {
        // A build script reports failure by printing and exiting non-zero.
        eprintln!("{error:#}");
        std::process::exit(1);
    }
}
