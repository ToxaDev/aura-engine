//! Building a playable chain: source variant → polyphase → phase stage →
//! XTC → limiter → subsonic guard → true-peak gain.
//!
//! The expensive, reusable pieces — source variants, filter banks, XTC
//! filters, subsonic guards, Hybrid-Phase envelopes and plans — are cached
//! here, so toggling a stage back and forth costs only priming.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use super::blend::{self, AlphaStage, Envelope, HybridStage, Plan, PlanFeed};
use super::phase_meter::{BlendKind, PhaseMeter};
use super::convolver::{Alignment, Bank, Input, PolyStream, SourceBuf, SpectrumShare};
use super::gpu::ctx::GpuPolyCtx;
use super::gpu::poly_stream::GpuPolyStream;
use super::gpu::vram_demand_hp;
use super::settings::{Mode, Phase, PlayerSettings};
use super::ambience::{self, AmbienceStage};
use super::cue::CueStage;
use super::stages::{skip_to, FirStage, GainStage, InterpStage, LimiterStage, SceneStage, Stage, Warm, WarmStage, XtcStage};
use crate::audio::converter::dsp::ms_h1::H1Stage;
use crate::audio::converter::dsp::multistage::multistage_chain;

/// A track's audio after the engine's source stages, for one set of
/// source settings.
pub struct Variant {
    pub key: String,
    pub src: Arc<SourceBuf>,
    pub out_rate: u32,
    pub l: usize,
    /// The true-peak ceiling prepare decided on (dBTP).
    pub tp_target_dbtp: f64,
    /// True peak of the source variant, 4× (the engine's scanner). A
    /// prediction of the reconstructed output's peak.
    pub tp_pred_lin: f64,
    /// The output limiter may hold this variant's overs locally at its
    /// ceiling (`isp::output_limit_is_local` on the 4× view); false means
    /// they are dense or deep and the whole track comes down instead, as the
    /// converter does. True when nothing needs deciding (direct, the old
    /// quick variant, ISP off).
    pub lim_local: bool,
    /// Stage tokens the source side actually ran ("DC", "ISP", "SUB15", …).
    pub tokens: Vec<String>,
    /// One line per source stage outcome, for the status panel.
    pub notes: Vec<String>,
    /// The source half of the converter's per-file chain, `(token, state,
    /// why)` in pipeline order: only the stages that are on, each saying
    /// whether it ran or declined, in the engine's own words.
    pub stages: Vec<(String, u8, String)>,
    /// Quick variant: decode and DC only, while the full one is prepared.
    pub quick: bool,
    /// Direct mode: raw decode at the source rate, nothing else.
    pub direct: bool,
    /// The source file as it is on disk: path, size and modification time.
    /// Names the Hybrid-Phase envelope file so a later session can reuse it;
    /// empty when the file could not be looked at.
    pub source_id: String,
    /// Instant start's first variant: the stages a stream can run are still
    /// running on the track (`StreamSrc`), and its chains read what they
    /// have made. None for every other variant.
    pub stream: Option<Arc<StreamSrc>>,
    /// Direct mode, a DSD file: the file itself, which a chain streams as it
    /// is over DoP (`dsd_direct`) while `out_rate` is its DoP carrier and `l`
    /// the carrier over `src`'s rate; `src` is its PCM, for the analyzer and
    /// for a device that takes no DoP (`pcm_variant`). None for every other.
    pub dsd: Option<Arc<super::dsd_direct::DsdFile>>,
}

/// A Direct variant whose chains play a DSD file as it is (DoP words at the
/// carrier), not its PCM.
pub fn plays_raw(v: &Variant) -> bool {
    v.direct && v.dsd.is_some() && v.out_rate != v.src.rate
}

/// A DSD file's Direct variant that plays at once, before its PCM is there
/// (`prepare_direct_dsd`): `src` is empty until the decode behind the music
/// brings it (`with_pcm`). Its chains stream the file all the same; what
/// needs the PCM — the analyzer, the PCM twin — waits for the full variant.
pub fn pcm_pending(v: &Variant) -> bool {
    v.direct && v.dsd.is_some() && v.src.len() == 0
}

/// BIT-PERFECT with a DSD file DoP carries: its variant at once, without its
/// PCM (`pcm_pending`) — the chains stream the file, so the first sound need
/// not wait for the whole file to be decoded (seconds for DSD256). The
/// caller has the PCM decoded behind the music (`DsdFile::decode_behind`)
/// and takes `with_pcm` once it is there. None for any other file: it is
/// prepared as before (`prepare_variant`).
pub fn prepare_direct_dsd(path: &Path) -> Result<Option<Variant>, String> {
    let Some(f) = super::dsd_direct::DsdFile::open(path)? else { return Ok(None) };
    let rate = f.pcm_rate();
    let carrier = f.rate.dop_carrier();
    if !f.carried() || carrier % rate != 0 {
        return Ok(None);
    }
    Ok(Some(Variant {
        stream: None,
        dsd: Some(Arc::new(f)),
        key: "direct".into(),
        src: Arc::new(SourceBuf { l: Vec::new(), r: Vec::new(), rate }),
        out_rate: carrier,
        l: (carrier / rate) as usize,
        tp_target_dbtp: 0.0,
        tp_pred_lin: 1.0,
        lim_local: true,
        tokens: vec!["DIRECT".into()],
        notes: vec![],
        stages: vec![],
        quick: false,
        direct: true,
        source_id: source_id(path),
    }))
}

/// A variant with `src` as its source: a pending DSD variant's full one.
pub fn with_pcm(v: &Variant, src: Arc<SourceBuf>) -> Variant {
    Variant { src, out_rate: v.out_rate, l: v.l, ..pcm_variant(v) }
}

/// A DSD file's Direct variant played as its PCM: for a device or a rate
/// DoP cannot reach. Its `dsd` stays, so the status can say why.
pub fn pcm_variant(v: &Variant) -> Variant {
    Variant {
        key: v.key.clone(),
        src: v.src.clone(),
        out_rate: v.src.rate,
        l: 1,
        tp_target_dbtp: v.tp_target_dbtp,
        tp_pred_lin: v.tp_pred_lin,
        lim_local: v.lim_local,
        tokens: v.tokens.clone(),
        notes: v.notes.clone(),
        stages: v.stages.clone(),
        quick: v.quick,
        direct: v.direct,
        source_id: v.source_id.clone(),
        stream: v.stream.clone(),
        dsd: v.dsd.clone(),
    }
}

/// The stages of a track that run as it plays (Instant start's first
/// variant). What needs the whole track — decode, the statistics, DC
/// removal, declip, the Headroom decision — has run on all of it; the
/// intersample repair, the subsonic filter and the static apodizer run on a
/// thread of their own, many times faster than the track plays, into `grow`
/// (`source_stages::SourceStages::after_repairs`). From the first sample the
/// chains on it play what the full variant's play — the Adaptive Apodizer
/// aside, which needs the whole track: its static preset, if the rack has
/// one, stands in until the full variant brings it. The full variant is made
/// from the stream (`prepare_full_variant`): it keeps what that needs.
pub struct StreamSrc {
    pub grow: Arc<super::grow::GrowSource>,
    /// The rack it streams for (`PlayerSettings::source_key`): its sound is
    /// that rack's, not every rack's with the quick key it is cached under.
    pub full_key: String,
    /// The source rate, the output rate and the FS step that rate took.
    pub rate: u32,
    pub out_rate: u32,
    pub fs: u32,
    /// The true-peak ceiling prepare decides on (dBTP).
    pub tp_target: f64,
    /// What reached the static apodizer, for the full variant's Adaptive
    /// Apodizer (both on): taken when that is made.
    pre_apod: Mutex<Option<Arc<super::grow::GrowSource>>>,
    head: StreamHead,
    /// What the stages reported at the end of the track.
    end: Mutex<Option<super::source_stages::StagesEnd>>,
    /// The key of the track's analysis record (`analysis_cache`), for what
    /// is found later on the stream's source.
    analysis: Option<String>,
    /// A track streamed while it is decoded (`head_in_pieces`): the track as
    /// the whole-track stages leave it, filled by its decode — what the
    /// first variant's `src` would have been (`src_pending`). Let go once the
    /// stream's variant is swapped for its completed one.
    base: Mutex<Option<Arc<super::grow::GrowSource>>>,
    /// The track resampled to the other family (`family`): from and to.
    pub swapped: Option<(u32, u32)>,
}

impl StreamSrc {
    /// The track as the whole-track stages left it, whole — waited for when
    /// its decode is still filling it. None when it is gone or stopped short.
    pub fn whole_base(&self) -> Option<Arc<SourceBuf>> {
        let g = self.base.lock().unwrap_or_else(|e| e.into_inner()).clone()?;
        g.wait_done(&std::sync::atomic::AtomicBool::new(false));
        g.complete()
    }

    /// Let the growing base go (the stream's variant has its completed one).
    pub fn release_base(&self) {
        self.base.lock().unwrap_or_else(|e| e.into_inner()).take();
    }

    /// What reached the static apodizer, held for the full variant (tests).
    #[cfg(test)]
    pub(crate) fn pre_apod_weak(&self) -> Option<std::sync::Weak<super::grow::GrowSource>> {
        self.pre_apod.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(Arc::downgrade)
    }
}

/// A stream variant's copy of the track costs more than this: the old quick
/// variant plays instead (a long hi-res file already peaks high).
const STREAM_COPY_MAX_BYTES: u64 = 2 << 30;

/// What a chain of `v` reads: the stream its stages are still making, or the
/// decoded track.
pub fn input_of(v: &Variant) -> super::convolver::Input {
    match &v.stream {
        Some(s) => super::convolver::Input::Grow(s.grow.clone()),
        None => super::convolver::Input::File(v.src.clone()),
    }
}

/// A first variant streamed while its track is decoded (`head_in_pieces`):
/// its `src` is empty until the stream's completed variant takes its place
/// (`completed`); what needs the whole track reads `source_of`. The DSD
/// counterpart is `pcm_pending`.
pub fn src_pending(v: &Variant) -> bool {
    !v.direct && v.src.len() == 0 && v.stream.as_ref().is_some_and(|s| s.grow.total() > 0)
}

/// A variant's frames at its source rate: its stream's track when it has
/// one (the same count as `src` once that is there).
pub fn frames(v: &Variant) -> usize {
    match &v.stream {
        Some(s) => s.grow.total(),
        None => v.src.len(),
    }
}

/// A variant's whole source: `src`, or a pending one's base waited for
/// (`src_pending`). None when that is gone or was stopped short.
pub fn source_of(v: &Variant) -> Option<Arc<SourceBuf>> {
    if !src_pending(v) {
        return Some(v.src.clone());
    }
    v.stream.as_ref()?.whole_base()
}

/// The largest sample magnitude of `src` and how many of its samples are
/// past full scale: the status panel's source peak.
pub fn peak_overs(src: &SourceBuf) -> (f64, u64) {
    let mut peak = 0.0f64;
    let mut overs: u64 = 0;
    for &x in src.l.iter().chain(src.r.iter()) {
        let a = x.abs();
        if a > peak {
            peak = a;
        }
        if a > 1.0 {
            overs += 1;
        }
    }
    (peak, overs)
}

/// `peak_overs` of a variant's source: a first variant streamed while its
/// track is decoded (`src_pending`) has it from the track's analysis record,
/// where it was found on the same samples.
pub fn source_peak(v: &Variant) -> (f64, u64) {
    if !src_pending(v) {
        return peak_overs(&v.src);
    }
    let kept = v.stream.as_ref().and_then(|ss| ss.analysis.as_deref()).and_then(super::analysis_cache::load);
    match kept.and_then(|rec| rec.src_peak) {
        Some(p) => p,
        None => source_of(v).map_or((0.0, 0), |src| peak_overs(&src)),
    }
}

/// A stream variant whose stages have been through the whole track, holding
/// their output as its source in place of the track before them — which can
/// then go. None while the stream runs, or for any other variant.
pub fn completed(v: &Variant) -> Option<Variant> {
    let s = v.stream.as_ref()?;
    let src = s.grow.complete()?;
    Some(Variant {
        key: v.key.clone(),
        src,
        out_rate: v.out_rate,
        l: v.l,
        tp_target_dbtp: v.tp_target_dbtp,
        tp_pred_lin: v.tp_pred_lin,
        lim_local: v.lim_local,
        tokens: v.tokens.clone(),
        notes: v.notes.clone(),
        stages: v.stages.clone(),
        quick: v.quick,
        direct: v.direct,
        source_id: v.source_id.clone(),
        stream: v.stream.clone(),
        dsd: v.dsd.clone(),
    })
}

/// Path, size and modification time of a source file, as one string.
pub(super) fn source_id(path: &Path) -> String {
    // A CUE sheet's track: its file's size and time, under its own path.
    let Ok(m) = std::fs::metadata(&*crate::audio::cuesheet::real(path)) else { return String::new() };
    let mtime = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    format!("{}|{}|{}", path.display(), m.len(), mtime)
}

/// The file's path in a `source_id` (`source_id_for`'s refused rates off):
/// None for an empty one. The refused rates' mark (`|xr…`, Mojo 2's 705.6
/// and 768 kHz) was taken for the path's end: the Hybrid-Phase lists were
/// asked for `<path>|<size>`, a file Windows cannot open (Anton 22.12).
pub(super) fn path_of_source_id(id: &str) -> Option<&str> {
    let id = match id.rsplit_once('|') {
        Some((head, tail)) if tail.starts_with("xr") && head.matches('|').count() >= 2 => head,
        _ => id,
    };
    id.rsplitn(3, '|').nth(2).filter(|p| !p.is_empty())
}

/// `source_id` of a track played under `s`: marked with the device's
/// refused rates when there are some — the track may then play resampled to
/// the other family (`family`), and what is kept of it (its analysis record,
/// its envelope) is not the file's as it is.
pub(super) fn source_id_for(path: &Path, s: &PlayerSettings) -> String {
    let id = source_id(path);
    if id.is_empty() {
        return id;
    }
    id + &s.refused_key()
}

/// Run the engine's `prepare_audio_phase` (Aura mode) or plain decode
/// (Direct mode) for one track.
pub fn prepare_variant(path: &Path, settings: &PlayerSettings, quick: bool, cancel: &AtomicBool) -> Result<Variant, String> {
    // A cancelled conversion leaves the converter's global cancel flag up
    // until its next batch; the player's preparations answer only to their
    // own flag, or they would all stop at the first check in the meantime.
    let _self_only = crate::audio::cancel_flag::self_only(cancel);
    if settings.mode == Mode::Direct {
        let a = crate::audio::converter::decode::decode_file(path)?;
        let rate = a.sample_rate;
        // A DSD file plays as it is, at its DoP carrier, when DoP carries
        // its rate; its PCM above stays for the analyzer and as the fallback.
        let dsd = super::dsd_direct::DsdFile::open(path)?.map(Arc::new);
        let carrier = dsd.as_ref().filter(|f| f.carried()).map(|f| f.rate.dop_carrier()).filter(|c| c % rate == 0);
        let out_rate = carrier.unwrap_or(rate);
        return Ok(Variant {
            stream: None,
            dsd,
            key: "direct".into(),
            src: Arc::new(SourceBuf { l: a.samples_l, r: a.samples_r, rate }),
            out_rate,
            l: (out_rate / rate) as usize,
            tp_target_dbtp: 0.0,
            tp_pred_lin: 1.0,
            lim_local: true,
            tokens: vec!["DIRECT".into()],
            notes: vec![],
            stages: vec![],
            quick: false,
            direct: true,
            source_id: source_id(path),
        });
    }
    // Instant start's first variant streams the stages a stream can run
    // (`StreamSrc`); the old quick one is left for a copy too large.
    if quick {
        if let Some(v) = prepare_stream_variant(path, settings, cancel)? {
            return Ok(v);
        }
    }
    let base = if quick { settings.quick() } else { settings.clone() };
    // Its steps for the arming bar: the engine's status lines on this
    // thread name them (arming.rs).
    let prep = super::arming::prep_begin(path, &base.source_key(), !quick);
    // A source at or above the chosen output rate: go up an FS step until
    // there is something to upsample to (the converter would skip the file).
    let mut fs = base.fs_multiplier;
    loop {
        let mut s = PlayerSettings { fs_multiplier: fs, ..base.clone() }.to_engine();
        // A device that refused this family's rate: the track decoded into
        // the other family (`family`).
        let (prepared, swapped) = super::family::decoding(&PlayerSettings { fs_multiplier: fs, ..base.clone() }, || {
            crate::audio::converter::decode::with_step_listener(prep.listener(), || {
                crate::audio::converter::pipeline::prepare::prepare_audio_phase(path, &mut s, cancel, None)
            })
        });
        match prepared {
            Ok(p) => {
                prep.step("measure");
                let l = (s.out_rate / p.sample_rate) as usize;
                if l < 1 || s.out_rate % p.sample_rate != 0 {
                    return Err(format!(
                        "{} Hz cannot be upsampled by an integer factor to {} Hz",
                        p.sample_rate, s.out_rate
                    ));
                }
                let tp = crate::audio::converter::dsp::true_peak::measure_true_peak(&p.audio_l, &p.audio_r);
                // The output limiter's track-wide decision, at the ceiling
                // build_chain will use (the variant key holds ISP and the
                // headroom, so it cannot change under this variant).
                let lim_local = quick || !base.isp || {
                    let target_db = if base.headroom_db < 0.0 { p.true_peak_target_dbtp } else { -0.5 };
                    crate::audio::converter::dsp::lab::isp::output_limit_is_local(
                        &p.audio_l, &p.audio_r, 10f64.powf(target_db / 20.0), p.sample_rate)
                };
                let (tokens, mut notes, stages) =
                    variant_texts(&base, &p.lab_chain, p.apod_tag.as_ref(), &p.lab_outcomes, p.aa_ui.as_ref());
                notes.extend(swapped.map(|(from, to)| super::family::note(from, to, fs, &base.refused_rates)));
                let key = PlayerSettings { fs_multiplier: fs, ..base.clone() }.source_key();
                let sid = source_id_for(path, &base);
                // A Hybrid-Phase rack's pair finds this variant's envelope on
                // disk: no envelope work is ahead of it.
                let env_on_disk = matches!(base.phase, Phase::Hybrid | Phase::Alpha)
                    && !sid.is_empty()
                    && CACHE_DIR.get().is_some_and(|d| envelope_sidecar(d, &format!("{}|{}", sid, key)).exists());
                prep.finish(p.sample_rate, p.audio_l.len(), env_on_disk);
                return Ok(Variant {
                    stream: None,
                    key,
                    out_rate: s.out_rate,
                    l,
                    tp_target_dbtp: p.true_peak_target_dbtp,
                    tp_pred_lin: tp,
                    lim_local,
                    tokens,
                    notes,
                    stages,
                    quick,
                    direct: false,
                    source_id: sid,
                    dsd: None,
                    src: Arc::new(SourceBuf { l: p.audio_l, r: p.audio_r, rate: p.sample_rate }),
                });
            }
            Err(e) if e.starts_with("SKIP_RATE") && fs < 32 => {
                fs *= 2;
                prep.retry();
                continue;
            }
            Err(e) if e.starts_with("SKIP_RATE") => {
                return Err("This file is already at the highest output rate — play it in Direct mode".into())
            }
            Err(e) if e.starts_with("BAD_RATE") => {
                return Err(format!(
                    "{}: only the 44.1 kHz and 48 kHz families can be upsampled — play it in Direct mode",
                    e.trim_start_matches("BAD_RATE:")
                ))
            }
            Err(e) => return Err(e),
        }
    }
}

/// The whole-track stages' results a stream starts from, kept for the full
/// variant made from it (`prepare_full_variant`): the engine's settings, the
/// statistics, and the tags, tokens and outcomes before the stream's stages
/// add theirs.
struct StreamHead {
    eng: crate::audio::converter::types::ConvertSettings,
    lab_stats: Option<crate::audio::converter::dsp::lab::stats::SourceStats>,
    lab_tags: Vec<(String, String)>,
    lab_chain: Vec<&'static str>,
    lab_outcomes: Vec<crate::audio::converter::dsp::lab::LabOutcome>,
}

/// A track's stream of source stages, just started (`start_stream`).
struct Started {
    ss: Arc<StreamSrc>,
    /// The track as the whole-track stages left it: what the stream reads.
    base: Arc<SourceBuf>,
    plan: super::source_stages::SourcePlan,
    /// The rack at the FS step the rate needed.
    s: PlayerSettings,
    /// The head's tokens and outcomes with the Headroom decision in, for the
    /// first variant's badges.
    chain: Vec<&'static str>,
    outcomes: Vec<crate::audio::converter::dsp::lab::LabOutcome>,
    /// The repair is on and nothing in the track is over full scale as
    /// decoded, nor did declip draw anything over it: every over the stream's
    /// repair converges on ends at full scale.
    overs_to_full_scale: bool,
}

/// What a stream starts from: the track decoded, at the FS step its rate
/// needs, with what needs the whole of it done (`prepare::source_head`, from
/// the track's analysis record when there is one).
struct HeadOut {
    s: PlayerSettings,
    eng: crate::audio::converter::types::ConvertSettings,
    rate: u32,
    out_rate: u32,
    l: Vec<f64>,
    r: Vec<f64>,
    head: crate::audio::converter::pipeline::prepare::SourceHead,
    analysis: Option<String>,
    /// The track resampled to the other family (`family`): from and to.
    swapped: Option<(u32, u32)>,
}

/// `HeadOut` for `path` under `settings`: None at a rate the stream has no
/// FS step for (the file path has its own words for it).
fn stream_head(path: &Path, settings: &PlayerSettings, cancel: &AtomicBool) -> Result<Option<HeadOut>, String> {
    let (a, swapped) = super::family::decoding(settings, || crate::audio::converter::decode::decode_file(path));
    let a = a?;
    let rate = a.sample_rate;
    let Ok((out_rate, fs)) = super::radio::chain::out_rate_for(rate, settings.fs_multiplier) else {
        return Ok(None);
    };
    let s = PlayerSettings { fs_multiplier: fs, ..settings.clone() };
    let mut eng = s.to_engine();
    eng.out_rate = out_rate;
    let (mut l, mut r) = (a.samples_l, a.samples_r);
    let (head, analysis) =
        super::analysis_cache::source_head(&source_id_for(path, settings), &mut l, &mut r, rate, a.lossy, &eng, cancel)?;
    Ok(Some(HeadOut { s, eng, rate, out_rate, l, r, head, analysis, swapped }))
}

/// The ceiling `source_level` measures against (dBTP).
fn level_target_db(settings: &PlayerSettings, tp_target: f64) -> f64 {
    if settings.headroom_db < 0.0 { tp_target } else { -0.5 }
}

/// `source_level`, from the track's analysis record when it holds it.
fn source_level_of(
    analysis: Option<&str>,
    src: &SourceBuf,
    settings: &PlayerSettings,
    tp_target: f64,
    urgent: bool,
) -> (f64, bool) {
    super::analysis_cache::level(analysis, level_target_db(settings, tp_target), settings.isp, || {
        source_level(src, settings, tp_target, urgent)
    })
}

/// The pre-analysis worker holds no decoded copy larger than this.
const AHEAD_COPY_MAX_BYTES: u64 = 1 << 30;

/// What a start of `path` under `settings` asks of the whole track, done
/// ahead into its analysis record (the pre-analysis worker): the head, the
/// first variant's level and the quick level's clip rail. `cancel` stops it.
pub fn analyse_ahead(
    path: &Path,
    settings: &PlayerSettings,
    cancel: &AtomicBool,
) -> Result<super::analysis_cache::Ahead, String> {
    use super::analysis_cache::{self as ac, Ahead};
    use crate::audio::converter::pipeline::prepare;
    use std::sync::atomic::Ordering;
    if settings.mode == Mode::Direct {
        return Ok(Ahead::Skipped);
    }
    // Too long for a stream (`start_stream`), or for a copy held in the
    // background: a start does those itself.
    match crate::audio::converter::decode::probe_input_frames(path) {
        Some((frames, _, _)) if frames.saturating_mul(16) <= AHEAD_COPY_MAX_BYTES.min(STREAM_COPY_MAX_BYTES) => {}
        _ => return Ok(Ahead::Skipped),
    }
    // Known already: the record holds the head, the level at this rack's
    // ceiling and the rail.
    let eng = settings.to_engine();
    let known = ac::key(&source_id_for(path, settings), &eng).and_then(|k| ac::load(&k)).is_some_and(|rec| {
        let head = rec.head();
        let (mut t, mut c, mut o) = (head.lab_tags, head.lab_chain, head.lab_outcomes);
        let tp_target = prepare::output_ceiling(&eng, head.lab_stats.as_ref(), &mut t, &mut c, &mut o);
        rec.rail.is_some() && rec.src_peak.is_some() && rec.level(level_target_db(settings, tp_target), settings.isp).is_some()
    });
    if known {
        return Ok(Ahead::Known);
    }
    let Some(h) = stream_head(path, settings, cancel)? else { return Ok(Ahead::Skipped) };
    if cancel.load(Ordering::Acquire) {
        return Err("Cancelled".into());
    }
    let (mut t, mut c, mut o) = (h.head.lab_tags.clone(), h.head.lab_chain.clone(), h.head.lab_outcomes.clone());
    let tp_target = prepare::output_ceiling(&h.eng, h.head.lab_stats.as_ref(), &mut t, &mut c, &mut o);
    let base = SourceBuf { l: h.l, r: h.r, rate: h.rate };
    source_level_of(h.analysis.as_deref(), &base, settings, tp_target, false);
    if cancel.load(Ordering::Acquire) {
        return Err("Cancelled".into());
    }
    ac::rail(h.analysis.as_deref(), || crate::audio::converter::dsp::lab::declip::plateau_rail(&base.l, &base.r));
    Ok(Ahead::Analysed)
}

/// What needs the whole track done on all of it by `prepare_audio_phase`'s
/// own code (decode, the statistics, DC removal, declip), and the stream of
/// the rest started on a thread of its own (`SourceStages::run_file`).
/// `urgent`: a listener waits for it — above normal, on the stream's own
/// pool; otherwise (the next track's prewarm) below normal. None where the
/// old way takes over: a copy of the track over `STREAM_COPY_MAX_BYTES`, or
/// a rate the file path has its own words for.
/// A track whose analysis record holds everything a start reads from the
/// whole of it — the head, its DC offsets, the level at this ceiling, the
/// status panel's peak — opened to be decoded in pieces
/// (`decode::decode_in_pieces`) on a thread of its own: each piece has DC
/// taken away as `remove_dc` takes it and declip's samples put back
/// (`Record::patcher`) — the track as a hit of the record makes it, to the
/// bit — into the base it returns, filled front to back. `stop` up ends the
/// decode's handing on. None where the record falls short or the file does
/// not decode so: the start decodes it whole (`stream_head`).
fn head_in_pieces(
    path: &Path,
    settings: &PlayerSettings,
    urgent: bool,
) -> Option<(HeadOut, Arc<super::grow::GrowSource>, Arc<AtomicBool>)> {
    use super::analysis_cache as ac;
    use crate::audio::converter::pipeline::prepare;
    use std::sync::atomic::Ordering;
    if crate::audio::dsd::dsf::sniff(path).is_some() {
        return None;
    }
    let key = ac::key(&source_id(path), &settings.to_engine())?;
    let rec = ac::load(&key)?;
    let rate = rec.rate;
    // Resampled at decode (`family`: another family, or down to the FS's
    // rate) — or a record kept of a resampled decode: decoded whole.
    let file_rate = crate::audio::converter::decode::probe_input_frames(path).map(|(_, r, _)| r);
    if file_rate != Some(rate) || super::family::swap_to(rate, settings).is_some() {
        return None;
    }
    let (out_rate, fs) = super::radio::chain::out_rate_for(rate, settings.fs_multiplier).ok()?;
    let s = PlayerSettings { fs_multiplier: fs, ..settings.clone() };
    let mut eng = s.to_engine();
    eng.out_rate = out_rate;
    let head = rec.head();
    // The ceiling the first variant's level is found at (said by the start
    // itself, not here).
    let tp_target = crate::audio::logging::quietly(|| {
        let (mut t, mut c, mut o) = (head.lab_tags.clone(), head.lab_chain.clone(), head.lab_outcomes.clone());
        prepare::output_ceiling(&eng, head.lab_stats.as_ref(), &mut t, &mut c, &mut o)
    });
    let dc = match (rec.dc, eng.iir_dc_blocking) {
        (Some((l, r)), false) => prepare::DcBlock::offsets(l, r),
        (None, true) => prepare::DcBlock::high_pass(rate),
        _ => return None,
    };
    let known = rec.frames > 0
        && rec.src_peak.is_some()
        && rec.level(level_target_db(settings, tp_target), settings.isp).is_some();
    if !known {
        return None;
    }
    let base = Arc::new(super::grow::GrowSource::new(rate, rec.frames));
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = std::sync::mpsc::sync_channel::<bool>(1);
    let (g, halt, p, frames) = (base.clone(), stop.clone(), path.to_path_buf(), rec.frames);
    let patches = rec.values_l.len() + rec.values_r.len();
    let say = dc.clone();
    std::thread::Builder::new()
        .name("aura-source-decode".into())
        .spawn(move || {
            super::source_stages::set_thread_priority(if urgent { 1 } else { -1 });
            // Whatever happens to the decode, the stream stops waiting.
            struct Over(Arc<super::grow::GrowSource>);
            impl Drop for Over {
                fn drop(&mut self) {
                    self.0.finish();
                }
            }
            let _over = Over(g.clone());
            let (mut dc, mut patch, mut at) = (dc, rec.patcher(), 0usize);
            let tx2 = tx.clone();
            let r = crate::audio::converter::decode::decode_in_pieces(
                &p,
                frames,
                &mut |plain| {
                    if !plain {
                        let _ = tx2.try_send(false);
                    }
                },
                &mut |pl, pr| {
                    if halt.load(Ordering::Acquire) {
                        return false;
                    }
                    let (mut l, mut r) = (pl.to_vec(), pr.to_vec());
                    dc.apply(&mut l, &mut r);
                    patch.apply(at, &mut l, &mut r);
                    g.push(&l, &r);
                    if at == 0 {
                        let _ = tx.try_send(true);
                    }
                    at += l.len();
                    true
                },
            );
            match r {
                Err(e) if at > 0 => crate::aelog!("[PLAYER] {}: WARNING: its decode in pieces: {}", p.display(), e),
                Err(_) => {
                    let _ = tx.try_send(false);
                }
                Ok(_) => {}
            }
        })
        .ok()?;
    if !rx.recv().unwrap_or(false) {
        stop.store(true, Ordering::Release);
        return None;
    }
    say.say();
    crate::aelog!(
        "[PLAYER] track analysis from the cache: statistics, DC, declip ({} samples put back) - streamed as it is decoded",
        patches
    );
    let h = HeadOut { s, eng, rate, out_rate, l: Vec::new(), r: Vec::new(), head, analysis: Some(key), swapped: None };
    Some((h, base, stop))
}

