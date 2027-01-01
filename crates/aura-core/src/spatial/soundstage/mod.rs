//! Soundstage (Anton 4.12): a track's instruments placed anew in a stereo
//! space — a mono record made stereo. The track is taken apart into its
//! sources by the instruments pack's networks (HTDemucs's six; the drums
//! into the kit's pieces by DrumSep when the GPU takes it), each source
//! becomes an object on a stage the page shows, and the player adds the
//! scene's difference from the record after the rack's filter
//! (`source::LiveDelta`), its objects moved while it plays.
//!
//! A mono record (one channel, or two the same: their difference 60 dB under
//! their sum) gives mono objects, placed from the middle. A stereo record
//! (stage 2) gives stereo objects: each stands where the record put it
//! (`features::origin`) with its own image, and is moved from there — a
//! scene left as it came is the record.
//!
//! What the page asks (`commands`): open a track (its separation starts),
//! its status (the progress, the objects and their measures), the scene's
//! parameters (live), and whether the track plays its scene. Whether a track
//! has a scene, and its parameters, the page keeps per track; the engine
//! holds them for the tracks it has open.

pub mod dsp;
pub mod features;
pub mod source;

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{json, Value};

pub use dsp::SceneParams;
use source::{ParamsCell, SceneSource};


/// The 44.1 kHz objects of a track: their sources (left; the right of a
/// stereo one), where a stereo one stands, and the mix they sum to.
pub struct Stems44 {
    pub ids: Vec<String>,
    pub src: Vec<Vec<f32>>,
    pub src_r: Vec<Option<Vec<f32>>>,
    pub origin: Vec<Option<f64>>,
    pub mix: Vec<f32>,
    pub mix_r: Option<Vec<f32>>,
    pub len: usize,
}

impl Stems44 {
    fn bytes(&self) -> usize {
        let n = self.src.len() + self.src_r.iter().flatten().count() + 1 + self.mix_r.is_some() as usize;
        n * self.len * 4
    }
}

/// Mono when the channels' difference is this far under their sum (dB).
pub const MONO_SIDE_DB: f64 = -60.0;

/// The drum kit's pieces, as objects (DrumSep's order), and the drums' rest.
pub const KIT: [&str; 6] = ["kick", "snare", "toms", "hh", "ride", "crash"];
pub const DRUMS_REST: &str = "drums_rest";

#[derive(Clone, Debug, PartialEq)]
enum Stage {
    Queued,
    Decoding,
    Separating,
    Kit,
    Analysing,
    Ready,
    Failed(String),
}

struct Track {
    stage: Stage,
    progress: f32,
    stop: Arc<AtomicBool>,
    stems: Option<Arc<Stems44>>,
    /// the objects' measures, the tempo, the channels
    info: Value,
    /// the objects' loudness over the track (`levels`)
    levels: Value,
    mono: bool,
    side_db: Option<f64>,
    gpu: bool,
    kit: bool,
    seconds: f64,
    enabled: bool,
    cell: Arc<ParamsCell>,
    used: u64,
}

#[derive(Default)]
struct Reg {
    tracks: HashMap<String, Track>,
    tick: u64,
}

fn reg() -> &'static Mutex<Reg> {
    static R: OnceLock<Mutex<Reg>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(Reg::default()))
}

/// Tracks whose stems are kept at once, and the most memory they take
/// besides the one opened last (a 4-minute stereo track's: ~1 GB).
const KEEP_TRACKS: usize = 2;
const KEEP_BYTES: usize = 900 << 20;

fn lock() -> std::sync::MutexGuard<'static, Reg> {
    reg().lock().unwrap_or_else(|e| e.into_inner())
}


// ── commands ──

