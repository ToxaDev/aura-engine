//! The room filter: the listener's own impulse responses (WAV files from REW,
//! rePhase, Acourate…), convolved with the output in front of the EQ's bands.
//!
//! A set holds one response per sample rate, stereo, a left and a right file,
//! or one mono file for both channels. The output's rate picks the file: the
//! same rate as it is, else the nearest one above (else the highest below)
//! resampled to it. Phase is kept: a response's main peak is its time zero.
//!
//! The files are copied into the app's folder under a name made from their
//! contents (`import`), so a state names them by id only: a file moved or
//! deleted later changes nothing, and no path travels in a request.
//!
//! `Kernel` is a response ready for one output rate; `FirRun` streams it (the
//! player), `apply` runs it over a whole file with its delay taken out (the
//! converter). Both are the same uniformly partitioned overlap-save.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use rustfft::num_complex::Complex;
use serde::{Deserialize, Serialize};

type C = Complex<f64>;

/// The largest WAV taken, bytes.
pub const MAX_FILE: usize = 48 << 20;
/// The longest response taken, seconds without the silence at its ends (256k
/// taps at 48 kHz are 5.46).
const MAX_S: f64 = 5.5;
/// The files a set holds at most.
const MAX_FILES: usize = 32;
/// What lies this far under the peak at either end is cut off: -160 dB.
const TRIM: f64 = 1e-8;
/// The level grid: 20 Hz to 20 kHz, as the EQ's.
pub const GRID: usize = 480;

/// The room filter in the EQ's state.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct FirState {
    pub on: bool,
    pub name: String,
    pub files: Vec<FirFile>,
}

/// One imported WAV of a set.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct FirFile {
    /// Its name in the app's folder: 16 hex digits of its contents.
    pub id: String,
    pub name: String,
    pub rate: u32,
    pub channels: u16,
    pub taps: u32,
    /// "l" or "r" for a mono file of one channel, "" for both.
    pub side: String,
}

impl FirState {
    pub fn active(&self) -> bool {
        self.on && !self.files.is_empty()
    }
}

// ── The files ───────────────────────────────────────────────────────────

fn folder() -> Result<PathBuf, String> {
    crate::app_dir::root().map(|r| r.join("eq").join("room")).ok_or_else(|| "no folder for the app's data".into())
}

fn valid_id(id: &str) -> bool {
    id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01b3))
}

/// A WAV checked and copied into the app's folder; what the state keeps of it.
pub fn import(name: &str, bytes: &[u8]) -> Result<FirFile, String> {
    import_to(&folder()?, name, bytes)
}

fn import_to(dir: &Path, name: &str, bytes: &[u8]) -> Result<FirFile, String> {
    if bytes.len() > MAX_FILE {
        return Err(format!("{name}: over {} MB, not an impulse response", MAX_FILE >> 20));
    }
    let w = parse_wav(bytes).map_err(|e| format!("{name}: {e}"))?;
    if !w.ch.iter().flatten().any(|v| *v != 0.0) {
        return Err(format!("{name}: the file is silent"));
    }
    let taps = w.ch[0].len();
    let used = span(&w.ch).len();
    if used as f64 > MAX_S * w.rate as f64 {
        return Err(format!("{name}: {:.0} s long, not an impulse response", used as f64 / w.rate as f64));
    }
    let id = format!("{:016x}", fnv(bytes));
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let to = dir.join(format!("{id}.wav"));
    if !to.is_file() {
        let part = dir.join(format!("{id}.{}.part", std::process::id()));
        std::fs::write(&part, bytes).and_then(|_| std::fs::rename(&part, &to)).map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(FirFile { id, name: name.to_string(), rate: w.rate, channels: w.ch.len() as u16, taps: taps as u32, side: String::new() })
}

/// Where a response is: from its first tap over -160 dB of the peak to its last.
fn span(ch: &[Vec<f64>]) -> std::ops::Range<usize> {
    let peak = ch.iter().flatten().fold(0.0f64, |m, v| m.max(v.abs()));
    let n = ch.iter().map(Vec::len).max().unwrap_or(0);
    let loud = |i: &usize| ch.iter().any(|c| c.get(*i).is_some_and(|v| v.abs() > peak * TRIM));
    let from = (0..n).find(loud).unwrap_or(0);
    from..(from..n).rev().find(loud).map_or(n, |i| i + 1)
}

struct Wav {
    rate: u32,
    ch: Vec<Vec<f64>>,
}

/// PCM 16/24/32 and float 32/64, plain or extensible, one or two channels.
fn parse_wav(b: &[u8]) -> Result<Wav, String> {
    let u16_at = |i: usize| b.get(i..i + 2).map(|s| u16::from_le_bytes([s[0], s[1]]));
    let u32_at = |i: usize| b.get(i..i + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]));
    if b.get(0..4) != Some(b"RIFF") || b.get(8..12) != Some(b"WAVE") {
        return Err("not a WAV file".into());
    }
    let cut = || "the WAV file is cut short".to_string();
    let (mut at, mut fmt, mut data) = (12usize, None, None);
    while at + 8 <= b.len() {
        let len = u32_at(at + 4).ok_or_else(cut)? as usize;
        let body = at + 8;
        match &b[at..at + 4] {
            b"fmt " => {
                let mut tag = u16_at(body).ok_or_else(cut)?;
                if tag == 0xFFFE {
                    tag = u16_at(body + 24).ok_or_else(cut)?;
                }
                fmt = Some((
                    tag,
                    u16_at(body + 2).ok_or_else(cut)? as usize,
                    u32_at(body + 4).ok_or_else(cut)?,
                    u16_at(body + 14).ok_or_else(cut)? as usize,
                ));
            }
            b"data" => {
                data = Some(&b[body..body.saturating_add(len).min(b.len())]);
                break;
            }
            _ => {}
        }
        at = body.saturating_add(len).saturating_add(len & 1);
    }
    let (tag, channels, rate, bits) = fmt.ok_or("the WAV file has no format")?;
    let data = data.ok_or("the WAV file has no samples")?;
    if !(1..=2).contains(&channels) {
        return Err(format!("{channels} channels; one or two are read"));
    }
    if !(44_100..=1_536_000).contains(&rate) {
        return Err(format!("a sample rate of {rate} Hz"));
    }
    let read: fn(&[u8]) -> f64 = match (tag, bits) {
        (1, 16) => |s| i16::from_le_bytes([s[0], s[1]]) as f64 / 32_768.0,
        (1, 24) => |s| (i32::from_le_bytes([0, s[0], s[1], s[2]]) >> 8) as f64 / 8_388_608.0,
        (1, 32) => |s| i32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f64 / 2_147_483_648.0,
        (3, 32) => |s| f32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f64,
        (3, 64) => |s| f64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]),
        _ => return Err(format!("a WAV format that is not read ({bits} bit, type {tag})")),
    };
    let step = bits / 8;
    let frames = data.len() / (step * channels);
    let mut ch = vec![Vec::with_capacity(frames); channels];
    for f in data.chunks_exact(step * channels) {
        for (c, s) in f.chunks_exact(step).enumerate() {
            let v = read(s);
            if !v.is_finite() {
                return Err("the WAV file holds broken samples".into());
            }
            ch[c].push(v);
        }
    }
    if frames == 0 {
        return Err("the WAV file has no samples".into());
    }
    Ok(Wav { rate, ch })
}

