//! MusicBrainz and ListenBrainz for Discovery's catalogue, asked from here
//! rather than from the page: one client that names the app (both services
//! ask for a User-Agent and slow down anonymous browsers first), one pace for
//! the whole process (MusicBrainz: one ask a second; ListenBrainz: about three,
//! its own rate headers obeyed), busy answers (503/429/502) waited out and
//! asked again, and answers kept on disk for as long as the page says.
//!
//! Only the three hosts below can be asked. A ListenBrainz token, when the
//! listener set one, goes to api.listenbrainz.org and nowhere else; it is kept
//! in the data folder and never written to a log.

use std::future::Future;
use std::hash::Hasher;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub const MB_HOST: &str = "musicbrainz.org";
pub const LB_HOST: &str = "api.listenbrainz.org";
pub const LABS_HOST: &str = "labs.api.listenbrainz.org";
/// Apple's public chart feeds (its RSS Generator): the most played songs of
/// a country, read only (Anton 11.12, charts of late).
pub const APPLE_HOST: &str = "rss.marketingtools.apple.com";
/// The iTunes Store's charts of one genre in one country (Anton 12.12: the
/// genre's own chart, not the country's top cut down to it).
pub const ITUNES_HOST: &str = "itunes.apple.com";
/// A Spotify playlist's or album's public embed page, read for its list of
/// tracks to download (Anton 12.12): only those pages, only read.
pub const SPOTIFY_HOST: &str = "open.spotify.com";
/// Apple Music's public charts page of one genre in one country, read for
/// its songs (Anton 21.12: the genre's top as Apple Music shows it, not the
/// iTunes Store's chart of downloads): only that page, only read.
pub const APPLE_MUSIC_HOST: &str = "music.apple.com";

/// Apple Music's charts of a country: "/us/new/top-charts/songs/" (or
/// "albums"), and its daily "Top 100" playlists ("/us/playlist/top-100-global/pl.…").
fn apple_chart_page(path: &str) -> bool {
    let s: Vec<&str> = path.trim_end_matches('/').split('/').collect();
    let country = s.len() > 1 && s[0].is_empty() && s[1].len() == 2 && s[1].bytes().all(|b| b.is_ascii_lowercase());
    if !country || s.len() != 5 {
        return false;
    }
    let chart = s[2] == "new" && s[3] == "top-charts" && (s[4] == "songs" || s[4] == "albums");
    let top100 = s[2] == "playlist"
        && s[3].starts_with("top-100-")
        && s[3].bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && s[4].strip_prefix("pl.").is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit()));
    chart || top100
}

/// How the app names itself to both services.
pub fn user_agent() -> String {
    format!("AuraEngine/{} ( https://aura-engine.app )", env!("CARGO_PKG_VERSION"))
}

/// One ask of the page.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ask {
    /// "GET" (the default) or "POST" (with a JSON body).
    #[serde(default)]
    pub method: Option<String>,
    pub url: String,
    /// The JSON body of a POST, as text.
    #[serde(default)]
    pub body: Option<String>,
    /// How long the answer is kept, in seconds (0: not kept).
    #[serde(default)]
    pub ttl: Option<u64>,
}

/// The answer: the service's status (0: not reached) and its text.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Answer {
    pub status: u16,
    pub body: String,
    pub from_cache: bool,
    pub ms: u64,
}

/// What goes on the wire.
#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    pub url: String,
    pub body: Option<String>,
    pub headers: Vec<(String, String)>,
}

