// Discovery's catalogue (MusicBrainz, ListenBrainz) asked from here, not from
// the window: `aura_discovery::brainz`, which the streamer shares
// (apps/streamer/src/fetch.rs). Answers and the optional ListenBrainz token
// live in the app's data folder's `brainz`.

use aura_discovery::brainz::{self, Answer, Ask, Brainz, TokenCheck, TokenInfo};

fn hub() -> &'static Brainz {
    brainz::shared(brainz::default_dir)
}

/// One ask of the catalogue: paced, kept, busy answers waited out.
#[tauri::command]
pub async fn brainz_fetch(ask: Ask) -> Result<Answer, String> {
    hub().fetch(ask).await
}

/// Whether a ListenBrainz token is set (its last four characters).
#[tauri::command]
pub fn brainz_token_get() -> TokenInfo {
    hub().token_info()
}

/// Keeps the ListenBrainz token (empty: forgets it).
#[tauri::command]
pub fn brainz_token_set(token: Option<String>) -> Result<TokenInfo, String> {
    hub().set_token(token)
}

/// Asks ListenBrainz whether the token (given, or the kept one) is valid.
#[tauri::command]
pub async fn brainz_token_check(token: Option<String>) -> TokenCheck {
    hub().check_token(token).await
}