/// The rate of the set a response for `fs` is made from: the same, else the
/// nearest above (nothing of the band is missing), else the highest.
fn pick_rate(files: &[FirFile], fs: u32) -> Option<u32> {
    let rates = || files.iter().map(|f| f.rate);
    rates().filter(|r| *r >= fs).min().or_else(|| rates().max())
}

// ── The response at one output rate ─────────────────────────────────────

pub struct Kernel {
    key: String,
    pub fs: u32,
    /// The rate of the file it was made from.
    pub src_rate: u32,
    pub taps: usize,
    /// Its main peak, frames: what a linear-phase response is late by.
    peak_at: usize,
    /// Partition size; the FFTs are twice that.
    b: usize,
    /// Per channel, the partitions' spectra (b + 1 bins each) in a row.
    spec: [Vec<C>; 2],
    /// Per point of the level grid, the most either channel does around it, dB.
    pub grid_db: [f64; GRID],
    fwd: Arc<dyn RealToComplex<f64>>,
    inv: Arc<dyn ComplexToReal<f64>>,
}

impl Kernel {
    /// Frames from a sample's going in to its coming out of `FirRun`.
    pub fn delay(&self) -> usize {
        self.peak_at + self.b
    }

    fn parts(&self) -> usize {
        self.spec[0].len() / (self.b + 1)
    }

    fn new(key: String, fs: u32, src_rate: u32, mut h: [Vec<f64>; 2]) -> Result<Kernel, String> {
        let peak = h.iter().flatten().fold(0.0f64, |m, v| m.max(v.abs()));
        if peak <= 0.0 || !peak.is_finite() {
            return Err("the response is silent".into());
        }
        let n = h[0].len().max(h[1].len());
        h.iter_mut().for_each(|c| c.resize(n, 0.0));
        let used = span(&h);
        let h = h.map(|c| c[used.clone()].to_vec());
        let taps = used.len();
        let mut peak_at = 0;
        for i in 0..taps {
            if h[0][i].abs().max(h[1][i].abs()) == peak {
                peak_at = i;
                break;
            }
        }
        // About 20 ms a partition, longer for a response of many of them.
        let mut b = ((fs as f64 * 0.02) as usize).next_power_of_two().max(256);
        while taps.div_ceil(b) > 64 {
            b *= 2;
        }
        let mut planner = RealFftPlanner::<f64>::new();
        let (fwd, inv) = (planner.plan_fft_forward(2 * b), planner.plan_fft_inverse(2 * b));
        let scale = 1.0 / (2 * b) as f64;
        let spec = [0, 1].map(|c| {
            let mut out = Vec::with_capacity(taps.div_ceil(b) * (b + 1));
            for part in h[c].chunks(b) {
                let mut x = vec![0.0; 2 * b];
                for (d, s) in x.iter_mut().zip(part) {
                    *d = s * scale;
                }
                let mut y = fwd.make_output_vec();
                fwd.process(&mut x, &mut y).expect("sizes match");
                out.extend_from_slice(&y);
            }
            out
        });
        Ok(Kernel { key, fs, src_rate, taps, peak_at, b, spec, grid_db: grid_db(&h, fs, &mut planner), fwd, inv })
    }
}