/// Open `path`: its separation starts unless it is open already. Returns its status.
pub fn open(path: &str) -> Value {
    {
        let mut r = lock();
        r.tick += 1;
        let tick = r.tick;
        if let Some(t) = r.tracks.get_mut(path) {
            t.used = tick;
            let failed = matches!(t.stage, Stage::Failed(_));
            if !failed {
                drop(r);
                return status(path);
            }
        }
        let t = Track {
            stage: Stage::Queued,
            progress: 0.0,
            stop: Arc::new(AtomicBool::new(false)),
            stems: None,
            info: Value::Null,
            levels: Value::Null,
            mono: false,
            side_db: None,
            gpu: false,
            kit: false,
            seconds: 0.0,
            enabled: r.tracks.get(path).map(|t| t.enabled).unwrap_or(false),
            cell: r.tracks.get(path).map(|t| t.cell.clone()).unwrap_or_else(|| Arc::new(ParamsCell::new(SceneParams::default()))),
            used: tick,
        };
        let stop = t.stop.clone();
        r.tracks.insert(path.to_string(), t);
        evict(&mut r, path);
        let p = path.to_string();
        let _ = std::thread::Builder::new().name("aura-soundstage".into()).spawn(move || run_job(&p, &stop));
    }
    status(path)
}

/// Let go of the tracks used longest ago beyond `KEEP_TRACKS` (their stems;
/// their parameters and on/off stay).
fn evict(r: &mut Reg, keep: &str) {
    let mut with: Vec<(u64, String)> =
        r.tracks.iter().filter(|(p, t)| p.as_str() != keep && (t.stems.is_some() || t.stage != Stage::Ready)).map(|(p, t)| (t.used, p.clone())).collect();
    with.sort();
    let bytes = |r: &Reg, w: &[(u64, String)]| -> usize { w.iter().filter_map(|(_, p)| r.tracks.get(p)?.stems.as_ref().map(|s| s.bytes())).sum() };
    while !with.is_empty() && (with.len() + 1 > KEEP_TRACKS || bytes(r, &with) > KEEP_BYTES) {
        let (_, p) = with.remove(0);
        if let Some(t) = r.tracks.get_mut(&p) {
            t.stop.store(true, Ordering::Release);
            t.stems = None;
            t.levels = Value::Null;
            t.stage = Stage::Failed("let go (another track was opened)".into());
        }
    }
}

/// The track's state for the page.
pub fn status(path: &str) -> Value {
    let r = lock();
    let Some(t) = r.tracks.get(path) else {
        return json!({ "path": path, "stage": "closed" });
    };
    let (stage, error) = match &t.stage {
        Stage::Queued => ("queued", None),
        Stage::Decoding => ("decoding", None),
        Stage::Separating => ("separating", None),
        Stage::Kit => ("kit", None),
        Stage::Analysing => ("analysing", None),
        Stage::Ready => ("ready", None),
        Stage::Failed(e) => ("failed", Some(e.clone())),
    };
    json!({
        "path": path,
        "stage": stage,
        "progress": t.progress,
        "error": error,
        "mono": t.mono,
        "sideDb": t.side_db,
        "gpu": t.gpu,
        "kit": t.kit,
        "seconds": t.seconds,
        "enabled": t.enabled,
        "playing": t.enabled && t.stage == Stage::Ready,
        "info": t.info,
    })
}

/// The scene's parameters for `path` (heard after the player's buffer).
pub fn set_params(path: &str, p: SceneParams) {
    touch();
    let cell = {
        let mut r = lock();
        match r.tracks.get(path) {
            Some(t) => t.cell.clone(),
            None => {
                // not open: kept for when it is
                let cell = Arc::new(ParamsCell::new(p.clone()));
                r.tracks.insert(path.to_string(), closed_track(cell.clone()));
                cell
            }
        }
    };
    cell.set(p);
}

fn closed_track(cell: Arc<ParamsCell>) -> Track {
    Track {
        stage: Stage::Failed("not opened".into()),
        progress: 0.0,
        stop: Arc::new(AtomicBool::new(true)),
        stems: None,
        info: Value::Null,
        levels: Value::Null,
        mono: false,
        side_db: None,
        gpu: false,
        kit: false,
        seconds: 0.0,
        enabled: false,
        cell,
        used: 0,
    }
}

