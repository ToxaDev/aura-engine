//! The interface's way to aura-songname: lines of text (file names, pasted
//! titles, typed queries) to artist and title, the junk taken off. See
//! crates/aura-songname/README.md and desktop-app/src/js/songname.js.

use aura_songname::{parse_with, Hints, Parsed};

/// Each line read as a song. `artists`: the library's artists, a hint for
/// which half is the artist ("Pink Floyd Time", "Плакала - KAZKA");
/// `context`: the artist for lines that name none (the folder's, a tag's).
/// Async so a long list does not hold the window's thread.
#[tauri::command]
pub async fn songname_parse(lines: Vec<String>, artists: Option<Vec<String>>, context: Option<String>) -> Vec<Parsed> {
    let hints = Hints::new(artists.unwrap_or_default()).with_context(context.as_deref());
    lines.iter().map(|l| parse_with(l, &hints)).collect()
}
