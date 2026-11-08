//! The texts the shell shows in native dialogs. They are written for a person: what happened
//! and what to do, never a debug dump.

use std::path::Path;

use orquestra_core::api::OpenError;

/// Title of the dialog shown when the core cannot open.
pub const OPEN_FAILED_TITLE: &str = "Orquestra cannot start";

/// Title of the quit confirmation.
pub const QUIT_TITLE: &str = "Quit Orquestra?";

/// Button texts of the quit confirmation.
pub const QUIT_CONFIRM: &str = "Quit and stop";
pub const QUIT_CANCEL: &str = "Keep open";

/// Why the core could not open `data_dir`, and what to do about it.
pub fn open_failed(data_dir: &Path, error: &OpenError, log_file_hint: &str) -> String {
    let dir = data_dir.display();
    match error {
        OpenError::AlreadyRunning { .. } => format!(
            "Another Orquestra, the desktop app or the orquestra command line, is already using \
             this data folder:\n\n{dir}\n\nClose it (or wait for its run to finish), then start \
             Orquestra again."
        ),
        OpenError::SchemaTooNew { .. } => format!(
            "The data in {dir} was written by a newer version of Orquestra. Update Orquestra to \
             open it."
        ),
        other => format!(
            "Orquestra could not open its data folder:\n\n{dir}\n\n{other}\n\n{log_file_hint}"
        ),
    }
}

/// The confirmation shown when quitting would stop the leader (`leader`) and `workers` workers.
pub fn quit_prompt(leader: bool, workers: u32) -> String {
    match (leader, workers) {
        (true, 0) => "The leader is running. Quit and stop it?".to_owned(),
        (true, 1) => "The leader and 1 worker are running. Quit and stop them?".to_owned(),
        (true, n) => format!("The leader and {n} workers are running. Quit and stop them?"),
        (false, 1) => "1 worker is running. Quit and stop it?".to_owned(),
        (false, n) => format!("{n} workers are running. Quit and stop them?"),
    }
}

/// Shown when the number of running workers could not be read.
pub const QUIT_PROMPT_UNKNOWN: &str = "Orquestra could not check whether workers are running. \
     Quit anyway? Any running worker will be stopped.";

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn the_quit_prompt_names_how_many_workers_run() {
        assert_eq!(
            quit_prompt(false, 2),
            "2 workers are running. Quit and stop them?"
        );
        assert_eq!(
            quit_prompt(false, 1),
            "1 worker is running. Quit and stop it?"
        );
    }

    #[test]
    fn the_quit_prompt_counts_a_running_leader_with_the_workers() {
        assert_eq!(
            quit_prompt(true, 0),
            "The leader is running. Quit and stop it?"
        );
        assert_eq!(
            quit_prompt(true, 1),
            "The leader and 1 worker are running. Quit and stop them?"
        );
        assert_eq!(
            quit_prompt(true, 2),
            "The leader and 2 workers are running. Quit and stop them?"
        );
    }

    #[test]
    fn a_data_folder_in_use_says_what_to_do() {
        let error = OpenError::AlreadyRunning {
            lock_path: PathBuf::from("/data/orquestra.lock"),
        };
        let text = open_failed(Path::new("/data"), &error, "see the log");
        assert!(text.contains("already using this data folder"));
        assert!(text.contains("/data"));
        assert!(!text.contains("AlreadyRunning"));
        assert!(!text.contains("lock"), "no internals: {text}");
    }

    #[test]
    fn other_failures_carry_the_reason_and_the_log_hint() {
        let error = OpenError::Io {
            context: "creating the data directory",
            source: std::io::Error::other("disk full"),
        };
        let text = open_failed(Path::new("/data"), &error, "Details: /data/logs");
        assert!(text.contains("creating the data directory: disk full"));
        assert!(text.contains("Details: /data/logs"));
    }
}
