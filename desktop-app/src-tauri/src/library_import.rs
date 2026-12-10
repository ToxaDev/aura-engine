//! A track into the library (Discovery): `aura_discovery::import`, into the
//! app's own music folders.

use aura_discovery::import::{import_track, ImportAsk, Imported};

/// The track into the library; any finished file on this computer may be
/// copied in (the app's own page asks).
#[tauri::command]
pub async fn lib_import_track(ask: ImportAsk) -> Result<Imported, String> {
    let roots = crate::library_commands::lib().roots();
    import_track(ask, &roots, &|_| true).await
}
