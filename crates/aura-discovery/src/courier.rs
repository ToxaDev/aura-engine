// Aura Courier for Discovery (docs/20-aura-courier.md): a track that is not
// in the library is fetched from the Soulseek network through the local
// slskd service the module runs. Nothing starts on its own: the service is
// installed and started when the listener connects it in Discovery's
// settings, and a download begins only on the listener's click.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use aura_courier::install::{find_installed, install_slskd};
use aura_courier::local::{LocalSlskd, SignInError};
use aura_courier::{AlbumFolder, Candidate, Download, DownloadState, GiveUp, TrackFetcher, TransferWatch};
use tokio::sync::Mutex;

/// How events reach the pages: the app's window, the streamer's event stream.
pub type Emit = Arc<dyn Fn(&str, serde_json::Value) + Send + Sync>;

fn emit_json(emit: &Emit, name: &str, payload: impl serde::Serialize) {
    emit(name, serde_json::to_value(payload).unwrap_or_default());
}

pub struct CourierState {
    /// The module's folder (the app's data folder's `courier`).
    dir: fn() -> Option<PathBuf>,
    module: Mutex<Option<Arc<LocalSlskd>>>,
    fetcher: Mutex<Option<Arc<TrackFetcher>>>,
    /// Soulseek traffic for the load badge and graph.
    net: SharedNet,
    /// Tracks being fetched, by the id `courier_fetch` gave, for `courier_wait` / `courier_cancel`.
    plans: Mutex<HashMap<String, Plan>>,
    /// Albums searched lately, by artist and album: a playlist's tracks of one
    /// album share one search and come from one peer's folder.
    albums: Mutex<HashMap<String, Arc<Mutex<Option<AlbumHit>>>>>,
}

impl CourierState {
    /// `dir`: where the module keeps its service, account and downloads.
    pub fn new(dir: fn() -> Option<PathBuf>) -> Self {
        Self {
            dir,
            module: Mutex::default(),
            fetcher: Mutex::default(),
            net: SharedNet::default(),
            plans: Mutex::default(),
            albums: Mutex::default(),
        }
    }

    /// Where finished downloads are (None: the service is not installed).
    pub async fn downloads_dir(&self) -> Option<PathBuf> {
        match module(self, false).await {
            Ok(Some(m)) => Some(m.downloads_dir().await),
            _ => None,
        }
    }
}

/// One album search's answer.
struct AlbumHit {
    at: std::time::Instant,
    folders: Vec<AlbumFolder>,
}

/// The module's folder.
fn data_dir(state: &CourierState) -> Result<PathBuf, String> {
    (state.dir)().ok_or_else(|| "The app's data folder is not known".to_string())
}

/// The module, opened once; installs slskd the first time when `install`.
async fn module(state: &CourierState, install: bool) -> Result<Option<Arc<LocalSlskd>>, String> {
    let mut m = state.module.lock().await;
    if let Some(m) = m.as_ref() {
        return Ok(Some(m.clone()));
    }
    let dir = data_dir(state)?;
    let bin = dir.join("bin");
    let service = match find_installed(&bin) {
        Some(b) => b,
        None if install => install_slskd(&bin).await?,
        None => return Ok(None),
    };
    let opened = Arc::new(LocalSlskd::open(&dir, service).map_err(|e| e.to_string())?);
    *m = Some(opened.clone());
    Ok(Some(opened))
}

