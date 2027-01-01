//! Original Ambience: the stage in front of Cue Consistency.
//!
//! The echo of a room or a plate is recorded with a left/right difference that
//! a pair of speakers, or a narrow mix, plays smaller than a hall gives it. This
//! stage finds the echo by how it scatters around the place of the attack and
//! brings its left/right difference nearer to a hall's, a little louder. It
//! makes nothing: the recording's own side is added to it at a real gain, to the
//! left as much as is taken from the right, so there is no decorrelator, no
//! noise and no tail of its own, and the sum of the channels does not change.
//!
//! On the STFT of Cue Consistency (about 46 ms, hop a quarter of it), per bin:
//!
//! * While a bin is at its peak it is the instrument, and its pan angle, from
//!   the two levels and the sign, is the instrument's place. It is held for
//!   `HOLD_S` (`place`).
//! * Later, how far the angle of the moment strays from that place: the
//!   instrument stays there, the echo scatters (`scatter`).
//! * How far is far is not a number of ours: the scatter is weighed against the
//!   usual scatter of this recording's own decays, per ERB band (`Yard`).
//! * A bin that reads as a clean pan is an instrument, not a tail (`blur`).
//! * Only falling sound counts: 3 to 9 dB under the bin's loudest of the last
//!   `PEAK_S` (`gate`). A held note is never touched.
//! * How alike the tail is in the two channels is read per ERB band: a low
//!   weighted percentile of the last `MEMORY_S`. A tail already as different as
//!   a hall's is not widened.
//!
//! What is added is overlap-added on its own, so where nothing is found the
//! output is the input, bit for bit. Everything looks back
//! only, and the stage runs on the output-rate stream, aligned to the sample.

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use std::f64::consts::PI;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::cue::{band_edges, frame_len, now_ms, smoothstep, Feed, FeedStage, TOP_HZ};
use super::stages::Stage;

type C = Complex<f64>;

/// The stage's version in a converted file's stamp (`AURA_STAGES`).
pub const STAGE_VERSION: u32 = 3;

/// The strength's steps: −1 Minimal, 0 Normal, +1 Strong.
pub const STRENGTH_MIN: i8 = -1;
pub const STRENGTH_MAX: i8 = 1;

/// The smoothing of the powers and the scatter.
const POWER_TAU_S: f64 = 0.04;
/// How far back the loudest is looked for, and how far under it counts, dB.
const PEAK_S: f64 = 0.3;
const FALL_DB: (f64, f64) = (3.0, 9.0);
/// This near to its loudest a bin is the instrument itself, dB.
const ATTACK_DB: (f64, f64) = (0.5, 2.0);
/// The place of the attack: gathered this fast, held this long.
const PLACE_TAU_S: f64 = 0.03;
const HOLD_S: f64 = 3.0;
/// The usual scatter of the recording's decays: over this long, from falls of
/// this many dB, and what is taken for it (with this weight) before they come.
const YARD_TAU_S: f64 = 6.0;
const YARD_FALL_DB: (f64, f64) = (2.0, 7.0);
const YARD_START: f64 = 0.18;
const YARD_START_WEIGHT: f64 = 0.02;
const YARD_RANGE: (f64, f64) = (0.02, 0.45);
/// Scatter, in parts of the usual one, from which it is an echo.
const ECHO: (f64, f64) = (0.2, 0.8);
/// Less power than this is silence.
const SILENCE: f64 = 1e-13;
/// The tail's likeness: this low a percentile of this much of the past.
const MEMORY_S: f64 = 6.0;
const PERCENTILE: f64 = 0.15;
/// The tail's weight, in frames, before its likeness says anything.
const ENOUGH: f64 = 2.0;
const LIKENESS_TAU_S: f64 = 0.5;
const GAIN_TAU_S: f64 = 0.01;
/// The likeness a hall's tail has up here, which the stage aims at.
const TARGET: f64 = 0.0;
/// Where the stage begins.
const LOW_HZ: f64 = 300.0;
/// A gain this small is none.
const NOTHING: f64 = 1e-7;
/// The histogram of the likeness: −1..1 in this many steps, and the weight's unit.
const STEPS: usize = 400;
const UNIT: f64 = (1u32 << 24) as f64;
/// What was learnt of a track is good for its next chain this long, ms.
const CARRY_MS: u64 = 10_000;
/// The whole state is, this near to where it was read.
const CARRY_S: f64 = 8.0;
/// Handed on every this many frames.
const CARRY_FRAMES: u32 = 43;

/// What the stage may do: how much louder the tail (dB) and how much more of
/// its left/right difference at most (dB).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Amount {
    lift_db: f64,
    side_db: f64,
}

impl Amount {
    /// The steps of the slider.
    fn of(strength: i8) -> Amount {
        match strength.clamp(STRENGTH_MIN, STRENGTH_MAX) {
            -1 => Amount { lift_db: 2.0, side_db: 5.0 },
            0 => Amount { lift_db: 4.0, side_db: 8.0 },
            _ => Amount { lift_db: 8.0, side_db: 10.0 },
        }
    }

    fn is_nothing(&self) -> bool {
        self.lift_db == 0.0 && self.side_db == 0.0
    }
}

/// The step's name, as the interface and the file's tag have it.
pub fn strength_name(strength: i8) -> &'static str {
    match strength.clamp(STRENGTH_MIN, STRENGTH_MAX) {
        -1 => "Minimal",
        0 => "Normal",
        _ => "Strong",
    }
}

/// The step in a file's name rides on the stage's token, as Hybrid-Phase's:
/// "AMB" at Normal, "AMB-1", "AMB+1".
pub fn token(strength: i8) -> String {
    match strength.clamp(STRENGTH_MIN, STRENGTH_MAX) {
        0 => "AMB".into(),
        s => format!("AMB{:+}", s),
    }
}

/// Whether a token of a name is this stage's, at whatever strength.
pub fn is_token(t: &str) -> bool {
    matches!(t, "AMB" | "AMB-1" | "AMB+1")
}

/// The token with the strength that the stage's `why` tells, for a chain line.
pub fn token_told(why: &str) -> String {
    (STRENGTH_MIN..=STRENGTH_MAX).find(|&s| why.contains(&format!("{}: ", strength_name(s)))).map_or("AMB".into(), token)
}

/// What the badge and the chain say of the stage.
pub fn why(strength: i8) -> String {
    format!("{}: the recording's own echo, more different left and right and a little louder; nothing artificial added", strength_name(strength))
}

/// The line for a converted file's tag (`AURA_AMBIENCE`).
pub fn bake_tag(strength: i8) -> String {
    let a = Amount::of(strength);
    format!("{} lift {:.0} side {:.0}", strength_name(strength).to_lowercase(), a.lift_db, a.side_db)
}

