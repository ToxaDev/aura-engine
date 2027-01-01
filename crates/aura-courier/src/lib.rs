//! # Aura Courier
//!
//! Give it the name of a track; it finds the track on the Soulseek network,
//! picks the copy with the best sound that a peer will actually send, and
//! starts the download. One call:
//!
//! ```no_run
//! # async fn demo() -> Result<(), aura_courier::FetchError> {
//! use aura_courier::{FetchConfig, FetchOutcome, TrackFetcher};
//!
//! let fetcher = TrackFetcher::new(FetchConfig::new("http://localhost:5030").with_api_key("…"))?;
//! match fetcher.fetch("Daft Punk - Get Lucky").await? {
//!     FetchOutcome::Started(dl) => println!("downloading {} ({}) from {}", dl.file_name(), dl.quality, dl.username),
//!     FetchOutcome::NotFound => println!("no such track"),
//!     FetchOutcome::Unavailable { found } => println!("{found} copies, no peer would send one now"),
//! }
//! # Ok(()) }
//! ```
//!
//! Then [`TrackFetcher::status`] or [`TrackFetcher::wait`] follow the download.
//! [`TrackFetcher::search`] and [`TrackFetcher::download`] are the two halves
//! of `fetch`, for a screen that lets the listener choose.
//!
//! ## Where the Soulseek client runs
//!
//! The network side is [slskd](https://github.com/slskd/slskd), a Soulseek
//! client that runs as a server (Windows, Linux, macOS, Docker, a NAS) and is
//! driven over HTTP. This crate is only its client, pure Rust with no OS code,
//! so it builds unchanged for Windows, Linux, macOS and iOS. On a desktop slskd
//! can run on the same machine (`http://localhost:5030`); a phone talks to the
//! one at home. Files land in slskd's downloads folder, on the machine slskd
//! runs on.
//!
//! slskd needs an API key for this crate (`web.authentication.api_keys` in
//! `slskd.yml`, role `readwrite`), or its web login ([`FetchConfig::with_login`]).

mod client;
mod dto;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub mod install;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub mod local;
mod patience;
mod pick;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub mod portmap;

use std::fmt;
use std::time::{Duration, Instant};

use client::{segment, Client};
pub use patience::{GiveUp, TransferWatch};
pub use pick::{AlbumFolder, Candidate, PeerInfo};

/// When a transfer is given up for the next copy (see [`TransferWatch`]).
pub mod limits {
    pub use crate::patience::{
        ALONE_LOCAL_PATIENCE, ALONE_QUEUE_PATIENCE, ALONE_STALL_PATIENCE, DEEP_QUEUE_PATIENCE, DEEP_QUEUE_PLACE, QUEUED_PATIENCE, SLOW_MAX_DONE, SLOW_REST_LIMIT, SLOW_SPEED_BPS, SPEED_RAMP_UP,
        STALL_PATIENCE,
    };
    pub use crate::pick::{LONG_QUEUE, SHORT_QUEUE, SLOW_PEER_BPS};
}

// ---------------------------------------------------------------- settings

/// How to sign in to slskd.
#[derive(Clone)]
pub enum Auth {
    /// slskd with authentication off.
    None,
    /// An API key from `slskd.yml` (sent as `X-API-Key`).
    ApiKey(String),
    /// slskd's web user and password (a session token is fetched and renewed).
    Login { username: String, password: String },
}

impl fmt::Debug for Auth {
    // Never prints a secret.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Auth::None => f.write_str("None"),
            Auth::ApiKey(_) => f.write_str("ApiKey(…)"),
            Auth::Login { username, .. } => write!(f, "Login({username}, …)"),
        }
    }
}

/// Which files may be chosen.
#[derive(Debug, Clone, PartialEq)]
pub struct QualityPolicy {
    /// Only lossless files (FLAC, WAV, AIFF, APE, WavPack, ALAC, DSD).
    pub lossless_only: bool,
    /// Lossy files below this bitrate are left out (0: none are).
    pub min_lossy_kbps: u32,
    /// Whether DSF/DFF files may be chosen.
    pub allow_dsd: bool,
    /// Hi-res PCM (above 16 bit or above 48 kHz) ranks above CD-quality
    /// lossless. Off: they rank as one class, and the peer that sends sooner wins.
    pub prefer_hires: bool,
}