/// `pieces`: a track whose analysis record holds all a start reads may be
/// streamed while it is decoded (`head_in_pieces`) — a first variant's
/// start; its `src` then waits for the stream's end (`src_pending`).
fn start_stream(
    path: &Path,
    settings: &PlayerSettings,
    cancel: &AtomicBool,
    urgent: bool,
    pieces: bool,
    prep: &super::arming::Prep,
) -> Result<Option<Started>, String> {
    use crate::audio::converter::pipeline::prepare;
    use super::source_stages::{set_thread_priority, stream_pool, SourcePlan, SourceStages, SourceTally, StreamInput};
    if let Some((frames, _, _)) = crate::audio::converter::decode::probe_input_frames(path) {
        if frames.saturating_mul(16) > STREAM_COPY_MAX_BYTES {
            crate::aelog!("[PLAYER] {}: too long to stream its source stages — prepared the old way", path.display());
            return Ok(None);
        }
    }
    let (head, growing) = crate::audio::converter::decode::with_step_listener(prep.listener(), || {
        crate::audio::converter::decode::set_status(&format!(
            "Decoding: {}",
            path.file_name().unwrap_or_default().to_string_lossy()
        ));
        match pieces.then(|| head_in_pieces(path, settings, urgent)).flatten() {
            Some((h, base, stop)) => Ok((Some(h), Some((base, stop)))),
            None => stream_head(path, settings, cancel).map(|h| (h, None)),
        }
    })?;
    let Some(HeadOut { s, eng, rate, out_rate, l, r, head, analysis, swapped }) = head else { return Ok(None) };
    let prepare::SourceHead {
        lab_stats,
        lab_tags,
        lab_chain,
        lab_outcomes,
        declip_spans_l,
        declip_spans_r,
        hot_spans_l,
        hot_spans_r,
        ..
    } = head;
    let overs_to_full_scale = s.isp
        && [&declip_spans_l, &declip_spans_r, &hot_spans_l, &hot_spans_r].iter().all(|v| v.is_empty());
    // The first variant's badges: the head's, the Headroom decision in.
    let (mut tags, mut chain, mut outcomes) = (lab_tags.clone(), lab_chain.clone(), lab_outcomes.clone());
    let tp_target = prepare::output_ceiling(&eng, lab_stats.as_ref(), &mut tags, &mut chain, &mut outcomes);
    let plan = SourcePlan::new(&s, rate);

    // The stream: the repair, the subsonic filter and the static apodizer,
    // from the track as the whole-track stages left it, into `grow` — and,
    // the Adaptive Apodizer on, what reaches the static one into `pre_apod`
    // as well, for the full variant's apodizer.
    let n = growing.as_ref().map_or(l.len(), |(g, _)| g.total());
    let base = Arc::new(SourceBuf { l, r, rate });
    let grow = Arc::new(super::grow::GrowSource::new(rate, n));
    let mut pre_apod = (s.adaptive_apodizer && plan.apodizing != 0).then(|| Arc::new(super::grow::GrowSource::new(rate, n)));
    let ss = Arc::new(StreamSrc {
        grow: grow.clone(),
        full_key: settings.source_key(),
        rate,
        out_rate,
        fs: s.fs_multiplier,
        tp_target,
        pre_apod: Mutex::new(pre_apod.clone()),
        head: StreamHead { eng, lab_stats, lab_tags, lab_chain, lab_outcomes },
        end: Mutex::new(None),
        analysis,
        base: Mutex::new(growing.as_ref().map(|(g, _)| g.clone())),
        swapped,
    });
    {
        let (base, plan, weak) = (base.clone(), plan.clone(), Arc::downgrade(&ss));
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
        let lean = !urgent && super::foreground::lean_here();
        std::thread::Builder::new()
            .name("aura-source-stream".into())
            .spawn(move || {
                // Urgent: above the preparations and their probes, below the
                // render — a long linear filter's first block waits for the
                // stream to be its look-ahead in (30M ×8: 42 s of source) —
                // the work on the stream's own pool, never queued behind a
                // preparation's blocks. Else below normal, as the prewarm —
                // and made beside the track's own chain (a rack change), on
                // a few cores of its own.
                set_thread_priority(if urgent { 1 } else { -1 });
                let t0 = std::time::Instant::now();
                let pool = if urgent {
                    stream_pool()
                } else if lean {
                    super::source_stages::lean_pool()
                } else {
                    None
                };
                let threads = pool.or(stream_pool()).map_or(1, |p| p.current_num_threads());
                let tally = Arc::new(Mutex::new(SourceTally::default()));
                let mut st = SourceStages::after_repairs(&plan, &declip_spans_l, &declip_spans_r, &hot_spans_l, &hot_spans_r, tally, threads);
                if let Some(pre) = &pre_apod {
                    st = st.with_tee_before_apodizer(pre.clone());
                }
                // It stops when nothing reads it any more (the track was left).
                let go_on = || Arc::strong_count(&grow) > 1;
                let end = match &growing {
                    Some((g, stop)) => {
                        let end = st.run_input(StreamInput::Growing(g), pool, &go_on, &mut |a, b| grow.push(a, b));
                        stop.store(true, std::sync::atomic::Ordering::Release);
                        end
                    }
                    None => st.run_file(&base.l, &base.r, pool, &go_on, &mut |a, b| grow.push(a, b)),
                };
                if let Some(end) = end {
                    crate::aelog!(
                        "[PLAYER] {}: the source stages streamed the whole track in {:.2} s{}",
                        name,
                        t0.elapsed().as_secs_f64(),
                        end.isp.as_ref().map_or(String::new(), |r| format!(
                            ", {} intersample overs corrected of {}{}",
                            r.fixed,
                            r.clusters,
                            if r.hot > 0 { format!(", hot={} left whole", r.hot) } else { String::new() }
                        ))
                    );
                    if let Some(ss) = weak.upgrade() {
                        *ss.end.lock().unwrap_or_else(|e| e.into_inner()) = Some(end);
                    }
                }
                // The side copy is through before the stream says so, and
                // let go of here: the full variant can take it as it is.
                if let Some(pre) = pre_apod.take() {
                    pre.finish();
                }
                grow.finish();
            })
            .map_err(|e| format!("The source stages' thread: {}", e))?;
    }
    Ok(Some(Started { ss, base, plan, s, chain, outcomes, overs_to_full_scale }))
}

/// Instant start's first variant (`StreamSrc`): what needs the whole track
/// done on all of it and the stream of the rest started (`start_stream`),
/// its chains reading the stream as it grows. None where the old quick
/// variant plays instead.
fn prepare_stream_variant(path: &Path, settings: &PlayerSettings, cancel: &AtomicBool) -> Result<Option<Variant>, String> {
    use crate::audio::converter::dsp::lab::{chain_state, CHAIN_DECLINED, CHAIN_RAN};
    let quick_key = settings.quick().source_key();
    // A listener waits: the pre-analysis worker steps aside.
    let _start = super::analysis_cache::start_begins();
    let prep = super::arming::prep_begin(path, &quick_key, false);
    let Some(Started { ss, base, plan, s, chain: lab_chain, outcomes: lab_outcomes, overs_to_full_scale }) =
        start_stream(path, settings, cancel, true, true, &prep)?
    else {
        return Ok(None);
    };
    let declip_ran = lab_chain.contains(&"DC");

    // The chain's tokens and rows in the engine's order: declip, the streamed
    // repair and subsonic filter, AHR, the apodizer.
    let streamed = plan.tokens();
    let mut tokens: Vec<String> = Vec::new();
    if declip_ran {
        tokens.push("DC".into());
    }
    tokens.extend(streamed.iter().filter(|t| !t.starts_with("Apod")).cloned());
    if lab_chain.contains(&"AHR") {
        tokens.push("AHR".into());
    }
    tokens.extend(streamed.iter().filter(|t| t.starts_with("Apod")).cloned());
    let outcome = |feat: &str| lab_outcomes.iter().rev().find(|o| o.feature == feat);
    let mut stages: Vec<(String, u8, String)> = Vec::new();
    if let Some(o) = outcome("DECLIP").filter(|_| s.declip) {
        stages.push(("DC".into(), chain_state(o.level), o.text.clone()));
    }
    if plan.isp {
        stages.push(("ISP".into(), CHAIN_RAN, "intersample overs repaired as the track plays".into()));
    }
    if plan.subsonic_hz != 0 {
        stages.push(("SUB".into(), CHAIN_RAN, format!("linear-phase high-pass below {} Hz as the track plays", plan.subsonic_hz)));
    }
    if let Some(o) = outcome("AHR").filter(|_| s.adaptive_headroom) {
        stages.push(("AHR".into(), chain_state(o.level), o.text.clone()));
    }
    if s.adaptive_apodizer {
        let why = if plan.apodizing > 0 {
            "the static preset plays until the adaptive filter is ready"
        } else {
            "the adaptive filter comes in when it is ready"
        };
        stages.push(("AA".into(), CHAIN_DECLINED, why.into()));
    }
    let mut notes: Vec<String> = lab_outcomes.iter().map(|o| format!("{}: {}", o.feature, o.text)).collect();
    notes.extend(ss.swapped.map(|(from, to)| super::family::note(from, to, ss.fs, &settings.refused_rates)));
    // Its level by the full variant's rule, on the whole track as the head
    // left it: the first sound plays where the full variant will. A slow gain
    // starting at 0 dB took seconds to find a hot track's level, its limiter
    // cutting the overs meanwhile (a source at +7.4 dBTP: up to 5.7 dB, the
    // error 17 dB under the music), and the full variant then came in up to
    // 8 dB lower. The stream's repair comes after the head: where nothing is
    // over full scale as decoded and declip drew nothing over it, the overs it
    // converges on end at full scale — the peak the full variant will find
    // (a loud CD: +1.35 dBTP as decoded, +0.03 after the repair). Elsewhere
    // the repair leaves the peak where it is.
    let (tp, lim_local) = super::analysis_cache::level(ss.analysis.as_deref(), level_target_db(settings, ss.tp_target), settings.isp, || {
        // Streamed while it is decoded: the record held it; else the whole.
        let whole = if base.len() == 0 { ss.whole_base().unwrap_or_else(|| base.clone()) } else { base.clone() };
        source_level(&whole, settings, ss.tp_target, true)
    });
    let tp = if overs_to_full_scale { tp.min(1.0) } else { tp };
    prep.finish(base.rate, ss.grow.total(), false);
    Ok(Some(Variant {
        key: PlayerSettings { fs_multiplier: s.fs_multiplier, ..settings.quick() }.source_key(),
        l: (ss.out_rate / base.rate) as usize,
        out_rate: ss.out_rate,
        tp_target_dbtp: ss.tp_target,
        src: base,
        tp_pred_lin: tp,
        lim_local,
        tokens,
        notes,
        stages,
        quick: true,
        direct: false,
        source_id: source_id_for(path, settings),
        dsd: None,
        stream: Some(ss),
    }))
}

/// A first variant still fits `s`: an old quick one always (decode and DC
/// are the same for every rack with the quick key), a stream only for the
/// rack it streams for — its sound is that rack's repair, filter and
/// apodizer, and its badges say so.
pub fn first_variant_fits(v: &Variant, s: &PlayerSettings) -> bool {
    v.stream.as_ref().map_or(true, |ss| ss.full_key == s.source_key())
}

/// The full variant from a stream of source stages: the first variant's
/// (`from`, when it streams for this rack) or one started here, waited for
/// and taken as the source — what `prepare_variant` makes with
/// `prepare_audio_phase`, to the bit and with the same badges, but decoded
/// once and streamed many times faster. The Adaptive Apodizer, on, looks at
/// what the stream hands its static preset and runs as the file path runs
/// it (`prepare::adaptive_verdict`, `prepare::apply_apodizer`). `probe` runs
/// while the stream does, on the full variant to be — its source still
/// growing — when nothing after the stream changes it (no Adaptive
/// Apodizer): Instant start off's output probe. `urgent` as in
/// `start_stream`. The old way where no stream can be made.
/// A track's own 4× true peak and the output limiter's decision on it, in
/// pieces side by side — on the stream's own pool when a listener waits:
/// what a variant's level is decided from before its chain is rendered
/// (`level_gain`).
fn source_level(src: &SourceBuf, settings: &PlayerSettings, tp_target: f64, urgent: bool) -> (f64, bool) {
    let target_db = level_target_db(settings, tp_target);
    let target_lin = 10f64.powf(target_db / 20.0);
    let peaks = || {
        let tp = crate::audio::converter::dsp::true_peak::measure_true_peak_parallel(&src.l, &src.r);
        let local = !settings.isp
            || crate::audio::converter::dsp::lab::isp::output_limit_is_local_parallel(&src.l, &src.r, target_lin, src.rate);
        (tp, local)
    };
    match super::source_stages::stream_pool().filter(|_| urgent) {
        Some(p) => p.install(peaks),
        None => peaks(),
    }
}

pub fn prepare_full_variant(
    path: &Path,
    settings: &PlayerSettings,
    cancel: &AtomicBool,
    from: Option<Arc<StreamSrc>>,
    urgent: bool,
    probe: Option<&dyn Fn(&Variant)>,
) -> Result<Variant, String> {
    use crate::audio::converter::pipeline::prepare;
    let _self_only = crate::audio::cancel_flag::self_only(cancel);
    if settings.mode == Mode::Direct {
        return prepare_variant(path, settings, false, cancel);
    }
    let from = from.filter(|ss| ss.full_key == settings.source_key());
    // Its own stream, a listener waiting: the pre-analysis worker steps aside.
    let _start = (urgent && from.is_none()).then(super::analysis_cache::start_begins);
    let prep = super::arming::prep_begin(path, &settings.source_key(), from.is_none());
    let (ss, own_base) = match from {
        Some(ss) => (ss, None),
        None => match start_stream(path, settings, cancel, urgent, false, &prep)? {
            Some(st) => (st.ss, Some(st.base)),
            None => {
                drop(prep);
                return prepare_variant(path, settings, false, cancel);
            }
        },
    };
    let rate = ss.rate;
    let (out_rate, l) = (ss.out_rate, (ss.out_rate / rate) as usize);
    let key = PlayerSettings { fs_multiplier: ss.fs, ..settings.clone() }.source_key();
    let sid = source_id_for(path, settings);
    // The stream's stages, for the arming bar: mostly the repair.
    prep.step("isp");
    if let (Some(probe), Some(base), false) = (probe, &own_base, settings.adaptive_apodizer) {
        let peak = base.l.iter().chain(base.r.iter()).fold(0.0f64, |m, &x| m.max(x.abs()));
        probe(&Variant {
            key: key.clone(),
            src: base.clone(),
            out_rate,
            l,
            tp_target_dbtp: ss.tp_target,
            tp_pred_lin: peak,
            lim_local: true,
            tokens: vec![],
            notes: vec![],
            stages: vec![],
            quick: false,
            direct: false,
            source_id: sid.clone(),
            dsd: None,
            stream: Some(ss.clone()),
        });
    }
    drop(own_base);
    if !ss.grow.wait_done(cancel) {
        return Err("Cancelled".into());
    }
    let (Some(streamed), true) = (ss.grow.complete(), ss.end.lock().unwrap_or_else(|e| e.into_inner()).is_some()) else {
        // Stopped short: nothing more to wait for — the old way.
        drop(prep);
        return prepare_variant(path, settings, false, cancel);
    };

    // What the file path reports, in its order: the head's, the repair's and
    // the subsonic filter's, the Headroom decision, the apodizer.
    let head = &ss.head;
    let eng = &head.eng;
    let (mut tags, mut chain, mut outcomes) = (head.lab_tags.clone(), head.lab_chain.clone(), head.lab_outcomes.clone());
    {
        let end = ss.end.lock().unwrap_or_else(|e| e.into_inner());
        let end = end.as_ref().expect("looked at above");
        if eng.lab.isp {
            prepare::isp_outcome(end.isp.as_ref(), &mut tags, &mut chain, &mut outcomes);
        }
        if eng.subsonic_hz != 0 {
            let (frames, e_l, e_r) = end.sub_removed.unwrap_or((streamed.len(), 0.0, 0.0));
            let taps = crate::audio::converter::apodize::design_subsonic_highpass(rate, eng.subsonic_hz).len();
            let rep = crate::audio::converter::apodize::subsonic_report(taps, frames, e_l, e_r);
            prepare::subsonic_outcome(eng.subsonic_hz, &rep, &mut chain, &mut outcomes);
        }
    }
    let tp_target = prepare::output_ceiling(eng, head.lab_stats.as_ref(), &mut tags, &mut chain, &mut outcomes);
    let mut aa_ui = None;
    let (src, apod_tag) = if settings.adaptive_apodizer {
        // What reached the static preset: the side copy, or the stream's
        // output where there is no static preset to reach.
        let side = ss.pre_apod.lock().unwrap_or_else(|e| e.into_inner()).take();
        let pre = match &side {
            Some(g) => g.complete(),
            None if eng.apodizing == 0 || rate > 48_000 => Some(streamed.clone()),
            None => None,
        };
        let Some(pre) = pre else {
            // Taken by an earlier full variant of this stream: the old way.
            drop(prep);
            return prepare_variant(path, settings, false, cancel);
        };
        drop(side);
        let (plan, ui) = crate::audio::converter::decode::with_step_listener(prep.listener(), || {
            prepare::adaptive_verdict(&pre.l, &pre.r, rate, eng, cancel, None)
        })?;
        aa_ui = Some(ui);
        match plan {
            Some(plan) => {
                // Its own copy through the filter: the side copy itself when
                // nothing else holds it.
                drop(streamed);
                let (mut al, mut ar) = match Arc::try_unwrap(pre) {
                    Ok(b) => (b.l, b.r),
                    Err(pre) => (pre.l.clone(), pre.r.clone()),
                };
                let tag = crate::audio::converter::decode::with_step_listener(prep.listener(), || {
                    prepare::apply_apodizer(&mut al, &mut ar, rate, eng, Some(&plan), true, &mut chain, cancel)
                })?;
                (Arc::new(SourceBuf { l: al, r: ar, rate }), tag)
            }
            // Declined: the static preset, which the stream ran.
            None => (streamed, prepare::static_apod_tag(eng, rate)),
        }
    } else {
        (streamed, prepare::static_apod_tag(eng, rate))
    };
    if cancel.load(std::sync::atomic::Ordering::Acquire) {
        return Err("Cancelled".into());
    }

    // The source's own 4× peak and the output limiter's decision, as
    // `prepare_variant` measures them — in pieces side by side.
    prep.step("measure");
    let (tp, lim_local) = source_level(&src, settings, tp_target, urgent);
    let (tokens, mut notes, stages) = variant_texts(settings, &chain, apod_tag.as_ref(), &outcomes, aa_ui.as_ref());
    notes.extend(ss.swapped.map(|(from, to)| super::family::note(from, to, ss.fs, &settings.refused_rates)));
    let env_on_disk = matches!(settings.phase, Phase::Hybrid | Phase::Alpha)
        && !sid.is_empty()
        && CACHE_DIR.get().is_some_and(|d| envelope_sidecar(d, &format!("{}|{}", sid, key)).exists());
    prep.finish(rate, src.len(), env_on_disk);
    Ok(Variant {
        stream: None,
        key,
        out_rate,
        l,
        tp_target_dbtp: tp_target,
        tp_pred_lin: tp,
        lim_local,
        tokens,
        notes,
        stages,
        quick: false,
        direct: false,
        source_id: sid,
        dsd: None,
        src,
    })
}

/// A 16-bit stereo WAV of `l`/`r` at `rate`, for other modules' tests.
#[cfg(test)]
pub(crate) fn write_test_wav16(path: &Path, rate: u32, l: &[f64], r: &[f64]) {
    let n = l.len().min(r.len());
    let data = (n * 4) as u32;
    let mut b = Vec::with_capacity(44 + n * 4);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 4).to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    for i in 0..n {
        for v in [l[i], r[i]] {
            b.extend_from_slice(&((v * 32768.0).round().clamp(-32768.0, 32767.0) as i16).to_le_bytes());
        }
    }
    std::fs::write(path, b).expect("write the test file");
}

/// A full variant's tokens, notes and rows from what its preparation
/// reported: the chain's tokens (a static apodizer's tag after them, once),
/// one note per outcome, and the rows `source_stages` makes of them.
fn variant_texts(
    s: &PlayerSettings,
    lab_chain: &[&str],
    apod_tag: Option<&String>,
    outcomes: &[crate::audio::converter::dsp::lab::LabOutcome],
    aa_ui: Option<&(bool, String)>,
) -> (Vec<String>, Vec<String>, Vec<(String, u8, String)>) {
    let mut tokens: Vec<String> = lab_chain.iter().map(|t| t.to_string()).collect();
    if let Some(tag) = apod_tag {
        if !tokens.iter().any(|t| t == tag) {
            tokens.push(tag.clone());
        }
    }
    let notes = outcomes.iter().map(|o| format!("{}: {}", o.feature, o.text)).collect();
    (tokens, notes, source_stages_of(s, outcomes, aa_ui))
}

/// The source stages the way the converter's per-file chain reports them —
/// process.rs builds its row from the same outcomes with the same mapping
/// (DECLIP → DC, …, the Adaptive Apodizer's own verdict for AA) — so a badge
/// in the player says exactly what the same badge says on a converted row.
fn source_stages_of(
    s: &PlayerSettings,
    outcomes: &[crate::audio::converter::dsp::lab::LabOutcome],
    aa_ui: Option<&(bool, String)>,
) -> Vec<(String, u8, String)> {
    use crate::audio::converter::dsp::lab;
    let mut out = Vec::new();
    let mut from_outcome = |on: bool, feat: &str, tok: &str| {
        if !on {
            return;
        }
        if let Some(o) = outcomes.iter().rev().find(|o| o.feature == feat) {
            out.push((tok.to_string(), lab::chain_state(o.level), o.text.clone()));
        }
    };
    from_outcome(s.declip, "DECLIP", "DC");
    from_outcome(s.isp, "ISP", "ISP");
    from_outcome(s.subsonic_hz != 0, "SUB", "SUB");
    from_outcome(s.adaptive_headroom, "AHR", "AHR");
    if s.adaptive_apodizer {
        if let Some((treated, note)) = aa_ui {
            out.push(("AA".into(), if *treated { lab::CHAIN_RAN } else { lab::CHAIN_DECLINED }, note.clone()));
        }
    }
    out
}

/// A why with something added to it, as one line.
fn join_why(why: &str, more: &str) -> String {
    if why.is_empty() { more.to_string() } else { format!("{}; {}", why, more) }
}

/// Filter banks, XTC pairs, subsonic guards, envelopes and plans, cached.
pub struct Resources {
    banks: Mutex<Vec<(String, Arc<Bank>)>>,
    /// Banks being built now, by key: a second asker waits for the first
    /// rather than build it again (the pair's bank is ordered ahead of the
    /// chain that takes it).
    banks_loading: Mutex<std::collections::HashSet<String>>,
    banks_loaded: std::sync::Condvar,
    xtc: Mutex<HashMap<String, Arc<(Vec<f64>, Vec<f64>)>>>,
    guards: Mutex<HashMap<(u32, u32), Arc<Vec<f64>>>>,
    envs: Mutex<HashMap<String, Arc<Envelope>>>,
    /// One computation of an envelope at a time, a key: a second caller
    /// waits for the first and takes what it made (`envelope`).
    env_turns: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    plans: Mutex<HashMap<String, Arc<Plan>>>,
    /// The output-peak probe's short banks, apart from the real ones.
    probe_banks: Mutex<HashMap<String, Arc<Bank>>>,
    /// `output_peak` results, keyed by track, variant, phase, XTC, ceiling.
    out_peaks: Mutex<HashMap<String, OutPeak>>,
    /// The full chain's probe per track and rack (no phase-envelope or
    /// ceiling in the key): what a quick chain of the same track takes when
    /// it plays again (`quick_peak`).
    quick_hints: Mutex<HashMap<String, OutPeak>>,
    /// Per track: the rail the declip stage would repair from, or None
    /// (`declip::plateau_rail` on the quick variant's audio).
    clip_rails: Mutex<HashMap<String, Option<f64>>>,
    cache_dir: PathBuf,
}

/// Keep at most this many banks resident (30M two-bank chains need two); a
/// multistage stage 0 counts as 1/L of one (`bank_weight`).
const MAX_BANKS: usize = 3;

/// And at most this many bytes of spectra in the banks no stream holds. The
/// weight above takes a stage 0 for 1/L of a stored rung's bank, but Auto's
/// filter is a track's own (its taps follow the track's length) and its
/// stage 0 is hundreds of MB: 48 of them were kept, a pair a track, and a
/// long listen grew the engine to ~10 GB. Three 30M ×16 banks fit under it
/// as before; banks a stream still plays are never dropped here (dropping
/// them frees nothing and a seek would build them again).
const MAX_BANK_BYTES: usize = 2 << 30;

/// Drops the oldest banks no one else holds until those left weigh at most
/// `MAX_BANKS` and the idle ones' spectra at most `max_bytes`; the newest
/// entry (the one just built) always stays.
fn trim_banks(g: &mut Vec<(String, Arc<Bank>)>, max_bytes: usize) {
    while g.iter().map(|(_, b)| bank_weight(b)).sum::<usize>() > MAX_BANKS * 16 {
        g.remove(0);
    }
    let idle = |g: &Vec<(String, Arc<Bank>)>| {
        g.iter().take(g.len().saturating_sub(1)).filter(|(_, b)| Arc::strong_count(b) == 1).map(|(_, b)| b.bytes()).sum::<usize>()
    };
    let before = g.iter().map(|(_, b)| b.bytes()).sum::<usize>();
    let mut dropped = 0;
    while idle(g) > max_bytes {
        let Some(i) = g.iter().take(g.len().saturating_sub(1)).position(|(_, b)| Arc::strong_count(b) == 1) else { break };
        g.remove(i);
        dropped += 1;
    }
    if dropped > 0 {
        crate::aelog!(
            "[MEM] filter banks: {} idle let go, {} kept — {} MB of spectra (was {} MB)",
            dropped,
            g.len(),
            g.iter().map(|(_, b)| b.bytes()).sum::<usize>() >> 20,
            before >> 20
        );
    }
}

/// The key a bank is kept under: its filter, its branches and its alignment —
/// and for the band-weighted alignment the rate it plays at as well. That
/// delay is measured over 200 Hz – 6 kHz, a different stretch of the filter at
/// another rate, and one blob plays at more than one: the ×4 blob takes 48 kHz
/// to 192 kHz and 96 kHz to 384 kHz (`filter::design_rate`).
fn bank_key(path: &str, l: usize, align: Alignment, out_rate: u32) -> String {
    match align {
        Alignment::BandWeighted => format!("{}|{}|{:?}|{}", path, l, align, out_rate),
        _ => format!("{}|{}|{:?}", path, l, align),
    }
}

/// The key of a multistage stage 0 (`Bank::stage0`): never a single-stage
/// bank's. The rate names the short chain (its family and ratio) and the
/// band-weighted trim.
fn stage0_key(path: &str, l: usize, align: Alignment, out_rate: u32) -> String {
    format!("{}|{}|{:?}|{}|ms", path, l, align, out_rate)
}

/// What a cached bank counts against `MAX_BANKS`, in sixteenths: a whole
/// bank 16, a stage 0 (one branch of L) 16 / L.
fn bank_weight(b: &Bank) -> usize {
    if b.ms.is_some() { 16 / b.ratio().clamp(1, 16) } else { 16 }
}

/// When and where the pair's banks were asked for, by path: (path, from, to,
/// thread) (tests).
#[cfg(test)]
static PAIR_BUILDS: Mutex<Vec<(String, std::time::Instant, std::time::Instant, std::thread::ThreadId)>> =
    Mutex::new(Vec::new());

/// `f`, asking for the bank at `path` for a pair (`pair_banks`); tests see
/// when it ran.
fn timed_build<R>(path: &str, f: impl FnOnce() -> R) -> R {
    #[cfg(test)]
    let t0 = std::time::Instant::now();
    let r = f();
    #[cfg(test)]
    PAIR_BUILDS.lock().unwrap().push((path.to_string(), t0, std::time::Instant::now(), std::thread::current().id()));
    #[cfg(not(test))]
    let _ = path;
    r
}

/// The running player's cache directory: a preparation looks there for the
/// Hybrid-Phase envelope of the variant it made (the arming bar then knows
/// whether the pair will need one computed).
static CACHE_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// The file the onset envelope for `disk_key` (source id | variant key) is
/// kept in.
fn envelope_sidecar(cache_dir: &Path, disk_key: &str) -> PathBuf {
    cache_dir.join(format!("{:016x}{}", fnv(disk_key), ENVELOPE_SUFFIX))
}

impl Resources {
    pub fn new(cache_dir: PathBuf) -> Resources {
        let _ = std::fs::create_dir_all(&cache_dir);
        let _ = CACHE_DIR.set(cache_dir.clone());
        #[cfg(not(test))]
        super::analysis_cache::init(&cache_dir);
        super::arming::load_in_background();
        Resources {
            banks: Mutex::new(Vec::new()),
            banks_loading: Mutex::new(std::collections::HashSet::new()),
            banks_loaded: std::sync::Condvar::new(),
            xtc: Mutex::new(HashMap::new()),
            guards: Mutex::new(HashMap::new()),
            envs: Mutex::new(HashMap::new()),
            env_turns: Mutex::new(HashMap::new()),
            plans: Mutex::new(HashMap::new()),
            probe_banks: Mutex::new(HashMap::new()),
            out_peaks: Mutex::new(HashMap::new()),
            quick_hints: Mutex::new(HashMap::new()),
            clip_rails: Mutex::new(HashMap::new()),
            cache_dir,
        }
    }

    /// The banks the first start of rack `s` from a `src` Hz track takes,
    /// built into the cache ahead of it, under the keys the chain asks for
    /// (`phase_stage`): the multistage stage 0 of its phase, both halves for
    /// Hybrid-Phase and alpha-HP. A start meanwhile waits only for a bank
    /// being built under its own key. Single-stage racks are not built ahead:
    /// a 30M pair holds 0.9 GB. Returns whether anything was asked for.
    pub fn warm_rack(&self, s: &PlayerSettings, src: u32) -> bool {
        let l = s.fs_multiplier as usize;
        let rate = src * l as u32;
        let Some(chain) = multistage_for(s, src, l, false) else {
            return false;
        };
        let find = |phase: &str| crate::audio::converter::dsp::filter::find_precomputed_filter(s.taps, src, rate, phase);
        match s.phase {
            Phase::Hybrid | Phase::Alpha => {
                let (Some(lin), Some(min)) = (find("linear_phase"), find("minimum_phase")) else { return false };
                let _ = self.pair_stage0(&lin, Alignment::Linear, &min, l, rate, chain);
            }
            Phase::Linear => {
                let Some(lin) = find("linear_phase") else { return false };
                let _ = self.bank_stage0(&lin, l, Alignment::Linear, rate, chain);
            }
            Phase::Minimum => {
                let Some(min) = find("minimum_phase") else { return false };
                let _ = self.bank_stage0(&min, l, Alignment::None, rate, chain);
            }
            Phase::Tfs => return false,
        }
        true
    }

    /// A Hybrid-Phase or alpha-HP rack's pair: the minimum-phase bank it adds
    /// to the linear one, built into the cache ahead of the chain that takes
    /// it (`phase_stage`) — the same bank under the same key, built once
    /// (`bank` waits for one being built). Nothing for another rack.
    pub fn warm_pair_bank(&self, v: &Variant, s: &PlayerSettings) {
        if !matches!(s.phase, Phase::Hybrid | Phase::Alpha) || v.direct {
            return;
        }
        // The filter `phase_stage` takes: this variant's factor's.
        let src = v.out_rate / v.l.max(1) as u32;
        let Some(path) = crate::audio::converter::dsp::filter::find_track_filter(s.taps, s.auto_shift, track_frames(v), src, v.out_rate, "minimum_phase") else {
            return;
        };
        let t0 = std::time::Instant::now();
        let warmed = match multistage_for(s, src, v.l, false) {
            Some(chain) => self.bank_stage0(&path, v.l, Alignment::BandWeighted, v.out_rate, chain),
            None => self.bank(&path, v.l, Alignment::BandWeighted, v.out_rate),
        };
        match warmed {
            Ok(_) => crate::aelog!(
                "[PLAYER] HP pair: the minimum-phase bank is in the cache ({:.0} ms)",
                t0.elapsed().as_secs_f64() * 1e3
            ),
            Err(e) => crate::aelog!("[PLAYER] HP pair: the minimum-phase bank ahead: {}", e),
        }
    }

    /// `bank`, or for the output-peak probe a bank from its own small cache:
    /// its 5k filters must never push a real bank out of the three kept.
    fn bank_in(&self, probe: bool, path: &str, l: usize, align: Alignment, out_rate: u32) -> Result<Arc<Bank>, String> {
        if !probe {
            return self.bank(path, l, align, out_rate);
        }
        let key = bank_key(path, l, align, out_rate);
        if let Some(b) = self.probe_banks.lock().unwrap().get(&key) {
            return Ok(b.clone());
        }
        let b = Arc::new(Bank::load(path, l, align, out_rate)?);
        let mut g = self.probe_banks.lock().unwrap();
        if g.len() >= 8 {
            g.clear();
        }
        g.insert(key, b.clone());
        Ok(b)
    }

    pub fn bank(&self, path: &str, l: usize, align: Alignment, out_rate: u32) -> Result<Arc<Bank>, String> {
        self.cached_bank(bank_key(path, l, align, out_rate), || Bank::load(path, l, align, out_rate))
    }

    /// The multistage stage 0 of the filter at `path` at ×`l` through
    /// `chain` (`Bank::load_stage0`), cached beside the whole banks.
    pub fn bank_stage0(&self, path: &str, l: usize, align: Alignment, out_rate: u32, chain: &[H1Stage]) -> Result<Arc<Bank>, String> {
        self.cached_bank(stage0_key(path, l, align, out_rate), || Bank::load_stage0(path, l, align, out_rate, chain))
    }

