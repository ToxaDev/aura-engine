//! Discovery's fetching, one copy for the app (Tauri commands in
//! `desktop-app/src-tauri/src/courier.rs`, `library_import.rs`) and the
//! streamer (`apps/streamer/src/fetch.rs`): each passes its own way of
//! sending events and its own music folders. `brainz` asks MusicBrainz and
//! ListenBrainz for Discovery's catalogue, paced and kept on disk.

pub mod brainz;
pub mod courier;
pub mod import;
pub mod queue;