/// The level around each point of the EQ's grid: the highest bin in its cell.
fn grid_db(h: &[Vec<f64>; 2], fs: u32, planner: &mut RealFftPlanner<f64>) -> [f64; GRID] {
    let n = (2 * h[0].len()).next_power_of_two().max((fs as usize / 2).next_power_of_two());
    let fft = planner.plan_fft_forward(n);
    let mut mag = vec![0.0f64; n / 2 + 1];
    for c in h {
        let mut x = c.clone();
        x.resize(n, 0.0);
        let mut y = fft.make_output_vec();
        fft.process(&mut x, &mut y).expect("sizes match");
        for (m, v) in mag.iter_mut().zip(&y) {
            *m = m.max(v.norm());
        }
    }
    let f = |i: f64| 20.0 * 1000f64.powf(i / (GRID - 1) as f64);
    let bin = |hz: f64| hz * n as f64 / fs as f64;
    std::array::from_fn(|i| {
        let lo = (bin(f(i as f64 - 0.5)).floor() as usize).min(n / 2);
        let hi = (bin(f(i as f64 + 0.5)).ceil() as usize).clamp(lo, n / 2);
        20.0 * mag[lo..=hi].iter().fold(1e-12f64, |m, v| m.max(*v)).log10()
    })
}

/// `h` at another rate, the same filter: a windowed sinc (Kaiser, about
/// -140 dB) up to the lower rate's half, the time kept.
fn resample(h: &[f64], from: u32, to: u32) -> Vec<f64> {
    if from == to {
        return h.to_vec();
    }
    const ZEROS: f64 = 64.0;
    const BETA: f64 = 14.0;
    let ratio = from as f64 / to as f64;
    // Going down the sinc is as much wider.
    let cut = (1.0 / ratio).min(1.0);
    let half = ZEROS / cut;
    let i0 = |x: f64| {
        let (mut sum, mut t, mut k) = (1.0, 1.0, 1.0);
        while t > sum * 1e-17 {
            t *= (x / (2.0 * k)) * (x / (2.0 * k));
            sum += t;
            k += 1.0;
        }
        sum
    };
    // The window from a table: the Bessel sum per tap would take seconds.
    const STEPS: usize = 8192;
    let w0 = i0(BETA);
    let win: Vec<f64> = (0..=STEPS + 1)
        .map(|i| i0(BETA * (1.0 - (i as f64 / STEPS as f64).min(1.0).powi(2)).sqrt()) / w0)
        .collect();
    // The response may start or end hard: keep the ringing on both sides.
    let pad = half.ceil();
    let n = ((h.len() as f64 + 2.0 * pad) / ratio).ceil() as usize;
    use rayon::prelude::*;
    (0..n)
        .into_par_iter()
        .map(|j| {
            let t = j as f64 * ratio - pad;
            let a = (t - half).ceil().max(0.0) as usize;
            let z = ((t + half).floor().min(h.len() as f64 - 1.0) + 1.0).max(0.0) as usize;
            let mut s = 0.0;
            for i in a..z {
                let x = t - i as f64;
                let p = std::f64::consts::PI * x * cut;
                let sinc = if p.abs() < 1e-9 { 1.0 } else { p.sin() / p };
                let u = x.abs() / half * STEPS as f64;
                let k = (u as usize).min(STEPS);
                s += h[i] * sinc * (win[k] + (win[k + 1] - win[k]) * (u - k as f64));
            }
            // A filter's taps scale with the rate, for the same gain.
            s * cut * ratio
        })
        .collect()
}

/// The responses made last, so a band moved does not read files again.
fn cache() -> &'static Mutex<Vec<Arc<Kernel>>> {
    static CACHE: OnceLock<Mutex<Vec<Arc<Kernel>>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}
const CACHED: usize = 4;

/// The room filter for output at `fs`: None when it is off or empty, an error
/// in the listener's words when its file cannot be used.
pub fn kernel(state: Option<&FirState>, fs: u32) -> Result<Option<Arc<Kernel>>, String> {
    let Some(s) = state.filter(|s| s.active()) else { return Ok(None) };
    kernel_in(&folder()?, s, fs).map(Some)
}

/// Whether every file of the set is there and reads.
pub fn check(s: &FirState) -> Result<(), String> {
    let dir = folder()?;
    s.files.iter().take(MAX_FILES).try_for_each(|f| load(&dir, f).map(|_| ()))
}

fn load(dir: &Path, f: &FirFile) -> Result<Wav, String> {
    if !valid_id(&f.id) {
        return Err(format!("{}: not an imported file", f.name));
    }
    let bytes = std::fs::read(dir.join(format!("{}.wav", f.id))).map_err(|e| format!("{}: {e}", f.name))?;
    let w = parse_wav(&bytes).map_err(|e| format!("{}: {e}", f.name))?;
    if w.rate != f.rate {
        return Err(format!("{}: {} Hz, not {}", f.name, w.rate, f.rate));
    }
    Ok(w)
}

