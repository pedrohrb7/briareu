//! The commands of the frontend (spec 8). Pass-throughs: they convert between Tauri and
//! the core's API and hold no logic of their own.

use briareu_core::api::{
    ApiError, ApiRequest, ApiResponse, StreamMessage, SubscribeRequest, SubscriptionId,
};
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State, UserAttentionType, WebviewWindow};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_notification::NotificationExt;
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