    fn cached_bank(&self, key: String, build: impl FnOnce() -> Result<Bank, String>) -> Result<Arc<Bank>, String> {
        loop {
            // One build a key: the same bank asked for while it is being
            // built is waited for, then taken from the cache (one that failed
            // is tried again here). The cache is read under this lock: a
            // build ends by caching its bank, then letting go of its key.
            let loading = self.banks_loading.lock().unwrap();
            {
                let mut g = self.banks.lock().unwrap();
                if let Some(i) = g.iter().position(|(k, _)| *k == key) {
                    let e = g.remove(i);
                    let b = e.1.clone();
                    g.push(e);
                    return Ok(b);
                }
            }
            if loading.contains(&key) {
                drop(self.banks_loaded.wait_while(loading, |l| l.contains(&key)).unwrap());
                continue;
            }
            let mut loading = loading;
            loading.insert(key.clone());
            break;
        }
        // Whatever happens to the build, the key stops being built.
        struct Built<'a>(&'a Resources, String);
        impl Drop for Built<'_> {
            fn drop(&mut self) {
                self.0.banks_loading.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.1);
                self.0.banks_loaded.notify_all();
            }
        }
        let _built = Built(self, key.clone());
        let b = Arc::new(build()?);
        crate::aelog!(
            "[PLAYER] bank {} ×{}{} — {} MB of spectra",
            Path::new(&b.path).file_name().unwrap_or_default().to_string_lossy(),
            b.ratio(),
            if b.ms.is_some() { " (multistage: branch 0 at the source rate)" } else { "" },
            b.bytes() / (1 << 20)
        );
        let mut g = self.banks.lock().unwrap();
        g.push((key, b.clone()));
        trim_banks(&mut g, MAX_BANK_BYTES);
        Ok(b)
    }

    /// The two banks of a Hybrid-Phase or alpha-HP pair: the linear one at
    /// `lin`, lined up as `lin_align` (a file's: `Alignment::Linear`; a
    /// stream's own linear filter looks ahead less, `stream_linear`), and the
    /// minimum-phase one lined up beside it at `min`, each the bank `bank`
    /// builds alone. Where either is not in the cache they are built side by
    /// side — the minimum-phase one on a thread of its own — not one after
    /// the other.
    ///
    /// A plain scoped thread, NOT `rayon::join`: `bank` waits on a condition
    /// variable for a key another caller is building, and chains are built on
    /// rayon workers as well (the power pool). A rayon worker waiting for a
    /// task it handed out runs other tasks meanwhile; one of them asking for a
    /// key that the same worker is building further down its own stack would
    /// wait for ever. A plain thread only waits.
    pub fn pair_banks(&self, lin: &str, lin_align: Alignment, min: &str, l: usize, out_rate: u32) -> Result<(Arc<Bank>, Arc<Bank>), String> {
        self.pair_of(
            lin,
            lin_align,
            min,
            (bank_key(lin, l, lin_align, out_rate), bank_key(min, l, Alignment::BandWeighted, out_rate)),
            |path, align| self.bank(path, l, align, out_rate),
        )
    }

    /// `pair_banks` for the multistage upsampler: the two halves' stage 0s
    /// (`bank_stage0`) through `chain`, built side by side the same way.
    pub fn pair_stage0(&self, lin: &str, lin_align: Alignment, min: &str, l: usize, out_rate: u32, chain: &[H1Stage]) -> Result<(Arc<Bank>, Arc<Bank>), String> {
        self.pair_of(
            lin,
            lin_align,
            min,
            (stage0_key(lin, l, lin_align, out_rate), stage0_key(min, l, Alignment::BandWeighted, out_rate)),
            |path, align| self.bank_stage0(path, l, align, out_rate, chain),
        )
    }

    /// The pair behind `pair_banks` and `pair_stage0`: `get` asks for one
    /// bank, `keys` are the two banks' cache keys.
    fn pair_of(
        &self,
        lin: &str,
        lin_align: Alignment,
        min: &str,
        keys: (String, String),
        get: impl Fn(&str, Alignment) -> Result<Arc<Bank>, String> + Sync,
    ) -> Result<(Arc<Bank>, Arc<Bank>), String> {
        let (lin_key, min_key) = keys;
        let cached = {
            let g = self.banks.lock().unwrap();
            [&lin_key, &min_key].iter().all(|key| g.iter().any(|(k, _)| k == *key))
        };
        if cached {
            return Ok((get(lin, lin_align)?, get(min, Alignment::BandWeighted)?));
        }
        let t0 = std::time::Instant::now();
        let get = &get;
        let (a, b) = std::thread::scope(|sc| {
            let other = std::thread::Builder::new()
                .name("aura-pair-bank".into())
                .spawn_scoped(sc, || timed_build(min, || get(min, Alignment::BandWeighted)));
            let a = timed_build(lin, || get(lin, lin_align));
            let b = match other {
                Ok(h) => h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)),
                // No thread to be had: one after the other.
                Err(_) => get(min, Alignment::BandWeighted),
            };
            (a, b)
        });
        let (a, b) = (a?, b?);
        crate::aelog!(
            "[PLAYER] HP pair: both banks in {:.0} ms, built side by side",
            t0.elapsed().as_secs_f64() * 1e3
        );
        Ok((a, b))
    }

    pub(super) fn xtc_pair(&self, s: &PlayerSettings, out_rate: u32) -> Result<Arc<(Vec<f64>, Vec<f64>)>, String> {
        let g = s.engine_geometry();
        let key = format!("{:?}|{}", s.xtc_geometry, out_rate);
        if let Some(p) = self.xtc.lock().unwrap().get(&key) {
            return Ok(p.clone());
        }
        use crate::audio::converter::dsp::lab::xtc;
        let geo = xtc::XtcGeometry {
            speaker_spacing_mm: g.speaker_span_mm,
            listener_distance_mm: g.depth_mm(),
            head_width_mm: g.head_width_mm,
            strength: 1.0,
        };
        let pair = Arc::new(xtc::design_xtc_filters(geo, out_rate)?);
        self.xtc.lock().unwrap().insert(key, pair.clone());
        Ok(pair)
    }

    pub(super) fn guard(&self, out_rate: u32, corner: u32) -> Arc<Vec<f64>> {
        let mut g = self.guards.lock().unwrap();
        g.entry((out_rate, corner))
            .or_insert_with(|| Arc::new(crate::audio::converter::apodize::design_subsonic_highpass(out_rate, corner)))
            .clone()
    }

    /// The Hybrid-Phase onset envelope of a variant. The engine writes it as
    /// a sidecar next to the "source"; the player hands it a path in its own
    /// cache directory, so nothing is ever written beside the user's music.
    pub(super) fn envelope(&self, track_key: &str, v: &Variant) -> Result<Arc<Envelope>, String> {
        let key = format!("{}|{}", track_key, v.key);
        if let Some(e) = self.envs.lock().unwrap().get(&key) {
            return Ok(e.clone());
        }
        // One computation a key: the Hybrid-Phase job of a track that started
        // while its prewarm was making the envelope made the same one beside
        // it — twice the work, at the start, and both wrote the same file. It
        // waits for the first one now, and takes what it made.
        let turn = self.env_turns.lock().unwrap().entry(key.clone()).or_default().clone();
        let _turn = turn.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(e) = self.envs.lock().unwrap().get(&key) {
            return Ok(e.clone());
        }
        // On disk the file is named after the source file (path, size,
        // modification time) and the variant, not after this session's track
        // number, so the next session finds it. generate_and_save reuses it
        // only when the detector version and the audio fingerprint inside it
        // match; anything else is computed again.
        let disk_key = if v.source_id.is_empty() { key.clone() } else { format!("{}|{}", v.source_id, v.key) };
        let stem = format!("{:016x}", fnv(&disk_key));
        let fake = self.cache_dir.join(format!("{}.flac", stem));
        let sidecar = envelope_sidecar(&self.cache_dir, &disk_key);
        // Read back from a file an earlier session wrote, or computed now:
        // only a computed one teaches the arming bar what it takes.
        let computed = !sidecar.exists();
        let t_env = std::time::Instant::now();
        let cancel = AtomicBool::new(false);
        // A first variant streamed while it is decoded: its whole track.
        let src = source_of(v).ok_or_else(|| "the track's decode stopped short".to_string())?;
        let load = || -> Result<(Vec<f64>, f64), String> {
            crate::audio::hpss_native::generate_and_save(&fake, &src.l, &src.r, src.rate, &cancel)?;
            crate::audio::hybrid_phase::load_analysis_envelope(&fake)
                .ok_or_else(|| "onset envelope could not be read back".to_string())
        };
        let loaded = match load() {
            Ok(e) => Ok(e),
            // A file cut short (a crash while writing it) still carries the
            // version and the fingerprint at its head and passes the reuse
            // check, then fails to parse: drop it and compute afresh.
            Err(_) => {
                let _ = std::fs::remove_file(&sidecar);
                load()
            }
        };
        if computed && loaded.is_ok() {
            super::arming::learned_env(src.rate, src.len(), t_env.elapsed().as_secs_f64());
        }
        let (analysis, analysis_sr) = loaded?;
        // Used now: the age limit of prune_envelope_cache counts from here.
        let _ = std::fs::File::options()
            .write(true)
            .open(&sidecar)
            .and_then(|f| f.set_modified(std::time::SystemTime::now()));
        let e = Arc::new(Envelope { analysis, analysis_sr });
        self.envs.lock().unwrap().insert(key, e.clone());
        Ok(e)
    }

    /// The onset envelope under `key` (track key | variant key) is in memory.
    pub fn envelope_known(&self, key: &str) -> bool {
        self.envs.lock().unwrap().contains_key(key)
    }

    /// The Hybrid-Phase plan of `v` at sensitivity `sens` (`blend::scan_plan_sens`).
    pub(super) fn plan(&self, track_key: &str, v: &Variant, env: &Envelope, sens: i8) -> Arc<Plan> {
        let key = format!("{}|{}|{}{}", track_key, v.key, v.out_rate, sens_key(sens));
        if let Some(p) = self.plans.lock().unwrap().get(&key) {
            return p.clone();
        }
        let total = frames(v) * v.l;
        let p = Arc::new(blend::scan_plan_sens(env, v.out_rate as f64, total, sens));
        self.plans.lock().unwrap().insert(key, p.clone());
        p
    }

    // analytics: §2.4 — peek helpers (try_lock, never load, never reorder LRU)

    /// Peek a loaded bank without LRU reorder or disk I/O. Returns `None` on
    /// miss or lock contention.
    pub fn peek_bank(&self, path: &Path, l: usize, align: Alignment, out_rate: u32) -> Option<Arc<Bank>> {
        let key = bank_key(&path.display().to_string(), l, align, out_rate);
        let g = self.banks.try_lock().ok()?;
        g.iter().find(|(k, _)| *k == key).map(|(_, b)| b.clone())
    }

    /// `peek_bank` for a multistage stage 0 (`bank_stage0`).
    pub fn peek_stage0(&self, path: &Path, l: usize, align: Alignment, out_rate: u32) -> Option<Arc<Bank>> {
        let key = stage0_key(&path.display().to_string(), l, align, out_rate);
        let g = self.banks.try_lock().ok()?;
        g.iter().find(|(k, _)| *k == key).map(|(_, b)| b.clone())
    }

    /// Peek the subsonic guard taps without computing them. Returns `None` on
    /// miss or lock contention.
    pub fn peek_guard(&self, rate: u32, hz: u32) -> Option<Arc<[f64]>> {
        let g = self.guards.try_lock().ok()?;
        g.get(&(rate, hz)).map(|v| {
            let s: Arc<[f64]> = Arc::from(v.as_slice());
            s
        })
    }

    /// Peek the XTC filter pair without computing it. Returns `None` on miss
    /// or lock contention.
    pub fn peek_xtc(
        &self,
        settings: &PlayerSettings,
        rate: u32,
    ) -> Option<Arc<(Vec<f64>, Vec<f64>)>> {
        let key = format!("{:?}|{}", settings.xtc_geometry, rate);
        let g = self.xtc.try_lock().ok()?;
        g.get(&key).cloned()
    }

    /// Nothing has played for a while (the controller's `idle_tick`): every
    /// cached bank no chain holds and the probe's banks go, with the tracks'
    /// envelopes and plans (kept on disk, read again at the next start).
    /// The MB of spectra let go.
    pub fn let_go_idle(&self) -> usize {
        let banks = {
            let mut g = self.banks.lock().unwrap();
            let before: usize = g.iter().map(|(_, b)| b.bytes()).sum();
            g.retain(|(_, b)| Arc::strong_count(b) > 1);
            before - g.iter().map(|(_, b)| b.bytes()).sum::<usize>()
        };
        let probe = {
            let mut g = self.probe_banks.lock().unwrap();
            let n: usize = g.values().map(|b| b.bytes()).sum();
            g.clear();
            n
        };
        self.forget_tracks_except(&[]);
        (banks + probe) >> 20
    }

    /// Drop everything tied to tracks other than `keep` (variants live in
    /// the controller; envelopes and plans are keyed by track here). The
    /// controller calls it where it trims its variants, so a long playlist
    /// with Hybrid-Phase does not keep every track's envelope and plan.
    pub fn forget_tracks_except(&self, keep: &[String]) {
        // Keys are "<track key>|…"; match up to the separator, so one track
        // key that happens to prefix another cannot keep the other alive.
        let ok = |k: &String| keep.iter().any(|t| {
            k.len() > t.len() && k.starts_with(t.as_str()) && k.as_bytes()[t.len()] == b'|'
        });
        self.envs.lock().unwrap().retain(|k, _| ok(k));
        self.env_turns.lock().unwrap().retain(|k, _| ok(k));
        self.plans.lock().unwrap().retain(|k, _| ok(k));
        self.out_peaks.lock().unwrap().retain(|k, _| ok(k));
        self.quick_hints.lock().unwrap().retain(|k, _| ok(k));
        self.clip_rails.lock().unwrap().retain(|k, _| ok(k));
    }

    /// Tests elsewhere in the player: cache an envelope and a plan for a track.
    #[cfg(test)]
    pub(crate) fn test_cache_track(&self, track_key: &str) {
        let env = Arc::new(Envelope { analysis: vec![0.0; 4], analysis_sr: 100.0 });
        let plan = Arc::new(Plan { boundaries: vec![], use_min_0: false });
        self.envs.lock().unwrap().insert(format!("{track_key}|full"), env);
        self.plans.lock().unwrap().insert(format!("{track_key}|full|352800"), plan);
    }

    /// Tests elsewhere in the player: `v`'s onset envelope as a file on
    /// disk, as an earlier session left it (hp_ready looks no further than
    /// its name). Its path, to remove.
    #[cfg(test)]
    pub(crate) fn test_envelope_on_disk(&self, v: &Variant) -> PathBuf {
        let path = envelope_sidecar(&self.cache_dir, &format!("{}|{}", v.source_id, v.key));
        std::fs::write(&path, b"").unwrap();
        path
    }

    /// Tests elsewhere in the player: the track keys that still hold an
    /// envelope or a plan, sorted.
    #[cfg(test)]
    pub(crate) fn test_cached_tracks(&self) -> Vec<String> {
        let mut t: Vec<String> = self.envs.lock().unwrap().keys()
            .chain(self.plans.lock().unwrap().keys())
            .map(|k| k.split('|').next().unwrap_or_default().to_string())
            .collect();
        t.sort();
        t.dedup();
        t
    }
}

/// Hybrid-Phase envelope files the player leaves in its cache directory: one
/// per track and source variant (`Resources::envelope`), never removed by the
/// session that wrote them.
const ENVELOPE_SUFFIX: &str = ".onset_envelope.json";

/// Trim the player's envelope files: those older than `max_age` go, then the
/// oldest of the rest until they add up to at most `max_bytes`. Only files
/// directly in `dir` whose names end in `.onset_envelope.json` are touched —
/// nothing else in that folder, and no subfolder. Returns the number of files
/// removed and the bytes freed. A file that cannot be read or removed is
/// skipped, never an error: this is housekeeping.
pub fn prune_envelope_cache(
    dir: &Path,
    max_age: std::time::Duration,
    max_bytes: u64,
    now: std::time::SystemTime,
) -> (usize, u64) {
    let Ok(rd) = std::fs::read_dir(dir) else { return (0, 0) };
    let mut files: Vec<(PathBuf, std::time::SystemTime, u64)> = rd
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().ends_with(ENVELOPE_SUFFIX))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            if !m.is_file() {
                return None;
            }
            Some((e.path(), m.modified().ok()?, m.len()))
        })
        .collect();
    let mut removed = 0usize;
    let mut freed = 0u64;
    let mut drop_file = |p: &Path, len: u64| {
        if std::fs::remove_file(p).is_ok() {
            removed += 1;
            freed += len;
            true
        } else {
            false
        }
    };
    // By age.
    files.retain(|(p, modified, len)| {
        let old = now.duration_since(*modified).map_or(false, |age| age > max_age);
        !(old && drop_file(p, *len))
    });
    // By size: oldest first.
    files.sort_by_key(|(_, modified, _)| *modified);
    let mut total: u64 = files.iter().map(|(_, _, len)| *len).sum();
    for (p, _, len) in &files {
        if total <= max_bytes {
            break;
        }
        if drop_file(p, *len) {
            total -= *len;
        }
    }
    (removed, freed)
}

fn fnv(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Returns true when the HP onset envelope for this track and variant is
/// available without blocking: already cached in memory, or written to disk
/// from a previous session. Does not load or compute anything.
pub fn hp_ready(res: &Resources, track_key: &str, v: &Variant) -> bool {
    let key = format!("{}|{}", track_key, v.key);
    if res.envs.lock().unwrap().contains_key(&key) {
        return true;
    }
    if v.source_id.is_empty() {
        return false;
    }
    let disk_key = format!("{}|{}", v.source_id, v.key);
    let stem = format!("{:016x}", fnv(&disk_key));
    res.cache_dir.join(format!("{}{}", stem, ENVELOPE_SUFFIX)).exists()
}

/// Information about an automatic tap-count downgrade that was applied when
/// building this chain.
#[derive(Clone, Debug)]
pub struct DowngradeInfo {
    /// Original taps label (e.g. "30M").
    pub from: String,
    /// Reduced taps label (e.g. "10M").
    pub to: String,
    /// "gpu-failed" when triggered by a mid-track GPU failure, "power" for
    /// a build-time RTF downgrade.
    pub reason: String,
    /// The size the rack asked for: `from` of the first step down, however
    /// many followed. A second step (K3 after the build's own) comes down
    /// from the size heard, and the taps chip took that for the rack's and
    /// said "switching" to the end of the track.
    pub asked: String,
}

impl DowngradeInfo {
    /// A step down from `from` to `to`, below the chain that plays now
    /// (`prev`: its own step down, if it was one to `from`).
    pub fn below(prev: Option<&DowngradeInfo>, from: String, to: String, reason: &str) -> DowngradeInfo {
        let asked = match prev {
            Some(p) if p.to == from => p.asked.clone(),
            _ => from.clone(),
        };
        DowngradeInfo { from, to, reason: reason.to_string(), asked }
    }
}

/// A chain ready to render, positioned at `start` (output index).
pub struct Chain {
    pub stage: Box<dyn Stage>,
    pub track_id: u64,
    pub out_rate: u32,
    pub l: usize,
    pub start: u64,
    pub tokens: Vec<String>,
    pub gain: f64,
    pub tp_pred_db: f64,
    pub direct: bool,
    /// True when this chain plays a pre-converted file from disk (source = "file").
    pub disk_src: bool,
    /// The file a disk chain plays (its full path), None otherwise.
    pub disk_file: Option<String>,
    pub variant_quick: bool,
    /// One line per source-stage outcome (what declip, ISP, AHR decided).
    pub notes: Vec<String>,
    /// The chain as the converter's row lists it: `(token, state, why)` for
    /// every stage that is on, in pipeline order. Empty for Direct and for a
    /// file played from disk (that file's own record has its chain).
    pub stages: Vec<(String, u8, String)>,
    /// True when any convolver stage in this chain ran on the GPU.
    pub gpu_on: bool,
    /// Set when the controller automatically reduced the tap count from the
    /// requested value (build-time or mid-track GPU failure).
    pub downgrade: Option<DowngradeInfo>,
    /// Value of `Shared.gpu_fallback_gen` at the time this chain was built.
    pub downgrade_gen: u32,
    /// Calibration key for the render thread live update (K2).
    /// `calibration::key`; empty for a tap count off the ladder.
    pub calib_key: String,
    /// True when this chain plays linear phase as a stand-in for HP/αHP
    /// while the onset envelope is computed in the background.
    pub hp_deferred: bool,
    /// The listener's rack change dips into this chain (a jump on the
    /// track on the air): the render holds it in silence until it is a
    /// cushion ahead and keeps up (`player::starve`).
    pub dip: bool,
    // analytics: effective settings this chain was built with (§2.4)
    pub settings: Arc<PlayerSettings>,
    /// The variant it plays: the analyzer reads the source of what is heard.
    pub variant: std::sync::Weak<Variant>,
    /// A slow gain's level now (f64 bits), where it plays one in place of
    /// the scalar `gain` (`slow_gain::SlowGainStage`).
    pub live_gain: Option<Arc<std::sync::atomic::AtomicU64>>,
    /// The radio session whose stream it plays: the analyzer reads the
    /// stream as it came (the shadow) and its songs there. None for a track.
    pub radio: std::sync::Weak<super::radio::RadioShared>,
    /// The short chain when this chain plays multistage (stage 0 at the
    /// source rate, then it); None for single stage.
    pub ms: Option<&'static [H1Stage]>,
    /// What the Hybrid-Phase blend plays on its minimum-phase branch, along
    /// the output (the rack's lamp); None without a blend.
    pub phase_meter: Option<Arc<PhaseMeter>>,
}

impl Chain {
    #[cfg(test)]
    pub fn describe(&self) -> String {
        self.tokens.join(" · ")
    }
}

/// Pass-through for Direct mode.
struct PassStage {
    src: Arc<SourceBuf>,
    pos: u64,
}

impl Stage for PassStage {
    fn read(&mut self, out_l: &mut [f64], out_r: &mut [f64]) -> usize {
        let n = out_l.len();
        let len = self.src.len() as u64;
        let mut inside = 0;
        for i in 0..n {
            let p = self.pos + i as u64;
            if p < len {
                out_l[i] = self.src.l[p as usize];
                out_r[i] = self.src.r[p as usize];
                inside += 1;
            } else {
                out_l[i] = 0.0;
                out_r[i] = 0.0;
            }
        }
        self.pos += n as u64;
        inside
    }
    fn position(&self) -> u64 {
        self.pos
    }
    fn total(&self) -> u64 {
        self.src.len() as u64
    }
}

/// A chain playing a DSD file as it is, as its PCM instead — for a device
/// that takes no DoP at its carrier — from the same place: its twin on the
/// PCM variant (`pcm_variant`), which the caller keeps (the chain holds it
/// weakly). None for any other chain, or once its variant is gone.
pub fn pcm_twin(c: &Chain) -> Option<(Chain, Arc<Variant>)> {
    if !c.stage.is_raw_dsd() {
        return None;
    }
    let v = c.variant.upgrade()?;
    let pv = Arc::new(pcm_variant(&v));
    let l = v.l.max(1) as u64;
    let (start, pos) = (c.start / l, c.stage.position() / l);
    let twin = Chain {
        stage: Box::new(PassStage { src: pv.src.clone(), pos }),
        track_id: c.track_id,
        out_rate: pv.out_rate,
        l: 1,
        start,
        tokens: c.tokens.clone(),
        gain: c.gain,
        tp_pred_db: c.tp_pred_db,
        direct: c.direct,
        disk_src: c.disk_src,
        disk_file: c.disk_file.clone(),
        variant_quick: c.variant_quick,
        notes: c.notes.clone(),
        stages: c.stages.clone(),
        gpu_on: c.gpu_on,
        downgrade: c.downgrade.clone(),
        downgrade_gen: c.downgrade_gen,
        calib_key: c.calib_key.clone(),
        hp_deferred: c.hp_deferred,
        dip: c.dip,
        settings: c.settings.clone(),
        variant: Arc::downgrade(&pv),
        live_gain: None,
        radio: std::sync::Weak::new(),
        // A pass of the file's PCM at its own rate: no upsampler.
        ms: None,
        phase_meter: None,
    };
    Some((twin, pv))
}

/// A PCM twin (`pcm_twin`) with its PCM: a twin of a chain that started
/// before the file's PCM was decoded takes it now (`DsdFile::pcm_now`:
/// decoded at once if the decode behind the music has not brought it yet),
/// then plays from where it stood. An error when the decode fails.
pub fn twin_with_pcm(mut twin: Chain, pv: Arc<Variant>) -> Result<(Chain, Arc<Variant>), String> {
    if !pcm_pending(&pv) {
        return Ok((twin, pv));
    }
    let f = pv.dsd.as_ref().expect("a pending variant's file");
    let src = f.pcm_now()?;
    let full = Arc::new(Variant { src: src.clone(), ..pcm_variant(&pv) });
    let pos = twin.stage.position();
    twin.stage = Box::new(PassStage { src, pos });
    twin.variant = Arc::downgrade(&full);
    Ok((twin, full))
}

/// A disk chain's stage: the converted file's samples as they are, as
/// `PassStage` passes a decoded track.
struct DiskStage {
    src: Arc<DiskSrc>,
    pos: u64,
}

impl Stage for DiskStage {
    fn read(&mut self, out_l: &mut [f64], out_r: &mut [f64]) -> usize {
        let n = out_l.len();
        let from = self.pos.min(self.src.len() as u64) as usize;
        let inside = self.src.planes.read(from, &mut out_l[..n], &mut out_r[..n]);
        out_l[inside..n].fill(0.0);
        out_r[inside..n].fill(0.0);
        self.pos += n as u64;
        inside
    }
    fn position(&self) -> u64 {
        self.pos
    }
    fn total(&self) -> u64 {
        self.src.len() as u64
    }
}

/// Try to build a single convolver stage on the GPU; fall back to CPU on
/// any failure.  Returns the stage and whether the GPU was used. A CPU
/// stream of a Hybrid-Phase pair shares its input spectra with the other
/// (`share`); a GPU stream keeps its own ring on the card.
fn make_conv_stage(
    bank:    Arc<Bank>,
    input:   Input,
    start:   u64,
    gpu_ctx: Option<Arc<GpuPolyCtx>>,
    share:   Option<Arc<SpectrumShare>>,
) -> (Box<dyn Stage>, bool) {
    if let Some(ctx) = gpu_ctx {
        if let Some(g) = GpuPolyStream::try_with_input(bank.clone(), input.clone(), start, ctx) {
            return (Box::new(g), true);
        }
    }
    (Box::new(PolyStream::with_input_shared(bank, input, start, share)), false)
}

/// The multistage upsampler for the filter at `path` on `v`, playing from
/// output `at`: stage 0 (branch 0 at the source rate; on the GPU when
/// `gpu_ctx` is given and it fits, else the CPU) from the frame the short
/// chain reads first, then the short chain to ×L on the CPU. Returns the
/// stage and whether stage 0 is on the GPU.
fn multistage_stage(
    res: &Resources,
    path: &str,
    align: Alignment,
    v: &Variant,
    at: u64,
    chain: &[H1Stage],
    gpu_ctx: Option<Arc<GpuPolyCtx>>,
) -> Result<(Box<dyn Stage>, bool), String> {
    let b = res.bank_stage0(path, v.l, align, v.out_rate, chain)?;
    multistage_from(b, input_of(v), v.l, at, None, gpu_ctx)
}

/// The multistage upsampler on the stage-0 bank `b`, playing `input` from
/// output `at`: stage 0 on the GPU when `gpu_ctx` is given and it fits, else
/// the CPU; the short chain on the CPU. Returns the stage and whether stage
/// 0 is on the GPU. A Hybrid-Phase pair's two stage 0s on the CPU share
/// their input spectra (`share`): both read the same source blocks at the
/// source rate; on the GPU each keeps its own ring.
fn multistage_from(
    b: Arc<Bank>,
    input: Input,
    l: usize,
    at: u64,
    share: Option<Arc<SpectrumShare>>,
    gpu_ctx: Option<Arc<GpuPolyCtx>>,
) -> Result<(Box<dyn Stage>, bool), String> {
    let plan = b.ms.clone().ok_or("not a stage-0 bank")?;
    let total = input.total(l);
    let (up, gpu) = make_conv_stage(b, input, InterpStage::stage0_start(&plan, at), gpu_ctx, share);
    Ok((Box::new(InterpStage::new(up, &plan, at, total)), gpu))
}

/// The length of the track `v` plays, source frames, for a rack on Auto (`filter::find_track_filter`); 0 where
/// there is none: a stream, a live input.
pub fn track_frames(v: &Variant) -> u64 {
    if v.stream.is_some() || v.src.rate == 0 {
        return 0;
    }
    // A CUE sheet's track: its own frames, not the margins it is decoded
    // with (`cuesheet::Window`).
    let own = v
        .source_id
        .split('|')
        .next()
        .filter(|p| !p.is_empty())
        .and_then(|p| crate::audio::cuesheet::window(Path::new(p)))
        .map_or(v.src.len() as u64, |(w, _)| w.len.min(v.src.len() as u64));
    // In frames of the rate the filter takes it up from (out_rate / l).
    let from = (v.out_rate / v.l.max(1) as u32) as u64;
    (own * from).div_ceil(v.src.rate as u64)
}

/// The short chain rack `s` plays multistage with at ×`l` from `src`, or
/// None = single stage: `ms_route` at the rack's taps — every phase, on the
/// CPU and the GPU route alike (`phase_stage`; stage 0 on the card, the
/// short chain on the CPU). The output-peak probe stays single-stage (an
/// estimate on its own short filters).
pub fn multistage_for(s: &PlayerSettings, src: u32, l: usize, probe: bool) -> Option<&'static [H1Stage]> {
    if probe {
        return None;
    }
    ms_route(s, s.taps, src, l)
}

/// The PFR row of a chain playing a `taps_label` filter at ×`l`: single
/// stage, or multistage through `ms`.
fn pfr_why(taps_label: &str, l: usize, ms: Option<&[H1Stage]>) -> String {
    match ms {
        Some(chain) => crate::audio::converter::dsp::ms_text::pfr_text(taps_label, l, chain),
        None => format!("{} taps ×{}: the FIR is the resampler — one convolution, no second stage", taps_label, l),
    }
}

/// A Hybrid-Phase pair whose envelope is not made yet is built at once, its
/// plan made as it plays (`blend::PlanFeed`): the sound waits for the pair,
/// whatever it takes to build. Linear phase no longer stands in for a cold
/// large pair — with Hybrid-Phase on, only Hybrid-Phase is heard (Anton
/// 1.11: the unit showed 64 % while the sound played). The old rule
/// (`PAIR_NOW_S`) stays for the tests of the stand-in's machinery.
#[cfg(test)]
const PAIR_NOW_S: f64 = 1.0;

