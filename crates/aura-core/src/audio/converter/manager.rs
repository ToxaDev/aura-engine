use crate::audio::converter::album::{self, AlbumGroup, AlbumLevel, AlbumRow};
use crate::audio::converter::apodize::{analyze_source, pool_analyses, SourceAnalysis};
use crate::audio::converter::decode::{decode_file, set_status};
use crate::audio::converter::process::{prepare_audio_phase, process_one_prepared};
use crate::audio::converter::state::*;
use crate::audio::converter::types::{ConvertSettings, PreparedAudio};
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread;

/// Folder key for album pooling: the file's parent directory.
fn folder_key(path: &str) -> String {
    std::path::Path::new(path)
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// Album pre-scan (v3.1): decode + analyze every sibling of `folder` and
/// pool the measurements into one album-level SourceAnalysis. Returns None
/// when the folder is heterogeneous (compilation) or too few tracks could
/// be analyzed — callers then keep per-track verdicts.
///
/// Cost: one extra decode per file (the analysis itself is ~0.2 s per
/// 4-minute track). The prep thread overlaps the previous files' GPU work,
/// so in batches only the very first folder's scan is on the critical path.
fn album_prescan(
    folder: &str,
    paths: &[String],
    settings: &ConvertSettings,
) -> Option<SourceAnalysis> {
    let siblings: Vec<&String> = paths
        .iter()
        .filter(|p| folder_key(p) == folder)
        .collect();
    if siblings.len() < 2 {
        return None;
    }
    let no_cancel = AtomicBool::new(false); // global cancel still honored inside
    let gain = if settings.headroom_db < 0.0 {
        10.0f64.powf(settings.headroom_db / 20.0)
    } else {
        1.0
    };
    let mut analyses: Vec<SourceAnalysis> = Vec::with_capacity(siblings.len());
    for (i, p) in siblings.iter().enumerate() {
        if CONV_CANCEL.load(Ordering::Relaxed) {
            break;
        }
        set_status(&format!(
            "Adaptive Apodizer: album analysis {}/{}...",
            i + 1,
            siblings.len()
        ));
        // Sized by the file: decode + analysis, ≈3.5 × frames×16B.
        let need_mb = crate::audio::converter::decode::probe_input_frames(std::path::Path::new(p.as_str()))
            .map_or(1024, |(frames, _rate, _channels)| (frames.saturating_mul(56) / (1024 * 1024)).max(256));
        crate::audio::memory::await_free_ram(need_mb, "Album Analysis");
        let mut audio = match decode_file(std::path::Path::new(p.as_str())) {
            Ok(a) => a,
            Err(_) => continue, // the file will report its own error in prepare
        };
        if gain != 1.0 {
            // Same pre-DSP headroom the per-track path applies before its
            // analysis, so absolute thresholds (attack level, HF floor)
            // see identical material.
            for s in audio.samples_l.iter_mut() {
                *s *= gain;
            }
            for s in audio.samples_r.iter_mut() {
                *s *= gain;
            }
        }
        if let Some(a) =
            analyze_source(&audio.samples_l, &audio.samples_r, audio.sample_rate, &no_cancel)
        {
            analyses.push(a);
        }
    }
    let pooled = pool_analyses(&analyses);
    crate::aelog!(
        "[CONV] Adaptive Apodizer: album pool for '{}': {}/{} tracks analyzed → {}",
        folder,
        analyses.len(),
        siblings.len(),
        match &pooled {
            Some(p) => format!(
                "pooled verdict basis ({} attacks, {:.0}% ringing, ring freq {})",
                p.attacks_analyzed,
                p.ring_fraction * 100.0,
                p.ring_freq_hz
                    .map(|f| format!("{:.0} Hz", f))
                    .unwrap_or_else(|| "n/a".to_string())
            ),
            None => "heterogeneous or insufficient — per-track verdicts".to_string(),
        }
    );
    pooled
}

/// A track prepared ahead of its turn by its album's pre-scan, with the RAM
/// ticket that holds it. A track whose preparation failed keeps its error
/// here instead, so it is not prepared a second time only to fail again.
struct KeptPrep {
    result: Result<(PreparedAudio, u32), String>,
    _ticket: Option<crate::audio::memory::RamReservation>,
}

/// One album of the queue after its pre-scan.
struct AlbumScan {
    /// The level each track takes, by queue index. Empty when fewer than two
    /// of the album's tracks could be prepared: they keep their own gain.
    levels: HashMap<usize, AlbumLevel>,
    /// Tracks prepared during the scan and still in memory, by queue index.
    kept: HashMap<usize, KeptPrep>,
}

/// Lets every album's kept tracks go, their RAM tickets with them; they are
/// prepared again at their turn. A kept failure stays: it holds no RAM.
/// Returns how many tracks went and the MB their tickets held.
fn let_go_kept(scans: &mut HashMap<usize, AlbumScan>) -> (usize, u64) {
    let (mut tracks, mut mb) = (0usize, 0u64);
    for scan in scans.values_mut() {
        scan.kept.retain(|_, kp| {
            if kp.result.is_err() {
                return true;
            }
            tracks += 1;
            mb += kp._ticket.as_ref().map_or(0, |t| t.mb());
            false
        });
    }
    (tracks, mb)
}

/// Album level (Discussions #5): prepare every queued track of one album,
/// estimate what the output stage will find on each render, and give them
/// all the smallest of their gains. See `converter::album`.
///
/// Each track is prepared exactly as its own turn would prepare it — the
/// same settings, the same pooled Adaptive Apodizer evidence — so what is
/// prepared here is kept for that turn when RAM allows, and the scan costs
/// the estimates rather than a second preparation. What does not fit is let
/// go and prepared again at its turn. RAM this thread holds is never what it
/// waits on: when a preparation does not fit beside the kept tracks, they go.
fn album_prescan_level(
    group: &AlbumGroup,
    paths: &[String],
    settings: &ConvertSettings,
    pooled: Option<&SourceAnalysis>,
    not_queued: usize,
) -> AlbumScan {
    const MB: u64 = 1024 * 1024;
    let n = group.members.len();
    let t0 = std::time::Instant::now();
    let mut kept: HashMap<usize, KeptPrep> = HashMap::new();
    let mut kept_mb = 0u64;
    // A third of the conversion budget at most: the workers' own tickets
    // have to fit beside what is kept.
    let keep_budget_mb = crate::audio::memory::ram_cap_mb() / 3;
    // (queue index, own gain, title, own gain is the player's verdict)
    let mut gains: Vec<(usize, f64, String, bool)> = Vec::with_capacity(n);
    crate::aelog!(
        "[ALBUM] «{}»: {} queued tracks in {} — each is prepared and its output peak estimated before any is converted",
        group.album,
        n,
        group.folder
    );
    for (k, &idx) in group.members.iter().enumerate() {
        if CONV_CANCEL.load(Ordering::Relaxed) {
            break;
        }
        let state = {
            let st = CONV_FILE_STATES.lock().unwrap();
            st.get(idx).map(Arc::clone)
        };
        let Some(state) = state else { continue };
        if state.is_cancelled() {
            continue; // its own turn reports it
        }
        let path = std::path::Path::new(paths[idx].as_str());
        state.set_stage(STAGE_PREPARING);
        set_status(&format!(
            "Album level: preparing {}/{} of «{}»...",
            k + 1,
            n,
            group.album
        ));
        let need_mb = crate::audio::converter::decode::probe_input_frames(path)
            .map(|(frames, _rate, _channels)| (frames.saturating_mul(56) / MB).max(512));
        let _prep_ticket = need_mb.map(|mb| match crate::audio::memory::try_reserve_ram(mb) {
            Some(t) => t,
            None => {
                if kept_mb > 0 {
                    crate::aelog!(
                        "[ALBUM] preparing «{}» needs the RAM the kept tracks hold: {} MB let go, those tracks are prepared again at their turn",
                        path.file_name().unwrap_or_default().to_string_lossy(),
                        kept_mb
                    );
                }
                kept.retain(|_, kp| kp.result.is_err());
                kept_mb = 0;
                crate::audio::memory::reserve_ram(mb, &format!("album prep [{}/{}]", k + 1, n))
            }
        });
        crate::audio::memory::await_free_ram(need_mb.unwrap_or(1024), "Album level");
        let mut file_settings = settings.clone();
        match prepare_audio_phase(path, &mut file_settings, &state.cancelled, pooled) {
            Ok(mut prep) => {
                let est = album::estimate_peak(path, &mut prep, &file_settings);
                let target = prep.true_peak_target_dbtp;
                let own = album::own_gain(&est, target, settings.lab.isp);
                let over = est.tp_lin > crate::audio::converter::dsp::true_peak::target_lin_for(target);
                crate::aelog!(
                    "[ALBUM] {}/{} «{}»: output peak {:+.2} dBTP ({}) against {:.1} dBTP{} — on its own it would take {:+.2} dB",
                    k + 1,
                    n,
                    prep.title,
                    20.0 * est.tp_lin.max(1e-12).log10(),
                    if est.rendered { "short render of the chain" } else { "the source's 4× peaks" },
                    target,
                    match (over, settings.lab.isp && est.local) {
                        (false, _) => "",
                        (true, true) => ", overs the limiter holds locally",
                        (true, false) => ", overs that take the whole track down",
                    },
                    20.0 * own.log10()
                );
                gains.push((idx, own, prep.title.clone(), est.rendered));
                let mb = (prep.total_input_samples as u64).saturating_mul(16) / MB + 1;
                let ticket = if kept_mb + mb <= keep_budget_mb {
                    crate::audio::memory::try_reserve_ram(mb)
                } else {
                    None
                };
                if let Some(t) = ticket {
                    kept_mb += mb;
                    kept.insert(
                        idx,
                        KeptPrep { result: Ok((prep, file_settings.out_rate)), _ticket: Some(t) },
                    );
                }
            }
            Err(e) => {
                kept.insert(idx, KeptPrep { result: Err(e), _ticket: None });
            }
        }
        if !state.is_cancelled() {
            state.set_stage(STAGE_PENDING);
        }
    }

    let mut levels = HashMap::new();
    if gains.len() >= 2 {
        let (_, gain, set_by, _) = gains
            .iter()
            .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
            .cloned()
            .unwrap();
        let most = gains.iter().map(|g| g.1).fold(0.0f64, f64::max);
        for (idx, own, _, player) in &gains {
            levels.insert(
                *idx,
                AlbumLevel {
                    gain,
                    own: *own,
                    set_by: set_by.clone(),
                    album: group.album.clone(),
                    tracks: gains.len(),
                    not_queued,
                    player: *player,
                },
            );
        }
        crate::aelog!(
            "[ALBUM] «{}»: album level {:+.2} dB, set by «{}» (on their own the tracks would take {:+.2} … {:+.2} dB); {} of {} prepared tracks kept for their turn ({} MB); {:.1} s",
            group.album,
            20.0 * gain.log10(),
            set_by,
            20.0 * most.log10(),
            20.0 * gain.log10(),
            kept.values().filter(|kp| kp.result.is_ok()).count(),
            gains.len(),
            kept_mb,
            t0.elapsed().as_secs_f64()
        );
    } else {
        crate::aelog!(
            "[ALBUM] «{}»: fewer than two of its tracks could be prepared — each keeps its own level",
            group.album
        );
    }
    AlbumScan { levels, kept }
}

/// Estimate the peak RAM (MB) one file needs through its heavy stage
/// (convolution + trim + optional hybrid blend + streaming verify). Used by
/// the admission gate in `memory::reserve_ram` so a second worker doesn't
/// start a file whose peak won't fit next to the files already in flight.
///
/// Mirrors the allocation pattern of `process_one_prepared`: the dominant
/// terms are 1× (non-hybrid) or 2× (hybrid) full-length output-rate stereo
/// f64 buffers; the CPU convolver additionally holds ~96 bytes/tap of
/// FFT-domain filter + delay-line state across the parallel phases. A file
/// on the segmented route (`prep.seg_plan`) holds its source until it is on
/// disk (and the HPSS envelope is made from it), then one segment and the
/// streaming stages.
fn estimate_peak_ram_mb(prep: &PreparedAudio, settings: &ConvertSettings) -> u64 {
    estimate_on_route(prep, settings, prep.seg_plan)
}

/// `estimate_peak_ram_mb` on the given route (None: in RAM).
fn estimate_on_route(
    prep: &PreparedAudio,
    settings: &ConvertSettings,
    seg_plan: Option<crate::audio::converter::pipeline::segmented::SegPlan>,
) -> u64 {
    use crate::audio::converter::pipeline::segmented;
    const MB: u64 = 1024 * 1024;
    let n_in = prep.total_input_samples as u64;
    let in_mb = n_in * 16 / MB; // stereo f64 at source rate
    let (ratio, polyphase) = route_of(prep, settings);
    let out_mb = n_in * ratio * 16 / MB; // stereo f64 at output rate
    // The filter that will run: on Auto the track's own (its length sets the size; with no length, the longest
    // stored rung), not the slot's nominal 2G.
    let taps = filter_taps(prep, settings) as u64;
    let filter_mb = taps * 8 / MB; // full f64 coefficient blob
    // CPU convolver state (h_blocks + 2 delay lines ≈ 96 B/tap summed over
    // all parallel phases); the GPU keeps this in VRAM instead.
    let conv_mb = if settings.use_gpu {
        0
    } else {
        taps * 96 / MB
    };
    let peak = if polyphase {
        match seg_plan {
            Some(plan) if plan.segmented => {
                // HPSS holds one block of frames: ~100 MB at 44.1 kHz,
                // ~400 MB at 192 kHz.
                let hpss_mb = if settings.hybrid_phase {
                    (prep.sample_rate as u64 / 480).max(100)
                } else {
                    0
                };
                // The apodizer's analysis keeps a mono mix next to the
                // source while the track is prepared: half the source again.
                let aa_mb = if settings.adaptive_apodizer { in_mb / 2 } else { 0 };
                let passes_mb =
                    segmented::segment_mb(plan.seg_input_samples, ratio) + segmented::STREAM_STAGES_MB;
                (in_mb + aa_mb + hpss_mb).max(passes_mb) + filter_mb * 2 + conv_mb
            }
            _ if settings.hybrid_phase => {
                // linear out + min out + f32 envelope + source (until HPSS) + filter copies
                out_mb * 2 + out_mb / 4 + in_mb + filter_mb * 2 + conv_mb
            }
            _ => out_mb + in_mb + filter_mb * 2 + conv_mb,
        }
    } else {
        // Standard path (rubato + FIR post-filter): resampled input and
        // convolved output coexist; hybrid additionally keeps the saved
        // resampled copy and the min-phase output.
        if settings.hybrid_phase {
            out_mb * 4 + in_mb * 2 + filter_mb + conv_mb
        } else {
            out_mb * 2 + in_mb + filter_mb + conv_mb
        }
    };
    peak + peak / 5 + 256 // +20% + fixed margin for chunk/scratch buffers
}

/// The polyphase route for a file, chosen once before it is admitted: in
/// RAM when its in-RAM estimate fits the RAM free now, segmented otherwise
/// (`segmented::plan_route`). None for a file off the polyphase route.
fn choose_route(
    prep: &PreparedAudio,
    settings: &ConvertSettings,
) -> Option<crate::audio::converter::pipeline::segmented::SegPlan> {
    let (ratio, polyphase) = route_of(prep, settings);
    if !polyphase {
        return None;
    }
    Some(crate::audio::converter::pipeline::segmented::plan_route(
        estimate_on_route(prep, settings, None),
        ratio,
    ))
}

/// The taps of the filter a file gets: the slot's on a stored rung; on Auto the track's own length
/// (`ideal::linear_taps`), or the longest stored rung where Auto has no length to size for.
fn filter_taps(prep: &PreparedAudio, settings: &ConvertSettings) -> usize {
    use crate::audio::converter::dsp::filter as flt;
    if !flt::is_auto(settings.taps) || settings.custom_filter_path.is_some() {
        return settings.taps;
    }
    let frames = prep.total_input_samples as u64;
    if flt::plays_ideal(settings.taps, frames, prep.sample_rate, settings.out_rate) {
        let l = (settings.out_rate / prep.sample_rate) as usize;
        return crate::audio::ideal::linear_taps(frames, l, settings.auto_shift);
    }
    flt::TAP_LADDER.iter().copied().filter(|&t| !flt::is_auto(t)).max().unwrap_or(settings.taps)
}

/// The output/input ratio, and whether the file takes the polyphase route:
/// the one reading the RAM estimate and the disk check both go by.
fn route_of(prep: &PreparedAudio, settings: &ConvertSettings) -> (u64, bool) {
    let ratio = if prep.sample_rate > 0 && settings.out_rate > prep.sample_rate {
        (settings.out_rate / prep.sample_rate) as u64
    } else {
        1
    };
    let integer_ratio =
        ratio > 1 && prep.sample_rate > 0 && settings.out_rate % prep.sample_rate == 0;
    (ratio, settings.use_fir_resampling && integer_ratio && settings.taps > 0)
}

/// Bytes of temporaries a file on the segmented route keeps next to its
/// output at the peak; `None` for a file converted in memory.
fn giant_temp_bytes(prep: &PreparedAudio, settings: &ConvertSettings) -> Option<u64> {
    use crate::audio::converter::pipeline::segmented;
    let (ratio, polyphase) = route_of(prep, settings);
    let giant = polyphase && prep.seg_plan.is_some_and(|p| p.segmented);
    giant.then(|| segmented::temp_peak_bytes(prep.total_input_samples as u64, ratio))
}

/// The filter as the refusal names it: the slider's label ("the Auto filter",
/// "30M taps"), the bare count only for a size the ladder has no name for.
fn filter_words(taps: usize) -> String {
    match crate::audio::converter::dsp::filter::taps_label(taps) {
        Some("Auto") => "the Auto filter".to_string(),
        Some(l) => format!("{} taps", l),
        None => format!("{} taps", taps),
    }
}

/// What the queue row says when a file's estimated peak will not fit.
///
/// On the segmented route the track's length no longer matters — what is
/// left is the filter itself, so the advice is a smaller one. With
/// Polyphase FIR off the advice comes first: that route holds every file
/// whole, and turning PFR on sends a file this long through the segmented
/// route instead, where the peak no longer grows with the track. Until 1.3.4
/// an update from 1.2.x left PFR off without anyone choosing it, and this
/// message only ever offered to lower the quality. Until 1.8.3 it also
/// advised disabling Hybrid-Phase when it was already off.
fn too_long_message(est_mb: u64, cap_mb: u64, settings: &ConvertSettings, segmented: bool) -> String {
    let gb = |mb: u64| format!("{:.1}", mb as f64 / 1024.0);
    if segmented {
        return format!(
            "Not enough RAM for this filter: needs ~{} GB with {} (budget ~{} GB). \
             Choose a smaller filter (fewer taps) for this file.",
            gb(est_mb),
            filter_words(settings.taps),
            gb(cap_mb)
        );
    }
    let needs = format!(
        "File too long for in-RAM conversion: needs ~{} GB at FS×{}{} (budget ~{} GB).",
        gb(est_mb),
        settings.fs_multiplier,
        if settings.hybrid_phase { " with Hybrid-Phase" } else { "" },
        gb(cap_mb)
    );
    let lower = if settings.hybrid_phase {
        "Lower the FS multiplier or disable Hybrid-Phase for this file."
    } else {
        "Lower the FS multiplier for this file."
    };
    if settings.use_fir_resampling {
        format!("{} {}", needs, lower)
    } else {
        format!(
            "{} Turn on Polyphase FIR Resampling: long files then go through the \
             segmented route, which does not hold the whole track in RAM. Or {}",
            needs,
            lower[..1].to_lowercase() + &lower[1..]
        )
    }
}

/// The prep side's word for a file a batch leaves as it is because it is
/// already one of this app's renders; the reason follows it.
const SKIP_RENDER: &str = "SKIP_RENDER:";

/// Why a batch of `batch_len` files leaves the file at `path` as it is: it
/// is already one of this app's renders (`stamp::render_note`) and the batch
/// is more than that one file (Convert all). A file converted on its own goes
/// ahead whatever it is.
fn skip_render(batch_len: usize, path: &std::path::Path) -> Option<String> {
    if batch_len < 2 {
        return None;
    }
    crate::audio::converter::stamp::render_note(path)
}

/// Start converting a batch of files in a background thread, each file at
/// its own level. The headless converter's entry: one file per job there.
#[allow(dead_code)] // the application itself starts batches with convert_batch
pub fn convert_files(paths: Vec<String>, settings: ConvertSettings) -> Result<(), String> {
    convert_batch(paths, settings, false)
}

/// `convert_files`, and with `album_level` the queued tracks of one album —
/// one folder, one ALBUM tag — share one level: the deepest cut any of them
/// needs (`converter::album`). Files without the tag, and an album's only
/// queued track, convert exactly as `convert_files` converts them.
pub fn convert_batch(
    paths: Vec<String>,
    mut settings: ConvertSettings,
    album_level: bool,
) -> Result<(), String> {
    // FLAC's STREAMINFO holds 20 bits of rate: FS32 goes to DSD only. Refused
    // before anything starts, so no batch is half-run into corrupt files.
    if settings.dsd.is_none() && !crate::audio::converter::encode::flac_fs_allowed(settings.fs_multiplier) {
        return Err(format!(
            "FLAC stores rates up to 768 kHz; FS×{} is for DSD output and the player.",
            settings.fs_multiplier
        ));
    }
    // Atomic check-and-set: two simultaneous IPC calls must not both pass a
    // separate load() gate and stomp the shared conversion state together.
    if CONV_RUNNING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Err("Conversion already in progress".to_string());
    }
    for p in &paths {
        crate::crash_report::known::remember(crate::crash_report::known::Kind::Path, p);
    }
    CONV_CANCEL.store(false, Ordering::Relaxed);
    crate::audio::cancel_flag::set(false); // sync shared cancel flag
    // The last batch's closing line ("Cancelled by user") is not this one's.
    CONV_STATUS.lock().unwrap().clear();

    CONV_PROGRESS.store(0, Ordering::Relaxed);
    CONV_SNAPPED_RATE.store(0, Ordering::Relaxed);
    *CONV_OUTPUT.lock().unwrap() = String::new();

    // Whatever else was holding the card during the last batch may be gone,
    // so the ceiling a refusal taught the admission gate does not carry over.
    crate::audio::gpu::vram_admission::reset_oom_floor();

    // GPU asked for, GPU not available: run on the CPU rather than fail.
    //
    // Decided once, here, and written back into the settings the whole batch
    // is built from — so the worker count, the memory estimate and all five
    // places that construct a convolver see one answer instead of finding out
    // separately, per file, after allocating. Falling back costs time and
    // nothing else: the CPU path is the f64 reference the GPU path is checked
    // against, so the output is not the compromise here, the wall clock is.
    if settings.use_gpu {
        if let Err(why) = crate::audio::gpu::context::probe() {
            crate::aelog!("[GPU] Requested, but unavailable: {}", why);
            crate::aelog!(
                "[GPU] Running this batch on the CPU reference path instead. \
                 It is slower and bit-for-bit the path the engine is specified against."
            );
            settings.use_gpu = false;
        }
    }

    // DSF output: the chain runs at an FS the modulator can take (DSD64
    // takes FS8 at most), decided once for the whole batch.
    if let Some(dsd) = settings.dsd {
        let fs = crate::audio::converter::dsd_out::effective_fs(settings.fs_multiplier, dsd.multiple);
        if fs != settings.fs_multiplier {
            crate::aelog!("[CONV] DSD{} needs FS{} or lower: the chain runs at FS{}", dsd.multiple, fs, fs);
            settings.fs_multiplier = fs;
        }
        crate::aelog!("[CONV] Output: DSF, DSD{} (the source's family), modulator {}", dsd.multiple, dsd.kind.label());
    }

    // FLAC: rendered at the rate and FS the player plays the track at on
    // its device (`player::family`): no FS above the device's highest, and
    // a family whose rate it refuses taken to the other one at decode
    // (`family::converting`) — a CD at FS4 on an AirPulse A100 comes out at
    // 192 kHz, as it plays, not at 176.4 kHz, which the A100 refuses.
    let refused = if settings.dsd.is_none() { crate::player::controller::refused_rates_now() } else { Vec::new() };
    if !refused.is_empty() {
        let fs = crate::player::family::converter_fs(settings.fs_multiplier, &refused);
        crate::aelog!(
            "[CONV] the output device refuses {:?} Hz: rendered as the player plays there (FS{}{})",
            refused,
            fs,
            if fs != settings.fs_multiplier { format!(", not FS{}: the device's highest", settings.fs_multiplier) } else { String::new() }
        );
        settings.fs_multiplier = fs;
    }

    // Batch header in the session log: full settings + queue, so a run can
    // be reconstructed from the log file alone.
    crate::aelog!(
        "[CONV] ═══ Batch start: {} file(s) | FS×{} | taps={} | precision={} | GPU={} | FIR-resampling={} | static apod={} | AA={} | hybrid-phase={} | headroom={} dB | IIR DC={} | subsonic={} | album level={} ═══",
        paths.len(),
        settings.fs_multiplier,
        settings.taps,
        settings.precision,
        settings.use_gpu,
        settings.use_fir_resampling,
        settings.apodizing,
        settings.adaptive_apodizer,
        settings.hybrid_phase,
        settings.headroom_db,
        settings.iir_dc_blocking,
        if settings.subsonic_hz == 0 {
            "off".to_string()
        } else {
            format!("SUB{}", settings.subsonic_hz)
        },
        if album_level { "on" } else { "off" }
    );
    for (i, p) in paths.iter().enumerate() {
        crate::aelog!("[CONV]   queue[{:02}]: {}", i + 1, p);
    }

    // Heartbeat: a self-overwriting status line at the bottom of stdout
    // showing current local time + how long since the last log line. Lets
    // you see at a glance whether a long-running step is still alive or
    // genuinely hung. Stopped at the bottom of the worker thread below.
    crate::audio::logging::start_heartbeat();
    crate::audio::memory::log_process_memory("batch start");
    // Drop spectra cached by the previous batch: a filter regenerated by
    // fir-optimizer between runs must not be served from a stale entry, and
    // an idle app should not sit on gigabytes of them.
    crate::audio::gpu::filter_cache::clear();

    // Initialise per-file state
    {
        let mut states = CONV_FILE_STATES.lock().unwrap();
        *states = (0..paths.len())
            .map(|_| Arc::new(FileConvState::new()))
            .collect();
        *BATCH_PATHS.lock().unwrap_or_else(|p| p.into_inner()) = paths.clone();
    }
    let total = paths.len();

    thread::spawn(move || {
        let _busy = crate::watchdog::CONVERTER.enter(&"batch");
        let _family = crate::player::family::converting(settings.fs_multiplier, refused.clone());
        // A panic anywhere in the batch must not leave CONV_RUNNING up: no
        // batch would start again until the app restarts.
        struct RunningGuard;
        impl Drop for RunningGuard {
            fn drop(&mut self) {
                if std::thread::panicking() {
                    CONV_RUNNING.store(false, Ordering::Release);
                    crate::audio::logging::stop_heartbeat();
                }
            }
        }
        let _running = RunningGuard;
        let settings_clone = settings.clone(); // for prep thread

        // Bounded channel: prep thread can be at most `num_gpu_workers` files ahead.
        let num_gpu_workers = if settings_clone.use_gpu {
            // GPU mode: cap at 2 simultaneous files.
            //
            // VRAM safety is NOT decided here any more. It used to be, via
            // recommended_gpu_workers(settings.taps) — but on the polyphase
            // path a convolver is built from one sub-filter (taps / L), not
            // the whole filter, so that estimate overshot by a factor of L
            // and pinned every ×8 batch to a single worker (measured: 3136 MB
            // estimated vs 416 MB actually allocated). It could not be fixed
            // in place either: L depends on each file's source rate, which is
            // unknown until the file is decoded.
            //
            // The budget is now enforced where the real number is known — at
            // buffer allocation, by gpu::vram_admission. A second worker that
            // genuinely cannot fit simply waits there, so the worst case is
            // the old serialised behaviour rather than an out-of-memory.
            let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
            // Two was a conservative number, not a measured one. Measured on
            // 6 files at 30M taps with hybrid-phase, i9-14900K + RTX 4090:
            //
            //     1 worker  105.2 s
            //     2 workers  74.3 / 74.9 s
            //     3 workers  66.2 / 65.6 s   <- 12 % better than two
            //     4 workers  71.0 / 65.8 s   <- no gain, and the spread grows
            //
            // That last line was an artefact of the VRAM floor, not of the
            // machine: until 1.2.9 only one convolver was admitted to the card
            // at a time, so a fourth worker only lengthened the queue. With the
            // budget read from the card (`gpu::vram_admission`), re-measured on
            // 13 files, 2997 s of audio, 30M ×8 with AA and hybrid-phase:
            //
            //     32 logical cores    3 workers  177.9 / 177.4 s
            //                         4 workers  146.3 / 147.6 / 147.3 s  -17 %
            //     20 cores (pinned)   3 workers  156.5 / 147.2 s
            //                         4 workers  137.8 / 140.5 s          -8 %
            //
            // Four is raised only where there are cores to feed it. That
            // threshold is where the measurements were taken and nowhere else:
            // what a four-core laptop wants is not known, so it keeps two.
            // Neither number is a memory decision — `reserve_ram` and
            // `gpu::vram_admission` throttle a worker that does not fit, so a
            // machine short of RAM or VRAM simply makes the extra worker wait
            // rather than swapping or failing.
            let default_workers = if cores >= 16 { 4 } else { 2 }.clamp(1, cores.max(1));
            // Same affordance as AURA_NO_GPU: lets the number be measured on a
            // machine other than this one without a rebuild. Not documented
            // anywhere a user would read.
            std::env::var("AURA_GPU_WORKERS")
                .ok()
                .and_then(|v| v.parse::<usize>().ok())
                .filter(|&n| n >= 1)
                .unwrap_or(default_workers)
        } else {
            // CPU mode: max 4 threads to prevent system hanging
            std::thread::available_parallelism().map(|n| n.get() / 2).unwrap_or(2).clamp(1, 4)
        };
        let tx_prep_bound = num_gpu_workers.max(1);
        let (tx_prep, rx_prep) = std::sync::mpsc::sync_channel::<
            Result<(usize, PreparedAudio, u32), (usize, String)>,
        >(tx_prep_bound);

        let paths_clone = paths.clone();
        let (prep_fs, prep_refused) = (settings.fs_multiplier, refused.clone());
        // ── Prep thread: decode + headroom + apodize (CPU) ──
        let prep_handle = thread::spawn(move || {
            let _family = crate::player::family::converting(prep_fs, prep_refused);
            // Album pool cache (v3.1): folder → pooled analysis (or None
            // when the folder refused to pool). Filled lazily when the
            // first file of a folder is reached.
            let mut album_pool: HashMap<String, Option<SourceAnalysis>> = HashMap::new();
            // Album level: the queue cut into albums by the files' own ALBUM
            // tags — container headers only, nothing decoded yet.
            let album_tags: Vec<Option<String>> = if album_level {
                paths_clone
                    .iter()
                    .map(|p| album::album_tag(std::path::Path::new(p.as_str())))
                    .collect()
            } else {
                vec![None; paths_clone.len()]
            };
            let (album_of, album_groups) = album::group_queue(&paths_clone, &album_tags);
            // An album's tracks left out of the queue, for the log and the
            // row: each folder's tags are read once.
            let mut folder_tags: HashMap<String, Option<Vec<(std::ffi::OsString, Option<String>)>>> =
                HashMap::new();
            // None: the folder was not read (too many files to be worth it).
            let mut not_queued_for = |idx: usize| -> Option<usize> {
                let tag = album_tags[idx].as_deref()?;
                let folder = album::folder_of(&paths_clone[idx]);
                let in_folder = folder_tags
                    .entry(folder.clone())
                    .or_insert_with(|| album::folder_album_tags(&folder));
                in_folder
                    .as_deref()
                    .map(|f| album::count_not_queued(f, &folder, tag, &paths_clone))
            };
            if album_level {
                let singles = album_of.iter().filter(|g| g.is_none()).count();
                crate::aelog!(
                    "[ALBUM] album level on: {} album(s) in the queue{}; {} file(s) keep their own level (no album tag, or the only queued track of their album)",
                    album_groups.len(),
                    album_groups
                        .iter()
                        .map(|g| format!(" «{}» ({} tracks)", g.album, g.members.len()))
                        .collect::<String>(),
                    singles
                );
            }
            let mut album_scans: HashMap<usize, AlbumScan> = HashMap::new();
            for (idx, path_str) in paths_clone.iter().enumerate() {
                // Album level: at the first queued track of an album, every
                // track of it is prepared and measured, and the album's level
                // set, before any of them is converted. Files outside an
                // album never come in here: their turn below is as it was.
                if let Some(g) = album_of[idx] {
                    if !album_scans.contains_key(&g)
                        && !CONV_CANCEL.load(Ordering::Relaxed)
                    {
                        let folder = folder_key(path_str);
                        if settings_clone.adaptive_apodizer && !album_pool.contains_key(&folder) {
                            let pooled = album_prescan(&folder, &paths_clone, &settings_clone);
                            album_pool.insert(folder.clone(), pooled);
                        }
                        let pooled = if settings_clone.adaptive_apodizer {
                            album_pool.get(&folder).and_then(|o| o.as_ref())
                        } else {
                            None
                        };
                        let nq = not_queued_for(idx).unwrap_or(0);
                        let scan = album_prescan_level(
                            &album_groups[g],
                            &paths_clone,
                            &settings_clone,
                            pooled,
                            nq,
                        );
                        album_scans.insert(g, scan);
                    }
                }
                // Prepared by its album's pre-scan and still in memory.
                let kept = album_of[idx]
                    .and_then(|g| album_scans.get_mut(&g))
                    .and_then(|scan| scan.kept.remove(&idx));

                let mut _prep_ticket = None;
                if kept.is_none() {
                    // RAM admission for PREPARATION. A very long file (e.g. a
                    // 38-minute 192 kHz album rip) needs tens of GB just to
                    // decode + clone + apodize; without this ticket the prep
                    // thread balloons IN PARALLEL with the worker's current
                    // file (observed: 42.9 GB working set while converting a
                    // 3-minute track). Probing the frame count costs
                    // milliseconds; ~3.5× the decoded stereo f64 size covers
                    // decode growth, the working clones and apodize buffers.
                    _prep_ticket = crate::audio::converter::decode::probe_input_frames(
                        std::path::Path::new(path_str.as_str()),
                    )
                    .map(|(frames, _rate, _channels)| {
                        let mb = frames.saturating_mul(56) / (1024 * 1024); // ≈3.5 × frames×16B
                        // Free RAM for the decode itself, sized by the file
                        // (a flat 2.5 GB stalled 8 GB machines forever).
                        crate::audio::memory::await_free_ram(mb.max(256), "Decoding Thread");
                        // Kept album tracks come after this one: their RAM
                        // is never what this ticket waits on.
                        crate::audio::memory::reserve_ram_before_held(
                            mb.max(512),
                            &format!("prep [{}/{}]", idx + 1, paths_clone.len()),
                            || {
                                let (tracks, held_mb) = let_go_kept(&mut album_scans);
                                if tracks > 0 {
                                    crate::aelog!(
                                        "[ALBUM] preparing «{}» needs the RAM the kept tracks hold: {} track(s), {} MB let go, they are prepared again at their turn",
                                        std::path::Path::new(path_str.as_str())
                                            .file_name()
                                            .unwrap_or_default()
                                            .to_string_lossy(),
                                        tracks,
                                        held_mb
                                    );
                                }
                            },
                        )
                    });
                }

                // Stop on a cancel of the batch (✕ on one row is that file's own)
                if CONV_CANCEL.load(Ordering::Relaxed) {
                    break;
                }

                // Skip files already cancelled before they were reached
                let pre_cancelled = {
                    let st = CONV_FILE_STATES.lock().unwrap();
                    st.get(idx).map(|s| s.is_cancelled()).unwrap_or(false)
                };
                if pre_cancelled {
                    drop(kept); // a kept track lets its memory go
                    if tx_prep.send(Err((idx, "Cancelled".into()))).is_err() {
                        break;
                    }
                    continue;
                }

                // Already one of this app's renders: a batch of several (Convert
                // all) leaves it as it is; a file converted on its own goes ahead.
                if let Some(note) = skip_render(paths_clone.len(), std::path::Path::new(path_str.as_str())) {
                    drop(kept);
                    crate::aelog!("[CONV] {}: {}", path_str, note);
                    if tx_prep.send(Err((idx, format!("{}{}", SKIP_RENDER, note)))).is_err() {
                        break;
                    }
                    continue;
                }

                {
                    let st = CONV_FILE_STATES.lock().unwrap();
                    if let Some(s) = st.get(idx) {
                        s.set_stage(STAGE_PREPARING);
                    }
                }

                // Capture per-file cancel flag so apodizing loops can be interrupted by X button
                let file_state_arc: Option<Arc<FileConvState>> = {
                    let st = CONV_FILE_STATES.lock().unwrap();
                    st.get(idx).map(Arc::clone)
                };
                let no_cancel = AtomicBool::new(false);
                let file_cancel: &AtomicBool = match &file_state_arc {
                    Some(arc) => &arc.cancelled,
                    None => &no_cancel,
                };

                // Album pooling: scan this file's folder once, then hand
                // every sibling the same pooled evidence.
                let pooled_ref: Option<&SourceAnalysis> = if settings_clone.adaptive_apodizer {
                    let folder = folder_key(path_str);
                    if !album_pool.contains_key(&folder) {
                        let pooled = album_prescan(&folder, &paths_clone, &settings_clone);
                        album_pool.insert(folder.clone(), pooled);
                    }
                    album_pool.get(&folder).and_then(|o| o.as_ref())
                } else {
                    None
                };

                let msg = match kept {
                    // Prepared by its album's pre-scan, with the settings and
                    // the pooled evidence this turn would have used. Its
                    // ticket goes on holding it until it is handed over.
                    Some(KeptPrep { result, _ticket }) => {
                        _prep_ticket = _ticket;
                        match result {
                            Ok((p, out_rate)) => Ok((idx, p, out_rate)),
                            Err(e) => Err((idx, e)),
                        }
                    }
                    None => {
                        let src = std::path::Path::new(path_str.as_str());
                        let mut file_settings = settings_clone.clone();
                        let prepared = prepare_audio_phase(src, &mut file_settings, file_cancel, pooled_ref);
                        crate::audio::memory::log_process_memory(&format!("file {}/{} prepared", idx + 1, total));
                        match prepared {
                            Ok(p) => Ok((idx, p, file_settings.out_rate)),
                            Err(e) => Err((idx, e)),
                        }
                    }
                };
                // The album verdict travels with the prepared file.
                let msg = msg.map(|(i, mut p, out_rate)| {
                    if album_level {
                        let level = album_of[idx]
                            .and_then(|g| album_scans.get(&g))
                            .and_then(|scan| scan.levels.get(&idx));
                        p.album = Some(match (level, album_of[idx]) {
                            (Some(l), _) => AlbumRow::Level(l.clone()),
                            (None, Some(g)) => AlbumRow::Alone(format!(
                                "fewer than two tracks of «{}» could be prepared: this one keeps its own level",
                                album_groups[g].album
                            )),
                            (None, None) => AlbumRow::Alone(album::alone_reason(
                                album_tags[idx].as_deref(),
                                not_queued_for(idx),
                            )),
                        });
                    }
                    (i, p, out_rate)
                });
                // Hybrid-Phase's drum kit, as the player takes it: the lists
                // of this track (kept beside it or in the cache, else one
                // separation), made here one track at a time, so a file
                // rendered with HP is the player's. TFS takes HP's place.
                let hp_kit = settings_clone.hybrid_phase
                    && !(settings_clone.lab.tfs_phase && settings_clone.custom_filter_path.is_none());
                let msg = msg.map(|(i, mut p, out_rate)| {
                    if hp_kit {
                        let stop = || CONV_CANCEL.load(Ordering::Relaxed) || file_cancel.load(Ordering::Relaxed);
                        let shown = std::sync::Mutex::new(String::new());
                        let progress = |at: crate::spatial::netkick::Progress| {
                            let line = format!("[{}/{}] Hybrid-Phase: drum kit, {} {:.0}%", idx + 1, total, at.stage, at.done * 100.0);
                            let mut shown = shown.lock().unwrap();
                            if *shown != line {
                                set_status(&line);
                                *shown = line;
                            }
                        };
                        p.hp_net = crate::spatial::netkick::for_render(path_str.as_str(), &stop, &progress);
                        crate::audio::memory::log_process_memory(&format!("file {}/{}: Hybrid-Phase lists", idx + 1, total));
                    }
                    (i, p, out_rate)
                });
                // Surface the AA verdict to the queue UI as soon as prepare
                // finishes (the GPU stage does not change it).
                if let Ok((_, ref p, _)) = msg {
                    if let (Some(st), Some((treated, note))) =
                        (&file_state_arc, p.aa_ui.as_ref())
                    {
                        st.aa_state.store(
                            if *treated { AA_TREATED } else { AA_SKIPPED },
                            Ordering::Relaxed,
                        );
                        *st.aa_note.lock().unwrap() = note.clone();
                        st.touch(); // AA verdict has no set_stage — bump the queue rev explicitly
                    }
                }
                if tx_prep.send(msg).is_err() {
                    break;
                } // receiver gone → exit
            }
        });

        // ── GPU threads (worker pool): convolution + encoding ──
        let rx_prep = Arc::new(std::sync::Mutex::new(rx_prep));
        let mut worker_handles = Vec::with_capacity(num_gpu_workers);

        for _ in 0..num_gpu_workers {
            let rx = Arc::clone(&rx_prep);
            let paths = paths.clone();
            let settings = settings.clone();

            let h = thread::spawn(move || {
                loop {
                    let msg = {
                        match rx.lock().unwrap().recv() {
                            Ok(m) => m,
                            Err(_) => break, // tx dropped, queue empty
                        }
                    };

                    // Global cancel?
                    if CONV_CANCEL.load(Ordering::Relaxed) {
                        break;
                    }

                    match msg {
                        Ok((idx, prep, resolved_out_rate)) => {
                            // File cancelled while being prepared?
                            let already = {
                                let st = CONV_FILE_STATES.lock().unwrap();
                                if let Some(s) = st.get(idx) {
                                    if s.is_cancelled() {
                                        s.set_stage(STAGE_CANCELLED);
                                        true
                                    } else {
                                        false
                                    }
                                } else {
                                    false
                                }
                            };
                            if already {
                                continue;
                            }

                            let file_state = {
                                let st = CONV_FILE_STATES.lock().unwrap();
                                st.get(idx).map(Arc::clone)
                            };

                            if let Some(s) = &file_state {
                                s.set_stage(STAGE_GPU_CONV);
                                s.gpu_pct.store(0, Ordering::Relaxed);
                            }

                            set_status(&format!("[{}/{}] Processing...", idx + 1, total));

                            // Build a per-file settings copy with the resolved out_rate
                            let mut per_file_settings = settings.clone();
                            per_file_settings.out_rate = resolved_out_rate;
                            CONV_SNAPPED_RATE.store(resolved_out_rate, Ordering::Relaxed);

                            // RAM admission: hold a reservation for this
                            // file's estimated peak until it is fully done
                            // (encode + verify included). A second worker
                            // waits here instead of ballooning alongside.
                            // The route is chosen here, once: the estimate,
                            // the disk check and the pipeline all go by it.
                            let mut prep = prep;
                            prep.seg_plan = choose_route(&prep, &per_file_settings);
                            let est_mb = estimate_peak_ram_mb(&prep, &per_file_settings);
                            let segmented = prep.seg_plan.is_some_and(|p| p.segmented);
                            crate::aelog!(
                                "[CONV] [{}/{}] route: {} — estimated peak {} MB",
                                idx + 1,
                                total,
                                match prep.seg_plan {
                                    Some(p) if p.segmented =>
                                        format!("segmented, {} frames per segment", p.seg_input_samples),
                                    Some(_) => "polyphase in RAM".to_string(),
                                    None => "standard in RAM".to_string(),
                                },
                                est_mb
                            );

                            // Hard cap: a file whose estimated peak cannot
                            // fit in physical RAM (less the margin left to
                            // the OS) would push the system into swap-death
                            // (the solo-admission rule would still let it
                            // start). Refuse it with an actionable message
                            // instead. On the segmented route only a huge
                            // filter gets here.
                            let hard_cap_mb = crate::audio::memory::ram_cap_mb();
                            // The estimate is the single stage's; a test render on the multistage route may
                            // pass it by (AURA_AB_RAM_GATE=off, tests only).
                            let gate_off = cfg!(test) && std::env::var("AURA_AB_RAM_GATE").as_deref() == Ok("off");
                            if est_mb > hard_cap_mb && !gate_off {
                                let msg = too_long_message(
                                    est_mb,
                                    hard_cap_mb,
                                    &per_file_settings,
                                    segmented,
                                );
                                crate::aelog!(
                                    "[CONV] ✗ [{}/{}] refused: estimated peak {} MB > RAM budget {} MB",
                                    idx + 1,
                                    total,
                                    est_mb,
                                    hard_cap_mb
                                );
                                {
                                    let st = CONV_FILE_STATES.lock().unwrap();
                                    if let Some(s) = st.get(idx) {
                                        s.set_stage(STAGE_ERROR);
                                        *s.error_msg.lock().unwrap() = msg.clone();
                                    }
                                }
                                set_status(&format!("\u{2717} Error [{}]: {}", idx + 1, msg));
                                continue;
                            }

                            let _ram_ticket = crate::audio::memory::reserve_ram(
                                est_mb,
                                &format!("[{}/{}]", idx + 1, total),
                            );

                            // Disk admission for the segmented route: its
                            // temporaries go next to the source, where the
                            // output goes. Another long file writing to the
                            // same drive is waited for; a file that cannot
                            // fit there even alone is refused now, not
                            // minutes in with a write error.
                            let src = std::path::Path::new(paths[idx].as_str());
                            let _disk_ticket = match giant_temp_bytes(&prep, &per_file_settings) {
                                None => None,
                                Some(need) => match crate::audio::disk_space::reserve(
                                    crate::audio::cuesheet::folder(src),
                                    need,
                                    &format!("[{}/{}]", idx + 1, total),
                                ) {
                                    Ok(ticket) => Some(ticket),
                                    Err(msg) => {
                                        crate::aelog!(
                                            "[CONV] ✗ [{}/{}] refused: {} MB of temporaries do not fit next to the file",
                                            idx + 1,
                                            total,
                                            need / 1_048_576
                                        );
                                        {
                                            let st = CONV_FILE_STATES.lock().unwrap();
                                            if let Some(s) = st.get(idx) {
                                                s.set_stage(STAGE_ERROR);
                                                *s.error_msg.lock().unwrap() = msg.clone();
                                            }
                                        }
                                        set_status(&format!("\u{2717} Error [{}]: {}", idx + 1, msg));
                                        continue;
                                    }
                                },
                            };

                            let file_state =
                                file_state.unwrap_or_else(|| Arc::new(FileConvState::new()));
                            // The pipeline's checks answer for this file while it runs.
                            let scope = enter_file(Some(Arc::clone(&file_state)));
                            let t_file = std::time::Instant::now();
                            let mut process_result = process_one_prepared(
                                src,
                                prep,
                                &per_file_settings,
                                Arc::clone(&file_state),
                            );
                            drop(scope);
                            crate::aelog!(
                                "[firperf] conv file [{}/{}] opt={} s={:.2}",
                                idx + 1,
                                total,
                                crate::audio::dsp_core::fir_opt() as u8,
                                t_file.elapsed().as_secs_f64()
                            );
                            // Cancelled in its last stage (verifying): the row already
                            // says Cancelled, so the file it would leave goes too.
                            if let Ok(out) = &process_result {
                                if file_state.is_cancelled() || CONV_CANCEL.load(Ordering::Relaxed) {
                                    let _ = std::fs::remove_file(out);
                                    process_result = Err("Cancelled".to_string());
                                }
                            }
                            crate::audio::memory::log_process_memory(&format!(
                                "file {}/{} finished",
                                idx + 1,
                                total
                            ));
                            match process_result {
                                Ok(out) => {
                                    crate::aelog!(
                                        "[CONV] ✓ [{}/{}] done → {}",
                                        idx + 1,
                                        total,
                                        out
                                    );
                                    {
                                        let st = CONV_FILE_STATES.lock().unwrap();
                                        if let Some(s) = st.get(idx) {
                                            s.set_stage(STAGE_DONE);
                                            *s.output_path.lock().unwrap() = out.clone();
                                        }
                                    }
                                    *CONV_OUTPUT.lock().unwrap() = out;
                                }
                                Err(ref e) if e == "Cancelled" => {
                                    // A cancel of the batch leaves CONV_CANCEL up: the
                                    // loop's check at the top breaks. A one-file cancel
                                    // raised only this file's flag: the next file goes on.
                                    let st = CONV_FILE_STATES.lock().unwrap();
                                    if let Some(s) = st.get(idx) {
                                        s.set_stage(STAGE_CANCELLED);
                                    }
                                }

                                Err(e) => {
                                    {
                                        let st = CONV_FILE_STATES.lock().unwrap();
                                        if let Some(s) = st.get(idx) {
                                            s.set_stage(STAGE_ERROR);
                                            *s.error_msg.lock().unwrap() = e.clone();
                                        }
                                    }
                                    set_status(&format!("\u{2717} Error [{}]: {}", idx + 1, e));
                                }
                            }
                        }
                        Err((idx, e)) => {
                            let st = CONV_FILE_STATES.lock().unwrap();
                            if let Some(s) = st.get(idx) {
                                if e == "Cancelled" {
                                    s.set_stage(STAGE_CANCELLED);
                                } else if e.starts_with("BAD_RATE:") {
                                    // Non-standard sample rate — show BAD badge, count as done
                                    s.badge.store(BADGE_BAD, Ordering::Relaxed);
                                    s.set_stage(STAGE_DONE);
                                    s.gpu_pct.store(1000, Ordering::Relaxed);
                                    let hz = e.trim_start_matches("BAD_RATE:");
                                    *s.error_msg.lock().unwrap() = format!("Non-standard sample rate: {} Hz", hz);
                                } else if let Some(note) = e.strip_prefix(SKIP_RENDER) {
                                    // Already a render — SKIP badge, counted as done.
                                    s.badge.store(BADGE_SKIP, Ordering::Relaxed);
                                    s.set_stage(STAGE_DONE);
                                    s.gpu_pct.store(1000, Ordering::Relaxed);
                                    *s.error_msg.lock().unwrap() = format!("Skipped: {}", note);
                                } else if e.starts_with("SKIP_RATE:") {
                                    // Source >= target — show SKIP badge, count as done
                                    s.badge.store(BADGE_SKIP, Ordering::Relaxed);
                                    s.set_stage(STAGE_DONE);
                                    s.gpu_pct.store(1000, Ordering::Relaxed);
                                    let parts: Vec<&str> = e.trim_start_matches("SKIP_RATE:").split(':').collect();
                                    let src_hz = parts.get(0).unwrap_or(&"?");
                                    let tgt_hz = parts.get(1).unwrap_or(&"?");
                                    *s.error_msg.lock().unwrap() = format!(
                                        "Skipped: source {}Hz >= target {}Hz",
                                        src_hz, tgt_hz
                                    );
                                } else {
                                    s.set_stage(STAGE_ERROR);
                                    *s.error_msg.lock().unwrap() = e;
                                }
                            }
                        }
                    }
                } // loop
            });
            worker_handles.push(h);
        }

        // Wait for prep thread to finish
        prep_handle.join().ok();

        // GPU workers will break loop when tx_prep drops (prep thread joins).
        for h in worker_handles {
            h.join().ok();
        }

        // Final status — count real conversions separately from files that
        // were skipped (source already at/above target) or rejected (bad
        // rate), so "All done! 1 files converted" never appears when the
        // only file in the batch was in fact skipped.
        let (converted, skipped) = {
            let st = CONV_FILE_STATES.lock().unwrap();
            let converted = st
                .iter()
                .filter(|s| {
                    s.stage() == STAGE_DONE && s.badge.load(Ordering::Relaxed) == BADGE_NONE
                })
                .count();
            let skipped = st
                .iter()
                .filter(|s| {
                    let b = s.badge.load(Ordering::Relaxed);
                    b == BADGE_SKIP || b == BADGE_BAD
                })
                .count();
            (converted, skipped)
        };
        crate::audio::gpu::filter_cache::clear();
        crate::audio::memory::log_process_memory("batch end");
        if CONV_CANCEL.load(Ordering::Relaxed) {
            set_status("Cancelled by user");
        } else if skipped > 0 {
            set_status(&format!(
                "\u{2713} All done! {} converted, {} skipped",
                converted, skipped
            ));
        } else {
            set_status(&format!("\u{2713} All done! {} files converted", converted));
        }
        // Last: the page takes "not running" as the batch's end and reads
        // every file's final stage and the status line above as settled.
        CONV_RUNNING.store(false, Ordering::Release);
        // Stop the heartbeat thread and wipe its line so the next prompt
        // (or user input in the GUI's stdout pane) starts cleanly.
        crate::audio::logging::stop_heartbeat();
    });

    Ok(())
}
/// Get current conversion progress: overall per mille, files, files ended,
/// the status line, the last output, the snapped rate, whether the batch
/// thread is still running, and whether the batch was cancelled as a whole.
///
/// The last two say when a batch is over. The status line cannot: the player
/// writes it too ("Decoding: …"), and a cancelled batch keeps working for
/// seconds after the cancel, until its current stage looks at the flag.
pub fn get_progress() -> (u32, u32, u32, String, String, u32, bool, bool) {
    let (total, done) = {
        let st = CONV_FILE_STATES.lock().unwrap();
        let t = st.len() as u32;
        let d = st
            .iter()
            .filter(|s| matches!(s.stage(), STAGE_DONE | STAGE_ERROR | STAGE_CANCELLED))
            .count() as u32;
        (t, d)
    };
    let progress = {
        let st = CONV_FILE_STATES.lock().unwrap();
        let total_files = st.len() as u32;
        if total_files == 0 {
            0
        } else {
            let mut sum_pct = 0;
            for s in st.iter() {
                match s.stage() {
                    STAGE_DONE => sum_pct += 1000,
                    STAGE_ERROR | STAGE_CANCELLED => sum_pct += 1000, // effectively acts as done for overall progress
                    STAGE_GPU_CONV | STAGE_ENCODING => sum_pct += s.gpu_pct.load(Ordering::Relaxed),
                    _ => {}
                }
            }
            sum_pct / total_files
        }
    };
    let status = CONV_STATUS.lock().unwrap().clone();
    let output = CONV_OUTPUT.lock().unwrap().clone();
    let snapped_rate = CONV_SNAPPED_RATE.load(Ordering::Relaxed);
    let running = CONV_RUNNING.load(Ordering::Acquire);
    let cancelled = batch_cancelled();
    (progress, total, done, status, output, snapped_rate, running, cancelled)
}
/// A cancel of the whole batch is on: set by `cancel`, cleared only when the
/// next batch starts. A one-file cancel (`cancel_file`) is not one.
fn batch_cancelled() -> bool {
    CONV_CANCEL.load(Ordering::Relaxed)
}
pub fn cancel() {
    CONV_CANCEL.store(true, Ordering::Relaxed);
    crate::audio::cancel_flag::set(true); // interrupt GPU h_blocks FFT / generate_fir
    // Every file's own flag too: the stages handed a file's flag stop with it.
    for s in CONV_FILE_STATES.lock().unwrap().iter() {
        s.cancelled.store(true, Ordering::Relaxed);
    }
}
/// Cancel one file of the batch: a pending one is skipped when its turn
/// comes, a running one stops at its next check. Only its own flag goes up —
/// the files converting beside it go on (the global flags would stop them).
pub fn cancel_file(idx: u32) {
    let st = CONV_FILE_STATES.lock().unwrap();
    if let Some(s) = st.get(idx as usize) {
        s.cancelled.store(true, Ordering::Relaxed);
    }
}
/// Per-file statuses as delta JSON: {"rev":N,"files":[{"idx":N,...}]}.
///
/// `known_rev` is the last queue revision the caller has already merged
/// (0 = full sync). The response contains only files whose discrete state
/// changed since then, plus every currently-active file (their progress
/// percentage moves continuously). With a 685-file queue polled at 5 Hz
/// this ships ~300 bytes instead of ~150 KB per poll — the full-queue JSON
/// was the dominant traffic through the Tauri IPC eval bridge and made the
/// WebView2 process balloon on multi-hour batches.
/// The files of the batch now, the sources as given (any window or remote
/// draws what converts, wherever it was started).
static BATCH_PATHS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The batch now as rows: { path, status: pending|active|done|error|cancelled,
/// filePct (0–100), badge, errorMsg }.
pub fn batch_rows() -> serde_json::Value {
    let paths = BATCH_PATHS.lock().unwrap_or_else(|p| p.into_inner()).clone();
    let st = CONV_FILE_STATES.lock().unwrap();
    let rows: Vec<serde_json::Value> = st
        .iter()
        .zip(paths.iter())
        .map(|(s, path)| {
            let stage = s.stage();
            let status = match stage {
                STAGE_PREPARING | STAGE_GPU_CONV | STAGE_ENCODING => "active",
                STAGE_DONE | STAGE_SKIP_RATE => "done",
                STAGE_ERROR | STAGE_BAD_RATE => "error",
                STAGE_CANCELLED => "cancelled",
                _ => "pending",
            };
            let pct = match stage {
                STAGE_GPU_CONV | STAGE_ENCODING => s.gpu_pct.load(Ordering::Relaxed) as f64 / 10.0,
                STAGE_DONE => 100.0,
                _ => 0.0,
            };
            serde_json::json!({
                "path": path,
                "status": status,
                "filePct": pct,
                "badge": s.badge.load(Ordering::Relaxed),
                "errorMsg": s.error_msg.lock().unwrap().clone(),
            })
        })
        .collect();
    serde_json::Value::Array(rows)
}

pub fn get_file_statuses(known_rev: u32) -> String {
    let rev = CONV_QUEUE_REV.load(Ordering::Acquire);
    let st = CONV_FILE_STATES.lock().unwrap();
    let mut parts = Vec::new();
    for (i, s) in st.iter().enumerate() {
        let stage = s.stage();
        let active = matches!(stage, STAGE_PREPARING | STAGE_GPU_CONV | STAGE_ENCODING);
        let changed = s.last_rev.load(Ordering::Acquire) > known_rev;
        if known_rev != 0 && !active && !changed {
            continue;
        }
        let pct = match stage {
            STAGE_GPU_CONV | STAGE_ENCODING => s.gpu_pct.load(Ordering::Relaxed),
            STAGE_DONE => 1000,
            _ => 0,
        };
        let badge = s.badge.load(Ordering::Relaxed);
        let err = s.error_msg.lock().unwrap().replace('"', "'");
        let aa = s.aa_state.load(Ordering::Relaxed);
        let aa_note = s
            .aa_note
            .lock()
            .unwrap()
            .replace('\\', "\\\\")
            .replace('"', "'");
        let out = s
            .output_path
            .lock()
            .unwrap()
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        let lab = s.lab_chain.lock().unwrap().clone();
        let lab = if lab.is_empty() { "[]".to_string() } else { lab };
        parts.push(format!(
            r#"{{"idx":{},"stage":{},"pct":{},"badge":{},"aa":{},"aa_note":"{}","error":"{}","output":"{}","lab":{}}}"#,
            i, stage, pct, badge, aa, aa_note, err, out, lab
        ));
    }
    format!(r#"{{"rev":{},"files":[{}]}}"#, rev, parts.join(","))
}
#[allow(dead_code)]
pub fn is_running() -> bool {
    CONV_RUNNING.load(Ordering::Relaxed)
}

#[cfg(test)]
mod refusal_tests {
    use super::*;
    use crate::audio::converter::types::LabFeatures;

    fn settings(pfr: bool) -> ConvertSettings {
        ConvertSettings {
            out_rate: 352_800,
            fs_multiplier: 8,
            taps: 30_000_000,
            auto_shift: true,
            precision: 64,
            custom_filter_path: None,
            use_gpu: true,
            use_fir_resampling: pfr,
            apodizing: 0,
            headroom_db: -0.5,
            adaptive_apodizer: true,
            hybrid_phase: true,
            iir_dc_blocking: false,
            lab: LabFeatures::default(),
            subsonic_hz: 15,
            rack_sig: None,
            upsampler: crate::audio::converter::dsp::multistage::UpsamplerMode::Single,
            dsd: None,
        }
    }

    /// The case from the forum: an 18-minute track at FS8 with Hybrid-Phase on
    /// a 32 GB machine, with PFR left off by an update from 1.2.x.
    #[test]
    fn refusal_points_at_polyphase_when_it_is_off() {
        let msg = too_long_message(30_174, 26_300, &settings(false), false);
        assert!(msg.starts_with("File too long for in-RAM conversion: needs ~29.5 GB at FS×8 with Hybrid-Phase"));
        assert!(msg.contains("Turn on Polyphase FIR Resampling"), "{}", msg);
        assert!(msg.ends_with("Or lower the FS multiplier or disable Hybrid-Phase for this file."), "{}", msg);
    }

    /// FLAC + FS32 is refused before the batch claims the converter, so nothing
    /// runs (other tests may hold the converter meanwhile; the message tells
    /// this refusal from "already in progress").
    #[test]
    fn flac_at_fs32_is_refused_before_the_batch_starts() {
        let mut s = settings(true);
        s.fs_multiplier = 32;
        let err = convert_batch(vec!["no-such-file.flac".into()], s, false).expect_err("FLAC + FS32 must be refused");
        assert!(err.contains("768 kHz"), "{}", err);
    }

    /// On Auto the refusal names the filter, not the slot value 2000000000.
    #[test]
    fn segmented_refusal_names_auto_and_rungs() {
        let mut s = settings(true);
        s.taps = crate::audio::ideal::AUTO_TAPS;
        let msg = too_long_message(40_000, 26_300, &s, true);
        assert!(msg.contains("with the Auto filter"), "{}", msg);
        assert!(!msg.contains("2000000000"), "{}", msg);
        s.taps = 30_000_000;
        assert!(too_long_message(40_000, 26_300, &s, true).contains("with 30M taps"));
    }

    #[test]
    fn refusal_with_polyphase_on_keeps_the_old_advice() {
        let msg = too_long_message(30_174, 26_300, &settings(true), false);
        assert!(!msg.contains("Polyphase"), "{}", msg);
        assert!(msg.ends_with("Lower the FS multiplier or disable Hybrid-Phase for this file."));
    }

    /// The 1.8.2 report: Hybrid-Phase off, and the message still said to
    /// disable it.
    #[test]
    fn refusal_does_not_advise_disabling_hybrid_when_it_is_off() {
        let mut s = settings(false);
        s.hybrid_phase = false;
        let msg = too_long_message(4254, 1370, &s, false);
        assert!(!msg.contains("Hybrid"), "{}", msg);
        assert!(msg.ends_with("Or lower the FS multiplier for this file."), "{}", msg);
    }

    /// On the segmented route the length no longer matters: a refusal there
    /// is the filter's, and says to pick a smaller one.
    #[test]
    fn segmented_refusal_points_at_the_filter() {
        let msg = too_long_message(9000, 6700, &settings(true), true);
        assert!(msg.starts_with("Not enough RAM for this filter"), "{}", msg);
        assert!(msg.contains("with 30M taps"), "{}", msg);
        assert!(msg.contains("Choose a smaller filter"), "{}", msg);
        assert!(!msg.contains("Hybrid"), "{}", msg);
    }
}

#[cfg(test)]
mod soak_tests {
    use super::*;
    use crate::audio::converter::types::LabFeatures;

    /// Memory soak: drive the REAL conversion pipeline (decode → AA →
    /// polyphase GPU/CPU → hybrid blend → encode → verify) over a batch of
    /// actual files and log the process-memory curve after every file.
    /// The [MEM] lines tell leak (monotonic growth) apart from a high but
    /// stable peak.
    ///
    /// Ignored by default — heavy and environment-dependent. Run with:
    ///   AE_SOAK_SRC=E:\MUSIC AE_SOAK_WORK=<dir> AURA_FILTER_DIR=<repo>\fir-optimizer\output \
    ///   cargo test --release mem_soak -- --ignored --nocapture
    /// Optional: AE_SOAK_FILES (default 8), AE_SOAK_GPU / AE_SOAK_HYBRID /
    /// AE_SOAK_AA (default 1), AE_SOAK_TAPS (default 30000000),
    /// AE_SOAK_HEADROOM (dB, default -3), AE_SOAK_FS (multiplier, default 8),
    /// AE_SOAK_SUBSONIC (corner in Hz, default 0 = off).
    /// Lab passes are off unless asked for, one flag each:
    /// AE_SOAK_LAB_DECLIP / _ISP / _TFS / _ALPHA / _AHR, and AE_SOAK_PFR.
    /// That is what makes this the only way to run a full-chain conversion
    /// without the window — which is how the declipper is measured end to
    /// end against the same file the analysis scripts read.
    /// AE_SOAK_ALBUM=1 converts the batch with album level on, the output-peak
    /// probe installed as the application installs it; the copied files keep
    /// their tags, so an album copied whole is one album here too.
    #[test]
    #[ignore]
    fn mem_soak_convert_batch() {
        let flag = |name: &str, default: bool| -> bool {
            std::env::var(name)
                .map(|v| v != "0" && !v.eq_ignore_ascii_case("false"))
                .unwrap_or(default)
        };
        let src_dir = std::env::var("AE_SOAK_SRC").unwrap_or_else(|_| "E:\\MUSIC".into());
        let work_dir = std::env::var("AE_SOAK_WORK")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir().join("ae_mem_soak"));
        let n_files: usize = std::env::var("AE_SOAK_FILES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(8);

        std::fs::create_dir_all(&work_dir).expect("cannot create soak work dir");

        // Copy the N smallest mp3/flac sources into the work dir so outputs
        // and HPSS caches never touch the user's music folder.
        let mut sources: Vec<(u64, std::path::PathBuf)> = std::fs::read_dir(&src_dir)
            .expect("cannot read AE_SOAK_SRC")
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.path()
                    .extension()
                    .and_then(|x| x.to_str())
                    .map(|x| matches!(x.to_ascii_lowercase().as_str(), "mp3" | "flac"))
                    .unwrap_or(false)
            })
            .filter_map(|e| e.metadata().ok().map(|m| (m.len(), e.path())))
            .collect();
        sources.sort_by_key(|(len, _)| *len);
        let mut paths: Vec<String> = Vec::new();
        for (_, src) in sources.iter().take(n_files) {
            let dst = work_dir.join(src.file_name().unwrap());
            std::fs::copy(src, &dst).expect("copy source file");
            paths.push(dst.to_string_lossy().to_string());
        }
        assert!(!paths.is_empty(), "no source files found in {}", src_dir);

        let settings = ConvertSettings {
            out_rate: 0, // resolved per file from fs_multiplier
            fs_multiplier: std::env::var("AE_SOAK_FS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(8),
            taps: std::env::var("AE_SOAK_TAPS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(30_000_000),
            auto_shift: true,
            precision: 64,
            custom_filter_path: None,
            use_gpu: flag("AE_SOAK_GPU", true),
            // Off sends the file down the standard (rubato + post-FIR)
            // route instead, which is the other half of process.rs and
            // was reachable from the app but not from here.
            use_fir_resampling: flag("AE_SOAK_PFR", true),
            apodizing: 0,
            headroom_db: std::env::var("AE_SOAK_HEADROOM")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(-3.0),
            adaptive_apodizer: flag("AE_SOAK_AA", true),
            hybrid_phase: flag("AE_SOAK_HYBRID", true),
            iir_dc_blocking: false,
            lab: LabFeatures {
                declip: flag("AE_SOAK_LAB_DECLIP", false),
                isp: flag("AE_SOAK_LAB_ISP", false),
                tfs_phase: flag("AE_SOAK_LAB_TFS", false),
                continuous_alpha: flag("AE_SOAK_LAB_ALPHA", false),
                adaptive_headroom: flag("AE_SOAK_LAB_AHR", false),
                // The soak harness has no geometry to offer, so XTC stays down: it is
                // the one stage that needs a measured room, and a default triangle would
                // make the soak test a test of an invented listener.
                xtc: false,
                xtc_geometry: Default::default(),
                cue_params: None,
                ambience_step: None,
                stage: Default::default(),
                hp_sens: 0,
                eq: None,
            },
            subsonic_hz: std::env::var("AE_SOAK_SUBSONIC")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0),
            // Multistage by default; AURA_MULTISTAGE=0 soaks the single-stage route.
            rack_sig: None,
            upsampler: crate::audio::converter::dsp::multistage::UpsamplerMode::from_env(),
            dsd: None,
        };

        crate::aelog!(
            "[SOAK] {} files | GPU={} | hybrid={} | AA={} | taps={}",
            paths.len(),
            settings.use_gpu,
            settings.hybrid_phase,
            settings.adaptive_apodizer,
            settings.taps
        );
        crate::aelog!(
            "[SOAK] headroom={} dB | stages: declip={} isp={} tfs={} alpha={} ahr={}",
            settings.headroom_db,
            settings.lab.declip,
            settings.lab.isp,
            settings.lab.tfs_phase,
            settings.lab.continuous_alpha,
            settings.lab.adaptive_headroom
        );
        crate::audio::memory::log_process_memory("soak start");

        let album_level = flag("AE_SOAK_ALBUM", false);
        if album_level {
            crate::audio::converter::album::install_peak_probe(
                crate::player::album_probe::converter_probe,
            );
        }
        convert_batch(paths, settings, album_level).expect("convert_batch failed to start");
        while is_running() {
            std::thread::sleep(std::time::Duration::from_secs(2));
        }

        crate::audio::memory::log_process_memory("soak end (before drop of states)");
        let statuses = get_file_statuses(0);
        crate::aelog!("[SOAK] final statuses: {}", statuses);
    }

    /// One A/B render through the real batch path with the converter page's
    /// defaults, so two runs differ only in `AURA_MULTISTAGE` (Single or Multi).
    ///
    /// Ignored by default. Run with:
    ///   AURA_AB_IN=<source file> AURA_AB_OUT=<dir> AURA_AB_NAME=<output.flac> \
    ///   AURA_AB_PHASE=linear|tfs|hybrid AURA_MULTISTAGE=0|1 AURA_FILTER_DIR=<blobs> \
    ///   cargo test --profile fast --bins ab_render -- --ignored --nocapture
    /// The source is copied into `<dir>\work\` (outputs and caches never touch
    /// the music folder) and the finished FLAC is moved to `<dir>\<name>`.
    /// The page's defaults: 30M, FS ×8, Gentle apodizing, −0.5 dB, AA, PFR,
    /// declip, ISP, adaptive headroom, subsonic 15 Hz, TFS, album level; the
    /// GPU only when `AURA_AB_GPU=1` (both modes then take the same device).
    #[test]
    #[ignore]
    fn ab_render() {
        // AURA_AB_SEED=1: a seeded dither, so two renders can be compared bit for bit.
        if std::env::var_os("AURA_AB_SEED").is_some() {
            crate::audio::converter::dsp::dither::TEST_SEED.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{} is not set", name));
        let src = std::path::PathBuf::from(var("AURA_AB_IN"));
        let out_dir = std::path::PathBuf::from(var("AURA_AB_OUT"));
        let name = var("AURA_AB_NAME");
        // Hybrid-Phase is the page's switch with TFS off (TFS replaces it for the file).
        let (tfs, hybrid) = match var("AURA_AB_PHASE").to_ascii_lowercase().as_str() {
            "linear" => (false, false),
            "tfs" => (true, false),
            "hybrid" => (false, true),
            other => panic!("AURA_AB_PHASE: linear, tfs or hybrid, not {}", other),
        };
        let use_gpu = std::env::var("AURA_AB_GPU").map(|v| v == "1").unwrap_or(false);

        let work = out_dir.join("work").join(name.trim_end_matches(".flac"));
        let _ = std::fs::remove_dir_all(&work);
        std::fs::create_dir_all(&work).expect("cannot create the work dir");
        let copy = work.join(src.file_name().expect("AURA_AB_IN has no file name"));
        std::fs::copy(&src, &copy).expect("copy source file");

        // AURA_AB_FS: the FS multiplier when not the page's ×8.
        let fs_multiplier = std::env::var("AURA_AB_FS").ok().and_then(|v| v.parse().ok()).unwrap_or(8);
        let settings = ConvertSettings {
            out_rate: 0,
            fs_multiplier,
            taps: 30_000_000,
            auto_shift: true,
            precision: 64,
            custom_filter_path: None,
            use_gpu,
            use_fir_resampling: true,
            apodizing: 1,
            headroom_db: -0.5,
            adaptive_apodizer: true,
            hybrid_phase: hybrid,
            iir_dc_blocking: false,
            lab: LabFeatures {
                declip: true,
                isp: true,
                tfs_phase: tfs,
                continuous_alpha: false,
                adaptive_headroom: true,
                xtc: false,
                xtc_geometry: Default::default(),
                cue_params: None,
                ambience_step: None,
                stage: Default::default(),
                hp_sens: 0,
                eq: None,
            },
            subsonic_hz: 15,
            rack_sig: None,
            upsampler: crate::audio::converter::dsp::multistage::UpsamplerMode::from_env(),
            dsd: None,
        };
        // AURA_AB_TAPS: a ladder label ("1G", "Auto" = the track's own ideal filter); AURA_AB_RACK=anton: the
        // player rack of 12.11 (no apodizing, subsonic 10 Hz, XTC at his geometry).
        let mut settings = settings;
        if let Ok(t) = std::env::var("AURA_AB_TAPS") {
            use crate::audio::converter::dsp::filter::{taps_label, AUTO_TAPS, TAP_LADDER};
            settings.taps = if t == "Auto" {
                AUTO_TAPS
            } else {
                TAP_LADDER.iter().copied().find(|&n| taps_label(n) == Some(t.as_str())).expect("AURA_AB_TAPS")
            };
        }
        if std::env::var("AURA_AB_RACK").as_deref() == Ok("anton") {
            settings.apodizing = 0;
            settings.subsonic_hz = 10;
            settings.lab.xtc = true;
            settings.lab.xtc_geometry = crate::audio::converter::types::XtcGeometry {
                speaker_span_mm: 1600.0,
                left_distance_mm: 1096.5856099730654,
                right_distance_mm: 1096.5856099730654,
                head_width_mm: 180.0,
            };
        }
        crate::aelog!(
            "[AB] {} | taps={} | upsampler={:?} | tfs={} | hybrid={} | gpu={}",
            name,
            settings.taps,
            settings.upsampler,
            tfs,
            hybrid,
            use_gpu
        );

        crate::audio::converter::album::install_peak_probe(crate::player::album_probe::converter_probe);
        let t0 = std::time::Instant::now();
        convert_batch(vec![copy.to_string_lossy().to_string()], settings, true)
            .expect("convert_batch failed to start");
        while is_running() {
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        let secs = t0.elapsed().as_secs_f64();

        let rendered: Vec<std::path::PathBuf> = std::fs::read_dir(&work)
            .expect("read the work dir")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p != &copy && p.extension().and_then(|x| x.to_str()) == Some("flac"))
            .collect();
        assert_eq!(rendered.len(), 1, "expected one output, got {:?}; {}", rendered, get_file_statuses(0));
        let dst = out_dir.join(&name);
        let _ = std::fs::remove_file(&dst);
        std::fs::rename(&rendered[0], &dst).expect("move the output");
        println!(
            "[AB] {} <- {} | {:.1} s wall clock",
            dst.display(),
            rendered[0].file_name().unwrap().to_string_lossy(),
            secs
        );
    }
}

#[cfg(test)]
pub(crate) mod end_to_end_tests {
    use super::*;
    use crate::audio::converter::types::LabFeatures;

    /// A 16-bit stereo WAV of `n` frames at `rate`: a quiet 1 kHz tone.
    fn write_wav(path: &std::path::Path, rate: u32, n: usize) {
        let mut b = Vec::with_capacity(44 + n * 4);
        let data_len = (n * 4) as u32;
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data_len).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes()); // PCM
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * 4).to_le_bytes());
        b.extend_from_slice(&4u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data_len.to_le_bytes());
        for i in 0..n {
            let s = ((i as f64 * 2.0 * std::f64::consts::PI * 1000.0 / rate as f64).sin() * 8000.0) as i16;
            b.extend_from_slice(&s.to_le_bytes());
            b.extend_from_slice(&s.to_le_bytes());
        }
        std::fs::write(path, b).unwrap();
    }

    /// The whole batch path on a real file, as the window starts it: a short
    /// WAV goes in, a FLAC at twice its rate and twice its length comes out
    /// beside it. The filter is the test's own (the designed ones are not in
    /// the repository): a short windowed sinc, the custom-filter route. CI
    /// runs it on Linux and macOS too.
    #[test]
    fn kept_album_tracks_are_let_go_and_their_failures_stay() {
        let prepared = || PreparedAudio {
            audio_l: vec![0.0; 4],
            audio_r: vec![0.0; 4],
            sample_rate: 44_100,
            source_channels: 2,
            total_input_samples: 4,
            artist: String::new(),
            title: String::new(),
            apod_tag: None,
            aa_ui: None,
            lab_tags: Vec::new(),
            lab_chain: Vec::new(),
            true_peak_target_dbtp: -0.5,
            lab_outcomes: Vec::new(),
            album: None,
            seg_plan: None,
            hp_net: None,
        };
        let kept = |entries: Vec<(usize, bool)>| -> HashMap<usize, KeptPrep> {
            entries
                .into_iter()
                .map(|(idx, ok)| {
                    let result = if ok { Ok((prepared(), 352_800)) } else { Err("no".to_string()) };
                    (idx, KeptPrep { result, _ticket: None })
                })
                .collect()
        };
        let mut scans: HashMap<usize, AlbumScan> = HashMap::new();
        scans.insert(0, AlbumScan { levels: HashMap::new(), kept: kept(vec![(1, true), (2, true), (3, false)]) });
        scans.insert(1, AlbumScan { levels: HashMap::new(), kept: kept(vec![(5, true)]) });

        let (tracks, _mb) = let_go_kept(&mut scans);
        assert_eq!(tracks, 3, "every prepared track of every album goes");
        assert!(scans[&0].kept.keys().eq([3usize].iter()), "the failure stays: it is not prepared again");
        assert!(scans[&1].kept.is_empty());
        assert_eq!(let_go_kept(&mut scans).0, 0, "nothing left to let go");
    }

    /// One batch at a time: the tests that start one take turns.
    pub(crate) static ONE_BATCH: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// The custom-filter route at ×2 with the test's own filter (the designed
    /// ones are not in the repository): a windowed sinc (Blackman) at the
    /// source's Nyquist, DC = 1, written into `dir`. Hybrid-Phase takes its
    /// minimum-phase twin from the filter folder: written there as the 5k
    /// blob for 88.2 kHz (`AURA_FILTER_DIR`, a folder of the test run's own).
    fn settings_of(dir: &std::path::Path, hybrid_phase: bool) -> ConvertSettings {
        let taps = 511usize;
        let half = (taps / 2) as f64;
        let mut h: Vec<f64> = (0..taps)
            .map(|i| {
                let x = i as f64 - half;
                let sinc = if x == 0.0 { 1.0 } else { (std::f64::consts::PI * x / 2.0).sin() / (std::f64::consts::PI * x / 2.0) };
                let w = 2.0 * std::f64::consts::PI * i as f64 / (taps - 1) as f64;
                sinc * (0.42 - 0.5 * w.cos() + 0.08 * (2.0 * w).cos())
            })
            .collect();
        let sum: f64 = h.iter().sum();
        h.iter_mut().for_each(|v| *v /= sum);
        let filter = dir.join("filter.npy");
        crate::audio::dsp_core::save_npy_f64(&filter, &h).unwrap();
        if hybrid_phase {
            let blobs = std::env::temp_dir().join(format!("aura-e2e-filters-{}", std::process::id()));
            std::fs::create_dir_all(&blobs).unwrap();
            let min = crate::audio::dsp_core::to_minimum_phase(&h);
            crate::audio::dsp_core::save_npy_f64(&blobs.join("fir_5k_88200_minimum_phase.npy"), &min).unwrap();
            std::env::set_var("AURA_FILTER_DIR", &blobs);
        }
        ConvertSettings {
            out_rate: 0,
            fs_multiplier: 2,
            taps: if hybrid_phase { 5_000 } else { taps },
            auto_shift: true,
            precision: 64,
            custom_filter_path: Some(filter.to_string_lossy().to_string()),
            use_gpu: false,
            use_fir_resampling: true,
            apodizing: 0,
            headroom_db: -0.5,
            adaptive_apodizer: false,
            hybrid_phase,
            iir_dc_blocking: false,
            lab: LabFeatures::default(),
            subsonic_hz: 0,
            rack_sig: None,
            upsampler: crate::audio::converter::dsp::multistage::UpsamplerMode::Single,
            dsd: None,
        }
    }

    /// Converts `src` as the window does and waits for the batch's end.
    fn run(src: &std::path::Path, settings: &ConvertSettings) {
        convert_files(vec![src.to_string_lossy().to_string()], settings.clone()).expect("the batch starts");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while is_running() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!is_running(), "the batch ends within 60 s");
    }

    #[test]
    fn a_short_wav_converts_to_a_flac_of_the_right_rate_and_length() {
        let _one = ONE_BATCH.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let (rate, n) = (44_100u32, 22_050usize);
        let src = dir.path().join("tone.wav");
        write_wav(&src, rate, n);
        let settings = settings_of(dir.path(), false);
        run(&src, &settings);

        let flacs: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "flac"))
            .collect();
        assert_eq!(flacs.len(), 1, "one FLAC beside the source; statuses: {}", get_file_statuses(0));
        let out = crate::audio::converter::decode::decode_file(&flacs[0]).expect("the FLAC decodes");
        assert_eq!(out.sample_rate, rate * 2);
        assert_eq!(out.samples_l.len(), n * 2, "twice the source's length");
        assert_eq!(out.samples_r.len(), n * 2);
        let peak = out.samples_l.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        assert!(peak > 0.1 && peak < 1.0, "the tone is there, not clipped: peak {peak}");

        // A tagged FLAC with a cover, in a batch of its own (one batch at a
        // time): the render carries the source's tags and its picture.
        use crate::audio::converter::source_tags;
        let sub = dir.path().join("tagged");
        std::fs::create_dir(&sub).unwrap();
        let src = sub.join("song.flac");
        let tone: Vec<f64> = (0..n).map(|i| (i as f64 * 0.05).sin() * 0.3).collect();
        let tags: Vec<(String, String)> =
            [("ALBUM", "Album"), ("ARTIST", "Band"), ("TITLE", "Song"), ("TRACKNUMBER", "4"), ("REPLAYGAIN_TRACK_GAIN", "-2 dB")]
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
        let cover = source_tags::Picture {
            kind: source_tags::FRONT_COVER,
            mime: "image/jpeg".into(),
            description: String::new(),
            width: 0,
            height: 0,
            depth: 0,
            colors: 0,
            data: (0..4000u32).map(|i| (i * 13) as u8).collect(),
        };
        crate::audio::converter::encode::encode_flac(&tone, &tone, rate, &src, &tags, std::slice::from_ref(&cover)).unwrap();
        run(&src, &settings);
        let render = std::fs::read_dir(&sub)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .find(|p| *p != src && p.extension().is_some_and(|x| x == "flac"))
            .expect("the render beside its source");
        let got = source_tags::read(&render);
        assert_eq!(got.text, tags[..4].to_vec(), "the source's tags, not its ReplayGain");
        assert_eq!(got.pictures, vec![cover]);
        assert!(crate::audio::converter::stamp::playable(&render), "still a valid render");
    }

    /// The batch with Hybrid-Phase takes the track's drum kit (the lists the
    /// player has for the same file, here put in as the separation's) and
    /// stamps it; without lists the detector alone, stamped `v6`. The kit's
    /// hits in a wall of synths change the render.
    #[test]
    fn hybrid_phase_renders_with_the_players_drum_kit_and_says_so() {
        use crate::audio::converter::stamp::{read_render_stamp, KEY_HP_NET};
        use crate::spatial::netkick::{ForRender, Hit, Kicks, Lists, TEST_LISTS};
        let _one = ONE_BATCH.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let rate = 44_100u32;
        let x = crate::audio::hpss_native::synth_wall(6 * rate as usize, rate, 3);
        let y: Vec<f64> = x.iter().map(|v| 0.7 * v).collect();
        let settings = settings_of(dir.path(), true);
        let mut made = Vec::new();
        for (sub, kit) in [("v6", false), ("kit", true)] {
            let d = dir.path().join(sub);
            std::fs::create_dir(&d).unwrap();
            let src = d.join("wall.flac");
            crate::audio::converter::encode::encode_flac(&x, &y, rate, &src, &[], &[]).unwrap();
            let path = src.to_string_lossy().to_string();
            if kit {
                let fr = rate as f64 / 512.0;
                let list = |at: &[f64]| Kicks { hits: at.iter().map(|s| Hit { frame: (s * fr) as u32, conf: 1.0 }).collect() };
                let lists = Lists { kicks: list(&[3.5, 4.5]), pieces: list(&[4.0, 5.0]) };
                TEST_LISTS.lock().unwrap().push((path.clone(), ForRender { lists, from: "drumsep".into(), kit: true }));
            }
            run(&src, &settings);
            TEST_LISTS.lock().unwrap().retain(|(p, _)| *p != path);
            let render = std::fs::read_dir(&d)
                .unwrap()
                .filter_map(|e| e.ok().map(|e| e.path()))
                .find(|p| *p != src && p.extension().is_some_and(|x| x == "flac"))
                .unwrap_or_else(|| panic!("{sub}: the render beside its source; statuses: {}", get_file_statuses(0)));
            let tags = read_render_stamp(&render).unwrap().expect("a stamped render");
            let net = tags.iter().find(|(k, _)| k == KEY_HP_NET).map(|(_, v)| v.clone());
            assert_eq!(net.as_deref(), Some(if kit { "kit:drumsep" } else { "v6" }));
            assert!(crate::audio::converter::stamp::playable(&render), "{sub}: a valid render (no kit in the tests)");
            let out = crate::audio::converter::decode::decode_file(&render).unwrap();
            assert_eq!(out.samples_l.len(), x.len() * 2);
            made.push(out.samples_l);
        }
        assert!(made[0] != made[1], "the kit's hits change the render");
    }

    /// SHA-256 of the audio of a fixed set of renders (no HP, HP from the
    /// detector alone), to compare two builds by hand: run on each with
    /// `--ignored --nocapture` and diff the lines.
    #[test]
    #[ignore]
    fn render_hashes() {
        use sha2::{Digest, Sha256};
        let dir = tempfile::tempdir().unwrap();
        let rate = 44_100u32;
        let n = 4 * rate as usize;
        let mut s = 0x9e37_79b9_7f4a_7c15u64;
        let mut rnd = move || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 11) as f64 / (1u64 << 53) as f64 - 0.5
        };
        let mut l = vec![0.0f64; n];
        let mut at = 0usize;
        while at < n {
            let f = 80.0 + 2_000.0 * (rnd() + 0.5);
            for k in 0..(0.2 * rate as f64) as usize {
                if at + k >= n {
                    break;
                }
                let t = k as f64 / rate as f64;
                l[at + k] += 0.3 * (-t * 15.0).exp() * (2.0 * std::f64::consts::PI * f * t).sin() + 0.02 * rnd();
            }
            at += ((0.1 + 0.3 * (rnd() + 0.5)) * rate as f64) as usize;
        }
        let r: Vec<f64> = l.iter().map(|v| 0.8 * v).collect();
        let taps = 511usize;
        let half = (taps / 2) as f64;
        let mut h: Vec<f64> = (0..taps)
            .map(|i| {
                let x = i as f64 - half;
                let sinc = if x == 0.0 { 1.0 } else { (std::f64::consts::PI * x / 2.0).sin() / (std::f64::consts::PI * x / 2.0) };
                let w = 2.0 * std::f64::consts::PI * i as f64 / (taps - 1) as f64;
                sinc * (0.42 - 0.5 * w.cos() + 0.08 * (2.0 * w).cos())
            })
            .collect();
        let sum: f64 = h.iter().sum();
        h.iter_mut().for_each(|v| *v /= sum);
        let filter = dir.path().join("filter.npy");
        crate::audio::dsp_core::save_npy_f64(&filter, &h).unwrap();
        let min = crate::audio::dsp_core::to_minimum_phase(&h);
        for rate_out in [88_200u32, 176_400] {
            crate::audio::dsp_core::save_npy_f64(&dir.path().join(format!("fir_5k_{rate_out}_minimum_phase.npy")), &min).unwrap();
        }
        std::env::set_var("AURA_FILTER_DIR", dir.path());
        crate::audio::converter::dsp::dither::TEST_SEED.store(true, std::sync::atomic::Ordering::Relaxed);
        for (name, hybrid, mult, dc) in [("plain-x2", false, 2u32, false), ("dc-x4", false, 4, true), ("hp-x2", true, 2, false), ("hp-x4", true, 4, false)] {
            let d = dir.path().join(name);
            std::fs::create_dir(&d).unwrap();
            let src = d.join("t.flac");
            crate::audio::converter::encode::encode_flac(&l, &r, rate, &src, &[], &[]).unwrap();
            let settings = ConvertSettings {
                out_rate: 0,
                fs_multiplier: mult,
                taps: if hybrid { 5_000 } else { taps },
                auto_shift: true,
                precision: 64,
                custom_filter_path: Some(filter.to_string_lossy().to_string()),
                use_gpu: false,
                use_fir_resampling: true,
                apodizing: 0,
                headroom_db: -0.5,
                adaptive_apodizer: false,
                hybrid_phase: hybrid,
                iir_dc_blocking: dc,
                lab: LabFeatures::default(),
                subsonic_hz: 0,
                rack_sig: None,
                upsampler: crate::audio::converter::dsp::multistage::UpsamplerMode::Single,
                dsd: None,
            };
            convert_files(vec![src.to_string_lossy().to_string()], settings).expect("the batch starts");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
            while is_running() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let render = std::fs::read_dir(&d)
                .unwrap()
                .filter_map(|e| e.ok().map(|e| e.path()))
                .find(|p| *p != src && p.extension().is_some_and(|x| x == "flac"))
                .expect("the render");
            let out = crate::audio::converter::decode::decode_file(&render).unwrap();
            let mut hash = Sha256::new();
            for (a, b) in out.samples_l.iter().zip(&out.samples_r) {
                hash.update(a.to_bits().to_le_bytes());
                hash.update(b.to_bits().to_le_bytes());
            }
            let hex: String = hash.finalize().iter().map(|b| format!("{:02x}", b)).collect();
            println!("RENDER_HASH {name} {} {hex}", out.samples_l.len());
        }
    }
}

#[cfg(test)]
mod skip_render_tests {
    use super::skip_render;

    /// Convert all leaves one of our renders as it is; a file converted on
    /// its own goes ahead, and anyone's 384 kHz file converts in a batch.
    #[test]
    fn a_batch_leaves_our_renders_and_a_single_convert_goes_ahead() {
        let dir = tempfile::tempdir().unwrap();
        let ours = dir.path().join("Track_AE_-_48k→384k_-_Kaiser_1G.flac");
        let theirs = dir.path().join("Track 384k.flac");
        std::fs::write(&ours, b"fLaC").unwrap();
        std::fs::write(&theirs, b"fLaC").unwrap();
        assert!(skip_render(3, &ours).is_some_and(|n| n.starts_with("Already an AuraEngine render (48k→384k)")));
        assert_eq!(skip_render(1, &ours), None);
        assert_eq!(skip_render(3, &theirs), None);
    }
}