async fn fetcher(state: &CourierState) -> Result<Arc<TrackFetcher>, String> {
    state.fetcher.lock().await.clone().ok_or_else(|| "Not signed in to Soulseek".to_string())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CourierInfo {
    /// The slskd service is installed.
    installed: bool,
    /// Signed in: tracks can be fetched.
    signed_in: bool,
    username: Option<String>,
    downloads_dir: Option<String>,
    /// Whether the listen port is open on the router, in words (None: not installed).
    port_forward: Option<String>,
    /// The router forwards the listen port to this machine.
    port_open: bool,
}

async fn info(state: &CourierState) -> Result<CourierInfo, String> {
    let m = module(state, false).await?;
    let signed_in = state.fetcher.lock().await.is_some();
    let (username, downloads_dir, port) = match &m {
        Some(m) => (m.username().await, Some(m.downloads_dir().await.to_string_lossy().into_owned()), Some(m.port_status().await)),
        None => (None, None, None),
    };
    Ok(CourierInfo {
        installed: m.is_some(),
        signed_in,
        username,
        downloads_dir,
        port_open: port.as_ref().is_some_and(|p| p.is_mapped()),
        port_forward: port.map(|p| p.to_string()),
    })
}

/// Where Courier stands, without starting or installing anything.
pub async fn courier_info(state: &CourierState) -> Result<CourierInfo, String> {
    info(state).await
}

/// Starts the service (installing it the first time when `install`) and
/// signs in with the saved account. `signedIn: false` with `installed: true`
/// = no saved account yet: ask for a name and password.
pub async fn courier_init(emit: &Emit, state: &CourierState, install: Option<bool>) -> Result<CourierInfo, String> {
    start_net(emit, &state.net);
    if state.fetcher.lock().await.is_none() {
        if let Some(m) = module(state, install.unwrap_or(false)).await? {
            match m.start().await {
                Ok(f) => *state.fetcher.lock().await = Some(Arc::new(f)),
                Err(SignInError::NoAccount) => {}
                Err(e) => return Err(e.to_string()),
            }
        }
    }
    info(state).await
}

/// Signs in to Soulseek with a name and password (a new name registers it);
/// the module saves them for the next start.
pub async fn courier_sign_in(emit: &Emit, state: &CourierState, name: String, pass: String) -> Result<CourierInfo, String> {
    start_net(emit, &state.net);
    let m = module(state, true).await?.ok_or("The Courier service is not installed")?;
    let f = m.sign_in(name.trim(), &pass).await.map_err(|e| e.to_string())?;
    *state.fetcher.lock().await = Some(Arc::new(f));
    info(state).await
}

/// Signs out and forgets the saved account.
pub async fn courier_sign_out(state: &CourierState) -> Result<CourierInfo, String> {
    if let Some(m) = module(state, false).await? {
        m.sign_out().await.map_err(|e| e.to_string())?;
    }
    *state.fetcher.lock().await = None;
    info(state).await
}

/// The folder downloads go to (None or empty: the module's own).
pub async fn courier_set_downloads_dir(state: &CourierState, dir: Option<String>) -> Result<CourierInfo, String> {
    let m = module(state, false).await?.ok_or("The Courier service is not installed")?;
    let dir = dir.filter(|d| !d.trim().is_empty()).map(PathBuf::from);
    m.set_downloads_dir(dir).await.map_err(|e| e.to_string())?;
    info(state).await
}

/// The folders shared with the Soulseek network (empty: nothing shared).
/// The page sends the library's music folders only after the listener
/// agreed to share them, and an empty list when they turn it off.
pub async fn courier_set_shared(state: &CourierState, dirs: Vec<String>) -> Result<(), String> {
    let m = module(state, false).await?.ok_or("The Courier service is not installed")?;
    // A music folder on a drive that is not plugged in now is left out.
    let dirs = dirs.into_iter().map(|d| PathBuf::from(d.trim())).filter(|d| d.is_dir()).collect();
    m.set_shared_dirs(dirs).await.map_err(|e| e.to_string())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchResult {
    /// "Started" | "NotFound" | "Unavailable".
    status: String,
    /// The download's id for `courier_wait` / `courier_cancel` (Started);
    /// it stays the same when another peer takes over.
    id: Option<String>,
    filename: Option<String>,
    /// e.g. "FLAC 24/96".
    quality: Option<String>,
    /// How many matching copies the search found.
    found: usize,
    /// The chosen copy's size in bytes (Started).
    size: Option<u64>,
}

// ── choosing the peer ──────────────────────────────────────────────────
//
// The module ranks copies by quality and puts free upload slots first
// (docs/20). Here, inside one quality class, the peer likely to send soonest
// and fastest goes first: a free slot, then a short queue, then a high
// upload speed. A stalled or refused transfer is cancelled and the next
// peer of the list takes over. One transfer per peer at a time, a handful
// of peers per track at most: Soulseek users serve each other for free.

/// How many peers one track may be tried with.
const MAX_PEERS: usize = 5;
/// How many of an album's folders a track is tried from before a search of its own.
const ALBUM_FOLDERS_TRIED: usize = 3;
/// How long an album search's answer is used for the album's other tracks.
const ALBUM_CACHE_TTL: Duration = Duration::from_secs(10 * 60);
/// A track queued behind another of ours at the same peer (an album from one
/// folder) waits its turn this long at most.
const ALBUM_QUEUE_PATIENCE: Duration = Duration::from_secs(10 * 60);
/// How often a transfer is checked for giving up (`aura_courier::limits`).
const WATCH_EVERY: Duration = Duration::from_secs(2);

/// Words that mean another version of a song.
const OTHER_VERSION: &[&str] = &["remix", "rmx", "live", "karaoke", "instrumental", "acapella", "cover", "nightcore", "slowed", "sped up"];

/// 3 hi-res lossless, 2 lossless, 1 lossy at 256 kbps and up, 0 the rest.
fn tier(q: &aura_courier::Quality) -> u8 {
    if q.is_hires() {
        3
    } else if q.is_lossless() {
        2
    } else if q.bitrate_kbps.unwrap_or(0) >= 256 {
        1
    } else {
        0
    }
}

/// Sample rates a copy may have (Anton 10.12): the CD's and video's
/// families and their multiples, DSD's of both; nothing under 44.1 kHz and
/// no odd rate (22.05, 32, 37.8, 50 kHz, a resample gone wrong). A copy
/// whose rate the peer does not say (most MP3s) is kept.
const RATES: &[u32] = &[
    44_100, 48_000, 88_200, 96_000, 176_400, 192_000, 352_800, 384_000, 705_600, 768_000,
    2_822_400, 3_072_000, 5_644_800, 6_144_000, 11_289_600, 12_288_000, 22_579_200, 24_576_000,
];

/// The copy's sample rate is one of RATES, or not said.
fn standard_rate(q: &aura_courier::Quality) -> bool {
    q.sample_rate.is_none_or(|r| RATES.contains(&r))
}

/// Whether the file is another version the query did not ask for.
fn other_version(query: &str, filename: &str) -> bool {
    let q = query.to_lowercase();
    let f = filename.rsplit(['\\', '/']).next().unwrap_or(filename).to_lowercase();
    OTHER_VERSION.iter().any(|w| f.contains(w) && !q.contains(w))
}

/// The copies in the order they are tried: quality class first, then the
/// asked version, a close name, a free slot, a short queue, a fast peer.
/// A copy at an odd or low sample rate is not offered at all.
fn rank(query: &str, mut all: Vec<Candidate>) -> Vec<Candidate> {
    all.retain(|c| standard_rate(&c.quality));
    all.sort_by(|a, b| {
        let key = |c: &Candidate| {
            (
                std::cmp::Reverse(tier(&c.quality)),
                other_version(query, &c.filename),
                c.match_score < 0.8,
                // A free slot, then the queue's length class, then a line that is not slow.
                c.peer.wait_key(),
                std::cmp::Reverse(c.peer.upload_speed),
            )
        };
        key(a).cmp(&key(b))
    });
    all
}

/// A track being fetched: the transfer running now and the peers left.
struct Plan {
    current: Download,
    rest: Vec<Candidate>,
    tried: HashSet<String>,
    found: usize,
    /// From an album's folders: several tracks may queue at one peer.
    album: bool,
    /// The track's own search, run when the album's folders are used up.
    fallback: Option<String>,
}

impl Plan {
    fn has_spare(&self) -> bool {
        self.tried.len() < MAX_PEERS && (self.fallback.is_some() || self.rest.iter().any(|c| !self.tried.contains(&c.username)))
    }
}

/// Peers sending to us now (one transfer each).
async fn busy_peers(state: &CourierState) -> HashSet<String> {
    state.plans.lock().await.values().map(|p| p.current.username.clone()).collect()
}

/// Starts the next peer of `rest` that is not tried and not busy (busy peers
/// are fine for an album's tracks: they queue at the peer behind each other).
async fn start_next(
    f: &TrackFetcher,
    rest: &mut Vec<Candidate>,
    tried: &mut HashSet<String>,
    busy: &HashSet<String>,
    album: bool,
) -> Option<Download> {
    while tried.len() < MAX_PEERS {
        let i = rest.iter().position(|c| !tried.contains(&c.username) && (album || !busy.contains(&c.username)))?;
        let c = rest.remove(i);
        tried.insert(c.username.clone());
        if let Ok(dl) = f.download(&c).await {
            return Some(dl);
        }
    }
    None
}

/// The key an album is kept under: its artist's and title's words.
fn album_key(artist: &str, album: &str) -> String {
    let norm = |s: &str| s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    format!("{}\u{1f}{}", norm(artist), norm(album))
}

/// A real album name (not empty, not "Singles" or "Unknown album").
fn is_album(album: &str) -> bool {
    let a = album.trim().to_lowercase();
    !a.is_empty() && !matches!(a.as_str(), "single" | "singles" | "unknown" | "unknown album")
}

/// The album's folders, searched once and shared by its tracks for a while;
/// tracks asking at the same moment wait for the one search.
async fn album_folders(state: &CourierState, f: &TrackFetcher, artist: &str, album: &str) -> Vec<AlbumFolder> {
    let slot = state.albums.lock().await.entry(album_key(artist, album)).or_default().clone();
    let mut hit = slot.lock().await;
    if hit.as_ref().is_some_and(|h| h.at.elapsed() < ALBUM_CACHE_TTL) {
        return hit.as_ref().map(|h| h.folders.clone()).unwrap_or_default();
    }
    match f.search_album(artist, album).await {
        Ok(folders) => {
            *hit = Some(AlbumHit { at: std::time::Instant::now(), folders: folders.clone() });
            folders
        }
        // Not kept: the next track tries again.
        Err(_) => Vec::new(),
    }
}

/// The track's copies in the album's best folders, best folder first.
fn album_candidates(folders: &[AlbumFolder], title: &str) -> Vec<Candidate> {
    folders.iter().filter_map(|a| a.find_track(title)).filter(|c| standard_rate(&c.quality)).take(ALBUM_FOLDERS_TRIED).collect()
}

/// Finds a track by "Artist - Title" and starts fetching the best copy
/// from the peer likely to send it soonest. With `artist`, `album` and
/// `title` (a playlist being restored), the album is searched once for all
/// its tracks and each is taken from the same peer's folder; the track's own
/// search runs only when the album's folders do not have it.
pub async fn courier_fetch(
    emit: &Emit,
    state: &CourierState,
    query: String,
    artist: Option<String>,
    album: Option<String>,
    title: Option<String>,
) -> Result<FetchResult, String> {
    start_net(emit, &state.net);
    let f = fetcher(state).await?;
    let busy = busy_peers(state).await;
    let mut tried = HashSet::new();
    if let (Some(artist), Some(album), Some(title)) = (artist.as_deref(), album.as_deref(), title.as_deref()) {
        if is_album(album) && !title.trim().is_empty() {
            let folders = album_folders(state, &f, artist, album).await;
            let mut rest = album_candidates(&folders, title);
            let found = rest.len();
            if found > 0 {
                if let Some(dl) = start_next(&f, &mut rest, &mut tried, &busy, true).await {
                    let plan = Plan { current: dl, rest, tried, found, album: true, fallback: Some(query) };
                    return Ok(started(state, plan).await);
                }
            }
        }
    }
    let all = f.search(&query).await.map_err(|e| e.to_string())?;
    let mut rest = rank(&query, all);
    let found = rest.len();
    if found == 0 {
        return Ok(FetchResult { status: "NotFound".into(), id: None, filename: None, quality: None, found: 0, size: None });
    }
    let Some(dl) = start_next(&f, &mut rest, &mut tried, &busy, false).await else {
        return Ok(FetchResult { status: "Unavailable".into(), id: None, filename: None, quality: None, found, size: None });
    };
    Ok(started(state, Plan { current: dl, rest, tried, found, album: false, fallback: None }).await)
}

/// Keeps a started plan and tells the page what started.
async fn started(state: &CourierState, plan: Plan) -> FetchResult {
    let dl = &plan.current;
    let r = FetchResult {
        status: "Started".into(),
        id: Some(dl.id.clone()),
        filename: Some(dl.file_name().to_string()),
        quality: Some(dl.quality.to_string()),
        found: plan.found,
        size: Some(dl.size),
    };
    state.plans.lock().await.insert(dl.id.clone(), plan);
    r
}

#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    id: String,
    /// "Queued" | "InProgress" | "Succeeded" | "Failed" | "Switching".
    state: String,
    percent: f64,
    /// Bytes per second.
    speed: f64,
    place_in_queue: Option<i64>,
    /// The copy coming now (changes when another peer takes over).
    quality: String,
    size: u64,
    /// The peer sending it (Soulseek sends a file from one peer, whole).
    peer: String,
    /// How many copies the search found.
    found: usize,
}

fn state_name(s: DownloadState) -> &'static str {
    match s {
        DownloadState::Queued => "Queued",
        DownloadState::InProgress => "InProgress",
        DownloadState::Succeeded => "Succeeded",
        DownloadState::Failed => "Failed",
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitResult {
    state: String,
    /// The finished file's full path (Succeeded).
    path: Option<String>,
    error: Option<String>,
}

/// Whether to give up a transfer now (`aura_courier::limits`): too long in
/// the peer's queue, far back in it, silent, or too slow for what is left.
/// A track of an album queued behind another of ours that the same peer is
/// sending waits its turn (up to `ALBUM_QUEUE_PATIENCE`).
fn give_up(watch: &TransferWatch, now: std::time::Instant, behind_our_own: bool) -> Option<GiveUp> {
    let v = watch.verdict(now)?;
    if matches!(v, GiveUp::Queued | GiveUp::DeepQueue) && behind_our_own && watch.in_state(now) < ALBUM_QUEUE_PATIENCE {
        return None;
    }
    Some(v)
}

/// Follows one transfer; gives it up (cancels it) when it is not worth
/// waiting for and other peers are left (`spare`). Ok(Ok(status)) when it
/// ended, Ok(Err(why)) when given up.
async fn follow(
    emit: &Emit,
    f: &Arc<TrackFetcher>,
    id: &str,
    dl: &Download,
    spare: bool,
    album: bool,
    net: &SharedNet,
    found: usize,
) -> Result<Result<aura_courier::DownloadStatus, GiveUp>, String> {
    use std::sync::Mutex as SyncMutex;
    use std::time::Instant;
    let seen = Arc::new(SyncMutex::new(TransferWatch::new(Instant::now())));
    let gave_up: Arc<SyncMutex<Option<GiveUp>>> = Arc::new(SyncMutex::new(None));
    let guard = spare.then(|| {
        let (seen, gave_up, f, dl, net, id) = (seen.clone(), gave_up.clone(), f.clone(), dl.clone(), net.clone(), id.to_string());
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(WATCH_EVERY).await;
                // Another of ours that this peer is sending now: this one is next in line.
                let behind = album
                    && net.lock().unwrap().transfers.iter().any(|(k, t)| *k != id && t.peer == dl.username && t.state == "InProgress");
                let v = give_up(&seen.lock().unwrap(), Instant::now(), behind);
                if let Some(v) = v {
                    *gave_up.lock().unwrap() = Some(v);
                    f.cancel(&dl).await;
                    break;
                }
            }
        })
    });
    let quality = dl.quality.to_string();
    let end = f
        .wait(dl, Duration::from_millis(500), |s| {
            seen.lock().unwrap().observe(s, Instant::now());
            net.lock().unwrap().transfers.insert(
                id.to_string(),
                NetTransfer {
                    peer: dl.username.clone(),
                    state: state_name(s.state).into(),
                    speed: if s.state == DownloadState::InProgress { s.speed } else { 0.0 },
                    found,
                },
            );
            emit_json(
                emit,
                "courier-progress",
                Progress {
                    id: id.to_string(),
                    state: state_name(s.state).into(),
                    percent: s.percent,
                    speed: s.speed,
                    place_in_queue: s.place_in_queue,
                    quality: quality.clone(),
                    size: dl.size,
                    peer: dl.username.clone(),
                    found,
                },
            );
        })
        .await;
    if let Some(g) = guard {
        g.abort();
    }
    if let Some(v) = *gave_up.lock().unwrap() {
        return Ok(Err(v));
    }
    end.map(Ok).map_err(|e| e.to_string())
}

