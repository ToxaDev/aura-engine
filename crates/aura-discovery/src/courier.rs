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
    /// Downloads cancelled while their plan was out of `plans` (between one
    /// peer's copy and the next): the next is not started. Changed under
    /// `plans`' lock.
    cancelled: std::sync::Mutex<HashSet<String>>,
    /// Albums searched lately, by artist and album: a playlist's tracks of one
    /// album share one search and come from one peer's folder.
    albums: Mutex<HashMap<String, Arc<Mutex<Option<AlbumHit>>>>>,
    /// Held while slskd (re)starts (sign-in, new shared or downloads folder):
    /// a call for the fetcher waits for it instead of meeting a slskd not logged in.
    restarting: tokio::sync::RwLock<()>,
    /// slskd seen stuck leaving the server: since when, and the last look.
    stuck: std::sync::Mutex<Stuck>,
}

#[derive(Default)]
struct Stuck {
    looked: Option<std::time::Instant>,
    since: Option<std::time::Instant>,
}

/// How often slskd's link is looked at, and how long it may stay
/// "Disconnecting" before it is restarted (it never reconnects from there).
const STUCK_LOOK: Duration = Duration::from_secs(10);
const STUCK_FOR: Duration = Duration::from_secs(30);

/// Whether to restart now: `disconnecting` seen at `now`, `since` the first
/// such look in a row (kept up to date here).
fn stuck_long(since: &mut Option<std::time::Instant>, disconnecting: bool, now: std::time::Instant) -> bool {
    if !disconnecting {
        *since = None;
        return false;
    }
    let first = *since.get_or_insert(now);
    now.duration_since(first) >= STUCK_FOR
}

/// slskd stuck "Disconnecting" for good (Soulseek.NET, seen 12.12 and 13.12:
/// no search, no download until a restart) is restarted here; looked at no
/// more than every [`STUCK_LOOK`], from the head's link badge and each fetch.
async fn heal(state: &CourierState) {
    let now = std::time::Instant::now();
    {
        let mut s = state.stuck.lock().unwrap();
        if s.looked.is_some_and(|t| now.duration_since(t) < STUCK_LOOK) {
            return;
        }
        s.looked = Some(now);
    }
    let Some(f) = state.fetcher.lock().await.clone() else { return };
    let Ok(st) = f.server_state().await else { return };
    let restart = stuck_long(&mut state.stuck.lock().unwrap().since, st.disconnecting, now);
    if !restart {
        return;
    }
    let Ok(Some(m)) = module(state, false).await else { return };
    m.note("slskd stayed \"Disconnecting\" from the Soulseek server for 30 s: restarting it");
    let _restarting = state.restarting.write().await;
    match m.start().await {
        Ok(f) => {
            *state.fetcher.lock().await = Some(Arc::new(f));
            m.note("slskd restarted and logged in again");
        }
        Err(e) => m.note(&format!("slskd restart after \"Disconnecting\" failed: {e}")),
    }
    state.stuck.lock().unwrap().since = None;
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
            cancelled: Default::default(),
            albums: Mutex::default(),
            restarting: tokio::sync::RwLock::new(()),
            stuck: std::sync::Mutex::new(Stuck::default()),
        }
    }

    /// The download queue's file (queue.rs), beside the module's folder:
    /// one for each program (`who`: the app and the streamer may run at once
    /// on one computer, each with its own queue).
    pub fn queue_file(&self, who: &str) -> Option<PathBuf> {
        let name = if who.is_empty() { "download-queue.json".to_string() } else { format!("download-queue-{who}.json") };
        (self.dir)().map(|d| d.with_file_name(name))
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
        // An official slskd from before gives way to our build (a downloading
        // file stays readable, so a track plays while it downloads); if that
        // cannot be had now, the official one serves and it is tried next time.
        Some(b) if aura_courier::install::wants_aura(&b) => install_slskd(&bin).await.unwrap_or(b),
        Some(b) => b,
        None if install => install_slskd(&bin).await?,
        None => return Ok(None),
    };
    let opened = Arc::new(LocalSlskd::open(&dir, service).map_err(|e| e.to_string())?);
    *m = Some(opened.clone());
    Ok(Some(opened))
}

impl CourierState {
    /// The app or the streamer is quitting: ends slskd now (the process exits
    /// without dropping this state, and slskd would stay on in the background).
    pub fn shutdown(&self) {
        if let Ok(m) = self.module.try_lock() {
            if let Some(m) = m.as_ref() {
                m.kill_now();
            }
        }
    }
}