impl Default for QualityPolicy {
    fn default() -> Self {
        Self { lossless_only: false, min_lossy_kbps: 0, allow_dsd: true, prefer_hires: true }
    }
}

impl QualityPolicy {
    pub(crate) fn allows(&self, q: &Quality) -> bool {
        if q.codec == Codec::Dsd && !self.allow_dsd {
            return false;
        }
        if q.is_lossless() {
            return true;
        }
        !self.lossless_only && q.bitrate_kbps.unwrap_or(0) >= self.min_lossy_kbps
    }
}

/// Everything [`TrackFetcher`] needs.
#[derive(Debug, Clone)]
pub struct FetchConfig {
    /// slskd's address, e.g. `http://localhost:5030` (with its `url_base`, if set).
    pub base_url: String,
    pub auth: Auth,
    /// How long the Soulseek search collects answers.
    pub search_timeout: Duration,
    /// The longest one HTTP request to slskd may take.
    pub request_timeout: Duration,
    pub quality: QualityPolicy,
    /// How many peers `fetch` asks in turn before it gives up (offline, refusing).
    pub max_attempts: usize,
    /// Leave finished searches in slskd's search list (they are removed by default).
    pub keep_searches: bool,
    /// How long a call waits for slskd to be logged in (it logs in again by
    /// itself after a restart or a dropped link) before it answers
    /// [`FetchError::NotLoggedIn`] or [`FetchError::Unreachable`].
    pub login_wait: Duration,
}

impl FetchConfig {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            auth: Auth::None,
            search_timeout: Duration::from_secs(12),
            request_timeout: Duration::from_secs(30),
            quality: QualityPolicy::default(),
            max_attempts: 5,
            keep_searches: false,
            login_wait: Duration::from_secs(30),
        }
    }

    pub fn with_login_wait(mut self, t: Duration) -> Self {
        self.login_wait = t;
        self
    }

    pub fn with_api_key(mut self, key: impl Into<String>) -> Self {
        self.auth = Auth::ApiKey(key.into());
        self
    }

    pub fn with_login(mut self, username: impl Into<String>, password: impl Into<String>) -> Self {
        self.auth = Auth::Login { username: username.into(), password: password.into() };
        self
    }

    pub fn with_search_timeout(mut self, t: Duration) -> Self {
        self.search_timeout = t;
        self
    }

    pub fn with_quality(mut self, q: QualityPolicy) -> Self {
        self.quality = q;
        self
    }
}

// ---------------------------------------------------------------- quality

/// The file's format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Codec {
    Flac,
    Wav,
    Aiff,
    Ape,
    WavPack,
    Alac,
    Dsd,
    Mp3,
    Aac,
    Vorbis,
    Opus,
    Wma,
}

impl Codec {
    pub fn is_lossless(self) -> bool {
        matches!(self, Codec::Flac | Codec::Wav | Codec::Aiff | Codec::Ape | Codec::WavPack | Codec::Alac | Codec::Dsd)
    }

    pub fn name(self) -> &'static str {
        match self {
            Codec::Flac => "FLAC",
            Codec::Wav => "WAV",
            Codec::Aiff => "AIFF",
            Codec::Ape => "APE",
            Codec::WavPack => "WavPack",
            Codec::Alac => "ALAC",
            Codec::Dsd => "DSD",
            Codec::Mp3 => "MP3",
            Codec::Aac => "AAC",
            Codec::Vorbis => "Vorbis",
            Codec::Opus => "Opus",
            Codec::Wma => "WMA",
        }
    }
}

/// What a file is, as its peer described it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quality {
    pub codec: Codec,
    pub bit_depth: Option<u32>,
    /// Hz.
    pub sample_rate: Option<u32>,
    /// kbps (from the peer, or size ÷ length).
    pub bitrate_kbps: Option<u32>,
}