/// One bin's smoothed quantities.
#[derive(Clone, Copy, Default)]
struct Cell {
    /// Power of both channels, and of the sum and the difference, halved.
    p: f64,
    mid: f64,
    side: f64,
    /// Power in bins that read as a clean pan.
    clean: f64,
}

/// A step of the smoothing. A broken sample must not stay, and a faded one not
/// grow slow.
fn go(v: &mut f64, to: f64, a: f64) {
    *v += a * (to - *v);
    if !v.is_finite() || v.abs() < 1e-40 {
        *v = 0.0;
    }
}

/// A bin with its two neighbours.
fn three(a: f64, b: f64, c: f64) -> f64 {
    (a + 2.0 * b + c) / 4.0
}

impl Cell {
    fn mix(a: Cell, b: Cell, c: Cell) -> Cell {
        Cell { p: three(a.p, b.p, c.p), mid: three(a.mid, b.mid, c.mid), side: three(a.side, b.side, c.side), clean: three(a.clean, b.clean, c.clean) }
    }

    fn go(&mut self, to: Cell, a: f64) {
        go(&mut self.p, to.p, a);
        go(&mut self.mid, to.mid, a);
        go(&mut self.side, to.side, a);
        go(&mut self.clean, to.clean, a);
    }
}

/// A bin of this frame: where it stands, as the cosine and sine of twice its
/// pan angle, and its weight in the place of the attack.
#[derive(Clone, Copy, Default)]
struct Angle {
    cos: f64,
    sin: f64,
    clean: bool,
    weight: f64,
}

/// The usual scatter of the recording's decays in one band: sum and weight.
#[derive(Clone, Copy, Default)]
struct Yard {
    sum: f64,
    weight: f64,
}

/// Where a bin lies between the bands' centres, and the stage's edges there.
#[derive(Clone, Copy)]
struct BinMap {
    a: usize,
    frac: f64,
    edge: f64,
}

/// The tail's likeness per band over the last `MEMORY_S`: a weighted
/// histogram, in whole numbers, so that what leaves is exactly what came.
#[derive(Clone)]
struct Memory {
    bands: usize,
    frames: usize,
    at: usize,
    /// (step, weight) of each band of each frame kept.
    ring: Vec<(u16, u32)>,
    hist: Vec<u64>,
    total: Vec<u64>,
}

impl Memory {
    fn new(bands: usize, frames: usize) -> Memory {
        Memory { bands, frames, at: 0, ring: vec![(0, 0); bands * frames], hist: vec![0; bands * STEPS], total: vec![0; bands] }
    }

    /// Band `b` of this frame: its likeness and weight (0..1).
    fn put(&mut self, b: usize, like: f64, weight: f64) {
        let slot = &mut self.ring[self.at * self.bands + b];
        let old = *slot;
        self.hist[b * STEPS + old.0 as usize] -= old.1 as u64;
        self.total[b] -= old.1 as u64;
        let step = (((like + 1.0) * 0.5 * STEPS as f64).max(0.0) as usize).min(STEPS - 1);
        *slot = (step as u16, (weight.clamp(0.0, 1.0) * UNIT) as u32);
        self.hist[b * STEPS + step] += slot.1 as u64;
        self.total[b] += slot.1 as u64;
    }

    fn step(&mut self) {
        self.at = (self.at + 1) % self.frames;
    }

    /// The low percentile of band `b`; 1 while there is too little to say.
    fn low(&self, b: usize) -> f64 {
        let total = self.total[b];
        if total as f64 <= ENOUGH * UNIT {
            return 1.0;
        }
        let want = PERCENTILE * total as f64;
        let mut sum = 0.0;
        for (i, &h) in self.hist[b * STEPS..(b + 1) * STEPS].iter().enumerate() {
            let h = h as f64;
            if h > 0.0 && sum + h >= want {
                return (i as f64 + (want - sum) / h) / STEPS as f64 * 2.0 - 1.0;
            }
            sum += h;
        }
        1.0
    }
}

/// What the stage knows of the track, for its next chain.
#[derive(Clone)]
struct State {
    cells: Vec<Cell>,
    peaks: Vec<f64>,
    peak_at: usize,
    peak_n: usize,
    memory: Memory,
    likeness: Vec<f64>,
    /// The place of the last attack in every bin, as `Angle` has it; its length
    /// is how sure it is.
    place: Vec<(f64, f64)>,
    scatter: Vec<f64>,
    yard: Vec<Yard>,
    /// How much of a bin's side is added.
    gain: Vec<f64>,
    started: bool,
}

/// The stage's arithmetic for one windowed frame.
struct Core {
    top: usize,
    edges: Vec<usize>,
    map: Vec<BinMap>,
    a_power: f64,
    a_place: f64,
    hold: f64,
    a_yard: f64,
    a_like: f64,
    a_gain: f64,
    peak_frames: usize,
    amount: Amount,
    l: Vec<C>,
    r: Vec<C>,
    raw: Vec<Cell>,
    angle: Vec<Angle>,
    /// Per bin of this frame: fall under its loudest (dB), blur, and the part
    /// of its power that is echo.
    fall: Vec<f64>,
    blur: Vec<f64>,
    echo: Vec<f64>,
    strayed: Vec<f64>,
    s: State,
}

impl Core {
    fn new(n: usize, rate: u32, hop: usize, amount: Amount) -> Core {
        let bin_hz = rate as f64 / n as f64;
        let hop_s = hop as f64 / rate as f64;
        let top = ((TOP_HZ / bin_hz).floor() as usize).min(n / 2 - 1);
        let edges = band_edges(bin_hz, top);
        let bands = edges.len() - 1;
        let centres: Vec<f64> = (0..bands).map(|b| 0.5 * (edges[b] + edges[b + 1] - 1) as f64 * bin_hz).collect();
        let map = (0..=top)
            .map(|k| {
                let hz = k as f64 * bin_hz;
                let (a, frac) = match centres.partition_point(|&c| c <= hz) {
                    0 => (0, 0.0),
                    a if a >= bands => (bands - 2, 1.0),
                    a => (a - 1, (hz - centres[a - 1]) / (centres[a] - centres[a - 1])),
                };
                let edge = smoothstep(LOW_HZ * 0.6, LOW_HZ * 1.4, hz) * (1.0 - smoothstep(18_000.0, 20_000.0, hz));
                BinMap { a, frac, edge }
            })
            .collect();
        let coef = |tau: f64| 1.0 - (-hop_s / tau).exp();
        let peak_frames = ((PEAK_S / hop_s) as usize).max(1);
        Core {
            top,
            edges,
            map,
            a_power: coef(POWER_TAU_S),
            a_place: coef(PLACE_TAU_S),
            hold: (-hop_s / HOLD_S).exp(),
            a_yard: coef(YARD_TAU_S),
            a_like: coef(LIKENESS_TAU_S),
            a_gain: coef(GAIN_TAU_S),
            peak_frames,
            amount,
            l: vec![C::new(0.0, 0.0); top + 1],
            r: vec![C::new(0.0, 0.0); top + 1],
            raw: vec![Cell::default(); top + 1],
            angle: vec![Angle::default(); top + 1],
            fall: vec![0.0; top + 1],
            blur: vec![0.0; top + 1],
            echo: vec![0.0; top + 1],
            strayed: vec![0.0; top + 1],
            s: State {
                cells: vec![Cell::default(); top + 1],
                peaks: vec![0.0; (top + 1) * peak_frames],
                peak_at: 0,
                peak_n: 0,
                memory: Memory::new(bands, ((MEMORY_S / hop_s) as usize).max(1)),
                likeness: vec![1.0; bands],
                place: vec![(0.0, 0.0); top + 1],
                scatter: vec![0.0; top + 1],
                yard: vec![Yard::default(); bands],
                gain: vec![0.0; top + 1],
                started: false,
            },
        }
    }