async fn fetcher(state: &CourierState) -> Result<Arc<TrackFetcher>, String> {
    // A restart under way: wait for it.
    drop(state.restarting.read().await);
    state.fetcher.lock().await.clone().ok_or_else(|| "Not signed in to Soulseek".to_string())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CourierInfo {
    /// The slskd service is installed.
    pub(crate) installed: bool,
    /// Signed in: tracks can be fetched.
    pub(crate) signed_in: bool,
    pub(crate) username: Option<String>,
    pub(crate) downloads_dir: Option<String>,
    /// Whether the listen port is open on the router, in words (None: not installed).
    pub(crate) port_forward: Option<String>,
    /// The router forwards the listen port to this machine.
    pub(crate) port_open: bool,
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

/// The Soulseek server's ports: a link to them is not a peer.
const SERVER_PORTS: [u16; 2] = [2242, 2271];

/// Whether other Soulseek users can reach this machine, and who it is
/// connected with now: the head's NET badge shows it (Anton 11.12).
#[derive(serde::Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CourierLink {
    /// Signed in and the service up.
    running: bool,
    listen_port: Option<u16>,
    /// "open" (someone came in, or the router forwards the port), "mapped"
    /// (the router forwards it, nobody came in yet), "checking", "closed"
    /// (no router answered and nobody came in), "nat" (the router's own
    /// address is private), "taken", "error", "off" (forwarding off) or
    /// "idle" (Soulseek not running).
    port: &'static str,
    /// "UPnP", "NAT-PMP", or "manual" when others came in with no router answer.
    via: Option<String>,
    external_ip: Option<String>,
    /// The module's own words on the router.
    words: Option<String>,
    /// Peers connected to our port now (None: cannot be counted here).
    incoming: Option<usize>,
    /// Peers we connected to now.
    outgoing: Option<usize>,
}

/// The port's state as one word, from the router's answer and the peers in.
fn port_word(p: &aura_courier::portmap::PortMapState, incoming: Option<usize>) -> (&'static str, Option<String>) {
    use aura_courier::portmap::PortMapState as P;
    let came_in = incoming.is_some_and(|n| n > 0);
    match p {
        P::Mapped { behind_another_nat: true, via, .. } if !came_in => ("nat", Some(via.to_string())),
        P::Mapped { via, .. } => (if came_in { "open" } else { "mapped" }, Some(via.to_string())),
        _ if came_in => ("open", Some("manual".into())),
        P::Pending => ("checking", None),
        P::NoRouter => ("closed", None),
        P::PortTaken(_) => ("taken", None),
        P::Failed(_) => ("error", None),
        P::Off => ("off", None),
    }
}

/// See [`CourierLink`]; cheap enough for every few seconds.
pub async fn courier_link(state: &CourierState) -> Result<CourierLink, String> {
    heal(state).await;
    let signed_in = state.fetcher.lock().await.is_some();
    let m = if signed_in { module(state, false).await? } else { None };
    let Some(m) = m else {
        return Ok(CourierLink { running: false, listen_port: None, port: "idle", via: None, external_ip: None, words: None, incoming: None, outgoing: None });
    };
    let listen = m.settings().await.listen_port;
    let status = m.port_status().await;
    let links = tokio::task::spawn_blocking(move || aura_core::net_links::links(listen, &SERVER_PORTS)).await.ok().flatten();
    let incoming = links.map(|l| l.incoming);
    let (port, via) = port_word(&status, incoming);
    let external_ip = match &status {
        aura_courier::portmap::PortMapState::Mapped { external_ip, .. } => external_ip.clone(),
        _ => None,
    };
    Ok(CourierLink {
        running: true,
        listen_port: Some(listen),
        port,
        via,
        external_ip,
        words: Some(status.to_string()),
        incoming,
        outgoing: links.map(|l| l.outgoing),
    })
}

/// Starts the service (installing it the first time when `install`) and
/// signs in with the saved account. `signedIn: false` with `installed: true`
/// = no saved account yet: ask for a name and password.
pub async fn courier_init(emit: &Emit, state: &CourierState, install: Option<bool>) -> Result<CourierInfo, String> {
    start_net(emit, &state.net);
    if state.fetcher.lock().await.is_none() {
        if let Some(m) = module(state, install.unwrap_or(false)).await? {
            let _restarting = state.restarting.write().await;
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
    let _restarting = state.restarting.write().await;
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
    {
        let _restarting = state.restarting.write().await;
        m.set_downloads_dir(dir).await.map_err(|e| e.to_string())?;
    }
    info(state).await
}

/// The folders shared with the Soulseek network (empty: nothing shared).
/// The page sends the library's music folders only after the listener
/// agreed to share them, and an empty list when they turn it off.
pub async fn courier_set_shared(state: &CourierState, dirs: Vec<String>) -> Result<(), String> {
    let m = module(state, false).await?.ok_or("The Courier service is not installed")?;
    // A music folder on a drive that is not plugged in now is left out.
    let dirs = dirs.into_iter().map(|d| PathBuf::from(d.trim())).filter(|d| d.is_dir()).collect();
    let _restarting = state.restarting.write().await;
    m.set_shared_dirs(dirs).await.map_err(|e| e.to_string())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchResult {
    /// "Started" | "NotFound" | "Unavailable" | "NoBetter" (Upgrade: copies
    /// were found, none better than the file there is).
    pub(crate) status: String,
    /// The download's id for `courier_wait` / `courier_cancel` (Started);
    /// it stays the same when another peer takes over.
    pub(crate) id: Option<String>,
    pub(crate) filename: Option<String>,
    /// e.g. "FLAC 24/96".
    pub(crate) quality: Option<String>,
    /// How many matching copies the search found.
    pub(crate) found: usize,
    /// The chosen copy's size in bytes (Started).
    pub(crate) size: Option<u64>,
    /// The peer and its full path of the file (Started): kept by the page, so
    /// a download cut by closing the app goes on from the same copy.
    pub(crate) peer: Option<String>,
    pub(crate) path: Option<String>,
}

/// A download the page had running when the app was closed: the same file
/// from the same peer. slskd keeps the part it has and goes on from there.
#[derive(serde::Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Resume {
    #[serde(default)]
    pub id: Option<String>,
    pub peer: String,
    pub path: String,
    #[serde(default)]
    pub size: u64,
}

fn codec_of(path: &str) -> aura_courier::Codec {
    use aura_courier::Codec as C;
    match path.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "flac" => C::Flac,
        "wav" => C::Wav,
        "aif" | "aiff" => C::Aiff,
        "ape" => C::Ape,
        "wv" => C::WavPack,
        "m4a" | "alac" => C::Alac,
        "dsf" | "dff" => C::Dsd,
        "aac" => C::Aac,
        "ogg" => C::Vorbis,
        "opus" => C::Opus,
        "wma" => C::Wma,
        _ => C::Mp3,
    }
}

/// Picks up a cut download: the transfer slskd still has, or the same file
/// asked again from the same peer. When that peer fails, the track's own
/// search takes over as for any download (the plan's fallback).
async fn resumed(f: &TrackFetcher, r: &Resume, query: &str, title: Option<&str>) -> Option<Plan> {
    let quality = aura_courier::Quality { codec: codec_of(&r.path), bit_depth: None, sample_rate: None, bitrate_kbps: None };
    let mut dl = Download { id: r.id.clone().unwrap_or_default(), username: r.peer.clone(), filename: r.path.clone(), size: r.size, quality, found: 1 };
    let alive = !dl.id.is_empty() && f.status(&dl).await.is_ok_and(|s| s.state != DownloadState::Failed);
    if !alive {
        let c = Candidate {
            username: r.peer.clone(),
            filename: r.path.clone(),
            size: r.size,
            quality: dl.quality.clone(),
            duration_secs: None,
            peer: aura_courier::PeerInfo { has_free_slot: true, queue_length: 0, upload_speed: 0 },
            match_score: 1.0,
        };
        dl = f.download(&c).await.ok()?;
    }
    let tried = HashSet::from([r.peer.clone()]);
    Some(Plan { current: dl, rest: Vec::new(), tried, found: 1, album: false, fallback: Some(query.to_string()), title: title.map(String::from) })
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
/// How long an album search's answer is used for the album's other tracks.
const ALBUM_CACHE_TTL: Duration = Duration::from_secs(10 * 60);
/// A track queued behind another of ours at the same peer (an album from one
/// folder) waits its turn this long at most.
const ALBUM_QUEUE_PATIENCE: Duration = Duration::from_secs(10 * 60);
/// How often a transfer is checked for giving up (`aura_courier::limits`).
const WATCH_EVERY: Duration = Duration::from_secs(2);

// The rules of which copies are the song and in which order they are tried
// are JavaScript (`desktop-app/src/rules/50-courier.js`, run by `aura_rules`):
// they change with an interface update. Here: the copies as the rules see
// them, and their answers applied.

/// A copy as the rules see it; `wait`: its place in the order of who sends soonest.
fn candidate_fact(c: &Candidate, wait: usize) -> serde_json::Value {
    serde_json::json!({
        "filename": c.filename,
        "lossless": c.quality.is_lossless(),
        "hires": c.quality.is_hires(),
        "kbps": c.quality.bitrate_kbps,
        "rate": c.quality.sample_rate,
        "secs": c.duration_secs,
        "match": c.match_score,
        "wait": wait,
        "speed": c.peer.upload_speed,
    })
}

/// The copies as the rules see them, each with its place in the peers' order.
fn candidate_facts(all: &[Candidate]) -> serde_json::Value {
    let mut order: Vec<usize> = (0..all.len()).collect();
    order.sort_by(|a, b| all[*a].peer.wait_key().cmp(&all[*b].peer.wait_key()));
    let mut wait = vec![0usize; all.len()];
    let mut place = 0;
    for (n, i) in order.iter().enumerate() {
        if n > 0 && all[order[n - 1]].peer.wait_key() != all[*i].peer.wait_key() {
            place += 1;
        }
        wait[*i] = place;
    }
    serde_json::Value::Array(all.iter().zip(wait).map(|(c, w)| candidate_fact(c, w)).collect())
}

impl BetterThan {
    /// The file there is as the rules see it.
    fn fact(&self) -> serde_json::Value {
        let q = self.quality();
        serde_json::json!({
            "lossless": q.is_lossless(),
            "hires": q.is_hires(),
            "kbps": q.bitrate_kbps,
            "rate": q.sample_rate,
            "title": self.title,
            "artist": self.artist,
            "secs": self.secs,
            "again": self.again,
        })
    }
}

/// The copies picked by the indexes a rule answered.
fn picked(all: &[Candidate], idx: &serde_json::Value) -> Option<Vec<Candidate>> {
    idx.as_array()?.iter().map(|i| all.get(i.as_u64()? as usize).cloned()).collect()
}

/// What the rules took of a search's copies.
struct Chosen {
    /// The copies of the song, in the order they are tried.
    ranked: Vec<Candidate>,
    /// Of those, the ones better than the file there is (Upgrade, Download again).
    better: Option<Vec<Candidate>>,
}

/// The rules' choice of a search's copies (`rules.courier_choose`). Should
/// the rules fail, the copies in the module's own order (best quality first).
fn choose(query: &str, title: Option<&str>, whole: Option<&str>, now: Option<&BetterThan>, all: Vec<Candidate>) -> Chosen {
    let arg = serde_json::json!({
        "query": query,
        "title": title,
        "whole": whole,
        "now": now.map(BetterThan::fact),
        "list": candidate_facts(&all),
    });
    match aura_rules::call("courier_choose", &arg) {
        Ok(v) => {
            let ranked = picked(&all, &v["ranked"]).unwrap_or_default();
            let better = now.map(|_| picked(&all, &v["better"]).unwrap_or_default());
            Chosen { ranked, better }
        }
        Err(e) => {
            eprintln!("[Courier] rules: {e}");
            Chosen { better: now.map(|_| all.clone()), ranked: all }
        }
    }
}

/// An album folder's copies of a track, as tried (`rules.courier_album`).
fn album_tried(all: Vec<Candidate>) -> Vec<Candidate> {
    match aura_rules::call("courier_album", &serde_json::json!({ "list": candidate_facts(&all) })) {
        Ok(v) => picked(&all, &v).unwrap_or_default(),
        Err(e) => {
            eprintln!("[Courier] rules: {e}");
            all.into_iter().take(3).collect()
        }
    }
}

/// Whether a file's tag title names another recording than `asked` (`rules.courier_other_recording`).
fn other_recording(asked: &str, tag: &str) -> bool {
    aura_rules::call("courier_other_recording", &serde_json::json!({ "asked": asked, "tag": tag })).ok().and_then(|v| v.as_bool()).unwrap_or(false)
}

/// The file a track has now (Upgrade): only a copy strictly better than it
/// is fetched. `codec`: the file's type ("flac", "mp3", "dsd"…); `bits`,
/// `rate` (Hz) and `kbps` as the library read them.
#[derive(serde::Deserialize, Default, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct BetterThan {
    #[serde(default)]
    pub codec: String,
    #[serde(default)]
    pub bits: Option<u32>,
    #[serde(default)]
    pub rate: Option<u32>,
    #[serde(default)]
    pub kbps: Option<u32>,
    /// The track's own title and artist: a copy is the same recording only
    /// when its file's title is the title and its path names the artist.
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    /// The file's length (s): a copy of another length is another take.
    #[serde(default)]
    pub secs: Option<f64>,
    /// Download again (Anton 24.12: the file there is broken): any copy of
    /// the same recording will do, the best first — the quality the broken
    /// file claims is no floor (only 24-bit copies left, none would send).
    #[serde(default)]
    pub again: bool,
}

impl BetterThan {
    fn quality(&self) -> aura_courier::Quality {
        use aura_courier::Codec as C;
        let c = self.codec.trim().trim_start_matches('.').to_ascii_lowercase();
        let codec = match c.as_str() {
            _ if c.starts_with("dsd") => C::Dsd,
            "vorbis" => C::Vorbis,
            "wavpack" => C::WavPack,
            "alac" => C::Alac,
            _ => codec_of(&format!("x.{c}")),
        };
        let pos = |v: Option<u32>| v.filter(|n| *n > 0);
        aura_courier::Quality { codec, bit_depth: pos(self.bits), sample_rate: pos(self.rate), bitrate_kbps: pos(self.kbps) }
    }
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
    /// The asked title: a copy found by the fallback search holds it in its name.
    title: Option<String>,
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
    album_tried(folders.iter().filter_map(|a| a.find_track(title)).collect())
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
    need: Option<String>,
    resume: Option<Resume>,
    take: Option<String>,
    better_than: Option<BetterThan>,
) -> Result<FetchResult, String> {
    start_net(emit, &state.net);
    heal(state).await;
    let f = fetcher(state).await?;
    // The track's title as the page knows it (its search plan gives it).
    let asked_title = title.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(String::from);
    if let Some(r) = resume.as_ref().filter(|r| !r.peer.is_empty() && !r.path.is_empty()) {
        if let Some(plan) = resumed(&f, r, &query, asked_title.as_deref()).await {
            return Ok(started(state, plan).await);
        }
    }
    let busy = busy_peers(state).await;
    let mut tried = HashSet::new();
    // Upgrade looks at the track's own copies only (`better_than`).
    if let (Some(artist), Some(album), Some(title), None) = (artist.as_deref(), album.as_deref(), title.as_deref(), better_than.as_ref()) {
        if is_album(album) && !title.trim().is_empty() {
            let folders = album_folders(state, &f, artist, album).await;
            let mut rest = album_candidates(&folders, title);
            let found = rest.len();
            if found > 0 {
                if let Some(dl) = start_next(&f, &mut rest, &mut tried, &busy, true).await {
                    let plan = Plan { current: dl, rest, tried, found, album: true, fallback: Some(query), title: asked_title.clone() };
                    return Ok(started(state, plan).await);
                }
            }
        }
    }
    // `need`: words that must be in the path though not searched for (an artist the server will not search by name).
    let matching = match need.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => format!("{query} {n}"),
        None => query.clone(),
    };
    let all = f.search_matching(&query, &matching).await.map_err(|e| e.to_string())?;
    // Searched by the title alone, its words anywhere in the path are not
    // enough (Anton 12.12: "Future – LIKE ME" came as The Flaming Lips' "Hit Me
    // Like You Did the First Time" from "…Future Head"): the file's own title is the title.
    // A title searched for without its last word (a phrase the server will not
    // search for) comes with `title`: the file's title is the whole one.
    // Else the file's name holds the title (the rules).
    let whole = need.as_deref().is_some_and(|n| !n.trim().is_empty()).then(|| title.as_deref().map(str::trim).filter(|t| !t.is_empty()).unwrap_or(&query));
    // `take`: the version the track's title names ("edit", "live"…), not searched for (too few files say it).
    let ranked_by = match take.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => format!("{query} {t}"),
        None => query.clone(),
    };
    let chosen = choose(&ranked_by, asked_title.as_deref(), whole, better_than.as_ref(), all);
    let mut rest = chosen.ranked;
    let found = rest.len();
    if found == 0 {
        return Ok(FetchResult { status: "NotFound".into(), id: None, filename: None, quality: None, found: 0, size: None, peer: None, path: None });
    }
    // Upgrade: copies were found, none better than the file there is.
    if let Some(better) = chosen.better {
        rest = better;
        if rest.is_empty() {
            return Ok(FetchResult { status: "NoBetter".into(), id: None, filename: None, quality: None, found, size: None, peer: None, path: None });
        }
    }
    let Some(dl) = start_next(&f, &mut rest, &mut tried, &busy, false).await else {
        return Ok(FetchResult { status: "Unavailable".into(), id: None, filename: None, quality: None, found, size: None, peer: None, path: None });
    };
    Ok(started(state, Plan { current: dl, rest, tried, found, album: false, fallback: None, title: asked_title }).await)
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
        peer: Some(dl.username.clone()),
        path: Some(dl.filename.clone()),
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
    pub(crate) state: String,
    /// The finished file's full path (Succeeded).
    pub(crate) path: Option<String>,
    pub(crate) error: Option<String>,
}