#[cfg(test)]
thread_local! {
    static STAND_IN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Tests of the stand-in's machinery: on this thread a cold large pair
/// stands in linear again (`PAIR_NOW_S`), as it did before 1.9.5.
#[cfg(test)]
pub fn stand_in_on_this_thread(on: bool) {
    STAND_IN.with(|c| c.set(on));
}

/// A Hybrid-Phase pair for rack `s` on a `src_rate` source needs no
/// envelope to play from its first sound: always — nothing stands in.
pub fn pair_without_envelope(s: &PlayerSettings, src_rate: u32) -> bool {
    #[cfg(test)]
    if STAND_IN.with(|c| c.get()) {
        return super::arming::expected_build_s(s.taps, s.use_gpu, true, super::arming::bar_ms(s, src_rate)) <= PAIR_NOW_S;
    }
    let _ = (s, src_rate);
    true
}

/// Hybrid-Phase or alpha-HP on `v` plays its pair now: its envelope is
/// ready, or the pair can be built now with the plan made as it plays.
/// False for any other phase, and where linear phase stands in for the pair
/// until it comes (`hp_deferred`).
pub fn plays_pair(res: &Resources, track_key: &str, v: &Variant, s: &PlayerSettings) -> bool {
    if !matches!(s.phase, Phase::Hybrid | Phase::Alpha) {
        return false;
    }
    if hp_ready(res, track_key, v) || pair_without_envelope(s, v.out_rate / v.l.max(1) as u32) {
        return true;
    }
    let src = v.out_rate / v.l.max(1) as u32;
    let find = |phase: &str| crate::audio::converter::dsp::filter::find_track_filter(s.taps, s.auto_shift, track_frames(v), src, v.out_rate, phase);
    let peek = |path: &str, align: Alignment| match multistage_for(s, src, v.l, false) {
        Some(_) => res.peek_stage0(Path::new(path), v.l, align, v.out_rate).is_some(),
        None => res.peek_bank(Path::new(path), v.l, align, v.out_rate).is_some(),
    };
    let loaded = match (find("linear_phase"), find("minimum_phase")) {
        (Some(a), Some(b)) => peek(&a, Alignment::Linear) && peek(&b, Alignment::BandWeighted),
        _ => false,
    };
    loaded
}

/// The output ceiling a chain holds, dBTP.
fn ceiling_db(v: &Variant, s: &PlayerSettings) -> f64 {
    if s.headroom_db < 0.0 { v.tp_target_dbtp } else { -0.5 }
}

/// The same ceiling, linear.
pub fn ceiling_lin(v: &Variant, s: &PlayerSettings) -> f64 {
    10f64.powf(ceiling_db(v, s) / 20.0)
}

/// The scalar a chain plays at, by the converter's rule: nothing when the
/// peak is under the ceiling, nothing when the output limiter holds the
/// overs locally within its 6 dB, just the rest past them when it holds
/// them deeper (`isp::local_pre_gain`), otherwise the whole track down to
/// the ceiling.
fn level_gain(pred_lin: f64, local: bool, target_db: f64, use_lim: bool) -> f64 {
    let over_db = 20.0 * pred_lin.max(1e-12).log10() - target_db;
    if over_db <= 0.0 || (use_lim && local && over_db <= 6.0) {
        1.0
    } else if use_lim && local {
        crate::audio::converter::dsp::lab::isp::local_pre_gain(10f64.powf(target_db / 20.0) / pred_lin)
    } else {
        10f64.powf(target_db / 20.0) / pred_lin
    }
}

/// The short chain a rack's convolver at `taps` (the rack's or a ladder
/// rung's) plays through after stage 0 at the source rate `src` and ×`l`
/// (the multistage upsampler), or `None` = single stage. The one rule
/// `phase_stage` builds by and the calibration, policy and arming keys read
/// (`ms_l`). Every phase (a Hybrid-Phase or alpha-HP pair as two multistage
/// halves, its linear stand-in too), on the CPU and the GPU route alike:
/// stage 0 on the card when it takes it, the short chain on the CPU.
pub fn ms_route(s: &PlayerSettings, taps: usize, src: u32, l: usize) -> Option<&'static [H1Stage]> {
    multistage_chain(s.upsampler_mode(), taps, src, l)
}

/// ×L when the rack plays multistage at these rates (`ms_route`), the mode
/// part of its cost keys.
pub fn ms_l(s: &PlayerSettings, taps: usize, src: u32, l: usize) -> Option<usize> {
    ms_route(s, taps, src, l).map(|_| l)
}

/// The convolver stage(s) for the rack's phase at `v`'s rate, positioned at
/// `at`: the stage, whether any of it is on the GPU, and whether a
/// Hybrid-Phase rack stands in linear phase (its envelope is not ready, or
/// `hp_allowed` is false). `probe` takes the banks from the peak probe's own
/// cache, so its short filters never push a real bank out. A blend that
/// plays leaves its lamp's meter in `meter` (`phase_meter`).
#[allow(clippy::too_many_arguments)]
fn phase_stage(
    res: &Resources,
    probe: bool,
    track_key: &str,
    v: &Variant,
    s: &PlayerSettings,
    at: u64,
    gpu_ctx: Option<Arc<GpuPolyCtx>>,
    hp_allowed: bool,
    warm: &Warm,
    tokens: &mut Vec<String>,
    meter: &mut Option<Arc<PhaseMeter>>,
) -> Result<(Box<dyn Stage>, bool, bool), String> {
    let rate = v.out_rate;
    // The filter of this variant's factor: a hi-res source's own
    // (`filter::design_rate`).
    let src = rate / v.l.max(1) as u32;
    let cancel = AtomicBool::new(false);
    let find = |phase: &str| {
        crate::audio::converter::dsp::filter::find_track_filter(s.taps, s.auto_shift, track_frames(v), src, rate, phase)
            .ok_or_else(|| crate::audio::converter::dsp::filter::missing_filter_error(s.taps, src, rate, phase))
    };
    let bank = |path: &str, align: Alignment| res.bank_in(probe, path, v.l, align, rate);
    // Multistage by `ms_route` (`multistage_for`): every phase — Hybrid-Phase
    // and alpha-HP as two multistage halves blended at the output rate, their
    // linear stand-in too; stage 0 on the GPU route too. The output-peak
    // probe stays single-stage (an estimate on its own short filters).
    let ms = multistage_for(s, src, v.l, probe);
    let one = |path: &str, align: Alignment, gpu_ctx: Option<Arc<GpuPolyCtx>>| -> Result<(Box<dyn Stage>, bool), String> {
        match ms {
            Some(chain) => multistage_stage(res, path, align, v, at, chain, gpu_ctx),
            None => Ok(make_conv_stage(bank(path, align)?, input_of(v), at, gpu_ctx, None)),
        }
    };
    Ok(match s.phase {
        Phase::Linear => {
            let (st, g) = one(&find("linear_phase")?, Alignment::Linear, gpu_ctx)?;
            (st, g, false)
        }
        Phase::Minimum => {
            tokens.push("MIN".into());
            let (st, g) = one(&find("minimum_phase")?, Alignment::None, gpu_ctx)?;
            (st, g, false)
        }
        // TFS this machine cannot derive plays in linear phase, the chain
        // without its token, and its badge says why (`chain_stages`).
        Phase::Tfs if crate::audio::converter::dsp::lab::tfs::unavailable(s.taps, src, rate).is_some() => {
            let (st, g) = one(&find("linear_phase")?, Alignment::Linear, gpu_ctx)?;
            (st, g, false)
        }
        Phase::Tfs => {
            tokens.push("TFS".into());
            let p = crate::audio::converter::dsp::lab::tfs::resolve_or_derive(s.taps, src, rate, &cancel)?;
            let ahead = crate::audio::converter::dsp::lab::tfs::look_ahead(s.taps, rate);
            let (st, g) = one(&p.to_string_lossy(), Alignment::LookAhead(ahead), gpu_ctx)?;
            (st, g, false)
        }
        Phase::Hybrid | Phase::Alpha => {
            // The pair with its envelope's plan when that is ready; else with
            // the plan made as it plays (the probe's short pair always so);
            // else linear phase stands in, and the caller's background job
            // swaps the pair in when it is ready.
            let ready = hp_allowed && hp_ready(res, track_key, v);
            let live = hp_allowed && !ready && (probe || plays_pair(res, track_key, v, s));
            if !ready && !live {
                let (st, g) = one(&find("linear_phase")?, Alignment::Linear, gpu_ctx)?;
                (st, g, true)
            } else {
                let (lin_path, min_path) = (find("linear_phase")?, find("minimum_phase")?);
                // Built side by side (`Resources::pair_banks`, multistage
                // `pair_stage0`); the probe's short pair from its own cache.
                let (lin, min) = if probe {
                    (bank(&lin_path, Alignment::Linear)?, bank(&min_path, Alignment::BandWeighted)?)
                } else if let Some(chain) = ms {
                    res.pair_stage0(&lin_path, Alignment::Linear, &min_path, v.l, rate, chain)?
                } else {
                    res.pair_banks(&lin_path, Alignment::Linear, &min_path, v.l, rate)?
                };
                // The network's kicks reach the live plan only: with them on
                // the envelope kept on disk (the detector alone) is not used.
                let net_mode = crate::spatial::netkick::mode(s.hp_net);
                let kit = net_mode == crate::spatial::netkick::NetMode::Kit;
                let net = if net_mode != crate::spatial::netkick::NetMode::Off {
                    path_of_source_id(&v.source_id).and_then(crate::spatial::netkick::request)
                } else {
                    None
                };
                let env = if ready && net.is_none() { Some(res.envelope(track_key, v)?) } else { None };
                // F5: combined VRAM check for the full HP pair before constructing
                // either stream.  lin's try_new allocates ~1,219 MB; if min's
                // subsequent check then fails the chain is in an undefined half-GPU
                // state.  Gate both on the pair demand up front.
                // The banks' own size: two stage 0s (branch 0 at l = 1) in
                // multistage, the whole filter's L branches otherwise.
                let hp_gpu_ctx: Option<Arc<GpuPolyCtx>> = if let Some(ref ctx) = gpu_ctx {
                    let pair_demand = vram_demand_hp(lin.taps, lin.l);
                    let free = ctx.free_vram_bytes();
                    if (free as f64 * 0.75) >= pair_demand as f64 {
                        gpu_ctx.clone()
                    } else {
                        crate::aelog!(
                            "[PLAYER] VRAM: GPU refused (hp pair) need {} MB, free {} MB (x0.75 = {} MB)",
                            pair_demand >> 20, free >> 20, ((free as f64 * 0.75) as u64) >> 20
                        );
                        None
                    }
                } else {
                    None
                };
                let input = input_of(v);
                let share = Some(SpectrumShare::new());
                // One half from `start`: today's convolver on its bank, or the
                // multistage upsampler on its stage 0 (each half its own plan
                // and today's own trim, so both land on today's output frames).
                let half = |b: Arc<Bank>, start: u64, ctx: Option<Arc<GpuPolyCtx>>, share: Option<Arc<SpectrumShare>>| -> Result<(Box<dyn Stage>, bool), String> {
                    if b.ms.is_some() {
                        multistage_from(b, input.clone(), v.l, start, share, ctx)
                    } else {
                        Ok(make_conv_stage(b, input.clone(), start, ctx, share))
                    }
                };
                if s.phase == Phase::Hybrid {
                    tokens.push("HP".into());
                    let s0 = at.saturating_sub(blend::lead_in(rate as f64));
                    let (a, ga) = half(lin, s0, hp_gpu_ctx.clone(), share.clone())?;
                    let (b, gb) = half(min, s0, hp_gpu_ctx, share)?;
                    // Halves on the CPU are read side by side during the pre-roll.
                    let cpu = if ga || gb { Warm::off() } else { warm.clone() };
                    let m = PhaseMeter::new(BlendKind::Hybrid, rate as f64);
                    m.set_sens(s.hp_sens);
                    if let Some(env) = &env { m.set_envelope(env.clone()); }
                    let st: Box<dyn Stage> = match &env {
                        Some(env) => Box::new(HybridStage::new(a, b, &res.plan(track_key, v, env, s.hp_sens), rate as f64, at).side_by_side(cpu.clone()).metered(m.writer())),
                        None => {
                            let feed = PlanFeed::new(input, v.src.rate, rate as f64, s0 as usize).sens(s.hp_sens).net_kicks(net.clone(), kit).metered(&m);
                            Box::new(HybridStage::live(a, b, feed, rate as f64, at).side_by_side(cpu).metered(m.writer()))
                        }
                    };
                    *meter = Some(m);
                    (st, ga || gb, false)
                } else {
                    tokens.push("aHP".into());
                    // The low-pass of the blend reads a little before `at`.
                    let a0 = at.saturating_sub(super::blend::alpha_lead_in(rate as f64));
                    let (a, ga) = half(lin, a0, hp_gpu_ctx.clone(), share.clone())?;
                    let (b, gb) = half(min, a0, hp_gpu_ctx, share)?;
                    let cpu = if ga || gb { Warm::off() } else { warm.clone() };
                    let m = PhaseMeter::new(BlendKind::Alpha, rate as f64);
                    m.set_sens(s.hp_sens);
                    if let Some(env) = &env { m.set_envelope(env.clone()); }
                    let st: Box<dyn Stage> = match &env {
                        Some(env) => Box::new(AlphaStage::new(a, b, env, rate as f64).sens(s.hp_sens).starting_at(at).side_by_side(cpu.clone()).metered(m.writer())),
                        None => Box::new(AlphaStage::live(a, b, PlanFeed::new(input, v.src.rate, rate as f64, at as usize).sens(s.hp_sens).net_kicks(net.clone(), kit).metered(&m)).starting_at(at).side_by_side(cpu).metered(m.writer())),
                    };
                    *meter = Some(m);
                    (st, ga || gb, false)
                }
            }
        }
    })
}

/// What the converter's output stage will find on the finished render: its
/// true peak (linear, before any gain) and whether the output limiter may
/// hold its overs locally (`isp::limit_output`'s own rule).
#[derive(Clone, Copy, Debug)]
pub struct OutPeak {
    pub tp_lin: f64,
    pub local: bool,
}

/// The probe's filter: the same phase, 5k taps.
const PROBE_TAPS: usize = 5_000;

/// `OutPeak` for a chain before it plays, from a short render of the same
/// chain: the rack's phase (the Hybrid-Phase blend when `hp_on`) with a 5k
/// filter, XTC, at FS×2 (FS×4 for ×16), no gain, limiter or guard.
/// Its 4× view lands on the rack's output grid, where the converter looks for
/// overs. The source's own 4× peaks — the estimate before this — miss what a
/// phase or XTC adds: one track with TFS and XTC measured +1.17 dBTP on the
/// source and +1.80 on the render, and played live 0.64 dB louder than its
/// converted file; the probe finds +1.79. Cached per track, variant, phase,
/// XTC and ceiling (and the file itself: its path, size and time). None for
/// a quick or direct variant, or when the probe
/// cannot be built (a filter missing).
pub fn output_peak(
    res: &Resources,
    track_key: &str,
    v: &Variant,
    s: &PlayerSettings,
    hp_on: bool,
    target_lin: f64,
) -> Option<OutPeak> {
    use crate::audio::converter::dsp::{lab::isp, true_peak};
    if v.quick || v.direct || v.src.len() == 0 {
        return None;
    }
    let hp = hp_on && matches!(s.phase, Phase::Hybrid | Phase::Alpha);
    let key = output_peak_key(track_key, v, s, hp, target_lin);
    if let Some(p) = res.out_peaks.lock().unwrap().get(&key) {
        return Some(*p);
    }
    let t0 = std::time::Instant::now();
    let l = v.l.max(1);
    // FS×2 for a rack at ×2, ×4 and ×8, ×4 for ×16: the scan then looks at
    // every 4× point (×8, ×16), every other (×4) or the samples (×2).
    let pl = if l <= 2 { l } else { (l / 4).max(2) };
    let k = l / pl;
    let rate = v.src.rate * pl as u32;
    // A full variant still to be (Instant start off: `prepare_full_variant`)
    // is probed on its stream as it grows.
    let pv = Variant {
        stream: v.stream.clone(),
        key: v.key.clone(),
        src: v.src.clone(),
        out_rate: rate,
        l: pl,
        tp_target_dbtp: v.tp_target_dbtp,
        tp_pred_lin: v.tp_pred_lin,
        lim_local: v.lim_local,
        tokens: vec![],
        notes: vec![],
        stages: vec![],
        quick: false,
        direct: false,
        source_id: v.source_id.clone(),
        dsd: None,
    };
    let ps = PlayerSettings { taps: PROBE_TAPS, ..s.clone() };
    let xtc = if s.xtc_active() { Some(res.xtc_pair(&ps, rate).ok()?) } else { None };
    let n = pv.src.len() * pl;
    // Pieces of two million frames (64 MB in flight each), taken in turn by
    // all the cores but two (left to the playback), sixteen at most, below
    // normal priority. Each renders a few samples past its ends, so the 4×
    // view inside it has its neighbours, and scans only its own part; the
    // parts join in order, so the count of workers never moves a result.
    const PIECE: usize = 1 << 21;
    const MARGIN: usize = 8;
    let pieces = n.div_ceil(PIECE);
    // Probed behind the music (the caller's mark), it gives the cores to a
    // start or a seek between reads; on a chain's own way to the sound it
    // never waits. Beside the track's own chain (a rack change) it keeps to
    // a few cores.
    let way = super::foreground::GiveWay::current();
    let cores = std::thread::available_parallelism().map_or(4, |x| x.get());
    let workers = if way.as_ref().is_some_and(|w| w.lean()) {
        super::foreground::lean_threads(cores)
    } else {
        probe_workers(cores)
    }
    .min(pieces);
    let scan_rate = rate * k as u32;
    let next = std::sync::atomic::AtomicUsize::new(0);
    static NEVER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let piece = |c: usize| -> Option<(f64, Vec<(usize, usize, f64)>)> {
        let a = c * PIECE;
        let b = ((c + 1) * PIECE).min(n);
        let from = a.saturating_sub(MARGIN);
        let to = (b + MARGIN).min(n);
        let at = match &xtc {
            Some(p) => from as u64 - XtcStage::history(p.0.len(), from as u64),
            None => from as u64,
        };
        let mut tokens = Vec::new();
        let (mut st, _, _) = phase_stage(res, true, track_key, &pv, &ps, at, None, hp, &Warm::off(), &mut tokens, &mut None).ok()?;
        if let Some(p) = &xtc {
            st = Box::new(XtcStage::new(st, &p.0, &p.1, from as u64));
        }
        skip_to(st.as_mut(), from as u64);
        let m = to - from;
        let mut bl = vec![0.0f64; m];
        let mut br = vec![0.0f64; m];
        let mut done = 0;
        while done < m {
            if let Some(w) = &way {
                w.pause(&NEVER);
            }
            let e = (done + (1 << 16)).min(m);
            st.read(&mut bl[done..e], &mut br[done..e]);
            done = e;
        }
        // The piece's own samples, in 4× points and on the scan grid.
        let (lo4, hi4) = ((a - from) * 4, (b - from) * 4);
        let mut tp = 0.0f64;
        let mut scan = isp::OverScan::new(target_lin, scan_rate);
        let mut idx = 0usize;
        true_peak::for_each_4x_block(&bl, &br, 1 << 16, |x, y| {
            let (j0, j1) = (idx, idx + x.len());
            let s0 = j0.max(lo4).min(j1);
            let s1 = j1.min(hi4).max(s0);
            for i in s0..s1 {
                tp = tp.max(x[i - j0].abs().max(y[i - j0].abs()));
            }
            if k == 4 && s1 > s0 {
                scan.push(&x[s0 - j0..s1 - j0], &y[s0 - j0..s1 - j0]);
            } else if k == 2 && s1 > s0 {
                // The 2× grid: the even 4× points (the piece starts on a
                // sample, so its parity is the track's).
                let (mut a2, mut b2) = (Vec::with_capacity((s1 - s0) / 2 + 1), Vec::with_capacity((s1 - s0) / 2 + 1));
                for i in (s0 + (s0 & 1)..s1).step_by(2) {
                    a2.push(x[i - j0]);
                    b2.push(y[i - j0]);
                }
                scan.push(&a2, &b2);
            }
            idx = j1;
        });
        if k == 1 {
            scan.push(&bl[a - from..b - from], &br[a - from..b - from]);
        }
        let (clusters, _) = scan.finish();
        let off = a * k;
        Some((tp, clusters.into_iter().map(|(s0, s1, p)| (s0 + off, s1 + off, p)).collect()))
    };
    let mut parts: Vec<(usize, Option<(f64, Vec<(usize, usize, f64)>)>)> = std::thread::scope(|sc| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                sc.spawn(|| {
                    super::source_stages::set_thread_priority(-1);
                    // the probe waits for the lists in parts, it is not on the air
                    super::foreground::behind_music(true);
                    let mut got = Vec::new();
                    loop {
                        let c = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if c >= pieces {
                            break got;
                        }
                        got.push((c, piece(c)));
                    }
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    if parts.len() != pieces {
        return None;
    }
    parts.sort_by_key(|p| p.0);
    let mut tp = 0.0f64;
    let mut all = Vec::with_capacity(pieces);
    for (_, p) in parts {
        let (t, c) = p?;
        tp = tp.max(t);
        all.push(c);
    }
    let clusters = isp::join_cluster_runs(all, scan_rate);
    let (local, pre_db) = isp::plan_output_limit(clusters, n * k, target_lin, scan_rate)
        .map_or((true, 0.0), |p| (p.report.fell_back.is_none(), p.report.pre_gain_db));
    let out = OutPeak { tp_lin: tp, local };
    super::arming::learned_probe(v.src.rate, v.src.len(), t0.elapsed().as_secs_f64());
    crate::aelog!(
        "[PLAYER] output peak {:+.2} dBTP (source {:+.2}), overs {} — 5k probe ×{} in {:.2} s",
        20.0 * tp.max(1e-12).log10(),
        20.0 * v.tp_pred_lin.max(1e-12).log10(),
        if !local {
            "take the whole track down".to_string()
        } else if pre_db < 0.0 {
            format!("held locally by 6 dB, the whole track {:+.2} dB", pre_db)
        } else {
            "held locally".to_string()
        },
        pl,
        t0.elapsed().as_secs_f64()
    );
    res.out_peaks.lock().unwrap().insert(key, out);
    Some(out)
}

/// The output-peak probe a chain of `v` takes for its level: without the
/// Hybrid-Phase blend (the level of HP off; the limiter holds the blend's
/// overs), at the rack's ceiling. A preparation probes this one ahead, so
/// that the chain finds it cached.
pub fn chain_probe(res: &Resources, track_key: &str, v: &Variant, s: &PlayerSettings) -> Option<OutPeak> {
    output_peak(res, track_key, v, s, false, ceiling_lin(v, s))
}

/// The output-peak probe's workers on a machine of `cores` threads: all but
/// two, sixteen at most, one at least (eight at most, half the cores, before:
/// 0.7–1.0 s for a 4-minute track at ×16 on 32 threads).
fn probe_workers(cores: usize) -> usize {
    cores.saturating_sub(2).clamp(1, 16)
}

/// `output_peak`'s cache key: the track, the file, the variant, the phase,
/// whether HP is in the probe, XTC, the ceiling and (off step 0, with HP)
/// the Hybrid-Phase sensitivity.
fn output_peak_key(track_key: &str, v: &Variant, s: &PlayerSettings, hp: bool, target_lin: f64) -> String {
    let xtc_key = if s.xtc_active() { format!("{:?}", s.xtc_geometry) } else { "-".into() };
    format!(
        "{}|{}|{}|{:?}|{}|{}|{:.6}{}",
        track_key, v.source_id, v.key, s.phase, hp, xtc_key, target_lin, sens_key(if hp { s.hp_sens } else { 0 })
    )
}

/// The quick-hint key: the track, the file, the full rack's source key, its
/// phase and XTC — what the full chain's peak depends on, less the
/// Hybrid-Phase envelope's readiness and the ceiling.
fn quick_hint_key(track_key: &str, v: &Variant, s: &PlayerSettings) -> String {
    let xtc_key = if s.xtc_active() { format!("{:?}", s.xtc_geometry) } else { "-".into() };
    let hp = matches!(s.phase, Phase::Hybrid | Phase::Alpha);
    format!(
        "{}|{}|{}|{:?}|{}{}",
        track_key, v.source_id, s.source_key(), s.phase, xtc_key, sens_key(if hp { s.hp_sens } else { 0 })
    )
}

/// The Hybrid-Phase sensitivity's part of a plan or peak key: nothing at
/// step 0, so the keys stay as they were before the setting, else `|s+2`.
pub(crate) fn sens_key(step: i8) -> String {
    if step == 0 {
        String::new()
    } else {
        format!("|s{:+}", step)
    }
}

/// Declip's repair lifts a clipped master's peaks far over its rail: the
/// restored arcs land around 2.3× (`declip::CEILING_OVER_RAIL`'s note; Rich
/// Girl, 1.2 % clipped at 0 dBFS, measured +7.05 dBTP after the source stages).
const QUICK_DECLIP_OVER_RAIL: f64 = 2.3;
/// The other source stages the quick variant skips (ISP, SUB, AA) lift the
/// peaks a little too: Mal Bicho +1.35 → +2.58 dBTP.
const QUICK_STAGES_DB: f64 = 1.0;
/// XTC's cancellation filters add to the peaks (+3.6 dB on a measured track).
const QUICK_XTC_DB: f64 = 3.5;
/// A phase other than linear moves the peaks too (+0.6 dB measured with TFS).
const QUICK_PHASE_DB: f64 = 0.7;

/// The quick variant's output peak, which its own audio does not tell: it
/// has no declip, and no probe runs for it. The full chain's probe of the
/// same track and rack when one has run (a replay, a seek, a rack switched
/// back); else a guess on the high side — the declip rail, XTC and the
/// phase allowed for, and no local hold for the limiter — so that the
/// quick variant plays at or under the full one's level, never over it:
/// the full one then comes in with a glide up (`build_chain_glide`), not a
/// step down. Anton 26.09: the first seconds were louder, by up to 8 dB on a
/// clipped master with DC on.
fn quick_peak(res: &Resources, track_key: &str, v: &Variant, s: &PlayerSettings) -> OutPeak {
    if let Some(p) = res.quick_hints.lock().unwrap().get(&quick_hint_key(track_key, v, s)) {
        return *p;
    }
    let mut tp = v.tp_pred_lin;
    if s.isp || s.subsonic_hz != 0 || s.adaptive_apodizer {
        tp *= 10f64.powf(QUICK_STAGES_DB / 20.0);
    }
    if s.declip {
        let key = format!("{}|{}", track_key, v.source_id);
        let cached = res.clip_rails.lock().unwrap().get(&key).copied();
        let rail = match cached {
            Some(r) => r,
            None => {
                // A lossy source gets no declip (its peaks are the codec's):
                // no repaired rail to allow for. The codec from the file's
                // header, by the path its source id starts with.
                let path = path_of_source_id(&v.source_id);
                let lossy = path.and_then(|p| crate::audio::converter::decode::probe_lossy_codec(Path::new(p)));
                // A stream's source is its head's result: the track's analysis
                // record keeps the rail found on it.
                let analysis = v.stream.as_ref().and_then(|ss| ss.analysis.as_deref());
                let r = match lossy {
                    Some(_) => None,
                    None => super::analysis_cache::rail(analysis, || {
                        let src = source_of(v).unwrap_or_else(|| v.src.clone());
                        crate::audio::converter::dsp::lab::declip::plateau_rail(&src.l, &src.r)
                    }),
                };
                res.clip_rails.lock().unwrap().insert(key, r);
                r
            }
        };
        if let Some(rail) = rail {
            tp = tp.max(rail * QUICK_DECLIP_OVER_RAIL);
        }
    }
    if s.xtc_active() {
        tp *= 10f64.powf(QUICK_XTC_DB / 20.0);
    }
    if !matches!(s.phase, Phase::Linear) {
        tp *= 10f64.powf(QUICK_PHASE_DB / 20.0);
    }
    OutPeak { tp_lin: tp, local: false }
}

/// A quick chain's level hands over in this long a glide (seconds).
pub const QUICK_GLIDE_S: f64 = 1.5;

/// How much of a new chain's output is rendered on more cores (`Warm`): a
/// start's pre-roll (0.3 s) or a seek's with its crossfade, and a little more.
const WARM_S: f64 = 0.5;

pub fn build_chain(
    res:          &Resources,
    track_id:     u64,
    track_key:    &str,
    v:            &Arc<Variant>,
    s:            &PlayerSettings,
    start:        u64,
    gpu_ctx:      Option<Arc<GpuPolyCtx>>,
    downgrade:    Option<DowngradeInfo>,
    downgrade_gen: u32,
) -> Result<Chain, String> {
    build_chain_glide(res, track_id, track_key, v, s, start, gpu_ctx, downgrade, downgrade_gen, None)
}

/// `build_chain`, its level gliding in from `glide_from` (the gain of the
/// quick chain it replaces) over `QUICK_GLIDE_S` — ahead of the output
/// limiter, which holds the peaks at the ceiling all the way.
#[allow(clippy::too_many_arguments)]
pub fn build_chain_glide(
    res:          &Resources,
    track_id:     u64,
    track_key:    &str,
    v:            &Arc<Variant>,
    s:            &PlayerSettings,
    start:        u64,
    gpu_ctx:      Option<Arc<GpuPolyCtx>>,
    downgrade:    Option<DowngradeInfo>,
    downgrade_gen: u32,
    glide_from:   Option<f64>,
) -> Result<Chain, String> {
    // A CUE sheet's track is decoded with its side's music around it: its
    // chain runs over all of it, from the track's own place on, and plays
    // the track alone (`TrackWindow`).
    let win = match track_key.split_once(':') {
        Some((_, path)) if !v.direct || v.dsd.is_none() => {
            crate::audio::cuesheet::window(Path::new(path)).filter(|(_, rate)| *rate == v.src.rate || v.src.rate == 0)
        }
        _ => None,
    };
    let Some((w, _)) = win else {
        return build_chain_inner(res, track_id, track_key, v, s, start, gpu_ctx, downgrade, downgrade_gen, glide_from);
    };
    let l = v.l.max(1) as u64;
    let (off, len) = (w.lead * l, w.len * l);
    let start = start.min(len);
    let mut chain = build_chain_inner(res, track_id, track_key, v, s, start + off, gpu_ctx, downgrade, downgrade_gen, glide_from)?;
    let inner = std::mem::replace(&mut chain.stage, Box::new(PassStage { src: Arc::new(SourceBuf { l: vec![], r: vec![], rate: 0 }), pos: 0 }));
    chain.stage = Box::new(TrackWindow { inner, off, len });
    chain.start = start;
    Ok(chain)
}

/// A CUE sheet's track out of a chain over its decode with margins
/// (`cuesheet::Window`, in output frames): positions from the track's start,
/// silence from its end on.
struct TrackWindow {
    inner: Box<dyn Stage>,
    off: u64,
    len: u64,
}

impl Stage for TrackWindow {
    fn read(&mut self, out_l: &mut [f64], out_r: &mut [f64]) -> usize {
        let left = self.len.saturating_sub(self.position()) as usize;
        let n = out_l.len().min(out_r.len());
        if left == 0 {
            out_l.fill(0.0);
            out_r.fill(0.0);
            // The inner stage goes on, so the position runs on as a track's
            // past its end does.
            let mut bl = vec![0.0; n];
            let mut br = vec![0.0; n];
            self.inner.read(&mut bl, &mut br);
            return 0;
        }
        let inside = self.inner.read(out_l, out_r).min(left);
        if left < n {
            out_l[left..].fill(0.0);
            out_r[left..].fill(0.0);
        }
        inside
    }
    fn position(&self) -> u64 {
        self.inner.position().saturating_sub(self.off)
    }
    fn total(&self) -> u64 {
        self.len
    }
    fn is_gpu_failed(&self) -> bool {
        self.inner.is_gpu_failed()
    }
    fn is_raw_dsd(&self) -> bool {
        self.inner.is_raw_dsd()
    }
    fn ready(&self) -> usize {
        self.inner.ready().min(self.len.saturating_sub(self.position()) as usize)
    }
}

#[cfg(test)]
mod cuesheet_window_tests {
    use super::*;

    #[test]
    fn a_window_plays_its_track_alone_from_its_own_start() {
        let src = Arc::new(SourceBuf { l: (0..100).map(|i| i as f64).collect(), r: vec![0.0; 100], rate: 1 });
        // Margins of 10 before and 20 after: the track is 70 frames, from frame 10.
        let mut w = TrackWindow { inner: Box::new(PassStage { src, pos: 10 + 5 }), off: 10, len: 70 };
        assert_eq!((w.position(), w.total()), (5, 70));
        let (mut l, mut r) = (vec![0.0; 60], vec![0.0; 60]);
        assert_eq!(w.read(&mut l, &mut r), 60);
        assert_eq!((l[0], l[59]), (15.0, 74.0), "the file's own samples, from the track's place");
        assert_eq!(w.read(&mut l, &mut r), 5);
        assert_eq!((l[4], l[5]), (79.0, 0.0), "silence from the track's end on, not its margin");
        assert_eq!(w.read(&mut l, &mut r), 0);
    }
}

#[allow(clippy::too_many_arguments)]
fn build_chain_inner(
    res:          &Resources,
    track_id:     u64,
    track_key:    &str,
    v:            &Arc<Variant>,
    s:            &PlayerSettings,
    start:        u64,
    gpu_ctx:      Option<Arc<GpuPolyCtx>>,
    downgrade:    Option<DowngradeInfo>,
    downgrade_gen: u32,
    glide_from:   Option<f64>,
) -> Result<Chain, String> {
    // A track's chain carries its Soundstage scene after the rack's filter
    // (`SceneStage`, Anton 4.12): on, off and every move are heard after the
    // render's look-ahead, nothing rebuilt. `track_key` is "t<id>:<path>".
    let scene_path = match track_key.split_once(':') {
        Some((_, path)) if track_id != 0 && !v.direct && v.dsd.is_none() => Some(path.to_string()),
        _ => None,
    };
    // A track's chain (not a test's or a probe's): its file streams take
    // stage 0 computed ahead (`stage0_ahead`).
    let _ahead = super::stage0_ahead::scope(track_id != 0);
    // A DSD file as it is: its frames, its PCM perhaps not there yet.
    let total = match &v.dsd {
        Some(f) if plays_raw(v) => f.frames(),
        _ => (frames(v) * v.l) as u64,
    };
    let start = start.min(total);
    if v.direct {
        // A DSD file as it is streams its bytes from the file; any other
        // passes its decoded samples.
        let stage: Box<dyn Stage> = match &v.dsd {
            Some(f) if plays_raw(v) => Box::new(super::dsd_direct::DsdStage::new(f, start)?),
            _ => Box::new(PassStage { src: v.src.clone(), pos: start }),
        };
        return Ok(Chain {
            phase_meter: None,
            live_gain: None,
            stage,
            track_id,
            out_rate: v.out_rate,
            l: v.l,
            start,
            tokens: v.tokens.clone(),
            gain: 1.0,
            tp_pred_db: 0.0,
            direct: true,
            disk_src: false,
            disk_file: None,
            variant_quick: false,
            notes: vec![],
            stages: vec![],
            gpu_on: false,
            downgrade,
            downgrade_gen,
            calib_key: String::new(),
            hp_deferred: false,
            dip: false,
            // analytics: §2.4
            settings: Arc::new(s.clone()),
            variant: Arc::downgrade(v),
            radio: std::sync::Weak::new(),
            ms: None,
        });
    }

    // What the build takes, less a probe it runs on the way (arming.rs).
    let t_build = std::time::Instant::now();
    let probes_before = super::arming::probe_secs_here();
    let rate = v.out_rate;
    let use_guard = s.subsonic_hz != 0;
    let use_lim = s.isp;
    // Hybrid-Phase plays at the level HP off takes (the probe below runs
    // the chain without it), and the limiter holds the overs its
    // minimum-phase transients add at the ceiling, as the converter does
    // (`segmented::hp_off_level`). With ISP on it is the same limiter.
    let hold_hp = !use_lim && matches!(s.phase, Phase::Hybrid | Phase::Alpha);
    let use_xtc = s.xtc_active();
    // The same limiter holds what Cue Consistency's turned phases add, and
    // Original Ambience's louder tails.
    let hold_cue = !use_lim && !hold_hp && (s.cue || s.ambience.is_some());

    // Positions from the output back to the convolver.
    let guard = if use_guard { Some(res.guard(rate, s.subsonic_hz)) } else { None };
    let s_guard_in = match &guard {
        Some(g) => start.saturating_sub(FirStage::history(g.len())),
        None => start,
    };
    let s_lim_in = if use_lim || hold_hp || hold_cue { s_guard_in.saturating_sub(LimiterStage::history(rate)) } else { s_guard_in };
    let xtc = if use_xtc { Some(res.xtc_pair(s, rate)?) } else { None };
    let s_xtc_in = match &xtc {
        Some(p) => s_lim_in - XtcStage::history(p.0.len(), s_lim_in),
        None => s_lim_in,
    };
    let s_cue_in = if s.cue { s_xtc_in - CueStage::history(rate, s_xtc_in) } else { s_xtc_in };
    let s_amb_in = if s.ambience.is_some() { s_cue_in - AmbienceStage::history(rate, s_cue_in) } else { s_cue_in };

    // The filter(s).
    // On Auto: the track's own tap count.
    let taps_label = crate::audio::converter::dsp::filter::track_taps_text(s.taps, s.auto_shift, track_frames(v), rate / v.l.max(1) as u32, rate);
    let taps_label = taps_label.as_str();
    let mut tokens = v.tokens.clone();
    tokens.push(taps_label.to_string());
    // The player always renders the polyphase path (PFR = Polyphase FIR ran).
    // This makes the PFR badge always fire in the player strip, matching the
    // spec note that "the player always renders the polyphase path".
    tokens.push("PFR".into());
    // The same rule `phase_stage` plays by: the chain names what it plays
    // and is keyed by it.
    let ms = multistage_for(s, rate / v.l.max(1) as u32, v.l, false);
    let warm = Warm::new();
    let mut phase_meter = None;
    let (phase_stage, any_gpu, hp_deferred) =
        phase_stage(res, false, track_key, v, s, s_amb_in, gpu_ctx, true, &warm, &mut tokens, &mut phase_meter)?;

    let mut stage = phase_stage;
    if let Some(path) = scene_path {
        stage = Box::new(SceneStage::new(stage, rate, crate::spatial::soundstage::feed(path)));
    }
    if let Some(strength) = s.ambience {
        tokens.push("AMB".into());
        stage = Box::new(AmbienceStage::new(stage, rate, s_cue_in, strength));
    }
    if s.cue {
        tokens.push("CUE".into());
        stage = Box::new(CueStage::new(stage, rate, s_xtc_in, use_xtc));
    }
    if let Some(p) = &xtc {
        tokens.push("XTC".into());
        stage = Box::new(XtcStage::new(stage, &p.0, &p.1, s_lim_in).warm(warm.clone()));
    }
    let target_db = ceiling_db(v, s);
    let target_lin = 10f64.powf(target_db / 20.0);

    // True-peak gain, the converter's behaviour before the render exists.
    // The converter measures its finished render; the player measures a
    // short render of the same chain (`output_peak`), and only a quick
    // variant, or a probe that could not run, falls back to the source's own
    // 4× peaks — which miss what a phase or XTC adds to the output's. With
    // the output limiter on and the overs sparse and within its 6 dB reach,
    // they are held locally and the level stays; otherwise the whole track
    // comes down to the ceiling. The gain goes in front of the limiter,
    // which then holds what the estimate missed.
    let probe = if v.stream.is_some() {
        None
    } else if v.quick {
        Some(quick_peak(res, track_key, v, s))
    } else {
        let p = chain_probe(res, track_key, v, s);
        if let Some(p) = p {
            res.quick_hints.lock().unwrap().insert(quick_hint_key(track_key, v, s), p);
        }
        p
    };
    let (pred_lin, local) = probe.map_or((v.tp_pred_lin, v.lim_local), |p| (p.tp_lin, p.local));
    let tp_db = 20.0 * pred_lin.max(1e-12).log10();
    // Instant start's first variant of a file plays at the level the same
    // rule gives the whole decoded track (`prepare_stream_variant`): no
    // render to measure yet, but the track is in hand before the first sound.
    let gain = level_gain(pred_lin, local, target_db, use_lim);
    stage = match glide_from {
        Some(g0) if !v.quick && (20.0 * (g0.max(1e-9) / gain).log10()).abs() > 0.3 => {
            crate::aelog!(
                "[PLAYER] quick → full: the level glides {:+.2} → {:+.2} dB over {:.1} s",
                20.0 * g0.max(1e-9).log10(),
                20.0 * gain.log10(),
                QUICK_GLIDE_S
            );
            Box::new(GainStage::gliding(stage, gain, g0, (QUICK_GLIDE_S * rate as f64) as u64))
        }
        _ => Box::new(GainStage::new(stage, gain)),
    };
    if use_lim || hold_hp || hold_cue {
        tokens.push(if use_lim { "ISP-L" } else if hold_hp { "HP-L" } else if s.cue { "CUE-L" } else { "AMB-L" }.into());
        stage = Box::new(LimiterStage::new(stage, target_lin, rate, s_guard_in));
    }
    if let Some(g) = &guard {
        tokens.push(format!("SUB{}-G", s.subsonic_hz));
        stage = Box::new(FirStage::new(stage, g, rate, start).warm(warm.clone()));
    }
    // Stages that start a little early leave their position behind `start`.
    skip_to(stage.as_mut(), start);
    // What is heard first is rendered on more cores, then the chain runs as
    // in steady playback (`Warm`).
    let stage: Box<dyn Stage> = Box::new(WarmStage::new(stage, warm, (WARM_S * rate as f64) as usize));


    // The whole chain as a converted row would list it: the source stages the
    // variant reports, then the conversion side. The output limiter and the
    // subsonic guard are not stages of their own there — the ISP and SUB
    // toggles switch them — so they are told inside those two.
    use crate::audio::converter::dsp::lab::{CHAIN_DECLINED, CHAIN_RAN};
    let mut stages = v.stages.clone();
    for st in stages.iter_mut() {
        if st.0 == "ISP" && use_lim {
            let more = if v.stream.is_some() {
                "the level follows the loudest moments ahead until the whole track is measured".to_string()
            } else if gain < 1.0 && local {
                format!(
                    "output peaks {:+.2} dBTP, sparse but deeper than the 6 dB it holds: the limiter holds 6 dB locally and the whole track takes {:+.2} dB, at the {:.1} dBTP ceiling, as the converter does",
                    tp_db, 20.0 * gain.log10(), target_db
                )
            } else if gain < 1.0 {
                format!(
                    "output peaks {:+.2} dBTP, too many or too deep to hold locally: the whole track {:+.2} dB to the {:.1} dBTP ceiling, as the converter does",
                    tp_db, 20.0 * gain.log10(), target_db
                )
            } else {
                format!("output limiter holds overs up to 6 dB at the {:.1} dBTP ceiling", target_db)
            };
            st.2 = join_why(&st.2, &more);
        }
        if st.0 == "SUB" && use_guard {
            st.2 = join_why(&st.2, if use_lim {
                "runs again on the finished render, after the output limiter"
            } else {
                "runs again on the finished render"
            });
        }
    }
    stages.push((
        "PFR".into(),
        CHAIN_RAN,
        pfr_why(taps_label, v.l, ms),
    ));
    match s.phase {
        Phase::Hybrid if !hp_deferred => stages.push(("HP".into(), CHAIN_RAN,
            "linear phase through sustained passages, minimum phase across attacks, switched at a zero crossing".into())),
        Phase::Alpha if !hp_deferred => {
            stages.push(("HP".into(), CHAIN_RAN, "linear and minimum phase, blended by the attack envelope".into()));
            stages.push(("aHP".into(), CHAIN_RAN, "a per-sample crossfade driven by the HPSS envelope instead of a switch".into()));
        }
        Phase::Tfs if tokens.iter().any(|t| t == "TFS") => stages.push(("TFS".into(), CHAIN_RAN,
            "linear phase below 1.5 kHz, minimum phase above 4 kHz, blended between".into())),
        Phase::Tfs => {
            let src = rate / v.l.max(1) as u32;
            let why = crate::audio::converter::dsp::lab::tfs::unavailable(s.taps, src, rate)
                .unwrap_or_else(|| "its filter is not ready".into());
            stages.push(("TFS".into(), CHAIN_DECLINED, format!("{} — playing linear phase", why)));
        }
        Phase::Linear | Phase::Minimum | Phase::Hybrid | Phase::Alpha => {}
    }
    if let Some(strength) = s.ambience {
        stages.push(("AMB".into(), CHAIN_RAN, ambience::why(strength)));
    }
    if s.cue {
        stages.push(("CUE".into(), CHAIN_RAN, "time and level differences completed for the angle the mix encodes".into()));
    }
    if use_xtc {
        stages.push(("XTC".into(), CHAIN_RAN, "crosstalk cancelled for the measured listening triangle".into()));
    }

    let pair =matches!(s.phase, Phase::Hybrid | Phase::Alpha) && !hp_deferred;
    let probes = super::arming::probe_secs_here() - probes_before;
    // By the rack's GPU switch, as the bar looks it up (the policy's own
    // choice is made at build time, after the bar has planned).
    let bar_ms = ms_l(s, s.taps, rate / v.l.max(1) as u32, v.l);
    super::arming::learned_build(s.taps, s.use_gpu, pair, bar_ms, (t_build.elapsed().as_secs_f64() - probes).max(0.0));
    Ok(Chain {
        live_gain: None,
        stage,
        track_id,
        out_rate: rate,
        l: v.l,
        start,
        tokens,
        gain,
        tp_pred_db: tp_db,
        direct: false,
        disk_src: false,
        disk_file: None,
        variant_quick: v.quick,
        notes: v.notes.clone(),
        stages,
        gpu_on: any_gpu,
        downgrade,
        downgrade_gen,
        calib_key: super::calibration::key(s.taps, rate, pair, ms.map(|_| v.l)).unwrap_or_default(),
        hp_deferred,
        dip: false,
        // analytics: §2.4
        settings: Arc::new(s.clone()),
        variant: Arc::downgrade(v),
        radio: std::sync::Weak::new(),
        ms,
        phase_meter,
    })
}

/// The stages a converted file went through, read off its name: the
/// converter writes every stage that fired into the `[AE · …]` tag, in the
/// order they ran (`… · f64 · ISP·SUB15·PFR·TFS·XTC]`). The page shows the
/// conversion's own record when it has one; this is what it shows when it
/// does not (a record from before the chain was kept, or none at all).
pub fn file_stages(name: &str) -> Vec<(String, u8, String)> {
    const HEAD: &str = "[AE \u{b7} ";
    let Some(a) = name.rfind(HEAD) else { return vec![] };
    let Some(len) = name[a..].find(']') else { return vec![] };
    let inner = &name[a + HEAD.len()..a + len];
    // A stage token starts upper case — or is the converter's "aHP".
    let is_tok = |t: &str| {
        let t = t.strip_prefix('a').filter(|r| *r == "HP").unwrap_or(t);
        matches!(t.chars().next(), Some(ch) if ch.is_ascii_uppercase() || ch == '\u{3b1}')
            && t.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '\u{3b1}' || ch == '-' || ch == '+')
    };
    let why = "The converter ran this stage on the file (its name says so).";
    inner
        .split(" \u{b7} ")
        .filter(|part| !part.contains(' ') && part.split('\u{b7}').all(is_tok))
        .flat_map(|part| part.split('\u{b7}').map(|t| (t.to_string(), 1u8, why.to_string())).collect::<Vec<_>>())
        .collect()
}

/// The blend a converted file was made with, for its lamp: αHP or HP among
/// the stages of its stamp (`AURA_STAGES`), else of its name. None with
/// neither, and for a DSD render: the converter's plan counts the PCM frames
/// before the modulator, which such a file does not play. With it, the
/// Hybrid-Phase sensitivity step the file was made at: its stamp's
/// `AURA_HP_SENS` ("+2", "-1"), else the HP token of its name ("HP+2"),
/// else 0 — the step's timeline is the one its lamp shows.
pub fn file_blend(path: &Path) -> Option<(BlendKind, i8)> {
    use crate::audio::converter::stamp::{KEY_HP_SENS, KEY_STAGES};
    let tags = crate::audio::converter::stamp::read_render_stamp(path).ok().flatten().unwrap_or_default();
    let tag = |key: &str| tags.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str());
    let named = || {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        file_stages(&name).into_iter().map(|(t, _, _)| t).collect::<Vec<_>>()
    };
    let tokens = tag(KEY_STAGES).map(stamp_stage_tokens).unwrap_or_else(named);
    let kind = blend_of_stages(&tokens)?;
    let step = match tag(KEY_HP_SENS) {
        Some(v) => parse_sens(v),
        None => named().iter().find_map(|t| hp_token_sens(t)).unwrap_or(0),
    };
    Some((kind, step))
}

/// An `AURA_HP_SENS` value ("+2", "-1", "0") as a step −3..+3; 0 when it
/// does not read.
pub fn parse_sens(v: &str) -> i8 {
    v.trim().parse::<i8>().map_or(0, |s| s.clamp(-3, 3))
}

/// The step an HP stage token carries: "HP" 0, "HP+2" 2, "HP-1" −1 (the
/// converter's name, `build_output_name`); None for any other token.
pub fn hp_token_sens(t: &str) -> Option<i8> {
    let rest = t.strip_prefix("HP")?;
    if rest.is_empty() {
        return Some(0);
    }
    if !rest.starts_with(['+', '-']) || rest.len() < 2 {
        return None;
    }
    rest.parse::<i8>().ok().map(|s| s.clamp(-3, 3))
}

/// A stage of a file's name as whoever reads the stages knows it: "HP+2" is
/// HP (its step is the lamp's), "AMB+1" is AMB, its strength told in words.
fn plain_stage((t, n, why): (String, u8, String)) -> (String, u8, String) {
    if hp_token_sens(&t).is_some() {
        ("HP".into(), n, why)
    } else if ambience::is_token(&t) {
        let strength = t[3..].parse().unwrap_or(0);
        ("AMB".into(), n, format!("{} {}.", why, ambience::why(strength)))
    } else {
        (t, n, why)
    }
}

/// Whether a converted file's stamp (`AURA_STAGES`) has the listener's EQ.
pub fn stamp_has_eq(path: &Path) -> bool {
    use crate::audio::converter::stamp::{read_render_stamp, KEY_STAGES};
    let tags = read_render_stamp(path).ok().flatten().unwrap_or_default();
    tags.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(KEY_STAGES))
        .is_some_and(|(_, v)| stamp_stage_tokens(v).iter().any(|t| t == "EQ"))
}