impl Quality {
    pub fn is_lossless(&self) -> bool {
        self.codec.is_lossless()
    }

    /// Lossless above 16 bit or 48 kHz (DSD counts as hi-res).
    pub fn is_hires(&self) -> bool {
        self.codec == Codec::Dsd
            || (self.is_lossless()
                && (self.bit_depth.is_some_and(|b| b > 16) || self.sample_rate.is_some_and(|s| s > 48_000)))
    }

    /// The coarse class the choice is made on first: 3 hi-res lossless,
    /// 2 lossless, 1 lossy at 256 kbps and up, 0 the rest.
    pub(crate) fn tier(&self, policy: &QualityPolicy) -> u8 {
        if self.is_lossless() {
            if policy.prefer_hires && self.is_hires() {
                3
            } else {
                2
            }
        } else if self.effective_kbps() >= 256 {
            1
        } else {
            0
        }
    }

    /// Lossy bitrate weighed by codec: AAC, Vorbis and Opus sound as an MP3 of a higher rate.
    fn effective_kbps(&self) -> u32 {
        let kbps = self.bitrate_kbps.unwrap_or(128);
        match self.codec {
            Codec::Aac | Codec::Vorbis | Codec::Opus => kbps * 5 / 4,
            _ => kbps,
        }
    }

    /// The finer order inside a class; higher is better.
    pub(crate) fn score(&self) -> u64 {
        if self.is_lossless() {
            let (depth, rate) = if self.codec == Codec::Dsd {
                // DSD64 and up next to 24/88.2.
                (24, 88_200)
            } else {
                (self.bit_depth.unwrap_or(16), self.sample_rate.unwrap_or(44_100))
            };
            // FLAC/WavPack/ALAC/APE carry tags; WAV and AIFF often not.
            let tags = matches!(self.codec, Codec::Flac | Codec::WavPack | Codec::Alac | Codec::Ape) as u64;
            u64::from(depth) * 1_000_000 + u64::from(rate.min(999_999)) + tags
        } else {
            u64::from(self.effective_kbps())
        }
    }
}

impl fmt::Display for Quality {
    /// `FLAC 24/96`, `FLAC 16/44.1`, `DSD`, `MP3 320`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.codec.name())?;
        if self.codec == Codec::Dsd {
            return Ok(());
        }
        if self.is_lossless() {
            if let (Some(b), Some(s)) = (self.bit_depth, self.sample_rate) {
                let khz = s as f64 / 1000.0;
                if s % 1000 == 0 {
                    write!(f, " {b}/{khz:.0}")?;
                } else {
                    write!(f, " {b}/{khz:.1}")?;
                }
            }
        } else if let Some(k) = self.bitrate_kbps {
            write!(f, " {k}")?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- results

/// What [`TrackFetcher::fetch`] did.
#[derive(Debug, Clone, PartialEq)]
pub enum FetchOutcome {
    /// Found, and the best copy is queued in slskd.
    Started(Download),
    /// Nobody on the network has this track (in a format the policy allows).
    NotFound,
    /// Copies exist, but every peer tried was offline or refused.
    Unavailable { found: usize },
}

impl FetchOutcome {
    pub fn download(&self) -> Option<&Download> {
        match self {
            FetchOutcome::Started(d) => Some(d),
            _ => None,
        }
    }
}

/// A download queued in slskd.
#[derive(Debug, Clone, PartialEq)]
pub struct Download {
    /// slskd's transfer id.
    pub id: String,
    pub username: String,
    /// The peer's full path.
    pub filename: String,
    pub size: u64,
    pub quality: Quality,
    /// How many matching copies the search found (this one included).
    pub found: usize,
}

impl Download {
    /// The file's own name, e.g. `01 - Get Lucky.flac`.
    pub fn file_name(&self) -> &str {
        pick::file_name(&self.filename)
    }

    /// Where slskd puts it, under its downloads folder, with slskd's default
    /// layout: the peer's folder name, then the file (`Random Access Memories/08 Get Lucky.flac`).
    pub fn expected_relative_path(&self) -> String {
        let mut parts = self.filename.rsplit(['\\', '/']);
        let name = parts.next().unwrap_or_default();
        match parts.next() {
            Some(dir) if !dir.is_empty() => format!("{dir}/{name}"),
            _ => name.to_string(),
        }
    }
}

/// Where a download is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadState {
    /// Waiting: in slskd, or in the peer's upload queue.
    Queued,
    InProgress,
    /// The whole file is on slskd's disk.
    Succeeded,
    /// Ended without the file (refused, cancelled, timed out, an error).
    Failed,
}

impl DownloadState {
    pub fn is_finished(self) -> bool {
        matches!(self, DownloadState::Succeeded | DownloadState::Failed)
    }