/// Whether `path` plays its scene. True when what plays changed. The
/// chain's own scene stage (`live`) follows at once; only a converted file
/// played from disk needs its chain built again.
pub fn set_enabled(path: &str, on: bool) -> bool {
    touch();
    let mut r = lock();
    let t = match r.tracks.get_mut(path) {
        Some(t) => t,
        None => {
            let cell = Arc::new(ParamsCell::new(SceneParams::default()));
            r.tracks.insert(path.to_string(), closed_track(cell));
            r.tracks.get_mut(path).unwrap()
        }
    };
    if t.enabled == on {
        return false;
    }
    t.enabled = on;
    t.stage == Stage::Ready
}

/// A converted file played from disk carries no scene stage: its chain is
/// built again (the scene's switch changed which file plays).
pub fn replay() {
    if cfg!(test) {
        return;
    }
    let p = crate::player::controller::get();
    if p.plays_disk() {
        p.apply();
    }
}

// ── the player's side ──

/// What a track's chain adds now (`source::LiveDelta`): its stems and
/// parameters while its scene is on and it is taken apart, else none.
pub fn live(path: &str) -> Option<(Arc<Stems44>, Arc<ParamsCell>)> {
    let r = lock();
    let t = r.tracks.get(path)?;
    if !(t.enabled && t.stage == Stage::Ready) {
        return None;
    }
    Some((t.stems.clone()?, t.cell.clone()))
}

/// `live` for the chain of `path`, asked on every read.
pub fn feed(path: String) -> source::Feed {
    Box::new(move || live(&path))
}

/// Whether the last change of `path`'s scene is still on its way: made into
/// what the player has rendered, not heard yet (the device's buffer ahead),
/// or not made yet at all. Only while the track plays: paused, stopped or
/// another track heard, nothing is on its way.
pub fn pending(path: &str) -> bool {
    let Some((_, cell)) = live(path) else { return false };
    let Some((_, heard, at_s, state)) = crate::player::controller::get().heard() else { return false };
    if heard != path || state != 0 {
        return false;
    }
    let (made, from_s) = cell.made();
    // the track's own second in what it decodes to (a CUE sheet's margins)
    let at_s = at_s + crate::audio::cuesheet::lead_s(Path::new(path));
    made < cell.gen() || at_s < from_s
}

/// Whether `path` plays its scene now (the player's STAGE badge).
pub fn playing(path: &str) -> bool {
    live(path).is_some()
}

/// The page's last change, in ms from the first one.
static EDITED: AtomicU64 = AtomicU64::new(u64::MAX);