/// The tokens of an `AURA_STAGES` value ("FIR:1,HP:2,…" → FIR, HP, …).
pub fn stamp_stage_tokens(stages: &str) -> Vec<String> {
    stages
        .split(',')
        .map(|item| item.split(':').next().unwrap_or("").trim().to_string())
        .filter(|t| !t.is_empty())
        .collect()
}

/// The blend among a chain's stage tokens (`file_blend`). A DSF's too: its
/// blend ran on the PCM before the modulator, and its file as it is
/// counts its frames at the carrier (`build_dsd_file_chain`, 22.11).
pub fn blend_of_stages(tokens: &[String]) -> Option<BlendKind> {
    let has = |want: &[&str]| tokens.iter().any(|t| want.contains(&t.as_str()));
    if has(&["aHP", "\u{3b1}HP"]) {
        Some(BlendKind::Alpha)
    } else if tokens.iter().any(|t| hp_token_sens(t).is_some()) {
        Some(BlendKind::Hybrid)
    } else {
        None
    }
}

/// A converted file decoded for a disk chain, at the output rate. Its
/// samples are kept as exact integers when every one is — a 24-bit FLAC,
/// which is what the converter writes: half the memory of f64, each sample
/// read back as the f64 the decoder made (`decode::Planes`). It plays while
/// it is decoded: a read past what is decoded waits for it
/// (`decode::GrowingPlanes`) — a 705.6k file of four minutes took 2.4 s to
/// decode whole before its first sample.
pub struct DiskSrc {
    pub rate: u32,
    pub planes: Arc<crate::audio::converter::decode::GrowingPlanes>,
}

impl DiskSrc {
    /// The file's frames (its header's count while it is decoded).
    pub fn len(&self) -> usize {
        self.planes.total()
    }
}

/// `path`, a converted file, decoded for a disk chain: back once its first
/// second is there, the rest decoded on its own thread.
pub fn disk_file(path: &Path) -> Result<Arc<DiskSrc>, String> {
    let t0 = std::time::Instant::now();
    let (planes, rate) = crate::audio::converter::decode::decode_file_pcm_growing(path)?;
    let first_ms = t0.elapsed().as_millis();
    let p = planes.clone();
    let log = move || {
        let g = p.wait_done();
        crate::aelog!(
            "[PLAYER] converted file held as {}: {} MB, decoded in {:.2} s (playable after {} ms)",
            if matches!(*g, crate::audio::converter::decode::Planes::Int { .. }) { "exact integers" } else { "f64" },
            g.bytes() / (1 << 20),
            t0.elapsed().as_secs_f64(),
            first_ms
        );
    };
    if planes.is_done() {
        log();
    } else {
        let _ = std::thread::Builder::new().name("aura-disk-decode-log".into()).spawn(log);
    }
    Ok(Arc::new(DiskSrc { rate, planes }))
}

/// Build a pass-through chain from a pre-converted file that was decoded by
/// the caller. The file was already processed by the converter at the output
/// rate; we just need to play the raw PCM without any further DSP.
/// `meter`: the lamp's meter of a file made with HP or αHP
/// (`PhaseMeter::for_file`); it only rides along, the samples are the file's.
pub fn build_file_chain(
    track_id: u64,
    src: Arc<DiskSrc>,
    start_s: f64,
    path: &std::path::Path,
    meter: Option<Arc<PhaseMeter>>,
) -> Chain {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let rate = src.rate;
    let total = src.len() as u64;
    let start = ((start_s * rate as f64) as u64).min(total);
    // "HP+2" is HP to whoever reads the stages: its step is the lamp's.
    let mut stages: Vec<(String, u8, String)> = file_stages(&name)
        .into_iter()
        .map(plain_stage)
        .collect();
    // The listener's EQ is in the file when its stamp says so, whatever its
    // name: the output then plays no live EQ over it (`ChainDesc::eq_baked`).
    if !stages.iter().any(|s| s.0 == "EQ") && stamp_has_eq(path) {
        stages.push(("EQ".into(), crate::audio::converter::dsp::eq::STAGE_VERSION as u8, "The converter ran this stage on the file (its stamp says so).".into()));
    }
    Chain {
        phase_meter: meter,
        live_gain: None,
        stage: Box::new(DiskStage { src, pos: start }),
        track_id,
        out_rate: rate,
        l: 1,
        start,
        tokens: vec!["FILE".into()],
        gain: 1.0,
        tp_pred_db: 0.0,
        direct: false,
        disk_src: true,
        disk_file: Some(path.display().to_string()),
        variant_quick: false,
        notes: vec![],
        stages,
        gpu_on: false,
        downgrade: None,
        downgrade_gen: 0,
        calib_key: String::new(),
        hp_deferred: false,
        dip: false,
        // analytics: §2.4 — file chain has no source settings; use default
        settings: Arc::new(PlayerSettings::default()),
        variant: std::sync::Weak::new(),
        radio: std::sync::Weak::new(),
        ms: None,
    }
}

/// The chain of a converted DSF file played as it is: the file's own
/// one-bit data over DoP at its carrier (`DsdStage`), no sample of it
/// computed — what the modulator wrote when the file was made is what the
/// DAC gets. For a track whose output is this DSD rate (the controller
/// decides, `Player::dsf_as_is`); the words take no volume, no fade and no
/// EQ, as any DSD file as it is (`dsd_direct`).
pub fn build_dsd_file_chain(
    track_id: u64,
    file: &super::dsd_direct::DsdFile,
    start_s: f64,
    path: &std::path::Path,
    meter: Option<Arc<PhaseMeter>>,
) -> Result<Chain, String> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let rate = file.rate.dop_carrier();
    let start = ((start_s.max(0.0) * rate as f64) as u64).min(file.frames());
    let stages: Vec<(String, u8, String)> = file_stages(&name)
        .into_iter()
        .map(plain_stage)
        .collect();
    Ok(Chain {
        // HP's lamp for a DSF made with HP or αHP: its timeline worked out
        // from the source at the carrier's frames (controller.rs file_lamp).
        phase_meter: meter,
        live_gain: None,
        stage: Box::new(super::dsd_direct::DsdStage::new(file, start)?),
        track_id,
        out_rate: rate,
        l: 1,
        start,
        tokens: vec!["FILE".into()],
        gain: 1.0,
        tp_pred_db: 0.0,
        direct: true,
        disk_src: true,
        disk_file: Some(path.display().to_string()),
        variant_quick: false,
        notes: vec![],
        stages,
        gpu_on: false,
        downgrade: None,
        downgrade_gen: 0,
        calib_key: String::new(),
        hp_deferred: false,
        dip: false,
        settings: Arc::new(PlayerSettings::default()),
        variant: std::sync::Weak::new(),
        radio: std::sync::Weak::new(),
        ms: None,
    })
}

#[cfg(test)]
mod ms_text_tests {
    use super::{multistage_for, pfr_why};
    use crate::player::settings::{Phase, PlayerSettings, Upsampler};

    /// The PFR row: single stage word for word as before, multistage names
    /// its chain.
    #[test]
    fn pfr_row_names_the_upsampler() {
        assert_eq!(pfr_why("30M", 8, None), "30M taps ×8: the FIR is the resampler — one convolution, no second stage");
        let chain = crate::audio::converter::dsp::ms_h1::h1_chain(44_100, 8).expect("the shipped x8 chain");
        assert_eq!(pfr_why("30M", 8, Some(chain)), crate::audio::converter::dsp::ms_text::pfr_text("30M", 8, chain));
        assert!(pfr_why("30M", 8, Some(chain)).starts_with("30M taps at the source rate + short exact interpolator ×8"));
    }

    /// The output-peak probe leaves two cores to the playback, takes sixteen
    /// at most and one at least.
    #[test]
    fn the_probe_leaves_two_cores_to_the_playback() {
        assert_eq!([1, 2, 3, 4, 8, 18, 32, 64].map(crate::player::chain::probe_workers), [1, 1, 1, 2, 6, 16, 16, 16]);
    }

    /// The rule the chain is named by: Multi for every phase with a large
    /// blob, on the CPU and the GPU route alike (`use_gpu` plays no part);
    /// never the probe, nor a rate no short chain covers.
    #[test]
    fn multistage_for_follows_the_play_rule() {
        let s = |phase: Phase, taps: usize, up: Option<Upsampler>, use_gpu: bool| PlayerSettings { phase, taps, upsampler: up, use_gpu, ..PlayerSettings::default() };
        for use_gpu in [false, true] {
            for phase in [Phase::Linear, Phase::Minimum, Phase::Tfs, Phase::Hybrid, Phase::Alpha] {
                assert!(multistage_for(&s(phase, 30_000_000, Some(Upsampler::Multi), use_gpu), 44_100, 8, false).is_some(), "{phase:?}");
                assert!(multistage_for(&s(phase, 30_000_000, Some(Upsampler::Multi), use_gpu), 44_100, 8, true).is_none());
                assert!(multistage_for(&s(phase, 30_000_000, Some(Upsampler::Single), use_gpu), 44_100, 8, false).is_none());
                assert!(multistage_for(&s(phase, 1_000_000, Some(Upsampler::Multi), use_gpu), 44_100, 8, false).is_none());
                assert!(multistage_for(&s(phase, 30_000_000, Some(Upsampler::Multi), use_gpu), 32_000, 8, false).is_none());
            }
        }
    }
}

#[cfg(test)]
mod file_stage_tests {
    use super::file_stages;

    fn toks(name: &str) -> Vec<String> {
        file_stages(name).into_iter().map(|t| t.0).collect()
    }

    /// A file played from disk shows the stages its name lists, and nothing
    /// from the rate, filter, precision or channel segments.
    #[test]
    fn the_file_name_gives_its_stages() {
        assert_eq!(toks("Ave [AE · 44.1k→352.8k · Kaiser 30M · f64 · ISP·SUB15·PFR·TFS·XTC].flac"), ["ISP", "SUB15", "PFR", "TFS", "XTC"]);
        assert_eq!(toks("03 Mal Bicho [AE · 44.1k→352.8k · Kaiser 10M · f64 · AA·HP].flac"), ["AA", "HP"]);
        assert_eq!(toks("x [AE · 44.1k→384k · Kaiser 10M · f64 · DC·SUB20·AA·PFR·HP · 6ch→2.0].flac"), ["DC", "SUB20", "AA", "PFR", "HP"]);
        assert_eq!(toks("x [AE · 44.1k→352.8k · Kaiser 30M · f64 · αHP].flac"), ["αHP"]);
        assert_eq!(toks("03 Mal Bicho [AE · 44.1k→352.8k · Kaiser 10M · f64 · AA·HP+2].flac"), ["AA", "HP+2"]);
        assert_eq!(toks("03 Mal Bicho [AE · 44.1k→352.8k · Kaiser 10M · f64 · HP-2·aHP].flac"), ["HP-2", "aHP"]);
        // Original Ambience: one badge, AMB, its strength told in words.
        for (t, strength) in [("AMB-1", "Minimal"), ("AMB", "Normal"), ("AMB+1", "Strong")] {
            let s = file_stages(&format!("x [AE · 44.1k→352.8k · Kaiser 30M · f64 · AA·{t}·CUE].flac"));
            assert_eq!(s.iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), ["AA", t, "CUE"]);
            let (tok, ran, why) = super::plain_stage(s[1].clone());
            assert_eq!((tok.as_str(), ran), ("AMB", 1));
            assert!(why.to_lowercase().contains(&strength.to_lowercase()), "{why}");
        }
        assert!(toks("x [AE · 44.1k→352.8k · Kaiser 30M · f64].flac").is_empty());
        assert!(toks("plain.flac").is_empty());
    }
}

#[cfg(test)]
mod cancel_tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use crate::audio::cancel_flag;
    use crate::audio::converter::apodize::file_or_global_cancelled;

    /// The converter's cancel stops the converter's work and leaves the
    /// player's alone; a flag of either kind still stops its own work.
    #[test]
    fn a_cancelled_conversion_does_not_stop_the_player() {
        let converter_file = AtomicBool::new(false);
        let player_prep = AtomicBool::new(false);
        let _guard = cancel_flag::self_only(&player_prep);

        cancel_flag::set(true);
        let converter_stops = file_or_global_cancelled(&converter_file);
        let player_stops = file_or_global_cancelled(&player_prep);
        cancel_flag::set(false);

        assert!(converter_stops, "the converter's own work must still stop");
        assert!(!player_stops, "the player's preparation must not");

        player_prep.store(true, Ordering::Relaxed);
        assert!(file_or_global_cancelled(&player_prep), "its own flag still stops it");
    }

    #[test]
    fn the_registration_ends_with_the_guard() {
        let f = AtomicBool::new(false);
        {
            let _g = cancel_flag::self_only(&f);
            assert!(cancel_flag::answers_only_for_itself(&f));
        }
        assert!(!cancel_flag::answers_only_for_itself(&f));
    }
}

/// What the Hybrid-Phase onset envelope costs on the way to the first sound.
/// Heavy (minutes, gigabytes): run by hand with the filters at hand —
///   AURA_FILTER_DIR=…/fir-optimizer/output cargo test --profile fast \
///       hp_envelope_cost -- --ignored --nocapture --test-threads=1
#[cfg(test)]
mod hp_envelope_bench {
    use std::io::Write;
    use std::path::Path;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;
    use std::time::Instant;

    use super::{build_chain, prepare_variant, Resources};
    use crate::player::settings::{Phase, PlayerSettings};

