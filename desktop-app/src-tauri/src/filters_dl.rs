//! The radio filter's commands: the work is in the engine
//! (`aura_core::filters_dl`), shared with the streamer; the app lends it the
//! updater's lock (`hooks`).

pub use aura_core::filters_dl::{in_flight, status_json};
use aura_core::filters_dl as dl;

/// Hands the engine what only the app knows. Called once at start.
pub fn hooks() {
    dl::set_hooks(dl::Hooks {
        unless_installing: |refusal, start| crate::updater::unless_installing(refusal, || start()),
    });
}

/// Make the filters the radio plays, in the background; progress at
/// `/filters/status`.
#[tauri::command]
pub fn filters_make(taps: usize, fs: u32, odd: bool) -> Result<(), String> {
    std::thread::spawn(dl::start_make(taps, fs, odd)?);
    Ok(())
}

/// Stop the making after the step in hand.
#[tauri::command]
pub fn filters_cancel() {
    dl::cancel()
}