/// Waits for a started download to end, sending `courier-progress` events
/// on the way; a stalled or refused peer is replaced by the next one. On
/// success, the file's full path.
pub async fn courier_wait(emit: &Emit, state: &CourierState, id: String) -> Result<WaitResult, String> {
    let r = wait_plan(emit, state, &id).await;
    state.net.lock().unwrap().transfers.remove(&id);
    r
}

async fn wait_plan(emit: &Emit, state: &CourierState, id: &str) -> Result<WaitResult, String> {
    let id = id.to_string();
    let f = fetcher(state).await?;
    // While the download runs, its folder (possibly inside a music folder) is
    // left alone by the Organizer (aura_core::library::busy).
    let _busy = match module(state, false).await {
        Ok(Some(m)) => Some(aura_core::library::busy::hold([m.downloads_dir().await])),
        _ => None,
    };
    loop {
        let (dl, spare, album, found) = {
            let plans = state.plans.lock().await;
            let p = plans.get(&id).ok_or("No such download")?;
            (p.current.clone(), p.has_spare(), p.album, p.found)
        };
        let end = follow(emit, &f, &id, &dl, spare, album, &state.net, found).await;
        let last_error: Option<String> = match end {
            Ok(Ok(s)) if s.state == DownloadState::Succeeded => {
                state.plans.lock().await.remove(&id);
                let m = module(state, false).await?.ok_or("The Courier service is not installed")?;
                let path = m.downloads_dir().await.join(dl.expected_relative_path()).to_string_lossy().into_owned();
                return Ok(WaitResult { state: "Succeeded".into(), path: Some(path), error: None });
            }
            Ok(Ok(s)) => {
                f.cancel(&dl).await; // off slskd's list
                s.error.or(Some(s.raw_state))
            }
            Ok(Err(why)) => Some(why.reason().into()),
            Err(e) => Some(e),
        };
        // The next peer, if the download was not cancelled meanwhile.
        let busy = busy_peers(state).await;
        let Some(mut plan) = state.plans.lock().await.remove(&id) else {
            return Ok(WaitResult { state: "Failed".into(), path: None, error: Some("Cancelled".into()) });
        };
        let mut next = start_next(&f, &mut plan.rest, &mut plan.tried, &busy, plan.album).await;
        if next.is_none() && plan.tried.len() < MAX_PEERS {
            // The album's folders are used up: the track's own search.
            if let Some(q) = plan.fallback.take() {
                if let Ok(all) = f.search(&q).await {
                    plan.rest = rank(&q, all);
                    plan.found += plan.rest.len();
                    plan.album = false;
                    next = start_next(&f, &mut plan.rest, &mut plan.tried, &busy, false).await;
                }
            }
        }
        match next {
            Some(next) => {
                emit_json(
                    emit,
                    "courier-progress",
                    Progress {
                        id: id.clone(),
                        state: "Switching".into(),
                        percent: 0.0,
                        speed: 0.0,
                        place_in_queue: None,
                        quality: next.quality.to_string(),
                        size: next.size,
                        peer: next.username.clone(),
                        found: plan.found,
                    },
                );
                plan.current = next;
                state.plans.lock().await.insert(id.clone(), plan);
            }
            None => {
                let n = plan.found;
                return Ok(WaitResult {
                    state: "Failed".into(),
                    path: None,
                    error: Some(format!("{} ({} cop{} found)", last_error.unwrap_or_default(), n, if n == 1 { "y" } else { "ies" })),
                });
            }
        }
    }
}