    /// Something with the shape of music: a few tones, noise, and a drum-like
    /// hit every half second (the envelope's work does not depend on content
    /// much, but a signal with onsets exercises every branch).
    fn music(n: usize, rate: u32, seed: u64) -> Vec<f64> {
        let mut x = seed;
        let beat = (rate / 2) as usize;
        (0..n).map(|i| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let noise = ((x >> 33) as f64 / u32::MAX as f64 - 0.5) * 0.05;
            let t = i as f64 / rate as f64;
            let tones = 0.1 * (2.0 * std::f64::consts::PI * 220.0 * t).sin()
                + 0.05 * (2.0 * std::f64::consts::PI * 1_760.0 * t).sin();
            let k = i % beat;
            let hit = if k < 2_000 { 0.5 * (-(k as f64) / 300.0).exp() * ((x >> 40) as f64 / (1u64 << 24) as f64 - 0.5) } else { 0.0 };
            tones + noise + hit
        }).collect()
    }

    fn write_wav16(path: &Path, rate: u32, l: &[f64], r: &[f64]) {
        let n = l.len();
        let data_len = (n * 4) as u32;
        let mut f = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
        f.write_all(b"RIFF").unwrap();
        f.write_all(&(36 + data_len).to_le_bytes()).unwrap();
        f.write_all(b"WAVEfmt ").unwrap();
        f.write_all(&16u32.to_le_bytes()).unwrap();
        f.write_all(&1u16.to_le_bytes()).unwrap(); // PCM
        f.write_all(&2u16.to_le_bytes()).unwrap();
        f.write_all(&rate.to_le_bytes()).unwrap();
        f.write_all(&(rate * 4).to_le_bytes()).unwrap();
        f.write_all(&4u16.to_le_bytes()).unwrap();
        f.write_all(&16u16.to_le_bytes()).unwrap();
        f.write_all(b"data").unwrap();
        f.write_all(&data_len.to_le_bytes()).unwrap();
        for i in 0..n {
            for s in [l[i], r[i]] {
                let v = (s.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
                f.write_all(&v.to_le_bytes()).unwrap();
            }
        }
    }

    fn ms(t: Instant) -> f64 {
        t.elapsed().as_secs_f64() * 1000.0
    }

    /// What a chain built ahead still costs at its first sound: the first
    /// reads of a cold 30M chain at FS×2 from 48 kHz, a STEP (8 192 frames)
    /// at a time as the render reads, against the reads after. A new stream
    /// waits for 0.3 s of it before the device is opened.
    #[test]
    #[ignore]
    fn cold_chain_first_reads() {
        let dir = tempfile::tempdir().unwrap();
        let rate = 48_000u32;
        let n = (60 * rate) as usize;
        let (l, r) = (music(n, rate, 3), music(n, rate, 4));
        let wav = dir.path().join("cold.wav");
        write_wav16(&wav, rate, &l, &r);
        let res = Resources::new(dir.path().join("cache"));
        for phase in [Phase::Linear, Phase::Hybrid] {
            let s = PlayerSettings { phase, fs_multiplier: 2, taps: 30_000_000, use_gpu: false, ..Default::default() };
            let cancel = AtomicBool::new(false);
            let v = Arc::new(prepare_variant(&wav, &s, false, &cancel).unwrap());
            let tk = format!("t1:{}", wav.display());
            if phase == Phase::Hybrid {
                let env = res.envelope(&tk, &v).unwrap();
                res.plan(&tk, &v, &env, s.hp_sens);
            }
            let t = Instant::now();
            let mut chain = build_chain(&res, 1, &tk, &v, &s, 0, None, None, 0).unwrap();
            let build_ms = ms(t);
            let step = 8_192;
            let (mut bl, mut br) = (vec![0.0; step], vec![0.0; step]);
            let mut reads = Vec::new();
            for _ in 0..24 {
                let t = Instant::now();
                chain.stage.read(&mut bl, &mut br);
                reads.push(ms(t));
            }
            let first4: f64 = reads[..4].iter().sum();
            let next20: f64 = reads[4..].iter().sum();
            println!(
                "[cold] {:?} out {} Hz: build {:.0} ms (hp deferred {}), first 4 reads {:.0} ms {:?}, next 20 reads {:.0} ms ({:.1} ms each)",
                phase,
                v.out_rate,
                build_ms,
                chain.hp_deferred,
                first4,
                reads[..4].iter().map(|x| x.round() as i64).collect::<Vec<_>>(),
                next20,
                next20 / 20.0
            );
        }
    }

    #[test]
    #[ignore]
    fn hp_envelope_cost() {
        use crate::audio::{hpss_native, hybrid_phase};
        let dir = tempfile::tempdir().unwrap();
        // Anton's playback setting in the field logs: 30M taps, FS2, Hybrid-Phase, CPU.
        let s = PlayerSettings { phase: Phase::Hybrid, fs_multiplier: 2, taps: 30_000_000, ..Default::default() };
        let res = Resources::new(dir.path().join("cache"));
        println!("case         | envelope | reuse(read+check) | quick variant | build HP, envelope fresh | build HP, envelope cached | envelope share of start");
        for (mins, rate) in [(3u32, 44_100u32), (8, 44_100), (38, 44_100), (3, 192_000), (8, 192_000), (38, 192_000)] {
            let n = (mins * 60 * rate) as usize;
            let (l, r) = (music(n, rate, 1), music(n, rate, 2));

            // The envelope on its own, fresh, then the path that reuses the file.
            let fake = dir.path().join(format!("env_{mins}_{rate}.flac"));
            let t = Instant::now();
            hpss_native::generate_and_save(&fake, &l, &r, rate, &AtomicBool::new(false)).unwrap();
            let e_ms = ms(t);
            let t = Instant::now();
            hpss_native::generate_and_save(&fake, &l, &r, rate, &AtomicBool::new(false)).unwrap();
            hybrid_phase::load_analysis_envelope(&fake).expect("envelope reads back");
            let hit_ms = ms(t);

            // The start path: quick variant + chain (banks warm: the first
            // build of each rate loads them and is not counted).
            let big = mins == 38 && rate == 192_000;
            let (q_ms, fresh_ms, cached_ms) = if big {
                (f64::NAN, f64::NAN, f64::NAN)
            } else {
                let wav = dir.path().join(format!("src_{mins}_{rate}.wav"));
                write_wav16(&wav, rate, &l, &r);
                drop((l, r));
                let t = Instant::now();
                let v = Arc::new(prepare_variant(&wav, &s, true, &AtomicBool::new(false)).unwrap());
                let q_ms = ms(t);
                let key = format!("bench:{mins}:{rate}");
                let wipe = || {
                    res.forget_tracks_except(&[]);
                    for e in std::fs::read_dir(dir.path().join("cache")).unwrap().flatten() {
                        let _ = std::fs::remove_file(e.path());
                    }
                };
                build_chain(&res, 1, &key, &v, &s, 0, None, None, 0).unwrap(); // warm banks
                wipe();
                let t = Instant::now();
                build_chain(&res, 1, &key, &v, &s, 0, None, None, 0).unwrap();
                let fresh_ms = ms(t);
                let t = Instant::now();
                build_chain(&res, 1, &key, &v, &s, 0, None, None, 0).unwrap();
                let cached_ms = ms(t);
                wipe();
                let _ = std::fs::remove_file(&wav);
                (q_ms, fresh_ms, cached_ms)
            };
            let share = 100.0 * e_ms / (q_ms + fresh_ms);
            println!(
                "{:>2} min {:>6} | {:>7.0} ms | {:>7.1} ms | {:>9.0} ms | {:>9.0} ms | {:>9.0} ms | {:>5.1} %",
                mins, rate, e_ms, hit_ms, q_ms, fresh_ms, cached_ms, share
            );
        }
    }
}

#[cfg(test)]
mod resource_tests {
    use std::sync::Arc;

    use super::{bank_key, Resources};
    use crate::player::blend::{Envelope, Plan};
    use crate::player::convolver::{Alignment, Bank};

    /// One blob plays at more than one rate — the ×4 blob takes 48 kHz to
    /// 192 kHz and 96 kHz to 384 kHz — and a band-weighted bank's delay is
    /// measured over 200 Hz – 6 kHz where it plays, a different stretch of the
    /// filter at each rate: each rate keeps a bank of its own. The other
    /// alignments do not depend on the rate and share one.
    #[test]
    fn a_band_weighted_bank_is_kept_per_rate() {
        let p = "fir_1M_192000_minimum_phase.npy";
        assert_ne!(bank_key(p, 4, Alignment::BandWeighted, 192_000), bank_key(p, 4, Alignment::BandWeighted, 384_000));
        assert_eq!(bank_key(p, 4, Alignment::Linear, 192_000), bank_key(p, 4, Alignment::Linear, 384_000));
        assert_eq!(bank_key(p, 4, Alignment::None, 192_000), bank_key(p, 4, Alignment::None, 384_000));
        // A minimum-phase lowpass (one pole): its band-weighted delay at the
        // two rates is not the same number of samples.
        let h: Vec<f64> = (0..4096).map(|i| 0.01 * 0.99f64.powi(i)).collect();
        let at = |rate: u32| Bank::from_coeffs("t", &h, 4, Alignment::BandWeighted, rate).delay;
        assert_ne!(at(192_000), at(384_000));
    }

    /// A multistage stage 0 never shares a key with a whole bank of the same
    /// filter, and counts as 1/L of one against `MAX_BANKS`: two whole banks
    /// and eight ×8 stage 0s fit; one more pushes the oldest out.
    #[test]
    fn a_stage0_bank_has_its_own_key_and_weighs_one_lth() {
        use super::{stage0_key, MAX_BANKS};
        use crate::audio::converter::dsp::multistage::MsPlan;
        let p = "fir_30M_352800_linear_phase.npy";
        for a in [Alignment::Linear, Alignment::None, Alignment::BandWeighted, Alignment::LookAhead(7)] {
            assert_ne!(stage0_key(p, 8, a, 352_800), bank_key(p, 8, a, 352_800), "{a:?}");
        }
        assert_ne!(stage0_key(p, 8, Alignment::Linear, 352_800), stage0_key(p, 4, Alignment::Linear, 176_400));
        let dir = std::env::temp_dir().join(format!("aura-ms-banks-{}", std::process::id()));
        let res = Resources::new(dir.clone());
        let h: Vec<f64> = (0..801).map(|i| if i == 400 { 1.0 } else { 0.0 }).collect();
        let chain = crate::player::ms_player::test_chain(8);
        let whole = |k: &str| res.cached_bank(k.to_string(), || Ok(Bank::from_coeffs("w", &h, 8, Alignment::Linear, 352_800)));
        let stage0 = |k: String| {
            res.cached_bank(k, || {
                let h0: Vec<f64> = h.iter().step_by(8).copied().collect();
                Ok(Bank::stage0("s", &h0, h.len(), MsPlan::new(400, 8, 1.0, chain)))
            })
        };
        whole("a").unwrap();
        whole("b").unwrap();
        for i in 0..8 {
            stage0(format!("s{i}")).unwrap();
        }
        assert_eq!(MAX_BANKS, 3);
        let keys = || res.banks.lock().unwrap().iter().map(|(k, _)| k.clone()).collect::<Vec<_>>();
        assert_eq!(keys().len(), 10, "2 + 8/8 = 3 whole banks' worth");
        stage0("s8".into()).unwrap();
        assert_eq!(keys().first().map(String::as_str), Some("b"), "the oldest whole bank went: {:?}", keys());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Auto's filters are a track's own: each track adds a pair of stage 0s
    /// that weigh 1/L of a bank each but hold hundreds of MB. The idle ones
    /// past the byte budget go, oldest first; a bank a stream still holds
    /// and the one just built stay.
    #[test]
    fn idle_banks_past_the_byte_budget_go_held_ones_stay() {
        use super::trim_banks;
        let h: Vec<f64> = (0..801).map(|i| if i == 400 { 1.0 } else { 0.0 }).collect();
        // Stage 0s, as Auto's: four of them weigh one bank, under `MAX_BANKS`.
        let chain = crate::player::ms_player::test_chain(8);
        let bank = || {
            let h0: Vec<f64> = h.iter().step_by(8).copied().collect();
            Arc::new(Bank::stage0("t", &h0, h.len(), crate::audio::converter::dsp::multistage::MsPlan::new(400, 8, 1.0, chain)))
        };
        let one = bank().bytes();
        let mut g: Vec<(String, Arc<Bank>)> = Vec::new();
        let held = bank();
        g.push(("held".into(), held.clone()));
        for i in 0..2 {
            g.push((format!("idle{i}"), bank()));
        }
        // Budget of one bank: of the two idle ones (not counting the newest,
        // just built) only the newer of the rest stays.
        trim_banks(&mut g, one);
        let keys = |g: &Vec<(String, Arc<Bank>)>| g.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>();
        assert_eq!(keys(&g), ["held", "idle0", "idle1"], "within budget nothing goes");
        g.push(("idle2".into(), bank()));
        trim_banks(&mut g, one);
        assert_eq!(keys(&g), ["held", "idle1", "idle2"], "the oldest idle one went, the held one stayed");
        trim_banks(&mut g, 0);
        assert_eq!(keys(&g), ["held", "idle2"], "the newest stays even over budget");
        drop(held);
        trim_banks(&mut g, 0);
        assert_eq!(keys(&g), ["idle2"], "let go once no stream holds it");
    }

    /// Nothing plays (`let_go_idle`): every cached bank goes but the one a
    /// stream (a paused chain) still holds, and the tracks' envelopes and
    /// plans with them.
    #[test]
    fn idle_lets_go_of_every_bank_no_chain_holds() {
        let h: Vec<f64> = (0..801).map(|i| if i == 400 { 1.0 } else { 0.0 }).collect();
        let chain = crate::player::ms_player::test_chain(8);
        let bank = || {
            let h0: Vec<f64> = h.iter().step_by(8).copied().collect();
            Arc::new(Bank::stage0("t", &h0, h.len(), crate::audio::converter::dsp::multistage::MsPlan::new(400, 8, 1.0, chain)))
        };
        let dir = std::env::temp_dir().join(format!("aura-idle-banks-{}", std::process::id()));
        let res = Resources::new(dir.clone());
        let held = bank();
        res.banks.lock().unwrap().push(("held".into(), held.clone()));
        res.banks.lock().unwrap().push(("idle".into(), bank()));
        res.probe_banks.lock().unwrap().insert("probe".into(), bank());
        res.test_cache_track("t1:x");
        res.let_go_idle();
        let keys: Vec<String> = res.banks.lock().unwrap().iter().map(|(k, _)| k.clone()).collect();
        assert_eq!(keys, ["held"], "only the held bank stays");
        assert!(res.probe_banks.lock().unwrap().is_empty());
        assert!(res.envs.lock().unwrap().is_empty() && res.plans.lock().unwrap().is_empty());
        drop(held);
        res.let_go_idle();
        assert!(res.banks.lock().unwrap().is_empty(), "let go once no chain holds it");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Envelopes and plans of tracks that left the kept set go; the kept
    /// tracks' stay, every variant of them — and a track key that is a
    /// prefix of another ("t1:" of "t12:") keeps only its own.
    #[test]
    fn forgetting_tracks_drops_their_envelopes_and_plans() {
        let dir = std::env::temp_dir().join("aura-player-res-test");
        let res = Resources::new(dir);
        let env = || Arc::new(Envelope { analysis: vec![0.0; 4], analysis_sr: 100.0 });
        let plan = || Arc::new(Plan { boundaries: vec![], use_min_0: false });
        for track in ["t1:a.flac", "t2:b.flac", "t12:c.flac"] {
            for variant in ["full", "quick"] {
                res.envs.lock().unwrap().insert(format!("{track}|{variant}"), env());
                res.plans.lock().unwrap().insert(format!("{track}|{variant}|352800"), plan());
            }
        }

        res.forget_tracks_except(&["t1:a.flac".to_string(), "t12:c.flac".to_string()]);

        let mut envs: Vec<String> = res.envs.lock().unwrap().keys().cloned().collect();
        let mut plans: Vec<String> = res.plans.lock().unwrap().keys().cloned().collect();
        envs.sort();
        plans.sort();
        assert_eq!(envs, ["t12:c.flac|full", "t12:c.flac|quick", "t1:a.flac|full", "t1:a.flac|quick"]);
        assert_eq!(plans, [
            "t12:c.flac|full|352800", "t12:c.flac|quick|352800",
            "t1:a.flac|full|352800", "t1:a.flac|quick|352800",
        ]);

        // A prefix never keeps a longer key alive.
        res.forget_tracks_except(&["t1".to_string()]);
        assert!(res.envs.lock().unwrap().is_empty());
        assert!(res.plans.lock().unwrap().is_empty());

        // The case that happens with real paths: one file's path is the start
        // of another's ("a.flac" and "a.flac.bak" under the same track id).
        res.envs.lock().unwrap().insert("t1:C:\\music\\a.flac|full".to_string(), env());
        res.envs.lock().unwrap().insert("t1:C:\\music\\a.flac.bak|full".to_string(), env());
        res.forget_tracks_except(&["t1:C:\\music\\a.flac".to_string()]);
        let left: Vec<String> = res.envs.lock().unwrap().keys().cloned().collect();
        assert_eq!(left, ["t1:C:\\music\\a.flac|full"]);
    }

    fn variant(source_id: &str) -> super::Variant {
        let rate = 44_100u32;
        let n = rate as usize * 5;
        let wave = |f: f64| (0..n).map(|i| {
            let t = i as f64 / rate as f64;
            // a tone with a hit every half second, so there are onsets
            0.2 * (2.0 * std::f64::consts::PI * f * t).sin()
                + if i % (rate as usize / 2) < 400 { 0.5 } else { 0.0 }
        }).collect::<Vec<f64>>();
        super::Variant {
            stream: None,
            key: "dc1|isp1|sub15".into(),
            src: Arc::new(crate::player::convolver::SourceBuf { l: wave(440.0), r: wave(660.0), rate }),
            out_rate: rate * 2,
            l: 2,
            tp_target_dbtp: -0.5,
            tp_pred_lin: 1.0,
            lim_local: true,
            tokens: vec![],
            notes: vec![],
            stages: vec![],
            quick: false,
            direct: false,
            source_id: source_id.into(),
            dsd: None,
        }
    }

    fn sidecars(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut v: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path())
            .filter(|p| p.to_string_lossy().ends_with(".onset_envelope.json")).collect();
        v.sort();
        v
    }

    /// A later session (another Resources, another track number) finds the
    /// envelope an earlier one wrote for the same source file and variant.
    #[test]
    fn the_envelope_is_reused_by_a_later_session() {
        let dir = tempfile::tempdir().unwrap();
        let v = variant("C:\\music\\a.flac|1234|99");
        let first = Resources::new(dir.path().to_path_buf()).envelope("t1:C:\\music\\a.flac", &v).unwrap();
        let files = sidecars(dir.path());
        assert_eq!(files.len(), 1);

        // Mark the stored envelope: only a read of this file can return it.
        let text = std::fs::read_to_string(&files[0]).unwrap();
        let at = text.find("\"envelope\": [").unwrap();
        let marked = format!("{}\"envelope\": [0.123456, 0.654321]\n}}\n", &text[..at]);
        std::fs::write(&files[0], marked).unwrap();

        let later = Resources::new(dir.path().to_path_buf()).envelope("t7:C:\\music\\a.flac", &v).unwrap();
        assert_eq!(later.analysis, [0.123456, 0.654321], "the later session did not read the stored file");
        assert_eq!(later.analysis_sr, first.analysis_sr);
        assert_eq!(sidecars(dir.path()).len(), 1);
    }

    /// Two callers ask for the same envelope at once — the Hybrid-Phase job
    /// of a track that started while its prewarm was making it: it is made
    /// once, and the second caller takes what the first one made. Both made
    /// their own, and wrote the same file.
    #[test]
    fn an_envelope_asked_for_twice_at_once_is_made_once() {
        let dir = tempfile::tempdir().unwrap();
        let res = Arc::new(Resources::new(dir.path().to_path_buf()));
        let v = Arc::new(variant("C:\\music\\twice.flac|1234|99"));
        let go = Arc::new(std::sync::Barrier::new(2));
        let ask = || {
            let (res, v, go) = (res.clone(), v.clone(), go.clone());
            std::thread::spawn(move || {
                go.wait();
                res.envelope("t8:C:\\music\\twice.flac", &v)
            })
        };
        let (a, b) = (ask(), ask());
        let (a, b) = (a.join().unwrap(), b.join().unwrap());

        let (a, b) = (a.expect("the first caller's envelope"), b.expect("the second caller's envelope"));
        assert!(Arc::ptr_eq(&a, &b), "one envelope, taken by both callers");
        assert_eq!(sidecars(dir.path()).len(), 1);
    }

    /// A file cut short (a crash while writing) is dropped and computed
    /// again, never an error.
    #[test]
    fn a_file_cut_short_is_computed_again() {
        let dir = tempfile::tempdir().unwrap();
        let v = variant("C:\\music\\b.flac|5678|42");
        let whole = Resources::new(dir.path().to_path_buf()).envelope("t1:b", &v).unwrap();
        let file = sidecars(dir.path()).pop().unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        let cut = text.find("\"envelope\": [").unwrap() + 30;
        std::fs::write(&file, &text[..cut]).unwrap();

        let again = Resources::new(dir.path().to_path_buf()).envelope("t2:b", &v).unwrap();
        assert_eq!(again.analysis, whole.analysis);
        assert!(std::fs::read_to_string(&file).unwrap().trim_end().ends_with('}'), "the file is whole again");
    }

    /// The same path with another size or modification time is another file.
    #[test]
    fn a_changed_source_file_gets_its_own_envelope() {
        let dir = tempfile::tempdir().unwrap();
        Resources::new(dir.path().to_path_buf()).envelope("t1:c", &variant("C:\\music\\c.flac|100|1")).unwrap();
        Resources::new(dir.path().to_path_buf()).envelope("t1:c", &variant("C:\\music\\c.flac|100|2")).unwrap();
        Resources::new(dir.path().to_path_buf()).envelope("t1:c", &variant("C:\\music\\c.flac|101|2")).unwrap();
        assert_eq!(sidecars(dir.path()).len(), 3);
    }

    /// Envelope files older than the age limit go; then the oldest of the
    /// rest until the size limit holds. Anything that is not an envelope
    /// file, and anything in a subfolder, stays whatever its age.
    #[test]
    fn prune_removes_old_envelopes_then_the_oldest_over_budget() {
        use super::prune_envelope_cache;
        use std::time::{Duration, SystemTime};

        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let day = Duration::from_secs(24 * 3600);
        let put = |name: &str, kb: usize, age_days: u64| {
            let p = dir.path().join(name);
            std::fs::write(&p, vec![b'0'; kb * 1024]).unwrap();
            let f = std::fs::File::options().write(true).open(&p).unwrap();
            f.set_modified(now - day * age_days as u32).unwrap();
        };
        put("aaaaaaaaaaaaaaaa.onset_envelope.json", 10, 40); // too old
        put("bbbbbbbbbbbbbbbb.onset_envelope.json", 10, 20); // oldest in budget pass
        put("cccccccccccccccc.onset_envelope.json", 10, 10);
        put("dddddddddddddddd.onset_envelope.json", 10, 1);
        put("player-buffer.json", 10, 400); // not an envelope: never touched
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub").join("eeee.onset_envelope.json"), b"x").unwrap();

        // 30 days, 25 KB: "a" goes by age (40 d); b+c+d = 30 KB > 25 KB, so
        // the oldest of those ("b") goes too; c+d = 20 KB fit.
        let (n, freed) = prune_envelope_cache(dir.path(), day * 30, 25 * 1024, now);
        assert_eq!((n, freed), (2, 20 * 1024));
        let mut left: Vec<String> = std::fs::read_dir(dir.path()).unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        left.sort();
        assert_eq!(left, [
            "cccccccccccccccc.onset_envelope.json",
            "dddddddddddddddd.onset_envelope.json",
            "player-buffer.json",
            "sub",
        ]);
        assert!(dir.path().join("sub").join("eeee.onset_envelope.json").exists());

        // A second pass has nothing left to do; a missing folder is no error.
        assert_eq!(prune_envelope_cache(dir.path(), day * 30, 25 * 1024, now), (0, 0));
        assert_eq!(prune_envelope_cache(&dir.path().join("nope"), day, 0, now), (0, 0));
    }
}

/// Tests for `hp_ready` and for the `hp_deferred` flag in `build_chain`.
#[cfg(test)]
mod hp_deferred_tests {
    use std::sync::Arc;

    use super::{fnv, hp_ready, Resources, Variant, ENVELOPE_SUFFIX};
    use crate::player::blend::Envelope;
    use crate::player::convolver::SourceBuf;

    fn make_variant(source_id: &str) -> Variant {
        let rate = 44_100u32;
        let n = rate as usize;
        let samples: Vec<f64> = (0..n).map(|i| (i as f64 / rate as f64).sin() * 0.1).collect();
        Variant {
            stream: None,
            key: "full".into(),
            src: Arc::new(SourceBuf { l: samples.clone(), r: samples, rate }),
            out_rate: rate * 2,
            l: 2,
            tp_target_dbtp: -0.5,
            tp_pred_lin: 0.5,
            lim_local: true,
            tokens: vec![],
            notes: vec![],
            stages: vec![],
            quick: false,
            direct: false,
            source_id: source_id.into(),
            dsd: None,
        }
    }

    /// No envelope in memory and no disk sidecar: hp_ready returns false.
    #[test]
    fn hp_ready_false_when_no_envelope() {
        let dir = tempfile::tempdir().unwrap();
        let res = Resources::new(dir.path().to_path_buf());
        let v = make_variant("C:\\music\\a.flac|100|1");
        assert!(!hp_ready(&res, "t1:a.flac", &v));
    }

    /// Envelope inserted into the in-memory cache: hp_ready returns true.
    #[test]
    fn hp_ready_true_when_envelope_in_memory() {
        let dir = tempfile::tempdir().unwrap();
        let res = Resources::new(dir.path().to_path_buf());
        let v = make_variant("C:\\music\\b.flac|200|2");
        let key = format!("t2:b.flac|{}", v.key);
        let env = Arc::new(Envelope { analysis: vec![0.0; 4], analysis_sr: 100.0 });
        res.envs.lock().unwrap().insert(key, env);
        assert!(hp_ready(&res, "t2:b.flac", &v));
    }

    /// Sidecar file present on disk: hp_ready returns true without loading.
    #[test]
    fn hp_ready_true_when_sidecar_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let res = Resources::new(dir.path().to_path_buf());
        let v = make_variant("C:\\music\\c.flac|300|3");
        let disk_key = format!("{}|{}", v.source_id, v.key);
        let stem = format!("{:016x}", fnv(&disk_key));
        let sidecar = dir.path().join(format!("{}{}", stem, ENVELOPE_SUFFIX));
        std::fs::write(&sidecar, b"{}").unwrap();
        assert!(hp_ready(&res, "t3:c.flac", &v));
    }

    /// No source_id and no in-memory entry: hp_ready returns false (cannot
    /// form a stable disk key, so the disk is never checked).
    #[test]
    fn hp_ready_false_when_no_source_id() {
        let dir = tempfile::tempdir().unwrap();
        let res = Resources::new(dir.path().to_path_buf());
        let v = make_variant(""); // empty source_id
        assert!(!hp_ready(&res, "t4:unknown", &v));
    }
}

/// The output-peak probe against the render it stands for.
#[cfg(test)]
mod output_peak_tests {
    use std::sync::Arc;

    use super::{build_chain, output_peak, Resources, Variant};
    use crate::audio::converter::dsp::{filter::find_precomputed_filter, lab::isp, true_peak};
    use crate::player::convolver::SourceBuf;
    use crate::player::settings::{Phase, PlayerSettings};

    /// A dense, hot 20 s at 44.1 kHz, band-limited the way music is: a bass
    /// line and bursts of a square-ish 3.15 kHz (harmonics to 16 kHz) whose
    /// peaks go over the ceiling all through the bursts.
    fn hot_source() -> SourceBuf {
        let rate = 44_100u32;
        let n = 20 * rate as usize;
        let mut l = vec![0.0f64; n];
        let mut r = vec![0.0f64; n];
        let w = 2.0 * std::f64::consts::PI;
        for i in 0..n {
            let t = i as f64 / rate as f64;
            let burst = if (t * 4.0).fract() < 0.3 { 1.0 } else { 0.0 };
            let sq: f64 = [1.0f64, 3.0, 5.0].iter().map(|&h| (w * 3_150.0 * h * t).sin() / h).sum::<f64>() * 0.6 * burst;
            let bass = 0.5 * (w * 55.0 * t).sin();
            l[i] = bass + sq;
            r[i] = bass - 0.7 * sq;
        }
        SourceBuf { l, r, rate }
    }

    /// The probe (5k taps at FS×2) against a 1M render at FS×8 — the smallest
    /// filter of the ladder: what is left between them is the filter length,
    /// the rate, the missing subsonic guard and the piece seams. The peak
    /// must agree to a few hundredths of a dB and the limiter's verdict
    /// exactly.
    #[test]
    fn the_probe_finds_the_renders_peak_and_verdict() {
        if find_precomputed_filter(5_000, 44_100, 88_200, "linear_phase").is_none()
            || find_precomputed_filter(1_000_000, 44_100, 352_800, "linear_phase").is_none()
        {
            println!("5k / 1M filters not found — skip");
            return;
        }
        let src = Arc::new(hot_source());
        let dir = tempfile::tempdir().unwrap();
        let res = Resources::new(dir.path().to_path_buf());
        for phase in [Phase::Linear, Phase::Tfs] {
            let v = Arc::new(Variant {
                stream: None,
                key: format!("probe-test|{phase:?}"),
                src: src.clone(),
                out_rate: 352_800,
                l: 8,
                tp_target_dbtp: -0.5,
                tp_pred_lin: true_peak::measure_true_peak(&src.l, &src.r),
                lim_local: true,
                tokens: vec![],
                notes: vec![],
                stages: vec![],
                quick: false,
                direct: false,
                source_id: String::new(),
                dsd: None,
            });
            let s = PlayerSettings { taps: 1_000_000, phase, subsonic_hz: 0, ..PlayerSettings::default() };
            let target = 10f64.powf(-0.5 / 20.0);
            let p = output_peak(&res, "t", &v, &s, false, target).expect("the probe runs");
            // The render the converter would measure: no limiter, gain undone.
            let probe_s = PlayerSettings { isp: false, ..s.clone() };
            let mut c = build_chain(&res, 1, "t", &v, &probe_s, 0, None, None, 0).unwrap();
            let n = src.l.len() * 8;
            let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
            let mut at = 0;
            while at < n {
                let e = (at + 65_536).min(n);
                c.stage.read(&mut l[at..e], &mut r[at..e]);
                at = e;
            }
            for x in l.iter_mut().chain(r.iter_mut()) {
                *x /= c.gain;
            }
            let tp = true_peak::measure_true_peak(&l, &r);
            let rep = isp::limit_output(&mut l, &mut r, target, 352_800);
            let local = rep.map_or(true, |r| r.fell_back.is_none());
            let d = 20.0 * (p.tp_lin / tp).log10();
            assert!(d.abs() < 0.05, "{phase:?}: probe {:.3} dB off the render", d);
            assert_eq!(p.local, local, "{phase:?}: the limiter's verdict");
            // And it is cached: the second call is the same answer.
            let again = output_peak(&res, "t", &v, &s, false, target).unwrap();
            assert_eq!(again.tp_lin, p.tp_lin);
        }
    }

    /// Without Hybrid-Phase, HP's level rule changes nothing: the probe finds
    /// the same peak asked with or without HP, the chain takes the gain the
    /// rule gives it, and no limiter holds anything ("HP-L").
    #[test]
    fn a_chain_without_hp_keeps_its_probe_gain_and_stages() {
        if find_precomputed_filter(super::PROBE_TAPS, 44_100, 88_200, "linear_phase").is_none()
            || find_precomputed_filter(super::PROBE_TAPS, 44_100, 88_200, "minimum_phase").is_none()
            || find_precomputed_filter(1_000_000, 44_100, 352_800, "linear_phase").is_none()
            || find_precomputed_filter(1_000_000, 44_100, 352_800, "minimum_phase").is_none()
        {
            println!("5k / 1M filters not found — skip");
            return;
        }
        let src = Arc::new(hot_source());
        for phase in [Phase::Linear, Phase::Minimum] {
            let v = Arc::new(Variant {
                stream: None,
                key: format!("no-hp|{phase:?}"),
                src: src.clone(),
                out_rate: 352_800,
                l: 8,
                tp_target_dbtp: -0.5,
                tp_pred_lin: true_peak::measure_true_peak(&src.l, &src.r),
                lim_local: true,
                tokens: vec![],
                notes: vec![],
                stages: vec![],
                quick: false,
                direct: false,
                source_id: String::new(),
                dsd: None,
            });
            let s = PlayerSettings { taps: 1_000_000, phase, subsonic_hz: 0, isp: false, ..PlayerSettings::default() };
            let target = super::ceiling_lin(&v, &s);
            let probe = |hp_on: bool| {
                let dir = tempfile::tempdir().unwrap();
                let res = Resources::new(dir.path().to_path_buf());
                output_peak(&res, "t", &v, &s, hp_on, target).expect("the probe runs")
            };
            let (with_hp, without) = (probe(true), probe(false));
            assert_eq!(with_hp.tp_lin.to_bits(), without.tp_lin.to_bits(), "{phase:?}: probe peak");
            assert_eq!(with_hp.local, without.local, "{phase:?}: probe verdict");
            let dir = tempfile::tempdir().unwrap();
            let res = Resources::new(dir.path().to_path_buf());
            let c = build_chain(&res, 1, "t", &v, &s, 0, None, None, 0).unwrap();
            assert!(!c.tokens.iter().any(|t| t == "HP-L" || t == "ISP-L"), "{phase:?}: {:?}", c.tokens);
            let want = super::level_gain(without.tp_lin, without.local, super::ceiling_db(&v, &s), false);
            assert_eq!(c.gain.to_bits(), want.to_bits(), "{phase:?}: gain");
        }
    }

