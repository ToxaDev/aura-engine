//! Making the filters the radio plays, in the background, into the folder next
//! to the app that the lookup searches. One making runs at a time and never
//! together with an update's install. Progress is read from the
//! `/filters/status` route, like the updater's.
//!
//! Shared by the app and the streamer: each hands over its install lock
//! (`set_hooks`) and runs the work on a thread of its own (`start_make`).

pub mod storage;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use lazy_static::lazy_static;
use serde::Serialize;

use crate::audio::converter::dsp::filter as flt;

/// What the host (the app, the streamer) lends: its updater's lock, so a
/// making and an install never both start.
pub struct Hooks {
    pub unless_installing: fn(&str, &mut dyn FnMut() -> Result<(), String>) -> Result<(), String>,
}

static HOOKS: std::sync::OnceLock<Hooks> = std::sync::OnceLock::new();

/// Called once at start.
pub fn set_hooks(h: Hooks) {
    let _ = HOOKS.set(h);
}

fn unless_installing(refusal: &str, mut start: impl FnMut() -> Result<(), String>) -> Result<(), String> {
    match HOOKS.get() {
        Some(h) => (h.unless_installing)(refusal, &mut start),
        None => start(),
    }
}

/// What the dialog reads.
#[derive(Clone, Serialize)]
pub struct Progress {
    /// idle making done cancelled error
    pub phase: String,
    /// `done` of `total` is a share of the work.
    pub done: u64,
    pub total: u64,
    pub error: Option<String>,
}

impl Progress {
    fn idle() -> Self {
        Progress { phase: "idle".into(), done: 0, total: 0, error: None }
    }
}

lazy_static! {
    static ref PROGRESS: Mutex<Progress> = Mutex::new(Progress::idle());
}
static CANCEL: AtomicBool = AtomicBool::new(false);

fn lock(slot: &Mutex<Progress>) -> std::sync::MutexGuard<'_, Progress> {
    // A poisoned lock must not stop the status route for good.
    slot.lock().unwrap_or_else(|e| e.into_inner())
}

fn progress() -> std::sync::MutexGuard<'static, Progress> {
    lock(&PROGRESS)
}

fn busy(phase: &str) -> bool {
    phase == "making"
}

/// Whether a download is under way.
pub fn in_flight() -> bool {
    busy(&progress().phase)
}

/// Serialised progress for the `/filters/status` route.
pub fn status_json() -> Vec<u8> {
    serde_json::to_vec(&*progress()).unwrap_or_default()
}

/// The signed list, from the cache while it is fresh.
/// Where made filters go: the folder next to the exe on Windows, the data
/// folder elsewhere; the lookup searches it.
pub fn dest_dir() -> Result<PathBuf, String> {
    flt::portable_filter_dir().ok_or_else(|| "The app's own folder is unknown.".to_string())
}

/// The nearest folder of `path` that exists, `path` itself included.
fn existing_ancestor(path: &Path) -> Option<&Path> {
    path.ancestors().find(|p| p.is_dir())
}

