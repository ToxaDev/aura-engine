//! Cue Consistency's arithmetic: several sources in one band, each given the
//! cues of its own place.
//!
//! A band of a mix is seldom one source. Read as one, a voice in the middle
//! and a guitar at the side are a source between them, and both are turned and
//! delayed for a place neither stands at. Here a band is read as what it is:
//! sources at the places of the mix and a diffuse rest,
//!
//! ```text
//! S = Σ Pₖ·aₖaₖᵀ + D·I
//! ```
//!
//! `S` the band's covariance of L and R, `aₖ` the pan of place `k` (L = cos,
//! R = sin). The powers come from a few multiplicative updates (maximum
//! likelihood, never negative). Each bin is then played through the one matrix
//! that takes every source, as well as two channels can tell them apart, from
//! its pan `aₖ` to its target `hₖ`, and leaves the diffuse rest as it was:
//!
//! ```text
//! M = (Σ Pₖ·hₖaₖᵀ + D·I) · (Σ Pₖ·aₖaₖᵀ + D·I)⁻¹
//! ```
//!
//! One source alone: `M·a = h`, the turn and the delay of its angle. Targets
//! that are the pans themselves (strength 0): `M = I`.
//!
//! The places are the two sides and the middle, always there, and what a
//! histogram of the last seconds shows between them. A place comes and goes
//! over a second, as a prior on its power, so the matrix never jumps.

use super::cue::C;

/// The most places at once, the three fixed ones with them.
pub(super) const MOST: usize = 8;
const FIXED: [f64; 3] = [-90.0, 0.0, 90.0];

/// Updates of the powers a frame.
const UPDATES: usize = 12;
/// The diffuse part never goes under this share of the band's power.
const FLOOR: f64 = 1e-4;

// ─────────────────────────── the places ───────────────────────────

const CELLS: usize = 181;
/// The bins the histogram is made of, Hz.
const FROM_HZ: f64 = 200.0;
const TO_HZ: f64 = 6000.0;
/// The histogram's memory, seconds.
const MEMORY_S: f64 = 6.0;
/// What sounds now is read over this, seconds. A peak is a new place while it
/// sounds at this share of its own mean over the memory, and stays one at
/// the second: the memory alone would hold a place long after its source.
const NOW_S: f64 = 1.5;
const NOW_BORN: f64 = 0.1;
const NOW_STAYS: f64 = 0.01;
/// The places are read from this much heard on, seconds; until the second
/// figure only a peak that leaves no doubt is one.
const FIRST_S: f64 = 0.2;
const SETTLED_S: f64 = 1.0;
/// A bin counts by its power to this, loudness about.
const LOUD: f64 = 0.3;
/// A bin is one panned source when its channels are within this phase, as a
/// cosine (8°), or one of them is this far under the whole.
const IN_PHASE: f64 = 0.990_268;
const ONE_SIDE: f64 = 0.02;
/// The smoothing's width, degrees, and the reach of the trend under it.
const SMOOTH_DEG: f64 = 2.5;
const SMOOTH_REACH: usize = 9;
const TREND_REACH: usize = 15;
/// A peak is the highest within this many degrees.
const PEAK_REACH: usize = 7;
/// Over the trend by this: a place is born; by this: it stays.
const BORN: f64 = 1.05;
const STAYS: f64 = 1.01;
/// A peak in all but empty cells is no place: under this share of the mean.
const EMPTY: f64 = 0.02;
/// No nearer than this to a fixed place, and to another found one, degrees.
const FIXED_GAP: f64 = 12.0;
const GAP: f64 = 8.0;
/// A peak this near a place is that place, degrees.
const SAME: f64 = 6.0;
/// How long a peak must stand before it is a place, and how long a place
/// stays without one, seconds.
const BIRTH_S: f64 = 0.5;
const GONE_S: f64 = 3.0;
/// A peak this much over the trend leaves no doubt: it stands this long, seconds.
const PLAIN: f64 = 2.0;
const PLAIN_S: f64 = 0.08;
/// A place follows its peak over this, and comes and goes over this, seconds.
const MOVE_S: f64 = 1.0;
const FADE_S: f64 = 1.0;
/// A place this far from where its targets were made has them made anew, degrees.
const REMAKE: f64 = 0.25;
/// A coming place's power starts this many decades down.
const FADE_DECADES: f64 = 3.0;