fn kernel_in(dir: &Path, s: &FirState, fs: u32) -> Result<Arc<Kernel>, String> {
    let files = &s.files[..s.files.len().min(MAX_FILES)];
    let rate = pick_rate(files, fs).ok_or("no files")?;
    let at: Vec<&FirFile> = files.iter().filter(|f| f.rate == rate).collect();
    let left = at.iter().find(|f| f.side != "r").or(at.first()).ok_or("no files")?;
    let right = at.iter().find(|f| f.side == "r").unwrap_or(left);
    let key = format!("{}|{}|{fs}", left.id, right.id);
    if let Some(k) = cache().lock().unwrap().iter().find(|k| k.key == key) {
        return Ok(k.clone());
    }
    let mut l = load(dir, left)?;
    // One file for both: its second channel when it has one.
    let r = if left.id == right.id { l.ch.pop().expect("a channel") } else { load(dir, right)?.ch.swap_remove(0) };
    let l = if l.ch.is_empty() { r.clone() } else { l.ch.swap_remove(0) };
    // The silence around it off first, of both together: their timing stays.
    let mut h = [l, r];
    let n = h[0].len().max(h[1].len());
    h.iter_mut().for_each(|c| c.resize(n, 0.0));
    let used = span(&h);
    if used.len() as f64 > MAX_S * rate as f64 {
        return Err(format!("{}: too long, over {MAX_S} s", s.name));
    }
    let k = Arc::new(Kernel::new(key, fs, rate, h.map(|c| resample(&c[used.clone()], rate, fs)))?);
    crate::aelog!(
        "[ROOM] {}: {} Hz file for {} Hz output, {} taps, peak at {:.1} ms",
        s.name, rate, fs, k.taps, k.peak_at as f64 * 1000.0 / fs as f64
    );
    let mut c = cache().lock().unwrap();
    if c.len() >= CACHED {
        c.remove(0);
    }
    c.push(k.clone());
    Ok(k)
}

// ── Running it ──────────────────────────────────────────────────────────

/// A response over a stream, `Kernel::delay` frames late. A block cut anywhere
/// gives the same samples. The partitions behind the newest are summed as the
/// samples come in, not all at the end of a block, so a period of the player
/// never does the work of a whole one. Allocated once.
pub struct FirRun {
    k: Arc<Kernel>,
    /// Two blocks: the one before and the one coming in.
    x: [Vec<f64>; 2],
    /// The block going out.
    y: [Vec<f64>; 2],
    pos: usize,
    /// Spectra of the past blocks, a ring; `head` is the newest.
    past: [Vec<C>; 2],
    head: usize,
    /// The next block's sum over partitions 1.., and how many are in.
    sum: [Vec<C>; 2],
    summed: usize,
    tmp: Vec<f64>,
    bins: Vec<C>,
    work: Vec<C>,
}

impl FirRun {
    pub fn new(k: Arc<Kernel>) -> Box<FirRun> {
        let (b, p) = (k.b, k.parts());
        let zero = C::new(0.0, 0.0);
        let work = vec![zero; k.fwd.get_scratch_len().max(k.inv.get_scratch_len())];
        Box::new(FirRun {
            x: [vec![0.0; 2 * b], vec![0.0; 2 * b]],
            y: [vec![0.0; b], vec![0.0; b]],
            pos: 0,
            past: [vec![zero; p * (b + 1)], vec![zero; p * (b + 1)]],
            head: 0,
            sum: [vec![zero; b + 1], vec![zero; b + 1]],
            summed: 1,
            tmp: vec![0.0; 2 * b],
            bins: vec![zero; b + 1],
            work,
            k,
        })
    }

    pub fn kernel(&self) -> &Arc<Kernel> {
        &self.k
    }

    /// From silence again.
    pub fn reset(&mut self) {
        let zero = C::new(0.0, 0.0);
        for c in 0..2 {
            self.x[c].fill(0.0);
            self.y[c].fill(0.0);
            self.past[c].fill(zero);
            self.sum[c].fill(zero);
        }
        self.pos = 0;
        self.summed = 1;
    }

    /// Partitions up to `to` (of `parts`) into the next block's sum.
    fn add_parts(&mut self, to: usize) {
        let (n, p) = (self.k.b + 1, self.k.parts());
        while self.summed < to {
            let i = self.summed;
            // For the next block, the newest past one is partition 1's.
            let j = (self.head + p + 1 - i) % p;
            for c in 0..2 {
                let (h, x) = (&self.k.spec[c][i * n..(i + 1) * n], &self.past[c][j * n..(j + 1) * n]);
                for ((s, a), b) in self.sum[c].iter_mut().zip(h).zip(x) {
                    *s += a * b;
                }
            }
            self.summed += 1;
        }
    }

    fn block(&mut self) {
        let (b, n, p) = (self.k.b, self.k.b + 1, self.k.parts());
        self.add_parts(p);
        self.head = (self.head + 1) % p;
        for c in 0..2 {
            self.tmp.copy_from_slice(&self.x[c]);
            let slot = &mut self.past[c][self.head * n..(self.head + 1) * n];
            self.k.fwd.process_with_scratch(&mut self.tmp, slot, &mut self.work).expect("sizes match");
            for (((o, s), h), x) in self.bins.iter_mut().zip(&mut self.sum[c]).zip(&self.k.spec[c][..n]).zip(slot.iter()) {
                *o = *s + h * x;
                *s = C::new(0.0, 0.0);
            }
            // A real signal's ends are real; rounding may leave them not.
            self.bins[0].im = 0.0;
            self.bins[b].im = 0.0;
            self.k.inv.process_with_scratch(&mut self.bins, &mut self.tmp, &mut self.work).expect("sizes match");
            self.y[c].copy_from_slice(&self.tmp[b..]);
            self.x[c].copy_within(b.., 0);
        }
        self.summed = 1;
        self.pos = 0;
    }