/// Cancels a started download.
pub async fn courier_cancel(state: &CourierState, id: String) -> Result<(), String> {
    let plan = state.plans.lock().await.remove(&id);
    state.net.lock().unwrap().transfers.remove(&id);
    if let (Some(p), Ok(f)) = (plan, fetcher(state).await) {
        f.cancel(&p.current).await;
    }
    Ok(())
}

// ── traffic, for the load badge and the load window's Download graph ───

/// One transfer as the badge and graph see it.
#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct NetTransfer {
    peer: String,
    state: String,
    /// Bytes per second (0 while queued).
    speed: f64,
    /// Copies the search found.
    found: usize,
}

/// One second of Soulseek traffic.
#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct NetSample {
    /// Milliseconds since 1970, as perf.rs's samples.
    t: u64,
    /// Bytes per second over all transfers.
    speed: f64,
    /// Transfers sending now.
    active: usize,
    /// Transfers waiting in a peer's queue.
    queued: usize,
    /// Peers we are fetching from or waiting on.
    peers: usize,
}

#[derive(Default)]
pub struct Net {
    transfers: HashMap<String, NetTransfer>,
    history: std::collections::VecDeque<NetSample>,
    ticking: bool,
}
pub type SharedNet = Arc<std::sync::Mutex<Net>>;