    /// From slskd's flags text, e.g. `Queued, Remotely` or `Completed, Succeeded`.
    pub fn from_slskd(state: &str) -> Self {
        let has = |w: &str| state.split(',').any(|p| p.trim().eq_ignore_ascii_case(w));
        if has("Succeeded") {
            DownloadState::Succeeded
        } else if has("Completed") {
            DownloadState::Failed
        } else if has("InProgress") || has("Initializing") {
            DownloadState::InProgress
        } else {
            DownloadState::Queued
        }
    }
}

/// A download's progress.
#[derive(Debug, Clone, PartialEq)]
pub struct DownloadStatus {
    pub state: DownloadState,
    pub bytes: u64,
    pub size: u64,
    /// 0..=100.
    pub percent: f64,
    /// Bytes per second.
    pub speed: f64,
    /// Place in the peer's queue, when slskd knows it.
    pub place_in_queue: Option<i64>,
    /// slskd's state as it wrote it (`Completed, Rejected`, …).
    pub raw_state: String,
    /// Why it failed, when slskd said.
    pub error: Option<String>,
    /// slskd's attempts at it so far (slskd tries a peer it cannot reach again by itself).
    pub attempts: u32,
    /// Not finished, but an attempt failed and slskd is trying again: the
    /// peer could not be reached (a `Completed, Errored` in between is not
    /// shown, the transfer goes back to `Queued, Locally`).
    pub retrying: bool,
}

/// slskd's link to the Soulseek network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServerStatus {
    pub is_connected: bool,
    pub is_logged_in: bool,
    /// slskd is leaving the server: a moment as a rule, but now and then it
    /// stays so for good and never reconnects by itself (seen 12.12 and 13.12).
    pub disconnecting: bool,
}

// ---------------------------------------------------------------- errors

/// What went wrong talking to slskd. "No such track" is not an error: it is
/// [`FetchOutcome::NotFound`].
#[derive(Debug, Clone, PartialEq)]
pub enum FetchError {
    /// The track name has no letters or digits.
    EmptyQuery,
    /// A setting is wrong (the address).
    Config(String),
    /// slskd did not answer (not running, wrong address, network).
    Unreachable(String),
    /// slskd refused the API key or login.
    Unauthorized,
    /// slskd is not logged in to the Soulseek network (no account yet, a
    /// refused password, or the server is out of reach): nothing is searched.
    NotLoggedIn,
    /// slskd answered with an error.
    Server { status: u16, message: String },
    /// slskd answered something this crate does not understand.
    Protocol(String),
}

impl FetchError {
    pub(crate) fn from_reqwest(e: reqwest::Error) -> Self {
        if e.is_decode() {
            FetchError::Protocol(e.to_string())
        } else {
            FetchError::Unreachable(e.to_string())
        }
    }

