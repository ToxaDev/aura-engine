//! Resolves the path of a pre-computed FIR filter blob from
//! `fir-optimizer/output/`.
//!
//! Naming convention (set by `fir-optimizer/optimize.py --all-ratios`):
//!
//!     fir_<TAG>_<TARGET_HZ>_<phase>.npy
//!
//! where
//!     TAG       ∈ {"5k", "1M", "5M", "10M", "30M", "100M", "180M", "300M",
//!                  "500M", "1G"}
//!     TARGET_HZ = the rate the blob is designed for: its 44.1 or 48 kHz
//!                 source × the upsampling factor, e.g. 88200, 352800 — the
//!                 output rate of a 44.1/48 kHz source; a hi-res source takes
//!                 the blob of its own factor (see [`design_rate`])
//!     phase     ∈ {"linear_phase", "minimum_phase"}
//!
//! Examples:
//!   fir_30M_352800_linear_phase.npy   (44.1 kHz × 8)
//!   fir_1M_88200_minimum_phase.npy    (44.1 kHz × 2)
//!   fir_5M_768000_linear_phase.npy    (48 kHz × 16)
//!   fir_1G_1411200_linear_phase.npy   (44.1 kHz × 32)
//!   fir_5k_352800_minimum_phase.npy   (44.1 kHz × 8)
//!
//! Backward-compat fallback: an older single-rate naming is kept for
//! systems that still have the legacy blobs but only at the FS8 design
//! point (44.1 → 352.8 kHz or 48 → 384 kHz). Any other ratio MUST have
//! the ratio-specific file — otherwise the runtime would silently apply
//! the wrong cutoff (the bug fixed in commit `ca1af01`).
//!
//!     fir_<TAG>_<phase>.npy           (legacy, FS8 only)

/// Compact tap-count label as it appears in blob filenames, or `None` when
/// the requested count is below the smallest designed filter.
pub fn taps_label(taps: usize) -> Option<&'static str> {
    Some(match taps {
        crate::audio::ideal::AUTO_TAPS => "Auto",
        t if t >= 1_500_000_000 => "2G",
        t if t >= 750_000_000 => "1G",
        t if t >= 400_000_000 => "500M",
        t if t >= 240_000_000 => "300M",
        t if t >= 140_000_000 => "180M",
        t if t >= 65_000_000 => "100M",
        t if t >= 25_000_000 => "30M",
        t if t >= 7_500_000 => "10M",
        t if t >= 2_500_000 => "5M",
        t if t >= 500_000 => "1M",
        t if t >= 2_500 => "5k",
        _ => return None,
    })
}

/// Directories searched for filter blobs, in priority order.
fn search_dirs() -> [Option<std::path::PathBuf>; 7] {
    [
        // Explicit override for blobs stored outside the repo layout.
        std::env::var_os("AURA_FILTER_DIR").map(std::path::PathBuf::from),
        // macOS and Linux: the app's data folder, where the in-app download
        // puts them (`portable_filter_dir`). Not on Windows: there that is
        // the folder next to the exe, the next entry.
        if cfg!(windows) { None } else { portable_filter_dir() },
        // Portable layout: the filter folder sits next to the exe.
        //   <pkg>/aura-engine.exe
        //   <pkg>/fir-optimizer/output/*.npy
        // Resolved from the exe rather than the working directory, so a
        // shortcut or a launch from another folder still finds the blobs.
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("fir-optimizer").join("output"))),
        // Portable layout, short form: <pkg>/filters/*.npy
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("filters"))),
        // Repo root relative to the exe:
        // <root>/desktop-app/src-tauri/target/release/aura-engine.exe
        //   → ../../../../fir-optimizer/output
        std::env::current_exe().ok().and_then(|p| {
            p.parent().map(|d| {
                d.join("..")
                    .join("..")
                    .join("..")
                    .join("..")
                    .join("fir-optimizer")
                    .join("output")
            })
        }),
        // One level shallower, for layouts where fir-optimizer sits next
        // to src-tauri instead of the repo root.
        std::env::current_exe().ok().and_then(|p| {
            p.parent().map(|d| {
                d.join("..")
                    .join("..")
                    .join("..")
                    .join("fir-optimizer")
                    .join("output")
            })
        }),
        // Current working directory (running from a repo-root shell).
        Some(std::path::Path::new("fir-optimizer").join("output")),
    ]
}

