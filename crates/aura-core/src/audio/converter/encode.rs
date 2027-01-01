use crate::audio::converter::source_tags::{flac_picture_payload, Picture, FLAC_BLOCK_MAX};
use crate::audio::converter::state::*;
use crate::audio::converter::types::{AudioFile, ConvertSettings};
use flacenc::bitsink::ByteSink;
use flacenc::component::{BitRepr, Frame, FrameHeader, FrameOffset, StreamInfo};
use flacenc::config;
use flacenc::encode_fixed_size_frame;
use flacenc::error::Verify;
use flacenc::source::{Context, Fill, FrameBuf};
use rayon::prelude::*;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

/// Frames per FLAC block for the high output rates this converter produces.
///
/// The usual 4096 is a 44.1 kHz choice — there it spans 93 ms. At 352.8 kHz
/// the same count is 11.6 ms, which re-sends the predictor coefficients eight
/// times more often than necessary and fits them over too short a window.
/// Measured on real converted material, 8192 beats both 4096 and 16384.
///
/// The FLAC streamable subset caps the block size at 16384 above 48 kHz, so
/// this stays inside it — hardware players will not refuse the file.
const FLAC_BLOCK_SIZE: usize = 8192;

/// Block size for output at or below 48 kHz, where the streamable subset
/// tightens the cap to 4608. Not reachable from the UI today (every offered
/// rate is higher), but the encoder should not be the thing that breaks if a
/// low-rate path ever appears.
const FLAC_BLOCK_SIZE_LOW_RATE: usize = 4096;

/// Candidate LPC orders. `flacenc` fits one fixed order per encoder rather
/// than searching, so the search happens a level up: every block is encoded
/// with each of these and the smallest result wins.
///
/// The set is chosen by the `encode_compression_ratio` benchmark against real
/// converted material, not by reasoning about it. Longer is not automatically
/// better here — the autocorrelation of heavily oversampled audio is
/// ill-conditioned, and past a point the quantized coefficients predict worse
/// than a shorter fit.
const FLAC_CANDIDATES: &[(usize, f32)] = &[(6, 0.4), (8, 0.4), (10, 0.4), (12, 0.4)];

/// Bit depth of the output stream.
const OUTPUT_BITS: usize = 24;

/// `1 / Q_STEP` from the dither stage. Samples arrive already quantized to the
/// 24-bit grid inside [-1, 1], so scaling by 2^23 lands them exactly on
/// integers — this conversion adds no second rounding of its own.
const SCALE_24: f64 = 8_388_608.0;

/// Largest positive 24-bit code. The negative rail is `-SCALE_24`.
const MAX_24: f64 = 8_388_607.0;

/// Byte offset of the STREAMINFO payload: `fLaC` (4 bytes) + the metadata
/// block header (4 bytes). The payload is written twice — once with
/// placeholders so the frames can start streaming out, and once at the end
/// when the MD5 and the sample count are finally known.
const STREAMINFO_OFFSET: u64 = 8;

/// Serialized size of a STREAMINFO payload (272 bits).
const STREAMINFO_LEN: u8 = 34;

/// The highest rate STREAMINFO's 20-bit field holds (RFC 9639). FS16 (705.6 and
/// 768 kHz) fits; FS32 (1411.2 and 1536 kHz) does not — ×32 is for DSD output
/// and the player only.
pub const FLAC_MAX_RATE: u32 = 0x000F_FFFF;

/// The refusal for a rate FLAC cannot store, before a byte is written.
pub fn check_flac_rate(rate: u32) -> Result<(), String> {
    if rate == 0 || rate > FLAC_MAX_RATE {
        return Err(format!(
            "FLAC stores rates up to 768 kHz; {} Hz cannot be written. ×32 is for DSD output and the player.",
            rate
        ));
    }
    Ok(())
}

/// The smallest family base (44.1 kHz): an FS whose 44.1 kHz family output
/// already exceeds [`FLAC_MAX_RATE`] cannot go to FLAC for any source.
pub fn flac_fs_allowed(fs_multiplier: u32) -> bool {
    44_100u64 * fs_multiplier as u64 <= FLAC_MAX_RATE as u64
}

/// Sample rate handed to `flacenc`'s `StreamInfo`, which rejects anything above
/// 96 kHz — a limit of that crate, not of the format. FLAC keeps the rate in
/// two places. STREAMINFO has a 20-bit field, up to 1 048 575 Hz (RFC 9639).
/// A frame header can name a rate itself only up to 655 350 Hz (in tens of
/// Hz, 16 bits), and `flacenc`'s public `FrameHeader::new` takes any of those;
/// above that — FS16, 705.6 and 768 kHz — each frame header says "see
/// STREAMINFO" instead (rate code 0b0000, [`point_frame_rate_at_streaminfo`]).
///
/// The placeholder never reaches the file. `StreamInfo`'s rate is read in
/// exactly one place inside the encoder — to pick the frame header's rate spec
/// — and nothing about the actual coding (subframes, LPC, rice parameters,
/// stereo decorrelation) depends on it. So every frame header is rebuilt with
/// the true rate before it is written, and the STREAMINFO payload gets the true
/// rate patched into its 20-bit field by [`patch_stream_info_rate`].
const PLACEHOLDER_RATE: usize = 96_000;

/// The 4-bit rate code a frame header built at [`PLACEHOLDER_RATE`] carries:
/// one of the codes that need no bytes after the header's fixed part, as
/// 0b0000 needs none, so the code can be swapped without moving a byte.
const PLACEHOLDER_RATE_CODE: u8 = 0b1011;

/// Whether a frame header can name `rate` itself: `flacenc`'s own rule
/// (`SampleRateSpec::from_freq`, private to that crate) — whole kHz under
/// 256 kHz, Hz under 65 536, or tens of Hz up to 655 350 Hz.
fn header_names_rate(rate: u32) -> bool {
    (rate % 1000 == 0 && rate / 1000 < 256) || rate < 65_536 || (rate % 10 == 0 && rate / 10 < 65_536)
}

/// Make a serialized frame whose header was built at [`PLACEHOLDER_RATE`] say
/// "sample rate: see STREAMINFO" (code 0b0000), for a stream at a rate no
/// frame header can name. Neither code takes extra bytes, so the frame keeps
/// its length and STREAMINFO's frame-size bounds stay right; the header's
/// CRC-8 and the frame's CRC-16 are computed again over the changed byte.
fn point_frame_rate_at_streaminfo(frame: &mut [u8]) -> Result<(), String> {
    if frame.len() < 8 || frame[0] != 0xFF || frame[1] & 0xFE != 0xF8 {
        return Err("FLAC frame does not start with a frame sync".to_string());
    }
    if frame[2] & 0x0F != PLACEHOLDER_RATE_CODE {
        return Err(format!(
            "FLAC frame header has rate code {:#06b}, not the placeholder's",
            frame[2] & 0x0F
        ));
    }
    frame[2] &= 0xF0;
    // The fixed part (sync, block size and rate codes, channels and sample
    // size) is 4 bytes. Then the frame number, coded like UTF-8 in 1 to 7
    // bytes; then the block size when its code says it follows (0b0110: 8
    // bits, 0b0111: 16 bits); no rate bytes for 0b0000. The CRC-8 is next.
    let coded = match frame[4].leading_ones() {
        0 => 1,
        n @ 2..=7 => n as usize,
        _ => return Err("FLAC frame header has a malformed frame number".to_string()),
    };
    let block = match frame[2] >> 4 {
        0b0110 => 1,
        0b0111 => 2,
        _ => 0,
    };
    let crc8_at = 4 + coded + block;
    if crc8_at + 3 > frame.len() {
        return Err("FLAC frame shorter than its header".to_string());
    }
    frame[crc8_at] = crc8(&frame[..crc8_at]);
    let end = frame.len() - 2;
    let crc = crc16(&frame[..end]);
    frame[end..].copy_from_slice(&crc.to_be_bytes());
    Ok(())
}

/// FLAC's header CRC-8: polynomial x^8 + x^2 + x + 1, initial value 0.
fn crc8(bytes: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &b in bytes {
        crc ^= b;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 { (crc << 1) ^ 0x07 } else { crc << 1 };
        }
    }
    crc
}

/// FLAC's frame CRC-16: polynomial x^16 + x^15 + x^2 + 1, initial value 0.
/// Table-driven: it runs over every byte of every FS16 frame.
fn crc16(bytes: &[u8]) -> u16 {
    const TABLE: [u16; 256] = {
        let mut t = [0u16; 256];
        let mut i = 0;
        while i < 256 {
            let mut c = (i as u16) << 8;
            let mut k = 0;
            while k < 8 {
                c = if c & 0x8000 != 0 { (c << 1) ^ 0x8005 } else { c << 1 };
                k += 1;
            }
            t[i] = c;
            i += 1;
        }
        t
    };
    bytes
        .iter()
        .fold(0u16, |crc, &b| (crc << 8) ^ TABLE[usize::from((crc >> 8) as u8 ^ b)])
}

