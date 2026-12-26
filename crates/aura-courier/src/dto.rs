//! The JSON slskd sends and takes (`/api/v0`), as far as this crate reads it.
//!
//! slskd serializes in camelCase, writes enums as strings ("Completed,
//! Succeeded" for a flags value) and leaves out null fields, so everything
//! that may be missing is an `Option` or has a default.

use serde::{Deserialize, Serialize};

/// `POST /searches` body.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SearchRequest<'a> {
    pub search_text: &'a str,
    /// Milliseconds (Soulseek.NET's unit); slskd's floor is 5.
    pub search_timeout: u64,
    pub response_limit: u32,
    pub file_limit: u32,
}

/// A search, from `POST /searches` and `GET /searches/{id}`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Search {
    pub id: String,
    #[serde(default)]
    pub is_complete: bool,
}

/// One peer's answer to a search (`GET /searches/{id}/responses`).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SearchResponse {
    pub username: String,
    #[serde(default)]
    pub files: Vec<SearchFile>,
    #[serde(default)]
    pub has_free_upload_slot: bool,
    #[serde(default)]
    pub queue_length: i64,
    /// Bytes per second, as the peer reports it.
    #[serde(default)]
    pub upload_speed: i64,
}

/// One file in a peer's answer.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SearchFile {
    /// The peer's full path, Windows-style (`@@abcde\Music\Artist\Album\01 Track.flac`).
    pub filename: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub extension: Option<String>,
    /// kbps.
    #[serde(default)]
    pub bit_rate: Option<u32>,
    #[serde(default)]
    pub bit_depth: Option<u32>,
    /// Hz.
    #[serde(default)]
    pub sample_rate: Option<u32>,
    /// Seconds.
    #[serde(default)]
    pub length: Option<u32>,
    #[serde(default)]
    pub is_locked: bool,
}

/// `POST /transfers/downloads/{username}` body item.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QueueDownloadRequest<'a> {
    pub filename: &'a str,
    pub size: u64,
}

/// `POST /transfers/downloads/{username}` answer (201).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EnqueueResponse {
    #[serde(default)]
    pub enqueued: Vec<Transfer>,
    /// slskd writes these as `(Filename, Message)` tuples, which reach JSON
    /// in a shape that has changed between versions: only their count is read.
    #[serde(default)]
    pub failed: Vec<serde_json::Value>,
}

/// A download, from `GET /transfers/downloads/{username}/{id}`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Transfer {
    pub id: String,
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub bytes_transferred: u64,
    /// Bytes per second.
    #[serde(default)]
    pub average_speed: f64,
    #[serde(default)]
    pub percent_complete: f64,
    #[serde(default)]
    pub place_in_queue: Option<i64>,
    #[serde(default)]
    pub exception: Option<String>,
    /// slskd's attempts at it (it retries a peer it could not reach).
    #[serde(default)]
    pub attempts: u32,
    /// Taken off slskd's list (it is still answered for by id).
    #[serde(default)]
    pub removed: bool,
}

/// `POST /session` body.
#[derive(Debug, Serialize)]
pub(crate) struct LoginRequest<'a> {
    pub username: &'a str,
    pub password: &'a str,
}

/// `POST /session` answer.
#[derive(Debug, Deserialize)]
pub(crate) struct TokenResponse {
    pub token: String,
}

/// `GET /server`: the link to the Soulseek server.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ServerState {
    #[serde(default)]
    pub is_connected: bool,
    #[serde(default)]
    pub is_logged_in: bool,
    /// Soulseek.NET's states, e.g. "Connected, LoggedIn" or "Disconnecting".
    #[serde(default)]
    pub state: String,
}