fn clock() -> u64 {
    static T0: OnceLock<std::time::Instant> = OnceLock::new();
    T0.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

fn touch() {
    EDITED.store(clock(), Ordering::Relaxed);
}

/// A scene is being edited (a change in the last `EDIT_S`): the render keeps
/// a short look-ahead, so what is moved is heard soon after (render.rs).
pub fn editing() -> bool {
    const EDIT_S: u64 = 30;
    let at = EDITED.load(Ordering::Relaxed);
    at != u64::MAX && clock().saturating_sub(at) < EDIT_S * 1000
}

fn fnv(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

// ── the job ──

fn set(path: &str, f: impl FnOnce(&mut Track)) {
    if let Some(t) = lock().tracks.get_mut(path) {
        f(t);
    }
}

fn run_job(path: &str, stop: &Arc<AtomicBool>) {
    let t0 = std::time::Instant::now();
    let res = job(path, stop);
    match res {
        Ok(()) => {
            let plays_now = {
                let mut r = lock();
                match r.tracks.get_mut(path) {
                    Some(t) => {
                        t.seconds = t0.elapsed().as_secs_f64();
                        t.enabled
                    }
                    None => false,
                }
            };
            crate::aelog!("[STAGE] {} taken apart in {:.1} s{}", path, t0.elapsed().as_secs_f64(), if plays_now { ": its scene plays" } else { "" });
        }
        Err(e) => {
            crate::aelog!("[STAGE] {} not taken apart: {}", path, e);
            set(path, |t| t.stage = Stage::Failed(e));
        }
    }
}

fn job(path: &str, stop: &Arc<AtomicBool>) -> Result<(), String> {
    let halt = || stop.load(Ordering::Acquire);
    let (stems, info, has_kit, levels) = take_apart(path, path, &halt)?;
    set(path, |t| {
        t.info = info;
        t.levels = levels;
        t.kit = has_kit;
        t.stems = Some(stems);
        t.stage = Stage::Ready;
        t.progress = 1.0;
    });
    Ok(())
}

/// `path` taken apart into its objects, measured: the stems, the page's
/// measures, whether the kit came. Its progress goes to the track `key`
/// (none when no track has that key: the converter's).
fn take_apart(path: &str, key: &str, halt: &dyn Fn() -> bool) -> Result<(Arc<Stems44>, Value, bool, Value), String> {
    set(key, |t| t.stage = Stage::Decoding);
    let (l, r) = super::decode::decode_44k(Path::new(path), halt)?;
    let n = l.len().min(r.len());
    if n < 44_100 {
        return Err("the track is shorter than a second".into());
    }
    // mono: one channel, or two the same
    let (mut em, mut es) = (0f64, 0f64);
    for i in 0..n {
        let (a, b) = (l[i] as f64, r[i] as f64);
        em += (0.5 * (a + b)).powi(2);
        es += (0.5 * (a - b)).powi(2);
    }
    let side_db = if es == 0.0 { None } else { Some(10.0 * (es / em.max(1e-30)).log10()) };
    let mono = side_db.is_none_or(|d| d <= MONO_SIDE_DB);
    set(key, |t| {
        t.mono = mono;
        t.side_db = side_db.map(|d| (d * 10.0).round() / 10.0);
    });
    if !super::pack::SUPPORTED {
        return Err("Soundstage runs on Windows, Linux (x86_64) and macOS (Apple Silicon); this system has no build of its neural networks".into());
    }
    let pack = super::pack::active().ok_or_else(|| "the instruments pack is not installed (Library → Visualizer → instruments)".to_string())?;
    if halt() {
        return Err("stopped".into());
    }
    set(key, |t| {
        t.stage = Stage::Separating;
        t.progress = 0.0;
    });
    let mut core = super::core::Core::open(&pack.dir)?;
    let gpu = core.gpu;
    set(key, |t| t.gpu = gpu);
    let mut prog = |p: f32| set(key, |t| t.progress = p);
    let parts = super::job::separate_all(&mut core, &l[..n], &r[..n], &mut prog, &halt)?;
    drop(core);
    // [source·2 + channel]; sources drums, bass, other, vocals, guitar, piano
    let names = super::core::NAMES;
    let pair = |k: usize| -> (&[f32], &[f32]) { (&parts[k * 2], &parts[k * 2 + 1]) };

    // the kit: DrumSep on the drums, on the GPU only; each piece in stereo
    let mut kit: Option<Vec<(Vec<f32>, Vec<f32>)>> = None;
    if gpu && !halt() {
        set(key, |t| {
            t.stage = Stage::Kit;
            t.progress = 0.0;
        });
        let file = super::job::kit_file(&pack.dir);
        if file.is_file() {
            match super::kit::Kit::open(&pack.dir, &file, false) {
                Ok(mut k) => {
                    let mut run = super::kit::KitRun::new(n, super::kit::OVERLAP);
                    run.tap = Some(vec![Vec::new(); KIT.len() * 2]);
                    let chunks = run.chunks().max(1);
                    let mut done = 0usize;
                    let (dl, dr) = pair(0);
                    let mut net = |a: &[f32], b: &[f32]| {
                        if halt() {
                            return Err("stopped".to_string());
                        }
                        done += 1;
                        set(key, |t| t.progress = done as f32 / chunks as f32);
                        k.chunk(a, b)
                    };
                    let ok = run.push(&mut net, dl, dr).and_then(|_| run.run_out(&mut net));
                    match ok {
                        Ok(()) => {
                            let mut taps = run.tap.take().unwrap_or_default();
                            for v in taps.iter_mut() {
                                v.resize(n, 0.0);
                            }
                            let mut it = taps.into_iter();
                            let mut pieces = Vec::new();
                            while let (Some(a), Some(b)) = (it.next(), it.next()) {
                                pieces.push((a, b));
                            }
                            kit = Some(pieces);
                        }
                        Err(e) => crate::aelog!("[STAGE] the kit did not come: {e}"),
                    }
                }
                Err(e) => crate::aelog!("[STAGE] no drum network: {e}"),
            }
        }
    }
    if halt() {
        return Err("stopped".into());
    }
    set(key, |t| {
        t.stage = Stage::Analysing;
        t.progress = 0.0;
    });

    let (l, r) = (&l[..n], &r[..n]);
    let mix: Vec<f32> = (0..n).map(|i| 0.5 * (l[i] + r[i])).collect();
    let mix_rms = (l.iter().chain(r).map(|v| (*v as f64).powi(2)).sum::<f64>() / (2 * n) as f64).sqrt() + 1e-12;
    let label = |id: &str| -> &'static str {
        match id {
            "vocals" => "Vocals",
            "drums" => "Drums",
            "bass" => "Bass",
            "guitar" => "Guitar",
            "piano" => "Piano",
            "other" => "Other",
            "kick" => "Kick",
            "snare" => "Snare",
            "toms" => "Toms",
            "hh" => "Hi-hat",
            "ride" => "Ride",
            "crash" => "Crash",
            DRUMS_REST => "Kit rest",
            "rest" => "Residual",
            _ => "Object",
        }
    };
    let mut st = Stems44 { ids: Vec::new(), src: Vec::new(), src_r: Vec::new(), origin: Vec::new(), mix: Vec::new(), mix_r: None, len: n };
    let mut objs: Vec<Value> = Vec::new();
    let mut lv: Vec<(String, Vec<u8>)> = Vec::new();
    // an object: measured; kept mono from a mono record, in stereo from a stereo one
    let mut push = |id: &str, group: Option<&str>, sl: Vec<f32>, sr: Vec<f32>, objs: &mut Vec<Value>| {
        let mut f = features::analyse(&sl, &sr, mix_rms);
        f["id"] = json!(id);
        f["label"] = json!(label(id));
        f["group"] = json!(group);
        f["stereo"] = json!(!mono);
        objs.push(f);
        lv.push((id.to_string(), envelope(&sl, &sr)));
        st.ids.push(id.to_string());
        if mono {
            st.src.push(sl.iter().zip(&sr).map(|(a, b)| 0.5 * (a + b)).collect());
            st.src_r.push(None);
            st.origin.push(None);
        } else {
            st.origin.push(Some(features::origin(&sl, &sr)));
            st.src.push(sl);
            st.src_r.push(Some(sr));
        }
    };
    let sub = |a: &mut Vec<f32>, b: &[f32]| {
        for (x, y) in a.iter_mut().zip(b) {
            *x -= *y;
        }
    };
    let order = [3usize, 0, 1, 4, 5, 2]; // vocals, drums, bass, guitar, piano, other
    for &k in &order {
        let (sl, sr) = pair(k);
        if k == 0 {
            if let Some(pieces) = kit.take() {
                let (mut rl, mut rr) = (sl.to_vec(), sr.to_vec());
                for (i, (pl, pr)) in pieces.into_iter().enumerate() {
                    sub(&mut rl, &pl);
                    sub(&mut rr, &pr);
                    push(KIT[i], Some("drums"), pl, pr, &mut objs);
                }
                push(DRUMS_REST, Some("drums"), rl, rr, &mut objs);
                // the group's own measures, for its place
                let mut f = features::analyse(sl, sr, mix_rms);
                f["id"] = json!("drums");
                f["label"] = json!("Drums");
                f["group"] = json!(null);
                f["isGroup"] = json!(true);
                f["stereo"] = json!(!mono);
                objs.push(f);
                continue;
            }
        }
        push(names[k], None, sl.to_vec(), sr.to_vec(), &mut objs);
    }
    // what the network gave to no source
    let (mut rl, mut rr) = (l.to_vec(), r.to_vec());
    for k in 0..6 {
        let (a, b) = pair(k);
        sub(&mut rl, a);
        sub(&mut rr, b);
    }
    push("rest", None, rl, rr, &mut objs);
    drop(push);
    let has_kit = objs.iter().any(|o| o["group"] == json!("drums"));
    let drums_mono: Vec<f32> = pair(0).0.iter().zip(pair(0).1).map(|(a, b)| 0.5 * (a + b)).collect();
    let bpm = features::tempo(&drums_mono);
    drop(parts);
    if mono {
        st.mix = mix;
    } else {
        st.mix = l.to_vec();
        st.mix_r = Some(r.to_vec());
    }
    let info = json!({ "objects": objs, "bpm": bpm, "duration": n as f64 / 44_100.0, "stereo": !mono });
    let levels = json!({
        "fps": LEVEL_FPS,
        "ids": lv.iter().map(|(i, _)| i.clone()).collect::<Vec<_>>(),
        "data": lv.iter().map(|(_, v)| v.clone()).collect::<Vec<_>>(),
    });
    Ok((Arc::new(st), info, has_kit, levels))
}

/// The objects' loudness, this many values a second (the page's stage
/// moves with them).
pub const LEVEL_FPS: usize = 25;

/// A source's loudness per 1/`LEVEL_FPS` s: its RMS in dB over −60 dBFS (0 … 60).
fn envelope(l: &[f32], r: &[f32]) -> Vec<u8> {
    let hop = 44_100 / LEVEL_FPS;
    l.chunks(hop)
        .zip(r.chunks(hop))
        .map(|(a, b)| {
            let e = a.iter().chain(b).map(|v| (*v as f64).powi(2)).sum::<f64>() / (2 * a.len()).max(1) as f64;
            (10.0 * e.max(1e-12).log10() + 60.0).clamp(0.0, 60.0).round() as u8
        })
        .collect()
}

/// The objects' loudness over the track, for the page's stage (Null until taken apart).
pub fn levels(path: &str) -> Value {
    lock().tracks.get(path).map(|t| t.levels.clone()).unwrap_or(Value::Null)
}

// ── the converter's side ──

/// A file's scene as the converter takes it: its parameters, and the
/// signature its row will look for (the page's settings with the scene in
/// them), stamped into the render in the batch's place.
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(default)]
pub struct Bake {
    pub params: SceneParams,
    pub sig: String,
}