/// The rate of the blob that takes a source at `src_rate` up to `out_rate`.
///
/// Every blob is designed from a 44.1 or 48 kHz source (`optimize.py
/// --all-ratios`): its name carries that source × the upsampling factor L,
/// and its wall stands just under that source's Nyquist (21 050 / 23 000 Hz,
/// 0.955 of it). A polyphase filter is the same filter at any rate — what it
/// does depends on L and on where its wall sits as a fraction of the rate it
/// runs at — so a hi-res source takes the blob of its own factor, its family
/// base × L, and the wall lands at the same fraction of its own Nyquist:
/// 42.1 kHz for 88.2 kHz, 46 kHz for 96 kHz. The blob of the output rate, the
/// one a 44.1/48 kHz source takes, would put the wall at 21/23 kHz and cut
/// everything a hi-res source has above it.
///
/// For a 44.1 or 48 kHz source this is the output rate. A pair outside the
/// rate families or the integer factors keeps the output rate.
pub fn design_rate(src_rate: u32, out_rate: u32) -> u32 {
    match crate::audio::converter::pipeline::prepare::detect_family(src_rate) {
        Some(base) if out_rate > src_rate && out_rate % src_rate == 0 => base * (out_rate / src_rate),
        _ => out_rate,
    }
}

/// Name of the blob designed at `target_rate_hz` (see [`design_rate`]), or
/// `None` below the smallest designed filter.
pub fn blob_name(taps: usize, target_rate_hz: u32, phase_type: &str) -> Option<String> {
    Some(format!(
        "fir_{}_{}_{}.npy",
        taps_label(taps)?,
        target_rate_hz,
        phase_type
    ))
}

/// Where the filters made on this computer are kept.
///
/// Windows: the portable layout's folder next to the executable. macOS and
/// Linux: `filters` in the app's data folder (`app_dir`), since an .app
/// bundle or an AppImage cannot be written into.
pub fn portable_filter_dir() -> Option<std::path::PathBuf> {
    if cfg!(windows) {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("fir-optimizer").join("output")))
    } else {
        crate::app_dir::root().map(|d| d.join("filters"))
    }
}

/// Explains a lookup that came back empty, naming the exact file that was
/// wanted and every directory that was searched for it.
///
/// This is an error, never a warning: the converter refuses to substitute a
/// different filter or drop back to the plain resampler, because either would
/// quietly change what the listener hears while the UI still claims the
/// selected filter is in use.
pub fn missing_filter_error(taps: usize, src_rate: u32, out_rate: u32, phase_type: &str) -> String {
    let phase_h = phase_type.replace('_', "-");
    let design = design_rate(src_rate, out_rate);
    // A hi-res source's blob is not named after the output rate, so the line
    // says which conversion it is for.
    let conversion = if design == out_rate {
        format!("at {} Hz output", out_rate)
    } else {
        format!("×{} from {} Hz to {} Hz", out_rate / src_rate, src_rate, out_rate)
    };
    // A rung that is not made at this factor at all: no file can be added,
    // so the line names the factor's longest rung instead.
    if let Some(label) = taps_label(taps).filter(|_| !offered_at(taps, design)) {
        let factor = out_rate / src_rate.max(1);
        let longest = taps_label(rung_offered_at(taps, design)).unwrap_or("?");
        return format!(
            "Missing FIR filter — conversion stopped.\n\
             \n\
             {} taps are made from ×{} up; this is ×{} ({} Hz to {} Hz, {}).\n\
             No {} filter exists for ×{} — the longest one is {}. Pick {} or fewer taps, \
             or a higher FS multiplier.",
            label, min_fs(taps), factor, src_rate, out_rate, phase_h, label, factor, longest, longest
        );
    }
    // Auto has no file of its own: a track it can size plays a filter made by
    // formula, so this is a conversion it cannot size (a rate that is not a
    // whole multiple of the source's, or no length known), where it takes the
    // longest stored filter of this rate, and none is installed. Naming
    // `fir_Auto_…` sent a listener after a file that does not exist.
    if is_auto(taps) {
        let rungs: Vec<String> = TAP_LADDER
            .iter()
            .copied()
            .filter(|&t| t < AUTO_TAPS && offered_at(t, design))
            .filter_map(|t| blob_name(t, design, phase_type))
            .collect();
        let why = if out_rate > src_rate && out_rate % src_rate.max(1) == 0 {
            format!("the track's length is not known here ({} Hz to {} Hz)", src_rate, out_rate)
        } else {
            format!("{} Hz is not a whole multiple of {} Hz", out_rate, src_rate)
        };
        let mut searched = String::new();
        for dir in searched_dirs() {
            searched.push_str(&format!("\n    {}", dir));
        }
        return format!(
            "Missing FIR filter — conversion stopped.\n\
             \n\
             Auto makes each track's filter by formula, but not for this conversion: {}.\n\
             Here Auto plays the longest stored {} filter for {} Hz, and none is installed.\n\
             \n\
             Any one of these is enough: {}\n\
             \n\
             Searched:{}",
            why, phase_h, design, rungs.join(", "), searched
        );
    }
    // Below the smallest designed filter there is no filename to name, so the
    // two lines have to say different things in that case.
    let (wanted, wanted_for) = match taps_label(taps) {
        Some(label) => (
            format!("fir_{}_{}_{}.npy", label, design, phase_type),
            format!("{} taps {} ({}).", label, conversion, phase_h),
        ),
        None => (
            format!(
                "no filter is designed for {} taps — the smallest is {}",
                taps,
                taps_label(TAP_LADDER[0]).unwrap_or("?")
            ),
            format!("{} taps {} ({}).", taps, conversion, phase_h),
        ),
    };
    let mut searched = String::new();
    for dir in searched_dirs() {
        searched.push_str(&format!("\n    {}", dir));
    }
    format!(
        "Missing FIR filter — conversion stopped.\n\
         \n\
         Needed: {}\n\
         For: {}\n\
         \n\
         This build has no filter for that combination. Pick a tap count and FS \
         multiplier you have files for, or add the missing file — the converter \
         will not substitute a different filter, and will not fall back to a plain \
         resampler, because that would change what you hear while the UI still \
         showed the filter you selected.\n\
         \n\
         Searched:{}\n\
         \n\
         AURA_FILTER_DIR overrides the search location.",
        wanted, wanted_for, searched
    )
}

