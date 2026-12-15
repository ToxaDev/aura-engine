//! The library's Organizer: which release each file is on (by the MusicBrainz
//! id in its tags, its sound or its name), where it goes, and, when the user
//! allowed it once, the move itself: folder by folder, each album recognised
//! for sure goes to its place in the music folder itself (Artist / Year -
//! Album / NN. Title) with its tags and cover written (apply.rs: the sound
//! checked unchanged, every step in the journal for Undo). A doubtful album
//! stays where it is for the user. The work goes on with the app (it starts
//! again where it was at the next start: fingerprints and answers are kept)
//! and ends with a report. Earlier runs sorted into `NEW LIBRARY`: `merge`
//! moves that into the music folder; `leftovers` finds the old folders with
//! no music left, `clean` sends them to the Recycle Bin. The matching lives
//! in the `aura-organizer` crate.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use aura_organizer::fingerprint::Print;
use aura_organizer::http::Http;
use aura_organizer::identify::{self, Known, Services, Via};
use aura_organizer::names::Layout;
use aura_organizer::{matcher, plan};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::apply::{self, Batch, Journal, Moved, Outcome};
use super::busy;
use super::index::{Index, Track};

/// Files fingerprinted at once (each decodes up to 120 s of its sound).
const PRINT_THREADS: usize = 2;
/// Where earlier runs put the sorted albums, in the music folder (now
/// sorted into the music folder itself; `merge` brings this in).
pub const NEW_LIBRARY: &str = "NEW LIBRARY";
/// The copies being tagged (hidden: a dot name), in the music folder.
const WORK: &str = ".aura-work";
/// The plan is written to disk at most this often while the work goes on.
const SAVE_EVERY: Duration = Duration::from_secs(20);

/// A busy service: the file waits a minute and is tried again (up to
/// BUSY_ROUNDS times); files in a row it gave up on (BUSY_FILES) end the
/// lookups for this run, which starts again at the app's next start.
const BUSY_ROUNDS: u32 = 3;
const BUSY_FILES: u32 = 3;
const BUSY_WAIT_S: u64 = 60;

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    /// idle · looking · done · cancelled · error; moving → moved (a plan applied later)
    pub phase: String,
    pub scope: String,
    /// Whether albums found for sure are sorted into place as they come.
    pub moving: bool,
    pub files: usize,
    pub printed: usize,
    pub looked: usize,
    pub found: usize,
    /// Files sorted into the music folder (this run and the runs before).
    pub moved: usize,
    pub albums: usize,
    pub covers_found: usize,
    pub covers_missing: usize,
    /// Files left where they were by a problem (the plan's `problems`).
    pub problems: usize,
    /// When the work on this scope began (its first run), and how long it ran.
    pub started: u64,
    pub work_s: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Seconds left, roughly (lookups are paced: 3/s and 1/s).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eta_s: Option<u64>,
    /// A service is busy: the lookups wait this long, then go on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting_s: Option<u64>,
    /// Said with the plan: the lookups stopped early (the services stayed
    /// busy); the rest goes on at the next start.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// What the Organizer keeps between starts: the work to go on with.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// The scope being worked on (None: nothing to go on with).
    pub scope: Option<String>,
    pub root: Option<String>,
    /// The user's one answer: move albums found for sure as they come.
    pub moving: bool,
    pub started: u64,
    /// Seconds of work on the scope over all runs.
    pub work_s: u64,
}

/// A fingerprint kept for a file as it was (path, size, time).
#[derive(Clone, Serialize, Deserialize)]
struct Kept {
    size: u64,
    mtime: u64,
    print: String,
}

/// What the library does when files moved: plays follow, the index rescans.
pub type OnMoved = Arc<dyn Fn(&[(String, String)]) + Send + Sync>;

pub struct Organizer {
    dir: Option<PathBuf>,
    job: Mutex<Job>,
    cancel: AtomicBool,
    plan: Mutex<Option<Value>>,
    /// While a run works: when it began and the seconds of the runs before,
    /// so the time shown and written in the report is the real one.
    clock: Mutex<Option<(Instant, u64)>>,
}

fn now_s() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// The engine's HTTP client for the organizer's calls.
struct Net {
    rt: tokio::runtime::Runtime,
    client: reqwest::Client,
}

impl Net {
    fn fetch(&self, url: &str, ua: &str, accept: &str) -> Result<(u16, Vec<u8>), String> {
        self.rt.block_on(async {
            let r = self
                .client
                .get(url)
                .header(reqwest::header::USER_AGENT, ua)
                .header(reqwest::header::ACCEPT, accept)
                .send()
                .await
                .map_err(|e| format!("network: {e}"))?;
            let status = r.status().as_u16();
            let body = r.bytes().await.map_err(|e| format!("network: {e}"))?;
            Ok((status, body.to_vec()))
        })
    }
}

impl Http for Net {
    fn get(&self, url: &str, ua: &str) -> Result<(u16, Vec<u8>), String> {
        self.fetch(url, ua, "application/json")
    }
}

/// AcoustID and MusicBrainz, paced, their answers kept in `cache`.
pub fn services(cache: PathBuf) -> Result<Services, String> {
    Ok(Services::new(Box::new(net()?), env!("CARGO_PKG_VERSION"), cache))
}

fn net() -> Result<Net, String> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(40))
        .build()
        .map_err(|e| format!("http client: {e}"))?;
    Ok(Net { rt, client })
}

/// The fingerprint of a file's first 120 s, through the converter's own
/// decoder. None for what it cannot open so (DSD, chained Ogg): those go by
/// tags and name.
pub fn print_file(path: &Path) -> Option<String> {
    print_raw(path, 120).map(|p| p.1)
}

/// A file's fingerprint words and its text, of its first `secs` seconds.
pub fn print_raw(path: &Path, secs: u32) -> Option<(Vec<u32>, String)> {
    let (frames, rate, _) = crate::audio::converter::decode::probe_input_frames(path)?;
    let mut left = rate as usize * secs as usize;
    let mut print = Print::new(rate, 2).ok()?;
    let mut buf: Vec<i16> = Vec::new();
    let mut fed = false;
    let _ = crate::audio::converter::decode::decode_in_pieces(path, frames as usize, &mut |_| {}, &mut |l, r| {
        buf.clear();
        buf.reserve(l.len() * 2);
        for (a, b) in l.iter().zip(r) {
            buf.push((a.clamp(-1.0, 1.0) * 32767.0).round() as i16);
            buf.push((b.clamp(-1.0, 1.0) * 32767.0).round() as i16);
        }
        fed = true;
        left = left.saturating_sub(l.len());
        print.feed(&buf) && left > 0
    });
    if !fed {
        return None;
    }
    Some(print.finish())
}

fn rel(root: &Path, p: &Path) -> Option<String> {
    let r = p.strip_prefix(root).ok()?;
    Some(r.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect::<Vec<_>>().join("/"))
}

/// A batch whose files are (some of them) at their place: not undone, not
/// all deleted outside Aura.
fn open(b: &Batch) -> bool {
    b.state != "undone" && b.state != "lost"
}

/// A relative plan path (`/` between parts) under `base`.
fn under(base: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(base.to_path_buf(), |p, part| p.join(part))
}

/// The folders of `tracks` in order, each with its files.
fn folders(tracks: &[Track]) -> Vec<Vec<&Track>> {
    let mut by: Vec<(String, Vec<&Track>)> = Vec::new();
    for t in tracks {
        let f = Path::new(&t.path).parent().map(|d| d.display().to_string()).unwrap_or_default();
        match by.iter_mut().find(|(k, _)| *k == f) {
            Some((_, v)) => v.push(t),
            None => by.push((f, vec![t])),
        }
    }
    by.into_iter().map(|(_, v)| v).collect()
}

/// The front cover of a release (Cover Art Archive, 500 px), else of its group.
fn cover_for(net: &Net, ua: &str, c: &matcher::Choice) -> Option<Vec<u8>> {
    for url in [
        format!("https://coverartarchive.org/release/{}/front-500", c.release),
        format!("https://coverartarchive.org/release-group/{}/front-500", c.release_group),
    ] {
        if let Ok((200, b)) = net.fetch(&url, ua, "image/*") {
            if b.len() > 1000 && (b.starts_with(&[0xFF, 0xD8]) || b.starts_with(&[0x89, b'P'])) {
                return Some(b);
            }
        }
    }
    None
}

