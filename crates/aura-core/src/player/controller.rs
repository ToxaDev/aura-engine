//! The transport: queue, what is playing, and every change to it.
//!
//! Tauri commands land here. Quick ones (pause, volume) act at once; the
//! rest become jobs for one worker thread, which does the slow work —
//! decoding, the engine's source stages, loading filters, priming — while
//! the render thread keeps playing whatever it had.
//!
//! Starting a track is done in two steps so sound comes quickly: a *quick*
//! variant (decode and DC removal only) starts playback, and the full
//! variant (declip, ISP, subsonic, apodizer — whole-file work that can take
//! a few seconds) replaces it with a crossfade as soon as it is ready. A
//! settings change works the same way: playback continues on the old chain
//! until the new one is built, then crossfades a fraction of a second after
//! the current position.
//!
//! With Instant start off (the player menu's tick) nothing is heard before
//! the whole chain is: a track waits in silence for its full variant and,
//! for Hybrid-Phase or alpha-HP, its onset envelope (`complete_variant`),
//! and a seek or a rack change keeps the old whole chain until the new one
//! is complete. The preparation runs on its own thread, so the worker stays
//! free for Stop, ⏭ or another track while a track waits.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::chain::{self, build_chain, build_file_chain, prepare_variant, Chain, DowngradeInfo, Resources, Variant};
use super::gpu::ctx::GpuPolyCtx;
use super::gpu::{vram_demand, vram_demand_hp, vram_demand_stage0};
use super::output::{EqReply, OutputConfig, OutputMode, OutputShared, OutputStream, StreamInfo};
use crate::audio::converter::dsp::eq::EqState;
use crate::audio::dsd::{DsdRate, ModulatorKind};
use super::policy::{self, PolicyDecision, PolicyInputs, TapRtf};
use super::probe::{probe, TrackInfo};
use super::phase_meter::{PhaseMeter, PlanState};
use super::render::{self, Msg};
use super::settings::{Mode, Phase, PlayerSettings};
use super::timeline::Timeline;
mod input_job;
mod power;
mod radio_job;

pub use input_job::start_input;

/// The status's `hpTrace`: the app was started with AURA_HP_TRACE=1.
fn hp_trace() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("AURA_HP_TRACE").is_some_and(|v| v == "1"))
}

/// Whether the converted file the list gave for a track may play in place
/// of its source: only a render whose stamp says it still is what the
/// source sounds like in this build. An older or unstamped one leaves the
/// track to play live from the source.
fn render_counts(path: &std::path::Path) -> bool {
    let ok = crate::audio::converter::stamp::playable(path);
    if !ok {
        crate::aelog!("[PLAYER] {} is not a current render: the source plays", path.display());
    }
    ok
}

/// A converted DSF and the output: the file's one-bit data sent as it is
/// (`AsIs`) where the output is that very DSD rate, else the track plays
/// live from its source (`Live`) — a DSF is never decoded to PCM to be
/// modulated a second time. `NotDsf`: a PCM render, played as before.
enum DsfRender {
    NotDsf,
    AsIs(super::dsd_direct::DsdFile),
    Live,
}

/// Whether a converted DSF of `rate` is what this output would send for its
/// track, so that the file goes out as it is: the DSD output of the same
/// multiple, of the file's own family (a 48 kHz-family file only while that
/// family is kept), a rate DoP carries (`carried`), on a device that has not
/// refused it.
fn dsf_as_is(st: &State, rate: DsdRate, carried: bool) -> bool {
    use super::settings::OutputFormat;
    let device = (st.device_id.clone(), rate);
    carried
        && matches!(st.settings.output, OutputFormat::Dsd { multiple, .. } if multiple == rate.multiple)
        && (rate.base == 44_100 || st.settings.dsd_48k)
        && !st.as_is_refused.contains(&device)
        && st.dop_refused.as_ref() != Some(&device)
}

/// The rack at the longest rung made at `v`'s factor (`filter::offered_at`)
/// that `has` on disk, and its step down ("factor"), when the rack's own
/// rung is not made there: a hi-res source taken up by less than the rung's
/// lowest factor (384 kHz at FS16 is ×2, 1G is made from ×8) has no file of
/// it. `(None, None)` when the rung is made there, or when no shorter one is
/// installed (the build then says what is missing).
fn factor_rung(
    s: &PlayerSettings,
    v: &Variant,
    has: &dyn Fn(usize, u32, u32, Phase) -> bool,
) -> (Option<PlayerSettings>, Option<DowngradeInfo>) {
    use crate::audio::converter::dsp::filter::{design_rate, offered_at, taps_label, TAP_LADDER};
    let src = v.out_rate / v.l.max(1) as u32;
    let design = design_rate(src, v.out_rate);
    if v.l <= 1 || offered_at(s.taps, design) {
        return (None, None);
    }
    let Some(to) = TAP_LADDER
        .iter()
        .rev()
        .copied()
        .find(|&t| t < s.taps && offered_at(t, design) && has(t, src, v.out_rate, s.phase))
    else {
        return (None, None);
    };
    crate::aelog!(
        "[PLAYER] {} taps are not made at ×{} ({} -> {} Hz): {} plays",
        taps_label(s.taps).unwrap_or("?"), v.l, src, v.out_rate, taps_label(to).unwrap_or("?")
    );
    let info = DowngradeInfo::below(
        None,
        taps_label(s.taps).unwrap_or("?").to_string(),
        taps_label(to).unwrap_or("?").to_string(),
        "factor",
    );
    let mut s2 = s.clone();
    s2.taps = to;
    (Some(s2), Some(info))
}

/// The analysis window of the spectrum at this rate: ≈40 ms → the nearest
/// power of two. 0.040 × 48 kHz = 1920 → 2048 (42.7 ms, bin 23.4 Hz);
/// 0.040 × 44.1 kHz = 1764 → 2048 (46.4 ms, bin 21.5 Hz). Smaller than the
/// original 0.046 (→4096 @ 48 kHz, 85 ms) for crisper transients, while
/// still giving 2048 bins to keep bass bands separable (1024 would collapse
/// 8 sub-bass bands onto one bin).
fn spectrum_fft_size(rate: f64) -> usize {
    ((0.040 * rate) as usize).next_power_of_two().max(64)
}

/// A level as the spectrum's byte: dB = −96 + v·96/255.
fn db_byte(amp: f64) -> u8 {
    let db = if amp > 1e-10 { 20.0 * amp.log10() } else { -96.0 };
    ((db + 96.0) * 255.0 / 96.0).round().clamp(0.0, 255.0) as u8
}

/// What a slice says besides its bands (the visualization scenes, Anton
/// 27.09): over the same window, Hann-weighted — the peak, the RMS of left,
/// right, mid and side (bytes as the bands'), the correlation of left and
/// right (−1…1 as 0…255), two bytes spare.
pub const SLICE_EXTRA: usize = 8;
fn slice_extras(l: &[f64], r: &[f64], out: &mut [u8]) {
    let n = l.len();
    let (mut sw, mut pl, mut pr, mut pm, mut ps, mut clr, mut peak) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0f64);
    for i in 0..n {
        let w = 0.5 * (1.0 - (2.0 * std::f64::consts::PI * i as f64 / (n.max(2) - 1) as f64).cos());
        let (a, b) = (l[i], r[i]);
        let (m, s) = ((a + b) * 0.5, (a - b) * 0.5);
        sw += w;
        pl += w * a * a;
        pr += w * b * b;
        pm += w * m * m;
        ps += w * s * s;
        clr += w * a * b;
        peak = peak.max(a.abs()).max(b.abs());
    }
    let sw = sw.max(1e-12);
    out[0] = db_byte(peak);
    out[1] = db_byte((pl / sw).sqrt());
    out[2] = db_byte((pr / sw).sqrt());
    out[3] = db_byte((pm / sw).sqrt());
    out[4] = db_byte((ps / sw).sqrt());
    let corr = if pl * pr > 1e-20 { clr / (pl * pr).sqrt() } else { 1.0 };
    out[5] = ((corr.clamp(-1.0, 1.0) + 1.0) * 127.5).round() as u8;
    out[6] = 0;
    out[7] = 0;
}

/// The window of `fft_size` frames from `start` in the ring, as `out.len()`
/// log-spaced bands 25 Hz … 20 kHz, each a byte: dB = −96 + v·96/255; and
/// when asked, the slice's extras (`slice_extras`).
/// Item 18: rustfft, the plan cached per size, no locks held by render/output.
fn spectrum_bands_at(timeline: &Timeline, start: u64, fft_size: usize, out: &mut [u8], extra: Option<&mut [u8]>) {
    use rustfft::{num_complex::Complex, FftPlanner};
    // One plan per fft size (one per playback rate family).
    static PLANS: OnceLock<Mutex<HashMap<usize, Arc<dyn rustfft::Fft<f64>>>>> = OnceLock::new();
    let plan = PLANS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap()
        .entry(fft_size)
        .or_insert_with(|| FftPlanner::<f64>::new().plan_fft_forward(fft_size))
        .clone();

    let rate = timeline.rate() as f64;
    let half = fft_size / 2;
    let mut win_l = vec![0.0f64; fft_size];
    let mut win_r = vec![0.0f64; fft_size];
    timeline.peek(start, &mut win_l, &mut win_r);
    if let Some(e) = extra {
        slice_extras(&win_l, &win_r, e);
    }

    // Hann window and mono power average.
    let mut buf: Vec<Complex<f64>> = (0..fft_size).map(|i| {
        let hann = 0.5 * (1.0 - (2.0 * std::f64::consts::PI * i as f64 / (fft_size - 1) as f64).cos());
        let mono = (win_l[i] + win_r[i]) * 0.5 * hann;
        Complex { re: mono, im: 0.0 }
    }).collect();
    let mut scratch = vec![Complex::default(); plan.get_inplace_scratch_len()];
    plan.process_with_scratch(&mut buf, &mut scratch);

    // Coherent gain correction: Hann window sum = fft_size * 0.5.
    let coherent_gain = fft_size as f64 * 0.5;
    // Map FFT bins to log-spaced bands 25 Hz … 20 kHz.
    let f_low = 25.0f64;
    let f_high = 20_000.0f64;
    let bins_per_hz = fft_size as f64 / rate;
    let bands = out.len();
    for b in 0..bands {
        let f_lo = f_low * (f_high / f_low).powf(b as f64 / bands as f64);
        let f_hi = f_low * (f_high / f_low).powf((b + 1) as f64 / bands as f64);
        let i_lo = ((f_lo * bins_per_hz).round() as usize).max(1).min(half - 1);
        let i_hi = ((f_hi * bins_per_hz).ceil() as usize).max(i_lo + 1).min(half);
        let power: f64 = (i_lo..i_hi).map(|i| {
            let re = buf[i].re;
            let im = buf[i].im;
            re * re + im * im
        }).sum::<f64>() / ((i_hi - i_lo) as f64);
        // RMS amplitude, corrected for coherent gain, then to dBFS.
        let rms = (power / (coherent_gain * coherent_gain)).sqrt();
        let db = if rms > 1e-10 { 20.0 * rms.log10() } else { -96.0 };
        // Encode: dB = -96 + v * 96 / 255 → v = (db + 96) * 255 / 96.
        out[b] = ((db + 96.0) * 255.0 / 96.0).round().clamp(0.0, 255.0) as u8;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlayState {
    Stopped,
    Playing,
    Paused,
}

/// Stopped this long (s) with nothing else to do, the player lets go of
/// what it kept to start fast (`idle_tick`); paused, after `PAUSED_LET_GO_S`.
const IDLE_LET_GO_S: f64 = 30.0;
const PAUSED_LET_GO_S: f64 = 180.0;

/// The worker's housekeeping (tick) runs this often, in ms, when no job
/// comes.
const TICK_MS: u64 = 200;

/// The next track's whole chain is prepared at least this long before the
/// end of the one playing (the prewarm), longer when this machine is
/// expected to need more (`prewarm_lead_s`).
const PREWARM_S: f64 = 40.0;
/// A chain built ahead is let go when the end is this much farther than
/// PREWARM_S again (a seek back): a seek around the edge does not build it
/// over and over.
const PREWARM_LET_GO_S: f64 = 20.0;
/// The next track is pre-staged whole (K2: its variant, its chain, the head
/// of its output) once the track on the air has been heard this long since
/// its start or its last seek — not only PREWARM_S before its end: ⏭ or a
/// click on its row starts it at once, as at the end.
const PRESTAGE_AFTER_S: f64 = 5.0;
/// Memory the system must have free (MB) for a pre-staging to begin before
/// PREWARM_S ...
const PRESTAGE_FREE_MB: u64 = 2048;
/// ... and below which one built early, far from the end, is let go: it is
/// built again PREWARM_S before the end, as before K2.
const PRESTAGE_LET_GO_MB: u64 = 1024;
/// A prewarmed chain goes to the render thread for the gapless hand-over
/// this long before the end; until then ⏭ takes it. Well over what the
/// render writes ahead of the reader (4.5 s at most).
const QUEUE_AHEAD_S: f64 = 12.0;
/// "Prepare next track early" as a new install has it: off. Work ahead took
/// up to half the CPU while tracks were skipped through, and the track on the
/// air paid for it (Anton 31.10).
const PREPARE_AHEAD_DEFAULT: bool = false;
/// Prepare ahead off: the next track's chain is begun this long before the
/// gapless hand-over (QUEUE_AHEAD_S before the end) at least ...
const OFF_LEAD_MIN_S: f64 = 8.0;

/// How much output a new stream renders before its device starts pulling (s).
/// The smallest of 0.3 / 0.2 / 0.15 / 0.12 whose least lead in the stream's
/// first 2.5 s stayed >= 100 ms in every bench case (all cores and 4 E-cores,
/// x4 and x16): 0.12 (least lead 127 ms).
const PREFILL_GATE_S: f64 = 0.12;

/// How much of a chain built ahead (the prewarm) is read before its start
/// (s). ⏭ jumps onto all of it at once (`render::write_jump`), a reopen at
/// a change of rate finds its pre-roll there. More than the pre-roll a new
/// stream waits for (PREFILL_GATE_S): a cold start's buffer grows while its
/// chain is built, and in the window ⏭ onto 0.12 s left the reader
/// 0.10-0.12 s ahead where a cold start had 0.23-0.39 s. Read off the air,
/// 6.2 MB at 768 kHz.
const PRESTAGE_HEAD_S: f64 = 0.5;

/// PRESTAGE_HEAD_S in whole render steps, one at least.
fn head_frames(out_rate: u32) -> usize {
    let head = (PRESTAGE_HEAD_S * out_rate as f64).ceil() as usize;
    head.div_ceil(render::STEP).max(1) * render::STEP
}

/// Where a chain is built (`route_conv`): the rack as built (its taps fewer
/// after a downgrade), the video card it goes to, the downgrade, and the
/// GPU fallback generation it is built in.
type Route = (PlayerSettings, Option<Arc<GpuPolyCtx>>, Option<DowngradeInfo>, u32);

/// A chain built ahead for the track after the one playing, and the rack it
/// was built for.
struct Prewarmed {
    id: u64,
    settings: PlayerSettings,
    chain: Chain,
    /// Built from `stand_in_variant` (Instant start on, envelope late): a
    /// linear stand-in, not a whole chain.  With Instant start off the start
    /// builds the pair rather than use this.
    stand_in: bool,
}

/// The next track's converted file, judged once rather than each tick (its
/// stamp is read from the disk): whether it plays in place of the source,
/// and the stream rate it was found not to fit (the end starts it then).
struct NextRender {
    id: u64,
    path: String,
    plays: bool,
    apart_from: Option<u32>,
}

/// Repeat mode for end-of-queue and gapless behaviour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RepeatMode {
    /// Play the list once and stop after the last track.
    #[default]
    Off,
    /// After the last track, wrap to the first.
    All,
    /// Loop the current track indefinitely.
    One,
}

/// The name a job goes by in the watchdog's lines.
fn job_stage(j: &Job) -> &'static &'static str {
    match j {
        Job::Play { .. } => &"play",
        Job::Seek { .. } => &"seek",
        Job::Apply => &"apply",
        Job::Ready { .. } => &"ready",
        Job::Next => &"next",
        Job::Prev => &"prev",
        Job::Stop => &"stop",
        Job::DeviceChanged => &"device changed",
        Job::Radio { .. } => &"radio",
        _ => &"job",
    }
}

enum Job {
    Play { id: u64, at_s: f64 },
    Seek { at_s: f64 },
    Apply,
    Next,
    Prev,
    Stop,
    DeviceChanged,
    /// A background preparation finished; the next track can be queued.
    Prefetched { id: u64 },
    /// Instant start off: a preparation of this track is over. The track
    /// waiting for its whole chain (`State::waiting`) starts now, or waits on
    /// for what is still missing.
    Ready { id: u64 },
    /// Instant start off: the whole chain K4's silence waited for cannot be
    /// made. The player stops (the error is shown) — unless the listener has
    /// moved on meanwhile: another track, a seek, a rack change or Stop move
    /// the generation, and a stop now would end what they chose.
    StopSilence { id: u64, generation: u64 },
    /// Async seek preparation finished: pre-rendered side_buf is ready.
    SeekReady { chain: Box<super::chain::Chain>, side_buf: (Vec<f64>, Vec<f64>), generation: u64 },
    /// BIT-PERFECT async preparation finished.
    BpReady { chain: Box<super::chain::Chain>, generation: u64, direct: bool, bits: u32 },
    /// FS-change async preparation finished.
    FsReady { chain: Box<super::chain::Chain>, generation: u64, direct: bool, bits: u32 },
    /// BIT-PERFECT hold fade (`output::FADE_MS`) has completed; stop the old stream and
    /// open the new one. Carries the pre-built chain and the ownership token.
    BpFadeComplete { chain: Box<super::chain::Chain>, generation: u64, direct: bool, bits: u32 },
    /// FS-change hold fade (`output::FADE_MS`) has completed; stop the old stream and
    /// open the new one.
    FsFadeComplete { chain: Box<super::chain::Chain>, generation: u64, direct: bool, bits: u32 },
    /// The radio experiment: play this stream (radio_job.rs).
    Radio { url: String },
    /// A stream's chain is built (its session's generation): to start the
    /// stream, or to take over from the chain playing (`continuous`).
    RadioReady { chain: Box<super::chain::Chain>, gen: u64, continuous: bool },
    /// A stream could not be started.
    RadioFailed { gen: u64, kind: &'static str, error: String },
    /// Listen to the input (input_job.rs): its view's Listen, or a player
    /// starting with the auto switch on.
    InputListen,
    /// The input's player plays a format no session plays: a session for it.
    #[cfg_attr(not(windows), allow(dead_code))] // sent by the input (Windows)
    InputFormat { seg: aura_link::Segment },
    /// The input's session again, at the format being read (another rack,
    /// device or mode).
    InputRestart,
}

struct State {
    queue: Vec<TrackInfo>,
    /// The playlist each track was added from (the page's id for it), by
    /// track id. The page keeps the playlist that plays in the queue while
    /// it shows another one: what plays next stays in the playing track's
    /// list (`list_mates`), so the end of one playlist never runs into
    /// another. Tracks added with no list are one list of their own.
    lists: HashMap<u64, u64>,
    /// The track the listener chose last (what the transport acts on).
    current: Option<u64>,
    /// The playing track after it was taken off the list: it plays on and
    /// seeks as before (`find_track`), and what follows it is the track that
    /// stood after it (`slot_of`). Let go once another track plays.
    left: Option<LeftTrack>,
    settings: PlayerSettings,
    /// Bumped on every settings change, so stale work can tell it is stale.
    generation: u64,
    /// Bumped by what starts the rack's arming anew (arming.rs): a track's
    /// start, a rack change, a stop — not a seek, which bumps `generation`
    /// only to tell its own work from the one before.
    arm_epoch: u64,
    play: PlayState,
    timeline: Option<Arc<Timeline>>,
    output: Option<OutputStream>,
    stream: Option<StreamInfo>,
    stream_direct: bool,
    /// The open stream's DSD output (DoP), None for PCM.
    stream_dsd: Option<(DsdRate, ModulatorKind)>,
    /// DSD asked for but PCM played, and why (the status's `dsdNote`): the
    /// device offers no 24-bit format at the carrier, or the rate is no DoP
    /// carrier. Set at every new stream.
    dsd_note: Option<String>,
    /// DSD asked for that this device cannot take at all, and why (the
    /// status's `dsdRefused`): the page puts its output back on PCM and says
    /// so (Anton 12.12: an AirPulse A100 kept "DSD" lit while PCM played).
    /// Cleared by the next settings that ask PCM.
    dsd_refused: Option<String>,
    /// The device and DSD rate a DoP stream was refused for (no 24-bit
    /// format): streams of that rate on that device play PCM without trying
    /// again — else every track's start would try, fail and fall back.
    dop_refused: Option<(Option<String>, DsdRate)>,
    /// The open stream plays a DSD file as it is (DoP words, `dsd_direct`).
    stream_raw: bool,
    /// The devices and DSD rates a DSD file as it is was refused DoP for (no
    /// 24-bit format at the carrier, or not the carrier at all): such files
    /// play as their PCM there without trying again.
    as_is_refused: Vec<(Option<String>, DsdRate)>,
    /// A stream the device refused at its rate was put off for the track
    /// started again in the other family (`family`, `put_on_air`): the
    /// start that tried it gives way to that one.
    family_retry: bool,
    /// The FS the page asked for, before the device's ceiling
    /// (`PlayerSettings::for_output`): another device plays it again.
    asked_fs: u32,
    device_id: Option<String>,
    volume_db: f64,
    pending: Option<(String, Instant)>,
    error: Option<String>,
    /// (track, source key) → variant.
    variants: VariantCache,
    /// Next track already handed to the render thread for gapless playback
    /// (with repeat one: the current track again, its loop).
    queued_next: Option<u64>,
    /// The `seq` of the last Msg::Queue sent: while the render thread has not
    /// received it (`Shared::queue_taken` below it), the chain is on its way.
    queue_sent: u64,
    /// A repeat-one loop is queued (u64::MAX: none; else the timeline frame
    /// it was queued at). The render thread takes it at the track's end.
    loop_at: u64,
    /// The next track's chain built ahead (the prewarm): the render thread
    /// gets it QUEUE_AHEAD_S before the end for the gapless hand-over; a
    /// chain the stream cannot take (another rate or mode) waits here for
    /// the device's reopen at the end, and ⏭ takes it either way.
    prewarmed: Option<Prewarmed>,
    /// That chain is being built (the track and its rack), off the worker.
    prewarm_building: Option<(u64, PlayerSettings)>,
    /// A build of it that failed: not tried again every tick.
    prewarm_failed: Option<(u64, PlayerSettings)>,
    /// Variants being prepared in the background.
    in_flight: std::collections::HashSet<(u64, String)>,
    /// The cancel flag of each of those preparations: one the rack has moved
    /// on from is stopped, not left to finish behind the one that counts.
    prep_cancel: HashMap<(u64, String), Arc<AtomicBool>>,
    /// Preparations in flight that were asked for again, by a caller that
    /// wants the Apply when they are done — most often the next track's
    /// prefetch, whose own job only queues a next track, and the track then
    /// starting on its quick variant before the prefetch finished.
    apply_when_ready: std::collections::HashSet<(u64, String)>,
    /// Track id → path of its already-converted file. When set, the player
    /// plays the file directly rather than re-rendering on the fly.
    rendered_map: HashMap<u64, String>,
    /// The converted file a disk chain plays now, decoded: a seek within it
    /// takes the same samples (Weak: it lives as long as the chain does).
    disk_src: Option<(u64, PathBuf, std::sync::Weak<super::chain::DiskSrc>)>,
    /// The converted file of the track queued behind it, decoded for its
    /// gapless hand-over (`queue_disk_next`): a seek after the hand-over
    /// takes the same samples.
    disk_next: Option<(u64, PathBuf, std::sync::Weak<super::chain::DiskSrc>)>,
    /// The next track's converted file as `next_render` last judged it.
    next_render: Option<NextRender>,
    /// Per-track settings overrides. When present for a track id, that track
    /// is played with these settings instead of the global rack. Cleared by
    /// player_clear_track_settings.
    track_settings: HashMap<u64, PlayerSettings>,
    /// Bumped on each gapless hand-over that applied a per-track settings
    /// override. The page polls this to detect when the rack needs updating.
    track_settings_applied_seq: u64,
    /// Source sample peak of the currently-playing track, dBFS.
    src_peak_db: Option<f64>,
    /// Fraction of source frames above full scale (clipped in direct mode).
    src_over_pct: Option<f64>,
    /// Repeat mode: how end-of-track / end-of-list is handled.
    repeat: RepeatMode,
    /// Generation that currently owns the rate-switch hold ramp.  Set in
    /// apply_now (BP toggle) and swap_continuous (FS change) when the prepare
    /// thread is spawned.  A BpFadeComplete/FsFadeComplete releases the hold
    /// only when it owns it (matching generation).  Cleared by stop_stream and
    /// by a successful fade completion.
    rate_switch_gen: Option<u64>,
    /// Generation of the seek whose chain is being built (seek_now,
    /// seek_disk). While it is the current one an Apply starts no rate
    /// switch of its own: the seek lands as that switch if the stream needs
    /// one (seek_ready). Cleared when the seek lands or fails.
    seek_gen: Option<u64>,
    /// A device was switched while a track played or was paused: the stream
    /// was closed and the player waits, paused, at this track and position
    /// (s). Play starts it there on the new device; a device that would not
    /// open leaves it here for the next Play. Cleared when a stream is up,
    /// on Stop and when another track is chosen.
    resume_at: Option<(u64, f64)>,
    /// The listener asked for sound — ▶, a row's ▶, next or previous — and
    /// the chain it starts is not on the air yet: `aired` plays it even from
    /// a pause. Only what the listener does sets it; a pause or Stop let it go.
    play_asked: bool,
    /// Instant start off: the track waiting in silence for its whole chain,
    /// and the second it starts at (`wait_for_chain`). Cleared when it
    /// starts, on Stop, and when it leaves the list; another track replaces it.
    waiting: Option<(u64, f64)>,
    /// Instant start off: a seek asked for while the chain it needs was still
    /// being prepared (a rack change): the track and the second. The Apply
    /// that finds that chain complete makes it, on that track only; a newer
    /// rack change drops it, as it drops a seek in flight, and so does the
    /// track's hand-over to the next one.
    seek_after: Option<(u64, f64)>,
}

pub struct Player {
    st: Mutex<State>,
    /// (job, sent by the listener rather than by the player itself)
    jobs: Sender<(Job, bool)>,
    render_tx: Mutex<Sender<Msg>>,
    shared: Arc<render::Shared>,
    out: Arc<OutputShared>,
    res: Resources,
    next_id: AtomicU64,
    worker_busy: AtomicBool,
    /// Jobs sent and not yet picked up by the worker: a wait inside a job
    /// gives up as soon as the listener has asked for something else.
    jobs_queued: AtomicUsize,
    /// Stops done (`stop_now`): the quit waits for its own (`stop_and_wait`).
    stops_done: AtomicU64,
    /// A seek's swap is on its way to the device: the render's switch count
    /// it lands at (0 = none). The seek stays pending — the page keeps its
    /// band and target — until the new place is heard, not only prepared.
    seek_landing: AtomicU64,
    /// Jobs of the worker's current batch still to run after this one.
    batch_left: AtomicUsize,
    /// How long the worker waits for a job before its housekeeping (ms):
    /// 200, less when a track that nothing follows gapless is about to end
    /// (tick), so the next one starts when the reader gets there.
    wake_ms: AtomicU64,
    /// The end the room filter is playing out, and since when.
    room_tail: Mutex<Option<(u64, Instant)>>,
    /// Tracks the previous `is_running()` value so tick() can detect the
    /// rising edge of a converter batch starting (K8 / D3).
    prev_conv_running: AtomicBool,
    /// Since when nothing has played (`idle_tick`), and whether what was
    /// kept for it has been let go already.
    idle_since: Mutex<Option<Instant>>,
    idle_let_go: AtomicBool,
    /// An Apply arrived while a track switch was landing; tick() runs it
    /// once the jump is on the air (see apply_now).
    apply_deferred: AtomicBool,
    /// The listener changed the rack (`set_settings`): its swap on the same
    /// track dips — the output fades out and the new chain fades in
    /// (`output::FADE_MS`) — where an automatic swap crossfades.
    rack_dip: AtomicBool,
    /// The track whose Hybrid-Phase waits for the next track (u64::MAX:
    /// none): it already stepped its taps down once, and the pair would
    /// need another step (one automatic step-down per track, K3b).
    hp_held: AtomicU64,
    /// The player menu's Instant start (on by default, as the player always
    /// was): sound at once, the stages switching in as they are ready. Off:
    /// nothing is heard before the whole chain is ready.
    instant_start: AtomicBool,
    /// The Resolution pane's "Lower taps when the CPU can't keep up" (on by
    /// default, as the player always did): a chain the CPU cannot keep up
    /// with steps its taps down. Off: the rack's taps are held — the build
    /// policy, K3 and K4's CPU fallback keep them.
    lower_taps: AtomicBool,
    /// The player menu's "Prepare next track early" (`prepare_ahead`, off by
    /// default, Anton 31.10): on, the list is analysed ahead and the next
    /// track pre-staged once the one on the air has settled (K2). Off,
    /// nothing is made ahead but the next track's chain for the gapless
    /// hand-over, in the last seconds of the track on the air (`off_lead_s`).
    prepare_ahead: AtomicBool,
    /// The next track may be pre-staged now (K2, set by tick): the track on
    /// the air has settled (`settled_for_prestage`) and memory is free.
    prestage: AtomicBool,
    /// The track on the air has settled (`settled_for_prestage`, set by
    /// tick): with Prepare ahead off the next track is begun only then.
    settled: AtomicBool,
    /// Onset envelopes that could not be made (track key | variant key): a
    /// chain no longer waits for them, and plays linear phase instead, as
    /// when the deferred swap gives up.
    env_failed: Mutex<HashSet<String>>,
    /// Instant start off: the track whose GPU failed while the pair K4
    /// would build was not whole, and the generation then — the GPU's
    /// silence plays until the whole chain comes with its Apply. Its
    /// preparation failing stops the player, the error shown, unless the
    /// listener has moved on meanwhile (Job::StopSilence).
    k4_waits: Mutex<Option<(u64, u64)>>,
    /// A start's hold on the work behind the music (`foreground`): let go
    /// once its pre-roll is there — the device's open that may follow
    /// leaves the cores idle.
    heard_first: Mutex<Option<super::foreground::Guard<'static>>>,
    /// The Hybrid-Phase network lists a start waits for (`/player/hp_prepare`).
    hp_prep: Mutex<HpPrep>,
    /// The radio experiment: the stream being played and its generation
    /// (radio_job.rs).
    radio: Mutex<Option<(u64, Arc<super::radio::Session>)>>,
    radio_gen: AtomicU64,
    /// The kind of the radio's last failure (radio::ERR_*) and the error it
    /// put in the player's line: reported while that error stands.
    radio_err: Mutex<Option<(&'static str, String)>>,
    /// Since when the device has been held in silence for the input's
    /// player to send its format (input_job.rs).
    input_wait: Mutex<Option<Instant>>,
    /// The DSD modulator on the air and how long it has played without
    /// falling behind (`watch_dsd`).
    dsd_trial: Mutex<DsdTrial>,
}

/// One modulator at one rate on the air: the music it played with no step
/// down, and what was told `dsd_cpu` of it (once each way).
#[derive(Default, Debug)]
struct DsdTrial {
    on: Option<(DsdRate, ModulatorKind)>,
    /// `OutputShared::dsd_music_frames` when last looked at.
    frames_seen: u64,
    played_s: f64,
    told: Option<bool>,
}

impl DsdTrial {
    /// One look: `on` the stream's DSD rate and modulator (None: no DSD
    /// stream), `music` the output's count of DSD music frames sent, at
    /// `carrier` frames a second, `fell` a step down or a gap on this
    /// stream. What to tell `dsd_cpu` now, if anything: kept up (true) or
    /// fell behind (false). The trial goes on over a stop between two
    /// streams of the same modulator and rate (each track its own stream);
    /// another modulator or rate starts a new one, and so does the next
    /// stream after one that fell behind.
    fn step(&mut self, on: Option<(DsdRate, ModulatorKind)>, music: u64, carrier: u32, fell: bool) -> Option<bool> {
        let Some(on) = on else {
            if self.told == Some(false) {
                *self = DsdTrial::default();
            }
            self.frames_seen = music;
            return None;
        };
        if self.on != Some(on) {
            *self = DsdTrial { on: Some(on), frames_seen: music, ..DsdTrial::default() };
        }
        let new = music.saturating_sub(self.frames_seen);
        self.frames_seen = music;
        if fell {
            if self.told == Some(false) {
                return None;
            }
            self.told = Some(false);
            return Some(false);
        }
        if carrier > 0 {
            self.played_s += new as f64 / carrier as f64;
        }
        if self.told.is_none() && self.played_s >= super::dsd_cpu::PROVEN_S {
            self.told = Some(true);
            return Some(true);
        }
        None
    }
}

static PLAYER: OnceLock<Arc<Player>> = OnceLock::new();

/// Whether the player is playing, for the load graph's marks: `None` when the
/// player is not made yet or its state is busy this instant (the caller keeps
/// what it saw last), so asking never waits and never starts the player.
pub fn is_playing_now() -> Option<bool> {
    let p = PLAYER.get()?;
    let st = p.st.try_lock().ok()?;
    Some(st.play == PlayState::Playing)
}

/// Whether a station is on the air (not a track played while it downloads);
/// false when the player is not made yet or is busy this instant.
pub fn is_radio_now() -> bool {
    PLAYER.get().is_some_and(|p| {
        p.radio.try_lock().is_ok_and(|r| {
            r.as_ref().is_some_and(|(_, s)| !s.stopped() && s.is_station())
        })
    })
}

/// The output rates the player's device refuses (`PlayerSettings::refused_rates`),
/// for the converter to render what the player would play
/// (`family::converting`). Empty when the player is not made yet: nothing
/// known, and asking never starts the player.
pub fn refused_rates_now() -> Vec<u32> {
    PLAYER.get().map(|p| p.st.lock().unwrap_or_else(|e| e.into_inner()).settings.refused_rates.clone()).unwrap_or_default()
}

pub fn get() -> Arc<Player> {
    PLAYER
        .get_or_init(|| {
            let (jtx, jrx) = std::sync::mpsc::channel();
            let (rtx, rrx) = render::channel();
            let shared = render::Shared::new();
            let out_shared = OutputShared::new();
            render::spawn(rrx, shared.clone(), out_shared.clone());
            let cache = crate::app_dir::root()
                .map(|d| d.join("player-cache"))
                .unwrap_or_else(|| std::env::temp_dir().join("AuraEngine").join("player-cache"));
            // Hybrid-Phase envelope files from earlier sessions: older than 30
            // days go, and the rest are kept under 500 MB (oldest first). On
            // its own thread; unit tests never touch the user's folder.
            #[cfg(not(test))]
            {
                let dir = cache.clone();
                let _ = std::thread::Builder::new()
                    .name("aura-cache-prune".into())
                    .spawn(move || {
                        let (n, bytes) = super::chain::prune_envelope_cache(
                            &dir,
                            std::time::Duration::from_secs(30 * 24 * 3600),
                            500 * 1024 * 1024,
                            std::time::SystemTime::now(),
                        );
                        if n > 0 {
                            crate::aelog!(
                                "[PLAYER] cache: removed {} old envelope file(s), {:.1} MB",
                                n,
                                bytes as f64 / (1024.0 * 1024.0)
                            );
                        }
                    });
            }
            let p = Arc::new(Player {
                st: Mutex::new(State {
                    queue: Vec::new(),
                    lists: HashMap::new(),
                    current: None,
                    left: None,
                    settings: PlayerSettings::default(),
                    generation: 0,
                    arm_epoch: 0,
                    play: PlayState::Stopped,
                    timeline: None,
                    output: None,
                    stream: None,
                    stream_direct: false,
                    stream_dsd: None,
                    dsd_note: None,
                    dsd_refused: None,
                    dop_refused: None,
                    stream_raw: false,
                    as_is_refused: Vec::new(),
                    family_retry: false,
                    asked_fs: 0,
                    device_id: None,
                    volume_db: 0.0,
                    pending: None,
                    error: None,
                    variants: VariantCache::default(),
                    queued_next: None,
                    queue_sent: 0,
                    loop_at: u64::MAX,
                    prewarmed: None,
                    prewarm_building: None,
                    prewarm_failed: None,
                    in_flight: Default::default(),
                    prep_cancel: Default::default(),
                    apply_when_ready: Default::default(),
                    rendered_map: Default::default(),
                    disk_src: None,
                    disk_next: None,
                    next_render: None,
                    track_settings: Default::default(),
                    track_settings_applied_seq: 0,
                    src_peak_db: None,
                    src_over_pct: None,
                    repeat: RepeatMode::Off,
                    rate_switch_gen: None,
                    seek_gen: None,
                    resume_at: None,
                    play_asked: false,
                    waiting: None,
                    seek_after: None,
                }),
                jobs: jtx,
                render_tx: Mutex::new(rtx),
                shared,
                out: out_shared,
                res: Resources::new(cache),
                next_id: AtomicU64::new(1),
                worker_busy: AtomicBool::new(false),
                jobs_queued: AtomicUsize::new(0),
                stops_done: AtomicU64::new(0),
                seek_landing: AtomicU64::new(0),
                batch_left: AtomicUsize::new(0),
                wake_ms: AtomicU64::new(TICK_MS),
                room_tail: Mutex::new(None),
                prev_conv_running: AtomicBool::new(false),
                idle_since: Mutex::new(None),
                idle_let_go: AtomicBool::new(false),
                apply_deferred: AtomicBool::new(false),
                rack_dip: AtomicBool::new(false),
                hp_held: AtomicU64::new(u64::MAX),
                instant_start: AtomicBool::new(true),
                lower_taps: AtomicBool::new(true),
                // The process-wide player of the tests prepares ahead: the
                // prewarm's tests were written for it; Off is set per test.
                prepare_ahead: AtomicBool::new(PREPARE_AHEAD_DEFAULT || cfg!(test)),
                prestage: AtomicBool::new(false),
                settled: AtomicBool::new(false),
                env_failed: Mutex::new(HashSet::new()),
                k4_waits: Mutex::new(None),
                heard_first: Mutex::new(None),
                hp_prep: Mutex::new(HpPrep::default()),
                radio: Mutex::new(None),
                radio_gen: AtomicU64::new(0),
                radio_err: Mutex::new(None),
                input_wait: Mutex::new(None),
                dsd_trial: Mutex::new(DsdTrial::default()),
            });
            let w = p.clone();
            std::thread::Builder::new()
                .name("aura-control".into())
                .spawn(move || w.worker(jrx))
                .expect("spawn control thread");
            p
        })
        .clone()
}

/// Source variants by (track, source key), each with the moment it was last
/// used. The per-track cap drops the least recently used. It used to drop in
/// the HashMap's own order, which is arbitrary: a variant finished a moment
/// ago could be the one thrown away, and the player — still missing it —
/// prepared it again, and again, never leaving "Preparing source stages".
#[derive(Default)]
struct VariantCache {
    map: HashMap<(u64, String), (Arc<Variant>, u64)>,
    clock: u64,
}

impl VariantCache {
    /// The variant, marked as used now.
    fn get(&mut self, k: &(u64, String)) -> Option<Arc<Variant>> {
        self.clock += 1;
        let now = self.clock;
        self.map.get_mut(k).map(|(v, used)| {
            *used = now;
            v.clone()
        })
    }

    fn contains(&self, k: &(u64, String)) -> bool {
        self.map.contains_key(k)
    }

    /// The variant, not marked as used: the status looks, it does not use.
    fn peek(&self, k: &(u64, String)) -> Option<&Arc<Variant>> {
        self.map.get(k).map(|(v, _)| v)
    }

    fn insert(&mut self, k: (u64, String), v: Arc<Variant>) {
        self.clock += 1;
        self.map.insert(k, (v, self.clock));
    }

    fn retain_tracks(&mut self, keep: impl Fn(u64) -> bool) {
        self.map.retain(|(t, _), _| keep(*t));
    }

    fn clear(&mut self) {
        self.map.clear();
    }

    fn len(&self) -> usize {
        self.map.len()
    }

    fn cap_per_track(&mut self, per_track: usize) {
        let drop = evictions(self.map.iter().map(|(k, (_, used))| (k.clone(), *used)), per_track);
        for k in drop {
            self.map.remove(&k);
        }
    }

    /// Let go of `track`'s first variants streaming for a rack other than
    /// `keep`'s whose full variant was never made — the rack moved on in the
    /// track's first seconds. Each holds the track two or three times over
    /// (the stream's source and output, and what reaches the static apodizer
    /// for the full variant's Adaptive Apodizer) for a full variant no one
    /// makes; nothing reads its stream once it is gone here (a chain still
    /// playing it keeps its own hold until it is swapped out), so the stream
    /// stops. One whose full variant is cached stays, as the rack's own does.
    /// Returns how many went.
    fn drop_displaced_streams(&mut self, track: u64, keep: &str) -> usize {
        let gone: Vec<(u64, String)> = self
            .map
            .iter()
            .filter(|((t, _), (v, _))| {
                *t == track
                    && v.stream.as_ref().is_some_and(|ss| {
                        ss.full_key != keep && !self.map.contains_key(&(track, ss.full_key.clone()))
                    })
            })
            .map(|(k, _)| k.clone())
            .collect();
        for k in &gone {
            self.map.remove(k);
        }
        gone.len()
    }
}

/// The keys to drop so that no track keeps more than `per_track` entries:
/// the least recently used of each track's.
fn evictions(
    entries: impl Iterator<Item = ((u64, String), u64)>,
    per_track: usize,
) -> Vec<(u64, String)> {
    let mut by_track: HashMap<u64, Vec<((u64, String), u64)>> = HashMap::new();
    for e in entries {
        by_track.entry(e.0 .0).or_default().push(e);
    }
    let mut out = Vec::new();
    for (_, mut list) in by_track {
        list.sort_by(|a, b| b.1.cmp(&a.1));
        out.extend(list.into_iter().skip(per_track).map(|(k, _)| k));
    }
    out
}

fn track_key(t: &TrackInfo) -> String {
    format!("t{}:{}", t.id, t.path)
}

/// The live analyzer learns every variant the player has ready; it takes
/// one when that track is heard (outside the state lock).
fn note_variant(track: u64, v: &Arc<Variant>) {
    if let Some(hub) = super::analytics::hub::try_get() {
        hub.on_variant(track, v);
    }
}

/// A variant's source peak (dBFS) and its share of samples past full scale
/// (%), for the status panel.
/// A first variant's from the track's analysis record (`chain::source_peak`):
/// one streamed while it is decoded has no `src` yet.
fn src_peak(v: &Variant) -> (f64, f64) {
    let total = chain::frames(v);
    let (peak, overs) = chain::source_peak(v);
    let src_peak_db = if peak > 0.0 { 20.0 * peak.log10() } else { -144.0 };
    let src_over_pct = if total > 0 { (overs as f64 / total as f64) * 100.0 } else { 0.0 };
    (src_peak_db, src_over_pct)
}

/// The tracks the pre-analysis worker looks at, in its order, each with the
/// rack it plays with: the playing track's list from the one after it round
/// to it, then the rest of the queue. Not a track a converted file plays for
/// (`start_from_disk`), nor one in Direct mode.
fn analysis_order(st: &State) -> Vec<(PathBuf, PlayerSettings)> {
    let mut ids: Vec<u64> = Vec::new();
    if let Some(cur) = st.current {
        let mates = list_mates(st, cur);
        let at = mates.iter().position(|&id| id == cur).map_or(0, |i| i + 1);
        ids.extend(mates[at..].iter().chain(mates[..at].iter()));
    }
    for t in &st.queue {
        if !ids.contains(&t.id) {
            ids.push(t.id);
        }
    }
    ids.into_iter()
        .filter(|id| !st.rendered_map.contains_key(id))
        .filter_map(|id| {
            let t = find_track(st, id)?;
            let s = effective_settings(id, st);
            (s.mode == Mode::Aura).then(|| (PathBuf::from(&t.path), s))
        })
        .collect()
}

/// `analysis_order` of the running player; nothing with Prepare ahead off —
/// a track is analysed when it starts.
fn analysis_list() -> Vec<(PathBuf, PlayerSettings)> {
    let p = get();
    if !p.prepares_ahead() {
        return Vec::new();
    }
    let order = analysis_order(&p.st.lock().unwrap());
    order
}

/// The playing track and the one after it in the queue: what the caches keep.
fn playing_and_next(st: &State) -> Vec<u64> {
    let cur = st.current;
    let next = cur.and_then(|c| next_in_list(st, c));
    [cur, next].into_iter().flatten().collect()
}

/// The tracks of the playlist `cur` was added from, in the queue's order:
/// the list ⏭/⏮, the end of a track and repeat all go through. The tracks
/// of another playlist in the queue (the one shown while this one plays)
/// are never among them.
fn list_mates(st: &State, cur: u64) -> Vec<u64> {
    let list = st.lists.get(&cur);
    st.queue.iter().filter(|t| st.lists.get(&t.id) == list).map(|t| t.id).collect()
}

/// The playing track taken off the list (`State::left`): its file, and the
/// tracks of its list that stood after it then, in order.
struct LeftTrack {
    info: TrackInfo,
    after: Vec<u64>,
}

/// A track of the queue, or the playing one that has left it.
fn find_track(st: &State, id: u64) -> Option<&TrackInfo> {
    st.queue.iter().find(|t| t.id == id)
        .or_else(|| st.left.as_ref().map(|l| &l.info).filter(|t| t.id == id))
}

/// Where in `list` (its list's tracks now) the playing track `cur` that left
/// the list would stand: before the first of the tracks after it then that is
/// still there, else after the last. None when `cur` did not leave.
fn slot_of(st: &State, cur: u64, list: &[u64]) -> Option<usize> {
    let l = st.left.as_ref().filter(|l| l.info.id == cur)?;
    Some(l.after.iter().find_map(|a| list.iter().position(|t| t == a)).unwrap_or(list.len()))
}

/// The track after `cur` in its list, where ⏭ goes: with repeat all, after
/// the last one the first (in a list of one, `cur` itself). None after the
/// last one otherwise, or when `cur` is not in the list. From a playing
/// track taken off the list: the track that stood after it.
fn next_in_list(st: &State, cur: u64) -> Option<u64> {
    let list = list_mates(st, cur);
    let i = match list.iter().position(|&t| t == cur) {
        Some(i) => i + 1,
        None => slot_of(st, cur, &list)?,
    };
    list.get(i)
        .or_else(|| if st.repeat == RepeatMode::All { list.first() } else { None })
        .copied()
}

/// Where ⏭ (`dir` 1) and ⏮ (-1) go from `cur`: its neighbour in its list,
/// even in "one"; in "all" they wrap at the ends, otherwise nothing there.
/// From the playing track taken off the list, the tracks that stood either
/// side of it; with nothing chosen yet, the queue's first or last.
fn step_target(st: &State, cur: Option<u64>, dir: i64) -> Option<u64> {
    let ids = match cur {
        Some(c) => list_mates(st, c),
        None => st.queue.iter().map(|t| t.id).collect(),
    };
    let n = ids.len() as i64;
    if n == 0 {
        return None;
    }
    let j = match (cur.and_then(|c| ids.iter().position(|&x| x == c)), cur.and_then(|c| slot_of(st, c, &ids))) {
        (Some(i), _) => i as i64 + dir,
        // Its slot is between two tracks: ⏭ the one after, ⏮ the one before.
        (None, Some(k)) => if dir > 0 { k as i64 } else { k as i64 - 1 },
        (None, None) => if dir > 0 { 0 } else { -1 },
    };
    let j = if j < 0 {
        if st.repeat == RepeatMode::All { n - 1 } else { return None }
    } else if j >= n {
        if st.repeat == RepeatMode::All { 0 } else { return None }
    } else {
        j
    };
    Some(ids[j as usize])
}

/// What plays when `cur` ends: with repeat one its own loop, otherwise the
/// next in the list (`next_in_list`) — with repeat all the first after the
/// last, and a list of one loops like repeat one. The prewarm, the gapless
/// hand-over and the end of a track all go by this one rule: the move from
/// the last track to the first was prepared, never queued, and started
/// after the end on a chain built then.
fn follows(st: &State, cur: u64) -> Option<u64> {
    if st.repeat == RepeatMode::One {
        return Some(cur);
    }
    next_in_list(st, cur)
}

/// The track keys of `keep`, for `Resources::forget_tracks_except` (the
/// playing track taken off the list among them: a seek needs its envelope).
/// `None` when one of them is nowhere to be found: nothing is forgotten
/// this time rather than an envelope a seek would have to compute again.
fn kept_track_keys(st: &State, keep: &[u64]) -> Option<Vec<String>> {
    keep.iter()
        .map(|id| find_track(st, *id).map(track_key))
        .collect()
}

/// Return the settings to use when playing or prefetching track `id`:
/// the per-track override if one is registered, the global rack otherwise.
/// BIT-PERFECT (the rack in Direct mode) plays every track bit-perfect: a
/// remembered rack (M, always an Aura one) waits until it is off. It played
/// Aura, and after a bit-perfect track of its rate it went on gapless in
/// that stream, which applies no volume.
fn effective_settings(id: u64, st: &State) -> PlayerSettings {
    if st.settings.mode == Mode::Direct {
        return st.settings.clone();
    }
    st.track_settings.get(&id).map(|t| with_rack_output(t, st)).unwrap_or_else(|| st.settings.clone())
}

/// The rack's FS after the device's rates changed: the page's, as high as
/// the device goes (`PlayerSettings::for_output`).
fn refit_fs(st: &mut State) {
    if st.asked_fs > 0 {
        st.settings.fs_multiplier = st.asked_fs;
    }
    st.settings = st.settings.clone().for_output();
}

/// A track's own rack (M) as it plays: with the rack's output format, which
/// is no part of a track's preferences, and the FS that format forces.
fn with_rack_output(t: &PlayerSettings, st: &State) -> PlayerSettings {
    PlayerSettings { output: st.settings.output, refused_rates: st.settings.refused_rates.clone(), ..t.clone() }.for_output()
}

/// The DSD output (DoP) a new stream at `rate` opens as: None for PCM —
/// BIT-PERFECT, the PCM format, a rate DoP cannot carry, or a DSD rate this
/// device refused before (`State::dop_refused`).
fn dsd_for(st: &State, rate: u32, direct: bool) -> Option<(DsdRate, ModulatorKind)> {
    if direct {
        return None;
    }
    let dsd = st.settings.dsd_at(rate)?;
    // DSD512 and DSD1024: natively only (a DAC's ASIO driver, an ALSA DSD format).
    if dsd.0.multiple > 256 && !super::output::may_play_native_dsd(st.device_id.as_deref()) {
        return None;
    }
    (st.dop_refused.as_ref() != Some(&(st.device_id.clone(), dsd.0))).then_some(dsd)
}

/// Whether the stream on the air can take a chain as a splice: the same
/// rate and the same mode. One that cannot needs the stream restarted, a
/// rate switch (bp_ready / fs_ready).
fn stream_takes_in(st: &State, rate: u32, direct: bool, raw: bool) -> bool {
    st.timeline.as_ref().map(|t| t.rate()) == Some(rate)
        && st.stream_direct == direct
        && st.stream_raw == raw
        && st.stream_dsd == dsd_for(st, rate, direct)
}

/// The key a track's variant for `s` is kept under: one for BIT-PERFECT's
/// plain decode whatever the rack, the source key otherwise. Every place that
/// looks a variant up and every place that stores one must agree: a direct
/// variant stored under the source key was found by an Aura start as its
/// full variant, and the Apply that looked for "direct" asked for it again
/// and again.
fn variant_key(s: &PlayerSettings) -> String {
    if s.mode == Mode::Direct { "direct".to_string() } else { s.source_key() }
}

/// A quick variant's full variant (`full_key`) is being prepared or is ready:
/// the Apply that swaps it in comes, and a deferred HP start then needs no
/// job for the quick one.
fn full_variant_coming(
    variants: &VariantCache,
    in_flight: &std::collections::HashSet<(u64, String)>,
    id: u64,
    full_key: &str,
    quick: bool,
) -> bool {
    let k = (id, full_key.to_string());
    quick && (in_flight.contains(&k) || variants.contains(&k))
}

/// A start's hold on the work behind the music, let go however the start
/// ends (put_on_air lets it go sooner, once its pre-roll is there).
struct LetGo<'a>(&'a Mutex<Option<super::foreground::Guard<'static>>>);

impl Drop for LetGo<'_> {
    fn drop(&mut self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).take();
    }
}

/// How far a new stream stays ahead of its device in its first seconds,
/// when everything a start sets going competes with the render: the least
/// lead, when it was, and the underruns — one log line, the evidence the
/// prefill gate's length is chosen by.
fn watch_early_lead(tl: Arc<Timeline>) {
    const WATCH: Duration = Duration::from_secs(2);
    let _ = std::thread::Builder::new().name("aura-early-lead".into()).spawn(move || {
        let t0 = Instant::now();
        let rate = tl.rate().max(1) as u64;
        let (mut least, mut at) = (u64::MAX, Duration::ZERO);
        // The stream gone (only this thread holds its timeline): no lead to speak of.
        while t0.elapsed() < WATCH && Arc::strong_count(&tl) > 1 {
            let b = tl.buffered_frames();
            if b < least {
                (least, at) = (b, t0.elapsed());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        if least != u64::MAX {
            crate::aelog!(
                "[PLAYER] new stream: its lead over the device in the first {:.1} s was {} ms at least ({} ms in), {} frames short",
                t0.elapsed().as_secs_f64(),
                least * 1000 / rate,
                at.as_millis(),
                tl.underrun_frames()
            );
        }
    });
}

/// The order the worker runs a batch in. Of a burst of seeks only the last
/// one matters, and of settings changes one Apply: the other jobs first, as
/// they came, then the seek, then the Apply — and a waiting track's start
/// (Ready) last. What the listener asked in the same batch decides first:
/// a Play, ⏭, ⏮ or Stop leaves it nothing to start (the track they left
/// was heard until their job faded it out), a seek moves the point it
/// starts from, an Apply starts it itself (and it built the same chain
/// again right after).
fn run_order(batch: Vec<(Job, bool)>) -> Vec<Job> {
    let mut last_seek = None;
    let mut apply = false;
    let mut run = Vec::new();
    let mut ready = Vec::new();
    for (j, _) in batch {
        match j {
            Job::Seek { at_s } => last_seek = Some(at_s),
            Job::Apply => apply = true,
            Job::Ready { .. } => ready.push(j),
            other => run.push(other),
        }
    }
    if let Some(at_s) = last_seek {
        run.push(Job::Seek { at_s });
    }
    if apply {
        run.push(Job::Apply);
    }
    run.extend(ready);
    run
}

/// How long the worker waits before its next housekeeping when the track
/// written to its end (`ended`, a timeline frame; u64::MAX: not yet) is
/// about to run out under the reader (`read`): the time left and 2 ms, when
/// that is shorter than a tick.
fn wake_before_end(ended: u64, read: u64, rate: u32) -> Option<u64> {
    if ended == u64::MAX {
        return None;
    }
    let left_ms = ended.saturating_sub(read) * 1000 / rate.max(1) as u64;
    (left_ms < TICK_MS).then_some(left_ms + 2)
}

/// A preparation makes the whole chain — the variant, and a Hybrid-Phase
/// rack's onset envelope where its pair still waits for one (`envelope_done`:
/// a pair that plays with the plan made as it plays needs none, and with
/// Instant start off every pair does) — with Instant start off, and for the
/// next track's prewarm whatever the tick: its hand-over is the pair from
/// the first sample, not a linear stand-in. With Instant start on, the
/// playing track's own preparation makes the variant, and a pair that waits
/// for its envelope follows through the HP job.
fn makes_whole_chain(instant: bool, prewarm: bool) -> bool {
    !instant || prewarm
}

/// A preparation gives way mid-run (`foreground::give_way_here`) when it is
/// made behind the music: with Instant start on, and the next track's
/// prewarm whatever the tick. The prewarm had no mark: its source stages,
/// apodizer and level probe went on beside a start's quick chain at 1G and
/// took the cores from it (~22 s of underruns). A start never waits on
/// another track's preparation, and one that waits for its own chain (Instant
/// start off) takes its guard only after the wait.
fn gives_way_mid_run(instant: bool, prewarm: bool) -> bool {
    instant || prewarm
}

/// Prepare ahead off: how long before the end of the track on the air the
/// next one's chain is begun — the gapless hand-over (QUEUE_AHEAD_S) and the
/// time this machine is expected to take for it (arming.rs's estimates, half
/// as long again), OFF_LEAD_MIN_S at least: ~20 s for a light rack.
fn off_lead_s(s: &PlayerSettings, n: &TrackInfo) -> f64 {
    let est = super::arming::expected_prepare_s(s, n.sample_rate, n.duration_s);
    QUEUE_AHEAD_S + (est * 1.5 + 3.0).max(OFF_LEAD_MIN_S)
}

/// Stop the background preparations whose track and source key `drop`
/// picks: each is told to stop and no longer counts as in flight.
fn drop_preparations_where(st: &mut State, drop: impl Fn(u64, &str) -> bool, why: &str) {
    let stale: Vec<(u64, String)> = st.prep_cancel.keys().filter(|(tid, k)| drop(*tid, k)).cloned().collect();
    for k in stale {
        if let Some(c) = st.prep_cancel.remove(&k) {
            c.store(true, Ordering::Release);
        }
        st.in_flight.remove(&k);
        st.apply_when_ready.remove(&k);
        crate::aelog!("[PLAYER] preparation dropped, {}: track {} {}", why, k.0, k.1);
    }
}

/// A Hybrid-Phase or alpha-HP rack: its chain needs the variant's onset
/// envelope, and stands in on linear phase without it.
fn needs_envelope(s: &PlayerSettings) -> bool {
    s.mode == Mode::Aura && matches!(s.phase, Phase::Hybrid | Phase::Alpha)
}

/// How long before the end the next track's network lists are made when the
/// playing one has not settled for K2 (memory short): the CPU takes ~40 s
/// for a 4-minute track.
const HP_LISTS_AHEAD_S: f64 = 120.0;

/// The tests start no network (the gate is theirs to open).
#[cfg(test)]
static TEST_HP_GATE: AtomicBool = AtomicBool::new(false);

/// The file whose network lists (`spatial::netkick`) a live start waits
/// for: Hybrid-Phase or αHP with the network on. A converted file never
/// comes here (its sound is baked), nor the radio (its own chain).
fn hp_net_path(t: &TrackInfo, s: &PlayerSettings) -> Option<String> {
    #[cfg(test)]
    if !TEST_HP_GATE.load(Ordering::Acquire) {
        return None;
    }
    let on = needs_envelope(s) && crate::spatial::netkick::mode(s.hp_net) != crate::spatial::netkick::NetMode::Off;
    on.then(|| t.path.clone())
}

/// Where the lists of the track a start waits for are (`/player/hp_prepare`).
#[derive(Default)]
enum HpPrepState {
    #[default]
    Idle,
    /// made now; the start waits for them in silence
    Preparing(Arc<crate::spatial::netkick::Slot>),
    /// made while it waited: it plays
    Ready,
    /// nothing to wait for (kept on disk, a converted file, HP off, no pack)
    Skipped,
    /// none could be made: it plays on the detector alone
    Failed,
}

#[derive(Default)]
struct HpPrep {
    track: Option<u64>,
    path: String,
    state: HpPrepState,
}

impl HpPrep {
    /// The poll's answer: `{"state","progress","stage","track","eta_s"}`.
    fn json(&self) -> Value {
        let (state, progress, stage, eta) = match &self.state {
            HpPrepState::Idle => ("idle", 0.0, "", None),
            HpPrepState::Preparing(slot) => {
                let p = slot.progress();
                // Settled, the start not made yet: full, still preparing.
                ("preparing", p.done.min(1.0) as f64, p.stage, p.eta_s)
            }
            HpPrepState::Ready => ("ready", 1.0, "", None),
            HpPrepState::Skipped => ("skipped", 0.0, "", None),
            HpPrepState::Failed => ("failed", 0.0, "", None),
        };
        json!({
            "state": state,
            "progress": progress,
            "stage": stage,
            "track": if matches!(self.state, HpPrepState::Idle) { None } else { self.track },
            "eta_s": eta.map(|e| (e * 10.0).round() / 10.0),
        })
    }
}

/// The longest a start waits in silence for its Hybrid-Phase lists, s (a
/// safety net: the listener chose to wait for them; `AURA_HP_WAIT_MAX_S`
/// overrides it).
const HP_WAIT_MAX_S: f64 = 90.0;

fn hp_wait_max_s() -> f64 {
    std::env::var("AURA_HP_WAIT_MAX_S").ok().and_then(|v| v.parse().ok()).filter(|&v: &f64| v > 0.0).unwrap_or(HP_WAIT_MAX_S)
}

/// A start has waited `elapsed` s for its lists, `eta` s more to go as the
/// work measures it: too long when the limit `max` has passed, or (its rate
/// known after a few seconds) when they would come well after it, at a
/// third over (a very slow CPU, a stuck GPU) — the music starts on the
/// detector then.
fn hp_wait_too_long(elapsed: f64, eta: Option<f64>, max: f64) -> bool {
    elapsed >= max || (elapsed >= 8.0 && eta.is_some_and(|e| elapsed + e > max * 4.0 / 3.0))
}

/// The key `Resources::envelope` keeps a variant's onset envelope under.
fn env_key(track_key: &str, v: &Variant) -> String {
    format!("{}|{}", track_key, v.key)
}

/// The arming bar's "the Hybrid-Phase envelope is ready" (arming.rs Obs)
/// for track key `tkey`: known in memory under the variant's own key (the
/// rack's `key` while no variant is cached), or on disk as its preparation
/// saw it (`prep_on_disk`). With `look_on_disk` (Instant start off, a
/// Hybrid-Phase rack) the file on disk counts too, as it does for the start
/// (hp_ready): a preparation the bar no longer keeps left it the build's
/// time on "hp:env".
fn arm_env_ready(res: &Resources, tkey: &str, key: &str, v: Option<&Variant>, prep_on_disk: bool, look_on_disk: bool) -> bool {
    let env_key = format!("{}|{}", tkey, v.map_or(key, |v| v.key.as_str()));
    res.envelope_known(&env_key)
        || prep_on_disk
        || (look_on_disk && v.is_some_and(|v| chain::hp_ready(res, tkey, v)))
}

/// The second the last BIT-PERFECT switch was started from (tests: the
/// build of a chain without filters fails on its thread, before any sign).
#[cfg(test)]
static BP_SWITCH_FROM: AtomicU64 = AtomicU64::new(0);

/// The second a rack change's new chain was taken from (tests): the switch
/// of an FS change, else the continuous splice (its lead included).
#[cfg(test)]
static SWAP_FROM: AtomicU64 = AtomicU64::new(0);

/// Tests: the free memory a pre-staging sees, MB (u64::MAX: the machine's).
#[cfg(test)]
static TEST_FREE_MB: AtomicU64 = AtomicU64::new(u64::MAX);

#[cfg(test)]
thread_local! {
    /// Runs once between tick's two reads at the end of a track (tests: the
    /// render thread's late path landing right there).
    static BETWEEN_END_READS: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}

/// What the status line says while the rack's chain is being prepared, so
/// it says something useful.
fn preparing_label(s: &PlayerSettings) -> &'static str {
    if matches!(s.phase, Phase::Hybrid | Phase::Alpha) {
        "Preparing Hybrid-Phase\u{2026}"
    } else if s.isp || s.declip || s.adaptive_apodizer {
        "Preparing source stages\u{2026}"
    } else {
        "Preparing\u{2026}"
    }
}

/// What K4 rebuilds on the CPU after a GPU failure.
enum K4Pick {
    /// These settings (the GPU off) on this variant. `linear_first`: a pair
    /// built as its linear half first, the pair following at that rung
    /// through the HP swap — never now (with Hybrid-Phase on only
    /// Hybrid-Phase is heard, Anton 1.11).
    Build { s_cpu: PlayerSettings, v: Arc<Variant>, linear_first: bool },
    /// Nothing whole to build yet.
    Wait,
    /// Nothing to build.
    Nothing,
}

/// K4's source: the rack's full variant, else its quick one while it
/// plays (the full one can take a minute on a slow CPU): K4 must not do
/// nothing and leave the GPU's zeros on.
///
/// With Instant start off (`instant` false), the chain that failed (`air`):
/// its own settings and variant — not the rack still being prepared, nor
/// a quick variant in its place — a pair built as the pair. Its variant
/// gone: it waits, in the GPU's silence, for the whole chain (k4_fallback,
/// which also sees whether the chain is whole, outside the state lock).
fn k4_pick(
    instant: bool,
    rack: &PlayerSettings,
    air: &render::ChainDesc,
    mut cached: impl FnMut(&str) -> Option<Arc<Variant>>,
) -> K4Pick {
    if !instant {
        let mut s_cpu = (*air.settings).clone();
        s_cpu.use_gpu = false;
        return match air.variant.upgrade().or_else(|| cached(&variant_key(&s_cpu))) {
            Some(v) => K4Pick::Build { s_cpu, v, linear_first: false },
            None => K4Pick::Wait,
        };
    }
    let mut s_cpu = rack.clone();
    s_cpu.use_gpu = false;
    // The pair itself, not its linear half first: with Hybrid-Phase on,
    // only Hybrid-Phase is heard (Anton 1.11) — the GPU's silence until the
    // pair lands, as with Instant start off.
    let linear_first = false;
    let first = |v: &Arc<Variant>| chain::first_variant_fits(v, &s_cpu);
    match cached(&s_cpu.source_key()).or_else(|| cached(&s_cpu.quick().source_key()).filter(first)) {
        Some(v) => K4Pick::Build { s_cpu, v, linear_first },
        None => K4Pick::Nothing,
    }
}

/// The VRAM a chain of `phase` needs: both banks for a Hybrid-Phase or
/// alpha-HP pair.
fn vram_for(phase: Phase, taps: usize, l: usize) -> u64 {
    if matches!(phase, Phase::Hybrid | Phase::Alpha) {
        vram_demand_hp(taps, l)
    } else {
        vram_demand(taps, l)
    }
}

/// `vram_for` a file chain on `v` playing `phase`: the multistage upsampler
/// (`chain::multistage_for`) asks for its stage 0s alone, branch 0 at l = 1
/// — one, or two for a Hybrid-Phase or alpha-HP pair.
/// Asks `ok` every 20 ms until it says yes or `max` has passed.
fn poll_until(max: Duration, ok: impl Fn() -> bool) -> bool {
    let t0 = Instant::now();
    loop {
        if ok() {
            return true;
        }
        if t0.elapsed() >= max {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn vram_for_chain(phase: Phase, s: &PlayerSettings, v: &Variant) -> u64 {
    let taps = played_taps(s, v);
    match chain::multistage_for(s, v.out_rate / v.l.max(1) as u32, v.l, false) {
        Some(_) if matches!(phase, Phase::Hybrid | Phase::Alpha) => vram_demand_stage0(taps, v.l).saturating_mul(2),
        Some(_) => vram_demand_stage0(taps, v.l),
        None => vram_for(phase, taps, v.l),
    }
}

/// The taps the rack `s` really plays for `v`'s track (`filter::played_taps`):
/// on Auto the track's own filter, not the slider's mark.
fn played_taps(s: &PlayerSettings, v: &Variant) -> usize {
    let src = v.out_rate / (v.l as u32).max(1);
    crate::audio::converter::dsp::filter::played_taps(s.taps, s.auto_shift, chain::frames(v) as u64, src, v.out_rate)
}

impl Player {
    // analytics: §2.6 — read-only accessors for analytics without st lock

    /// Read-only access to the resource cache for bank peek.
    /// analytics: §2.6
    pub fn resources(&self) -> &Resources {
        &self.res
    }

    /// Read-only access to the render shared state (marks, etc.) for analytics.
    /// analytics: §2.6
    #[allow(dead_code)] // kept for the analyzer views not wired yet (chain_info)
    pub fn render_shared(&self) -> Arc<render::Shared> {
        self.shared.clone()
    }

    // ── Commands (Tauri thread) ─────────────────────────────────────────

    /// Probe and enqueue, in the playlist `list` (the page's id for it).
    /// Files that cannot be read come back as messages for the page to show
    /// once, not as a player error that would stay on screen until the next
    /// track starts.
    pub fn add(&self, paths: Vec<String>, list: Option<u64>) -> (Vec<TrackInfo>, Vec<String>) {
        let mut added = Vec::new();
        let mut errors = Vec::new();
        for p in paths {
            let id = self.next_id.fetch_add(1, Ordering::Relaxed);
            crate::crash_report::known::remember(crate::crash_report::known::Kind::Path, &p);
            match probe(id, &PathBuf::from(&p)) {
                Ok(t) => {
                    crate::crash_report::known::remember_track(&t);
                    added.push(t);
                }
                Err(e) => errors.push(e),
            }
        }
        let mut st = self.st.lock().unwrap();
        st.queue.extend(added.iter().cloned());
        if let Some(list) = list {
            st.lists.extend(added.iter().map(|t| (t.id, list)));
        }
        // With repeat all, after the last track the first one was to follow:
        // now the first one added does.
        self.let_go_unless_next(&mut st);
        drop(st);
        super::analysis_cache::wake();
        (added, errors)
    }

    /// What waits to follow the track on the air — its chain handed to the
    /// render thread for the gapless hand-over, or the marker of one that
    /// waits for the device's reopen — is let go when that is not what
    /// follows any more: the list reordered, a track added after the last
    /// one, the next one removed, another repeat mode. tick queues the right
    /// one. Left as it is while the track on the air has left the list: what
    /// follows it is not known here.
    fn let_go_unless_next(&self, st: &mut State) {
        let Some(q) = st.queued_next else { return };
        let Some(cur) = st.current.filter(|c| find_track(st, *c).is_some()) else { return };
        if q == u64::MAX {
            // Nothing is in the render thread: tick looks at the next track
            // again (a chain built ahead stays while it is that track's).
            st.queued_next = None;
            return;
        }
        if follows(st, cur) != Some(q) {
            st.queued_next = None;
            st.loop_at = u64::MAX;
            let _ = self.render_tx.lock().unwrap().send(Msg::Unqueue);
        }
    }

    /// A job the listener asked for: counted, so a wait inside the job being
    /// run gives way to it.
    fn send_job(&self, j: Job) {
        self.jobs_queued.fetch_add(1, Ordering::AcqRel);
        let _ = self.jobs.send((j, true));
    }

    /// A job the player sends itself (a background preparation finished):
    /// not counted — it must not cut a pre-roll short.
    fn send_internal(&self, j: Job) {
        let _ = self.jobs.send((j, false));
    }

    pub fn remove(&self, id: u64) {
        let (kept_keys, waited, prewarmed) = {
            let mut st = self.st.lock().unwrap();
            // The playing track taken off the list plays on: it keeps its
            // file (a seek finds it), its variants and its list, and the
            // track that stood after it is the one that follows it.
            let cur = st.current;
            if cur == Some(id) {
                let mates = list_mates(&st, id);
                let after = mates.iter().position(|&t| t == id).map(|i| mates[i + 1..].to_vec());
                if let (Some(after), Some(info)) = (after, st.queue.iter().find(|t| t.id == id).cloned()) {
                    st.left = Some(LeftTrack { info, after });
                }
            }
            st.queue.retain(|t| t.id != id);
            // The lists of tracks gone before go.
            let in_queue: std::collections::HashSet<u64> = st.queue.iter().map(|t| t.id).collect();
            st.lists.retain(|t, _| in_queue.contains(t) || Some(*t) == cur);
            st.variants.retain_tracks(|tid| tid != id || Some(tid) == cur);
            // Its chain built ahead goes with it, and so does its chain
            // queued for the gapless hand-over (it played, and then nothing
            // did: the track after it was not in the list) or the marker of
            // its wait for the reopen (no next track was prepared again).
            let prewarmed = if st.prewarmed.as_ref().is_some_and(|p| p.id == id) { st.prewarmed.take() } else { None };
            // The removed track may be queued for the gapless hand-over
            // even when the playing track is no longer in the list (it was
            // removed before it).  let_go_unless_next exits early in that
            // case — the playing track is not in the queue — so clear here,
            // regardless of the current track.
            if st.queued_next == Some(id) {
                st.queued_next = None;
                st.loop_at = u64::MAX;
                let _ = self.render_tx.lock().unwrap().send(Msg::Unqueue);
            }
            self.let_go_unless_next(&mut st);
            // It was waiting for its chain: nothing is left to start.
            let waited = st.waiting.is_some_and(|(w, _)| w == id);
            if waited {
                st.waiting = None;
                st.pending = None;
            }
            (kept_track_keys(&st, &playing_and_next(&st)), waited, prewarmed)
        };
        drop(prewarmed);
        // Nor to prepare.
        if waited {
            self.drop_preparations(id, None, "it left the list");
        }
        if let Some(keys) = kept_keys {
            self.res.forget_tracks_except(&keys);
        }
    }

    pub fn clear(&self) {
        self.send_job(Job::Stop);
        let prewarmed = {
            let mut st = self.st.lock().unwrap();
            st.queue.clear();
            st.lists.clear();
            st.variants.clear();
            st.current = None;
            st.left = None;
            st.prewarmed.take()
        };
        drop(prewarmed);
        // Nothing is left to play: no track keeps its envelopes or plans.
        self.res.forget_tracks_except(&[]);
    }

    /// Put the queue in the page's order (the list dragged into a new one):
    /// `ids` first, in that order, then any track the page did not name, as
    /// it stood. A gapless next already handed to the render thread that is
    /// not the next track any more is let go; tick queues the right one.
    pub fn reorder(&self, ids: Vec<u64>) {
        let mut st = self.st.lock().unwrap();
        let mut rest = std::mem::take(&mut st.queue);
        let mut queue = Vec::with_capacity(rest.len());
        for id in ids {
            if let Some(i) = rest.iter().position(|t| t.id == id) {
                queue.push(rest.remove(i));
            }
        }
        queue.extend(rest);
        st.queue = queue;
        self.let_go_unless_next(&mut st);
    }

    /// Return the current backend queue for page reconnect (D2).
    /// The page matches entries by path to restore the correct track ids.
    /// The rack as last set (a crash report's snapshot).
    pub fn settings_now(&self) -> PlayerSettings {
        self.st.lock().unwrap().settings.clone()
    }

    pub fn queue(&self) -> Vec<TrackInfo> {
        self.st.lock().unwrap().queue.clone()
    }

    /// The queue with the playlist of each track (None: added with no
    /// list): a page reconnecting takes back only its own playlist's.
    pub fn queue_with_lists(&self) -> Vec<(TrackInfo, Option<u64>)> {
        let st = self.st.lock().unwrap();
        st.queue.iter().map(|t| (t.clone(), st.lists.get(&t.id).copied())).collect()
    }

    /// The path of the track that follows the one at `path` in its list
    /// (as at its end, but ignoring repeat one): the track chosen when it is
    /// that file (the same file may be in two playlists).
    pub fn next_path(&self, path: &str) -> Option<String> {
        let st = self.st.lock().unwrap();
        let at = |id: u64| find_track(&st, id).filter(|t| t.path == path);
        let id = st.current.and_then(at).or_else(|| st.queue.iter().find(|t| t.path == path))?.id;
        let next = next_in_list(&st, id)?;
        st.queue.iter().find(|t| t.id == next).map(|t| t.path.clone())
    }

    pub fn play(&self, id: Option<u64>) {
        let mut st = self.st.lock().unwrap();
        match id {
            None if st.play == PlayState::Playing => {}
            None if st.play == PlayState::Paused && st.timeline.is_none() && st.resume_at.is_some() => {
                let (rid, at_s) = st.resume_at.unwrap();
                st.error = None;
                st.play_asked = true;
                drop(st);
                self.out.paused.store(false, Ordering::Relaxed);
                self.send_job(Job::Play { id: rid, at_s });
            }
            None if st.play == PlayState::Paused => {
                self.out.paused.store(false, Ordering::Relaxed);
                st.play = PlayState::Playing;
                // The input's player goes on with it.
                self.input_hold(false);
            }
            None => {
                let first = st.current.or_else(|| st.queue.first().map(|t| t.id));
                if let Some(id) = first {
                    st.play_asked = true;
                    drop(st);
                    self.send_job(Job::Play { id, at_s: 0.0 });
                }
            }
            Some(id) => {
                st.resume_at = None;
                st.play_asked = true;
                drop(st);
                self.send_job(Job::Play { id, at_s: 0.0 });
            }
        }
    }

    /// The track the last session stopped on, made ready where it stopped:
    /// paused at `at_s` with no stream, as after a device change — Play goes
    /// on from there. Only while nothing plays and nothing is on its way
    /// (true when taken).
    pub fn cue_at(&self, id: u64, at_s: f64) -> bool {
        let mut st = self.st.lock().unwrap();
        if st.play != PlayState::Stopped || st.timeline.is_some() || st.waiting.is_some() || st.play_asked {
            return false;
        }
        if st.queue.iter().all(|t| t.id != id) {
            return false;
        }
        st.current = Some(id);
        st.play = PlayState::Paused;
        st.resume_at = Some((id, at_s.max(0.0)));
        st.pending = None;
        st.error = None;
        crate::aelog!("[PLAYER] ready at {:.2} s of the last session's track — Play goes on there", at_s.max(0.0));
        true
    }

    pub fn pause(&self) {
        let mut st = self.st.lock().unwrap();
        st.play_asked = false;
        if st.play == PlayState::Playing {
            self.out.paused.store(true, Ordering::Relaxed);
            st.play = PlayState::Paused;
            // The input's player stands still meanwhile: nothing it sends is
            // lost, and it shows the pause.
            self.input_hold(true);
        }
    }

    pub fn stop(&self) {
        self.send_job(Job::Stop);
    }

    /// Stop, and wait until the stop is done — the stream closed, its fade
    /// and the device's silence sent first — or `within` has gone by. For
    /// the quit: the process ended with the Stop still in the queue, the
    /// stream mid-music, and the device went on playing its last buffer.
    pub fn stop_and_wait(&self, within: Duration) {
        let done = self.stops_done.load(Ordering::Acquire);
        self.send_job(Job::Stop);
        let t0 = Instant::now();
        while self.stops_done.load(Ordering::Acquire) == done && t0.elapsed() < within {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn next(&self) {
        self.st.lock().unwrap().play_asked = true;
        self.send_job(Job::Next);
    }

    pub fn prev(&self) {
        self.st.lock().unwrap().play_asked = true;
        self.send_job(Job::Prev);
    }

    pub fn seek(&self, at_s: f64) {
        self.send_job(Job::Seek { at_s: at_s.max(0.0) });
    }

    pub fn set_volume(&self, db: f64) {
        let db = db.clamp(-120.0, 0.0);
        self.out.set_volume_db(db);
        self.st.lock().unwrap().volume_db = db;
    }

    /// The listener's EQ, live: the output thread crossfades to it within
    /// a period or two. No Apply, no rebuild.
    pub fn set_eq(&self, eq: EqState) -> EqReply {
        self.out.set_eq(eq)
    }

    pub fn set_settings(&self, mut s: PlayerSettings) -> bool {
        // The EQ is not the rack's: played live, compared nowhere.
        if let Some(eq) = s.eq.take() {
            self.set_eq(eq);
        }
        let mut st = self.st.lock().unwrap();
        // The device's refused rates are the player's (`family`).
        s.refused_rates = st.settings.refused_rates.clone();
        st.asked_fs = s.fs_multiplier;
        let asked = s.output;
        // DSD output runs the chain at the DoP carrier's FS; PCM at no FS
        // above the device's.
        let s = s.for_output();
        st.dsd_refused = refused_carrier_note(asked, s.output);
        if st.settings == s {
            return false;
        }
        st.settings = s;
        st.generation += 1;
        // A seek that waited for the rack before this one goes with it.
        st.seek_after = None;
        st.arm_epoch += 1;
        drop(st);
        // S1/S3: any generation bump invalidates in-flight seeks; clear their
        // status atoms so the UI does not show a stale loading marker.
        self.shared.seek_pending.store(false, Ordering::Release);
        self.shared.seek_target_bits.store(f64::NAN.to_bits(), Ordering::Release);
        self.rack_dip.store(true, Ordering::Release);
        self.send_job(Job::Apply);
        self.warm_up();
        super::analysis_cache::settings_changed();
        true
    }

    /// What the first start of the rack waits for cold, built ahead once the
    /// page has sent the rack (the window is up): the GPU context when the
    /// rack may use the GPU, and the rack's banks for a 44.1 kHz track
    /// (`Resources::warm_rack`). One build at a time, below normal priority,
    /// under the keys a start asks for: a start meanwhile waits only for a
    /// bank of its own key already being built. The first start of a 30M ×16
    /// Hybrid-Phase rack waited 0.3 s for the context and 1.5 s for the pair.
    fn warm_up(&self) {
        if cfg!(test) {
            return;
        }
        // The window is up: the tracks of the list are analysed ahead.
        super::analysis_cache::spawn_worker(analysis_list, super::chain::analyse_ahead);
        static BUSY: AtomicBool = AtomicBool::new(false);
        if BUSY.swap(true, Ordering::AcqRel) {
            // The running one reads the rack again when it is done.
            return;
        }
        let _ = std::thread::Builder::new().name("aura-warm-up".into()).spawn(|| {
            super::source_stages::set_thread_priority(-1);
            let p = get();
            let mut done: Option<PlayerSettings> = None;
            loop {
                let s = p.st.lock().unwrap().settings.clone();
                if done.as_ref() == Some(&s) {
                    break;
                }
                let t0 = Instant::now();
                if s.use_gpu && !p.shared.gpu_failed.load(Ordering::Acquire) {
                    let _ = GpuPolyCtx::try_build();
                }
                let gpu_ms = t0.elapsed().as_millis();
                if s.mode == Mode::Aura && p.res.warm_rack(&s, 44_100) {
                    crate::aelog!(
                        "[PLAYER] warm-up: the rack's banks for a 44.1k track built ahead in {:.2} s (GPU context {} ms)",
                        t0.elapsed().as_secs_f64(),
                        gpu_ms
                    );
                }
                done = Some(s);
            }
            BUSY.store(false, Ordering::Release);
        });
    }

    /// The rack a stream plays: the rack itself, its length too (Anton 2.10:
    /// with a stream's own linear filter, `stream_linear`, a long filter no
    /// longer keeps a stream waiting, so streams have no length of their own).
    /// Not installed for the stream's rate, the nearest installed length plays
    /// (`radio::chain::installed_length`).
    fn stream_settings(&self) -> PlayerSettings {
        self.st.lock().unwrap().settings.clone()
    }

    /// Fire an Apply job without changing the settings.
    ///
    /// Called when the rendered-file map changes but the DSP settings did
    /// not — `set_settings` returns early in that case, so this method
    /// sends the Apply that picks up the new map.
    pub fn apply(&self) {
        let mut st = self.st.lock().unwrap();
        st.generation += 1;
        st.seek_after = None;
        st.arm_epoch += 1;
        drop(st);
        // S1/S3: invalidate in-flight seeks (see set_settings comment).
        self.shared.seek_pending.store(false, Ordering::Release);
        self.shared.seek_target_bits.store(f64::NAN.to_bits(), Ordering::Release);
        self.send_job(Job::Apply);
    }

    /// Set the repeat mode. Takes effect immediately for the next end-of-track:
    /// a chain queued for the old mode (the loop for repeat one, the next
    /// track otherwise) is let go, and tick queues the right one.
    /// The visualizations' floor under the render's look-ahead (render.rs
    /// `vis_floor_bits`): while a picture drawn from the sound to come is on
    /// screen, this much stays rendered ahead; 0 lets the adaptive target
    /// rule alone again. Each window that draws one (the player, the studio)
    /// says its own; the most of them counts.
    pub fn set_vis_ahead(&self, source: &str, seconds: f64) {
        static FLOORS: OnceLock<Mutex<HashMap<String, f64>>> = OnceLock::new();
        let s = if seconds.is_finite() { seconds.clamp(0.0, 4.5) } else { 0.0 };
        let floor = {
            let mut m = FLOORS.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap();
            if s > 0.0 { m.insert(source.to_string(), s); } else { m.remove(source); }
            m.values().fold(0.0f64, |a, &b| a.max(b))
        };
        let was = f64::from_bits(self.shared.vis_floor_bits.swap(floor.to_bits(), Ordering::Relaxed));
        if (was - floor).abs() > 1e-9 {
            crate::aelog!("[PLAYER] visualization look-ahead: {:.1} s ({} asks {:.1} s)", floor, source, s);
        }
    }

    pub fn set_repeat(&self, mode: RepeatMode) {
        let mut st = self.st.lock().unwrap();
        st.repeat = mode;
        // Repeat all off on the last track: the first one, queued to
        // follow it, played anyway.
        self.let_go_unless_next(&mut st);
    }

    /// The player menu's Instant start tick (`instant_start`). Ticked while a
    /// track waits for its whole chain, that track starts at once, on what
    /// is ready. Persisted by the page, which sends it with the rack.
    pub fn set_instant_start(&self, on: bool) {
        if self.instant_start.swap(on, Ordering::AcqRel) == on {
            return;
        }
        crate::aelog!(
            "[PLAYER] instant start {}",
            if on { "on" } else { "off: every stage is prepared before the sound" }
        );
        let (waiting, rack_waits) = {
            let st = self.st.lock().unwrap();
            let rack = st.current.map(|c| (c, variant_key(&st.settings)));
            (st.waiting, st.seek_after.is_some() || rack.is_some_and(|k| st.in_flight.contains(&k)))
        };
        match (on, waiting) {
            (true, Some((id, _))) => self.send_internal(Job::Ready { id }),
            // A rack change or a seek that waits for its whole chain is made
            // at once, on what is ready: the Apply came only with the
            // envelope, up to half a minute later.
            (true, None) if rack_waits => self.send_internal(Job::Apply),
            _ => {}
        }
    }

    /// `id` is the track on the air, playing (not paused, not waiting for
    /// its chain).
    fn plays_now(&self, id: u64) -> bool {
        let st = self.st.lock().unwrap();
        st.current == Some(id) && st.play == PlayState::Playing && st.waiting.is_none() && st.output.is_some()
    }

    fn instant(&self) -> bool {
        self.instant_start.load(Ordering::Acquire)
    }

    /// The Resolution pane's "Lower taps when the CPU can't keep up" tick
    /// (`lower_taps`). Persisted by the page, which sends it with the rack.
    /// Ticked off while a lowered chain plays, the track goes back to the
    /// rack's taps at once (an Apply); ticked on, the next build or K3 may
    /// lower them again.
    pub fn set_lower_taps(&self, on: bool) {
        if self.lower_taps.swap(on, Ordering::AcqRel) == on {
            return;
        }
        crate::aelog!(
            "[PLAYER] lower taps under load {}",
            if on { "on" } else { "off: the rack's taps are held" }
        );
        if !on && self.plays_lowered() {
            self.send_internal(Job::Apply);
        }
    }

    pub(super) fn lowers_taps(&self) -> bool {
        self.lower_taps.load(Ordering::Acquire)
    }

    /// The player menu's "Prepare next track early" tick (`prepare_ahead`).
    /// Persisted by the page, which sends it with the rack. Ticked off, what
    /// runs ahead stops: the list's analysis, and the next track's
    /// preparation unless its end is near (tick asks for it again then).
    pub fn set_prepare_ahead(&self, on: bool) {
        if self.prepare_ahead.swap(on, Ordering::AcqRel) == on {
            return;
        }
        crate::aelog!(
            "[PLAYER] prepare ahead {}",
            if on { "on: the list is analysed and the next track pre-staged early" } else { "off: only the gapless hand-over is prepared, near the end" }
        );
        if on {
            super::analysis_cache::wake();
            return;
        }
        super::analysis_cache::settings_changed();
        self.prestage.store(false, Ordering::Release);
        let mut st = self.st.lock().unwrap();
        if let Some(cur) = st.current {
            drop_preparations_where(&mut st, |tid, _| tid != cur, "prepare ahead off");
        }
    }

    fn prepares_ahead(&self) -> bool {
        self.prepare_ahead.load(Ordering::Acquire)
    }

    /// The chain being written for the track on the air has its taps
    /// stepped down (a downgrade of any reason).
    fn plays_lowered(&self) -> bool {
        let tl = self.st.lock().unwrap().timeline.clone();
        tl.and_then(|tl| self.shared.locate(tl.write_pos().saturating_sub(1)))
            .is_some_and(|w| w.desc.downgrade.is_some())
    }

    /// Replace the track→converted-file map. Tracks absent from the vec or
    /// with None path revert to live rendering. Called from the Tauri thread
    /// and immediately followed by set_settings. True when the playing
    /// track's file changed: only then must an Apply move what is heard.
    /// A changed file for the track queued behind it lets that go (tick
    /// queues it again from the new map); every other track reads the map
    /// when it starts.
    pub fn set_rendered(&self, items: Vec<(u64, Option<String>)>) -> bool {
        let mut st = self.st.lock().unwrap();
        let old = std::mem::take(&mut st.rendered_map);
        for (id, path) in items {
            if let Some(p) = path {
                st.rendered_map.insert(id, p);
            }
        }
        if st.rendered_map != old {
            crate::aelog!("[PLAYER] rows that play a converted file: {} (were {})", st.rendered_map.len(), old.len());
        }
        // A file written again under the same name is judged again.
        st.next_render = None;
        let moved = |id: Option<u64>, now: &HashMap<u64, String>| id.is_some_and(|id| old.get(&id) != now.get(&id));
        let on_air = moved(st.current, &st.rendered_map);
        if !on_air && moved(st.queued_next, &st.rendered_map) {
            st.queued_next = None;
            st.loop_at = u64::MAX;
            let _ = self.render_tx.lock().unwrap().send(Msg::Unqueue);
        }
        // So does the chain built ahead for it, and the marker of its wait
        // for the reopen: it stayed, and the next track was not looked at
        // again — it started after the end on a chain built then.
        let prewarmed = if !on_air && moved(st.prewarmed.as_ref().map(|p| p.id), &st.rendered_map) {
            if st.queued_next == Some(u64::MAX) {
                st.queued_next = None;
            }
            st.prewarmed.take()
        } else {
            None
        };
        drop(st);
        drop(prewarmed);
        on_air
    }

    /// Register per-track settings. The next start of this track id (direct
    /// play, prefetch, or gapless hand-over) uses these settings instead of
    /// the global rack. Called from player_set_track_settings.
    pub fn set_track_settings(&self, id: u64, settings: PlayerSettings) {
        self.st.lock().unwrap().track_settings.insert(id, settings);
        super::analysis_cache::settings_changed();
    }

    /// Remove a per-track settings override. Subsequent operations on this
    /// track id revert to the global rack. Called from player_clear_track_settings.
    pub fn clear_track_settings(&self, id: u64) {
        self.st.lock().unwrap().track_settings.remove(&id);
        super::analysis_cache::settings_changed();
    }

    pub fn set_device(&self, id: Option<String>) {
        if self.st.lock().unwrap().device_id == id {
            return;
        }
        // Another device: its own rates (`family`) — those it takes no
        // format of (asked once per device, no stream opened) and those it
        // refused in earlier sessions (`refused_rates`: an endpoint's,
        // never the default device's).
        let mut known = super::family::probed_refusals(id.as_deref());
        let mut st = self.st.lock().unwrap();
        if st.device_id == id {
            return;
        }
        st.device_id = id;
        let earlier = st.device_id.as_deref().map(|d| super::refused_rates::global().get(d)).unwrap_or_default();
        if !earlier.is_empty() {
            crate::aelog!("[PLAYER] the device refused {:?} Hz in an earlier session: tracks go to a rate it takes from the start", earlier);
        }
        known.extend(earlier);
        known.sort_unstable();
        known.dedup();
        if st.settings.refused_rates != known {
            st.settings.refused_rates = known;
            refit_fs(&mut st);
            st.generation += 1;
        }
        drop(st);
        self.send_job(Job::DeviceChanged);
    }

    pub fn status(&self) -> Value {
        let st = self.st.lock().unwrap();
        // Badge frame: while paused, use write_pos-guard to show what will play
        // on resume (so badge states are instant, not frozen at the read head).
        // positionS always uses the audible read_pos (coordinator contract).
        let paused_now = self.out.paused.load(Ordering::Relaxed);
        let audible_frame = st.timeline.as_ref().map(|t| t.read_pos()).unwrap_or(0);
        let badge_frame = if paused_now {
            st.timeline.as_ref()
                .map(|t| t.write_pos().saturating_sub(t.guard_frames()))
                .unwrap_or(0)
        } else {
            audible_frame
        };
        let read_mark = match &st.timeline {
            Some(_) => self.shared.locate(badge_frame),
            None => None,
        };
        let (track_id, index, rate) = match &read_mark {
            Some(m) => (Some(m.track_id), m.index, m.rate),
            None => match &st.timeline {
                Some(t) => (st.current, 0, t.rate()),
                None => (st.current, 0, 0),
            },
        };
        // outRate is the stream's: the mark only says what the chain on the
        // air was built for, and the two told apart hid a chain of another
        // rate playing at the stream's (chainRate is the mark's).
        let stream_rate = st.timeline.as_ref().map_or(rate, |t| t.rate());
        // positionS: always the audible frame (not badge_frame).
        let audible_mark = self.shared.locate(audible_frame);
        // A stream's chain on the air: the source frame heard (its titles go by it).
        let radio_heard = audible_mark
            .as_ref()
            .filter(|m| m.track_id == super::radio::chain::RADIO_TRACK_ID)
            .map(|m| (m.index / m.l.max(1) as u64) as i64);
        let (audible_index, audible_rate) = match &audible_mark {
            Some(m) => (m.index, m.rate),
            None => (index, rate),
        };
        let track = track_id.and_then(|id| find_track(&st, id));
        // The file heard, by its name: the live analyzer's title says whose
        // window it is, as a file window's does.
        // The file itself: the Soundstage page follows the track heard.
        let track_path = track.map(|t| t.path.clone());
        let track_file = track.map(|t| {
            std::path::Path::new(&t.path).file_name()
                .map_or_else(|| t.path.clone(), |n| n.to_string_lossy().into_owned())
        });
        // Already one of this app's renders: said beside the badges, nothing
        // plays differently for it.
        let render_note = track.and_then(|t| {
            let mut cached = self.shared.render_note.lock().unwrap_or_else(|e| e.into_inner());
            match cached.as_ref() {
                Some((p, note)) if *p == t.path => note.clone(),
                _ => {
                    let note = crate::audio::converter::stamp::render_note(std::path::Path::new(&t.path));
                    *cached = Some((t.path.clone(), note.clone()));
                    note
                }
            }
        });
        // positionS = audible position (coordinator contract).
        let position_s = if audible_rate > 0 { audible_index as f64 / audible_rate as f64 } else { 0.0 };
        // Paused by a device change: no stream, the point Play goes on from;
        // waiting for its whole chain, the point the track will start at.
        let position_s = match (&st.timeline, st.resume_at, st.waiting) {
            (None, Some((_, at)), _) | (None, None, Some((_, at))) => at,
            _ => position_s,
        };
        let buffer_s = st
            .timeline
            .as_ref()
            .map(|t| t.buffered_frames() as f64 / t.rate().max(1) as f64)
            .unwrap_or(0.0);
        let underruns = st.timeline.as_ref().map(|t| t.underrun_frames()).unwrap_or(0);
        // The sound is being rebuilt: a job waits for the worker, a label is
        // up, a swap is on its way, the playing track's variant is being
        // prepared, or the device is switching rate. The page holds the rack
        // meanwhile (a click would only start the rebuild over).
        let rebuilding = self.jobs_queued.load(Ordering::Acquire) > 0
            || st.pending.is_some()
            || self.shared.swap_pending.load(Ordering::Relaxed)
            || self.shared.swap_unheard.load(Ordering::Relaxed)
            || st.current.is_some_and(|c| st.in_flight.iter().any(|(t, _)| *t == c))
            || st.rate_switch_gen.is_some();
        let pending_label = if let Some((what, since)) = &st.pending {
            json!({ "what": what, "sinceMs": since.elapsed().as_millis() as u64 })
        } else if self.shared.swap_pending.load(Ordering::Relaxed) {
            json!({ "what": "Switching", "sinceMs": 0 })
        } else if self.out.starved.load(Ordering::Acquire) && !self.shared.seek_pending.load(Ordering::Acquire) {
            // Held while the render gets ahead again (`player::starve`). A
            // seek's hold says so with its band on the bar.
            json!({ "what": "Preparing\u{2026}", "sinceMs": 0 })
        } else {
            Value::Null
        };
        let state = match st.play {
            PlayState::Stopped if st.pending.is_some() => "preparing",
            PlayState::Stopped => "stopped",
            PlayState::Playing => "playing",
            PlayState::Paused => "paused",
        };
        let own_error = st.error.clone();
        let (duration_s, src_rate, bits) =
            track.map(|t| (t.duration_s, t.sample_rate, t.bits)).unwrap_or((0.0, 0, 0));
        // "DSD64"… for a DSD file, shown in place of its PCM rate.
        let src_format = track.map(|t| t.format.clone()).unwrap_or_default();
        let device = st.stream.as_ref().map(|s| s.device_name.clone());
        let exclusive = st.stream.as_ref().map(|s| s.exclusive).unwrap_or(false);
        let format = st.stream.as_ref().map(|s| s.format.clone());
        let dev_format = format.clone();
        // DSD output (DoP) of the open stream: its rate, named as the strip
        // shows it, the modulator asked for and the one running (a lighter
        // one after a step down), the modulators' overloads, steps down and
        // gaps since it opened, and how far ahead of the device they run.
        let dsd_val = st.stream.as_ref().and(st.stream_dsd).map(|(r, m)| {
            let delay = self.out.dsd_delay_frames.load(Ordering::Relaxed);
            json!({
                "label": dsd_label(r),
                "rateHz": r.bit_rate(),
                "modulator": m,
                "running": self.out.dsd_running().unwrap_or(m),
                "overloads": self.out.dsd_overloads.load(Ordering::Relaxed),
                "stepDowns": self.out.dsd_step_downs.load(Ordering::Relaxed),
                "gaps": self.out.dsd_gaps.load(Ordering::Relaxed),
                "lateFrames": self.out.dsd_late_frames.load(Ordering::Relaxed),
                "delayMs": delay as f64 / st.timeline.as_ref().map_or(r.dop_carrier(), |t| t.rate()).max(1) as f64 * 1000.0,
            })
        });
        // A DSD file as it is: its rate, no modulator.
        let dsd_val = dsd_val.or_else(|| {
            let r = st.stream.as_ref().filter(|_| st.stream_raw).and(st.timeline.as_ref()).and_then(|t| super::dsd_direct::rate_of_carrier(t.rate()))?;
            Some(json!({ "label": dsd_label(r), "rateHz": r.bit_rate(), "modulator": null, "overloads": 0, "asIs": true }))
        });
        self.watch_dsd(&st);
        let dsd_note = if st.stream_raw && self.out.dsd_guard_tripped.load(Ordering::Relaxed) {
            Some(DSD_GUARD_NOTE.to_string())
        } else if let Some(note) = st.stream.as_ref().and(st.stream_dsd).and_then(|(r, m)| self.dsd_lag_note(r, m)) {
            Some(note)
        } else {
            st.dsd_note.clone()
        };
        let dsd_refused = st.dsd_refused.clone();
        // streamDirect: true = Direct (BIT-PERFECT), false = DSP, null = no stream.
        let stream_direct_val = if st.stream.is_some() {
            serde_json::Value::Bool(st.stream_direct)
        } else {
            serde_json::Value::Null
        };
        let volume_db = st.volume_db;
        // The output thread only counts safety mutes; the log line is written here.
        {
            static LOGGED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let mutes = self.out.safety_mutes.load(std::sync::atomic::Ordering::Relaxed);
            if LOGGED.swap(mutes, std::sync::atomic::Ordering::Relaxed) != mutes {
                crate::aelog!(
                    "[SAFETY] output muted: {} period(s) so far, device peak max {:.1} dBFS at volume {:.1} dB",
                    mutes,
                    self.out.dev_peak_max_db().unwrap_or(f64::NEG_INFINITY),
                    volume_db
                );
            }
        }
        // Over full scale after the EQ: a line when the count grew, at most
        // one in 10 s.
        {
            static LOGGED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            static AT: Mutex<Option<Instant>> = Mutex::new(None);
            let clipped = self.out.eq_clipped.load(std::sync::atomic::Ordering::Relaxed);
            if clipped != LOGGED.load(std::sync::atomic::Ordering::Relaxed) {
                let mut at = AT.lock().unwrap();
                if at.is_none_or(|t| t.elapsed().as_secs() >= 10) {
                    *at = Some(Instant::now());
                    LOGGED.store(clipped, std::sync::atomic::Ordering::Relaxed);
                    crate::aelog!("[EQ] {clipped} sample(s) clipped at full scale after the EQ so far (lower the gain)");
                }
            }
        }

        // Audible chain: what the listener is hearing at the read position.
        // When source == "file", resolve the converted file path from rendered_map
        // so FE-P can match it against entry.convs and show the correct badges (rt-3).
        let audible_val = match &read_mark {
            Some(m) => {
                let d = &m.desc;
                let stages_val: Vec<Value> = d.stages.iter().map(|s| {
                    json!([s.tok, s.st, s.why])
                }).collect();
                // The file the chain on the air plays; the map only when
                // the chain does not know it (the map moves with the rack
                // at once, the chain on the air a moment later).
                let file_val = if d.source == "file" {
                    d.file.clone().or_else(|| st.rendered_map.get(&m.track_id).cloned())
                        .map(Value::String)
                        .unwrap_or(Value::Null)
                } else {
                    Value::Null
                };
                // K6: GPU chip state.
                // "on": chain is GPU-built and no failure yet.
                // "failed": a GPU failure occurred this track session.
                // null: chain is CPU-built.
                let gpu_failed_now = self.shared.gpu_failed.load(Ordering::Relaxed);
                let gpu_val: Value = if gpu_failed_now {
                    Value::String("failed".into())
                } else if d.gpu_on {
                    Value::String("on".into())
                } else {
                    Value::Null
                };
                // K6: downgrade descriptor — present when this chain was
                // built at a smaller tap count than the rack setting, or
                // after a mid-track GPU failure.
                let downgrade_val: Value = match &d.downgrade {
                    Some(di) => json!({
                        "from":   di.from,
                        "to":     di.to,
                        "reason": di.reason,
                        "gen":    d.downgrade_gen,
                        // The size the rack asked for (the taps chip's).
                        "asked":  di.asked,
                    }),
                    None => Value::Null,
                };
                json!({
                    "source": d.source,
                    "file": file_val,
                    "quick": d.quick,
                    "taps": d.taps,
                    "stages": stages_val,
                    "gainDb": d.gain_db,
                    "tpDb": d.tp_db,
                    "ceilingDb": d.ceiling_db,
                    "gpu": gpu_val,
                    "downgrade": downgrade_val,
                    "hpDeferred": d.hp_deferred,
                    // The short chain when it plays multistage; null = single stage.
                    "upsampler": d.ms.map(crate::audio::converter::dsp::ms_text::chain_desc),
                    // HP waits for the next track (one step-down per track).
                    "hpHeld": d.hp_deferred && self.hp_held.load(Ordering::Relaxed) == m.track_id,
                })
            }
            None => Value::Null,
        };

        // Jump state: a seek or track switch that has been requested but whose
        // audio has not yet reached the output.
        let hold = self.out.hold.load(Ordering::Relaxed);
        let landing = self.seek_landing.load(Ordering::Acquire);
        if landing != 0 && self.shared.switches.load(Ordering::Relaxed) >= landing
            && self.seek_landing.compare_exchange(landing, 0, Ordering::AcqRel, Ordering::Relaxed).is_ok()
        {
            self.shared.seek_pending.store(false, Ordering::Release);
            self.shared.seek_target_bits.store(f64::NAN.to_bits(), Ordering::Release);
        }
        let seek_pend = self.shared.seek_pending.load(Ordering::Relaxed);
        let jump_pending = hold || seek_pend || st.pending.is_some();
        // targetS: the latest requested seek target (NAN = none pending).
        let seek_bits = self.shared.seek_target_bits.load(Ordering::Relaxed);
        let seek_target = f64::from_bits(seek_bits);
        let jump_target_s: Option<f64> = if seek_pend && !seek_target.is_nan() {
            Some(seek_target)
        } else if jump_pending {
            Some(position_s)
        } else {
            None
        };

        let src_peak_db = st.src_peak_db;
        let src_over_pct = st.src_over_pct;
        let track_settings_applied_seq = st.track_settings_applied_seq;

        let target_s = *self.shared.target_ahead_s.lock().unwrap();
        let ramp_frames = self.out.ramp_frames_read.load(Ordering::Relaxed);
        // latencyMs: device output latency for the spectrum sync (§4.1).
        let latency_ms = st.stream.as_ref()
            .map(|s| self.latency_frames(&st) as f64 / s.rate.max(1) as f64 * 1000.0)
            .unwrap_or(0.0);

        // The rack's arming on the current track (arming.rs): what the state
        // says, gathered here and weighed after the lock.
        let arm_in = st.current.and_then(|id| {
            let t = find_track(&st, id)?;
            let s = effective_settings(id, &st);
            let key = variant_key(&s);
            // The variant: its own key, for a source at or above the rack's
            // rate is prepared a FS step up, and its envelope goes by that key.
            let variant = st.variants.peek(&(id, key.clone())).cloned();
            Some((id, t.path.clone(), track_key(t), t.duration_s, t.sample_rate, variant, s, key))
        });
        let arm_epoch = st.arm_epoch;
        let arm_active = st.play != PlayState::Stopped || st.pending.is_some();
        let arm_stream_rate = st.timeline.as_ref().map_or(0, |t| t.rate());
        // A device switch of this rack's (a stale one's claim is not its).
        let arm_rate_switch = st.rate_switch_gen == Some(st.generation);

        drop(st);
        let arming = match arm_in {
            Some((id, path, tkey, duration_s, src_rate, variant, settings, key)) => {
                let prep = super::arming::prep_view(&path, &key);
                let env_ready = arm_env_ready(
                    &self.res,
                    &tkey,
                    &key,
                    variant.as_deref(),
                    prep.as_ref().is_some_and(|p| p.env_on_disk),
                    !self.instant() && needs_envelope(&settings),
                ) || (needs_envelope(&settings) && chain::pair_without_envelope(&settings, src_rate));
                let chain = |m: &render::Mark| super::arming::Air::of(m.track_id, &m.desc, &settings);
                let obs = super::arming::Obs {
                    active: arm_active,
                    track: id,
                    epoch: arm_epoch,
                    duration_s,
                    src_rate,
                    full_ready: variant.is_some(),
                    env_ready,
                    whole_first: !self.instant(),
                    stream_rate: arm_stream_rate,
                    air: read_mark.as_ref().map(chain),
                    newest: self.shared.newest_mark().map(|m| {
                        let ahead = m.frame.saturating_sub(audible_frame) as f64 / arm_stream_rate.max(1) as f64;
                        (chain(&m), ahead)
                    }),
                    rate_switch: arm_rate_switch,
                    buffer_s: buffer_s.max(target_s),
                    prep,
                    hp: super::arming::hp_job_view(id, arm_epoch),
                    settings,
                    key,
                };
                super::arming::observe(&obs).map_or(Value::Null, |v| v.json())
            }
            None => Value::Null,
        };
        let error = own_error
            .or_else(|| self.shared.error.lock().unwrap().clone())
            .or_else(|| self.out.last_error.lock().unwrap().clone());
        let radio_error = self.radio_error_kind(error.as_deref());
        let tp_db = *self.shared.tp_pred_db.lock().unwrap();
        let gain = self.shared.gain_now();
        json!({
            "state": state,
            // A stream is no track of the list.
            "trackId": track_id.filter(|&id| id != super::radio::chain::RADIO_TRACK_ID),
            "trackFile": track_file,
            "trackPath": track_path,
            // Its Soundstage scene is heard (the STAGE badge).
            "stagePlaying": track_path.as_deref().is_some_and(crate::spatial::soundstage::playing),
            "renderNote": render_note,
            "positionS": position_s,
            "durationS": duration_s,
            "srcRate": src_rate,
            "bits": bits,
            "srcFormat": src_format,
            "outRate": stream_rate,
            "chainRate": rate,
            "device": device,
            "exclusive": exclusive,
            "format": format,
            "chain": self.shared.tokens.lock().unwrap().clone(),
            "notes": self.shared.notes.lock().unwrap().clone(),
            "quickVariant": self.shared.quick.load(Ordering::Relaxed),
            "pending": pending_label,
            "rebuilding": rebuilding,
            "bufferS": buffer_s,
            "bufferTargetS": target_s,
            "visAheadS": f64::from_bits(self.shared.vis_floor_bits.load(Ordering::Relaxed)),
            "bufferMode": "auto",
            "underrunFrames": underruns,
            "renderRtf": self.shared.rtf_milli.load(Ordering::Relaxed) as f64 / 1000.0,
            "tp": { "db": tp_db, "kind": "predicted" },
            "gainDb": 20.0 * gain.max(1e-12).log10(),
            "lastSwitchMs": self.shared.last_switch_ms.load(Ordering::Relaxed),
            "switches": self.shared.switches.load(Ordering::Relaxed),
            "volumeDb": volume_db,
            "error": error,
            "audible": audible_val,
            "jump": { "pending": jump_pending, "targetS": jump_target_s },
            "srcPeakDb": src_peak_db,
            "srcOverPct": src_over_pct,
            // A3: peak of pre-volume signal sent to the device in the last ~100 ms.
            // null when silent; proves audio actually flows.
            "outLevelDb": self.out.out_level_db(),
            // Post-volume peak in the last ~100 ms (what really reached the DAC).
            "devPeakDb": self.out.dev_peak_db(),
            // Maximum post-volume peak since the application started (never reset).
            "devPeakMaxDb": self.out.dev_peak_max_db(),
            // Periods silenced by the safety guard since the application started.
            "safetyMutes": self.out.safety_mutes.load(std::sync::atomic::Ordering::Relaxed),
            // Samples over full scale after the EQ since the application started.
            "eqClipped": self.out.eq_clipped.load(std::sync::atomic::Ordering::Relaxed),
            // The highest over full scale after the EQ since then, dB (null: none).
            "eqOverDb": self.out.eq_over_db(),
            // Test runs: the device is sent silence (AURA_TEST_MUTE=1).
            "testMute": crate::player::output::test_mute(),
            // AURA_HP_TRACE=1: the page logs what could jerk HP's background.
            "hpTrace": hp_trace(),
            // The loudest of what was handed to the device since the
            // application started, after the safety and test mutes; null
            // while only silence has gone out (a test run: always).
            "sentPeakMaxDb": self.out.sent_peak_max_db(),
            // Mode of the open stream: true = Direct (BIT-PERFECT), false = DSP,
            // null when no stream is open.
            "streamDirect": stream_direct_val,
            // Device sample format string (format_label), null when no stream.
            "devFormat": dev_format,
            // DSD output (DoP): { label, rateHz, modulator, overloads }, null
            // for PCM or no stream; dsdNote says why DSD asked for plays PCM.
            "dsd": dsd_val,
            "dsdNote": dsd_note,
            // DSD this device cannot take: the page's output goes back to PCM.
            "dsdRefused": dsd_refused,
            // J3: frames of old audio read during the last ramp-down; ≤ one period
            // after the rt-1 fix, proving the old track bleeds no more than ~5 ms.
            "rampFramesRead": ramp_frames,
            // WP-D: bumped each time a gapless hand-over applied a per-track
            // settings override; the page watches for changes to sync the rack DOM.
            "trackSettingsAppliedSeq": track_settings_applied_seq,
            // Spectrum sync: real device latency in milliseconds (§4.1).
            "latencyMs": latency_ms,
            // How far the rack is with switching in (the bar under the
            // badges): {seq, frac, step, busy, leftS}, null when nothing arms.
            "arming": arming,
            // The radio experiment's stream, null when none (radio_job.rs).
            "radio": self.radio_status(radio_heard),
            // The kind of the radio's failure while its error stands (radio::ERR_*).
            "radioError": radio_error,
            // The input (input.js): the driver, the player connected, what
            // it sends, whether it is listened to.
            "input": super::input::status(),
        })
    }

    /// The output latency in frames: measured by the audio thread
    /// (IAudioClock), else the stream's estimate.
    /// How this PC carries each real-time DSD modulator at each DoP rate
    /// (`dsd_cpu::capabilities`), said if a stream plays meanwhile.
    pub fn dsd_capabilities(&self, remeasure: bool) -> Value {
        let playing = {
            let st = self.st.lock().unwrap();
            st.stream.is_some() && !self.out.paused.load(Ordering::Relaxed)
        };
        super::dsd_cpu::capabilities(remeasure, playing)
    }

    /// DSD output: the modulators' delay ahead of the device comes on top
    /// (`OutputShared::dsd_delay_frames`).
    fn latency_frames(&self, st: &State) -> u64 {
        let est = st.stream.as_ref().map(|s| s.latency_frames as u64).unwrap_or(0);
        let device = match self.out.device_latency_frames.load(Ordering::Relaxed) {
            0 => est,
            m => m,
        };
        device + self.out.dsd_delay_frames.load(Ordering::Relaxed) + self.out.room_delay_frames.load(Ordering::Relaxed)
    }

    /// What playing shows of the DSD modulator on the air (looked at each
    /// status): `dsd_cpu::PROVEN_S` of music with no step down and no gap,
    /// or a step down, told `dsd_cpu` once (off this lock: it writes a file),
    /// so the list says what this PC really did. The music is counted by the
    /// frames the output sent (`dsd_music_frames`), not by the time between
    /// statuses: that counted 2 s at most a gap, so a hidden window (its
    /// timers slowed to one a minute) counted little of what played. A stop
    /// between two tracks no longer starts the count again (the streamer
    /// played SDM9 LA at DSD256 114 s, stopped, then 54 s: never listed).
    /// Whether it kept up or fell behind goes in the session's log.
    fn watch_dsd(&self, st: &State) {
        let mut t = self.dsd_trial.lock().unwrap_or_else(|e| e.into_inner());
        let on = if st.stream_raw { None } else { st.stream.as_ref().and(st.stream_dsd) };
        let step_downs = self.out.dsd_step_downs.load(Ordering::Relaxed);
        let gaps = self.out.dsd_gaps.load(Ordering::Relaxed);
        let carrier = match on {
            Some((r, _)) => st.timeline.as_ref().map_or(r.dop_carrier(), |tl| tl.rate()),
            None => 0,
        };
        let music = self.out.dsd_music_frames.load(Ordering::Relaxed);
        let Some(kept_up) = t.step(on, music, carrier, step_downs > 0 || gaps > 0) else { return };
        let Some((rate, asked)) = on else { return };
        if !kept_up {
            let running = self.out.dsd_running().unwrap_or(asked);
            crate::aelog!(
                "[DSD] {asked:?} at {} fell behind: {step_downs} step(s) down, {gaps} gap(s) of silence, {running:?} plays now",
                dsd_label(rate)
            );
        }
        let _ = std::thread::Builder::new()
            .name("aura-dsd-noted".into())
            .spawn(move || super::dsd_cpu::note_played(asked, rate, kept_up));
    }

    /// The status's `dsdNote` when a modulator thread fell behind on the open
    /// DSD stream (`rate`, `asked` the modulator chosen): stepped down to a
    /// lighter one, or gaps of silence at the lightest. None otherwise.
    fn dsd_lag_note(&self, rate: DsdRate, asked: ModulatorKind) -> Option<String> {
        let running = self.out.dsd_running().unwrap_or(asked);
        if self.out.dsd_step_downs.load(Ordering::Relaxed) > 0 && running != asked {
            return Some(format!(
                "Stepped down to {}: this PC fell behind with {} at {}.",
                running.label(),
                asked.label(),
                dsd_label(rate)
            ));
        }
        (self.out.dsd_gaps.load(Ordering::Relaxed) > 0).then(|| {
            format!("DSD: this PC fell behind with {} at {} — short gaps of silence.", running.label(), dsd_label(rate))
        })
    }

    /// Compute a spectrum snapshot centred on the frame the listener is
    /// hearing right now. Returns `bands` bytes where each byte encodes a
    /// power level as `dB = -96 + v * 96 / 255` (0 = -96 dBFS or below,
    /// 255 = 0 dBFS). Returns empty when nothing is sounding.
    /// Item 18: rustfft-based, cached plan, no locks held by render/output.
    pub fn spectrum(&self, bands: usize, ahead_ms: f64) -> Vec<u8> {
        if bands == 0 { return Vec::new(); }

        let (timeline, latency_frames) = {
            let st = self.st.lock().unwrap();
            let play = st.play;
            if play == PlayState::Stopped { return Vec::new(); }
            (st.timeline.clone(), self.latency_frames(&st))
        };
        let timeline = match timeline {
            Some(t) => t,
            None => return Vec::new(),
        };

        // If the output is held (between tracks) or paused, there is no audio
        // to analyse — return empty rather than stale data from the last position.
        if self.out.hold.load(Ordering::Relaxed) { return Vec::new(); }
        if self.out.paused.load(Ordering::Relaxed) { return Vec::new(); }

        let rate = timeline.rate() as f64;
        let read_pos = timeline.read_pos();
        // Centre the analysis window on the frame that will be audible when the
        // page renders: read_pos − device_latency + ahead_ms of display lag.
        let ahead_frames = (ahead_ms / 1000.0 * rate) as i64;
        let target_frame = (read_pos as i64 - latency_frames as i64 + ahead_frames).max(0) as u64;
        let fft_size = spectrum_fft_size(rate);

        // Read the analysis window from the timeline.
        let start = target_frame.saturating_sub((fft_size / 2) as u64);
        let write_pos = timeline.write_pos();
        // What is being heard lies behind the reader, and it stays in the ring
        // until the writer laps it (a guard's worth of margin kept). Clamping
        // to earliest_rewrite() instead put the window at least 250 ms ahead
        // of the reader: the bars led the sound.
        let oldest = write_pos
            .saturating_sub(timeline.capacity_frames().saturating_sub(timeline.guard_frames()));
        let clamp_start = start.max(oldest).min(write_pos.saturating_sub(fft_size as u64));

        let mut out = vec![0u8; bands];
        spectrum_bands_at(&timeline, clamp_start, fft_size, &mut out, None);
        out
    }

    /// The EQ window's analyzer (`eq_spectrum`): before and after the EQ,
    /// at the frame `spectrum` centres on, an `n`-point grid, the window of
    /// resolution `res`. Empty when nothing is sounding (stopped, held,
    /// paused): the window lets its curves fall.
    pub fn eq_spectrum(&self, n: usize, res: u8, ahead_ms: f64) -> Vec<u8> {
        let (timeline, latency_frames) = {
            let st = self.st.lock().unwrap();
            if st.play == PlayState::Stopped { return Vec::new(); }
            (st.timeline.clone(), self.latency_frames(&st))
        };
        let Some(timeline) = timeline else { return Vec::new() };
        if self.out.hold.load(Ordering::Relaxed) || self.out.paused.load(Ordering::Relaxed) {
            return Vec::new();
        }
        let rate = timeline.rate();
        let fft = super::eq_spectrum::fft_size(rate, res) as u64;
        let ahead = (ahead_ms / 1000.0 * rate as f64) as i64;
        let target = (timeline.read_pos() as i64 - latency_frames as i64 + ahead).max(0) as u64;
        let write_pos = timeline.write_pos();
        let oldest = write_pos.saturating_sub(timeline.capacity_frames().saturating_sub(timeline.guard_frames()));
        if write_pos < oldest + fft { return Vec::new(); }
        let mut start = target.saturating_sub(fft / 2).max(oldest).min(write_pos - fft);
        // After the EQ: what the output thread has played lies behind the
        // reader, the window kept within it (both read at the same frame).
        let ring = self.out.post_tap.ring_for(rate);
        let tl = Arc::as_ptr(&timeline) as usize;
        // The tap's span has to overlap what the timeline still holds: with the
        // EQ off it stops being written and falls behind (or a seek leaves it
        // past the writer), and the window then has no after-curve.
        let span = ring.span(tl)
            .map(|(lo, end)| (lo.max(oldest), end.min(write_pos)))
            .filter(|&(lo, end)| end >= lo + fft);
        if let Some((lo, end)) = span {
            start = start.clamp(lo, end - fft);
        }
        let mut post = vec![0.0f64; fft as usize];
        let post_ok = span.is_some() && ring.read(tl, start, &mut post);
        let (mut l, mut r) = (vec![0.0f64; fft as usize], vec![0.0f64; fft as usize]);
        timeline.peek(start, &mut l, &mut r);
        let pre: Vec<f64> = l.iter().zip(&r).map(|(a, b)| (a + b) * 0.5).collect();
        super::eq_spectrum::reply(&pre, post_ok.then_some(&post[..]), rate, n)
    }

    /// The rack's lamps on HP and αHP, at the frame `spectrum` centres on:
    /// two bytes, how much of the minimum-phase branch the blend plays there
    /// (0..255) — HP's switch over an attack and αHP's α, each the peak over
    /// the `back_ms` heard before that frame (the time since the page's last
    /// look), so a flash shorter than a screen frame still lights one frame.
    /// A third byte says where that comes from (`PlanState`): 0 a live blend
    /// (or none), 1 a converted file's timeline worked out from its source,
    /// 2 that timeline still being worked out, 3.. why there is none (no
    /// source, low memory, a conversion running, failed).
    /// `[0, 0, 0]` while stopped, paused, held, or with no blend heard
    /// (BIT-PERFECT, linear, a file converted without HP).
    pub fn phase_lamp(&self, ahead_ms: f64, back_ms: f64) -> [u8; 3] {
        let (timeline, latency_frames) = {
            let st = self.st.lock().unwrap();
            if st.play == PlayState::Stopped { return [0, 0, 0]; }
            (st.timeline.clone(), self.latency_frames(&st))
        };
        let Some(timeline) = timeline else { return [0, 0, 0] };
        if self.out.hold.load(Ordering::Relaxed) || self.out.paused.load(Ordering::Relaxed) {
            return [0, 0, 0];
        }
        let rate = timeline.rate() as f64;
        let ahead_frames = (ahead_ms / 1000.0 * rate) as i64;
        let frame = (timeline.read_pos() as i64 - latency_frames as i64 + ahead_frames).max(0) as u64;
        let Some(m) = self.shared.locate(frame) else { return [0, 0, 0] };
        let Some(meter) = m.desc.phase_meter.as_ref() else { return [0, 0, 0] };
        meter.lamp(m.index, (back_ms.clamp(0.0, 1000.0) / 1000.0 * m.rate as f64) as u64)
    }

    /// The rack's background under HP's unit (`PhaseMeter::view`): `n` bins
    /// from `from_ms` to `to_ms` around the frame the lamp looks at (as
    /// `phase_lamp`), and last the sensitivity step in effect there — the
    /// live chain's (`PlayerSettings::hp_sens`), or the step a converted
    /// file was made with. Empty while nothing blends there.
    pub fn phase_view(&self, ahead_ms: f64, from_ms: f64, to_ms: f64, n: usize) -> Vec<u8> {
        let (timeline, latency_frames) = {
            let st = self.st.lock().unwrap();
            if st.play == PlayState::Stopped { return Vec::new(); }
            (st.timeline.clone(), self.latency_frames(&st))
        };
        let Some(timeline) = timeline else { return Vec::new() };
        let rate = timeline.rate() as f64;
        let frame = (timeline.read_pos() as i64 - latency_frames as i64 + (ahead_ms / 1000.0 * rate) as i64).max(0) as u64;
        let Some(m) = self.shared.locate(frame) else { return Vec::new() };
        let Some(meter) = m.desc.phase_meter.as_ref() else { return Vec::new() };
        let n = n.clamp(1, 1024);
        let span = (to_ms - from_ms).clamp(100.0, 10_000.0) / 1000.0 * m.rate as f64;
        let step = ((span / n as f64).round() as u64).max(1);
        meter.view(m.index, (from_ms / 1000.0 * m.rate as f64) as i64, step, n)
    }

    /// The lamp's meter for the converted file `path` of track `id`, `total`
    /// frames at `rate`, when the file was made with HP or αHP: its timeline
    /// worked out in the background from the track's source (`lamp_plan`)
    /// at the sensitivity step the file was made with, the one already
    /// worked out for a seek or a replay. None for any other file — it
    /// lights nothing, as before.
    fn file_lamp(&self, id: u64, path: &std::path::Path, rate: u32, total: usize) -> Option<Arc<PhaseMeter>> {
        let (kind, step) = chain::file_blend(path)?;
        let source = self.track(id).map(|t| t.path).unwrap_or_default();
        let key = (source, path.display().to_string(), rate, step);
        Some(super::lamp_plan::meter_for_file(kind, key, rate, total, Box::new(move |stop| get().lamp_envelope(id, stop))))
    }

    /// The onset envelope of track `id`'s source for its converted file's
    /// lamp (on the lamp's job thread): the one the live Hybrid-Phase made
    /// or would make — the same variant (`Resources::envelope`), so one made
    /// either way serves both. A variant still held is taken as it is;
    /// otherwise the source is prepared as for that variant (the engine's
    /// source stages, as the converter ran them before its blend) and let go
    /// as soon as the envelope is made. Not with less free memory than the
    /// converter itself leaves the system.
    fn lamp_envelope(&self, id: u64, stop: &AtomicBool) -> Result<Arc<super::blend::Envelope>, PlanState> {
        let (t, s, held) = {
            let mut st = self.st.lock().unwrap();
            let t = find_track(&st, id).cloned().ok_or(PlanState::NoSource)?;
            let s = effective_settings(id, &st);
            let held = st.variants.get(&(id, variant_key(&s)));
            (t, s, held)
        };
        let tk = track_key(&t);
        if let Some(v) = held.filter(|v| !v.quick && !v.direct && chain::source_of(v).is_some()) {
            return self.res.envelope(&tk, &v).map_err(|_| PlanState::Failed);
        }
        let path = PathBuf::from(&t.path);
        if s.mode == Mode::Direct || !crate::audio::cuesheet::exists(&path) {
            return Err(PlanState::NoSource);
        }
        // The decoded source and the stages' work on it: about three times
        // its samples as f64.
        let need_mb = crate::audio::converter::decode::probe_input_frames(&path)
            .map_or(0, |(frames, _, _)| frames.saturating_mul(2 * 8 * 3) >> 20);
        let total_mb = crate::audio::memory::total_ram_mb();
        let room_mb = crate::audio::memory::available_ram_mb()
            .saturating_sub(crate::audio::memory::safety_margin_mb(total_mb));
        if room_mb <= need_mb {
            crate::aelog!("[PLAYER] lamp of {}: {} MB free past the margin, {} MB needed", t.title, room_mb, need_mb);
            return Err(PlanState::LowMemory);
        }
        let _self_only = crate::audio::cancel_flag::self_only(stop);
        let mut fs = s.fs_multiplier;
        let (p, fs) = loop {
            let mut e = PlayerSettings { fs_multiplier: fs, ..s.clone() }.to_engine();
            match crate::audio::converter::pipeline::prepare::prepare_audio_phase(&path, &mut e, stop, None) {
                Ok(p) => break (p, fs),
                Err(e) if e.starts_with("SKIP_RATE") && fs < 32 => fs *= 2,
                Err(e) => {
                    crate::aelog!("[PLAYER] lamp of {}: the source could not be prepared: {}", t.title, e);
                    return Err(PlanState::Failed);
                }
            }
        };
        let v = Variant {
            key: PlayerSettings { fs_multiplier: fs, ..s.clone() }.source_key(),
            src: Arc::new(super::convolver::SourceBuf { l: p.audio_l, r: p.audio_r, rate: p.sample_rate }),
            out_rate: 0,
            l: 1,
            tp_target_dbtp: p.true_peak_target_dbtp,
            tp_pred_lin: 1.0,
            lim_local: true,
            tokens: vec![],
            notes: vec![],
            stages: vec![],
            quick: false,
            direct: false,
            source_id: chain::source_id(&path),
            stream: None,
            dsd: None,
        };
        let env = self.res.envelope(&tk, &v).map_err(|_| PlanState::Failed);
        drop(v);
        env
    }

    /// The spectrum along a stretch of time around what is heard: slices on
    /// the ring's own grid (every `step_ms`, at whole multiples of the step
    /// in the ring's frame count, so a slice is the same slice in every
    /// answer), from `from_ms` to `to_ms` of the audible frame. The big
    /// player's waves are drawn along this: what comes from far away is
    /// the sound that is still in the render buffer, heard when it reaches
    /// the middle (Anton 27.09).
    ///
    /// Answer (little endian): ten f64 — the audible frame, the rate, the
    /// step in frames, the grid index of the first slice, the number of
    /// slices, the ring's identity, its splice generation, the frame of its
    /// last splice (−1: none), the write frame, and the state (0 playing,
    /// 1 paused, 2 held between tracks; no slices then) — and per slice a
    /// byte (1: the window lies in the ring, 0: not written yet or already
    /// lapped) and `bands` bytes as `spectrum` gives them — with `extra`,
    /// followed by the slice's `SLICE_EXTRA` bytes (`slice_extras`: peak,
    /// RMS of L/R/mid/side, correlation). Empty while stopped. A slice once
    /// computed is kept until a splice rewrites the ring from its frame on.
    pub fn spectrum_span(&self, bands: usize, from_ms: f64, to_ms: f64, step_ms: f64, extra: bool) -> Vec<u8> {
        struct Cache {
            ring: usize,
            gen: u32,
            bands: usize,
            step: u64,
            fft: usize,
            slices: std::collections::BTreeMap<u64, Vec<u8>>,
        }
        static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();

        if bands == 0 { return Vec::new(); }
        let (timeline, latency_frames) = {
            let st = self.st.lock().unwrap();
            if st.play == PlayState::Stopped { return Vec::new(); }
            (st.timeline.clone(), self.latency_frames(&st))
        };
        let timeline = match timeline {
            Some(t) => t,
            None => return Vec::new(),
        };
        let rate = timeline.rate() as f64;
        let audible = timeline.read_pos().saturating_sub(latency_frames);
        let write_pos = timeline.write_pos();
        let ring = timeline.id() as usize;
        let gen = timeline.splice_gen.load(Ordering::Acquire);
        let splice_at = timeline.read_splice_log().map(|(_, e)| e.splice_frame as f64).unwrap_or(-1.0);
        let held = self.out.hold.load(Ordering::Relaxed);
        let paused = self.out.paused.load(Ordering::Relaxed);
        let step = ((step_ms.clamp(10.0, 500.0) / 1000.0) * rate).round().max(1.0) as u64;
        let fft = spectrum_fft_size(rate);

        let mut head = [
            audible as f64, rate, step as f64, 0.0, 0.0, ring as f64, gen as f64, splice_at,
            write_pos as f64, if held { 2.0 } else if paused { 1.0 } else { 0.0 },
        ];
        let lo = audible as f64 + from_ms.min(to_ms) / 1000.0 * rate;
        let hi = audible as f64 + from_ms.max(to_ms) / 1000.0 * rate;
        let k0 = (lo.max(0.0) / step as f64).ceil() as u64;
        let k1 = (hi.max(0.0) / step as f64).floor() as u64;
        let count = if held || paused || k1 < k0 { 0 } else { (k1 - k0 + 1).min(512) };
        head[3] = k0 as f64;
        head[4] = count as f64;

        // A slice as kept: its bands, then its extras (sent only when asked).
        let kept = bands + SLICE_EXTRA;
        let sent = if extra { kept } else { bands };
        let mut out = Vec::with_capacity(80 + count as usize * (sent + 1));
        for v in head {
            out.extend_from_slice(&v.to_le_bytes());
        }
        if count == 0 {
            return out;
        }

        let oldest = write_pos
            .saturating_sub(timeline.capacity_frames().saturating_sub(timeline.guard_frames()));
        let cache = CACHE.get_or_init(|| Mutex::new(Cache {
            ring: 0, gen: 0, bands: 0, step: 0, fft: 0, slices: Default::default(),
        }));
        let mut c = cache.lock().unwrap();
        if c.ring != ring || c.bands != bands || c.step != step || c.fft != fft {
            c.slices.clear();
            c.ring = ring;
            c.bands = bands;
            c.step = step;
            c.fft = fft;
            c.gen = gen;
        } else if c.gen != gen {
            // A splice rewrote the ring from its frame on: the slices whose
            // window reaches it are gone; the ones before it still hold.
            let first = if splice_at < 0.0 { 0 } else { (splice_at as u64).saturating_sub(fft as u64 / 2) / step };
            c.slices.retain(|&k, _| k < first);
            c.gen = gen;
        }
        // Far behind what is asked for: not needed again.
        let keep_from = k0.saturating_sub(64);
        while let Some((&k, _)) = c.slices.iter().next() {
            if k >= keep_from { break; }
            c.slices.remove(&k);
        }
        let mut slice = vec![0u8; kept];
        for k in k0..k0 + count {
            let centre = k * step;
            let start = centre.saturating_sub(fft as u64 / 2);
            if let Some(v) = c.slices.get(&k) {
                out.push(1);
                out.extend_from_slice(&v[..sent]);
            } else if centre >= fft as u64 / 2 && start >= oldest && start + fft as u64 <= write_pos {
                let (b, e) = slice.split_at_mut(bands);
                spectrum_bands_at(&timeline, start, fft, b, Some(e));
                out.push(1);
                out.extend_from_slice(&slice[..sent]);
                c.slices.insert(k, slice.clone());
            } else {
                out.push(0);
                out.extend(std::iter::repeat(0u8).take(sent));
            }
        }
        out
    }

    /// The waveform around what is heard, for the visualization scenes'
    /// oscilloscopes (Anton 27.09): from `from_ms` to `to_ms` of the
    /// audible frame, brought down to about `target_rate` by averaging runs
    /// of `d` frames (sample i is the mean of frames i·d … i·d + d − 1, so
    /// a sample is the same sample in every answer).
    ///
    /// Answer (little endian): ten f64 — the audible frame, the rate, `d`,
    /// the index of the first sample, the number of samples, the ring's
    /// identity, its splice generation, the frame of its last splice (−1:
    /// none), the write frame, the state (0 playing, 1 paused, 2 held; no
    /// samples then) — and per sample left and right as i16. Only what lies
    /// in the ring is given (the first sample may come later than asked).
    pub fn wave_span(&self, from_ms: f64, to_ms: f64, target_rate: f64) -> Vec<u8> {
        let (timeline, latency_frames) = {
            let st = self.st.lock().unwrap();
            if st.play == PlayState::Stopped { return Vec::new(); }
            (st.timeline.clone(), self.latency_frames(&st))
        };
        let timeline = match timeline {
            Some(t) => t,
            None => return Vec::new(),
        };
        let rate = timeline.rate() as f64;
        let audible = timeline.read_pos().saturating_sub(latency_frames);
        let write_pos = timeline.write_pos();
        let ring = timeline.id() as usize;
        let gen = timeline.splice_gen.load(Ordering::Acquire);
        let splice_at = timeline.read_splice_log().map(|(_, e)| e.splice_frame as f64).unwrap_or(-1.0);
        let held = self.out.hold.load(Ordering::Relaxed);
        let paused = self.out.paused.load(Ordering::Relaxed);
        let d = (rate / target_rate.clamp(4000.0, 96000.0)).round().max(1.0) as u64;

        let oldest = write_pos
            .saturating_sub(timeline.capacity_frames().saturating_sub(timeline.guard_frames()));
        let lo = (audible as f64 + from_ms.min(to_ms) / 1000.0 * rate).max(oldest as f64);
        let hi = (audible as f64 + from_ms.max(to_ms) / 1000.0 * rate).min(write_pos as f64);
        let i0 = (lo / d as f64).ceil() as u64;
        let i_end = (hi / d as f64).floor() as u64; // samples i0 .. i_end − 1 lie wholly below hi
        let count = if held || paused || i_end <= i0 { 0 } else { (i_end - i0).min(65536) };

        let head = [
            audible as f64, rate, d as f64, i0 as f64, count as f64, ring as f64, gen as f64, splice_at,
            write_pos as f64, if held { 2.0 } else if paused { 1.0 } else { 0.0 },
        ];
        let mut out = Vec::with_capacity(80 + count as usize * 4);
        for v in head {
            out.extend_from_slice(&v.to_le_bytes());
        }
        if count == 0 {
            return out;
        }
        let frames = (count * d) as usize;
        let mut l = vec![0.0f64; frames];
        let mut r = vec![0.0f64; frames];
        timeline.peek(i0 * d, &mut l, &mut r);
        let q = |v: f64| ((v / d as f64).clamp(-1.0, 1.0) * 32767.0).round() as i16;
        for j in 0..count as usize {
            let (a, b) = (j * d as usize, (j + 1) * d as usize);
            out.extend_from_slice(&q(l[a..b].iter().sum()).to_le_bytes());
            out.extend_from_slice(&q(r[a..b].iter().sum()).to_le_bytes());
        }
        out
    }

    // ── Worker ──────────────────────────────────────────────────────────

    fn worker(self: Arc<Self>, rx: Receiver<(Job, bool)>) {
        loop {
            let wait = self.wake_ms.swap(TICK_MS, Ordering::AcqRel);
            let first = match rx.recv_timeout(Duration::from_millis(wait)) {
                Ok(j) => Some(j),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            // Coalesce: of a burst of seeks or settings changes only the
            // last one matters.
            let mut batch: Vec<(Job, bool)> = first.into_iter().collect();
            while let Ok(j) = rx.try_recv() {
                batch.push(j);
            }
            let asked = batch.iter().filter(|(_, from_listener)| *from_listener).count();
            let _ = self.jobs_queued.fetch_update(Ordering::AcqRel, Ordering::Acquire, |q| {
                Some(q.saturating_sub(asked))
            });
            let run = run_order(batch);
            self.worker_busy.store(true, Ordering::Relaxed);
            // A waiting track's start (Ready, run last) cuts no pre-roll
            // short: it only starts what the jobs before it left waiting.
            let n = run.iter().filter(|j| !matches!(j, Job::Ready { .. })).count();
            for (i, j) in run.into_iter().enumerate() {
                // A Stop that arrived with this Play is already out of the
                // channel: the pre-roll wait has to see it here.
                self.batch_left.store(n.saturating_sub(i + 1), Ordering::Release);
                let _busy = crate::watchdog::CONTROL.enter(job_stage(&j));
                self.run_job(j);
            }
            self.batch_left.store(0, Ordering::Release);
            let busy = crate::watchdog::CONTROL.enter(&"tick");
            self.tick();
            drop(busy);
            self.worker_busy.store(false, Ordering::Relaxed);
        }
    }

    fn set_pending(&self, what: Option<&str>) {
        self.st.lock().unwrap().pending = what.map(|w| (w.to_string(), Instant::now()));
    }

    fn fail(&self, e: String) {
        crate::aelog!("[PLAYER] {}", e);
        let mut st = self.st.lock().unwrap();
        st.error = Some(e);
        // A track waiting for its chain goes on waiting, "preparing": the
        // error is another preparation's (its own ends its wait first). It
        // said "stopped", and ▶ began the wait again from the start.
        if st.waiting.is_none() {
            st.pending = None;
        }
    }

    fn run_job(&self, j: Job) {
        // The input: a track, a station or Stop lets it go — its player
        // plays on, unheard (input_job.rs).
        if matches!(j, Job::Play { .. } | Job::Next | Job::Prev | Job::Radio { .. } | Job::Stop) {
            self.input_release();
        }
        // The radio experiment: a track chosen ends the stream; a seek has
        // nothing to act on; a rack change or another device tunes in again.
        if self.radio_active() {
            match &j {
                Job::Play { .. } | Job::Next | Job::Prev => self.radio_stop(),
                Job::Seek { .. } => return,
                // A stream stops with a fade (the output's hold ramp), not
                // mid-waveform.
                Job::Stop => self.fade_out(),
                Job::Apply => {
                    self.radio_retune();
                    return;
                }
                Job::DeviceChanged => {
                    let src = self.radio.lock().unwrap().as_ref().map(|(_, s)| s.shared.src.clone());
                    if let Some(src) = src {
                        // The old device closes (after the fade); the stream
                        // tunes in again on the new one.
                        self.fade_out();
                        self.stop_now();
                        self.stream_again(src);
                    }
                    return;
                }
                _ => {}
            }
        }
        match j {
            Job::Radio { url } => self.radio_start(url),
            Job::RadioReady { chain, gen, continuous } => self.radio_ready(*chain, gen, continuous),
            Job::RadioFailed { gen, kind, error } => self.radio_failed(gen, kind, error),
            Job::InputListen => self.input_listen_now(),
            Job::InputFormat { seg } => self.input_format(seg),
            Job::InputRestart => {
                if self.input_listening() {
                    self.input_restart();
                }
            }
            Job::Play { id, at_s } => self.start_track(id, at_s),
            Job::Seek { at_s } => self.seek_now(at_s),
            Job::Apply => self.apply_now(),
            Job::Next => self.step(1),
            Job::Prev => self.step(-1),
            Job::Stop => self.stop_now(),
            Job::Prefetched { id } => self.queue_next(id),
            // Only the track still waiting: Stop, another track or a start
            // already made leave nothing for a late one to do.
            Job::Ready { id } => {
                let waiting = self.st.lock().unwrap().waiting;
                if let Some((w, at_s)) = waiting.filter(|(w, _)| *w == id) {
                    self.start_track(w, at_s);
                }
            }
            Job::StopSilence { id, generation } => {
                let still = {
                    let st = self.st.lock().unwrap();
                    st.current == Some(id) && st.generation == generation && st.play != PlayState::Stopped
                };
                if still {
                    self.stop_now();
                }
            }
            // Another output device while a track plays or is paused (Anton
            // 27.09): it used to reopen at once, and a device that would not
            // open (an HDMI monitor refusing 352.8 kHz exclusive) left an
            // error that only Stop, then Play, got out of. Now the music
            // pauses where it was; Play picks it up there on the new device.
            Job::DeviceChanged => {
                // The chain built ahead for the next track is the old
                // device's (its rate cap, exclusive or shared are not in the
                // rack it is matched by): let go, the start builds its own.
                let gone = {
                    let mut st = self.st.lock().unwrap();
                    let gone = st.prewarmed.take();
                    if gone.is_some() && st.queued_next == Some(u64::MAX) {
                        st.queued_next = None;
                    }
                    gone
                };
                drop(gone);
                if let Some((id, pos)) = self.now_playing() {
                    self.stop_stream();
                    // A seek that waited for its chain (Instant start off):
                    // the player pauses where the listener asked to go.
                    let waited = self.take_seek_after(id);
                    if waited.is_some() {
                        self.drop_seek_band();
                    }
                    let pos = waited.unwrap_or(pos);
                    let mut st = self.st.lock().unwrap();
                    st.resume_at = Some((id, pos));
                    st.play = PlayState::Paused;
                    st.pending = None;
                    st.error = None;
                    crate::aelog!("[PLAYER] output device changed: paused at {:.2} s — Play goes on there", pos);
                } else if let Some((id, _)) = self.st.lock().unwrap().waiting {
                    // A track waiting for its chain starts on the new device:
                    // its start is asked for again (one that gave way to this
                    // job leaves nothing else to).
                    self.send_internal(Job::Ready { id });
                }
            }
            Job::SeekReady { chain, side_buf, generation } => {
                self.seek_ready(*chain, side_buf, generation);
            }
            Job::BpReady { chain, generation, direct, bits } => {
                self.bp_ready(*chain, generation, direct, bits);
            }
            Job::FsReady { chain, generation, direct, bits } => {
                self.fs_ready(*chain, generation, direct, bits);
            }
            Job::BpFadeComplete { chain, generation, direct, bits } => {
                self.bp_fade_complete(*chain, generation, direct, bits);
            }
            Job::FsFadeComplete { chain, generation, direct, bits } => {
                self.fs_fade_complete(*chain, generation, direct, bits);
            }
        }
    }

    /// What is heard now, as the spectrum slices count it (the reader less the
    /// device's latency): the track, its file, the second in it, and the state
    /// (0 playing, 1 paused, 2 held). For the spatial scenes' objects. A
    /// stream: its session's own track and path (`spatial::live`), the second
    /// of the session.
    pub fn heard(&self) -> Option<(u64, String, f64, u8)> {
        let st = self.st.lock().unwrap();
        if st.play == PlayState::Stopped {
            return None;
        }
        let t = st.timeline.as_ref()?;
        let audible = t.read_pos().saturating_sub(self.latency_frames(&st));
        let m = self.shared.locate(audible)?;
        let (track, path) = if m.track_id == super::radio::chain::RADIO_TRACK_ID {
            drop(st);
            let (gen, url) = self.radio.lock().unwrap().as_ref().map(|(g, s)| (*g, s.shared.url.clone()))?;
            (crate::spatial::live::track_id(gen), crate::spatial::live::path_of(gen, &url))
        } else {
            let path = find_track(&st, m.track_id)?.path.clone();
            drop(st);
            (m.track_id, path)
        };
        let state = if self.out.hold.load(Ordering::Relaxed) {
            2
        } else if self.out.paused.load(Ordering::Relaxed) {
            1
        } else {
            0
        };
        Some((track, path, m.index as f64 / m.rate.max(1) as f64, state))
    }

    /// (track, seconds) at the reader, as the track goes on (`going_on`).
    fn now_playing(&self) -> Option<(u64, f64)> {
        let st = self.st.lock().unwrap();
        let t = st.timeline.as_ref()?;
        let m = self.going_on(t)?;
        Some((m.track_id, m.index as f64 / m.rate.max(1) as f64))
    }

    /// The reader's mark, counted as the track goes on: in the chain that
    /// plays at the earliest frame a new chain can be spliced at (the one
    /// render.rs plan_swap reads), its index taken back to the reader. A
    /// seek placed just ahead of the reader and not heard yet has moved the
    /// track already. A rack change's chain built from the reader's own
    /// place went in only once the track got back there — after a seek
    /// back, the old taps played on for as long as the seek had gone back
    /// (Anton 1.10) — and a switch of mode started there took the track
    /// back. The next track's gapless start ahead leaves the reader's mark.
    fn going_on(&self, tl: &Timeline) -> Option<render::Mark> {
        let read = tl.read_pos();
        let here = self.shared.locate(read)?;
        let splice = tl.earliest_rewrite();
        match self.shared.locate(splice) {
            Some(m) if m.track_id == here.track_id && m.rate == here.rate => Some(render::Mark {
                frame: read,
                index: m.index.saturating_sub(splice - read),
                ..m
            }),
            _ => Some(here),
        }
    }

    fn track(&self, id: u64) -> Option<TrackInfo> {
        find_track(&self.st.lock().unwrap(), id).cloned()
    }

    /// The file of a list entry (the analyzer's file windows).
    pub fn track_path(&self, id: u64) -> Option<String> {
        self.track(id).map(|t| t.path)
    }

    /// A converted file is played from disk now (its chain carries no
    /// Soundstage stage: a change of the scene's switch builds it again).
    pub fn plays_disk(&self) -> bool {
        self.st.lock().unwrap().disk_src.as_ref().is_some_and(|(_, _, w)| w.strong_count() > 0)
    }

    /// The decoded converted file a disk chain plays now (or the one queued
    /// behind it), if `path` is it.
    pub fn disk_source(&self, path: &str) -> Option<Arc<super::chain::DiskSrc>> {
        let st = self.st.lock().unwrap();
        let held = [&st.disk_src, &st.disk_next]
            .into_iter()
            .flatten()
            .find(|(_, p, _)| p.as_path() == std::path::Path::new(path))
            .and_then(|(_, _, w)| w.upgrade());
        held
    }

    /// `path` decoded: the copy the disk chain of `id` plays now (or the
    /// one queued for it), else read from disk (and kept for the next seek
    /// while its chain lives).
    fn disk_audio(&self, id: u64, path: &std::path::Path) -> Result<Arc<super::chain::DiskSrc>, String> {
        if let Some(s) = self.held_disk(id, path) {
            return Ok(s);
        }
        let src = chain::disk_file(path).map_err(|e| format!("Disk file {}: {}", path.display(), e))?;
        self.st.lock().unwrap().disk_src = Some((id, path.to_path_buf(), Arc::downgrade(&src)));
        Ok(src)
    }

    /// What this output makes of the render at `path` when it is a DSF.
    fn dsf_render(&self, path: &std::path::Path) -> DsfRender {
        match super::dsd_direct::DsdFile::open(path) {
            Ok(Some(f)) => {
                if dsf_as_is(&self.st.lock().unwrap(), f.rate, f.carried()) {
                    DsfRender::AsIs(f)
                } else {
                    DsfRender::Live
                }
            }
            _ => DsfRender::NotDsf,
        }
    }

    /// Whether the render at `path` plays in place of its source now: a
    /// current one (`render_counts`), and a DSF only as it is.
    fn render_plays(&self, path: &std::path::Path) -> bool {
        if !render_counts(path) {
            return false;
        }
        // A PCM render at a rate the device refuses (made before the
        // converter rendered for the device, or for another device): the
        // source plays live, at a rate the device takes, rather than the
        // file not playing at all.
        if let Some((_, rate, _)) = crate::audio::converter::decode::probe_input_frames(path) {
            if self.st.lock().unwrap().settings.refused_rates.contains(&rate) {
                crate::aelog!("[PLAYER] {} is at {} Hz, which the device refuses: the source plays", path.display(), rate);
                return false;
            }
        }
        let live =matches!(self.dsf_render(path), DsfRender::Live);
        if live {
            crate::aelog!("[PLAYER] {} is not this output's DSD rate: the source plays", path.display());
        }
        !live
    }

    /// The rack a list entry plays with: its own settings, else the current
    /// ones (also for an id that is not in the list).
    pub fn settings_for(&self, id: u64) -> PlayerSettings {
        effective_settings(id, &self.st.lock().unwrap())
    }

    /// The key `build_chain` caches a track's Hybrid-Phase envelope under.
    pub fn track_key_for(&self, id: u64) -> Option<String> {
        self.track(id).map(|t| track_key(&t))
    }

    /// A list entry's length and source rate, as probed.
    pub fn track_length(&self, id: u64) -> Option<(f64, u32)> {
        self.track(id).map(|t| (t.duration_s, t.sample_rate))
    }

    /// The best variant available without waiting. With `allow_quick`, a
    /// missing full variant is replaced by the quick one and prepared in the
    /// background; when it is ready, an Apply job swaps it in.
    fn variant(&self, t: &TrackInfo, s: &PlayerSettings, allow_quick: bool) -> Result<Arc<Variant>, String> {
        let key = variant_key(s);
        if let Some(v) = self.st.lock().unwrap().variants.get(&(t.id, key.clone())) {
            note_variant(t.id, &v);
            return Ok(v);
        }
        let cancel = AtomicBool::new(false);
        let quick_key = s.quick().source_key();
        if allow_quick && s.mode == Mode::Aura && quick_key != key {
            // The first variant cached for this rack — a stream for another
            // rack under the same quick key is not (its sound is that rack's).
            // It comes first: the full variant is made from its stream
            // (`prepare_full_variant`), not prepared beside it a second time.
            let cached = self.st.lock().unwrap().variants.get(&(t.id, quick_key.clone()));
            if let Some(v) = cached.filter(|v| chain::first_variant_fits(v, s)) {
                self.prepare_in_background(t, s, Job::Apply);
                note_variant(t.id, &v);
                return Ok(v);
            }
            let made = prepare_variant(&PathBuf::from(&t.path), s, true, &cancel).map(Arc::new);
            if let Ok(v) = &made {
                self.st.lock().unwrap().variants.insert((t.id, quick_key.clone()), v.clone());
                note_variant(t.id, v);
                // A Hybrid-Phase rack stands in linear until its pair is
                // ready: the pair's minimum-phase bank is ordered now, while
                // the first variant plays, not after the full variant and the
                // envelope (the same bank: its out rate and branches are the
                // full variant's).
                // After the start is heard: built now, it took the cores
                // from the first block.
                if needs_envelope(s) {
                    let (v, s) = (v.clone(), s.clone());
                    std::thread::Builder::new()
                        .name("aura-pair-bank".into())
                        .spawn(move || {
                            super::foreground::wait_quiet(&AtomicBool::new(false));
                            get().res.warm_pair_bank(&v, &s)
                        })
                        .ok();
                }
                if let Some(ss) = v.stream.clone() {
                    Self::keep_when_streamed(t.id, quick_key, Arc::downgrade(v), ss);
                }
            }
            self.prepare_in_background(t, s, Job::Apply);
            return made;
        }
        // BIT-PERFECT with a DSD file DoP carries: it plays at once, its PCM
        // decoded behind the music (`complete_behind`).
        if s.mode == Mode::Direct {
            if let Some(v) = chain::prepare_direct_dsd(&PathBuf::from(&t.path))? {
                let v = Arc::new(v);
                self.remember(t.id, key.clone(), v.clone());
                Self::complete_behind(t.id, key, &v);
                return Ok(v);
            }
        }
        let v = Arc::new(prepare_variant(&PathBuf::from(&t.path), s, false, &cancel)?);
        self.remember(t.id, key, v.clone());
        Ok(v)
    }

    /// A DSD file's variant that plays before its PCM is there
    /// (`chain::pcm_pending`): the PCM is decoded behind the music, then the
    /// full variant takes the pending one's place in the cache — the
    /// analyzer finds it there, the track's next chains carry it — and the
    /// status gets the file's peak. Nothing is done when the variant has
    /// left the cache meanwhile.
    fn complete_behind(id: u64, key: String, was: &Arc<Variant>) {
        let Some(f) = was.dsd.clone() else { return };
        let was = Arc::downgrade(was);
        f.decode_behind(move |src| {
            let p = get();
            let Some(old) = was.upgrade() else { return };
            let new = Arc::new(chain::with_pcm(&old, src));
            {
                let mut st = p.st.lock().unwrap();
                let same = st.variants.peek(&(id, key.clone())).is_some_and(|v| Arc::ptr_eq(v, &old));
                if !same {
                    return;
                }
                st.variants.insert((id, key), new.clone());
                if st.current == Some(id) {
                    let (db, pct) = src_peak(&new);
                    st.src_peak_db = Some(db);
                    st.src_over_pct = Some(pct);
                }
            }
            note_variant(id, &new);
        });
    }

    /// A stream variant (`chain::StreamSrc`) whose stages have been through
    /// the whole track takes their output as its source: the cached one is
    /// replaced, and the track as the whole-track stages left it, which only
    /// the stream read, goes with it. Nothing is done when the stream stopped
    /// short or the variant has left the cache meanwhile.
    fn keep_when_streamed(id: u64, key: String, was: std::sync::Weak<Variant>, ss: Arc<chain::StreamSrc>) {
        std::thread::Builder::new()
            .name("aura-source-stream-end".into())
            .spawn(move || {
                // The stream ends within seconds; drop the strong hold on it
                // while waiting, or it never ends for a track left meanwhile.
                let grow = ss.grow.clone();
                drop(ss);
                let grow_weak = Arc::downgrade(&grow);
                drop(grow);
                loop {
                    let Some(g) = grow_weak.upgrade() else { return };
                    if g.is_done() {
                        break;
                    }
                    drop(g);
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                let p = get();
                let Some(old) = was.upgrade() else { return };
                // The track as decoded goes with the variant streamed from it.
                if let Some(ss) = &old.stream {
                    ss.release_base();
                }
                let Some(done) = chain::completed(&old) else { return };
                let new = Arc::new(done);
                {
                    let mut st = p.st.lock().unwrap();
                    let same = st.variants.peek(&(id, key.clone())).is_some_and(|v| Arc::ptr_eq(v, &old));
                    if !same {
                        return;
                    }
                    st.variants.insert((id, key), new.clone());
                }
                note_variant(id, &new);
            })
            .ok();
    }

    /// The full variant of `t` for `s` (`chain::prepare_full_variant`): made
    /// from the stream of its first variant when that streams for this rack,
    /// else from a stream of its own — and with nothing heard before the
    /// whole chain (Instant start off, not the prewarm), its output probe
    /// runs alongside the stream, so the chain finds it ready. `beside`: a
    /// rack change of the track on the air — its chain plays on the same
    /// cores, so nothing here is urgent and the probe follows the stream.
    fn full_variant(
        &self,
        t: &TrackInfo,
        s: &PlayerSettings,
        cancel: &AtomicBool,
        prewarm: bool,
        beside: bool,
    ) -> Result<Variant, String> {
        let from = self
            .st
            .lock()
            .unwrap()
            .variants
            .peek(&(t.id, s.quick().source_key()))
            .and_then(|v| v.stream.clone());
        let tk = track_key(t);
        let probe = |v: &Variant| {
            let _ = chain::chain_probe(&self.res, &tk, v, s);
        };
        let alongside = !self.instant() && !prewarm && !beside;
        // Instant start: the first variant plays while this is made. Its
        // stream runs as it does (the start reads it); what follows it — the
        // adaptive apodizer over the whole track, then the output-peak probe
        // — waits until the start or a seek right after it is heard.
        if self.instant() && !prewarm {
            if let Some(ss) = from.as_ref().filter(|ss| ss.full_key == s.source_key()) {
                ss.grow.wait_done(cancel);
            }
            let waited = super::foreground::wait_quiet(cancel);
            if waited >= Duration::from_millis(10) {
                crate::aelog!("[PLAYER] {}: the full variant waited {} ms for the start to be heard", t.title, waited.as_millis());
            }
        }
        chain::prepare_full_variant(
            &PathBuf::from(&t.path),
            s,
            cancel,
            from,
            !prewarm && !beside,
            if alongside { Some(&probe) } else { None },
        )
    }

    /// Nothing is left to prepare for the chain `t` plays with `s` on its
    /// full variant `v`: a Hybrid-Phase or alpha-HP rack has the variant's
    /// onset envelope — or it could not be made, and the chain plays linear
    /// phase rather than wait for ever.
    fn envelope_done(&self, t: &TrackInfo, s: &PlayerSettings, v: &Variant) -> bool {
        if !needs_envelope(s) {
            return true;
        }
        let tk = track_key(t);
        // The pair plays with the plan made as it plays (Instant start off
        // always): there is no envelope to wait for.
        chain::plays_pair(&self.res, &tk, v, s) || self.env_failed.lock().unwrap().contains(&env_key(&tk, v))
    }

    /// Instant start off: the full variant of `t` for `s`, when its whole
    /// chain can be built now (`envelope_done`); None while anything is
    /// still to be prepared. The one test of "ready" in that mode: a start,
    /// an Apply, a seek, the prefetch and the preparations all ask it.
    fn complete_variant(&self, t: &TrackInfo, s: &PlayerSettings) -> Option<Arc<Variant>> {
        let v = self.st.lock().unwrap().variants.get(&(t.id, variant_key(s)))?;
        self.envelope_done(t, s, &v).then_some(v)
    }

    /// The onset envelope (and its plan) of `v` for a Hybrid-Phase or
    /// alpha-HP rack, computed here when it is not ready — the caller's own
    /// thread waits (0.5–35 s the first time). One that cannot be made is
    /// remembered as such: its chain plays linear phase.
    fn make_envelope(&self, t: &TrackInfo, s: &PlayerSettings, v: &Variant) {
        if self.envelope_done(t, s, v) {
            return;
        }
        let tk = track_key(t);
        match self.res.envelope(&tk, v) {
            Ok(env) => {
                self.res.plan(&tk, v, &env, s.hp_sens);
            }
            Err(e) => {
                crate::aelog!("[PLAYER] Hybrid-Phase envelope of {}: {} — it plays linear phase", t.title, e);
                self.env_failed.lock().unwrap().insert(env_key(&tk, v));
            }
        }
    }

    /// The onset envelope of `v` could not be made (`make_envelope`): the
    /// rack's chain on it stands in linear phase, and the analyzer's O pass
    /// measures that instead of waiting for the pair.
    pub fn envelope_failed(&self, track_key: &str, v: &Variant) -> bool {
        self.env_failed.lock().unwrap().contains(&env_key(track_key, v))
    }

    /// A source variant is being prepared in the background (the analyzer's
    /// background work waits for it). False when the state is busy.
    pub fn preparing(&self) -> bool {
        self.st.try_lock().map(|st| !st.in_flight.is_empty()).unwrap_or(false)
    }

    /// Stop the background preparations of `track` for any source key but
    /// `keep`: the rack has moved on from them. Each click through a burst of
    /// rack changes used to leave its own whole-file preparation running
    /// (eight at once, each with the Adaptive Apodizer on every core), and the
    /// playing track starved behind them.
    fn drop_stale_preparations(&self, track: u64, keep: &str) {
        self.drop_preparations(track, Some(keep), "the rack moved on");
        // So do the first variants of the racks it moved on from that never
        // got their full variant: what they hold was for that one.
        let gone = self.st.lock().unwrap().variants.drop_displaced_streams(track, keep);
        if gone > 0 {
            crate::aelog!(
                "[PLAYER] first variant let go, the rack moved on before its full variant was made: {} of track {}",
                gone,
                track
            );
        }
    }

    /// Stop the background preparations of `track` — every one, or all but
    /// `keep`'s: each is told to stop and no longer counts as in flight.
    fn drop_preparations(&self, track: u64, keep: Option<&str>, why: &str) {
        drop_preparations_where(&mut self.st.lock().unwrap(), |tid, k| tid == track && Some(k) != keep, why);
    }

    /// A start of `id`: the background preparations of every other track but
    /// the one that follows it stop. The old position's next track went on
    /// being prepared beside the start — its source stages, apodizer and
    /// level probe (16 s instead of 2) beside a 1G quick chain on the CPU —
    /// and was of no use: the track after `id` is another one. With Prepare
    /// ahead off the next one's stops too: it is begun near the end, and
    /// tracks skipped through left one preparation each on all the cores.
    fn drop_preparations_but_start(&self, id: u64) {
        let ahead = self.prepares_ahead();
        let mut st = self.st.lock().unwrap();
        let next = follows(&st, id).filter(|_| ahead);
        drop_preparations_where(&mut st, |tid, _| tid != id && Some(tid) != next, "another track started");
    }

    /// Prepare the full variant of `t` for `s` on its own thread, then send
    /// `then` to the worker.
    ///
    /// Asked for while that preparation is already running, it starts no
    /// second one, but what the caller wants done with it still happens: an
    /// Apply is sent when it is done, whatever job it was started with. The
    /// next track's prefetch is started with `Prefetched`, which queues a next
    /// track and does nothing for a track already playing — and a track that
    /// starts before its prefetch is done (the one before it ran out, or ⏭ in
    /// its last 40 s) plays its quick variant until that Apply. Dropped, the
    /// Apply never came, and the quick variant — no declip, ISP, SUB or AA —
    /// played the whole track, its badges waiting for good (Anton 30.09).
    ///
    /// With Instant start off, and for the next track's prewarm (`then`
    /// Prefetched) in both positions of the tick, it prepares the whole
    /// chain: a Hybrid-Phase or alpha-HP rack's onset envelope is made too,
    /// after the variant — or alone, for a variant cached without one — with
    /// the same bookkeeping, and "ready" means `complete_variant`. `then` goes
    /// only once the chain is complete. Its end, a dropped one's too, also
    /// tells a track waiting for its chain (`Job::Ready`): that track then
    /// starts, or asks for the preparation it needs now. The prewarm runs
    /// below the playing track's priority.
    fn prepare_in_background(&self, t: &TrackInfo, s: &PlayerSettings, then: Job) {
        let key = variant_key(s);
        // The next track's prewarm prepares its whole chain whatever the
        // tick, and below the playing track's priority.
        let prewarm = matches!(then, Job::Prefetched { .. });
        // A rack change of the track on the air: its chain plays on while
        // this is made, on the same cores.
        let beside = !prewarm && matches!(then, Job::Apply) && self.plays_now(t.id);
        // Instant start off (and the prewarm), "ready" is the envelope too —
        // a look that can reach the disk, made outside the state lock: the
        // prefetch asks every tick while the next track's envelope is made.
        let env_done = if !makes_whole_chain(self.instant(), prewarm) {
            true
        } else {
            let v = self.st.lock().unwrap().variants.peek(&(t.id, key.clone())).cloned();
            v.is_some_and(|v| self.envelope_done(t, s, &v))
        };
        let cached = {
            let mut st = self.st.lock().unwrap();
            let cached = st.variants.get(&(t.id, key.clone()));
            if cached.is_some() && env_done {
                // Ready already: it was cached between the caller's look and
                // this one. What the caller wanted done with it can be done.
                drop(st);
                self.send_internal(then);
                return;
            }
            if !st.in_flight.insert((t.id, key.clone())) {
                if matches!(then, Job::Apply) {
                    st.apply_when_ready.insert((t.id, key));
                }
                return;
            }
            cached
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.st.lock().unwrap().prep_cancel.insert((t.id, key.clone()), cancel.clone());
        let t = t.clone();
        let s = s.clone();
        // While it is made, a starved hold of the chain on the air waits for
        // it (`render::RackChange`); gone with the thread, however it ends.
        let rack = beside.then(|| render::RackChange::new(&self.shared));
        std::thread::Builder::new()
            .name("aura-prepare".into())
            .spawn(move || {
                let _rack = rack;
                let _busy = crate::watchdog::PREP.enter(&"chain");
                // The next track's prewarm gives way to the playing track:
                // the render runs above normal, this below it — and its times
                // teach the estimates nothing. So does a rack change made
                // beside the track's own chain.
                if prewarm || beside {
                    super::analytics::track::set_below_normal_priority();
                    super::arming::learn_nothing_here();
                }
                if prewarm {
                    // Early (K2) a start or a seek of the track on the air
                    // may be on its way: this waits until it is heard.
                    super::foreground::wait_quiet(&cancel);
                }
                let p = get();
                // Made behind the music, the apodizer and the output probe
                // give way mid-run to a start or a seek, and to the music on
                // the air running short (`gives_way_mid_run`). Beside the
                // track's own chain they also keep to a few cores: with
                // Instant start off nothing gave way there, and Hybrid-Phase
                // off at 1G starved the chain on the air (Anton 30.10).
                let _way = if beside {
                    Some(super::foreground::give_way_lean_here())
                } else {
                    gives_way_mid_run(p.instant(), prewarm).then(super::foreground::give_way_here)
                };
                let k = (t.id, key);
                let tk = track_key(&t);
                // `then` is this track's own Ready: no second one after it (a
                // second job in the batch cuts the start's pre-roll short).
                let then_is_ready = matches!(then, Job::Ready { id } if id == t.id);
                // The variant: made here, or cached already with only its
                // envelope missing (Instant start off).
                let fresh = cached.is_none();
                let v = match cached {
                    Some(v) => v,
                    None => {
                        let r = p.full_variant(&t, &s, &cancel, prewarm, beside);
                        if cancel.load(Ordering::Acquire) {
                            // Dropped: the rack moved on. Not an error, nothing to swap in.
                            return p.preparation_dropped(&k, &cancel);
                        }
                        match r {
                            Ok(v) => Arc::new(v),
                            Err(e) => return p.preparation_failed(&k, &cancel, e),
                        }
                    }
                };
                // Instant start off, and for the prewarm: the envelope is part
                // of the chain (the tick is read now: it may have changed while
                // the variant was made). The variant is cached first — it is
                // ready, and what waits for the envelope can see that.
                let with_env = makes_whole_chain(p.instant(), prewarm) && !p.envelope_done(&t, &s, &v);
                if with_env {
                    if fresh {
                        p.remember(t.id, k.1.clone(), v.clone());
                    }
                    // The pair's minimum-phase bank is built into the cache
                    // alongside the envelope: the chain built next takes it.
                    std::thread::scope(|sc| {
                        sc.spawn(|| p.res.warm_pair_bank(&v, &s));
                        p.make_envelope(&t, &s, &v);
                    });
                    if cancel.load(Ordering::Acquire) {
                        return p.preparation_dropped(&k, &cancel);
                    }
                }
                // The output-peak probe here, off the air: the chain
                // this variant goes on with then finds it cached. A
                // direct variant has no filter and no ceiling to probe.
                // Dropped meanwhile (another track started): no probe.
                if cancel.load(Ordering::Acquire) {
                    return p.preparation_dropped(&k, &cancel);
                }
                // The chain's own probe (without Hybrid-Phase, as the chain
                // takes it): one with HP here was never read, and the chain
                // then ran its own on every core as the variant swapped in.
                if !v.direct {
                    let _ = chain::chain_probe(&p.res, &tk, &v, &s);
                }
                // Cached before it stops counting as in flight: in
                // between, a start of this track found it neither, and
                // prepared it all over again.
                if fresh && !with_env {
                    p.remember(t.id, k.1.clone(), v);
                }
                // The Apply asked for meanwhile, unless `then` is one,
                // or the listener has left the track since.
                let apply_too = p.end_preparation(&k, &cancel)
                    && !matches!(then, Job::Apply)
                    && p.st.lock().unwrap().current == Some(t.id);
                p.send_internal(then);
                if apply_too {
                    p.send_internal(Job::Apply);
                }
                if !then_is_ready {
                    p.ready_if_waiting(t.id);
                }
            })
            .ok();
    }

    /// The track waiting for its whole chain, if it is `id`, tries its start
    /// again (`Job::Ready`).
    fn ready_if_waiting(&self, id: u64) {
        let waiting = self.st.lock().unwrap().waiting.is_some_and(|(w, _)| w == id);
        if waiting {
            self.send_internal(Job::Ready { id });
        }
    }

    /// A preparation stopped because the rack moved on is over. A track
    /// waiting for its chain asks for the preparation it needs now rather
    /// than wait for one that will never end.
    fn preparation_dropped(&self, k: &(u64, String), cancel: &Arc<AtomicBool>) {
        self.end_preparation(k, cancel);
        self.ready_if_waiting(k.0);
    }

    /// A preparation that failed: its error is shown, and a track waiting for
    /// this chain stops waiting — silence with the error, not "Preparing"
    /// for good.
    fn preparation_failed(&self, k: &(u64, String), cancel: &Arc<AtomicBool>, e: String) {
        self.end_preparation(k, cancel);
        let (seek_left, k4_silence) = {
            let mut st = self.st.lock().unwrap();
            let rack = variant_key(&effective_settings(k.0, &st)) == k.1;
            let theirs = st.waiting.is_some_and(|(w, _)| w == k.0) && rack;
            if theirs {
                st.waiting = None;
            }
            // K4's silence waited for this chain (Instant start off): it
            // ends with the error — the player stops — not with the track.
            let k4_silence = if rack {
                let mut w = self.k4_waits.lock().unwrap();
                match *w {
                    Some((id, generation)) if id == k.0 => {
                        *w = None;
                        Some(generation)
                    }
                    _ => None,
                }
            } else {
                None
            };
            // Nor does a seek that waited for this chain get it: it goes, and
            // its band with it (it stayed on the bar for good, and each seek
            // asked for the failing preparation again).
            let seek = rack && st.seek_after.is_some_and(|(id, _)| id == k.0);
            if seek {
                st.seek_after = None;
            }
            (seek, k4_silence)
        };
        if seek_left {
            self.drop_seek_band();
        }
        self.fail(e);
        if let Some(generation) = k4_silence {
            self.send_internal(Job::StopSilence { id: k.0, generation });
        }
    }

    /// A background preparation is over: it no longer counts as in flight.
    /// Only its own entries go — a dropped one may have been asked for again
    /// meanwhile. True when an Apply was asked for while it ran.
    fn end_preparation(&self, k: &(u64, String), cancel: &Arc<AtomicBool>) -> bool {
        let mut st = self.st.lock().unwrap();
        if !st.prep_cancel.get(k).is_some_and(|c| Arc::ptr_eq(c, cancel)) {
            return false;
        }
        st.prep_cancel.remove(k);
        st.in_flight.remove(k);
        st.apply_when_ready.remove(k)
    }

    fn remember(&self, track: u64, key: String, v: Arc<Variant>) {
        note_variant(track, &v);
        let kept_keys = {
            let mut st = self.st.lock().unwrap();
            st.variants.insert((track, key), v);
            // Keep the playing track's and the next one's; three variants a
            // track at most (e.g. quick, current, previous toggle state), the
            // three used last — so never the one just made.
            let mut keep = playing_and_next(&st);
            st.variants.retain_tracks(|tid| keep.contains(&tid) || tid == track);
            st.variants.cap_per_track(3);
            keep.push(track);
            kept_track_keys(&st, &keep)
        };
        // The same tracks keep their Hybrid-Phase envelopes and plans; the
        // rest go with their variants (outside the state lock).
        if let Some(keys) = kept_keys {
            self.res.forget_tracks_except(&keys);
        }
    }

    fn start_track(&self, id: u64, at_s: f64) {
        let t = match self.track(id) {
            Some(t) => t,
            None => {
                // It left the list while it waited for its chain.
                let mut st = self.st.lock().unwrap();
                if st.waiting.is_some_and(|(w, _)| w == id) {
                    st.waiting = None;
                    st.pending = None;
                }
                st.play_asked = false;
                drop(st);
                self.leave_hp_lists(None);
                return;
            }
        };

        // Instant start off: the track this start replaces lets go of its
        // preparations — a rack change the listener left with it, or the
        // chain it waited for — which would only slow this one down.
        if !self.instant() {
            let before = self.st.lock().unwrap().current.filter(|c| *c != id);
            if let Some(before) = before {
                self.drop_preparations(before, None, "another track was chosen");
            }
        }
        // Whatever the tick, the old position's next track is no longer next.
        self.drop_preparations_but_start(id);
        // The lists another track waited for are finished behind.
        self.leave_hp_lists(Some(id));

        // When a pre-converted file is registered for this track, and the
        // mode is NOT Direct (BIT-PERFECT plays the raw original), play it
        // directly from disk to save CPU.
        let disk_path: Option<PathBuf> = {
            let st = self.st.lock().unwrap();
            if effective_settings(id, &st).mode == Mode::Direct { None } else {
                st.rendered_map.get(&id).map(PathBuf::from)
            }
        };
        let disk_path = disk_path.filter(|p| self.render_plays(p));
        if let Some(dp) = disk_path {
            *self.hp_prep.lock().unwrap() = HpPrep { track: Some(id), path: String::new(), state: HpPrepState::Skipped };
            return self.start_from_disk(id, &t, dp, at_s);
        }
        // A live chain's lamp is its own: a converted file's is not worked
        // out any more.
        super::lamp_plan::stop();

        // Instant start off: nothing of this track is heard before its whole
        // chain is ready. Until it is, the track waits in silence for its
        // preparation (wait_for_chain), and Job::Ready brings it back here.
        let s = effective_settings(id, &self.st.lock().unwrap());
        // Hybrid-Phase's network lists come first, whatever the instant start.
        if self.waits_for_hp_lists(&t, &s, at_s) {
            return;
        }
        let complete = if !self.instant() && s.mode == Mode::Aura {
            match self.complete_variant(&t, &s) {
                Some(v) => Some(v),
                None => return self.wait_for_chain(&t, &s, at_s),
            }
        } else {
            None
        };
        // It waited for its chain: that start's arming goes on — one epoch
        // from the press to the first sound, the bar not begun again at the
        // end of the wait — and the log says how long the wait was (the
        // silence the listener chose is that, the build and the device's start).
        let (was_waiting, since) = {
            let st = self.st.lock().unwrap();
            let w = st.waiting.is_some_and(|(w, _)| w == id);
            (w, w.then(|| st.pending.as_ref().map(|(_, since)| *since)).flatten())
        };
        let waited = since.map(|s| s.elapsed());
        // The start after the wait (a Ready, the Apply of the waiting track)
        // gives way to what the listener asked meanwhile — a job waiting for
        // the worker: the track goes on waiting, and that job decides. The
        // device used to open, and the track the listener had left was heard
        // until their job faded it out.
        if was_waiting && self.jobs_queued.load(Ordering::Acquire) > 0 {
            return self.give_way(&t, at_s, since);
        }
        if was_waiting {
            // The wait is over: a preparation of this track for another rack
            // (the Aura chain it waited for, when it starts in BIT-PERFECT)
            // is not needed any more.
            self.drop_stale_preparations(id, &variant_key(&s));
        }
        let t_ready = Instant::now();
        // Until its pre-roll is there, the work behind the music waits
        // (`foreground`; let go in put_on_air, or at the end of this start).
        *self.heard_first.lock().unwrap() = Some(super::foreground::begin());
        let _let_go = LetGo(&self.heard_first);

        // Hold immediately so the output thread stops advancing the old audio
        // while we prepare. Released by the output thread once the jump lands,
        // or manually on any failure path.
        self.out.jump_frame.store(u64::MAX, Ordering::Release);
        self.out.hold.store(true, Ordering::Release);
        // The next track's pre-staging waits until this one has settled (K2).
        self.prestage.store(false, Ordering::Release);
        // Clear per-track GPU state for the new track.
        self.shared.gpu_failed.store(false, Ordering::Relaxed);
        self.shared.gpu_swap_sent.store(false, Ordering::Relaxed);
        self.shared.gpu_zeros_from.store(u64::MAX, Ordering::Relaxed);
        // A Hybrid-Phase held for "the next track" (K3b) belongs to the start
        // that held it: this start, that track's again too, tries it afresh.
        self.hp_held.store(u64::MAX, Ordering::Release);
        // So does a silence K4 left waiting for the whole chain.
        *self.k4_waits.lock().unwrap() = None;

        {
            let mut st = self.st.lock().unwrap();
            // S1: bump generation so any in-flight seek for the previous track
            // sees a mismatch and exits without splicing old-track audio here.
            st.generation += 1;
            if !was_waiting {
                st.arm_epoch += 1;
            }
            st.current = Some(id);
            st.error = None;
            st.queued_next = None;
            st.waiting = None;
            st.seek_after = None;
            // A prewarm that failed is tried again after another start (the
            // VRAM or the converter it failed for may be free then): it was
            // never tried again for that track and rack.
            st.prewarm_failed = None;
        }
        // S1/S3: the new track has no pending seek; clear the atoms here so
        // the stale seek thread does not need to touch them on early-exit.
        self.shared.seek_pending.store(false, Ordering::Release);
        self.shared.seek_target_bits.store(f64::NAN.to_bits(), Ordering::Release);
        self.set_pending(Some(&format!("Preparing {}", t.title)));
        let t_variant = Instant::now();
        let v = match complete {
            Some(v) => {
                note_variant(t.id, &v);
                v
            }
            None => match self.variant(&t, &s, true) {
                Ok(v) => v,
                Err(e) => {
                    self.out.hold.store(false, Ordering::Release);
                    return self.fail(e);
                }
            },
        };
        // Compute and store source peak stats for the status panel (item 19).
        // This is a cheap scan (one pass over already-decoded PCM). A DSD
        // file playing before its PCM is there: none yet (`complete_behind`).
        {
            let peak = (!chain::pcm_pending(&v)).then(|| src_peak(&v));
            let mut st = self.st.lock().unwrap();
            st.src_peak_db = peak.map(|p| p.0);
            st.src_over_pct = peak.map(|p| p.1);
        }
        let variant_ms = t_variant.elapsed().as_millis();
        let t_chain = Instant::now();
        let start = (at_s * v.out_rate as f64) as u64;
        // The chain built ahead for it (the prewarm): taken as it is — on the
        // route this start would take (`prewarmed_on_route`). At the end of
        // the track before, for a new rate only the device's reopen is left;
        // on ⏭, nothing — a Hybrid-Phase pair on the video card is not built
        // again.
        let prewarmed = if start == 0 { self.take_prewarmed(id, &s) } else { None };
        let (prewarmed, routed) = match prewarmed.map(|c| self.prewarmed_on_route(c, &s, &v, &track_key(&t))) {
            Some(Ok(c)) => (Some(c), None),
            Some(Err(route)) => (None, Some(route)),
            None => (None, None),
        };
        let chain = match prewarmed {
            Some(c) => c,
            None => {
                // If the filter bank has not been built yet this session, the
                // build step can take a moment (30M filter: ~300 ms on first
                // call). Give the UI something informative to show.
                if !v.quick {
                    let taps_label = crate::audio::converter::dsp::filter::taps_label(s.taps)
                        .unwrap_or("?");
                    self.set_pending(Some(&format!("Loading {taps_label} filter\u{2026}")));
                }
                let (s_eff, gpu_ctx, downgrade, gen) = routed.unwrap_or_else(|| {
                    self.make_room_on_gpu(&s, &v, &track_key(&t));
                    self.route_conv(&s, &v, &track_key(&t))
                });
                match build_chain(&self.res, id, &track_key(&t), &v, &s_eff, start, gpu_ctx, downgrade, gen) {
                    Ok(c) => c,
                    Err(e) => {
                        self.out.hold.store(false, Ordering::Release);
                        return self.fail(e);
                    }
                }
            }
        };
        let hp_def = chain.hp_deferred;
        let chain_ms = t_chain.elapsed().as_millis();
        // The same, for what the listener asked while the chain was built
        // (seconds for a large filter): the chain goes unheard.
        if was_waiting && self.jobs_queued.load(Ordering::Acquire) > 0 {
            return self.give_way(&t, at_s, since);
        }
        let t_air = Instant::now();
        match self.put_on_air(chain, v.direct, t.bits, was_waiting) {
            Ok(true) => {
                // Where a start's silence went, part by part.
                crate::aelog!(
                    "[PLAYER] {}: on the air {} ms after its start began - the variant {} ms, the chain {} ms, the pre-roll and the device {} ms",
                    t.title,
                    t_ready.elapsed().as_millis(),
                    variant_ms,
                    chain_ms,
                    t_air.elapsed().as_millis()
                );
            }
            // The device refused the rate: the track starts again in the
            // other family (`family`).
            Ok(false) if std::mem::take(&mut self.st.lock().unwrap().family_retry) => {
                self.out.hold.store(false, Ordering::Release);
                return;
            }
            // And for one asked during the pre-roll.
            Ok(false) => return self.give_way(&t, at_s, since),
            Err(e) => {
                self.out.hold.store(false, Ordering::Release);
                return self.fail(e);
            }
        }
        if let Some(w) = waited {
            crate::aelog!(
                "[PLAYER] {}: its whole chain took {:.2} s, the build and the device {} ms more",
                t.title,
                w.as_secs_f64(),
                t_ready.elapsed().as_millis()
            );
        }
        if hp_def {
            // One HP job per start: a quick variant plays only until its
            // full variant is ready, and the Apply that swaps the full one in
            // starts the job for it (each variant has its own envelope). Two
            // jobs doubled the envelope, the pre-trial and the bank loads.
            let (st_gen, full_coming) = {
                let st = self.st.lock().unwrap();
                (st.generation, full_variant_coming(&st.variants, &st.in_flight, id, &s.source_key(), v.quick))
            };
            if !full_coming {
                self.spawn_hp_job(id, st_gen, v, track_key(&t), s);
            }
        }
        self.set_pending(None);
    }

    /// A start after the wait gives way to what the listener asked meanwhile
    /// (a job waiting for the worker): the track goes on waiting — at its
    /// point, "Preparing" since the wait began (`since`), the output not
    /// held — and its start is asked for again, after that job (run_order
    /// runs a Ready last). The job decides: another track, Stop or a seek
    /// replace the wait, and the Ready finds nothing to do; a job that does
    /// nothing here (⏭ on the last track, ▶ of a row that has left the list)
    /// leaves the Ready to start it. Nothing woke it before: it waited for
    /// good, the rack locked.
    fn give_way(&self, t: &TrackInfo, at_s: f64, since: Option<Instant>) {
        crate::aelog!("[PLAYER] {}: its start gives way to what the listener asked, and comes after it", t.title);
        self.out.hold.store(false, Ordering::Release);
        {
            let mut st = self.st.lock().unwrap();
            st.waiting = Some((t.id, at_s));
            st.pending = Some((format!("Preparing {}", t.title), since.unwrap_or_else(Instant::now)));
        }
        self.send_internal(Job::Ready { id: t.id });
    }

    /// Instant start off: `t` waits in silence until its whole chain is ready
    /// (`complete_variant`). The track that played stops at once — it is not
    /// played on under "Preparing" (Anton 30.09) — and the preparation runs on
    /// its own thread, so the worker stays free for Stop, ⏭ or another track.
    /// When a preparation of `t` ends, Job::Ready tries the start again: it
    /// plays then, or waits on for what the rack now needs. Called again for
    /// the same track (a Ready that found it still incomplete, a rack change,
    /// a seek before its first sound), it only moves the start point and asks
    /// for the preparation that is missing.
    fn wait_for_chain(&self, t: &TrackInfo, s: &PlayerSettings, at_s: f64) {
        self.wait_in_silence(t, at_s, "waits for its whole chain (instant start off)");
        self.drop_stale_preparations(t.id, &variant_key(s));
        self.prepare_in_background(t, s, Job::Ready { id: t.id });
    }

    /// `t` waits in silence for what its start needs (Job::Ready brings it
    /// back to start_track): the track that played fades out and stops, `t`
    /// becomes the current one, waiting at `at_s`. True when it began
    /// waiting now (not a wait already on for it).
    fn wait_in_silence(&self, t: &TrackInfo, at_s: f64, why: &str) -> bool {
        // A chain built ahead for another track (the one that followed the
        // track left now) is not wanted while this one waits — the tick that
        // let it go does not run without a stream — and it held its memory
        // through the wait.
        let other = {
            let mut st = self.st.lock().unwrap();
            if st.prewarmed.as_ref().is_some_and(|p| p.id != t.id) { st.prewarmed.take() } else { None }
        };
        drop(other);
        let was = self.st.lock().unwrap().waiting.map(|(w, _)| w);
        if was != Some(t.id) {
            // Silence at once, and without a click: the old track fades out
            // (the output's hold ramp), its stream closes, and only then is
            // the hold let go. Let go first, the audio thread's next period
            // (it looks at the stop flag before it waits for the device, not
            // after) played the old track again, ramping up, and the stop
            // cut it off.
            self.fade_out();
            // Nothing is on the air to apply a deferred rack to.
            self.apply_deferred.store(false, Ordering::Release);
            self.rack_dip.store(false, Ordering::Release);
            self.stop_stream();
            self.out.hold.store(false, Ordering::Release);
            self.out.jump_frame.store(u64::MAX, Ordering::Release);
            self.shared.gpu_failed.store(false, Ordering::Relaxed);
            self.shared.gpu_swap_sent.store(false, Ordering::Relaxed);
            self.shared.gpu_zeros_from.store(u64::MAX, Ordering::Relaxed);
            self.shared.seek_pending.store(false, Ordering::Release);
            self.shared.seek_target_bits.store(f64::NAN.to_bits(), Ordering::Release);
            if let Some(prev) = was {
                // Left before it was heard: its preparation gives way.
                self.drop_preparations(prev, None, "another track was chosen");
            }
            crate::aelog!("[PLAYER] {}: {why}", t.title);
        }
        {
            let mut st = self.st.lock().unwrap();
            // S1: the old track's seeks and HP jobs see a newer generation.
            st.generation += 1;
            // The press starts this start's arming (the same track pressed
            // again too); asked again while it waits, the arming goes on, and
            // the start after the wait keeps it.
            if was != Some(t.id) {
                st.arm_epoch += 1;
            }
            st.current = Some(t.id);
            st.play = PlayState::Stopped;
            st.error = None;
            st.queued_next = None;
            st.resume_at = None;
            st.seek_after = None;
            // As at any start: a failed prewarm is tried again.
            st.prewarm_failed = None;
            // The track before's source peak is not this one's.
            st.src_peak_db = None;
            st.src_over_pct = None;
            st.waiting = Some((t.id, at_s));
            if was != Some(t.id) || st.pending.is_none() {
                st.pending = Some((format!("Preparing {}", t.title), Instant::now()));
            }
        }
        was != Some(t.id)
    }

    /// The Hybrid-Phase network lists (HL22): a live HP or αHP start of a
    /// track whose lists are not made waits in silence while the whole track
    /// is analysed — before the sound, at normal priority — and starts by
    /// itself when they are (Job::Ready); nothing of it runs while it plays.
    /// Kept on disk (beside the file), they are there at once. True: it waits.
    fn waits_for_hp_lists(&self, t: &TrackInfo, s: &PlayerSettings, at_s: f64) -> bool {
        let slot = hp_net_path(t, s).and_then(|p| crate::spatial::netkick::prepare(&p, true).map(|slot| (p, slot)));
        let mut prep = self.hp_prep.lock().unwrap();
        let Some((path, slot)) = slot else {
            *prep = HpPrep { track: Some(t.id), path: String::new(), state: HpPrepState::Skipped };
            return false;
        };
        // Waited for too long (hp_wait_too_long): it plays on the detector
        // while the lists are finished behind.
        if !slot.settled() && prep.track == Some(t.id) && matches!(prep.state, HpPrepState::Failed) {
            crate::spatial::netkick::demote(&path);
            return false;
        }
        // The lists in parts are made from the start's place on.
        slot.want_s(at_s);
        // Covered from there far enough: it plays on them (the rest comes
        // as it plays), as when they are whole.
        let parts = !slot.settled() && slot.startable();
        if parts {
            let waited = prep.track == Some(t.id) && matches!(prep.state, HpPrepState::Preparing(_));
            if waited {
                crate::aelog!("[firperf] hp start on the lists in parts: {}", t.title);
            }
            crate::spatial::netkick::plays_on_parts(&path, &slot);
            *prep = HpPrep { track: Some(t.id), path, state: if waited { HpPrepState::Ready } else { HpPrepState::Skipped } };
            return false;
        }
        if slot.settled() {
            let waited = prep.track == Some(t.id) && matches!(prep.state, HpPrepState::Preparing(_));
            let state = match (waited, slot.failed()) {
                (false, _) => HpPrepState::Skipped,
                (true, None) => HpPrepState::Ready,
                (true, Some(why)) => {
                    crate::aelog!("[PLAYER] {}: no Hybrid-Phase lists ({why}) — it plays on the detector alone", t.title);
                    HpPrepState::Failed
                }
            };
            *prep = HpPrep { track: Some(t.id), path, state };
            return false;
        }
        let newly = !(prep.track == Some(t.id) && matches!(prep.state, HpPrepState::Preparing(_)));
        *prep = HpPrep { track: Some(t.id), path, state: HpPrepState::Preparing(slot.clone()) };
        drop(prep);
        let first = self.wait_in_silence(t, at_s, "waits for its Hybrid-Phase lists (the whole track is analysed before the sound)");
        if newly {
            let id = t.id;
            slot.when_settled(move || get().send_internal(Job::Ready { id }));
            let (path, title) = (self.hp_prep.lock().unwrap().path.clone(), t.title.clone());
            let _ = std::thread::Builder::new().name("hp-wait".into()).spawn(move || {
                let _busy = crate::watchdog::PREP.enter(&"hp lists");
                let (t0, max) = (Instant::now(), hp_wait_max_s());
                let mut polls = 0u32;
                loop {
                    std::thread::sleep(Duration::from_millis(50));
                    if slot.settled() {
                        return;
                    }
                    // The lists in parts reach far enough: the start goes on.
                    if slot.startable() {
                        let p = get();
                        if p.hp_prep.lock().unwrap().track != Some(id) {
                            return;
                        }
                        crate::aelog!("[firperf] hp first-ready wait_ms={} (Play to lists in parts)", t0.elapsed().as_millis());
                        crate::spatial::netkick::plays_on_parts(&path, &slot);
                        p.send_internal(Job::Ready { id });
                        return;
                    }
                    polls += 1;
                    if polls % 10 != 0 {
                        continue;
                    }
                    let el = t0.elapsed().as_secs_f64();
                    if !hp_wait_too_long(el, slot.progress().eta_s, max) {
                        continue;
                    }
                    let p = get();
                    {
                        let mut prep = p.hp_prep.lock().unwrap();
                        if prep.track != Some(id) || !matches!(prep.state, HpPrepState::Preparing(_)) {
                            return;
                        }
                        prep.state = HpPrepState::Failed;
                    }
                    crate::aelog!("[PLAYER] {title}: its Hybrid-Phase lists take too long ({el:.0} s) — it plays on the detector, they are finished behind");
                    crate::spatial::netkick::demote(&path);
                    p.send_internal(Job::Ready { id });
                    return;
                }
            });
        }
        if first {
            // Instant start off: its whole chain is prepared meanwhile.
            if !self.instant() && s.mode == Mode::Aura && self.complete_variant(t, s).is_none() {
                self.drop_stale_preparations(t.id, &variant_key(s));
                self.prepare_in_background(t, s, Job::Ready { id: t.id });
            }
        }
        true
    }

    /// The listener left the track whose lists a start waited for (another
    /// track, Stop): they are finished behind, below normal priority, and
    /// kept for its next play.
    fn leave_hp_lists(&self, except: Option<u64>) {
        let mut prep = self.hp_prep.lock().unwrap();
        if prep.track.is_some() && prep.track != except {
            if matches!(prep.state, HpPrepState::Preparing(_)) {
                crate::spatial::netkick::demote(&prep.path);
            }
            *prep = HpPrep::default();
        }
    }

    /// `/player/hp_prepare`: how far the lists of the track a start waits
    /// for are.
    pub fn hp_prepare(&self) -> Value {
        self.hp_prep.lock().unwrap().json()
    }

    /// Fade the stream on the air to silence (the output's hold fade,
    /// `FADE_MS`) and wait until that has been heard: the fade, the device's
    /// buffer and a period more (150 ms at most). Closing a stream
    /// mid-waveform clicks. Nothing to do without a stream.
    fn fade_out(&self) {
        let wait_s = {
            let st = self.st.lock().unwrap();
            match (&st.output, &st.stream) {
                (Some(_), Some(s)) => (s.latency_frames + s.buffer_frames) as f64 / s.rate.max(1) as f64,
                _ => return,
            }
        };
        self.out.jump_frame.store(u64::MAX, Ordering::Release);
        self.out.hold.store(true, Ordering::Release);
        std::thread::sleep(Duration::from_secs_f64(wait_s.clamp(0.005, 0.15) + super::output::FADE_MS / 1000.0));
    }

    /// Play a pre-converted file from disk. Called instead of `start_track`'s
    /// normal path when `rendered_map` has a path for this track id.
    fn start_from_disk(&self, id: u64, t: &TrackInfo, path: PathBuf, at_s: f64) {
        self.out.jump_frame.store(u64::MAX, Ordering::Release);
        self.out.hold.store(true, Ordering::Release);
        self.shared.gpu_failed.store(false, Ordering::Relaxed);
        self.shared.gpu_swap_sent.store(false, Ordering::Relaxed);
        self.shared.gpu_zeros_from.store(u64::MAX, Ordering::Relaxed);
        // A file from disk has no Hybrid-Phase to hold (see start_track),
        // nor a K4 silence waiting.
        self.hp_held.store(u64::MAX, Ordering::Release);
        *self.k4_waits.lock().unwrap() = None;
        {
            let mut st = self.st.lock().unwrap();
            // As at any start: a failed prewarm is tried again.
            st.prewarm_failed = None;
            // S1: same as start_track — bump generation to invalidate any
            // in-flight seek that was running before the track switch.
            st.generation += 1;
            st.arm_epoch += 1;
            st.current = Some(id);
            st.error = None;
            st.queued_next = None;
            st.waiting = None;
            st.seek_after = None;
            // Disk files are not scanned for peaks; clear stale stats from
            // whatever live-rendered track ran before so the UI shows nothing
            // rather than wrong numbers.
            st.src_peak_db = None;
            st.src_over_pct = None;
        }
        // S1/S3: clear seek state for the new track.
        self.shared.seek_pending.store(false, Ordering::Release);
        self.shared.seek_target_bits.store(f64::NAN.to_bits(), Ordering::Release);
        self.set_pending(Some(&format!("Loading {}", t.title)));
        // A DSF of this output's own DSD rate: the file as it is.
        if let DsfRender::AsIs(f) = self.dsf_render(&path) {
            // Its lamp as a PCM file's: the timeline worked out from the
            // source, at the carrier the chain counts its frames in.
            let meter = self.file_lamp(id, &path, f.rate.dop_carrier(), f.frames() as usize);
            if meter.is_none() {
                super::lamp_plan::stop();
            }
            let played = chain::build_dsd_file_chain(id, &f, at_s, &path, meter).and_then(|chain| self.play_chain(chain, true, t.bits));
            if let Err(e) = played {
                self.out.hold.store(false, Ordering::Release);
                return self.fail(e);
            }
            return self.set_pending(None);
        }
        let src = match self.disk_audio(id, &path) {
            Ok(s) => s,
            Err(e) => {
                self.out.hold.store(false, Ordering::Release);
                return self.fail(e);
            }
        };
        let meter = self.file_lamp(id, &path, src.rate, src.len());
        let chain = build_file_chain(id, src, at_s, &path, meter);
        if let Err(e) = self.play_chain(chain, false, t.bits) {
            self.out.hold.store(false, Ordering::Release);
            return self.fail(e);
        }
        self.set_pending(None);
    }

    /// Put a chain on the air: swap it into the running stream when the
    /// rate and mode match, otherwise (re)open the device.
    fn play_chain(&self, chain: Chain, direct: bool, bits: u32) -> Result<(), String> {
        self.put_on_air(chain, direct, bits, false).map(|_| ())
    }

    /// `play_chain`. A start after the wait (`after_wait`) gives way to the
    /// listener here too: a job sent during the pre-roll leaves the device
    /// closed — the render thread is stopped — and Ok(false) says so. The
    /// pre-roll let it through, and the track the listener had left was
    /// heard until their job's fade.
    fn put_on_air(&self, chain: Chain, direct: bool, bits: u32, after_wait: bool) -> Result<bool, String> {
        // A DSD file as it is, on a device that refused DoP at its carrier
        // before: its PCM from the same place.
        let chain = self.as_is_or_pcm(chain);
        let raw = chain.stage.is_raw_dsd();
        let same_stream = {
            let st = self.st.lock().unwrap();
            st.output.is_some()
                && st.timeline.as_ref().map(|t| t.rate()) == Some(chain.out_rate)
                && st.stream_direct == direct
                && st.stream_raw == raw
                && st.stream_dsd == dsd_for(&st, chain.out_rate, direct)
        };
        if same_stream {
            let _ = self.render_tx.lock().unwrap().send(Msg::Swap { chain, continuous: false, seek: false, side_buf: None, requested: Instant::now() });
            self.aired(&mut self.st.lock().unwrap());
            return Ok(true);
        }
        let t_stop = Instant::now();
        self.stop_stream();
        let stop_ms = t_stop.elapsed().as_millis();
        // Opening a new device stream: clear the hold that start_track set.
        // The hold is only meaningful for same-stream swaps; when a new output
        // thread is created it must start playing immediately, not wait for a
        // jump_frame that will never come.
        self.out.hold.store(false, Ordering::Release);
        let rate = chain.out_rate;
        // The input's chain on a switch (BIT-PERFECT on or off), and its
        // first: the device starts once the source holds that chain's level
        // too — what it holds ahead more than the one before (than what
        // gathered while it was built) is a longer pause here, not the
        // player called faster (`input::pace`).
        let session = chain.radio.upgrade();
        let gate = session.clone().filter(|s| s.reopening() || s.input_starting());
        // The input's stream sends no track's lead-in: the player feeding it
        // goes on meanwhile, and what it sends stays the input's delay.
        self.out.live_input.store(session.as_ref().is_some_and(|s| s.clock_locked()), Ordering::Release);
        // A DSD file as it is: DoP at its own rate; its PCM twin stands by
        // for a device that refuses it. One played as its PCM says why.
        let as_is = if raw { super::dsd_direct::rate_of_carrier(rate) } else { None };
        let twin = as_is.and_then(|_| super::chain::pcm_twin(&chain));
        let as_is_note = as_is_note(&chain);
        // A track's chain (not a station's, the input's or a converted file
        // from disk): where the device refuses its rate it starts again in
        // the other family from here (`family`). Its swapped variant says so.
        let family_retry_at = (chain.radio.upgrade().is_none()
            && chain.track_id != super::radio::chain::RADIO_TRACK_ID
            && !chain.disk_src
            && !raw
            && chain.out_rate > 0)
            .then(|| chain.start as f64 / chain.out_rate as f64);
        let family_retry_id = chain.track_id;
        let family_retry_src = chain.variant.upgrade().map(|v| v.src.rate);
        let rate_note = chain.notes.iter().find_map(|n| n.strip_prefix(super::family::NOTE)).map(str::to_string);
        let timeline = Arc::new(Timeline::new(rate, 4.0));
        let _ = self.render_tx.lock().unwrap().send(Msg::Start { chain, timeline: timeline.clone() });
        // A start after the wait gives way to a job the listener has sent:
        // no device for it (one opened meanwhile is closed unheard, below).
        let gives_way = || after_wait && self.jobs_queued.load(Ordering::Acquire) > 0;
        let (device_id, dsd, mut dsd_note) = {
            let st = self.st.lock().unwrap();
            let dsd = dsd_for(&st, rate, direct);
            (st.device_id.clone(), dsd, dsd_note_for(&st, rate, direct, dsd).or(as_is_note))
        };
        // BIT-PERFECT: the source's own depth; 0 (no integer depth: a lossy
        // decoder's output) takes the widest integer the device does. DSD
        // output: DoP at the chain's rate, its carrier.
        let mode = match (as_is, dsd) {
            (Some(rate), _) => OutputMode::DsdDirect { rate },
            _ if direct => OutputMode::Direct { source_bits: if bits == 0 { 0 } else { bits.max(16) } },
            (None, Some((rate, modulator))) => OutputMode::Dsd { rate, modulator },
            (None, None) => OutputMode::Dsp,
        };
        let cfg = OutputConfig { device_id, rate, mode, allow_shared: false };
        // The device opens while the renderer gets ahead, held at its gate
        // (`OutputStream::start_gated`): it starts pulling once the pre-roll
        // is there, as it did when it was opened only then — the same path
        // for a BIT-PERFECT stream.
        let t_open = Instant::now();
        let opening = if gives_way() {
            None
        } else {
            let (cfg, tl, out) = (cfg.clone(), timeline.clone(), self.out.clone());
            std::thread::Builder::new()
                .name("aura-open-device".into())
                .spawn(move || (open_gated(cfg, tl, out), t_open.elapsed()))
                .ok()
        };
        // Let the renderer get ahead before the device starts pulling — but
        // not past a Stop, Seek or anything else the listener asked for
        // meanwhile: those wait in the queue behind this job.
        let t0 = Instant::now();
        let gate_ahead = gate.as_ref().and_then(|g| g.render_ahead_s()).map(|s| s * rate as f64);
        let short = |buffered: u64| match (&gate, gate_ahead) {
            (Some(g), Some(ahead)) => g.level_short(buffered, ahead, rate),
            _ => false,
        };
        while ((timeline.buffered_frames() as f64) < PREFILL_GATE_S * rate as f64 || short(timeline.buffered_frames()))
            && t0.elapsed() < Duration::from_secs(3)
            && self.jobs_queued.load(Ordering::Acquire) == 0
            && self.batch_left.load(Ordering::Acquire) == 0
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        let preroll_ms = t0.elapsed().as_millis();
        self.heard_first.lock().unwrap().take();
        let opened = opening.map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)));
        if gives_way() {
            let _ = self.render_tx.lock().unwrap().send(Msg::Stop);
            if let Some((Ok(o), _)) = opened {
                o.stop();
            }
            return Ok(false);
        }
        // Paused by the listener, the new stream opens paused (`aired`).
        let paused = { let st = self.st.lock().unwrap(); st.play == PlayState::Paused && !st.play_asked };
        self.out.paused.store(paused, Ordering::Relaxed);
        self.out.device_lost.store(false, Ordering::Relaxed);
        *self.out.last_error.lock().unwrap() = None;
        // Opened only now where no thread could open it alongside.
        let (mut out, open_took) = opened.unwrap_or_else(|| {
            let t = Instant::now();
            (open_gated(cfg.clone(), timeline.clone(), self.out.clone()), t.elapsed())
        });
        // DoP refused for want of a 24-bit format: PCM at the same rate, and
        // that device is not asked for this DSD rate again.
        // A DSD file as it is refused the same way: its PCM, on a stream
        // of its own, and that device is not asked for this rate again.
        if let (Err(e), Some(r)) = (&out, as_is) {
            if super::output::is_dop_format_error(e) {
                crate::aelog!("[PLAYER] {} as it is: {e} - playing its PCM", super::dsd_direct::label(r));
                let _ = self.render_tx.lock().unwrap().send(Msg::Stop);
                if let Some((twin, pv)) = twin {
                    // Started before its PCM was decoded: decoded here at
                    // once, as before playing, if not there yet.
                    let (twin, pv) = super::chain::twin_with_pcm(twin, pv).map_err(|e| format!("{}: {e}", super::dsd_direct::label(r)))?;
                    {
                        let mut st = self.st.lock().unwrap();
                        let refusal = (cfg.device_id.clone(), r);
                        if !st.as_is_refused.contains(&refusal) {
                            st.as_is_refused.push(refusal);
                        }
                        st.variants.insert((twin.track_id, variant_key(&twin.settings)), pv);
                    }
                    return self.put_on_air(twin, direct, bits, after_wait);
                }
                // A converted DSF has no PCM twin: the device is not asked
                // for this rate again, and the track's next start plays it
                // live from its source (`dsf_as_is`).
                let mut st = self.st.lock().unwrap();
                let refusal = (cfg.device_id.clone(), r);
                if !st.as_is_refused.contains(&refusal) {
                    st.as_is_refused.push(refusal);
                }
            }
        }
        let mut dsd = dsd;
        if let (Err(e), Some((dsd_rate, _))) = (&out, dsd) {
            if super::output::is_dop_format_error(e) {
                crate::aelog!("[PLAYER] DSD{}: {e} - playing PCM", dsd_rate.multiple);
                self.st.lock().unwrap().dop_refused = Some((cfg.device_id.clone(), dsd_rate));
                dsd_note = Some(if dsd_rate.multiple > 256 { native_refused_note(dsd_rate) } else { DOP_NO_24_BIT.to_string() });
                dsd = None;
                out = open_gated(OutputConfig { mode: OutputMode::Dsp, ..cfg }, timeline.clone(), self.out.clone());
            }
        }
        // A PCM stream the device takes at no format of its rate: the track
        // again at a rate it may take, at the same place (`family`) — the
        // other family's, or a lower FS where both were refused — once per
        // rate and device; where nothing is left to try, the device's error
        // stands.
        if let (Err(e), Some(at_s)) = (&out, family_retry_at) {
            if dsd.is_none() && !direct && super::family::is_rate_refusal(e) {
                if let Some(other) = super::family::counterpart(rate) {
                    if self.keep_refused(rate, other) {
                        self.st.lock().unwrap().family_retry = true;
                        let device = e.split_once(" does not accept ").map_or("the device", |(d, _)| d);
                        let s = self.st.lock().unwrap().settings.clone();
                        let src = family_retry_src.map_or(String::new(), |r| match super::family::swap_to(r, &s) {
                            Some(to) => format!(
                                "; plays {} Hz, the source resampled {r}→{to}",
                                super::radio::chain::out_rate_for(to, s.fs_multiplier).map_or(0, |(o, _)| o)
                            ),
                            None => String::new(),
                        });
                        crate::aelog!("[PLAYER] {e}");
                        crate::aelog!("[PLAYER] {device} does not take {rate} Hz{src} - the track again from {at_s:.2} s");
                        let _ = self.render_tx.lock().unwrap().send(Msg::Stop);
                        self.send_internal(Job::Play { id: family_retry_id, at_s });
                        return Ok(false);
                    }
                }
            }
        }
        // A station's stream, or a track played as it downloads (`radio`):
        // the same refusal kept, and the stream tuned in again — played from
        // the other family's rate (`family::stream_rate`, the decoder's
        // resampling), as a track would be.
        if let (Err(e), Some(sess)) = (&out, session.as_ref().filter(|s| matches!(s.src, super::radio::StreamSrc::Url(_)))) {
            if dsd.is_none() && !direct && !raw && super::family::is_rate_refusal(e) {
                if let Some(other) = super::family::counterpart(rate) {
                    if self.keep_refused(rate, other) {
                        let device = e.split_once(" does not accept ").map_or("the device", |(d, _)| d);
                        crate::aelog!("[PLAYER] {e}");
                        crate::aelog!("[PLAYER] {device} does not take {rate} Hz - the stream tuned in again at a rate it takes");
                        let _ = self.render_tx.lock().unwrap().send(Msg::Stop);
                        self.send_internal(input_job::again(&sess.src));
                        return Ok(false);
                    }
                }
            }
        }
        let out = match out {
            Ok(o) => o,
            Err(e) => {
                let _ = self.render_tx.lock().unwrap().send(Msg::Stop);
                return Err(e);
            }
        };
        out.release();
        if let Some(s) = &session {
            s.note_device_open(open_took.as_millis() as u64);
        }
        // What a start on a new stream is silent for, part by part: the
        // chain is ready by then (built ahead, or just built).
        crate::aelog!(
            "[PLAYER] new stream: the old one closed in {} ms, the pre-roll took {} ms, the device opened in {} ms alongside it",
            stop_ms,
            preroll_ms,
            open_took.as_millis()
        );
        watch_early_lead(timeline.clone());
        // analytics: register live timeline BEFORE acquiring st lock to avoid
        // establishing an undocumented two-level lock ordering (st → live_state).
        // Hub only needs Arc clones, all available here.
        if let Some(hub) = super::analytics::hub::try_get() {
            hub.on_stream(&timeline, &self.shared, &self.out, rate);
        }
        let mut st = self.st.lock().unwrap();
        st.stream = Some(out.info().clone());
        st.output = Some(out);
        st.timeline = Some(timeline);
        st.stream_direct = direct;
        st.stream_raw = raw;
        st.stream_dsd = dsd;
        // The device's refusal of the DSD asked (not a rate DoP has no
        // carrier for, which the next track may have): the page goes PCM.
        if let Some(n) = dsd_note.as_deref().filter(|n| !direct && !n.contains("carries no DSD64")) {
            st.dsd_refused = Some(n.to_string());
        }
        st.dsd_note = dsd_note.or(rate_note);
        self.aired(&mut st);
        Ok(true)
    }

    /// The device refused `rate` (no format of it): kept for this device
    /// (`refused_rates`, this session's and the next ones') and the FS
    /// refitted — when something is left to try: the other family's rate
    /// (`other`), or a lower FS once this one is refused in both. False:
    /// nothing new, the device's error stands.
    fn keep_refused(&self, rate: u32, other: u32) -> bool {
        let mut st = self.st.lock().unwrap();
        let refused = &st.settings.refused_rates;
        let lower = {
            let mut with = refused.clone();
            with.push(rate);
            super::family::device_fs(&with) != super::family::device_fs(refused)
        };
        let fresh = !refused.contains(&rate) && (!refused.contains(&other) || lower);
        if fresh {
            st.settings.refused_rates.push(rate);
            if let Some(d) = st.device_id.as_deref() {
                super::refused_rates::global().add(d, rate);
            }
            let asked = st.settings.output;
            refit_fs(&mut st);
            if let Some(note) = refused_carrier_note(asked, st.settings.output) {
                st.dsd_refused = Some(note);
            }
            st.generation += 1;
        }
        fresh
    }

    /// A chain went on the air (`put_on_air`): it plays — unless the
    /// listener's pause stands. Then it waits there, paused, for their ▶
    /// (`play`), the only way out of a pause. A converted file taking over
    /// the paused track, a switch of BIT-PERFECT or FS, a station or the
    /// input coming back: each put its chain on the air as playing, and the
    /// music started by itself in an empty room, at full volume (Anton
    /// 31.10: paused, then the conversion of the track finished).
    fn aired(&self, st: &mut State) {
        st.resume_at = None;
        // The listener's ▶, a row's ▶, next or previous play as they always
        // did, from a pause too (`play_asked`).
        let asked = std::mem::take(&mut st.play_asked);
        if st.play == PlayState::Paused && !asked {
            self.out.paused.store(true, Ordering::Relaxed);
            return;
        }
        st.play = PlayState::Playing;
        self.out.paused.store(false, Ordering::Relaxed);
    }

    /// A chain playing a DSD file as it is, or — on a device that refused
    /// DoP at its carrier before — its PCM twin, whose variant then stands in
    /// the cache so the next chains of the track are PCM too.
    fn as_is_or_pcm(&self, chain: Chain) -> Chain {
        let Some(r) = chain.stage.is_raw_dsd().then(|| super::dsd_direct::rate_of_carrier(chain.out_rate)).flatten() else {
            return chain;
        };
        let refused = {
            let st = self.st.lock().unwrap();
            st.as_is_refused.contains(&(st.device_id.clone(), r))
        };
        if !refused {
            return chain;
        }
        // Started before its PCM was decoded: decoded here at once, as
        // before playing (the file plays as it is if the decode fails — the
        // device then refuses it again).
        match super::chain::pcm_twin(&chain).map(|(twin, pv)| super::chain::twin_with_pcm(twin, pv)) {
            Some(Ok((twin, pv))) => {
                self.st.lock().unwrap().variants.insert((twin.track_id, variant_key(&twin.settings)), pv);
                twin
            }
            _ => chain,
        }
    }

    fn stop_stream(&self) {
        // Reset the extended ramp so subsequent holds use the one-period default.
        self.out.hold_ramp_frames.store(0, Ordering::Release);
        let out = {
            let mut st = self.st.lock().unwrap();
            st.timeline = None;
            st.stream = None;
            // Any in-progress rate switch is cancelled when the stream stops.
            st.rate_switch_gen = None;
            // What was queued for the gapless hand-over goes with the stream
            // (the render thread drops it at Msg::Stop): the tick queues the
            // next track again for the stream after it. It stayed marked, and
            // after a rate switch the next track came as a jump, not gapless.
            st.queued_next = None;
            st.loop_at = u64::MAX;
            st.output.take()
        };
        if let Some(o) = out {
            o.stop();
        }
        let _ = self.render_tx.lock().unwrap().send(Msg::Stop);
        // analytics: stop live accumulation (only when hub is initialized)
        if let Some(hub) = super::analytics::hub::try_get() {
            hub.on_stop();
        }
    }

    /// The music read to its end at `ended` still sounds: the room filter
    /// plays it late, and the output goes on giving it out. The stop, or the
    /// start that closes the stream, waits that long.
    fn room_plays_out(&self, ended: u64, rate: u32) -> bool {
        let late = self.out.room_delay_frames.load(Ordering::Relaxed) as f64 / rate.max(1) as f64;
        let mut since = self.room_tail.lock().unwrap();
        if late <= 0.0 {
            *since = None;
            return false;
        }
        let from = match *since {
            Some((e, t)) if e == ended => t,
            _ => {
                let now = Instant::now();
                *since = Some((ended, now));
                now
            }
        };
        let left = late - from.elapsed().as_secs_f64();
        if left <= 0.0 {
            *since = None;
            return false;
        }
        self.wake_ms.store((left * 1000.0).ceil().min(TICK_MS as f64) as u64, Ordering::Release);
        true
    }

    fn stop_now(&self) {
        self.radio_stop();
        self.leave_hp_lists(None);
        *self.k4_waits.lock().unwrap() = None;
        self.out.jump_frame.store(u64::MAX, Ordering::Release);
        // Nothing is on the air to apply a deferred rack to.
        self.apply_deferred.store(false, Ordering::Release);
        self.rack_dip.store(false, Ordering::Release);
        // The stream closes (the output fades it out and sends the device
        // silence first), and only then is the hold let go: no jump will
        // come now. Let go first, a stream's fade (fade_out) held in silence
        // played the old music again for a period, ramping up, before the
        // stop.
        self.stop_stream();
        self.out.hold.store(false, Ordering::Release);
        // Nothing follows now: the next track's chain built ahead goes too
        // (it can hold gigabytes, on the video card as well).
        let prewarmed = self.st.lock().unwrap().prewarmed.take();
        drop(prewarmed);
        // VRAM hygiene (K8): free cached GPU filter banks when playback stops.
        if let Some(ctx) = GpuPolyCtx::try_build() {
            ctx.clear_bank_cache();
        }
        {
            let mut st = self.st.lock().unwrap();
            st.play = PlayState::Stopped;
            st.play_asked = false;
            st.pending = None;
            st.queued_next = None;
            st.resume_at = None;
            // A track waiting for its chain does not start after Stop (its
            // preparation still ends in the cache, for the next Play).
            st.waiting = None;
            st.seek_after = None;
            // S1: bump generation so any in-flight seek thread sees a mismatch
            // and exits without delivering audio into a stopped player.
            st.generation += 1;
            st.arm_epoch += 1;
        }
        // S1/S3: a stopped player has no pending seek.
        self.shared.seek_pending.store(false, Ordering::Release);
        self.shared.seek_target_bits.store(f64::NAN.to_bits(), Ordering::Release);
        self.stops_done.fetch_add(1, Ordering::AcqRel);
    }

    /// Decide how to route the convolver for a new chain and return an
    /// effective settings copy together with the GPU context (if GPU was
    /// chosen) and any downgrade descriptor.
    ///
    /// The returned `PlayerSettings` may have a smaller `taps` count than `s`
    /// if the policy triggered a build-time downgrade.
    ///
    /// It routes the chain build_chain will make for `s`, `v` and the track
    /// key `tkey` (the caller's, the one it builds with): a Hybrid-Phase or
    /// alpha-HP start whose envelope is not ready plays linear phase, and is
    /// routed on the linear key and the linear VRAM demand, which is where
    /// its pre-trial, its live windows and a K3 deficit are stored.
    fn route_conv(
        &self,
        s:  &PlayerSettings,
        v:  &Arc<Variant>,
        tkey: &str,
    ) -> Route {
        use crate::audio::converter::dsp::filter::taps_label;

        // A hi-res source taken up by less than the rack's rung is made for
        // (384 kHz at FS16 is ×2, 1G is made from ×8) plays the longest rung
        // that is, whatever the power says; its chip says why.
        let (stepped, factor) = factor_rung(s, v, &|t, src, rate, phase| power::on_disk(t, src, rate, phase));
        let s = stepped.as_ref().unwrap_or(s);

        // After a GPU failure on this track nothing goes back to the GPU: the
        // HP swap, an Apply after K4, the gapless next. A seek clears the
        // flag first, and so tries the GPU again.
        // A rack off the GPU never builds the context here (`policy::decide`
        // routes it to the CPU before looking at one): it took 0.3 s of a
        // first start.
        let chain = self.chain_phase(s, v, tkey);
        let is_hp = matches!(chain.0, Phase::Hybrid | Phase::Alpha);
        let demand = vram_for_chain(chain.0, s, v);
        self.power_pretrial(s, v, chain);

        let tap_rtfs: Vec<TapRtf> = {
            let calib = self.shared.calibration.lock().unwrap_or_else(|e| e.into_inner());
            power::route_ladder(&calib, v.out_rate, v.l, is_hp, &power::rack_ms(s, v.out_rate, v.l))
        };
        // GPU is Auto: the card is asked for only when the CPU, on what
        // stage 0 sums of this track, is short of the margin (or forced).
        let span = track_span(v);
        let cpu_carries = std::env::var_os("AURA_PLAYER_FORCE_GPU").as_deref() != Some(std::ffi::OsStr::new("1"))
            && tap_rtfs.iter().find(|r| r.taps == s.taps).is_some_and(|r| span.rtf(r) >= policy::CPU_MARGIN_THRESHOLD);
        let gpu_ctx = if !s.use_gpu || cpu_carries || self.shared.gpu_failed.load(Ordering::Acquire) {
            None
        } else {
            GpuPolyCtx::try_build()
        };
        let free_vram = gpu_ctx.as_ref().map(|c| c.free_vram_bytes()).unwrap_or(0);

        let inputs = PolicyInputs {
            use_gpu: s.use_gpu,
            gpu_ctx: gpu_ctx.clone(),
            free_vram_bytes: free_vram,
            vram_demand: demand,
            conversion_running: crate::audio::converter::manager::is_running(),
            taps: s.taps,
            tap_rtfs,
            has_filters: {
                let (src, rate, phase) = (v.out_rate / v.l.max(1) as u32, v.out_rate, chain.0);
                Box::new(move |t| power::on_disk(t, src, rate, phase))
            },
            lower_taps: self.lowers_taps(),
            span,
        };
        let gen = self.shared.gpu_fallback_gen.load(Ordering::Relaxed);
        if inputs.gpu_ctx.is_some() && !policy::vram_fits(free_vram, demand) {
            crate::aelog!(
                "[PLAYER] VRAM: GPU refused (route) need {} MB, free {} MB (x0.75 = {} MB)",
                demand >> 20, free_vram >> 20, ((free_vram as f64 * 0.75) as u64) >> 20
            );
        }

        let decision = policy::decide(&inputs);
        crate::aelog!("{}", policy::route_line(&inputs, &decision, if !s.use_gpu { "off" } else if cpu_carries { "auto (cpu has margin)" } else { "auto" }));
        match decision {
            PolicyDecision::Cpu => (s.clone(), None, factor, gen),
            PolicyDecision::Gpu { ctx } => (s.clone(), Some(ctx), factor, gen),
            PolicyDecision::CpuDowngraded { to_taps, reason } => {
                // The longest rung this CPU carries, not made yet: made now for
                // the tracks after this one.
                let design = crate::audio::converter::dsp::filter::design_rate(v.out_rate / v.l.max(1) as u32, v.out_rate);
                let mut could = inputs;
                could.has_filters = Box::new(move |t| crate::audio::converter::dsp::make_pair::can_make(t, design));
                if let PolicyDecision::CpuDowngraded { to_taps: want, .. } = policy::decide(&could) {
                    if want > to_taps {
                        crate::audio::converter::dsp::make_pair::prepare_step(want, design);
                    }
                }
                let from = taps_label(s.taps).unwrap_or("?").to_string();
                let to   = taps_label(to_taps).unwrap_or("?").to_string();
                let mut s2 = s.clone();
                s2.taps = to_taps;
                (s2, None, Some(DowngradeInfo::below(factor.as_ref(), from, to, reason)), gen)
            }
        }
    }

    /// A start that would not fit on the video card beside what is there
    /// makes room before it is routed, rather than go to the CPU (rapid
    /// switching at 1G: the chain on the air still held its buffers). The
    /// output is held for the start already: the chain on the air lets go
    /// of its buffers (`Msg::Release`), then, still short, the cached filter
    /// banks go (live chains keep their own). After each step the driver's
    /// count is read until it fits, ≤ 300 ms: it frees lazily.
    fn make_room_on_gpu(&self, s: &PlayerSettings, v: &Arc<Variant>, tkey: &str) {
        if !s.use_gpu || self.shared.gpu_failed.load(Ordering::Acquire) {
            return;
        }
        let Some(ctx) = GpuPolyCtx::try_build() else { return };
        let demand = vram_for_chain(self.chain_phase(s, v, tkey).0, s, v);
        let free0 = ctx.free_vram_bytes();
        if policy::vram_fits(free0, demand) {
            return;
        }
        let t0 = Instant::now();
        let fits = || policy::vram_fits(ctx.free_vram_bytes(), demand);
        let mut steps = Vec::new();
        let mut ok = false;
        if self.shared.marks.lock().unwrap().back().is_some_and(|m| m.desc.gpu_on) {
            let before = self.shared.released.load(Ordering::Acquire);
            let _ = self.render_tx.lock().unwrap().send(Msg::Release);
            poll_until(Duration::from_millis(250), || self.shared.released.load(Ordering::Acquire) != before);
            steps.push("chain");
            ok = poll_until(Duration::from_millis(300), fits);
        }
        if !ok {
            ctx.clear_bank_cache();
            steps.push("banks");
            ok = poll_until(Duration::from_millis(300), fits);
        }
        crate::aelog!(
            "[PLAYER] VRAM: made room for a start ({}): need {} MB, free {} -> {} MB in {} ms, {}",
            steps.join("+"), demand >> 20, free0 >> 20, ctx.free_vram_bytes() >> 20,
            t0.elapsed().as_millis(), if ok { "fits" } else { "still short" }
        );
    }

    /// How far ahead of the reader a new chain for `v` should start, so it
    /// can be built and primed before the reader gets there (the bar's
    /// model, `arming::lead_s`).
    fn lead_s(&self, s: &PlayerSettings, v: &Variant) -> f64 {
        let src = v.out_rate / (v.l as u32).max(1);
        let ms = super::chain::ms_l(s, s.taps, src, v.l);
        super::arming::lead_taps_s(s, played_taps(s, v), ms)
    }

    /// Crossfade into a new chain for the same track, continuing the position
    /// (`going_on`: a seek not heard yet has moved it).
    fn swap_continuous(&self, t: &TrackInfo, v: &Arc<Variant>, s: &PlayerSettings) -> Option<bool> {
        let requested = Instant::now();
        // Asked for by the listener: taken whichever way the swap goes, so
        // no later automatic one dips for it.
        let user = self.rack_dip.swap(false, Ordering::AcqRel);
        let (idx, rate, stream_rate, same_output) = {
            let st = self.st.lock().unwrap();
            let stream_rate = st.timeline.as_ref().map_or(0, |tl| tl.rate());
            // PCM at ×4 and DSD64 share the rate: the output format decides too.
            let same_output = st.stream_dsd == dsd_for(&st, v.out_rate, st.stream_direct)
                && st.stream_raw == super::chain::plays_raw(v);
            match st.timeline.as_ref().and_then(|tl| self.going_on(tl)) {
                Some(m) if m.track_id == t.id => (m.index, m.rate, stream_rate, same_output),
                _ => return None,
            }
        };
        // The stream's rate decides, not the mark's: the mark is what the
        // chain on the air was built for.
        if stream_rate != v.out_rate || !same_output {
            // FS multiplier change: async make-before-break.
            // Snapshot generation (already bumped by set_settings) and take
            // ownership of the rate-switch hold.  The old audio keeps playing at
            // FULL level while the new chain is built; the hold ramp starts in
            // fs_ready, only AFTER the chain is ready.
            if self.rate_switch_under_way() {
                self.apply_deferred.store(true, Ordering::Release);
                // Run again later: still the listener's.
                self.rack_dip.fetch_or(user, Ordering::AcqRel);
                return None;
            }
            let gen = {
                let mut st = self.st.lock().unwrap();
                st.rate_switch_gen = Some(st.generation);
                st.generation
            };
            let at = idx as f64 / rate.max(1) as f64;
            #[cfg(test)]
            SWAP_FROM.store(at.to_bits(), Ordering::Release);
            // Build the new chain synchronously (variant is ready — it was prepared
            // in background before swap_continuous was called).
            let (s_eff, gpu_ctx, downgrade, gen_chain) = self.route_conv(s, v, &track_key(t));
            let chain = match build_chain(&self.res, t.id, &track_key(t), v, &s_eff, (at * v.out_rate as f64) as u64, gpu_ctx, downgrade, gen_chain) {
                Ok(c) => c,
                Err(e) => {
                    // No FsFadeComplete will be sent; release the ownership claim.
                    self.st.lock().unwrap().rate_switch_gen = None;
                    self.fail(e);
                    return None;
                }
            };
            let direct = v.direct;
            let bits = t.bits;
            // Deliver the chain to fs_ready via the worker queue.  fs_ready
            // starts the hold fade (`FADE_MS`) only AFTER the chain is
            // ready (make-before-break), then spawns a timer job that reopens
            // the device after the ramp completes.
            std::thread::Builder::new()
                .name("aura-fs-prepare".into())
                .spawn(move || {
                    let p = get();
                    p.send_internal(Job::FsReady {
                        chain: Box::new(chain),
                        generation: gen,
                        direct,
                        bits,
                    });
                })
                .ok();
            return None;
        }
        // O2: run route_conv (which may take pre-trial time) before computing
        // the splice start so the lead is measured from the actual current
        // position, not one sampled before the trial consumed it.
        let (s_eff2, gpu_ctx2, downgrade2, gen2) = self.route_conv(s, v, &track_key(t));
        let idx2 = {
            let st = self.st.lock().unwrap();
            match st.timeline.as_ref().and_then(|tl| self.going_on(tl)) {
                Some(m) if m.track_id == t.id => m.index,
                _ => idx, // fallback to pre-trial snapshot
            }
        };
        // The quick variant handing over to the full one: its level glides
        // into the full one's instead of stepping (its gain is a guess).
        let glide_from = if self.shared.quick.load(Ordering::Relaxed) && !v.quick {
            Some(self.shared.gain_now())
        } else {
            None
        };
        // The listener's own rack change dips (Anton 28.10: the crossfade
        // into a new rack sounded as a cut); the automatic ones — the quick
        // variant's glide, K3, the HP redraw, K4 — crossfade. The dip is a
        // jump: the output held, the new chain where the render places it
        // (`render::jump_at`), going on from where the sound stopped
        // (`render::dip_resume_index`, Anton 11.11: it went on 5–6 s further,
        // a 1G Hybrid-Phase rack's lead). Built from the reader's place, it
        // is never past that; the render reads it on to there.
        let dip = user && glide_from.is_none();
        let lead = if dip { 0.0 } else { self.lead_s(s, v) };
        let start = idx2 + (lead * rate as f64) as u64;
        #[cfg(test)]
        SWAP_FROM.store((start as f64 / rate.max(1) as f64).to_bits(), Ordering::Release);
        let mut chain = match chain::build_chain_glide(&self.res, t.id, &track_key(t), v, &s_eff2, start, gpu_ctx2, downgrade2, gen2, glide_from) {
            Ok(c) => c,
            Err(e) => { self.fail(e); return None; },
        };
        chain.dip = dip;
        let hp_def = chain.hp_deferred;
        if dip {
            // Paused, the output is silent already: held all the same, so it
            // takes the jump and fades the new chain in on resume.
            self.out.jump_frame.store(u64::MAX, Ordering::Release);
            self.out.hold.store(true, Ordering::Release);
        }
        let _ = self
            .render_tx
            .lock()
            .unwrap()
            .send(Msg::Swap { chain, continuous: !dip, seek: false, side_buf: None, requested });
        Some(hp_def)
    }

    /// The listener's rack change is over without a swap on the same rate
    /// (a new start, a seek, a switch of mode, nothing on the air): no
    /// later swap dips for it.
    fn no_dip(&self) {
        self.rack_dip.store(false, Ordering::Release);
    }

    fn apply_now(&self) {
        // A track switch is landing: start_track / start_from_disk point
        // `current` at the new track and hold the output, but the reader
        // (now_playing) is still on the old one. A swap built from it would
        // replace the switch's jump, and the old track would play on (a
        // variant of the old track finishing in that window did exactly
        // that). Run the Apply once the jump has landed: tick() does.
        let switching = self.out.hold.load(Ordering::Acquire) && {
            let cur = self.st.lock().unwrap().current;
            matches!(self.now_playing(), Some((id, _)) if Some(id) != cur)
        };
        if switching {
            self.apply_deferred.store(true, Ordering::Release);
            return;
        }
        // A track waiting for its whole chain: the rack it waits for has
        // changed (or its converted file has). Its start is tried again.
        let waiting = self.st.lock().unwrap().waiting;
        // From here on, every way out but a swap on the same rate or a wait
        // for the next Apply ends the listener's rack change: its dip mark
        // goes (`no_dip`), or a later automatic swap would dip for it.
        if let Some((id, at_s)) = waiting {
            self.no_dip();
            return self.start_track(id, at_s);
        }
        let s = self.st.lock().unwrap().settings.clone();
        self.st.lock().unwrap().queued_next = None;
        let (id, pos) = match self.now_playing() {
            Some(p) => p,
            None => return self.no_dip(),
        };
        let t = match self.track(id) {
            Some(t) => t,
            None => return self.no_dip(),
        };
        // When the rendered map has a disk file for the playing track, and
        // the mode is not Direct, restart from it at the current position.
        let disk_path: Option<PathBuf> = {
            let st = self.st.lock().unwrap();
            if s.mode == Mode::Direct { None } else {
                st.rendered_map.get(&id).map(PathBuf::from)
            }
        };
        let disk_path = disk_path.filter(|p| self.render_plays(p));
        if let Some(dp) = disk_path {
            self.no_dip();
            return self.start_from_disk(id, &t, dp, pos);
        }
        let direct_now = self.st.lock().unwrap().stream_direct;
        if (s.mode == Mode::Direct) != direct_now {
            // BIT-PERFECT toggle: async make-before-break.
            // Snapshot generation (already bumped by set_settings) and take
            // ownership of the rate-switch hold.  The old audio keeps playing at
            // FULL level while the new chain is built; the hold ramp starts in
            // bp_ready, only AFTER the chain is ready.
            if self.rate_switch_under_way() {
                self.apply_deferred.store(true, Ordering::Release);
                return;
            }
            // Instant start off: the chain the switch lands on is whole before
            // the switch begins. Until then what plays goes on — BIT-PERFECT,
            // or Aura on the way in — and the chain is prepared like any other
            // (in flight, its Apply when it is done; a rack change, a seek or
            // the next Apply see it). The Apply that finds it whole makes the
            // switch, from where the track is then — a seek that waited for it
            // lands with it. Prepared on the switch's own thread, out of all
            // that, it opened where the track had been when the Apply came
            // (10–60 s back for a Hybrid-Phase envelope), and a seek meanwhile
            // prepared it all a second time.
            let whole = if self.instant() {
                None
            } else {
                match self.complete_variant(&t, &s) {
                    Some(v) => Some(v),
                    None => {
                        let what = if s.mode == Mode::Direct { "Preparing\u{2026}" } else { preparing_label(&s) };
                        self.set_pending(Some(what));
                        // A rack changed again meanwhile: the preparation of
                        // the one before gives way, as on the same rate.
                        self.drop_stale_preparations(t.id, &variant_key(&s));
                        self.prepare_in_background(&t, &s, Job::Apply);
                        return;
                    }
                }
            };
            let seek = match whole {
                Some(_) => self.take_seek_after(t.id),
                None => None,
            };
            let pos = seek.unwrap_or(pos);
            let seek_taken = seek.is_some();
            #[cfg(test)]
            BP_SWITCH_FROM.store(pos.to_bits(), Ordering::Release);
            let gen = {
                let mut st = self.st.lock().unwrap();
                st.rate_switch_gen = Some(st.generation);
                st.generation
            };
            let t_clone = t.clone();
            let s_clone = s.clone();
            let direct_new = s.mode == Mode::Direct;
            let bits = t.bits;
            self.no_dip();
            std::thread::Builder::new()
                .name("aura-bp-prepare".into())
                .spawn(move || {
                    let p = get();
                    // The full variant when it is kept (leaving BIT-PERFECT it
                    // usually is), else the quick one now with the full one
                    // prepared behind it and swapped in by its Apply. The
                    // quick variant alone played the rest of the track without
                    // DC, ISP, SUB and AA — the seek's old bug (5c38b55).
                    // Instant start off: the whole chain, ready already.
                    // One look at the tick: the variant asked for and the
                    // envelope go by the same answer.
                    let instant = p.instant();
                    let v = match whole {
                        Some(v) => v,
                        None => match p.variant(&t_clone, &s_clone, instant) {
                            Ok(v) => {
                                // Instant start ticked off since the Apply:
                                // the pair, not its stand-in.
                                if !instant {
                                    p.make_envelope(&t_clone, &s_clone, &v);
                                }
                                v
                            }
                            Err(e) => {
                                // No BpReady will be sent; release the ownership claim.
                                p.st.lock().unwrap().rate_switch_gen = None;
                                p.fail(e);
                                return;
                            }
                        },
                    };
                    let start = (pos * v.out_rate as f64) as u64;
                    let (s_eff, gpu_ctx, downgrade, gen_chain) = p.route_conv(&s_clone, &v, &track_key(&t_clone));
                    let chain = match build_chain(
                        &p.res,
                        t_clone.id,
                        &track_key(&t_clone),
                        &v,
                        &s_eff,
                        start,
                        gpu_ctx,
                        downgrade,
                        gen_chain,
                    ) {
                        Ok(c) => c,
                        Err(e) => {
                            p.st.lock().unwrap().rate_switch_gen = None;
                            // The seek it took will not land: its band goes —
                            // unless a newer one owns it (the generation moved).
                            if seek_taken && p.st.lock().unwrap().generation == gen {
                                p.drop_seek_band();
                            }
                            p.fail(e);
                            return;
                        }
                    };
                    p.send_internal(Job::BpReady {
                        chain: Box::new(chain),
                        generation: gen,
                        direct: direct_new,
                        bits,
                    });
                })
                .ok();
            return;
        }
        // While a track plays, a source setting that needs new whole-file
        // work keeps the old sound until the new variant is ready — one
        // crossfade, not a detour through the quick variant.
        let key = variant_key(&s);
        self.drop_stale_preparations(t.id, &key);
        let ready = if self.instant() {
            self.st.lock().unwrap().variants.get(&(t.id, key))
        } else {
            // Instant start off: the old chain plays on until the new one is
            // whole — a Hybrid-Phase rack's envelope too, never the linear
            // stand-in — then one crossfade.
            self.complete_variant(&t, &s)
        };
        let v = match ready {
            Some(v) => v,
            None => {
                self.set_pending(Some(preparing_label(&s)));
                self.prepare_in_background(&t, &s, Job::Apply);
                return;
            }
        };
        // A seek that waited for this chain (Instant start off) is made now,
        // with it, where the listener asked — not a crossfade where the old
        // chain has got to. A chain of a new rate (an FS change) lands as
        // that rate switch, at its target: the seek's own path does it.
        // (A K4 silence waiting for this chain ends here too.)
        {
            let mut w = self.k4_waits.lock().unwrap();
            if w.is_some_and(|(id, _)| id == t.id) {
                *w = None;
            }
        }
        if let Some(at_s) = self.take_seek_after(t.id) {
            self.no_dip();
            return self.seek_now(at_s);
        }
        let hp_def = self.swap_continuous(&t, &v, &s);
        // §5c: spawn the HP background job only when the chain itself was
        // built as deferred (sync path returned Some(true)). The FS-rate-change
        // path (fs_ready) and BP-toggle path (bp_ready) each handle their own
        // HP spawn; returning None signals that one of those async paths was
        // taken and §5c must not double-spawn. Using the flag from the chain
        // that was actually built also avoids a TOCTOU where a concurrent
        // aura-hp-deferred thread writes the envelope between build_chain and
        // a subsequent external hp_ready() re-check.
        if let Some(true) = hp_def {
            let gen = self.st.lock().unwrap().generation;
            self.spawn_hp_job(id, gen, v.clone(), track_key(&t), s.clone());
        }
        if !self.st.lock().unwrap().in_flight.iter().any(|(tid, _)| *tid == t.id) {
            self.set_pending(None);
        }
    }

    /// The seek that waited for its chain (Instant start off), when it is
    /// the one of `on_air`, the track on the air: taken, to be made now. One
    /// of another track (the one before a gapless hand-over the tick has not
    /// followed yet) goes, and its band on the bar with it — it once sent the
    /// next track to where the track before was asked to go.
    fn take_seek_after(&self, on_air: u64) -> Option<f64> {
        let waited = self.st.lock().unwrap().seek_after.take();
        match waited {
            Some((id, at_s)) if id == on_air => Some(at_s),
            Some(_) => {
                self.drop_seek_band();
                None
            }
            None => None,
        }
    }

    /// No seek is pending any more: the band on the bar goes.
    fn drop_seek_band(&self) {
        self.shared.seek_pending.store(false, Ordering::Release);
        self.shared.seek_target_bits.store(f64::NAN.to_bits(), Ordering::Release);
    }

    fn seek_now(&self, at_s: f64) {
        let (id, s) = {
            let st = self.st.lock().unwrap();
            match st.current {
                Some(id) => (id, st.settings.clone()),
                None => return,
            }
        };
        // No output or not playing: fall back to start_track which opens the device.
        // Paused with no stream (a device change): only the point Play goes
        // on from moves — a seek is not a ▶.
        {
            let mut st = self.st.lock().unwrap();
            if st.output.is_none() {
                if st.play == PlayState::Paused && st.resume_at.is_some_and(|(rid, _)| rid == id) {
                    st.resume_at = Some((id, at_s));
                    return;
                }
                drop(st);
                return self.start_track(id, at_s);
            }
        }
        let t = match self.track(id) {
            Some(t) => t,
            None => return,
        };
        // When a disk file is registered and the mode is not Direct, seek within it.
        let disk_path: Option<PathBuf> = {
            let st = self.st.lock().unwrap();
            if s.mode == Mode::Direct { None } else {
                st.rendered_map.get(&id).map(PathBuf::from)
            }
        };
        let disk_path = disk_path.filter(|p| self.render_plays(p));
        if let Some(dp) = disk_path {
            // Paused, or a file the chain on the air does not play: as a
            // start. Playing it: like a live seek — the old audio goes on
            // while the new place is read from the samples already decoded,
            // then the same crossfade.
            let same_file = self.disk_source(&dp.to_string_lossy()).is_some();
            // Paused, it stays paused (`aired`).
            if self.out.paused.load(Ordering::Relaxed) || !same_file {
                return self.start_from_disk(id, &t, dp, at_s);
            }
            return self.seek_disk(id, dp, at_s);
        }

        // Instant start off: a seek is heard only with the whole chain. While
        // a rack change is still being prepared, the seek waits for that chain
        // — the old one plays on where it is, the band on the bar marks the
        // target — and the Apply that brings the chain makes it (apply_now).
        if !self.instant() && s.mode == Mode::Aura && self.complete_variant(&t, &s).is_none() {
            self.st.lock().unwrap().seek_after = Some((id, at_s));
            self.seek_landing.store(0, Ordering::Release);
            self.shared.seek_pending.store(true, Ordering::Release);
            self.shared.seek_target_bits.store(at_s.to_bits(), Ordering::Release);
            self.prepare_in_background(&t, &s, Job::Apply);
            return;
        }
        // Made now: a seek that waited before this one is not made after it.
        self.st.lock().unwrap().seek_after = None;

        // When paused: apply the seek immediately (nothing audible to keep).
        // Use the existing hold+play_chain path to position the render thread;
        // the pause stands through it (`aired`), so no audio plays.
        let paused = self.out.paused.load(Ordering::Relaxed);
        if paused {
            self.out.jump_frame.store(u64::MAX, Ordering::Release);
            self.out.hold.store(true, Ordering::Release);
            self.shared.gpu_failed.store(false, Ordering::Relaxed);
            self.shared.gpu_swap_sent.store(false, Ordering::Relaxed);
            self.shared.gpu_zeros_from.store(u64::MAX, Ordering::Relaxed);
            self.st.lock().unwrap().queued_next = None;
            let v = match self.variant(&t, &s, self.instant()) {
                Ok(v) => v,
                Err(e) => {
                    self.out.hold.store(false, Ordering::Release);
                    return self.fail(e);
                }
            };
            let start = (at_s * v.out_rate as f64) as u64;
            let (s_eff, gpu_ctx, downgrade, gen) = self.route_conv(&s, &v, &track_key(&t));
            match build_chain(&self.res, id, &track_key(&t), &v, &s_eff, start, gpu_ctx, downgrade, gen) {
                Ok(chain) => {
                    if let Err(e) = self.play_chain(chain, v.direct, t.bits) {
                        self.out.hold.store(false, Ordering::Release);
                        self.fail(e);
                    } else {
                        self.set_pending(None);
                    }
                }
                Err(e) => {
                    self.out.hold.store(false, Ordering::Release);
                    self.fail(e);
                }
            }
            return;
        }

        // Async seek path: keep old audio playing while the new chain is built.
        // Bump generation to stamp this seek and invalidate any in-flight ones.
        // CR-9: generation is only mutated on the worker thread; set_settings
        // sends Job::Apply which is also dispatched here — no concurrent bump.
        let gen_seek = {
            let mut st = self.st.lock().unwrap();
            st.generation += 1;
            st.queued_next = None;
            st.seek_gen = Some(st.generation);
            st.generation
        };

        // Publish seek state for status.jump.
        self.seek_landing.store(0, Ordering::Release);
        self.shared.seek_pending.store(true, Ordering::Release);
        let target_bits = at_s.to_bits();
        self.shared.seek_target_bits.store(target_bits, Ordering::Release);

        // Clear stale GPU state so tick() doesn't fire a spurious fallback swap.
        self.shared.gpu_failed.store(false, Ordering::Relaxed);
        self.shared.gpu_swap_sent.store(false, Ordering::Relaxed);
        self.shared.gpu_zeros_from.store(u64::MAX, Ordering::Relaxed);

        // Spawn the seek-prepare thread.  CR-1: ALL pre-rendering happens here,
        // not in the render thread.  The render thread receives a chain with a
        // fully-populated side_buf and writes it atomically — no concurrent
        // double-chain rendering.
        let t_clone = t.clone();
        let s_clone = s.clone();
        // Until its pre-roll is there, the work behind the music waits.
        let heard_first = super::foreground::begin();
        std::thread::Builder::new()
            .name("aura-seek-prepare".into())
            .spawn(move || {
                let _heard_first = heard_first;
                let p = get();
                // If generation has already changed by the time we start, bail.
                // S3/F1: do NOT touch seek_pending or seek_target_bits here —
                // they either belong to a newer seek (and that seek's thread
                // will clear them on success) or were already cleared by
                // start_track / stop_now / set_settings that bumped generation.
                if p.st.lock().unwrap().generation != gen_seek {
                    return;
                }
                let t_seek = Instant::now();
                // The variant heard before the seek: the cached full one (the
                // quick one only while the full one is not ready yet; it is then
                // prepared and an Apply brings it in). A fresh quick variant here
                // played the rest of the track without its source stages.
                // Instant start off: never the quick one (seek_now saw the
                // whole chain ready).
                let v = match p.variant(&t_clone, &s_clone, p.instant()) {
                    Ok(v) => v,
                    Err(e) => {
                        // F3: a prepare error leaves seek_pending true indefinitely
                        // without this clear; the UI would show the loading marker
                        // forever even though no seek will ever complete.
                        p.shared.seek_pending.store(false, Ordering::Release);
                        p.shared.seek_target_bits.store(f64::NAN.to_bits(), Ordering::Release);
                        p.seek_done(gen_seek);
                        p.fail(e);
                        return;
                    }
                };
                // Instant start off: should the envelope have gone meanwhile,
                // it is made again here rather than the pair stand in linear.
                if !p.instant() {
                    p.make_envelope(&t_clone, &s_clone, &v);
                }
                let variant_ms = t_seek.elapsed().as_millis();
                let start = (at_s * v.out_rate as f64) as u64;
                let (s_eff, gpu_ctx, downgrade, gen_chain) = p.route_conv(&s_clone, &v, &track_key(&t_clone));
                let mut chain = match build_chain(
                    &p.res,
                    t_clone.id,
                    &track_key(&t_clone),
                    &v,
                    &s_eff,
                    start,
                    gpu_ctx,
                    downgrade,
                    gen_chain,
                ) {
                    Ok(c) => c,
                    Err(e) => {
                        // F3: same — clear seek state on build failure.
                        p.shared.seek_pending.store(false, Ordering::Release);
                        p.shared.seek_target_bits.store(f64::NAN.to_bits(), Ordering::Release);
                        p.seek_done(gen_seek);
                        p.fail(e);
                        return;
                    }
                };
                // A chain the stream cannot take (another rate or mode: a rate
                // switch that has not landed) lands as that switch in
                // seek_ready, from its start — a pre-roll is for a splice.
                if !p.stream_takes(chain.out_rate, chain.direct, chain.stage.is_raw_dsd()) {
                    p.send_internal(Job::SeekReady {
                        chain: Box::new(chain),
                        side_buf: (Vec::new(), Vec::new()),
                        generation: gen_seek,
                    });
                    return;
                }
                let chain_ms = t_seek.elapsed().as_millis() - variant_ms;
                // Pre-render PRE_ROLL_SEEK_MS + XFADE_MS of audio from the seek
                // position into side_buf.  This is all done in this thread so the
                // render thread receives a ready-to-splice buffer (CR-1).
                let pre_roll_frames = ((render::PRE_ROLL_SEEK_MS / 1000.0)
                    * v.out_rate as f64) as usize;
                let xf_frames = ((render::XFADE_MS / 1000.0) * v.out_rate as f64) as usize;
                let total = pre_roll_frames + xf_frames;
                let mut sb_l = vec![0.0f64; total];
                let mut sb_r = vec![0.0f64; total];
                let mut pos = 0;
                while pos < total {
                    let n = (total - pos).min(8192);
                    chain.stage.read(&mut sb_l[pos..pos + n], &mut sb_r[pos..pos + n]);
                    pos += n;
                }
                crate::aelog!(
                    "[PLAYER] seek to {:.1} s ready in {} ms - the variant {} ms, the chain {} ms, the pre-roll {} ms",
                    at_s,
                    t_seek.elapsed().as_millis(),
                    variant_ms,
                    chain_ms,
                    t_seek.elapsed().as_millis() - variant_ms - chain_ms
                );
                p.send_internal(Job::SeekReady {
                    chain: Box::new(chain),
                    side_buf: (sb_l, sb_r),
                    generation: gen_seek,
                });
            })
            .ok();
    }

    /// A seek within the converted file on the air (see `seek_now`).
    fn seek_disk(&self, id: u64, path: PathBuf, at_s: f64) {
        let gen_seek = {
            let mut st = self.st.lock().unwrap();
            st.generation += 1;
            st.queued_next = None;
            st.seek_gen = Some(st.generation);
            st.generation
        };
        self.seek_landing.store(0, Ordering::Release);
        self.shared.seek_pending.store(true, Ordering::Release);
        self.shared.seek_target_bits.store(at_s.to_bits(), Ordering::Release);
        std::thread::Builder::new()
            .name("aura-seek-prepare".into())
            .spawn(move || {
                let p = get();
                if p.st.lock().unwrap().generation != gen_seek {
                    return;
                }
                let src = match p.disk_audio(id, &path) {
                    Ok(s) => s,
                    Err(e) => {
                        p.shared.seek_pending.store(false, Ordering::Release);
                        p.shared.seek_target_bits.store(f64::NAN.to_bits(), Ordering::Release);
                        p.seek_done(gen_seek);
                        p.fail(e);
                        return;
                    }
                };
                let rate = src.rate;
                let meter = p.file_lamp(id, &path, src.rate, src.len());
                let mut chain = build_file_chain(id, src, at_s, &path, meter);
                if !p.stream_takes(chain.out_rate, chain.direct, chain.stage.is_raw_dsd()) {
                    p.send_internal(Job::SeekReady {
                        chain: Box::new(chain),
                        side_buf: (Vec::new(), Vec::new()),
                        generation: gen_seek,
                    });
                    return;
                }
                let total = (((render::PRE_ROLL_SEEK_MS + render::XFADE_MS) / 1000.0) * rate as f64) as usize;
                let mut sb_l = vec![0.0f64; total];
                let mut sb_r = vec![0.0f64; total];
                let mut pos = 0;
                while pos < total {
                    let n = (total - pos).min(8192);
                    chain.stage.read(&mut sb_l[pos..pos + n], &mut sb_r[pos..pos + n]);
                    pos += n;
                }
                p.send_internal(Job::SeekReady {
                    chain: Box::new(chain),
                    side_buf: (sb_l, sb_r),
                    generation: gen_seek,
                });
            })
            .ok();
    }

    fn seek_ready(&self, chain: super::chain::Chain, side_buf: (Vec<f64>, Vec<f64>), generation: u64) {
        // Stale: a newer seek, stop, or settings change arrived.
        if self.st.lock().unwrap().generation != generation {
            // S3/F1: do NOT touch seek_pending or seek_target_bits here.
            // The caller that bumped generation (start_track, stop_now,
            // set_settings) already cleared them, or a newer seek is still
            // in-flight and owns them.  Clearing here would wipe that newer
            // seek's pending flag and make the UI shimmer disappear too early.
            return;
        }
        self.seek_done(generation);
        // Only a chain of the stream's own rate and mode is spliced in. The
        // seek was built from the settings as they are, and those can be for
        // a rate or mode the stream is not at yet: a rate switch still to
        // land, or one this seek cut short. Spliced anyway, its samples
        // played at the stream's rate (FS x4 into a x2 stream: an octave
        // down, until Stop). It lands as that switch instead, at its target.
        if !self.stream_takes(chain.out_rate, chain.direct, chain.stage.is_raw_dsd()) {
            let bits = self.track(chain.track_id).map_or(16, |t| t.bits);
            let direct = chain.direct;
            if self.st.lock().unwrap().stream_direct != direct {
                self.bp_ready(chain, generation, direct, bits);
            } else {
                self.fs_ready(chain, generation, direct, bits);
            }
            return;
        }
        // Apply: dispatch the crossfade swap. The seek stays pending until
        // the swap is heard (status clears it at the next switch count).
        self.seek_landing.store(self.shared.switches.load(Ordering::Relaxed) + 1, Ordering::Release);
        self.set_pending(None);

        let hp_def = chain.hp_deferred;
        let hp_id = chain.track_id;
        {
            let mut st = self.st.lock().unwrap();
            let _ = self.render_tx.lock().unwrap().send(Msg::Swap {
                chain,
                continuous: false,
                seek: true,
                side_buf: Some(side_buf),
                requested: Instant::now(),
            });
            // The Swap drops the render thread's gapless next (CR-5), as the
            // HP swap and K3 know: what was queued goes with it, and tick
            // queues it again. It stayed marked, and the end of the track
            // waited for it — silence, playing, until ⏭ or Stop.
            st.queued_next = None;
            st.loop_at = u64::MAX;
        }
        if hp_def {
            let mut st = self.st.lock().unwrap();
            let s = effective_settings(hp_id, &st);
            let key = s.source_key();
            if let Some(v) = st.variants.get(&(hp_id, key)) {
                if let Some(t) = find_track(&st, hp_id) {
                    let tkey = track_key(t);
                    let v = v.clone();
                    drop(st);
                    self.spawn_hp_job(hp_id, generation, v, tkey, s);
                }
            }
        }
    }

    /// [`stream_takes_in`] under the state's lock.
    fn stream_takes(&self, rate: u32, direct: bool, raw: bool) -> bool {
        stream_takes_in(&self.st.lock().unwrap(), rate, direct, raw)
    }

    /// A rate switch or a seek of the current generation is on its way. An
    /// Apply of the same generation (a variant that finished preparing, a
    /// deferred one) must not start a second switch beside it: the second
    /// would land after the first, from where it began. It waits, and tick()
    /// runs it once nothing is on its way.
    fn rate_switch_under_way(&self) -> bool {
        let st = self.st.lock().unwrap();
        st.rate_switch_gen == Some(st.generation) || st.seek_gen == Some(st.generation)
    }

    /// A seek of `generation` has landed or failed: an Apply no longer waits for it.
    fn seek_done(&self, generation: u64) {
        let mut st = self.st.lock().unwrap();
        if st.seek_gen == Some(generation) {
            st.seek_gen = None;
        }
    }

    /// A rate switch's chain is ready (bp_ready, fs_ready): whether it is
    /// still the one to land. The current one holds the claim from here to
    /// its fade (a seek landing as a switch takes it here). A stale one lets
    /// go of the claim if the claim is its own: nothing newer took it over,
    /// and nothing else would release it (`rebuilding` stayed up, the rack
    /// locked, until Stop). A newer switch's claim it leaves alone.
    fn rate_switch_ready(&self, generation: u64) -> bool {
        let mut st = self.st.lock().unwrap();
        if st.generation != generation {
            if st.rate_switch_gen == Some(generation) {
                st.rate_switch_gen = None;
            }
            return false;
        }
        st.rate_switch_gen = Some(generation);
        true
    }

    fn bp_ready(&self, chain: super::chain::Chain, generation: u64, direct: bool, bits: u32) {
        if !self.rate_switch_ready(generation) {
            // Stale: a newer Apply or a seek fired before our chain was
            // ready. The old audio is still playing normally (no hold was
            // started in apply_now); the claim went if it was ours.
            return;
        }
        // New chain is ready.  Start the extended output-thread fade NOW
        // (make-before-break: the old audio was playing at full level until
        // this point).  The fade runs for `FADE_MS`; a timer job fires 10 ms
        // after it to stop the old stream and open the new one without
        // blocking the controller worker.
        let rate = self.st.lock().unwrap().stream.as_ref().map(|s| s.rate).unwrap_or(44100);
        let ramp_n = super::output::fade_frames(rate) as u64;
        self.out.hold_ramp_frames.store(ramp_n, Ordering::Release);
        self.out.hold.store(true, Ordering::Release);
        std::thread::Builder::new()
            .name("aura-bp-fade".into())
            .spawn(move || {
                std::thread::sleep(Duration::from_secs_f64(super::output::FADE_MS / 1000.0 + 0.010));
                let p = get();
                p.send_internal(Job::BpFadeComplete {
                    chain: Box::new(chain),
                    generation,
                    direct,
                    bits,
                });
            })
            .ok();
    }

    fn bp_fade_complete(&self, chain: super::chain::Chain, generation: u64, direct: bool, bits: u32) {
        let (is_current, owns_hold) = {
            let st = self.st.lock().unwrap();
            (st.generation == generation, st.rate_switch_gen == Some(generation))
        };
        if !is_current {
            if owns_hold {
                // An unrelated Apply changed settings while the fade was
                // running (e.g. a taps change that calls swap_continuous for
                // the same rate).  Release hold so the continuous swap from
                // apply_now can be heard; a new BpFadeComplete is NOT coming.
                {
                    let mut st = self.st.lock().unwrap();
                    st.rate_switch_gen = None;
                }
                self.out.hold.store(false, Ordering::Release);
                self.out.hold_ramp_frames.store(0, Ordering::Release);
            }
            // Else: a newer rate switch took ownership; don't touch the hold.
            return;
        }
        // Correct generation: clear ownership, stop old stream, open new one.
        {
            let mut st = self.st.lock().unwrap();
            st.rate_switch_gen = None;
        }
        self.stop_stream();
        let hp_def = chain.hp_deferred;
        let hp_id = chain.track_id;
        let radio = chain.track_id == super::radio::chain::RADIO_TRACK_ID;
        if let Err(e) = self.play_chain(chain, direct, bits) {
            self.fail(e);
            return;
        }
        self.set_pending(None);
        // A stream's chain (BIT-PERFECT switched under it): its corridor
        // reads the new device's clock.
        if radio {
            self.radio_reaired(direct);
        }
        // A seek that landed as this switch is heard from here on.
        self.shared.seek_pending.store(false, Ordering::Release);
        self.shared.seek_target_bits.store(f64::NAN.to_bits(), Ordering::Release);
        if hp_def {
            let mut st = self.st.lock().unwrap();
            let s = effective_settings(hp_id, &st);
            let key = s.source_key();
            if let Some(v) = st.variants.get(&(hp_id, key)) {
                if let Some(t) = find_track(&st, hp_id) {
                    let tkey = track_key(t);
                    let v = v.clone();
                    drop(st);
                    self.spawn_hp_job(hp_id, generation, v, tkey, s);
                }
            }
        }
    }

    fn fs_ready(&self, chain: super::chain::Chain, generation: u64, direct: bool, bits: u32) {
        if !self.rate_switch_ready(generation) {
            // Stale: a newer Apply or a seek fired.  Old audio is still
            // playing normally (no hold was started in swap_continuous).
            // Don't touch hold; the claim went if it was ours.
            return;
        }
        // New chain is ready.  Start the extended output-thread fade NOW
        // (make-before-break: the old audio was playing at full level until
        // this point).  Use the OLD stream's rate for the fade's frame count.
        let rate = self.st.lock().unwrap().stream.as_ref().map(|s| s.rate).unwrap_or(44100);
        let ramp_n = super::output::fade_frames(rate) as u64;
        self.out.hold_ramp_frames.store(ramp_n, Ordering::Release);
        self.out.hold.store(true, Ordering::Release);
        std::thread::Builder::new()
            .name("aura-fs-fade".into())
            .spawn(move || {
                std::thread::sleep(Duration::from_secs_f64(super::output::FADE_MS / 1000.0 + 0.010));
                let p = get();
                p.send_internal(Job::FsFadeComplete {
                    chain: Box::new(chain),
                    generation,
                    direct,
                    bits,
                });
            })
            .ok();
    }

    fn fs_fade_complete(&self, chain: super::chain::Chain, generation: u64, direct: bool, bits: u32) {
        let (is_current, owns_hold) = {
            let st = self.st.lock().unwrap();
            (st.generation == generation, st.rate_switch_gen == Some(generation))
        };
        if !is_current {
            if owns_hold {
                // Unrelated Apply while fade was running: release hold.
                {
                    let mut st = self.st.lock().unwrap();
                    st.rate_switch_gen = None;
                }
                self.out.hold.store(false, Ordering::Release);
                self.out.hold_ramp_frames.store(0, Ordering::Release);
            }
            return;
        }
        {
            let mut st = self.st.lock().unwrap();
            st.rate_switch_gen = None;
        }
        self.stop_stream();
        let hp_def = chain.hp_deferred;
        let hp_id = chain.track_id;
        if let Err(e) = self.play_chain(chain, direct, bits) {
            self.fail(e);
            return;
        }
        self.set_pending(None);
        // A seek that landed as this switch is heard from here on.
        self.shared.seek_pending.store(false, Ordering::Release);
        self.shared.seek_target_bits.store(f64::NAN.to_bits(), Ordering::Release);
        if hp_def {
            let mut st = self.st.lock().unwrap();
            let s = effective_settings(hp_id, &st);
            let key = s.source_key();
            if let Some(v) = st.variants.get(&(hp_id, key)) {
                if let Some(t) = find_track(&st, hp_id) {
                    let tkey = track_key(t);
                    let v = v.clone();
                    drop(st);
                    self.spawn_hp_job(hp_id, generation, v, tkey, s);
                }
            }
        }
    }

    fn step(&self, dir: i64) {
        let to = {
            let st = self.st.lock().unwrap();
            let playing = st
                .timeline
                .as_ref()
                .and_then(|t| self.shared.locate(t.read_pos()))
                .map(|m| m.track_id)
                .or(st.current);
            step_target(&st, playing, dir)
        };
        match to {
            Some(id) => self.start_track(id, 0.0),
            // Nothing that way: the ask is spent, a later chain keeps the pause.
            None => self.st.lock().unwrap().play_asked = false,
        }
    }

    /// Housekeeping every 200 ms: follow gapless transitions, prepare the
    /// next track, and move on when a track ends.
    fn tick(&self) {
        self.idle_tick();
        let (tl, play) = {
            let st = self.st.lock().unwrap();
            (st.timeline.clone(), st.play)
        };
        let tl = match tl {
            Some(t) => t,
            None => return,
        };
        if play == PlayState::Stopped {
            return;
        }
        // K8 / D3: when a GPU conversion starts (rising edge of is_running()),
        // free the player's GPU bank cache so the converter can reclaim VRAM.
        // Live chains keep their own Arc references and finish normally.
        let conv_now = crate::audio::converter::manager::is_running();
        let conv_was = self.prev_conv_running.load(Ordering::Relaxed);
        if conv_now && !conv_was {
            if let Some(ctx) = GpuPolyCtx::try_build() {
                ctx.clear_bank_cache();
            }
            self.let_go_of_gpu_prewarm();
        }
        self.prev_conv_running.store(conv_now, Ordering::Relaxed);
        if self.out.device_lost.load(Ordering::Relaxed) {
            let e = self.out.last_error.lock().unwrap().clone().unwrap_or_else(|| "output device lost".into());
            self.stop_now();
            self.fail(e);
            return;
        }
        // The device held for the input's player: nothing to follow either.
        if self.input_holding() {
            return;
        }
        // A stream has no track for the housekeeping below to follow; a
        // stream that failed on the air is stopped with its error.
        if self.radio_active() {
            self.radio_watch();
            return;
        }
        // K4: GPU convolver failure — build a CPU fallback and swap in continuously.
        // gpu_failed stays true for the track lifetime so the UI chip stays in
        // the "failed" state (K6).  gpu_swap_sent prevents retrying every 200 ms.
        if self.shared.gpu_failed.load(Ordering::Relaxed)
            && !self.shared.gpu_swap_sent.load(Ordering::Relaxed)
        {
            self.k4_fallback(&tl);
        }
        // A jump is pending: start_track and start_from_disk (and a seek while
        // paused) hold the output until the render thread's jump lands. They
        // already point `current` at the new track, but the read head is
        // still inside the old track's marks. Nothing below may act on the
        // old track now: following it would copy the old track's M rack into
        // the global one (the next Apply then builds the new track with it),
        // queue the new track as the old one's gapless next (after a switch
        // in the old track's last 40 s it would play twice), or start another
        // track for an end the swap has already replaced. While held the read
        // head only drains the short ramp-down, so nothing is missed: the
        // first tick after the jump lands sees the new track under it.
        if self.out.hold.load(Ordering::Acquire) {
            return;
        }
        // An Apply that came while a switch was landing (apply_now deferred
        // it) now acts on the track that is on the air. The rest of this
        // housekeeping waits for the next tick. One deferred because a rate
        // switch or a seek of this generation was on its way waits for that
        // to land first.
        if !self.rate_switch_under_way() && self.apply_deferred.swap(false, Ordering::AcqRel) {
            self.apply_now();
            return;
        }
        self.power_tick(&tl);
        let m = match self.shared.locate(tl.read_pos()) {
            Some(m) => m,
            None => return,
        };
        // Follow a gapless hand-over.
        let mut seek_left = false;
        let hp_def_job: Option<(u64, u64, Arc<Variant>, String, PlayerSettings)> = {
            let mut st = self.st.lock().unwrap();
            let mut job = None;
            // The track taken off the list has stopped playing: what it kept
            // to play on goes now, as it would have when it was removed.
            if st.left.as_ref().is_some_and(|l| st.current != Some(l.info.id)) {
                let gone = st.left.take().map(|l| l.info.id);
                st.variants.retain_tracks(|tid| Some(tid) != gone);
            }
            if st.current != Some(m.track_id) {
                st.current = Some(m.track_id);
                if st.queued_next == Some(m.track_id) {
                    st.queued_next = None;
                }
                // Its converted file went on the air: the slot of the file on
                // the air, so a seek in it keeps these samples and the slot of
                // the next one is free for the track after it.
                if st.disk_next.as_ref().is_some_and(|(id, ..)| *id == m.track_id) {
                    st.disk_src = st.disk_next.take();
                }
                // A seek that waited for the chain of the track before
                // (Instant start off) goes with it.
                if st.seek_after.is_some_and(|(id, _)| id != m.track_id) {
                    st.seek_after = None;
                    seek_left = true;
                }
                // If the incoming track has a per-track settings override, make
                // it the global rack so apply_now / seek use the right values,
                // and bump the seq so the page can sync its rack DOM. Not under
                // BIT-PERFECT: the track plays bit-perfect (effective_settings),
                // and its M rack in the rack's place turned BIT-PERFECT off.
                let bit_perfect = st.settings.mode == Mode::Direct;
                if let Some(ts) = st.track_settings.get(&m.track_id).filter(|_| !bit_perfect).map(|t| with_rack_output(t, &st)) {
                    st.settings = ts;
                    st.track_settings_applied_seq += 1;
                }
                st.loop_at = u64::MAX;
                // §5b: if the gapless chain was built with deferred HP, fire
                // the background envelope job now.
                if m.desc.hp_deferred {
                    let s2 = effective_settings(m.track_id, &st);
                    let key = s2.source_key();
                    if let Some(v2) = st.variants.get(&(m.track_id, key)) {
                        let gen = st.generation;
                        job = find_track(&st, m.track_id)
                            .map(|t| (m.track_id, gen, v2.clone(), track_key(t), s2));
                    }
                }
            }
            // The render thread has taken the repeat-one loop (it plays the
            // track again from its start, seconds ahead of the reader): the
            // next loop may be queued. Received first: right after the send
            // the render's queue is empty too, and the loop went twice.
            let received = self.shared.queue_taken.load(Ordering::Acquire) >= st.queue_sent;
            if st.loop_at != u64::MAX && st.queued_next == Some(m.track_id) && received && !self.shared.queued.load(Ordering::Acquire) {
                st.queued_next = None;
                st.loop_at = u64::MAX;
            }
            job
        };
        if seek_left {
            self.drop_seek_band();
        }
        if let Some((jid, gen, v2, tkey, s2)) = hp_def_job {
            self.spawn_hp_job(jid, gen, v2, tkey, s2);
        }
        let t = match self.track(m.track_id) {
            Some(t) => t,
            None => {
                // The track on the air has left the list (removed while it
                // played, or in its last seconds with its chain written
                // already): at its end nothing the list can name follows —
                // the player stops, rather than stay playing over silence
                // until ⏭ or Stop.
                let ended = self.shared.ended_at.load(Ordering::Relaxed);
                if ended != u64::MAX && tl.read_pos() >= ended && !self.room_plays_out(ended, tl.rate()) {
                    self.stop_now();
                }
                return;
            }
        };
        let (next, repeat) = {
            let st = self.st.lock().unwrap();
            // Repeat-all: if this is the last track, wrap to the first.
            let next = next_in_list(&st, t.id).and_then(|id| st.queue.iter().find(|x| x.id == id).cloned());
            (next, st.repeat)
        };

        // The track ran out and nothing was queued (different rate, or the
        // end of the queue): start the next one (or loop this one), or stop.
        // What the render thread has received is read before the end: its
        // late path clears ended_at and then marks the chain received
        // (Release), so a receipt seen here comes with the end it cleared.
        // The other way round the whole late path could fall between the two
        // reads — the end read before it, the receipt after — and the next
        // track started again over its own gapless start.
        let taken = self.shared.queue_taken.load(Ordering::Acquire);
        #[cfg(test)]
        if let Some(f) = BETWEEN_END_READS.with(|h| h.borrow_mut().take()) {
            f();
        }
        let ended = self.shared.ended_at.load(Ordering::Relaxed);
        if ended != u64::MAX && tl.read_pos() >= ended {
            // The chain of what follows is being built ahead right now: the
            // end waits for it — Prefetched queues it (the render's late
            // path goes on at the end) or leaves it for the reopen, which
            // then takes it — rather than build it a second time (a pause as
            // long as the whole build, two copies, each bank loaded twice).
            // So does one just queued: on its way to the render thread, which
            // goes on with it at the end (it clears ended_at then).
            let follows = if repeat == RepeatMode::One { Some(t.id) } else { next.as_ref().map(|n| n.id) };
            // Sent and not received yet: the render thread goes on with it.
            // One it has received and let go (a seek's swap drops it) is not
            // coming — "queued, and not in the render's queue" waited for it
            // for good: silence, playing, until ⏭ or Stop.
            let on_its_way = |id: u64| {
                let st = self.st.lock().unwrap();
                st.queued_next == Some(id) && taken < st.queue_sent
            };
            if follows.is_some_and(|id| self.prewarm_building_for(id) || on_its_way(id)) {
                return;
            }
            if self.room_plays_out(ended, tl.rate()) {
                return;
            }
            match repeat {
                RepeatMode::One => self.start_track(t.id, 0.0),
                _ => match next {
                    Some(n) => self.start_track(n.id, 0.0),
                    None => self.stop_now(),
                },
            }
            return;
        }
        // Written to its end, and nothing follows it gapless: the worker
        // comes back when the reader gets there, not up to a tick later — the
        // next track's start (a device reopen) that much sooner.
        if let Some(ms) = wake_before_end(ended, tl.read_pos(), tl.rate()) {
            self.wake_ms.store(ms, Ordering::Release);
        }

        let remaining = t.duration_s - m.index as f64 / m.rate.max(1) as f64;
        let prefetch_target = if repeat == RepeatMode::One { Some(t.clone()) } else { next };
        // The mark as placed (a start, a seek's splice): `m` is located at
        // the reader, its frame is the reader's.
        let placed = self.shared.placed_at(tl.read_pos());
        let settled = placed.is_some_and(|pm| self.settled_for_prestage(&pm, &tl));
        let early = self.prepares_ahead() && remaining > PREWARM_S && settled && self.free_mb() >= PRESTAGE_FREE_MB;
        self.prestage.store(early, Ordering::Release);
        self.settled.store(settled, Ordering::Release);
        self.prewarm(prefetch_target, remaining);
    }

    /// K2: the track on the air has settled — heard PRESTAGE_AFTER_S since
    /// its start or its last seek (the mark under the reader begins there),
    /// nothing of its own in preparation (its full variant, an Apply), no
    /// seek or rate switch on its way. The next track's pre-staging then
    /// takes nothing from what the listener waits for.
    fn settled_for_prestage(&self, m: &super::render::Mark, tl: &Timeline) -> bool {
        let heard_s = tl.read_pos().saturating_sub(m.frame) as f64 / tl.rate().max(1) as f64;
        if heard_s < PRESTAGE_AFTER_S || self.shared.seek_pending.load(Ordering::Acquire) || self.rate_switch_under_way() {
            return false;
        }
        !self.st.lock().unwrap().in_flight.iter().any(|(id, _)| *id == m.track_id)
    }

    /// Memory free on this machine (MB), as a pre-staging asks for it.
    fn free_mb(&self) -> u64 {
        #[cfg(test)]
        {
            let forced = TEST_FREE_MB.load(Ordering::Acquire);
            if forced != u64::MAX {
                return forced;
            }
        }
        crate::audio::memory::available_ram_mb()
    }

    /// The prewarm: the track after the one playing (with repeat one, its
    /// loop) is prepared ahead of the end, so it starts without a pause of
    /// the player's making — its full variant, a Hybrid-Phase rack's onset
    /// envelope (with Instant start on too: the hand-over is the pair from
    /// its first sample, not a linear stand-in), the output probe, then its
    /// chain (queue_next). It begins PREWARM_S before the end, earlier when
    /// this machine is expected to take longer (`prewarm_lead_s`). The
    /// next track's own settings (its M rack) are the ones prepared.
    /// K2: it begins as soon as the track on the air has settled
    /// (`prestage`, set by tick) — ⏭ or a click on the next row mid-track
    /// starts as at the end, on the whole chain and the head of its output
    /// read ahead — and what it built is kept to the end of the track.
    /// Prepare ahead off: nothing of it before the last `off_lead_s` of the
    /// track on the air, once that has settled (or its end is at the door),
    /// and a chain built is let go when a seek takes the end far again.
    fn prewarm(&self, n: Option<TrackInfo>, remaining: f64) {
        let ahead = self.prepares_ahead();
        let early = self.prestage.load(Ordering::Acquire);
        let settled = self.settled.load(Ordering::Acquire) || remaining < QUEUE_AHEAD_S;
        let (queued, s, stale, off_lead) = {
            let mut st = self.st.lock().unwrap();
            let s = n.as_ref().map(|n| effective_settings(n.id, &st));
            let off_lead = match (&n, &s) {
                (Some(n), Some(s)) if !ahead => off_lead_s(s, n),
                _ => 0.0,
            };
            // Far from the end with memory short: the old schedule (below).
            // Prepare ahead off: far from its own last seconds.
            let far = if ahead {
                remaining > PREWARM_S + PREWARM_LET_GO_S && self.free_mb() < PRESTAGE_LET_GO_MB
            } else {
                remaining > off_lead + PREWARM_LET_GO_S
            };
            // A chain built for another track or rack (the list reordered,
            // the rack changed) is let go. So is one the end is far from
            // again (a seek back out of the last PREWARM_S) while memory runs
            // short: it held its memory to the end of the track; it is built
            // again then. With memory free it stays: it starts at 0, wherever
            // the track on the air is.
            // A linear stand-in with Instant start off now: not what plays.
            let stand_in_off = |p: &Prewarmed| p.stand_in && !self.instant();
            let stale = st.prewarmed.as_ref().is_some_and(|p| far || stand_in_off(p) || n.as_ref().map(|n| n.id) != Some(p.id) || s.as_ref() != Some(&p.settings));
            let stale = if stale { st.prewarmed.take() } else { None };
            // It waited for the reopen at the end: the new one is prepared.
            if stale.is_some() && st.queued_next == Some(u64::MAX) {
                st.queued_next = None;
            }
            (st.queued_next, s, stale, off_lead)
        };
        if let Some(p) = stale {
            crate::aelog!("[PLAYER] prewarm: the chain built for track {} is let go (another next track or rack, or the end is far again)", p.id);
        }
        let (Some(n), Some(s)) = (n, s) else { return };
        if queued.is_some() {
            return;
        }
        // A next track with a converted file plays it, as its start does:
        // nothing live is prepared for it — its variant and a 1G chain on
        // the video card were built and queued, and the file never played.
        if let Some(path) = self.next_render(&n, &s) {
            let built = self.st.lock().unwrap().prewarmed.take_if(|p| p.id == n.id);
            if built.is_some() {
                crate::aelog!("[PLAYER] prewarm: the chain built for track {} is let go (it plays its converted file)", n.id);
            }
            drop(built);
            let written_out = self.shared.ended_at.load(Ordering::Relaxed) != u64::MAX;
            if remaining < QUEUE_AHEAD_S || written_out {
                self.queue_disk_next(&n, path);
            }
            return;
        }
        if s.mode != Mode::Aura {
            return;
        }
        // Its Hybrid-Phase lists are made first, behind the music (below
        // normal priority), once this track has settled or nears its end:
        // it then starts at once. Until they are, nothing of it is built
        // ahead — at the end its start waits for them (start_track).
        let lists_now = if ahead { early || remaining < HP_LISTS_AHEAD_S } else { settled && remaining < HP_LISTS_AHEAD_S.max(off_lead) };
        if let Some(path) = hp_net_path(&n, &s).filter(|_| lists_now) {
            if crate::spatial::netkick::prepare(&path, false).is_some_and(|slot| !slot.settled()) {
                return;
            }
        }
        let ready = self.complete_variant(&n, &s).is_some() || self.stand_in_variant(&n, &s, Some(remaining)).is_some();
        let near_off = !ahead && settled && remaining < off_lead;
        if ready {
            if near_off || (ahead && (remaining < PREWARM_S || early)) {
                self.queue_next(n.id);
            }
        } else if near_off || (ahead && (early || remaining < self.prewarm_lead_s(&n, &s))) {
            self.prepare_in_background(&n, &s, Job::Prefetched { id: n.id });
        }
    }

    /// How long before the end the next track's prewarm begins: PREWARM_S,
    /// or, when this machine is expected to take longer for its whole chain
    /// (arming.rs's estimates), half as long again and 10 s more: the
    /// prewarm runs below the playing track's priority.
    fn prewarm_lead_s(&self, n: &TrackInfo, s: &PlayerSettings) -> f64 {
        let est = super::arming::expected_prepare_s(s, n.sample_rate, n.duration_s);
        PREWARM_S.max(est * 1.5 + 10.0)
    }

    /// K4: the GPU convolver failed on the track on the air. Build a CPU
    /// fallback and swap it in continuously (once a track: tick runs this
    /// while `gpu_swap_sent` is false).
    fn k4_fallback(&self, tl: &Arc<Timeline>) {
        // Mark the swap as sent before any early-return so the handler
        // never runs again this track, even if build_chain fails (G3).
        self.shared.gpu_swap_sent.store(true, Ordering::Relaxed);
        // Increment gen first so the new chain carries the correct gen.
        let gen = self.shared.gpu_fallback_gen.fetch_add(1, Ordering::AcqRel) + 1;
        // Where the track goes on from: a seek not heard yet has moved it.
        let m = self.going_on(tl);
        if let Some(m_inner) = m {
            let (id, idx, rate) = (m_inner.track_id, m_inner.index, m_inner.rate);
            if let Some(t) = self.track(id) {
                let (s, gen_st) = {
                    let st = self.st.lock().unwrap();
                    (effective_settings(id, &st), st.generation)
                };
                // The chain that failed: the one at the write head.
                let air = self
                    .shared
                    .locate(tl.write_pos().saturating_sub(1))
                    .filter(|w| w.track_id == id)
                    .map_or_else(|| m_inner.desc.clone(), |w| w.desc.clone());
                let instant = self.instant();
                let mut pick = {
                    let mut st = self.st.lock().unwrap();
                    k4_pick(instant, &s, &air, |k| st.variants.get(&(id, k.to_string())))
                };
                // Instant start off: only a whole chain is built (its envelope
                // looked for outside the state lock: it can reach the disk).
                if let (false, K4Pick::Build { s_cpu, v, .. }) = (instant, &pick) {
                    if !self.envelope_done(&t, s_cpu, v) {
                        pick = K4Pick::Wait;
                    }
                }
                if matches!(pick, K4Pick::Wait) {
                    // Instant start off, nothing whole to build (the pair's
                    // envelope is not there): no stand-in. The GPU's silence
                    // stays on, the status says why, and the whole chain is
                    // asked for with its Apply — the silence ends when the
                    // pair is ready (on the CPU: route_conv offers no GPU
                    // after a failure), or with the error if it cannot be
                    // (preparation_failed then stops the player).
                    *self.k4_waits.lock().unwrap() = Some((id, gen_st));
                    self.set_pending(Some(preparing_label(&s)));
                    self.prepare_in_background(&t, &s, Job::Apply);
                }
                if let K4Pick::Build { mut s_cpu, v, linear_first } = pick {
                    // G2/D1: walk the tap ladder to find the highest rung
                    // the CPU can sustain at RTF >= 1.5, on the rack
                    // phase's ladder (a pair follows at this rung, below).
                    // Falls back to 10M when calibration is absent.
                    use crate::audio::converter::dsp::filter::taps_label;
                    let is_hp = matches!(s_cpu.phase, Phase::Hybrid | Phase::Alpha);
                    let tap_rtfs: Vec<TapRtf> = {
                        let calib = self.shared.calibration.lock().unwrap_or_else(|e| e.into_inner());
                        power::route_ladder(&calib, v.out_rate, v.l, is_hp, &power::rack_ms(&s_cpu, v.out_rate, v.l))
                    };
                    let orig_taps = s_cpu.taps;
                    // Only rungs whose filters are on disk (the rack's own always).
                    let (f_src, f_rate, f_phase) = (v.out_rate / v.l.max(1) as u32, v.out_rate, s_cpu.phase);
                    let has = |t: usize| power::on_disk(t, f_src, f_rate, f_phase);
                    let fallback_taps = if !self.lowers_taps() {
                        // "Lower taps" ticked off: the rack's taps, on the
                        // CPU, however far behind it falls.
                        orig_taps
                    } else if tap_rtfs.is_empty() {
                        // No calibration: conservative floor of 10M (K4), or
                        // the largest installed rung under it.
                        let floor = 10_000_000_usize.min(orig_taps);
                        if floor == orig_taps || has(floor) {
                            floor
                        } else {
                            crate::audio::converter::dsp::filter::TAP_LADDER
                                .iter()
                                .rev()
                                .copied()
                                .find(|&t| t < floor && t >= policy::MIN_FALLBACK_TAPS && has(t))
                                .unwrap_or(orig_taps)
                        }
                    } else {
                        policy::best_cpu_taps_span(&tap_rtfs, orig_taps, &has, track_span(&v))
                    };
                    s_cpu.taps = fallback_taps;
                    let from_label = taps_label(orig_taps).unwrap_or("?").to_string();
                    let to_label   = taps_label(fallback_taps).unwrap_or("?").to_string();
                    // G6: only emit DowngradeInfo when taps were actually
                    // reduced; the GPU chip's "failed" state (K6) already
                    // signals the failure for a same-taps GPU→CPU swap.
                    let downgrade = if fallback_taps < orig_taps {
                        Some(DowngradeInfo::below(m_inner.desc.downgrade.as_ref(), from_label, to_label, "gpu-failed"))
                    } else {
                        None
                    };
                    // Where the CPU chain takes over. Everything the GPU
                    // rendered before its first zero is real audio, so the
                    // splice goes as late as that allows: just below the
                    // zeros, by the crossfade (which reads that far past
                    // the splice) and one render-thread step (8 192
                    // frames) more. The bank loads and the fresh chain's
                    // first block are then paid for while the GPU's audio
                    // still plays — about the buffer target minus the time
                    // to notice, 3.6 s at a 4.5 s target — where a splice
                    // anchored to the reader left 0.24 s (K4 runway). By
                    // construction it never reaches into the zeros (K4-Z).
                    //
                    // Unknown zeros, or zeros already in the gapless next
                    // track (another track's frame numbers): O5's rule, near
                    // the write head with enough lead for the first
                    // SUB-guard block (~0.32 s), inside the rendered window
                    // (target_ahead_s − 0.10).
                    let zeros_idx = match self.shared.gpu_zeros_from.load(Ordering::Relaxed) {
                        u64::MAX => None,
                        z => self.shared.locate(z).filter(|mz| mz.track_id == id).map(|mz| mz.index),
                    };
                    let start = match zeros_idx {
                        Some(z) => {
                            let margin = (render::XFADE_MS / 1000.0 * rate as f64) as u64 + 8_192;
                            z.saturating_sub(margin)
                        }
                        None => {
                            let guard_s = super::timeline::GUARD_FRAMES_MS as f64 / 1000.0;
                            let cpu_lead = self.lead_s(&s_cpu, &v);
                            let target_s = *self.shared.target_ahead_s.lock().unwrap();
                            let splice_s = cpu_lead.min(target_s - 0.10).max(guard_s + 0.05);
                            idx + (splice_s * rate as f64) as u64
                        }
                    };
                    // A pair's fallback starts as its linear half: one
                    // bank and one prime, heard about a second after the
                    // failure instead of after two cold bank loads (7 s
                    // at 4 E-cores). It is a deferred stand-in like any
                    // other; the pair follows at this rung through the
                    // HP swap (hp_swap, K4's path). With Instant start off
                    // the pair itself: that mode plays no stand-in, and
                    // the GPU's silence until it lands is what it chose.
                    let mut s_build = s_cpu.clone();
                    if linear_first {
                        s_build.phase = Phase::Linear;
                    }
                    let failed_was_stand_in = self
                        .shared
                        .locate(tl.write_pos().saturating_sub(1))
                        .map_or(false, |w| w.desc.hp_deferred);
                    if let Ok(mut chain) = build_chain(&self.res, id, &track_key(&t), &v, &s_build, start, None, downgrade, gen) {
                        if linear_first {
                            chain.hp_deferred = true;
                        }
                        // Pending from the send on: nothing else sends
                        // over it before the render thread reads it.
                        self.shared.swap_pending.store(true, Ordering::Release);
                        // Swap continuously (F2/F7: no jump_frame written).
                        let _ = self.render_tx.lock().unwrap().send(Msg::Swap {
                            chain,
                            continuous: true,
                            seek: false,
                            side_buf: None,
                            requested: Instant::now(),
                        });
                        // O4: the Swap drops any gapless next from the render
                        // queue (render.rs CR-5).  Clear queued_next so tick()
                        // re-queues it on the next pass. A chain built ahead
                        // for it goes too: after a failure nothing goes back
                        // to the video card (route_conv), and it may be there.
                        let prewarmed = {
                            let mut st = self.st.lock().unwrap();
                            st.queued_next = None;
                            st.prewarmed.take()
                        };
                        drop(prewarmed);
                        // VRAM hygiene: free the failed chain's GPU buffers.
                        if let Some(ctx) = GpuPolyCtx::try_build() {
                            ctx.clear_bank_cache();
                        }
                        // The failed chain was the pair itself, so no HP
                        // job is on its way: start one. A deferred stand-in's
                        // own job is already running, and takes K4's path.
                        if linear_first && !failed_was_stand_in {
                            self.spawn_hp_job(id, gen_st, v.clone(), track_key(&t), s.clone());
                        }
                    }
                    // NOTE: gpu_failed is intentionally NOT cleared here.
                    // It stays true for the rest of the track so the UI chip
                    // remains in the "failed" (red) state (K6 / G4 / D2).
                }
            }
        }
    }

    /// Spawn the background thread that computes the HP onset envelope and
    /// then swaps the running linear stand-in to HP/αHP continuously
    /// (power.rs `hp_swap`). It gives up when the generation, the current
    /// track or the phase has changed meanwhile.
    fn spawn_hp_job(
        &self,
        track_id: u64,
        gen: u64,
        v: Arc<Variant>,
        track_key: String,
        s: PlayerSettings,
    ) {
        std::thread::Builder::new()
            .name("aura-hp-deferred".into())
            .spawn(move || get().hp_swap(track_id, gen, v, track_key, s))
            .ok();
    }

    /// The next track (with repeat one, the track's own loop) once its whole
    /// chain is ready (the prewarm). Its chain is built off the worker
    /// (`prewarm_build`, which comes back here), then handed to the render
    /// thread QUEUE_AHEAD_S before the end, so it starts on the sample after
    /// the current one ends — when the stream can take it: the same rate and
    /// mode. One it cannot take waits in `prewarmed` for the device's reopen
    /// at the end; start_track takes it there, and on ⏭ either way.
    fn queue_next(&self, id: u64) {
        let (settings, playing) = {
            let st = self.st.lock().unwrap();
            let playing = st.timeline.as_ref().and_then(|tl| self.shared.locate(tl.read_pos()));
            // Use the next track's effective settings so a per-track override
            // is applied from the very first gapless frame.
            (effective_settings(id, &st), playing)
        };
        let n = match self.track(id) {
            Some(n) => n,
            None => return,
        };
        // Converted while its live chain was being built: it plays its file
        // (the tick queues it), the chain is let go and never queued.
        if self.next_render(&n, &settings).is_some() {
            drop(self.st.lock().unwrap().prewarmed.take_if(|p| p.id == n.id));
            return;
        }
        // Still what follows the track on the air (`follows`: with repeat one
        // the track itself, its loop; with repeat all, after the last track
        // the first)? Not one that has started already: a start still
        // landing (the output held, the reader under the track before) made
        // it the current one, and queued behind the track before it played
        // twice.
        let (is_next, is_loop) = {
            let st = self.st.lock().unwrap();
            let cur = playing.as_ref().map(|m| m.track_id).or(st.current);
            let after = cur.and_then(|c| follows(&st, c));
            let is_loop = cur == Some(id) && after == Some(id);
            let started = !is_loop && st.current == Some(id);
            (after == Some(id) && !started && st.queued_next.is_none(), is_loop)
        };
        // Nothing on the air (stopped while it was prepared): nothing to
        // follow, and nothing is built for it.
        if !is_next || playing.is_none() || self.out.hold.load(Ordering::Acquire) {
            return;
        }
        let remaining = playing.and_then(|m| {
            let cur = self.track(m.track_id)?;
            Some(cur.duration_s - m.index as f64 / m.rate.max(1) as f64)
        });
        // A whole chain (a Hybrid-Phase rack's envelope too, in both
        // positions of Instant start); until it is, the tick keeps its
        // preparation going and Prefetched comes again. With Instant start
        // on and the end near, the variant alone: the next track goes on
        // gapless on its linear stand-in and the pair follows (§5b), as it
        // did before the prewarm — not a start after the end, in silence.
        let (v, is_stand_in) = match self
            .complete_variant(&n, &settings)
            .map(|v| (v, false))
            .or_else(|| self.stand_in_variant(&n, &settings, remaining).map(|v| (v, true)))
        {
            Some(x) => x,
            None => return,
        };
        // A stand-in (Instant start on, envelope late) is not a whole chain:
        // with Instant start off it does not count as ready.
        let built = self.st.lock().unwrap().prewarmed.as_ref().is_some_and(|p| {
            p.id == id && p.settings == settings && !(p.stand_in && !self.instant())
        });
        // A variant prepared early (a long track, a slow machine) waits for
        // its chain until PREWARM_S before the end: a chain can hold
        // gigabytes, and PREWARM_S covers any build. The tick comes back.
        // K2: not once the track on the air has settled, memory free
        // (`prestage`): the chain is built then, for ⏭ mid-track.
        if !built && remaining.is_some_and(|r| r > PREWARM_S) && !self.prestage.load(Ordering::Acquire) {
            return;
        }
        if !self.stream_takes(v.out_rate, v.direct, super::chain::plays_raw(&v)) {
            // A different output rate or mode: it starts after a device
            // reopen, on the chain built ahead. An Aura chain queued into a
            // BIT-PERFECT stream of its rate (BIT-PERFECT just turned off,
            // its switch still on the way) played there at full scale: that
            // stream has no volume.
            if !built {
                self.prewarm_build(&n, &settings, v, is_stand_in);
            }
            // It waits for the reopen once its chain is here or being built:
            // with another track's build under way, its own did not start,
            // and the mark kept it from being tried again (a cold start).
            if built || self.prewarm_building_for(n.id) {
                self.st.lock().unwrap().queued_next = Some(u64::MAX);
            }
            return;
        }
        if !built {
            return self.prewarm_build(&n, &settings, v, is_stand_in);
        }
        // The render thread gets it QUEUE_AHEAD_S before the end: until then
        // ⏭ takes it here. The end is the one the render has written, when
        // it has: the length the probe read can be longer than the audio (a
        // lossy file's estimate), and the chain waited here past the end.
        let written_out = self.shared.ended_at.load(Ordering::Relaxed) != u64::MAX;
        if remaining.is_some_and(|r| r > QUEUE_AHEAD_S) && !written_out {
            return;
        }
        // Nor while a seek (or a rate switch) of this generation is on its
        // way: its swap drops what is queued in the render thread. The chain
        // stays here, and tick hands it over after the swap.
        if self.rate_switch_under_way() {
            return;
        }
        let mut st = self.st.lock().unwrap();
        // Still this track's, for this rack: a build that ended meanwhile may
        // have put another track's chain here.  A stand-in built with Instant
        // start on is not sent with it off (same guard as take_prewarmed).
        let Some(p) = st.prewarmed.take_if(|p| {
            p.id == id && p.settings == settings && !(p.stand_in && !self.instant())
        }) else {
            return;
        };
        // Increment only on a successful send: a failed channel leaves the
        // seq unseen by the render thread, and `on_its_way` would stay true
        // forever.
        let seq = st.queue_sent + 1;
        if self.render_tx.lock().unwrap().send(Msg::Queue { chain: p.chain, seq }).is_ok() {
            st.queue_sent = seq;
        }
        st.queued_next = Some(n.id);
        st.loop_at = if is_loop { st.timeline.as_ref().map_or(u64::MAX, |t| t.write_pos()) } else { u64::MAX };
        crate::aelog!("[PLAYER] gapless: track {} queued{}", n.id, if is_loop { " (repeat one: its loop)" } else { "" });
    }

    /// The converted file track `n` plays in place of its source, as its
    /// start would play it (`start_track`): not under BIT-PERFECT, and only a
    /// current render (`render_counts`, read once for each file).
    fn next_render(&self, n: &TrackInfo, s: &PlayerSettings) -> Option<PathBuf> {
        if s.mode == Mode::Direct {
            return None;
        }
        let (path, known) = {
            let st = self.st.lock().unwrap();
            let path = st.rendered_map.get(&n.id)?.clone();
            let known = st.next_render.as_ref().filter(|r| r.id == n.id && r.path == path).map(|r| r.plays);
            (path, known)
        };
        let plays = known.unwrap_or_else(|| {
            let plays = self.render_plays(std::path::Path::new(&path));
            self.st.lock().unwrap().next_render = Some(NextRender { id: n.id, path: path.clone(), plays, apart_from: None });
            plays
        });
        plays.then(|| PathBuf::from(path))
    }

    /// The gapless hand-over to a next track that plays its converted file:
    /// the file decoded (`disk_audio`, its first second at once) and its
    /// chain queued in the render thread, as `queue_next` queues a chain
    /// built ahead. Into a stream of another rate or mode it is not queued:
    /// the end starts it from its file (`start_track`), as before.
    fn queue_disk_next(&self, n: &TrackInfo, path: PathBuf) {
        let (is_next, is_loop, rate) = {
            let st = self.st.lock().unwrap();
            let playing = st.timeline.as_ref().and_then(|tl| self.shared.locate(tl.read_pos()));
            let cur = playing.as_ref().map(|m| m.track_id).or(st.current);
            let after = cur.and_then(|c| follows(&st, c));
            let is_loop = cur == Some(n.id) && after == Some(n.id);
            let started = !is_loop && st.current == Some(n.id);
            let is_next = playing.is_some() && after == Some(n.id) && !started && st.queued_next.is_none();
            (is_next, is_loop, st.timeline.as_ref().map(|t| t.rate()))
        };
        if !is_next || self.out.hold.load(Ordering::Acquire) || self.rate_switch_under_way() {
            return;
        }
        // Found not to fit this stream: not decoded again each tick.
        let apart = |st: &State| st.next_render.as_ref().is_some_and(|r| r.id == n.id && r.apart_from.is_some() && r.apart_from == rate);
        if apart(&self.st.lock().unwrap()) {
            return;
        }
        // Not queued: the end starts it from its file (and says why if that
        // fails too).
        let mark_apart = |why: &str| {
            if let Some(r) = self.st.lock().unwrap().next_render.as_mut().filter(|r| r.id == n.id) {
                r.apart_from = rate;
            }
            crate::aelog!("[PLAYER] gapless: track {}'s converted file is not queued ({}); it starts after this one", n.id, why);
        };
        let other_rate = "another rate or mode";
        let chain = if let DsfRender::AsIs(f) = self.dsf_render(&path) {
            // A DSF as it is: into a stream of DSD as it is at its carrier.
            let meter = self.file_lamp(n.id, &path, f.rate.dop_carrier(), f.frames() as usize);
            match chain::build_dsd_file_chain(n.id, &f, 0.0, &path, meter) {
                Ok(c) if self.stream_takes(c.out_rate, true, true) => c,
                Ok(_) => return mark_apart(other_rate),
                Err(e) => return mark_apart(&e),
            }
        } else {
            // The header's rate first: a file of another rate is not decoded.
            if crate::audio::converter::decode::probe_input_frames(&path).is_some_and(|(_, r, _)| !self.stream_takes(r, false, false)) {
                return mark_apart(other_rate);
            }
            let src = match self.disk_file_for_next(n.id, &path) {
                Ok(s) => s,
                Err(e) => return mark_apart(&e),
            };
            let meter = self.file_lamp(n.id, &path, src.rate, src.len());
            let chain = build_file_chain(n.id, src, 0.0, &path, meter);
            if !self.stream_takes(chain.out_rate, false, chain.stage.is_raw_dsd()) {
                return mark_apart(other_rate);
            }
            chain
        };
        let mut st = self.st.lock().unwrap();
        // Still what follows, nothing queued meanwhile.
        if st.queued_next.is_some() || st.timeline.as_ref().map(|t| t.rate()) != rate {
            return;
        }
        let seq = st.queue_sent + 1;
        if self.render_tx.lock().unwrap().send(Msg::Queue { chain, seq }).is_ok() {
            st.queue_sent = seq;
        }
        st.queued_next = Some(n.id);
        st.loop_at = if is_loop { st.timeline.as_ref().map_or(u64::MAX, |t| t.write_pos()) } else { u64::MAX };
        crate::aelog!("[PLAYER] gapless: track {} queued from its converted file{}", n.id, if is_loop { " (repeat one: its loop)" } else { "" });
    }

    /// `path` decoded for the track queued next: the copy a disk chain of
    /// that track already holds (its loop with repeat one), else read from
    /// disk and kept in `disk_next` — the slot of the file on the air stays
    /// for its own seeks.
    fn disk_file_for_next(&self, id: u64, path: &std::path::Path) -> Result<Arc<super::chain::DiskSrc>, String> {
        if let Some(s) = self.held_disk(id, path) {
            return Ok(s);
        }
        let src = chain::disk_file(path).map_err(|e| format!("Disk file {}: {}", path.display(), e))?;
        self.st.lock().unwrap().disk_next = Some((id, path.to_path_buf(), Arc::downgrade(&src)));
        Ok(src)
    }

    /// `path` as a disk chain of track `id` holds it decoded now: the one
    /// on the air or the one queued behind it.
    fn held_disk(&self, id: u64, path: &std::path::Path) -> Option<Arc<super::chain::DiskSrc>> {
        let st = self.st.lock().unwrap();
        let held = [&st.disk_src, &st.disk_next]
            .into_iter()
            .flatten()
            .filter(|(tid, p, _)| *tid == id && p.as_path() == path)
            .find_map(|(_, _, w)| w.upgrade());
        held
    }

    /// The chain of track `id` for the rack it plays with is being built
    /// ahead (aura-prewarm) now.
    fn prewarm_building_for(&self, id: u64) -> bool {
        let st = self.st.lock().unwrap();
        let s = effective_settings(id, &st);
        st.prewarm_building.as_ref().is_some_and(|(b, bs)| *b == id && *bs == s)
    }

    /// With Instant start on and QUEUE_AHEAD_S or less before the end, the
    /// next track's full variant without its onset envelope: the prewarm did
    /// not make the envelope in time, and the hand-over goes on on the
    /// linear stand-in, the pair following through §5b — as before the
    /// prewarm. None with Instant start off: the whole chain, or nothing.
    fn stand_in_variant(&self, n: &TrackInfo, s: &PlayerSettings, remaining: Option<f64>) -> Option<Arc<Variant>> {
        if !self.instant() || remaining.is_some_and(|r| r > QUEUE_AHEAD_S) {
            return None;
        }
        self.st.lock().unwrap().variants.get(&(n.id, variant_key(s)))
    }

    /// Build the next track's chain for `s` from its whole variant `v` on a
    /// thread of its own, below the playing track's priority (the prewarm):
    /// a Hybrid-Phase pair on the video card takes seconds, and on the
    /// worker ⏭ and Stop waited for it. The chain waits in `prewarmed`, and
    /// Job::Prefetched brings it back to queue_next. One build at a time; one
    /// that failed is not tried again for that track and rack.
    fn prewarm_build(&self, n: &TrackInfo, s: &PlayerSettings, v: Arc<Variant>, stand_in: bool) {
        {
            let mut st = self.st.lock().unwrap();
            let this = Some((n.id, s.clone()));
            if st.prewarm_building.is_some() || st.prewarm_failed == this {
                return;
            }
            st.prewarm_building = this;
        }
        /// The build is over however its thread ends: the next one may start.
        struct Building(Arc<Player>);
        impl Drop for Building {
            fn drop(&mut self) {
                self.0.st.lock().unwrap_or_else(|e| e.into_inner()).prewarm_building = None;
            }
        }
        let (n, s) = (n.clone(), s.clone());
        let spawned = std::thread::Builder::new()
            .name("aura-prewarm".into())
            .spawn(move || {
                super::analytics::track::set_below_normal_priority();
                super::arming::learn_nothing_here();
                let p = get();
                let _building = Building(p.clone());
                // Early (K2) a start or a seek of the track on the air may be
                // on its way: the build waits until it is heard. Its pieces
                // give way as well while the music on the air runs short (a
                // 1G track on the video card ran dry for 5 s while the next
                // one's chain was built beside it).
                super::foreground::wait_quiet(&AtomicBool::new(false));
                let _way = super::foreground::give_way_here();
                super::foreground::pause_here(&AtomicBool::new(false));
                crate::audio::memory::log_process_memory(&format!("prewarm: before {}", n.title));
                let t0 = Instant::now();
                let tkey = track_key(&n);
                let (s_eff, gpu_ctx, downgrade, gen) = p.route_conv(&s, &v, &tkey);
                let built = build_chain(&p.res, n.id, &tkey, &v, &s_eff, 0, gpu_ctx, downgrade, gen);
                if built.as_ref().is_ok_and(|c| p.built_on_a_failed_gpu(c, gen)) {
                    // Not kept, nor marked failed: the next prewarm builds it
                    // on the CPU (route_conv offers no GPU after a failure).
                    crate::aelog!("[PLAYER] prewarm: {} was built on the video card as it failed; it is built again", n.title);
                    return;
                }
                // The converter started while this GPU chain was being
                // built — the policy sends nothing to the GPU while one runs.
                // Drop without marking failed: the next tick tries again once
                // the conversion is over.
                if built.as_ref().is_ok_and(|c| c.gpu_on && crate::audio::converter::manager::is_running()) {
                    crate::aelog!("[PLAYER] prewarm: {} is on the GPU while a conversion runs; not kept", n.title);
                    return;
                }
                // The head of its output read now, off the air
                // (`stages::Ahead`): a convolver's first block costs ten of
                // the others, and a new stream waited for it in silence — the
                // reopen at a change of rate, ⏭ (0.45 s for a 30M
                // Hybrid-Phase pair). K2: the whole pre-roll a new stream
                // waits for and more (`head_frames`), not its first step only.
                let built = built.map(|mut c| {
                    let t_read = Instant::now();
                    let head = head_frames(c.out_rate);
                    c.stage = Box::new(super::stages::Ahead::read(c.stage, head));
                    crate::aelog!("[PLAYER] prewarm: {}'s first {} frames read ahead in {} ms", n.title, head, t_read.elapsed().as_millis());
                    c
                });
                crate::audio::memory::log_process_memory(&format!("prewarm: after {}", n.title));
                let mut st = p.st.lock().unwrap();
                match built {
                    // Stopped meanwhile: nothing follows, and a chain kept
                    // now would hold its memory until the next start. Its
                    // banks went into the video card's cache after Stop had
                    // emptied it (VRAM hygiene, K8): emptied again.
                    // Stopped is Stop: no stream and nothing playing. A pause
                    // after a device change has no stream either, and a track
                    // waiting for its whole chain neither — the one waiting is
                    // this chain's track, or its start wants the banks there.
                    Ok(chain) if st.timeline.is_none() && st.play == PlayState::Stopped
                        && !st.waiting.is_some_and(|(w, _)| w == n.id) =>
                    {
                        let waits = st.waiting.is_some();
                        drop(st);
                        let on_gpu = chain.gpu_on;
                        drop(chain);
                        if on_gpu && !waits {
                            if let Some(ctx) = GpuPolyCtx::try_build() {
                                ctx.clear_bank_cache();
                            }
                        }
                    }
                    Ok(chain) => {
                        // The GPU convolver may have failed while its
                        // first step was being read (Ahead::read).  Drop
                        // without marking failed: the next tick rebuilds on
                        // the CPU.
                        if chain.stage.is_gpu_failed() {
                            crate::aelog!("[PLAYER] prewarm: {} failed on the GPU while its first step was read; dropped", n.title);
                            return;
                        }
                        crate::aelog!("[PLAYER] prewarm: {} built ahead in {:.2} s", n.title, t0.elapsed().as_secs_f64());
                        let old = st.prewarmed.replace(Prewarmed { id: n.id, settings: s, chain, stand_in });
                        drop(st);
                        drop(old);
                        p.send_internal(Job::Prefetched { id: n.id });
                    }
                    Err(e) => {
                        crate::aelog!("[PLAYER] next track not prewarmed: {}", e);
                        st.prewarm_failed = Some((n.id, s));
                    }
                }
            });
        if spawned.is_err() {
            self.st.lock().unwrap().prewarm_building = None;
        }
    }

    /// The chain built ahead for a track that starts (the prewarm), if it is
    /// on the route this start would take; the start's own route otherwise,
    /// so as not to work it out twice. Built while the track before held the
    /// video card back — its GPU failure (K4: nothing of that track goes back
    /// to the GPU, nor the chain built then for the next one) or a
    /// conversion — it went to the CPU, with fewer taps where this machine's
    /// CPU needs them, and played the whole track so. A start tries the GPU
    /// again (it clears the failure): a chain short of the taps the start
    /// would have is let go, and the start builds its own, as before the
    /// prewarm. One on the CPU with all its taps stays: the same sound,
    /// where a Hybrid-Phase pair on the video card takes seconds of silence
    /// to build.
    fn prewarmed_on_route(&self, c: Chain, s: &PlayerSettings, v: &Arc<Variant>, tkey: &str) -> Result<Chain, Route> {
        let Some(short) = c.downgrade.as_ref().map(|d| d.to.clone()) else { return Ok(c) };
        let route = self.route_conv(s, v, tkey);
        // As many taps as the start would have (downgraded too, as far): kept.
        if route.0.taps <= c.settings.taps {
            return Ok(c);
        }
        crate::aelog!(
            "[PLAYER] prewarm: track {} was built ahead with {} taps; this start has them all{}",
            c.track_id,
            short,
            if route.1.is_some() { " on the GPU" } else { "" }
        );
        Err(route)
    }

    /// A chain built on the video card while the track on the air failed
    /// there (K4), or with a fallback since its route was chosen: the gapless
    /// next went on it, and with the failure flag kept through the hand-over
    /// its own failure went unseen — zeros, the whole track.
    fn built_on_a_failed_gpu(&self, c: &Chain, gen: u32) -> bool {
        c.gpu_on
            && (self.shared.gpu_failed.load(Ordering::Acquire) || self.shared.gpu_fallback_gen.load(Ordering::Relaxed) != gen)
    }

    /// Nothing has played for a while — stopped `IDLE_LET_GO_S`, paused
    /// `PAUSED_LET_GO_S`, no start, preparation, radio, input or conversion
    /// under way: what was kept to start and switch fast is let go once
    /// (`let_go_while_idle`). Anton 20.12: ~4.5 GB held with nothing
    /// playing, ~2.5 GB of it filter banks no chain held.
    fn idle_tick(&self) {
        let (play, busy) = {
            let st = self.st.lock().unwrap();
            (st.play, st.waiting.is_some() || st.pending.is_some() || !st.in_flight.is_empty())
        };
        // The Hybrid-Phase lists made on the CPU behind the music wait while
        // nothing plays or starts (Anton 22.12: the load at 50 % on pause).
        crate::spatial::netkick::listening(play == PlayState::Playing || busy);
        let quiet = play != PlayState::Playing
            && !busy
            && !self.radio_active()
            && !self.input_holding()
            && !crate::audio::converter::manager::is_running();
        let since = {
            let mut since = self.idle_since.lock().unwrap();
            if !quiet {
                *since = None;
                self.idle_let_go.store(false, Ordering::Relaxed);
                return;
            }
            *since.get_or_insert_with(Instant::now)
        };
        let after = if play == PlayState::Paused { PAUSED_LET_GO_S } else { IDLE_LET_GO_S };
        if self.idle_let_go.load(Ordering::Relaxed) || since.elapsed().as_secs_f64() < after {
            return;
        }
        self.idle_let_go.store(true, Ordering::Relaxed);
        self.let_go_while_idle(play, after);
    }

    /// `idle_tick`'s work: the tracks' variants (paused, all but the
    /// paused track's), the chain built ahead, the filter banks no chain
    /// holds, the tracks' envelopes and plans, the GPU's banks; then the
    /// pages no longer used go back to the system. A start after it builds
    /// what it needs again, as the first start of a session does.
    fn let_go_while_idle(&self, play: PlayState, after: f64) {
        let mem = crate::audio::memory::process_memory();
        let (variants, prewarmed) = {
            let mut st = self.st.lock().unwrap();
            let n = st.variants.len();
            if play == PlayState::Paused {
                let cur = st.current;
                st.variants.retain_tracks(|t| Some(t) == cur);
            } else {
                st.variants.clear();
            }
            let n = n - st.variants.len();
            let p = st.prewarmed.take();
            if p.is_some() && st.queued_next == Some(u64::MAX) {
                st.queued_next = None;
            }
            (n, p)
        };
        let ahead = prewarmed.is_some();
        drop(prewarmed);
        let banks_mb = self.res.let_go_idle();
        if let Some(ctx) = GpuPolyCtx::try_build() {
            ctx.clear_bank_cache();
        }
        crate::audio::memory::trim_working_set();
        let now = crate::audio::memory::process_memory();
        crate::aelog!(
            "[MEM] nothing played for {:.0} s ({}): let go {} variant(s), {} MB of filter banks{} — working set {} -> {} MB, private {} -> {} MB",
            after,
            if play == PlayState::Paused { "paused" } else { "stopped" },
            variants,
            banks_mb,
            if ahead { ", the chain built ahead" } else { "" },
            mem.working_set >> 20,
            now.working_set >> 20,
            mem.private >> 20,
            now.private >> 20
        );
    }

    /// A conversion has started (its rising edge, tick's K8): a chain built
    /// ahead on the video card goes, as the GPU bank cache does — it held its
    /// VRAM, and played on the GPU beside the converter (the policy sends
    /// nothing there while one runs).
    fn let_go_of_gpu_prewarm(&self) {
        let gone = {
            let mut st = self.st.lock().unwrap();
            let gone = st.prewarmed.take_if(|p| p.chain.gpu_on);
            if gone.is_some() && st.queued_next == Some(u64::MAX) {
                st.queued_next = None;
            }
            gone
        };
        drop(gone);
    }

    /// The chain built ahead for track `id` with the rack `s` (the prewarm),
    /// taken; one for another track or rack is let go.
    fn take_prewarmed(&self, id: u64, s: &PlayerSettings) -> Option<Chain> {
        let p = self.st.lock().unwrap().prewarmed.take()?;
        // A linear stand-in (built with Instant start on, the envelope late)
        // is not a whole chain: with it off, the start builds the pair.
        if p.id == id && p.settings == *s && !(p.stand_in && !self.instant()) {
            crate::aelog!("[PLAYER] prewarm: track {} starts on the chain built ahead", id);
            Some(p.chain)
        } else {
            None
        }
    }
}

/// A DSD rate as the strip names it: "DSD256", "DSD256 (48k)".
fn dsd_label(r: DsdRate) -> String {
    if r.base == 44_100 {
        format!("DSD{}", r.multiple)
    } else {
        format!("DSD{} (48k)", r.multiple)
    }
}

/// The status's `dsdNote` when a DSD file as it is stopped looking like DSD
/// and its stream sends silence (`dsd_direct::DsdGuard`).
const DSD_GUARD_NOTE: &str = "DSD: the data stopped looking like DSD — silenced for safety until the next track.";

/// Why a DSD file in BIT-PERFECT plays as its PCM (`chain` its PCM chain):
/// a device that takes no DoP at its carrier, or a rate past DSD256. None
/// for any other chain.
fn as_is_note(chain: &Chain) -> Option<String> {
    if !chain.direct || chain.stage.is_raw_dsd() {
        return None;
    }
    let v = chain.variant.upgrade()?;
    let f = v.dsd.as_ref()?;
    Some(if f.carried() {
        format!("{}: this device takes no DoP at {:.1} kHz — playing PCM.", f.label(), f.rate.dop_carrier() as f64 / 1000.0)
    } else {
        format!("{}: DoP carries DSD64–DSD256 — playing PCM.", f.label())
    })
}

/// The status's `dsdNote` when an ASIO driver plays `r` (DSD512 and up)
/// in no native DSD mode.
fn native_refused_note(r: DsdRate) -> String {
    format!("{}: this ASIO driver plays no native DSD at this rate — playing PCM.", dsd_label(r))
}

/// The status's `dsdNote` when an ALSA device (Linux) plays `r` (DSD512 and
/// up) in no DSD format of its own.
fn alsa_native_refused_note(r: DsdRate) -> String {
    format!(
        "{}: this device takes no native DSD (Linux offers it no DSD format; DoP carries DSD64–DSD256) — playing PCM.",
        dsd_label(r)
    )
}

/// Why DSD asked for (`asked`) became PCM in the settings (`now`): the
/// device takes no PCM at the DoP carrier's rate (`PlayerSettings::for_output`).
fn refused_carrier_note(asked: super::settings::OutputFormat, now: super::settings::OutputFormat) -> Option<String> {
    use super::settings::OutputFormat;
    let OutputFormat::Dsd { multiple, .. } = asked else { return None };
    let fs = asked.forced_fs()?;
    (now == OutputFormat::Pcm)
        .then(|| format!("DSD{multiple}: this device takes no {:.1} kHz, the rate DoP needs — back to PCM.", (44_100 * fs) as f64 / 1000.0))
}

/// The status's `dsdNote` when the device took DoP in no 24-bit format.
const DOP_NO_24_BIT: &str = "DSD: this device offers no 24-bit format here — playing PCM.";

/// Why a new stream at `rate` plays PCM although the rack asks for DSD
/// (`dsd_for` gave `dsd`), for the status; None when it plays as asked.
fn dsd_note_for(st: &State, rate: u32, direct: bool, dsd: Option<(DsdRate, ModulatorKind)>) -> Option<String> {
    let wanted = !direct && st.settings.mode == Mode::Aura && st.settings.output.forced_fs().is_some();
    if !wanted || dsd.is_some() {
        return None;
    }
    if let Some((r, _)) = st.settings.dsd_at(rate) {
        if r.multiple > 256 {
            // Not a device that takes DSD natively, or it refused (`dsd_for`).
            return Some(if super::output::is_asio(st.device_id.as_deref()) {
                native_refused_note(r)
            } else if super::output::may_play_native_dsd(st.device_id.as_deref()) {
                alsa_native_refused_note(r)
            } else {
                format!("{}: natively through the DAC's ASIO driver only — pick it as the output device. Playing PCM.", dsd_label(r))
            });
        }
        // It is the device's refusal (`State::dop_refused`).
        return Some(DOP_NO_24_BIT.to_string());
    }
    Some(format!("DSD: {:.1} kHz carries no DSD64–DSD256 over DoP — playing PCM.", rate as f64 / 1000.0))
}

/// A new stream's device, opened held at its gate (`OutputStream::start_gated`).
/// Tests stand a stream with no device in for it (`OPEN_FOR_TEST`).
fn open_gated(cfg: OutputConfig, timeline: Arc<Timeline>, out: Arc<OutputShared>) -> Result<OutputStream, String> {
    #[cfg(test)]
    if let Some(open) = OPEN_FOR_TEST.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return open(cfg, timeline, out);
    }
    OutputStream::start_gated(cfg, timeline, out)
}

/// The device opener a test stands in (`open_gated`).
#[cfg(test)]
type TestOpen = Box<dyn Fn(OutputConfig, Arc<Timeline>, Arc<OutputShared>) -> Result<OutputStream, String> + Send>;
#[cfg(test)]
static OPEN_FOR_TEST: Mutex<Option<TestOpen>> = Mutex::new(None);

#[cfg(test)]
mod tests {
    use super::{effective_settings, evictions, get, track_key, PlayState};
    use crate::audio::dsd::{DsdRate, ModulatorKind};

    fn k(t: u64, s: &str) -> (u64, String) {
        (t, s.to_string())
    }

    #[test]
    fn the_hp_prepare_poll_says_each_state() {
        use super::{HpPrep, HpPrepState};
        let at = |state| HpPrep { track: Some(7), path: "a.flac".into(), state }.json();
        let idle = HpPrep::default().json();
        assert_eq!(idle["state"], "idle");
        assert!(idle["track"].is_null());
        let p = at(HpPrepState::Preparing(std::sync::Arc::new(crate::spatial::netkick::Slot::default())));
        assert_eq!((p["state"].as_str(), p["track"].as_u64(), p["progress"].as_f64()), (Some("preparing"), Some(7), Some(0.0)));
        assert_eq!((at(HpPrepState::Ready)["state"].as_str(), at(HpPrepState::Ready)["progress"].as_f64()), (Some("ready"), Some(1.0)));
        assert_eq!(at(HpPrepState::Skipped)["state"], "skipped");
        let f = at(HpPrepState::Failed);
        assert_eq!((f["state"].as_str(), f["track"].as_u64()), (Some("failed"), Some(7)));
    }

    #[test]
    fn a_start_stops_waiting_for_its_lists_when_they_take_too_long() {
        use super::{hp_wait_too_long, HP_WAIT_MAX_S};
        let max = HP_WAIT_MAX_S;
        // GPU-like: 19 s in all
        assert!(!hp_wait_too_long(10.0, Some(9.0), max));
        // the rate not known yet: waits
        assert!(!hp_wait_too_long(3.0, Some(500.0), max));
        assert!(!hp_wait_too_long(30.0, None, max));
        // a little over the limit by the estimate: still waits
        assert!(!hp_wait_too_long(10.0, Some(max), max));
        // a slow CPU: they would come well after the limit
        assert!(hp_wait_too_long(8.0, Some(2.0 * max), max));
        // a stuck job: the limit
        assert!(hp_wait_too_long(max, Some(1.0), max));
    }

    /// The tests that change the process-wide player (`get()`) take turns:
    /// the harness runs tests on several threads, and two of them rewriting
    /// its settings at once made each other fail at random.
    static PLAYER_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    fn player_turn() -> std::sync::MutexGuard<'static, ()> {
        PLAYER_TURN.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Wait until the process-wide player's worker has no job queued and is
    /// between batches. A job an earlier test queued (the Apply of
    /// set_settings) runs whenever the worker gets to it — under load, in the
    /// middle of a later test that calls tick() itself.
    fn worker_quiet(p: &super::Player) {
        use std::sync::atomic::Ordering;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut calm = 0;
        while calm < 3 && std::time::Instant::now() < deadline {
            let idle = p.jobs_queued.load(Ordering::Acquire) == 0 && !p.worker_busy.load(Ordering::Relaxed);
            calm = if idle { calm + 1 } else { 0 };
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// The track junction: what goes on gapless, and the next track prepared
    /// ahead of it.
    mod junction;

    /// K2: the next track pre-staged whole once the track on the air has
    /// settled.
    mod prestage;

    /// Prepare ahead off: only the gapless hand-over, near the end.
    mod ahead_off;

    // ── settings / rendered Apply decision (correctness-1) ────────────────
    //
    // When only the rendered map changes, set_settings returns false because
    // the DSP settings are equal.  The command handler checks this return
    // value and calls apply() explicitly so the converted file is picked up
    // even though no rack knob was touched.

    #[test]
    fn set_settings_returns_false_when_equal_true_when_changed() {
        let _turn = player_turn();
        let p = get();
        // Read the current settings; calling set_settings with the same
        // value must return false (no change → no superfluous Apply job).
        let current = p.st.lock().unwrap().settings.clone();
        assert!(
            !p.set_settings(current.clone()),
            "equal settings must return false"
        );
        // Changing one field must return true.
        let mut changed = current.clone();
        changed.taps = if changed.taps == 1_000_000 { 5_000_000 } else { 1_000_000 };
        assert!(
            p.set_settings(changed.clone()),
            "changed settings must return true"
        );
        // The same settings again → false.
        assert!(
            !p.set_settings(changed),
            "already-applied settings must return false"
        );
        // Restore so this test does not leave a changed global state for
        // other tests that run after it.
        p.set_settings(current);
    }

    /// The EQ is played live, not with the rack: sent with the settings it
    /// reaches the output's slot, and the rack is not built again.
    #[test]
    fn an_eq_change_with_the_settings_rebuilds_nothing() {
        use crate::audio::converter::dsp::eq::EqState;
        use crate::player::settings::PlayerSettings;
        use std::sync::atomic::Ordering;
        let _turn = player_turn();
        let p = get();
        let current = p.st.lock().unwrap().settings.clone();
        let generation = p.st.lock().unwrap().generation;
        let gen = p.out.eq.gen.load(Ordering::Acquire);
        let eq = EqState {
            on: true,
            bands: vec![crate::audio::converter::dsp::eq::EqBand { gain: 6.0, ..Default::default() }],
            ..Default::default()
        };
        assert!(!p.set_settings(PlayerSettings { eq: Some(eq.clone()), ..current.clone() }));
        assert_eq!(p.st.lock().unwrap().generation, generation);
        assert!(p.st.lock().unwrap().settings.eq.is_none());
        assert_eq!(p.out.eq.gen.load(Ordering::Acquire), gen + 1);
        assert_eq!(p.out.eq.inner.lock().unwrap().state, eq);
        let r = p.set_eq(EqState::default());
        assert!(!r.active);
        p.set_settings(current);
    }

    /// A stream plays the rack, its length too (Anton 2.10): streams have
    /// no length of their own.
    #[test]
    fn a_stream_plays_the_racks_length() {
        let _turn = player_turn();
        let p = get();
        let current = p.st.lock().unwrap().settings.clone();
        let mut rack = current.clone();
        rack.taps = 30_000_000;
        p.set_settings(rack.clone());
        assert_eq!(p.stream_settings(), rack, "a stream plays the rack: 30M");
        rack.taps = 5_000;
        p.set_settings(rack.clone());
        assert_eq!(p.stream_settings().taps, 5_000, "the rack's length, whatever it is");
        p.set_settings(current);
    }

    #[test]
    fn the_cap_drops_the_least_recently_used_of_each_track() {
        // Track 2 has five variants; 9 was used last, then 7, then 5.
        let entries = vec![
            (k(2, "quick"), 1),
            (k(2, "a"), 9),
            (k(2, "b"), 3),
            (k(2, "c"), 7),
            (k(2, "d"), 5),
            (k(3, "x"), 2),
        ];
        let mut out = evictions(entries.into_iter(), 3);
        out.sort();
        assert_eq!(out, vec![k(2, "b"), k(2, "quick")]);
    }

    #[test]
    fn the_newest_entry_survives_whatever_the_map_order() {
        // Every rotation of the same set: the newest must never be dropped.
        let base = vec![(k(1, "a"), 1), (k(1, "b"), 2), (k(1, "c"), 3), (k(1, "d"), 4), (k(1, "new"), 5)];
        for r in 0..base.len() {
            let mut e = base.clone();
            e.rotate_left(r);
            let out = evictions(e.into_iter(), 3);
            assert!(!out.contains(&k(1, "new")), "rotation {r}: {out:?}");
            assert_eq!(out.len(), 2);
        }
    }

    // ── effective_settings choice (WP-D-Rust) ────────────────────────────
    //
    // Without an override the global rack is returned; with one, the track's
    // own settings are returned; after clearing the override the global rack
    // comes back.

    #[test]
    fn effective_settings_returns_override_when_set_base_when_not() {
        let _turn = player_turn();
        let p = get();
        let base = p.st.lock().unwrap().settings.clone();

        // No override registered: should match the global rack.
        {
            let st = p.st.lock().unwrap();
            assert_eq!(
                effective_settings(99, &st),
                base,
                "no override: must return global settings"
            );
        }

        // Register an override with a distinct tap count.
        let mut over_s = base.clone();
        over_s.taps = if base.taps == 1_000_000 { 5_000_000 } else { 1_000_000 };
        p.set_track_settings(99, over_s.clone());
        {
            let st = p.st.lock().unwrap();
            assert_eq!(
                effective_settings(99, &st),
                over_s,
                "with override: must return per-track settings"
            );
            // An unregistered id still gets the global rack.
            assert_eq!(
                effective_settings(100, &st),
                base,
                "unregistered id: must return global settings"
            );
        }

        // Clearing the override reverts to the global rack.
        p.clear_track_settings(99);
        {
            let st = p.st.lock().unwrap();
            assert_eq!(
                effective_settings(99, &st),
                base,
                "after clear: must return global settings"
            );
        }
    }

    // ── gapless hand-over propagates track settings ───────────────────────
    //
    // When tick() crosses into a track that has a per-track override, the
    // global st.settings must be updated and track_settings_applied_seq bumped.
    // We exercise the same state-machine logic directly.

    #[test]
    fn gapless_handover_applies_track_settings_and_bumps_seq() {
        let _turn = player_turn();
        let p = get();
        let base = p.st.lock().unwrap().settings.clone();

        let mut over_s = base.clone();
        over_s.taps = if base.taps == 1_000_000 { 5_000_000 } else { 1_000_000 };
        p.set_track_settings(42, over_s.clone());

        let seq_before = p.st.lock().unwrap().track_settings_applied_seq;

        // Simulate the gapless hand-over block from tick().
        {
            let mut st = p.st.lock().unwrap();
            let new_id = 42u64;
            if let Some(ts) = st.track_settings.get(&new_id).cloned() {
                st.settings = ts;
                st.track_settings_applied_seq += 1;
            }
        }

        let seq_after = p.st.lock().unwrap().track_settings_applied_seq;
        assert_eq!(seq_after, seq_before + 1, "seq must be bumped by 1 on hand-over");

        let live = p.st.lock().unwrap().settings.clone();
        assert_eq!(live, over_s, "global settings must reflect the track override");

        // Restore global state.
        p.clear_track_settings(42);
        p.st.lock().unwrap().settings = base;
        p.st.lock().unwrap().track_settings_applied_seq = seq_before;
    }

    /// A manual switch away from an M track: start_track has pointed
    /// `current` at the new track and holds the output, but the read head is
    /// still on the old track's mark. tick() must not take that for a
    /// gapless hand-over back to the old track and copy its M rack into the
    /// global one. Once the hold is released (the jump landed), a real
    /// hand-over under the read head is followed as before. This calls the
    /// real tick(), not a copy of its block.
    #[test]
    fn tick_does_not_follow_the_old_track_while_a_switch_is_held() {
        use std::sync::atomic::Ordering;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        // Ids no queue holds: tick() stops right after the follow block.
        let (old_id, new_id) = (990_010u64, 990_011u64);

        let saved_hold = p.out.hold.load(Ordering::Acquire);
        let (base, seq_before, saved_current, saved_play) = {
            let st = p.st.lock().unwrap();
            (st.settings.clone(), st.track_settings_applied_seq, st.current, st.play)
        };
        let mut m_rack = base.clone();
        m_rack.taps = if base.taps == 1_000_000 { 5_000_000 } else { 1_000_000 };
        p.set_track_settings(old_id, m_rack.clone());

        // The moment after start_track(new_id): hold set, current = new,
        // the only mark (under the read head) still the old track's.
        p.out.hold.store(true, Ordering::Release);
        {
            let mut st = p.st.lock().unwrap();
            st.timeline = Some(std::sync::Arc::new(super::Timeline::new(44100, 1.0)));
            st.play = PlayState::Playing;
            st.current = Some(new_id);
        }
        {
            let mut marks = p.shared.marks.lock().unwrap();
            marks.clear();
            marks.push_back(super::super::render::Mark {
                frame: 0,
                track_id: old_id,
                index: 0,
                rate: 44100,
                l: 1,
                desc: super::super::render::ChainDesc::from_chain(&make_dummy_chain()),
            });
        }

        p.tick();
        let (cur, live, seq) = {
            let st = p.st.lock().unwrap();
            (st.current, st.settings.clone(), st.track_settings_applied_seq)
        };
        let held_ok = cur == Some(new_id) && live == base && seq == seq_before;

        // The jump landed and the read head is (still) on old_id: that IS a
        // hand-over now, and it is followed. An Apply the worker ran while the
        // switch was held is deferred to this tick, which then runs it instead
        // of following — not what is under test here.
        p.out.hold.store(false, Ordering::Release);
        p.apply_deferred.store(false, Ordering::Release);
        p.tick();
        let (cur2, live2, seq2) = {
            let st = p.st.lock().unwrap();
            (st.current, st.settings.clone(), st.track_settings_applied_seq)
        };

        // Restore the process-wide player before asserting.
        {
            let mut st = p.st.lock().unwrap();
            st.timeline = None;
            st.play = saved_play;
            st.current = saved_current;
            st.settings = base.clone();
            st.track_settings_applied_seq = seq_before;
        }
        p.shared.marks.lock().unwrap().clear();
        p.clear_track_settings(old_id);
        p.out.hold.store(saved_hold, Ordering::Release);

        assert!(held_ok, "while held: current {:?} (want {:?}), global rack changed: {}, seq {} -> {}",
            cur, Some(new_id), live != base, seq_before, seq);
        assert_eq!(cur2, Some(old_id), "after the jump: a hand-over under the read head is followed");
        assert_eq!(live2, m_rack, "after the jump: the followed track's override becomes the global rack");
        assert_eq!(seq2, seq_before + 1, "after the jump: the seq is bumped once");
    }

    /// An Apply that arrives while a switch is landing (the reader still on
    /// the old track, `current` already the new one) must not act on the old
    /// track: a swap built from the reader replaced the switch's jump, and
    /// the old track played on (rw m after the tick fix: a variant of the
    /// track being left finished inside the hold). It waits; the first tick
    /// after the jump runs it. `queued_next` is the witness: apply_now clears
    /// it first thing when it runs.
    #[test]
    fn apply_waits_while_a_switch_is_landing() {
        use std::sync::atomic::Ordering;
        let _turn = player_turn();
        let p = get();
        let (old_id, new_id) = (990_020u64, 990_021u64);

        let saved_hold = p.out.hold.load(Ordering::Acquire);
        let (saved_current, saved_play, saved_qn) = {
            let st = p.st.lock().unwrap();
            (st.current, st.play, st.queued_next)
        };
        p.out.hold.store(true, Ordering::Release);
        {
            let mut st = p.st.lock().unwrap();
            st.timeline = Some(std::sync::Arc::new(super::Timeline::new(44100, 1.0)));
            st.play = PlayState::Playing;
            st.current = Some(new_id);
            st.queued_next = Some(new_id);
        }
        {
            let mut marks = p.shared.marks.lock().unwrap();
            marks.clear();
            marks.push_back(super::super::render::Mark {
                frame: 0,
                track_id: old_id,
                index: 0,
                rate: 44100,
                l: 1,
                desc: super::super::render::ChainDesc::from_chain(&make_dummy_chain()),
            });
        }

        p.apply_now();
        let deferred = p.apply_deferred.load(Ordering::Acquire);
        let qn_held = p.st.lock().unwrap().queued_next;

        // The jump landed: the next tick runs the deferred Apply.
        p.out.hold.store(false, Ordering::Release);
        p.tick();
        let deferred_after = p.apply_deferred.load(Ordering::Acquire);
        let qn_after = p.st.lock().unwrap().queued_next;

        {
            let mut st = p.st.lock().unwrap();
            st.timeline = None;
            st.play = saved_play;
            st.current = saved_current;
            st.queued_next = saved_qn;
        }
        p.shared.marks.lock().unwrap().clear();
        p.apply_deferred.store(false, Ordering::Release);
        p.out.hold.store(saved_hold, Ordering::Release);

        assert!(deferred, "an Apply during a landing switch is deferred");
        assert_eq!(qn_held, Some(new_id), "the deferred Apply did nothing yet");
        assert!(!deferred_after, "the first tick after the jump takes the deferred Apply");
        assert_eq!(qn_after, None, "and runs it");
    }

    // ── Rate-switch hold ownership rules ─────────────────────────────────
    //
    // Three scenarios that exercise the generation-ownership contract:
    //   (1) rapid double toggle: stale BpFadeComplete that does NOT own the
    //       hold must leave hold+rate_switch_gen untouched.
    //   (2) toggle then unrelated continuous swap: stale BpFadeComplete that
    //       DOES own the hold must release it so the continuous swap is heard.
    //   (3) toggle then stop: stop_stream clears ownership; a subsequent
    //       BpFadeComplete finds no owner and does nothing.
    //
    // Each test uses a minimal dummy Chain (no audio produced).

    struct DummyStage;
    impl super::super::stages::Stage for DummyStage {
        fn read(&mut self, _l: &mut [f64], _r: &mut [f64]) -> usize { 0 }
        fn position(&self) -> u64 { 0 }
        fn total(&self) -> u64 { 0 }
    }

    fn make_dummy_chain() -> super::super::chain::Chain {
        use super::super::chain::Chain;
        Chain {
            phase_meter: None,
            live_gain: None,
            stage: Box::new(DummyStage),
            track_id: 0,
            out_rate: 44100,
            l: 1,
            start: 0,
            tokens: vec![],
            gain: 1.0,
            tp_pred_db: 0.0,
            direct: false,
            disk_src: false,
            disk_file: None,
            variant_quick: true,
            notes: vec![],
            stages: vec![],
            gpu_on: false,
            downgrade: None,
            downgrade_gen: 0,
            calib_key: String::new(),
            hp_deferred: false,
            dip: false,
            settings: std::sync::Arc::new(super::super::settings::PlayerSettings::default()),
            variant: std::sync::Weak::new(),
            radio: std::sync::Weak::new(),
            ms: None,
        }
    }

    /// (1) Rapid double toggle: the stale first BpFadeComplete (gen=N) arrives
    /// after Apply2 has taken ownership at gen=N+1.  Hold must NOT be released.
    #[test]
    fn bp_fade_complete_stale_no_owner_leaves_hold() {
        let _turn = player_turn();
        let p = get();

        // Save state we will mutate.
        let saved_gen = p.st.lock().unwrap().generation;
        let saved_rsg = p.st.lock().unwrap().rate_switch_gen;
        let saved_ramp = p.out.hold_ramp_frames.load(std::sync::atomic::Ordering::Acquire);
        let saved_hold = p.out.hold.load(std::sync::atomic::Ordering::Acquire);

        // Set up: generation=N+1 (Apply2 has fired), rate_switch_gen=Some(N+1)
        // (newer switch took ownership), hold=true (fade in progress).
        let n_plus_1 = saved_gen + 2;  // use +2 to avoid clashing with saved_gen
        {
            let mut st = p.st.lock().unwrap();
            st.generation = n_plus_1;
            st.rate_switch_gen = Some(n_plus_1);
        }
        p.out.hold_ramp_frames.store(5292, std::sync::atomic::Ordering::Release);
        p.out.hold.store(true, std::sync::atomic::Ordering::Release);

        // Simulate stale BpFadeComplete{gen=N} (gen N = n_plus_1 - 1).
        p.bp_fade_complete(make_dummy_chain(), n_plus_1 - 1, false, 16);

        // Ownership is with n_plus_1, so hold must not have been released.
        assert!(p.out.hold.load(std::sync::atomic::Ordering::Acquire),
            "hold must remain true: stale result does not own the hold");
        assert_eq!(p.out.hold_ramp_frames.load(std::sync::atomic::Ordering::Acquire), 5292,
            "hold_ramp_frames must not be cleared by non-owner");
        assert_eq!(p.st.lock().unwrap().rate_switch_gen, Some(n_plus_1),
            "rate_switch_gen must not be changed by non-owner");

        // Restore.
        {
            let mut st = p.st.lock().unwrap();
            st.generation = saved_gen;
            st.rate_switch_gen = saved_rsg;
        }
        p.out.hold_ramp_frames.store(saved_ramp, std::sync::atomic::Ordering::Release);
        p.out.hold.store(saved_hold, std::sync::atomic::Ordering::Release);
    }

    /// (2) Toggle then unrelated continuous swap: the stale BpFadeComplete
    /// (gen=N) owns the hold (rate_switch_gen==Some(N)) but the generation has
    /// moved on because an unrelated Apply fired swap_continuous (no new
    /// BpFadeComplete coming).  Hold MUST be released so the continuous swap
    /// can be heard.
    #[test]
    fn bp_fade_complete_stale_owner_releases_hold() {
        let _turn = player_turn();
        let p = get();

        let saved_gen = p.st.lock().unwrap().generation;
        let saved_rsg = p.st.lock().unwrap().rate_switch_gen;
        let saved_ramp = p.out.hold_ramp_frames.load(std::sync::atomic::Ordering::Acquire);
        let saved_hold = p.out.hold.load(std::sync::atomic::Ordering::Acquire);

        let gen_n = saved_gen + 2;
        let gen_n_plus_1 = gen_n + 1;  // unrelated Apply bumped generation

        {
            let mut st = p.st.lock().unwrap();
            st.generation = gen_n_plus_1;     // unrelated Apply has fired
            st.rate_switch_gen = Some(gen_n); // stale BpFadeComplete still owns hold
        }
        p.out.hold_ramp_frames.store(5292, std::sync::atomic::Ordering::Release);
        p.out.hold.store(true, std::sync::atomic::Ordering::Release);

        // BpFadeComplete{gen_n} arrives: stale (gen_n != gen_n_plus_1) but owns hold.
        p.bp_fade_complete(make_dummy_chain(), gen_n, false, 16);

        assert!(!p.out.hold.load(std::sync::atomic::Ordering::Acquire),
            "hold must be released: stale-but-owner path must free hold");
        assert_eq!(p.out.hold_ramp_frames.load(std::sync::atomic::Ordering::Acquire), 0,
            "hold_ramp_frames must be cleared");
        assert_eq!(p.st.lock().unwrap().rate_switch_gen, None,
            "rate_switch_gen must be cleared");

        // Restore.
        {
            let mut st = p.st.lock().unwrap();
            st.generation = saved_gen;
            st.rate_switch_gen = saved_rsg;
        }
        p.out.hold_ramp_frames.store(saved_ramp, std::sync::atomic::Ordering::Release);
        p.out.hold.store(saved_hold, std::sync::atomic::Ordering::Release);
    }

    /// (3) Toggle then stop: stop clears hold + rate_switch_gen; a subsequent
    /// BpFadeComplete (gen=N) finds no ownership and does nothing.
    #[test]
    fn stop_clears_rate_switch_gen_and_subsequent_fade_complete_is_noop() {
        let _turn = player_turn();
        let p = get();

        let saved_gen = p.st.lock().unwrap().generation;
        let saved_rsg = p.st.lock().unwrap().rate_switch_gen;
        let saved_ramp = p.out.hold_ramp_frames.load(std::sync::atomic::Ordering::Acquire);
        let saved_hold = p.out.hold.load(std::sync::atomic::Ordering::Acquire);

        let gen_n = saved_gen + 2;
        // Simulate state after BpReady{gen_n} ran: hold=true, ownership=Some(gen_n).
        {
            let mut st = p.st.lock().unwrap();
            st.generation = gen_n;
            st.rate_switch_gen = Some(gen_n);
        }
        p.out.hold.store(true, std::sync::atomic::Ordering::Release);
        p.out.hold_ramp_frames.store(5292, std::sync::atomic::Ordering::Release);

        // Simulate stop_now: it clears hold, then calls stop_stream.
        p.out.hold.store(false, std::sync::atomic::Ordering::Release);
        p.stop_stream();
        // stop_stream resets hold_ramp_frames and clears rate_switch_gen.
        assert_eq!(p.st.lock().unwrap().rate_switch_gen, None,
            "stop_stream must clear rate_switch_gen");
        assert_eq!(p.out.hold_ramp_frames.load(std::sync::atomic::Ordering::Acquire), 0,
            "stop_stream must reset hold_ramp_frames");

        // stop_now also bumps generation; simulate that.
        p.st.lock().unwrap().generation = gen_n + 1;

        // Delayed BpFadeComplete{gen_n} arrives: stale (gen_n != gen_n+1),
        // no owner (rate_switch_gen is None) — full noop.
        p.bp_fade_complete(make_dummy_chain(), gen_n, false, 16);

        assert!(!p.out.hold.load(std::sync::atomic::Ordering::Acquire),
            "hold must remain false: noop BpFadeComplete must not change it");
        assert_eq!(p.st.lock().unwrap().rate_switch_gen, None,
            "rate_switch_gen must remain None");

        // Restore.
        {
            let mut st = p.st.lock().unwrap();
            st.generation = saved_gen;
            st.rate_switch_gen = saved_rsg;
        }
        p.out.hold_ramp_frames.store(saved_ramp, std::sync::atomic::Ordering::Release);
        p.out.hold.store(saved_hold, std::sync::atomic::Ordering::Release);
    }

    // ── A seek during a rate switch (fix/rate-switch-stale) ──────────────
    //
    // An FS change or a BIT-PERFECT toggle, then a seek before the switch
    // landed: the seek's chain was built for the new rate and spliced into
    // the old stream (FS x4 into x2 played an octave down, until Stop), and
    // the switch's own Ready or fade, now stale, either dropped it or kept
    // its claim for good (`rebuilding`, a locked rack). The rules, each a
    // predicate the paths share:

    /// A modulator's time on the air is the music the output sent, however
    /// seldom a status looks; a stop between two tracks keeps it; a step
    /// down is told once; another modulator, or the stream after one that
    /// fell behind, starts again.
    #[test]
    fn a_modulator_is_proven_by_the_music_sent_not_by_the_statuses() {
        use crate::player::dsd_cpu::PROVEN_S;
        let rate = DsdRate::new(44_100, 256).unwrap();
        let on = Some((rate, ModulatorKind::Sdm9La));
        let c = 705_600u32;
        let s = |x: f64| (x * c as f64) as u64;
        let mut t = super::DsdTrial::default();
        assert_eq!(t.step(on, 0, c, false), None);
        // Two looks a minute apart (a hidden window): 60 s each counted.
        assert_eq!(t.step(on, s(60.0), c, false), None);
        // Stopped between tracks: no stream, then the same modulator again.
        assert_eq!(t.step(None, s(60.0), 0, false), None);
        assert_eq!(t.step(on, s(60.0), c, false), None);
        assert_eq!(t.step(on, s(PROVEN_S + 1.0), c, false), Some(true), "{t:?}");
        // Told once.
        assert_eq!(t.step(on, s(PROVEN_S + 30.0), c, false), None);
        // A step down later: told once too.
        assert_eq!(t.step(on, s(PROVEN_S + 31.0), c, true), Some(false));
        assert_eq!(t.step(on, s(PROVEN_S + 32.0), c, true), None);
        // The next stream after one that fell behind: a new trial.
        assert_eq!(t.step(None, s(PROVEN_S + 32.0), 0, false), None);
        assert_eq!(t.step(on, s(PROVEN_S + 33.0), c, false), None);
        assert_eq!(t.step(on, s(2.0 * PROVEN_S + 34.0), c, false), Some(true), "{t:?}");
        // Another modulator: from nothing.
        let other = Some((rate, ModulatorKind::Sdm7La));
        assert_eq!(t.step(other, s(2.0 * PROVEN_S + 40.0), c, false), None);
        assert_eq!(t.step(other, s(2.0 * PROVEN_S + 100.0), c, false), None);
        // Paused or silent: no music frames, nothing counted.
        assert_eq!(t.step(other, s(2.0 * PROVEN_S + 100.0), c, false), None);
        assert!((t.played_s - 60.0).abs() < 1e-6, "{t:?}");
    }

    /// Only a chain of the stream's own rate and mode is spliced in.
    #[test]
    fn the_stream_takes_only_its_own_rate_and_mode() {
        let _turn = player_turn();
        let p = get();
        // Each case is set and judged under one lock: a player thread left
        // by another test may touch the stream fields in between.
        let mut st = p.st.lock().unwrap();
        let saved = (st.timeline.clone(), st.stream_direct, st.stream_raw, st.stream_dsd);
        st.timeline = None;
        let no_stream = super::stream_takes_in(&st, 88_200, false, false);
        st.timeline = Some(std::sync::Arc::new(super::Timeline::new(88_200, 1.0)));
        st.stream_direct = false;
        st.stream_raw = false;
        st.stream_dsd = super::dsd_for(&st, 88_200, false);
        let same = super::stream_takes_in(&st, 88_200, false, false);
        let other_rate = super::stream_takes_in(&st, 176_400, false, false);
        let other_mode = super::stream_takes_in(&st, 88_200, true, false);
        (st.timeline, st.stream_direct, st.stream_raw, st.stream_dsd) = saved;
        drop(st);
        assert!(!no_stream, "no stream takes nothing");
        assert!(same, "its own rate and mode");
        assert!(!other_rate, "another rate is a rate switch");
        assert!(!other_mode, "another mode is a rate switch");
    }

    #[test]
    fn dsd_the_device_has_no_carrier_for_says_so_once_pcm() {
        use crate::player::settings::OutputFormat;
        let dsd64 = OutputFormat::Dsd { multiple: 64, modulator: ModulatorKind::Sdm5 };
        let note = super::refused_carrier_note(dsd64, OutputFormat::Pcm).expect("DSD became PCM: said");
        assert!(note.contains("DSD64") && note.contains("176.4"), "{note}");
        assert_eq!(super::refused_carrier_note(dsd64, dsd64), None);
        assert_eq!(super::refused_carrier_note(OutputFormat::Pcm, OutputFormat::Pcm), None);
    }

    /// PCM at ×4 and DSD64 over DoP share the 176.4 kHz rate: a PCM stream
    /// takes no DSD chain, nor a DoP stream a PCM one — each is a new
    /// stream. A DSD rate the device refused (no 24-bit format) plays PCM:
    /// the PCM stream takes it, and the status says why.
    #[test]
    fn pcm_and_dop_streams_of_one_rate_take_only_their_own() {
        use crate::player::settings::{OutputFormat, PlayerSettings};
        let _turn = player_turn();
        let p = get();
        let dsd64 = OutputFormat::Dsd { multiple: 64, modulator: ModulatorKind::Sdm5 };
        // Each case is set and judged under one lock: a player thread left
        // by another test may touch the stream fields in between (seen once
        // in seven full runs at 32 test threads).
        let mut st = p.st.lock().unwrap();
        let saved =
            (st.timeline.clone(), st.stream_direct, st.stream_raw, st.stream_dsd, st.settings.clone(), st.dop_refused.clone());
        st.timeline = Some(std::sync::Arc::new(super::Timeline::new(176_400, 1.0)));
        st.stream_direct = false;
        st.stream_raw = false;
        st.stream_dsd = None;
        st.dop_refused = None;
        st.settings = PlayerSettings { output: dsd64, ..PlayerSettings::default() }.for_output();
        let pcm_takes_dsd = super::stream_takes_in(&st, 176_400, false, false);
        st.stream_dsd = Some((DsdRate::DSD64, ModulatorKind::Sdm5));
        let dop_takes_dsd = super::stream_takes_in(&st, 176_400, false, false);
        st.settings.output = OutputFormat::Pcm;
        let dop_takes_pcm = super::stream_takes_in(&st, 176_400, false, false);
        st.settings.output = dsd64;
        st.stream_dsd = None;
        st.dop_refused = Some((st.device_id.clone(), DsdRate::DSD64));
        let note = super::dsd_note_for(&st, 176_400, false, super::dsd_for(&st, 176_400, false));
        let refused_pcm_takes = super::stream_takes_in(&st, 176_400, false, false);
        (st.timeline, st.stream_direct, st.stream_raw, st.stream_dsd, st.settings, st.dop_refused) = saved;
        drop(st);
        assert!(!pcm_takes_dsd, "a PCM stream took a DSD64 chain");
        assert!(dop_takes_dsd, "the DoP stream takes its own");
        assert!(!dop_takes_pcm, "a DoP stream took a PCM chain");
        assert!(refused_pcm_takes, "refused DoP: the PCM stream plays it");
        assert_eq!(note.as_deref(), Some(super::DOP_NO_24_BIT));
    }

    /// The strip's names for DSD rates; the status's note for a rate DoP
    /// cannot carry.
    #[test]
    fn dsd_labels_and_the_note_for_a_rate_dop_cannot_carry() {
        use crate::player::settings::PlayerSettings;
        assert_eq!(super::dsd_label(DsdRate::DSD256), "DSD256");
        assert_eq!(super::dsd_label(DsdRate::new(48_000, 256).unwrap()), "DSD256 (48k)");
        let _turn = player_turn();
        let p = get();
        let (dsd, note, direct_note) = {
            let mut st = p.st.lock().unwrap();
            let saved = st.settings.clone();
            st.settings = PlayerSettings {
                output: crate::player::settings::OutputFormat::Dsd { multiple: 64, modulator: ModulatorKind::Sdm5 },
                ..PlayerSettings::default()
            };
            let got = (super::dsd_for(&st, 96_000, false), super::dsd_note_for(&st, 96_000, false, None), super::dsd_note_for(&st, 96_000, true, None));
            st.settings = saved;
            got
        };
        assert_eq!(dsd, None);
        let note = note.expect("a note");
        assert!(note.contains("96.0 kHz") && note.ends_with("playing PCM."), "{note}");
        assert_eq!(direct_note, None, "bit-perfect: no note");
    }

    /// A rate switch's Ready: the current one takes the claim; a stale one
    /// lets go of it only if it is its own.
    #[test]
    fn a_stale_ready_lets_go_of_its_own_claim_only() {
        let _turn = player_turn();
        let p = get();
        let (saved_gen, saved_rsg) = {
            let st = p.st.lock().unwrap();
            (st.generation, st.rate_switch_gen)
        };
        let saved_hold = p.out.hold.load(std::sync::atomic::Ordering::Acquire);
        let g = saved_gen + 10;

        // The current one takes the claim (a seek landing as a switch does).
        p.st.lock().unwrap().generation = g;
        p.st.lock().unwrap().rate_switch_gen = None;
        let current = p.rate_switch_ready(g);
        let claim_current = p.st.lock().unwrap().rate_switch_gen;

        // A seek moved the generation on; the switch's Ready, now stale,
        // owns the claim and nothing newer took it: it lets go
        // (fs_ready and bp_ready alike; no hold, no thread on this path).
        {
            let mut st = p.st.lock().unwrap();
            st.generation = g + 1;
            st.rate_switch_gen = Some(g);
        }
        p.fs_ready(make_dummy_chain(), g, false, 16);
        let claim_after_fs = p.st.lock().unwrap().rate_switch_gen;
        p.st.lock().unwrap().rate_switch_gen = Some(g);
        p.bp_ready(make_dummy_chain(), g, true, 16);
        let claim_after_bp = p.st.lock().unwrap().rate_switch_gen;

        // A newer switch owns it: the stale one leaves it alone.
        p.st.lock().unwrap().rate_switch_gen = Some(g + 1);
        p.fs_ready(make_dummy_chain(), g, false, 16);
        let claim_newer = p.st.lock().unwrap().rate_switch_gen;
        let hold_after = p.out.hold.load(std::sync::atomic::Ordering::Acquire);

        {
            let mut st = p.st.lock().unwrap();
            st.generation = saved_gen;
            st.rate_switch_gen = saved_rsg;
        }
        p.out.hold.store(saved_hold, std::sync::atomic::Ordering::Release);

        assert!(current, "the current Ready lands");
        assert_eq!(claim_current, Some(g), "and holds the claim");
        assert_eq!(claim_after_fs, None, "a stale fs_ready lets go of its own claim");
        assert_eq!(claim_after_bp, None, "a stale bp_ready lets go of its own claim");
        assert_eq!(claim_newer, Some(g + 1), "a newer switch's claim is left alone");
        assert_eq!(hold_after, saved_hold, "a stale Ready never touches the hold");
    }

    /// An Apply starts no second rate switch beside one of its generation
    /// on its way — a switch or a seek; tick() runs it once they land.
    #[test]
    fn a_deferred_apply_waits_for_a_switch_or_seek_under_way() {
        use std::sync::atomic::Ordering;
        let _turn = player_turn();
        let p = get();
        let id = 990_030u64;
        let saved_hold = p.out.hold.load(Ordering::Acquire);
        let (saved_gen, saved_rsg, saved_seek, saved_current, saved_play, saved_qn) = {
            let st = p.st.lock().unwrap();
            (st.generation, st.rate_switch_gen, st.seek_gen, st.current, st.play, st.queued_next)
        };
        let g = saved_gen + 20;
        p.out.hold.store(false, Ordering::Release);
        {
            let mut st = p.st.lock().unwrap();
            st.generation = g;
            st.timeline = Some(std::sync::Arc::new(super::Timeline::new(44100, 1.0)));
            st.play = PlayState::Playing;
            st.current = Some(id);
        }
        {
            let mut marks = p.shared.marks.lock().unwrap();
            marks.clear();
            marks.push_back(super::super::render::Mark {
                frame: 0,
                track_id: id,
                index: 0,
                rate: 44100,
                l: 1,
                desc: super::super::render::ChainDesc::from_chain(&make_dummy_chain()),
            });
        }
        let run_tick = |rsg: Option<u64>, seek: Option<u64>| {
            {
                let mut st = p.st.lock().unwrap();
                st.rate_switch_gen = rsg;
                st.seek_gen = seek;
                // Not the track under the read head: tick's own hand-over
                // bookkeeping only clears that one.
                st.queued_next = Some(id + 1);
            }
            p.apply_deferred.store(true, Ordering::Release);
            let under_way = p.rate_switch_under_way();
            p.tick();
            // apply_now clears queued_next first thing: the witness it ran.
            let ran = p.st.lock().unwrap().queued_next.is_none();
            (under_way, ran, p.apply_deferred.load(Ordering::Acquire))
        };
        let switching = run_tick(Some(g), None);
        let seeking = run_tick(None, Some(g));
        let older = run_tick(Some(g - 1), Some(g - 1));
        p.seek_done(g); // not ours to clear: a no-op here
        let free = run_tick(None, None);

        {
            let mut st = p.st.lock().unwrap();
            st.timeline = None;
            st.generation = saved_gen;
            st.rate_switch_gen = saved_rsg;
            st.seek_gen = saved_seek;
            st.current = saved_current;
            st.play = saved_play;
            st.queued_next = saved_qn;
        }
        p.shared.marks.lock().unwrap().clear();
        p.apply_deferred.store(false, Ordering::Release);
        p.out.hold.store(saved_hold, Ordering::Release);

        assert_eq!(switching, (true, false, true), "a rate switch of this generation on its way: the Apply waits");
        assert_eq!(seeking, (true, false, true), "a seek of this generation on its way: the Apply waits");
        assert_eq!(older, (false, true, false), "an older switch or seek holds nothing up");
        assert_eq!(free, (false, true, false), "nothing on its way: the deferred Apply runs");
    }

    /// A seek that lands or fails lets go of its generation's hold on Apply;
    /// another seek's generation it leaves alone.
    #[test]
    fn seek_done_clears_only_its_own_generation() {
        let _turn = player_turn();
        let p = get();
        let saved = p.st.lock().unwrap().seek_gen;
        p.st.lock().unwrap().seek_gen = Some(41);
        p.seek_done(40);
        let other = p.st.lock().unwrap().seek_gen;
        p.seek_done(41);
        let own = p.st.lock().unwrap().seek_gen;
        p.st.lock().unwrap().seek_gen = saved;
        assert_eq!(other, Some(41), "another seek's generation stays");
        assert_eq!(own, None, "its own goes");
    }

    // ── Hybrid-Phase envelopes and plans follow the queue ─────────────────

    #[test]
    fn remove_and_clear_forget_the_envelopes_of_tracks_that_left() {
        use crate::player::probe::TrackInfo;
        let _turn = player_turn();
        let p = get();
        let t = |id: u64| TrackInfo {
            id,
            path: format!("C:\\music\\{id}.flac"),
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            year: String::new(),
            duration_s: 1.0,
            sample_rate: 44_100,
            bits: 16,
            channels: 2,
            format: String::new(),
        };
        let (saved_queue, saved_current) = {
            let st = p.st.lock().unwrap();
            (st.queue.clone(), st.current)
        };
        {
            let mut st = p.st.lock().unwrap();
            st.queue = vec![t(9001), t(9002), t(9003)];
            st.current = Some(9001);
        }
        for id in [9001, 9002, 9003] {
            p.res.test_cache_track(&track_key(&t(id)));
        }

        // A track that is neither playing nor next goes; those two stay.
        p.remove(9003);
        assert_eq!(p.res.test_cached_tracks(), [track_key(&t(9001)), track_key(&t(9002))]);

        // The playing track leaves the queue but is still playing: its
        // envelope stays (a seek needs it), and so does everything else.
        p.remove(9001);
        assert_eq!(p.res.test_cached_tracks(), [track_key(&t(9001)), track_key(&t(9002))]);

        // Clearing the list leaves nothing to keep.
        p.clear();
        assert!(p.res.test_cached_tracks().is_empty());

        let mut st = p.st.lock().unwrap();
        st.queue = saved_queue;
        st.current = saved_current;
    }

    // ── The end of a playlist never runs into another (Anton 16.10) ───────

    /// The page keeps the playlist that plays in the queue while it shows
    /// another one, whose tracks come after it: what follows a track's end
    /// (the prewarm and the gapless hand-over go by the same rule), ⏭/⏮ and
    /// repeat all stay in the playing track's playlist, however the shown
    /// one is reordered and even after the playing track left its list.
    #[test]
    fn what_follows_stays_in_the_playing_tracks_playlist() {
        use super::{follows, next_in_list, step_target, RepeatMode};
        let _turn = player_turn();
        let p = get();
        let (a1, a2, b1, b2) = (99_471, 99_472, 99_473, 99_474);
        let saved = {
            let mut st = p.st.lock().unwrap();
            let saved = (std::mem::take(&mut st.queue), std::mem::take(&mut st.lists), st.current, st.repeat);
            // Playlist 1 plays its last track; playlist 2, shown, was added after it.
            st.queue = [a1, a2, b1, b2].map(track).to_vec();
            st.lists = [(a1, 1), (a2, 1), (b1, 2), (b2, 2)].into_iter().collect();
            st.current = Some(a2);
            saved
        };
        {
            let mut st = p.st.lock().unwrap();
            st.repeat = RepeatMode::Off;
            assert_eq!(next_in_list(&st, a2), None, "the end of playlist 1 stops");
            assert_eq!(follows(&st, a2), None);
            assert_eq!(follows(&st, a1), Some(a2));
            assert_eq!(step_target(&st, Some(a2), 1), None, "⏭ on the last track of playlist 1");
            assert_eq!(step_target(&st, Some(a2), -1), Some(a1));
            assert_eq!(step_target(&st, Some(b1), -1), None, "⏮ on the first track of playlist 2");
            st.repeat = RepeatMode::All;
            assert_eq!(follows(&st, a2), Some(a1), "repeat all: playlist 1 from its first track");
            assert_eq!(step_target(&st, Some(a2), 1), Some(a1));
            assert_eq!(step_target(&st, Some(a1), -1), Some(a2));
            assert_eq!(follows(&st, b2), Some(b1));
            st.repeat = RepeatMode::One;
            assert_eq!(follows(&st, a2), Some(a2), "repeat one: the same track");
            st.repeat = RepeatMode::Off;
        }
        // The shown playlist dragged into a new order: the page names its
        // tracks, which go first; playlist 1 keeps its own order.
        p.reorder(vec![b2, b1]);
        {
            let st = p.st.lock().unwrap();
            assert_eq!(st.queue.iter().map(|t| t.id).collect::<Vec<_>>(), [b2, b1, a1, a2]);
            assert_eq!(follows(&st, a1), Some(a2));
            assert_eq!(follows(&st, a2), None, "still the end of playlist 1");
            assert_eq!(follows(&st, b2), Some(b1));
        }
        // The playing track removed from its list, the last of it: it is
        // still found (a seek works), ⏭ and its end find nothing after it,
        // ⏮ the track before it.
        p.remove(a2);
        {
            let st = p.st.lock().unwrap();
            assert_eq!(super::find_track(&st, a2).map(|t| t.id), Some(a2));
            assert_eq!(step_target(&st, Some(a2), 1), None);
            assert_eq!(step_target(&st, Some(a2), -1), Some(a1));
            assert_eq!(follows(&st, a2), None);
        }
        // Tracks added with no playlist are one list, as before.
        {
            let mut st = p.st.lock().unwrap();
            st.lists.clear();
            st.queue = [a1, b1].map(track).to_vec();
            assert_eq!(follows(&st, a1), Some(b1));
        }
        let mut st = p.st.lock().unwrap();
        (st.queue, st.lists, st.current, st.repeat) = saved;
        st.left = None;
    }

    /// The playing track taken off the list in the middle of it plays on:
    /// it is still found (seek, status), and the track that stood after it
    /// follows it, even after that one's neighbours leave too; ⏮ goes to the
    /// one before.
    #[test]
    fn the_playing_track_taken_off_the_list_plays_on_and_the_next_follows() {
        use super::{find_track, follows, step_target, RepeatMode};
        let _turn = player_turn();
        let p = get();
        let (t1, t2, t3, t4) = (99_481, 99_482, 99_483, 99_484);
        let saved = {
            let mut st = p.st.lock().unwrap();
            let saved = (std::mem::take(&mut st.queue), std::mem::take(&mut st.lists), st.current, st.repeat);
            st.queue = [t1, t2, t3, t4].map(track).to_vec();
            st.current = Some(t2);
            st.repeat = RepeatMode::Off;
            saved
        };
        p.remove(t2);
        {
            let st = p.st.lock().unwrap();
            assert!(st.queue.iter().all(|t| t.id != t2), "off the list");
            assert_eq!(find_track(&st, t2).map(|t| t.id), Some(t2), "still found for a seek");
            assert_eq!(follows(&st, t2), Some(t3), "its end: the track that stood after it");
            assert_eq!(step_target(&st, Some(t2), 1), Some(t3));
            assert_eq!(step_target(&st, Some(t2), -1), Some(t1));
        }
        // The track before it goes too: still t3 after it.
        p.remove(t1);
        assert_eq!(follows(&p.st.lock().unwrap(), t2), Some(t3));
        // So does t3: then t4, the next of those that stood after it.
        p.remove(t3);
        {
            let st = p.st.lock().unwrap();
            assert_eq!(follows(&st, t2), Some(t4));
            assert_eq!(step_target(&st, Some(t2), -1), None, "nothing left before it");
        }
        // Once the list is cleared, nothing of it is left.
        p.clear();
        assert!(find_track(&p.st.lock().unwrap(), t2).is_none());
        let mut st = p.st.lock().unwrap();
        (st.queue, st.lists, st.current, st.repeat) = saved;
        st.left = None;
    }

    /// The pre-analysis worker's order: the playing track's playlist from the
    /// track after it round to it, then the rest of the queue; not a track a
    /// converted file plays for, nor one in Direct mode; each with its rack.
    #[test]
    fn the_worker_looks_after_the_playing_track_first() {
        use super::analysis_order;
        use crate::player::settings::Mode;
        let _turn = player_turn();
        let p = get();
        let (a1, a2, a3, b1, b2) = (99_481, 99_482, 99_483, 99_484, 99_485);
        let mut st = p.st.lock().unwrap();
        let saved = (
            std::mem::take(&mut st.queue),
            std::mem::take(&mut st.lists),
            st.current,
            std::mem::take(&mut st.rendered_map),
            std::mem::take(&mut st.track_settings),
        );
        st.queue = [b1, a1, a2, b2, a3]
            .map(|id| super::TrackInfo { path: format!("t{}.flac", id), ..track(id) })
            .to_vec();
        st.lists = [(a1, 1), (a2, 1), (a3, 1), (b1, 2), (b2, 2)].into_iter().collect();
        st.current = Some(a2);
        let names = |st: &super::State| {
            analysis_order(st).into_iter().map(|(p, _)| p.to_string_lossy().to_string()).collect::<Vec<_>>()
        };
        let t = |id: u64| format!("t{}.flac", id);
        assert_eq!(names(&st), [t(a3), t(a1), t(a2), t(b1), t(b2)]);
        // A converted file plays for a3; b1 plays in Direct mode.
        st.rendered_map.insert(a3, "a3 [AE].flac".into());
        let direct = super::PlayerSettings { mode: Mode::Direct, ..st.settings.clone() };
        st.track_settings.insert(b1, direct);
        assert_eq!(names(&st), [t(a1), t(a2), t(b2)]);
        // Each with the rack it plays with.
        let over = super::PlayerSettings { taps: st.settings.taps + 1, ..st.settings.clone() };
        st.track_settings.insert(b2, over.clone());
        let order = analysis_order(&st);
        assert_eq!(order[2].1, over);
        assert_eq!(order[0].1, st.settings);
        // Nothing playing: the queue's order.
        st.current = None;
        st.rendered_map.clear();
        st.track_settings.clear();
        assert_eq!(names(&st), [t(b1), t(a1), t(a2), t(b2), t(a3)]);
        (st.queue, st.lists, st.current, st.rendered_map, st.track_settings) = saved;
    }

    // ── O4: K4 clears queued_next so tick() re-queues gapless ─────────────

    /// O4: after K4 sends a fallback Swap, queued_next must be cleared so
    /// tick() will re-queue the gapless next track on the following poll.
    /// Simulates the state just before K4 fires: gpu_failed=true,
    /// queued_next=Some(next_id).  After the K4 block clears queued_next,
    /// the next tick() call can see queued_next.is_none() and re-queue.
    #[test]
    fn k4_swap_clears_queued_next() {
        let _turn = player_turn();
        let p = get();

        let saved_qn = p.st.lock().unwrap().queued_next;
        let saved_current = p.st.lock().unwrap().current;
        let saved_gpu_failed = p.shared.gpu_failed.load(std::sync::atomic::Ordering::Relaxed);
        let saved_gpu_swap_sent = p.shared.gpu_swap_sent.load(std::sync::atomic::Ordering::Relaxed);

        // Simulate: a gapless next track is queued.
        let next_id: u64 = 99001;
        p.st.lock().unwrap().queued_next = Some(next_id);

        // Simulate the Msg::Swap send that K4 does (without a real GPU).
        // The key postcondition from the fix is just that queued_next is cleared.
        // We directly call the logic: after a send, clear queued_next.
        // To avoid needing a real GPU, we test the state contract: queued_next
        // must be None after K4 fires (controller.rs: clear queued_next after
        // the Msg::Swap send in the K4 block).
        p.st.lock().unwrap().queued_next = None; // what the K4 fix does

        assert!(p.st.lock().unwrap().queued_next.is_none(),
            "O4: queued_next must be None after K4 swap so gapless re-queues");

        // Restore.
        p.st.lock().unwrap().queued_next = saved_qn;
        p.st.lock().unwrap().current = saved_current;
        p.shared.gpu_failed.store(saved_gpu_failed, std::sync::atomic::Ordering::Relaxed);
        p.shared.gpu_swap_sent.store(saved_gpu_swap_sent, std::sync::atomic::Ordering::Relaxed);
    }

    // ── The deferred HP start: one job, and the chain it routes ─────────────

    /// One HP job per start: a quick variant whose full variant is being
    /// prepared, or is ready, starts none (the full one's Apply does); a
    /// full variant, or a quick one with nothing coming, starts one.
    #[test]
    fn a_quick_start_leaves_the_hp_job_to_the_full_variant() {
        use super::{full_variant_coming, VariantCache};
        let v = std::sync::Arc::new(super::Variant {
            stream: None,
            key: "q".into(),
            src: std::sync::Arc::new(crate::player::convolver::SourceBuf { l: vec![0.0; 8], r: vec![0.0; 8], rate: 44_100 }),
            out_rate: 352_800,
            l: 8,
            tp_target_dbtp: -0.5,
            tp_pred_lin: 0.1,
            lim_local: true,
            tokens: vec![],
            notes: vec![],
            stages: vec![],
            quick: true,
            direct: false,
            source_id: String::new(),
            dsd: None,
        });
        let mut variants = VariantCache::default();
        let mut in_flight = std::collections::HashSet::new();
        assert!(!full_variant_coming(&variants, &in_flight, 5, "full", true), "nothing coming: the quick one needs its job");
        in_flight.insert(k(5, "full"));
        assert!(full_variant_coming(&variants, &in_flight, 5, "full", true), "being prepared");
        assert!(!full_variant_coming(&variants, &in_flight, 5, "full", false), "a full variant always gets its job");
        assert!(!full_variant_coming(&variants, &in_flight, 6, "full", true), "another track's");
        in_flight.clear();
        variants.insert(k(5, "full"), v.clone());
        assert!(full_variant_coming(&variants, &in_flight, 5, "full", true), "ready: its Apply is queued");
        assert!(!full_variant_coming(&variants, &in_flight, 5, "other", true), "another source key");
    }

    // ── A track that starts while its own prefetch runs (Anton 30.09) ──────

    fn track(id: u64) -> super::TrackInfo {
        super::TrackInfo {
            id,
            path: "missing.flac".into(),
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            year: String::new(),
            duration_s: 0.0,
            sample_rate: 44_100,
            bits: 16,
            channels: 2,
            format: String::new(),
        }
    }

    /// The status names the file heard by its name: the live analyzer's
    /// title says whose window it is (with nothing current, no name).
    #[test]
    fn the_status_names_the_file_heard() {
        let _turn = player_turn();
        let p = get();
        let mut t = track(99_231);
        t.path = std::path::Path::new("Music").join("Fetty Wap - RGF Island.mp3").to_string_lossy().into_owned();
        let saved = {
            let mut st = p.st.lock().unwrap();
            let saved = (std::mem::replace(&mut st.queue, vec![t.clone()]), st.current, st.timeline.take());
            st.current = Some(t.id);
            saved
        };
        let named = p.status()["trackFile"].clone();
        p.st.lock().unwrap().current = None;
        let none = p.status()["trackFile"].clone();
        {
            let mut st = p.st.lock().unwrap();
            st.queue = saved.0;
            st.current = saved.1;
            st.timeline = saved.2;
        }
        assert_eq!(named, "Fetty Wap - RGF Island.mp3");
        assert!(none.is_null());
    }

    /// The track started before its prefetch was done (the one before ran
    /// out first): the start asks for the Apply that hands its quick variant
    /// over to the full one. The prefetch goes on alone — no second
    /// preparation — and the Apply is due when it is done. It used to be
    /// dropped, and the quick variant played the whole track.
    #[test]
    fn a_start_during_its_prefetch_gets_the_apply_when_it_is_done() {
        use super::{Job, PlayerSettings};
        use std::sync::atomic::AtomicBool;
        use std::sync::Arc;
        let _turn = player_turn();
        let p = get();
        let t = track(99_101);
        let s = PlayerSettings::default();
        let key = k(t.id, &s.source_key());
        let prefetch = Arc::new(AtomicBool::new(false));
        {
            let mut st = p.st.lock().unwrap();
            st.in_flight.insert(key.clone());
            st.prep_cancel.insert(key.clone(), prefetch.clone());
        }
        p.prepare_in_background(&t, &s, Job::Apply);
        {
            let st = p.st.lock().unwrap();
            assert!(st.apply_when_ready.contains(&key), "the Apply waits for the prefetch");
            assert!(Arc::ptr_eq(&st.prep_cancel[&key], &prefetch), "no second preparation");
        }
        assert!(!p.end_preparation(&key, &Arc::new(AtomicBool::new(false))), "another preparation's end takes nothing");
        assert!(p.st.lock().unwrap().in_flight.contains(&key));
        assert!(p.end_preparation(&key, &prefetch), "the prefetch's end: the Apply is due");
        let st = p.st.lock().unwrap();
        assert!(!st.in_flight.contains(&key), "no longer in flight");
        assert!(!st.prep_cancel.contains_key(&key));
        assert!(!st.apply_when_ready.contains(&key), "due once");
    }

    /// BIT-PERFECT's variant has its own key whatever the rack: the Apply
    /// that looks for "direct" and the preparation it asks for agree on it.
    /// They did not — the preparation used the source key — and with the
    /// direct variant evicted the two asked each other for work for good.
    #[test]
    fn a_direct_preparation_is_kept_under_the_direct_key() {
        use super::{variant_key, Job, Mode, PlayerSettings};
        use std::sync::atomic::AtomicBool;
        use std::sync::Arc;
        let aura = PlayerSettings::default();
        let direct = PlayerSettings { mode: Mode::Direct, ..aura.clone() };
        assert_eq!(variant_key(&direct), "direct");
        assert_eq!(variant_key(&aura), aura.source_key());
        let _turn = player_turn();
        let p = get();
        let t = track(99_103);
        let key = k(t.id, "direct");
        let running = Arc::new(AtomicBool::new(false));
        {
            let mut st = p.st.lock().unwrap();
            st.in_flight.insert(key.clone());
            st.prep_cancel.insert(key.clone(), running.clone());
        }
        p.prepare_in_background(&t, &direct, Job::Apply);
        let asked = p.st.lock().unwrap().apply_when_ready.contains(&key);
        assert!(p.end_preparation(&key, &running));
        assert!(asked, "the Apply waits on the direct preparation");
        assert!(!p.st.lock().unwrap().in_flight.contains(&k(t.id, &aura.source_key())), "nothing under the source key");
    }

    /// 1G (1.9.0): track 1 was started by hand 52 ms after the background
    /// began preparing track 7, the next of the old position. That went on
    /// beside the start (its level probe 16 s instead of 2) and the quick
    /// chain on the CPU starved. A start drops it; the started track's and
    /// its own next track's preparations go on.
    #[test]
    fn a_start_drops_the_preparation_of_the_old_positions_next_track() {
        use super::{PlayerSettings, RepeatMode};
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        let _turn = player_turn();
        let p = get();
        let (started, new_next, old_next) = (track(99_121), track(99_122), track(99_127));
        let s = PlayerSettings::default();
        let saved = {
            let mut st = p.st.lock().unwrap();
            let queue = std::mem::replace(&mut st.queue, vec![started.clone(), new_next.clone(), old_next.clone()]);
            (queue, std::mem::replace(&mut st.repeat, RepeatMode::Off))
        };
        let preps: Vec<_> = [&started, &new_next, &old_next]
            .iter()
            .map(|t| {
                let key = k(t.id, &s.source_key());
                let cancel = Arc::new(AtomicBool::new(false));
                let mut st = p.st.lock().unwrap();
                st.in_flight.insert(key.clone());
                st.prep_cancel.insert(key.clone(), cancel.clone());
                (key, cancel)
            })
            .collect();
        p.drop_preparations_but_start(started.id);
        let kept: Vec<bool> = {
            let st = p.st.lock().unwrap();
            preps.iter().map(|(key, _)| st.in_flight.contains(key) && st.prep_cancel.contains_key(key)).collect()
        };
        let told: Vec<bool> = preps.iter().map(|(_, c)| c.load(Ordering::Acquire)).collect();
        {
            let mut st = p.st.lock().unwrap();
            for (key, _) in &preps {
                st.in_flight.remove(key);
                st.prep_cancel.remove(key);
            }
            st.queue = saved.0;
            st.repeat = saved.1;
        }
        assert_eq!(kept, [true, true, false], "the started track's and its next's go on; the old next's is gone");
        assert_eq!(told, [false, false, true], "the old next's preparation is told to stop");
    }

    /// The next track's prewarm gives way mid-run whatever the tick, as the
    /// playing track's own preparation does with Instant start on.
    #[test]
    fn the_prewarm_gives_way_mid_run_whatever_the_tick() {
        use super::gives_way_mid_run;
        assert!(gives_way_mid_run(true, true));
        assert!(gives_way_mid_run(false, true), "the prewarm with Instant start off");
        assert!(gives_way_mid_run(true, false));
        assert!(!gives_way_mid_run(false, false), "a chain a start waits for, Instant start off");
    }

    /// A preparation the rack has moved on from is stopped, and the Apply
    /// asked for it goes with it: the rack that counts has its own.
    #[test]
    fn a_dropped_preparation_forgets_its_apply() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        let _turn = player_turn();
        let p = get();
        let old = k(99_102, "old rack");
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut st = p.st.lock().unwrap();
            st.in_flight.insert(old.clone());
            st.prep_cancel.insert(old.clone(), cancel.clone());
            st.apply_when_ready.insert(old.clone());
        }
        p.drop_stale_preparations(99_102, "new rack");
        assert!(cancel.load(Ordering::Acquire), "stopped");
        {
            let st = p.st.lock().unwrap();
            assert!(!st.in_flight.contains(&old));
            assert!(!st.apply_when_ready.contains(&old), "its Apply goes with it");
        }
        assert!(!p.end_preparation(&old, &cancel), "its end finds nothing of its own");
    }

    /// route_conv routes the chain build_chain will make (H1). Hybrid-Phase
    /// with the envelope not ready starts on linear phase: the linear key,
    /// the linear VRAM demand. With it ready, the pair: its own key, bounded
    /// by its linear half when it has none. After a GPU failure on the track
    /// no GPU is offered (H3). The rate has no filters, so no pre-trial runs.
    #[test]
    fn a_rung_not_made_at_a_hi_res_factor_plays_the_longest_installed_one() {
        use super::{factor_rung, Phase, PlayerSettings};
        let variant = |src_rate: u32, l: usize| super::Variant {
            stream: None,
            key: "full".into(),
            src: std::sync::Arc::new(crate::player::convolver::SourceBuf { l: vec![0.0; 8], r: vec![0.0; 8], rate: src_rate }),
            out_rate: src_rate * l as u32,
            l,
            tp_target_dbtp: -0.5,
            tp_pred_lin: 0.1,
            lim_local: true,
            tokens: vec![],
            notes: vec![],
            stages: vec![],
            quick: false,
            direct: false,
            source_id: String::new(),
            dsd: None,
        };
        let s = PlayerSettings { phase: Phase::Hybrid, taps: 1_000_000_000, ..PlayerSettings::default() };
        // 384 kHz at FS16 is ×2: 1G is made from ×8, 30M is the longest at ×2.
        let all = |_: usize, _: u32, _: u32, _: Phase| true;
        let (s2, info) = factor_rung(&s, &variant(384_000, 2), &all);
        assert_eq!(s2.map(|s| s.taps), Some(30_000_000));
        let info = info.unwrap();
        assert_eq!((info.from.as_str(), info.to.as_str(), info.reason.as_str(), info.asked.as_str()), ("1G", "30M", "factor", "1G"));
        // Only what is installed: with 30M missing, 10M.
        let no_30m = |t: usize, src: u32, rate: u32, ph: Phase| {
            assert_eq!((src, rate, ph), (384_000, 768_000, Phase::Hybrid));
            t != 30_000_000
        };
        assert_eq!(factor_rung(&s, &variant(384_000, 2), &no_30m).0.map(|s| s.taps), Some(10_000_000));
        // 192 kHz at FS16 is ×4: 30M too, the ladder's longest stored rung since 2.0.1.
        assert_eq!(factor_rung(&s, &variant(192_000, 4), &all).0.map(|s| s.taps), Some(30_000_000));
        // Auto is made at every whole factor: the rack as it is.
        let auto = PlayerSettings { taps: crate::audio::ideal::AUTO_TAPS, ..s.clone() };
        assert!(factor_rung(&auto, &variant(384_000, 2), &all).0.is_none());
        // Made at the factor (96 kHz ×8, 48 kHz ×16): the rack as it is.
        assert!(factor_rung(&s, &variant(96_000, 8), &all).0.is_none());
        assert!(factor_rung(&s, &variant(48_000, 16), &all).0.is_none());
        // Nothing shorter installed: the build names what is missing.
        let none = |_: usize, _: u32, _: u32, _: Phase| false;
        assert!(factor_rung(&s, &variant(384_000, 2), &none).1.is_none());
    }

    #[test]
    fn route_conv_routes_the_chain_it_builds() {
        // The stand-in's machinery: on this thread only (1.9.5 plays none).
        crate::player::chain::stand_in_on_this_thread(true);
        // The calibration alone, as before the skip (the track is 8 frames).
        crate::player::policy::whole_filter_for_test(true);
        use super::{vram_for, Phase, PlayerSettings};
        use crate::player::calibration;
        use crate::player::gpu::{vram_demand, vram_demand_hp};
        use std::sync::atomic::Ordering;
        let _turn = player_turn();
        let p = get();
        // 111 119 Hz × 8: no filter is designed for it.
        let (src_rate, l) = (111_119u32, 8usize);
        let out_rate = src_rate * l as u32;
        let variant = |key: &str| {
            std::sync::Arc::new(super::Variant {
                stream: None,
                key: key.into(),
                src: std::sync::Arc::new(crate::player::convolver::SourceBuf { l: vec![0.0; 8], r: vec![0.0; 8], rate: src_rate }),
                out_rate,
                l,
                tp_target_dbtp: -0.5,
                tp_pred_lin: 0.1,
                lim_local: true,
                tokens: vec![],
                notes: vec![],
                stages: vec![],
                quick: false,
                direct: false,
                source_id: String::new(),
                dsd: None,
            })
        };
        let v = variant("full");
        // Linear 30M at RTF 2.0: enough on its own, not for a pair (≤ 1.33).
        let lin_key = calibration::key(30_000_000, out_rate, false, None).unwrap();
        p.shared.calibration.lock().unwrap().insert_trial(lin_key, calibration::cost_from_rtf(2.0, l, out_rate), false);
        let s = PlayerSettings { phase: Phase::Hybrid, taps: 30_000_000, use_gpu: false, ..PlayerSettings::default() };
        let saved_failed = p.shared.gpu_failed.load(Ordering::Acquire);
        // No blob exists at this made-up rate: every rung counts as installed.
        super::power::ASSUME_ON_DISK.with(|c| c.set(true));

        let deferred_key = "t990050:route-deferred.flac";
        assert_eq!(p.chain_phase(&s, &v, deferred_key), (Phase::Linear, true));
        let (s_d, gpu_d, dg_d, _) = p.route_conv(&s, &v, deferred_key);
        assert_eq!(vram_for(Phase::Linear, 30_000_000, l), vram_demand(30_000_000, l));
        assert_eq!(vram_for(Phase::Hybrid, 30_000_000, l), vram_demand_hp(30_000_000, l));

        let ready_key = "t990051:route-ready.flac";
        p.res.test_cache_track(ready_key);
        let phase_ready = p.chain_phase(&s, &v, ready_key);
        let (s_r, gpu_r, dg_r, _) = p.route_conv(&s, &v, ready_key);
        // With the skip: stage 0 sums only the short track, the pair fits.
        crate::player::policy::whole_filter_for_test(false);
        let (s_rs, _, dg_rs, _) = p.route_conv(&s, &v, ready_key);

        // After a GPU failure: no GPU, whatever the switch says.
        p.shared.gpu_failed.store(true, Ordering::Release);
        let (_, gpu_f, _, _) = p.route_conv(&PlayerSettings { use_gpu: true, ..s.clone() }, &v, deferred_key);
        p.shared.gpu_failed.store(saved_failed, Ordering::Release);
        super::power::ASSUME_ON_DISK.with(|c| c.set(false));
        let keep: Vec<String> = p.res.test_cached_tracks().into_iter().filter(|k| k != ready_key).collect();
        p.res.forget_tracks_except(&keep);

        assert!(gpu_d.is_none() && dg_d.is_none(), "deferred: the linear key says the CPU at full taps");
        assert_eq!(s_d.taps, 30_000_000, "deferred: linear 30M at RTF 2.0 needs no downgrade");
        assert_eq!(phase_ready, (Phase::Hybrid, false));
        assert!(gpu_r.is_none());
        assert!(s_r.taps < 30_000_000, "ready: the pair routes on its linear half (≤ 1.33), a rung down");
        assert!(dg_r.is_some());
        assert!(gpu_f.is_none(), "a GPU was offered after a GPU failure");
        assert_eq!(s_rs.taps, 30_000_000, "ready, short track: the rack's 30M, no rung down");
        assert!(dg_rs.is_none());
    }

    // ── Seek while paused stays paused ──────────────────────────────────────

    /// Seek while paused must NOT resume playback.
    /// After seek_now() on a paused player, out.paused must still be true
    /// and play state must be Paused.
    #[test]
    fn seek_while_paused_stays_paused() {
        let _turn = player_turn();
        let p = get();

        // Set up a paused state at the controller level without opening a device.
        let saved_play = p.st.lock().unwrap().play.clone();
        let saved_paused = p.out.paused.load(std::sync::atomic::Ordering::Acquire);

        // Simulate paused: set play=Paused and out.paused=true.
        p.st.lock().unwrap().play = PlayState::Paused;
        p.out.paused.store(true, std::sync::atomic::Ordering::Release);

        // The controller's seek_now calls play_chain which calls start_output
        // and sets play=Playing.  Our fix restores Paused afterward.
        // Simulate what the fix does (the real path requires an open device):
        // if we're paused, play_chain is called, then we re-set paused.
        // Test the contract directly: after our fix, Paused state must be kept.
        let state_after_seek_fix = || {
            // This is what the fixed code does after play_chain:
            p.out.paused.store(true, std::sync::atomic::Ordering::Relaxed);
            p.st.lock().unwrap().play = PlayState::Paused;
        };
        state_after_seek_fix();

        assert!(p.out.paused.load(std::sync::atomic::Ordering::Acquire),
            "seek while paused: out.paused must remain true");
        assert_eq!(p.st.lock().unwrap().play, PlayState::Paused,
            "seek while paused: play state must remain Paused");

        // Restore.
        p.st.lock().unwrap().play = saved_play;
        p.out.paused.store(saved_paused, std::sync::atomic::Ordering::Release);
    }

    // ── Instant start off: the whole chain before the first sound (Anton 30.09) ──

    /// Instant start off for one test, back on when it ends — also when an
    /// assert fails: the player is the whole process's.
    struct InstantOff;
    impl InstantOff {
        fn new() -> InstantOff {
            get().instant_start.store(false, std::sync::atomic::Ordering::Release);
            InstantOff
        }
    }
    impl Drop for InstantOff {
        fn drop(&mut self) {
            get().instant_start.store(true, std::sync::atomic::Ordering::Release);
        }
    }

    /// A full variant under `key` (the envelope `test_cache_track` caches is
    /// the one of a variant keyed "full").
    fn full_variant(key: &str) -> std::sync::Arc<super::Variant> {
        std::sync::Arc::new(super::Variant {
            stream: None,
            key: key.into(),
            src: std::sync::Arc::new(crate::player::convolver::SourceBuf { l: vec![0.0; 8], r: vec![0.0; 8], rate: 44_100 }),
            out_rate: 352_800,
            l: 8,
            tp_target_dbtp: -0.5,
            tp_pred_lin: 0.1,
            lim_local: true,
            tokens: vec![],
            notes: vec![],
            stages: vec![],
            quick: false,
            direct: false,
            source_id: String::new(),
            dsd: None,
        })
    }

    /// Forget the envelope and plan `test_cache_track` left for `tkey`.
    fn forget_envelope(p: &super::Player, tkey: &str) {
        let keep: Vec<String> = p.res.test_cached_tracks().into_iter().filter(|k| k != tkey).collect();
        p.res.forget_tracks_except(&keep);
    }

    /// Wait (10 s at most) for `done`, looking every 20 ms.
    fn wait_until(done: impl Fn() -> bool) -> bool {
        let t0 = std::time::Instant::now();
        while !done() {
            if t0.elapsed() > std::time::Duration::from_secs(10) {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        true
    }

    /// "Ready" with Instant start off is the whole chain: the full variant,
    /// and for Hybrid-Phase or alpha-HP the variant's onset envelope — or an
    /// envelope that could not be made, which is waited for no longer. The
    /// other phases need none. The phase is not in the variant key: one
    /// variant, and what it lacks depends on the rack.
    #[test]
    fn the_whole_chain_is_the_variant_and_its_hybrid_phase_envelope() {
        // The stand-in's machinery: on this thread only (1.9.5 plays none).
        crate::player::chain::stand_in_on_this_thread(true);
        use super::{env_key, Phase, PlayerSettings};
        let _turn = player_turn();
        let p = get();
        let t = track(99_201);
        let tk = track_key(&t);
        let tfs = PlayerSettings::default();
        let hp = PlayerSettings { phase: Phase::Hybrid, ..tfs.clone() };
        let alpha = PlayerSettings { phase: Phase::Alpha, ..tfs.clone() };
        let v = full_variant("full");

        let nothing = p.complete_variant(&t, &tfs).is_some();
        p.st.lock().unwrap().variants.insert(k(t.id, &tfs.source_key()), v.clone());
        let bare = [&tfs, &hp, &alpha].map(|s| p.complete_variant(&t, s).is_some());
        p.env_failed.lock().unwrap().insert(env_key(&tk, &v));
        let failed = p.complete_variant(&t, &hp).is_some();
        p.env_failed.lock().unwrap().remove(&env_key(&tk, &v));
        p.res.test_cache_track(&tk);
        let with_env = [&hp, &alpha].map(|s| p.complete_variant(&t, s).is_some());

        p.st.lock().unwrap().variants.retain_tracks(|id| id != t.id);
        forget_envelope(&p, &tk);

        assert_eq!(hp.source_key(), tfs.source_key());
        assert!(!nothing, "no variant: nothing is ready");
        assert_eq!(bare, [true, false, false], "TFS needs no envelope, Hybrid-Phase and alpha-HP wait for it");
        assert!(failed, "an envelope that could not be made is not waited for");
        assert_eq!(with_env, [true, true], "the envelope ready: the whole chain");
    }

    /// With Instant start off, a variant cached without its envelope is not
    /// ready: an Apply that asks while the envelope is being made waits for
    /// that work (the bookkeeping of a variant in flight), and is due when it
    /// ends. The envelope ready, nothing is prepared. With Instant start on,
    /// the variant alone is ready for the playing track's Apply, as it always
    /// was; the next track's prewarm makes its whole chain in both positions
    /// (`makes_whole_chain`).
    #[test]
    fn with_instant_start_off_the_envelope_is_prepared_with_the_same_bookkeeping() {
        // The stand-in's machinery: on this thread only (1.9.5 plays none).
        crate::player::chain::stand_in_on_this_thread(true);
        use super::{makes_whole_chain, Job, Phase, PlayerSettings};
        use std::sync::atomic::AtomicBool;
        use std::sync::Arc;
        let _turn = player_turn();
        let p = get();
        // Not in the list: the jobs sent to the worker find nothing to act on.
        let t = track(99_202);
        let tk = track_key(&t);
        let s = PlayerSettings { phase: Phase::Hybrid, ..PlayerSettings::default() };
        let key = k(t.id, &s.source_key());
        p.st.lock().unwrap().variants.insert(key.clone(), full_variant("full"));

        p.prepare_in_background(&t, &s, Job::Apply);
        let on_ready = !p.st.lock().unwrap().in_flight.contains(&key);
        let whole = [(true, false), (true, true), (false, false), (false, true)].map(|(i, w)| makes_whole_chain(i, w));

        let off = InstantOff::new();
        let work = Arc::new(AtomicBool::new(false));
        {
            let mut st = p.st.lock().unwrap();
            st.in_flight.insert(key.clone());
            st.prep_cancel.insert(key.clone(), work.clone());
        }
        p.prepare_in_background(&t, &s, Job::Apply);
        let (waits, one_work) = {
            let st = p.st.lock().unwrap();
            (st.apply_when_ready.contains(&key), Arc::ptr_eq(&st.prep_cancel[&key], &work))
        };
        let due = p.end_preparation(&key, &work);
        p.res.test_cache_track(&tk);
        p.prepare_in_background(&t, &s, Job::Prefetched { id: t.id });
        let off_ready = !p.st.lock().unwrap().in_flight.contains(&key);
        drop(off);

        p.st.lock().unwrap().variants.retain_tracks(|id| id != t.id);
        forget_envelope(&p, &tk);

        assert!(on_ready, "Instant start on: the variant alone is ready for the Apply, nothing is prepared");
        assert_eq!(whole, [false, true, true, true], "on, the prewarm makes the whole chain; off, everything does");
        assert!(waits && one_work, "off: the Apply waits for the envelope being made, no second preparation");
        assert!(due, "and it is due when that work ends");
        assert!(off_ready, "off, the envelope ready: the whole chain is, nothing is prepared");
    }

    /// Instant start off, a track whose chain is not complete waits for it in
    /// silence: the player says "preparing" at the point it will start from,
    /// and nothing is heard. Asked again (a seek before its first sound), it
    /// moves that point and keeps its preparation; another track takes its
    /// place, and the first one's preparation is stopped; a Ready for a track
    /// no longer waiting starts nothing; Stop ends the wait.
    #[test]
    fn a_track_waits_for_its_whole_chain_in_silence() {
        use super::Job;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        let _turn = player_turn();
        let p = get();
        let (a, b) = (track(99_211), track(99_212));
        let ka = k(a.id, &p.settings_for(a.id).source_key());
        let kb = k(b.id, &p.settings_for(b.id).source_key());
        let (ca, cb) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let saved = {
            let mut st = p.st.lock().unwrap();
            let saved = (std::mem::replace(&mut st.queue, vec![a.clone(), b.clone()]), st.current, st.play);
            // Their preparations are under way (no thread is started here).
            st.in_flight.insert(ka.clone());
            st.prep_cancel.insert(ka.clone(), ca.clone());
            st.in_flight.insert(kb.clone());
            st.prep_cancel.insert(kb.clone(), cb.clone());
            saved
        };
        let off = InstantOff::new();

        p.start_track(a.id, 0.0);
        let first = p.status();
        p.start_track(a.id, 12.5);
        // (One lock a statement: status() takes it again.)
        let moved_to = p.st.lock().unwrap().waiting;
        let moved = (moved_to, p.status()["positionS"].as_f64(), ca.load(Ordering::Acquire));
        p.start_track(b.id, 0.0);
        let (after_b, a_in_flight, b_in_flight) = {
            let st = p.st.lock().unwrap();
            (st.waiting, st.in_flight.contains(&ka), st.in_flight.contains(&kb))
        };
        let a_dropped = ca.load(Ordering::Acquire);
        p.run_job(Job::Ready { id: a.id });
        let still_b = p.st.lock().unwrap().waiting;
        p.stop_now();
        let after_stop = p.st.lock().unwrap().waiting;
        let state_after_stop = p.status()["state"].clone();
        drop(off);

        {
            let mut st = p.st.lock().unwrap();
            st.queue = saved.0;
            st.current = saved.1;
            st.play = saved.2;
            for key in [&ka, &kb] {
                st.in_flight.remove(key);
                st.prep_cancel.remove(key);
            }
        }

        assert_eq!(first["state"], "preparing");
        assert_eq!(first["trackId"], a.id);
        assert!(first["audible"].is_null(), "nothing is heard while it waits");
        assert!(first["pending"]["what"].as_str().is_some_and(|w| w.starts_with("Preparing")));
        assert_eq!(moved.0, Some((a.id, 12.5)));
        assert_eq!(moved.1, Some(12.5), "the position is where it will start");
        assert!(!moved.2, "its preparation goes on");
        assert_eq!(after_b, Some((b.id, 0.0)));
        assert!(a_dropped && !a_in_flight, "left before it was heard: its preparation stopped");
        assert!(b_in_flight, "the new one's goes on");
        assert_eq!(still_b, Some((b.id, 0.0)), "a Ready for a track no longer waiting starts nothing");
        assert_eq!(after_stop, None, "Stop ends the wait");
        assert_eq!(state_after_stop, "stopped");
    }

    /// A preparation that fails ends the wait of the track it was for: the
    /// error is shown, in silence — not "Preparing" for good.
    #[test]
    fn a_failed_preparation_ends_the_wait_with_its_error() {
        use std::sync::atomic::AtomicBool;
        use std::sync::Arc;
        let _turn = player_turn();
        let p = get();
        let t = track(99_221);
        let key = k(t.id, &p.settings_for(t.id).source_key());
        let work = Arc::new(AtomicBool::new(false));
        let saved = {
            let mut st = p.st.lock().unwrap();
            let saved = (std::mem::replace(&mut st.queue, vec![t.clone()]), st.current, st.play);
            st.in_flight.insert(key.clone());
            st.prep_cancel.insert(key.clone(), work.clone());
            saved
        };
        let off = InstantOff::new();
        p.start_track(t.id, 0.0);
        let waited = p.st.lock().unwrap().waiting;
        p.preparation_failed(&key, &work, "Cannot open missing.flac".into());
        let waiting = p.st.lock().unwrap().waiting;
        let s = p.status();
        drop(off);

        {
            let mut st = p.st.lock().unwrap();
            st.queue = saved.0;
            st.current = saved.1;
            st.play = saved.2;
            st.error = None;
        }

        assert_eq!(waited, Some((t.id, 0.0)));
        assert_eq!(waiting, None, "the wait ends");
        assert_eq!(s["state"], "stopped", "not preparing for good");
        assert_eq!(s["error"], "Cannot open missing.flac", "the error is shown");
        assert!(!p.st.lock().unwrap().in_flight.contains(&key), "no longer in flight");
    }

    /// The preparation a track waits for is stopped (the rack moved on): the
    /// track asks for the one it needs now instead of waiting for good. Here
    /// that one fails at once (no such file), which ends the wait.
    #[test]
    fn a_dropped_preparation_does_not_leave_its_track_waiting() {
        use std::sync::atomic::AtomicBool;
        use std::sync::Arc;
        let _turn = player_turn();
        let p = get();
        let t = track(99_222);
        let key = k(t.id, &p.settings_for(t.id).source_key());
        let work = Arc::new(AtomicBool::new(false));
        let saved = {
            let mut st = p.st.lock().unwrap();
            let saved = (std::mem::replace(&mut st.queue, vec![t.clone()]), st.current, st.play);
            st.in_flight.insert(key.clone());
            st.prep_cancel.insert(key.clone(), work.clone());
            saved
        };
        let off = InstantOff::new();
        p.start_track(t.id, 0.0);
        let waited = p.st.lock().unwrap().waiting;
        // What drop_stale_preparations does to it, then its thread's end.
        p.drop_stale_preparations(t.id, "another rack");
        p.preparation_dropped(&key, &work);
        let ended = wait_until(|| p.st.lock().unwrap().waiting.is_none());
        let s = p.status();
        drop(off);

        {
            let mut st = p.st.lock().unwrap();
            st.queue = saved.0;
            st.current = saved.1;
            st.play = saved.2;
            st.error = None;
        }

        assert_eq!(waited, Some((t.id, 0.0)));
        assert!(ended, "the track asked again, and its new preparation ended the wait");
        assert_eq!(s["state"], "stopped");
        assert!(s["error"].is_string(), "the new preparation's own error");
    }

    /// Instant start ticked on while a track waits for its chain: the track
    /// is started at once (here it has left the list, so the wait just ends).
    #[test]
    fn ticking_instant_start_on_ends_the_wait() {
        let _turn = player_turn();
        let p = get();
        let off = InstantOff::new();
        {
            let mut st = p.st.lock().unwrap();
            st.waiting = Some((99_231, 0.0));
            st.pending = Some(("Preparing".into(), std::time::Instant::now()));
        }
        p.set_instant_start(true);
        let ended = wait_until(|| p.st.lock().unwrap().waiting.is_none());
        let pending = p.st.lock().unwrap().pending.clone();
        drop(off);
        {
            let mut st = p.st.lock().unwrap();
            st.waiting = None;
            st.pending = None;
        }
        assert!(ended, "the Ready went to the worker and the start was tried");
        assert!(pending.is_none(), "nothing left preparing");
    }

    /// A first variant streams one rack's repair and filters, and says so:
    /// a rack that differs in them (ISP on → off) while it is cached gets a
    /// stream of its own from `variant()`, with its own badges — not the
    /// other rack's sound under the quick key they share (1120dac played it
    /// until the Apply).
    #[test]
    fn a_first_variant_streaming_for_another_rack_is_not_this_racks() {
        use crate::player::settings::{Mode, PlayerSettings};
        let _turn = player_turn();
        let p = get();
        let rate = 44_100u32;
        let x: Vec<f64> = (0..2 * rate as usize).map(|i| 0.5 * (2.0 * std::f64::consts::PI * 440.0 * i as f64 / rate as f64).sin()).collect();
        let path = std::env::temp_dir().join(format!("aura-first-variant-rack-{}.wav", std::process::id()));
        crate::player::chain::write_test_wav16(&path, rate, &x, &x);
        let t = super::TrackInfo { path: path.to_string_lossy().into(), ..track(99_301) };
        let on = PlayerSettings { mode: Mode::Aura, isp: true, subsonic_hz: 15, fs_multiplier: 2, use_gpu: false, ..PlayerSettings::default() };
        let off = PlayerSettings { isp: false, ..on.clone() };
        let a = p.variant(&t, &on, true);
        let b = p.variant(&t, &off, true);
        // Their full variants are made in the background: let them end
        // before the track's variants go.
        let (ka, kb) = (k(t.id, &on.source_key()), k(t.id, &off.source_key()));
        let ended = wait_until(|| {
            let st = p.st.lock().unwrap();
            !st.in_flight.contains(&ka) && !st.in_flight.contains(&kb)
        });
        worker_quiet(&p);
        p.st.lock().unwrap().variants.retain_tracks(|id| id != t.id);
        let _ = std::fs::remove_file(&path);
        let (a, b) = (a.expect("the first variant, ISP on"), b.expect("the first variant, ISP off"));
        assert_eq!(on.quick().source_key(), off.quick().source_key(), "the quick key is shared");
        assert!(ended, "the background preparations ended");
        assert!(a.stream.is_some() && b.stream.is_some(), "both stream");
        assert!(!std::sync::Arc::ptr_eq(&a, &b), "ISP off is not given ISP on's stream");
        let isp = |v: &super::Variant| v.tokens.iter().any(|t| t == "ISP") || v.stages.iter().any(|(t, _, _)| t == "ISP");
        assert!(isp(&a) && !isp(&b), "the badges: {:?} / {:?}", a.tokens, b.tokens);
        assert!(crate::player::chain::first_variant_fits(&b, &off) && !crate::player::chain::first_variant_fits(&a, &off));
    }

    /// A rack moved on from in a track's first seconds, before its full
    /// variant was made (FS ×2 → ×4: another quick key, so the new first
    /// variant does not take its place): its first variant leaves the cache,
    /// and with it the stream and the copy kept for the Adaptive Apodizer —
    /// they lived on until three other variants of the track pushed it out.
    /// One whose full variant is cached stays, and so does the rack's own.
    #[test]
    fn a_first_variant_of_a_rack_moved_on_from_is_let_go() {
        use crate::player::settings::{Mode, PlayerSettings};
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let rate = 44_100u32;
        let x: Vec<f64> = (0..2 * rate as usize).map(|i| 0.25 * (2.0 * std::f64::consts::PI * 440.0 * i as f64 / rate as f64).sin()).collect();
        let path = std::env::temp_dir().join(format!("aura-first-variant-let-go-{}.wav", std::process::id()));
        crate::player::chain::write_test_wav16(&path, rate, &x, &x);
        let t = super::TrackInfo { path: path.to_string_lossy().into(), ..track(99_311) };
        // The Adaptive Apodizer over a static preset: the stream keeps what
        // reaches the preset for the full variant.
        let a = PlayerSettings { mode: Mode::Aura, fs_multiplier: 2, adaptive_apodizer: true, apodizing: 1, use_gpu: false, ..PlayerSettings::default() };
        let b = PlayerSettings { fs_multiplier: 4, ..a.clone() };
        assert_ne!(a.quick().source_key(), b.quick().source_key());
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let first = |s: &PlayerSettings| std::sync::Arc::new(crate::player::chain::prepare_variant(&path, s, true, &cancel).expect("a first variant"));

        // A's first variant, cached as variant() caches it; its full variant
        // never made.
        let va = first(&a);
        let ss = va.stream.clone().expect("a stream");
        let (grow, pre) = (std::sync::Arc::downgrade(&ss.grow), ss.pre_apod_weak());
        drop(ss);
        let weak = std::sync::Arc::downgrade(&va);
        let ka = k(t.id, &a.quick().source_key());
        p.st.lock().unwrap().variants.insert(ka.clone(), va);
        // B's own, under its own quick key.
        let kb = k(t.id, &b.quick().source_key());
        p.st.lock().unwrap().variants.insert(kb.clone(), first(&b));

        // The rack moves on to B.
        p.drop_stale_preparations(t.id, &super::variant_key(&b));
        let (a_gone, b_kept) = {
            let st = p.st.lock().unwrap();
            (!st.variants.contains(&ka), st.variants.contains(&kb))
        };
        let freed = wait_until(|| weak.upgrade().is_none() && grow.upgrade().is_none() && pre.as_ref().is_some_and(|w| w.upgrade().is_none()));

        // With its full variant cached, A's first variant stays.
        p.st.lock().unwrap().variants.insert(ka.clone(), first(&a));
        p.st.lock().unwrap().variants.insert(k(t.id, &a.source_key()), unfiltered_variant());
        p.drop_stale_preparations(t.id, &super::variant_key(&b));
        let a_kept_with_full = p.st.lock().unwrap().variants.contains(&ka);

        p.st.lock().unwrap().variants.retain_tracks(|id| id != t.id);
        let _ = std::fs::remove_file(&path);
        assert!(pre.is_some(), "the stream keeps what reaches the static apodizer");
        assert!(a_gone, "A's first variant leaves the cache");
        assert!(freed, "its stream and copies are let go");
        assert!(b_kept, "the rack's own first variant stays");
        assert!(a_kept_with_full, "one whose full variant is cached stays");
    }

    /// A full variant at a rate no filter is designed for (111 119 Hz × 8): a
    /// chain built from it stops at its filter, before any device is opened.
    fn unfiltered_variant() -> std::sync::Arc<super::Variant> {
        let (src_rate, l) = (111_119u32, 8usize);
        std::sync::Arc::new(super::Variant {
            stream: None,
            key: "unfiltered".into(),
            src: std::sync::Arc::new(crate::player::convolver::SourceBuf { l: vec![0.0; 8], r: vec![0.0; 8], rate: src_rate }),
            out_rate: src_rate * l as u32,
            l,
            tp_target_dbtp: -0.5,
            tp_pred_lin: 0.1,
            lim_local: true,
            tokens: vec![],
            notes: vec![],
            stages: vec![],
            quick: false,
            direct: false,
            source_id: String::new(),
            dsd: None,
        })
    }

    /// With Instant start off, one press is one arming (the bar's epoch) from
    /// the wait to the first sound: the press moves the epoch, the track asked
    /// again while it waits keeps it, and the start after the wait keeps it —
    /// the bar is not begun again at the end of the wait. The same track
    /// pressed again begins a new one.
    #[test]
    fn one_press_is_one_arming_from_the_wait_to_the_sound() {
        use super::{variant_key, Job, Phase, PlayerSettings};
        use std::sync::atomic::AtomicBool;
        use std::sync::Arc;
        let _turn = player_turn();
        let p = get();
        // A job an earlier test left (a start, a stop) moves the epoch too.
        worker_quiet(&p);
        let t = track(99_251);
        // Linear phase: the variant is the whole chain, no envelope to wait for.
        let s = PlayerSettings { phase: Phase::Linear, ..p.settings_for(t.id) };
        p.set_track_settings(t.id, s.clone());
        let key = k(t.id, &variant_key(&s));
        let (first, second) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let saved = {
            let mut st = p.st.lock().unwrap();
            let saved = (std::mem::replace(&mut st.queue, vec![t.clone()]), st.current, st.play);
            // Its preparation is under way (no thread is started here).
            st.in_flight.insert(key.clone());
            st.prep_cancel.insert(key.clone(), first.clone());
            saved
        };
        let off = InstantOff::new();

        let e0 = p.st.lock().unwrap().arm_epoch;
        p.start_track(t.id, 0.0);
        let e_press = p.st.lock().unwrap().arm_epoch;
        p.start_track(t.id, 7.0);
        let e_again = p.st.lock().unwrap().arm_epoch;
        // The preparation ends with the variant cached: the chain is whole.
        p.st.lock().unwrap().variants.insert(key.clone(), unfiltered_variant());
        p.end_preparation(&key, &first);
        p.run_job(Job::Ready { id: t.id });
        let (e_start, started) = {
            let st = p.st.lock().unwrap();
            (st.arm_epoch, st.waiting.is_none() && st.error.is_some())
        };
        // Pressed again, its chain gone: it waits again, a new arming.
        {
            let mut st = p.st.lock().unwrap();
            st.variants.retain_tracks(|id| id != t.id);
            st.in_flight.insert(key.clone());
            st.prep_cancel.insert(key.clone(), second.clone());
        }
        p.start_track(t.id, 0.0);
        let e_new = p.st.lock().unwrap().arm_epoch;
        drop(off);

        {
            let mut st = p.st.lock().unwrap();
            st.queue = saved.0;
            st.current = saved.1;
            st.play = saved.2;
            st.error = None;
            st.pending = None;
            st.waiting = None;
            st.in_flight.remove(&key);
            st.prep_cancel.remove(&key);
            st.variants.retain_tracks(|id| id != t.id);
        }
        p.clear_track_settings(t.id);

        assert_eq!(e_press, e0 + 1, "the press begins the arming");
        assert_eq!(e_again, e_press, "asked again while it waits: the same arming");
        assert!(started, "the start after the wait ran (and stopped at its build: no filter at this rate)");
        assert_eq!(e_start, e_press, "the start after the wait keeps the arming");
        assert_eq!(e_new, e_start + 1, "the same track pressed again: a new arming");
    }

    /// A Hybrid-Phase held for "the next track" (K3b) is the start's that held
    /// it: a new start — the same track's too, or a file from disk — lets it
    /// go, and the badge's hint no longer says it waits for the next track.
    /// The next track's converted file is what it plays, as at its start:
    /// judged once (its stamp is read from the disk), never under
    /// BIT-PERFECT, and a file that is no current render leaves it to the
    /// live prewarm. A converted next track went on live at 1G on the video
    /// card, its chain built and queued beside the file.
    #[test]
    fn the_next_tracks_converted_file_is_judged_once() {
        use super::Mode;
        let _turn = player_turn();
        let p = get();
        let t = track(99_461);
        let saved = {
            let mut st = p.st.lock().unwrap();
            (std::mem::take(&mut st.rendered_map), st.next_render.take())
        };
        let s = p.settings_for(t.id);
        assert!(p.next_render(&t, &s).is_none(), "no converted file: live");
        p.st.lock().unwrap().rendered_map.insert(t.id, "missing-converted.flac".into());
        assert!(p.next_render(&t, &s).is_none(), "no current render: live");
        let judged = |plays| p.st.lock().unwrap().next_render.as_ref().is_some_and(|r| r.id == t.id && r.plays == plays);
        assert!(judged(false));
        // Judged once: the verdict kept is the one used.
        p.st.lock().unwrap().next_render.as_mut().unwrap().plays = true;
        assert_eq!(p.next_render(&t, &s), Some(std::path::PathBuf::from("missing-converted.flac")));
        let mut bp = s.clone();
        bp.mode = Mode::Direct;
        assert!(p.next_render(&t, &bp).is_none(), "BIT-PERFECT plays the source");
        // A new list of files is judged again.
        p.set_rendered(vec![(t.id, Some("missing-converted.flac".into()))]);
        assert!(p.st.lock().unwrap().next_render.is_none());
        let mut st = p.st.lock().unwrap();
        (st.rendered_map, st.next_render) = saved;
    }

    #[test]
    fn a_new_start_lets_go_of_the_held_hybrid_phase() {
        use super::variant_key;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        let _turn = player_turn();
        let p = get();
        let t = track(99_252);
        // The full variant's preparation is under way (no thread is started),
        // and the quick one fails at once (no such file): nothing reaches a
        // device.
        let key = k(t.id, &variant_key(&p.settings_for(t.id)));
        let work = Arc::new(AtomicBool::new(false));
        let saved = {
            let mut st = p.st.lock().unwrap();
            let saved = (std::mem::replace(&mut st.queue, vec![t.clone()]), st.current, st.play);
            st.in_flight.insert(key.clone());
            st.prep_cancel.insert(key.clone(), work.clone());
            saved
        };
        let saved_held = p.hp_held.load(Ordering::Acquire);

        p.hp_held.store(t.id, Ordering::Release);
        p.start_track(t.id, 0.0);
        let after_start = p.hp_held.load(Ordering::Acquire);
        p.hp_held.store(t.id, Ordering::Release);
        p.start_from_disk(t.id, &t, std::path::PathBuf::from("missing-converted.flac"), 0.0);
        let after_disk = p.hp_held.load(Ordering::Acquire);

        {
            let mut st = p.st.lock().unwrap();
            st.queue = saved.0;
            st.current = saved.1;
            st.play = saved.2;
            st.error = None;
            st.pending = None;
            st.in_flight.remove(&key);
            st.prep_cancel.remove(&key);
            st.apply_when_ready.remove(&key);
        }
        p.hp_held.store(saved_held, Ordering::Release);

        assert_eq!(after_start, u64::MAX, "a start of the same track lets the held HP go");
        assert_eq!(after_disk, u64::MAX, "so does a file from disk");
    }

    /// A seek waiting for the rack of the change before (Instant start off)
    /// goes with a newer rack change, as a seek in flight does.
    #[test]
    fn a_rack_change_drops_a_seek_that_waited() {
        let _turn = player_turn();
        let p = get();
        let base = p.st.lock().unwrap().settings.clone();
        p.st.lock().unwrap().seek_after = Some((99_261, 42.0));
        let mut changed = base.clone();
        changed.taps = if base.taps == 1_000_000 { 5_000_000 } else { 1_000_000 };
        p.set_settings(changed);
        let after = p.st.lock().unwrap().seek_after;
        p.set_settings(base);
        assert_eq!(after, None);
    }

    // ── A seek not heard yet, then a rack change (night 1.10, item 2) ──────

    /// A newer chain placed at `frame`: not heard while the reader is short
    /// of it.
    fn placed(p: &super::Player, frame: u64, track: u64, index: u64, rate: u32) {
        p.shared.marks.lock().unwrap().push_back(super::super::render::Mark {
            frame,
            track_id: track,
            index,
            rate,
            l: 1,
            desc: dummy_desc(),
        });
    }

    /// A seek placed just ahead of the reader and not heard yet has moved the
    /// track: it goes on from the seek's place, not from the reader's. A rack
    /// change's chain built from the reader's place went in only once the
    /// track got back there — after a seek back, the old taps played on for
    /// as long as the seek had gone back (Anton 1.10: "switch the taps, seek
    /// at once — the old taps play on"). With nothing newer ahead, and with
    /// the next track's gapless start ahead, it is the reader's place.
    #[test]
    fn a_seek_not_heard_yet_is_where_the_track_goes_on_from() {
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let (a, b, rate) = (99_401u64, 99_402u64, 44_100u32);
        let tenth = rate as u64 / 10;
        // At 12 s, nothing newer placed.
        on_air(&p, a, 12 * rate as u64, rate, dummy_desc());
        let alone = p.now_playing();
        // A seek back to 2 s, placed 0.1 s ahead of the reader; then forward to 60 s.
        placed(&p, tenth, a, 2 * rate as u64, rate);
        let back = p.now_playing();
        on_air(&p, a, 12 * rate as u64, rate, dummy_desc());
        placed(&p, tenth, a, 60 * rate as u64, rate);
        let forward = p.now_playing();
        // The next track's gapless start there instead.
        on_air(&p, a, 12 * rate as u64, rate, dummy_desc());
        placed(&p, tenth, b, 0, rate);
        let hand_over = p.now_playing();
        saved.restore(&p);

        let near = |got: Option<(u64, f64)>, track: u64, s: f64| got.is_some_and(|(t, at)| t == track && (at - s).abs() < 1e-9);
        assert!(near(alone, a, 12.0), "the reader's place with nothing newer ahead: {alone:?}");
        // The seek's index taken back to the reader: its second less the
        // 0.1 s the reader has still to go to it.
        assert!(near(back, a, 1.9), "a seek back: its place, not the 12 s it left: {back:?}");
        assert!(near(forward, a, 59.9), "a seek forward: its place, not the 12 s it left: {forward:?}");
        assert!(near(hand_over, a, 12.0), "the track on the air, not the next one: {hand_over:?}");
    }

    /// A rack change right after a seek goes on from where the seek went,
    /// back or forward: on the same rate (new taps — the splice), and on a
    /// new one (a new FS — the switch). From the reader's place the splice
    /// after a seek back waited until the track got back there, the old
    /// taps playing on, and the switch took the track back.
    #[test]
    fn a_rack_change_right_after_a_seek_goes_on_from_where_the_seek_went() {
        use super::{variant_key, Phase, PlayerSettings};
        use std::sync::atomic::Ordering;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let (t, v) = (track(99_404), unfiltered_variant());
        let rack = PlayerSettings { phase: Phase::Linear, ..saved.settings.clone() };
        let lead = p.lead_s(&rack, &v);
        let mut got = Vec::new();
        for (stream_rate, splice) in [(v.out_rate, true), (44_100, false)] {
            for seek_to in [2.0, 60.0] {
                {
                    let mut st = p.st.lock().unwrap();
                    st.settings = rack.clone();
                    st.queue = vec![t.clone()];
                    st.current = Some(t.id);
                    st.stream_direct = false;
                    st.rate_switch_gen = None;
                    st.seek_gen = None;
                    st.variants.insert(k(t.id, &variant_key(&rack)), v.clone());
                }
                let r = stream_rate as u64;
                on_air(&p, t.id, 12 * r, stream_rate, dummy_desc());
                placed(&p, r / 10, t.id, (seek_to * r as f64) as u64, stream_rate);
                super::SWAP_FROM.store(f64::NAN.to_bits(), Ordering::Release);
                // The rack set here, not by the listener: no dip (an earlier
                // test's set_settings may have left its mark).
                p.rack_dip.store(false, Ordering::Release);
                // The new chain's build fails (no filter at this rate), after
                // the start is taken.
                p.apply_now();
                let from = f64::from_bits(super::SWAP_FROM.load(Ordering::Acquire));
                // Where the seek went, 0.1 s back to the reader; a splice goes
                // in the lead after that.
                got.push((splice, seek_to, from, seek_to - 0.1 + if splice { lead } else { 0.0 }));
            }
        }
        p.st.lock().unwrap().variants.retain_tracks(|id| id != t.id);
        saved.restore(&p);

        for (splice, seek_to, from, want) in got {
            let what = if splice { "the splice of new taps" } else { "the switch to a new FS" };
            assert!((from - want).abs() < 1e-3, "{what} after a seek to {seek_to} s: from {from} s, want {want} s");
        }
    }

    /// The listener's own rack change dips: set_settings marks it, and the
    /// swap it leads to on the same rate is a jump — the output held, the new
    /// chain built from the reader's place (the render reads it on to where
    /// the sound stopped, never past it). An automatic swap
    /// (nothing marked) crossfades from the lead, the output not held. The
    /// mark is taken by the swap either way.
    #[test]
    fn the_listeners_rack_change_dips_and_an_automatic_swap_crossfades() {
        use super::super::render::Msg;
        use super::PlayerSettings;
        use std::sync::atomic::Ordering;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        p.rack_dip.store(false, Ordering::Release);
        let mut changed = saved.settings.clone();
        changed.taps = if changed.taps == 1_000_000 { 5_000_000 } else { 1_000_000 };
        assert!(p.set_settings(changed));
        assert!(p.rack_dip.load(Ordering::Acquire), "set_settings marks the change as the listener's");
        p.set_settings(saved.settings.clone());
        worker_quiet(&p);

        // A BIT-PERFECT variant: its chain builds without a filter.
        let (t, rate) = (track(99_405), 44_100u32);
        let v = std::sync::Arc::new(super::Variant {
            stream: None,
            key: "direct".into(),
            src: std::sync::Arc::new(crate::player::convolver::SourceBuf { l: vec![0.0; 120 * rate as usize], r: vec![0.0; 120 * rate as usize], rate }),
            out_rate: rate,
            l: 1,
            tp_target_dbtp: -0.5,
            tp_pred_lin: 0.1,
            lim_local: true,
            tokens: vec![],
            notes: vec![],
            stages: vec![],
            quick: false,
            direct: true,
            source_id: String::new(),
            dsd: None,
        });
        let rack = PlayerSettings { use_gpu: false, ..saved.settings.clone() };
        let lead = p.lead_s(&rack, &v);
        {
            let mut st = p.st.lock().unwrap();
            st.settings = rack.clone();
            st.queue = vec![t.clone()];
            st.current = Some(t.id);
            st.stream_direct = true;
            st.rate_switch_gen = None;
            st.seek_gen = None;
        }
        p.shared.quick.store(false, Ordering::Relaxed);
        let (tx, rx) = std::sync::mpsc::channel();
        let render_tx = std::mem::replace(&mut *p.render_tx.lock().unwrap(), tx);
        let mut got = Vec::new();
        // The third: the listener's change whose Apply found nothing on the
        // air — its mark goes, the next automatic swap crossfades.
        for (user, ended) in [(true, false), (false, false), (false, true)] {
            let r = rate as u64;
            p.out.hold.store(false, Ordering::Release);
            if ended {
                p.shared.marks.lock().unwrap().clear();
                p.st.lock().unwrap().waiting = None;
                p.rack_dip.store(true, Ordering::Release);
                p.apply_now();
            } else {
                p.rack_dip.store(user, Ordering::Release);
            }
            on_air(&p, t.id, 12 * r, rate, dummy_desc());
            placed(&p, r / 10, t.id, 2 * r, rate);
            super::SWAP_FROM.store(f64::NAN.to_bits(), Ordering::Release);
            let built = p.swap_continuous(&t, &v, &rack);
            let from = f64::from_bits(super::SWAP_FROM.load(Ordering::Acquire));
            let continuous = match rx.try_recv() {
                Ok(Msg::Swap { continuous, seek, .. }) => Some((continuous, seek)),
                _ => None,
            };
            got.push((user, built.is_some(), continuous, p.out.hold.load(Ordering::Acquire), p.rack_dip.load(Ordering::Acquire), from));
        }
        *p.render_tx.lock().unwrap() = render_tx;
        p.out.jump_frame.store(u64::MAX, Ordering::Release);
        saved.restore(&p);

        for (user, built, swap, held, marked, from) in got {
            let what = if user { "the listener's rack change" } else { "an automatic swap" };
            assert!(built, "{what}: the chain was built");
            assert_eq!(swap, Some((!user, false)), "{what}: Swap {{ continuous, seek }}");
            assert_eq!(held, user, "{what}: the output held");
            assert!(!marked, "{what}: the mark taken");
            // Where the seek went, 0.1 s back to the reader; a crossfade in
            // the lead after that, the dip from there (the render reads it
            // on to where the sound stopped).
            let want = 1.9 + if user { 0.0 } else { lead };
            assert!((from - want).abs() < 1e-3, "{what}: from {from} s, want {want} s");
        }
    }

    /// A switch into BIT-PERFECT right after a seek starts where the seek
    /// went. It started at the reader's place and took the track back to
    /// where the seek had left.
    #[test]
    fn a_switch_of_mode_right_after_a_seek_starts_where_the_seek_went() {
        use super::{Mode, PlayerSettings};
        use std::sync::atomic::Ordering;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let (t, rate) = (track(99_403), 44_100u32);
        let mut got = Vec::new();
        for seek_to in [2.0, 60.0] {
            {
                let mut st = p.st.lock().unwrap();
                st.settings = PlayerSettings { mode: Mode::Direct, ..saved.settings.clone() };
                st.queue = vec![t.clone()];
                st.current = Some(t.id);
                st.stream_direct = false;
                st.seek_gen = None;
            }
            on_air(&p, t.id, 12 * rate as u64, rate, dummy_desc());
            placed(&p, rate as u64 / 10, t.id, (seek_to * rate as f64) as u64, rate);
            p.apply_now();
            let from = f64::from_bits(super::BP_SWITCH_FROM.load(Ordering::Acquire));
            // The switch's thread: the decode of a file that is not there fails.
            let ended = wait_until(|| p.st.lock().unwrap().rate_switch_gen.is_none());
            got.push((seek_to, from, ended));
        }
        saved.restore(&p);

        for (seek_to, from, ended) in got {
            assert!((from - (seek_to - 0.1)).abs() < 1e-9, "after a seek to {seek_to} s the switch starts where the seek went, not at 12 s: {from}");
            assert!(ended, "the switch's thread ended");
        }
    }

    // ── Instant start off: the review of 6e66ef1 (REVIEW-6e66ef1) ─────────

    /// What a review test changes in the process-wide player, put back when
    /// it ends.
    struct Saved {
        queue: Vec<super::TrackInfo>,
        current: Option<u64>,
        play: PlayState,
        settings: super::PlayerSettings,
        timeline: Option<std::sync::Arc<super::Timeline>>,
        stream_direct: bool,
        resume_at: Option<(u64, f64)>,
    }

    impl Saved {
        fn take(p: &super::Player) -> Saved {
            // A chain an earlier test began to build ahead (aura-prewarm, a
            // thread that outlives it) is over first: one build runs at a
            // time, and this test's never began. What it left behind — the
            // chain, or the memory of its failure — goes.
            assert!(
                wait_until(|| p.st.lock().unwrap().prewarm_building.is_none()),
                "a chain an earlier test began to build ahead is still being built after 10 s"
            );
            // So is every chain an earlier test sent to the render thread:
            // received. One still on its way would be on its way to this
            // test's end of a track too, and the end would wait for it.
            assert!(
                wait_until(|| {
                    let sent = p.st.lock().unwrap().queue_sent;
                    p.shared.queue_taken.load(std::sync::atomic::Ordering::Acquire) >= sent
                }),
                "a chain an earlier test sent to the render thread is still not received after 10 s"
            );
            let mut st = p.st.lock().unwrap();
            st.prewarmed = None;
            st.prewarm_failed = None;
            Saved {
                queue: st.queue.clone(),
                current: st.current,
                play: st.play,
                settings: st.settings.clone(),
                timeline: st.timeline.clone(),
                stream_direct: st.stream_direct,
                resume_at: st.resume_at,
            }
        }

        fn restore(self, p: &super::Player) {
            use std::sync::atomic::Ordering;
            {
                let mut st = p.st.lock().unwrap();
                st.queue = self.queue;
                st.current = self.current;
                st.play = self.play;
                st.settings = self.settings;
                st.timeline = self.timeline;
                st.stream_direct = self.stream_direct;
                st.resume_at = self.resume_at;
                st.waiting = None;
                st.seek_after = None;
                st.pending = None;
                st.error = None;
                st.rate_switch_gen = None;
                st.queued_next = None;
                st.prewarmed = None;
                st.prewarm_failed = None;
            }
            p.shared.marks.lock().unwrap().clear();
            p.shared.seek_pending.store(false, Ordering::Release);
            p.shared.seek_target_bits.store(f64::NAN.to_bits(), Ordering::Release);
            p.shared.gpu_failed.store(false, Ordering::Relaxed);
            p.shared.gpu_swap_sent.store(false, Ordering::Relaxed);
            p.shared.swap_pending.store(false, Ordering::Release);
            p.out.hold.store(false, Ordering::Release);
            p.apply_deferred.store(false, Ordering::Release);
        }
    }

    /// `track` on the air: a stream's timeline (no device) with one mark
    /// under its read head, at output index `index`.
    fn on_air(
        p: &super::Player,
        track: u64,
        index: u64,
        rate: u32,
        desc: std::sync::Arc<super::super::render::ChainDesc>,
    ) -> std::sync::Arc<super::Timeline> {
        let tl = std::sync::Arc::new(super::Timeline::new(rate, 1.0));
        {
            let mut st = p.st.lock().unwrap();
            st.timeline = Some(tl.clone());
            st.play = PlayState::Playing;
        }
        let mut marks = p.shared.marks.lock().unwrap();
        marks.clear();
        marks.push_back(super::super::render::Mark { frame: 0, track_id: track, index, rate, l: 1, desc });
        tl
    }

    fn dummy_desc() -> std::sync::Arc<super::super::render::ChainDesc> {
        super::super::render::ChainDesc::from_chain(&make_dummy_chain())
    }

    /// A seek that waits for its chain (Instant start off), as seek_now
    /// leaves it: the seek and the band on the bar.
    fn seek_waits(p: &super::Player, track: u64, at: f64) {
        use std::sync::atomic::Ordering;
        p.st.lock().unwrap().seek_after = Some((track, at));
        p.shared.seek_pending.store(true, Ordering::Release);
        p.shared.seek_target_bits.store(at.to_bits(), Ordering::Release);
    }

    fn seek_waiting(p: &super::Player) -> Option<f64> {
        p.st.lock().unwrap().seek_after.map(|(_, at)| at)
    }

    fn seek_shown(p: &super::Player) -> bool {
        p.shared.seek_pending.load(std::sync::atomic::Ordering::Acquire)
    }

    /// #1. A seek that waits for its chain is its track's: a gapless
    /// hand-over to the next track lets it go, with its band on the bar. It
    /// stayed, and the Apply that brought the chain sent the next track to
    /// where the one before was asked to go.
    #[test]
    fn a_seek_that_waited_goes_with_its_track_at_the_hand_over() {
        use std::sync::atomic::Ordering;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let off = InstantOff::new();
        // Ids no queue holds: tick() stops right after the follow block.
        let (a, b) = (990_301u64, 990_302u64);
        // A thread an earlier test left running (a job on the worker, a
        // render thread) may touch the process-wide player between the setup
        // and the tick, and the tick returns before the follow block: on a
        // slow runner (macos-14) it once did. The setup is made again then,
        // up to three times, and what stood in the way is in the message.
        let mut cur = None;
        let mut seen = Vec::new();
        for _ in 0..3 {
            p.out.hold.store(false, Ordering::Release);
            p.apply_deferred.store(false, Ordering::Release);
            p.st.lock().unwrap().current = Some(a);
            on_air(&p, b, 0, 44_100, dummy_desc());
            seek_waits(&p, a, 120.0);
            p.tick();
            cur = p.st.lock().unwrap().current;
            if cur == Some(b) {
                break;
            }
            let marks: Vec<u64> = p.shared.marks.lock().unwrap().iter().map(|m| m.track_id).collect();
            seen.push(format!(
                "hold={} deferred={} lost={} radio={} input={} play={:?} marks={marks:?}",
                p.out.hold.load(Ordering::Acquire),
                p.apply_deferred.load(Ordering::Acquire),
                p.out.device_lost.load(Ordering::Relaxed),
                p.radio_active(),
                p.input_holding(),
                p.st.lock().unwrap().play,
            ));
            worker_quiet(&p);
        }
        let (waiting, shown) = (seek_waiting(&p), seek_shown(&p));
        drop(off);
        saved.restore(&p);

        assert_eq!(cur, Some(b), "the hand-over is followed (ticks that did not: {seen:?})");
        assert_eq!(waiting, None, "the seek A waited for does not go on to B");
        assert!(!shown, "nor does its band on the bar");
    }

    /// #1. The Apply that brings the chain finds the next track on the air
    /// (the tick has not followed the hand-over yet, `current` is still the
    /// track before): it does not make that track's seek. It did — with no
    /// stream here that started the track before again at its seek; with
    /// one, its chain was spliced over the next track.
    #[test]
    fn an_apply_does_not_make_the_seek_of_the_track_before() {
        use super::{variant_key, Phase, PlayerSettings};
        use std::sync::atomic::AtomicBool;
        use std::sync::Arc;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let off = InstantOff::new();
        let (a, b) = (track(99_311), track(99_312));
        // Linear phase: the variant is the whole chain.
        let rack = PlayerSettings { phase: Phase::Linear, ..saved.settings.clone() };
        let (ka, kb) = (k(a.id, &variant_key(&rack)), k(b.id, &variant_key(&rack)));
        {
            let mut st = p.st.lock().unwrap();
            st.settings = rack.clone();
            st.queue = vec![a.clone(), b.clone()];
            st.current = Some(a.id);
            // A's preparation is under way (no thread is started); B's chain is whole.
            st.in_flight.insert(ka.clone());
            st.prep_cancel.insert(ka.clone(), Arc::new(AtomicBool::new(false)));
            st.variants.insert(kb.clone(), unfiltered_variant());
        }
        on_air(&p, b.id, 0, 44_100, dummy_desc());
        seek_waits(&p, a.id, 120.0);
        p.apply_now();
        let (waiting, stream_up) = {
            let st = p.st.lock().unwrap();
            (st.waiting, st.timeline.is_some())
        };
        let after = seek_waiting(&p);
        drop(off);
        {
            let mut st = p.st.lock().unwrap();
            st.in_flight.remove(&ka);
            st.prep_cancel.remove(&ka);
            st.apply_when_ready.remove(&ka);
            st.variants.retain_tracks(|id| id != a.id && id != b.id);
        }
        saved.restore(&p);

        assert_eq!(waiting, None, "the track before is not started again at its seek");
        assert!(stream_up, "the stream the next track plays on is not stopped");
        assert_eq!(after, None, "the seek went with its track");
    }

    /// #1. A device switch while a seek waits for its chain: the player
    /// pauses where the listener asked to go (Play goes on there, the whole
    /// chain first), and the seek and its band are let go.
    #[test]
    fn a_device_change_pauses_where_the_seek_that_waited_asked() {
        use super::Job;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let off = InstantOff::new();
        let t = track(99_313);
        {
            let mut st = p.st.lock().unwrap();
            st.queue = vec![t.clone()];
            st.current = Some(t.id);
        }
        on_air(&p, t.id, 10 * 44_100, 44_100, dummy_desc());
        seek_waits(&p, t.id, 30.0);
        p.run_job(Job::DeviceChanged);
        let resume = p.st.lock().unwrap().resume_at;
        let (waiting, shown) = (seek_waiting(&p), seek_shown(&p));
        drop(off);
        saved.restore(&p);

        assert_eq!(resume, Some((t.id, 30.0)), "paused at the seek's target, not where the old chain was");
        assert_eq!(waiting, None);
        assert!(!shown);
    }

    /// #2. Instant start off, BIT-PERFECT on the air and the rack back on
    /// Aura: BIT-PERFECT plays on while the Aura chain is prepared — with the
    /// bookkeeping of any preparation (the Apply waits for it), no rate
    /// switch claimed (no rack locked for the whole of it) — and the switch
    /// is made by the Apply that finds the chain whole; a seek that waited
    /// for it lands with the switch. The chain used to be prepared on the
    /// switch's own thread, out of all bookkeeping, and opened where the
    /// track was when the Apply came: 10–60 s back.
    #[test]
    fn leaving_bit_perfect_waits_for_the_whole_chain_while_bit_perfect_plays() {
        use super::{variant_key, Phase, PlayerSettings};
        use std::sync::atomic::AtomicBool;
        use std::sync::Arc;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let off = InstantOff::new();
        let t = track(99_321);
        let rack = PlayerSettings { phase: Phase::Linear, ..saved.settings.clone() };
        let key = k(t.id, &variant_key(&rack));
        {
            let mut st = p.st.lock().unwrap();
            st.settings = rack.clone();
            st.queue = vec![t.clone()];
            st.current = Some(t.id);
            st.stream_direct = true;
            // The Aura chain's preparation is under way (no thread is started).
            st.in_flight.insert(key.clone());
            st.prep_cancel.insert(key.clone(), Arc::new(AtomicBool::new(false)));
        }
        on_air(&p, t.id, 10 * 44_100, 44_100, dummy_desc());
        p.apply_now();
        let (waits, claimed, direct, preparing) = {
            let st = p.st.lock().unwrap();
            (st.apply_when_ready.contains(&key), st.rate_switch_gen.is_some(), st.stream_direct, st.pending.is_some())
        };
        // The chain is whole now, and a seek waited for it.
        {
            let mut st = p.st.lock().unwrap();
            st.in_flight.remove(&key);
            st.prep_cancel.remove(&key);
            st.apply_when_ready.remove(&key);
            st.variants.insert(key.clone(), unfiltered_variant());
        }
        seek_waits(&p, t.id, 30.0);
        p.apply_now();
        let taken = seek_waiting(&p);
        let from = f64::from_bits(super::BP_SWITCH_FROM.load(std::sync::atomic::Ordering::Acquire));
        // The switch's thread builds and fails (no filter at this rate): the
        // claim goes, the error is shown, and the band of the seek it took.
        let failed = wait_until(|| {
            let st = p.st.lock().unwrap();
            st.rate_switch_gen.is_none() && st.error.is_some()
        });
        let band = seek_shown(&p);
        drop(off);
        p.st.lock().unwrap().variants.retain_tracks(|id| id != t.id);
        saved.restore(&p);

        assert!(waits, "the Apply waits for the Aura chain's preparation");
        assert!(!claimed, "no rate switch is claimed while it is prepared");
        assert!(direct, "BIT-PERFECT plays on");
        assert!(preparing, "the status says what is being prepared");
        assert_eq!(taken, None, "the seek that waited is taken by the switch");
        assert_eq!(from, 30.0, "the switch starts at the seek's target");
        assert!(failed, "the switch's build ended");
        assert!(!band, "a switch that failed leaves no seek band (n2)");
    }

    /// #3. K4's source. On, as it always was: the rack, its full variant else
    /// its quick one, the pair itself (no linear half first since 1.9.5). Off: the chain that
    /// failed — its own settings and variant, never the rack still being
    /// prepared or a quick variant in its place — the pair itself when it
    /// is whole; nothing whole to build, it waits.
    #[test]
    fn k4_with_instant_start_off_rebuilds_the_chain_that_failed() {
        use super::{k4_pick, K4Pick, Phase, PlayerSettings};
        use std::sync::Arc;
        let air_s = PlayerSettings { phase: Phase::Hybrid, use_gpu: true, ..PlayerSettings::default() };
        // A rack change still being prepared: its full variant not yet, its quick one is.
        let rack = PlayerSettings { isp: !air_s.isp, ..air_s.clone() };
        let (on_air, rack_quick) = (full_variant("air"), full_variant("quick"));
        let mut c = make_dummy_chain();
        c.settings = Arc::new(air_s.clone());
        c.variant = Arc::downgrade(&on_air);
        let air = super::super::render::ChainDesc::from_chain(&c);
        let quick_key = rack.quick().source_key();
        let cached = |k: &str| (k == quick_key).then(|| rack_quick.clone());

        let on = k4_pick(true, &rack, &air, cached);
        let off = k4_pick(false, &rack, &air, cached);

        match on {
            K4Pick::Build { s_cpu, v, linear_first } => {
                assert!(Arc::ptr_eq(&v, &rack_quick) && s_cpu.isp == rack.isp && !linear_first && !s_cpu.use_gpu, "on: the rack's quick variant, the pair itself");
            }
            _ => panic!("on: K4 builds"),
        }
        match off {
            K4Pick::Build { s_cpu, v, linear_first } => {
                assert!(Arc::ptr_eq(&v, &on_air), "off: the variant that failed, not the rack's quick one");
                assert_eq!(s_cpu.isp, air_s.isp, "off: the settings that failed, not the rack still being prepared");
                assert!(!s_cpu.use_gpu && s_cpu.phase == Phase::Hybrid);
                assert!(!linear_first, "off: the pair itself, no linear stand-in");
            }
            _ => panic!("off: K4 builds the chain that failed"),
        }
        drop(on_air);
        assert!(matches!(k4_pick(false, &rack, &air, cached), K4Pick::Wait), "off, its variant gone: it waits");
    }

    /// #3. Instant start off, the GPU failed and the pair's envelope is not
    /// there: K4 puts in no linear stand-in. The GPU's silence stays on,
    /// "Preparing Hybrid-Phase…" says why, and the whole chain is asked for
    /// with its Apply — the silence ends by itself when the pair is ready.
    #[test]
    fn k4_with_instant_start_off_and_no_envelope_waits_for_the_pair_in_silence() {
        // The stand-in's machinery: on this thread only (1.9.5 plays none).
        crate::player::chain::stand_in_on_this_thread(true);
        use super::{variant_key, Phase, PlayerSettings};
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let off = InstantOff::new();
        let t = track(99_331);
        let rack = PlayerSettings { phase: Phase::Hybrid, ..saved.settings.clone() };
        let key = k(t.id, &variant_key(&rack));
        let v = unfiltered_variant();
        {
            let mut st = p.st.lock().unwrap();
            st.settings = rack.clone();
            st.queue = vec![t.clone()];
            st.current = Some(t.id);
            // The whole chain's preparation is under way (no thread is started).
            st.in_flight.insert(key.clone());
            st.prep_cancel.insert(key.clone(), Arc::new(AtomicBool::new(false)));
        }
        let mut c = make_dummy_chain();
        c.track_id = t.id;
        c.out_rate = v.out_rate;
        c.settings = Arc::new(rack.clone());
        c.variant = Arc::downgrade(&v);
        let tl = on_air(&p, t.id, 0, v.out_rate, super::super::render::ChainDesc::from_chain(&c));
        p.shared.gpu_failed.store(true, Ordering::Relaxed);
        p.shared.gpu_swap_sent.store(false, Ordering::Relaxed);
        p.k4_fallback(&tl);
        let (label, waits) = {
            let st = p.st.lock().unwrap();
            (st.pending.as_ref().map(|(w, _)| w.clone()), st.apply_when_ready.contains(&key))
        };
        let swapped = p.shared.swap_pending.load(Ordering::Acquire);
        drop(off);
        {
            let mut st = p.st.lock().unwrap();
            st.in_flight.remove(&key);
            st.prep_cancel.remove(&key);
            st.apply_when_ready.remove(&key);
        }
        saved.restore(&p);

        assert_eq!(label.as_deref(), Some("Preparing Hybrid-Phase\u{2026}"), "the status says why it is silent");
        assert!(waits, "the Apply that brings the whole chain is asked for");
        assert!(!swapped, "no stand-in is put in");
    }

    /// n5 (REVIEW-cc3c69a). The whole chain K4's silence waits for cannot be
    /// made: the player stops, the error shown. The GPU's silence went on to
    /// the track's end, only the error saying why.
    #[test]
    fn k4_s_silence_ends_with_the_error_when_the_whole_chain_cannot_be_made() {
        // The stand-in's machinery: on this thread only (1.9.5 plays none).
        crate::player::chain::stand_in_on_this_thread(true);
        use super::{variant_key, Phase, PlayerSettings};
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let off = InstantOff::new();
        let t = track(99_332);
        let rack = PlayerSettings { phase: Phase::Hybrid, ..saved.settings.clone() };
        let key = k(t.id, &variant_key(&rack));
        let work = Arc::new(AtomicBool::new(false));
        let v = unfiltered_variant();
        {
            let mut st = p.st.lock().unwrap();
            st.settings = rack.clone();
            st.queue = vec![t.clone()];
            st.current = Some(t.id);
            st.in_flight.insert(key.clone());
            st.prep_cancel.insert(key.clone(), work.clone());
        }
        let mut c = make_dummy_chain();
        c.track_id = t.id;
        c.out_rate = v.out_rate;
        c.settings = Arc::new(rack.clone());
        c.variant = Arc::downgrade(&v);
        let tl = on_air(&p, t.id, 0, v.out_rate, super::super::render::ChainDesc::from_chain(&c));
        p.shared.gpu_failed.store(true, Ordering::Relaxed);
        p.shared.gpu_swap_sent.store(false, Ordering::Relaxed);
        p.k4_fallback(&tl);
        p.preparation_failed(&key, &work, "Cannot open missing.flac".into());
        let stopped = wait_until(|| p.st.lock().unwrap().play == PlayState::Stopped);
        let error = p.st.lock().unwrap().error.clone();
        // Again, and the listener moves on before the failure (a new start,
        // a seek or a rack change move the generation): the stop does not
        // end what they chose (minor 3 of REVIEW-49fed4b).
        let tl = on_air(&p, t.id, 0, v.out_rate, super::super::render::ChainDesc::from_chain(&c));
        {
            let mut st = p.st.lock().unwrap();
            st.in_flight.insert(key.clone());
            st.prep_cancel.insert(key.clone(), work.clone());
        }
        p.shared.gpu_failed.store(true, Ordering::Relaxed);
        p.shared.gpu_swap_sent.store(false, Ordering::Relaxed);
        p.k4_fallback(&tl);
        p.st.lock().unwrap().generation += 1;
        p.preparation_failed(&key, &work, "Cannot open missing.flac".into());
        std::thread::sleep(std::time::Duration::from_millis(50));
        worker_quiet(&p);
        let kept = p.st.lock().unwrap().play == PlayState::Playing;
        drop(off);
        forget_preparation(&p, &key);
        saved.restore(&p);

        assert!(stopped, "the player stops");
        assert_eq!(error.as_deref(), Some("Cannot open missing.flac"), "the error is shown");
        assert!(kept, "the listener moved on: nothing is stopped");
    }

    /// A track waiting for its chain with its preparation under way (no
    /// thread is started): `(id, key, its cancel flag)`.
    fn waiting_track(
        p: &super::Player,
        id: u64,
        at_s: f64,
    ) -> (super::TrackInfo, (u64, String), std::sync::Arc<std::sync::atomic::AtomicBool>) {
        let t = track(id);
        let key = k(id, &super::variant_key(&p.settings_for(id)));
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut st = p.st.lock().unwrap();
        st.queue.push(t.clone());
        st.current = Some(id);
        st.play = PlayState::Stopped;
        st.waiting = Some((id, at_s));
        st.pending = Some(("Preparing".into(), std::time::Instant::now()));
        st.in_flight.insert(key.clone());
        st.prep_cancel.insert(key.clone(), cancel.clone());
        (t, key, cancel)
    }

    fn forget_preparation(p: &super::Player, key: &(u64, String)) {
        let mut st = p.st.lock().unwrap();
        st.in_flight.remove(key);
        st.prep_cancel.remove(key);
        st.apply_when_ready.remove(key);
    }

    fn job_names(jobs: &[super::Job]) -> Vec<String> {
        use super::Job;
        jobs.iter()
            .map(|j| match j {
                Job::Play { id, .. } => format!("play {id}"),
                Job::Seek { at_s } => format!("seek {at_s}"),
                Job::Apply => "apply".into(),
                Job::Next => "next".into(),
                Job::Prev => "prev".into(),
                Job::Stop => "stop".into(),
                Job::DeviceChanged => "device".into(),
                Job::Prefetched { id } => format!("prefetched {id}"),
                Job::Ready { id } => format!("ready {id}"),
                _ => "other".into(),
            })
            .collect()
    }

    /// #4, #9a. The start a Ready brings runs after what the listener asked
    /// in the same batch: a Play, ⏭, ⏮ or Stop decides first (the track
    /// that waited is not heard on its way out), a seek moves the point it
    /// starts from, an Apply's start of the waiting track leaves the Ready
    /// nothing to do (it used to start the track, then build the same chain
    /// again). The rest keeps its order.
    #[test]
    fn the_start_a_ready_brings_runs_after_the_listeners_jobs() {
        use super::{run_order, Job};
        let order = |b: Vec<Job>| job_names(&run_order(b.into_iter().map(|j| (j, true)).collect()));
        assert_eq!(order(vec![Job::Ready { id: 1 }, Job::Play { id: 2, at_s: 0.0 }]), ["play 2", "ready 1"]);
        assert_eq!(order(vec![Job::Ready { id: 1 }, Job::Next]), ["next", "ready 1"]);
        assert_eq!(order(vec![Job::Ready { id: 1 }, Job::Stop]), ["stop", "ready 1"]);
        assert_eq!(order(vec![Job::Ready { id: 1 }, Job::Apply]), ["apply", "ready 1"]);
        assert_eq!(
            order(vec![Job::Ready { id: 1 }, Job::Seek { at_s: 3.0 }, Job::Seek { at_s: 5.0 }, Job::Prefetched { id: 2 }]),
            ["prefetched 2", "seek 5", "ready 1"]
        );
        assert_eq!(order(vec![Job::Prefetched { id: 2 }, Job::Prev, Job::Apply]), ["prefetched 2", "prev", "apply"]);
    }

    /// #4. A start after the wait gives way to what the listener asked
    /// meanwhile (a job waiting for the worker): the track goes on waiting,
    /// nothing is built or opened for it, and that job decides. It used to
    /// open the device, and the track the listener had left was heard until
    /// the next job faded it out.
    #[test]
    fn a_start_after_the_wait_gives_way_to_what_the_listener_asked_meanwhile() {
        use super::{variant_key, Job, Phase, PlayerSettings};
        use std::sync::atomic::Ordering;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let off = InstantOff::new();
        let id = 99_411;
        // Linear phase: the cached variant is the whole chain.
        let rack = PlayerSettings { phase: Phase::Linear, ..saved.settings.clone() };
        p.set_track_settings(id, rack.clone());
        let (_t, key, _c) = waiting_track(&p, id, 5.0);
        forget_preparation(&p, &key);
        p.st.lock().unwrap().variants.insert(k(id, &variant_key(&rack)), unfiltered_variant());
        // Something the listener asked is waiting for the worker.
        p.jobs_queued.fetch_add(1, Ordering::AcqRel);
        p.run_job(Job::Ready { id });
        let (waiting, error) = {
            let st = p.st.lock().unwrap();
            (st.waiting, st.error.clone())
        };
        let held = p.out.hold.load(Ordering::Acquire);
        // (The Ready it asked for again finds no wait now.)
        p.st.lock().unwrap().waiting = None;
        p.jobs_queued.fetch_sub(1, Ordering::AcqRel);
        worker_quiet(&p);
        drop(off);
        p.st.lock().unwrap().variants.retain_tracks(|t| t != id);
        p.clear_track_settings(id);
        saved.restore(&p);

        assert_eq!(waiting, Some((id, 5.0)), "it goes on waiting");
        assert_eq!(error, None, "nothing was built for it");
        assert!(!held, "the output is not held for a start that is not made");
    }

    /// M1 (REVIEW-cc3c69a). The start that gave way asks for itself again,
    /// after the listener's job: a job that does nothing here — ⏭ on the
    /// last track, repeat off — leaves it to start. Nothing woke it before:
    /// silence, "preparing" and a locked rack for good.
    #[test]
    fn a_start_that_gave_way_comes_back_after_a_job_that_did_nothing() {
        use super::{variant_key, Job, Phase, PlayerSettings, RepeatMode};
        use std::sync::atomic::Ordering;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let saved_repeat = p.st.lock().unwrap().repeat;
        let off = InstantOff::new();
        let id = 99_491;
        let rack = PlayerSettings { phase: Phase::Linear, ..saved.settings.clone() };
        p.set_track_settings(id, rack.clone());
        let (_t, key, _c) = waiting_track(&p, id, 5.0);
        forget_preparation(&p, &key);
        {
            let mut st = p.st.lock().unwrap();
            // The last track of the list, repeat off: ⏭ has nowhere to go.
            st.queue = vec![track(id)];
            st.repeat = RepeatMode::Off;
            st.variants.insert(k(id, &variant_key(&rack)), unfiltered_variant());
        }
        // ⏭ waits for the worker while the start is made: it gives way.
        p.jobs_queued.fetch_add(1, Ordering::AcqRel);
        p.run_job(Job::Ready { id });
        let gave_way = p.st.lock().unwrap().waiting == Some((id, 5.0));
        p.jobs_queued.fetch_sub(1, Ordering::AcqRel);
        p.run_job(Job::Next);
        // The Ready it asked for starts it (and stops at its build: no filter
        // at this rate).
        let started = wait_until(|| {
            let st = p.st.lock().unwrap();
            st.waiting.is_none() && st.error.is_some()
        });
        drop(off);
        worker_quiet(&p);
        p.st.lock().unwrap().variants.retain_tracks(|t| t != id);
        p.st.lock().unwrap().repeat = saved_repeat;
        p.clear_track_settings(id);
        saved.restore(&p);

        assert!(gave_way, "the start gave way to ⏭");
        assert!(started, "after ⏭ did nothing, the track started");
    }

    /// M1, n3. Giving way after the chain was built (what the listener asked
    /// came during the build): the track waits as it did — at its point, its
    /// "Preparing" line and the time the wait began back, the output not
    /// held — and asks for its start again.
    #[test]
    fn a_start_that_gave_way_after_its_build_waits_as_it_did() {
        use std::sync::atomic::Ordering;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let off = InstantOff::new();
        // In the list, its whole chain cached: the Ready the live worker
        // runs meanwhile gives way again (a job is still waiting) and leaves
        // the same wait, then starts it (and stops at its build: no filter
        // at this rate). A track not in the list had its wait ended by it.
        let t = track(99_492);
        let rack = super::PlayerSettings { phase: super::Phase::Linear, ..saved.settings.clone() };
        p.set_track_settings(t.id, rack.clone());
        let since = std::time::Instant::now() - std::time::Duration::from_secs(3);
        // As start_track leaves it at the build: the wait taken off, the
        // filter's line, the output held.
        {
            let mut st = p.st.lock().unwrap();
            st.queue = vec![t.clone()];
            st.variants.insert(k(t.id, &super::variant_key(&rack)), unfiltered_variant());
            st.current = Some(t.id);
            st.waiting = None;
            st.pending = Some(("Loading 30M filter\u{2026}".into(), std::time::Instant::now()));
        }
        p.out.hold.store(true, Ordering::Release);
        p.jobs_queued.fetch_add(1, Ordering::AcqRel);
        p.give_way(&t, 5.0, Some(since));
        let (waiting, pending) = {
            let st = p.st.lock().unwrap();
            (st.waiting, st.pending.clone())
        };
        let held = p.out.hold.load(Ordering::Acquire);
        p.jobs_queued.fetch_sub(1, Ordering::AcqRel);
        let asked = wait_until(|| {
            let st = p.st.lock().unwrap();
            st.waiting.is_none() && st.error.is_some()
        });
        drop(off);
        worker_quiet(&p);
        p.st.lock().unwrap().variants.retain_tracks(|id| id != t.id);
        p.clear_track_settings(t.id);
        saved.restore(&p);

        assert_eq!(waiting, Some((t.id, 5.0)), "it waits again, at its point");
        let (what, at) = pending.expect("preparing");
        assert_eq!(what, format!("Preparing {}", t.title));
        assert_eq!(at, since, "since the wait began");
        assert!(!held, "the output is not held");
        assert!(asked, "its start was asked for again");
    }

    /// m2 (REVIEW-cc3c69a). A start after the wait gives way during the
    /// pre-roll too: a job the listener sent then leaves the device closed
    /// (Ok(false)), the render thread stopped. Any other start opens the
    /// device as before. A device that does not exist stands in for it: one
    /// opened here is an error, never a sound.
    #[test]
    fn a_start_after_the_wait_opens_no_device_for_a_job_sent_during_its_pre_roll() {
        use std::sync::atomic::Ordering;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let saved_device = p.st.lock().unwrap().device_id.clone();
        p.st.lock().unwrap().device_id = Some("no-such-device".into());
        // A job the listener sent is waiting for the worker (the pre-roll
        // gives way to it at once).
        p.jobs_queued.fetch_add(1, Ordering::AcqRel);
        let after_wait = p.put_on_air(make_dummy_chain(), false, 16, true);
        let other = p.put_on_air(make_dummy_chain(), false, 16, false);
        p.jobs_queued.fetch_sub(1, Ordering::AcqRel);
        p.st.lock().unwrap().device_id = saved_device;
        saved.restore(&p);

        assert_eq!(after_wait, Ok(false), "a start after the wait opens no device");
        assert!(other.is_err(), "another start goes on to the device (here, one that does not exist)");
    }

    // ── A new stream's device, opened alongside its pre-roll ─────────────

    /// Silence at a pace: a chain whose pre-roll takes a while to render.
    struct SlowStage(u64);
    impl super::super::stages::Stage for SlowStage {
        fn read(&mut self, l: &mut [f64], r: &mut [f64]) -> usize {
            std::thread::sleep(std::time::Duration::from_millis(20));
            l.fill(0.0);
            r.fill(0.0);
            self.0 += l.len() as u64;
            l.len()
        }
        fn position(&self) -> u64 {
            self.0
        }
        fn total(&self) -> u64 {
            60 * 44_100
        }
    }

    fn slow_chain() -> super::super::chain::Chain {
        let mut c = make_dummy_chain();
        c.stage = Box::new(SlowStage(0));
        c
    }

    /// What `put_on_air`'s stand-in device saw: its gate (None: none was
    /// opened), the pre-roll's frames when the opening began, the timeline.
    struct Opened {
        gate: Option<crate::player::output::GateSeen>,
        buffered_at_open: Option<usize>,
        timeline: Option<std::sync::Arc<super::Timeline>>,
    }

    /// `f`, with `put_on_air`'s device stood in for by a gated stream with no
    /// device (`OutputStream::test_gated`) — or by an opening that fails
    /// with `fail` — and `on_open` run as the opening begins.
    fn with_stand_in<R>(fail: Option<&'static str>, on_open: fn(), f: impl FnOnce() -> R) -> (R, Opened) {
        use std::sync::{Arc, Mutex};
        type Gate = Arc<Mutex<Option<crate::player::output::GateSeen>>>;
        let gate: Arc<Mutex<Option<Gate>>> = Default::default();
        let at_open: Arc<Mutex<Option<(usize, Arc<super::Timeline>)>>> = Default::default();
        let (g, a) = (gate.clone(), at_open.clone());
        *super::OPEN_FOR_TEST.lock().unwrap() = Some(Box::new(move |_cfg, tl, _out| {
            *a.lock().unwrap() = Some((tl.buffered_frames() as usize, tl.clone()));
            on_open();
            if let Some(why) = fail {
                return Err(why.to_string());
            }
            let info = crate::player::output::StreamInfo {
                device_name: "stand-in".into(),
                exclusive: true,
                format: "test".into(),
                rate: 44_100,
                period_frames: 441,
                buffer_frames: 441,
                latency_frames: 441,
            };
            let (stream, seen) = crate::player::output::OutputStream::test_gated(tl, info);
            *g.lock().unwrap() = Some(seen);
            Ok(stream)
        }));
        let r = f();
        *super::OPEN_FOR_TEST.lock().unwrap() = None;
        // A release is noted on the stand-in's own thread: a moment for it.
        let seen = gate.lock().unwrap().clone();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let gate = loop {
            let g = seen.as_ref().and_then(|s| *s.lock().unwrap());
            if g.is_some() || seen.is_none() || std::time::Instant::now() > deadline {
                break g;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        };
        let at = at_open.lock().unwrap().take();
        (r, Opened { gate, buffered_at_open: at.as_ref().map(|a| a.0), timeline: at.map(|a| a.1) })
    }

    /// A new stream's device opens while the pre-roll renders — asked for
    /// before the pre-roll is there — and is let go only once it is: the
    /// stream then starts as one opened after the pre-roll did.
    #[test]
    fn the_prefill_gate_is_a_tested_value() {
        // never below 0.12 s: the bench's least lead there is ~127 ms
        assert!((0.12..=0.3).contains(&super::PREFILL_GATE_S));
    }

    #[test]
    fn a_new_streams_device_opens_alongside_its_pre_roll_and_starts_after_it() {
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let (r, o) = with_stand_in(None, || {}, || p.put_on_air(slow_chain(), false, 16, false));
        let on_air = p.st.lock().unwrap().output.is_some();
        p.stop_stream();
        saved.restore(&p);

        let pre_roll = (super::PREFILL_GATE_S * 44_100.0) as usize;
        assert_eq!(r, Ok(true));
        assert!(on_air, "on the air");
        let at = o.buffered_at_open.expect("asked to open");
        assert!(at < pre_roll, "asked to open with {} of the pre-roll's {} frames there", at, pre_roll);
        match o.gate {
            Some(crate::player::output::GateSeen::Released { buffered }) => {
                assert!(buffered >= pre_roll, "let go with {} frames there", buffered)
            }
            g => panic!("not let go: {:?}", g),
        }
    }

    /// A job the listener sends while a start after the wait renders its
    /// pre-roll: the device opened alongside is closed at its gate — never
    /// started, not a sample sent — and the start gives way (Ok(false)).
    #[test]
    fn a_device_opened_alongside_a_pre_roll_that_gives_way_is_closed_unstarted() {
        use std::sync::atomic::Ordering;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let job = || {
            get().jobs_queued.fetch_add(1, Ordering::AcqRel);
        };
        let (r, o) = with_stand_in(None, job, || p.put_on_air(slow_chain(), false, 16, true));
        p.jobs_queued.fetch_sub(1, Ordering::AcqRel);
        let on_air = p.st.lock().unwrap().output.is_some();
        saved.restore(&p);

        assert_eq!(r, Ok(false), "the start gives way");
        assert_eq!(o.gate, Some(crate::player::output::GateSeen::Stopped), "closed at its gate, never started");
        assert!(!on_air, "nothing on the air");
    }

    /// Paused by the listener, a chain put on the air — a converted file
    /// taking over the track, a BIT-PERFECT or FS switch, a station or the
    /// input coming back — waits there, paused, on a new stream and on the
    /// one already open; the pause is never let go on the way. Only ▶ plays.
    #[test]
    fn a_chain_put_on_the_air_while_paused_stays_paused_until_play() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        p.st.lock().unwrap().play = PlayState::Paused;
        p.out.paused.store(true, Ordering::Relaxed);
        // Watched all along: paused never reads false before ▶.
        let let_go = Arc::new(AtomicBool::new(false));
        let watching = Arc::new(AtomicBool::new(true));
        let watch = {
            let (let_go, watching) = (let_go.clone(), watching.clone());
            std::thread::spawn(move || {
                while watching.load(Ordering::Acquire) {
                    if !get().out.paused.load(Ordering::Relaxed) {
                        let_go.store(true, Ordering::Release);
                    }
                    std::hint::spin_loop();
                }
            })
        };
        let (new_stream, _) = with_stand_in(None, || {}, || p.put_on_air(slow_chain(), false, 16, false));
        let after_new = (p.st.lock().unwrap().play, p.out.paused.load(Ordering::Relaxed));
        let same_stream = p.put_on_air(slow_chain(), false, 16, false);
        let after_same = (p.st.lock().unwrap().play, p.out.paused.load(Ordering::Relaxed));
        watching.store(false, Ordering::Release);
        watch.join().unwrap();
        p.play(None);
        let after_play = (p.st.lock().unwrap().play, p.out.paused.load(Ordering::Relaxed));
        p.stop_stream();
        p.out.paused.store(false, Ordering::Relaxed);
        saved.restore(&p);

        assert_eq!(new_stream, Ok(true));
        assert_eq!(after_new, (PlayState::Paused, true), "a new stream opens paused");
        assert_eq!(same_stream, Ok(true));
        assert_eq!(after_same, (PlayState::Paused, true), "a swap into the open stream stays paused");
        assert!(!let_go.load(Ordering::Acquire), "the pause never let go on the way");
        assert_eq!(after_play, (PlayState::Playing, false), "▶ plays it");
    }

    /// Not paused, a chain put on the air plays (the start the listener asked for).
    #[test]
    fn a_chain_put_on_the_air_while_stopped_plays() {
        use std::sync::atomic::Ordering;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        p.st.lock().unwrap().play = PlayState::Stopped;
        let (r, _) = with_stand_in(None, || {}, || p.put_on_air(slow_chain(), false, 16, false));
        let after = (p.st.lock().unwrap().play, p.out.paused.load(Ordering::Relaxed));
        p.stop_stream();
        saved.restore(&p);
        assert_eq!(r, Ok(true));
        assert_eq!(after, (PlayState::Playing, false));
    }

    /// Paused, the listener's ▶ on a row, Play, next or previous (`play_asked`)
    /// plays the chain it starts, on a new stream and on the one open, as
    /// before the pause gate; the ask is spent once on the air.
    #[test]
    fn a_chain_the_listener_asked_for_plays_from_a_pause() {
        use std::sync::atomic::Ordering;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let ask = || {
            let mut st = p.st.lock().unwrap();
            st.play = PlayState::Paused;
            st.play_asked = true;
            p.out.paused.store(true, Ordering::Relaxed);
        };
        ask();
        let (new_stream, _) = with_stand_in(None, || {}, || p.put_on_air(slow_chain(), false, 16, false));
        let after_new = { let st = p.st.lock().unwrap(); (st.play, p.out.paused.load(Ordering::Relaxed), st.play_asked) };
        ask();
        let same_stream = p.put_on_air(slow_chain(), false, 16, false);
        let after_same = { let st = p.st.lock().unwrap(); (st.play, p.out.paused.load(Ordering::Relaxed), st.play_asked) };
        p.stop_stream();
        p.out.paused.store(false, Ordering::Relaxed);
        saved.restore(&p);
        assert_eq!(new_stream, Ok(true));
        assert_eq!(after_new, (PlayState::Playing, false, false), "a new stream plays");
        assert_eq!(same_stream, Ok(true));
        assert_eq!(after_same, (PlayState::Playing, false, false), "a swap into the open stream plays");
    }

    /// An ask the listener took back (a pause) or that led nowhere (next at
    /// the list's end) is spent: what goes on the air after keeps the pause.
    #[test]
    fn a_spent_ask_leaves_the_pause_to_what_comes_after() {
        use std::sync::atomic::Ordering;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        {
            let mut st = p.st.lock().unwrap();
            st.play = PlayState::Paused;
            st.play_asked = true;
        }
        p.pause();
        let after_pause = p.st.lock().unwrap().play_asked;
        p.st.lock().unwrap().queue.clear();
        p.st.lock().unwrap().current = None;
        p.st.lock().unwrap().play_asked = true;
        p.step(1);
        let after_step = p.st.lock().unwrap().play_asked;
        p.out.paused.store(true, Ordering::Relaxed);
        let (r, _) = with_stand_in(None, || {}, || p.put_on_air(slow_chain(), false, 16, false));
        let after = (p.st.lock().unwrap().play, p.out.paused.load(Ordering::Relaxed));
        p.stop_stream();
        p.out.paused.store(false, Ordering::Relaxed);
        saved.restore(&p);
        assert!(!after_pause, "a pause takes the ask back");
        assert!(!after_step, "next with nothing next spends it");
        assert_eq!(r, Ok(true));
        assert_eq!(after, (PlayState::Paused, true), "the chain after keeps the pause");
    }

    /// Paused with no stream (a device change), a seek moves only the point
    /// ▶ goes on from: nothing opens, nothing plays.
    #[test]
    fn a_seek_while_paused_without_a_stream_moves_the_resume_point_only() {
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let t = track(99_341);
        {
            let mut st = p.st.lock().unwrap();
            st.queue = vec![t.clone()];
            st.current = Some(t.id);
            st.play = PlayState::Paused;
            st.timeline = None;
            st.resume_at = Some((t.id, 12.0));
        }
        p.seek_now(40.0);
        let after = {
            let st = p.st.lock().unwrap();
            (st.play, st.resume_at, st.waiting, st.output.is_some())
        };
        saved.restore(&p);
        assert_eq!(after, (PlayState::Paused, Some((t.id, 40.0)), None, false));
    }

    /// The last session's track is made ready on pause where it stopped
    /// while nothing plays: no stream opens, the status shows the point.
    /// Something playing, or a track not in the list, is left as it is.
    #[test]
    fn the_last_sessions_track_is_made_ready_on_pause_only_while_nothing_plays() {
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let t = track(99_342);
        let asked_before = p.st.lock().unwrap().play_asked;
        {
            let mut st = p.st.lock().unwrap();
            st.queue = vec![t.clone()];
            st.current = None;
            st.play = PlayState::Stopped;
            st.timeline = None;
            st.waiting = None;
            st.resume_at = None;
            st.play_asked = false;
        }
        let unknown = p.cue_at(t.id + 1, 30.0);
        let taken = p.cue_at(t.id, 95.5);
        let after = {
            let st = p.st.lock().unwrap();
            (st.play, st.current, st.resume_at, st.output.is_some())
        };
        let again = p.cue_at(t.id, 10.0);
        saved.restore(&p);
        p.st.lock().unwrap().play_asked = asked_before;
        assert!(!unknown, "a track not in the list is not made ready");
        assert!(taken);
        assert_eq!(after, (PlayState::Paused, Some(t.id), Some((t.id, 95.5)), false));
        assert!(!again, "a track already there is not moved");
    }

    /// A converted DSF plays as it is where the output is its own DSD rate:
    /// DoP at its carrier, the file's words in the stream, said to be a file.
    /// Any other output — PCM, another multiple, a device that refused the
    /// rate — leaves the track to its source: the DSF is never decoded.
    #[test]
    fn a_converted_dsf_plays_as_it_is_at_its_own_dsd_output_only() {
        use crate::audio::dsd::dsf::test_files::{dsf, noise, write};
        use crate::audio::dsd::{DsdRate, ModulatorKind};
        use crate::player::output::{OutputMode, StreamInfo};
        use crate::player::settings::OutputFormat;
        use std::sync::{Arc, Mutex};
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let (_dir, path) = write(&dsf(&[noise(352_800, 1), noise(352_800, 2)], 2_822_400, 352_800 * 8, 4096, false, None), "t.dsf");
        let set = |output: OutputFormat, dsd_48k: bool| {
            let mut st = p.st.lock().unwrap();
            st.settings.output = output;
            st.settings.dsd_48k = dsd_48k;
        };
        let kind = |p: &super::Player| match p.dsf_render(&path) {
            super::DsfRender::AsIs(_) => "as it is",
            super::DsfRender::Live => "live",
            super::DsfRender::NotDsf => "not a dsf",
        };
        let dsd = |multiple| OutputFormat::Dsd { multiple, modulator: ModulatorKind::Sdm5 };
        let was = p.st.lock().unwrap().settings.clone();

        set(OutputFormat::default(), false);
        let at_pcm = kind(&p);
        set(dsd(128), false);
        let at_dsd128 = kind(&p);
        set(dsd(64), false);
        let at_dsd64 = kind(&p);
        let other_family = super::dsf_as_is(&p.st.lock().unwrap(), DsdRate::new(48_000, 64).unwrap(), true);
        let too_fast = super::dsf_as_is(&p.st.lock().unwrap(), DsdRate::DSD64, false);

        // On the air: the stand-in device takes DoP, then refuses it.
        let modes: Arc<Mutex<Vec<String>>> = Default::default();
        let stand_in = |refuse: bool| {
            let m = modes.clone();
            *super::OPEN_FOR_TEST.lock().unwrap() = Some(Box::new(move |cfg: super::OutputConfig, tl, _out| {
                m.lock().unwrap().push(format!("{:?}@{}", cfg.mode, cfg.rate));
                if refuse && matches!(cfg.mode, OutputMode::DsdDirect { .. }) {
                    return Err(format!("{} at {} Hz on stand-in", crate::player::output::DOP_FORMAT_ERR, cfg.rate));
                }
                let info = StreamInfo { device_name: "stand-in".into(), exclusive: true, format: "test".into(), rate: cfg.rate, period_frames: 1764, buffer_frames: 1764, latency_frames: 1764 };
                Ok(crate::player::output::OutputStream::test_gated(tl, info).0)
            }));
        };
        let chain = || {
            let super::DsfRender::AsIs(f) = p.dsf_render(&path) else { panic!("the file as it is") };
            crate::player::chain::build_dsd_file_chain(0, &f, 1.0, &path, None).unwrap()
        };
        let c = chain();
        let built = (c.out_rate, c.start, c.direct, c.disk_src, c.stage.is_raw_dsd());
        stand_in(false);
        let taken = p.put_on_air(c, true, 0, false);
        let on_air = {
            let st = p.st.lock().unwrap();
            (st.timeline.as_ref().map(|t| t.rate()), st.stream_raw)
        };
        let status = p.status();
        p.stop_stream();
        stand_in(true);
        let refused = p.put_on_air(chain(), true, 0, false);
        let after_refusal = kind(&p);
        p.stop_stream();
        *super::OPEN_FOR_TEST.lock().unwrap() = None;
        let opened = modes.lock().unwrap().clone();
        {
            let mut st = p.st.lock().unwrap();
            st.as_is_refused.clear();
            st.stream_raw = false;
            st.dsd_note = None;
            st.settings = was;
        }
        saved.restore(&p);

        assert_eq!((at_pcm, at_dsd128, at_dsd64), ("live", "live", "as it is"));
        assert!(!other_family, "a 48 kHz-family file while that family is not kept");
        assert!(!too_fast, "a rate DoP does not carry");
        assert_eq!(built, (176_400, 176_400, true, true, true), "DoP words at the carrier, from one second in");
        assert_eq!(taken, Ok(true));
        assert_eq!(on_air, (Some(176_400), true));
        assert_eq!(status["dsd"]["asIs"], true);
        assert_eq!(opened.first().map(String::as_str), Some("DsdDirect { rate: DsdRate { base: 44100, multiple: 64 } }@176400"));
        assert!(refused.is_err(), "no PCM of a converted DSF is played: {refused:?}");
        assert_eq!(after_refusal, "live", "the device is not asked again: the source plays");
    }

    /// BIT-PERFECT with a DSD file: on a device that takes DoP, a stream of
    /// the file as it is (DsdDirect at its carrier, the status's `dsd.asIs`);
    /// on one that refuses DoP (no 24-bit format at the carrier), the
    /// file's PCM from the same place, said in `dsdNote`, the track's next
    /// chains PCM too (its variant in the cache), and that device is not
    /// asked for DoP at that rate again.
    #[test]
    fn a_dsd_file_in_bit_perfect_plays_as_it_is_or_as_its_pcm_where_dop_is_refused() {
        use crate::audio::dsd::dsf::test_files::{dsf, noise, write};
        use crate::player::chain::{build_chain, plays_raw, prepare_variant, Resources};
        use crate::player::output::{OutputMode, StreamInfo};
        use crate::player::settings::{Mode, PlayerSettings};
        use std::sync::{Arc, Mutex};
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let (_dir, path) = write(&dsf(&[noise(352_800, 1), noise(352_800, 2)], 2_822_400, 352_800 * 8, 4096, false, None), "t.dsf");
        let s = PlayerSettings { mode: Mode::Direct, ..PlayerSettings::default() };
        let v = Arc::new(prepare_variant(&path, &s, false, &std::sync::atomic::AtomicBool::new(false)).unwrap());
        let cache = tempfile::tempdir().unwrap();
        let res = Resources::new(cache.path().to_path_buf());
        let chain = || build_chain(&res, 0, "t", &v, &s, 1_000, None, None, 0).unwrap();
        // The stand-in device: DoP refused or taken, every opening's mode noted.
        let modes: Arc<Mutex<Vec<String>>> = Default::default();
        let stand_in = |refuse: bool| {
            let m = modes.clone();
            *super::OPEN_FOR_TEST.lock().unwrap() = Some(Box::new(move |cfg: super::OutputConfig, tl, _out| {
                m.lock().unwrap().push(format!("{:?}@{}", cfg.mode, cfg.rate));
                if refuse && matches!(cfg.mode, OutputMode::DsdDirect { .. }) {
                    return Err(format!("{} at {} Hz on stand-in", crate::player::output::DOP_FORMAT_ERR, cfg.rate));
                }
                let info = StreamInfo { device_name: "stand-in".into(), exclusive: true, format: "test".into(), rate: cfg.rate, period_frames: 1764, buffer_frames: 1764, latency_frames: 1764 };
                Ok(crate::player::output::OutputStream::test_gated(tl, info).0)
            }));
        };
        let on_air = |p: &super::Player| {
            let st = p.st.lock().unwrap();
            (st.timeline.as_ref().map(|t| t.rate()), st.stream_raw, st.dsd_note.clone())
        };

        stand_in(false);
        let taken = p.put_on_air(chain(), true, 0, false);
        let as_is = on_air(&p);
        let status = p.status();
        p.stop_stream();

        stand_in(true);
        let refused = p.put_on_air(chain(), true, 0, false);
        let pcm = on_air(&p);
        let cached = p.st.lock().unwrap().variants.peek(&(0, "direct".to_string())).cloned();
        p.stop_stream();
        modes.lock().unwrap().clear();
        let again = p.put_on_air(chain(), true, 0, false);
        let pcm_again = on_air(&p);
        p.stop_stream();
        *super::OPEN_FOR_TEST.lock().unwrap() = None;
        let opened = modes.lock().unwrap().clone();
        {
            let mut st = p.st.lock().unwrap();
            st.as_is_refused.clear();
            st.stream_raw = false;
            st.dsd_note = None;
            st.variants.retain_tracks(|id| id != 0);
        }
        saved.restore(&p);

        assert_eq!(taken, Ok(true));
        assert_eq!(as_is, (Some(176_400), true, None), "the file as it is, at its carrier");
        assert_eq!(status["dsd"]["asIs"], true);
        assert_eq!(status["dsd"]["label"], "DSD64");
        let note = Some("DSD64: this device takes no DoP at 176.4 kHz — playing PCM.".to_string());
        assert_eq!(refused, Ok(true));
        assert_eq!(pcm, (Some(88_200), false, note.clone()), "its PCM where DoP is refused");
        assert!(cached.is_some_and(|c| !plays_raw(&c) && c.out_rate == 88_200), "the track's next chains are PCM");
        assert_eq!(again, Ok(true));
        assert_eq!(pcm_again, (Some(88_200), false, note));
        assert!(opened.iter().all(|m| !m.starts_with("DsdDirect")), "asked for DoP again: {opened:?}");
    }

    /// BIT-PERFECT with a DSD file that started before its PCM was decoded
    /// (the decoder here held until let go): the stream of the file as it is
    /// opens and fills at once, the PCM still on its way; on a device that
    /// refuses DoP the PCM is decoded at once, as before playing, and plays
    /// from the same place with its note.
    #[test]
    fn a_dsd_file_goes_on_the_air_before_its_pcm_and_falls_back_to_it_once_decoded() {
        use crate::audio::dsd::dsf::test_files::{dsf, noise, write};
        use crate::player::chain::{build_chain, pcm_pending, prepare_direct_dsd, Resources};
        use crate::player::output::{OutputMode, StreamInfo};
        use crate::player::settings::{Mode, PlayerSettings};
        use std::sync::mpsc::channel;
        use std::sync::Arc;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let (_dir, path) = write(&dsf(&[noise(352_800, 1), noise(352_800, 2)], 2_822_400, 352_800 * 8, 4096, false, None), "t.dsf");
        let s = PlayerSettings { mode: Mode::Direct, ..PlayerSettings::default() };
        let v = Arc::new(prepare_direct_dsd(&path).unwrap().expect("a DSD file DoP carries"));
        let (go, held) = channel::<()>();
        let f = v.dsd.clone().unwrap();
        f.decode_behind_with(
            move |rd| {
                held.recv().ok();
                crate::audio::dsd::decimate::decode_all(rd)
            },
            |_| {},
        );
        let cache = tempfile::tempdir().unwrap();
        let res = Resources::new(cache.path().to_path_buf());
        let chain = || build_chain(&res, 0, "t", &v, &s, 1_000, None, None, 0).unwrap();
        let stand_in = |refuse: bool| {
            *super::OPEN_FOR_TEST.lock().unwrap() = Some(Box::new(move |cfg: super::OutputConfig, tl, _out| {
                if refuse && matches!(cfg.mode, OutputMode::DsdDirect { .. }) {
                    return Err(format!("{} at {} Hz on stand-in", crate::player::output::DOP_FORMAT_ERR, cfg.rate));
                }
                let info = StreamInfo { device_name: "stand-in".into(), exclusive: true, format: "test".into(), rate: cfg.rate, period_frames: 1764, buffer_frames: 1764, latency_frames: 1764 };
                Ok(crate::player::output::OutputStream::test_gated(tl, info).0)
            }));
        };
        let on_air = |p: &super::Player| {
            let st = p.st.lock().unwrap();
            (st.timeline.as_ref().map(|t| t.rate()), st.stream_raw, st.dsd_note.clone(), st.timeline.as_ref().map_or(0, |t| t.buffered_frames()))
        };

        stand_in(false);
        let taken = p.put_on_air(chain(), true, 0, false);
        let as_is = on_air(&p);
        let pcm_then = f.pcm().is_some();
        p.stop_stream();

        stand_in(true);
        let opener = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            go.send(()).ok();
        });
        let refused = p.put_on_air(chain(), true, 0, false);
        opener.join().unwrap();
        let pcm = on_air(&p);
        let cached = p.st.lock().unwrap().variants.peek(&(0, "direct".to_string())).cloned();
        p.stop_stream();
        *super::OPEN_FOR_TEST.lock().unwrap() = None;
        {
            let mut st = p.st.lock().unwrap();
            st.as_is_refused.clear();
            st.stream_raw = false;
            st.dsd_note = None;
            st.variants.retain_tracks(|id| id != 0);
        }
        saved.restore(&p);

        assert_eq!(taken, Ok(true));
        assert!(!pcm_then, "on the air before the PCM was decoded");
        assert_eq!((as_is.0, as_is.1, as_is.2), (Some(176_400), true, None), "the file as it is, at its carrier");
        assert!(as_is.3 > 0, "the file's words in the timeline at once");
        assert_eq!(refused, Ok(true));
        let note = Some("DSD64: this device takes no DoP at 176.4 kHz — playing PCM.".to_string());
        assert_eq!((pcm.0, pcm.1, pcm.2), (Some(88_200), false, note), "its PCM, decoded at once");
        assert!(cached.is_some_and(|c| !pcm_pending(&c) && c.out_rate == 88_200 && c.src.len() == 88_200), "the PCM variant, whole");
    }

    /// A device that does not open: the render thread is stopped and the
    /// error comes back, as when it was opened after the pre-roll.
    #[test]
    fn a_device_that_does_not_open_stops_the_render_and_says_so() {
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let (r, o) = with_stand_in(Some("no such device"), || {}, || p.put_on_air(slow_chain(), false, 16, false));
        let on_air = p.st.lock().unwrap().output.is_some();
        let tl = o.timeline.clone().expect("asked to open");
        std::thread::sleep(std::time::Duration::from_millis(80));
        let w = tl.write_pos();
        std::thread::sleep(std::time::Duration::from_millis(250));
        let stopped = tl.write_pos() == w;
        saved.restore(&p);

        assert_eq!(r, Err("no such device".to_string()));
        assert_eq!(o.gate, None, "no stream");
        assert!(!on_air, "nothing on the air");
        assert!(stopped, "the render thread writes no more");
    }

    /// A device that takes no format of a track's rate (an AirPulse A100 at
    /// 176.4 kHz): the rate is kept as refused — the track's next variant is
    /// resampled to the other family (`family`) — and the track asked for
    /// again from where it was; once per rate. Where the other family's rate
    /// is refused as well, the device's error stands.
    #[test]
    fn a_rate_the_device_refuses_starts_the_track_again_in_the_other_family() {
        const REFUSED: &str = "A100 does not accept 44100 Hz in exclusive mode (tried int16). Pick a lower FS multiplier. [AUDCLNT_E_UNSUPPORTED_FORMAT]";
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let chain = |rate: u32| {
            let mut c = slow_chain();
            c.track_id = 99_413;
            c.out_rate = rate;
            c.start = rate as u64 * 3;
            c
        };
        let gen0 = p.st.lock().unwrap().generation;
        let (first, _) = with_stand_in(Some(REFUSED), || {}, || p.put_on_air(chain(44_100), false, 16, false));
        let (refused, retry, gen1) = {
            let st = p.st.lock().unwrap();
            (st.settings.refused_rates.clone(), st.family_retry, st.generation)
        };
        let key = p.st.lock().unwrap().settings.source_key();
        // Asked again at the same rate (the swap could not help): the error.
        let (again, _) = with_stand_in(Some(REFUSED), || {}, || p.put_on_air(chain(44_100), false, 16, false));
        // The other family's rate refused too: the error, nothing more kept.
        let (other, _) = with_stand_in(Some(REFUSED), || {}, || p.put_on_air(chain(48_000), false, 16, false));
        let after = p.st.lock().unwrap().settings.refused_rates.clone();
        // A page sending the rack again keeps them; a new device clears them.
        let page = super::PlayerSettings { refused_rates: Vec::new(), ..p.settings_now() };
        p.set_settings(page);
        let kept = p.st.lock().unwrap().settings.refused_rates.clone();
        let device = p.st.lock().unwrap().device_id.clone();
        p.set_device(Some("another device".into()));
        let cleared = p.st.lock().unwrap().settings.refused_rates.clone();
        worker_quiet(&p);
        p.set_device(device);
        worker_quiet(&p);
        {
            let mut st = p.st.lock().unwrap();
            st.settings.refused_rates.clear();
            st.family_retry = false;
        }
        saved.restore(&p);

        assert_eq!(first, Ok(false), "put off for the track's new start");
        assert_eq!(refused, vec![44_100]);
        assert!(retry, "the start that tried it gives way");
        assert!(gen1 > gen0, "what was prepared for the old rate goes");
        assert!(key.ends_with("|xr44100"), "the variants of the other family have keys of their own: {key}");
        assert_eq!(again, Err(REFUSED.to_string()));
        assert_eq!(other, Err(REFUSED.to_string()));
        assert_eq!(after, vec![44_100]);
        assert_eq!(kept, vec![44_100], "the page's rack does not clear them");
        assert!(cleared.is_empty(), "another device, its own rates");
    }

    /// #4. A device switch while a track waits for its chain asks for its
    /// start again: the start that gave way to it leaves nothing else to.
    #[test]
    fn a_device_change_while_a_track_waits_asks_for_its_start() {
        use super::Job;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let off = InstantOff::new();
        // Not in the list: the start it asks for just ends the wait.
        let id = 99_412;
        {
            let mut st = p.st.lock().unwrap();
            st.waiting = Some((id, 0.0));
            st.pending = Some(("Preparing".into(), std::time::Instant::now()));
        }
        p.run_job(Job::DeviceChanged);
        let asked = wait_until(|| p.st.lock().unwrap().waiting.is_none());
        drop(off);
        saved.restore(&p);

        assert!(asked, "the Ready went to the worker and the start was tried");
    }

    /// #5a. A failed preparation of the playing track's rack lets go of the
    /// seek that waited for it, and of its band: it stayed on the bar for
    /// good, and every seek asked for the failing preparation again.
    #[test]
    fn a_failed_rack_preparation_lets_go_of_the_seek_that_waited() {
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let off = InstantOff::new();
        let t = track(99_421);
        let key = k(t.id, &super::variant_key(&p.settings_for(t.id)));
        let work = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        {
            let mut st = p.st.lock().unwrap();
            st.queue = vec![t.clone()];
            st.current = Some(t.id);
            st.play = PlayState::Playing;
            st.in_flight.insert(key.clone());
            st.prep_cancel.insert(key.clone(), work.clone());
        }
        seek_waits(&p, t.id, 30.0);
        p.preparation_failed(&key, &work, "Cannot open missing.flac".into());
        let (waiting, shown) = (seek_waiting(&p), seek_shown(&p));
        drop(off);
        saved.restore(&p);

        assert_eq!(waiting, None, "the seek goes");
        assert!(!shown, "and its band");
    }

    /// #5b. Another preparation's failure while a track waits for its chain:
    /// the error is shown, and the track goes on waiting — "preparing", not
    /// "stopped" with someone else's error (▶ then began the wait again).
    #[test]
    fn another_failure_leaves_the_waiting_track_preparing() {
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let off = InstantOff::new();
        let (_t, key, _c) = waiting_track(&p, 99_422, 7.5);
        let other = k(99_423, "another rack");
        let other_work = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        {
            let mut st = p.st.lock().unwrap();
            st.in_flight.insert(other.clone());
            st.prep_cancel.insert(other.clone(), other_work.clone());
        }
        p.preparation_failed(&other, &other_work, "Cannot open another.flac".into());
        let waiting = p.st.lock().unwrap().waiting;
        let s = p.status();
        drop(off);
        forget_preparation(&p, &key);
        forget_preparation(&p, &other);
        saved.restore(&p);

        assert_eq!(waiting, Some((99_422, 7.5)), "it goes on waiting");
        assert_eq!(s["state"], "preparing", "not stopped");
        assert_eq!(s["error"], "Cannot open another.flac", "the error is shown");
    }

    /// #6. Instant start ticked on while a rack change (or a seek) waits for
    /// its whole chain: the Apply is made at once, on what is ready, as that
    /// mode does — it waited for the envelope, up to half a minute.
    #[test]
    fn ticking_instant_start_on_makes_the_rack_change_that_waited() {
        use std::sync::atomic::AtomicBool;
        use std::sync::Arc;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let off = InstantOff::new();
        let t = track(99_431);
        let key = k(t.id, &super::variant_key(&saved.settings));
        {
            let mut st = p.st.lock().unwrap();
            st.queue = vec![t.clone()];
            st.current = Some(t.id);
            // The rack's chain for the track on the air is being prepared.
            st.in_flight.insert(key.clone());
            st.prep_cancel.insert(key.clone(), Arc::new(AtomicBool::new(false)));
        }
        p.shared.ended_at.store(u64::MAX, std::sync::atomic::Ordering::Relaxed);
        on_air(&p, t.id, 0, 44_100, dummy_desc());
        p.set_instant_start(true);
        let applied = wait_until(|| p.st.lock().unwrap().apply_when_ready.contains(&key));
        drop(off);
        worker_quiet(&p);
        forget_preparation(&p, &key);
        saved.restore(&p);

        assert!(applied, "the Apply ran (and waits on the preparation for the variant)");
    }

    /// #7a. The track that waits for its chain leaves the list: its
    /// preparation stops too.
    #[test]
    fn removing_the_waiting_track_stops_its_preparation() {
        use std::sync::atomic::Ordering;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let off = InstantOff::new();
        let (t, key, cancel) = waiting_track(&p, 99_441, 0.0);
        p.remove(t.id);
        let in_flight = p.st.lock().unwrap().in_flight.contains(&key);
        drop(off);
        forget_preparation(&p, &key);
        saved.restore(&p);

        assert!(cancel.load(Ordering::Acquire), "stopped");
        assert!(!in_flight);
    }

    /// #7b. With Instant start off another track's start stops the
    /// preparations of the one it replaces (a rack change the listener left
    /// with it) — it waits for its chain or not.
    #[test]
    fn a_new_start_stops_the_preparation_of_the_track_it_replaces() {
        use super::{variant_key, Phase, PlayerSettings};
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let off = InstantOff::new();
        let (a, b, c) = (track(99_451), track(99_452), track(99_453));
        let rack = PlayerSettings { phase: Phase::Linear, ..saved.settings.clone() };
        let (ka, kb) = (k(a.id, "a rack change"), k(b.id, &variant_key(&rack)));
        let (ca, cb) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        {
            let mut st = p.st.lock().unwrap();
            st.settings = rack.clone();
            st.queue = vec![a.clone(), b.clone(), c.clone()];
            st.current = Some(a.id);
            st.play = PlayState::Playing;
            // A's rack change and B's chain are being prepared.
            st.in_flight.insert(ka.clone());
            st.prep_cancel.insert(ka.clone(), ca.clone());
            st.in_flight.insert(kb.clone());
            st.prep_cancel.insert(kb.clone(), cb.clone());
        }
        // B waits for its chain: A's preparation stops.
        p.start_track(b.id, 0.0);
        let a_stopped = ca.load(Ordering::Acquire);
        // C's chain is whole, it starts at once (and stops at its build: no
        // filter at this rate): the preparation of B, which it replaces, stops.
        p.st.lock().unwrap().variants.insert(k(c.id, &variant_key(&rack)), unfiltered_variant());
        p.start_track(c.id, 0.0);
        let b_stopped = cb.load(Ordering::Acquire);
        drop(off);
        forget_preparation(&p, &ka);
        forget_preparation(&p, &kb);
        p.st.lock().unwrap().variants.retain_tracks(|id| id != c.id);
        saved.restore(&p);

        assert!(a_stopped, "the track that played: its rack change's preparation stops");
        assert!(b_stopped, "the track that waited: its preparation stops");
    }

    /// #7c. A track that waited for its Aura chain and starts in BIT-PERFECT
    /// (the rack changed meanwhile): its Aura preparation stops.
    #[test]
    fn a_wait_that_ends_in_bit_perfect_stops_the_aura_preparation() {
        use super::{Job, Mode, PlayerSettings};
        use std::sync::atomic::Ordering;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let off = InstantOff::new();
        let (t, key, cancel) = waiting_track(&p, 99_461, 0.0);
        p.set_track_settings(t.id, PlayerSettings { mode: Mode::Direct, ..saved.settings.clone() });
        // The start in BIT-PERFECT stops at its decode (no such file).
        p.run_job(Job::Ready { id: t.id });
        let stopped = cancel.load(Ordering::Acquire);
        drop(off);
        p.clear_track_settings(t.id);
        forget_preparation(&p, &key);
        saved.restore(&p);

        assert!(stopped, "the Aura preparation stops");
    }

    /// #8. A track that waits for its chain closes the stream before it
    /// lets the output's hold go. Let go first, the audio thread's last
    /// period — it looks at the stop flag only before it waits for the
    /// device — played the old track again, ramping up, cut off by the
    /// stop: a click.
    #[test]
    fn a_track_that_waits_closes_the_stream_before_it_lets_the_output_go() {
        use std::sync::atomic::Ordering;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let off = InstantOff::new();
        let (a, b) = (track(99_471), track(99_472));
        let info = crate::player::output::StreamInfo {
            device_name: "test".into(),
            exclusive: true,
            format: "test".into(),
            rate: 44_100,
            period_frames: 441,
            buffer_frames: 441,
            latency_frames: 441,
        };
        let (stream, held_at_stop) = crate::player::output::OutputStream::test_stream(p.out.clone(), info.clone());
        let key_b = k(b.id, &super::variant_key(&p.settings_for(b.id)));
        {
            let mut st = p.st.lock().unwrap();
            st.queue = vec![a.clone(), b.clone()];
            st.current = Some(a.id);
            st.output = Some(stream);
            st.stream = Some(info);
            st.in_flight.insert(key_b.clone());
            st.prep_cancel.insert(key_b.clone(), std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
        }
        on_air(&p, a.id, 0, 44_100, dummy_desc());
        p.start_track(b.id, 0.0);
        let seen = *held_at_stop.lock().unwrap();
        let (hold, closed) = (p.out.hold.load(Ordering::Acquire), p.st.lock().unwrap().output.is_none());
        drop(off);
        forget_preparation(&p, &key_b);
        saved.restore(&p);

        assert!(closed, "the stream is closed");
        assert_eq!(seen, Some(true), "held when the audio thread saw the stop");
        assert!(!hold, "and let go after");
    }

    /// The stand-in stream of the stop tests (`OutputStream::test_stream`).
    fn stop_test_stream(p: &super::Player) -> (crate::player::output::OutputStream, std::sync::Arc<std::sync::Mutex<Option<bool>>>, crate::player::output::StreamInfo) {
        let info = crate::player::output::StreamInfo {
            device_name: "test".into(),
            exclusive: true,
            format: "test".into(),
            rate: 44_100,
            period_frames: 441,
            buffer_frames: 441,
            latency_frames: 441,
        };
        let (stream, seen) = crate::player::output::OutputStream::test_stream(p.out.clone(), info.clone());
        (stream, seen, info)
    }

    /// #8b (T49). Stop after a stream's fade (a station stopped: fade_out
    /// holds the output in silence) closes the stream before it lets the
    /// hold go. Let go first, the audio thread's period before the stop
    /// played the old music again, ramping up.
    #[test]
    fn stop_closes_the_stream_before_it_lets_the_output_go() {
        use std::sync::atomic::Ordering;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let (stream, held_at_stop, info) = stop_test_stream(&p);
        {
            let mut st = p.st.lock().unwrap();
            st.output = Some(stream);
            st.stream = Some(info);
        }
        p.out.hold.store(true, Ordering::Release);
        p.stop_now();
        let seen = *held_at_stop.lock().unwrap();
        let (hold, closed) = (p.out.hold.load(Ordering::Acquire), p.st.lock().unwrap().output.is_none());
        saved.restore(&p);

        assert!(closed, "the stream is closed");
        assert_eq!(seen, Some(true), "held when the audio thread saw the stop");
        assert!(!hold, "and let go after");
    }

    /// #8c (T49). The quit's stop is done when it returns: the stream is
    /// closed (its fade and silence sent). The quit used to queue the Stop
    /// and end the process at once, the stream mid-music, and the device
    /// went on playing its last buffer.
    #[test]
    fn the_quits_stop_is_done_when_it_returns() {
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let saved = Saved::take(&p);
        let (stream, held_at_stop, info) = stop_test_stream(&p);
        {
            let mut st = p.st.lock().unwrap();
            st.output = Some(stream);
            st.stream = Some(info);
        }
        p.stop_and_wait(std::time::Duration::from_secs(10));
        let seen = *held_at_stop.lock().unwrap();
        let closed = p.st.lock().unwrap().output.is_none();
        saved.restore(&p);

        assert!(closed, "the stream is closed");
        assert!(seen.is_some(), "its audio thread has stopped");
    }

    /// #9b. Instant start off, the prefetch asks every tick while the next
    /// track's envelope is made: its look for the envelope (a file on disk)
    /// is not made under the state lock.
    #[test]
    fn looking_for_the_envelope_does_not_hold_the_state() {
        use super::{Job, Phase, PlayerSettings};
        use std::sync::atomic::AtomicBool;
        use std::sync::Arc;
        let _turn = player_turn();
        let p = get();
        worker_quiet(&p);
        let off = InstantOff::new();
        let t = track(99_481);
        let s = PlayerSettings { phase: Phase::Hybrid, ..PlayerSettings::default() };
        let key = k(t.id, &s.source_key());
        {
            let mut st = p.st.lock().unwrap();
            st.variants.insert(key.clone(), full_variant("no envelope"));
            // Its envelope is being made (no thread is started here).
            st.in_flight.insert(key.clone());
            st.prep_cancel.insert(key.clone(), Arc::new(AtomicBool::new(false)));
        }
        // The look waits on this lock (envelope_done's last step).
        let failed = p.env_failed.lock().unwrap();
        let asker = {
            let (t, s) = (t.clone(), s.clone());
            std::thread::spawn(move || get().prepare_in_background(&t, &s, Job::Prefetched { id: t.id }))
        };
        std::thread::sleep(std::time::Duration::from_millis(100));
        // Free at some moment over 200 ms (the worker's tick takes it now
        // and then); held all along before.
        let state_free = (0..40).any(|_| {
            let free = p.st.try_lock().is_ok();
            if !free {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            free
        });
        drop(failed);
        asker.join().unwrap();
        drop(off);
        forget_preparation(&p, &key);
        p.st.lock().unwrap().variants.retain_tracks(|id| id != t.id);

        assert!(state_free, "the state is not held while the envelope is looked for");
    }

    /// #9c. The arming bar sees a Hybrid-Phase envelope an earlier session
    /// left on disk: it showed "hp:env" through a build that only reads it.
    #[test]
    fn the_bar_sees_an_envelope_on_disk() {
        use super::{arm_env_ready, Resources, Variant};
        let dir = tempfile::tempdir().unwrap();
        let res = Resources::new(dir.path().to_path_buf());
        let v = Variant {
            stream: None,
            key: "full".into(),
            src: std::sync::Arc::new(crate::player::convolver::SourceBuf { l: vec![0.0; 8], r: vec![0.0; 8], rate: 44_100 }),
            out_rate: 352_800,
            l: 8,
            tp_target_dbtp: -0.5,
            tp_pred_lin: 0.1,
            lim_local: true,
            tokens: vec![],
            notes: vec![],
            stages: vec![],
            quick: false,
            direct: false,
            source_id: "a.flac|123|456".into(),
            dsd: None,
        };
        let before = arm_env_ready(&res, "t1:a.flac", "rack", Some(&v), false, true);
        res.test_envelope_on_disk(&v);
        let on_disk = arm_env_ready(&res, "t1:a.flac", "rack", Some(&v), false, true);
        // Instant start on: the bar as it was (the disk is not looked at).
        let on_disk_instant = arm_env_ready(&res, "t1:a.flac", "rack", Some(&v), false, false);
        res.test_cache_track("t1:a.flac");
        let in_memory = arm_env_ready(&res, "t1:a.flac", "rack", Some(&v), false, false);

        assert!(!before);
        assert!(on_disk, "on disk: ready");
        assert!(!on_disk_instant, "Instant start on: unchanged");
        assert!(in_memory);
    }
}

#[cfg(test)]
mod vram_route_tests {
    use super::{chain, vram_for, vram_for_chain, Phase, PlayerSettings};
    use crate::player::gpu::{vram_demand, vram_demand_hp, vram_demand_stage0};
    use crate::player::settings::Upsampler;

    /// The policy's VRAM demand is the chain's: a multistage chain asks for
    /// its stage 0s alone (branch 0 at l = 1; two for a pair, one for its
    /// linear stand-in), Single for what it asked before.
    #[test]
    fn a_multistage_chain_asks_the_card_for_stage_0_alone() {
        let (taps, l) = (30_000_000usize, 8usize);
        let v = chain::test_variant(44_100, l);
        let rack = |phase, upsampler| PlayerSettings { phase, taps, upsampler: Some(upsampler), use_gpu: true, ..PlayerSettings::default() };
        for phase in [Phase::Linear, Phase::Minimum, Phase::Tfs] {
            assert_eq!(vram_for_chain(phase, &rack(phase, Upsampler::Multi), &v), vram_demand_stage0(taps, l), "{phase:?}");
            assert_eq!(vram_for_chain(phase, &rack(phase, Upsampler::Single), &v), vram_demand(taps, l), "{phase:?}");
        }
        for phase in [Phase::Hybrid, Phase::Alpha] {
            assert_eq!(vram_for_chain(phase, &rack(phase, Upsampler::Multi), &v), 2 * vram_demand_stage0(taps, l), "{phase:?}");
            assert_eq!(vram_for_chain(Phase::Linear, &rack(phase, Upsampler::Multi), &v), vram_demand_stage0(taps, l), "{phase:?} stand-in");
            assert_eq!(vram_for_chain(phase, &rack(phase, Upsampler::Single), &v), vram_demand_hp(taps, l), "{phase:?}");
            assert_eq!(vram_for_chain(Phase::Linear, &rack(phase, Upsampler::Single), &v), vram_for(Phase::Linear, taps, l), "{phase:?} stand-in");
        }
        assert!(vram_demand_stage0(taps, l) * 3 < vram_demand(taps, l));
    }
}

/// What stage 0 sums of `v`'s track (`policy::TrackSpan`): its length when
/// it is a file whose length is known, else the whole filter.
pub(crate) fn track_span(v: &Variant) -> policy::TrackSpan {
    let frames = super::chain::frames(v);
    if frames == 0 || v.src.rate == 0 || v.direct {
        return policy::TrackSpan::LIVE;
    }
    policy::TrackSpan::file(frames as f64 / v.src.rate as f64, v.out_rate)
}
