//! What the fronts can ask the engine, as plain functions: the desktop app's
//! `#[tauri::command]`s and the streamer's web API are thin wrappers around
//! these. The checks that keep a bad request out of the engine live here, so
//! both fronts have them.
//!
//! Everything here may wait, for the player's lock or the disk: the caller
//! keeps it off any thread that must not wait.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::player::controller::{self, RepeatMode};
use crate::player::settings::PlayerSettings;

/// `{ tracks: [...], errors: ["Cannot open …", …] }` — the readable files
/// are queued even when some are not. `list`: the playlist they are in
/// (what plays next never leaves it).
pub fn player_add(paths: Vec<String>, list: Option<u64>) -> Value {
    let asked = paths.len();
    let (added, errors) = controller::get().add(paths, list);
    crate::aelog!("[UI] add: {} of {} file(s) readable", added.len(), asked);
    for e in &errors {
        crate::aelog!("[UI] add: {}", e);
    }
    serde_json::json!({ "tracks": added, "errors": errors })
}

pub fn player_remove(id: u64) {
    controller::get().remove(id);
}

/// The list's new order (a row dragged): the track ids from the top.
pub fn player_reorder(ids: Vec<u64>) {
    controller::get().reorder(ids);
}

pub fn player_clear() {
    controller::get().clear();
}

pub fn player_play(id: Option<u64>) {
    crate::aelog!("[UI] play {:?}", id);
    crate::player::firperf::mark();
    controller::get().play(id);
}

/// The last session's track made ready on pause at `seconds` (nothing
/// plays; Play goes on there). False when something plays already.
pub fn player_cue_at(id: u64, seconds: f64) -> bool {
    crate::aelog!("[UI] ready {} at {:.2} s", id, seconds);
    controller::get().cue_at(id, seconds)
}

pub fn player_pause() {
    controller::get().pause();
}

pub fn player_stop() {
    controller::get().stop();
}

pub fn player_next() {
    crate::player::firperf::mark();
    controller::get().next();
}

pub fn player_prev() {
    crate::player::firperf::mark();
    controller::get().prev();
}

pub fn player_seek(seconds: f64) {
    crate::player::firperf::mark();
    controller::get().seek(seconds);
}

/// The amplitude of a list entry's file for the seek bar
/// (`player::waveform`): read once, kept. Err for a stream or an unreadable
/// file (the bar stays a plain line) and when another track was asked for
/// meanwhile.
pub fn player_waveform(id: u64) -> Result<crate::player::waveform::Waveform, String> {
    let path = controller::get().track_path(id).ok_or("No such track")?;
    if path.starts_with("http://") || path.starts_with("https://") {
        return Err("A stream has no waveform".into());
    }
    crate::player::waveform::get(&path)
}

/// The amplitude of a file played while it downloads, for the seek bar: its
/// stream's address (`aura-growing:<size>[:<skip_ms>]:<path>`), only a path
/// the app put on the list (`radio::growing::allow`). What is on the disk
/// now, over the whole track's length (`waveform::growing`); asked again as
/// it grows.
pub fn player_waveform_growing(url: &str) -> Result<crate::player::waveform::Growing, String> {
    use crate::player::radio::growing;
    let (size, _, path) = growing::parse(url).ok_or("Not a growing file's address")?;
    if !growing::allowed(&path) {
        return Err("Not a file the app downloads".into());
    }
    crate::player::waveform::growing(&path, size)
}

pub fn player_set_volume(db: f64) {
    crate::aelog!("[UI] volume: {db} dB");
    controller::get().set_volume(db);
}

/// Cue Consistency's parameters, live (its SET window): taken at the stage's
/// next frame, nothing rebuilt; heard when that render plays.
pub fn player_set_cue(params: crate::player::cue::CueParams) {
    crate::player::cue::control().set(params);
}

/// What Cue Consistency reads and plays now, for its SET window.
pub fn player_cue_view() -> crate::player::cue::CueView {
    // The view read where the track is heard, not where the render has got to.
    let heard = crate::player::controller::get().heard().map(|(_, _, s, _)| s);
    crate::player::cue::control().view_heard(heard)
}