/// The state of one folder's work, carried from folder to folder.
struct Run<'a> {
    root: &'a Path,
    moving: bool,
    layout: Layout,
    /// Places already taken in the music folder (lowercase, relative to it).
    taken: HashSet<String>,
    entries: Vec<Value>,
    problems: Vec<Value>,
    journal: Option<Journal>,
    cover_net: Option<Net>,
    on_moved: OnMoved,
    saved: Instant,
}

impl Organizer {
    pub fn new(dir: Option<PathBuf>) -> Arc<Organizer> {
        let plan = dir.as_ref().and_then(|d| std::fs::read(d.join("plan.json")).ok()).and_then(|b| serde_json::from_slice(&b).ok());
        Arc::new(Organizer {
            dir,
            job: Mutex::new(Job { phase: "idle".into(), ..Default::default() }),
            cancel: AtomicBool::new(false),
            plan: Mutex::new(plan),
            clock: Mutex::new(None),
        })
    }

    /// The seconds of work on the scope: `kept` (the runs before) plus the
    /// time of the run now at work, if any.
    fn work_now(&self, kept: u64) -> u64 {
        match *self.clock.lock().unwrap_or_else(|p| p.into_inner()) {
            Some((t0, base)) => base + t0.elapsed().as_secs(),
            None => kept,
        }
    }

    pub fn status(&self) -> Value {
        let mut j = self.job.lock().unwrap_or_else(|p| p.into_inner()).clone();
        j.work_s = self.work_now(j.work_s);
        let running = matches!(j.phase.as_str(), "looking" | "moving");
        let moved = j.moved;
        let mut v = json!(j);
        // Between runs: the files sorted that are at their place now.
        if !running && moved > 0 {
            let root = self.plan.lock().unwrap_or_else(|p| p.into_inner()).as_ref().and_then(|p| p["root"].as_str().map(PathBuf::from));
            if let Some(root) = root.filter(|r| r.is_dir()) {
                v["moved"] = json!(self.moved_under(&root));
            }
        }
        // Waiting for the next start: the work on a scope not finished.
        if v["phase"] == "idle" || v["phase"] == "cancelled" {
            if let Some(s) = self.settings().scope {
                v["pending"] = json!(s);
            }
        }
        v
    }

    /// The plan; between runs its numbers of sorted files are what is at its
    /// place now, and an entry sorted but deleted since by hand is `lost`.
    pub fn plan(&self) -> Value {
        let mut p = self.plan.lock().unwrap_or_else(|p| p.into_inner()).clone().unwrap_or(Value::Null);
        if !self.running() {
            self.honest(&mut p);
        }
        p
    }

    /// The plan's sorted counts and entries as the disk has them now.
    fn honest(&self, p: &mut Value) {
        let Some(root) = p["root"].as_str().map(PathBuf::from) else { return };
        if !root.is_dir() {
            return;
        }
        if let Some(a) = p["entries"].as_array_mut() {
            for e in a.iter_mut().filter(|e| e["applied"] == true) {
                let (Some(to), Some(from)) = (e["to"].as_str(), e["from"].as_str()) else { continue };
                if !under(&root, to).exists() && !under(&root, from).exists() {
                    e["lost"] = json!(true);
                }
            }
        }
        if p["report"]["moved"].as_u64().unwrap_or(0) == 0 {
            return;
        }
        self.mark_lost();
        let n = self.moved_under(&root);
        p["report"]["moved"] = json!(n);
        if p["counts"].is_object() {
            p["counts"]["moved"] = json!(n);
        }
        let albums = self
            .journal()
            .map(|j| j.batches())
            .unwrap_or_default()
            .iter()
            .filter(|b| open(b) && b.files.iter().any(|f| f.live() && Path::new(&f.to).starts_with(&root) && Path::new(&f.to).is_file()))
            .count() as u64;
        if p["report"]["albums"].as_u64().is_some_and(|a| a > albums) {
            p["report"]["albums"] = json!(albums);
        }
    }

