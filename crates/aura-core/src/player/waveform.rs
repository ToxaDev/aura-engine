//! A track's amplitude for the foot's seek bar (the Library look and the
//! streamer's wide look): the file read once from start to end, below normal
//! priority, into `BINS` slices of its length, each slice's peak and RMS.
//!
//! Kept twice: the last few in memory, and every one on disk as a small file
//! in `player-cache\waveform` keyed by the file as it is (path, size,
//! modification time) and `VERSION` — the next play of the track draws at
//! once. A new ask for another file stops the one being read (the listener
//! moved on); an ask for the file already being read waits for it.
//!
//! A DSD file is decimated here as it is read (`DsdDecimator`), one channel a
//! thread, never whole in memory; any other file goes through the engine's
//! own decode in pieces (`decode::decode_in_pieces`), and only the files that
//! cannot be decoded so (HE-AAC, a chained Ogg) are decoded whole.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};

use serde::Serialize;

/// Slices of a track: the bar is at most ~1000 px wide in a big window, and
/// the page takes the loudest slice of those under each of its bars.
pub const BINS: usize = 1000;
/// Bump on any change to what a slice holds: the files made before miss.
pub const VERSION: u32 = 1;
const MAGIC: &[u8; 8] = b"AURA-WF1";
/// Tracks kept in memory.
const KEEP: usize = 24;
/// Files kept on disk: past it the oldest fifth goes (a file is ~2 KB).
const MAX_FILES: usize = 20_000;
/// The level a slice's byte starts from: 0 is this or quieter, 255 is 0 dBFS
/// or louder (a DSD file's peaks may pass full scale).
const FLOOR_DB: f64 = -60.0;

/// What the page draws: per slice, the peak of either channel and the RMS of
/// both, as `level` bytes (0 = −60 dBFS or quieter, 255 = 0 dBFS), and the
/// length the slices cover.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Waveform {
    pub peak: Vec<u8>,
    pub rms: Vec<u8>,
    pub duration_s: f64,
}

/// A linear level as the byte a slice holds.
fn level(x: f64) -> u8 {
    if x <= 0.0 {
        return 0;
    }
    let db = 20.0 * x.log10();
    (((db - FLOOR_DB) / -FLOOR_DB) * 255.0).round().clamp(0.0, 255.0) as u8
}

/// The slices, filled as the samples come.
struct Acc {
    frames: u64,
    i: u64,
    peak: Vec<f64>,
    sq: Vec<f64>,
    n: Vec<u32>,
}

impl Acc {
    fn new(frames: u64) -> Acc {
        Acc { frames: frames.max(1), i: 0, peak: vec![0.0; BINS], sq: vec![0.0; BINS], n: vec![0; BINS] }
    }

    fn push(&mut self, l: &[f64], r: &[f64]) {
        for (a, b) in l.iter().zip(r) {
            if self.i >= self.frames {
                return;
            }
            let k = ((self.i as u128 * BINS as u128) / self.frames as u128) as usize;
            let p = a.abs().max(b.abs());
            if p > self.peak[k] {
                self.peak[k] = p;
            }
            self.sq[k] += 0.5 * (a * a + b * b);
            self.n[k] += 1;
            self.i += 1;
        }
    }

    /// The slices, and how many frames of how many the header counts were read.
    fn done(self, rate: u32) -> Got {
        let (read, total) = (self.i, self.frames);
        Got { wave: self.finish(rate), read, total, rate: rate.max(1) }
    }

    fn finish(self, rate: u32) -> Waveform {
        let rms = self.sq.iter().zip(&self.n).map(|(s, &n)| if n > 0 { level((s / n as f64).sqrt()) } else { 0 }).collect();
        Waveform {
            peak: self.peak.iter().map(|&p| level(p)).collect(),
            rms,
            duration_s: self.i as f64 / rate.max(1) as f64,
        }
    }
}

/// A reading: the slices, the frames read and those the header counts.
struct Got {
    wave: Waveform,
    read: u64,
    total: u64,
    rate: u32,
}

/// A file still downloading (Discovery's Download and play): the slices over
/// the whole track — those not in yet empty — its whole length, the share of
/// it on the disk, and whether the file is whole (then read as any file is,
/// and kept).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Growing {
    #[serde(flatten)]
    pub wave: Waveform,
    pub share: f64,
    pub whole: bool,
}