/// What came back: status, text, headers (names in lower case).
#[derive(Debug, Clone, Default)]
pub struct Reply {
    pub status: u16,
    pub body: String,
    pub headers: Vec<(String, String)>,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

pub type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
pub type SendFn = Arc<dyn Fn(Request) -> BoxFut<'static, Result<Reply, String>> + Send + Sync>;
pub type SleepFn = Arc<dyn Fn(Duration) -> BoxFut<'static, ()> + Send + Sync>;

// ── pace ──────────────────────────────────────────────────────────────

/// Asks to one service spaced `gap` apart, whoever asks; `hold` keeps
/// everything back for a while (the service asked to slow down).
struct Gate {
    gap: Duration,
    next: Mutex<Option<Instant>>,
}

impl Gate {
    fn new(gap: Duration) -> Self {
        Self { gap, next: Mutex::new(None) }
    }
    /// How long this ask waits for its turn; its turn is taken.
    fn take(&self, now: Instant) -> Duration {
        let mut next = self.next.lock().unwrap_or_else(|e| e.into_inner());
        let at = next.map_or(now, |n| n.max(now));
        *next = Some(at + self.gap);
        at - now
    }
    fn hold(&self, now: Instant, d: Duration) {
        let mut next = self.next.lock().unwrap_or_else(|e| e.into_inner());
        let until = now + d;
        *next = Some(next.map_or(until, |n| n.max(until)));
    }
}

/// How long a busy answer asks to wait: Retry-After, ListenBrainz's
/// X-RateLimit-Reset-In, else a step longer each try; at most 30 s.
fn busy_wait(r: &Reply, attempt: u32) -> Duration {
    let secs = |h: &str| r.header(h).and_then(|v| v.trim().parse::<f64>().ok()).filter(|s| *s >= 0.0);
    let d = secs("retry-after")
        .or_else(|| secs("x-ratelimit-reset-in"))
        .map(|s| Duration::from_secs_f64(s.max(1.0)))
        .unwrap_or(Duration::from_millis(1500 * (attempt as u64 + 1)));
    d.min(Duration::from_secs(30))
}

/// ListenBrainz's rate headers: nearly spent → hold until its window resets.
fn rate_hold(r: &Reply) -> Option<Duration> {
    let left: i64 = r.header("x-ratelimit-remaining")?.trim().parse().ok()?;
    let reset: f64 = r.header("x-ratelimit-reset-in")?.trim().parse().ok()?;
    (left <= 1 && reset > 0.0).then(|| Duration::from_secs_f64(reset.min(30.0)))
}

// ── the disk ──────────────────────────────────────────────────────────

/// Answers on disk, one file each, named by a hash of method, URL and body;
/// the least recently used go first past `max_bytes`.
struct DiskCache {
    dir: PathBuf,
    max_bytes: u64,
}

#[derive(Serialize, Deserialize)]
struct Kept {
    k: String,
    until: u64,
    status: u16,
    body: String,
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// FNV-1a: the same name for the same ask on every build.
struct Fnv(u64);
impl Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 ^= *b as u64;
            self.0 = self.0.wrapping_mul(0x100000001b3);
        }
    }
}
fn file_name(key: &str) -> String {
    let mut h = Fnv(0xcbf29ce484222325);
    h.write(key.as_bytes());
    format!("{:016x}.json", h.finish())
}

impl DiskCache {
    fn path(&self, key: &str) -> PathBuf {
        self.dir.join(file_name(key))
    }
    fn get(&self, key: &str) -> Option<Kept> {
        let p = self.path(key);
        let text = std::fs::read_to_string(&p).ok()?;
        let kept: Kept = serde_json::from_str(&text).ok()?;
        if kept.k != key {
            return None;
        }
        if kept.until <= unix_now() {
            let _ = std::fs::remove_file(&p);
            return None;
        }
        // Used now: the last to go.
        if let Ok(f) = std::fs::File::options().write(true).open(&p) {
            let _ = f.set_modified(SystemTime::now());
        }
        Some(kept)
    }
    fn put(&self, key: &str, status: u16, body: &str, ttl: u64) {
        if std::fs::create_dir_all(&self.dir).is_err() {
            return;
        }
        let kept = Kept { k: key.to_string(), until: unix_now() + ttl, status, body: body.to_string() };
        let Ok(text) = serde_json::to_string(&kept) else { return };
        let p = self.path(key);
        let tmp = p.with_extension("tmp");
        if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, &p).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        self.trim();
    }
    /// Past the cap: the least recently used go until 3/4 of it is left.
    fn trim(&self) {
        let Ok(rd) = std::fs::read_dir(&self.dir) else { return };
        let mut files: Vec<(SystemTime, u64, PathBuf)> = rd
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| {
                let m = e.metadata().ok()?;
                Some((m.modified().unwrap_or(UNIX_EPOCH), m.len(), e.path()))
            })
            .collect();
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        if total <= self.max_bytes {
            return;
        }
        files.sort_by_key(|f| f.0);
        for (_, len, p) in files {
            if total <= self.max_bytes / 4 * 3 {
                break;
            }
            if std::fs::remove_file(&p).is_ok() {
                total = total.saturating_sub(len);
            }
        }
    }
}