    /// `z`, the transform of a windowed frame of L + jR, becomes the transform
    /// of what the stage adds to it; false when it adds nothing.
    fn frame(&mut self, z: &mut [C]) -> bool {
        let n = z.len();
        let half_j = C::new(0.0, -0.5);
        let lean = 12f64.to_radians().tan();
        for k in 1..=self.top {
            let (a, b) = (z[k], z[n - k].conj());
            let (l, r) = ((a + b) * 0.5, (a - b) * half_j);
            (self.l[k], self.r[k]) = (l, r);
            let (ll, rr, x) = (l.norm_sqr(), r.norm_sqr(), l * r.conj());
            let p = ll + rr + 1e-16;
            let clean = x.im.abs() < lean * x.re || ll.min(rr) < 0.03 * p;
            self.raw[k] = Cell { p, mid: 0.5 * (l + r).norm_sqr(), side: 0.5 * (l - r).norm_sqr(), clean: if clean { p } else { 0.0 } };
            let (cos, sin) = if ll + rr > 0.0 { ((ll - rr) / (ll + rr), 2.0 * (ll * rr).sqrt().copysign(x.re) / (ll + rr)) } else { (1.0, 0.0) };
            self.angle[k] = Angle { cos, sin, clean, weight: 0.0 };
        }
        self.powers();
        self.stray();
        self.find();
        self.likeness();
        self.gains();
        let j = C::new(0.0, 1.0);
        let mut any = false;
        z.fill(C::new(0.0, 0.0));
        for k in 1..=self.top {
            let g = self.s.gain[k];
            if g == 0.0 {
                continue;
            }
            any = true;
            // As much to the left as is taken from the right.
            let d = (self.l[k] - self.r[k]) * (0.5 * g);
            z[k] = d - j * d;
            z[n - k] = d.conj() - j * d.conj();
        }
        any
    }

    /// The smoothed powers, and how far every bin fell under its loudest.
    fn powers(&mut self) {
        let top = self.top;
        let a = if self.s.started { self.a_power } else { 1.0 };
        let row = self.s.peak_at * (top + 1);
        self.s.peak_at = (self.s.peak_at + 1) % self.peak_frames;
        self.s.peak_n = (self.s.peak_n + 1).min(self.peak_frames);
        for k in 1..=top {
            let to = Cell::mix(self.raw[(k - 1).max(1)], self.raw[k], self.raw[(k + 1).min(top)]);
            self.s.cells[k].go(to, a);
            self.s.peaks[row + k] = self.s.cells[k].p + 1e-16;
        }
        // The loudest of the kept frames, row by row.
        self.fall.fill(0.0);
        for peaks in self.s.peaks.chunks_exact(top + 1).take(self.s.peak_n) {
            for (m, &p) in self.fall.iter_mut().zip(peaks) {
                *m = m.max(p);
            }
        }
        for k in 1..=top {
            let c = self.s.cells[k];
            let p = c.p + 1e-16;
            self.fall[k] = if p > SILENCE { 10.0 * (self.fall[k] / p).log10() } else { 0.0 };
            self.blur[k] = smoothstep(0.1, 0.6, 1.0 - c.clean / p);
            let on = self.angle[k].clean && p > SILENCE;
            self.angle[k].weight = if on { ((1.0 - smoothstep(ATTACK_DB.0, ATTACK_DB.1, self.fall[k])) * self.raw[k].p / p).min(2.0) } else { 0.0 };
        }
    }

    /// The place of every bin's last attack, and how far the bin strays from it.
    fn stray(&mut self) {
        let top = self.top;
        let a = if self.s.started { self.a_power } else { 1.0 };
        self.s.started = true;
        for k in 1..=top {
            let (x, y, z) = (self.angle[(k - 1).max(1)], self.angle[k], self.angle[(k + 1).min(top)]);
            let weight = three(x.weight, y.weight, z.weight);
            let cos = three(x.weight * x.cos, y.weight * y.cos, z.weight * z.cos);
            let sin = three(x.weight * x.sin, y.weight * y.sin, z.weight * z.sin);
            let keep = 1.0 - (self.a_place * weight).min(1.0);
            let f = |v: f64, to: f64| {
                let v = (v * keep + self.a_place * to) * self.hold;
                if v.is_finite() && v.abs() > 1e-40 { v } else { 0.0 }
            };
            let was = self.s.place[k];
            let place = (f(was.0, cos), f(was.1, sin));
            self.s.place[k] = place;
            // sin² of the angle between the two; no attack yet, nothing strays.
            let sure = place.0.hypot(place.1);
            let off = if sure > 1e-12 { 0.5 * (1.0 - (y.cos * place.0 + y.sin * place.1) / sure) } else { 0.0 };
            self.strayed[k] = self.raw[k].p * off.clamp(0.0, 1.0);
        }
        for k in 1..=top {
            let to = three(self.strayed[(k - 1).max(1)], self.strayed[k], self.strayed[(k + 1).min(top)]);
            go(&mut self.s.scatter[k], to, a);
        }
    }

    fn gate(&self, k: usize) -> f64 {
        smoothstep(FALL_DB.0, FALL_DB.1, self.fall[k])
    }