/// The growing file asked for last: a reading of it before stops.
static GROW_WANT: AtomicU64 = AtomicU64::new(0);
static GROW_ASKS: AtomicU64 = AtomicU64::new(0);

/// The amplitude of what is on the disk of `path`, `size` bytes when whole.
/// Read each time (a part is never kept); once all `size` bytes are in, the
/// file's own (`get`, kept as any). Err when nothing can be drawn yet (the
/// header not in), for a format read only whole, or when asked again
/// meanwhile.
pub fn growing(path: &Path, size: u64) -> Result<Growing, String> {
    let len = std::fs::metadata(path).map_err(|e| format!("Cannot open {}: {e}", path.display()))?.len();
    if size == 0 || len >= size {
        let wave = get(&path.to_string_lossy())?;
        return Ok(Growing { wave, share: 1.0, whole: true });
    }
    let me = GROW_ASKS.fetch_add(1, Ordering::Relaxed) + 1;
    GROW_WANT.store(me, Ordering::Relaxed);
    let got = read_any(path, &|| GROW_WANT.load(Ordering::Relaxed) != me, true)?;
    Ok(part_of(got, len as f64 / size as f64))
}

/// What a part read says of the whole track; `bytes`: the file's share on
/// the disk.
fn part_of(g: Got, bytes: f64) -> Growing {
    let bytes = bytes.clamp(0.0, 1.0);
    let mut wave = g.wave;
    let mut total = g.total.max(1);
    // A header that counts only what is in (an MP3 without its frame count:
    // its length guessed from the file as it is now): all its frames read
    // from a part of the bytes. The whole by the bytes, the slices pressed
    // to the share.
    if bytes > 0.0 && bytes < 0.9 && g.read as f64 >= 0.97 * total as f64 {
        let t = ((g.read as f64 / bytes).round() as u64).max(total);
        wave = squeeze(&wave, total as f64 / t as f64);
        total = t;
    }
    wave.duration_s = total as f64 / g.rate as f64;
    Growing { wave, share: (g.read as f64 / total as f64).clamp(0.0, 1.0), whole: false }
}

/// The slices of a stretch that is `f` (< 1) of the whole: the first `f` of
/// the slices, each the loudest of those it takes in; the rest empty.
fn squeeze(w: &Waveform, f: f64) -> Waveform {
    let n = w.peak.len().min(w.rms.len());
    let (mut peak, mut rms) = (vec![0u8; n], vec![0u8; n]);
    for k in 0..n {
        let j = ((k as f64 * f) as usize).min(n.saturating_sub(1));
        peak[j] = peak[j].max(w.peak[k]);
        rms[j] = rms[j].max(w.rms[k]);
    }
    Waveform { peak, rms, duration_s: w.duration_s }
}

/// The key of the file asked for last: a reading for another stops.
static WANT: AtomicU64 = AtomicU64::new(0);

fn hash(key: &str) -> u64 {
    let mut h = DefaultHasher::new();
    key.hash(&mut h);
    h.finish() | 1
}

const STALE: &str = "another track was asked for";

/// What is held and what is being read now.
#[derive(Default)]
struct Held {
    kept: Vec<(String, Waveform)>,
    reading: Vec<String>,
}

fn held() -> &'static (Mutex<Held>, Condvar) {
    static H: OnceLock<(Mutex<Held>, Condvar)> = OnceLock::new();
    H.get_or_init(Default::default)
}

