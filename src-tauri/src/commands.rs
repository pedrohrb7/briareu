//! The four commands of the frontend (spec 8). Pass-throughs: they convert between Tauri and
//! the core's API and hold no logic of their own.

use orquestra_core::api::{
    ApiError, ApiRequest, ApiResponse, StreamMessage, SubscribeRequest, SubscriptionId,
};
use tauri::ipc::Channel;
use tauri::{AppHandle, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;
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
