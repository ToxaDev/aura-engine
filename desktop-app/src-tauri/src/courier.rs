// Aura Courier for Discovery (docs/20-aura-courier.md): the Tauri commands
// over `aura_discovery::courier`, which the streamer shares
// (apps/streamer/src/fetch.rs). Events go to the app's window.

use std::sync::Arc;

use aura_discovery::courier::{self as hub, CourierInfo, Emit, FetchResult, NetHistory, Partial, WaitResult};
pub use aura_discovery::courier::CourierState;
use tauri::{Emitter, State};

/// The module in the app's data folder's `courier`.
pub fn state() -> Arc<CourierState> {
    Arc::new(CourierState::new(|| crate::app_dir::root().map(|r| r.join("courier"))))
}

fn to_window(app: &tauri::AppHandle) -> Emit {
    let app = app.clone();
    Arc::new(move |name: &str, payload| {
        let _ = app.emit(name, payload);
    })
}

/// Where Courier stands, without starting or installing anything.
#[tauri::command]
pub async fn courier_info(state: State<'_, Arc<CourierState>>) -> Result<CourierInfo, String> {
    hub::courier_info(&state).await
}

/// The NET badge's port light and peer counts (see `hub::CourierLink`).
#[tauri::command]
pub async fn courier_link(state: State<'_, Arc<CourierState>>) -> Result<hub::CourierLink, String> {
    hub::courier_link(&state).await
}

/// Starts the service and signs in with the saved account.
#[tauri::command]
pub async fn courier_init(app: tauri::AppHandle, state: State<'_, Arc<CourierState>>, install: Option<bool>) -> Result<CourierInfo, String> {
    hub::courier_init(&to_window(&app), &state, install).await
}

/// Signs in to Soulseek (a new name registers it).
#[tauri::command]
pub async fn courier_sign_in(app: tauri::AppHandle, state: State<'_, Arc<CourierState>>, name: String, pass: String) -> Result<CourierInfo, String> {
    hub::courier_sign_in(&to_window(&app), &state, name, pass).await
}

/// Signs out and forgets the saved account.
#[tauri::command]
pub async fn courier_sign_out(state: State<'_, Arc<CourierState>>) -> Result<CourierInfo, String> {
    hub::courier_sign_out(&state).await
}

/// The folder downloads go to (None or empty: the module's own).
#[tauri::command]
pub async fn courier_set_downloads_dir(state: State<'_, Arc<CourierState>>, dir: Option<String>) -> Result<CourierInfo, String> {
    hub::courier_set_downloads_dir(&state, dir).await
}

/// The folders shared with the Soulseek network (empty: nothing shared).
#[tauri::command]
pub async fn courier_set_shared(state: State<'_, Arc<CourierState>>, dirs: Vec<String>) -> Result<(), String> {
    hub::courier_set_shared(&state, dirs).await
}

/// Finds a track and starts fetching the best copy.
#[tauri::command]
pub async fn courier_fetch(
    app: tauri::AppHandle,
    state: State<'_, Arc<CourierState>>,
    query: String,
    artist: Option<String>,
    album: Option<String>,
    title: Option<String>,
    need: Option<String>,
    resume: Option<hub::Resume>,
    take: Option<String>,
    better_than: Option<hub::BetterThan>,
) -> Result<FetchResult, String> {
    hub::courier_fetch(&to_window(&app), &state, query, artist, album, title, need, resume, take, better_than).await
}

/// Waits for a started download to end, with `courier-progress` events.
#[tauri::command]
pub async fn courier_wait(app: tauri::AppHandle, state: State<'_, Arc<CourierState>>, id: String) -> Result<WaitResult, String> {
    hub::courier_wait(&to_window(&app), &state, id).await
}

/// Cancels a started download.
#[tauri::command]
pub async fn courier_cancel(state: State<'_, Arc<CourierState>>, id: String) -> Result<(), String> {
    hub::courier_cancel(&state, id).await
}

/// A download as it lands, and the address it plays at while it grows.
#[tauri::command]
pub async fn courier_partial(state: State<'_, Arc<CourierState>>, id: String) -> Result<Partial, String> {
    hub::courier_partial(&state, id).await
}

/// The traffic so far, for the load window when it opens.
#[tauri::command]
pub fn courier_net(state: State<'_, Arc<CourierState>>) -> NetHistory {
    hub::courier_net(&state)
}

/// The download queue (`aura_discovery::queue`): kept and run here, so it
/// goes on with the page closed. Started once the app is up.
pub fn start_queue(app: &tauri::AppHandle) {
    use tauri::Manager;
    let Some(c) = app.try_state::<Arc<CourierState>>().map(|s| s.inner().clone()) else { return };
    let q = aura_discovery::queue::shared(|| c.queue_file(""));
    q.start(aura_discovery::queue::Host {
        courier: c,
        emit: to_window(app),
        spawn: Arc::new(|f| {
            tauri::async_runtime::spawn(f);
        }),
        roots: Arc::new(|| crate::library_commands::lib().roots()),
        downloads_only: false,
        // The bin on a thread of its own (the shell's COM apartment, as the library's Delete).
        to_bin: Arc::new(|p: &std::path::Path| {
            std::thread::scope(|sc| sc.spawn(|| aura_core::filters_dl::storage::to_recycle_bin(p)).join()).unwrap_or_else(|_| Err("The Recycle Bin failed.".into()))
        }),
        same: Arc::new(|a: &str, b: &str| aura_core::library::same_recording(&crate::library_commands::lib().index, a, b).map(|s| s.0)),
        arrived: Arc::new(|from: &str, to: &str| {
            let l = crate::library_commands::lib();
            if !from.is_empty() {
                let _ = l.command("lib_moved", serde_json::json!({ "pairs": [[from, to]] }));
            }
            let _ = l.command("lib_rescan", serde_json::json!({}));
        }),
    });
}

/// The download queue's commands: `dlq_list`, `dlq_add {items}`, `dlq_pause {id}`…
#[tauri::command]
pub fn dlq_call(state: State<'_, Arc<CourierState>>, cmd: String, args: serde_json::Value) -> Result<serde_json::Value, String> {
    let c = state.inner().clone();
    aura_discovery::queue::shared(|| c.queue_file("")).command(&cmd, &args)
}