/// The amplitude of `path`: from memory, from disk, or read now (seconds for
/// a long DSD file). Err for a file that cannot be read, a stream, or when
/// another file was asked for meanwhile.
pub fn get(path: &str) -> Result<Waveform, String> {
    let id = super::chain::source_id(Path::new(path));
    if id.is_empty() {
        return Err(format!("Cannot open {path}"));
    }
    let key = format!("{id}|v{VERSION}");
    let me = hash(&key);
    WANT.store(me, Ordering::Relaxed);
    let (lock, cv) = held();
    {
        let mut h = lock.lock().unwrap();
        loop {
            if let Some(i) = h.kept.iter().position(|(k, _)| *k == key) {
                let e = h.kept.remove(i);
                let w = e.1.clone();
                h.kept.push(e);
                return Ok(w);
            }
            if !h.reading.contains(&key) {
                break;
            }
            h = cv.wait(h).unwrap();
            if WANT.load(Ordering::Relaxed) != me {
                return Err(STALE.into());
            }
        }
        h.reading.push(key.clone());
    }
    let got = load(&key).map(Ok).unwrap_or_else(|| {
        let t = std::time::Instant::now();
        let r = read(Path::new(path), &|| WANT.load(Ordering::Relaxed) != me);
        if let Ok(w) = &r {
            crate::aelog!("[WAVE] {} s of {} read in {:.2} s", w.duration_s.round(), path, t.elapsed().as_secs_f64());
            save(&key, w);
        }
        r
    });
    let mut h = lock.lock().unwrap();
    h.reading.retain(|k| *k != key);
    if let Ok(w) = &got {
        h.kept.push((key, w.clone()));
        if h.kept.len() > KEEP {
            h.kept.remove(0);
        }
    }
    cv.notify_all();
    got
}

/// Reads the whole file below normal priority; `stale` stops it.
fn read(path: &Path, stale: &(dyn Fn() -> bool + Sync)) -> Result<Waveform, String> {
    read_any(path, stale, false).map(|g| g.wave)
}

/// Reads what is on the disk below normal priority; `part`: a file still
/// growing (only a header that tells the length counts, nothing decoded
/// whole).
fn read_any(path: &Path, stale: &(dyn Fn() -> bool + Sync), part: bool) -> Result<Got, String> {
    let was = crate::audio::os_thread::priority();
    crate::audio::os_thread::set_priority(BELOW_NORMAL);
    let r = crate::audio::logging::quietly(|| {
        if crate::audio::dsd::dsf::sniff(path).is_some() {
            read_dsd(path, stale)
        } else {
            read_pcm(path, stale, part)
        }
    });
    crate::audio::os_thread::set_priority(was);
    r
}

/// How long `path` sounds when read to its end, and how long its header says
/// it is, in seconds (below normal priority). A file cut short (a download
/// whose sender shares a broken copy: its header tells the whole track, its
/// sound stops early) reads less than its header. A format whose length is
/// only known by reading it says the same twice.
pub fn sound_length(path: &Path) -> Result<(f64, f64), String> {
    let g = read_any(path, &|| false, false)?;
    let rate = g.rate.max(1) as f64;
    Ok((g.read as f64 / rate, g.total as f64 / rate))
}

/// Whether a file that sounds `read_s` of the `header_s` its header tells
/// was cut short: more than 5 s and 3 % of the track missing (a count off by
/// a few frames, or a last frame left out, is the whole track still).
pub fn cut_short(read_s: f64, header_s: f64) -> bool {
    header_s > 0.0 && read_s < header_s && header_s - read_s > 5.0 && read_s < 0.97 * header_s
}

/// THREAD_PRIORITY_BELOW_NORMAL.
const BELOW_NORMAL: i32 = -1;

fn read_pcm(path: &Path, stale: &dyn Fn() -> bool, part: bool) -> Result<Got, String> {
    use crate::audio::converter::decode;
    if let Some((frames, rate, _)) = decode::probe_input_frames(path) {
        let plain = std::cell::Cell::new(true);
        let mut acc = Acc::new(frames);
        let mut gone = false;
        let r = decode::decode_in_pieces(path, frames as usize, &mut |ok| plain.set(ok), &mut |l, r| {
            if !plain.get() {
                return false;
            }
            if stale() {
                gone = true;
                return false;
            }
            acc.push(l, r);
            true
        });
        if gone {
            return Err(STALE.into());
        }
        if plain.get() && acc.i > 0 {
            // A count off by a few frames from the header's still draws the
            // same track.
            // (A growing file ends short each time: not said.)
            if let Err(e) = r {
                if !part {
                    crate::aelog!("[WAVE] {}: {e}; drawn from what was read", path.display());
                }
            }
            return Ok(acc.done(rate));
        }
        if plain.get() {
            r?;
        }
    }
    if stale() {
        return Err(STALE.into());
    }
    if part {
        return Err("Nothing to draw yet".into());
    }
    // Not decodable in pieces: whole.
    let f = decode::decode_file(path)?;
    let mut acc = Acc::new(f.samples_l.len() as u64);
    acc.push(&f.samples_l, &f.samples_r);
    Ok(acc.done(f.sample_rate))
}