    /// The part of every bin that is echo, by its scatter against the usual one
    /// of the recording's decays, and the tail's likeness of every band into the
    /// memory.
    fn find(&mut self) {
        let bands = self.edges.len() - 1;
        for (b, e) in self.edges.windows(2).enumerate() {
            let (mut sum, mut weight) = (0.0, 0.0);
            for k in e[0]..e[1] {
                let w = smoothstep(YARD_FALL_DB.0, YARD_FALL_DB.1, self.fall[k]) * self.blur[k];
                sum += w * self.s.scatter[k] / (self.s.cells[k].p + 1e-16);
                weight += w;
            }
            let bins = (e[1] - e[0]) as f64;
            go(&mut self.s.yard[b].sum, sum / bins, self.a_yard);
            go(&mut self.s.yard[b].weight, weight / bins, self.a_yard);
        }
        let mut each = [0.0f64; 64];
        for (v, y) in each.iter_mut().zip(&self.s.yard) {
            *v = (y.sum + YARD_START * YARD_START_WEIGHT) / (y.weight + YARD_START_WEIGHT);
        }
        let mut usual = [0.0f64; 64];
        for (b, v) in usual.iter_mut().enumerate().take(bands) {
            let near = &each[b.saturating_sub(2)..(b + 3).min(bands)];
            *v = (near.iter().sum::<f64>() / near.len() as f64).clamp(YARD_RANGE.0, YARD_RANGE.1);
        }
        for (b, e) in self.edges.windows(2).enumerate() {
            let (mut weight, mut power, mut centre) = (0.0, 0.0, 0.0);
            for k in e[0]..e[1] {
                let (m, c) = (self.map[k], self.s.cells[k]);
                let p = c.p + 1e-16;
                let yard = usual[m.a] * (1.0 - m.frac) + usual[m.a + 1] * m.frac;
                let echo = smoothstep(ECHO.0, ECHO.1, self.s.scatter[k] / p / yard) * self.blur[k];
                self.echo[k] = echo;
                let w = self.gate(k) * self.blur[k] * echo;
                weight += w;
                power += w * p;
                centre += w * (c.mid - c.side);
            }
            let bins = (e[1] - e[0]) as f64;
            self.s.memory.put(b, centre / bins / (power / bins + 1e-20), weight / bins);
        }
        self.s.memory.step();
    }

    /// The tail's likeness, over five bands and half a second.
    fn likeness(&mut self) {
        let bands = self.edges.len() - 1;
        // Few enough to keep on the stack: one per ERB up to 20 kHz.
        let mut low = [1.0f64; 64];
        for (b, v) in low.iter_mut().enumerate().take(bands) {
            *v = self.s.memory.low(b).clamp(-0.5, 1.0);
        }
        for b in 0..bands {
            let near = &low[b.saturating_sub(2)..(b + 3).min(bands)];
            let mean = near.iter().sum::<f64>() / near.len() as f64;
            self.s.likeness[b] += self.a_like * (mean - self.s.likeness[b]);
        }
    }

    /// How much of every bin's side is added.
    fn gains(&mut self) {
        let side_max = 10f64.powf(self.amount.side_db / 20.0);
        let lift = 10f64.powf(self.amount.lift_db / 20.0);
        for k in 1..=self.top {
            let m = self.map[k];
            let cell = self.s.cells[k];
            let mut to = 0.0;
            let open = m.edge * self.gate(k);
            if open > 0.0 && self.echo[k] > 0.0 {
                let c = self.s.likeness[m.a] * (1.0 - m.frac) + self.s.likeness[m.a + 1] * m.frac;
                let wider = ((1.0 - c.min(TARGET)) / (1.0 - c).max(1e-3)).sqrt().min(side_max);
                // The echo's own side, as alike as this recording's tails are.
                let share = (self.echo[k] * cell.p * (1.0 - c) * 0.5 / (cell.side + 1e-16)).clamp(0.0, 1.0);
                to = open * (1.0 - smoothstep(0.9, 0.98, c)) * share * (lift * wider - 1.0);
            }
            let g = &mut self.s.gain[k];
            *g += self.a_gain * (to - *g);
            if !(g.abs() >= NOTHING) {
                *g = 0.0;
            }
        }
    }
}

/// What a chain learnt of its track, for the next one (the quick chain's full
/// one, a change of the rack, a seek): the music goes on with the tail known.
struct Carry {
    chain: u64,
    rate: u32,
    total: u64,
    at_s: f64,
    ms: u64,
    state: State,
}

type Shared = Arc<Mutex<Option<Carry>>>;

/// The player's one.
fn shared() -> Shared {
    static S: OnceLock<Shared> = OnceLock::new();
    S.get_or_init(Default::default).clone()
}

static NEXT_CHAIN: AtomicU64 = AtomicU64::new(1);

pub struct AmbienceStage {
    up: Box<dyn Stage>,
    total: u64,
    rate: u32,
    n: usize,
    hop: usize,
    fft: Arc<dyn Fft<f64>>,
    ifft: Arc<dyn Fft<f64>>,
    scratch: Vec<C>,
    win: Vec<f64>,
    buf: Vec<C>,
    core: Core,
    /// The input and what is added to it, over absolute indices `base ..`.
    base: i64,
    dry_l: Vec<f64>,
    dry_r: Vec<f64>,
    add_l: Vec<f64>,
    add_r: Vec<f64>,
    filled: i64,
    /// Start of the next frame: indices below it are final.
    next_frame: i64,
    pos: u64,
    frames: u32,
    looked: bool,
    id: u64,
    /// None in the converter: a file goes by its own samples alone.
    carry: Option<Shared>,
}

impl AmbienceStage {
    /// Input the stage needs before output index `start`.
    pub fn history(rate: u32, start: u64) -> u64 {
        let n = frame_len(rate);
        start.min((n - n / 4) as u64)
    }

    /// The player's stage at `strength` (−1, 0, +1). `up` must be positioned
    /// at `start − history(rate, start)`.
    pub fn new(up: Box<dyn Stage>, rate: u32, start: u64, strength: i8) -> AmbienceStage {
        Self::with(up, rate, start, Amount::of(strength), Some(shared()))
    }

    fn with(up: Box<dyn Stage>, rate: u32, start: u64, amount: Amount, carry: Option<Shared>) -> AmbienceStage {
        let n = frame_len(rate);
        let hop = n / 4;
        debug_assert_eq!(up.position(), start - Self::history(rate, start));
        let mut planner = FftPlanner::<f64>::new();
        let fft = planner.plan_fft_forward(n);
        let ifft = planner.plan_fft_inverse(n);
        let scratch = vec![C::new(0.0, 0.0); fft.get_inplace_scratch_len().max(ifft.get_inplace_scratch_len())];
        let at = up.position() as i64;
        AmbienceStage {
            total: up.total(),
            up,
            rate,
            n,
            hop,
            fft,
            ifft,
            scratch,
            // √Hann both ways: the two together sum to 2 at a quarter hop.
            win: (0..n).map(|i| (PI * i as f64 / n as f64).sin()).collect(),
            buf: vec![C::new(0.0, 0.0); n],
            core: Core::new(n, rate, hop, amount),
            base: at,
            dry_l: Vec::new(),
            dry_r: Vec::new(),
            add_l: Vec::new(),
            add_r: Vec::new(),
            filled: at,
            next_frame: start as i64 - (n - hop) as i64,
            pos: start,
            frames: 0,
            looked: false,
            id: NEXT_CHAIN.fetch_add(1, Ordering::Relaxed),
            carry,
        }
    }

