//! The scene's sound: each object (a separated source, mono) placed in a
//! stereo space, then a shared room and a shared echo. Runs at 44.1 kHz,
//! the separation's rate, in f64 from the source's f32 on.
//!
//! Per object:
//!   source → low cut (HP) → air (LP, closes with depth) → level (drops with depth)
//!     ├─ dry: a pan of constant power, 0 dB in the middle (a centred object
//!     │       is the source as it was), the far side late by up to 0.65 ms
//!     │       (the time difference a head gives; less for far objects)
//!     ├─ width: a late copy (9–23 ms, no lows) added to the left and taken
//!     │         from the right: it cancels in a mono fold-down
//!     ├─ room send (its own + depth) → the shared room, panned near the object
//!     └─ echo send → the shared ping-pong echo, answering from the other side
//!
//! A stereo object (a stereo record's source, stage 2) keeps its own image:
//! its sound is split along where it stood in the record and across it, then
//! turned to its new pan (a rotation: the power kept) with its width across
//! scaled by `image`. Left where it stood, with its image, it is its source
//! as it was (`a_stereo_object_left_in_place_is_itself`).
//!
//! Depth is what a listener judges distance by: level, air and the share
//! of the room. A scene whose every object is centred, near and dry is the
//! record as it was, sample for sample (`a_neutral_scene_is_the_mix`).

use serde::{Deserialize, Serialize};

pub const SR: f64 = 44_100.0;
/// A head's largest interaural delay, about.
pub const MAX_ITD_S: f64 = 0.000_65;
/// Parameters move to new values over this long (one-pole, per sample).
const GLIDE_S: f64 = 0.03;

/// One object's place and treatment, as the page sets it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ObjParams {
    pub id: String,
    /// −1 (left) … 1 (right)
    pub pan: f64,
    /// 0 (near) … 1 (far)
    pub depth: f64,
    /// 0 … 1
    pub width: f64,
    /// the room send besides depth's, 0 … 1.2
    pub reverb: f64,
    /// the echo send, 0 … 0.5
    pub delay: f64,
    /// dB
    pub level: f64,
    /// Hz, 0 = off
    pub lowcut: f64,
    /// the micro-delay's share, 0 … 1
    pub itd: f64,
    /// a stereo object's own image: 0 (folded to one point) … 1 (as it
    /// was) … 2 (twice as wide); a mono object has none
    pub image: f64,
    pub mute: bool,
    pub solo: bool,
}

impl Default for ObjParams {
    fn default() -> Self {
        ObjParams {
            id: String::new(),
            pan: 0.0,
            depth: 0.0,
            width: 0.0,
            reverb: 0.0,
            delay: 0.0,
            level: 0.0,
            lowcut: 0.0,
            itd: 1.0,
            image: 1.0,
            mute: false,
            solo: false,
        }
    }
}

/// The room, the echo and the output.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Global {
    /// the room's decay (T60), s
    pub room_decay: f64,
    /// ms
    pub room_predelay: f64,
    /// 0 … 1: how fast the tail darkens
    pub room_damp: f64,
    /// 0 … 1.5
    pub room_level: f64,
    /// ms
    pub delay_ms: f64,
    /// 0 … 0.7
    pub delay_fb: f64,
    /// 0 … 1.5
    pub delay_level: f64,
    /// dB
    pub master: f64,
    /// how much depth does, 0 … 1.5
    pub depth_amount: f64,
    /// A/B: the record as it was
    pub bypass: bool,
    /// the result folded to mono on both sides
    pub mono_check: bool,
}