fn read_dsd(path: &Path, stale: &(dyn Fn() -> bool + Sync)) -> Result<Got, String> {
    use crate::audio::dsd::decimate::DsdDecimator;
    let mut reader = crate::audio::dsd::dsf::open(path)?;
    let info = reader.info().clone();
    let ch = info.channels.clamp(1, 2);
    let mut decs: Vec<DsdDecimator> = (0..ch).map(|_| DsdDecimator::new(info.rate)).collect();
    let rate = decs[0].out_rate();
    let mut acc = Acc::new(decs[0].output_len(info.samples) as u64);
    const CHUNK: usize = 1 << 18;
    let mut bufs = vec![vec![0u8; CHUNK]; ch];
    let mut outs: Vec<Vec<f64>> = vec![Vec::new(); ch];
    let mut end = false;
    while !end {
        if stale() {
            return Err(STALE.into());
        }
        let n = {
            let mut views: Vec<&mut [u8]> = bufs.iter_mut().map(|v| &mut v[..]).collect();
            reader.read(&mut views)?
        };
        end = n == 0;
        std::thread::scope(|s| {
            for ((d, o), b) in decs.iter_mut().zip(outs.iter_mut()).zip(&bufs) {
                s.spawn(move || {
                    crate::audio::os_thread::set_priority(BELOW_NORMAL);
                    o.clear();
                    if end {
                        d.flush(o);
                    } else {
                        d.process(&b[..n], o);
                    }
                });
            }
        });
        let (l, r) = (&outs[0], &outs[ch - 1]);
        let m = l.len().min(r.len());
        acc.push(&l[..m], &r[..m]);
    }
    Ok(acc.done(rate))
}

// ── the files on disk ────────────────────────────────────────────────────

fn dir() -> Option<PathBuf> {
    #[cfg(test)]
    {
        TEST_DIR.with(|d| d.borrow().clone())
    }
    #[cfg(not(test))]
    {
        Some(
            crate::app_dir::root()
                .map(|d| d.join("player-cache"))
                .unwrap_or_else(|| std::env::temp_dir().join("AuraEngine").join("player-cache"))
                .join("waveform"),
        )
    }
}