/// The scene `p` baked into a decoded track (`l`, `r` at `rate`, as the
/// player reads it): the stems of the track open here when there are, else
/// it is taken apart now. Returns the file's tag (`AURA_STAGE`).
pub fn bake(path: &str, l: &mut Vec<f64>, r: &mut Vec<f64>, rate: u32, p: &SceneParams, cancel: &dyn Fn() -> bool) -> Result<String, String> {
    let open = {
        let r = lock();
        r.tracks.get(path).filter(|t| t.stage == Stage::Ready).and_then(|t| t.stems.clone())
    };
    let stems = match open {
        Some(s) => s,
        None => take_apart(path, "\u{0}bake", cancel)?.0,
    };
    if cancel() {
        return Err("Cancelled".into());
    }
    let mut p = p.clone();
    p.global.bypass = false;
    p.global.mono_check = false;
    let dry = Arc::new(crate::player::convolver::SourceBuf { l: std::mem::take(l), r: std::mem::take(r), rate });
    let scene = SceneSource::new(dry.clone(), stems, Arc::new(ParamsCell::new(p.clone())));
    let n = scene.total();
    let mut out = [vec![0f64; n], vec![0f64; n]];
    for (ch, o) in out.iter_mut().enumerate() {
        scene.read(ch, 0, o);
    }
    drop(scene);
    drop(dry);
    let [a, b] = out;
    *l = a;
    *r = b;
    Ok(bake_tag(&p))
}