/// The listener's EQ, live (the EQ window, while a band moves): heard
/// within a period or two, crossfaded, nothing rebuilt. The reply is the
/// window's status line: on or not, the gain mode's level, the rate it is
/// designed for, and how far a full-scale tone may go over 0 dBFS.
pub fn player_set_eq(eq: crate::audio::converter::dsp::eq::EqState) -> crate::player::output::EqReply {
    let r = controller::get().set_eq(eq);
    crate::aelog!(
        "[UI] eq: {} gain {:+.2} dB at {} Hz, clip risk {:.2} dB",
        if r.active { "on" } else { "off" },
        r.gain_db,
        r.rate,
        r.clip_risk_db
    );
    r
}

/// One entry in the `rendered` map: track id → path of its converted file
/// (null means play live for that track).
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderedItem {
    pub id: u64,
    pub path: Option<String>,
}

/// `instant_start`: the player menu's Instant start tick, which the page sends
/// with the rack. A setting of the player's own, not the rack's: it makes no
/// variant and no Apply, so it is not in `PlayerSettings`.
/// A stream plays the rack, its length too (Anton 2.10): its own linear
/// filter no longer keeps it waiting (`stream_linear`), so streams have no
/// length of their own to send.
/// `lower_taps`: the Resolution pane's "Lower taps when the CPU can't keep
/// up" tick — the player's own as well, sent with the rack.
/// `prepare_ahead`: the player menu's "Prepare next track early" tick — the
/// player's own too; not the rack's, so not in the render stamp.
pub fn player_set_settings(
    mut settings: PlayerSettings,
    rendered: Option<Vec<RenderedItem>>,
    instant_start: Option<bool>,
    lower_taps: Option<bool>,
    prepare_ahead: Option<bool>,
) -> Result<(), String> {
    if let Some(on) = instant_start {
        controller::get().set_instant_start(on);
    }
    if let Some(on) = prepare_ahead {
        controller::get().set_prepare_ahead(on);
    }
    if let Some(on) = lower_taps {
        controller::get().set_lower_taps(on);
    }
    // A setting saved before 2.0.1 may name 100M–1G: Auto took their place.
    settings.taps = crate::audio::converter::dsp::filter::normalize_taps(settings.taps);
    if ![2, 4, 8, 16, 32].contains(&settings.fs_multiplier) {
        return Err(format!("Unsupported FS multiplier {}", settings.fs_multiplier));
    }
    if settings.subsonic_hz != 0
        && !crate::audio::converter::apodize::SUBSONIC_CORNERS_HZ.contains(&settings.subsonic_hz)
    {
        return Err(format!("Subsonic filter: unsupported corner {} Hz", settings.subsonic_hz));
    }
    settings.output.check()?;
    // The EQ goes live, not with the rack (and not into this line).
    if let Some(eq) = settings.eq.take() {
        controller::get().set_eq(eq);
    }
    crate::aelog!("[UI] settings: {:?}", settings);
    // The `rendered` map replaces the whole track→file mapping when present.
    // Each entry says which converted file to play for a given track id; absent
    // tracks (or null paths) play live. The controller applies it alongside the
    // DSP settings — one Apply, not two.
    //
    // When only the rendered map changes (settings identical) set_settings
    // returns false without sending Job::Apply. We call apply() explicitly
    // when the playing track's file changed, so a finished conversion is
    // picked up even when the rack was not touched — and only then: the page
    // resends the map as rows come and go, and an Apply rebuilds (from disk:
    // restarts) what plays.
    if let Some(r) = rendered {
        let map: Vec<(u64, Option<String>)> = r.into_iter().map(|e| (e.id, e.path)).collect();
        let on_air = controller::get().set_rendered(map);
        let changed = controller::get().set_settings(settings);
        if !changed && on_air {
            controller::get().apply();
        }
    } else {
        controller::get().set_settings(settings);
    }
    Ok(())
}

/// The length a stream plays with rack `settings` on a stream at `src_rate`
/// (the rack's, or the nearest installed one), and the stream's own linear
/// filter of it made now, ahead of the stream (`radio::chain::prepare_ahead`:
/// once, then kept; what was being made ahead for another rack stops).
fn stream_length_ahead(settings: &PlayerSettings, rate: u32) -> Option<usize> {
    use crate::player::radio::chain as live_chain;
    let plays = live_chain::installed_length(settings, rate);
    match plays {
        Some(taps) => live_chain::prepare_ahead(&PlayerSettings { taps, ..settings.clone() }, rate, live_chain::stream_odd(settings)),
        None => crate::audio::converter::dsp::lab::stream_linear::prepare_ahead(None),
    }
    plays
}