    /// Probed behind the music (the caller's mark), the probe waits between
    /// its reads while a seek goes on, and finds what it finds without
    /// waiting, to the bit.
    #[test]
    fn the_probe_that_gives_way_to_a_seek_finds_the_same_peak() {
        use std::time::{Duration, Instant};
        if find_precomputed_filter(super::PROBE_TAPS, 44_100, 88_200, "linear_phase").is_none() {
            println!("5k filter not found — skip");
            return;
        }
        let src = Arc::new(hot_source());
        let v = Arc::new(Variant {
            stream: None,
            key: "probe-way".into(),
            src: src.clone(),
            out_rate: 352_800,
            l: 8,
            tp_target_dbtp: -0.5,
            tp_pred_lin: true_peak::measure_true_peak(&src.l, &src.r),
            lim_local: true,
            tokens: vec![],
            notes: vec![],
            stages: vec![],
            quick: false,
            direct: false,
            source_id: String::new(),
            dsd: None,
        });
        let s = PlayerSettings { taps: 1_000_000, phase: Phase::Linear, subsonic_hz: 0, ..PlayerSettings::default() };
        let target = 10f64.powf(-0.5 / 20.0);
        let probe = || {
            let dir = tempfile::tempdir().unwrap();
            let res = Resources::new(dir.path().to_path_buf());
            output_peak(&res, "t", &v, &s, false, target).expect("the probe runs")
        };
        let want = probe();
        let seek = super::super::foreground::begin();
        let heard = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            drop(seek);
        });
        let t0 = Instant::now();
        let got = {
            let _way = super::super::foreground::give_way_here();
            probe()
        };
        heard.join().unwrap();
        assert!(t0.elapsed() >= Duration::from_millis(70), "it went on during the seek: {:?}", t0.elapsed());
        assert_eq!(got.tp_lin.to_bits(), want.tp_lin.to_bits());
        assert_eq!(got.local, want.local);
    }
}

#[cfg(test)]
mod stream_variant_tests {
    use std::path::Path;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    use std::sync::Mutex;

    use super::{ceiling_lin, completed, frames, input_of, output_peak, peak_overs, prepare_full_variant, prepare_variant, source_of, source_peak, src_pending, Resources, Variant, PROBE_TAPS};
    use crate::player::convolver::Input;
    use crate::player::settings::PlayerSettings;