    pub fn process(&mut self, l: &mut [f64], r: &mut [f64]) {
        let (b, p) = (self.k.b, self.k.parts());
        let n = l.len().min(r.len());
        let mut at = 0;
        while at < n {
            let k = (n - at).min(b - self.pos);
            for (c, buf) in [&mut l[at..at + k], &mut r[at..at + k]].into_iter().enumerate() {
                self.x[c][b + self.pos..b + self.pos + k].copy_from_slice(buf);
                buf.copy_from_slice(&self.y[c][self.pos..self.pos + k]);
            }
            self.pos += k;
            at += k;
            if self.pos == b {
                self.block();
            } else {
                self.add_parts(1 + (p - 1) * self.pos / b);
            }
        }
    }
}

/// The response over a file read and written in pieces, its delay taken out:
/// as many frames out as in, each where it was.
pub struct FirFileRun {
    run: Box<FirRun>,
    skip: usize,
}

impl FirFileRun {
    pub fn new(k: Arc<Kernel>) -> FirFileRun {
        FirFileRun { skip: k.delay(), run: FirRun::new(k) }
    }

    /// The next piece, in place; how many frames of it (from its start) are
    /// the file's next ones.
    pub fn push(&mut self, l: &mut [f64], r: &mut [f64]) -> usize {
        self.run.process(l, r);
        let s = self.skip.min(l.len());
        self.skip -= s;
        l.copy_within(s.., 0);
        r.copy_within(s.., 0);
        l.len() - s
    }
}

/// A whole file in RAM, in place.
pub fn apply(k: &Arc<Kernel>, l: &mut [f64], r: &mut [f64]) {
    const STEP: usize = 1 << 16;
    let mut run = FirFileRun::new(k.clone());
    let n = l.len().min(r.len());
    let (mut read, mut write) = (0, 0);
    let (mut a, mut b) = (vec![0.0; STEP], vec![0.0; STEP]);
    while write < n {
        let k = STEP.min(n - read);
        a[..k].copy_from_slice(&l[read..read + k]);
        b[..k].copy_from_slice(&r[read..read + k]);
        a[k..].fill(0.0);
        b[k..].fill(0.0);
        read += k;
        let got = run.push(&mut a, &mut b).min(n - write);
        l[write..write + got].copy_from_slice(&a[..got]);
        r[write..write + got].copy_from_slice(&b[..got]);
        write += got;
    }
}

/// The player's room filter, changed while it plays. A new one is made
/// outside (`FirRun::new`) and offered; it runs unheard until it has the
/// music it needs behind it, then takes over in a crossfade. The one it
/// replaced is given back to be freed elsewhere: nothing here allocates or
/// frees.
pub struct LiveFir {
    cur: Option<Box<FirRun>>,
    next: Option<Option<Box<FirRun>>>,
    /// Frames the next one still has to hear before it is faded in.
    warm: usize,
    xf_len: usize,
    xf_pos: usize,
    old: Option<Box<FirRun>>,
    /// Nothing went through since the start or a reset.
    quiet: bool,
    /// Frames until the wet share turns to `dry_to`, and where it stands
    /// (0 = filtered, `xf_len` = only delayed).
    dry_in: usize,
    dry_to: bool,
    dry_pos: usize,
    line: [Vec<f64>; 2],
    line_at: usize,
    a: [Vec<f64>; 2],
    b: [Vec<f64>; 2],
}

/// The delay the bypass keeps, at most: a longer one is cut to it.
const LINE_S: f64 = 3.0;

impl LiveFir {
    pub fn new(fs: u32, block: usize) -> LiveFir {
        let v = || [vec![0.0; block.max(1)], vec![0.0; block.max(1)]];
        LiveFir {
            cur: None,
            next: None,
            warm: 0,
            xf_len: ((super::eq::XFADE_S * fs as f64).round() as usize).max(1),
            xf_pos: 0,
            old: None,
            quiet: true,
            dry_in: 0,
            dry_to: false,
            dry_pos: 0,
            line: [Vec::new(), Vec::new()],
            line_at: 0,
            a: v(),
            b: v(),
        }
    }

    /// The filter from the stream's start (allocates: before any sound).
    pub fn set(&mut self, run: Option<Box<FirRun>>, fs: u32) {
        if self.line[0].is_empty() {
            let n = (LINE_S * fs as f64) as usize;
            self.line = [vec![0.0; n], vec![0.0; n]];
        }
        self.cur = run;
        self.next = None;
        self.reset();
    }

    pub fn active(&self) -> bool {
        self.cur.is_some() || self.next.is_some()
    }

    /// Whether an offer can be taken now: the last one is over and its
    /// predecessor was collected.
    pub fn ready(&self) -> bool {
        self.next.is_none() && self.old.is_none()
    }

    /// Only when `ready`.
    pub fn offer(&mut self, run: Option<Box<FirRun>>) {
        if self.quiet {
            self.old = std::mem::replace(&mut self.cur, run);
            return;
        }
        self.warm = run.as_ref().map_or(0, |r| r.k.taps + r.k.b);
        self.xf_pos = 0;
        self.next = Some(run);
    }

    /// A filter no longer played, to be dropped off the audio thread.
    pub fn take_old(&mut self) -> Option<Box<FirRun>> {
        self.old.take()
    }

    pub fn put_back(&mut self, old: Box<FirRun>) {
        self.old = Some(old);
    }

    /// Frames from the music's going in to its being heard.
    pub fn delay(&self) -> usize {
        self.cur.as_ref().map_or(0, |r| r.k.delay())
    }

    /// `dry` for the music that goes in from now on: a file with the filter
    /// already in it is only delayed, so it follows the one before it with
    /// nothing lost.
    pub fn dry(&mut self, dry: bool) {
        if dry != self.dry_to {
            self.dry_to = dry;
            self.dry_in = if self.quiet { 0 } else { self.delay() };
            if self.quiet {
                self.dry_pos = if dry { self.xf_len } else { 0 };
            }
        }
    }