/// What a stream waits for before its first sound with rack `settings`, on a
/// stream at `src_rate` (the 44.1 kHz family when none plays) — reckoned by
/// the radio's own plan (`radio::chain::filter_wait`) for the length that
/// plays (`plays`: the rack's, or the nearest installed; null: none is). The
/// page asks it as the radio is shown and as the rack changes: the stream's
/// own linear filter of that length is made then, ahead of the stream, and
/// `preparing` says while one is being made (the status's `radio.preparing`
/// too).
pub fn radio_stream_wait(settings: PlayerSettings, src_rate: Option<u32>) -> Result<String, String> {
    use crate::player::radio::chain as live_chain;
    let rate = src_rate.filter(|&r| r > 0).unwrap_or(44_100);
    let plays = stream_length_ahead(&settings, rate);
    let wait = match plays {
        Some(taps) => Some(live_chain::filter_wait(&PlayerSettings { taps, ..settings.clone() }, rate)?),
        None => None,
    };
    Ok(serde_json::json!({
        "rate": rate,
        "plays": plays,
        "label": plays.and_then(crate::audio::converter::dsp::filter::taps_label),
        "needS": wait.map(|w| w.need_s),
        "lookAheadS": wait.map(|w| w.look_ahead_s),
        "preparing": crate::audio::converter::dsp::lab::stream_linear::preparing(),
    })
    .to_string())
}

pub fn player_status() -> Value {
    controller::get().status()
}

/// How this PC carries each real-time DSD modulator at each DoP rate, for the
/// output-format list: measured on the first ask (a second or so), cached for
/// the session; `remeasure` measures again.
pub fn player_dsd_capabilities(remeasure: Option<bool>) -> Value {
    controller::get().dsd_capabilities(remeasure.unwrap_or(false))
}

/// The radio experiment: play an internet radio stream (an http(s) address,
/// a .pls or .m3u playlist) through the rack. No button calls it yet.
pub fn player_radio(url: String) -> Result<(), String> {
    let url = url.trim().to_string();
    // A Soulseek download played while it grows (`radio::growing`): the
    // engine reads only a file the app allowed for it.
    if crate::player::radio::growing::parse(&url).is_some() {
        controller::get().radio(url);
        return Ok(());
    }
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("A stream address starts with http:// or https://".into());
    }
    crate::crash_report::known::remember(crate::crash_report::known::Kind::Url, &url);
    controller::get().radio(url);
    Ok(())
}

/// The input: listen to the player playing into Aura Player ASIO.
pub fn player_input_listen() {
    controller::get().input_listen();
}

/// The input: a player starting takes the player over (`on`), or not.
pub fn player_input_auto(on: bool) {
    controller::get().input_set_auto(on);
}

