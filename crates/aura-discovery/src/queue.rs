//! The download queue, kept and run by the app or the streamer itself, not by
//! a page: Restore (a playlist's lost files), Upgrade (a better copy in the
//! file's place) and Discovery's downloads go on while no page is open, a
//! phone asleep, and every page shows the one queue.
//!
//! A page puts tracks in with what to search (`searchPlanOf`, worked out by
//! the page as before) and where the file goes; here each is searched for in
//! turn (one search at a time, the starts `GAP` apart, `PARALLEL` at once),
//! downloaded (`courier_fetch`, `courier_wait`), and brought into the
//! library: imported into a music folder, or put in the old file's place
//! (Upgrade, only when it is the same recording by its sound). What the
//! library should hear of it (the file moved: plays, playlists; a rescan)
//! the host does (`Host::arrived`).
//!
//! Kept in `download-queue.json`; a download cut by closing goes on from the
//! same copy (`resume`).

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::courier::{self as hub, BetterThan, CourierState, Emit, Resume};
use crate::import::{import_track, replace_track, ImportAsk, ReplaceAsk};

/// Downloads at once, when the rules do not say (`rules.queue_limits`).
pub const PARALLEL: usize = 5;
/// Between two starts, when the rules do not say.
pub const GAP: Duration = Duration::from_secs(7);
/// The search's turn is kept a little after it (Soulseek's server dislikes
/// searches in a row), when the rules do not say.
pub const BREATH: Duration = Duration::from_secs(4);

/// How fast the queue goes: downloads at once, between two starts, the
/// search's turn kept after it — the rules' numbers (`rules.queue_limits`).
fn limits() -> (usize, Duration, Duration) {
    let v = aura_rules::call("queue_limits", &Value::Null).unwrap_or(Value::Null);
    let secs = |k: &str, d: Duration| v[k].as_f64().filter(|s| *s >= 0.0 && *s < 3600.0).map(Duration::from_secs_f64).unwrap_or(d);
    let parallel = v["parallel"].as_u64().filter(|n| (1..=50).contains(n)).map_or(PARALLEL, |n| n as usize);
    (parallel, secs("gapSecs", GAP), secs("breathSecs", BREATH))
}
/// Ended jobs kept for the panel.
const ENDED_KEPT: usize = 300;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Step {
    pub query: String,
    pub need: Option<String>,
    pub title: Option<String>,
}