// ── the client ────────────────────────────────────────────────────────

/// What a token check found.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TokenCheck {
    pub valid: bool,
    pub user: Option<String>,
    /// Not checked: the service could not be reached (status 0) or was busy.
    pub status: u16,
}

/// Whether a token is set, and its last four characters to show.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TokenInfo {
    pub set: bool,
    pub tail: String,
}

pub struct Brainz {
    send: SendFn,
    sleep: SleepFn,
    cache: Option<DiskCache>,
    token_file: Option<PathBuf>,
    token: Mutex<Option<Option<String>>>,
    mb: Gate,
    lb: Gate,
    tries: u32,
}

pub struct Options {
    pub send: SendFn,
    pub sleep: SleepFn,
    /// The folder of the answers and of the token (None: nothing kept).
    pub dir: Option<PathBuf>,
    pub mb_gap: Duration,
    pub lb_gap: Duration,
    pub max_bytes: u64,
    pub tries: u32,
}

/// Which gate a URL goes through; None: not a host this client asks.
fn host_of(url: &str) -> Option<&'static str> {
    let u = reqwest::Url::parse(url).ok()?;
    if u.scheme() != "https" || u.port().is_some() || !u.username().is_empty() {
        return None;
    }
    match u.host_str()? {
        MB_HOST => Some(MB_HOST),
        LB_HOST => Some(LB_HOST),
        LABS_HOST => Some(LABS_HOST),
        APPLE_HOST if u.path().starts_with("/api/v2/") => Some(APPLE_HOST),
        ITUNES_HOST if u.path().contains("/rss/topsongs/") || u.path().contains("/rss/topalbums/") => Some(ITUNES_HOST),
        SPOTIFY_HOST if u.path().starts_with("/embed/playlist/") || u.path().starts_with("/embed/album/") => Some(SPOTIFY_HOST),
        APPLE_MUSIC_HOST if apple_chart_page(u.path()) => Some(APPLE_MUSIC_HOST),
        _ => None,
    }
}

impl Brainz {
    pub fn new(o: Options) -> Self {
        Self {
            send: o.send,
            sleep: o.sleep,
            cache: o.dir.as_ref().map(|d| DiskCache { dir: d.join("cache"), max_bytes: o.max_bytes }),
            token_file: o.dir.as_ref().map(|d| d.join("lb-token")),
            token: Mutex::new(None),
            mb: Gate::new(o.mb_gap),
            lb: Gate::new(o.lb_gap),
            tries: o.tries.max(1),
        }
    }

    fn gate(&self, host: &str) -> &Gate {
        if host == MB_HOST { &self.mb } else { &self.lb }
    }

    fn token(&self) -> Option<String> {
        let mut t = self.token.lock().unwrap_or_else(|e| e.into_inner());
        if t.is_none() {
            let read = self
                .token_file
                .as_deref()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            *t = Some(read);
        }
        t.clone().flatten()
    }

    pub fn token_info(&self) -> TokenInfo {
        match self.token() {
            Some(t) => TokenInfo { set: true, tail: t.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect() },
            None => TokenInfo { set: false, tail: String::new() },
        }
    }