    /// Errors about the connection to slskd itself; another peer will not help.
    fn is_fatal(&self) -> bool {
        matches!(
            self,
            FetchError::Unreachable(_)
                | FetchError::Unauthorized
                | FetchError::NotLoggedIn
                | FetchError::Config(_)
                | FetchError::EmptyQuery
        )
    }
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FetchError::EmptyQuery => f.write_str("the track name is empty"),
            FetchError::Config(m) => write!(f, "settings: {m}"),
            FetchError::Unreachable(m) => write!(f, "slskd is not reachable: {m}"),
            FetchError::Unauthorized => f.write_str("slskd refused the API key or login"),
            FetchError::NotLoggedIn => f.write_str("slskd is not logged in to Soulseek"),
            FetchError::Server { status, message } => write!(f, "slskd answered {status}: {message}"),
            FetchError::Protocol(m) => write!(f, "unexpected answer from slskd: {m}"),
        }
    }
}

impl std::error::Error for FetchError {}

// ---------------------------------------------------------------- the fetcher

impl fmt::Debug for TrackFetcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TrackFetcher").field("cfg", &self.cfg).finish()
    }
}

/// The module's one object: holds the connection to slskd. Cheap to share
/// behind an `Arc`; every method takes `&self`.
pub struct TrackFetcher {
    client: Client,
    cfg: FetchConfig,
}

const SEARCH_POLL: Duration = Duration::from_millis(500);
/// slskd closes a search a little after its timeout; this much longer is waited for it.
const SEARCH_GRACE: Duration = Duration::from_secs(5);
/// How long a stopped search is waited for to complete (store its answers).
const SEARCH_STOP_WAIT: Duration = Duration::from_secs(10);
/// How often slskd is asked whether it is logged in again.
const LOGIN_POLL: Duration = Duration::from_millis(500);

impl TrackFetcher {
    pub fn new(cfg: FetchConfig) -> Result<Self, FetchError> {
        let client = Client::new(&cfg.base_url, cfg.auth.clone(), cfg.request_timeout)?;
        Ok(Self { client, cfg })
    }

    pub fn config(&self) -> &FetchConfig {
        &self.cfg
    }

    /// Whether slskd answers and accepts the credentials.
    pub async fn check_connection(&self) -> Result<(), FetchError> {
        self.client.ping().await
    }

    /// slskd's link to the Soulseek network.
    pub async fn server_state(&self) -> Result<ServerStatus, FetchError> {
        let s: dto::ServerState = self.client.get("/server").await?;
        Ok(ServerStatus { is_connected: s.is_connected, is_logged_in: s.is_logged_in, disconnecting: s.state.contains("Disconnecting") })
    }

    /// Waits up to `login_wait` for slskd to answer and be logged in (a
    /// restart, or a dropped link it is mending); [`FetchError::NotLoggedIn`]
    /// or [`FetchError::Unreachable`] if it is not by then.
    pub async fn ensure_logged_in(&self) -> Result<(), FetchError> {
        let until = Instant::now() + self.cfg.login_wait;
        loop {
            let err = match self.server_state().await {
                Ok(s) if s.is_logged_in => return Ok(()),
                Ok(_) => FetchError::NotLoggedIn,
                Err(e @ FetchError::Unreachable(_)) => e,
                Err(e) => return Err(e),
            };
            if Instant::now() >= until {
                return Err(err);
            }
            tokio::time::sleep(LOGIN_POLL).await;
        }
    }

    /// `call`, and once more after slskd is back if it answered that it was
    /// not logged in or not there (a restart, a dropped link).
    async fn when_ready<T, F, Fut>(&self, call: F) -> Result<T, FetchError>
    where
        F: Fn() -> Fut,
        Fut: std::future::Future<Output = Result<T, FetchError>>,
    {
        match call().await {
            Err(FetchError::NotLoggedIn | FetchError::Unreachable(_)) => {
                self.ensure_logged_in().await?;
                call().await
            }
            r => r,
        }
    }