#[derive(Clone, Copy, Debug)]
struct Place {
    used: bool,
    fixed: bool,
    /// Where it stands, as the −3 dB law has it, degrees, left positive.
    deg: f64,
    /// 0 not there, 1 wholly there.
    fade: f64,
    unseen_s: f64,
    leaving: bool,
}

const NO_PLACE: Place = Place { used: false, fixed: false, deg: 0.0, fade: 0.0, unseen_s: 0.0, leaving: false };

/// A peak on its way to being a place.
#[derive(Clone, Copy, Debug, Default)]
struct Coming {
    deg: f64,
    held_s: f64,
}

/// What the places were found from, to go on from in another chain.
#[derive(Clone)]
pub(super) struct Finder {
    hist: [f64; CELLS],
    now: [f64; CELLS],
    keep_now: f64,
    seen_s: f64,
    keep: f64,
    hop_s: f64,
    places: [Place; MOST],
    coming: [Coming; MOST],
    kernel: [f64; 2 * SMOOTH_REACH + 1],
    k0: usize,
    k1: usize,
}

/// The pan of a place as an angle, L = cos, R = sin, kept off the axes by the
/// 60 dB a level difference is read to.
fn alpha(deg: f64) -> f64 {
    ((90.0 - deg) / 180.0 * std::f64::consts::FRAC_PI_2).clamp(1e-3, std::f64::consts::FRAC_PI_2 - 1e-3)
}

impl Finder {
    fn new(bin_hz: f64, hop_s: f64, top: usize) -> Finder {
        let mut kernel = [0.0; 2 * SMOOTH_REACH + 1];
        for (i, k) in kernel.iter_mut().enumerate() {
            let d = i as f64 - SMOOTH_REACH as f64;
            *k = (-0.5 * (d / SMOOTH_DEG).powi(2)).exp();
        }
        let sum: f64 = kernel.iter().sum();
        kernel.iter_mut().for_each(|k| *k /= sum);
        let mut places = [NO_PLACE; MOST];
        for (p, deg) in places.iter_mut().zip(FIXED) {
            *p = Place { used: true, fixed: true, deg, fade: 1.0, ..NO_PLACE };
        }
        Finder {
            hist: [0.0; CELLS],
            now: [0.0; CELLS],
            keep_now: (-hop_s / NOW_S).exp(),
            seen_s: 0.0,
            keep: (-hop_s / MEMORY_S).exp(),
            hop_s,
            places,
            coming: [Coming::default(); MOST],
            kernel,
            k0: ((FROM_HZ / bin_hz).floor() as usize + 1).min(top),
            k1: ((TO_HZ / bin_hz).ceil() as usize).min(top + 1),
        }
    }

    /// One frame's bins into the histogram, and the places' fades a hop on.
    fn hear(&mut self, l: &[C], r: &[C], norm: f64) {
        let mut heard = false;
        let keep = self.keep;
        for k in self.k0..self.k1 {
            let (ll, rr) = (l[k].norm_sqr(), r[k].norm_sqr());
            let p = ll + rr;
            if p * norm < 1e-14 {
                continue;
            }
            if !heard {
                // Silence neither says anything nor is it forgotten over.
                heard = true;
                self.hist.iter_mut().for_each(|h| *h *= keep);
                let keep = self.keep_now;
                self.now.iter_mut().for_each(|h| *h *= keep);
            }
            let side = ll.min(rr) < ONE_SIDE * ONE_SIDE * p;
            if !side {
                let re = l[k].re * r[k].re + l[k].im * r[k].im;
                if re <= 0.0 || re * re < IN_PHASE * IN_PHASE * ll * rr {
                    continue;
                }
            }
            let deg = 90.0 - rr.sqrt().atan2(ll.sqrt()).to_degrees() * 2.0;
            let i = (deg + 90.0).round().clamp(0.0, (CELLS - 1) as f64) as usize;
            let h = (p * norm).powf(LOUD);
            self.hist[i] += h;
            self.now[i] += h;
        }
        if heard {
            self.seen_s += self.hop_s;
        }
        let step = self.hop_s / FADE_S;
        for p in self.places.iter_mut().filter(|p| p.used && !p.fixed) {
            if p.leaving {
                p.fade -= step;
                if p.fade <= 0.0 {
                    *p = NO_PLACE;
                }
            } else {
                p.fade = (p.fade + step).min(1.0);
            }
        }
    }