/// What a baked scene is called in its file: its parameters' hash, and how many objects moved.
pub fn bake_tag(p: &SceneParams) -> String {
    let text = serde_json::to_string(p).unwrap_or_default();
    format!("v1 objects={} h={:016x}", p.objects.len(), fnv(&text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_come_from_the_pages_words() {
        let p: SceneParams = serde_json::from_str(
            r#"{"objects":[{"id":"vocals","pan":-0.3,"depth":0.2,"width":0.1,"reverb":0.1,"delay":0.05,"level":-1.5,"lowcut":90,"itd":1,"mute":false,"solo":false}],
                "global":{"roomDecay":2.1,"roomPredelay":20,"roomLevel":0.9,"delayMs":340,"delayFb":0.2,"delayLevel":0.8,"master":0,"depthAmount":1,"bypass":false,"monoCheck":true}}"#,
        )
        .unwrap();
        assert_eq!(p.objects[0].id, "vocals");
        assert_eq!(p.objects[0].lowcut, 90.0);
        assert!(p.global.mono_check);
        assert_eq!(p.global.room_damp, 0.5, "a word left out keeps its default");
    }

    #[test]
    fn a_track_without_a_scene_adds_nothing() {
        assert!(live("/nowhere/x.flac").is_none());
        assert!(!set_enabled("/nowhere/y.flac", false));
        assert!(!set_enabled("/nowhere/y.flac", true), "not separated: nothing to play yet");
        assert!(live("/nowhere/y.flac").is_none() && !playing("/nowhere/y.flac"));
        assert!(editing(), "a switch counts as an edit");
    }

    /// A real track taken apart with the installed pack, on any system:
    /// AURA_SPATIAL_DIR=<a root with pack-2> AURA_STAGE_FILE=<track>
    /// cargo test --profile fast soundstage::tests::a_track_is -- --ignored --nocapture
    #[test]
    #[ignore]
    fn a_track_is_taken_apart_with_the_pack() {
        let Some(file) = std::env::var_os("AURA_STAGE_FILE") else { return };
        let file = file.to_string_lossy().to_string();
        let t0 = std::time::Instant::now();
        let (st, info, kit, _) = take_apart(&file, "test", &|| false).expect("taken apart");
        eprintln!("{:.1} s for {:.1} s of sound, {} objects, kit {kit}, stereo {}", t0.elapsed().as_secs_f64(), st.len as f64 / 44_100.0, st.ids.len(), info["stereo"]);
        assert!(st.ids.len() >= 7, "{:?}", st.ids);
        let energy = |v: &[f32]| v.iter().map(|x| (*x as f64).powi(2)).sum::<f64>();
        for (id, x) in st.ids.iter().zip(&st.src) {
            assert!(x.iter().all(|v| v.is_finite()), "{id}");
            eprintln!("  {id:12} {:8.1} dB", 10.0 * (energy(x) / st.len as f64).max(1e-20).log10());
        }
        // every object together is the record (the residual holds the rest)
        let sum: Vec<f64> = (0..st.len).map(|i| st.src.iter().map(|x| x.get(i).copied().unwrap_or(0.0) as f64).sum()).collect();
        let err = sum.iter().zip(&st.mix).fold(0f64, |m, (a, b)| m.max((a - *b as f64).abs()));
        assert!(err < 1e-4, "{err}");
        // the voice and the band are not all in one object
        let loud = st.src.iter().filter(|x| energy(x) > 1e-3 * energy(&st.mix)).count();
        assert!(loud >= 2, "{loud}");
    }
}