    /// Keeps the token (empty or None: forgets it).
    pub fn set_token(&self, token: Option<String>) -> Result<TokenInfo, String> {
        let t = token.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        if let Some(t) = &t {
            if t.len() > 200 || !t.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                return Err("That does not look like a ListenBrainz token.".into());
            }
        }
        if let Some(p) = &self.token_file {
            match &t {
                Some(t) => {
                    if let Some(d) = p.parent() {
                        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
                    }
                    std::fs::write(p, t).map_err(|e| e.to_string())?;
                }
                None => {
                    let _ = std::fs::remove_file(p);
                }
            }
        }
        *self.token.lock().unwrap_or_else(|e| e.into_inner()) = Some(t);
        Ok(self.token_info())
    }

    /// Asks ListenBrainz whether `token` (or the kept one) is valid.
    pub async fn check_token(&self, token: Option<String>) -> TokenCheck {
        let t = token.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).or_else(|| self.token());
        let Some(t) = t else { return TokenCheck { valid: false, user: None, status: 200 } };
        let url = format!("https://{LB_HOST}/1/validate-token");
        let r = self.wire("GET", &url, None, LB_HOST, Some(&t)).await;
        let v: serde_json::Value = serde_json::from_str(&r.body).unwrap_or_default();
        let valid = r.status == 200 && v["valid"].as_bool() == Some(true);
        TokenCheck { valid, user: v["user_name"].as_str().filter(|_| valid).map(str::to_string), status: r.status }
    }

    /// One ask, from the disk when kept there.
    pub async fn fetch(&self, ask: Ask) -> Result<Answer, String> {
        let started = Instant::now();
        let method = ask.method.as_deref().unwrap_or("GET").to_ascii_uppercase();
        if method != "GET" && method != "POST" {
            return Err(format!("{method} is not asked here"));
        }
        let host = host_of(&ask.url).ok_or_else(|| "only MusicBrainz, ListenBrainz and Apple's charts are asked here".to_string())?;
        if (host == APPLE_HOST || host == ITUNES_HOST || host == SPOTIFY_HOST || host == APPLE_MUSIC_HOST) && method != "GET" {
            return Err("Apple's charts are only read".to_string());
        }
        let body = if method == "POST" { Some(ask.body.clone().unwrap_or_default()) } else { None };
        let ttl = ask.ttl.unwrap_or(0);
        let key = format!("{method} {}\n{}", ask.url, body.as_deref().unwrap_or(""));
        if ttl > 0 {
            if let Some(k) = self.cache.as_ref().and_then(|c| c.get(&key)) {
                return Ok(Answer { status: k.status, body: k.body, from_cache: true, ms: started.elapsed().as_millis() as u64 });
            }
        }
        let token = if host == LB_HOST { self.token() } else { None };
        let r = self.wire(&method, &ask.url, body, host, token.as_deref()).await;
        if ttl > 0 && (r.status == 200 || r.status == 404) {
            if let Some(c) = &self.cache {
                c.put(&key, r.status, &r.body, ttl);
            }
        }
        Ok(Answer { status: r.status, body: r.body, from_cache: false, ms: started.elapsed().as_millis() as u64 })
    }

    /// Sends in turn, waiting out busy answers.
    async fn wire(&self, method: &str, url: &str, body: Option<String>, host: &str, token: Option<&str>) -> Reply {
        let gate = self.gate(host);
        let accept = if host == SPOTIFY_HOST || host == APPLE_MUSIC_HOST { "text/html" } else { "application/json" };
        let mut headers = vec![("User-Agent".to_string(), user_agent()), ("Accept".to_string(), accept.to_string())];
        if body.is_some() {
            headers.push(("Content-Type".to_string(), "application/json".to_string()));
        }
        if let (Some(t), LB_HOST) = (token, host) {
            headers.push(("Authorization".to_string(), format!("Token {t}")));
        }
        let req = Request { method: method.to_string(), url: url.to_string(), body, headers };
        let mut i = 0;
        loop {
            let d = gate.take(Instant::now());
            if !d.is_zero() {
                (self.sleep)(d).await;
            }
            let r = match (self.send)(req.clone()).await {
                Ok(r) => r,
                Err(e) => return Reply { status: 0, body: e, headers: vec![] },
            };
            if let Some(d) = rate_hold(&r) {
                gate.hold(Instant::now(), d);
            }
            let busy = matches!(r.status, 502 | 503 | 429);
            if busy && i + 1 < self.tries {
                gate.hold(Instant::now(), busy_wait(&r, i));
                i += 1;
                continue;
            }
            return r;
        }
    }
}

// ── the real network ──────────────────────────────────────────────────