    /// The histogram read, `dt` seconds after the last time. `snaps`: a
    /// calibration's places, degrees; a place found near one stands at it.
    fn find(&mut self, dt: f64, snaps: &[f64]) {
        if self.seen_s < FIRST_S {
            return;
        }
        let n = CELLS as i64;
        let mut s = [0.0; CELLS];
        for (i, v) in s.iter_mut().enumerate() {
            for (j, w) in self.kernel.iter().enumerate() {
                let mut q = i as i64 + j as i64 - SMOOTH_REACH as i64;
                if q < 0 {
                    q = -q;
                }
                if q >= n {
                    q = 2 * (n - 1) - q;
                }
                *v += w * self.hist[q as usize];
            }
        }
        let mean = s.iter().sum::<f64>() / CELLS as f64;
        if mean <= 0.0 {
            return;
        }
        // Each peak and how far it stands over the trend around it.
        let (mut peaks, mut count) = ([(0.0, 0.0); CELLS / PEAK_REACH + 1], 0);
        for i in 0..CELLS {
            let (a, b) = (i.saturating_sub(PEAK_REACH), (i + PEAK_REACH).min(CELLS - 1));
            let deg = i as f64 - 90.0;
            if s[i] < EMPTY * mean || s[a..=b].iter().any(|&v| v > s[i]) || FIXED.iter().any(|f| (deg - f).abs() < FIXED_GAP) {
                continue;
            }
            let trend = (-(TREND_REACH as i64)..=TREND_REACH as i64).map(|d| s[(i as i64 + d).clamp(0, n - 1) as usize]).sum::<f64>()
                / (2 * TREND_REACH + 1) as f64;
            if count < peaks.len() && s[i] > STAYS * trend {
                peaks[count] = (deg, s[i] / trend);
                count += 1;
            }
        }
        let peaks = &peaks[..count];
        let (hist, now) = (&self.hist, &self.now);
        let sounds = |deg: f64, share: f64| {
            let (a, b) = ((deg - SAME + 90.0).max(0.0) as usize, ((deg + SAME + 90.0) as usize).min(CELLS - 1));
            now[a..=b].iter().sum::<f64>() / NOW_S > share * hist[a..=b].iter().sum::<f64>() / MEMORY_S
        };
        let near = |deg: f64, least: f64, share: f64| {
            peaks.iter().filter(|p| p.1 > least && (p.0 - deg).abs() <= SAME && sounds(p.0, share)).min_by(|a, b| (a.0 - deg).abs().total_cmp(&(b.0 - deg).abs())).copied()
        };
        let snapped = |deg: f64| {
            let rho = |d: f64| 20.0 * (1.0 / alpha(d).tan()).log10();
            snaps.iter().copied().min_by(|a, b| (a - deg).abs().total_cmp(&(b - deg).abs())).filter(|&q| (rho(q) - rho(deg)).abs() <= 3.0)
        };
        for p in self.places.iter_mut().filter(|p| p.used && !p.fixed) {
            let (least, share) = if p.leaving { (BORN, NOW_BORN) } else { (STAYS, NOW_STAYS) };
            match near(p.deg, least, share) {
                Some((deg, _)) => {
                    p.unseen_s = 0.0;
                    p.leaving = false;
                    let to = snapped(deg).unwrap_or(deg);
                    p.deg += (to - p.deg) * (dt / MOVE_S).min(1.0);
                }
                None => {
                    p.unseen_s += dt;
                    p.leaving = p.leaving || p.unseen_s >= GONE_S;
                }
            }
        }
        // Peaks that are no place yet, and how long each has stood.
        let was = self.coming;
        self.coming = [Coming::default(); MOST];
        let mut c = 0;
        for &(deg, over) in peaks {
            let plain = over >= PLAIN;
            if over <= BORN || !sounds(deg, NOW_BORN) || (!plain && self.seen_s < SETTLED_S) || c == MOST || self.places.iter().any(|p| p.used && !p.fixed && (p.deg - deg).abs() < GAP) {
                continue;
            }
            let held = was.iter().filter(|w| w.held_s > 0.0 && (w.deg - deg).abs() <= 3.0).map(|w| w.held_s).fold(0.0, f64::max) + dt;
            if held >= if plain { PLAIN_S } else { BIRTH_S } {
                if let Some(free) = self.places.iter_mut().find(|p| !p.used) {
                    *free = Place { used: true, deg: snapped(deg).unwrap_or(deg), ..NO_PLACE };
                }
            } else {
                self.coming[c] = Coming { deg, held_s: held };
                c += 1;
            }
        }
    }

