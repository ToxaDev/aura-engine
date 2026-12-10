//! The scene as audio: `SceneSource`, the track with its scene in it, frame
//! by frame (the converter bakes from it), and `LiveDelta`, what the
//! player's chain adds after the rack's filter while the track plays.
//!
//! Both are the track as the source stages left it (`dry`) plus the scene's
//! difference from the record (`D` = scene − mix, made at 44.1 kHz from the
//! stems and brought to the rate it is added at): a neutral scene is the
//! track itself, whatever its rate, and what the separation cannot reach
//! (above 22 kHz, the source stages' work) stays as it was.
//!
//! `SceneSource` makes D a block at a time, in order from where its renderer
//! stands; a read elsewhere starts the renderer afresh there after a short
//! warm-up. Frames already made keep the parameters they were made with;
//! when the parameters change, those further than `KEEP_S` behind the
//! renderer are made again when read.
//!
//! `LiveDelta` makes D only just before the chain's frames need it, with the
//! parameters of that moment: a move on the page is heard after the render's
//! look-ahead, not after the rack's long filter (Anton 4.12).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::dsp::{Renderer, SceneParams, SR};
use super::Stems44;
use crate::player::convolver::SourceBuf;

/// The parameters a scene plays, shared with the page's commands.
pub struct ParamsCell {
    p: Mutex<SceneParams>,
    gen: AtomicU64,
    /// The last parameters a chain made its scene with, and from which
    /// second of what the track decodes to (`mark`).
    made: Mutex<(u64, f64)>,
}

impl ParamsCell {
    pub fn new(p: SceneParams) -> ParamsCell {
        ParamsCell { p: Mutex::new(p), gen: AtomicU64::new(1), made: Mutex::new((1, 0.0)) }
    }

    /// A chain makes the scene with parameters `gen` from second `at_s` on
    /// (the first to take them up says where they start).
    pub fn mark(&self, gen: u64, at_s: f64) {
        let mut m = self.made.lock().unwrap_or_else(|e| e.into_inner());
        if gen > m.0 {
            *m = (gen, at_s);
        }
    }