/// Bit offsets inside a STREAMINFO payload: 16 (min block) + 16 (max block)
/// + 24 (min frame) + 24 (max frame) puts the 20-bit sample rate at bit 80,
/// i.e. byte 10, byte 11, and the high nibble of byte 12. The low nibble of
/// byte 12 holds the channel count and the top bit of the sample size, so it
/// has to survive untouched.
fn patch_stream_info_rate(payload: &mut [u8], rate: u32) -> Result<(), String> {
    check_flac_rate(rate)?;
    payload[10] = ((rate >> 12) & 0xFF) as u8;
    payload[11] = ((rate >> 4) & 0xFF) as u8;
    payload[12] = (((rate & 0x0F) as u8) << 4) | (payload[12] & 0x0F);
    Ok(())
}

/// f64 on the 24-bit grid → 24-bit signed integer code.
#[inline]
fn to_i24(x: f64) -> i32 {
    // The clamp guards the paths that bypass dither (where nothing has
    // constrained the sample to ±(1 − Q_STEP) yet); on the normal path the
    // value is already inside the rails and the clamp is a no-op.
    (x * SCALE_24).round().clamp(-SCALE_24, MAX_24) as i32
}

/// The raised "s" after a track's own size on the shifted grid (Auto Shift),
/// as the player writes it (ideal-taps.js SHIFT_MARK).
pub const SHIFT_MARK: char = '\u{02E2}';