/// Resolve the path of the pre-computed FIR blob of `taps` and phase type
/// `phase_type` that upsamples a source at `src_rate` to `out_rate`: the blob
/// of that factor ([`design_rate`]). Returns `None` when no suitable file
/// exists — callers must treat that as a hard error and report
/// [`missing_filter_error`], never as a reason to process the file some other
/// way.
///
/// The one place a conversion's filter is chosen: the converter, the player,
/// streams, the power ladder and the analyzer all ask this.
///
/// `phase_type` must be `"linear_phase"` or `"minimum_phase"`.
pub fn find_precomputed_filter(taps: usize, src_rate: u32, out_rate: u32, phase_type: &str) -> Option<String> {
    let design = design_rate(src_rate, out_rate);
    if is_auto(taps) {
        // Auto with no track to size the filter for (a stream, a live input, a bank built ahead, an inventory
        // question): the longest stored rung.
        return auto_stored_rung(design, phase_type).and_then(|t| find_blob(t, design, phase_type));
    }
    find_blob(taps, design, phase_type)
}

/// The ladder's Auto position: the ideal filter of the track that plays (`audio::ideal`).
pub use crate::audio::ideal::{is_auto, AUTO_TAPS};

/// The longest stored rung installed for `phase_type` at `design`: what Auto plays where no track gives it a length.
pub fn auto_stored_rung(design: u32, phase_type: &str) -> Option<usize> {
    TAP_LADDER
        .iter()
        .rev()
        .copied()
        .filter(|&t| t < AUTO_TAPS && offered_at(t, design))
        .find(|&t| find_blob(t, design, phase_type).is_some())
}

/// Whether a rack at `taps` plays a track `src_frames` long from `src_rate` up to `out_rate` through its own ideal
/// filter: Auto, a track of known length, a whole factor.
pub fn plays_ideal(taps: usize, src_frames: u64, src_rate: u32, out_rate: u32) -> bool {
    is_auto(taps) && src_frames > 0 && src_rate > 0 && out_rate > src_rate && out_rate % src_rate == 0
}

/// [`find_precomputed_filter`] for a track `src_frames` long (source frames; 0 = no length): a rack on Auto gets
/// the track's own ideal filter, named by a path the branch-0 readers answer by formula; any other rung its blob.
/// `shift`: the rack's grid switch (the even length, see [`is_auto`]).
pub fn find_track_filter(taps: usize, shift: bool, src_frames: u64, src_rate: u32, out_rate: u32, phase_type: &str) -> Option<String> {
    if plays_ideal(taps, src_frames, src_rate, out_rate) {
        let l = (out_rate / src_rate) as usize;
        let spec = crate::audio::ideal::spec_for(src_frames, design_rate(src_rate, out_rate), l, phase_type, shift);
        return Some(crate::audio::ideal::path(&spec));
    }
    find_precomputed_filter(taps, src_rate, out_rate, phase_type)
}