    /// The places there now, degrees.
    #[cfg(test)]
    pub(super) fn degs(&self) -> Vec<f64> {
        self.places.iter().filter(|p| p.used).map(|p| p.deg).collect()
    }
}

// ─────────────────────────── the matrix ───────────────────────────

/// A place's target in one bin: how far its pan is turned, radians, and how
/// much later the right channel comes, as a phase, radians (negative: the left).
#[derive(Clone, Copy, Default)]
pub(super) struct Target {
    pub turn: f64,
    pub phase: f64,
}

/// A band's powers: each place's, and the diffuse rest's in each channel.
#[derive(Clone, Copy, Default)]
pub(super) struct Powers {
    pub p: [f64; MOST],
    pub d: f64,
    tot: f64,
}

/// What a band's covariance is, real part of the cross term only: a pan has
/// no phase, and what is out of phase is the rest's.
#[derive(Clone, Copy)]
pub(super) struct Seen {
    pub ll: f64,
    pub rr: f64,
    pub re: f64,
}

pub(super) struct Mixer {
    pub find: Finder,
    top: usize,
    /// The places' pans, L and R, as last made.
    a: [[f64; 2]; MOST],
    /// Each place's target less its pan, L and R, bin by bin, one place after
    /// another, and the degrees they were made for (NaN: to be made).
    diff: Vec<[C; 2]>,
    made: [f64; MOST],
    powers: Vec<Powers>,
}

impl Mixer {
    pub fn new(bin_hz: f64, hop_s: f64, top: usize, bands: usize) -> Mixer {
        Mixer {
            find: Finder::new(bin_hz, hop_s, top),
            top,
            a: [[0.0; 2]; MOST],
            diff: vec![[C::new(0.0, 0.0); 2]; MOST * (top + 1)],
            made: [f64::NAN; MOST],
            powers: vec![Powers::default(); bands],
        }
    }

    /// The parameters changed: every target is made anew.
    pub fn forget_targets(&mut self) {
        self.made = [f64::NAN; MOST];
    }

    /// One frame heard; `look`: seconds since the places were last read from
    /// it, when it is time to. `target` gives a pan's target in a bin.
    pub fn hear(&mut self, l: &[C], r: &[C], norm: f64, look: Option<f64>, snaps: &[f64], target: impl Fn(f64, usize) -> Target) {
        self.find.hear(l, r, norm);
        if let Some(dt) = look {
            self.find.find(dt, snaps);
        }
        let n = self.top + 1;
        for (i, p) in self.find.places.iter().enumerate() {
            // A place gone plays no part: its table waits for the next one.
            if !p.used || (self.made[i] - p.deg).abs() <= REMAKE {
                continue;
            }
            self.made[i] = p.deg;
            let al = alpha(p.deg);
            let (s, c) = al.sin_cos();
            self.a[i] = [c, s];
            for k in 1..n {
                let t = target(al, k);
                let (hs, hc) = (al + t.turn).sin_cos();
                let (ps, pc) = t.phase.abs().sin_cos();
                let late = C::new(pc, -ps);
                let (mut hl, mut hr) = (C::new(hc, 0.0), C::new(hs, 0.0));
                if t.phase > 0.0 {
                    hr *= late;
                } else if t.phase < 0.0 {
                    hl *= late;
                }
                self.diff[i * n + k] = [hl - c, hr - s];
            }
        }
    }