/// Whether to give up a transfer now (`aura_courier::limits`). With other
/// peers left (`spare`): too long in the peer's queue, far back in it, a
/// peer slskd cannot reach, silent, or too slow for what is left. The last
/// copy: only when it does not move for long (`verdict_alone`), so the
/// track ends as failed instead of hanging. A track of an album queued
/// behind another of ours that the same peer is sending waits its turn (up
/// to `ALBUM_QUEUE_PATIENCE`).
fn give_up(watch: &TransferWatch, now: std::time::Instant, behind_our_own: bool, spare: bool) -> Option<GiveUp> {
    let v = if spare { watch.verdict(now) } else { watch.verdict_alone(now) }?;
    if matches!(v, GiveUp::Queued | GiveUp::DeepQueue) && behind_our_own && watch.in_state(now) < ALBUM_QUEUE_PATIENCE {
        return None;
    }
    Some(v)
}

/// Runs `waiting` until it ends, or until `verdict` (asked every `every`)
/// gives it up: then at once, not when slskd gets round to saying the
/// transfer ended (a peer it keeps retrying stays `Queued, Locally`).
async fn until_given_up<T>(
    waiting: impl std::future::Future<Output = T>,
    every: Duration,
    mut verdict: impl FnMut() -> Option<GiveUp>,
) -> Result<T, GiveUp> {
    tokio::pin!(waiting);
    loop {
        tokio::select! {
            r = &mut waiting => return Ok(r),
            _ = tokio::time::sleep(every) => {
                if let Some(v) = verdict() {
                    return Err(v);
                }
            }
        }
    }
}