/// The taps a rack at `taps` really plays for a track `src_frames` long (0 = no length), for what is sized or timed
/// by them (a swap's lead, the VRAM a chain takes): on Auto the track's own linear filter, or the stored rung Auto
/// falls back to; any other rung itself. [`AUTO_TAPS`] is the slider's mark, not a size: taken as one, a 3-minute
/// track's swap waited 20 s and its start asked for 45 GB of VRAM.
pub fn played_taps(taps: usize, shift: bool, src_frames: u64, src_rate: u32, out_rate: u32) -> usize {
    if plays_ideal(taps, src_frames, src_rate, out_rate) {
        return crate::audio::ideal::linear_taps(src_frames, (out_rate / src_rate) as usize, shift);
    }
    if is_auto(taps) && src_rate > 0 && out_rate > 0 {
        return auto_stored_rung(design_rate(src_rate, out_rate), "linear_phase").unwrap_or(taps);
    }
    taps
}

/// The size of the filter [`find_track_filter`] gives, as the listener reads it: the track's own tap count on
/// Auto ("423M"), the stored rung Auto falls back to, else the rung's label.
pub fn track_taps_text(taps: usize, shift: bool, src_frames: u64, src_rate: u32, out_rate: u32) -> String {
    if plays_ideal(taps, src_frames, src_rate, out_rate) {
        return crate::audio::ideal::taps_text(crate::audio::ideal::linear_taps(src_frames, (out_rate / src_rate) as usize, shift));
    }
    let rung = if is_auto(taps) {
        auto_stored_rung(design_rate(src_rate, out_rate), "linear_phase").unwrap_or(taps)
    } else {
        taps
    };
    taps_label(rung).unwrap_or("?").to_string()
}

/// The blob of `taps` and `phase_type` designed at `target_rate_hz` — its
/// name's rate — wherever it is installed. The inventory lists the blobs
/// themselves by this; a conversion names its rate from its source and output
/// ([`find_precomputed_filter`]).
pub(crate) fn find_blob(taps: usize, target_rate_hz: u32, phase_type: &str) -> Option<String> {
    find_blob_in(&search_dir_list(), taps, target_rate_hz, phase_type).map(|p| p.to_string_lossy().to_string())
}

/// The folders [`find_blob`] looks in, in its order, without the ones that
/// cannot be named here.
pub fn search_dir_list() -> Vec<std::path::PathBuf> {
    search_dirs().into_iter().flatten().collect()
}

/// [`find_blob`] over `dirs`: the one lookup, also for the filter download's
/// plan, which has to know what a conversion would pick.
pub fn find_blob_in(
    dirs: &[std::path::PathBuf],
    taps: usize,
    target_rate_hz: u32,
    phase_type: &str,
) -> Option<std::path::PathBuf> {
    let taps_label = taps_label(taps)?;

    let primary = format!("fir_{}_{}_{}.npy", taps_label, target_rate_hz, phase_type);
    // The same filter stored for the multistage upsampler only: its branch 0 (`dsp_core::BRANCH0_SUFFIX`).
    let branch0 = format!("fir_{}_{}_{}{}", taps_label, target_rate_hz, phase_type, crate::audio::dsp_core::BRANCH0_SUFFIX);
    let legacy = format!("fir_{}_{}.npy", taps_label, phase_type);
    // Legacy filters are designed for FS8 (8× upsample): 44.1k → 352.8k or
    // 48k → 384k. Using them at any other ratio mis-applies the cutoff
    // (see ca1af01 commit message and docs/13-...). So we only accept the
    // legacy file when target_rate is one of those two design points.
    let legacy_ok_for_rate = matches!(target_rate_hz, 352_800 | 384_000);

    for dir in dirs {
        // 1. Prefer the ratio-specific file
        let p = dir.join(&primary);
        if p.exists() {
            return Some(p);
        }
        // 2. Its branch 0: Multi plays it as it would the whole file, anything else refuses it.
        let p = dir.join(&branch0);
        if p.exists() {
            return Some(p);
        }
        // 3. Fall back to legacy ONLY when the requested rate matches
        //    the FS8 design point of the legacy blobs.
        if legacy_ok_for_rate {
            let p = dir.join(&legacy);
            if p.exists() {
                return Some(p);
            }
        }
    }

    None
}

/// The tap counts the interface offers, smallest first. These are the exact
/// values the tap slider sends, so each one maps onto its own [`taps_label`].
///
/// The jump from 5k to 1M is deliberate. Five thousand taps, with the window
/// fitted to that length, already meet the rejection the long filters have
/// (docs/12); the long rungs differ from it in how steep the wall at the
/// cutoff is, and nothing between the two would add a meaningful step.
///
/// The top is Auto ([`AUTO_TAPS`]): each track through its own filter made by formula (`audio::ideal`). It took
/// the place of the stored rungs 100M–1G (2.0.1); their files still play where a setting names them
/// ([`normalize_taps`] moves such a setting to Auto).
pub const TAP_LADDER: [usize; 6] = [5_000, 1_000_000, 5_000_000, 10_000_000, 30_000_000, AUTO_TAPS];