    /// Where each place's targets were made for, as a pan angle; None: not there.
    pub fn pan(&self, i: usize) -> Option<f64> {
        self.find.places[i].used.then(|| alpha(self.made[i]))
    }

    pub fn powers(&self, band: usize) -> &Powers {
        &self.powers[band]
    }

    /// A band's powers from its covariance.
    pub fn read(&mut self, band: usize, s: Seen) {
        let tot = s.ll + s.rr + 1e-20;
        let mut g = [0.0; MOST];
        for (g, p) in g.iter_mut().zip(&self.find.places) {
            if p.used && p.fade > 0.0 {
                *g = if p.fade >= 1.0 { 1.0 } else { 10f64.powf(-FADE_DECADES * (1.0 - p.fade)) };
            }
        }
        let n: f64 = g.iter().sum();
        // Every sum below runs over the places' three products with S.
        let mut q = [[0.0; 3]; MOST];
        let mut p = [0.0; MOST];
        for i in 0..MOST {
            let [c, s] = self.a[i];
            q[i] = [c * c, s * s, c * s];
            p[i] = g[i] * tot / (n + 1.0);
        }
        let mut d = tot / (n + 1.0) * 0.5 * 0.3;
        let e = FLOOR * tot;
        for _ in 0..UPDATES {
            let (mut r0, mut r1, mut rx) = (d + e, d + e, 0.0);
            for i in 0..MOST {
                r0 += q[i][0] * p[i];
                r1 += q[i][1] * p[i];
                rx += q[i][2] * p[i];
            }
            let u = 1.0 / (r0 * r1 - rx * rx);
            let (i0, i1, ix) = (r1 * u, r0 * u, -rx * u);
            // R⁻¹·S·R⁻¹
            let (m00, m01) = (i0 * s.ll + ix * s.re, i0 * s.re + ix * s.rr);
            let (m10, m11) = (ix * s.ll + i1 * s.re, ix * s.re + i1 * s.rr);
            let (w0, w1, wx) = (m00 * i0 + m01 * ix, m10 * ix + m11 * i1, m00 * ix + m01 * i1);
            for i in 0..MOST {
                let up = q[i][0] * w0 + q[i][1] * w1 + 2.0 * q[i][2] * wx;
                let down = q[i][0] * i0 + q[i][1] * i1 + 2.0 * q[i][2] * ix;
                p[i] *= up.max(0.0) / down.max(1e-300);
            }
            d *= (w0 + w1) / (i0 + i1);
        }
        self.powers[band] = Powers { p, d, tot };
    }

    /// Bin `k` played: `a` and `a + 1` the bands it lies between, `f` how far.
    #[inline]
    pub fn play(&self, k: usize, a: usize, f: f64, l: C, r: C) -> (C, C) {
        let (x, y) = (&self.powers[a], &self.powers[a + 1]);
        let mix = |u: f64, v: f64| u + f * (v - u);
        let d = mix(x.d, y.d) + FLOOR * mix(x.tot, y.tot);
        let (mut r0, mut r1, mut rx) = (d, d, 0.0);
        let mut p = [0.0; MOST];
        for i in 0..MOST {
            let [c, s] = self.a[i];
            p[i] = mix(x.p[i], y.p[i]);
            r0 += c * c * p[i];
            r1 += s * s * p[i];
            rx += c * s * p[i];
        }
        let u = 1.0 / (r0 * r1 - rx * rx);
        let (z0, z1) = ((l * r1 - r * rx) * u, (r * r0 - l * rx) * u);
        // What the targets change, added to the bin as it was: nothing to
        // change is the bin itself.
        let (mut lo, mut ro) = (l, r);
        let n = self.top + 1;
        for i in 0..MOST {
            if p[i] > 0.0 {
                let [c, s] = self.a[i];
                let src = (z0 * c + z1 * s) * p[i];
                let [hl, hr] = self.diff[i * n + k];
                lo += hl * src;
                ro += hr * src;
            }
        }
        (lo, ro)
    }
}
