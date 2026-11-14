//! The commands of the frontend (spec 8). Pass-throughs: they convert between Tauri and
//! the core's API and hold no logic of their own.

use std::path::{Path, PathBuf};

use briareu_core::api::{
    ApiError, ApiRequest, ApiResponse, OrchestrationDetail, OrchestrationId, StreamMessage,
    SubscribeRequest, SubscriptionId, WorkerId,
};
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State, UserAttentionType, WebviewWindow};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;
use tokio::sync::oneshot;

use crate::desktop::Desktop;
use crate::subscriptions::forward;

#[tauri::command]
pub async fn api_call(
    state: State<'_, Desktop>,
    request: ApiRequest,
) -> Result<ApiResponse, ApiError> {
    state.core().await?.dispatch(request).await
}

/// Starts the window's event stream: everything after `request.from`, then live batches, into
/// `on_message`. Replaces the window's previous subscription.
#[tauri::command]
pub async fn api_subscribe(
    window: WebviewWindow,
    state: State<'_, Desktop>,
    request: SubscribeRequest,
    on_message: Channel<StreamMessage>,
) -> Result<SubscriptionId, ApiError> {
    let subscription = state.core().await?.subscribe(request).await?;
    let id = subscription.id();
    state.subscriptions.start(window.label(), id, async move {
        // Owning the subscription: when this ends, the core's feed task ends with it.
        forward(subscription, move |message| {
            on_message.send(message).is_ok()
        })
        .await;
    });
    Ok(id)
}

#[tauri::command]
pub fn api_unsubscribe(state: State<'_, Desktop>, id: SubscriptionId) {
    state.subscriptions.stop(id);
}

/// A native folder picker, opened from Rust so the frontend needs no dialog permission.
/// `None` when the user cancels.
#[tauri::command]
pub async fn pick_directory(app: AppHandle) -> Option<String> {
    let (tx, rx) = oneshot::channel();
    app.dialog().file().pick_folder(move |picked| {
        let _ = tx.send(picked);
    });
    let picked = rx.await.ok()??;
    picked
        .into_path()
        .ok()
        .map(|path| path.to_string_lossy().into_owned())
}

/// The data directory the core runs on, managed by Tauri once it is resolved. Worktrees live
/// under it, and `open_worktree` opens nothing outside it.
pub struct DataDir(pub PathBuf);