fn http_sender() -> SendFn {
    let client = reqwest::Client::builder()
        .user_agent(user_agent())
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::custom(|a| {
            // A redirect stays on the hosts this client may ask.
            if host_of(a.url().as_str()).is_some() && a.previous().len() < 5 { a.follow() } else { a.stop() }
        }))
        .build()
        .unwrap_or_default();
    Arc::new(move |req: Request| {
        let client = client.clone();
        Box::pin(async move {
            let mut b = if req.method == "POST" { client.post(&req.url) } else { client.get(&req.url) };
            for (k, v) in &req.headers {
                b = b.header(k.as_str(), v.as_str());
            }
            if let Some(body) = req.body {
                b = b.body(body);
            }
            let r = b.send().await.map_err(|e| format!("unreachable: {}", e.without_url()))?;
            let status = r.status().as_u16();
            let headers = r
                .headers()
                .iter()
                .filter_map(|(k, v)| Some((k.as_str().to_ascii_lowercase(), v.to_str().ok()?.to_string())))
                .collect();
            let body = r.text().await.map_err(|e| format!("unreachable: {}", e.without_url()))?;
            Ok(Reply { status, body, headers })
        })
    })
}

fn real_sleep() -> SleepFn {
    Arc::new(|d| Box::pin(tokio::time::sleep(d)))
}

/// The process's one client, its answers and token in `dir` (the data
/// folder's `brainz`).
pub fn shared(dir: impl FnOnce() -> Option<PathBuf>) -> &'static Brainz {
    static ONE: OnceLock<Brainz> = OnceLock::new();
    ONE.get_or_init(|| {
        Brainz::new(Options {
            send: http_sender(),
            sleep: real_sleep(),
            dir: dir(),
            mb_gap: Duration::from_millis(1000),
            lb_gap: Duration::from_millis(340),
            max_bytes: 96 * 1024 * 1024,
            tries: 4,
        })
    })
}

/// The data folder's `brainz` (the app's or the streamer's).
pub fn default_dir() -> Option<PathBuf> {
    aura_core::app_dir::root().map(|r| r.join("brainz"))
}

