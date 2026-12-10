// Aura Courier for Discovery (docs/20-aura-courier.md): the Tauri commands
// over `aura_discovery::courier`, which the streamer shares
// (apps/streamer/src/fetch.rs). Events go to the app's window.

use std::sync::Arc;

use aura_discovery::courier::{self as hub, CourierInfo, Emit, FetchResult, NetHistory, WaitResult};
pub use aura_discovery::courier::CourierState;
use tauri::{Emitter, State};

/// The module in the app's data folder's `courier`.
pub fn state() -> CourierState {
    CourierState::new(|| crate::app_dir::root().map(|r| r.join("courier")))
}

fn to_window(app: &tauri::AppHandle) -> Emit {
    let app = app.clone();
    Arc::new(move |name: &str, payload| {
        let _ = app.emit(name, payload);
    })
}

/// Where Courier stands, without starting or installing anything.
#[tauri::command]
pub async fn courier_info(state: State<'_, CourierState>) -> Result<CourierInfo, String> {
    hub::courier_info(&state).await
}

/// Starts the service and signs in with the saved account.
#[tauri::command]
pub async fn courier_init(app: tauri::AppHandle, state: State<'_, CourierState>, install: Option<bool>) -> Result<CourierInfo, String> {
    hub::courier_init(&to_window(&app), &state, install).await
}

/// Signs in to Soulseek (a new name registers it).
#[tauri::command]
pub async fn courier_sign_in(app: tauri::AppHandle, state: State<'_, CourierState>, name: String, pass: String) -> Result<CourierInfo, String> {
    hub::courier_sign_in(&to_window(&app), &state, name, pass).await
}

/// Signs out and forgets the saved account.
#[tauri::command]
pub async fn courier_sign_out(state: State<'_, CourierState>) -> Result<CourierInfo, String> {
    hub::courier_sign_out(&state).await
}

/// The folder downloads go to (None or empty: the module's own).
#[tauri::command]
pub async fn courier_set_downloads_dir(state: State<'_, CourierState>, dir: Option<String>) -> Result<CourierInfo, String> {
    hub::courier_set_downloads_dir(&state, dir).await
}

/// The folders shared with the Soulseek network (empty: nothing shared).
#[tauri::command]
pub async fn courier_set_shared(state: State<'_, CourierState>, dirs: Vec<String>) -> Result<(), String> {
    hub::courier_set_shared(&state, dirs).await
}

/// Finds a track and starts fetching the best copy.
#[tauri::command]
pub async fn courier_fetch(
    app: tauri::AppHandle,
    state: State<'_, CourierState>,
    query: String,
    artist: Option<String>,
    album: Option<String>,
    title: Option<String>,
) -> Result<FetchResult, String> {
    hub::courier_fetch(&to_window(&app), &state, query, artist, album, title).await
}

/// Waits for a started download to end, with `courier-progress` events.
#[tauri::command]
pub async fn courier_wait(app: tauri::AppHandle, state: State<'_, CourierState>, id: String) -> Result<WaitResult, String> {
    hub::courier_wait(&to_window(&app), &state, id).await
}

/// Cancels a started download.
#[tauri::command]
pub async fn courier_cancel(state: State<'_, CourierState>, id: String) -> Result<(), String> {
    hub::courier_cancel(&state, id).await
}

/// The traffic so far, for the load window when it opens.
#[tauri::command]
pub fn courier_net(state: State<'_, CourierState>) -> NetHistory {
    hub::courier_net(&state)
}