/// Why a worktree was not opened. On the wire `{ code, message }`, like [`ApiError`], so the
/// frontend handles both the same way.
#[derive(Debug, serde::Serialize)]
#[serde(untagged)]
pub enum OpenWorktreeError {
    /// The core could not answer.
    Api(ApiError),
    Refused {
        code: OpenWorktreeCode,
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenWorktreeCode {
    /// The orchestration or worker is unknown, it records no worktree, or the recorded path is
    /// not under the data directory.
    NotFound,
    /// The worktree was recorded but is gone (removed by the clean-up).
    Missing,
    /// The system could not open the folder.
    OpenFailed,
}

impl OpenWorktreeError {
    fn refused(code: OpenWorktreeCode, message: impl Into<String>) -> Self {
        Self::Refused {
            code,
            message: message.into(),
        }
    }
}

impl From<ApiError> for OpenWorktreeError {
    fn from(error: ApiError) -> Self {
        Self::Api(error)
    }
}

/// The worktree path the core recorded: the worker's, or the orchestration's own.
fn recorded_worktree(
    detail: &OrchestrationDetail,
    worker_id: Option<WorkerId>,
) -> Result<&str, OpenWorktreeError> {
    let path = match worker_id {
        Some(id) => detail
            .workers
            .iter()
            .find(|worker| worker.id == id)
            .map(|worker| worker.worktree_path.as_str()),
        None => detail.summary.orchestration_worktree.as_deref(),
    };
    path.filter(|path| !path.is_empty()).ok_or_else(|| {
        OpenWorktreeError::refused(
            OpenWorktreeCode::NotFound,
            "no worktree is recorded for this",
        )
    })
}

/// Checks that `recorded` still exists and, with links resolved, lies under `data_dir`;
/// returns the resolved path. A path outside the data directory is refused as unknown, not
/// described.
fn checked_worktree(recorded: &str, data_dir: &Path) -> Result<PathBuf, OpenWorktreeError> {
    let path = match Path::new(recorded).canonicalize() {
        Ok(path) => path,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(OpenWorktreeError::refused(
                OpenWorktreeCode::Missing,
                "the worktree was removed",
            ));
        }
        Err(error) => {
            tracing::warn!(%error, "cannot resolve a recorded worktree");
            return Err(OpenWorktreeError::refused(
                OpenWorktreeCode::NotFound,
                "the worktree cannot be opened",
            ));
        }
    };
    let inside = data_dir
        .canonicalize()
        .is_ok_and(|root| path != root && path.starts_with(&root));
    if !inside {
        tracing::warn!(path = %path.display(), "refused to open a path outside the data directory");
        return Err(OpenWorktreeError::refused(
            OpenWorktreeCode::NotFound,
            "no worktree is recorded for this",
        ));
    }
    if !path.is_dir() {
        return Err(OpenWorktreeError::refused(
            OpenWorktreeCode::Missing,
            "the worktree was removed",
        ));
    }
    Ok(path)
}

/// Opens a recorded worktree (a worker's, or the orchestration's own) in the system's file
/// manager. The path comes from the core, never from the frontend, and must exist under the
/// data directory. Opened from Rust, so the frontend needs no opener permission.
#[tauri::command]
pub async fn open_worktree(
    app: AppHandle,
    state: State<'_, Desktop>,
    data_dir: State<'_, DataDir>,
    orchestration_id: OrchestrationId,
    worker_id: Option<WorkerId>,
) -> Result<(), OpenWorktreeError> {
    let detail = state
        .core()
        .await?
        .get_orchestration(orchestration_id)
        .await?;
    let recorded = recorded_worktree(&detail, worker_id)?.to_owned();
    let root = data_dir.0.clone();
    let path = tauri::async_runtime::spawn_blocking(move || checked_worktree(&recorded, &root))
        .await
        .map_err(|error| {
            tracing::error!(%error, "worktree check task failed");
            OpenWorktreeError::refused(OpenWorktreeCode::OpenFailed, "cannot open the folder")
        })??;
    app.opener()
        .open_path(path.to_string_lossy(), None::<&str>)
        .map_err(|error| {
            tracing::info!(%error, "cannot open the worktree");
            OpenWorktreeError::refused(OpenWorktreeCode::OpenFailed, "cannot open the folder")
        })
}

/// Checks that the recorded repository path of an orchestration still names a directory and
/// returns it resolved (links followed). Unlike a worktree it lies outside the data directory
/// by design, so the only thing opened is the path the core recorded.
fn checked_repository(recorded: &str) -> Result<PathBuf, OpenWorktreeError> {
    if recorded.is_empty() {
        return Err(OpenWorktreeError::refused(
            OpenWorktreeCode::NotFound,
            "no folder is recorded for this",
        ));
    }
    let path = match Path::new(recorded).canonicalize() {
        Ok(path) => path,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(OpenWorktreeError::refused(
                OpenWorktreeCode::Missing,
                "the folder was removed",
            ));
        }
        Err(error) => {
            tracing::warn!(%error, "cannot resolve a recorded repository folder");
            return Err(OpenWorktreeError::refused(
                OpenWorktreeCode::NotFound,
                "the folder cannot be opened",
            ));
        }
    };
    if !path.is_dir() {
        return Err(OpenWorktreeError::refused(
            OpenWorktreeCode::Missing,
            "the folder was removed",
        ));
    }
    Ok(path)
}

/// Opens the user's folder (the repository path the core recorded for the orchestration) in
/// the system's file manager. The path comes from the core, never from the frontend, and must
/// still be an existing directory. Opened from Rust, so the frontend needs no opener
/// permission.
#[tauri::command]
pub async fn open_repository_folder(
    app: AppHandle,
    state: State<'_, Desktop>,
    orchestration_id: OrchestrationId,
) -> Result<(), OpenWorktreeError> {
    let detail = state
        .core()
        .await?
        .get_orchestration(orchestration_id)
        .await?;
    let recorded = detail.summary.repo_path;
    let path = tauri::async_runtime::spawn_blocking(move || checked_repository(&recorded))
        .await
        .map_err(|error| {
            tracing::error!(%error, "repository folder check task failed");
            OpenWorktreeError::refused(OpenWorktreeCode::OpenFailed, "cannot open the folder")
        })??;
    app.opener()
        .open_path(path.to_string_lossy(), None::<&str>)
        .map_err(|error| {
            tracing::info!(%error, "cannot open the repository folder");
            OpenWorktreeError::refused(OpenWorktreeCode::OpenFailed, "cannot open the folder")
        })
}