    /// Stop, said by the user: the work is not taken up again at the next start.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        let mut s = self.settings();
        s.scope = None;
        self.save_settings(&s);
    }

    /// Stop for the app's exit: taken up again at the next start.
    pub fn pause(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    fn set(&self, f: impl FnOnce(&mut Job)) {
        f(&mut self.job.lock().unwrap_or_else(|p| p.into_inner()));
    }

    pub fn running(&self) -> bool {
        matches!(self.job.lock().unwrap_or_else(|p| p.into_inner()).phase.as_str(), "looking" | "moving")
    }

    fn file(&self, name: &str) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join(name))
    }

    pub fn settings(&self) -> Settings {
        self.file("settings.json").and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    fn save_settings(&self, s: &Settings) {
        if let Some(f) = self.file("settings.json") {
            let _ = std::fs::create_dir_all(f.parent().unwrap());
            let _ = std::fs::write(f, serde_json::to_vec(s).unwrap_or_default());
        }
    }

    fn journal(&self) -> Option<Journal> {
        self.file("journal.jsonl").map(Journal::new)
    }

    /// The albums applied, newest first: { id, at, title, files, state, lost }.
    /// The files deleted outside Aura come last, as one line:
    /// { state: "lost", files, albums } (no Undo for them).
    pub fn history(&self) -> Value {
        self.mark_lost();
        let batches = self.journal().map(|j| j.batches()).unwrap_or_default();
        let lost_files: usize = batches.iter().filter(|b| b.state != "undone").map(|b| b.files.iter().filter(|f| f.done && f.lost).count()).sum();
        let lost_albums = batches.iter().filter(|b| b.state == "lost").count();
        let mut v: Vec<Value> = batches
            .into_iter()
            .filter(|b| b.state != "lost")
            .map(|b| {
                let lost = if b.state == "undone" { 0 } else { b.files.iter().filter(|f| f.done && f.lost).count() };
                json!({
                    "id": b.id, "at": b.at, "title": b.title, "state": b.state,
                    "files": b.files.iter().filter(|f| f.live()).count(),
                    "lost": lost,
                    "to": b.files.iter().find(|f| f.live()).and_then(|f| Path::new(&f.to).parent().map(|p| p.display().to_string())),
                })
            })
            .collect();
        v.reverse();
        if lost_files > 0 {
            v.push(json!({ "state": "lost", "files": lost_files, "albums": lost_albums }));
        }
        json!(v)
    }

    /// Undoes the albums `ids` (all, when None), newest first: tags back,
    /// files back, the folders made for them gone. Returns how many files
    /// came back, and what could not.
    pub fn undo(&self, ids: Option<&[u64]>, on_moved: &OnMoved) -> Result<Value, String> {
        if self.running() {
            return Err("The organizer is at work: stop it first".into());
        }
        self.mark_lost();
        let j = self.journal().ok_or("No journal")?;
        let mut back = 0usize;
        let mut failed: Vec<Value> = Vec::new();
        let mut pairs = Vec::new();
        let mut batches = j.batches();
        batches.reverse();
        // Lost files (deleted outside Aura) have nothing to bring back.
        for mut b in batches.into_iter().filter(|b| open(b) && ids.is_none_or(|ids| ids.contains(&b.id))) {
            let mut all = true;
            for m in b.files.iter_mut().rev() {
                if !m.live() {
                    continue;
                }
                match apply::undo_file(m) {
                    Ok(()) => {
                        back += 1;
                        pairs.push((m.to.clone(), m.from.clone()));
                        m.done = false;
                    }
                    Err(e) => {
                        all = false;
                        failed.push(json!({ "path": m.to, "why": e }));
                    }
                }
            }
            // The cover file written beside the album, once no music is left by it.
            if let Some(c) = &b.cover_file {
                let dir = Path::new(c).parent();
                if !dir.is_some_and(|d| d.read_dir().is_ok_and(|mut r| r.any(|e| e.is_ok_and(|e| apply_audio(&e.path()))))) {
                    let _ = std::fs::remove_file(c);
                }
            }
            for m in b.files.iter().filter(|m| !m.lost) {
                let Some(dir) = Path::new(&m.to).parent() else { continue };
                if let Some(top) = new_library_of(Path::new(&m.to)) {
                    // NEW LIBRARY itself goes too once nothing is left in it.
                    let _ = std::fs::remove_dir(top.join(WORK));
                    apply::prune(dir, top.parent().unwrap_or(&top));
                } else if let Some(root) = b.root.as_deref().map(Path::new) {
                    apply::prune(dir, root);
                }
            }
            b.state = if all { "undone".into() } else { "done".into() };
            j.write(&b)?;
        }
        if !pairs.is_empty() {
            on_moved(&pairs);
        }
        Ok(json!({ "back": back, "failed": failed }))
    }

    /// Takes up the work the last run did not finish (at the app's start).
    pub fn resume(self: &Arc<Self>, index: Arc<Index>, roots: Vec<PathBuf>, on_moved: OnMoved) {
        self.mark_lost();
        self.follow_sidecars();
        let s = self.settings();
        let Some(scope) = s.scope.clone().map(PathBuf::from) else { return };
        let Some(root) = roots.into_iter().find(|r| scope.starts_with(r)) else { return };
        if !scope.is_dir() {
            return;
        }
        let me = self.clone();
        // After the library's own start-up scan has had its turn.
        let _ = std::thread::Builder::new().name("organizer-resume".into()).spawn(move || {
            std::thread::sleep(Duration::from_secs(20));
            let _ = me.start(index, root, scope, s.moving, on_moved);
        });
    }

    /// Starts the work on `scope` (a folder inside `root`) on a thread of its
    /// own. `moving`: albums found for sure go to their place in `root` as
    /// they come. The files of an older run's NEW LIBRARY are sorted already
    /// (`merge` brings them in).
    pub fn start(self: &Arc<Self>, index: Arc<Index>, root: PathBuf, scope: PathBuf, moving: bool, on_moved: OnMoved) -> Result<(), String> {
        if self.running() {
            return Err("The organizer is already at work".into());
        }
        self.cancel.store(false, Ordering::SeqCst);
        let newlib = root.join(NEW_LIBRARY);
        let tracks: Vec<Track> = index
            .tracks_under(&scope)
            .into_iter()
            .filter(|t| !Path::new(&t.path).starts_with(&newlib) && Path::new(&t.path).is_file())
            .collect();
        // Every file in the music folder holds its place: a song sorted onto
        // one is a duplicate (a file already at its place is in place).
        let taken: HashSet<String> = index.tracks_under(&root).iter().filter_map(|t| rel(&root, Path::new(&t.path))).map(|s| s.to_lowercase()).collect();
        let mut st = self.settings();
        let scope_s = scope.display().to_string();
        if st.scope.as_deref() != Some(scope_s.as_str()) {
            st = Settings { scope: Some(scope_s.clone()), root: Some(root.display().to_string()), moving, started: now_s(), work_s: 0 };
        }
        st.moving = moving;
        self.save_settings(&st);
        self.mark_lost();
        let moved_before = self.moved_under(&root);
        self.set(|j| {
            *j = Job {
                phase: "looking".into(),
                scope: scope_s,
                moving,
                files: tracks.len(),
                moved: moved_before,
                started: st.started,
                work_s: st.work_s,
                ..Default::default()
            };
        });
        let me = self.clone();
        let base = st.work_s;
        std::thread::Builder::new()
            .name("organizer".into())
            .spawn(move || {
                let t0 = Instant::now();
                *me.clock.lock().unwrap_or_else(|p| p.into_inner()) = Some((t0, base));
                let r = me.run(&tracks, &root, &scope, taken, moving, on_moved);
                *me.clock.lock().unwrap_or_else(|p| p.into_inner()) = None;
                let mut st = me.settings();
                st.work_s = base + t0.elapsed().as_secs();
                let cancelled = me.cancel.load(Ordering::SeqCst);
                let gave_up = me.job.lock().unwrap_or_else(|p| p.into_inner()).note.is_some();
                // Finished: nothing to take up at the next start.
                if r.is_ok() && !cancelled && !gave_up {
                    st.scope = None;
                }
                me.save_settings(&st);
                me.set(|j| {
                    j.work_s = st.work_s;
                    j.waiting_s = None;
                    match r {
                        Ok(()) if cancelled => j.phase = "cancelled".into(),
                        Ok(()) => {
                            j.phase = "done".into();
                            j.eta_s = None;
                        }
                        Err(e) => {
                            j.phase = "error".into();
                            j.error = Some(e);
                        }
                    }
                });
            })
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Files the journal has sorted under `root` that are at their place
    /// right now (one deleted by hand is not counted).
    fn moved_under(&self, root: &Path) -> usize {
        self.journal()
            .map(|j| j.batches())
            .unwrap_or_default()
            .iter()
            .filter(|b| open(b))
            .flat_map(|b| b.files.iter())
            .filter(|f| f.live() && Path::new(&f.to).starts_with(root) && Path::new(&f.to).is_file())
            .count()
    }

    /// An older run's NEW LIBRARY still holding files the Organizer put
    /// there, in one of `roots`: { files, folder, root } (Null: none).
    pub fn new_library(&self, roots: &[PathBuf]) -> Value {
        self.mark_lost();
        let mut by: Vec<(PathBuf, usize)> = Vec::new();
        for b in self.journal().map(|j| j.batches()).unwrap_or_default().iter().filter(|b| open(b)) {
            for f in b.files.iter().filter(|f| f.live()) {
                let Some(top) = new_library_of(Path::new(&f.to)) else { continue };
                // Only a NEW LIBRARY that is there with the file in it.
                if !top.parent().is_some_and(|r| roots.iter().any(|x| x == r)) || !top.is_dir() || !Path::new(&f.to).is_file() {
                    continue;
                }
                match by.iter_mut().find(|(t, _)| *t == top) {
                    Some((_, n)) => *n += 1,
                    None => by.push((top, 1)),
                }
            }
        }
        by.into_iter()
            .max_by_key(|(_, n)| *n)
            .map(|(top, n)| json!({ "files": n, "folder": top.display().to_string(), "root": top.parent().map(|r| r.display().to_string()) }))
            .unwrap_or(Value::Null)
    }

    /// Moves what an older run put into `<root>\NEW LIBRARY` to the same
    /// place in the music folder itself, each file with Aura's files beside
    /// it and its album's cover; the journal follows, so Undo still brings
    /// each file back to where it was first. A place that is taken: the file
    /// stays in NEW LIBRARY, listed. The emptied folders go (NEW LIBRARY too).
    pub fn merge(&self, roots: &[PathBuf], on_moved: &OnMoved) -> Result<Value, String> {
        if self.running() {
            return Err("The organizer is at work: wait for it or stop it first".into());
        }
        self.mark_lost();
        let j = self.journal().ok_or("No journal")?;
        let mut moved = 0usize;
        let mut stayed: Vec<Value> = Vec::new();
        let mut pairs: Vec<(String, String)> = Vec::new();
        let mut left_dirs: Vec<(PathBuf, PathBuf)> = Vec::new();
        for mut b in j.batches().into_iter().filter(|b| open(b)) {
            let mut changed = false;
            let mut root_of: Option<PathBuf> = None;
            for m in b.files.iter_mut().filter(|m| m.live()) {
                let to = PathBuf::from(&m.to);
                let Some(top) = new_library_of(&to) else { continue };
                let Some(root) = top.parent().filter(|r| roots.iter().any(|x| x == r)).map(Path::to_path_buf) else { continue };
                let Ok(rest) = to.strip_prefix(&top) else { continue };
                let dest = root.join(rest);
                if !to.is_file() {
                    continue;
                }
                match apply::move_file(&to, &dest) {
                    Ok(()) => {
                        apply::move_sidecars(&to, &dest);
                        m.to = dest.display().to_string();
                        pairs.push((to.display().to_string(), m.to.clone()));
                        moved += 1;
                        changed = true;
                    }
                    Err(why) => stayed.push(json!({ "path": to.display().to_string(), "why": why })),
                }
                if let Some(d) = to.parent() {
                    left_dirs.push((d.to_path_buf(), root.clone()));
                }
                root_of = Some(root);
            }
            let Some(root) = root_of else { continue };
            // The album's cover beside it goes along (when any file went),
            // unless one is there.
            if let Some(c) = b.cover_file.clone().map(PathBuf::from).filter(|_| changed) {
                if let (Some(top), true) = (new_library_of(&c), c.is_file()) {
                    let dest = c.strip_prefix(&top).map(|r| root.join(r)).unwrap_or_default();
                    let audio_left = c.parent().is_some_and(|d| d.read_dir().is_ok_and(|mut r| r.any(|e| e.is_ok_and(|e| apply_audio(&e.path())))));
                    if !dest.as_os_str().is_empty() && apply::move_file(&c, &dest).is_ok() {
                        b.cover_file = Some(dest.display().to_string());
                        changed = true;
                    } else if !audio_left {
                        // Ours, written beside the album: the album has one where it went.
                        let _ = std::fs::remove_file(&c);
                        b.cover_file = None;
                        changed = true;
                    }
                }
            }
            if changed {
                b.root = Some(root.display().to_string());
                j.write(&b)?;
            }
        }
        for (d, root) in &left_dirs {
            if let Some(top) = new_library_of(d) {
                let _ = std::fs::remove_dir_all(top.join(WORK));
            }
            apply::prune(d, root);
        }
        if !pairs.is_empty() {
            on_moved(&pairs);
        }
        Ok(json!({ "moved": moved, "stayed": stayed }))
    }

    /// Aura's own files beside each moved track (its analysis) that an
    /// earlier version left in the old folder go to the track's new place.
    fn follow_sidecars(&self) {
        let Some(j) = self.journal() else { return };
        for b in j.batches().iter().filter(|b| open(b)) {
            for m in b.files.iter().filter(|m| m.live()) {
                apply::move_sidecars(Path::new(&m.from), Path::new(&m.to));
            }
        }
    }

    /// A file the journal moved that is neither at its place nor back where
    /// it was (deleted by hand outside Aura) is marked lost; an album whose
    /// files are all lost is "lost". Lost ones are not counted, merged,
    /// followed or undone, and nothing on disk is touched for them. A lost
    /// file found at its place again counts again. Not while the music
    /// folder itself is not there (a drive unplugged loses nothing).
    fn mark_lost(&self) {
        if self.running() {
            return;
        }
        let Some(j) = self.journal() else { return };
        for mut b in j.batches().into_iter().filter(|b| b.state == "done" || b.state == "lost") {
            let first = b.files.iter().find(|m| m.done).map(|m| PathBuf::from(&m.to));
            let root = b.root.clone().map(PathBuf::from).or_else(|| first.as_deref().and_then(new_library_of).and_then(|t| t.parent().map(Path::to_path_buf)));
            if !root.is_some_and(|r| r.is_dir()) {
                continue;
            }
            let mut changed = false;
            for m in b.files.iter_mut().filter(|m| m.done) {
                let gone = !Path::new(&m.to).exists() && !Path::new(&m.from).exists();
                if gone != m.lost {
                    m.lost = gone;
                    changed = true;
                }
            }
            let all_lost = b.files.iter().any(|m| m.done) && b.files.iter().filter(|m| m.done).all(|m| m.lost);
            let state = if all_lost { "lost" } else { "done" };
            if b.state != state {
                b.state = state.into();
                changed = true;
            }
            if changed {
                let _ = j.write(&b);
            }
        }
    }

    /// A batch left "begun" by an exit in its middle: the files that reached
    /// their place are counted done (their old tags unknown), the batch closed.
    fn mend_journal(&self) {
        let Some(j) = self.journal() else { return };
        for mut b in j.batches().into_iter().filter(|b| b.state == "begun") {
            for m in b.files.iter_mut().filter(|m| !m.done) {
                if Path::new(&m.to).exists() && !Path::new(&m.from).exists() {
                    m.done = true;
                }
            }
            b.state = "done".into();
            let _ = j.write(&b);
        }
    }

    fn save_prints(&self, kept: &HashMap<String, Kept>) {
        if let Some(f) = self.file("prints.json") {
            let _ = std::fs::create_dir_all(f.parent().unwrap());
            let _ = std::fs::write(&f, serde_json::to_vec(kept).unwrap_or_default());
        }
    }

    fn save_plan(&self, run: &Run, scope: &Path, last: bool) {
        let mut j = self.job.lock().unwrap_or_else(|p| p.into_inner()).clone();
        j.work_s = self.work_now(j.work_s);
        let mut page = json!({
            "root": run.root.display().to_string(),
            "scope": scope.display().to_string(),
            "made": now_s(),
            "final": last,
            "moving": run.moving,
            "target": run.root.display().to_string(),
            "report": {
                "files": j.files, "found": j.found, "notFound": j.looked.saturating_sub(j.found),
                "started": j.started, "workS": j.work_s,
            },
            "problems": run.problems,
            "entries": run.entries,
        });
        restate(&mut page, &j);
        self.keep_plan(page);
    }

    fn keep_plan(&self, page: Value) {
        if let Some(f) = self.file("plan.json") {
            let _ = std::fs::create_dir_all(f.parent().unwrap());
            let _ = std::fs::write(f, serde_json::to_vec(&page).unwrap_or_default());
        }
        *self.plan.lock().unwrap_or_else(|p| p.into_inner()) = Some(page);
    }

    /// Sorts what a finished plan found into the music folder, with no new
    /// analysis: with no `releases`, every album found for sure (ready) not
    /// moved yet; with `releases`, those albums, ready or to check (the user
    /// looked and agreed). On a thread of its own (phase "moving"); each
    /// entry moved is marked `applied` in the plan, a file that stayed gets
    /// its `problem`. Returns the job's status.
    pub fn apply_plan(self: &Arc<Self>, releases: Option<Vec<String>>, on_moved: OnMoved) -> Result<Value, String> {
        if self.running() {
            return Err("The organizer is at work: wait for it or stop it first".into());
        }
        let page = self.plan();
        let root = page["root"].as_str().map(PathBuf::from).ok_or("No plan to move from: analyze first")?;
        let sure = releases.is_none();
        let picked: Vec<(usize, plan::Entry)> = page["entries"]
            .as_array()
            .map(|a| a.as_slice())
            .unwrap_or_default()
            .iter()
            .enumerate()
            .filter(|(_, e)| e["applied"] != true && !(sure && e.get("problem").is_some()))
            .filter_map(|(i, e)| Some((i, serde_json::from_value::<plan::Entry>(e.clone()).ok()?)))
            // A file at its place already (a plan made for NEW LIBRARY did
            // not know) stays as it is.
            .filter(|(_, e)| e.to.as_ref().is_some_and(|to| to.to_lowercase() != e.from.to_lowercase()))
            .filter(|(_, e)| match &releases {
                None => e.state == plan::State::Ready,
                Some(rs) => matches!(e.state, plan::State::Ready | plan::State::Check) && e.choice.as_ref().is_some_and(|c| rs.contains(&c.release)),
            })
            .collect();
        if picked.is_empty() {
            return Err("Nothing left to move".into());
        }
        self.cancel.store(false, Ordering::SeqCst);
        let r = &page["report"];
        let n = |k: &str| r[k].as_u64().unwrap_or(0) as usize;
        self.mark_lost();
        let moved_before = self.moved_under(&root);
        self.set(|j| {
            *j = Job {
                phase: "moving".into(),
                scope: page["scope"].as_str().unwrap_or_default().into(),
                moving: true,
                files: picked.len(),
                moved: moved_before,
                albums: n("albums"),
                covers_found: n("coversFound"),
                covers_missing: n("coversMissing"),
                problems: page["problems"].as_array().map_or(0, |p| p.len()),
                started: r["started"].as_u64().unwrap_or(0),
                work_s: r["workS"].as_u64().unwrap_or(0),
                ..Default::default()
            };
        });
        let me = self.clone();
        std::thread::Builder::new()
            .name("organizer-move".into())
            .spawn(move || {
                let r = me.move_picked(page, &root, picked, on_moved);
                let cancelled = me.cancel.load(Ordering::SeqCst);
                me.set(|j| match r {
                    Ok(()) if cancelled => j.phase = "cancelled".into(),
                    Ok(()) => j.phase = "moved".into(),
                    Err(e) => {
                        j.phase = "error".into();
                        j.error = Some(e);
                    }
                });
            })
            .map_err(|e| e.to_string())?;
        Ok(self.status())
    }

    fn move_picked(&self, mut page: Value, root: &Path, picked: Vec<(usize, plan::Entry)>, on_moved: OnMoved) -> Result<(), String> {
        self.mend_journal();
        let _ = std::fs::remove_dir_all(root.join(WORK));
        let mut run = Run {
            root,
            moving: true,
            layout: Layout::default(),
            taken: HashSet::new(),
            entries: Vec::new(),
            problems: page["problems"].as_array().cloned().unwrap_or_default(),
            journal: self.journal(),
            cover_net: if cfg!(test) { None } else { net().ok() },
            on_moved,
            saved: Instant::now(),
        };
        if run.journal.is_none() {
            return Err("No place for the journal".into());
        }
        // The plan now has moves: its report shows them (albums, covers).
        page["moving"] = json!(true);
        let mut by_release: Vec<(String, Vec<(usize, plan::Entry)>)> = Vec::new();
        for (i, e) in picked {
            let rel = e.choice.as_ref().map(|c| c.release.clone()).unwrap_or_default();
            match by_release.iter_mut().find(|(r, _)| *r == rel) {
                Some((_, v)) => v.push((i, e)),
                None => by_release.push((rel, vec![(i, e)])),
            }
        }
        for (_, album) in by_release {
            if self.cancel.load(Ordering::SeqCst) {
                break;
            }
            let refs: Vec<&plan::Entry> = album.iter().map(|(_, e)| e).collect();
            let out: HashMap<String, Result<(), String>> = self.apply_album(&mut run, &refs).into_iter().collect();
            for (i, e) in &album {
                let Some(slot) = page["entries"].get_mut(*i) else { continue };
                match out.get(&e.from) {
                    Some(Ok(())) => {
                        slot["applied"] = json!(true);
                        if let Some(o) = slot.as_object_mut() {
                            o.remove("problem");
                        }
                    }
                    Some(Err(why)) => slot["problem"] = json!(why),
                    None => {}
                }
            }
            self.set(|j| j.looked += album.len());
            if run.saved.elapsed() > SAVE_EVERY {
                self.restate_and_keep(&mut page, &run);
                run.saved = Instant::now();
            }
        }
        let _ = std::fs::remove_dir_all(root.join(WORK));
        self.restate_and_keep(&mut page, &run);
        Ok(())
    }

    fn restate_and_keep(&self, page: &mut Value, run: &Run) {
        let j = self.job.lock().unwrap_or_else(|p| p.into_inner()).clone();
        page["problems"] = json!(run.problems);
        page["made"] = json!(now_s());
        restate(page, &j);
        self.keep_plan(page.clone());
    }

    /// Waits `secs`, saying so; false once stopped.
    fn wait_busy(&self, secs: u64) -> bool {
        for left in (1..=secs).rev() {
            if self.cancel.load(Ordering::SeqCst) {
                self.set(|j| j.waiting_s = None);
                return false;
            }
            self.set(|j| j.waiting_s = Some(left));
            std::thread::sleep(Duration::from_secs(1));
        }
        self.set(|j| j.waiting_s = None);
        true
    }

    fn run(&self, tracks: &[Track], root: &Path, scope: &Path, taken: HashSet<String>, moving: bool, on_moved: OnMoved) -> Result<(), String> {
        let mut kept: HashMap<String, Kept> =
            self.file("prints.json").and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        self.mend_journal();
        let _ = std::fs::remove_dir_all(root.join(WORK));
        let services = Services::new(Box::new(net()?), env!("CARGO_PKG_VERSION"), self.dir.clone().unwrap_or_else(std::env::temp_dir).join("cache"));
        let pool = rayon::ThreadPoolBuilder::new().num_threads(PRINT_THREADS).build().map_err(|e| e.to_string())?;
        let mut run = Run {
            root,
            moving,
            layout: Layout::default(),
            taken,
            entries: Vec::new(),
            problems: Vec::new(),
            journal: self.journal(),
            cover_net: if moving { net().ok() } else { None },
            on_moved,
            saved: Instant::now(),
        };
        // The tags each file has now, for the plan's "was → becomes".
        let started = Instant::now();
        let mut busy_files = 0u32;
        let mut done = 0usize;
        for group in folders(tracks) {
            if self.cancel.load(Ordering::SeqCst) {
                break;
            }
            // 1. Fingerprints of the folder (kept per file as it is).
            let todo: Vec<&&Track> =
                group.iter().filter(|t| t.tags.dsd.is_empty() && !kept.get(&t.path).is_some_and(|k| k.size == t.size && k.mtime == t.mtime)).collect();
            let made: Mutex<Vec<(String, Kept)>> = Mutex::new(Vec::new());
            pool.install(|| {
                use rayon::prelude::*;
                todo.par_iter().for_each(|t| {
                    if self.cancel.load(Ordering::SeqCst) {
                        return;
                    }
                    if let Some(p) = print_file(Path::new(&t.path)) {
                        made.lock().unwrap().push((t.path.clone(), Kept { size: t.size, mtime: t.mtime, print: p }));
                    }
                });
            });
            kept.extend(made.into_inner().unwrap_or_default());
            self.set(|j| j.printed += group.len());
            if self.cancel.load(Ordering::SeqCst) {
                break;
            }
            // 2. Lookups, paced.
            let mut looked: Vec<(&Track, Option<f64>, Via, Vec<(aura_organizer::musicbrainz::Recording, f64)>)> = Vec::new();
            let mut gave_up = false;
            for t in &group {
                let stem = Path::new(&t.path).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                let k = Known {
                    duration: (t.tags.duration_s > 0.0).then_some(t.tags.duration_s),
                    mb_recording: None,
                    artist: t.tags.artist.clone(),
                    title: t.tags.title.clone(),
                    stem,
                    fingerprint: kept.get(&t.path).map(|k| k.print.clone()),
                };
                let mut rounds = 0u32;
                let (via, cands) = loop {
                    match identify::candidates(&services, &k) {
                        Ok(v) => {
                            busy_files = 0;
                            break v;
                        }
                        Err(e) if e.contains("invalid API key") => return Err(e),
                        Err(e) if e.contains("busy") && rounds < BUSY_ROUNDS => {
                            rounds += 1;
                            if !self.wait_busy(BUSY_WAIT_S) {
                                return Ok(());
                            }
                        }
                        Err(e) => {
                            if e.contains("busy") {
                                busy_files += 1;
                                gave_up = busy_files >= BUSY_FILES;
                            }
                            break (Via::Search, vec![]);
                        }
                    }
                };
                if gave_up {
                    break;
                }
                let found = !cands.is_empty();
                looked.push((t, k.duration, via, cands));
                done += 1;
                let per = started.elapsed().as_secs_f64() / done as f64;
                self.set(|j| {
                    j.looked += 1;
                    if found {
                        j.found += 1;
                    }
                    j.eta_s = Some((per * j.files.saturating_sub(j.looked) as f64) as u64);
                });
            }
            if gave_up {
                // The folder is left as it is; it and the rest wait for the next start.
                self.set(|j| j.note = Some("the services stayed busy: the rest goes on at the next start".into()));
                break;
            }
            // 3. The folder's plan, and the move of what is sure.
            self.settle(&mut run, &looked);
            if run.saved.elapsed() > SAVE_EVERY {
                self.save_plan(&run, scope, false);
                self.save_prints(&kept);
                run.saved = Instant::now();
            }
        }
        self.save_prints(&kept);
        let _ = std::fs::remove_dir_all(root.join(WORK));
        self.save_plan(&run, scope, !self.cancel.load(Ordering::SeqCst));
        Ok(())
    }

    /// One folder's files: the votes, the choices, the entries; then, when
    /// moving, each release found for sure goes to its place in the music folder at once.
    fn settle(&self, run: &mut Run, looked: &[(&Track, Option<f64>, Via, Vec<(aura_organizer::musicbrainz::Recording, f64)>)]) {
        let groups: Vec<Vec<String>> = looked
            .iter()
            .map(|(_, d, _, c)| {
                let mut g: Vec<String> = c.iter().flat_map(|(r, _)| matcher::groups(r, *d)).collect();
                g.sort();
                g.dedup();
                g
            })
            .collect();
        let v = plan::votes(&groups);
        let mut items = Vec::new();
        let mut info: HashMap<String, (&Track, Via)> = HashMap::new();
        for (t, d, via, c) in looked {
            let Some(r) = rel(run.root, Path::new(&t.path)) else { continue };
            info.insert(r.clone(), (t, *via));
            items.push(plan::Item { path: r, duration: *d, choice: identify::choose(c, *d, &v) });
        }
        let entries = plan::build(&items, &run.layout, &run.taken);
        // Claimed now: a later folder's copy of the same song is a duplicate.
        for e in &entries {
            if matches!(e.state, plan::State::Ready | plan::State::Check) {
                if let Some(to) = &e.to {
                    run.taken.insert(to.to_lowercase());
                }
            }
        }
        let mut applied: HashMap<String, Result<(), String>> = HashMap::new();
        if run.moving {
            let mut by_release: Vec<(String, Vec<&plan::Entry>)> = Vec::new();
            for e in entries.iter().filter(|e| e.state == plan::State::Ready) {
                let Some(c) = &e.choice else { continue };
                match by_release.iter_mut().find(|(r, _)| *r == c.release) {
                    Some((_, v)) => v.push(e),
                    None => by_release.push((c.release.clone(), vec![e])),
                }
            }
            for (_, album) in by_release {
                if self.cancel.load(Ordering::SeqCst) {
                    break;
                }
                applied.extend(self.apply_album(run, &album));
            }
        }
        for e in &entries {
            let mut j = json!(e);
            if let Some((t, via)) = info.get(&e.from) {
                let g = &t.tags;
                j["via"] = json!(via);
                j["was"] = json!({ "title": g.title, "artist": g.artist, "album": g.album, "albumArtist": g.album_artist, "year": g.year, "track": g.track_no, "art": g.art });
            }
            match applied.get(&e.from) {
                Some(Ok(())) => j["applied"] = json!(true),
                Some(Err(why)) => j["problem"] = json!(why),
                None => {}
            }
            run.entries.push(j);
        }
    }

    /// One release's files to their place in the music folder: the journal first, the cover,
    /// each file (apply.rs), the cover file beside them. Per file: Ok, or why
    /// it stayed.
    fn apply_album(&self, run: &mut Run, album: &[&plan::Entry]) -> Vec<(String, Result<(), String>)> {
        let mut out = Vec::new();
        let Some(c0) = album.first().and_then(|e| e.choice.clone()) else { return out };
        let Some(journal) = run.journal.as_ref() else { return out };
        // An album still arriving (a download writing beside it or into its
        // place) waits for the next run: nothing of it moves now.
        let busy_at = album.iter().find_map(|e| {
            let from = under(run.root, &e.from);
            let to = e.to.as_ref().map(|t| under(run.root, t));
            [Some(from.clone()), from.parent().map(Path::to_path_buf), to.clone(), to.as_ref().and_then(|t| t.parent().map(Path::to_path_buf))]
                .into_iter()
                .flatten()
                .find(|p| busy::touches(p))
        });
        if let Some(p) = busy_at {
            let why = "a download is writing into its folder: sorted on the next run";
            run.problems.push(json!({ "path": p.display().to_string(), "why": why }));
            return album.iter().map(|e| (e.from.clone(), Err(why.to_string()))).collect();
        }
        let mut b = Batch {
            id: journal.next_id(),
            at: now_s(),
            title: format!("{} - {}", c0.album_artist, c0.album),
            files: album
                .iter()
                .filter_map(|e| Some(Moved { from: under(run.root, &e.from).display().to_string(), to: under(run.root, e.to.as_ref()?).display().to_string(), before: None, done: false, orig: None, lost: false }))
                .collect(),
            state: "begun".into(),
            cover_file: None,
            root: Some(run.root.display().to_string()),
        };
        if journal.write(&b).is_err() {
            return out;
        }
        let ua = aura_organizer::user_agent(env!("CARGO_PKG_VERSION"));
        let cover = run.cover_net.as_ref().and_then(|n| cover_for(n, &ua, &c0));
        self.set(|j| {
            j.albums += 1;
            if cover.is_some() {
                j.covers_found += 1;
            } else {
                j.covers_missing += 1;
            }
        });
        let work = run.root.join(WORK);
        let keep = self.file("undo");
        let mut pairs = Vec::new();
        for (m, e) in b.files.iter_mut().zip(album.iter()) {
            let vals = e.choice.as_ref().map(apply::values).unwrap_or_default();
            match apply::apply_file(m, &vals, cover.as_deref(), &work, keep.as_deref()) {
                Outcome::Done { .. } | Outcome::MovedOnly => {
                    pairs.push((m.from.clone(), m.to.clone()));
                    out.push((e.from.clone(), Ok(())));
                }
                Outcome::Kept(why) => {
                    run.problems.push(json!({ "path": m.from, "why": why }));
                    out.push((e.from.clone(), Err(why)));
                }
            }
        }
        // The album's picture beside it, for players that read the folder.
        if let (Some(img), Some(dir)) = (cover.as_ref(), b.files.iter().find(|m| m.done).and_then(|m| Path::new(&m.to).parent().map(Path::to_path_buf))) {
            let f = dir.join("cover.jpg");
            if !f.exists() && img.starts_with(&[0xFF, 0xD8]) && std::fs::write(&f, img).is_ok() {
                b.cover_file = Some(f.display().to_string());
            }
        }
        b.state = "done".into();
        let _ = journal.write(&b);
        let moved = pairs.len();
        self.set(|j| {
            j.moved += moved;
            j.problems = run.problems.len();
        });
        // The folder the album left, when nothing is left in it.
        for m in b.files.iter().filter(|m| m.done) {
            if let Some(d) = Path::new(&m.from).parent() {
                apply::prune(d, run.root);
            }
        }
        if !pairs.is_empty() {
            (run.on_moved)(&pairs);
        }
        out
    }
}

/// The plan's counts (entries not moved yet, by state) and the report's move
/// numbers, from its entries and the job.
fn restate(page: &mut Value, j: &Job) {
    let entries = page["entries"].as_array().map(|a| a.as_slice()).unwrap_or_default();
    let count = |s: &str| entries.iter().filter(|e| e["state"] == s && e["applied"] != true).count();
    let counts = json!({
        "ready": count("ready"),
        "check": count("check"),
        "unknown": count("unknown"),
        "duplicate": count("duplicate"),
        "inPlace": count("inPlace"),
        "moved": j.moved,
    });
    let problems = page["problems"].as_array().map_or(0, |p| p.len());
    page["counts"] = counts;
    if !page["report"].is_object() {
        page["report"] = json!({});
    }
    let r = &mut page["report"];
    r["moved"] = json!(j.moved);
    r["albums"] = json!(j.albums);
    r["coversFound"] = json!(j.covers_found);
    r["coversMissing"] = json!(j.covers_missing);
    r["problems"] = json!(problems);
}

/// Whether a path is a music file (the folder of an undone album still has one).
fn apply_audio(p: &Path) -> bool {
    super::index::is_audio(p)
}

/// The NEW LIBRARY folder a path is in.
fn new_library_of(p: &Path) -> Option<PathBuf> {
    p.ancestors().find(|a| a.file_name().is_some_and(|n| n == NEW_LIBRARY)).map(Path::to_path_buf)
}

/// Files that may be music or a film the library does not play: a folder
/// with one is never offered for the Recycle Bin.
const MEDIA_EXT: &[&str] = &[
    "iso", "mka", "mkv", "mp4", "m4b", "m4v", "avi", "mov", "webm", "vob", "tak", "tta", "ofr", "shn", "ac3", "dts", "wma", "ra", "rm", "mid",
    "midi", "dff", "dsf", "sacd", "zip", "rar", "7z",
];

fn is_media(p: &Path) -> bool {
    apply_audio(p) || p.extension().and_then(|e| e.to_str()).is_some_and(|e| MEDIA_EXT.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// What a folder holds all the way down.
#[derive(Default)]
struct Held {
    bytes: u64,
    files: usize,
    /// Music (or what may be) somewhere inside, or a folder that cannot be read.
    media: bool,
    /// A few of its file names, one per kind.
    examples: Vec<String>,
}

fn held(dir: &Path, h: &mut Held) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        h.media = true;
        return;
    };
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else {
            h.media = true;
            continue;
        };
        let p = e.path();
        if ft.is_dir() {
            held(&p, h);
        } else {
            h.files += 1;
            h.bytes += e.metadata().map(|m| m.len()).unwrap_or(0);
            // A download's unfinished file is music on its way.
            if is_media(&p) || busy::is_partial(&p) {
                h.media = true;
            }
            let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase());
            if h.examples.len() < 5 && !h.examples.iter().any(|x| Path::new(x).extension().map(|y| y.to_string_lossy().to_lowercase()) == ext) {
                h.examples.push(e.file_name().to_string_lossy().to_string());
            }
        }
        if h.media {
            return;
        }
    }
}