    /// Finds `track` and starts downloading its best copy. Peers that are
    /// offline or refuse are skipped, up to `max_attempts` of them.
    pub async fn fetch(&self, track: &str) -> Result<FetchOutcome, FetchError> {
        let candidates = self.search(track).await?;
        if candidates.is_empty() {
            return Ok(FetchOutcome::NotFound);
        }
        let mut tried_users: Vec<&str> = Vec::new();
        for c in &candidates {
            if tried_users.len() >= self.cfg.max_attempts.max(1) {
                break;
            }
            // A peer that failed once will fail again for its other copies.
            if tried_users.contains(&c.username.as_str()) {
                continue;
            }
            tried_users.push(&c.username);
            match self.download(c).await {
                Ok(mut d) => {
                    d.found = candidates.len();
                    return Ok(FetchOutcome::Started(d));
                }
                Err(e) if e.is_fatal() => return Err(e),
                Err(_) => {}
            }
        }
        Ok(FetchOutcome::Unavailable { found: candidates.len() })
    }

    /// Searches the network and returns every matching copy the policy
    /// allows, best first. Empty: not found.
    pub async fn search(&self, track: &str) -> Result<Vec<Candidate>, FetchError> {
        self.search_matching(track, track).await
    }

    /// Searches the network for `query` but keeps only the copies whose path
    /// holds every word of `matching` (e.g. the title searched alone, the
    /// artist's name the server will not search for still required in the path).
    pub async fn search_matching(&self, query: &str, matching: &str) -> Result<Vec<Candidate>, FetchError> {
        let responses = self.search_responses(query).await?;
        Ok(pick::rank(matching, &responses, &self.cfg.quality))
    }

    /// Searches the network once for a whole album (`artist` and `album`
    /// words) and returns the folders that hold it, best first: each is one
    /// peer's copy of the album, so its tracks can all come from that peer
    /// ([`AlbumFolder::find_track`]) instead of a search per track.
    pub async fn search_album(&self, artist: &str, album: &str) -> Result<Vec<AlbumFolder>, FetchError> {
        let responses = self.search_responses(&format!("{artist} {album}")).await?;
        Ok(pick::album_folders(artist, album, &responses, &self.cfg.quality))
    }

    /// One Soulseek search: every peer's answer.
    /// Answers asked of one search (Anton 11.12): each is a peer coming in,
    /// and 200 of them, a few searches at once, hung a home router. The first
    /// to answer are the quick ones, whom we download from anyway.
    pub const SEARCH_ANSWERS: u32 = 60;

    async fn search_responses(&self, query: &str) -> Result<Vec<dto::SearchResponse>, FetchError> {
        let text = pick::search_text(query);
        if text.is_empty() {
            return Err(FetchError::EmptyQuery);
        }
        // Nothing is searched or downloaded before the account is logged in.
        self.ensure_logged_in().await?;
        let req = dto::SearchRequest {
            search_text: &text,
            search_timeout: self.cfg.search_timeout.as_millis().max(5) as u64,
            response_limit: Self::SEARCH_ANSWERS,
            file_limit: 20_000,
        };
        let resp = client::check(self.client.post("/searches", &req).await?).await?;
        let search: dto::Search = resp.json().await.map_err(FetchError::from_reqwest)?;
        let path = format!("/searches/{}", segment(&search.id));

        let deadline = Instant::now() + self.cfg.search_timeout + SEARCH_GRACE.min(self.cfg.search_timeout);
        let mut done = search.is_complete;
        while !done && Instant::now() < deadline {
            tokio::time::sleep(SEARCH_POLL).await;
            match self.client.get_opt::<dto::Search>(&path).await? {
                Some(s) => done = s.is_complete,
                None => return Err(FetchError::Protocol(format!("search {} vanished", search.id))),
            }
        }
        if !done {
            // Stop it; the answers so far are kept. slskd's search timeout
            // counts from the last answer, so a popular track would otherwise
            // run on for a minute.
            let _ = self.client.put_empty(&path).await;
            // slskd hands out the answers only once the search is complete
            // (stored); until then `/responses` is empty.
            let stop_deadline = Instant::now() + SEARCH_STOP_WAIT;
            while Instant::now() < stop_deadline {
                tokio::time::sleep(SEARCH_POLL).await;
                match self.client.get_opt::<dto::Search>(&path).await? {
                    Some(s) if s.is_complete => break,
                    Some(_) => {}
                    None => return Err(FetchError::Protocol(format!("search {} vanished", search.id))),
                }
            }
        }
        let responses: Vec<dto::SearchResponse> = self.client.get(&format!("{path}/responses")).await?;
        if !self.cfg.keep_searches {
            self.client.delete(&path).await;
        }
        Ok(responses)
    }