    /// `mark`'s last: the parameters made into the scene, and from when.
    pub fn made(&self) -> (u64, f64) {
        *self.made.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set(&self, p: SceneParams) {
        *self.p.lock().unwrap_or_else(|e| e.into_inner()) = p;
        self.gen.fetch_add(1, Ordering::AcqRel);
    }

    pub fn get(&self) -> SceneParams {
        self.p.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn gen(&self) -> u64 {
        self.gen.load(Ordering::Acquire)
    }
}

/// 44.1 kHz samples a block.
const B44: usize = 4096;
/// Track-rate frames a block.
const BSRC: usize = 4096;
/// A fresh start renders this much before the frames asked for (filters,
/// the micro-delays settle; the room starts empty).
const WARM_S: f64 = 0.3;
/// Made frames this close behind the renderer keep their parameters when
/// they change (a chain may still read them: twins, a filter's history).
const KEEP_S: f64 = 12.0;
/// The resampler's half length, in 44.1 kHz samples at full band.
const HALF: f64 = 16.0;

struct Resampler {
    /// output rate over 44.1 kHz
    ratio: f64,
    half: f64,
    table: Vec<f64>,
    per: f64,
}

impl Resampler {
    fn new(rate: u32) -> Resampler {
        let ratio = rate as f64 / SR;
        // at 44.1 kHz itself the samples as they are (the sinc's zeros fall
        // on them)
        let fc = if rate == SR as u32 { 1.0 } else { ratio.min(1.0) * 0.97 };
        let half = HALF / fc;
        let per = 256.0;
        let n = (half * per) as usize + 2;
        let beta = 8.0;
        let i0 = |x: f64| {
            let (mut s, mut t) = (1.0, 1.0);
            for k in 1..30 {
                t *= (x / 2.0) / k as f64;
                s += t * t;
            }
            s
        };
        let norm = i0(beta);
        let table = (0..n)
            .map(|i| {
                let d = i as f64 / per;
                if d >= half {
                    return 0.0;
                }
                let x = fc * d;
                let sinc = if x.abs() < 1e-12 { 1.0 } else { (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x) };
                let r = d / half;
                fc * sinc * i0(beta * (1.0 - r * r).max(0.0).sqrt()) / norm
            })
            .collect();
        Resampler { ratio, half, table, per }
    }

    #[inline]
    fn h(&self, d: f64) -> f64 {
        let x = d.abs() * self.per;
        let i = x as usize;
        if i + 1 >= self.table.len() {
            return 0.0;
        }
        let f = x - i as f64;
        self.table[i] + (self.table[i + 1] - self.table[i]) * f
    }

    /// The 44.1 kHz samples output frame `s` reads: [lo, hi).
    fn span(&self, s0: usize, s1: usize) -> (usize, usize) {
        let a = (s0 as f64 / self.ratio - self.half).floor().max(0.0) as usize;
        let b = (s1 as f64 / self.ratio + self.half).ceil() as usize + 1;
        (a, b)
    }

    /// Both channels at output frame `s`, from samples kept from `base` on
    /// (none outside them).
    fn at2(&self, x0: &[f32], x1: &[f32], base: usize, s: u64) -> (f64, f64) {
        let t = s as f64 / self.ratio;
        let lo = ((t - self.half).ceil().max(0.0) as usize).max(base);
        let hi = (t + self.half).floor() as usize;
        let end = base + x0.len().min(x1.len());
        let (mut a, mut b) = (0.0, 0.0);
        for k in lo..=hi.min(end.saturating_sub(1)) {
            let h = self.h(t - k as f64);
            a += x0[k - base] as f64 * h;
            b += x1[k - base] as f64 * h;
        }
        (a, b)
    }

    fn at(&self, x: &[f32], s: usize) -> f64 {
        let t = s as f64 / self.ratio;
        let lo = (t - self.half).ceil().max(0.0) as usize;
        let hi = ((t + self.half).floor() as usize).min(x.len().saturating_sub(1));
        let mut acc = 0.0;
        for k in lo..=hi {
            acc += x[k] as f64 * self.h(t - k as f64);
        }
        acc
    }
}

struct Inner {
    stems: Arc<Stems44>,
    r: Renderer,
    gen: u64,
    /// the 44.1 kHz sample the renderer's state is at
    at44: usize,
    d44: [Vec<f32>; 2],
    done44: Vec<bool>,
    /// at a rate other than 44.1 kHz: D at the track's rate
    rs: Option<Resampler>,
    dsrc: [Vec<f32>; 2],
    donesrc: Vec<bool>,
    /// the last track-rate block made in order
    front_src: usize,
    scratch: [Vec<f64>; 2],
}

pub struct SceneSource {
    rate: u32,
    total: usize,
    dry: Arc<SourceBuf>,
    cell: Arc<ParamsCell>,
    inner: Mutex<Inner>,
}

impl SceneSource {
    pub fn new(dry: Arc<SourceBuf>, stems: Arc<Stems44>, cell: Arc<ParamsCell>) -> SceneSource {
        let rate = dry.rate;
        let total = dry.len();
        let len44 = stems.len;
        let mut r = Renderer::new(&stems.ids, &stems.origin);
        r.set(&cell.get());
        let rs = (rate != SR as u32).then(|| Resampler::new(rate));
        let nsrc = if rs.is_some() { total } else { 0 };
        let inner = Inner {
            gen: cell.gen(),
            r,
            at44: usize::MAX,
            d44: [vec![0f32; len44], vec![0f32; len44]],
            done44: vec![false; len44.div_ceil(B44)],
            rs,
            dsrc: [vec![0f32; nsrc], vec![0f32; nsrc]],
            donesrc: vec![false; nsrc.div_ceil(BSRC)],
            front_src: usize::MAX,
            scratch: [vec![0f64; B44], vec![0f64; B44]],
            stems,
        };
        SceneSource { rate, total, dry, cell, inner: Mutex::new(inner) }
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn total(&self) -> usize {
        self.total
    }

    pub fn dry(&self) -> &Arc<SourceBuf> {
        &self.dry
    }

    /// Channel `ch`'s frames from `from` into `out` (zero where there are
    /// none); true when any is non-zero.
    pub fn read(&self, ch: usize, from: i64, out: &mut [f64]) -> bool {
        let n = out.len() as i64;
        let a = from.max(0).min(self.total as i64) as usize;
        let b = (from + n).max(0).min(self.total as i64) as usize;
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if b > a {
            self.fill(&mut g, a, b);
        }
        let dry = if ch == 0 { &self.dry.l } else { &self.dry.r };
        let ch = ch.min(1);
        let mut any = false;
        for (i, o) in out.iter_mut().enumerate() {
            let s = from + i as i64;
            *o = if s < 0 || s as usize >= self.total {
                0.0
            } else {
                let s = s as usize;
                let d = if g.rs.is_some() {
                    g.dsrc[ch][s]
                } else if s < g.d44[ch].len() {
                    g.d44[ch][s]
                } else {
                    0.0
                };
                dry[s] + d as f64
            };
            any |= *o != 0.0;
        }
        any
    }

    /// The parameters moved: made frames further than `KEEP_S` behind the
    /// renderer are made again when read.
    fn refresh(&self, g: &mut Inner) {
        let now = self.cell.gen();
        if now == g.gen {
            return;
        }
        g.gen = now;
        g.r.set(&self.cell.get());
        let keep44 = (KEEP_S * SR) as usize;
        let at = if g.at44 == usize::MAX { 0 } else { g.at44 };
        let lo = at.saturating_sub(keep44) / B44;
        let hi = at.div_ceil(B44);
        for (b, d) in g.done44.iter_mut().enumerate() {
            if b < lo || b >= hi {
                *d = false;
            }
        }
        if g.rs.is_some() {
            let keep = (KEEP_S * self.rate as f64) as usize;
            let at = if g.front_src == usize::MAX { 0 } else { g.front_src };
            let lo = at.saturating_sub(keep) / BSRC;
            let hi = at.div_ceil(BSRC);
            for (b, d) in g.donesrc.iter_mut().enumerate() {
                if b < lo || b >= hi {
                    *d = false;
                }
            }
        }
    }

    fn fill(&self, g: &mut Inner, a: usize, b: usize) {
        self.refresh(g);
        if g.rs.is_none() {
            self.fill44(g, a, b.min(g.d44[0].len()));
            return;
        }
        let (b0, b1) = (a / BSRC, b.div_ceil(BSRC));
        for blk in b0..b1 {
            if g.donesrc[blk] {
                continue;
            }
            let s0 = blk * BSRC;
            let s1 = ((blk + 1) * BSRC).min(self.total);
            let (x0, x1) = g.rs.as_ref().unwrap().span(s0, s1);
            let len44 = g.d44[0].len();
            self.fill44(g, x0.min(len44), x1.min(len44));
            let Inner { rs, d44, dsrc, .. } = &mut *g;
            let rs = rs.as_ref().unwrap();
            for ch in 0..2 {
                for s in s0..s1 {
                    dsrc[ch][s] = rs.at(&d44[ch], s) as f32;
                }
            }
            g.donesrc[blk] = true;
            g.front_src = s1;
        }
    }

    /// D at 44.1 kHz over [a, b).
    fn fill44(&self, g: &mut Inner, a: usize, b: usize) {
        if b <= a {
            return;
        }
        let (b0, b1) = (a / B44, b.div_ceil(B44));
        for blk in b0..b1 {
            if g.done44[blk] {
                continue;
            }
            let s0 = blk * B44;
            if g.at44 != s0 {
                // a fresh start: everything back to silence, a warm-up
                g.r.reset();
                let w0 = s0.saturating_sub((WARM_S * SR) as usize);
                let mut at = w0;
                while at < s0 {
                    let n = (s0 - at).min(B44);
                    self.render(g, at, n, false);
                    at += n;
                }
            }
            let n = B44.min(g.d44[0].len() - s0);
            self.render(g, s0, n, true);
            g.done44[blk] = true;
        }
    }

    /// The renderer over [s0, s0 + n); with `keep`, D is written there.
    fn render(&self, g: &mut Inner, s0: usize, n: usize, keep: bool) {
        let Inner { stems, r, d44, scratch, at44, .. } = g;
        let (l, rr) = scratch.split_at_mut(1);
        let (l, rr) = (&mut l[0][..n], &mut rr[0][..n]);
        run_block(stems, r, s0, l, rr);
        *at44 = s0 + n;
        if !keep {
            return;
        }
        for i in 0..n {
            let (x, y) = delta(stems, r, s0 + i, l[i], rr[i]);
            d44[0][s0 + i] = x as f32;
            d44[1][s0 + i] = y as f32;
        }
    }
}

/// The renderer over the 44.1 kHz samples [s0, s0 + l.len()) of `stems`
/// (silence past their end: a room's tail goes on there).
fn run_block(stems: &Stems44, r: &mut Renderer, s0: usize, l: &mut [f64], rr: &mut [f64]) {
    let n = l.len();
    let cut = |v: &'_ Vec<f32>| -> std::ops::Range<usize> { s0.min(v.len())..(s0 + n).min(v.len()) };
    let src: Vec<(&[f32], &[f32])> = stems
        .src
        .iter()
        .zip(&stems.src_r)
        .map(|(l, r)| {
            let r = r.as_ref().unwrap_or(l);
            (&l[cut(l)], &r[cut(r)])
        })
        .collect();
    r.run(&src, l, rr);
}

/// The scene's difference from the record at sample `s`, the renderer having
/// made (`l`, `r`) there: none with the scene bypassed (Original), both sides
/// alike with Mono.
#[inline]
fn delta(stems: &Stems44, r: &Renderer, s: usize, l: f64, rr: f64) -> (f64, f64) {
    let gl = &r.params().global;
    let m = stems.mix.get(s).copied().unwrap_or(0.0) as f64;
    let mr = stems.mix_r.as_ref().unwrap_or(&stems.mix).get(s).copied().unwrap_or(0.0) as f64;
    let (x, y) = if gl.bypass {
        (m, mr)
    } else if gl.mono_check {
        let v = 0.5 * (l + rr);
        (v, v)
    } else {
        (l, rr)
    };
    (x - m, y - mr)
}

// ── the scene live, after the rack's filter ──

/// What plays a track's scene now: its stems and parameters, or none (off,
/// not taken apart yet). Asked on every read (`soundstage::live`).
pub type Feed = Box<dyn Fn() -> Option<(Arc<Stems44>, Arc<ParamsCell>)> + Send>;

/// 44.1 kHz samples made at a time: a parameter's change is in the next one.
const LIVE_BLOCK: usize = 256;
/// A fresh start renders this much before (the room, the echo fill in).
const LIVE_WARM_S: f64 = 1.0;
/// The scene comes in and goes out over this much.
const RAMP_S: f64 = 0.04;

struct Live {
    stems: Arc<Stems44>,
    cell: Arc<ParamsCell>,
    r: Renderer,
    gen: u64,
    /// the 44.1 kHz sample `d[_][0]` is
    base: usize,
    d: [Vec<f32>; 2],
    l: Vec<f64>,
    rr: Vec<f64>,
}

impl Live {
    fn new(stems: Arc<Stems44>, cell: Arc<ParamsCell>, at: usize) -> Live {
        let mut r = Renderer::new(&stems.ids, &stems.origin);
        r.set(&cell.get());
        let gen = cell.gen();
        cell.mark(gen, at as f64 / SR);
        let mut lv = Live { stems, cell, r, gen, base: at, d: [Vec::new(), Vec::new()], l: vec![0.0; LIVE_BLOCK], rr: vec![0.0; LIVE_BLOCK] };
        // the room and the echo fill in, the glides settle
        r_skip(&mut lv, at.saturating_sub((LIVE_WARM_S * SR) as usize), at);
        lv
    }

    /// The sample after the last one made.
    fn front(&self) -> usize {
        self.base + self.d[0].len()
    }

    fn block(&mut self, s0: usize, n: usize) {
        let now = self.cell.gen();
        if now != self.gen {
            self.gen = now;
            self.r.set(&self.cell.get());
            self.cell.mark(now, s0 as f64 / SR);
        }
        run_block(&self.stems, &mut self.r, s0, &mut self.l[..n], &mut self.rr[..n]);
    }

    /// Made up to `hi`; what lies before `lo` let go.
    fn ensure(&mut self, lo: usize, hi: usize) {
        while self.front() < hi {
            let s0 = self.front();
            self.block(s0, LIVE_BLOCK);
            for i in 0..LIVE_BLOCK {
                let (x, y) = delta(&self.stems, &self.r, s0 + i, self.l[i], self.rr[i]);
                self.d[0].push(x as f32);
                self.d[1].push(y as f32);
            }
        }
        let drop = lo.saturating_sub(self.base);
        if drop > 1 << 15 {
            for c in self.d.iter_mut() {
                c.drain(..drop);
            }
            self.base += drop;
        }
    }
}

/// The renderer run over [a, b) with nothing kept.
fn r_skip(lv: &mut Live, a: usize, b: usize) {
    let mut at = a;
    while at < b {
        let n = (b - at).min(LIVE_BLOCK);
        lv.block(at, n);
        at += n;
    }
}

/// The scene as the chain adds it to the track's own sound after the rack's
/// filter, at the output rate: D made a moment before it is needed, with the
/// parameters of that moment, so a change is heard after the render's
/// look-ahead alone (Anton 4.12: the scene moved only when switched off and
/// on, and seconds late). On, off and a change of the stems come and go over
/// `RAMP_S`; nothing is rebuilt.
pub struct LiveDelta {
    feed: Feed,
    rs: Resampler,
    live: Option<Live>,
    g: f64,
    step: f64,
}

impl LiveDelta {
    pub fn new(rate: u32, feed: Feed) -> LiveDelta {
        LiveDelta { feed, rs: Resampler::new(rate), live: None, g: 0.0, step: 1.0 / (RAMP_S * rate as f64).max(1.0) }
    }

    /// Whether the scene is heard in what was added last.
    pub fn heard(&self) -> bool {
        self.live.is_some() && self.g > 0.0
    }

    /// The scene's difference over the output frames [pos, pos + l.len())
    /// added to `l`, `r`.
    pub fn add(&mut self, pos: u64, l: &mut [f64], r: &mut [f64]) {
        let n = l.len().min(r.len());
        if n == 0 {
            return;
        }
        let now = (self.feed)();
        if now.is_none() && self.g <= 0.0 {
            self.live = None;
            self.g = 0.0;
            return;
        }
        let ratio = self.rs.ratio;
        let half = self.rs.half;
        let t0 = pos as f64 / ratio;
        let lo = (t0 - half).floor().max(0.0) as usize;
        let hi = ((pos + n as u64) as f64 / ratio + half).ceil() as usize + 2;
        let mut target = 1.0;
        match (&now, &self.live) {
            (Some((st, cell)), Some(lv)) if Arc::ptr_eq(st, &lv.stems) && Arc::ptr_eq(cell, &lv.cell) => {}
            (Some(_), Some(_)) => {
                // other stems: out first, then the new ones in
                target = 0.0;
                if self.g <= 0.0 {
                    let (st, cell) = now.clone().unwrap();
                    self.live = Some(Live::new(st, cell, lo));
                    target = 1.0;
                }
            }
            (Some((st, cell)), None) => {
                self.g = 0.0;
                self.live = Some(Live::new(st.clone(), cell.clone(), lo));
            }
            (None, _) => target = 0.0,
        }
        let Some(lv) = self.live.as_mut() else {
            self.g = 0.0;
            return;
        };
        // read again from further back, or far ahead (a seek): afresh
        if lo < lv.base || lo > lv.front() + SR as usize {
            let (st, cell) = (lv.stems.clone(), lv.cell.clone());
            *lv = Live::new(st, cell, lo);
        }
        lv.ensure(lo, hi);
        for i in 0..n {
            self.g = (self.g + (target - self.g).clamp(-self.step, self.step)).clamp(0.0, 1.0);
            if self.g <= 0.0 {
                continue;
            }
            let (dl, dr) = self.rs.at2(&lv.d[0], &lv.d[1], lv.base, pos + i as u64);
            l[i] += self.g * dl;
            r[i] += self.g * dr;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::dsp::{Global, ObjParams};
    use super::*;

    fn stems(n: usize) -> Arc<Stems44> {
        let mk = |f: f64| (0..n).map(|i| (0.3 * (i as f64 * f).sin()) as f32).collect::<Vec<f32>>();
        let src = vec![mk(0.01), mk(0.037), mk(0.11)];
        let mix = (0..n).map(|i| src.iter().map(|s| s[i]).sum()).collect();
        Arc::new(Stems44 {
            ids: vec!["a".into(), "b".into(), "c".into()],
            src,
            src_r: vec![None, None, None],
            origin: vec![None, None, None],
            mix,
            mix_r: None,
            len: n,
        })
    }

    fn neutral() -> SceneParams {
        SceneParams {
            objects: ["a", "b", "c"].iter().map(|i| ObjParams { id: i.to_string(), ..Default::default() }).collect(),
            global: Global { room_level: 0.0, delay_level: 0.0, ..Default::default() },
        }
    }

    fn dry(st: &Stems44, rate: u32) -> Arc<SourceBuf> {
        if rate == 44_100 {
            let v: Vec<f64> = st.mix.iter().map(|x| *x as f64).collect();
            return Arc::new(SourceBuf { l: v.clone(), r: v, rate });
        }
        let n = (st.len as f64 * rate as f64 / 44_100.0) as usize;
        let v = vec![0.0; n];
        Arc::new(SourceBuf { l: v.clone(), r: v, rate })
    }

    #[test]
    fn a_neutral_scene_reads_as_the_track() {
        let st = stems(50_000);
        let d = dry(&st, 44_100);
        let s = SceneSource::new(d.clone(), st.clone(), Arc::new(ParamsCell::new(neutral())));
        let mut x = vec![0.0; 9000];
        s.read(0, 20_000, &mut x);
        for i in 0..9000 {
            assert!((x[i] - d.l[20_000 + i]).abs() < 1e-6);
        }
    }

    #[test]
    fn reads_out_of_order_give_the_same_frames() {
        let st = stems(60_000);
        let mut p = neutral();
        p.objects[1].pan = -0.7;
        p.objects[2].width = 0.6;
        let a = SceneSource::new(dry(&st, 44_100), st.clone(), Arc::new(ParamsCell::new(p.clone())));
        let b = SceneSource::new(dry(&st, 44_100), st.clone(), Arc::new(ParamsCell::new(p)));
        // in order
        let mut whole = vec![0.0; 60_000];
        a.read(0, 0, &mut whole);
        // the same part again, after reading ahead: as made
        let mut again = vec![0.0; 5000];
        a.read(0, 30_000, &mut again);
        assert_eq!(&whole[30_000..35_000], &again[..]);
        // another source read from the middle first: the frames settle to the
        // same after the warm-up (no room, no echo)
        let mut mid = vec![0.0; 5000];
        b.read(0, 40_000, &mut mid);
        let err = mid.iter().zip(&whole[40_000..45_000]).fold(0f64, |m, (x, y)| m.max((x - y).abs()));
        assert!(err < 1e-6, "{err}");
    }

    #[test]
    fn a_change_is_in_the_next_frames_read() {
        let st = stems(40_000);
        let cell = Arc::new(ParamsCell::new(neutral()));
        let d = dry(&st, 44_100);
        let s = SceneSource::new(d.clone(), st, cell.clone());
        let mut x = vec![0.0; 8192];
        s.read(0, 0, &mut x);
        let mut p = neutral();
        for o in p.objects.iter_mut() {
            o.pan = 1.0;
        }
        cell.set(p);
        let mut y = vec![0.0; 8192];
        s.read(0, 16_384, &mut y);
        // hard right: the left side goes silent after the glide
        assert!(y[6000..].iter().all(|v| v.abs() < 1e-3), "{}", y[7000]);
        // frames made before keep what they were
        let mut z = vec![0.0; 8192];
        s.read(0, 0, &mut z);
        assert_eq!(x, z);
    }

    #[test]
    fn at_another_rate_a_neutral_scene_is_the_track() {
        let st = stems(30_000);
        let d = dry(&st, 96_000);
        let s = SceneSource::new(d.clone(), st, Arc::new(ParamsCell::new(neutral())));
        let mut x = vec![0.0; 20_000];
        s.read(1, 10_000, &mut x);
        assert!(x.iter().all(|v| v.abs() < 1e-6));
    }

    #[test]
    fn at_another_rate_the_difference_is_brought_over() {
        let st = stems(30_000);
        let mut p = neutral();
        p.objects[0].pan = -1.0;
        let d = dry(&st, 88_200);
        let s = SceneSource::new(d, st.clone(), Arc::new(ParamsCell::new(p.clone())));
        let s44 = SceneSource::new(dry(&st, 44_100), st.clone(), Arc::new(ParamsCell::new(p)));
        let mut a = vec![0.0; 10_000];
        s.read(1, 20_000, &mut a);
        let mut b = vec![0.0; 5_000];
        s44.read(1, 10_000, &mut b);
        // the right side lost object a: D there is −a, at twice the rate
        let mix = |i: usize| st.mix[i] as f64;
        let mut err = 0f64;
        for i in 100..4_900 {
            let d44 = b[i] - mix(10_000 + i);
            err = err.max((a[2 * i] - d44).abs());
        }
        assert!(err < 2e-3, "{err}");
    }

    /// The chain's frames of a track at `rate` with `live` added, read in
    /// uneven pieces from `from`.
    fn live_read(live: &mut LiveDelta, d: &SourceBuf, from: usize, n: usize) -> (Vec<f64>, Vec<f64>) {
        let (mut l, mut r) = (d.l[from..from + n].to_vec(), d.r[from..from + n].to_vec());
        let (mut at, mut step) = (0, 777);
        while at < n {
            let e = (at + step).min(n);
            live.add((from + at) as u64, &mut l[at..e], &mut r[at..e]);
            at = e;
            step = step * 3 / 2 + 1;
        }
        (l, r)
    }

    fn fixed(st: &Arc<Stems44>, cell: &Arc<ParamsCell>) -> Feed {
        let (st, cell) = (st.clone(), cell.clone());
        Box::new(move || Some((st.clone(), cell.clone())))
    }

    #[test]
    fn live_a_neutral_scene_adds_nothing() {
        let st = stems(60_000);
        let d = dry(&st, 44_100);
        let mut live = LiveDelta::new(44_100, fixed(&st, &Arc::new(ParamsCell::new(neutral()))));
        let (l, r) = live_read(&mut live, &d, 10_000, 30_000);
        for i in 0..30_000 {
            assert!((l[i] - d.l[10_000 + i]).abs() < 1e-6 && (r[i] - d.r[10_000 + i]).abs() < 1e-6, "{i}");
        }
        assert!(live.heard());
    }

    #[test]
    fn live_plays_what_the_scene_read_by_the_filter_plays() {
        for rate in [44_100u32, 88_200, 96_000] {
            let st = stems(60_000);
            let mut p = neutral();
            p.objects[0].pan = -1.0;
            p.objects[2].width = 0.4;
            let cell = Arc::new(ParamsCell::new(p));
            let d = dry(&st, rate);
            let old = SceneSource::new(d.clone(), st.clone(), cell.clone());
            let mut live = LiveDelta::new(rate, fixed(&st, &cell));
            let from = (20_000.0 * rate as f64 / 44_100.0) as usize;
            let n = (20_000.0 * rate as f64 / 44_100.0) as usize;
            let (l, r) = live_read(&mut live, &d, from, n);
            let (mut a, mut b) = (vec![0.0; n], vec![0.0; n]);
            old.read(0, from as i64, &mut a);
            old.read(1, from as i64, &mut b);
            // past the ramp in
            let skip = (RAMP_S * rate as f64) as usize + 10;
            let err = (skip..n).fold(0f64, |m, i| m.max((l[i] - a[i]).abs()).max((r[i] - b[i]).abs()));
            assert!(err < 1e-5, "{rate}: {err}");
        }
    }

    #[test]
    fn live_a_change_is_heard_in_the_next_frames() {
        let st = stems(80_000);
        let cell = Arc::new(ParamsCell::new(neutral()));
        let d = dry(&st, 44_100);
        let mut live = LiveDelta::new(44_100, fixed(&st, &cell));
        live_read(&mut live, &d, 0, 20_000);
        let mut p = neutral();
        for o in p.objects.iter_mut() {
            o.pan = 1.0;
        }
        cell.set(p);
        assert!(cell.made().0 < cell.gen(), "not made yet: on its way");
        // hard right: the left side goes silent with the renderer's glide
        // (30 ms), from the next block on
        let (l, _) = live_read(&mut live, &d, 20_000, 16_384);
        // made from where the renderer stood: the page waits for the ears to get there
        let (made, from_s) = cell.made();
        assert_eq!(made, cell.gen());
        assert!((20_000.0 / 44_100.0..20_600.0 / 44_100.0).contains(&from_s), "{from_s}");
        let peak = |a: &[f64]| a.iter().fold(0f64, |m, v| m.max(v.abs()));
        assert!(peak(&l[4_000..6_000]) < 0.2 * peak(&d.l[24_000..26_000]), "on its way after 0.1 s");
        assert!(peak(&l[12_000..]) < 1e-3, "{}", peak(&l[12_000..]));
    }

    #[test]
    fn live_goes_off_and_on_over_its_ramp() {
        let st = stems(80_000);
        let mut p = neutral();
        p.objects.iter_mut().for_each(|o| o.pan = 1.0);
        let cell = Arc::new(ParamsCell::new(p));
        let on = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let feed: Feed = {
            let (st, cell, on) = (st.clone(), cell.clone(), on.clone());
            Box::new(move || on.load(Ordering::Relaxed).then(|| (st.clone(), cell.clone())))
        };
        let d = dry(&st, 44_100);
        let mut live = LiveDelta::new(44_100, feed);
        let (l, _) = live_read(&mut live, &d, 0, 20_000);
        assert!(l[10_000..].iter().all(|v| v.abs() < 1e-3));
        on.store(false, Ordering::Relaxed);
        let ramp = (RAMP_S * 44_100.0) as usize + 1;
        let (l, _) = live_read(&mut live, &d, 20_000, 10_000);
        for i in ramp + 300..10_000 {
            assert!((l[i] - d.l[20_000 + i]).abs() < 1e-9, "off: the track itself ({i})");
        }
        assert!(!live.heard());
        on.store(true, Ordering::Relaxed);
        let (l, _) = live_read(&mut live, &d, 30_000, 10_000);
        assert!(l[ramp + 300..].iter().all(|v| v.abs() < 1e-3), "on again: the scene");
    }
}