    fn write_wav16(path: &Path, rate: u32, l: &[f64], r: &[f64]) {
        let data = (l.len() * 4) as u32;
        let mut b = Vec::with_capacity(44 + data as usize);
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        for v in [16u32.to_le_bytes().to_vec(), 1u16.to_le_bytes().to_vec(), 2u16.to_le_bytes().to_vec(),
                  rate.to_le_bytes().to_vec(), (rate * 4).to_le_bytes().to_vec(), 4u16.to_le_bytes().to_vec(),
                  16u16.to_le_bytes().to_vec()] {
            b.extend_from_slice(&v);
        }
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data.to_le_bytes());
        for i in 0..l.len() {
            for v in [l[i], r[i]] {
                b.extend_from_slice(&((v * 32768.0).round().clamp(-32768.0, 32767.0) as i16).to_le_bytes());
            }
        }
        std::fs::write(path, b).expect("write the test file");
    }

    /// Instant start's first variant streams the stages a stream can run:
    /// its chains read the stream, and once the stream is through, the
    /// variant it becomes holds the full variant's source to the bit — the
    /// track as the whole-track stages left it is not kept beside it.
    #[test]
    fn the_first_variant_streams_into_the_full_variants_source() {
        let rate = 44_100u32;
        let n = 4 * rate as usize;
        let tone = |i: usize, f: f64, a: f64| a * (2.0 * std::f64::consts::PI * f * i as f64 / rate as f64).sin();
        let mut l: Vec<f64> = (0..n).map(|i| tone(i, 440.0, 0.3) + tone(i, 4.0, 0.05) + 0.01).collect();
        let r: Vec<f64> = (0..n).map(|i| tone(i, 330.0, 0.3) - 0.008).collect();
        // A clipped stretch for declip, overs for the repair.
        for (i, x) in l.iter_mut().enumerate().take(150_000).skip(120_000) {
            *x = tone(i, 220.0, 1.4).clamp(-0.85, 0.85);
        }
        for k in 0..8 {
            l[60_000 + k] = if k % 2 == 0 { 0.68 } else { -0.68 };
        }
        let path = std::env::temp_dir().join(format!("aura-stream-variant-{}.wav", std::process::id()));
        write_wav16(&path, rate, &l, &r);
        let s = PlayerSettings {
            iir_dc_blocking: false,
            declip: true,
            isp: true,
            subsonic_hz: 15,
            apodizing: 2,
            adaptive_apodizer: false,
            adaptive_headroom: false,
            fs_multiplier: 2,
            ..PlayerSettings::default()
        };
        let cancel = AtomicBool::new(false);
        let first = Arc::new(prepare_variant(&path, &s, true, &cancel).expect("the first variant"));
        let full = prepare_variant(&path, &s, false, &cancel).expect("the full variant");
        let ss = first.stream.clone().expect("Instant start's first variant streams");
        assert!(first.quick && !first.direct);
        assert_eq!((first.out_rate, first.l), (full.out_rate, full.l));
        assert_eq!(first.tokens, ["DC", "ISP", "SUB15", "Apod-M"], "tokens {:?}", first.tokens);
        assert!(matches!(input_of(&first), Input::Grow(_)), "its chains read the stream");
        ss.grow.ensure(i64::MAX);
        let done = completed(&first).expect("the stream is through");
        assert!(done.src.l.iter().zip(&full.src.l).chain(done.src.r.iter().zip(&full.src.r)).all(|(a, b)| a.to_bits() == b.to_bits())
            && done.src.len() == full.src.len(), "the stream's output is the full variant's source");
        assert_eq!(done.tp_target_dbtp, full.tp_target_dbtp);
        assert!(Arc::ptr_eq(&done.src, &ss.grow.complete().unwrap()), "the stream's own buffer, not a copy");
        let _ = std::fs::remove_file(&path);
    }

    fn same_variant(what: &str, got: &Variant, want: &Variant) {
        let bits = |a: &[f64], b: &[f64]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits());
        assert!(bits(&got.src.l, &want.src.l) && bits(&got.src.r, &want.src.r) && got.src.rate == want.src.rate,
            "{what}: the source differs from prepare_audio_phase's");
        assert_eq!((&got.key, got.out_rate, got.l), (&want.key, want.out_rate, want.l), "{what}");
        assert_eq!(got.tokens, want.tokens, "{what}: tokens");
        assert_eq!(got.notes, want.notes, "{what}: notes");
        assert_eq!(got.stages, want.stages, "{what}: rows");
        assert_eq!(got.tp_target_dbtp.to_bits(), want.tp_target_dbtp.to_bits(), "{what}: ceiling");
        assert_eq!(got.tp_pred_lin.to_bits(), want.tp_pred_lin.to_bits(), "{what}: the source's true peak");
        assert_eq!(got.lim_local, want.lim_local, "{what}: the limiter's decision");
        assert!(!got.quick && !got.direct && got.stream.is_none(), "{what}: a full variant");
    }

    /// The full variant made from a stream — one of its own (Instant start
    /// off, the prewarm) or the first variant's (Instant start on) — is the
    /// one `prepare_audio_phase` makes: the source to the bit, its tokens,
    /// notes and rows, the ceiling, the source's own true peak and the
    /// limiter's decision. With the Adaptive Apodizer on too: on a track it
    /// declines (the static preset, which the stream ran, stays) and on one
    /// it treats (its filter on what reaches the static preset, which the
    /// stream copies aside). Made from the first variant's stream with nothing
    /// after it, it holds that stream's own buffer — no second copy.
    #[test]
    fn the_full_variant_made_from_the_stream_is_prepare_audio_phases() {
        let rate = 44_100u32;
        let n = 4 * rate as usize;
        let tone = |i: usize, f: f64, a: f64| a * (2.0 * std::f64::consts::PI * f * i as f64 / rate as f64).sin();
        let mut l: Vec<f64> = (0..n).map(|i| tone(i, 440.0, 0.3) + tone(i, 4.0, 0.05) + 0.01).collect();
        let r: Vec<f64> = (0..n).map(|i| tone(i, 330.0, 0.3) - 0.008).collect();
        for (i, x) in l.iter_mut().enumerate().take(150_000).skip(120_000) {
            *x = tone(i, 220.0, 1.4).clamp(-0.85, 0.85);
        }
        for k in 0..8 {
            l[60_000 + k] = if k % 2 == 0 { 0.68 } else { -0.68 };
        }
        let dir = std::env::temp_dir();
        let tones = dir.join(format!("aura-full-from-stream-{}.wav", std::process::id()));
        write_wav16(&tones, rate, &l, &r);
        // A track the Adaptive Apodizer treats.
        let ring = crate::audio::converter::apodize::aa_treated_fixture(6);
        let ringing = dir.join(format!("aura-full-from-stream-aa-{}.wav", std::process::id()));
        write_wav16(&ringing, rate, &ring, &ring);
        let rack = |iir: bool, declip: bool, isp: bool, sub: u32, apod: u32, aa: bool| PlayerSettings {
            iir_dc_blocking: iir,
            declip,
            isp,
            subsonic_hz: sub,
            apodizing: apod,
            adaptive_apodizer: aa,
            adaptive_headroom: true,
            headroom_db: -3.0,
            fs_multiplier: 2,
            use_gpu: false,
            ..PlayerSettings::default()
        };
        let cancel = AtomicBool::new(false);
        for (path, s) in [
            (&tones, rack(false, true, true, 15, 2, false)),
            (&tones, rack(true, false, false, 20, 0, true)),
            (&tones, rack(false, true, true, 15, 3, true)),
            (&ringing, rack(false, false, true, 15, 2, true)),
            (&ringing, rack(true, false, true, 0, 0, true)),
        ] {
            let what = format!("{} {}", path.file_name().unwrap().to_string_lossy(), s.source_key());
            let want = prepare_variant(path, &s, false, &cancel).expect("the full variant");
            let own = prepare_full_variant(path, &s, &cancel, None, true, None).expect("from a stream of its own");
            same_variant(&format!("{what}, its own stream"), &own, &want);
            let first = prepare_variant(path, &s, true, &cancel).expect("the first variant");
            let ss = first.stream.clone().expect("it streams");
            let made = prepare_full_variant(path, &s, &cancel, Some(ss.clone()), true, None).expect("from the first variant's");
            same_variant(&format!("{what}, the first variant's stream"), &made, &want);
            if !made.tokens.iter().any(|t| t == "AA") {
                assert!(Arc::ptr_eq(&made.src, &ss.grow.complete().unwrap()), "{what}: the stream's own buffer, not a copy");
            }
            if path == &ringing {
                assert!(want.tokens.iter().any(|t| t == "AA"), "{what}: the fixture is treated, {:?}", want.tokens);
            }
        }
        let _ = std::fs::remove_file(&tones);
        let _ = std::fs::remove_file(&ringing);
    }

    /// A first variant `got` is `want`: its source (the head's result), its
    /// level, its texts and the stream it grows, to the bit.
    fn same_first(what: &str, got: &Variant, want: &Variant) {
        let bits = |a: &[f64], b: &[f64]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits());
        // Streamed while it is decoded: the head's result is the decode's.
        let src = source_of(got).expect("the whole source");
        assert!(bits(&src.l, &want.src.l) && bits(&src.r, &want.src.r), "{what}: the head's result differs");
        assert_eq!(frames(got), want.src.len(), "{what}: frames");
        assert_eq!((&got.key, got.out_rate, got.l, got.quick), (&want.key, want.out_rate, want.l, want.quick), "{what}");
        assert_eq!((&got.tokens, &got.notes, &got.stages), (&want.tokens, &want.notes, &want.stages), "{what}: texts");
        assert_eq!(got.tp_target_dbtp.to_bits(), want.tp_target_dbtp.to_bits(), "{what}: ceiling");
        assert_eq!(got.tp_pred_lin.to_bits(), want.tp_pred_lin.to_bits(), "{what}: the source's true peak");
        assert_eq!(got.lim_local, want.lim_local, "{what}: the limiter's decision");
        let grown = |v: &Variant| {
            let ss = v.stream.clone().expect("it streams");
            ss.grow.wait_done(&AtomicBool::new(false));
            completed(v).expect("the stream is through").src
        };
        let (g, w) = (grown(got), grown(want));
        assert!(bits(&g.l, &w.l) && bits(&g.r, &w.r), "{what}: the stream's output differs");
    }

    /// A track started again from its analysis record starts as it did
    /// computed: the first variant — the head's result, its level, its rows
    /// and the stream it grows — and the full variant, to the bit; a clipped
    /// track and a clean one, under racks with each switch the head reads.
    #[test]
    fn the_pre_analysis_says_nothing_to_the_converter() {
        use super::super::analysis_cache;
        use std::cell::RefCell;
        use std::rc::Rc;
        let dir = std::env::temp_dir().join(format!("aura-pre-quiet-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (l, r) = analysis_cache::tests::fixture(true);
        let path = dir.join("clipped.wav");
        write_wav16(&path, 44_100, &l, &r);
        let s = PlayerSettings { declip: true, isp: true, use_gpu: false, ..PlayerSettings::default() };
        let run = |quiet: bool, records: &str| {
            let heard = Rc::new(RefCell::new(Vec::<String>::new()));
            let h = heard.clone();
            let cancel = AtomicBool::new(false);
            let got = analysis_cache::with_dir(&dir.join(records), || {
                crate::audio::converter::decode::with_step_listener(
                    move |line| h.borrow_mut().push(line.to_string()),
                    || {
                        let go = || crate::player::chain::analyse_ahead(&path, &s, &cancel);
                        if quiet { crate::audio::logging::quietly(go) } else { go() }
                    },
                )
            });
            assert!(matches!(got, Ok(analysis_cache::Ahead::Analysed)), "analysed");
            let lines = heard.borrow().clone();
            lines
        };
        assert!(!run(false, "loud").is_empty(), "the converter's steps set status lines");
        assert_eq!(run(true, "quiet"), Vec::<String>::new(), "quietly: no status line reaches the page");
        assert!(!crate::audio::logging::is_quiet(), "quiet ends with its work");
        // The worker runs every analysis quietly.
        let worker = include_str!("analysis_cache.rs");
        assert!(worker.contains("logging::quietly(|| analyse(&path, &s, &STOP))"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_remembered_analysis_starts_the_same_track() {
        use super::super::analysis_cache;
        let rate = 44_100u32;
        let dir = std::env::temp_dir().join(format!("aura-remembered-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let records = dir.join("analysis");
        let rack = |iir: bool, declip: bool, isp: bool, ahr: bool, aa: bool| PlayerSettings {
            iir_dc_blocking: iir,
            declip,
            isp,
            subsonic_hz: 15,
            apodizing: 2,
            adaptive_apodizer: aa,
            adaptive_headroom: ahr,
            headroom_db: -3.0,
            fs_multiplier: 2,
            use_gpu: false,
            ..PlayerSettings::default()
        };
        for clipped in [true, false] {
            let (l, r) = analysis_cache::tests::fixture(clipped);
            let path = dir.join(format!("track-{}.wav", clipped));
            write_wav16(&path, rate, &l, &r);
            for s in [rack(false, true, true, true, false), rack(true, true, false, false, true), rack(false, false, true, true, true)] {
                let what = format!("clipped {} {}", clipped, s.source_key());
                let cancel = AtomicBool::new(false);
                let plain_first = prepare_variant(&path, &s, true, &cancel).expect("the first variant");
                let plain_full = prepare_full_variant(&path, &s, &cancel, None, true, None).expect("the full variant");
                let (miss, hit, full, hits) = analysis_cache::with_dir(&records, || {
                    let h0 = analysis_cache::hits();
                    let miss = prepare_variant(&path, &s, true, &cancel).expect("computed");
                    let hit = prepare_variant(&path, &s, true, &cancel).expect("remembered");
                    let full = prepare_full_variant(&path, &s, &cancel, None, true, None).expect("remembered, full");
                    (miss, hit, full, analysis_cache::hits() - h0)
                });
                // The second start streams the track while it is decoded (the
                // record holds all it reads); the full variant on a stream of
                // its own takes the head from the record.
                assert_eq!(hits, 1, "{what}: the full variant takes the record");
                assert!(!src_pending(&miss) && src_pending(&hit), "{what}: the second start streamed as decoded");
                same_first(&format!("{what}, computed"), &miss, &plain_first);
                same_first(&format!("{what}, streamed as decoded"), &hit, &plain_first);
                same_variant(&format!("{what}, remembered"), &full, &plain_full);
                let want = peak_overs(&plain_first.src);
                let (got, kept) = analysis_cache::with_dir(&records, || (source_peak(&hit), source_peak(&miss)));
                assert_eq!((got.0.to_bits(), got.1), (want.0.to_bits(), want.1), "{what}: the peak from the record");
                assert_eq!((kept.0.to_bits(), kept.1), (want.0.to_bits(), want.1), "{what}: the peak scanned");
                assert_eq!(analysis_cache::peak_overs(&plain_first.src.l, &plain_first.src.r), want, "{what}: side by side");
                let full = analysis_cache::with_dir(&records, || prepare_full_variant(&path, &s, &cancel, hit.stream.clone(), true, None))
                    .expect("the full variant from it");
                same_variant(&format!("{what}, full from the stream as decoded"), &full, &plain_full);
                if clipped && s.declip && !s.iir_dc_blocking {
                    assert!(hit.tokens.iter().any(|t| t == "DC"), "{what}: declip ran, {:?}", hit.tokens);
                }
            }
            // The file touched: its record is not the file's any more.
            let s = rack(false, true, true, true, false);
            let cancel = AtomicBool::new(false);
            std::fs::File::options().write(true).open(&path).unwrap()
                .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5)).unwrap();
            let hits = analysis_cache::with_dir(&records, || {
                let h0 = analysis_cache::hits();
                prepare_variant(&path, &s, true, &cancel).expect("computed again");
                analysis_cache::hits() - h0
            });
            assert_eq!(hits, 0, "a changed file misses");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The chains on a remembered first variant play what they play on the
    /// computed one, Single and Multi, from the start and from a seek: the
    /// quick level's clip rail from the record too.
    ///     AURA_FILTER_DIR=<blobs> cargo test --profile fast --bins a_remembered_analysis_plays_the_same_chain -- --ignored
    #[test]
    #[ignore]
    fn a_remembered_analysis_plays_the_same_chain() {
        use super::super::analysis_cache;
        use super::super::settings::Upsampler;
        let rate = 44_100u32;
        let dir = std::env::temp_dir().join(format!("aura-remembered-chain-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let records = dir.join("analysis");
        for clipped in [true, false] {
            let (l, r) = analysis_cache::tests::fixture(clipped);
            let path = dir.join(format!("track-{}.wav", clipped));
            write_wav16(&path, rate, &l, &r);
            for (up, phase) in [(Upsampler::Single, crate::player::settings::Phase::Linear), (Upsampler::Multi, crate::player::settings::Phase::Linear), (Upsampler::Multi, crate::player::settings::Phase::Minimum)] {
                let s = PlayerSettings {
                    taps: 1_000_000,
                    fs_multiplier: 2,
                    phase,
                    upsampler: Some(up),
                    use_gpu: false,
                    declip: true,
                    ..PlayerSettings::default()
                };
                let cancel = AtomicBool::new(false);
                let plain = Arc::new(prepare_variant(&path, &s, true, &cancel).expect("computed"));
                let (miss, hit, fast) = analysis_cache::with_dir(&records, || {
                    let miss = Arc::new(prepare_variant(&path, &s, true, &cancel).expect("computed"));
                    let hit = Arc::new(prepare_variant(&path, &s, true, &cancel).expect("remembered"));
                    let fast = Arc::new(prepare_variant(&path, &s, true, &cancel).expect("streamed as decoded"));
                    (miss, hit, fast)
                });
                assert!(src_pending(&fast), "streamed while it is decoded");
                for start in [0u64, 2 * plain.out_rate as u64] {
                    let play = |v: &Arc<Variant>| {
                        let res = Resources::new(dir.join("cache"));
                        let mut c = analysis_cache::with_dir(&records, || crate::player::chain::build_chain(&res, 1, "t", v, &s, start, None, None, 0))
                            .expect("chain");
                        let (mut bl, mut br) = (vec![0.0; 8192], vec![0.0; 8192]);
                        let mut out = Vec::new();
                        for _ in 0..6 {
                            let n = c.stage.read(&mut bl, &mut br);
                            out.extend(bl[..n].iter().chain(br[..n].iter()).map(|x| x.to_bits()));
                        }
                        out
                    };
                    let want = play(&plain);
                    assert!(want.iter().any(|&b| f64::from_bits(b) != 0.0), "the chain plays something");
                    assert_eq!(play(&miss), want, "{:?} {:?} clipped {} from {}: computed", up, phase, clipped, start);
                    assert_eq!(play(&hit), want, "{:?} {:?} clipped {} from {}: remembered", up, phase, clipped, start);
                    // A fresh one each time: its decode still going as the chain starts.
                    let fresh = analysis_cache::with_dir(&records, || Arc::new(prepare_variant(&path, &s, true, &cancel).expect("streamed as decoded")));
                    assert!(src_pending(&fresh));
                    assert_eq!(play(&fresh), want, "{:?} {:?} clipped {} from {}: streamed as decoded", up, phase, clipped, start);
                    assert_eq!(play(&fast), want, "{:?} {:?} clipped {} from {}: streamed as decoded, later", up, phase, clipped, start);
                }
                println!("same chain: {:?} {:?} clipped {}", up, phase, clipped);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Instant start off probes the full variant's output while its stream
    /// runs: the probe's variant reads the stream as it grows, and what it
    /// finds is what the probe finds on the finished variant.
    #[test]
    fn the_full_variant_is_probed_on_its_stream_as_it_grows() {
        let rate = 44_100u32;
        let n = 3 * rate as usize;
        let tone = |i: usize, f: f64, a: f64| a * (2.0 * std::f64::consts::PI * f * i as f64 / rate as f64).sin();
        let l: Vec<f64> = (0..n).map(|i| tone(i, 440.0, 0.9) + tone(i, 13_000.0, 0.1)).collect();
        let r: Vec<f64> = (0..n).map(|i| tone(i, 330.0, 0.95)).collect();
        let path = std::env::temp_dir().join(format!("aura-probe-on-stream-{}.wav", std::process::id()));
        write_wav16(&path, rate, &l, &r);
        let s = PlayerSettings { isp: true, subsonic_hz: 15, apodizing: 2, adaptive_apodizer: false, fs_multiplier: 2, use_gpu: false, ..PlayerSettings::default() };
        let cancel = AtomicBool::new(false);
        let dir = tempfile::tempdir().unwrap();
        let probed = Mutex::new(None);
        let res = Resources::new(dir.path().join("a"));
        let tk = "probe-on-stream";
        let probe = |v: &Variant| {
            assert!(matches!(input_of(v), Input::Grow(_)), "the probe reads the stream");
            *probed.lock().unwrap() = Some(output_peak(&res, tk, v, &s, false, ceiling_lin(v, &s)));
        };
        let full = prepare_full_variant(&path, &s, &cancel, None, true, Some(&probe)).expect("the full variant");
        let early = probed.lock().unwrap().take().expect("the probe ran while the stream did");
        // The same probe on the finished variant, from scratch.
        let fresh = Resources::new(dir.path().join("b"));
        let late = output_peak(&fresh, tk, &full, &s, false, ceiling_lin(&full, &s));
        let _ = std::fs::remove_file(&path);
        let filter = crate::audio::converter::dsp::filter::find_precomputed_filter(PROBE_TAPS, rate, 2 * rate, "linear_phase");
        match (early, late) {
            (Some(a), Some(b)) => assert!(a.tp_lin.to_bits() == b.tp_lin.to_bits() && a.local == b.local,
                "on the stream {:?}, on the finished variant {:?}", (a.tp_lin, a.local), (b.tp_lin, b.local)),
            (None, None) => assert!(filter.is_none(), "the probe's filter is there, yet neither probe ran"),
            (a, b) => panic!("one probe ran, the other did not: {:?} {:?}", a.map(|p| p.tp_lin), b.map(|p| p.tp_lin)),
        }
    }
}

#[cfg(test)]
mod bank_cache_tests {
    use std::sync::Arc;

    use super::Resources;
    use crate::player::convolver::Alignment;

    /// A bank asked for while it is being built is waited for, not built a
    /// second time: the pair's minimum-phase bank ordered ahead and the chain
    /// asking for it meanwhile get one and the same bank, kept once.
    #[test]
    fn a_bank_asked_for_while_it_is_built_is_built_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        // A filter long enough for four asks to overlap its build, as a .npy.
        let n = 1usize << 18;
        let mut x = 1u32;
        let taps: Vec<f64> = (0..n)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (x >> 8) as f64 / (1u64 << 24) as f64 * 1e-3
            })
            .collect();
        let mut h = format!("{{'descr': '<f8', 'fortran_order': False, 'shape': ({},), }}", n).into_bytes();
        while (10 + h.len() + 1) % 64 != 0 {
            h.push(b' ');
        }
        h.push(b'\n');
        let mut b = b"\x93NUMPY\x01\x00".to_vec();
        b.extend_from_slice(&(h.len() as u16).to_le_bytes());
        b.extend_from_slice(&h);
        for t in &taps {
            b.extend_from_slice(&t.to_le_bytes());
        }
        let path = dir.path().join("pair-min.npy");
        std::fs::write(&path, b).expect("write the filter");
        let res = Resources::new(dir.path().join("cache"));
        let p = path.to_string_lossy().to_string();
        let banks: Vec<Arc<super::Bank>> = std::thread::scope(|sc| {
            let asks: Vec<_> = (0..4).map(|_| sc.spawn(|| res.bank(&p, 2, Alignment::BandWeighted, 88_200).expect("the bank"))).collect();
            asks.into_iter().map(|a| a.join().unwrap()).collect()
        });
        assert!(banks.iter().all(|b| Arc::ptr_eq(b, &banks[0])), "one bank for all four");
        assert_eq!(res.banks.lock().unwrap().len(), 1, "kept once");
    }

    /// A filter of `n` taps of noise (seed `seed`) written as a .npy file.
    fn npy(path: &std::path::Path, n: usize, seed: u32) -> String {
        let mut x = seed;
        let mut h = format!("{{'descr': '<f8', 'fortran_order': False, 'shape': ({},), }}", n).into_bytes();
        while (10 + h.len() + 1) % 64 != 0 {
            h.push(b' ');
        }
        h.push(b'\n');
        let mut b = b"\x93NUMPY\x01\x00".to_vec();
        b.extend_from_slice(&(h.len() as u16).to_le_bytes());
        b.extend_from_slice(&h);
        for _ in 0..n {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            b.extend_from_slice(&((x >> 8) as f64 / (1u64 << 24) as f64 * 1e-3).to_le_bytes());
        }
        std::fs::write(path, b).expect("write the filter");
        path.to_string_lossy().to_string()
    }

    /// What a CPU chain on `bank` plays from the start of a stretch of noise,
    /// as bits.
    fn played(bank: Arc<super::Bank>) -> Vec<u64> {
        let mut x = 11u32;
        let mut noise = || {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (x >> 8) as f64 / (1u64 << 24) as f64 - 0.5
        };
        let l: Vec<f64> = (0..44_100).map(|_| noise()).collect();
        let r: Vec<f64> = (0..44_100).map(|_| noise()).collect();
        let src = Arc::new(crate::player::convolver::SourceBuf { l, r, rate: 44_100 });
        let (mut st, _) = super::make_conv_stage(bank, crate::player::convolver::Input::File(src), 0, None, None);
        let (mut ol, mut or_) = (vec![0.0; 8_192], vec![0.0; 8_192]);
        let mut out = Vec::new();
        for _ in 0..4 {
            st.read(&mut ol, &mut or_);
            out.extend(ol.iter().chain(or_.iter()).map(|v| v.to_bits()));
        }
        out
    }

    /// A Hybrid-Phase pair's two banks are built side by side — on two
    /// threads — and each is the bank built alone: a chain on it plays the
    /// same samples to the bit. Each is kept once, and asked for again comes
    /// from the cache. (Whether the two builds also overlap in time is the
    /// scheduler's: on a busy 4-core CI runner the linear one, a few
    /// milliseconds here, was done before the other thread got a core.)
    #[test]
    fn a_pairs_two_banks_are_built_side_by_side() {
        let dir = tempfile::tempdir().expect("tempdir");
        let lin = npy(&dir.path().join("pair-lin.npy"), 1 << 18, 3);
        let min = npy(&dir.path().join("pair-min.npy"), 1 << 18, 5);
        let res = Resources::new(dir.path().join("cache"));
        let (a, b) = res.pair_banks(&lin, Alignment::Linear, &min, 2, 88_200).expect("the pair");
        let spans: Vec<_> =
            super::PAIR_BUILDS.lock().unwrap().iter().filter(|s| s.0 == lin || s.0 == min).cloned().collect();
        assert_eq!(spans.len(), 2, "one build each");
        assert_ne!(spans[0].3, spans[1].3, "the two built on two threads: {:?}", spans);
        assert_eq!(res.banks.lock().unwrap().len(), 2, "each kept once");
        let (a2, b2) = res.pair_banks(&lin, Alignment::Linear, &min, 2, 88_200).expect("from the cache");
        assert!(Arc::ptr_eq(&a, &a2) && Arc::ptr_eq(&b, &b2), "asked again: the same banks");
        // A stream's own linear filter looks ahead less: its branch is lined
        // up as asked, a bank of its own; the minimum-phase one is the same.
        let (c, b3) = res.pair_banks(&lin, Alignment::LookAhead(1_234), &min, 2, 88_200).expect("lined up otherwise");
        assert_eq!((a.delay, c.delay), ((1usize << 18) / 2 - 1, 1_234));
        assert!(!Arc::ptr_eq(&a, &c) && Arc::ptr_eq(&b, &b3));
        let alone_a = Arc::new(super::Bank::load(&lin, 2, Alignment::Linear, 88_200).expect("alone"));
        let alone_b = Arc::new(super::Bank::load(&min, 2, Alignment::BandWeighted, 88_200).expect("alone"));
        assert!(played(a) == played(alone_a), "the linear bank plays as the one built alone");
        assert!(played(b) == played(alone_b), "the minimum-phase bank plays as the one built alone");
    }

    /// The warm-up builds the banks a start asks for, under its keys: after
    /// `warm_rack` a Hybrid-Phase 30M ×4 rack's pair comes from the cache (the
    /// same banks), a linear rack's stage 0 too; Single and TFS build nothing.
    /// AURA_FILTER_DIR names the blobs.
    ///     cargo test --profile fast --bins warm_rack_builds -- --ignored --nocapture
    #[test]
    #[ignore]
    fn warm_rack_builds_what_a_start_asks_for() {
        use crate::audio::converter::dsp::filter::find_precomputed_filter;
        use crate::player::chain::multistage_for;
        use crate::player::settings::{Phase, PlayerSettings};
        use std::path::Path;
        let dir = tempfile::tempdir().expect("tempdir");
        let res = Resources::new(dir.path().join("cache"));
        let s = PlayerSettings { taps: 30_000_000, fs_multiplier: 4, phase: Phase::Hybrid, ..PlayerSettings::default() };
        let (src, rate) = (44_100u32, 176_400u32);
        let chain = multistage_for(&s, src, 4, false).expect("multistage (the default)");
        let lin = find_precomputed_filter(s.taps, src, rate, "linear_phase").expect("the blob (AURA_FILTER_DIR)");
        let min = find_precomputed_filter(s.taps, src, rate, "minimum_phase").expect("the blob");
        let t = std::time::Instant::now();
        assert!(res.warm_rack(&s, src));
        println!("[warm] 30M ×4 pair built ahead in {:.2} s", t.elapsed().as_secs_f64());
        let a = res.peek_stage0(Path::new(&lin), 4, Alignment::Linear, rate).expect("linear stage 0 cached");
        let b = res.peek_stage0(Path::new(&min), 4, Alignment::BandWeighted, rate).expect("minimum stage 0 cached");
        let t = std::time::Instant::now();
        let (a2, b2) = res.pair_stage0(&lin, Alignment::Linear, &min, 4, rate, chain).expect("the pair");
        assert!(Arc::ptr_eq(&a, &a2) && Arc::ptr_eq(&b, &b2), "the start takes the banks built ahead");
        assert!(t.elapsed().as_millis() < 50, "from the cache");
        let lin_rack = PlayerSettings { phase: Phase::Linear, ..s.clone() };
        assert!(res.warm_rack(&lin_rack, src));
        let single = PlayerSettings { upsampler: Some(crate::player::settings::Upsampler::Single), ..s.clone() };
        assert!(!res.warm_rack(&single, src), "Single is not built ahead");
        assert!(!res.warm_rack(&PlayerSettings { phase: Phase::Tfs, ..s }, src));
    }

    /// A multistage Hybrid-Phase pair (`pair_stage0`): two stage 0s, each
    /// with today's own trim (linear (N − 1)/2, minimum the band-weighted
    /// delay), built side by side under stage-0 keys of their own — never a
    /// whole bank's — found by `peek_stage0` for `plays_pair`, and asked for
    /// again from the cache.
    #[test]
    fn a_multistage_pairs_two_stage_0s_are_built_side_by_side() {
        let dir = tempfile::tempdir().expect("tempdir");
        let lin = npy(&dir.path().join("ms-pair-lin.npy"), 1 << 18, 7);
        let min = npy(&dir.path().join("ms-pair-min.npy"), 1 << 18, 9);
        let chain = crate::player::ms_player::test_chain(2);
        let res = Resources::new(dir.path().join("cache"));
        let (a, b) = res.pair_stage0(&lin, Alignment::Linear, &min, 2, 88_200, chain).expect("the pair");
        let spans: Vec<_> =
            super::PAIR_BUILDS.lock().unwrap().iter().filter(|s| s.0 == lin || s.0 == min).cloned().collect();
        assert_eq!(spans.len(), 2, "one build each");
        assert_ne!(spans[0].3, spans[1].3, "the two built on two threads: {:?}", spans);
        let (pa, pb) = (a.ms.clone().expect("a stage 0"), b.ms.clone().expect("a stage 0"));
        let alone_min = super::Bank::load(&min, 2, Alignment::BandWeighted, 88_200).expect("alone");
        assert_eq!((pa.d, pb.d), ((1usize << 18) / 2 - 1, alone_min.delay), "today's trims");
        assert_eq!(res.banks.lock().unwrap().len(), 2, "each kept once");
        let (lp, mp) = (std::path::Path::new(&lin), std::path::Path::new(&min));
        assert!(res.peek_stage0(lp, 2, Alignment::Linear, 88_200).is_some());
        assert!(res.peek_stage0(mp, 2, Alignment::BandWeighted, 88_200).is_some());
        assert!(res.peek_bank(lp, 2, Alignment::Linear, 88_200).is_none(), "not a whole bank's key");
        let (a2, b2) = res.pair_stage0(&lin, Alignment::Linear, &min, 2, 88_200, chain).expect("from the cache");
        assert!(Arc::ptr_eq(&a, &a2) && Arc::ptr_eq(&b, &b2), "asked again: the same stage 0s");
    }
}

#[cfg(test)]
mod disk_chain_tests {
    use std::path::Path;
    use std::sync::Arc;

    use super::{blend_of_stages, build_file_chain, disk_file, file_blend, stamp_stage_tokens, PassStage};
    use crate::player::convolver::SourceBuf;
    use crate::player::phase_meter::{BlendKind, PhaseMeter};
    use crate::player::stages::Stage;

    /// The converter's kind of file: 24-bit FLAC from its own encoder —
    /// tones and a little noise, both rails, a stretch of silence.
    fn converted_flac(path: &Path, rate: u32, n: usize) {
        let (mut l, mut r) = crate::audio::converter::decode::tests::grid_signal(n, 7);
        l[100..400].fill(0.0);
        r[100..400].fill(0.0);
        crate::audio::converter::encode::encode_flac(&l, &r, rate, path, &[], &[]).expect("encode");
    }

    /// A converted file plays from exact integers what it played from f64,
    /// to the bit, in half the memory: from its start, from a seek, and on
    /// past its end.
    #[test]
    fn a_converted_file_plays_from_integers_what_it_played_from_f64() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("converted.flac");
        let (rate, n) = (88_200u32, 3 * 88_200 + 4_321);
        converted_flac(&path, rate, n);
        let a = crate::audio::converter::decode::decode_file(&path).expect("decode");
        let src = disk_file(&path).expect("decode for the disk chain");
        assert_eq!((src.len(), src.rate), (n, rate));
        {
            let whole = src.planes.wait_done();
            assert!(matches!(*whole, crate::audio::converter::decode::Planes::Int { .. }), "kept as integers");
            assert_eq!(whole.bytes(), n * 8, "half of f64's 16 bytes a frame");
        }
        let old = Arc::new(SourceBuf { l: a.samples_l, r: a.samples_r, rate: a.sample_rate });
        let same = |a: &[f64], b: &[f64]| a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits());
        // With the lamp's meter riding along, as a file made with HP plays.
        let meter = PhaseMeter::for_file(BlendKind::Hybrid, rate as f64);
        for (start_s, meter) in [(0.0, None), (1.25, None), (0.0, Some(meter.clone())), (1.25, Some(meter))] {
            let mut new = build_file_chain(1, src.clone(), start_s, &path, meter);
            let mut was = PassStage { src: old.clone(), pos: new.start };
            assert_eq!(new.stage.total(), was.total());
            let (mut nl, mut nr) = (vec![0.0; 4_099], vec![0.0; 4_099]);
            let (mut wl, mut wr) = (vec![0.0; 4_099], vec![0.0; 4_099]);
            loop {
                let got = new.stage.read(&mut nl, &mut nr);
                assert_eq!(got, was.read(&mut wl, &mut wr));
                assert!(same(&nl, &wl) && same(&nr, &wr), "from {} s, at {}", start_s, new.stage.position());
                assert_eq!(new.stage.position(), was.position());
                if got == 0 {
                    break;
                }
            }
        }
    }

    /// The lamp's blend of a converted file: its stamp first, its name else;
    /// none for a DSD render or a file without HP.
    #[test]
    fn a_files_blend_is_read_off_its_stamp_or_its_name() {
        let toks = |s: &str| stamp_stage_tokens(s);
        assert_eq!(toks("FIR:3, HP:2,TFS:1"), vec!["FIR", "HP", "TFS"]);
        assert_eq!(blend_of_stages(&toks("FIR:3,HP:2")), Some(BlendKind::Hybrid));
        assert_eq!(blend_of_stages(&toks("FIR:3,aHP:1")), Some(BlendKind::Alpha));
        assert_eq!(blend_of_stages(&toks("FIR:3,DSD:1,HP:2")), Some(BlendKind::Hybrid), "a DSD render lights too");
        assert_eq!(blend_of_stages(&toks("FIR:3,ISP:1")), None);
        let dir = tempfile::tempdir().expect("tempdir");
        let (l, r) = (vec![0.0; 4_410], vec![0.0; 4_410]);
        let enc = |name: &str, tags: &[(&str, &str)]| {
            let path = dir.path().join(name);
            let tags: Vec<(String, String)> = tags.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
            crate::audio::converter::encode::encode_flac(&l, &r, 44_100, &path, &tags, &[]).expect("encode");
            path
        };
        // The stamp wins over the name.
        let p = enc("a [AE \u{b7} 1M \u{b7} HP].flac", &[("AURA_STAGES", "FIR:3,aHP:1")]);
        assert_eq!(file_blend(&p), Some((BlendKind::Alpha, 0)));
        let p = enc("b [AE \u{b7} 1M \u{b7} ISP\u{b7}HP].flac", &[]);
        assert_eq!(file_blend(&p), Some((BlendKind::Hybrid, 0)), "no stamp: the name");
        let p = enc("c [AE \u{b7} 1M \u{b7} \u{3b1}HP].flac", &[]);
        assert_eq!(file_blend(&p), Some((BlendKind::Alpha, 0)));
        let p = enc("d [AE \u{b7} 1M \u{b7} HP].flac", &[("AURA_STAGES", "FIR:3,ISP:1")]);
        assert_eq!(file_blend(&p), None, "stamped without a blend");
        assert_eq!(file_blend(&dir.path().join("missing.flac")), None);
        // The sensitivity step: the stamp's AURA_HP_SENS first, the name's
        // HP token else; "HP+2" still counts as HP.
        let p = enc("e [AE \u{b7} 1M \u{b7} AA\u{b7}HP+2].flac", &[]);
        assert_eq!(file_blend(&p), Some((BlendKind::Hybrid, 2)), "no stamp: the name's step");
        let p = enc("f [AE \u{b7} 1M \u{b7} HP-2\u{b7}aHP].flac", &[]);
        assert_eq!(file_blend(&p), Some((BlendKind::Alpha, -2)));
        let p = enc("g [AE \u{b7} 1M \u{b7} HP+2].flac", &[("AURA_STAGES", "FIR:3,HP:2"), ("AURA_HP_SENS", "-1")]);
        assert_eq!(file_blend(&p), Some((BlendKind::Hybrid, -1)), "the stamp wins");
        let p = enc("h [AE \u{b7} 1M \u{b7} HP].flac", &[("AURA_STAGES", "FIR:3,HP:2"), ("AURA_HP_SENS", "+9")]);
        assert_eq!(file_blend(&p), Some((BlendKind::Hybrid, 3)), "clamped");
        let p = enc("i [AE \u{b7} 1M \u{b7} HP+1].flac", &[("AURA_STAGES", "FIR:3,HP:2"), ("AURA_HP_SENS", "x")]);
        assert_eq!(file_blend(&p), Some((BlendKind::Hybrid, 0)), "a bad tag is 0");
    }

    #[test]
    fn an_hp_token_and_a_stamp_give_the_sensitivity_step() {
        use super::{hp_token_sens, parse_sens};
        assert_eq!(hp_token_sens("HP"), Some(0));
        assert_eq!(hp_token_sens("HP+2"), Some(2));
        assert_eq!(hp_token_sens("HP-1"), Some(-1));
        assert_eq!(hp_token_sens("HP+7"), Some(3));
        assert_eq!(hp_token_sens("HPX"), None);
        assert_eq!(hp_token_sens("HP+"), None);
        assert_eq!(hp_token_sens("aHP"), None);
        assert_eq!(hp_token_sens("SUB15"), None);
        assert_eq!(parse_sens("+2"), 2);
        assert_eq!(parse_sens(" -1 "), -1);
        assert_eq!(parse_sens("-9"), -3);
        assert_eq!(parse_sens("abc"), 0);
        let toks = |v: &[&str]| v.iter().map(|t| t.to_string()).collect::<Vec<_>>();
        assert_eq!(blend_of_stages(&toks(&["AA", "HP+2"])), Some(BlendKind::Hybrid));
        assert_eq!(blend_of_stages(&toks(&["HP-2", "aHP"])), Some(BlendKind::Alpha));
    }
}
/// Instant start's first variant of a file: its level, against the full
/// variant's, and how long it takes to make.
#[cfg(test)]
mod first_variant_level {
    use std::f64::consts::PI;
    use std::path::Path;
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    use super::{ceiling_db, level_gain, prepare_full_variant, prepare_variant, Variant};
    use crate::player::settings::PlayerSettings;
    use crate::player::source_stages::tests::{programme, write_wav16, write_wav_f32};
    use crate::player::stages::{GainStage, LimiterStage, LimiterTally, Stage};

    /// A stereo signal as a stage.
    struct Pair {
        l: Vec<f64>,
        r: Vec<f64>,
        pos: u64,
    }

    impl Stage for Pair {
        fn read(&mut self, out_l: &mut [f64], out_r: &mut [f64]) -> usize {
            let mut inside = 0;
            for i in 0..out_l.len().min(out_r.len()) {
                let p = self.pos as usize;
                let (a, b) = if p < self.l.len() {
                    inside += 1;
                    (self.l[p], self.r[p])
                } else {
                    (0.0, 0.0)
                };
                out_l[i] = a;
                out_r[i] = b;
                self.pos += 1;
            }
            inside
        }
        fn position(&self) -> u64 {
            self.pos
        }
        fn total(&self) -> u64 {
            self.l.len() as u64
        }
    }

    /// What the always-acting limiter brings down behind `level` over the
    /// whole of `src` at its own rate (the filter left out).
    fn limited(level: Box<dyn Fn(Box<dyn Stage>) -> Box<dyn Stage>>, l: &[f64], r: &[f64], target: f64, rate: u32) -> LimiterTally {
        let tally = Arc::new(Mutex::new(LimiterTally::default()));
        let mut st = LimiterStage::new(level(Box::new(Pair { l: l.to_vec(), r: r.to_vec(), pos: 0 })), target, rate, 0).with_tally(tally.clone());
        let (mut ol, mut or) = (vec![0.0; 4_096], vec![0.0; 4_096]);
        let mut at = 0;
        while at < l.len() {
            st.read(&mut ol, &mut or);
            at += 4_096;
        }
        let t = tally.lock().unwrap().clone();
        t
    }

    /// The first variant of a file plays at the level the full variant's
    /// rule gives the whole decoded track: on a source over full scale (its
    /// overs left whole by the repair) the two come to the same scalar, and
    /// the limiter behind the first has nothing to hold — where the slow
    /// gain it replaces started at 0 dB and left the limiter to cut. On a CD
    /// whose overs between samples are sparse, both play at 0 dB; on one
    /// where they are dense, the repair takes them to full scale, the first
    /// variant counts them there, and the two differ by less than the 0.3 dB
    /// the full one would glide for.
    #[test]
    fn a_files_first_variant_plays_at_the_full_variants_level() {
        let rate = 44_100u32;
        let n = 4 * rate as usize;
        let dir = std::env::temp_dir();
        let pid = std::process::id();
        // Hot: the programme 6 dB up, and a tone 7 dB over full scale.
        let (mut hl, mut hr) = programme(n, rate);
        for x in hl.iter_mut().chain(hr.iter_mut()) {
            *x *= 2.0;
        }
        for i in 60_000..80_000 {
            let v = 2.2 * (2.0 * PI * 150.0 * i as f64 / rate as f64).sin();
            hl[i] = v;
            hr[i] = 0.9 * v;
        }
        let hot = dir.join(format!("aura-first-level-hot-{pid}.wav"));
        write_wav_f32(&hot, rate, &hl, &hr);
        // CD-like, sparse: the programme as it is (overs between samples
        // where its patterns are).
        let (cl, cr) = programme(n, rate);
        let sparse = dir.join(format!("aura-first-level-sparse-{pid}.wav"));
        write_wav16(&sparse, rate, &cl, &cr);
        // CD-like, dense: a loud tone clipped at the rail all along.
        let dl: Vec<f64> = (0..n).map(|i| (1.6 * (2.0 * PI * 1_234.5 * i as f64 / rate as f64).sin()).clamp(-1.0, 1.0)).collect();
        let dense = dir.join(format!("aura-first-level-dense-{pid}.wav"));
        write_wav16(&dense, rate, &dl, &dl);
        let s = PlayerSettings {
            isp: true,
            declip: false,
            subsonic_hz: 0,
            apodizing: 0,
            adaptive_apodizer: false,
            adaptive_headroom: false,
            fs_multiplier: 2,
            use_gpu: false,
            ..PlayerSettings::default()
        };
        let cancel = AtomicBool::new(false);
        let gain = |v: &Variant| level_gain(v.tp_pred_lin, v.lim_local, ceiling_db(v, &s), s.isp);
        for (path, what) in [(&hot, "hot"), (&sparse, "sparse"), (&dense, "dense")] {
            let first = prepare_variant(path, &s, true, &cancel).expect("the first variant");
            let ss = first.stream.clone().expect("it streams");
            let full = prepare_full_variant(path, &s, &cancel, Some(ss), true, None).expect("the full variant");
            let (g1, g2) = (gain(&first), gain(&full));
            match what {
                "hot" => {
                    assert_eq!(g1.to_bits(), g2.to_bits(), "{what}: first {:+.3} dB, full {:+.3} dB", 20.0 * g1.log10(), 20.0 * g2.log10());
                    assert!(g1 < 10f64.powf(-6.0 / 20.0), "{what}: the whole track comes down: {:+.2} dB", 20.0 * g1.log10());
                    // The level stage at the source's rate over what the
                    // stream hands the chain: the scalar, then the limiter.
                    let target = 10f64.powf(ceiling_db(&first, &s) / 20.0);
                    let src = full.src.clone();
                    let now = limited(Box::new(move |up| Box::new(GainStage::new(up, g1))), &src.l, &src.r, target, rate);
                    assert_eq!(now.reduced, 0, "{what}: the limiter brought {} samples down", now.reduced);
                    // As it was: the slow gain from 0 dB, the limiter cutting.
                    let was = limited(Box::new(move |up| Box::new(crate::player::slow_gain::SlowGainStage::new(up, target, rate))), &src.l, &src.r, target, rate);
                    assert!(was.reduced > 1_000 && was.max_db < -3.0, "{what}: the slow gain left the limiter {} samples, down to {:.2} dB", was.reduced, was.max_db);
                }
                "sparse" => assert_eq!((g1, g2), (1.0, 1.0), "{what}"),
                _ => {
                    // The repair takes its overs to full scale: the first
                    // variant's peak, and the full one's but for what the
                    // repair could not finish — under the glide's 0.3 dB.
                    let d = 20.0 * (g1 / g2).log10();
                    assert!(g1 < 1.0 && d.abs() <= 0.3, "{what}: first {:+.3} dB, full {:+.3} dB", 20.0 * g1.log10(), 20.0 * g2.log10());
                }
            }
        }
        for p in [&hot, &sparse, &dense] {
            let _ = std::fs::remove_file(p);
        }
    }

    /// The first 30 s of a file as the player plays it under Instant start:
    /// the first variant until the full one takes over at AURA_AS_HEARD_SWAP
    /// seconds (6 by default), the full one then gliding over 1.5 s from where
    /// the first played (where they differ by more than 0.3 dB) — the way
    /// 1.5.0 did it (its repair; the slow gain from 0 dB, the limiter behind
    /// it) and the way it is now (the repair leaving hot clusters whole; the
    /// first variant at the full variant's rule on the whole track). At the
    /// source's rate, the filter left out, the levels as they come out — not
    /// matched: the slide is the point. The default rack's head (ceiling
    /// −0.5 dBTP). 24-bit WAVs into AURA_ISP_HOT_OUT. A measurement, not a
    /// test: AURA_ISP_HOT_FILES="a.mp3" `cargo test --profile fast --bins
    /// as_heard_harness -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn as_heard_harness() {
        use crate::audio::converter::dsp::{lab::isp, true_peak};
        let files = std::env::var("AURA_ISP_HOT_FILES").unwrap_or_default();
        let out = std::path::PathBuf::from(std::env::var("AURA_ISP_HOT_OUT").expect("AURA_ISP_HOT_OUT"));
        let swap_s = std::env::var("AURA_AS_HEARD_SWAP").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(6.0);
        let s = PlayerSettings::default();
        let eng = s.to_engine();
        let cancel = AtomicBool::new(false);
        let target_db = -0.5f64;
        let target = 10f64.powf(target_db / 20.0);
        // The rule; `cap`: the overs counted at full scale, as the first
        // variant does where the repair will take them there.
        let rule = |l: &[f64], r: &[f64], rate: u32, cap: bool| {
            let tp = true_peak::measure_true_peak_parallel(l, r);
            let tp = if cap { tp.min(1.0) } else { tp };
            let local = isp::output_limit_is_local_parallel(l, r, target, rate);
            level_gain(tp, local, target_db, true)
        };
        let _ = std::fs::create_dir_all(&out);
        for f in files.split('|').filter(|f| !f.trim().is_empty()) {
            let path = Path::new(f.trim());
            let a = crate::audio::converter::decode::decode_file(path).expect("decode");
            let rate = a.sample_rate;
            let (mut hl, mut hr) = (a.samples_l, a.samples_r);
            let head = crate::audio::converter::pipeline::prepare::source_head(&mut hl, &mut hr, rate, a.lossy, &eng, &cancel).expect("the head");
            let n = hl.len().min((30.0 * rate as f64) as usize);
            let swap = ((swap_s * rate as f64) as usize).min(n);
            let hist = LimiterStage::history(rate) as usize;
            let glide = (super::QUICK_GLIDE_S * rate as f64) as u64;
            let stem = path.file_stem().unwrap_or_default().to_string_lossy().to_string();
            for now in [false, true] {
                let (mut l, mut r) = (hl.clone(), hr.clone());
                let (hot_l, hot_r): (&[(usize, usize)], &[(usize, usize)]) = if now { (&head.hot_spans_l, &head.hot_spans_r) } else { (&[], &[]) };
                isp::run(&mut l, &mut r, &head.declip_spans_l, &head.declip_spans_r, hot_l, hot_r, &cancel);
                let g_full = rule(&l, &r, rate, false);
                let (mut ol, mut or) = (vec![0.0; n], vec![0.0; n]);
                // The first variant up to the swap.
                let tally1 = Arc::new(Mutex::new(LimiterTally::default()));
                let (level_stage, g_first_end): (Box<dyn Stage>, Box<dyn Fn() -> f64>) = if now {
                    let cap = [&head.declip_spans_l, &head.declip_spans_r, &head.hot_spans_l, &head.hot_spans_r].iter().all(|v| v.is_empty());
                    let g = rule(&hl, &hr, rate, cap);
                    (Box::new(GainStage::new(Box::new(Pair { l: l.clone(), r: r.clone(), pos: 0 }), g)), Box::new(move || g))
                } else {
                    let sg = crate::player::slow_gain::SlowGainStage::new(Box::new(Pair { l: l.clone(), r: r.clone(), pos: 0 }), target, rate);
                    let live = sg.live_gain();
                    (Box::new(sg), Box::new(move || f64::from_bits(live.load(std::sync::atomic::Ordering::Relaxed))))
                };
                let g_first_start = if now { g_first_end() } else { 1.0 };
                let mut first = LimiterStage::new(level_stage, target, rate, 0).with_tally(tally1.clone());
                let mut at = 0;
                while at < swap {
                    let e = (at + 4_096).min(swap);
                    first.read(&mut ol[at..e], &mut or[at..e]);
                    at = e;
                }
                let g0 = g_first_end();
                // The full variant from the swap on, gliding from the first's level.
                let tally2 = Arc::new(Mutex::new(LimiterTally::default()));
                let up = Box::new(Pair { l: l.clone(), r: r.clone(), pos: (swap - hist.min(swap)) as u64 });
                let glides = (20.0 * (g0.max(1e-9) / g_full).log10()).abs() > 0.3;
                let level: Box<dyn Stage> = if glides { Box::new(GainStage::gliding(up, g_full, g0, glide)) } else { Box::new(GainStage::new(up, g_full)) };
                let mut full = LimiterStage::new(level, target, rate, swap as u64).with_tally(tally2.clone());
                while at < n {
                    let e = (at + 4_096).min(n);
                    full.read(&mut ol[at..e], &mut or[at..e]);
                    at = e;
                }
                let label = if now { "T44" } else { "1.5.0" };
                let file = out.join(format!("{stem} first 30s as heard {label}.wav"));
                crate::audio::converter::pipeline::prepare::tests::write_wav24(&file, rate, &ol, &or);
                let (t1, t2) = (tally1.lock().unwrap().clone(), tally2.lock().unwrap().clone());
                eprintln!(
                    "HARNESS {stem} [{label}]: first variant {:+.2} dB at the start, {:+.2} dB at {swap_s:.1} s; the limiter brought {} samples down to {:.2} dB; full variant {:+.2} dB ({}), its limiter {} samples; written {}",
                    20.0 * g_first_start.log10(), 20.0 * g0.log10(), t1.reduced, t1.max_db, 20.0 * g_full.log10(),
                    if glides { "gliding 1.5 s" } else { "no glide" }, t2.reduced, file.display()
                );
            }
        }
    }

    /// How long Instant start's first variant of a file takes to make — what
    /// the first sound waits for before its chain is built — and the level it
    /// is given. A measurement, not a test: AURA_ISP_HOT_FILES="a.mp3|b.flac"
    /// `cargo test --profile fast --bins first_variant_delay_harness -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn first_variant_delay_harness() {
        let files = std::env::var("AURA_ISP_HOT_FILES").unwrap_or_default();
        let s = PlayerSettings::default();
        let cancel = AtomicBool::new(false);
        for f in files.split('|').filter(|f| !f.trim().is_empty()) {
            let path = Path::new(f.trim());
            let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
            let mut times = Vec::new();
            for _ in 0..3 {
                let t0 = Instant::now();
                let v = match prepare_variant(path, &s, true, &cancel) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("HARNESS {name}: {e}");
                        break;
                    }
                };
                times.push(t0.elapsed().as_secs_f64());
                if times.len() == 3 {
                    eprintln!(
                        "HARNESS {name}: {} Hz, {:.1} s; first variant made in {:.0} / {:.0} / {:.0} ms (cold, then warm); stream {}; tp_pred {:+.2} dB, local {}, ceiling {:+.2}",
                        v.src.rate, v.src.len() as f64 / v.src.rate.max(1) as f64,
                        times[0] * 1000.0, times[1] * 1000.0, times[2] * 1000.0,
                        v.stream.is_some(), 20.0 * v.tp_pred_lin.max(1e-12).log10(), v.lim_local, super::ceiling_db(&v, &s)
                    );
                }
                drop(v);
                // The stream's thread stops once nothing reads it.
                std::thread::sleep(std::time::Duration::from_millis(1_500));
            }
        }
    }

    /// What a start waits for on a miss and on a hit of the track's analysis
    /// record: the first variant made, then the stream's source stages
    /// through 5, 21 and 42 s of the track and through all of it. A
    /// measurement, not a test: AURA_START_FILES="a.mp3|b.flac" (FS step in
    /// AURA_START_FS, default 4) `cargo test --profile fast --bins
    /// start_path_harness -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn start_path_harness() {
        let files = std::env::var("AURA_START_FILES").unwrap_or_default();
        let fs: u32 = std::env::var("AURA_START_FS").ok().and_then(|v| v.parse().ok()).unwrap_or(4);
        let s = PlayerSettings { fs_multiplier: fs, ..PlayerSettings::default() };
        let cancel = AtomicBool::new(false);
        let dir = std::env::temp_dir().join(format!("aura-start-harness-{}", std::process::id()));
        for f in files.split('|').filter(|f| !f.trim().is_empty()) {
            let path = Path::new(f.trim());
            let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
            let t = Instant::now();
            let a = crate::audio::converter::decode::decode_file(path).expect("decode");
            let decode_ms = t.elapsed().as_secs_f64() * 1e3;
            let t = Instant::now();
            let peak = a.samples_l.iter().chain(a.samples_r.iter()).fold(0.0f64, |m, &x| m.max(x.abs()));
            let peak_ms = t.elapsed().as_secs_f64() * 1e3;
            let rate = a.sample_rate as f64;
            drop(a);
            let _ = std::fs::remove_dir_all(&dir);
            for (i, what) in ["miss", "hit", "hit", "hit"].iter().enumerate() {
                let t0 = Instant::now();
                let v = super::super::analysis_cache::with_dir(&dir, || super::prepare_stream_variant(path, &s, &cancel))
                    .expect("first variant")
                    .expect("a stream");
                let made = t0.elapsed().as_secs_f64() * 1e3;
                // As a start does: the status panel's peak, kept in the record.
                let t = Instant::now();
                super::super::analysis_cache::with_dir(&dir, || super::source_peak(&v));
                // (a miss scans its source, a stream as decoded reads the record)
                let peak_rec_ms = t.elapsed().as_secs_f64() * 1e3;
                let what = if super::src_pending(&v) { "hit, streamed as decoded" } else { *what };
                let ss = v.stream.clone().expect("a stream");
                let marks = [5.0, 21.0, 42.0];
                let mut at = [f64::NAN; 3];
                while !ss.grow.is_done() {
                    let ready = ss.grow.ready() as f64 / rate;
                    for (k, m) in marks.iter().enumerate() {
                        if at[k].is_nan() && ready >= *m {
                            at[k] = t0.elapsed().as_secs_f64() * 1e3;
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_micros(500));
                }
                let whole = t0.elapsed().as_secs_f64() * 1e3;
                eprintln!(
                    "START {name} x{fs} #{i} {what}: variant {made:.0} ms (+ source peak {peak_rec_ms:.1} ms); stream 5 s {:.0} / 21 s {:.0} / 42 s {:.0} / whole {whole:.0} ms (decode alone {decode_ms:.0} ms, peak scan {peak_ms:.1} ms, peak {peak:.3})",
                    at[0], at[1], at[2]
                );
                drop(ss);
                drop(v);
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod sens_key_tests {
    use super::*;

    /// Hybrid-Phase sensitivity in the plan, peak and quick-hint keys: at
    /// step 0 each key is exactly what it was before the setting, and every
    /// other step has keys of its own.
    #[test]
    fn keys_are_as_before_at_zero_and_per_step_off_it() {
        let v = test_variant(44_100, 2);
        let tk = "t1:a.flac";
        let s0 = PlayerSettings { phase: Phase::Hybrid, ..PlayerSettings::default() };
        let at = |step: i8| PlayerSettings { hp_sens: step, ..s0.clone() };
        let xtc = "-";
        assert_eq!(
            output_peak_key(tk, &v, &s0, true, 0.5),
            format!("{}|{}|{}|{:?}|{}|{}|{:.6}", tk, v.source_id, v.key, s0.phase, true, xtc, 0.5)
        );
        assert_eq!(
            quick_hint_key(tk, &v, &s0),
            format!("{}|{}|{}|{:?}|{}", tk, v.source_id, s0.source_key(), s0.phase, xtc)
        );
        let peaks: Vec<String> = (-3..=3).map(|k| output_peak_key(tk, &v, &at(k), true, 0.5)).collect();
        let hints: Vec<String> = (-3..=3).map(|k| quick_hint_key(tk, &v, &at(k))).collect();
        for keys in [&peaks, &hints] {
            let mut d = keys.clone();
            d.sort();
            d.dedup();
            assert_eq!(d.len(), 7, "{keys:?}");
        }
        assert!(peaks[5].ends_with("|s+2") && peaks[1].ends_with("|s-2"), "{peaks:?}");
        // No HP in the probe, or a phase without HP: the step changes nothing.
        assert_eq!(output_peak_key(tk, &v, &at(2), false, 0.5), output_peak_key(tk, &v, &s0, false, 0.5));
        let tfs = PlayerSettings { phase: Phase::Tfs, hp_sens: 2, ..PlayerSettings::default() };
        assert_eq!(quick_hint_key(tk, &v, &tfs), quick_hint_key(tk, &v, &PlayerSettings { hp_sens: 0, ..tfs.clone() }));

        // The plan cache: the old key at 0, its own entry per step.
        let dir = tempfile::tempdir().unwrap();
        let res = Resources::new(dir.path().join("cache"));
        let env = Envelope { analysis: vec![0.0, 0.9, 0.25, 0.0], analysis_sr: 100.0 };
        res.plan(tk, &v, &env, 0);
        res.plan(tk, &v, &env, 2);
        res.plan(tk, &v, &env, -1);
        let mut keys: Vec<String> = res.plans.lock().unwrap().keys().cloned().collect();
        keys.sort();
        let base = format!("{}|{}|{}", tk, v.key, v.out_rate);
        let mut want = vec![base.clone(), format!("{base}|s+2"), format!("{base}|s-1")];
        want.sort();
        assert_eq!(keys, want);
    }
}

/// A variant of `l` × `src_rate` with no audio to speak of: for the tests of
/// what a chain on it would be routed to.
#[cfg(test)]
pub(crate) fn test_variant(src_rate: u32, l: usize) -> Arc<Variant> {
    Arc::new(Variant {
        stream: None,
        key: "test".into(),
        src: Arc::new(SourceBuf { l: vec![0.0; 8], r: vec![0.0; 8], rate: src_rate }),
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

#[cfg(test)]
mod source_id_path_tests {
    use super::path_of_source_id;

    #[test]
    fn the_path_of_a_source_id_leaves_the_size_time_and_refused_rates_out() {
        assert_eq!(path_of_source_id(r"E:\MUSIC\a.mp3|9553320|1797084529348600800"), Some(r"E:\MUSIC\a.mp3"));
        assert_eq!(path_of_source_id(r"E:\MUSIC\a.mp3|9553320|1797084529348600800|xr705600,768000"), Some(r"E:\MUSIC\a.mp3"));
        // a bar in the path itself stays
        assert_eq!(path_of_source_id("/m/a|b.flac|10|20|xr705600"), Some("/m/a|b.flac"));
        assert_eq!(path_of_source_id("/m/a|b.flac|10|20"), Some("/m/a|b.flac"));
        assert_eq!(path_of_source_id(""), None);
    }
}