/// Whether files can be made in `dir` (or, while it does not exist yet, in
/// the folder it would be made in). Leaves nothing behind.
fn writable(dir: &Path) -> bool {
    let Some(at) = existing_ancestor(dir) else { return false };
    let probe = at.join(format!(".aura-write-probe-{}", std::process::id()));
    let ok = std::fs::OpenOptions::new().write(true).create_new(true).open(&probe).is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

pub fn not_writable(dir: &Path) -> String {
    format!(
        "Cannot write to {} — move the app to a folder you can write to (not Program Files), \
         or put the filter files there by hand.",
        dir.display()
    )
}

/// Takes the slot under the updater's lock, then this one's (the order the
/// updater's claim takes them in), so a making and an install never both
/// start.
fn claim() -> Result<(), String> {
    claim_in(&PROGRESS, &CANCEL)
}

fn claim_in(slot: &Mutex<Progress>, cancel: &AtomicBool) -> Result<(), String> {
    unless_installing("An update is being installed — start the radio after the restart.", || {
        let mut p = lock(slot);
        if busy(&p.phase) {
            return Err("A filter is already being made.".to_string());
        }
        *p = Progress { phase: "making".into(), total: 1000, ..Progress::idle() };
        cancel.store(false, Ordering::Relaxed);
        Ok(())
    })
}

/// Puts the phase to `error` if the worker ends without a word (a panic), so
/// a dead making does not hold back updates for good.
struct Finish(bool);

impl Drop for Finish {
    fn drop(&mut self) {
        if !self.0 {
            let mut p = progress();
            p.phase = "error".into();
            p.error = Some("The making stopped unexpectedly.".into());
        }
    }
}

/// Make the filters a stream plays: the pair of `taps` at ×`fs` for both
/// families and the stream's own linear filter from it (`odd`: its grid), in
/// the slot. The work is the closure, for a thread of its own;
/// progress at `/filters/status`.
pub fn start_make(taps: usize, fs: u32, odd: bool) -> Result<impl FnOnce() + Send + 'static, String> {
    use crate::audio::converter::dsp::{lab::stream_linear, make_pair};
    const FAMILIES: [u32; 2] = [44_100, 48_000];
    if !matches!(fs, 2 | 4 | 8 | 16 | 32) || !FAMILIES.iter().all(|f| make_pair::can_make(taps, f * fs)) {
        return Err("no filter of this length is made here".into());
    }
    claim()?;
    Ok(move || {
        let mut finish = Finish(false);
        let run = || -> Result<(), String> {
            let dest = dest_dir()?;
            if !writable(&dest) {
                return Err(not_writable(&dest));
            }
            // The pairs and the streams' own: three files a family.
            let need = 6 * 8 * taps as u64;
            if crate::audio::disk_space::free_bytes(&dest).is_some_and(|free| free < space_needed(need)) {
                return Err(format!("Not enough free space in {}: {:.1} GB is needed.", dest.display(), need as f64 / 1e9));
            }
            for (i, f) in FAMILIES.iter().enumerate() {
                let tell = |x: f64| progress().done = ((i as f64 + x) * 500.0) as u64;
                make_pair::make(taps, f * fs, &dest, &CANCEL, &|x| tell(x * 0.6))?;
                if CANCEL.load(Ordering::Relaxed) {
                    return Err("Cancelled".into());
                }
                // Not made: the stream makes it, or plays the pair's own.
                // It says nothing on its way: the bar moves on by the clock.
                let made = AtomicBool::new(false);
                std::thread::scope(|sc| {
                    sc.spawn(|| {
                        let t0 = std::time::Instant::now();
                        let usual = 2.0 + taps as f64 / 2.5e6;
                        while !made.load(Ordering::Relaxed) {
                            tell(0.6 + 0.39 * (1.0 - (-1.5 * t0.elapsed().as_secs_f64() / usual).exp()));
                            std::thread::sleep(Duration::from_millis(200));
                        }
                    });
                    if let Err(e) = stream_linear::obtain(taps, *f, f * fs, odd) {
                        crate::aelog!("[FILTER] the stream's own filter waits: {}", e);
                    }
                    made.store(true, Ordering::Relaxed);
                });
                tell(1.0);
            }
            Ok(())
        };
        let end = run();
        let mut p = progress();
        match end {
            Ok(()) => p.phase = "done".into(),
            Err(_) if CANCEL.load(Ordering::Relaxed) => p.phase = "cancelled".into(),
            Err(e) => {
                crate::aelog!("[FILTER] making failed: {}", e);
                p.phase = "error".into();
                p.error = Some(e);
            }
        }
        finish.0 = true;
    })
}

/// Stop the making after the step in hand.
pub fn cancel() {
    CANCEL.store(true, Ordering::Relaxed);
}

/// The free space `bytes` of filters ask for: the bytes and a margin, 2 % of
/// them but at least 256 MB, so the disk is not filled to the brim.
fn space_needed(bytes: u64) -> u64 {
    bytes + (bytes / 50).max(256 << 20)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_making_at_a_time() {
        // A slot of its own: the global one is read by the updater's tests.
        let slot = Mutex::new(Progress::idle());
        let cancel = AtomicBool::new(true);
        assert!(claim_in(&slot, &cancel).is_ok());
        assert!(busy(&lock(&slot).phase) && !cancel.load(Ordering::Relaxed));
        assert!(claim_in(&slot, &cancel).unwrap_err().contains("already being made"));
        lock(&slot).phase = "error".into();
        assert!(claim_in(&slot, &cancel).is_ok());
    }

    #[test]
    fn writability_is_probed_without_leaving_anything() {
        let t = tempfile::tempdir().unwrap();
        let deep = t.path().join("a").join("b");
        assert!(writable(&deep));
        assert!(!t.path().join("a").exists());
        assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 0);
    }
}