impl Default for Global {
    fn default() -> Self {
        Global {
            room_decay: 1.8,
            room_predelay: 22.0,
            room_damp: 0.5,
            room_level: 0.9,
            delay_ms: 330.0,
            delay_fb: 0.25,
            delay_level: 0.8,
            master: 0.0,
            depth_amount: 1.0,
            bypass: false,
            mono_check: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SceneParams {
    pub objects: Vec<ObjParams>,
    pub global: Global,
}

impl SceneParams {
    pub fn obj(&self, id: &str) -> Option<&ObjParams> {
        self.objects.iter().find(|o| o.id == id)
    }
}

fn db(x: f64) -> f64 {
    10f64.powf(x / 20.0)
}

// ── small parts ──

/// A biquad (RBJ), transposed direct form II.
#[derive(Clone, Copy, Default)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
    /// a pass-through (no filter)
    thru: bool,
}

impl Biquad {
    fn new() -> Biquad {
        Biquad { b0: 1.0, thru: true, ..Default::default() }
    }

    fn set(&mut self, kind: u8, f: f64, q: f64) {
        let w = 2.0 * std::f64::consts::PI * (f / SR).clamp(1e-5, 0.49);
        let (s, c) = w.sin_cos();
        let alpha = s / (2.0 * q);
        let a0 = 1.0 + alpha;
        let (b0, b1, b2) = if kind == 0 {
            // low-pass
            ((1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0)
        } else {
            // high-pass
            ((1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0)
        };
        self.b0 = b0 / a0;
        self.b1 = b1 / a0;
        self.b2 = b2 / a0;
        self.a1 = -2.0 * c / a0;
        self.a2 = (1.0 - alpha) / a0;
        self.thru = false;
    }

    fn off(&mut self) {
        if !self.thru {
            *self = Biquad::new();
        }
    }

    #[inline]
    fn run(&mut self, x: f64) -> f64 {
        if self.thru {
            return x;
        }
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// A delay line read at a fractional delay (linear between samples).
#[derive(Clone)]
struct Line {
    buf: Vec<f64>,
    at: usize,
}

impl Line {
    fn new(max: usize) -> Line {
        Line { buf: vec![0.0; max.next_power_of_two().max(4)], at: 0 }
    }

    #[inline]
    fn push(&mut self, x: f64) {
        self.at = (self.at + 1) & (self.buf.len() - 1);
        self.buf[self.at] = x;
    }

    /// The sample `d` samples ago (0 = the one just pushed).
    #[inline]
    fn tap(&self, d: f64) -> f64 {
        let m = self.buf.len() - 1;
        let d = d.clamp(0.0, (m - 1) as f64);
        let i = d.floor();
        let f = d - i;
        let a = self.buf[(self.at.wrapping_sub(i as usize)) & m];
        let b = self.buf[(self.at.wrapping_sub(i as usize + 1)) & m];
        a + (b - a) * f
    }
}

/// A value that glides to its target.
#[derive(Clone, Copy)]
struct Glide {
    v: f64,
    to: f64,
}

impl Glide {
    fn at(v: f64) -> Glide {
        Glide { v, to: v }
    }

    #[inline]
    fn step(&mut self, k: f64) -> f64 {
        self.v += (self.to - self.v) * k;
        self.v
    }
}

// ── one object ──

struct Obj {
    lowcut: Biquad,
    air: Biquad,
    lowcut_r: Biquad,
    air_r: Biquad,
    /// a stereo object: where it stands in the record (its pan), as the
    /// angle's cosine and sine
    stereo: Option<(f64, f64, f64)>,
    img: Glide,
    itd: Line,
    wide: Line,
    wide_hp: Biquad,
    wide_d: f64,
    g_l: Glide,
    g_r: Glide,
    d_l: Glide,
    d_r: Glide,
    w: Glide,
    rev_l: Glide,
    rev_r: Glide,
    dly_l: Glide,
    dly_r: Glide,
    lc_f: f64,
    air_f: f64,
}

impl Obj {
    fn new(idx: usize, origin: Option<f64>) -> Obj {
        let mut wide_hp = Biquad::new();
        wide_hp.set(1, 280.0, 0.707);
        let stereo = origin.map(|p0| {
            let a0 = (p0.clamp(-1.0, 1.0) + 1.0) * std::f64::consts::FRAC_PI_4;
            (p0.clamp(-1.0, 1.0), a0.cos(), a0.sin())
        });
        Obj {
            lowcut: Biquad::new(),
            air: Biquad::new(),
            lowcut_r: Biquad::new(),
            air_r: Biquad::new(),
            stereo,
            img: Glide::at(1.0),
            itd: Line::new(64),
            wide: Line::new(1100),
            wide_hp,
            wide_d: (9.0 + 2.3 * (idx % 7) as f64) / 1000.0 * SR,
            g_l: Glide::at(1.0),
            g_r: Glide::at(1.0),
            d_l: Glide::at(0.0),
            d_r: Glide::at(0.0),
            w: Glide::at(0.0),
            rev_l: Glide::at(0.0),
            rev_r: Glide::at(0.0),
            dly_l: Glide::at(0.0),
            dly_r: Glide::at(0.0),
            lc_f: 0.0,
            air_f: 0.0,
        }
    }

    /// The targets for `p` (heard or not).
    fn aim(&mut self, p: &ObjParams, g: &Global, heard: bool, first: bool) {
        let d = p.depth.clamp(0.0, 1.0) * g.depth_amount.clamp(0.0, 1.5);
        let lc = if p.lowcut > 1.0 { p.lowcut.min(2000.0) } else { 0.0 };
        if lc != self.lc_f {
            if lc > 0.0 {
                self.lowcut.set(1, lc, 0.707);
                self.lowcut_r.set(1, lc, 0.707);
            } else {
                self.lowcut.off();
                self.lowcut_r.off();
            }
            self.lc_f = lc;
        }
        let air = 20_000.0 * 2f64.powf(-1.9 * d);
        let air = if air >= 19_000.0 { 0.0 } else { air };
        if (air - self.air_f).abs() > 1.0 {
            if air > 0.0 {
                self.air.set(0, air, 0.5);
                self.air_r.set(0, air, 0.5);
            } else {
                self.air.off();
                self.air_r.off();
            }
            self.air_f = air;
        }
        let level = if heard { db(p.level - 6.0 * d) } else { 0.0 };
        // constant power, 0 dB in the middle (the √2 is the source's, `run`);
        // a stereo object turned from where it stood to its pan
        let pan = p.pan.clamp(-1.0, 1.0);
        let a = (pan + 1.0) * std::f64::consts::FRAC_PI_4;
        let (gl, gr) = (a.cos(), a.sin());
        let p0 = self.stereo.map(|s| s.0).unwrap_or(0.0);
        // the far side late as far as the object moved out from where it stood
        let moved = if pan * p0 >= 0.0 { (pan.abs() - p0.abs()).max(0.0) } else { pan.abs() };
        let itd = moved * MAX_ITD_S * SR * p.itd.clamp(0.0, 1.5) * (1.0 - 0.5 * d.min(1.0));
        let w = p.width.clamp(0.0, 1.0) * 0.5;
        let rev = (p.reverb + 0.55 * d).clamp(0.0, 1.5) * level;
        let ra = (pan * 0.6 + 1.0) * std::f64::consts::FRAC_PI_4;
        let dly = p.delay.clamp(0.0, 0.6) * level;
        let da = (-pan * 0.5 + 1.0) * std::f64::consts::FRAC_PI_4;
        let set = |gl: &mut Glide, v: f64| {
            gl.to = v;
            if first {
                gl.v = v;
            }
        };
        set(&mut self.g_l, gl * level);
        set(&mut self.g_r, gr * level);
        set(&mut self.d_l, if pan > 0.0 { itd } else { 0.0 });
        set(&mut self.d_r, if pan < 0.0 { itd } else { 0.0 });
        set(&mut self.w, w * level);
        set(&mut self.img, p.image.clamp(0.0, 2.0));
        set(&mut self.rev_l, rev * ra.cos());
        set(&mut self.rev_r, rev * ra.sin());
        set(&mut self.dly_l, dly * da.cos());
        set(&mut self.dly_r, dly * da.sin());
    }

    fn reset(&mut self, idx: usize) {
        let (lc, air, lc_r, air_r) = (self.lowcut, self.air, self.lowcut_r, self.air_r);
        let keep = (self.g_l, self.g_r, self.d_l, self.d_r, self.w, self.rev_l, self.rev_r, self.dly_l, self.dly_r, self.img);
        let origin = self.stereo.map(|s| s.0);
        *self = Obj::new(idx, origin);
        self.lowcut = Biquad { z1: 0.0, z2: 0.0, ..lc };
        self.air = Biquad { z1: 0.0, z2: 0.0, ..air };
        self.lowcut_r = Biquad { z1: 0.0, z2: 0.0, ..lc_r };
        self.air_r = Biquad { z1: 0.0, z2: 0.0, ..air_r };
        self.lc_f = if lc.thru { 0.0 } else { self.lc_f };
        (self.g_l, self.g_r, self.d_l, self.d_r, self.w, self.rev_l, self.rev_r, self.dly_l, self.dly_r, self.img) = keep;
    }
}

// ── the room: an 8-line feedback delay network ──

const LINES: usize = 8;
const LINE_MS: [f64; LINES] = [29.7, 37.1, 41.1, 43.7, 47.9, 53.3, 59.9, 67.7];
const EARLY_L: [(f64, f64); 6] = [(7.1, 0.5), (11.3, -0.4), (17.9, 0.32), (23.4, -0.26), (31.0, 0.2), (41.7, -0.16)];
const EARLY_R: [(f64, f64); 6] = [(8.3, 0.5), (13.1, -0.4), (19.2, 0.32), (26.8, -0.26), (33.9, 0.2), (44.5, -0.16)];

struct Room {
    pre_l: Line,
    pre_r: Line,
    lines: Vec<Line>,
    len: [usize; LINES],
    g: [f64; LINES],
    damp: [Biquad; LINES],
    damp_k: f64,
    lp: [f64; LINES],
    norm: f64,
    key: (u64, u64),
    pre: f64,
}

impl Room {
    fn new() -> Room {
        let len = LINE_MS.map(|ms| (ms / 1000.0 * SR) as usize);
        Room {
            pre_l: Line::new((0.25 * SR) as usize),
            pre_r: Line::new((0.25 * SR) as usize),
            lines: len.iter().map(|&n| Line::new(n + 2)).collect(),
            len,
            g: [0.0; LINES],
            damp: [Biquad::new(); LINES],
            damp_k: 0.0,
            lp: [0.0; LINES],
            norm: 1.0,
            key: (u64::MAX, u64::MAX),
            pre: 0.0,
        }
    }

    fn set(&mut self, decay: f64, damp: f64, pre_ms: f64) {
        self.pre = (pre_ms.clamp(0.0, 200.0) / 1000.0 * SR).max(0.0);
        let key = (decay.to_bits(), damp.to_bits());
        if key == self.key {
            return;
        }
        self.key = key;
        let t60 = decay.clamp(0.2, 8.0);
        for i in 0..LINES {
            self.g[i] = 10f64.powf(-3.0 * self.len[i] as f64 / (t60 * SR));
        }
        // the tail darkens: a one-pole low-pass in each loop
        self.damp_k = (0.05 + 0.6 * damp.clamp(0.0, 1.0)).min(0.9);
        // the energy of an impulse's tail, for a level that does not follow the decay
        let mut probe = Room { key: self.key, ..Room::new() };
        probe.g = self.g;
        probe.damp_k = self.damp_k;
        probe.norm = 1.0;
        let n = (t60 * 1.2 * SR) as usize;
        let mut e = 0.0;
        for i in 0..n {
            let x = if i == 0 { 1.0 } else { 0.0 };
            let (l, r) = probe.run(x, x);
            e += l * l + r * r;
        }
        self.norm = 0.35 / (e / 2.0).sqrt().max(1e-9);
        self.clear();
    }

    fn clear(&mut self) {
        let (n, k) = (self.lines.len(), self.len);
        self.lines = (0..n).map(|i| Line::new(k[i] + 2)).collect();
        self.lp = [0.0; LINES];
        self.pre_l = Line::new((0.25 * SR) as usize);
        self.pre_r = Line::new((0.25 * SR) as usize);
        self.damp = [Biquad::new(); LINES];
    }

    #[inline]
    fn run(&mut self, l: f64, r: f64) -> (f64, f64) {
        self.pre_l.push(l);
        self.pre_r.push(r);
        let (il, ir) = (self.pre_l.tap(self.pre), self.pre_r.tap(self.pre));
        // the lines' outputs
        let mut y = [0f64; LINES];
        for i in 0..LINES {
            let v = self.lines[i].tap(self.len[i] as f64 - 1.0);
            self.lp[i] += (v - self.lp[i]) * (1.0 - self.damp_k);
            y[i] = self.lp[i] * self.g[i];
        }
        // Hadamard mixing (8 × 8, scaled to keep the energy)
        let mut h = y;
        let mut step = 1;
        while step < LINES {
            for i in (0..LINES).step_by(step * 2) {
                for j in i..i + step {
                    let (a, b) = (h[j], h[j + step]);
                    h[j] = a + b;
                    h[j + step] = a - b;
                }
            }
            step *= 2;
        }
        let s = 1.0 / (LINES as f64).sqrt();
        for i in 0..LINES {
            let inp = if i % 2 == 0 { il } else { ir };
            self.lines[i].push(h[i] * s + inp);
        }
        let mut ol = 0.0;
        let mut or = 0.0;
        for i in 0..LINES {
            if i % 2 == 0 {
                ol += y[i];
            } else {
                or += y[i];
            }
        }
        // early reflections off the predelayed input
        for &(ms, g) in &EARLY_L {
            ol += g * self.pre_l.tap(self.pre + ms / 1000.0 * SR);
        }
        for &(ms, g) in &EARLY_R {
            or += g * self.pre_r.tap(self.pre + ms / 1000.0 * SR);
        }
        (ol * self.norm, or * self.norm)
    }
}

// ── the echo: ping-pong ──

struct Echo {
    a: Line,
    b: Line,
    hp: [Biquad; 2],
    lp: [Biquad; 2],
    t: Glide,
}

impl Echo {
    fn new() -> Echo {
        let mut hp = [Biquad::new(); 2];
        let mut lp = [Biquad::new(); 2];
        for k in 0..2 {
            hp[k].set(1, 300.0, 0.707);
            lp[k].set(0, 3500.0, 0.707);
        }
        Echo { a: Line::new((2.1 * SR) as usize), b: Line::new((2.1 * SR) as usize), hp, lp, t: Glide::at(0.33 * SR) }
    }

    #[inline]
    fn run(&mut self, l: f64, r: f64, fb: f64, k: f64) -> (f64, f64) {
        let t = self.t.step(k * 0.1);
        let l = self.lp[0].run(self.hp[0].run(l));
        let r = self.lp[1].run(self.hp[1].run(r));
        let oa = self.a.tap(t - 1.0);
        let ob = self.b.tap(t - 1.0);
        self.a.push(l + ob * fb);
        self.b.push(r + oa * fb);
        (oa, ob)
    }
}

// ── the scene ──

pub struct Renderer {
    ids: Vec<String>,
    objs: Vec<Obj>,
    room: Room,
    echo: Echo,
    params: SceneParams,
    master: Glide,
    room_out: Glide,
    echo_out: Glide,
    echo_fb: Glide,
    k: f64,
    aimed: bool,
}

impl Renderer {
    /// A scene of the objects named `ids` (the order of the sources given
    /// to `run`); `origin[i]` is a stereo object's pan in the record (None:
    /// a mono object, its left channel read).
    pub fn new(ids: &[String], origin: &[Option<f64>]) -> Renderer {
        Renderer {
            ids: ids.to_vec(),
            objs: (0..ids.len()).map(|i| Obj::new(i, origin.get(i).copied().flatten())).collect(),
            room: Room::new(),
            echo: Echo::new(),
            params: SceneParams::default(),
            master: Glide::at(1.0),
            room_out: Glide::at(0.0),
            echo_out: Glide::at(0.0),
            echo_fb: Glide::at(0.0),
            k: 1.0 - (-1.0 / (GLIDE_S * SR)).exp(),
            aimed: false,
        }
    }

    pub fn params(&self) -> &SceneParams {
        &self.params
    }

    /// New parameters: glided to from where the sound is.
    pub fn set(&mut self, p: &SceneParams) {
        let first = !self.aimed;
        self.aimed = true;
        self.params = p.clone();
        let g = &p.global;
        let any_solo = p.objects.iter().any(|o| o.solo);
        let none = ObjParams::default();
        for (i, id) in self.ids.iter().enumerate() {
            let o = p.obj(id).unwrap_or(&none);
            let heard = !o.mute && (!any_solo || o.solo);
            self.objs[i].aim(o, g, heard, first);
        }
        self.room.set(g.room_decay, g.room_damp, g.room_predelay);
        let set = |gl: &mut Glide, v: f64| {
            gl.to = v;
            if first {
                gl.v = v;
            }
        };
        set(&mut self.master, db(g.master.clamp(-40.0, 12.0)));
        set(&mut self.room_out, g.room_level.clamp(0.0, 2.0));
        set(&mut self.echo_out, g.delay_level.clamp(0.0, 2.0));
        set(&mut self.echo_fb, g.delay_fb.clamp(0.0, 0.85));
        self.echo.t.to = (g.delay_ms.clamp(20.0, 2000.0) / 1000.0 * SR).max(2.0);
        if first {
            self.echo.t.v = self.echo.t.to;
        }
    }

    /// Everything back to silence (a seek): filters, lines, the room and
    /// the echo; the parameters stay where they are.
    pub fn reset(&mut self) {
        for (i, o) in self.objs.iter_mut().enumerate() {
            o.reset(i);
        }
        self.room.clear();
        let t = self.echo.t;
        self.echo = Echo::new();
        self.echo.t = t;
    }

    /// `n` samples of the scene: `src[i]` is object i's source at the same
    /// samples (left, right; a mono object's left only is read); adds
    /// nothing, writes `l` and `r`.
    pub fn run(&mut self, src: &[(&[f32], &[f32])], l: &mut [f64], r: &mut [f64]) {
        use std::f64::consts::{FRAC_1_SQRT_2, SQRT_2};
        let n = l.len();
        let k = self.k;
        for t in 0..n {
            let (mut dl, mut dr, mut sl, mut sr_, mut el, mut er) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
            for (i, o) in self.objs.iter_mut().enumerate() {
                let at = |s: &[f32]| s.get(t).copied().unwrap_or(0.0) as f64;
                let (xl, xr) = src.get(i).map(|(a, b)| (at(a), at(b))).unwrap_or((0.0, 0.0));
                // s: the object's sound along where it stood, a: across it
                // (its own width); x: its sound for the sends and the width
                let (s, a, x) = match o.stereo {
                    Some((_, c0, s0)) => {
                        let xl = o.air.run(o.lowcut.run(xl));
                        let xr = o.air_r.run(o.lowcut_r.run(xr));
                        let s = xl * c0 + xr * s0;
                        (s, -xl * s0 + xr * c0, s * FRAC_1_SQRT_2)
                    }
                    None => {
                        let x = o.air.run(o.lowcut.run(xl));
                        (x * SQRT_2, 0.0, x)
                    }
                };
                o.itd.push(s);
                o.wide.push(x);
                let (gl, gr) = (o.g_l.step(k), o.g_r.step(k));
                let (tl, tr) = (o.d_l.step(k), o.d_r.step(k));
                let img = o.img.step(k);
                let sa = if tl > 0.0 { o.itd.tap(tl) } else { s };
                let sb = if tr > 0.0 { o.itd.tap(tr) } else { s };
                let w = o.w.step(k);
                let side = if w != 0.0 || o.w.to != 0.0 { o.wide_hp.run(o.wide.tap(o.wide_d)) * w } else { 0.0 };
                // turned to the pan: a rotation (the power kept), its width scaled
                dl += sa * gl - a * img * gr + side;
                dr += sb * gr + a * img * gl - side;
                sl += x * o.rev_l.step(k);
                sr_ += x * o.rev_r.step(k);
                el += x * o.dly_l.step(k);
                er += x * o.dly_r.step(k);
            }
            let (rl, rr) = self.room.run(sl, sr_);
            let fb = self.echo_fb.step(k);
            let (ql, qr) = self.echo.run(el, er, fb, k);
            let (ro, eo, m) = (self.room_out.step(k), self.echo_out.step(k), self.master.step(k));
            l[t] = (dl + rl * ro + ql * eo) * m;
            r[t] = (dr + rr * ro + qr * eo) * m;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(n: usize, seed: u32) -> Vec<f32> {
        let mut s = seed;
        (0..n)
            .map(|_| {
                s = s.wrapping_mul(1664525).wrapping_add(1013904223);
                (s as f32 / u32::MAX as f32 - 0.5) * 0.5
            })
            .collect()
    }

    fn neutral(ids: &[&str]) -> SceneParams {
        SceneParams {
            objects: ids.iter().map(|i| ObjParams { id: i.to_string(), ..Default::default() }).collect(),
            global: Global { room_level: 0.0, delay_level: 0.0, ..Default::default() },
        }
    }

    #[test]
    fn a_neutral_scene_is_the_mix() {
        let ids: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        let s: Vec<Vec<f32>> = (0..3).map(|i| noise(10_000, i + 1)).collect();
        let mut r = Renderer::new(&ids, &[]);
        r.set(&neutral(&["a", "b", "c"]));
        let (mut l, mut rr) = (vec![0.0; 10_000], vec![0.0; 10_000]);
        let src: Vec<(&[f32], &[f32])> = s.iter().map(|v| (v.as_slice(), v.as_slice())).collect();
        r.run(&src, &mut l, &mut rr);
        for i in 0..10_000 {
            let mix: f64 = s.iter().map(|v| v[i] as f64).sum();
            assert!((l[i] - mix).abs() < 1e-9 && (rr[i] - mix).abs() < 1e-9, "{i}: {} {} {}", l[i], rr[i], mix);
        }
    }

    #[test]
    fn a_hard_left_object_is_left_with_the_right_late() {
        let ids = vec!["a".to_string()];
        let x = noise(4000, 3);
        let mut p = neutral(&["a"]);
        p.objects[0].pan = -1.0;
        let mut r = Renderer::new(&ids, &[]);
        r.set(&p);
        let (mut l, mut rr) = (vec![0.0; 4000], vec![0.0; 4000]);
        r.run(&[(&x[..], &x[..])], &mut l, &mut rr);
        let e = |v: &[f64]| v.iter().map(|a| a * a).sum::<f64>();
        assert!(e(&rr) < 1e-20, "nothing on the right at a hard left pan");
        // +3 dB on the left: the pan keeps the power
        let ex: f64 = x.iter().map(|a| (*a as f64) * (*a as f64)).sum();
        assert!((e(&l) / ex - 2.0).abs() < 1e-6);
    }

    #[test]
    fn width_cancels_in_mono() {
        let ids = vec!["a".to_string()];
        let x = noise(20_000, 5);
        let mut p = neutral(&["a"]);
        p.objects[0].width = 1.0;
        let mut r = Renderer::new(&ids, &[]);
        r.set(&p);
        let (mut l, mut rr) = (vec![0.0; 20_000], vec![0.0; 20_000]);
        r.run(&[(&x[..], &x[..])], &mut l, &mut rr);
        let side: f64 = l.iter().zip(&rr).map(|(a, b)| (a - b).powi(2)).sum();
        assert!(side > 1.0, "the copy widens");
        for i in 0..20_000 {
            assert!(((l[i] + rr[i]) / 2.0 - x[i] as f64).abs() < 1e-9);
        }
    }

    #[test]
    fn the_room_rings_and_its_level_does_not_follow_the_decay() {
        let ids = vec!["a".to_string()];
        let mut x = vec![0f32; 3 * 44_100];
        x[0] = 1.0;
        let energy = |decay: f64| {
            let mut p = neutral(&["a"]);
            p.objects[0].reverb = 1.0;
            p.objects[0].mute = false;
            p.global.room_level = 1.0;
            p.global.room_decay = decay;
            let mut r = Renderer::new(&ids, &[]);
            r.set(&p);
            let (mut l, mut rr) = (vec![0.0; x.len()], vec![0.0; x.len()]);
            r.run(&[(&x[..], &x[..])], &mut l, &mut rr);
            // the tail only: past the dry impulse
            l[1..].iter().chain(&rr[1..]).map(|a| a * a).sum::<f64>()
        };
        let (a, b) = (energy(1.0), energy(2.5));
        assert!(a > 1e-3 && b > 1e-3);
        assert!((10.0 * (a / b).log10()).abs() < 3.0, "{a} {b}");
    }

    #[test]
    fn a_muted_object_is_silent_even_in_the_sends() {
        let ids = vec!["a".to_string()];
        let x = noise(10_000, 9);
        let mut p = neutral(&["a"]);
        p.objects[0].mute = true;
        p.objects[0].reverb = 1.0;
        p.objects[0].delay = 0.5;
        p.global.room_level = 1.0;
        p.global.delay_level = 1.0;
        let mut r = Renderer::new(&ids, &[]);
        r.set(&p);
        let (mut l, mut rr) = (vec![0.0; 10_000], vec![0.0; 10_000]);
        r.run(&[(&x[..], &x[..])], &mut l, &mut rr);
        assert!(l.iter().chain(&rr).all(|v| v.abs() < 1e-12));
    }

    fn stereo_src(n: usize) -> (Vec<f32>, Vec<f32>) {
        // a source at −0.4 with some width of its own
        let (a, b) = (noise(n, 21), noise(n, 22));
        let t = (-0.4f64 + 1.0) * std::f64::consts::FRAC_PI_4;
        let l = a.iter().zip(&b).map(|(x, y)| (*x as f64 * t.cos() * 1.4 + *y as f64 * 0.2) as f32).collect();
        let r = a.iter().zip(&b).map(|(x, y)| (*x as f64 * t.sin() * 1.4 - *y as f64 * 0.2) as f32).collect();
        (l, r)
    }

    #[test]
    fn a_stereo_object_left_in_place_is_itself() {
        let ids = vec!["a".to_string()];
        let (sl, sr) = stereo_src(8000);
        let mut p = neutral(&["a"]);
        p.objects[0].pan = 0.3; // anything: set below
        let mut r = Renderer::new(&ids, &[Some(-0.4)]);
        p.objects[0].pan = -0.4;
        r.set(&p);
        let (mut l, mut rr) = (vec![0.0; 8000], vec![0.0; 8000]);
        r.run(&[(&sl[..], &sr[..])], &mut l, &mut rr);
        for i in 0..8000 {
            assert!((l[i] - sl[i] as f64).abs() < 1e-6 && (rr[i] - sr[i] as f64).abs() < 1e-6, "{i}");
        }
    }

    #[test]
    fn a_stereo_object_moved_keeps_its_power_and_folds_with_image_zero() {
        let ids = vec!["a".to_string()];
        let (sl, sr) = stereo_src(20_000);
        let e_in: f64 = sl.iter().chain(&sr).map(|v| (*v as f64).powi(2)).sum();
        let mut p = neutral(&["a"]);
        p.objects[0].pan = 0.6;
        p.objects[0].itd = 0.0;
        let mut r = Renderer::new(&ids, &[Some(-0.4)]);
        r.set(&p);
        let (mut l, mut rr) = (vec![0.0; 20_000], vec![0.0; 20_000]);
        r.run(&[(&sl[..], &sr[..])], &mut l, &mut rr);
        let (el, er) = (l.iter().map(|v| v * v).sum::<f64>(), rr.iter().map(|v| v * v).sum::<f64>());
        assert!(((el + er) / e_in - 1.0).abs() < 1e-6, "the turn keeps the power");
        assert!(er > 2.0 * el, "now on the right: {el} {er}");
        // image 0: one point, at the pan
        p.objects[0].image = 0.0;
        p.objects[0].pan = 0.0;
        let mut r = Renderer::new(&ids, &[Some(-0.4)]);
        r.set(&p);
        r.run(&[(&sl[..], &sr[..])], &mut l, &mut rr);
        for i in 0..20_000 {
            assert!((l[i] - rr[i]).abs() < 1e-9);
        }
    }
}