#[cfg(test)]
thread_local! {
    static TEST_DIR: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

fn file_of(key: &str) -> Option<PathBuf> {
    dir().map(|d| d.join(format!("{:016x}.wave", hash(key))))
}

fn encode(key: &str, w: &Waveform) -> Vec<u8> {
    let mut b = Vec::with_capacity(32 + key.len() + 2 * BINS);
    b.extend_from_slice(MAGIC);
    b.extend_from_slice(&(key.len() as u32).to_le_bytes());
    b.extend_from_slice(key.as_bytes());
    b.extend_from_slice(&w.duration_s.to_le_bytes());
    b.extend_from_slice(&(w.peak.len() as u32).to_le_bytes());
    b.extend_from_slice(&w.peak);
    b.extend_from_slice(&w.rms);
    b
}

fn parse(key: &str, b: &[u8]) -> Option<Waveform> {
    let mut at = 0usize;
    let mut take = |n: usize| -> Option<&[u8]> {
        let s = b.get(at..at + n)?;
        at += n;
        Some(s)
    };
    if take(8)? != MAGIC {
        return None;
    }
    let kl = u32::from_le_bytes(take(4)?.try_into().ok()?) as usize;
    if take(kl)? != key.as_bytes() {
        return None;
    }
    let duration_s = f64::from_le_bytes(take(8)?.try_into().ok()?);
    let n = u32::from_le_bytes(take(4)?.try_into().ok()?) as usize;
    if n != BINS || !duration_s.is_finite() {
        return None;
    }
    let peak = take(n)?.to_vec();
    let rms = take(n)?.to_vec();
    Some(Waveform { peak, rms, duration_s })
}

fn load(key: &str) -> Option<Waveform> {
    parse(key, &std::fs::read(file_of(key)?).ok()?)
}

/// Best effort: a cache that cannot be written only reads the track again.
fn save(key: &str, w: &Waveform) {
    let (Some(d), Some(f)) = (dir(), file_of(key)) else { return };
    if std::fs::create_dir_all(&d).is_err() {
        return;
    }
    let tmp = f.with_extension("tmp");
    if std::fs::write(&tmp, encode(key, w)).is_ok() && std::fs::rename(&tmp, &f).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    trim(&d);
}

fn trim(d: &Path) {
    let Ok(rd) = std::fs::read_dir(d) else { return };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().is_some_and(|x| x == "wave"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    if files.len() <= MAX_FILES {
        return;
    }
    files.sort();
    for (_, p) in files.iter().take(files.len() / 5) {
        let _ = std::fs::remove_file(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_map_to_bytes() {
        assert_eq!(level(0.0), 0);
        assert_eq!(level(1.0), 255);
        assert_eq!(level(2.0), 255);
        assert_eq!(level(0.001), 0); // −60 dB
        assert!((127..=128).contains(&level(10f64.powf(-30.0 / 20.0))));
    }

    #[test]
    fn slices_cover_the_track_in_order() {
        // 10 000 frames: the first half quiet, the second loud.
        let n = 10_000;
        let l: Vec<f64> = (0..n).map(|i| if i < n / 2 { 0.01 } else { 0.5 }).collect();
        let mut acc = Acc::new(n as u64);
        for (a, b) in l.chunks(777).zip(l.chunks(777)) {
            acc.push(a, b);
        }
        let w = acc.finish(1000);
        assert_eq!(w.peak.len(), BINS);
        assert!((w.duration_s - 10.0).abs() < 1e-9);
        assert_eq!(w.peak[0], level(0.01));
        assert_eq!(w.peak[BINS - 1], level(0.5));
        assert_eq!(w.rms[BINS / 2 - 1], level(0.01));
        assert_eq!(w.rms[BINS / 2], level(0.5));
        assert!(acc_frames_past_the_end_are_dropped());
    }

    #[test]
    fn a_copy_cut_short_is_told_from_a_whole_one() {
        // Anton 24.12: 29.9 s of sound under a header of 3:42.
        assert!(cut_short(29.9, 221.9));
        // A count off by a few frames, a last frame left out: whole.
        assert!(!cut_short(221.8, 221.9));
        assert!(!cut_short(217.5, 221.9));
        // A short track missing a few seconds is not called cut by them alone.
        assert!(!cut_short(26.0, 30.0));
        assert!(cut_short(20.0, 30.0));
        // No header length, or the same twice.
        assert!(!cut_short(100.0, 0.0));
        assert!(!cut_short(100.0, 100.0));
    }

    /// The length of a real file: `AURA_SOUND_LENGTH=<path> cargo test … -- --ignored`.
    #[test]
    #[ignore]
    fn sound_length_of_a_file() {
        let Ok(p) = std::env::var("AURA_SOUND_LENGTH") else { return };
        let (read, header) = sound_length(Path::new(&p)).unwrap();
        println!("read {read:.1} s of {header:.1} s; cut short: {}", cut_short(read, header));
    }

    fn acc_frames_past_the_end_are_dropped() -> bool {
        let mut acc = Acc::new(10);
        acc.push(&[1.0; 20], &[1.0; 20]);
        acc.i == 10
    }

    #[test]
    fn a_file_round_trips_and_a_changed_key_misses() {
        let w = Waveform { peak: (0..BINS).map(|i| i as u8).collect(), rms: vec![7; BINS], duration_s: 123.5 };
        let b = encode("a|1|2|v1", &w);
        assert_eq!(parse("a|1|2|v1", &b), Some(w));
        assert_eq!(parse("a|1|3|v1", &b), None);
        assert_eq!(parse("a|1|2|v1", &b[..b.len() - 1]), None);
    }

    #[test]
    fn a_wav_file_is_read_and_kept() {
        let d = tempfile::tempdir().unwrap();
        TEST_DIR.with(|t| *t.borrow_mut() = Some(d.path().join("cache")));
        let path = d.path().join("ramp.wav");
        let rate = 8000u32;
        let frames = rate as usize * 3;
        let l: Vec<f64> = (0..frames)
            // Louder along the file: the last slice is the loudest.
            .map(|i| (i as f64 / frames as f64) * 0.9 * if i % 2 == 0 { 1.0 } else { -1.0 })
            .collect();
        crate::audio::converter::pipeline::prepare::tests::write_wav24(&path, rate, &l, &l);
        let w = get(path.to_str().unwrap()).unwrap();
        assert!((w.duration_s - 3.0).abs() < 0.01, "{}", w.duration_s);
        assert!(w.peak[BINS - 1] > w.peak[BINS / 2] && w.peak[BINS / 2] > w.peak[10]);
        assert!(std::fs::read_dir(d.path().join("cache")).unwrap().count() == 1);
        assert_eq!(get(path.to_str().unwrap()).unwrap(), w);
    }

    #[test]
    fn a_growing_file_draws_what_is_in_and_keeps_nothing() {
        let d = tempfile::tempdir().unwrap();
        TEST_DIR.with(|t| *t.borrow_mut() = Some(d.path().join("cache")));
        let whole = d.path().join("whole.wav");
        let rate = 8000u32;
        let frames = rate as usize * 4;
        let l: Vec<f64> = (0..frames).map(|i| 0.5 * if i % 2 == 0 { 1.0 } else { -1.0 }).collect();
        crate::audio::converter::pipeline::prepare::tests::write_wav24(&whole, rate, &l, &l);
        let bytes = std::fs::read(&whole).unwrap();
        let size = bytes.len() as u64;
        // Half the bytes in: the header says 4 s.
        let path = d.path().join("growing.wav");
        std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
        let g = growing(&path, size).unwrap();
        assert!(!g.whole);
        assert!((g.wave.duration_s - 4.0).abs() < 0.01, "{}", g.wave.duration_s);
        assert!((g.share - 0.5).abs() < 0.02, "{}", g.share);
        assert_eq!(g.wave.peak.len(), BINS);
        assert!(g.wave.peak[BINS / 4] > 200, "the part in is drawn");
        assert_eq!(g.wave.peak[3 * BINS / 4], 0, "the part not in is empty");
        assert!(!d.path().join("cache").exists(), "a part is never kept");
        // More in: more drawn.
        std::fs::write(&path, &bytes[..bytes.len() * 3 / 4]).unwrap();
        let g2 = growing(&path, size).unwrap();
        assert!((g2.share - 0.75).abs() < 0.02, "{}", g2.share);
        // All in: the file's own, kept.
        std::fs::write(&path, &bytes).unwrap();
        let g3 = growing(&path, size).unwrap();
        assert!(g3.whole && g3.share == 1.0);
        assert!((g3.wave.duration_s - 4.0).abs() < 0.01);
        assert!(std::fs::read_dir(d.path().join("cache")).unwrap().count() == 1);
        // Only the header's first bytes: nothing to draw yet.
        std::fs::write(&path, &bytes[..20]).unwrap();
        assert!(growing(&path, size).is_err());
    }

    #[test]
    fn a_header_that_counts_only_what_is_in_is_taken_by_the_bytes() {
        // All 1000 frames its header counts read, from 40 % of the bytes: the
        // track is 2500 frames, the slices pressed into the first 40 %.
        let mut acc = Acc::new(1000);
        acc.push(&[0.5; 1000], &[0.5; 1000]);
        let g = part_of(acc.done(100), 0.4);
        assert!((g.wave.duration_s - 25.0).abs() < 1e-9, "{}", g.wave.duration_s);
        assert!((g.share - 0.4).abs() < 1e-9);
        assert_eq!(g.wave.peak[BINS * 4 / 10 - 1], level(0.5));
        assert_eq!(g.wave.peak[BINS / 2], 0);
        // A header that tells the length: taken as it is.
        let mut acc = Acc::new(1000);
        acc.push(&[0.5; 500], &[0.5; 500]);
        let g = part_of(acc.done(100), 0.45);
        assert!((g.wave.duration_s - 10.0).abs() < 1e-9 && (g.share - 0.5).abs() < 1e-9);
    }
}