/// An hour of seconds, as the load window's longest range.
const NET_KEEP: usize = 3600;

fn net_sample(n: &Net) -> NetSample {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let peers: HashSet<&str> = n.transfers.values().map(|x| x.peer.as_str()).collect();
    NetSample {
        t,
        speed: n.transfers.values().map(|x| x.speed).sum(),
        active: n.transfers.values().filter(|x| x.state == "InProgress").count(),
        queued: n.transfers.values().filter(|x| x.state != "InProgress").count(),
        peers: peers.len(),
    }
}

#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct NetTick {
    sample: NetSample,
    transfers: Vec<NetTransfer>,
}

/// A second's tick of `courier:net` from the first Soulseek use on.
fn start_net(emit: &Emit, net: &SharedNet) {
    {
        let mut n = net.lock().unwrap();
        if n.ticking {
            return;
        }
        n.ticking = true;
    }
    let (emit, net) = (emit.clone(), net.clone());
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let tick = {
                let mut n = net.lock().unwrap();
                let s = net_sample(&n);
                n.history.push_back(s.clone());
                while n.history.len() > NET_KEEP {
                    n.history.pop_front();
                }
                NetTick { sample: s, transfers: n.transfers.values().cloned().collect() }
            };
            emit_json(&emit, "courier:net", tick);
        }
    });
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetHistory {
    /// Soulseek is in use (the graph shows only then).
    on: bool,
    samples: Vec<NetSample>,
}