    /// Queues one copy in slskd. If slskd already has it queued or done, that
    /// transfer is returned.
    pub async fn download(&self, c: &Candidate) -> Result<Download, FetchError> {
        self.when_ready(|| self.download_once(c)).await
    }

    async fn download_once(&self, c: &Candidate) -> Result<Download, FetchError> {
        let user_path = format!("/transfers/downloads/{}", segment(&c.username));
        let body = [dto::QueueDownloadRequest { filename: &c.filename, size: c.size }];
        let resp = client::check(self.client.post(&user_path, &body).await?).await?;
        let answer: dto::EnqueueResponse = resp.json().await.map_err(FetchError::from_reqwest)?;
        let make = |t: &dto::Transfer| Download {
            id: t.id.clone(),
            username: c.username.clone(),
            filename: c.filename.clone(),
            size: c.size,
            quality: c.quality.clone(),
            found: 1,
        };
        if let Some(t) = answer.enqueued.iter().find(|t| t.filename == c.filename).or(answer.enqueued.first()) {
            return Ok(make(t));
        }
        // Not enqueued: slskd may already hold this very file from before.
        if let Some(existing) = self.find_existing(&user_path, &c.filename).await? {
            return Ok(make(&existing));
        }
        Err(FetchError::Server {
            status: 200,
            message: format!("{} refused {} ({} failed)", c.username, pick::file_name(&c.filename), answer.failed.len()),
        })
    }

    async fn find_existing(&self, user_path: &str, filename: &str) -> Result<Option<dto::Transfer>, FetchError> {
        let Some(user) = self.client.get_opt::<serde_json::Value>(user_path).await? else {
            return Ok(None);
        };
        let dirs = user.get("directories").and_then(|d| d.as_array()).cloned().unwrap_or_default();
        let mut best: Option<dto::Transfer> = None;
        for dir in dirs {
            let files = dir.get("files").and_then(|f| f.as_array()).cloned().unwrap_or_default();
            for f in files {
                let Ok(t) = serde_json::from_value::<dto::Transfer>(f) else { continue };
                if t.filename != filename {
                    continue;
                }
                // A live or finished-well copy beats a failed one.
                let state = DownloadState::from_slskd(&t.state);
                if best.is_none() || state != DownloadState::Failed {
                    best = Some(t);
                }
            }
        }
        Ok(best.filter(|t| DownloadState::from_slskd(&t.state) != DownloadState::Failed))
    }

    /// Where `download` is now.
    pub async fn status(&self, download: &Download) -> Result<DownloadStatus, FetchError> {
        self.when_ready(|| self.status_once(download)).await
    }

    async fn status_once(&self, download: &Download) -> Result<DownloadStatus, FetchError> {
        let path = format!("/transfers/downloads/{}/{}", segment(&download.username), segment(&download.id));
        let Some(t) = self.client.get_opt::<dto::Transfer>(&path).await? else {
            // Removed from slskd's list (by hand, or cleaned up).
            return Ok(DownloadStatus {
                state: DownloadState::Failed,
                bytes: 0,
                size: download.size,
                percent: 0.0,
                speed: 0.0,
                place_in_queue: None,
                raw_state: String::new(),
                error: Some("the download is no longer in slskd".into()),
                attempts: 0,
                retrying: false,
            });
        };
        let mut state = DownloadState::from_slskd(&t.state);
        // Taken off slskd's list while not finished: it will not finish.
        if t.removed && !state.is_finished() {
            state = DownloadState::Failed;
        }
        let retrying = !state.is_finished() && (t.attempts > 1 || t.exception.is_some());
        let size = if t.size > 0 { t.size } else { download.size };
        Ok(DownloadStatus {
            state,
            bytes: t.bytes_transferred,
            size,
            percent: if state == DownloadState::Succeeded { 100.0 } else { t.percent_complete.clamp(0.0, 100.0) },
            speed: t.average_speed,
            place_in_queue: t.place_in_queue,
            error: if state == DownloadState::Failed {
                Some(t.exception.clone().unwrap_or_else(|| t.state.clone()))
            } else {
                None
            },
            attempts: t.attempts,
            retrying,
            raw_state: t.state,
        })
    }