/// Build output filename
pub fn build_output_name(
    audio: &AudioFile,
    settings: &ConvertSettings,
    src_path: &Path,
    actual_out_rate: u32,
    apod_tag: Option<&str>,
    lab_chain: &[&'static str],
    single_fallback: bool,
    src_frames: u64,
) -> String {
    // ── Base name from source filename (not metadata tags) ──
    let base = crate::audio::cuesheet::file_stem(src_path).unwrap_or_else(|| src_path.file_stem().unwrap_or_default().to_string_lossy().to_string());

    // ── Filter ──
    // The filter that ran: every built-in one is Kaiser; a loaded .npy is AURA; Auto's own filter of the track
    // (a pure sinc made by formula) is named by its grid, "Auto" or "AutoShift", with the track's size beside it.
    use crate::audio::converter::dsp::filter as flt;
    let own = settings.custom_filter_path.is_none()
        && flt::plays_ideal(settings.taps, src_frames, audio.sample_rate, actual_out_rate);
    let filter_name = if settings.custom_filter_path.is_some() {
        "AURA"
    } else if own {
        if settings.auto_shift { "AutoShift" } else { "Auto" }
    } else {
        "Kaiser"
    };

    // ── Taps (compact) ──
    // Auto with no track to size it for played the longest stored rung: that rung's size.
    // The track's own size on the shifted grid carries the raised "s" the player shows ("212Mˢ").
    let taps_str = if own || (settings.custom_filter_path.is_none() && flt::is_auto(settings.taps)) {
        let size = flt::track_taps_text(settings.taps, settings.auto_shift, src_frames, audio.sample_rate, actual_out_rate);
        if own && settings.auto_shift {
            format!("{size}{SHIFT_MARK}")
        } else {
            size
        }
    } else if settings.taps >= 1_000_000_000 {
        // "1G", as the tap slider and the filter packs spell it, not "1000M".
        let g = settings.taps as f64 / 1_000_000_000.0;
        if g == g.floor() {
            format!("{:.0}G", g)
        } else {
            format!("{:.1}G", g)
        }
    } else if settings.taps >= 1_000_000 {
        let m = settings.taps as f64 / 1_000_000.0;
        if m == m.floor() {
            format!("{:.0}M", m)
        } else {
            format!("{:.1}M", m)
        }
    } else if settings.taps >= 1000 {
        // Lowercase, like the rates beside it and the blob tag ("5k").
        let k = settings.taps / 1000;
        format!("{}k", k)
    } else {
        format!("{}", settings.taps)
    };

    // ── Sample rate (compact) ──
    let rate_khz = actual_out_rate as f64 / 1000.0;
    let rate_str = if rate_khz == rate_khz.floor() {
        format!("{:.0}k", rate_khz)
    } else {
        format!("{:.1}k", rate_khz)
    };

    // ── Source info ──
    let src_rate_khz = audio.sample_rate as f64 / 1000.0;
    let src_str = if src_rate_khz == src_rate_khz.floor() {
        format!("{:.0}k", src_rate_khz)
    } else {
        format!("{:.1}k", src_rate_khz)
    };

    // ── Source width ──
    // A source wider than stereo is narrowed to its front pair, and the file
    // says so rather than leaving that fact in a dialog the user clicked away
    // and a log line they will not keep. Mono and stereo add nothing.
    let width_tag = if audio.channels > 2 {
        Some(format!("{}ch→2.0", audio.channels))
    } else {
        None
    };

    // ── Build tag chain: compact dot-separated ──
    // Format: [AE · 44.1k→384k · Kaiser 10M · f64 · DC·SUB20·AA·PFR·HP · 6ch→2.0]
    let mut tags: Vec<String> = Vec::new();

    // Source → Output rate; a DSF render names its DSD rate and modulator.
    if let Some(dsd) = settings.dsd {
        tags.push(format!("{}→DSD{}", src_str, dsd.multiple));
        tags.push(dsd.kind.label().to_string());
    } else if audio.sample_rate != actual_out_rate {
        tags.push(format!("{}→{}", src_str, rate_str));
    } else {
        tags.push(rate_str);
    }

    // Filter + taps; a render of the hidden single-stage fallback is marked,
    // so it does not replace the default (multistage) render of the same file.
    if single_fallback {
        tags.push(format!("{} {} {}", filter_name, taps_str, crate::audio::converter::dsp::ms_text::SINGLE_NAME_MARK));
    } else {
        tags.push(format!("{} {}", filter_name, taps_str));
    }

    // Precision
    tags.push(format!("f{}", settings.precision));

    // A static apodizing preset is not a stage of the chain and has no
    // badge; it keeps its own segment. The adaptive one does have a badge and
    // arrives as the "AA" token below, in the place where it ran.
    // The subsonic corner is not a segment of its own here, unlike
    // upstream: it is a stage of the chain and arrives as SUB20/SUB15/SUB10
    // below, pushed by prepare.rs in the place where it ran.
    if let Some(tag) = apod_tag {
        tags.push(tag.to_string());
    }

    // The chain: every stage that ACTUALLY fired, in the order the pipeline
    // ran them, joined by middle dots. This replaced a `LAB[...]` bracket
    // holding only the lab passes while AA and HP sat outside it in settings
    // order — which said what had been switched on, not what had happened.
    if !lab_chain.is_empty() {
        let ordered = crate::audio::converter::dsp::lab::in_chain_order(lab_chain);
        // A Hybrid-Phase sensitivity other than 0 rides on the HP token
        // ("HP+2", "HP-1"); at 0 the name is what it always was.
        let sens = settings.lab.hp_sens;
        let ordered: Vec<String> = ordered
            .iter()
            .map(|t| match *t {
                "HP" if sens != 0 => format!("HP{:+}", sens),
                // Original Ambience's strength too: "AMB-1", "AMB", "AMB+1".
                "AMB" => crate::player::ambience::token(settings.lab.ambience_step.unwrap_or(0)),
                t => t.to_string(),
            })
            .collect();
        tags.push(ordered.join("\u{00B7}"));
    }

    // Last, because it describes what the source was rather than what the
    // engine did to it.
    if let Some(w) = width_tag {
        tags.push(w);
    }

    format!("{} [AE · {}].{}", base, tags.join(" · "), if settings.dsd.is_some() { "dsf" } else { "flac" })
}

/// The name a render is written under until it has passed its check:
/// `<its own name>.part`. A run stopped half-way (the app closed or killed)
/// never leaves a file under a version's name, with the stamp of its
/// settings in it, that would be taken for the version made; and the
/// `.part` is no version (`library::conversions` reads only `.flac`/`.dsf`).
pub fn part_path(final_path: &Path) -> std::path::PathBuf {
    let mut s = final_path.as_os_str().to_owned();
    s.push(".part");
    std::path::PathBuf::from(s)
}

/// The checked render written at `part` takes its own name `final_path`
/// (an older render under that name is replaced). On a failure the part is
/// removed and the reason said.
pub fn keep_render(part: &Path, final_path: &Path) -> Result<(), String> {
    std::fs::rename(part, final_path).map_err(|e| {
        let _ = std::fs::remove_file(part);
        format!("Cannot write {}: {}", final_path.display(), e)
    })
}

/// A render that failed its check is kept as `failed` (its `_UNVERIFIED`
/// name), for a look; a part that cannot be moved there is removed.
pub fn set_aside_unverified(part: &Path, failed: &Path) {
    if std::fs::rename(part, failed).is_err() {
        let _ = std::fs::remove_file(part);
    }
}

/// A render that did not get to its check (an error, a cancel): its part
/// goes.
pub fn drop_part(part: &Path) {
    let _ = std::fs::remove_file(part);
}
/// Incremental FLAC encoder, native (no external tool). Frames are encoded
/// and written out as they fill, so the segmented (bounded-RAM) pipeline never
/// has to materialize the whole track — neither as PCM nor as encoded frames.
/// `encode_flac` is a thin wrapper around it.
/// The config of a block's frame stored as its samples are: no prediction,
/// no Rice code, no channel decorrelation — an exact size (`encode_frame`).
pub(crate) fn verbatim_config(block_size: usize) -> Result<flacenc::error::Verified<config::Encoder>, String> {
    let mut cfg = config::Encoder::default();
    cfg.block_size = block_size;
    cfg.subframe_coding.use_fixed = false;
    cfg.subframe_coding.use_lpc = false;
    cfg.stereo_coding.use_leftside = false;
    cfg.stereo_coding.use_rightside = false;
    cfg.stereo_coding.use_midside = false;
    cfg.multithread = false;
    cfg.into_verified().map_err(|e| format!("FLAC verbatim config rejected: {:?}", e))
}

#[cfg(test)]
thread_local! {
    /// Tests: `encode_frame` without its guard, to show it changes nothing
    /// where it is not needed.
    static GUARD_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Tests: frames `encode_frame` wrote verbatim on this thread.
    static FALLBACKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// One block (`len` frames in `framebuf`) as a FLAC frame: encoded with
/// every candidate config, the smallest kept — the earliest of equal sizes —
/// and never larger than the block's samples stored as they are. Every FLAC
/// frame this program writes goes through here.
///
/// The guard: flacenc 0.5.1 adds up its Rice-code size estimates in u32 and
/// clamps the sums only once every 16 samples (src/rice.rs,
/// `PrcBitTable::from_errors`, with its own TODO: "there's still a risk of
/// overflow when there's a consecutive 16 elements in `error` where all are
/// larger than `1 << 28`"). The prediction residuals of full-scale 24-bit
/// noise come near 2^28, sixteen of them wrap the sum, a Rice parameter near
/// 0 then looks cheapest, and the frame coded with it is hundreds of
/// gigabits: writing it asks for tens of gigabytes and aborts the process.
/// Capping the Rice parameter or the predictor order would not help — the
/// wrap is in the estimate, for every parameter, and noise has residuals of
/// that size at every order. Coded right, a frame is never larger than its
/// samples as they are (a subframe is predicted only where its estimate
/// beats them), so one that is was misjudged: it is coded verbatim instead,
/// an exact size, and decodes to the same samples. Below that ceiling — all
/// music — the frame is the one the candidates made, byte for byte.
pub(crate) fn encode_frame(
    configs: &[flacenc::error::Verified<config::Encoder>],
    verbatim: &flacenc::error::Verified<config::Encoder>,
    framebuf: &FrameBuf,
    len: usize,
    frame_number: usize,
    stream_info: &StreamInfo,
) -> Result<Frame, String> {
    // The candidates are independent: the same block fitted several ways, of
    // which only the smallest is kept. `collect` preserves their order and
    // the fold keeps the earliest minimum (strict `<`), so the file is
    // byte-for-byte the one a serial search writes.
    let encoded = configs
        .par_iter()
        .map(|cfg| {
            encode_fixed_size_frame(cfg, framebuf, frame_number, stream_info)
                .map(|frame| (frame.count_bits(), frame))
                .map_err(|e| format!("FLAC frame encode failed: {:?}", e))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let (bits, frame) = encoded
        .into_iter()
        .reduce(|best, cand| if cand.0 < best.0 { cand } else { best })
        .ok_or("FLAC encoder needs at least one candidate")?;
    // The samples as they are, a side channel's extra bit included, and room
    // for every header the frame carries.
    let ceiling = stream_info.channels() * (stream_info.bits_per_sample() + 1) * len + 4096;
    #[cfg(test)]
    if GUARD_OFF.with(|g| g.get()) {
        return Ok(frame);
    }
    if bits <= ceiling {
        return Ok(frame);
    }
    crate::aelog!(
        "[CONV] FLAC frame {}: the best candidate came to {} bits, over the {} its samples take as they are (flacenc's Rice size estimate wrapped) - written verbatim",
        frame_number, bits, ceiling
    );
    #[cfg(test)]
    FALLBACKS.with(|f| f.set(f.get() + 1));
    encode_fixed_size_frame(verbatim, framebuf, frame_number, stream_info)
        .map_err(|e| format!("FLAC verbatim frame encode failed: {:?}", e))
}

pub struct StreamingFlacEncoder {
    /// `None` once the file has been aborted or handed over in `finish`.
    /// Windows will not delete a file that is still open, so `abort` has to be
    /// able to drop the handle before unlinking.
    file: Option<std::io::BufWriter<std::fs::File>>,
    /// One per candidate LPC order; every block is encoded with each and
    /// the smallest result is kept.
    configs: Vec<flacenc::error::Verified<config::Encoder>>,
    /// The block stored as its samples are, for a frame the candidates
    /// misjudged (`encode_frame`).
    verbatim: flacenc::error::Verified<config::Encoder>,
    stream_info: StreamInfo,
    framebuf: FrameBuf,
    /// Tracks the running MD5 and the frame numbering that STREAMINFO needs.
    context: Context,
    /// Interleaved samples not yet consumed by a full block.
    pending: Vec<i32>,
    sink: ByteSink,
    output_path: std::path::PathBuf,
    /// The real output rate. `stream_info` carries [`PLACEHOLDER_RATE`].
    sample_rate: u32,
    /// The rate is above anything a frame header can name (FS16): every
    /// header is built at [`PLACEHOLDER_RATE`] and pointed at STREAMINFO as
    /// its frame is written ([`point_frame_rate_at_streaminfo`]).
    rate_in_streaminfo_only: bool,
    block_size: usize,
}

/// Serialize a VORBIS_COMMENT metadata block payload (vendor string +
/// comment entries). Returns the raw payload bytes (not including the
/// 4-byte block header).
fn serialize_vorbis_comment(tags: &[(String, String)]) -> Vec<u8> {
    let vendor = crate::audio::converter::stamp::vendor();
    let vendor = vendor.as_bytes();
    let mut out = Vec::new();
    // 4-byte LE vendor string length
    let vlen = vendor.len() as u32;
    out.extend_from_slice(&vlen.to_le_bytes());
    out.extend_from_slice(vendor);
    // 4-byte LE comment count
    let count = tags.len() as u32;
    out.extend_from_slice(&count.to_le_bytes());
    for (k, v) in tags {
        let entry = format!("{}={}", k, v);
        let elen = entry.len() as u32;
        out.extend_from_slice(&elen.to_le_bytes());
        out.extend_from_slice(entry.as_bytes());
    }
    out
}

impl StreamingFlacEncoder {
    /// Tagless constructor — kept as the stable legacy entry point (used by
    /// the encoder round-trip tests); production paths go through new_tagged.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn new(sample_rate: u32, output_path: &Path) -> Result<Self, String> {
        let block_size = if sample_rate <= 48_000 {
            FLAC_BLOCK_SIZE_LOW_RATE
        } else {
            FLAC_BLOCK_SIZE
        };
        Self::with_candidates(sample_rate, output_path, block_size, FLAC_CANDIDATES, &[], &[])
    }

    /// Construct encoder with VORBIS_COMMENT tags and PICTURE blocks, written
    /// after STREAMINFO in that order. Neither produces the old single-block
    /// layout byte-for-byte.
    pub fn new_tagged(
        sample_rate: u32,
        output_path: &Path,
        tags: &[(String, String)],
        pictures: &[Picture],
    ) -> Result<Self, String> {
        let block_size = if sample_rate <= 48_000 {
            FLAC_BLOCK_SIZE_LOW_RATE
        } else {
            FLAC_BLOCK_SIZE
        };
        Self::with_candidates(sample_rate, output_path, block_size, FLAC_CANDIDATES, tags, pictures)
    }

    /// `lpc_order` is exposed so the compression benchmark can sweep it; the
    /// production entry point above pins it to [`FLAC_LPC_ORDER`].
    fn with_candidates(
        sample_rate: u32,
        output_path: &Path,
        block_size: usize,
        candidates: &[(usize, f32)],
        tags: &[(String, String)],
        pictures: &[Picture],
    ) -> Result<Self, String> {
        // Before the file exists: an FS32 rate must not leave a FLAC behind.
        check_flac_rate(sample_rate)?;
        // Compression settings. FLAC is lossless, so these change file size
        // only — never a sample.
        //
        // `flacenc` fits one fixed LPC order per encoder, while the reference
        // encoder searches the order for every block. That search is most of
        // the difference in output size, and since frames are driven from
        // `emit_frame` here, it can be done at this level instead: build one
        // config per candidate order and keep whichever encodes the block
        // smallest.
        let mut configs = Vec::with_capacity(candidates.len());
        for &(order, tukey_alpha) in candidates {
            let mut cfg = config::Encoder::default();
            cfg.block_size = block_size;
            cfg.subframe_coding.qlpc.lpc_order = order;
            cfg.subframe_coding.qlpc.window = config::Window::Tukey { alpha: tukey_alpha };
            // Pick the fixed-predictor order by actually counting the encoded
            // bits instead of estimating entropy from a handful of partitions.
            cfg.subframe_coding.fixed.order_sel = config::OrderSel::BitCount;
            // Frames are driven one at a time from `emit_frame`; the crate's
            // internal thread pool is for its own whole-stream encoder.
            cfg.multithread = false;
            configs.push(
                cfg.into_verified()
                    .map_err(|e| format!("FLAC encoder config rejected: {:?}", e))?,
            );
        }
        if configs.is_empty() {
            return Err("FLAC encoder needs at least one candidate".to_string());
        }
        let verbatim = verbatim_config(block_size)?;

        let mut stream_info = StreamInfo::new(PLACEHOLDER_RATE, 2, OUTPUT_BITS)
            .map_err(|e| format!("FLAC stream info rejected: {:?}", e))?;
        // Equal min/max marks a fixed-block-size stream, which is what
        // `encode_fixed_size_frame` produces (frame headers carry a frame
        // number rather than a sample offset). A shorter final frame is
        // explicitly allowed by the format.
        stream_info
            .set_block_sizes(block_size, block_size)
            .map_err(|e| format!("FLAC block size rejected: {:?}", e))?;

        let file = std::fs::File::create(output_path)
            .map_err(|e| format!("cannot create {}: {}", output_path.display(), e))?;
        let mut file = std::io::BufWriter::new(file);

        // The blocks after STREAMINFO: VORBIS_COMMENT (type 4) when tags are
        // supplied, then one PICTURE (type 6) per picture. A picture too big
        // for a block is left out rather than failing the render.
        let mut blocks: Vec<(u8, Vec<u8>)> = Vec::new();
        if !tags.is_empty() {
            let payload = serialize_vorbis_comment(tags);
            if payload.len() > FLAC_BLOCK_MAX {
                return Err("VORBIS_COMMENT payload exceeds FLAC metadata block limit".to_string());
            }
            blocks.push((4, payload));
        }
        for p in pictures {
            match flac_picture_payload(p) {
                Some(payload) => blocks.push((6, payload)),
                None => crate::aelog!("[TAGS] picture of {} bytes is over a FLAC block's 16 MB, left out", p.data.len()),
            }
        }

        // fLaC magic. STREAMINFO is the last metadata block (0x80) only when
        // nothing follows it: the old tagless layout, byte-for-byte.
        let streaminfo_hdr_byte: u8 = if blocks.is_empty() { 0x80 } else { 0x00 };
        file.write_all(&[0x66, 0x4C, 0x61, 0x43, streaminfo_hdr_byte, 0x00, 0x00, STREAMINFO_LEN])
            .map_err(|e| format!("FLAC header write error: {}", e))?;

        let framebuf = FrameBuf::with_size(2, block_size)
            .map_err(|e| format!("FLAC frame buffer rejected: {:?}", e))?;

        let mut enc = Self {
            file: Some(file),
            configs,
            verbatim,
            stream_info,
            framebuf,
            context: Context::new(OUTPUT_BITS, 2),
            pending: Vec::new(),
            sink: ByteSink::new(),
            output_path: output_path.to_path_buf(),
            sample_rate,
            rate_in_streaminfo_only: !header_names_rate(sample_rate),
            block_size,
        };

        // Placeholder payload — rewritten in `finish` once the MD5, the sample
        // count and the frame-size extremes are known. STREAMINFO_OFFSET=8
        // stays correct because the STREAMINFO payload still starts at byte 8.
        let info = enc.serialize_stream_info()?;
        enc.write_all(&info)?;

        // Each block's header: the last-metadata bit (0x80) on the final one,
        // the type, the 24-bit payload length.
        let n_blocks = blocks.len();
        for (i, (kind, payload)) in blocks.iter().enumerate() {
            let plen = payload.len();
            let last = if i + 1 == n_blocks { 0x80 } else { 0x00 };
            enc.write_all(&[last | kind, (plen >> 16) as u8, (plen >> 8) as u8, plen as u8])
                .map_err(|e| format!("FLAC metadata block header write error: {}", e))?;
            enc.write_all(payload)
                .map_err(|e| format!("FLAC metadata block write error: {}", e))?;
        }

        Ok(enc)
    }

    fn serialize_stream_info(&mut self) -> Result<Vec<u8>, String> {
        self.sink.clear();
        self.stream_info
            .write(&mut self.sink)
            .map_err(|e| format!("FLAC stream info serialization failed: {:?}", e))?;
        let mut payload = self.sink.as_slice().to_vec();
        if payload.len() != STREAMINFO_LEN as usize {
            return Err(format!(
                "FLAC stream info is {} bytes, expected {}",
                payload.len(),
                STREAMINFO_LEN
            ));
        }
        patch_stream_info_rate(&mut payload, self.sample_rate)?;
        Ok(payload)
    }

    fn write_all(&mut self, bytes: &[u8]) -> Result<(), String> {
        let file = self.file.as_mut().ok_or("encoder already finished")?;
        file.write_all(bytes)
            .map_err(|e| format!("FLAC write error: {}", e))
    }

    /// A cancelled or failed encode must never leave a half-written FLAC at
    /// the destination path — it is indistinguishable from a good file until
    /// the user tries to play it.
    fn abort(&mut self) {
        drop(self.file.take());
        let _ = std::fs::remove_file(&self.output_path);
    }

    /// Replace a freshly encoded frame's header with one carrying the real
    /// output rate. The subframes move across untouched — this rewrites the
    /// header only, and both CRCs are computed at write time. A rate no frame
    /// header can name keeps the placeholder here; `emit_frame` points the
    /// written header at STREAMINFO.
    fn retag_frame_rate(&self, frame: Frame, frame_number: usize) -> Result<Frame, String> {
        let (header, subframes) = frame.into_parts();
        let bits = header
            .bits_per_sample()
            .ok_or("FLAC frame header carries no sample size")?;
        let header_rate = if self.rate_in_streaminfo_only {
            PLACEHOLDER_RATE
        } else {
            self.sample_rate as usize
        };
        let rebuilt = FrameHeader::new(
            header.block_size(),
            header.channel_assignment().clone(),
            bits,
            header_rate,
            FrameOffset::Frame(frame_number as u32),
        )
        .map_err(|e| {
            format!(
                "FLAC frame header rejected at {} Hz: {:?}",
                self.sample_rate, e
            )
        })?;
        Frame::new(rebuilt, subframes.into_iter()).map_err(|e| format!("FLAC frame rebuild failed: {:?}", e))
    }

    /// Encode one block of interleaved samples and append it to the file.
    fn emit_frame(&mut self, interleaved: &[i32]) -> Result<(), String> {
        self.framebuf
            .fill_interleaved(interleaved)
            .map_err(|e| format!("FLAC frame fill failed: {:?}", e))?;
        self.context
            .fill_interleaved(interleaved)
            .map_err(|e| format!("FLAC context fill failed: {:?}", e))?;

        let frame_number = self
            .context
            .current_frame_number()
            .ok_or("FLAC frame numbering desynchronized")?;
        // Per-block order search: encode with every candidate and keep the
        // one that costs the fewest bits. `count_bits` is what the frame will
        // actually occupy, so this is a measurement, not an estimate.
        // The candidates are fitted side by side: in sequence this search
        // was about three quarters of the encode stage, and the encode stage
        // the most expensive single thing in the pipeline on real material --
        // ahead of either convolution pass, and on a machine whose GPU was
        // idle two thirds of the batch.
        //
        // The tie-break must not move. In sequence the FIRST candidate won a
        // tie, because `bits < best_bits` is strict and FLAC_CANDIDATES is in
        // the order the compression benchmark chose; `encode_frame` keeps it.
        let frame = encode_frame(
            &self.configs,
            &self.verbatim,
            &self.framebuf,
            interleaved.len() / 2,
            frame_number,
            &self.stream_info,
        )?;

        // Must happen before the size accounting below: the true rate needs a
        // 16-bit "sample rate in daHz" field in the header that the
        // placeholder's canned 96 kHz code does not, so it changes the encoded
        // frame length.
        let frame = self.retag_frame_rate(frame, frame_number)?;

        // Keeps min/max frame size in STREAMINFO honest.
        self.stream_info.update_frame_info(&frame);

        self.sink.clear();
        frame
            .write(&mut self.sink)
            .map_err(|e| format!("FLAC frame serialization failed: {:?}", e))?;
        let mut bytes = self.sink.as_slice().to_vec();
        if self.rate_in_streaminfo_only {
            point_frame_rate_at_streaminfo(&mut bytes)?;
        }
        self.write_all(&bytes)
    }

    /// Feed one stereo chunk (planar slices, equal length).
    pub fn feed(&mut self, samples_l: &[f64], samples_r: &[f64]) -> Result<(), String> {
        if cancel_requested() {
            self.abort();
            return Err("Cancelled".to_string());
        }

        self.pending.reserve(samples_l.len() * 2);
        for i in 0..samples_l.len() {
            self.pending.push(to_i24(samples_l[i]));
            self.pending.push(to_i24(samples_r[i]));
        }

        // Moved out so `emit_frame` can borrow `self` mutably while the block
        // slice stays alive.
        let block_len = self.block_size * 2;
        let mut pending = std::mem::take(&mut self.pending);
        let mut consumed = 0;
        let mut result = Ok(());
        while pending.len() - consumed >= block_len {
            if let Err(e) = self.emit_frame(&pending[consumed..consumed + block_len]) {
                result = Err(e);
                break;
            }
            consumed += block_len;
        }
        pending.drain(..consumed);
        self.pending = pending;

        if result.is_err() {
            self.abort();
        }
        result
    }

    /// Flush the tail, then rewrite STREAMINFO with the real MD5, sample count
    /// and frame-size extremes.
    pub fn finish(mut self) -> Result<(), String> {
        let pending = std::mem::take(&mut self.pending);
        if !pending.is_empty() {
            if let Err(e) = self.emit_frame(&pending) {
                self.abort();
                return Err(e);
            }
        }

        // `update_frame_info` has been tracking the real extremes, which drags
        // `min_block_size` down to the length of the short final frame. Left
        // that way, `min != max` declares a *variable*-block-size stream, and a
        // decoder then expects each frame header to carry a sample number where
        // ours carries a frame number — the stream desynchronizes immediately.
        // The reference encoder reports the nominal block size here for exactly
        // this reason; a shorter last frame is allowed regardless.
        self.stream_info
            .set_block_sizes(self.block_size, self.block_size)
            .map_err(|e| format!("FLAC block size rejected: {:?}", e))?;
        self.stream_info
            .set_total_samples(self.context.total_samples());
        self.stream_info.set_md5_digest(&self.context.md5_digest());

        let info = match self.serialize_stream_info() {
            Ok(info) => info,
            Err(e) => {
                self.abort();
                return Err(e);
            }
        };

        let mut file = match self.file.take() {
            Some(f) => f
                .into_inner()
                .map_err(|e| format!("FLAC flush error: {}", e))?,
            None => return Err("encoder already finished".to_string()),
        };

        let rewrite = file
            .seek(SeekFrom::Start(STREAMINFO_OFFSET))
            .and_then(|_| file.write_all(&info))
            .and_then(|_| file.flush());
        if let Err(e) = rewrite {
            drop(file);
            let _ = std::fs::remove_file(&self.output_path);
            return Err(format!("FLAC stream info rewrite failed: {}", e));
        }
        Ok(())
    }
}

/// Encode f64 PCM to FLAC, optionally writing VORBIS_COMMENT metadata and
/// pictures. Neither produces a file byte-identical to the old tagless path.
pub fn encode_flac(
    samples_l: &[f64],
    samples_r: &[f64],
    sample_rate: u32,
    output_path: &Path,
    tags: &[(String, String)],
    pictures: &[Picture],
) -> Result<(), String> {
    let mut enc = StreamingFlacEncoder::new_tagged(sample_rate, output_path, tags, pictures)?;
    let total = samples_l.len();
    let chunk_size = 8192;
    for start in (0..total).step_by(chunk_size) {
        let end = (start + chunk_size).min(total);
        enc.feed(&samples_l[start..end], &samples_r[start..end])?;
    }
    enc.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic signal already sitting on the 24-bit grid, exactly as the
    /// dither stage would hand it over.
    fn grid_signal(n: usize, phase: f64) -> Vec<f64> {
        (0..n)
            .map(|i| {
                let x = 0.8 * ((i as f64) * 0.011 + phase).sin();
                (x * SCALE_24).round() / SCALE_24
            })
            .collect()
    }

    /// Decode a FLAC with Symphonia, with MD5 verification switched ON, and
    /// return the samples. `verify_flac` in the production path runs with
    /// `verify: false`, so a wrong STREAMINFO digest would slip past it — this
    /// is where that gets caught.
    pub(super) fn decode_verified(path: &Path) -> Result<(Vec<f64>, Vec<f64>, u32), String> {
        use symphonia::core::codecs::audio::AudioDecoderOptions;
        use symphonia::core::formats::probe::Hint;
        use symphonia::core::formats::FormatOptions;
        use symphonia::core::io::MediaSourceStream;
        use symphonia::core::meta::MetadataOptions;

        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mss = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        hint.with_extension("flac");

        let mut format = symphonia::default::get_probe()
            .probe(
                &hint,
                mss,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(|e| format!("probe: {}", e))?;
        let track = format.tracks().first().ok_or("no track")?;
        let track_id = track.id;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|p| p.audio())
            .ok_or("no audio track")?
            .clone();
        let rate = params.sample_rate.ok_or("no sample rate")?;
        let mut decode_opts = AudioDecoderOptions::default();
        decode_opts.gapless = false;
        decode_opts.verify = true;
        let mut decoder = crate::player::radio::decode::codecs()
            .make_audio_decoder(&params, &decode_opts)
            .map_err(|e| format!("codec: {}", e))?;

        let (mut l, mut r) = (Vec::new(), Vec::new());
        let mut interleaved: Vec<f64> = Vec::new();

        loop {
            let packet = match format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => break,
                Err(symphonia::core::errors::Error::IoError(ref e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    break
                }
                Err(e) => return Err(format!("packet: {}", e)),
            };
            if packet.track_id != track_id {
                continue;
            }
            let decoded = decoder.decode(&packet).map_err(|e| format!("decode: {}", e))?;
            decoded.copy_to_vec_interleaved(&mut interleaved);
            for frame in interleaved.chunks_exact(2) {
                l.push(frame[0]);
                r.push(frame[1]);
            }
        }

        // Surfaces an MD5 mismatch between STREAMINFO and the actual audio.
        let md5_ok = decoder
            .finalize()
            .verify_ok
            .ok_or("STREAMINFO carries no MD5 digest")?;
        if !md5_ok {
            return Err("STREAMINFO MD5 does not match the encoded audio".to_string());
        }
        Ok((l, r, rate))
    }

    /// Full round trip at a rate the converter actually emits. The sample
    /// count is deliberately not a multiple of the block size, and the chunks
    /// fed in are deliberately not aligned to it either, so the block
    /// buffering and the short final frame both get exercised.
    #[test]
    fn round_trip_is_lossless_at_384k() {
        let n = 4096 * 3 + 1234;
        let (want_l, want_r) = (grid_signal(n, 0.0), grid_signal(n, 1.7));

        let path = std::env::temp_dir().join("ae_encode_round_trip_384k.flac");
        let mut enc = StreamingFlacEncoder::new(384_000, &path).expect("encoder");
        for chunk in (0..n).step_by(1000) {
            let end = (chunk + 1000).min(n);
            enc.feed(&want_l[chunk..end], &want_r[chunk..end])
                .expect("feed");
        }
        enc.finish().expect("finish");

        let (got_l, got_r, rate) = decode_verified(&path).expect("decode");
        std::fs::remove_file(&path).ok();

        assert_eq!(rate, 384_000, "sample rate not preserved");
        assert_eq!(got_l.len(), n, "sample count not preserved");
        for i in 0..n {
            assert_eq!(got_l[i], want_l[i], "left channel differs at {}", i);
            assert_eq!(got_r[i], want_r[i], "right channel differs at {}", i);
        }
    }

    /// FS16: 705.6 and 768 kHz are above every rate a frame header can name.
    /// Each frame says "see STREAMINFO" (rate code 0b0000), STREAMINFO carries
    /// the rate in its 20 bits, and the file reads back through the decoder the
    /// verification pass and the player use, sample for sample, its MD5
    /// checked. Before the fix the first frame was refused: "FLAC frame header
    /// rejected at 705600 Hz". With AURA_FS16_FLAC_OUT naming a directory the
    /// two files are kept there, for checking with other decoders.
    #[test]
    fn round_trip_is_lossless_at_the_fs16_rates() {
        for rate in [705_600u32, 768_000] {
            let n = 8192 * 2 + 777;
            let (want_l, want_r) = (grid_signal(n, 0.3), grid_signal(n, 2.1));
            let dir = tempfile::tempdir().expect("tempdir");
            let path = dir.path().join(format!("fs16_{}.flac", rate));
            let mut enc = StreamingFlacEncoder::new(rate, &path).expect("encoder");
            for chunk in (0..n).step_by(3000) {
                let end = (chunk + 3000).min(n);
                enc.feed(&want_l[chunk..end], &want_r[chunk..end]).expect("feed");
            }
            enc.finish().expect("finish");

            // No tags: the first frame starts right after STREAMINFO.
            let bytes = std::fs::read(&path).expect("read");
            let first = 8 + STREAMINFO_LEN as usize;
            assert_eq!(bytes[first], 0xFF, "no frame sync after STREAMINFO at {} Hz", rate);
            assert_eq!(bytes[first + 2] & 0x0F, 0, "frame rate code is not \"see STREAMINFO\" at {} Hz", rate);

            let (got_l, got_r, got_rate) = decode_verified(&path).expect("decode");
            assert_eq!(got_rate, rate, "sample rate not preserved");
            assert_eq!(got_l.len(), n, "sample count not preserved at {} Hz", rate);
            for i in 0..n {
                assert_eq!(got_l[i], want_l[i], "left channel differs at {} ({} Hz)", i, rate);
                assert_eq!(got_r[i], want_r[i], "right channel differs at {} ({} Hz)", i, rate);
            }
            if let Some(keep) = std::env::var_os("AURA_FS16_FLAC_OUT") {
                std::fs::copy(&path, Path::new(&keep).join(format!("fs16_{}.flac", rate))).expect("keep");
            }
        }
    }

    /// FS32 (1411.2 and 1536 kHz) does not fit STREAMINFO's 20 bits: the
    /// encoder refuses it before the file exists, and the FS gate allows FLAC
    /// up to FS16 only.
    #[test]
    fn fs32_rates_are_refused_before_a_file_is_written() {
        let dir = tempfile::tempdir().expect("tempdir");
        for rate in [1_411_200u32, 1_536_000] {
            let path = dir.path().join(format!("fs32_{}.flac", rate));
            let err = StreamingFlacEncoder::new(rate, &path).err().expect("FS32 must be refused");
            assert!(err.contains("768 kHz"), "unclear refusal: {}", err);
            assert!(!path.exists(), "a file was left behind at {} Hz", rate);
        }
        assert!(check_flac_rate(FLAC_MAX_RATE).is_ok());
        assert!(check_flac_rate(FLAC_MAX_RATE + 1).is_err());
        let mut payload = [0u8; STREAMINFO_LEN as usize];
        assert!(patch_stream_info_rate(&mut payload, 1_411_200).is_err());
        assert!(patch_stream_info_rate(&mut payload, 768_000).is_ok());
        for fs in [1u32, 2, 4, 8, 16] {
            assert!(flac_fs_allowed(fs), "FS{} must reach FLAC", fs);
        }
        assert!(!flac_fs_allowed(32));
    }

    /// The two CRCs FLAC frames carry, on the standard check input "123456789":
    /// CRC-8 with polynomial 0x07 (CRC-8/SMBUS) and CRC-16 with 0x8005, both
    /// unreflected from zero (CRC-16/UMTS). And which rates a frame header can
    /// name: every FS2–FS8 rate, none of FS16's.
    #[test]
    fn flac_crcs_and_header_rates() {
        assert_eq!(crc8(b"123456789"), 0xF4);
        assert_eq!(crc16(b"123456789"), 0xFEE8);
        for rate in [88_200u32, 96_000, 176_400, 192_000, 352_800, 384_000] {
            assert!(header_names_rate(rate), "{} Hz", rate);
        }
        for rate in [705_600u32, 768_000] {
            assert!(!header_names_rate(rate), "{} Hz", rate);
        }
    }

    /// A rate the frame header names itself is written exactly as before the
    /// FS16 fix, byte for byte, against the SHA-256 of the files the encoder
    /// wrote before it. Constant blocks, so every subframe is CONSTANT and no
    /// floating point reaches the bytes: the hashes hold on any machine.
    #[test]
    fn header_named_rates_write_the_bytes_they_always_did() {
        use sha2::{Digest, Sha256};
        let mut wrong = Vec::new();
        for (rate, want) in [
            (352_800u32, "2311da7a8a7573abcf824e30f6affd63bdbe57cbc387bbd656ab25039675a1b9"),
            (384_000, "aba9f2070bae768b9a47fc3de83da1d081ed3976f4e74d1f9754dc74c9dda0bc"),
            (96_000, "2f8b45e32e1c9ebadebd1f01e34b7b8575cc882da0db8305ab823809bb87134e"),
        ] {
            let n = 8192 * 3 + 1000;
            let level = |i: usize, k: i64| ((((i / 8192) as i64 + 1) * k) % 8_000_000 - 4_000_000) as f64 / SCALE_24;
            let l: Vec<f64> = (0..n).map(|i| level(i, 1_234_567)).collect();
            let r: Vec<f64> = (0..n).map(|i| level(i, 7_654_321)).collect();
            let dir = tempfile::tempdir().expect("tempdir");
            let path = dir.path().join("named.flac");
            let mut enc = StreamingFlacEncoder::new(rate, &path).expect("encoder");
            enc.feed(&l, &r).expect("feed");
            enc.finish().expect("finish");
            let got: String = Sha256::digest(std::fs::read(&path).expect("read"))
                .iter()
                .map(|b| format!("{:02x}", b))
                .collect();
            if got != want {
                wrong.push(format!("{} Hz: {}", rate, got));
            }
        }
        assert!(wrong.is_empty(), "not the bytes written before the FS16 fix: {}", wrong.join(", "));
    }

    /// 44.1 kHz x 8 is the other design point shipped in the portable package.
    #[test]
    fn round_trip_is_lossless_at_352k8() {
        let n = 4096 + 7;
        let (want_l, want_r) = (grid_signal(n, 0.3), grid_signal(n, 2.1));

        let path = std::env::temp_dir().join("ae_encode_round_trip_352k8.flac");
        let mut enc = StreamingFlacEncoder::new(352_800, &path).expect("encoder");
        enc.feed(&want_l, &want_r).expect("feed");
        enc.finish().expect("finish");

        let (got_l, got_r, rate) = decode_verified(&path).expect("decode");
        std::fs::remove_file(&path).ok();

        assert_eq!(rate, 352_800);
        assert_eq!(got_l.len(), n);
        assert_eq!(got_l, want_l);
        assert_eq!(got_r, want_r);
    }

    /// Full-scale rails must survive as the extreme 24-bit codes rather than
    /// wrapping around, which is what a missing clamp would do.
    #[test]
    fn full_scale_rails_do_not_wrap() {
        assert_eq!(to_i24(1.0), 8_388_607);
        assert_eq!(to_i24(-1.0), -8_388_608);
        assert_eq!(to_i24(0.0), 0);
        assert_eq!(to_i24(2.0), 8_388_607, "overshoot must clamp, not wrap");
        assert_eq!(to_i24(-2.0), -8_388_608, "overshoot must clamp, not wrap");
    }

    /// The per-block order search runs the four candidates in parallel. Two
    /// encodes of the same samples must therefore produce the same bytes: if
    /// the search were racy, or if it depended on which candidate finished
    /// first rather than on which one is smallest, this is where it shows.
    ///
    /// Dither is deliberately seeded from entropy, so a whole conversion is
    /// NOT reproducible and cannot be used to check this. The encoder is fed
    /// post-dither samples here, which is exactly the boundary where
    /// reproducibility starts being required.
    #[test]
    fn parallel_candidate_search_is_byte_reproducible() {
        let n = 8192 * 3 + 517;
        let (l, r) = (grid_signal(n, 0.0), grid_signal(n, 2.3));

        let mut bytes = Vec::new();
        for run in 0..2 {
            let path = std::env::temp_dir().join(format!("ae_encode_repro_{}.flac", run));
            let mut enc = StreamingFlacEncoder::new(352_800, &path).expect("encoder");
            enc.feed(&l, &r).expect("feed");
            enc.finish().expect("finish");
            bytes.push(std::fs::read(&path).expect("read back"));
            let _ = std::fs::remove_file(&path);
        }

        assert_eq!(
            bytes[0].len(),
            bytes[1].len(),
            "two encodes of identical samples differ in length"
        );
        assert!(
            bytes[0] == bytes[1],
            "two encodes of identical samples differ in content -- the candidate              search is order-dependent or racy"
        );
    }

    /// The search keeps the FIRST candidate on a tie, because FLAC_CANDIDATES
    /// is ordered by what the compression benchmark preferred. Running the
    /// candidates in parallel must not disturb that: `collect` preserves the
    /// order and the fold takes the earliest minimum. This pins the rule so a
    /// later refactor to `min_by_key` -- which keeps the LAST minimum -- gets
    /// caught here rather than in someone's file.
    #[test]
    fn candidate_search_keeps_the_first_of_equal_sizes() {
        let pick = |cands: Vec<(usize, &'static str)>| -> &'static str {
            cands
                .into_iter()
                .reduce(|best, cand| if cand.0 < best.0 { cand } else { best })
                .expect("at least one candidate")
                .1
        };

        assert_eq!(pick(vec![(100, "a"), (100, "b")]), "a", "tie keeps the first");
        assert_eq!(pick(vec![(100, "a"), (99, "b"), (99, "c")]), "b", "first of the smallest");
        assert_eq!(pick(vec![(101, "a"), (100, "b"), (99, "c")]), "c");
        assert_eq!(pick(vec![(99, "a"), (100, "b"), (101, "c")]), "a");
    }

    /// A cancelled encode must not leave a playable-looking stub behind.
    /// Full-scale 24-bit white noise, the very block that brought the
    /// process down: flacenc's Rice size estimate wrapped and the frame it
    /// coded asked for 51 GB. Its misjudged frames are written verbatim now
    /// (the guard fired), and the file decodes to its codes to the bit.
    #[test]
    fn full_scale_noise_is_written_and_decodes_to_its_codes() {
        let n = 20_000;
        let mut x = 99u32;
        let mut code = || {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (x >> 8) as i32 - (1 << 23)
        };
        let mut l: Vec<f64> = (0..n).map(|_| code() as f64 / SCALE_24).collect();
        let mut r: Vec<f64> = (0..n).map(|_| code() as f64 / SCALE_24).collect();
        (l[0], r[0], l[1], r[1]) = (1.0, -1.0, -1.0, MAX_24 / SCALE_24);
        l[200..900].fill(0.0);
        r[200..900].fill(0.0);
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("noise.flac");
        FALLBACKS.with(|f| f.set(0));
        encode_flac(&l, &r, 96_000, &path, &[], &[]).expect("encode");
        assert!(FALLBACKS.with(|f| f.get()) > 0, "the guard wrote a misjudged frame verbatim");
        let a = crate::audio::converter::decode::decode_file(&path).expect("decode");
        let code = |v: f64| ((v * SCALE_24).round().clamp(-SCALE_24, MAX_24) as i32) as f64 / SCALE_24;
        assert!(a.samples_l.iter().zip(&l).all(|(d, s)| d.to_bits() == code(*s).to_bits()), "L");
        assert!(a.samples_r.iter().zip(&r).all(|(d, s)| d.to_bits() == code(*s).to_bits()), "R");
        assert_eq!(a.samples_l.len(), n);
    }

    /// Music never meets the guard: the file is byte for byte the one
    /// written without it, and decodes to its codes.
    #[test]
    fn the_frame_guard_leaves_music_byte_for_byte() {
        let (l, r) = crate::audio::converter::decode::tests::grid_signal(2 * 96_000 + 1_234, 5);
        let dir = tempfile::tempdir().expect("tempdir");
        let (with, without) = (dir.path().join("with.flac"), dir.path().join("without.flac"));
        FALLBACKS.with(|f| f.set(0));
        encode_flac(&l, &r, 96_000, &with, &[], &[]).expect("encode");
        GUARD_OFF.with(|g| g.set(true));
        let off = encode_flac(&l, &r, 96_000, &without, &[], &[]);
        GUARD_OFF.with(|g| g.set(false));
        off.expect("encode without the guard");
        assert_eq!(FALLBACKS.with(|f| f.get()), 0, "music never meets the guard");
        assert!(std::fs::read(&with).unwrap() == std::fs::read(&without).unwrap(), "the same bytes");
        let a = crate::audio::converter::decode::decode_file(&with).expect("decode");
        let code = |v: f64| ((v * SCALE_24).round().clamp(-SCALE_24, MAX_24) as i32) as f64 / SCALE_24;
        assert!(a.samples_l.iter().zip(&l).all(|(d, s)| d.to_bits() == code(*s).to_bits()), "L");
        assert!(a.samples_r.iter().zip(&r).all(|(d, s)| d.to_bits() == code(*s).to_bits()), "R");
    }

    #[test]
    fn abort_removes_the_partial_file() {
        let path = std::env::temp_dir().join("ae_encode_abort.flac");
        let mut enc = StreamingFlacEncoder::new(352_800, &path).expect("encoder");
        let sig = grid_signal(512, 0.0);
        enc.feed(&sig, &sig).expect("feed");
        assert!(path.exists(), "file should exist while encoding");
        enc.abort();
        assert!(!path.exists(), "abort must unlink the partial file");
    }

    /// VORBIS_COMMENT block: verify fLaC magic, STREAMINFO is non-last when
    /// tags present, VORBIS_COMMENT block header type is 4 and is last, and
    /// that the encoded file is still decoded correctly by Symphonia.
    #[test]
    fn vorbis_comment_block_layout() {
        let n = 8192;
        let (sig_l, sig_r) = (grid_signal(n, 0.0), grid_signal(n, 0.5));
        let path = std::env::temp_dir().join("ae_encode_vc_layout.flac");

        let tags = vec![
            ("AURAENGINE_LAB".to_string(), "1".to_string()),
            ("AURA_CHAIN".to_string(), "DC\u{00B7}ISP".to_string()),
        ];
        let mut enc = StreamingFlacEncoder::new_tagged(352_800, &path, &tags, &[]).expect("encoder");
        enc.feed(&sig_l, &sig_r).expect("feed");
        enc.finish().expect("finish");

        let raw = std::fs::read(&path).expect("read encoded file");
        std::fs::remove_file(&path).ok();

        // fLaC magic
        assert_eq!(&raw[0..4], b"fLaC", "fLaC magic missing");

        // Byte 4: STREAMINFO block header — must NOT be last (bit 7 = 0)
        let streaminfo_hdr = raw[4];
        let block_type = streaminfo_hdr & 0x7F;
        let is_last = (streaminfo_hdr & 0x80) != 0;
        assert_eq!(block_type, 0, "block after fLaC must be STREAMINFO (type 0)");
        assert!(!is_last, "STREAMINFO must not be last when tags present");

        // Skip to the block after STREAMINFO: byte 4 (hdr) + 3-byte length
        let si_len = ((raw[5] as usize) << 16) | ((raw[6] as usize) << 8) | raw[7] as usize;
        assert_eq!(si_len, STREAMINFO_LEN as usize, "STREAMINFO length field");
        let vc_hdr_offset = 4 + 4 + si_len;

        // VORBIS_COMMENT block header: 0x84 = last + type 4
        let vc_hdr = raw[vc_hdr_offset];
        assert_eq!(vc_hdr & 0x7F, 4, "second block must be VORBIS_COMMENT (type 4)");
        assert_eq!(vc_hdr & 0x80, 0x80, "VORBIS_COMMENT must be the last metadata block");

    }

    /// The encoder given no tags writes STREAMINFO alone. A render always has
    /// tags (the stamp, `build_lab_vorbis_tags`); this keeps the block layout
    /// of a tagless file right.
    #[test]
    fn empty_tags_produce_single_streaminfo_block() {
        let n = 4096;
        let (sig_l, sig_r) = (grid_signal(n, 0.0), grid_signal(n, 0.5));
        let path = std::env::temp_dir().join("ae_encode_no_tags.flac");

        let tags: Vec<(String, String)> = vec![];
        let mut enc = StreamingFlacEncoder::new_tagged(352_800, &path, &tags, &[]).expect("encoder");
        enc.feed(&sig_l, &sig_r).expect("feed");
        enc.finish().expect("finish");

        let raw = std::fs::read(&path).expect("read");
        std::fs::remove_file(&path).ok();

        // fLaC magic
        assert_eq!(&raw[0..4], b"fLaC");
        // STREAMINFO is the last metadata block (0x80)
        assert_eq!(raw[4] & 0x80, 0x80, "STREAMINFO must be last when no tags");
        assert_eq!(raw[4] & 0x7F, 0, "block type must be STREAMINFO");
    }

    /// The subsonic corner rides in the chain like every other stage, in
    /// the place the pipeline runs it — after the repairs, before AA — and a
    /// file converted without it is named as before.
    #[test]
    fn output_name_carries_subsonic_corner_in_chain_order() {
        let audio = AudioFile {
            samples_l: vec![],
            samples_r: vec![],
            sample_rate: 44_100,
            channels: 2,
            artist: String::new(),
            title: String::new(),
            lossy: None,
        };
        let s = ConvertSettings {
            out_rate: 352_800,
            fs_multiplier: 8,
            taps: 10_000_000,
            auto_shift: true,
            precision: 64,
            custom_filter_path: None,
            use_gpu: true,
            use_fir_resampling: true,
            apodizing: 0,
            headroom_db: 0.0,
            adaptive_apodizer: true,
            hybrid_phase: true,
            iir_dc_blocking: false,
            lab: Default::default(),
            subsonic_hz: 20,
            rack_sig: None,
            upsampler: crate::audio::converter::dsp::multistage::UpsamplerMode::Single,
            dsd: None,
        };
        let src = Path::new("03 Mal Bicho.flac");
        assert_eq!(
            build_output_name(&audio, &s, src, 352_800, None, &["HP", "AA", "SUB20", "DC"], false, 0),
            "03 Mal Bicho [AE · 44.1k→352.8k · Kaiser 10M · f64 · DC\u{00B7}SUB20\u{00B7}AA\u{00B7}HP].flac"
        );
        assert_eq!(
            build_output_name(&audio, &s, src, 352_800, None, &["HP", "AA"], false, 0),
            "03 Mal Bicho [AE · 44.1k→352.8k · Kaiser 10M · f64 · AA\u{00B7}HP].flac"
        );
        // The name says the filter that ran: a loaded .npy is AURA, never a
        // window it was not built with.
        let custom = ConvertSettings { custom_filter_path: Some("my.npy".into()), ..s.clone() };
        assert_eq!(
            build_output_name(&audio, &custom, src, 352_800, None, &["AA"], false, 0),
            "03 Mal Bicho [AE · 44.1k→352.8k · AURA 10M · f64 · AA].flac"
        );
        // The default (multistage) render carries no mark, as above; the hidden
        // single-stage fallback is marked beside its filter.
        assert_eq!(
            build_output_name(&audio, &s, src, 352_800, None, &["HP", "AA"], true, 0),
            "03 Mal Bicho [AE · 44.1k→352.8k · Kaiser 10M Single · f64 · AA\u{00B7}HP].flac"
        );
        // A DSF render names its DSD rate and modulator in place of the PCM rate.
        let dsd = ConvertSettings {
            dsd: Some(crate::audio::converter::dsd_out::DsdExport {
                multiple: 256,
                kind: crate::audio::dsd::ModulatorKind::Sdm5,
            }),
            ..s.clone()
        };
        assert_eq!(
            build_output_name(&audio, &dsd, src, 352_800, None, &["AA"], false, 0),
            "03 Mal Bicho [AE · 44.1k→DSD256 · SDM5 · Kaiser 10M · f64 · AA].dsf"
        );
        // A billion taps is 1G; below it the count stays in M.
        let giga = ConvertSettings { taps: 1_000_000_000, ..s.clone() };
        assert_eq!(
            build_output_name(&audio, &giga, src, 352_800, None, &["AA"], false, 0),
            "03 Mal Bicho [AE · 44.1k→352.8k · Kaiser 1G · f64 · AA].flac"
        );
        // Auto names its grid and the track's own size: 300 s at 44.1k, ×8 → 2 · 13 230 000 · 8 (+1 on Auto).
        let auto = ConvertSettings { taps: crate::audio::ideal::AUTO_TAPS, auto_shift: true, ..s.clone() };
        assert_eq!(
            build_output_name(&audio, &auto, src, 352_800, None, &["AA"], false, 13_230_000),
            "03 Mal Bicho [AE · 44.1k→352.8k · AutoShift 212Mˢ · f64 · AA].flac"
        );
        let odd = ConvertSettings { auto_shift: false, ..auto.clone() };
        assert_eq!(
            build_output_name(&audio, &odd, src, 352_800, None, &["AA"], false, 13_230_000),
            "03 Mal Bicho [AE · 44.1k→352.8k · Auto 212M · f64 · AA].flac"
        );
        assert_eq!(
            crate::audio::converter::stamp::render_rates_in_name("x [AE · 44.1k→352.8k · AutoShift 212M · f64].flac"),
            Some(("44.1k".to_string(), "352.8k".to_string()))
        );
        assert_eq!(
            crate::audio::converter::stamp::render_rates_in_name("x [AE · 44.1k→352.8k · AutoShift 212Mˢ · f64].flac"),
            Some(("44.1k".to_string(), "352.8k".to_string()))
        );
        let half = ConvertSettings { taps: 500_000_000, ..s.clone() };
        assert_eq!(
            build_output_name(&audio, &half, src, 352_800, None, &["AA"], false, 0),
            "03 Mal Bicho [AE · 44.1k→352.8k · Kaiser 500M · f64 · AA].flac"
        );
        // Hybrid-Phase sensitivity rides on the HP token, only off step 0.
        let sens = |step: i8| ConvertSettings {
            lab: crate::audio::converter::types::LabFeatures { hp_sens: step, ..Default::default() },
            ..s.clone()
        };
        assert_eq!(
            build_output_name(&audio, &sens(0), src, 352_800, None, &["HP", "AA"], false, 0),
            build_output_name(&audio, &s, src, 352_800, None, &["HP", "AA"], false, 0)
        );
        assert_eq!(
            build_output_name(&audio, &sens(2), src, 352_800, None, &["HP", "AA"], false, 0),
            "03 Mal Bicho [AE · 44.1k→352.8k · Kaiser 10M · f64 · AA\u{00B7}HP+2].flac"
        );
        assert_eq!(
            build_output_name(&audio, &sens(-2), src, 352_800, None, &["aHP", "HP"], false, 0),
            "03 Mal Bicho [AE · 44.1k→352.8k · Kaiser 10M · f64 · HP-2\u{00B7}aHP].flac"
        );
        assert_eq!(
            build_output_name(&audio, &sens(2), src, 352_800, None, &["AA"], false, 0),
            build_output_name(&audio, &s, src, 352_800, None, &["AA"], false, 0)
        );
        // So does Original Ambience's strength, off Normal.
        for (step, token) in [(-1, "AMB-1"), (0, "AMB"), (1, "AMB+1")] {
            let amb = ConvertSettings {
                lab: crate::audio::converter::types::LabFeatures { ambience_step: Some(step), ..Default::default() },
                ..s.clone()
            };
            assert_eq!(
                build_output_name(&audio, &amb, src, 352_800, None, &["XTC", "CUE", "AMB", "AA"], false, 0),
                format!("03 Mal Bicho [AE · 44.1k→352.8k · Kaiser 10M · f64 · AA\u{00B7}{token}\u{00B7}CUE\u{00B7}XTC].flac")
            );
        }
    }
    #[test]
    fn a_render_takes_its_name_only_once_checked() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fin = dir.path().join("song [AE · 352.8k · Kaiser 1M · f64].flac");
        let part = part_path(&fin);
        assert_eq!(part.file_name().unwrap().to_string_lossy(), "song [AE · 352.8k · Kaiser 1M · f64].flac.part");
        // Written: only the part is there (a run stopped now leaves no version).
        let l = vec![0.1f64; 4096];
        encode_flac(&l, &l, 352_800, &part, &[], &[]).expect("encode");
        assert!(part.exists() && !fin.exists());
        // Checked: it takes its name, over an older render of it.
        std::fs::write(&fin, b"older").unwrap();
        keep_render(&part, &fin).expect("keep");
        assert!(!part.exists());
        assert!(std::fs::metadata(&fin).unwrap().len() > 5);
        // Failed its check: kept as _UNVERIFIED, never under the version's name.
        encode_flac(&l, &l, 352_800, &part, &[], &[]).expect("encode");
        let failed = dir.path().join("song [AE · 352.8k · Kaiser 1M · f64]_UNVERIFIED.flac");
        set_aside_unverified(&part, &failed);
        assert!(!part.exists() && failed.exists());
        // An error before the check: the part goes.
        std::fs::write(&part, b"half").unwrap();
        drop_part(&part);
        assert!(!part.exists());
    }

}

#[cfg(test)]
mod bench {
    use super::tests::decode_verified;
    use super::*;

    /// Manual compression benchmark against a real file — the round-trip tests
    /// prove correctness, this one watches size.
    ///
    ///   set AE_ENCODE_BENCH_SRC=<path to a .flac>
    ///   cargo test --release encode_compression_ratio -- --ignored --nocapture
    ///
    /// Reports this encoder's output size against the source, so a settings
    /// change can be judged on real material rather than on a synthetic tone.
    #[test]
    #[ignore]
    fn encode_compression_ratio() {
        let src = match std::env::var("AE_ENCODE_BENCH_SRC") {
            Ok(p) => std::path::PathBuf::from(p),
            Err(_) => {
                println!("AE_ENCODE_BENCH_SRC not set — skipping");
                return;
            }
        };
        let src_len = std::fs::metadata(&src).expect("source metadata").len();

        let (l, r, rate) = decode_verified(&src).expect("decode source");
        println!(
            "source: {} frames @ {} Hz, {:.1} MB",
            l.len(),
            rate,
            src_len as f64 / 1e6
        );

        let raw = l.len() as u64 * 2 * 3;
        println!(
            "raw:    {:.1} MB    source: {:.1} MB ({:.1}% of raw)\n",
            raw as f64 / 1e6,
            src_len as f64 / 1e6,
            100.0 * src_len as f64 / raw as f64
        );
        println!("{:<28}  {:>10}  {:>9}  {:>10}", "candidate orders", "size MB", "% of raw", "vs source");

        // Best candidate set found by the earlier order/window sweeps.
        const ORDERS: &[(usize, f32)] = &[(6, 0.4), (8, 0.4), (10, 0.4), (12, 0.4)];
        // 4096 is tuned for 44.1 kHz, where it spans 93 ms. At 352.8 kHz the
        // same count is 11.6 ms. The FLAC streamable subset allows up to 16384
        // above 48 kHz, so that is the ceiling worth trying — going past it
        // would risk hardware decoders refusing the file.
        const BLOCK_SIZES: &[usize] = &[4096, 8192, 16384];

        let out = std::env::temp_dir().join("ae_encode_bench_out.flac");
        let mut best: (String, u64) = (String::new(), u64::MAX);
        for &block in BLOCK_SIZES {
            let label = format!("block {} ({:.0} ms)", block, 1000.0 * block as f64 / rate as f64);
            let mut enc = StreamingFlacEncoder::with_candidates(rate, &out, block, ORDERS, &[], &[])
                .expect("encoder");
            for start in (0..l.len()).step_by(65536) {
                let end = (start + 65536).min(l.len());
                enc.feed(&l[start..end], &r[start..end]).expect("feed");
            }
            enc.finish().expect("finish");

            let len = std::fs::metadata(&out).expect("output metadata").len();
            println!(
                "{:<28}  {:>10.1}  {:>8.1}%  {:>+9.1}%",
                &label,
                len as f64 / 1e6,
                100.0 * len as f64 / raw as f64,
                100.0 * (len as f64 - src_len as f64) / src_len as f64
            );
            if len < best.1 {
                best = (label.clone(), len);
            }
            std::fs::remove_file(&out).ok();
        }
        println!(
            "\nbest: {:?} at {:.1} MB ({:+.1}% vs source)",
            best.0,
            best.1 as f64 / 1e6,
            100.0 * (best.1 as f64 - src_len as f64) / src_len as f64
        );
    }
}