/// The traffic so far, for the load window when it opens.
pub fn courier_net(state: &CourierState) -> NetHistory {
    let n = state.net.lock().unwrap();
    NetHistory { on: n.ticking, samples: n.history.iter().cloned().collect() }
}
#[cfg(test)]
mod tests {
    use super::*;
    use aura_courier::{Codec, PeerInfo, Quality};

    fn cand(user: &str, file: &str, codec: Codec, bits: Option<u32>, rate: Option<u32>, free: bool, queue: i64, speed: i64) -> Candidate {
        Candidate {
            username: user.into(),
            filename: file.into(),
            size: 1,
            quality: Quality { codec, bit_depth: bits, sample_rate: rate, bitrate_kbps: None },
            duration_secs: None,
            peer: PeerInfo { has_free_slot: free, queue_length: queue, upload_speed: speed },
            match_score: 1.0,
        }
    }

    #[test]
    fn odd_and_low_sample_rates_are_not_offered() {
        let r = rank(
            "A - B",
            vec![
                cand("low", "A - B.flac", Codec::Flac, Some(16), Some(22_050), true, 0, 9),
                cand("odd", "A - B.flac", Codec::Flac, Some(24), Some(50_000), true, 0, 9),
                cand("v32", "A - B.flac", Codec::Flac, Some(16), Some(32_000), true, 0, 9),
                cand("cd", "A - B.flac", Codec::Flac, Some(16), Some(44_100), true, 0, 1),
                cand("hr", "A - B.flac", Codec::Flac, Some(24), Some(96_000), true, 0, 1),
                cand("mp3", "A - B.mp3", Codec::Mp3, None, None, true, 0, 1),
            ],
        );
        let users: Vec<&str> = r.iter().map(|c| c.username.as_str()).collect();
        assert_eq!(users, ["hr", "cd", "mp3"]);
        assert!(standard_rate(&Quality { codec: Codec::Dsd, bit_depth: Some(1), sample_rate: Some(5_644_800), bitrate_kbps: None }));
    }