/// The tracks a dropped or picked CUE sheet stands for: each track of a file
/// it cuts in two or more under its own path (`cuesheet::track_path`), any
/// other file it names as the file.
pub fn player_cue_tracks(path: String) -> Vec<String> {
    use crate::audio::cuesheet;
    let cue = std::path::Path::new(&path);
    let Ok(sheet) = cuesheet::read(cue) else { return Vec::new() };
    let mut out: Vec<String> = Vec::new();
    for t in &sheet.tracks {
        let cut = sheet.tracks.iter().filter(|o| o.file == t.file).count() > 1;
        let p = if cut {
            let ext = t.file.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
            cuesheet::track_path(cue, t.number, &ext)
        } else {
            t.file.clone()
        };
        let p = p.display().to_string();
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// Check whether a list of file paths exist on disk (for restoring playlists:
/// conversion records whose output file is gone are dropped on restore).
pub fn player_paths_exist(paths: Vec<String>) -> Vec<bool> {
    paths.iter().map(|p| crate::audio::cuesheet::exists(std::path::Path::new(p))).collect()
}

/// Each converted file's state for the list: whether it is on disk, and
/// whether its stamp says it still is what its source sounds like in this
/// build (`tip`: why not). Reads the files' headers only.
pub fn player_render_checks(paths: Vec<String>) -> Vec<Value> {
    use crate::audio::converter::stamp;
    paths
        .iter()
        .map(|p| {
            let p = std::path::Path::new(p);
            if !p.exists() {
                return serde_json::json!({ "exists": false, "valid": false, "tip": null });
            }
            let v = stamp::check(p);
            serde_json::json!({ "exists": true, "valid": v == stamp::Verdict::Valid, "tip": v.tip() })
        })
        .collect()
}

pub fn player_devices() -> Result<Value, String> {
    let d = crate::player::output::list_devices()?;
    serde_json::to_value(d).map_err(|e| e.to_string())
}

/// The USB audio devices plugged in: `[{ usb: "245f:0815", product: "Mojo2" }]`.
/// The UI tells the DAC's model by them where the driver names none.
pub fn player_usb_audio() -> Result<Value, String> {
    serde_json::to_value(crate::player::output::usb_audio::list()).map_err(|e| e.to_string())
}

/// `None` (or an empty id) follows the system default device.
pub fn player_set_device(id: Option<String>) {
    let id = id.filter(|s| !s.is_empty());
    crate::aelog!("[UI] device: {}", id.as_deref().unwrap_or("system default"));
    controller::get().set_device(id);
}

/// Return the current backend queue so a reloaded page can re-link its
/// playlist rows to the existing track ids without re-adding files (D2).
/// Each track names its playlist (`list`, null when added with none).
pub fn player_queue() -> Result<Value, String> {
    let tracks = controller::get().queue_with_lists();
    tracks
        .into_iter()
        .map(|(t, list)| {
            let mut v = serde_json::to_value(t).map_err(|e| e.to_string())?;
            v["list"] = serde_json::json!(list);
            Ok(v)
        })
        .collect::<Result<Vec<_>, String>>()
        .map(Value::Array)
}

/// Set the repeat mode ("off", "all", "one"). Persisted by the page.
pub fn player_set_repeat(mode: RepeatMode) {
    controller::get().set_repeat(mode);
}

/// How much sound the big player's visualization wants rendered ahead
/// (seconds; 0: none). Sent when the picture shown changes, not per frame.
pub fn player_set_vis_ahead(source: String, seconds: f64) {
    controller::get().set_vis_ahead(&source, seconds);
}

/// Register a per-track settings override. The next time this track id is
/// started (direct play, prefetch, or gapless hand-over) the supplied
/// settings are used instead of the global rack. Idempotent: calling again
/// replaces the previous override.
pub fn player_set_track_settings(id: u64, settings: PlayerSettings) {
    controller::get().set_track_settings(id, settings);
}

/// Remove a per-track settings override. Subsequent operations on this
/// track id revert to whatever the global rack holds at the time.
pub fn player_clear_track_settings(id: u64) {
    controller::get().clear_track_settings(id);
}

/// What the page reports about itself — a rejected command, an exception, a
/// module that would not load — goes into the same log as the engine's, so a
/// broken window leaves a trace in the console.
pub fn player_ui_log(level: String, message: String) {
    crate::aelog!("[UI] {}: {}", level, message);
}

/// Pre-flight: does this queue, at these settings, have every filter it needs?
///
/// Called when files are added and whenever the filter settings change, so a
/// missing blob is reported before the user waits through a conversion that
/// cannot happen. Reads only the container header of each file (no decode).
///
/// Returns JSON: `ok`, the exact `missing` filenames, the release `packs` that
/// contain them with direct download links, and `dest` — where to extract.
pub fn check_filters(
    paths: Vec<String>,
    fs_multiplier: u32,
    taps: u32,
    custom_filter_path: Option<String>,
    hybrid_phase: bool,
    tfs_phase: bool,
) -> String {
    use crate::audio::converter::dsp::filter as flt;

    let taps = flt::normalize_taps(taps as usize);
    let mut missing: Vec<serde_json::Value> = Vec::new();
    let mut packs: Vec<serde_json::Value> = Vec::new();
    // The blobs asked for so far, by the rate they are designed at.
    let mut seen_rates: Vec<u32> = Vec::new();
    let mut seen_packs: Vec<String> = Vec::new();
    // Sources with more than two channels. The engine converts the front pair
    // and drops the rest, which is a decision the user has to make knowingly
    // rather than discover afterwards in a log line.
    let mut wide: Vec<serde_json::Value> = Vec::new();

    for path in &paths {
        let Some((_, src_rate, channels)) = crate::audio::converter::decode::probe_input_frames(
            std::path::Path::new(path),
        ) else {
            continue; // unreadable here; the conversion path reports it properly
        };

        if channels > 2 {
            wide.push(serde_json::json!({
                "file": std::path::Path::new(path)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.clone()),
                "channels": channels,
            }));
        }

        // Every file is looked at, if only for wide sources: one header read
        // per file is worth it — missing one and silently discarding four
        // channels is the worse outcome by a wide margin.
        //
        // A non-standard source rate is a different error, surfaced per-file
        // as the BAD badge — not a missing filter.
        let Some(family) = crate::audio::converter::pipeline::prepare::detect_family(src_rate)
        else {
            continue;
        };
        let target = family * fs_multiplier;
        // At or above the output rate the file is skipped, not filtered.
        if src_rate >= target {
            continue;
        }
        // A hi-res source needs the blob of its own factor, not the output
        // rate's (`filter::design_rate`).
        let design = flt::design_rate(src_rate, target);
        if seen_rates.contains(&design) {
            continue;
        }
        seen_rates.push(design);
        // Auto makes each track's filter by formula, the minimum-phase half included: nothing to find on disk.
        if flt::is_auto(taps) && custom_filter_path.is_none() {
            continue;
        }

        // A custom filter is trusted as the linear-phase stage, so only the
        // minimum-phase blob still has to be found for it.
        let mut needed: Vec<&str> = Vec::new();
        if custom_filter_path.is_none() {
            needed.push("linear_phase");
        }
        // TFS derives its filter from the lin+min pair, so it wants the
        // minimum-phase blob exactly as Hybrid-Phase does. Asking for it here
        // matters more than it used to: TFS ships on, so an installation with
        // only the linear halves would otherwise pass this pre-flight and then
        // fail per-file inside `tfs::resolve_or_derive`, after the batch had
        // already started.
        if hybrid_phase || tfs_phase {
            needed.push("minimum_phase");
        }

        for phase in needed {
            if flt::find_precomputed_filter(taps, src_rate, target, phase).is_some() {
                continue;
            }
            missing.push(serde_json::json!({
                "file": flt::blob_name(taps, design, phase)
                    .unwrap_or_else(|| format!("{}-tap {} filter", taps, phase)),
                "rate": design,
                "phase": phase.replace('_', "-"),
            }));
            if let Some((name, url)) = flt::filter_pack_for(taps, design, phase) {
                if !seen_packs.contains(&name) {
                    seen_packs.push(name.clone());
                    packs.push(serde_json::json!({ "name": name, "url": url }));
                }
            }
        }

    }

    serde_json::json!({
        "ok": missing.is_empty() && wide.is_empty(),
        "missing": missing,
        "multichannel": wide,
        "packs": packs,
        "dest": flt::portable_filter_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
    })
    .to_string()
}

/// Does the GPU path this machine would take actually exist?
///
/// Deliberately not folded into `check_filters`. That one answers a question
/// with a yes-or-no consequence — a missing filter stops the batch. A missing
/// GPU stops nothing: the engine falls back to the CPU reference path on its
/// own. Sharing a pre-flight with the fatal check is how the harmless one
/// eventually ends up gating conversion by accident.
///
/// The frontend asks before a batch, not at startup: answering means standing
/// up a wgpu device, and there is no reason to pay for one on a launch that
/// converts nothing. The answer is cached for the life of the process.
///
/// Returns JSON: `available`, and `reason` when it is not.
pub fn gpu_status() -> String {
    match crate::audio::gpu::context::probe() {
        Ok(()) => serde_json::json!({ "available": true }).to_string(),
        Err(reason) => serde_json::json!({
            "available": false,
            "reason": reason,
        })
        .to_string(),
    }
}

/// The card the GPU's "Auto" would use, for its tooltip: whether one was
/// found, its name and memory, and whether the engine can run on it (the
/// converter's double-single pipeline; the player wants a discrete card).
/// Nothing is switched by it: the player and the converter decide per job.
pub fn gpu_info() -> String {
    let forced_off = std::env::var_os("AURA_NO_GPU").is_some();
    match crate::audio::gpu::context::try_gpu_context() {
        Ok(ctx) => {
            let mem = crate::audio::gpu::dxgi_memory::query(ctx.vendor_id, ctx.device_id).ok();
            let discrete = ctx.device_type == wgpu::DeviceType::DiscreteGpu;
            let supported = ctx.spirv_passthrough;
            serde_json::json!({
                "found": true,
                "name": ctx.adapter_name,
                "backend": ctx.backend_name,
                "discrete": discrete,
                "vramMb": mem.as_ref().map(|m| m.dedicated.max(m.budget) >> 20),
                "freeMb": mem.as_ref().map(|m| m.free() >> 20),
                "supported": supported,
                "player": supported && discrete,
                "reason": if supported { serde_json::Value::Null } else {
                    serde_json::json!("the adapter lacks SPIRV_SHADER_PASSTHROUGH")
                },
            })
            .to_string()
        }
        Err(reason) => serde_json::json!({
            "found": false,
            "forcedOff": forced_off,
            "supported": false,
            "player": false,
            "reason": reason,
        })
        .to_string(),
    }
}

/// What this installation can actually convert with.
///
/// The interface has no way to know which filter packs a user extracted, and a
/// slider position with no blob behind it is a dead end they only discover
/// after picking files. So the frontend asks once at startup and shapes itself
/// around the answer: it starts on a combination that works, and marks the
/// ones that do not.
///
/// Returns JSON: `present` (the tap-count/output-rate cells on disk and which
/// phases each one has), `packs` (the download that would fill in a tap count,
/// keyed by tap count), `dest` (where a pack should be extracted), and
/// `searched` (every directory consulted).
pub fn filter_inventory() -> String {
    use crate::audio::converter::dsp::filter as flt;

    let present: Vec<serde_json::Value> = flt::inventory()
        .iter()
        .map(|e| {
            serde_json::json!({
                "taps": e.taps,
                "rate": e.target_rate_hz,
                "linear": e.linear,
                "minimum": e.minimum,
            })
        })
        .collect();

    let mut packs = serde_json::Map::new();
    for taps in flt::TAP_LADDER {
        let list: Vec<serde_json::Value> = flt::filter_packs_for_taps(taps)
            .into_iter()
            .map(|(name, url)| serde_json::json!({ "name": name, "url": url }))
            .collect();
        packs.insert(taps.to_string(), serde_json::Value::Array(list));
    }

    serde_json::json!({
        "present": present,
        "packs": packs,
        "dest": flt::portable_filter_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
        "searched": flt::searched_dirs(),
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::settings::Phase;

    /// What a stream waits for is reckoned for the rack's length, the
    /// stream's own linear filter in it (50 ms); with none installed, no
    /// length plays.
    #[test]
    fn a_streams_wait_is_reckoned_for_the_racks_length() {
        let dir = std::env::current_exe().unwrap().parent().unwrap().join("fir-optimizer").join("output");
        std::fs::create_dir_all(&dir).unwrap();
        // 44.1 kHz ×16 at 5M: a cell no other test reckons lengths on; empty
        // files stand for the pair (the filter made ahead of the stream fails
        // on them, in the background).
        let pair = ["fir_5M_705600_linear_phase.npy", "fir_5M_705600_minimum_phase.npy"].map(|n| dir.join(n));
        for p in &pair {
            std::fs::write(p, b"").unwrap();
        }
        // Single stage: its look-ahead (multistage is the default now).
        let rack = PlayerSettings {
            taps: 5_000_000,
            phase: Phase::Linear,
            fs_multiplier: 16,
            upsampler: Some(crate::player::settings::Upsampler::Single),
            ..PlayerSettings::default()
        };
        let got: Value = serde_json::from_str(&radio_stream_wait(rack.clone(), Some(44_100)).unwrap()).unwrap();
        for p in &pair {
            std::fs::remove_file(p).ok();
        }
        assert_eq!((got["rate"].as_u64(), got["plays"].as_u64(), got["label"].as_str()), (Some(44_100), Some(5_000_000), Some("5M")));
        assert!((got["lookAheadS"].as_f64().unwrap() - 0.050).abs() < 1e-12, "{got}");
        assert!(got["needS"].as_f64().unwrap() >= 0.050 && got["preparing"].is_boolean(), "{got}");
        let none: Value = serde_json::from_str(&radio_stream_wait(rack, Some(44_100)).unwrap()).unwrap();
        assert!(none["plays"].is_null() && none["needS"].is_null(), "{none}");
    }
}

/// What the converter is asked for (the page's Convert): the files and the
/// rack's settings, as the app's `convert_files` and the streamer's take them.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertArgs {
    pub paths: Vec<String>,
    pub fs_multiplier: u32,
    pub taps: u32,
    pub precision: u32,
    pub custom_filter_path: Option<String>,
    pub use_gpu: bool,
    pub use_fir_resampling: bool,
    pub apodizing: u32,
    pub headroom_db: f64,
    pub adaptive_apodizer: bool,
    pub hybrid_phase: bool,
    pub iir_dc_blocking: bool,
    pub lab_features: Option<crate::audio::converter::types::LabFeatures>,
    pub subsonic_hz: u32,
    pub album_level: Option<bool>,
    pub upsampler: Option<crate::player::settings::Upsampler>,
    pub dsd_output: Option<crate::audio::converter::dsd_out::DsdExport>,
    pub rack_sig: Option<String>,
    /// On Auto: the shifted grid (the default when the page sends none).
    pub auto_shift: Option<bool>,
}

/// The converter's settings for `a`, checked: only a filter length the set is
/// built for, only a modulator built for the DSF rate, only a known subsonic
/// corner. Returns the files, the settings and whether an album shares one level.
pub fn convert_plan(
    a: ConvertArgs,
) -> Result<(Vec<String>, crate::audio::converter::ConvertSettings, bool), String> {
    use crate::audio::converter::{apodize, dsd_out, dsp::filter, ConvertSettings};
    // 100M–1G from a page before 2.0.1: Auto took their place.
    let taps = if a.custom_filter_path.is_none() { filter::normalize_taps(a.taps as usize) as u32 } else { a.taps };
    // Only a length the filter set is built for (a custom filter brings its
    // own): anything else would be rendered by a neighbour and still named
    // after the asked length.
    if a.custom_filter_path.is_none() {
        filter::check_taps(taps as usize)?;
    }
    // DSF output: only a modulator built for that rate.
    if let Some(d) = a.dsd_output {
        if !dsd_out::modulators(d.multiple).iter().any(|e| e.kind == d.kind) {
            return Err(format!("The {} modulator is not available for DSD{}", d.kind.label(), d.multiple));
        }
    }
    if a.subsonic_hz != 0 && !apodize::SUBSONIC_CORNERS_HZ.contains(&a.subsonic_hz) {
        return Err(format!("Subsonic filter: unsupported corner {} Hz", a.subsonic_hz));
    }
    let settings = ConvertSettings {
        out_rate: 0, // Computed per-file in prepare.rs from src_rate x family_base x fs_multiplier
        fs_multiplier: a.fs_multiplier, // FS slider value: 2, 4, 8, 16 or 32
        taps: taps as usize,
        auto_shift: a.auto_shift.unwrap_or(true),
        precision: a.precision,
        custom_filter_path: a.custom_filter_path,
        use_gpu: a.use_gpu,
        use_fir_resampling: a.use_fir_resampling,
        apodizing: a.apodizing,
        headroom_db: a.headroom_db,
        adaptive_apodizer: a.adaptive_apodizer,
        hybrid_phase: a.hybrid_phase,
        iir_dc_blocking: a.iir_dc_blocking,
        lab: a.lab_features.unwrap_or_default(),
        subsonic_hz: a.subsonic_hz, // 0 = off; otherwise the corner in Hz (10, 15 or 20)
        // Multistage unless the page's hidden switch (or AURA_MULTISTAGE=0) says single.
        upsampler: crate::player::settings::Upsampler::resolve(a.upsampler),
        dsd: a.dsd_output, // None = FLAC
        rack_sig: a.rack_sig,
    };
    // Album level is on unless the page says otherwise (the rack's ALB stage).
    Ok((a.paths, settings, a.album_level.unwrap_or(true)))
}