/// Longest title and body shown, in characters; the rest is cut.
const NOTIFICATION_TITLE_MAX: usize = 120;
const NOTIFICATION_BODY_MAX: usize = 400;

/// Trims and bounds the texts of a notification. `None` when there is no title to show.
fn notification_text(title: &str, body: &str) -> Option<(String, String)> {
    let title = title.trim();
    if title.is_empty() {
        return None;
    }
    let cut = |text: &str, max: usize| text.trim().chars().take(max).collect::<String>();
    Some((
        cut(title, NOTIFICATION_TITLE_MAX),
        cut(body, NOTIFICATION_BODY_MAX),
    ))
}

/// Tells the user something needs them while the window is in the background: a system
/// notification, plus an "informational" attention request on the main window (a taskbar flash
/// or urgency hint, which also reaches a user on SSH with X11 forwarding). It never focuses the
/// window. Both parts are best effort: with no notification service (the normal case over SSH)
/// a log line is written and the command still succeeds.
#[tauri::command]
pub fn notify_user(app: AppHandle, title: String, body: String) {
    let Some((title, body)) = notification_text(&title, &body) else {
        tracing::debug!("notify_user called without a title: ignored");
        return;
    };
    if let Err(error) = app.notification().builder().title(title).body(body).show() {
        tracing::info!(%error, "no system notification shown (no notification service?)");
    }
    if let Some(window) = app.get_webview_window("main")
        && let Err(error) = window.request_user_attention(Some(UserAttentionType::Informational))
    {
        tracing::info!(%error, "cannot request the user's attention");
    }
}

/// A mode the frontend forces on the native window frame. `None` in the command follows the system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WindowTheme {
    Light,
    Dark,
}

impl From<WindowTheme> for tauri::Theme {
    fn from(theme: WindowTheme) -> Self {
        match theme {
            WindowTheme::Light => tauri::Theme::Light,
            WindowTheme::Dark => tauri::Theme::Dark,
        }
    }
}

/// Sets the theme of the window frame (`None`: the system's; theme plan rule 20), then shows the
/// window if it is still hidden: it starts hidden so that nothing shows before the page has
/// applied the chosen theme (rule 17). Never when the core failed to open: the window then stays
/// hidden behind the error dialog. Best effort: errors are logged, the frontend cannot act on them.
#[tauri::command]
pub fn set_window_theme(
    window: WebviewWindow,
    state: State<'_, Desktop>,
    theme: Option<WindowTheme>,
) {
    if let Err(error) = window.set_theme(theme.map(Into::into)) {
        tracing::info!(%error, "cannot set the window theme");
    }
    if state.opened() {
        show_window(&window);
    }
}