/// Where the file goes, when it is not an Upgrade.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Dest {
    pub root: String,
    pub artist: String,
    pub album: String,
    pub track: Option<u32>,
    pub title: String,
    pub cover_url: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Spec {
    pub plan: Vec<Step>,
    pub take: Option<String>,
    /// Upgrade: only a copy better than this (`BetterThan`).
    pub better_than: Option<Value>,
    /// Upgrade: the file the copy takes the place of.
    pub replace: String,
    pub into: Option<Dest>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Kept {
    pub id: Option<String>,
    pub peer: String,
    pub path: String,
    pub size: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Job {
    pub id: u64,
    pub track: Value,
    pub origin: Value,
    pub spec: Spec,
    /// waiting | running | paused | failed | done | best
    pub state: String,
    /// Why it failed, as a code the page words: notFound, unavailable|N,
    /// failed, failed|<message>, otherRec.
    pub why: Option<String>,
    pub pct: f64,
    pub quality: String,
    pub size: u64,
    pub speed: f64,
    pub peer: String,
    pub found: usize,
    pub queued: bool,
    /// The file it became (done).
    pub path: Option<String>,
    /// Upgrade: the file it took the place of.
    pub replaced: Option<String>,
    pub resume: Option<Kept>,
    #[serde(skip)]
    transfer: Option<String>,
    /// Paused or cancelled while it ran: its run ends quietly.
    #[serde(skip)]
    stopped: bool,
    /// Not started again before its run has ended.
    #[serde(skip)]
    settling: bool,
}

fn ended(j: &Job) -> bool {
    j.state == "done" || j.state == "best"
}

pub type Spawn = Arc<dyn Fn(Pin<Box<dyn Future<Output = ()> + Send>>) + Send + Sync>;

/// What the app or the streamer lends the queue.
pub struct Host {
    pub courier: Arc<CourierState>,
    pub emit: Emit,
    pub spawn: Spawn,
    pub roots: Arc<dyn Fn() -> Vec<PathBuf> + Send + Sync>,
    /// The streamer takes files from Soulseek's downloads only.
    pub downloads_only: bool,
    pub to_bin: Arc<dyn Fn(&Path) -> Result<(), String> + Send + Sync>,
    /// Whether two files are one recording by their sound (None: unknown).
    pub same: Arc<dyn Fn(&str, &str) -> Option<bool> + Send + Sync>,
    /// A file came: `from` (the lost or the replaced file) is now `to`.
    pub arrived: Arc<dyn Fn(&str, &str) + Send + Sync>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    held: bool,
    seq: u64,
    jobs: Vec<Job>,
}

#[derive(Default)]
struct Inner {
    jobs: Vec<Job>,
    seq: u64,
    held: bool,
    last_start: Option<Instant>,
    due: bool,
    /// Soulseek is not signed in: the queue waits (looked at again later).
    asleep: bool,
}

static QUEUE: std::sync::OnceLock<Arc<Queue>> = std::sync::OnceLock::new();

/// The process's one queue (the app's or the streamer's), kept in `file`.
pub fn shared(file: impl FnOnce() -> Option<PathBuf>) -> &'static Arc<Queue> {
    QUEUE.get_or_init(|| Queue::open(file()))
}

pub struct Queue {
    file: Option<PathBuf>,
    inner: Mutex<Inner>,
    host: Mutex<Option<Arc<Host>>>,
    search: Arc<tokio::sync::Mutex<()>>,
}

/// The key a track is known by in the queue (as the page's `trackKey`).
fn key_of(t: &Value) -> String {
    let s = |k: &str| t.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_lowercase();
    format!("{}|{}", s("artist"), if s("name").is_empty() { s("title") } else { s("name") })
}

fn origin_path(j: &Job) -> &str {
    j.origin.get("path").and_then(|v| v.as_str()).unwrap_or("")
}

impl Queue {
    pub fn open(file: Option<PathBuf>) -> Arc<Queue> {
        let saved: Saved = file
            .as_ref()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let jobs = saved
            .jobs
            .into_iter()
            .map(|mut j| {
                if j.state == "running" {
                    j.state = "waiting".into();
                }
                j.pct = if ended(&j) { 1.0 } else { 0.0 };
                j.speed = 0.0;
                j
            })
            .collect::<Vec<_>>();
        let seq = jobs.iter().map(|j| j.id).max().unwrap_or(0).max(saved.seq);
        Arc::new(Queue {
            file,
            inner: Mutex::new(Inner { jobs, seq, held: saved.held, ..Default::default() }),
            host: Mutex::new(None),
            search: Arc::new(tokio::sync::Mutex::new(())),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn host(&self) -> Option<Arc<Host>> {
        self.host.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// The app or the streamer is ready: the queue starts (what waited since
    /// the last close goes on).
    pub fn start(self: &Arc<Self>, host: Host) {
        *self.host.lock().unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(host));
        self.kick();
    }

    fn save(&self, g: &Inner) {
        let Some(f) = &self.file else { return };
        let mut ended_n = 0;
        let mut jobs: Vec<Job> = g.jobs.iter().rev().filter(|j| !ended(j) || { ended_n += 1; ended_n <= ENDED_KEPT }).cloned().collect();
        jobs.reverse();
        let s = Saved { held: g.held, seq: g.seq, jobs };
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let tmp = f.with_extension("json.tmp");
        if serde_json::to_vec(&s).ok().is_some_and(|b| std::fs::write(&tmp, b).is_ok()) {
            let _ = std::fs::rename(&tmp, f);
        }
    }

    fn change(&self, f: impl FnOnce(&mut Inner)) {
        let mut g = self.lock();
        f(&mut g);
        self.save(&g);
    }

    // ── what the pages ask ──────────────────────────────────────────────

    pub fn list(&self) -> Value {
        let g = self.lock();
        json!({ "jobs": g.jobs, "held": g.held, "asleep": g.asleep })
    }

    /// Adds `{ track, origin, spec, state? }` items; a track whose origin path
    /// (else whose name) waits already is not added twice. How many came in.
    pub fn add(self: &Arc<Self>, items: Vec<Value>) -> usize {
        self.put(items).iter().filter(|(_, new)| *new).count()
    }

    /// One item, followed by the page that put it in (Discovery): its id,
    /// the one there already when it waits.
    pub fn fetch(self: &Arc<Self>, item: Value) -> u64 {
        self.put(vec![item]).first().map(|x| x.0).unwrap_or(0)
    }

    /// The items in; for each, its job's id and whether it is new.
    fn put(self: &Arc<Self>, items: Vec<Value>) -> Vec<(u64, bool)> {
        let mut out = Vec::new();
        self.change(|g| {
            for it in items {
                let track = it.get("track").cloned().unwrap_or(Value::Null);
                let origin = it.get("origin").cloned().unwrap_or(Value::Null);
                let path = origin.get("path").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let key = key_of(&track);
                let spec: Spec = it.get("spec").cloned().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
                let dupe = g.jobs.iter_mut().filter(|j| !ended(j)).find(|j| {
                    if path.is_empty() { origin_path(j).is_empty() && key_of(&j.track) == key } else { origin_path(j) == path }
                });
                if let Some(d) = dupe {
                    // Asked for again after it failed: once more, by the new plan.
                    if d.state == "failed" {
                        d.spec = spec;
                        d.track = track;
                        d.origin = origin;
                        d.state = "waiting".into();
                        d.why = None;
                        d.pct = 0.0;
                        out.push((d.id, true));
                    } else {
                        out.push((d.id, false));
                    }
                    continue;
                }
                let state = match it.get("state").and_then(|v| v.as_str()) {
                    Some(s @ ("paused" | "failed")) => s.to_string(),
                    _ => "waiting".to_string(),
                };
                let resume = it.get("resume").cloned().and_then(|v| serde_json::from_value(v).ok());
                g.seq += 1;
                let id = g.seq;
                g.jobs.push(Job { id, track, origin, spec, state, resume, ..Default::default() });
                out.push((id, true));
            }
        });
        self.kick();
        out
    }

    pub fn pause(self: &Arc<Self>, id: u64) {
        let t = self.stop(id, "paused");
        self.cancel_transfer(t);
        self.kick();
    }

    /// The job leaves the queue; its transfer stops.
    pub fn cancel(self: &Arc<Self>, id: u64) {
        let t = self.stop(id, "cancelled");
        self.change(|g| g.jobs.retain(|j| j.id != id));
        self.cancel_transfer(t);
        self.kick();
    }

    fn stop(&self, id: u64, to: &str) -> Option<String> {
        let mut t = None;
        self.change(|g| {
            if let Some(j) = g.jobs.iter_mut().find(|j| j.id == id) {
                if j.state == "running" {
                    j.stopped = true;
                    j.settling = true;
                    t = j.transfer.clone();
                    j.state = to.into();
                } else if j.state == "waiting" || to == "cancelled" {
                    j.state = to.into();
                }
            }
        });
        t
    }

    fn cancel_transfer(&self, t: Option<String>) {
        let (Some(t), Some(h)) = (t, self.host()) else { return };
        let c = h.courier.clone();
        (h.spawn)(Box::pin(async move {
            let _ = hub::courier_cancel(&c, t).await;
        }));
    }

    pub fn resume(self: &Arc<Self>, id: u64) {
        self.change(|g| {
            if let Some(j) = g.jobs.iter_mut().find(|j| j.id == id && (j.state == "paused" || j.state == "failed")) {
                j.state = "waiting".into();
                j.why = None;
            }
        });
        self.kick();
    }

    pub fn pause_all(self: &Arc<Self>) {
        let ids: Vec<u64> = self.lock().jobs.iter().filter(|j| j.state == "running" || j.state == "waiting").map(|j| j.id).collect();
        let mut ts = Vec::new();
        for id in ids {
            ts.push(self.stop(id, "paused"));
        }
        self.change(|g| g.held = false);
        for t in ts {
            self.cancel_transfer(t);
        }
    }

    pub fn resume_all(self: &Arc<Self>) {
        self.change(|g| {
            g.held = false;
            for j in g.jobs.iter_mut().filter(|j| j.state == "paused") {
                j.state = "waiting".into();
            }
        });
        self.kick();
    }

    pub fn retry_all(self: &Arc<Self>) {
        self.change(|g| {
            g.held = false;
            for j in g.jobs.iter_mut().filter(|j| j.state == "paused" || j.state == "failed") {
                j.state = "waiting".into();
                j.why = None;
            }
        });
        self.kick();
    }

    pub fn clear_done(&self) {
        self.change(|g| g.jobs.retain(|j| !ended(j)));
    }

    /// A command of the pages: `dlq_list`, `dlq_add {items}`, `dlq_pause {id}`…
    pub fn command(self: &Arc<Self>, cmd: &str, args: &Value) -> Result<Value, String> {
        let id = || args.get("id").and_then(|v| v.as_u64()).ok_or_else(|| "no id".to_string());
        match cmd {
            "dlq_list" => Ok(self.list()),
            "dlq_add" => {
                let items = args.get("items").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                Ok(json!(self.add(items)))
            }
            "dlq_fetch" => Ok(json!(self.fetch(args.get("item").cloned().unwrap_or(Value::Null)))),
            "dlq_pause" => Ok(json!(self.pause(id()?))),
            "dlq_resume" | "dlq_retry" => Ok(json!(self.resume(id()?))),
            "dlq_cancel" => Ok(json!(self.cancel(id()?))),
            "dlq_pause_all" => Ok(json!(self.pause_all())),
            "dlq_resume_all" => Ok(json!(self.resume_all())),
            "dlq_retry_all" => Ok(json!(self.retry_all())),
            "dlq_clear_done" => Ok(json!(self.clear_done())),
            _ => Err(format!("{cmd} is not a queue command")),
        }
    }

    // ── the run ─────────────────────────────────────────────────────────

    /// Starts what may start now; the next start when its turn comes.
    pub fn kick(self: &Arc<Self>) {
        let Some(h) = self.host() else { return };
        let now = Instant::now();
        let (starts, wait) = {
            let mut g = self.lock();
            if g.held || g.asleep {
                return;
            }
            let (starts, wait) = next_starts(&mut g, now);
            if !starts.is_empty() {
                self.save(&g);
            }
            let wait = wait.filter(|_| !std::mem::replace(&mut g.due, true));
            (starts, wait)
        };
        for id in starts {
            let me = self.clone();
            let h2 = h.clone();
            (h.spawn)(Box::pin(async move { me.run(h2, id).await }));
        }
        if let Some(w) = wait {
            let me = self.clone();
            (h.spawn)(Box::pin(async move {
                tokio::time::sleep(w).await;
                me.lock().due = false;
                me.kick();
            }));
        }
    }

    fn job(&self, id: u64) -> Option<Job> {
        self.lock().jobs.iter().find(|j| j.id == id).cloned()
    }

    fn stopped(&self, id: u64) -> bool {
        self.lock().jobs.iter().find(|j| j.id == id).is_none_or(|j| j.stopped)
    }

    #[cfg(test)]
    fn with_job(&self, id: u64, f: impl FnOnce(&mut Job)) {
        self.change(|g| {
            if let Some(j) = g.jobs.iter_mut().find(|j| j.id == id) {
                f(j);
            }
        });
    }

    /// The download's progress, from `courier-progress`.
    fn progress(&self, id: u64, p: &Value) {
        let mut g = self.lock();
        let Some(j) = g.jobs.iter_mut().find(|j| j.id == id) else { return };
        if j.stopped || j.transfer.as_deref() != p.get("id").and_then(|v| v.as_str()) {
            return;
        }
        let num = |k: &str| p.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
        j.pct = (num("percent") / 100.0).clamp(0.0, 1.0);
        j.speed = num("speed");
        let st = p.get("state").and_then(|v| v.as_str()).unwrap_or("");
        j.queued = st == "Queued";
        if let Some(q) = p.get("quality").and_then(|v| v.as_str()).filter(|q| !q.is_empty()) {
            j.quality = q.into();
        }
        if num("size") > 0.0 {
            j.size = num("size") as u64;
        }
        if let Some(peer) = p.get("peer").and_then(|v| v.as_str()) {
            j.peer = peer.into();
        }
        if num("found") > 0.0 {
            j.found = num("found") as usize;
        }
        if st == "Switching" {
            j.resume = None;
        }
    }

    /// Soulseek signed in, or signed in with the account it had: else the
    /// queue sleeps and looks again in a while.
    async fn awake(self: &Arc<Self>, h: &Host) -> bool {
        let mut info = hub::courier_info(&h.courier).await.ok();
        if info.as_ref().is_some_and(|i| i.installed && !i.signed_in && i.username.is_some()) {
            info = hub::courier_init(&h.emit, &h.courier, Some(false)).await.ok();
        }
        info.is_some_and(|i| i.signed_in)
    }

    async fn run(self: Arc<Self>, h: Arc<Host>, id: u64) {
        let outcome = self.clone().work(h.clone(), id).await;
        let mut arrived = None;
        let mut asleep = false;
        self.change(|g| {
            let Some(j) = g.jobs.iter_mut().find(|j| j.id == id) else { return };
            let stopped = j.stopped;
            j.stopped = false;
            j.settling = false;
            j.transfer = None;
            j.speed = 0.0;
            if stopped {
                return;
            }
            match outcome {
                Outcome::Done { path, replaced } => {
                    j.state = "done".into();
                    j.pct = 1.0;
                    j.resume = None;
                    let from = replaced.clone().unwrap_or_else(|| origin_path(j).to_string());
                    if !from.is_empty() && from != path {
                        arrived = Some((from, path.clone()));
                    } else {
                        arrived = Some((String::new(), path.clone()));
                    }
                    j.path = Some(path);
                    j.replaced = replaced;
                }
                Outcome::Best => {
                    j.state = "best".into();
                    j.pct = 1.0;
                    j.resume = None;
                    j.why = None;
                }
                Outcome::Failed(why) => {
                    j.state = "failed".into();
                    j.why = Some(why);
                    j.resume = None;
                }
                Outcome::Asleep => {
                    j.state = "waiting".into();
                    asleep = true;
                }
            }
            if asleep {
                g.asleep = true;
            }
        });
        if let Some((from, to)) = arrived {
            (h.arrived)(&from, &to);
        }
        if self.lock().asleep {
            let me = self.clone();
            (h.spawn)(Box::pin(async move {
                tokio::time::sleep(Duration::from_secs(20)).await;
                me.lock().asleep = false;
                me.kick();
            }));
        }
        self.kick();
    }

    async fn work(self: Arc<Self>, h: Arc<Host>, id: u64) -> Outcome {
        if !self.awake(&h).await {
            return Outcome::Asleep;
        }
        let Some(job) = self.job(id) else { return Outcome::Failed("failed".into()) };
        let spec = job.spec.clone();
        if spec.plan.is_empty() {
            return Outcome::Failed("notFound".into());
        }
        let me = self.clone();
        let host_emit = h.emit.clone();
        let emit: Emit = Arc::new(move |name: &str, payload: Value| {
            if name == "courier-progress" {
                me.progress(id, &payload);
            }
            host_emit(name, payload);
        });
        let better: Option<BetterThan> = spec.better_than.clone().and_then(|v| serde_json::from_value(v).ok());

        let mut res: Option<hub::FetchResult> = None;
        let (mut no_better, mut last_bad) = (false, None::<String>);
        // Cut by closing: the same file from the same peer first.
        if let Some(k) = job.resume.as_ref().filter(|k| !k.peer.is_empty() && !k.path.is_empty()) {
            let r = Resume { id: k.id.clone(), peer: k.peer.clone(), path: k.path.clone(), size: k.size };
            if let Ok(r) = hub::courier_fetch(&emit, &h.courier, spec.plan[0].query.clone(), None, None, None, None, Some(r), None, None).await {
                if r.status == "Started" && r.id.is_some() {
                    res = Some(r);
                }
            }
        }
        if res.is_none() {
            let turn = self.search.clone().lock_owned().await;
            for step in &spec.plan {
                if self.stopped(id) {
                    break;
                }
                match hub::courier_fetch(&emit, &h.courier, step.query.clone(), None, None, step.title.clone(), step.need.clone(), None, spec.take.clone(), better.clone()).await {
                    Ok(r) => {
                        let (started, unavailable) = (r.status == "Started" && r.id.is_some(), r.status == "Unavailable");
                        if r.status == "NoBetter" {
                            no_better = true;
                        }
                        res = Some(r);
                        if started || unavailable {
                            break;
                        }
                    }
                    Err(e) => last_bad = Some(e),
                }
            }
            (h.spawn)(Box::pin(async move {
                tokio::time::sleep(limits().2).await;
                drop(turn);
            }));
        }
        let started = res.as_ref().filter(|r| r.status == "Started").and_then(|r| r.id.clone());
        let Some(tid) = started else {
            if no_better {
                return Outcome::Best;
            }
            if let Some(e) = last_bad.filter(|_| res.is_none()) {
                return Outcome::Failed(format!("failed|{e}"));
            }
            return Outcome::Failed(match res.as_ref().map(|r| r.status.as_str()) {
                Some("NotFound") => "notFound".into(),
                Some("Unavailable") => format!("unavailable|{}", res.as_ref().map(|r| r.found).unwrap_or(0)),
                Some(s) => format!("failed|{s}"),
                None => "failed".into(),
            });
        };
        let r = res.unwrap_or_else(|| unreachable!());
        let stop_now = {
            let mut g = self.lock();
            match g.jobs.iter_mut().find(|j| j.id == id) {
                Some(j) => {
                    j.transfer = Some(tid.clone());
                    j.quality = r.quality.clone().unwrap_or_default();
                    j.size = r.size.unwrap_or(0);
                    j.found = r.found;
                    if let (Some(peer), Some(path)) = (r.peer.clone(), r.path.clone()) {
                        j.peer = peer.clone();
                        j.resume = Some(Kept { id: Some(tid.clone()), peer, path, size: r.size.unwrap_or(0) });
                    }
                    let s = j.stopped;
                    self.save(&g);
                    s
                }
                None => true,
            }
        };
        // Paused or cancelled while it was searched for: it stops at once.
        if stop_now {
            let _ = hub::courier_cancel(&h.courier, tid).await;
            return Outcome::Failed("failed".into());
        }
        let end = match hub::courier_wait(&emit, &h.courier, tid).await {
            Ok(e) => e,
            Err(e) => return Outcome::Failed(format!("failed|{e}")),
        };
        if self.stopped(id) {
            return Outcome::Failed("failed".into());
        }
        let Some(got) = end.path.clone().filter(|_| end.state == "Succeeded") else {
            return Outcome::Failed(end.error.map(|e| format!("failed|{e}")).unwrap_or_else(|| "failed".into()));
        };
        let downloads = if h.downloads_only { h.courier.downloads_dir().await } else { None };
        let only = h.downloads_only;
        let source_ok = move |p: &Path| !only || downloads.as_deref().is_some_and(|d| inside(p, d));
        let roots = (h.roots)();
        if !spec.replace.is_empty() {
            // By the sound: another recording never takes the file's place.
            let (same, a, b) = (h.same.clone(), spec.replace.clone(), got.clone());
            let verdict = tokio::task::spawn_blocking(move || same(&a, &b)).await.ok().flatten();
            if verdict == Some(false) {
                return Outcome::Failed("otherRec".into());
            }
            let bin = h.to_bin.clone();
            let to_bin = move |p: &Path| bin(p);
            return match replace_track(ReplaceAsk { old: spec.replace.clone(), source: got }, &roots, &source_ok, &to_bin).await {
                Ok(r) => Outcome::Done { path: r.path, replaced: Some(spec.replace.clone()) },
                Err(e) => Outcome::Failed(format!("failed|{e}")),
            };
        }
        let into = spec.into.clone().unwrap_or_default();
        // The folder the page chose, if it is a music folder; else the first.
        let root = roots
            .iter()
            .map(|r| r.display().to_string())
            .find(|r| !into.root.is_empty() && r == &into.root)
            .or_else(|| roots.first().map(|r| r.display().to_string()))
            .unwrap_or_default();
        if root.is_empty() {
            return Outcome::Failed("noRoots".into());
        }
        let ext = Path::new(&got).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let ask = ImportAsk {
            root,
            artist: if into.artist.is_empty() { "Unknown Artist".into() } else { into.artist },
            album: if into.album.is_empty() { "Singles".into() } else { into.album },
            track: into.track,
            title: into.title,
            ext,
            audio_url: String::new(),
            audio_path: Some(got),
            cover_url: into.cover_url,
        };
        match import_track(ask, &roots, &source_ok).await {
            Ok(r) => Outcome::Done { path: r.path, replaced: None },
            Err(e) => Outcome::Failed(format!("failed|{e}")),
        }
    }
}

enum Outcome {
    Done { path: String, replaced: Option<String> },
    Best,
    Failed(String),
    Asleep,
}

/// The waiting jobs that start now (states set to running), and how long
/// until the next may start when one waits for its turn.
fn next_starts(g: &mut Inner, now: Instant) -> (Vec<u64>, Option<Duration>) {
    let (parallel, gap, _) = limits();
    let mut running = g.jobs.iter().filter(|j| j.state == "running").count();
    let mut starts = Vec::new();
    let mut wait = None;
    for i in 0..g.jobs.len() {
        if running >= parallel {
            break;
        }
        if g.jobs[i].state != "waiting" || g.jobs[i].settling {
            continue;
        }
        if let Some(t) = g.last_start {
            let el = now.saturating_duration_since(t);
            if el < gap {
                wait = Some(gap - el);
                break;
            }
        }
        g.last_start = Some(now);
        let j = &mut g.jobs[i];
        j.state = "running".into();
        j.pct = 0.0;
        j.why = None;
        starts.push(j.id);
        running += 1;
    }
    (starts, wait)
}

/// `p` is inside `dir`, both as the disk has them.
fn inside(p: &Path, dir: &Path) -> bool {
    match (p.canonicalize(), dir.canonicalize()) {
        (Ok(p), Ok(d)) => p.starts_with(d),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, path: &str) -> Value {
        json!({ "track": { "name": name, "artist": "A" }, "origin": { "kind": "restore", "path": path }, "spec": { "plan": [{ "query": name }] } })
    }

    #[test]
    fn the_same_track_is_not_added_twice() {
        let q = Queue::open(None);
        assert_eq!(q.add(vec![item("One", "a.mp3"), item("One", "a.mp3"), item("Two", "b.mp3")]), 2);
        assert_eq!(q.add(vec![item("One", "a.mp3")]), 0);
        let d = json!({ "track": { "name": "Three", "artist": "A" }, "spec": {} });
        assert_eq!(q.add(vec![d.clone(), d]), 1);
        assert_eq!(q.lock().jobs.len(), 3);
    }

    #[test]
    fn a_failed_track_asked_again_goes_again_by_the_new_plan() {
        let q = Queue::open(None);
        q.add(vec![item("One", "a.mp3")]);
        {
            let mut g = q.lock();
            g.jobs[0].state = "failed".into();
            g.jobs[0].why = Some("otherRec".into());
        }
        assert_eq!(q.add(vec![item("One again", "a.mp3")]), 1);
        let g = q.lock();
        assert_eq!(g.jobs.len(), 1);
        assert!(g.jobs[0].state == "waiting" || g.jobs[0].state == "running");
        assert_eq!(g.jobs[0].spec.plan[0].query, "One again");
        assert_eq!(g.jobs[0].why, None);
    }

    #[test]
    fn starts_are_a_gap_apart_and_five_at_most() {
        let q = Queue::open(None);
        let items: Vec<Value> = (0..8).map(|i| item(&format!("T{i}"), &format!("{i}.mp3"))).collect();
        q.add(items);
        let t0 = Instant::now();
        let mut g = q.lock();
        let (s, w) = next_starts(&mut g, t0);
        assert_eq!(s.len(), 1);
        assert_eq!(w, Some(GAP));
        let (s, w) = next_starts(&mut g, t0 + Duration::from_secs(3));
        assert!(s.is_empty());
        assert_eq!(w, Some(Duration::from_secs(4)));
        let mut t = t0;
        for _ in 0..10 {
            t += GAP;
            next_starts(&mut g, t);
        }
        assert_eq!(g.jobs.iter().filter(|j| j.state == "running").count(), PARALLEL);
    }

    #[test]
    fn pause_resume_cancel_and_all() {
        let q = Queue::open(None);
        q.add(vec![item("One", "a.mp3"), item("Two", "b.mp3")]);
        q.pause(1);
        assert_eq!(q.job(1).unwrap().state, "paused");
        q.resume(1);
        assert_eq!(q.job(1).unwrap().state, "waiting");
        q.cancel(2);
        assert!(q.job(2).is_none());
        q.pause_all();
        assert_eq!(q.job(1).unwrap().state, "paused");
        q.retry_all();
        assert_eq!(q.job(1).unwrap().state, "waiting");
        q.with_job(1, |j| j.state = "done".into());
        q.clear_done();
        assert!(q.lock().jobs.is_empty());
    }

    #[test]
    fn a_running_job_paused_is_stopped_and_not_started_again_till_its_run_ends() {
        let q = Queue::open(None);
        q.add(vec![item("One", "a.mp3")]);
        {
            let mut g = q.lock();
            next_starts(&mut g, Instant::now());
        }
        q.pause(1);
        let j = q.job(1).unwrap();
        assert_eq!((j.state.as_str(), j.stopped, j.settling), ("paused", true, true));
        q.resume(1);
        let mut g = q.lock();
        assert!(next_starts(&mut g, Instant::now() + GAP).0.is_empty(), "settling");
    }

    #[test]
    fn kept_over_a_restart_and_a_running_one_waits_again() {
        let f = std::env::temp_dir().join(format!("aura-dlq-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&f);
        {
            let q = Queue::open(Some(f.clone()));
            q.add(vec![item("One", "a.mp3"), item("Two", "b.mp3")]);
            q.with_job(1, |j| {
                j.state = "running".into();
                j.resume = Some(Kept { id: Some("x".into()), peer: "p".into(), path: "@@a\\One.flac".into(), size: 9 });
            });
            q.with_job(2, |j| j.state = "best".into());
        }
        let q = Queue::open(Some(f.clone()));
        let j = q.job(1).unwrap();
        assert_eq!(j.state, "waiting");
        assert_eq!(j.resume.unwrap().peer, "p");
        assert_eq!(j.spec.plan[0].query, "One");
        assert_eq!(q.job(2).unwrap().state, "best");
        q.add(vec![item("Three", "c.mp3")]);
        assert_eq!(q.job(3).unwrap().track["name"], "Three");
        let _ = std::fs::remove_file(&f);
    }

    #[test]
    fn progress_counts_for_its_own_transfer_only() {
        let q = Queue::open(None);
        q.add(vec![item("One", "a.mp3")]);
        q.with_job(1, |j| j.transfer = Some("t1".into()));
        q.progress(1, &json!({ "id": "t2", "percent": 50.0 }));
        assert_eq!(q.job(1).unwrap().pct, 0.0);
        q.progress(1, &json!({ "id": "t1", "percent": 50.0, "quality": "FLAC 16/44", "state": "Queued", "peer": "p" }));
        let j = q.job(1).unwrap();
        assert_eq!((j.pct, j.quality.as_str(), j.queued, j.peer.as_str()), (0.5, "FLAC 16/44", true, "p"));
    }

    #[test]
    fn commands_answer() {
        let q = Queue::open(None);
        assert_eq!(q.command("dlq_add", &json!({ "items": [item("One", "a.mp3")] })).unwrap(), json!(1));
        assert_eq!(q.command("dlq_list", &json!({})).unwrap()["jobs"][0]["state"], "waiting");
        q.command("dlq_pause", &json!({ "id": 1 })).unwrap();
        assert_eq!(q.command("dlq_list", &json!({})).unwrap()["jobs"][0]["state"], "paused");
        assert!(q.command("dlq_nope", &json!({})).is_err());
        let d = json!({ "item": { "track": { "name": "Two", "artist": "B" }, "origin": { "kind": "discovery" } } });
        let id = q.command("dlq_fetch", &d).unwrap();
        assert_eq!(id, json!(2));
        assert_eq!(q.command("dlq_fetch", &d).unwrap(), id, "the one there already");
    }
}