/// Every stored rung a filter file may be named after: the ladder's five and the 100M–1G that 2.0.0 and before
/// offered (still read from disk, listed in storage and in the filter release's list).
pub const KNOWN_RUNGS: [usize; 10] = [
    5_000, 1_000_000, 5_000_000, 10_000_000, 30_000_000,
    100_000_000, 180_000_000, 300_000_000, 500_000_000, 1_000_000_000,
];

/// The longest stored rung on the ladder.
pub const LONGEST_STORED: usize = 30_000_000;

/// A tap count from a setting as the ladder has it: a rung as it is; one longer than [`LONGEST_STORED`] (the stored
/// 100M–1G of 2.0.0 and before) Auto; any other the longest rung below it.
pub fn normalize_taps(taps: usize) -> usize {
    if TAP_LADDER.contains(&taps) {
        taps
    } else if taps > LONGEST_STORED {
        AUTO_TAPS
    } else {
        TAP_LADDER.iter().rev().copied().find(|&t| t <= taps).unwrap_or(TAP_LADDER[0])
    }
}

/// The lowest FS a rung is offered at: 5k–30M from FS2, 100M–300M from FS4,
/// 500M and 1G from FS8. A blob is made only from there up, so a design rate
/// below it ([`design_rate`] over its family base) has none.
pub fn min_fs(taps: usize) -> u32 {
    match taps {
        AUTO_TAPS => 2,
        t if t >= 1_500_000_000 => 16,
        t if t >= 500_000_000 => 8,
        t if t >= 100_000_000 => 4,
        _ => 2,
    }
}

/// Whether the rung `taps` is offered at the design rate `target_rate_hz`
/// (its factor over the family base at least [`min_fs`]).
pub fn offered_at(taps: usize, target_rate_hz: u32) -> bool {
    let base = if target_rate_hz % 44_100 == 0 { 44_100 } else { 48_000 };
    target_rate_hz / base >= min_fs(taps)
}

/// The longest rung up to `taps` that is offered at `target_rate_hz`
/// ([`offered_at`]): a hi-res source taken up by less than the rung's
/// lowest factor (384 kHz → 768 kHz is ×2) has no blob of `taps`.
pub fn rung_offered_at(taps: usize, target_rate_hz: u32) -> usize {
    TAP_LADDER
        .iter()
        .rev()
        .copied()
        .find(|&t| t <= taps && offered_at(t, target_rate_hz))
        .unwrap_or(TAP_LADDER[0])
}

/// A conversion asks for one of the ladder's lengths, as the player does:
/// any other count would be rendered by a neighbouring filter and still
/// named after the count that was asked for.
pub fn check_taps(taps: usize) -> Result<(), String> {
    if TAP_LADDER.contains(&taps) {
        Ok(())
    } else {
        Err(format!("Unsupported tap count {} (the filters are {})", taps,
            TAP_LADDER.iter().filter_map(|t| taps_label(*t)).collect::<Vec<_>>().join(", ")))
    }
}

/// Every rate a blob is designed at: the 44.1 and 48 kHz source families at
/// FS2/FS4/FS8/FS16/FS32 — the output rates of a 44.1/48 kHz source, and the
/// factors a hi-res source is taken up by ([`design_rate`]).
pub const TARGET_RATES: [u32; 10] = [
    88_200, 96_000, 176_400, 192_000, 352_800, 384_000, 705_600, 768_000, 1_411_200, 1_536_000,
];

/// One cell of the filter matrix that this installation actually has on disk.
pub struct Present {
    pub taps: usize,
    pub target_rate_hz: u32,
    pub linear: bool,
    pub minimum: bool,
}

/// Every (tap count, design rate) the installed blobs can serve — for a
/// 44.1/48 kHz source the design rate is its output rate.
///
/// Deliberately implemented by asking [`find_blob`], the lookup every
/// conversion ends in, rather than by listing the directories: whatever the
/// resolver accepts — including the legacy single-rate names at their FS8
/// design point — is exactly what gets reported. A separate directory walk
/// would be a second, subtly different definition of "available", and the two
/// would drift apart at the first naming change, leaving the interface
/// offering a setting that then fails.
pub fn inventory() -> Vec<Present> {
    let mut out = Vec::new();
    for taps in TAP_LADDER {
        for rate in TARGET_RATES {
            if !offered_at(taps, rate) {
                continue;
            }
            let linear = find_blob(taps, rate, "linear_phase").is_some();
            let minimum = find_blob(taps, rate, "minimum_phase").is_some();
            if linear || minimum {
                out.push(Present {
                    taps,
                    target_rate_hz: rate,
                    linear,
                    minimum,
                });
            }
        }
    }
    out
}