    /// Goes on from what the track's last chain learnt: all of it near to
    /// where that one was, the tail's likeness alone after a far seek. Never
    /// at a track's start: there every play of it, and a file made of it,
    /// goes by the same samples.
    fn take_over(&mut self) {
        self.looked = true;
        if self.pos == 0 {
            return;
        }
        let at_s = self.pos as f64 / self.rate as f64;
        let Some(carry) = &self.carry else { return };
        let held = carry.lock().unwrap();
        let Some(c) = held.as_ref() else { return };
        if c.chain == self.id || c.rate != self.rate || c.total != self.total || now_ms().saturating_sub(c.ms) >= CARRY_MS {
            return;
        }
        if (c.at_s - at_s).abs() < CARRY_S {
            self.core.s = c.state.clone();
        } else {
            self.core.s.memory = c.state.memory.clone();
            self.core.s.likeness.clone_from(&c.state.likeness);
            self.core.s.yard.clone_from(&c.state.yard);
        }
    }

    fn hand_on(&mut self, at: i64) {
        let Some(carry) = &self.carry else { return };
        let c = Carry {
            chain: self.id,
            rate: self.rate,
            total: self.total,
            at_s: at.max(0) as f64 / self.rate as f64,
            ms: now_ms(),
            state: self.core.s.clone(),
        };
        if let Ok(mut h) = carry.try_lock() {
            *h = Some(c);
        };
    }

    fn do_frame(&mut self) {
        let (n, start) = (self.n, self.next_frame);
        let to = start + n as i64;
        let need = (to - self.base).max(0) as usize;
        if self.filled < to {
            let at = (self.filled - self.base) as usize;
            self.dry_l.resize(need, 0.0);
            self.dry_r.resize(need, 0.0);
            self.up.read(&mut self.dry_l[at..need], &mut self.dry_r[at..need]);
            self.filled = to;
        }
        if self.add_l.len() < need {
            self.add_l.resize(need, 0.0);
            self.add_r.resize(need, 0.0);
        }
        let first = (self.base - start).clamp(0, n as i64) as usize;
        self.buf[..first].fill(C::new(0.0, 0.0));
        for i in first..n {
            let t = (start + i as i64 - self.base) as usize;
            self.buf[i] = C::new(self.dry_l[t], self.dry_r[t]) * self.win[i];
        }
        self.fft.process_with_scratch(&mut self.buf, &mut self.scratch);
        // Zero on both is the recording, to the bit.
        if !self.core.amount.is_nothing() && self.core.frame(&mut self.buf) {
            self.ifft.process_with_scratch(&mut self.buf, &mut self.scratch);
            let norm = 0.5 / n as f64;
            for i in first..n {
                let t = (start + i as i64 - self.base) as usize;
                let w = self.win[i] * norm;
                self.add_l[t] += self.buf[i].re * w;
                self.add_r[t] += self.buf[i].im * w;
            }
        }
        self.next_frame += self.hop as i64;
        self.frames = self.frames.wrapping_add(1);
        if self.frames % CARRY_FRAMES == 0 {
            self.hand_on(start + (n / 2) as i64);
        }
    }
}

impl Stage for AmbienceStage {
    fn is_gpu_failed(&self) -> bool {
        self.up.is_gpu_failed()
    }

    fn read(&mut self, out_l: &mut [f64], out_r: &mut [f64]) -> usize {
        if !self.looked {
            self.take_over();
        }
        let n = out_l.len();
        let mut done = 0;
        while done < n {
            if self.pos >= self.total {
                out_l[done..].fill(0.0);
                out_r[done..].fill(0.0);
                break;
            }
            let at = self.pos as i64;
            if at >= self.next_frame {
                self.do_frame();
                continue;
            }
            let take = ((self.next_frame - at) as usize).min(n - done).min((self.total - self.pos).min(usize::MAX as u64) as usize);
            let q = (at - self.base) as usize;
            for i in 0..take {
                // Nothing added leaves the sample as it is, a −0 too.
                let (a, b) = (self.add_l[q + i], self.add_r[q + i]);
                out_l[done + i] = if a == 0.0 { self.dry_l[q + i] } else { self.dry_l[q + i] + a };
                out_r[done + i] = if b == 0.0 { self.dry_r[q + i] } else { self.dry_r[q + i] + b };
            }
            done += take;
            self.pos += take as u64;
            // What nothing reads again: below the next frame and the output.
            let keep = (self.pos as i64).min(self.next_frame);
            if keep - self.base > 1 << 18 {
                let drop = (keep - self.base) as usize;
                for v in [&mut self.dry_l, &mut self.dry_r, &mut self.add_l, &mut self.add_r] {
                    v.drain(..drop.min(v.len()));
                }
                self.base += drop as i64;
            }
        }
        done
    }

    fn position(&self) -> u64 {
        self.pos
    }

    fn total(&self) -> u64 {
        self.total
    }
}

// ─────────────────────────── baked into a file ───────────────────────────

/// The player's stage run by the converter, pushed in chunks as Cue
/// Consistency's is: the same arithmetic as live from the track's start.
pub struct AmbienceStream {
    stage: AmbienceStage,
    feed: Arc<Mutex<Feed>>,
    pushed: u64,
    total: u64,
    margin: u64,
    out_l: Vec<f64>,
    out_r: Vec<f64>,
}

impl AmbienceStream {
    /// `total` frames will be pushed, at `rate`.
    pub fn new(rate: u32, total: u64, strength: i8) -> AmbienceStream {
        Self::with(rate, total, Amount::of(strength))
    }

    fn with(rate: u32, total: u64, amount: Amount) -> AmbienceStream {
        let feed = Arc::new(Mutex::new(Feed::new(total)));
        let stage = AmbienceStage::with(Box::new(FeedStage(feed.clone())), rate, 0, amount, None);
        AmbienceStream { stage, feed, pushed: 0, total, margin: 2 * frame_len(rate) as u64, out_l: Vec::new(), out_r: Vec::new() }
    }

    pub fn push(&mut self, l: &[f64], r: &[f64], emit: &mut dyn FnMut(&[f64], &[f64]) -> Result<(), String>) -> Result<(), String> {
        let n = l.len().min(r.len());
        self.feed.lock().unwrap().push(&l[..n], &r[..n]);
        self.pushed += n as u64;
        let ready = if self.pushed >= self.total { self.total } else { self.pushed.saturating_sub(self.margin) };
        self.drain(ready, emit)
    }

    /// Everything still owed. Exactly `total` frames must have been pushed.
    pub fn finish(mut self, emit: &mut dyn FnMut(&[f64], &[f64]) -> Result<(), String>) -> Result<(), String> {
        if self.pushed != self.total {
            return Err(format!("AMB: {} frames pushed, {} expected", self.pushed, self.total));
        }
        self.drain(self.total, emit)
    }