/// Shows the window if it is hidden. Called once the page is themed, or by the startup fallback.
pub fn show_window(window: &WebviewWindow) {
    if window.is_visible().unwrap_or(false) {
        return;
    }
    if let Err(error) = window.show() {
        tracing::warn!(%error, "cannot show the window");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_themes_come_from_the_frontend_in_lowercase() {
        let light: Option<WindowTheme> = serde_json::from_str(r#""light""#).expect("light");
        let dark: Option<WindowTheme> = serde_json::from_str(r#""dark""#).expect("dark");
        let system: Option<WindowTheme> = serde_json::from_str("null").expect("null");
        assert_eq!(light.map(tauri::Theme::from), Some(tauri::Theme::Light));
        assert_eq!(dark.map(tauri::Theme::from), Some(tauri::Theme::Dark));
        assert_eq!(system, None);
        assert!(serde_json::from_str::<Option<WindowTheme>>(r#""dim""#).is_err());
    }

    #[test]
    fn a_worktree_under_the_data_dir_resolves() {
        let data = tempfile::tempdir().expect("tempdir");
        let worktree = data.path().join("worktrees/o/s1");
        std::fs::create_dir_all(&worktree).expect("mkdir");
        let path = checked_worktree(worktree.to_str().expect("utf8"), data.path()).expect("ok");
        assert_eq!(path, worktree.canonicalize().expect("canonical"));
    }

    #[test]
    fn a_path_outside_the_data_dir_is_refused_as_unknown() {
        let data = tempfile::tempdir().expect("tempdir");
        let other = tempfile::tempdir().expect("tempdir");
        for recorded in [other.path(), data.path()] {
            let error = checked_worktree(recorded.to_str().expect("utf8"), data.path())
                .expect_err("outside");
            assert!(matches!(
                error,
                OpenWorktreeError::Refused {
                    code: OpenWorktreeCode::NotFound,
                    ..
                }
            ));
        }
    }

    #[test]
    fn a_dotdot_path_that_leaves_the_data_dir_is_refused() {
        let data = tempfile::tempdir().expect("tempdir");
        let other = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(data.path().join("worktrees")).expect("mkdir");
        let sneaky = data
            .path()
            .join("worktrees/../..")
            .join(other.path().strip_prefix("/").expect("absolute"));
        let error = checked_worktree(sneaky.to_str().expect("utf8"), data.path());
        assert!(error.is_err());
    }

    #[test]
    fn a_recorded_repository_resolves_to_its_canonical_path() {
        let repo = tempfile::tempdir().expect("tempdir");
        let path = checked_repository(repo.path().to_str().expect("utf8")).expect("ok");
        assert_eq!(path, repo.path().canonicalize().expect("canonical"));
    }

    #[test]
    fn a_removed_or_empty_repository_is_refused() {
        let repo = tempfile::tempdir().expect("tempdir");
        let gone = repo.path().join("gone");
        let file = repo.path().join("file");
        std::fs::write(&file, "x").expect("write");
        for (recorded, expected) in [
            (gone.to_str().expect("utf8"), OpenWorktreeCode::Missing),
            (file.to_str().expect("utf8"), OpenWorktreeCode::Missing),
            ("", OpenWorktreeCode::NotFound),
        ] {
            match checked_repository(recorded) {
                Err(OpenWorktreeError::Refused { code, .. }) => assert_eq!(code, expected),
                other => panic!("expected a refusal for {recorded:?}, got {other:?}"),
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_data_dir_is_refused() {
        let data = tempfile::tempdir().expect("tempdir");
        let other = tempfile::tempdir().expect("tempdir");
        let link = data.path().join("worktrees-link");
        std::os::unix::fs::symlink(other.path(), &link).expect("symlink");
        let error = checked_worktree(link.to_str().expect("utf8"), data.path())
            .expect_err("escapes through a link");
        assert!(matches!(
            error,
            OpenWorktreeError::Refused {
                code: OpenWorktreeCode::NotFound,
                ..
            }
        ));
    }

    #[test]
    fn a_removed_worktree_is_reported_missing() {
        let data = tempfile::tempdir().expect("tempdir");
        let gone = data.path().join("worktrees/o/gone");
        let error = checked_worktree(gone.to_str().expect("utf8"), data.path()).expect_err("gone");
        assert!(matches!(
            error,
            OpenWorktreeError::Refused {
                code: OpenWorktreeCode::Missing,
                ..
            }
        ));
    }

    #[test]
    fn errors_serialize_with_a_snake_case_code() {
        let error = OpenWorktreeError::refused(OpenWorktreeCode::Missing, "gone");
        let json = serde_json::to_value(&error).expect("json");
        assert_eq!(json["code"], "missing");
        assert_eq!(json["message"], "gone");
    }

    #[test]
    fn a_notification_needs_a_title() {
        assert_eq!(notification_text("  ", "body"), None);
        assert_eq!(
            notification_text(" Plan ready ", " Review it "),
            Some(("Plan ready".to_owned(), "Review it".to_owned()))
        );
    }

    #[test]
    fn long_notification_texts_are_cut_on_characters() {
        let (title, body) =
            notification_text(&"é".repeat(500), &"ü".repeat(1000)).expect("has a title");
        assert_eq!(title.chars().count(), NOTIFICATION_TITLE_MAX);
        assert_eq!(body.chars().count(), NOTIFICATION_BODY_MAX);
    }
}