/// The directories that were searched, with `..` folded away so the list can
/// be shown to a user as somewhere to actually put files.
///
/// Several search paths are built by walking up from the executable, so they
/// arrive full of `..` components. Resolving them lexically rather than
/// canonically is deliberate: most of these directories do not exist, which
/// is precisely why we are printing them, and a path full of `..` tells a
/// reader nothing about where to actually put a file.
pub fn searched_dirs() -> Vec<String> {
    search_dirs()
        .iter()
        .flatten()
        .map(|dir| {
            let mut tidy = std::path::PathBuf::new();
            for comp in dir.components() {
                match comp {
                    std::path::Component::ParentDir => {
                        tidy.pop();
                    }
                    other => tidy.push(other.as_os_str()),
                }
            }
            tidy.display().to_string()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_conversion_takes_only_a_ladder_length() {
        for taps in TAP_LADDER {
            assert!(check_taps(taps).is_ok());
        }
        for taps in [0, 4_999, 60_000_000, 200_000_000, 30_000_001] {
            let e = check_taps(taps).unwrap_err();
            assert!(e.contains(&taps.to_string()), "{e}");
        }
    }

    /// The portable package ships the blobs beside the executable:
    ///
    ///     <pkg>/aura-engine.exe
    ///     <pkg>/fir-optimizer/output/*.npy
    ///
    /// Resolution must not depend on the working directory. It used to, so
    /// launching from a shortcut silently skipped the post-FIR stage and fell
    /// back to the plain sinc resampler — the one failure mode a listener
    /// cannot see.
    ///
    /// The probe uses an output rate that exists in no real filter pack, so
    /// neither `AURA_FILTER_DIR` nor a repo checkout can satisfy the lookup by
    /// accident and make this pass for the wrong reason.
    #[test]
    fn resolves_blobs_placed_next_to_the_executable() {
        let exe = std::env::current_exe().expect("current_exe");
        let dir = exe
            .parent()
            .expect("exe parent")
            .join("fir-optimizer")
            .join("output");
        std::fs::create_dir_all(&dir).expect("create portable filter dir");

        let name = "fir_30M_111111_linear_phase.npy";
        let blob = dir.join(name);
        std::fs::write(&blob, b"").expect("write probe blob");

        let found = find_blob(30_000_000, 111_111, "linear_phase");
        std::fs::remove_file(&blob).ok();

        let found = found.expect("portable layout must resolve without AURA_FILTER_DIR");
        assert!(found.ends_with(name), "unexpected path: {found}");
    }

    /// A missing blob must resolve to `None` so the caller can fail the file,
    /// rather than reach for a mismatched filter.
    #[test]
    fn missing_blob_resolves_to_none() {
        assert!(find_blob(30_000_000, 222_222, "linear_phase").is_none());
    }

    /// The name shown to the user must be the name the resolver looks for,
    /// otherwise they extract the right pack and still see the same error.
    #[test]
    fn advertised_blob_name_matches_the_resolver() {
        let name = blob_name(30_000_000, 352_800, "linear_phase").expect("name");
        assert_eq!(name, "fir_30M_352800_linear_phase.npy");

        let exe = std::env::current_exe().expect("current_exe");
        let dir = exe
            .parent()
            .expect("exe parent")
            .join("fir-optimizer")
            .join("output");
        std::fs::create_dir_all(&dir).expect("create portable filter dir");
        let probe = blob_name(30_000_000, 111_111, "minimum_phase").expect("probe name");
        let blob = dir.join(&probe);
        std::fs::write(&blob, b"").expect("write probe blob");
        let found = find_blob(30_000_000, 111_111, "minimum_phase");
        std::fs::remove_file(&blob).ok();
        assert!(
            found.expect("resolver must find the advertised name").ends_with(&probe),
            "resolver looks for a different filename than the one advertised"
        );
    }

    /// The failure message is the only thing the user sees when a filter is
    /// missing, so it has to name the exact file and where it was looked for.
    #[test]
    fn missing_filter_error_on_auto_names_files_that_exist() {
        // A 48 kHz track to 176.4 kHz: Auto cannot make its filter by formula
        // and asks for a stored one. The old text named fir_Auto_..., a file
        // that is never made.
        let msg = missing_filter_error(AUTO_TAPS, 48_000, 176_400, "linear_phase");
        assert!(!msg.contains("fir_Auto"), "{msg}");
        assert!(msg.contains("fir_1M_176400_linear_phase.npy"), "{msg}");
        assert!(msg.contains("fir_30M_176400_linear_phase.npy"), "{msg}");
        assert!(msg.contains("not a whole multiple"), "{msg}");
        let msg = missing_filter_error(AUTO_TAPS, 44_100, 176_400, "minimum_phase");
        assert!(msg.contains("fir_5k_176400_minimum_phase.npy"), "{msg}");
        assert!(msg.contains("length is not known"), "{msg}");
    }

    #[test]
    fn missing_filter_error_names_the_file_and_the_search_path() {
        let msg = missing_filter_error(30_000_000, 44_100, 352_800, "linear_phase");
        assert!(
            msg.contains("fir_30M_352800_linear_phase.npy"),
            "must name the exact file: {msg}"
        );
        assert!(msg.contains("30M taps at 352800 Hz output (linear-phase)."), "{msg}");
        assert!(
            msg.contains("fir-optimizer"),
            "must list where it searched: {msg}"
        );
        assert!(
            msg.contains("AURA_FILTER_DIR"),
            "must mention the override: {msg}"
        );
    }

    /// Each rung of the tap ladder must resolve to its own blob label. If two
    /// rungs ever collapsed onto one label, the slider would offer two
    /// positions backed by the same file — the user would move it, watch the
    /// interface say "10M Taps", and get the 5M filter.
    #[test]
    fn every_tap_ladder_rung_has_its_own_label() {
        let mut labels: Vec<&str> = Vec::new();
        for taps in TAP_LADDER {
            let label = taps_label(taps).expect("every ladder rung must be a designed size");
            assert!(
                !labels.contains(&label),
                "{} taps collapses onto the same label as an earlier rung: {}",
                taps,
                label
            );
            labels.push(label);
        }
    }

    /// Anton 23.10: 5k–30M at every FS, 100M–300M from FS4, 500M and 1G from
    /// FS8, in both families; the 1000M rung is named "1G".
    #[test]
    fn the_long_rungs_are_offered_only_from_their_fs_up() {
        assert_eq!(taps_label(1_000_000_000), Some("1G"));
        for (taps, from) in [(5_000, 2), (30_000_000, 2), (100_000_000, 4), (180_000_000, 4), (300_000_000, 4),
            (500_000_000, 8), (1_000_000_000, 8)] {
            for base in [44_100u32, 48_000] {
                for fs in [2u32, 4, 8, 16, 32] {
                    assert_eq!(offered_at(taps, base * fs), fs >= from, "{taps} at {base} x{fs}");
                }
            }
        }
    }

    /// The bottom rung is five thousand taps, not a million. Its blobs carry a
    /// lowercase `k` — the tag the generator writes — and a request below it
    /// must still be refused by name rather than rounded up to it.
    #[test]
    fn five_thousand_taps_is_its_own_rung() {
        assert_eq!(TAP_LADDER[0], 5_000);
        assert_eq!(
            blob_name(5_000, 352_800, "linear_phase").as_deref(),
            Some("fir_5k_352800_linear_phase.npy")
        );
        assert_eq!(taps_label(1_000), None);
        let msg = missing_filter_error(1_000, 44_100, 352_800, "linear_phase");
        assert!(msg.contains("the smallest is 5k"), "{msg}");
    }

    /// The inventory is what the interface shapes itself around, so it must
    /// agree with the resolver cell for cell. A disagreement in either
    /// direction is a user-visible bug: an offered setting that then fails, or
    /// a working setting the user is told they do not have.
    #[test]
    fn inventory_agrees_with_the_resolver_cell_for_cell() {
        let inv = inventory();
        for taps in TAP_LADDER {
            for rate in TARGET_RATES {
                let linear = offered_at(taps, rate) && find_blob(taps, rate, "linear_phase").is_some();
                let minimum = offered_at(taps, rate) && find_blob(taps, rate, "minimum_phase").is_some();
                let entry = inv
                    .iter()
                    .find(|e| e.taps == taps && e.target_rate_hz == rate);
                match entry {
                    Some(e) => {
                        assert_eq!(e.linear, linear, "{taps}@{rate} linear");
                        assert_eq!(e.minimum, minimum, "{taps}@{rate} minimum");
                        assert!(
                            e.linear || e.minimum,
                            "{taps}@{rate} listed with neither phase present"
                        );
                    }
                    None => assert!(
                        !linear && !minimum,
                        "{taps}@{rate} is resolvable but missing from the inventory"
                    ),
                }
            }
        }
    }

    /// The search list shown to the user must be the list actually consulted,
    /// and must be readable — no `..` segments left in it.
    #[test]
    fn searched_dirs_are_tidy_and_complete() {
        let dirs = searched_dirs();
        assert_eq!(dirs.len(), search_dirs().iter().flatten().count());
        for dir in &dirs {
            assert!(!dir.contains(".."), "unresolved parent segment: {dir}");
        }
    }

    /// A hi-res source takes the blob of its own factor. The blob of the
    /// output rate is designed for a 44.1/48 kHz source: its wall at 21/23 kHz
    /// cut everything a 88.2/96 kHz source has above it, which is what went
    /// wrong before.
    #[test]
    fn a_hi_res_source_takes_the_blob_of_its_own_factor() {
        // A 44.1/48 kHz source: the output rate, the same blob as always.
        for base in [44_100u32, 48_000] {
            for fs in [2u32, 4, 8, 16, 32] {
                assert_eq!(design_rate(base, base * fs), base * fs, "{base} ×{fs}");
            }
        }
        // Hi-res: the family base × L.
        for (src, out, design) in [
            (88_200, 352_800, 176_400),
            (96_000, 384_000, 192_000),
            (96_000, 192_000, 96_000),
            (176_400, 352_800, 88_200),
            (192_000, 384_000, 96_000),
            (88_200, 705_600, 352_800),
            (192_000, 768_000, 192_000),
            (352_800, 705_600, 88_200),
            (384_000, 768_000, 96_000),
        ] {
            assert_eq!(design_rate(src, out), design, "{src} → {out}");
        }
        // Every source and FS the player reaches lands on a blob of the
        // matrix, so the packs already carry it.
        for src in [44_100u32, 48_000, 88_200, 96_000, 176_400, 192_000, 352_800, 384_000] {
            for fs in [2u32, 4, 8, 16, 32] {
                let Ok((out, _)) = crate::player::radio::chain::out_rate_for(src, fs) else { continue };
                let d = design_rate(src, out);
                assert!(TARGET_RATES.contains(&d), "{src} ×FS{fs} → {out}: no blob is designed at {d}");
                assert_eq!(d % 44_100 == 0, src % 44_100 == 0, "{src} → {d}: the family is kept");
            }
        }
        // Outside the families or the integer factors: the output rate.
        assert_eq!(design_rate(32_000, 384_000), 384_000);
        assert_eq!(design_rate(44_100, 384_000), 384_000);
        assert_eq!(design_rate(96_000, 96_000), 96_000);
        assert_eq!(
            blob_name(1_000_000, design_rate(96_000, 384_000), "linear_phase").as_deref(),
            Some("fir_1M_192000_linear_phase.npy")
        );
    }

    /// A missing blob of a hi-res source is named as the file it is, and the
    /// conversion it is for; a 44.1/48 kHz source's message is as it was.
    #[test]
    fn the_missing_filter_of_a_hi_res_source_names_its_factor() {
        let msg = missing_filter_error(1_000_000, 96_000, 384_000, "minimum_phase");
        assert!(msg.contains("Needed: fir_1M_192000_minimum_phase.npy"), "{msg}");
        assert!(msg.contains("For: 1M taps ×4 from 96000 Hz to 384000 Hz (minimum-phase)."), "{msg}");
        let msg = missing_filter_error(30_000_000, 48_000, 384_000, "linear_phase");
        assert!(msg.contains("Needed: fir_30M_384000_linear_phase.npy"), "{msg}");
        assert!(msg.contains("For: 30M taps at 384000 Hz output (linear-phase)."), "{msg}");
    }

    /// 384 kHz at FS16 is ×2: 1G is made from ×8 up, so no file can be
    /// added; the line names the factor's longest rung instead.
    #[test]
    fn a_rung_not_made_at_the_factor_names_the_longest_that_is() {
        assert_eq!(rung_offered_at(1_000_000_000, design_rate(384_000, 768_000)), 30_000_000);
        // Auto is offered at every whole factor (made per track, nothing stored).
        assert_eq!(rung_offered_at(AUTO_TAPS, design_rate(384_000, 768_000)), AUTO_TAPS);
        assert_eq!(rung_offered_at(10_000_000, design_rate(384_000, 768_000)), 10_000_000);
        let msg = missing_filter_error(1_000_000_000, 384_000, 768_000, "linear_phase");
        assert!(msg.contains("1G taps are made from ×8 up; this is ×2"), "{msg}");
        assert!(msg.contains("the longest one is 30M"), "{msg}");
        assert!(!msg.contains("Needed:"), "{msg}");
        // A rung that is made at the factor keeps the file's name.
        let msg = missing_filter_error(30_000_000, 384_000, 768_000, "linear_phase");
        assert!(msg.contains("Needed: fir_30M_96000_linear_phase.npy"), "{msg}");
    }
}

/// The version of the FIR resampler (single and multistage) a render records in its stamp (`AURA_STAGES`).
/// Raise it when a release changes what this stage writes into a render:
/// every render made with the older one then reads as not converted.
pub const FIR_STAGE_VERSION: u32 = 1;