    /// Follows `download` until it ends, calling `on_progress` whenever its
    /// state or bytes change. Bound it with `tokio::time::timeout` if needed.
    pub async fn wait(
        &self,
        download: &Download,
        poll: Duration,
        mut on_progress: impl FnMut(&DownloadStatus),
    ) -> Result<DownloadStatus, FetchError> {
        // slskd's own words count too: `Queued, Remotely` to `Queued, Locally`
        // with an attempt failed is a peer it cannot reach.
        let mut last: Option<(DownloadState, u64, String, bool)> = None;
        loop {
            let s = self.status(download).await?;
            let now = (s.state, s.bytes, s.raw_state.clone(), s.retrying);
            if last.as_ref() != Some(&now) {
                on_progress(&s);
                last = Some(now);
            }
            if s.state.is_finished() {
                return Ok(s);
            }
            tokio::time::sleep(poll).await;
        }
    }

    /// Cancels `download` in slskd (and removes it from slskd's list).
    pub async fn cancel(&self, download: &Download) {
        let path = format!("/transfers/downloads/{}/{}", segment(&download.username), segment(&download.id));
        self.client.delete(&path).await;
        self.client.delete(&format!("{path}?remove=true")).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_from_slskd() {
        assert_eq!(DownloadState::from_slskd("Queued, Remotely"), DownloadState::Queued);
        assert_eq!(DownloadState::from_slskd("Requested"), DownloadState::Queued);
        assert_eq!(DownloadState::from_slskd("Initializing"), DownloadState::InProgress);
        assert_eq!(DownloadState::from_slskd("InProgress"), DownloadState::InProgress);
        assert_eq!(DownloadState::from_slskd("Completed, Succeeded"), DownloadState::Succeeded);
        assert_eq!(DownloadState::from_slskd("Completed, Rejected"), DownloadState::Failed);
        assert_eq!(DownloadState::from_slskd("Completed, Errored"), DownloadState::Failed);
    }

    #[test]
    fn quality_display() {
        let q = |codec, b, s, k| Quality { codec, bit_depth: b, sample_rate: s, bitrate_kbps: k };
        assert_eq!(q(Codec::Flac, Some(24), Some(96_000), None).to_string(), "FLAC 24/96");
        assert_eq!(q(Codec::Flac, Some(16), Some(44_100), None).to_string(), "FLAC 16/44.1");
        assert_eq!(q(Codec::Mp3, None, None, Some(320)).to_string(), "MP3 320");
        assert_eq!(q(Codec::Dsd, Some(1), Some(2_822_400), None).to_string(), "DSD");
    }

    #[test]
    fn expected_path_is_folder_and_name() {
        let d = Download {
            id: "1".into(),
            username: "u".into(),
            filename: r"@@abc\Music\Daft Punk\RAM\08 Get Lucky.flac".into(),
            size: 1,
            quality: Quality { codec: Codec::Flac, bit_depth: None, sample_rate: None, bitrate_kbps: None },
            found: 1,
        };
        assert_eq!(d.expected_relative_path(), "RAM/08 Get Lucky.flac");
        assert_eq!(d.file_name(), "08 Get Lucky.flac");
    }

    #[test]
    fn debug_hides_secrets() {
        let c = FetchConfig::new("http://x").with_api_key("secret-key");
        assert!(!format!("{c:?}").contains("secret-key"));
        let c = FetchConfig::new("http://x").with_login("me", "pw-123");
        assert!(!format!("{c:?}").contains("pw-123"));
    }
}