    #[test]
    fn within_a_quality_the_peer_that_sends_soonest_and_fastest_goes_first() {
        let r = rank(
            "A - B",
            vec![
                cand("slowfree", "A - B.flac", Codec::Flac, Some(16), Some(44_100), true, 0, 50_000),
                cand("queued", "A - B.flac", Codec::Flac, Some(16), Some(44_100), false, 3, 9_000_000),
                cand("fastfree", "A - B.flac", Codec::Flac, Some(16), Some(44_100), true, 0, 5_000_000),
                cand("hires", "A - B.flac", Codec::Flac, Some(24), Some(96_000), false, 9, 10),
                cand("remix", "A - B (Remix).flac", Codec::Flac, Some(24), Some(96_000), true, 0, 9_000_000),
            ],
        );
        let users: Vec<_> = r.iter().map(|c| c.username.as_str()).collect();
        assert_eq!(users, ["hires", "remix", "fastfree", "slowfree", "queued"]);
    }

    #[test]
    fn a_version_the_query_asks_for_is_not_put_behind() {
        assert!(other_version("A - B", "x/A - B (Live).flac"));
        assert!(!other_version("A - B live", "x/A - B (Live).flac"));
    }

    #[test]
    fn a_queue_is_left_unless_it_is_behind_our_own_album_track() {
        use std::time::Instant;
        let t0 = Instant::now();
        let mut w = TransferWatch::new(t0);
        let st = aura_courier::DownloadStatus {
            state: DownloadState::Queued,
            bytes: 0,
            size: 1,
            percent: 0.0,
            speed: 0.0,
            place_in_queue: Some(1),
            raw_state: String::new(),
            error: None,
        };
        w.observe(&st, t0);
        let t = t0 + aura_courier::limits::QUEUED_PATIENCE;
        assert_eq!(give_up(&w, t, false), Some(GiveUp::Queued));
        assert_eq!(give_up(&w, t, true), None);
        assert_eq!(give_up(&w, t0 + ALBUM_QUEUE_PATIENCE, true), Some(GiveUp::Queued));
    }

    #[test]
    fn album_keys_and_names() {
        assert_eq!(album_key("Daft Punk", "Random Access Memories"), album_key("daft  punk", "Random Access Memories!"));
        assert!(is_album("Discovery"));
        assert!(!is_album("Singles"));
        assert!(!is_album(" "));
    }

    #[test]
    fn a_second_of_traffic_adds_the_speeds_and_counts_each_peer_once() {
        let mut n = Net::default();
        let tr = |peer: &str, state: &str, speed: f64| NetTransfer { peer: peer.into(), state: state.into(), speed, found: 3 };
        n.transfers.insert("a".into(), tr("p1", "InProgress", 1e6));
        n.transfers.insert("b".into(), tr("p2", "InProgress", 5e5));
        n.transfers.insert("c".into(), tr("p1", "Queued", 0.0));
        let s = net_sample(&n);
        assert_eq!((s.speed, s.active, s.queued, s.peers), (1.5e6, 2, 1, 2));
    }
}
