//! A track into the library (Discovery): `aura_discovery::import`, into the
//! app's own music folders.

use aura_discovery::import::{import_track, replace_track, ImportAsk, Imported, ReplaceAsk, Replaced};

/// The track into the library; any finished file on this computer may be
/// copied in (the app's own page asks).
#[tauri::command]
pub async fn lib_import_track(ask: ImportAsk) -> Result<Imported, String> {
    let roots = crate::library_commands::lib().roots();
    import_track(ask, &roots, &|_| true).await
}

/// Upgrade: the better copy Soulseek downloaded in the old file's place, the
/// old file to the Recycle Bin (`.aura-replaced` of its music folder when the
/// bin will not take it).
#[tauri::command]
pub async fn lib_replace_track(ask: ReplaceAsk) -> Result<Replaced, String> {
    let roots = crate::library_commands::lib().roots();
    // The bin on a thread of its own (the shell's COM apartment, as the library's Delete).
    let to_bin = |p: &std::path::Path| {
        std::thread::scope(|sc| sc.spawn(|| aura_core::filters_dl::storage::to_recycle_bin(p)).join()).unwrap_or_else(|_| Err("The Recycle Bin failed.".into()))
    };
    replace_track(ask, &roots, &|_| true, &to_bin).await
}