    /// The music starts anew (a jump): nothing of the old is left in it.
    pub fn reset(&mut self) {
        if self.quiet {
            return;
        }
        if let Some(next) = if self.old.is_none() { self.next.take() } else { None } {
            self.old = std::mem::replace(&mut self.cur, next);
        }
        if let Some(r) = &mut self.cur {
            r.reset();
        }
        if let Some(Some(r)) = &mut self.next {
            r.reset();
        }
        self.line.iter_mut().for_each(|l| l.fill(0.0));
        self.dry_in = 0;
        self.dry_pos = if self.dry_to { self.xf_len } else { 0 };
        self.quiet = true;
    }

    pub fn process(&mut self, l: &mut [f64], r: &mut [f64]) {
        if !self.active() {
            // Heard unfiltered: a filter offered now has to fade in.
            self.quiet = false;
            return;
        }
        self.quiet = false;
        let n = l.len().min(r.len());
        let mut at = 0;
        while at < n {
            let mut k = (n - at).min(self.a[0].len());
            if self.next.is_some() {
                k = k.min(if self.warm > 0 { self.warm } else { self.xf_len - self.xf_pos });
            }
            if self.dry_in > 0 {
                k = k.min(self.dry_in);
            }
            self.piece(&mut l[at..at + k], &mut r[at..at + k]);
            at += k;
        }
    }