/// The folders under `root` (never `root` itself) with no music at all left
/// anywhere inside: what sorting left behind (a cue, a log, pictures, Aura's
/// analysis, a download's leftovers). The topmost such folder only, each
/// with its size, its file count and a few of its names. Hidden and system
/// folders are left out.
pub fn leftovers(root: &Path) -> Vec<Value> {
    let mut out = Vec::new();
    fn walk(dir: &Path, out: &mut Vec<Value>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut subs: Vec<PathBuf> = rd
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && !super::index::is_hidden(&e.file_name().to_string_lossy()))
            .map(|e| e.path())
            .collect();
        subs.sort();
        for d in subs {
            let mut h = Held::default();
            held(&d, &mut h);
            // Being written into, or just made empty for a download: not left over.
            if busy::why_not_now(&d, h.files == 0).is_some() {
                continue;
            }
            if h.media {
                walk(&d, out);
            } else {
                out.push(json!({ "path": d.display().to_string(), "bytes": h.bytes, "files": h.files, "examples": h.examples }));
            }
        }
    }
    walk(root, &mut out);
    out
}

/// Sends the folders `dirs` to the Recycle Bin (`del`), each only when it is
/// inside one of `roots` (not one of them) and still has no music inside.
pub fn clean(dirs: &[String], roots: &[PathBuf], del: &dyn Fn(&Path) -> Result<(), String>) -> Value {
    let roots: Vec<PathBuf> = roots.iter().filter_map(|r| std::fs::canonicalize(r).ok()).collect();
    let (mut moved, mut bytes) = (0usize, 0u64);
    let mut skipped: Vec<Value> = Vec::new();
    for d in dirs {
        let why = (|| -> Result<u64, String> {
            let real = std::fs::canonicalize(d).map_err(|_| "it is gone".to_string())?;
            if !real.is_dir() {
                return Err("not a folder".into());
            }
            if !roots.iter().any(|r| real.starts_with(r) && real != *r) {
                return Err("not inside the music folders".into());
            }
            let mut h = Held::default();
            held(&real, &mut h);
            if h.media {
                return Err("there is music in it".into());
            }
            if let Some(why) = busy::why_not_now(&real, h.files == 0) {
                return Err(why.into());
            }
            del(Path::new(d))?;
            Ok(h.bytes)
        })();
        match why {
            Ok(b) => {
                moved += 1;
                bytes += b;
            }
            Err(why) => skipped.push(json!({ "path": d, "why": why })),
        }
    }
    json!({ "moved": moved, "bytes": bytes, "skipped": skipped })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wav_gets_a_fingerprint_through_the_decoder() {
        let d = std::env::temp_dir().join(format!("aura-org-print-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("t.wav");
        crate::library::index::tests::write_wav(&f, 44_100, 16, 44_100 * 20);
        let p = print_file(&f).expect("a fingerprint");
        assert!(p.starts_with("AQ"), "{p}");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn an_album_goes_to_its_place_in_the_music_folder_and_comes_back_on_undo() {
        let d = std::env::temp_dir().join(format!("aura-org-apply-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let root = d.join("music");
        let src = root.join("Downloads").join("track 8.wav");
        std::fs::create_dir_all(src.parent().unwrap()).unwrap();
        crate::library::index::tests::write_wav(&src, 44_100, 16, 44_100);
        let org = Organizer::new(Some(d.join("data")));
        let c = matcher::Choice {
            recording: "r".into(), release: "rel".into(), release_group: "rg".into(), kind: "Album".into(),
            title: "Get Lucky".into(), artist: "Daft Punk".into(), album: "Random Access Memories".into(),
            album_artist: "Daft Punk".into(), year: Some(2013), track: 8, tracks: 13, disc: 1, confidence: 0.97, others: vec![],
        };
        let e = plan::Entry {
            from: "Downloads/track 8.wav".into(),
            to: Some("Daft Punk/2013 - Random Access Memories/08. Get Lucky.wav".into()),
            state: plan::State::Ready, choice: Some(c), same_as: None,
        };
        let seen: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
        let s2 = seen.clone();
        let on: OnMoved = Arc::new(move |p: &[(String, String)]| s2.lock().unwrap().extend_from_slice(p));
        let mut run = Run {
            root: &root, moving: true, layout: Layout::default(), taken: HashSet::new(), entries: vec![], problems: vec![],
            journal: org.journal(), cover_net: None, on_moved: on.clone(), saved: Instant::now(),
        };
        let out = org.apply_album(&mut run, &[&e]);
        assert_eq!(out, vec![("Downloads/track 8.wav".to_string(), Ok(()))]);
        let to = root.join("Daft Punk").join("2013 - Random Access Memories").join("08. Get Lucky.wav");
        assert!(to.exists() && !src.exists());
        assert!(!root.join(NEW_LIBRARY).exists(), "straight into the music folder");
        assert!(!root.join("Downloads").exists(), "the emptied folder goes");
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert_eq!(org.history()[0]["files"], 1);
        assert_eq!(org.moved_under(&root), 1);

        let r = org.undo(None, &on).unwrap();
        assert_eq!(r["back"], 1);
        assert!(src.exists() && !to.exists());
        assert!(!root.join("Daft Punk").exists(), "the album's folders go once empty");
        assert!(root.exists());
        assert_eq!(org.history()[0]["state"], "undone");
        let _ = std::fs::remove_dir_all(d);
    }

    fn wait_idle(org: &Organizer) {
        let t0 = Instant::now();
        while org.running() && t0.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!org.running());
    }

    #[test]
    fn a_finished_plan_is_moved_later_the_sure_albums_then_one_to_check() {
        let d = std::env::temp_dir().join(format!("aura-org-later-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let root = d.join("music");
        for f in ["a/1.wav", "b/2.wav", "c/3.wav"] {
            let p = under(&root, f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            crate::library::index::tests::write_wav(&p, 44_100, 16, 44_100);
        }
        let choice = |rel: &str, album: &str, n: u32| {
            json!({
                "recording": format!("r{n}"), "release": rel, "releaseGroup": format!("g{n}"), "kind": "Album",
                "title": format!("Song {n}"), "artist": "X", "album": album, "albumArtist": "X", "year": 2001,
                "track": n, "tracks": 3, "disc": 1, "confidence": 0.9, "others": [],
            })
        };
        let org = Organizer::new(Some(d.join("data")));
        org.keep_plan(json!({
            "root": root.display().to_string(), "scope": root.display().to_string(), "final": true, "moving": false,
            "report": { "files": 3, "found": 2, "notFound": 1, "started": 5, "workS": 120 },
            "problems": [],
            "entries": [
                { "from": "a/1.wav", "to": "X/2001 - A/01. Song 1.wav", "state": "ready", "choice": choice("ra", "A", 1) },
                { "from": "b/2.wav", "to": "X/2001 - B/02. Song 2.wav", "state": "check", "choice": choice("rb", "B", 2) },
                { "from": "c/3.wav", "to": null, "state": "unknown", "choice": null },
            ],
        }));
        let on: OnMoved = Arc::new(|_: &[(String, String)]| {});
        org.apply_plan(None, on.clone()).unwrap();
        wait_idle(&org);
        let newlib = root.clone();
        assert!(under(&newlib, "X/2001 - A/01. Song 1.wav").exists(), "sorted into the music folder itself");
        assert!(under(&root, "b/2.wav").exists(), "the one to check stays");
        let p = org.plan();
        assert_eq!(p["entries"][0]["applied"], true);
        assert_eq!(p["counts"]["ready"], 0);
        assert_eq!(p["counts"]["check"], 1);
        assert_eq!(p["report"]["moved"], 1);
        assert_eq!(p["report"]["workS"], 120, "the analysis time is kept");
        assert!(org.apply_plan(None, on.clone()).is_err(), "nothing sure left");

        org.apply_plan(Some(vec!["rb".into()]), on.clone()).unwrap();
        wait_idle(&org);
        assert!(under(&newlib, "X/2001 - B/02. Song 2.wav").exists());
        let p = org.plan();
        assert_eq!(p["entries"][1]["applied"], true);
        assert_eq!(p["counts"]["check"], 0);
        assert_eq!(p["report"]["moved"], 2);
        assert_eq!(p["report"]["albums"], 2);
        assert!(under(&root, "c/3.wav").exists());
        // Saved: a new Organizer reads the same plan.
        assert_eq!(Organizer::new(Some(d.join("data"))).plan()["counts"]["check"], 0);

        assert_eq!(org.undo(None, &on).unwrap()["back"], 2);
        assert!(under(&root, "a/1.wav").exists() && under(&root, "b/2.wav").exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn an_old_new_library_is_merged_into_the_music_folder_and_undo_still_brings_it_back() {
        let d = std::env::temp_dir().join(format!("aura-org-merge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let root = d.join("music");
        let newlib = root.join(NEW_LIBRARY);
        let org = Organizer::new(Some(d.join("data")));
        let j = org.journal().unwrap();
        // As an earlier version left it: two albums in NEW LIBRARY, one with
        // Aura's analysis and a cover; the second one's place is taken.
        let mut orig = Vec::new();
        for (id, from, to) in [(1, "a/1.wav", "X/2001 - A/01. Song 1.wav"), (2, "b/2.wav", "X/2001 - B/02. Song 2.wav")] {
            let (from, to) = (under(&root, from), under(&newlib, to));
            std::fs::create_dir_all(from.parent().unwrap()).unwrap();
            crate::library::index::tests::write_wav(&from, 44_100, 16, 4_410 * id as u32);
            orig.push((from.clone(), std::fs::read(&from).unwrap()));
            apply::move_file(&from, &to).unwrap();
            let _ = std::fs::remove_dir(from.parent().unwrap());
            let mut b = Batch {
                id, at: 1, title: format!("X - {id}"), state: "done".into(), cover_file: None, root: None,
                files: vec![Moved { from: from.display().to_string(), to: to.display().to_string(), before: None, done: true, orig: None, lost: false }],
            };
            if id == 1 {
                std::fs::write(to.with_file_name("01. Song 1.wav.hp_kit.json"), b"{}").unwrap();
                let c = to.with_file_name("cover.jpg");
                std::fs::write(&c, [0xFF, 0xD8, 1]).unwrap();
                b.cover_file = Some(c.display().to_string());
            }
            j.write(&b).unwrap();
        }
        let taken = under(&root, "X/2001 - B/02. Song 2.wav");
        std::fs::create_dir_all(taken.parent().unwrap()).unwrap();
        std::fs::write(&taken, b"another copy").unwrap();
        assert_eq!(org.new_library(std::slice::from_ref(&root))["files"], 2);

        let seen: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
        let s2 = seen.clone();
        let on: OnMoved = Arc::new(move |p: &[(String, String)]| s2.lock().unwrap().extend_from_slice(p));
        let r = org.merge(std::slice::from_ref(&root), &on).unwrap();
        assert_eq!(r["moved"], 1);
        assert_eq!(r["stayed"].as_array().unwrap().len(), 1, "a taken place: it stays, listed");
        let a = under(&root, "X/2001 - A/01. Song 1.wav");
        assert!(a.is_file() && a.with_file_name("01. Song 1.wav.hp_kit.json").is_file() && a.with_file_name("cover.jpg").is_file());
        assert!(!under(&newlib, "X/2001 - A").exists(), "the emptied folder in NEW LIBRARY goes");
        assert!(under(&newlib, "X/2001 - B/02. Song 2.wav").is_file());
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert_eq!(org.new_library(std::slice::from_ref(&root))["files"], 1);
        assert!(org.merge(&[d.join("elsewhere")], &on).unwrap()["moved"] == 0, "only the music folders given");

        assert_eq!(org.undo(None, &on).unwrap()["back"], 2);
        for (from, bytes) in &orig {
            assert_eq!(&std::fs::read(from).unwrap(), bytes, "back where it was first, as it was");
        }
        assert!(under(&root, "a").join("1.wav.hp_kit.json").is_file(), "the analysis comes back with it");
        assert!(!newlib.exists(), "NEW LIBRARY goes once empty");
        assert!(!under(&root, "X/2001 - A").exists());
        assert!(taken.is_file(), "the other copy is not touched");
        assert!(org.new_library(std::slice::from_ref(&root)).is_null());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn leftover_folders_without_music_are_found_and_go_to_the_bin_but_never_one_with_music() {
        let d = std::env::temp_dir().join(format!("aura-org-left-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let root = d.join("music");
        let put = |rel: &str, bytes: &[u8]| {
            let p = under(&root, rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, bytes).unwrap();
        };
        put("Old Rip/CD1/album.cue", b"cue");
        put("Old Rip/CD1/rip.log", b"log");
        put("Old Rip/cover.jpg", b"jpg");
        put("Old Rip/a.flac.hp_kit.json", b"{}");
        put("Artist/2001 - A/01. Song.flac", b"x");
        put("Artist/2001 - A/cover.jpg", b"jpg");
        put("Artist/scans/back.jpg", b"jpg");
        put("Films/movie.mkv", b"mkv");
        put("download.fdmdownload/part", b"p");
        put(".aura-work/x.tmp", b"t");
        // A folder with no music in it (a note left behind).
        put("Empty/notes.txt", b"n");
        // Just made and empty (a download's new folder) and one a download
        // writes into: neither is left over.
        std::fs::create_dir_all(root.join("Just Made")).unwrap();
        put("Arriving/01 - T.flac.part", b"p");
        let _writing = busy::hold([root.join("Arriving")]);
        let found = leftovers(&root);
        let paths: Vec<String> = found.iter().map(|v| v["path"].as_str().unwrap().to_string()).collect();
        let want: Vec<String> = ["Artist/scans", "Empty", "Old Rip", "download.fdmdownload"].iter().map(|r| under(&root, r).display().to_string()).collect();
        assert_eq!(paths, want, "the topmost folders with no music; never one with music, a film or a hidden one");
        let old = &found[2];
        assert_eq!(old["files"], 4);
        assert_eq!(old["bytes"], 3 + 3 + 3 + 2);

        // A folder that got music since, and one outside: refused.
        put("Empty/new.flac", b"x");
        let outside = d.join("other");
        std::fs::create_dir_all(&outside).unwrap();
        let gone: Mutex<Vec<PathBuf>> = Mutex::default();
        let del = |p: &Path| {
            gone.lock().unwrap().push(p.to_path_buf());
            std::fs::remove_dir_all(p).map_err(|e| e.to_string())
        };
        let mut dirs: Vec<String> = want.clone();
        dirs.push(outside.display().to_string());
        dirs.push(root.display().to_string());
        dirs.push(root.join("Just Made").display().to_string());
        let r = clean(&dirs, std::slice::from_ref(&root), &del);
        assert_eq!(r["moved"], 3);
        let skipped = r["skipped"].as_array().unwrap();
        assert_eq!(skipped.len(), 4);
        assert_eq!(skipped[0]["why"], "there is music in it");
        assert!(skipped[3]["why"].as_str().unwrap().contains("download"), "{:?}", skipped[3]);
        assert!(root.join("Just Made").is_dir() && root.join("Arriving").is_dir());
        assert!(root.join("Empty").join("new.flac").is_file() && outside.is_dir() && root.join("Artist/2001 - A/01. Song.flac").is_file());
        assert!(!root.join("Old Rip").exists());
        assert_eq!(gone.lock().unwrap().len(), 3);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_time_shown_goes_on_while_a_run_works() {
        let org = Organizer::new(None);
        assert_eq!(org.work_now(7), 7);
        *org.clock.lock().unwrap() = Some((Instant::now() - Duration::from_secs(30), 100));
        assert!(org.work_now(0) >= 130);
    }

    #[test]
    fn paths_relative_to_the_folder() {
        let root = Path::new("/music");
        assert_eq!(rel(root, Path::new("/music/Downloads/a b.flac")).as_deref(), Some("Downloads/a b.flac"));
        assert_eq!(rel(root, Path::new("/other/x.flac")), None);
    }
}