/// A client for the measuring tool: real network, nothing kept, one
/// service's pace as in the app.
pub fn standalone(dir: Option<&Path>) -> Brainz {
    Brainz::new(Options {
        send: http_sender(),
        sleep: real_sleep(),
        dir: dir.map(Path::to_path_buf),
        mb_gap: Duration::from_millis(1000),
        lb_gap: Duration::from_millis(340),
        max_bytes: 96 * 1024 * 1024,
        tries: 4,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    type Log = Arc<Mutex<Vec<Request>>>;

    /// A service answering from `script` in turn (the last one repeats).
    fn fake(script: Vec<Reply>) -> (SendFn, Log) {
        let log: Log = Arc::default();
        let n = Arc::new(AtomicUsize::new(0));
        let l = log.clone();
        let send: SendFn = Arc::new(move |req| {
            l.lock().unwrap().push(req);
            let i = n.fetch_add(1, Ordering::SeqCst).min(script.len() - 1);
            let r = script[i].clone();
            Box::pin(async move { Ok(r) })
        });
        (send, log)
    }
    fn ok(body: &str) -> Reply {
        Reply { status: 200, body: body.into(), headers: vec![] }
    }
    fn busy(headers: &[(&str, &str)]) -> Reply {
        Reply { status: 503, body: "busy".into(), headers: headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() }
    }
    fn slept() -> (SleepFn, Arc<Mutex<Vec<Duration>>>) {
        let s: Arc<Mutex<Vec<Duration>>> = Arc::default();
        let c = s.clone();
        (Arc::new(move |d| { c.lock().unwrap().push(d); Box::pin(async {}) }), s)
    }
    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("aura-brainz-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }
    fn client(send: SendFn, sleep: SleepFn, dir: Option<PathBuf>) -> Brainz {
        Brainz::new(Options { send, sleep, dir, mb_gap: Duration::from_secs(1), lb_gap: Duration::from_millis(340), max_bytes: 1 << 20, tries: 4 })
    }
    fn get(url: &str, ttl: u64) -> Ask {
        Ask { method: None, url: url.into(), body: None, ttl: Some(ttl) }
    }
    fn block<T>(f: impl Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(f)
    }

    #[test]
    fn only_the_three_hosts_over_https() {
        assert_eq!(host_of("https://musicbrainz.org/ws/2/artist?query=x"), Some(MB_HOST));
        assert_eq!(host_of("https://api.listenbrainz.org/1/popularity/recording"), Some(LB_HOST));
        assert_eq!(host_of("https://labs.api.listenbrainz.org/recording-search/json?query=a"), Some(LABS_HOST));
        assert_eq!(host_of("https://rss.marketingtools.apple.com/api/v2/ua/music/most-played/100/songs.json"), Some(APPLE_HOST));
        assert_eq!(host_of("https://itunes.apple.com/us/rss/topsongs/limit=100/genre=17/json"), Some(ITUNES_HOST));
        assert_eq!(host_of("https://open.spotify.com/embed/playlist/6LJiByrYPNR9ytQtg2B6no"), Some(SPOTIFY_HOST));
        assert_eq!(host_of("https://open.spotify.com/user/x"), None);
        assert_eq!(host_of("https://music.apple.com/us/new/top-charts/songs/?genreId=18"), Some(APPLE_MUSIC_HOST));
        assert_eq!(host_of("https://music.apple.com/gb/new/top-charts/songs?genreId=14"), Some(APPLE_MUSIC_HOST));
        assert_eq!(host_of("https://music.apple.com/us/new/top-charts/albums/?genreId=18"), Some(APPLE_MUSIC_HOST));
        assert_eq!(host_of("https://music.apple.com/us/playlist/top-100-global/pl.d25f5d1181894928af76c85c967f8f31"), Some(APPLE_MUSIC_HOST));
        for bad in [
            "https://itunes.apple.com/search?term=x",
            "http://musicbrainz.org/ws/2/",
            "https://musicbrainz.org.evil.com/",
            "https://evil.com/?https://musicbrainz.org/",
            "https://user@musicbrainz.org/",
            "https://musicbrainz.org:8443/",
            "https://coverartarchive.org/release/x",
            "file:///c:/x",
            "https://rss.marketingtools.apple.com/other/x",
            "https://apple.com/api/v2/",
            "https://music.apple.com/us/album/x/1",
            "https://music.apple.com/us/new/top-charts/videos/",
            "https://music.apple.com/us/playlist/my-mix/pl.d25f5d1181894928af76c85c967f8f31",
            "https://music.apple.com/us/playlist/top-100-global/pl.u-abc",
            "https://music.apple.com/../new/top-charts/songs/",
            "https://music.apple.com/x/us/new/top-charts/songs/",
        ] {
            assert_eq!(host_of(bad), None, "{bad}");
        }
        let (send, log) = fake(vec![ok("{}")]);
        let (sleep, _) = slept();
        let b = client(send, sleep, None);
        assert!(block(b.fetch(get("https://example.com/", 0))).is_err());
        let mut put = get("https://musicbrainz.org/ws/2/", 0);
        put.method = Some("PUT".into());
        assert!(block(b.fetch(put)).is_err());
        let mut post = get("https://rss.marketingtools.apple.com/api/v2/us/music/most-played/100/songs.json", 0);
        post.method = Some("POST".into());
        assert!(block(b.fetch(post)).is_err(), "Apple is only read");
        let mut post = get("https://music.apple.com/us/new/top-charts/songs/?genreId=18", 0);
        post.method = Some("POST".into());
        assert!(block(b.fetch(post)).is_err(), "Apple Music is only read");
        assert!(log.lock().unwrap().is_empty(), "nothing was sent");
    }

    #[test]
    fn it_names_the_app_and_sends_a_post_as_json() {
        let (send, log) = fake(vec![ok("[1]")]);
        let (sleep, _) = slept();
        let b = client(send, sleep, None);
        let a = block(b.fetch(Ask { method: Some("post".into()), url: "https://api.listenbrainz.org/1/popularity/recording".into(), body: Some("{\"recording_mbids\":[]}".into()), ttl: None })).unwrap();
        assert_eq!((a.status, a.body.as_str(), a.from_cache), (200, "[1]", false));
        let r = &log.lock().unwrap()[0];
        assert_eq!(r.method, "POST");
        assert_eq!(r.body.as_deref(), Some("{\"recording_mbids\":[]}"));
        let h = |n: &str| r.headers.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone());
        assert_eq!(h("User-Agent").unwrap(), format!("AuraEngine/{} ( https://aura-engine.app )", env!("CARGO_PKG_VERSION")));
        assert_eq!(h("Content-Type").as_deref(), Some("application/json"));
        assert_eq!(h("Authorization"), None, "no token set");
    }

    #[test]
    fn musicbrainz_is_asked_once_a_second_whoever_asks() {
        let (send, _) = fake(vec![ok("{}")]);
        let (sleep, s) = slept();
        let b = client(send, sleep, None);
        block(async {
            b.fetch(get("https://musicbrainz.org/ws/2/a", 0)).await.unwrap();
            b.fetch(get("https://musicbrainz.org/ws/2/b", 0)).await.unwrap();
            b.fetch(get("https://api.listenbrainz.org/1/x", 0)).await.unwrap();
        });
        let s = s.lock().unwrap();
        assert_eq!(s.len(), 1, "ListenBrainz has its own pace: {s:?}");
        assert!(s[0] > Duration::from_millis(900) && s[0] <= Duration::from_secs(1), "{s:?}");
    }

    #[test]
    fn the_gate_spaces_turns_and_holds() {
        let g = Gate::new(Duration::from_secs(1));
        let t = Instant::now();
        assert_eq!(g.take(t), Duration::ZERO);
        assert_eq!(g.take(t), Duration::from_secs(1));
        assert_eq!(g.take(t + Duration::from_millis(500)), Duration::from_millis(1500));
        g.hold(t, Duration::from_secs(10));
        assert_eq!(g.take(t), Duration::from_secs(10));
    }

    #[test]
    fn a_busy_answer_is_waited_out_by_its_headers_and_asked_again() {
        let (send, log) = fake(vec![busy(&[("retry-after", "3")]), busy(&[("x-ratelimit-reset-in", "5")]), ok("{\"ok\":1}")]);
        let (sleep, s) = slept();
        let b = client(send, sleep, None);
        let a = block(b.fetch(get("https://api.listenbrainz.org/1/x", 0))).unwrap();
        assert_eq!(a.status, 200);
        assert_eq!(log.lock().unwrap().len(), 3);
        let s = s.lock().unwrap();
        assert_eq!(s.len(), 2);
        assert!(s[0] > Duration::from_millis(2900) && s[0] <= Duration::from_secs(3), "{s:?}");
        assert!(s[1] > Duration::from_millis(4900) && s[1] <= Duration::from_secs(5), "{s:?}");
        assert_eq!(busy_wait(&busy(&[]), 1), Duration::from_millis(3000));
        assert_eq!(busy_wait(&busy(&[("retry-after", "600")]), 0), Duration::from_secs(30));
    }

    #[test]
    fn still_busy_after_the_tries_the_status_goes_back() {
        let (send, log) = fake(vec![busy(&[])]);
        let (sleep, _) = slept();
        let b = client(send, sleep, None);
        let a = block(b.fetch(get("https://musicbrainz.org/ws/2/x", 60))).unwrap();
        assert_eq!(a.status, 503);
        assert_eq!(log.lock().unwrap().len(), 4);
    }

    #[test]
    fn a_spent_rate_window_holds_the_next_ask() {
        let r = Reply { status: 200, body: "{}".into(), headers: vec![("x-ratelimit-remaining".into(), "1".into()), ("x-ratelimit-reset-in".into(), "4".into())] };
        assert_eq!(rate_hold(&r), Some(Duration::from_secs(4)));
        let (send, _) = fake(vec![r, ok("{}")]);
        let (sleep, s) = slept();
        let b = client(send, sleep, None);
        block(async {
            b.fetch(get("https://api.listenbrainz.org/1/a", 0)).await.unwrap();
            b.fetch(get("https://api.listenbrainz.org/1/b", 0)).await.unwrap();
        });
        let s = s.lock().unwrap();
        assert!(s[0] > Duration::from_millis(3900), "{s:?}");
    }

    #[test]
    fn answers_are_kept_on_disk_for_their_time_and_by_their_body() {
        let dir = tmp("cache");
        let (send, log) = fake(vec![ok("one"), ok("two"), ok("three")]);
        let (sleep, _) = slept();
        let b = client(send, sleep, Some(dir.clone()));
        block(async {
            assert_eq!(b.fetch(get("https://api.listenbrainz.org/1/a", 60)).await.unwrap().body, "one");
            let again = b.fetch(get("https://api.listenbrainz.org/1/a", 60)).await.unwrap();
            assert_eq!((again.body.as_str(), again.from_cache), ("one", true));
            let post = |body: &str| Ask { method: Some("POST".into()), url: "https://api.listenbrainz.org/1/a".into(), body: Some(body.into()), ttl: Some(60) };
            assert_eq!(b.fetch(post("[1]")).await.unwrap().body, "two", "another body is another ask");
            // Not kept (ttl 0): asked again.
            assert_eq!(b.fetch(get("https://api.listenbrainz.org/1/a", 0)).await.unwrap().body, "three");
        });
        assert_eq!(log.lock().unwrap().len(), 3);
        // Another client on the same folder (the next run) finds it.
        let (send2, log2) = fake(vec![ok("x")]);
        let (sleep2, _) = slept();
        let b2 = client(send2, sleep2, Some(dir.clone()));
        assert!(block(b2.fetch(get("https://api.listenbrainz.org/1/a", 60))).unwrap().from_cache);
        assert!(log2.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failures_are_not_kept() {
        let dir = tmp("nokeep");
        let (send, log) = fake(vec![Reply { status: 401, body: "auth".into(), headers: vec![] }, ok("fine")]);
        let (sleep, _) = slept();
        let b = client(send, sleep, Some(dir.clone()));
        block(async {
            assert_eq!(b.fetch(get("https://api.listenbrainz.org/1/a", 60)).await.unwrap().status, 401);
            assert_eq!(b.fetch(get("https://api.listenbrainz.org/1/a", 60)).await.unwrap().body, "fine");
        });
        assert_eq!(log.lock().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_cache_keeps_under_its_cap_the_recent_ones_last_to_go() {
        let dir = tmp("cap");
        let c = DiskCache { dir: dir.clone(), max_bytes: 3000 };
        let big = "x".repeat(900);
        for i in 0..6 {
            c.put(&format!("k{i}"), 200, &big, 60);
            std::thread::sleep(Duration::from_millis(15));
        }
        let size: u64 = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().metadata().unwrap().len()).sum();
        assert!(size <= 3000, "{size}");
        assert!(c.get("k5").is_some(), "the newest stays");
        assert!(c.get("k0").is_none(), "the oldest went");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_token_goes_to_listenbrainz_only_and_is_kept() {
        let dir = tmp("token");
        let (send, log) = fake(vec![ok("{\"valid\":true,\"user_name\":\"anton\"}")]);
        let (sleep, _) = slept();
        let b = client(send.clone(), sleep.clone(), Some(dir.clone()));
        assert_eq!(b.token_info(), TokenInfo { set: false, tail: String::new() });
        assert!(b.set_token(Some("bad token!".into())).is_err());
        assert_eq!(b.set_token(Some(" abcd-1234-wxyz ".into())).unwrap(), TokenInfo { set: true, tail: "wxyz".into() });
        block(async {
            b.fetch(get("https://api.listenbrainz.org/1/a", 0)).await.unwrap();
            b.fetch(get("https://labs.api.listenbrainz.org/x", 0)).await.unwrap();
            b.fetch(get("https://musicbrainz.org/ws/2/x", 0)).await.unwrap();
        });
        let auth: Vec<Option<String>> = log.lock().unwrap().iter()
            .map(|r| r.headers.iter().find(|(k, _)| k == "Authorization").map(|(_, v)| v.clone())).collect();
        assert_eq!(auth, vec![Some("Token abcd-1234-wxyz".into()), None, None]);
        // The next run reads it back; the check asks validate-token.
        let b2 = client(send, sleep, Some(dir.clone()));
        assert!(b2.token_info().set);
        let c = block(b2.check_token(None));
        assert_eq!(c, TokenCheck { valid: true, user: Some("anton".into()), status: 200 });
        assert!(log.lock().unwrap().last().unwrap().url.ends_with("/1/validate-token"));
        assert!(!b2.set_token(None).unwrap().set);
        assert!(!dir.join("lb-token").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn not_reached_is_status_zero() {
        let send: SendFn = Arc::new(|_| Box::pin(async { Err("unreachable: dns".to_string()) }));
        let (sleep, _) = slept();
        let b = client(send, sleep, None);
        assert_eq!(block(b.fetch(get("https://musicbrainz.org/ws/2/x", 60))).unwrap().status, 0);
    }
}