    fn piece(&mut self, l: &mut [f64], r: &mut [f64]) {
        let k = l.len();
        // The incoming filter hears the same music.
        if let Some(next) = &mut self.next {
            self.b[0][..k].copy_from_slice(l);
            self.b[1][..k].copy_from_slice(r);
            if let Some(run) = next {
                let [bl, br] = &mut self.b;
                run.process(&mut bl[..k], &mut br[..k]);
            }
        }
        if let Some(run) = &mut self.cur {
            let cap = self.line[0].len();
            let late = run.k.delay().min(cap.saturating_sub(1));
            let target = if self.dry_to && self.dry_in == 0 { self.xf_len } else if self.dry_in == 0 { 0 } else { self.dry_pos };
            let mixing = self.dry_pos > 0 || target > 0;
            for (c, buf) in [&*l, &*r].into_iter().enumerate() {
                let mut w = self.line_at;
                for (i, v) in buf.iter().enumerate() {
                    self.line[c][w] = *v;
                    if mixing {
                        self.a[c][i] = self.line[c][if w >= late { w - late } else { w + cap - late }];
                    }
                    w += 1;
                    if w == cap {
                        w = 0;
                    }
                }
            }
            self.line_at = (self.line_at + k) % cap.max(1);
            run.process(l, r);
            if mixing {
                for i in 0..k {
                    if self.dry_pos < target {
                        self.dry_pos += 1;
                    } else if self.dry_pos > target {
                        self.dry_pos -= 1;
                    }
                    let t = self.dry_pos as f64 / self.xf_len as f64;
                    l[i] = if self.dry_pos == self.xf_len { self.a[0][i] } else { l[i] + (self.a[0][i] - l[i]) * t };
                    r[i] = if self.dry_pos == self.xf_len { self.a[1][i] } else { r[i] + (self.a[1][i] - r[i]) * t };
                }
            }
            self.dry_in -= k.min(self.dry_in);
        }
        if self.next.is_none() {
            return;
        }
        if self.warm > 0 {
            self.warm -= k;
            return;
        }
        for i in 0..k {
            let t = (self.xf_pos + i + 1) as f64 / self.xf_len as f64;
            l[i] += (self.b[0][i] - l[i]) * t;
            r[i] += (self.b[1][i] - r[i]) * t;
        }
        self.xf_pos += k;
        if self.xf_pos >= self.xf_len {
            let next = self.next.take().flatten();
            self.old = std::mem::replace(&mut self.cur, next);
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A WAV of 64-bit float samples.
    pub fn wav(rate: u32, ch: &[&[f64]]) -> Vec<u8> {
        let data: Vec<u8> = (0..ch[0].len()).flat_map(|i| ch.iter().flat_map(move |c| c[i].to_le_bytes())).collect();
        let n = ch.len() as u16;
        let mut b = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        b.extend(16u32.to_le_bytes());
        b.extend(3u16.to_le_bytes());
        b.extend(n.to_le_bytes());
        b.extend(rate.to_le_bytes());
        b.extend((rate * 8 * n as u32).to_le_bytes());
        b.extend((8 * n).to_le_bytes());
        b.extend(64u16.to_le_bytes());
        b.extend(b"data");
        b.extend((data.len() as u32).to_le_bytes());
        b.extend(data);
        b
    }

    fn noise(n: usize, mut s: u64) -> Vec<f64> {
        (0..n)
            .map(|_| {
                s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (s >> 33) as f64 / (1u64 << 31) as f64 * 0.5 - 0.25
            })
            .collect()
    }

    pub fn kernel_of(l: &[f64], r: &[f64], fs: u32) -> Arc<Kernel> {
        Arc::new(Kernel::new(String::new(), fs, fs, [l.to_vec(), r.to_vec()]).unwrap())
    }

    fn direct(h: &[f64], x: &[f64], peak: usize) -> Vec<f64> {
        (0..x.len())
            .map(|n| (0..h.len()).filter_map(|k| (n + peak).checked_sub(k).and_then(|i| x.get(i)).map(|v| v * h[k])).sum())
            .collect()
    }

    fn worst(a: &[f64], b: &[f64]) -> f64 {
        assert_eq!(a.len(), b.len());
        a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f64::max)
    }

    #[test]
    fn a_file_is_the_plain_convolution_in_its_place() {
        let mut hl = noise(3000, 1);
        let mut hr = noise(3000, 2);
        hl[1200] = 1.0;
        hr[1200] = 0.9;
        let k = kernel_of(&hl, &hr, 8_000);
        assert!(k.parts() > 4);
        let (xl, xr) = (noise(9000, 3), noise(9000, 4));
        let (mut l, mut r) = (xl.clone(), xr.clone());
        apply(&k, &mut l, &mut r);
        assert!(worst(&l, &direct(&hl, &xl, 1200)) < 1e-11);
        assert!(worst(&r, &direct(&hr, &xr, 1200)) < 1e-11);
    }

    #[test]
    fn a_block_cut_anywhere_gives_the_same_samples() {
        let mut h = noise(2500, 5);
        h[10] = 1.0;
        let k = kernel_of(&h, &h, 8_000);
        let x = noise(8000, 6);
        let run = |cut: &[usize]| {
            let mut f = FirRun::new(k.clone());
            let (mut l, mut r) = (x.clone(), x.clone());
            let (mut at, mut i) = (0, 0);
            while at < x.len() {
                let n = cut[i % cut.len()].min(x.len() - at);
                f.process(&mut l[at..at + n], &mut r[at..at + n]);
                at += n;
                i += 1;
            }
            l
        };
        let whole = run(&[8000]);
        assert_eq!(whole, run(&[1, 77, 480, 13]));
        assert_eq!(whole, run(&[441]));
    }

    #[test]
    fn wav_formats_read_the_same_and_bad_ones_say_so() {
        let x = [0.5, -0.25, 0.125, 0.0];
        let w = parse_wav(&wav(96_000, &[&x, &x])).unwrap();
        assert_eq!((w.rate, w.ch.len()), (96_000, 2));
        assert_eq!(w.ch[1], x);
        // 24-bit, extensible, an odd chunk in front.
        let mut b = b"RIFF\0\0\0\0WAVEjunk\x01\0\0\0z\0fmt ".to_vec();
        b.extend(40u32.to_le_bytes());
        b.extend(0xFFFEu16.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(352_800u32.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        b.extend(3u16.to_le_bytes());
        b.extend(24u16.to_le_bytes());
        b.extend([22, 0, 24, 0, 0, 0, 0, 0]);
        b.extend(1u16.to_le_bytes());
        b.extend([0; 14]);
        b.extend(b"data\x06\0\0\0\0\0\x40\0\0\xE0");
        let w = parse_wav(&b).unwrap();
        assert_eq!((w.rate, &w.ch[0][..]), (352_800, &[0.5, -0.25][..]));
        for cut in [0, 10, 30, 60, 75] {
            assert!(parse_wav(&b[..cut]).is_err(), "cut at {cut}");
        }
        assert!(parse_wav(b"ID3 not a wav at all").is_err());
        assert!(parse_wav(&wav(48_000, &[&x, &x, &x])).is_err());
    }

    #[test]
    fn a_resampled_response_keeps_its_gain_and_its_peak() {
        // A bell-like linear-phase response, 48k.
        let h: Vec<f64> = (0..2001)
            .map(|i| {
                let t = (i as f64 - 1000.0) / 48_000.0;
                (if i == 1000 { 1.0 } else { 0.0 }) + 0.01 * (-(t * 400.0).powi(2)).exp() * (2.0 * std::f64::consts::PI * 1000.0 * t).cos()
            })
            .collect();
        let a = kernel_of(&h, &h, 48_000);
        for to in [44_100, 96_000, 352_800, 384_000] {
            let g = resample(&h, 48_000, to);
            let k = kernel_of(&g, &g, to);
            for i in 0..GRID {
                let f = 20.0 * 1000f64.powf(i as f64 / (GRID - 1) as f64);
                if f < 18_000.0 {
                    assert!((a.grid_db[i] - k.grid_db[i]).abs() < 0.1, "{to}: {f:.0} Hz {} {}", a.grid_db[i], k.grid_db[i]);
                }
            }
            let ms = k.peak_at as f64 / to as f64 * 1000.0;
            let was = a.peak_at as f64 / 48.0;
            assert!((ms - was).abs() < 2.0, "{to}: peak at {ms} ms, was {was}");
        }
    }

    #[test]
    fn the_output_rate_picks_the_file() {
        let f = |rate| FirFile { rate, ..Default::default() };
        let set = [f(48_000), f(352_800), f(384_000)];
        for (fs, want) in [(352_800, 352_800), (384_000, 384_000), (44_100, 48_000), (96_000, 352_800), (768_000, 384_000)] {
            assert_eq!(pick_rate(&set, fs), Some(want), "{fs}");
        }
        assert_eq!(pick_rate(&[], 44_100), None);
    }

    #[test]
    fn a_set_of_left_and_right_files_goes_to_its_channels() {
        let dir = std::env::temp_dir().join(format!("aura-room-{}", std::process::id()));
        let mut l = import_to(&dir, "L.wav", &wav(48_000, &[&[1.0, 0.0, 0.0, 0.5]])).unwrap();
        let mut r = import_to(&dir, "R.wav", &wav(48_000, &[&[0.5, 0.0, 0.0, 0.0]])).unwrap();
        l.side = "l".into();
        r.side = "r".into();
        assert_eq!((l.rate, l.channels, l.taps), (48_000, 1, 4));
        let s = FirState { on: true, name: "Room".into(), files: vec![r, l] };
        let k = kernel_in(&dir, &s, 48_000).unwrap();
        let (mut a, mut b) = (vec![1.0, 0.0, 0.0, 0.0, 0.0], vec![1.0, 0.0, 0.0, 0.0, 0.0]);
        apply(&k, &mut a, &mut b);
        assert!(worst(&a, &[1.0, 0.0, 0.0, 0.5, 0.0]) < 1e-14 && worst(&b, &[0.5, 0.0, 0.0, 0.0, 0.0]) < 1e-14);
        assert!(Arc::ptr_eq(&k, &kernel_in(&dir, &s, 48_000).unwrap()), "made once");
        // A name from outside the folder is refused, a lost file told.
        let mut bad = s.clone();
        bad.files[0].id = "../../secret0000".into();
        assert!(kernel_in(&dir, &bad, 48_000).is_err());
        bad.files[0].id = "0123456789abcdef".into();
        assert!(kernel_in(&dir, &bad, 48_000).is_err());
        assert!(import_to(&dir, "x", &wav(48_000, &[&[0.0; 8]])).is_err(), "silent");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_filter_offered_while_playing_glides_in_and_out() {
        let fs = 8_000;
        let mut h = vec![0.0; 600];
        h[0] = 0.5;
        h[599] = 1e-3;
        let k = kernel_of(&h, &h, fs);
        let mut live = LiveFir::new(fs, 80);
        live.set(None, fs);
        let x: Vec<f64> = (0..24_000).map(|i| (i as f64 * 0.05).sin()).collect();
        let (mut l, mut r) = (x.clone(), x.clone());
        for at in (0..x.len()).step_by(80) {
            if at == 4_000 {
                live.offer(Some(FirRun::new(k.clone())));
            }
            if at == 14_000 {
                assert!(live.take_old().is_none() && live.ready());
                live.offer(None);
            }
            live.process(&mut l[at..at + 80], &mut r[at..at + 80]);
        }
        assert!(live.take_old().is_some() && !live.active());
        assert_eq!(l[..4_000], x[..4_000]);
        assert_eq!(l[15_000..], x[15_000..]);
        let p = l[8_000..13_000].iter().fold(0.0f64, |m, v| m.max(v.abs()));
        assert!((p - 0.5).abs() < 0.01, "{p}");
        let step = l.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f64::max);
        assert!(step < 0.06, "a click: {step}");
    }

    #[test]
    fn a_baked_file_is_only_delayed_from_its_first_frame() {
        let fs = 8_000;
        let mut h = vec![0.0; 300];
        h[100] = 0.5;
        h[0] = 1e-4;
        let k = kernel_of(&h, &h, fs);
        let d = k.delay();
        let mut live = LiveFir::new(fs, 100);
        live.set(Some(FirRun::new(k)), fs);
        let (mut l, mut r) = (vec![1.0; 8_000], vec![1.0; 8_000]);
        for at in (0..8_000).step_by(100) {
            if at == 3_000 {
                live.dry(true);
            }
            live.process(&mut l[at..at + 100], &mut r[at..at + 100]);
        }
        assert!((l[3_000 + d - 1] - 0.5).abs() < 1e-3, "filtered to its last frame");
        assert_eq!(l[3_000 + d + live.xf_len], 1.0, "then as it was");
    }

    /// What it costs: `cargo test --profile fast room_fir_cost -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn room_fir_cost() {
        for (from, taps, fs) in [(384_000, 262_144, 384_000), (48_000, 65_536, 768_000), (384_000, 1_048_576, 768_000)] {
            let mut h = noise(taps, 1);
            h.iter_mut().for_each(|v| *v *= 1e-3);
            h[taps / 2] = 1.0;
            let t = std::time::Instant::now();
            let g = resample(&h, from, fs);
            let k = kernel_of(&g, &g, fs);
            let made = t.elapsed();
            let mut run = FirRun::new(k.clone());
            let n = fs as usize / 100;
            let (mut worst, mut all) = (0.0f64, 0.0);
            for _ in 0..300 {
                let (mut l, mut r) = (vec![0.1; n], vec![0.1; n]);
                let t = std::time::Instant::now();
                run.process(&mut l, &mut r);
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                worst = worst.max(ms);
                all += ms / 300.0;
            }
            println!("{from}->{fs}: {} taps, made in {made:?}; a 10 ms period {all:.2} ms, worst {worst:.2} ms", k.taps);
        }
    }

    #[test]
    fn a_reset_leaves_nothing_of_the_old_music() {
        let mut h = noise(500, 9);
        h[3] = 1.0;
        let k = kernel_of(&h, &h, 8_000);
        let mut live = LiveFir::new(8_000, 64);
        live.set(Some(FirRun::new(k)), 8_000);
        let (mut l, mut r) = (noise(3000, 1), noise(3000, 2));
        live.process(&mut l, &mut r);
        live.reset();
        let (mut l, mut r) = (vec![0.0; 3000], vec![0.0; 3000]);
        live.process(&mut l, &mut r);
        assert!(l.iter().chain(&r).all(|v| *v == 0.0));
    }
}