    fn drain(&mut self, to: u64, emit: &mut dyn FnMut(&[f64], &[f64]) -> Result<(), String>) -> Result<(), String> {
        const CHUNK: u64 = 1 << 15;
        while self.stage.position() < to {
            let k = (to - self.stage.position()).min(CHUNK) as usize;
            self.out_l.resize(k, 0.0);
            self.out_r.resize(k, 0.0);
            self.stage.read(&mut self.out_l[..k], &mut self.out_r[..k]);
            if self.feed.lock().unwrap().starved() {
                return Err("AMB: the stage read past what was pushed".to_string());
            }
            emit(&self.out_l[..k], &self.out_r[..k])?;
        }
        Ok(())
    }
}

/// The stage over a whole track in RAM, in place.
pub fn bake_in_place(l: &mut Vec<f64>, r: &mut Vec<f64>, rate: u32, strength: i8) -> Result<(), String> {
    let n = l.len().min(r.len());
    let mut s = AmbienceStream::new(rate, n as u64, strength);
    let (mut ol, mut or) = (Vec::with_capacity(n), Vec::with_capacity(n));
    let mut emit = |a: &[f64], b: &[f64]| {
        ol.extend_from_slice(a);
        or.extend_from_slice(b);
        Ok(())
    };
    for (a, b) in l[..n].chunks(1 << 16).zip(r[..n].chunks(1 << 16)) {
        s.push(a, b, &mut emit)?;
    }
    s.finish(&mut emit)?;
    if ol.len() != n {
        return Err(format!("AMB: {} frames out, {} in", ol.len(), n));
    }
    *l = ol;
    *r = or;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 44_100;
    const NORMAL: i8 = 0;
    const STRONG: i8 = 1;
    type Pair = (Vec<f64>, Vec<f64>);

    struct Mem {
        x: Pair,
        pos: u64,
    }

    impl Stage for Mem {
        fn read(&mut self, out_l: &mut [f64], out_r: &mut [f64]) -> usize {
            for i in 0..out_l.len() {
                let p = self.pos as usize + i;
                out_l[i] = self.x.0.get(p).copied().unwrap_or(0.0);
                out_r[i] = self.x.1.get(p).copied().unwrap_or(0.0);
            }
            self.pos += out_l.len() as u64;
            out_l.len()
        }
        fn position(&self) -> u64 {
            self.pos
        }
        fn total(&self) -> u64 {
            self.x.0.len() as u64
        }
    }

    fn noise(n: usize, seed: u64) -> Vec<f64> {
        let mut s = seed.wrapping_mul(0x9E37_79B9).wrapping_add(0x1234_5678_9ABC_DEF1);
        (0..n)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                (s >> 11) as f64 / (1u64 << 52) as f64 - 1.0
            })
            .collect()
    }

    fn run_with(x: &Pair, rate: u32, amount: Amount, start: u64, chunk: usize, carry: Option<Shared>) -> Pair {
        let mem = Mem { x: x.clone(), pos: start - AmbienceStage::history(rate, start) };
        let mut st = AmbienceStage::with(Box::new(mem), rate, start, amount, carry);
        let n = x.0.len() - start as usize;
        let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
        for (a, b) in l.chunks_mut(chunk).zip(r.chunks_mut(chunk)) {
            st.read(a, b);
        }
        (l, r)
    }

    fn run(x: &Pair, strength: i8) -> Pair {
        run_with(x, RATE, Amount::of(strength), 0, 4096, None)
    }

    fn same(a: &[f64], b: &[f64]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
    }

    fn power(x: &Pair, from: usize, to: usize) -> f64 {
        x.0[from..to].iter().chain(&x.1[from..to]).map(|v| v * v).sum()
    }

    fn minus(a: &Pair, b: &Pair) -> Pair {
        let f = |x: &[f64], y: &[f64]| x.iter().zip(y).map(|(p, q)| p - q).collect();
        (f(&a.0, &b.0), f(&a.1, &b.1))
    }

    fn plus(a: &Pair, b: &Pair) -> Pair {
        let f = |x: &[f64], y: &[f64]| x.iter().zip(y).map(|(p, q)| p + q).collect();
        (f(&a.0, &b.0), f(&a.1, &b.1))
    }

    fn db(x: f64) -> f64 {
        10.0 * (x + 1e-300).log10()
    }

    /// Hits of a drum, a little right of the centre, every half second: 40 ms
    /// each. With them a room: noise falling 60 dB in `rt` seconds, as alike
    /// in the two channels as `like`, `level` under the hits' peak.
    fn drum_in_a_room(secs: usize, rt: f64, like: f64, level: f64) -> (Pair, Pair) {
        let n = secs * RATE as usize;
        let (src, a, b) = (noise(n, 1), noise(n, 2), noise(n, 3));
        let every = RATE as usize / 2;
        let (km, ks) = (((1.0 + like) / 2.0).sqrt(), ((1.0 - like) / 2.0).sqrt());
        let mut dry = (vec![0.0; n], vec![0.0; n]);
        let mut wet = (vec![0.0; n], vec![0.0; n]);
        for i in 0..n {
            let t = (i % every) as f64 / RATE as f64;
            if t < 0.04 {
                let v = 0.5 * src[i] * (-t * 60.0).exp();
                (dry.0[i], dry.1[i]) = (v * 0.64, v * 0.77);
            }
            // The tails of the hits before, added up as their power is.
            let e = level * 10f64.powf(-3.0 * t / rt);
            (wet.0[i], wet.1[i]) = (e * (km * a[i] + ks * b[i]), e * (km * a[i] - ks * b[i]));
        }
        (dry, wet)
    }

    /// Likeness and level of the falling part of the hits, over 500 Hz–4 kHz.
    fn tail(x: &Pair) -> (f64, f64) {
        let n = 4096;
        let fft = FftPlanner::<f64>::new().plan_fft_forward(n);
        let (mut lr, mut ll, mut rr) = (0.0, 0.0, 0.0);
        let every = RATE as usize / 2;
        let mut at = 8 * every + 8_000;
        while at + n < x.0.len() {
            let t = |v: &[f64]| {
                let mut z: Vec<C> = (0..n).map(|i| C::new(v[at + i] * (PI * i as f64 / n as f64).sin(), 0.0)).collect();
                fft.process(&mut z);
                z
            };
            let (a, b) = (t(&x.0), t(&x.1));
            for k in 500 * n / RATE as usize..4000 * n / RATE as usize {
                lr += (a[k] * b[k].conj()).re;
                ll += a[k].norm_sqr();
                rr += b[k].norm_sqr();
            }
            at += every;
        }
        (lr / (ll * rr).sqrt(), db(ll + rr))
    }

    /// The reverberation grows more different in the channels and a little
    /// louder, Strong more than Normal; an echo already as a hall's is not
    /// pushed further apart than the lift does.
    #[test]
    fn a_tail_grows_wider_and_a_little_louder() {
        let (dry, wet) = drum_in_a_room(14, 1.2, 0.64, 0.05);
        let x = plus(&dry, &wet);
        let (c0, e0) = tail(&x);
        let mut was = (c0, e0);
        for strength in [-1, NORMAL, STRONG] {
            let (c, e) = tail(&run(&x, strength));
            println!("{}: likeness {c0:.2} -> {c:.2}, level {:+.2} dB", strength_name(strength), e - e0);
            assert!(c < was.0 - 0.03 && e > was.1, "{strength}: {c} after {}, {e} after {}", was.0, was.1);
            assert!(e - e0 < 8.0);
            was = (c, e);
        }
        assert!((c0 - 0.64).abs() < 0.08, "{c0}");
    }

    /// What is heard of the instrument itself: the hits' 40 ms.
    #[test]
    fn the_direct_sound_stays() {
        let (dry, wet) = drum_in_a_room(14, 1.2, 0.64, 0.02);
        let x = plus(&dry, &wet);
        let y = run(&x, NORMAL);
        let d = minus(&y, &x);
        let every = RATE as usize / 2;
        let (mut changed, mut all) = (0.0, 0.0);
        for hit in 8..26 {
            changed += power(&d, hit * every, hit * every + 1764);
            all += power(&x, hit * every, hit * every + 1764);
        }
        println!("direct sound changed by {:.1} dB", db(changed / all));
        assert!(db(changed / all) < -29.0, "{:.1} dB", db(changed / all));
    }

    #[test]
    fn mono_silence_and_zero_pass_bit_for_bit() {
        let (dry, wet) = drum_in_a_room(8, 1.2, 0.64, 0.05);
        let x = plus(&dry, &wet);
        let mono = (x.0.clone(), x.0.clone());
        let y = run(&mono, STRONG);
        assert!(same(&y.0, &mono.0) && same(&y.1, &mono.1), "mono");
        let quiet = (vec![-0.0; 90_000], vec![0.0; 90_000]);
        let y = run(&quiet, STRONG);
        assert!(same(&y.0, &quiet.0) && same(&y.1, &quiet.1), "silence");
        let y = run_with(&x, RATE, Amount { lift_db: 0.0, side_db: 0.0 }, 0, 4096, None);
        assert!(same(&y.0, &x.0) && same(&y.1, &x.1), "zero");
    }

    /// Held notes at two places, no reverberation: nothing falls. Notes whose
    /// partials beat do fall, by the beat, and a fall with no single place reads
    /// as a tail: changed as much as by the model the engine was made from.
    #[test]
    fn held_notes_stay() {
        let n = 8 * RATE as usize;
        let tone = |hz: f64| -> Vec<f64> {
            (0..n).map(|i| (1..8).map(|h| (2.0 * PI * hz * h as f64 * i as f64 / RATE as f64 + h as f64).sin() / h as f64).sum::<f64>() * 0.1).collect()
        };
        let changed = |hz: f64, strength: i8| {
            let (a, b) = (tone(220.0), tone(hz));
            let x: Pair = ((0..n).map(|i| 0.9 * a[i] + 0.7 * b[i]).collect(), (0..n).map(|i| 0.4 * a[i] + 0.7 * b[i]).collect());
            // To the end less a frame: what ends falls.
            let (y, to) = (run(&x, strength), n - 8192);
            db(power(&minus(&y, &x), 0, to) / power(&x, 0, to))
        };
        assert!(changed(330.0, STRONG) < -90.0);
        for (strength, model) in [(NORMAL, -31.5), (STRONG, -24.7)] {
            let beating = changed(331.0, strength);
            println!("beating notes, {}: {beating:.1} dB", strength_name(strength));
            assert!((beating - model).abs() < 0.5, "{beating:.1} dB");
        }
    }

    /// Two sources by turns with no echo: the place follows the one that plays,
    /// and little of either is added.
    #[test]
    fn two_sources_taking_turns_do_not_flutter() {
        let n = 8 * RATE as usize;
        let (a, b) = (noise(n, 5), noise(n, 6));
        // Every 60 ms the other one plays, hard to one side of the middle each.
        let x: Pair = (0..n)
            .map(|i| if (i / 2646) % 2 == 0 { (0.3 * a[i], 0.1 * a[i]) } else { (0.1 * b[i], 0.3 * b[i]) })
            .unzip();
        for strength in [NORMAL, STRONG] {
            let d = minus(&run(&x, strength), &x);
            let level = db(power(&d, RATE as usize, n - 8192) / power(&x, RATE as usize, n - 8192));
            // Against the same sources, what the stage adds between 10 ms pieces.
            let peak = d.0.iter().chain(&d.1).fold(0.0f64, |m, v| m.max(v.abs()));
            println!("taking turns, {}: {level:.1} dB added, peak {:.1} dB", strength_name(strength), 2.0 * db(peak));
            assert!(level < -12.0 && peak < 0.3, "{level:.1} dB, {peak}");
        }
    }

    /// As much goes to the left as is taken from the right: the sum of the
    /// channels, what a mono speaker plays, does not change.
    #[test]
    fn the_sum_of_the_channels_stays() {
        let (dry, wet) = drum_in_a_room(8, 1.2, 0.64, 0.05);
        let x = plus(&dry, &wet);
        for strength in [-1, NORMAL, STRONG] {
            let y = run(&x, strength);
            let d = minus(&y, &x);
            let sum: f64 = d.0.iter().zip(&d.1).map(|(a, b)| (a + b) * (a + b)).sum();
            assert!(power(&d, 0, d.0.len()) > 0.0 && db(sum / power(&x, 0, x.0.len())) < -250.0);
        }
    }

    /// The channels swapped give the same, swapped: no side is preferred.
    #[test]
    fn left_and_right_are_treated_alike() {
        let (dry, wet) = drum_in_a_room(8, 1.2, 0.64, 0.05);
        let x = plus(&dry, &wet);
        let y = run(&x, NORMAL);
        let (r, l) = run(&(x.1.clone(), x.0.clone()), NORMAL);
        assert!(db(power(&minus(&(l, r), &y), 0, y.0.len()) / power(&minus(&y, &x), 0, y.0.len())) < -150.0);
    }

    /// A broken sample does not stay in the stage.
    #[test]
    fn a_broken_sample_does_not_stay() {
        let (dry, wet) = drum_in_a_room(8, 1.2, 0.64, 0.05);
        let mut x = plus(&dry, &wet);
        x.0[100_000] = f64::NAN;
        let y = run(&x, NORMAL);
        assert!(y.0[110_000..].iter().chain(&y.1[110_000..]).all(|v| v.is_finite()));
    }

    /// The converter's stream, pushed in uneven chunks, gives the live
    /// stage's samples bit for bit; so does the whole track in RAM, and the
    /// size of the reads changes nothing.
    #[test]
    fn a_baked_track_is_the_live_stage_bit_for_bit() {
        let (dry, wet) = drum_in_a_room(6, 1.2, 0.64, 0.05);
        let x = plus(&dry, &wet);
        for rate in [44_100, 96_000] {
            let live = run_with(&x, rate, Amount::of(NORMAL), 0, 333, None);
            assert!(!same(&live.0, &x.0), "the stage did nothing");
            let mut s = AmbienceStream::new(rate, x.0.len() as u64, NORMAL);
            let (mut l, mut r) = (Vec::new(), Vec::new());
            let mut emit = |a: &[f64], b: &[f64]| {
                l.extend_from_slice(a);
                r.extend_from_slice(b);
                Ok(())
            };
            let (mut at, mut k) = (0, 0);
            while at < x.0.len() {
                let take = [1usize, 4096, 333, 70_000, 12_345][k % 5].min(x.0.len() - at);
                s.push(&x.0[at..at + take], &x.1[at..at + take], &mut emit).unwrap();
                at += take;
                k += 1;
            }
            s.finish(&mut emit).unwrap();
            assert!(same(&l, &live.0) && same(&r, &live.1), "stream, {rate}");
            let (mut l, mut r) = x.clone();
            bake_in_place(&mut l, &mut r, rate, NORMAL).unwrap();
            assert!(same(&l, &live.0) && same(&r, &live.1), "in RAM, {rate}");
        }
    }

    /// A chain that starts later (a seek, a new strength) goes on with the
    /// tail the last one knew: soon the same sound as the one played through,
    /// at no moment a jump, and aligned to the sample.
    #[test]
    fn a_later_chain_goes_on_without_a_jump() {
        let (dry, wet) = drum_in_a_room(14, 1.2, 0.64, 0.05);
        let x = plus(&dry, &wet);
        let carry: Shared = Default::default();
        let whole = run(&x, NORMAL);
        // The chain before, heard up to 10 s.
        let head: Pair = (x.0[..441_000].to_vec(), x.1[..441_000].to_vec());
        let _ = run_with(&head, RATE, Amount::of(NORMAL), 0, 4096, Some(carry.clone()));
        if let Some(c) = carry.lock().unwrap().as_mut() {
            c.total = x.0.len() as u64;
        }
        let start = 441_000u64;
        let stronger: Shared = Arc::new(Mutex::new(carry.lock().unwrap().as_ref().map(|c| Carry { state: c.state.clone(), ..*c })));
        let on = run_with(&x, RATE, Amount::of(NORMAL), start, 4096, Some(carry));
        let cold = run_with(&x, RATE, Amount::of(NORMAL), start, 4096, None);
        let after = |p: &Pair| (p.0[start as usize..].to_vec(), p.1[start as usize..].to_vec());
        let (w, d) = (after(&whole), after(&x));
        let did = power(&minus(&w, &d), 0, 88_200);
        let off = |y: &Pair| power(&minus(y, &w), 0, 88_200) / did;
        println!("of what the stage does, off after a start with the tail known {:.1} dB, cold {:.1} dB", db(off(&on)), db(off(&cold)));
        assert!(off(&on) < 0.1 && off(&on) < off(&cold));
        // What is added comes smoothly: no step between two samples larger
        // than in the track played through.
        let step = |y: &Pair, d: &Pair| {
            let a = minus(y, d);
            a.0.windows(2).chain(a.1.windows(2)).map(|v| (v[1] - v[0]).abs()).fold(0.0, f64::max)
        };
        let most = 1.2 * step(&whole, &x);
        assert!(step(&on, &d) <= most);
        // Cold, the tail is learnt anew and later sounds differ; its start does
        // not jump.
        let head = |p: &Pair| (p.0[..11_025].to_vec(), p.1[..11_025].to_vec());
        assert!(step(&head(&cold), &head(&d)) <= most);
        // Another strength goes on from what this one had.
        let strong = run_with(&x, RATE, Amount::of(STRONG), start, 4096, Some(stronger));
        assert!(step(&strong, &d) <= 1.2 * step(&run(&x, STRONG), &x));
        // The very first samples: nothing starts with a jump.
        assert!((on.0[0] - d.0[0]).abs() < 0.01);
    }

    #[test]
    fn the_steps_have_names_and_tokens() {
        assert_eq!([-1, 0, 1].map(strength_name), ["Minimal", "Normal", "Strong"]);
        assert_eq!([-1, 0, 1].map(token), ["AMB-1", "AMB", "AMB+1"]);
        assert!([-1, 0, 1].iter().all(|&s| is_token(&token(s))) && !is_token("AMB+2"));
        assert_eq!([-1, 0, 1].map(|s| token_told(&format!("From the name. {}.", why(s)))), ["AMB-1", "AMB", "AMB+1"]);
        assert_eq!(token_told(""), "AMB");
        assert_eq!(bake_tag(0), "normal lift 4 side 8");
        assert_eq!(bake_tag(9), "strong lift 8 side 10");
    }

    /// Raw files through the stage as the converter runs it: `AURA_AMB_JOBS`
    /// names a text file of `in|out|rate|strength|cue` lines, each `in` and
    /// `out` raw little-endian f64 pairs (an empty `out`: only the time), `cue`
    /// 1 to run Cue Consistency after it; strength `-` runs without the stage.
    #[test]
    #[ignore]
    fn raw_files_through_the_stage() {
        let jobs = std::fs::read_to_string(std::env::var("AURA_AMB_JOBS").expect("AURA_AMB_JOBS")).unwrap();
        for job in jobs.lines().filter(|j| !j.trim().is_empty()) {
            let f: Vec<&str> = job.trim().split('|').collect();
            let rate: u32 = f[2].parse().unwrap();
            let bytes = std::fs::read(f[0]).unwrap();
            let v: Vec<f64> = bytes.chunks_exact(8).map(|b| f64::from_le_bytes(b.try_into().unwrap())).collect();
            let (mut l, mut r): Pair = v.chunks_exact(2).map(|p| (p[0], p[1])).unzip();
            let secs = l.len() as f64 / rate as f64;
            let t = std::time::Instant::now();
            if f[3] != "-" {
                bake_in_place(&mut l, &mut r, rate, f[3].parse().unwrap()).unwrap();
            }
            if f[4] == "1" {
                crate::player::cue::bake_in_place(&mut l, &mut r, rate, false, &Default::default()).unwrap();
            }
            let took = t.elapsed().as_secs_f64();
            println!("{} | {rate} Hz, strength {}, cue {}: {secs:.1} s in {took:.3} s, {:.2} % of one core", f[0], f[3], f[4], 100.0 * took / secs);
            if !f[1].is_empty() {
                let out: Vec<u8> = l.iter().zip(&r).flat_map(|(a, b)| [a.to_le_bytes(), b.to_le_bytes()].concat()).collect();
                std::fs::write(f[1], out).unwrap();
            }
        }
    }
}