/// Follows one transfer; gives it up (cancels it) when it is not worth
/// waiting for (`give_up`). Ok(Ok(status)) when it ended, Ok(Err(why)) when
/// given up.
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
    let seen = SyncMutex::new(TransferWatch::new(Instant::now()));
    let quality = dl.quality.to_string();
    let waiting = f.wait(dl, Duration::from_millis(500), |s| {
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
    });
    let verdict = || {
        // Another of ours that this peer is sending now: this one is next in line.
        let behind = album
            && net.lock().unwrap().transfers.iter().any(|(k, t)| k.as_str() != id && t.peer == dl.username && t.state == "InProgress");
        give_up(&seen.lock().unwrap(), Instant::now(), behind, spare)
    };
    match until_given_up(waiting, WATCH_EVERY, verdict).await {
        Ok(end) => end.map(Ok).map_err(|e| e.to_string()),
        Err(v) => {
            f.cancel(dl).await;
            Ok(Err(v))
        }
    }
}

/// Waits for a started download to end, sending `courier-progress` events
/// on the way; a stalled or refused peer is replaced by the next one. On
/// success, the file's full path.
pub async fn courier_wait(emit: &Emit, state: &CourierState, id: String) -> Result<WaitResult, String> {
    let r = wait_plan(emit, state, &id).await;
    state.net.lock().unwrap().transfers.remove(&id);
    state.cancelled.lock().unwrap().remove(&id);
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
        let (dl, spare, album, found, asked) = {
            let plans = state.plans.lock().await;
            let p = plans.get(&id).ok_or("No such download")?;
            (p.current.clone(), p.has_spare(), p.album, p.found, p.title.clone())
        };
        let end = follow(emit, &f, &id, &dl, spare, album, &state.net, found).await;
        let last_error: Option<String> = match end {
            Ok(Ok(s)) if s.state == DownloadState::Succeeded => {
                let m = module(state, false).await?.ok_or("The Courier service is not installed")?;
                let landed_at = landed(m.downloads_dir().await.join(dl.expected_relative_path())).await;
                // Read to its end before it is taken (Anton 24.12: a copy
                // whose header said 3:42 held 30 s of sound — the player
                // went on to the next track after them). One cut short goes
                // off the disk, and the next peer's copy is fetched.
                // Its own tags name another recording (Anton 25.12: "Dirt Off
                // Your Shoulder.flac" held the Linkin Park mash-up): the next copy.
                let wrong = match cut_copy(&landed_at).await {
                    Some(why) => Some(why),
                    None => wrong_copy(&landed_at, asked.as_deref()).await,
                };
                match wrong {
                    Some(why) => {
                        aura_core::aelog!("[COURIER] {} from {}: {why}; the next copy", landed_at.display(), dl.username);
                        let _ = tokio::fs::remove_file(&landed_at).await;
                        f.cancel(&dl).await; // off slskd's list
                        Some(why)
                    }
                    None => {
                        state.plans.lock().await.remove(&id);
                        let path = landed_at.to_string_lossy().into_owned();
                        return Ok(WaitResult { state: "Succeeded".into(), path: Some(path), error: None });
                    }
                }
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
                    plan.rest = choose(&q, plan.title.as_deref(), None, None, all).ranked;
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
                let mut plans = state.plans.lock().await;
                // Cancelled while the next copy was being found: it stops too.
                if state.cancelled.lock().unwrap().remove(&id) {
                    drop(plans);
                    f.cancel(&next).await;
                    return Ok(WaitResult { state: "Failed".into(), path: None, error: Some("Cancelled".into()) });
                }
                plan.current = next;
                plans.insert(id.clone(), plan);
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

/// Why a finished download is not the whole track, or None: its sound read
/// to the end is well short of the length its header tells. A file that
/// cannot be read at all is left to the library as before.
async fn cut_copy(path: &std::path::Path) -> Option<String> {
    let p = path.to_path_buf();
    let (read, header) = tokio::task::spawn_blocking(move || aura_core::player::waveform::sound_length(&p)).await.ok()?.ok()?;
    aura_core::player::waveform::cut_short(read, header).then(|| format!("cut short: {} of sound of {}", clock(read), clock(header)))
}

/// Why a finished download is another recording than the title asked, by
/// the title in its own tags, or None (no tags, no title asked, the same).
async fn wrong_copy(path: &std::path::Path, asked: Option<&str>) -> Option<String> {
    let asked = asked?.to_string();
    let p = path.to_path_buf();
    let tags = tokio::task::spawn_blocking(move || aura_core::library::tags::read(&p)).await.ok()?.ok()?;
    other_recording(&asked, &tags.title).then(|| format!("its tags name another recording: \"{}\"", tags.title))
}

fn clock(s: f64) -> String {
    let s = s.max(0.0).round() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// Cancels a started download.
pub async fn courier_cancel(state: &CourierState, id: String) -> Result<(), String> {
    let plan = {
        let mut plans = state.plans.lock().await;
        let plan = plans.remove(&id);
        // Between two copies (`wait_plan`): the next one is not started.
        if plan.is_none() {
            state.cancelled.lock().unwrap().insert(id.clone());
        }
        plan
    };
    state.net.lock().unwrap().transfers.remove(&id);
    if let (Some(p), Ok(f)) = (plan, fetcher(state).await) {
        f.cancel(&p.current).await;
    }
    Ok(())
}

// ── Download and play: the file while it downloads ─────────────────────

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Partial {
    /// The file as it lands, in slskd's folder of unfinished downloads.
    path: Option<String>,
    /// Bytes on the disk so far.
    bytes: u64,
    /// Bytes when whole.
    size: u64,
    /// The address the player plays it at while it grows (`player_radio`).
    url: Option<String>,
    /// The file is there but cannot be read while it downloads (slskd on Windows keeps it to itself): it plays once whole.
    locked: bool,
}

/// slskd's folder of unfinished downloads: its settings' `incomplete:`,
/// else its own folder's `incomplete`.
fn incomplete_dir(data: &std::path::Path) -> PathBuf {
    let own = data.join("slskd");
    let said = std::fs::read_to_string(own.join("slskd.yml")).ok().and_then(|y| {
        y.lines().find_map(|l| {
            let v = l.trim().strip_prefix("incomplete:")?.trim().trim_matches(|c| c == '\'' || c == '"');
            (!v.is_empty()).then(|| PathBuf::from(v))
        })
    });
    said.unwrap_or_else(|| own.join("incomplete"))
}

/// Where a finished download lies. slskd says "Succeeded" a moment before it
/// moves the file out of its unfinished folder (13.12: Cosmic Girl was looked
/// for 14 ms early, "the downloaded file is not there"), and a name already
/// taken there gets "_<digits>" before its extension: waited for, up to 15 s.
async fn landed(expected: PathBuf) -> PathBuf {
    let until = std::time::Instant::now() + Duration::from_secs(15);
    loop {
        if expected.is_file() {
            return expected;
        }
        if let Some(p) = renamed(&expected) {
            return p;
        }
        if std::time::Instant::now() >= until {
            return expected;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// `name_<digits>.ext` next to `name.ext`, the newest one.
fn renamed(expected: &std::path::Path) -> Option<PathBuf> {
    let dir = expected.parent()?;
    let stem = expected.file_stem()?.to_string_lossy().into_owned();
    let ext = expected.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    let mut best: Option<(PathBuf, std::time::SystemTime)> = None;
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        let (Some(s), Some(x)) = (p.file_stem().map(|s| s.to_string_lossy().into_owned()), p.extension().map(|x| x.to_string_lossy().into_owned())) else { continue };
        let Some(tail) = s.strip_prefix(&stem).and_then(|t| t.strip_prefix('_')) else { continue };
        if x != ext || tail.is_empty() || !tail.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let Ok(t) = e.metadata().and_then(|m| m.modified()) else { continue };
        if best.as_ref().is_none_or(|b| t > b.1) {
            best = Some((p, t));
        }
    }
    best.map(|b| b.0)
}

/// The newest file named `name` under `dir`, a few folders deep (slskd keeps
/// an unfinished download under the sender's name and the sender's folders).
fn newest_named(dir: &std::path::Path, name: &str, depth: usize) -> Option<(PathBuf, std::time::SystemTime)> {
    let mut best: Option<(PathBuf, std::time::SystemTime)> = None;
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        let Ok(m) = e.metadata() else { continue };
        let hit = if m.is_dir() {
            if depth == 0 { None } else { newest_named(&p, name, depth - 1) }
        } else if p.file_name().is_some_and(|n| n.to_string_lossy() == name) {
            m.modified().ok().map(|t| (p, t))
        } else {
            None
        };
        if let Some(h) = hit {
            if best.as_ref().is_none_or(|b| h.1 > b.1) {
                best = Some(h);
            }
        }
    }
    best
}

/// The download `id` as it lands: its file in slskd's unfinished folder and
/// the bytes there, and the address the player plays it at while it grows
/// (the engine reads only a path allowed here). `path: None` while the
/// sender has sent nothing yet.
pub async fn courier_partial(state: &CourierState, id: String) -> Result<Partial, String> {
    let dl = state.plans.lock().await.get(&id).map(|p| p.current.clone()).ok_or("No such download")?;
    let dir = incomplete_dir(&data_dir(state)?).join(&dl.username);
    let name = dl.file_name().to_string();
    let size = dl.size;
    let found = tokio::task::spawn_blocking(move || newest_named(&dir, &name, 12)).await.map_err(|e| e.to_string())?;
    Ok(match found {
        Some((p, _)) => {
            let bytes = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            if std::fs::File::open(&p).is_err() {
                return Ok(Partial { path: Some(p.to_string_lossy().into_owned()), bytes, size, url: None, locked: true });
            }
            aura_core::player::radio::growing::allow(&p);
            Partial { url: Some(aura_core::player::radio::growing::url(&p, size)), path: Some(p.to_string_lossy().into_owned()), bytes, size, locked: false }
        }
        None => Partial { path: None, bytes: 0, size, url: None, locked: false },
    })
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

    #[test]
    fn a_download_renamed_by_slskd_is_found_by_its_digits() {
        let d = std::env::temp_dir().join(format!("aura-landed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let want = d.join("04 - Dirty Diana.flac");
        assert_eq!(renamed(&want), None);
        std::fs::write(d.join("04 - Dirty Diana_639324402604707377.flac"), b"x").unwrap();
        std::fs::write(d.join("04 - Dirty Diana_live.flac"), b"x").unwrap();
        assert_eq!(renamed(&want), Some(d.join("04 - Dirty Diana_639324402604707377.flac")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn stuck_disconnecting_is_restarted_after_30_s_in_a_row() {
        let t0 = std::time::Instant::now();
        let mut since = None;
        assert!(!stuck_long(&mut since, true, t0));
        assert!(!stuck_long(&mut since, true, t0 + Duration::from_secs(20)));
        assert!(stuck_long(&mut since, true, t0 + Duration::from_secs(30)));
        // Back on the server in between: the count starts again.
        let mut since = None;
        assert!(!stuck_long(&mut since, true, t0));
        assert!(!stuck_long(&mut since, false, t0 + Duration::from_secs(20)));
        assert!(!stuck_long(&mut since, true, t0 + Duration::from_secs(40)));
        assert!(stuck_long(&mut since, true, t0 + Duration::from_secs(70)));
    }

    #[test]
    fn the_port_is_open_once_someone_came_in_whatever_the_router_said() {
        use aura_courier::portmap::PortMapState as P;
        let up = P::Mapped { via: "UPnP", external_ip: None, behind_another_nat: false };
        assert_eq!(port_word(&up, Some(0)), ("mapped", Some("UPnP".into())));
        assert_eq!(port_word(&up, Some(3)), ("open", Some("UPnP".into())));
        assert_eq!(port_word(&P::NoRouter, Some(0)), ("closed", None));
        assert_eq!(port_word(&P::NoRouter, None), ("closed", None));
        assert_eq!(port_word(&P::NoRouter, Some(2)), ("open", Some("manual".into())), "forwarded by hand");
        let nat = P::Mapped { via: "UPnP", external_ip: Some("10.0.0.5".into()), behind_another_nat: true };
        assert_eq!(port_word(&nat, Some(0)).0, "nat");
        assert_eq!(port_word(&P::Pending, Some(0)).0, "checking");
        assert_eq!(port_word(&P::Off, None).0, "off");
    }
    use aura_courier::{Codec, PeerInfo, Quality};

    // The rules are JavaScript now: these ask them, one by one.
    fn ask(name: &str, arg: serde_json::Value) -> serde_json::Value {
        aura_rules::call(name, &arg).unwrap_or_else(|e| panic!("{name}: {e}"))
    }
    fn yes(name: &str, arg: serde_json::Value) -> bool {
        ask(name, arg).as_bool().expect("a yes or no")
    }
    fn title_is(title: &str, filename: &str) -> bool {
        yes("courier_title_is", serde_json::json!({ "title": title, "filename": filename }))
    }
    fn name_holds_title(title: &str, filename: &str) -> bool {
        yes("courier_name_holds_title", serde_json::json!({ "title": title, "filename": filename }))
    }
    fn not_the_song(query: &str, filename: &str) -> bool {
        yes("courier_not_the_song", serde_json::json!({ "query": query, "filename": filename }))
    }
    fn other_version(query: &str, filename: &str) -> bool {
        yes("courier_other_version", serde_json::json!({ "query": query, "filename": filename }))
    }
    fn rank(query: &str, all: Vec<Candidate>) -> Vec<Candidate> {
        choose(query, None, None, None, all).ranked
    }
    fn quality_of(q: &Quality) -> serde_json::Value {
        ask("courier_quality", serde_json::json!({ "lossless": q.is_lossless(), "hires": q.is_hires(), "kbps": q.bitrate_kbps, "rate": q.sample_rate }))
    }
    fn tier(q: &Quality) -> u64 {
        quality_of(q)["tier"].as_u64().unwrap()
    }
    fn lossy_kbps(q: &Quality) -> u64 {
        quality_of(q)["lossyKbps"].as_u64().unwrap()
    }
    fn lossy_rate(q: &Quality) -> u64 {
        quality_of(q)["lossyRate"].as_u64().unwrap()
    }
    fn standard_rate(q: &Quality) -> bool {
        quality_of(q)["standard"].as_bool().unwrap()
    }
    impl BetterThan {
        fn same_track(&self, filename: &str) -> bool {
            yes("courier_same_track", serde_json::json!({ "now": self.fact(), "filename": filename }))
        }
    }

    /// Cancel pressed while a download goes over to another peer's copy
    /// (its plan out of `plans`): kept, so the next copy is not started;
    /// a cancel of a running one (its plan there) needs no mark.
    #[tokio::test]
    async fn a_cancel_between_two_copies_stops_the_next() {
        let st = CourierState::new(|| None);
        courier_cancel(&st, "7".into()).await.unwrap();
        assert!(st.cancelled.lock().unwrap().contains("7"));
        let busy = Plan {
            current: Download {
                id: "8".into(),
                username: "u".into(),
                filename: "a.flac".into(),
                size: 1,
                quality: Quality { codec: Codec::Flac, bit_depth: None, sample_rate: None, bitrate_kbps: None },
                found: 1,
            },
            rest: Vec::new(),
            tried: HashSet::new(),
            found: 1,
            album: false,
            fallback: None,
            title: None,
        };
        st.plans.lock().await.insert("8".into(), busy);
        courier_cancel(&st, "8".into()).await.unwrap();
        assert!(st.plans.lock().await.is_empty(), "the plan is gone: no next copy");
        assert!(!st.cancelled.lock().unwrap().contains("8"));
    }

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
    fn a_copy_of_another_length_is_not_offered_when_most_agree() {
        let with = |user: &str, secs: u32| Candidate { duration_secs: Some(secs), ..cand(user, &format!("{user}\\Papercut.flac"), Codec::Flac, Some(16), Some(44100), true, 0, 100) };
        // The mash-up has the best peer, yet three copies say 3:05.
        let mut fast = with("mashup", 153);
        fast.peer.upload_speed = 9999;
        let r = rank("Linkin Park - Papercut", vec![fast.clone(), with("a", 185), with("b", 184), with("c", 186)]);
        assert!(r.iter().all(|c| c.username != "mashup"), "the 2:33 copy is dropped");
        // Two copies only: it is kept, but tried last.
        let r = rank("Linkin Park - Papercut", vec![fast, with("a", 185), with("b", 184)]);
        assert_eq!(r.last().unwrap().username, "mashup");
        assert_eq!(r.len(), 3);
    }

    #[test]
    fn a_title_searched_alone_is_the_files_own_title() {
        assert!(title_is("LIKE ME", r"@@x\Music\Future\Singles\03 - Future - Like Me (feat. 42 Dugg).flac"));
        assert!(title_is("Like Me", "Like Me.mp3"));
        assert!(!title_is("LIKE ME", r"@@x\The Flaming Lips\Hit to Death in the Future Head\02 - Hit Me Like You Did the First Time.flac"));
        assert!(!title_is("LIKE ME", r"@@x\The Beths\Future Me Hates Me\05 - You Wouldn't Like Me.flac"));
    }

    #[test]
    fn an_a_cappella_or_a_backing_track_is_not_the_song_unless_asked() {
        // Anton 22.12: a DJ pool's a cappella of "Let Me Forget You".
        let acc = r"@@x\Late Night Record Pool\Warriner, Loryn - Let Me Forget You (Acc) (Extended) 130.mp3";
        assert!(not_the_song("Warriner Loryn Let Me Forget You", acc));
        assert!(!not_the_song("Warriner Loryn Let Me Forget You", r"@@y\Warriner - Let Me Forget You.mp3"));
        assert!(!not_the_song("Warriner Loryn Let Me Forget You", r"@@y\Warriner - Let Me Forget You (Extended Mix).flac"), "an extended mix is the song, only tried last");
        assert!(not_the_song("Daft Punk Get Lucky", "Daft Punk - Get Lucky (Instrumental).flac"));
        assert!(!not_the_song("Daft Punk Get Lucky instrumental", "Daft Punk - Get Lucky (Instrumental).flac"), "asked for");
        assert!(not_the_song("Song", "Song (Sped Up).mp3"));
        assert!(!not_the_song("Accept Balls to the Wall", "Accept - Balls to the Wall.flac"), "a word that starts with acc is not acc");
        assert!(other_version("Let Me Forget You", "Let Me Forget You (Intro) 128.mp3"));
    }

    #[test]
    fn a_title_that_names_the_album_too_is_in_the_files_own_name() {
        // Anton 20.12: the album "Highway to Hell" holds every asked word in its path.
        let other = r"@@x\Music\AC-DC\1979 - Highway to Hell [24-192]\05 - Beating Around the Bush.flac";
        assert!(!name_holds_title("Highway to Hell", other));
        assert!(name_holds_title("Highway to Hell", r"@@y\AC-DC\Highway to Hell\01 - Highway To Hell.flac"));
        assert!(name_holds_title("Highway to Hell", r"@@y\ACDC_-_Highway_to_Hell.mp3"));
        assert!(name_holds_title("Highway to Hell (Remastered 2003)", "01 Highway to Hell.flac"));
        assert!(name_holds_title("T.N.T.", r"@@z\AC-DC\T.N.T\09 - TNT.flac"));
        assert!(name_holds_title("Don't Stop Me Now", "Queen - Dont Stop Me Now.flac"));
        assert!(name_holds_title("Rock and Roll", "Led Zeppelin - Rock & Roll.flac"));
        assert!(name_holds_title("Ёлка", "Ёлка.flac"));
        assert!(name_holds_title("Елка", r"x\Ёлка.flac"));
        assert!(!name_holds_title("Highway to Hell", r"@@x\Highway to Hell\05.flac"));
        assert!(name_holds_title("", "anything.flac"));
    }

    #[test]
    fn an_asked_version_goes_first_and_an_unasked_one_last() {
        let f = |user: &str, file: &str| cand(user, file, Codec::Flac, Some(16), Some(44100), true, 0, 100);
        let all = vec![f("album", "Ellie Goulding - Hanging On (Album Version).flac"), f("edit", "Ellie Goulding - Hanging On (Edit).flac")];
        assert_eq!(rank("Ellie Goulding Hanging On edit", all.clone())[0].username, "edit");
        assert_eq!(rank("Ellie Goulding Hanging On", all)[0].username, "album");
    }

    #[test]
    fn of_lossy_copies_the_higher_bitrate_then_44_1_khz_goes_first() {
        let mp3 = |user: &str, kbps: u32, rate: u32| {
            let mut c = cand(user, "A - B.mp3", Codec::Mp3, None, Some(rate), true, 0, 100);
            c.quality.bitrate_kbps = Some(kbps);
            c
        };
        let r = rank("A - B", vec![mp3("192", 192, 48_000), mp3("320-44", 320, 44_100), mp3("320-48", 320, 48_000), mp3("256", 256, 48_000)]);
        let users: Vec<_> = r.iter().map(|c| c.username.as_str()).collect();
        assert_eq!(users, ["320-44", "320-48", "256", "192"]);
    }

    #[test]
    fn an_upgrade_takes_the_same_recording_only() {
        let b = BetterThan { codec: "mp3".into(), kbps: Some(128), title: "Get Some".into(), artist: "Warner & Chappell Productions".into(), ..now("mp3", None, None, Some(128)) };
        assert!(!b.same_track(r"music\flac\artists\Hithouse\Hithouse [ARS]\05 - Everybody (Got To Get Some).flac"));
        assert!(b.same_track(r"Music\Warner Chappell\Warner & Chappell Productions - Get Some.flac"));
        assert!(!b.same_track(r"Music\Various\03 - Get Some.flac"));
        let s = BetterThan { title: "Cold Water (Remastered)".into(), artist: "Major Lazer feat. Justin Bieber".into(), ..now("mp3", None, None, Some(192)) };
        assert!(s.same_track(r"Major Lazer\Peace Is The Mission\02 - Cold Water.flac"));
    }

    fn now(codec: &str, bits: Option<u32>, rate: Option<u32>, kbps: Option<u32>) -> BetterThan {
        BetterThan { codec: codec.into(), bits, rate, kbps, title: String::new(), artist: String::new(), secs: None, again: false }
    }

    fn mp3(user: &str, file: &str, kbps: u32, rate: u32) -> Candidate {
        let mut c = cand(user, file, Codec::Mp3, None, Some(rate), true, 0, 100);
        c.quality.bitrate_kbps = Some(kbps);
        c
    }

    fn better_users(query: &str, all: Vec<Candidate>, have: &BetterThan) -> Vec<String> {
        choose(query, None, None, Some(have), all).better.unwrap().into_iter().map(|c| c.username).collect()
    }

    #[test]
    fn upgrade_of_an_mp3_128_takes_a_higher_bitrate_or_lossless_only() {
        let have = now("mp3", None, Some(44_100), Some(128));
        let all = vec![
            mp3("320", "A - B.mp3", 320, 44_100),
            mp3("128-48", "A - B.mp3", 128, 48_000),
            mp3("128-44", "A - B.mp3", 128, 44_100),
            mp3("160", "A - B.mp3", 160, 44_100),
            cand("flac", "A - B.flac", Codec::Flac, Some(16), Some(44_100), true, 0, 100),
        ];
        assert_eq!(better_users("A - B", all, &have), ["flac", "320", "160"]);
        // The same bitrate at 44.1 kHz is better than a 48 kHz one; the same one is not.
        let have48 = now("MP3", None, Some(48_000), Some(128));
        assert_eq!(better_users("A - B", vec![mp3("128-44", "A - B.mp3", 128, 44_100), mp3("128-48", "A - B.mp3", 128, 48_000)], &have48), ["128-44"]);
    }

    #[test]
    fn upgrade_takes_no_copy_of_another_length() {
        // "Mami" of 201 s: a 172 s copy is another take (13.12, self-test).
        let have = BetterThan { secs: Some(201.6), ..now("mp3", None, Some(44_100), Some(192)) };
        let with = |user: &str, secs: Option<u32>| Candidate { duration_secs: secs, ..mp3(user, "A - B.mp3", 320, 44_100) };
        let all = vec![with("short", Some(172)), with("same", Some(202)), with("unknown", None)];
        assert_eq!(better_users("A - B", all, &have), ["same", "unknown"]);
    }

    #[test]
    fn a_copy_whose_tags_name_another_recording_is_told() {
        // Anton 25.12: "Dirt Off Your Shoulder.flac" was the mash-up.
        assert!(other_recording("Dirt Off Your Shoulder", "Dirt Off Your Shoulder / Lying From You"));
        assert!(other_recording("Closer", "Yeah 3x"));
        assert!(!other_recording("Closer (feat. Halsey)", "Closer"));
        assert!(!other_recording("Outside (feat. Ellie Goulding)", "Outside"));
        assert!(!other_recording("Dirt Off Your Shoulder", "Dirt Off Your Shoulder (Explicit)"));
        assert!(!other_recording("Dirt Off Your Shoulder", "01 Dirt Off Your Shoulder"));
        assert!(!other_recording("Song", "Song - 2011 Remaster"));
        assert!(!other_recording("Kino", "Кино"));
        assert!(!other_recording("Song", ""));
    }

    #[test]
    fn download_again_takes_any_copy_of_the_recording() {
        // Anton 24.12: the file there is broken; what it claims is no floor.
        let have = BetterThan { again: true, ..now("flac", Some(24), Some(44_100), Some(1400)) };
        let all = vec![
            mp3("320", "A - B.mp3", 320, 44_100),
            cand("cd", "A - B.flac", Codec::Flac, Some(16), Some(44_100), true, 0, 100),
            cand("hires", "A - B.flac", Codec::Flac, Some(24), Some(96_000), true, 0, 100),
        ];
        let mut got = better_users("A - B", all, &have);
        got.sort();
        assert_eq!(got, ["320", "cd", "hires"]);
    }

    #[test]
    fn upgrade_of_a_cd_flac_takes_hi_res_only() {
        let have = now("flac", Some(16), Some(44_100), Some(900));
        let all = vec![
            mp3("320", "A - B.mp3", 320, 44_100),
            cand("cd", "A - B.flac", Codec::Flac, Some(16), Some(44_100), true, 0, 100),
            cand("wav", "A - B.wav", Codec::Wav, Some(16), Some(44_100), true, 0, 100),
            cand("hires", "A - B.flac", Codec::Flac, Some(24), Some(96_000), true, 0, 100),
        ];
        assert_eq!(better_users("A - B", all, &have), ["hires"]);
        // Hi-res now: nothing better than another hi-res copy.
        let top = now("flac", Some(24), Some(96_000), None);
        assert!(better_users("A - B", vec![cand("hr", "A - B.flac", Codec::Flac, Some(24), Some(192_000), true, 0, 100)], &top).is_empty());
    }

    #[test]
    fn upgrade_never_takes_another_version() {
        let have = now("mp3", None, Some(44_100), Some(128));
        let all = vec![
            cand("remix", "A - B (Club Remix).flac", Codec::Flac, Some(24), Some(96_000), true, 0, 100),
            cand("live", "A - B (Live).flac", Codec::Flac, Some(16), Some(44_100), true, 0, 100),
            mp3("plain", "A - B.mp3", 320, 44_100),
        ];
        assert_eq!(better_users("A - B", all, &have), ["plain"]);
        // A remix asked for is the song itself: its better copy counts, the plain song does not.
        let all = vec![cand("remix", "A - B (Club Remix).flac", Codec::Flac, Some(16), Some(44_100), true, 0, 100), mp3("plain", "A - B.mp3", 320, 44_100)];
        assert_eq!(better_users("A - B remix", all, &have), ["remix"]);
    }

    #[test]
    fn the_file_there_is_read_by_its_type() {
        assert_eq!(tier(&now("DSD64", None, Some(2_822_400), None).quality()), 3);
        assert_eq!(tier(&now(".FLAC", Some(16), Some(44_100), Some(0)).quality()), 2);
        assert_eq!(lossy_kbps(&now("mp3", None, None, Some(320)).quality()), 10);
        assert_eq!(lossy_rate(&now("mp3", None, Some(0), Some(320)).quality()), 2, "a rate of 0 is not said");
    }

    #[test]
    fn the_asked_song_in_mp3_goes_before_a_mix_of_it_in_flac() {
        let mix = cand("mix", r"x\CD2\02 - Jamiroquai - Cosmic Girl (Quasar Mix).flac", Codec::Flac, Some(16), Some(44100), true, 0, 100);
        let plain = cand("plain", r"x\05 - Jamiroquai - Cosmic Girl.mp3", Codec::Mp3, None, Some(44100), true, 0, 100);
        assert_eq!(rank("Jamiroquai Cosmic Girl", vec![mix, plain])[0].username, "plain");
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
        assert_eq!(users, ["hires", "fastfree", "slowfree", "queued", "remix"], "a remix is another song: after every copy of the asked one");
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
            attempts: 1,
            retrying: false,
        };
        w.observe(&st, t0);
        let t = t0 + aura_courier::limits::QUEUED_PATIENCE;
        assert_eq!(give_up(&w, t, false, true), Some(GiveUp::Queued));
        assert_eq!(give_up(&w, t, true, true), None);
        assert_eq!(give_up(&w, t0 + ALBUM_QUEUE_PATIENCE, true, true), Some(GiveUp::Queued));
        // The last copy: the peer's queue is waited for much longer.
        assert_eq!(give_up(&w, t, false, false), None);
        assert_eq!(give_up(&w, t0 + aura_courier::limits::ALONE_QUEUE_PATIENCE, false, false), Some(GiveUp::Queued));
    }

    /// The Not Afraid case: the last peer's transfer that slskd keeps
    /// showing as queued (its own retries) ends when it is given up, and
    /// does not wait for slskd to say it ended.
    #[tokio::test]
    async fn a_transfer_given_up_ends_the_wait_at_once() {
        let never = std::future::pending::<()>();
        let mut asked = 0;
        let r = until_given_up(never, Duration::from_millis(5), || {
            asked += 1;
            (asked >= 3).then_some(GiveUp::Stuck)
        })
        .await;
        assert_eq!(r, Err(GiveUp::Stuck));
        assert_eq!(asked, 3);
        // One that ends first is its own answer.
        let r = until_given_up(async { 7 }, Duration::from_secs(60), || Some(GiveUp::Stalled)).await;
        assert_eq!(r, Ok(7));
    }

    #[test]
    fn an_unfinished_download_is_found_under_its_sender_and_the_folder_slskd_says() {
        let root = std::env::temp_dir().join(format!("aura-partial-{}", std::process::id()));
        let own = root.join("slskd");
        let inc = root.join("elsewhere").join("incomplete");
        std::fs::create_dir_all(inc.join("peer").join("Music").join("A")).unwrap();
        std::fs::write(own.join("slskd.yml"), "").ok();
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(own.join("slskd.yml"), format!("directories:\n  downloads: 'x'\n  incomplete: '{}'\n", inc.display())).unwrap();
        assert_eq!(incomplete_dir(&root), inc);
        let f = inc.join("peer").join("Music").join("A").join("01 - B.flac");
        std::fs::write(&f, b"fLaC").unwrap();
        assert_eq!(newest_named(&inc.join("peer"), "01 - B.flac", 12).map(|h| h.0), Some(f));
        assert!(newest_named(&inc.join("peer"), "02 - C.flac", 12).is_none());
        std::fs::remove_file(own.join("slskd.yml")).unwrap();
        assert_eq!(incomplete_dir(&root), own.join("incomplete"));
        let _ = std::fs::remove_dir_all(&root);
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
