//! The commands of the frontend (spec 8). Pass-throughs: they convert between Tauri and
//! the core's API and hold no logic of their own.

use orquestra_core::api::{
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

#[cfg(test)]
mod tests {
    use super::*;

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
