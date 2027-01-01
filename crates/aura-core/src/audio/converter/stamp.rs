//! The stamp every render carries: which version made it, which generation
//! of the sound it is, and the version of each stage that ran.
//!
//! A render is the source as this app hears it. When a release changes what
//! a render holds, a file made before that is no longer what the source would
//! sound like now: the list shows the source as not converted and the player
//! plays the source, until the file is converted again. What decides it is
//! the generation of the sound ([`AURA_RENDER`]) and the stages' versions, not
//! the app's version number: a release that only touches the interface keeps
//! the library as it is. The app's version is in the file for people.
//!
//! The stamp is plain tags — VORBIS_COMMENT in a FLAC, ID3v2 `TXXX` frames in
//! a DSF — read here from the headers alone, without decoding a sample.

use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// The generation of the sound a render holds. Raise it when a release
/// changes what every render writes; a stage of its own raises its own
/// version instead (`*STAGE_VERSION` beside each stage).
// 2 (1.8.0): noise shaping above 48 kHz output and the multistage upsampler as the only one change every PCM render.
pub const AURA_RENDER: u32 = 2;

/// The app that wrote the render, as the app shows it.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The first version that stamps its renders: a render without a stamp was
/// made before it.
const FIRST_STAMPED: &str = "1.7.0";

pub const KEY_APP_VERSION: &str = "AURA_APP_VERSION";
pub const KEY_RENDER: &str = "AURA_RENDER";
pub const KEY_STAGES: &str = "AURA_STAGES";
pub const KEY_SETTINGS: &str = "AURA_SETTINGS";
/// Hybrid-Phase sensitivity ("+2", "-1"), only in a render with HP or aHP
/// at a step other than 0. Not a stage: the stages' versions do not move.
pub const KEY_HP_SENS: &str = "AURA_HP_SENS";
/// What Hybrid-Phase's hits came from, only in a render with HP or aHP:
/// `kit:drumsep` / `kit:bands` (the drum kit, as the player takes it),
/// `kick` (the network's kicks), `v6` (the detector alone). Not a stage:
/// a render without the kit stops counting once the pack is installed.
pub const KEY_HP_NET: &str = "AURA_HP_NET";

/// The resampler, always in a render.
pub const STAGE_FIR: &str = "FIR";
/// The DSD modulator, in a DSF render.
pub const STAGE_DSD: &str = "DSD";

/// The current version of a stage, by the token it has in the chain (and in
/// the file name). None for a token this build does not know.
pub fn stage_version(token: &str) -> Option<u32> {
    use crate::audio::converter::dsp::lab;
    use crate::audio::converter::{apodize, dsd_out, dsp, pipeline::hybrid_mixer};
    Some(match token {
        STAGE_FIR => dsp::filter::FIR_STAGE_VERSION,
        STAGE_DSD => dsd_out::STAGE_VERSION,
        "DC" => lab::declip::STAGE_VERSION,
        "ISP" => lab::isp::STAGE_VERSION,
        "SUB10" | "SUB15" | "SUB20" => apodize::SUBSONIC_STAGE_VERSION,
        "AHR" => lab::headroom::STAGE_VERSION,
        "AA" => apodize::AA_STAGE_VERSION,
        "PFR" => dsp::polyphase::PFR_STAGE_VERSION,
        "HP" => hybrid_mixer::HP_STAGE_VERSION,
        "aHP" => hybrid_mixer::AHP_STAGE_VERSION,
        "TFS" => lab::tfs::STAGE_VERSION,
        "AMB" => crate::player::ambience::STAGE_VERSION,
        "CUE" => crate::player::cue::STAGE_VERSION,
        "XTC" => lab::xtc::STAGE_VERSION,
        "EQ" => dsp::eq::STAGE_VERSION,
        _ => return None,
    })
}

/// The VORBIS_COMMENT vendor string of a render.
pub fn vendor() -> String {
    format!("AuraEngine {}", APP_VERSION)
}

/// What a render keeps of the page's settings signature (`KEY_SETTINGS`):
/// its SHA-256, in lower-case hex.
pub fn settings_hash(sig: &str) -> String {
    Sha256::digest(sig.as_bytes()).iter().map(|b| format!("{:02x}", b)).collect()
}

/// The stamp's tags for a render whose chain ran `lab_chain` (the tokens of
/// the file name), into DSF when `dsd`. `rack_sig` is the page's settings
/// signature, kept as its hash. `hp_sens` is the Hybrid-Phase sensitivity
/// step, stamped (`KEY_HP_SENS`) only when it is not 0 and HP or aHP ran;
/// `hp_net` what its hits came from (`KEY_HP_NET`), only when HP or aHP ran.
pub fn stamp_tags(lab_chain: &[&str], dsd: bool, rack_sig: Option<&str>, hp_sens: i8, hp_net: &str) -> Vec<(String, String)> {
    let mut stages = vec![STAGE_FIR];
    if dsd {
        stages.push(STAGE_DSD);
    }
    let mut chain: Vec<&str> = Vec::new();
    for want in crate::audio::converter::dsp::lab::CHAIN_ORDER {
        if lab_chain.contains(&want) {
            chain.push(want);
        }
    }
    let unlisted: Vec<&str> = lab_chain.iter().filter(|t| !chain.contains(t)).copied().collect();
    chain.extend(unlisted);
    stages.extend(chain);
    let stages = stages
        .iter()
        .map(|t| format!("{}:{}", t, stage_version(t).unwrap_or(0)))
        .collect::<Vec<_>>()
        .join(",");
    let mut out = vec![
        (KEY_APP_VERSION.to_string(), APP_VERSION.to_string()),
        (KEY_RENDER.to_string(), AURA_RENDER.to_string()),
        (KEY_STAGES.to_string(), stages),
    ];
    if let Some(sig) = rack_sig.filter(|s| !s.is_empty()) {
        out.push((KEY_SETTINGS.to_string(), settings_hash(sig)));
    }
    let hp = lab_chain.iter().any(|t| *t == "HP" || *t == "aHP");
    if hp_sens != 0 && hp {
        out.push((KEY_HP_SENS.to_string(), format!("{:+}", hp_sens)));
    }
    if hp && !hp_net.is_empty() {
        out.push((KEY_HP_NET.to_string(), hp_net.to_string()));
    }
    out
}

/// Whether a render still is what its source sounds like in this build.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Valid,
    /// No stamp: made before the first stamped version (or not by this app).
    NoStamp,
    /// An older generation of the sound, or an older version of a stage
    /// that ran; with the version that made it.
    Older { made_by: String },
    /// Hybrid-Phase from the detector alone while the drum kit is there
    /// now: the player hears the track with the kit.
    NoKit,
}

impl Verdict {
    /// The row's tip for a render that does not count.
    pub fn tip(&self) -> Option<String> {
        match self {
            Verdict::Valid => None,
            Verdict::NoStamp => Some(format!("Made before {} — convert again", FIRST_STAMPED)),
            Verdict::Older { made_by } => Some(format!("Made by {} — convert again", made_by)),
            Verdict::NoKit => Some("Made without the drum kit — convert again".to_string()),
        }
    }
}

fn tag<'a>(tags: &'a [(String, String)], key: &str) -> Option<&'a str> {
    tags.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.trim())
}

/// The rule, on the tags a render carries (None: it has none). A stage this
/// build does not know, or a newer version of one, does not count against a
/// render: it was made by a newer build. `kit_now`: Hybrid-Phase would take
/// the network's hits now (the pack installed), so a render with HP or aHP
/// from the detector alone (`KEY_HP_NET` absent or `v6`) does not count.
pub fn verdict(tags: Option<&[(String, String)]>, kit_now: bool) -> Verdict {
    let Some(tags) = tags else { return Verdict::NoStamp };
    let Some(render) = tag(tags, KEY_RENDER).and_then(|v| v.parse::<u32>().ok()) else {
        return Verdict::NoStamp;
    };
    let older = || Verdict::Older {
        made_by: tag(tags, KEY_APP_VERSION).filter(|v| !v.is_empty()).unwrap_or("an older version").to_string(),
    };
    if render < AURA_RENDER {
        return older();
    }
    let mut hp = false;
    for item in tag(tags, KEY_STAGES).unwrap_or("").split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let (token, version) = item.split_once(':').unwrap_or((item, "0"));
        let version = version.trim().parse::<u32>().unwrap_or(0);
        if stage_version(token.trim()).is_some_and(|now| version < now) {
            return older();
        }
        hp |= matches!(token.trim(), "HP" | "aHP");
    }
    if kit_now && hp && tag(tags, KEY_HP_NET).is_none_or(|v| v == "v6") {
        return Verdict::NoKit;
    }
    Verdict::Valid
}

/// The verdict on the file at `path`; a file that cannot be read is no
/// render to play.
pub fn check(path: &Path) -> Verdict {
    match read_render_stamp(path) {
        Ok(tags) => verdict(tags.as_deref(), crate::spatial::netkick::net_now()),
        Err(_) => Verdict::NoStamp,
    }
}

/// True when the player may play the render at `path` in place of its source.
pub fn playable(path: &Path) -> bool {
    check(path) == Verdict::Valid
}

/// The source and output rates ("48k", "384k") a render's file name gives:
/// `[AE · 48k→384k · Kaiser 1G · …]` (`encode::build_output_name`), or the
/// same with spaces and dots flattened, `AE_-_48k→384k_-_Kaiser_…`. Only
/// that shape counts: "AE", the separator, the rates with the arrow going
/// up, the separator again and one of the filter names a render carries; a
/// "384k" alone in a name is anyone's.
pub fn render_rates_in_name(name: &str) -> Option<(String, String)> {
    const SEPS: [&str; 2] = [" · ", "_-_"];
    const FILTERS: [&str; 4] = ["Kaiser", "AURA", "Auto", "AutoShift"];
    let khz = |s: &str| -> Option<f64> {
        let n = s.strip_suffix('k')?;
        (!n.is_empty() && n.chars().all(|c| c.is_ascii_digit() || c == '.')).then(|| n.parse().ok()).flatten()
    };
    for sep in SEPS {
        let mut rest = name;
        while let Some(i) = rest.find("AE") {
            let after = &rest[i + 2..];
            rest = after;
            let Some(body) = after.strip_prefix(sep) else { continue };
            let Some(end) = body.find(sep) else { continue };
            let Some((a, b)) = body[..end].split_once('→') else { continue };
            let tail = &body[end + sep.len()..];
            let named = FILTERS.iter().any(|f| tail.strip_prefix(f).is_some_and(|t| t.is_empty() || t.starts_with([' ', '_', ']', '.'])));
            match (khz(a), khz(b)) {
                (Some(x), Some(y)) if named && y > x => return Some((a.to_string(), b.to_string())),
                _ => {}
            }
        }
    }
    None
}

/// The line that says the file at `path` is already one of this app's
/// renders — its stamp (1.7.0 on) or its name ([`render_rates_in_name`]) —
/// or None. Information only: nothing plays or converts differently for it.
pub fn render_note(path: &Path) -> Option<String> {
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let rates = render_rates_in_name(&name);
    let stamped = matches!(read_render_stamp(path), Ok(Some(tags)) if tag(&tags, KEY_RENDER).is_some());
    if !stamped && rates.is_none() {
        return None;
    }
    let what = rates.map_or(String::new(), |(a, b)| format!(" ({}→{})", a, b));
    Some(format!(
        "Already an AuraEngine render{} — upsampling it again adds nothing; BIT-PERFECT plays it as made",
        what
    ))
}

/// A metadata block or tag larger than this is not one of ours.
const MAX_META: u64 = 16 << 20;

/// The key/value tags of a FLAC (VORBIS_COMMENT) or a DSF (ID3v2 `TXXX`)
/// from its headers only. Ok(None): a file of either kind without such tags,
/// or of another kind. Err: a header that is cut short or broken.
pub fn read_render_stamp(path: &Path) -> Result<Option<Vec<(String, String)>>, String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("{}: {}", path.display(), e))?;
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mut magic = [0u8; 4];
    if f.read_exact(&mut magic).is_err() {
        return Ok(None);
    }
    match &magic {
        b"fLaC" => read_flac_tags(&mut f, len),
        b"DSD " => read_dsf_tags(&mut f, len),
        _ => Ok(None),
    }
}

fn read_flac_tags<R: Read + Seek>(f: &mut R, len: u64) -> Result<Option<Vec<(String, String)>>, String> {
    let mut at = 4u64;
    loop {
        let mut head = [0u8; 4];
        f.read_exact(&mut head).map_err(|_| "FLAC: metadata cut short".to_string())?;
        let last = head[0] & 0x80 != 0;
        let kind = head[0] & 0x7F;
        let size = u32::from_be_bytes([0, head[1], head[2], head[3]]) as u64;
        at += 4;
        if kind == 127 || at + size > len {
            return Err("FLAC: broken metadata block header".to_string());
        }
        if kind == 4 {
            if size > MAX_META {
                return Err("FLAC: VORBIS_COMMENT too large".to_string());
            }
            let mut body = vec![0u8; size as usize];
            f.read_exact(&mut body).map_err(|_| "FLAC: VORBIS_COMMENT cut short".to_string())?;
            return parse_vorbis_comment(&body).map(Some);
        }
        if last {
            return Ok(None);
        }
        f.seek(SeekFrom::Current(size as i64)).map_err(|e| e.to_string())?;
        at += size;
    }
}

fn parse_vorbis_comment(b: &[u8]) -> Result<Vec<(String, String)>, String> {
    let bad = || "FLAC: broken VORBIS_COMMENT".to_string();
    let u32_at = |i: usize| -> Option<usize> {
        b.get(i..i + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize)
    };
    let vlen = u32_at(0).ok_or_else(bad)?;
    let mut i = 4usize.checked_add(vlen).ok_or_else(bad)?;
    let count = u32_at(i).ok_or_else(bad)?;
    i += 4;
    let mut out = Vec::new();
    for _ in 0..count {
        let n = u32_at(i).ok_or_else(bad)?;
        i += 4;
        let entry = b.get(i..i.checked_add(n).ok_or_else(bad)?).ok_or_else(bad)?;
        i += n;
        let entry = String::from_utf8_lossy(entry);
        if let Some((k, v)) = entry.split_once('=') {
            out.push((k.to_string(), v.to_string()));
        }
    }
    Ok(out)
}

fn read_dsf_tags<R: Read + Seek>(f: &mut R, len: u64) -> Result<Option<Vec<(String, String)>>, String> {
    // The DSD chunk: id, its size (28), the file's size, the metadata's offset.
    let mut head = [0u8; 24];
    f.read_exact(&mut head).map_err(|_| "DSF: header cut short".to_string())?;
    let meta_at = u64::from_le_bytes(head[16..24].try_into().unwrap());
    if meta_at == 0 {
        return Ok(None);
    }
    if meta_at + 10 > len {
        return Err("DSF: metadata offset past the end".to_string());
    }
    f.seek(SeekFrom::Start(meta_at)).map_err(|e| e.to_string())?;
    let mut id3 = [0u8; 10];
    f.read_exact(&mut id3).map_err(|_| "DSF: ID3v2 header cut short".to_string())?;
    if &id3[0..3] != b"ID3" || id3[6..10].iter().any(|b| b & 0x80 != 0) {
        return Err("DSF: broken ID3v2 header".to_string());
    }
    let major = id3[3];
    let size = syncsafe(&id3[6..10]) as u64;
    if size > MAX_META || meta_at + 10 + size > len {
        return Err("DSF: ID3v2 tag past the end".to_string());
    }
    let mut body = vec![0u8; size as usize];
    f.read_exact(&mut body).map_err(|_| "DSF: ID3v2 tag cut short".to_string())?;
    Ok(Some(parse_id3_txxx(&body, major)))
}

fn syncsafe(b: &[u8]) -> u32 {
    b.iter().fold(0u32, |a, x| (a << 7) | (*x as u32 & 0x7F))
}

/// The `TXXX` frames of an ID3v2.3/2.4 tag body as (description, value).
fn parse_id3_txxx(b: &[u8], major: u8) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 10 <= b.len() && b[i] != 0 {
        let id = &b[i..i + 4];
        let size = if major >= 4 { syncsafe(&b[i + 4..i + 8]) } else { u32::from_be_bytes(b[i + 4..i + 8].try_into().unwrap()) }
            as usize;
        let Some(body) = b.get(i + 10..i + 10 + size) else { break };
        i += 10 + size;
        if id != b"TXXX" || body.is_empty() {
            continue;
        }
        let texts = split_text(body[0], &body[1..]);
        if texts.len() >= 2 {
            out.push((texts[0].clone(), texts[1].clone()));
        }
    }
    out
}

/// The NUL-separated strings of an ID3v2 text body in its encoding.
fn split_text(enc: u8, b: &[u8]) -> Vec<String> {
    if enc == 1 || enc == 2 {
        let units: Vec<u16> = b
            .chunks_exact(2)
            .map(|c| if enc == 2 { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) })
            .collect();
        let mut out = Vec::new();
        for part in units.split(|u| *u == 0) {
            // A BOM per string; FE FF read as little-endian is 0xFFFE.
            let (big, part) = match part.first() {
                Some(0xFEFF) => (false, &part[1..]),
                Some(0xFFFE) => (true, &part[1..]),
                _ => (false, part),
            };
            let part: Vec<u16> = if big && enc == 1 { part.iter().map(|u| u.swap_bytes()).collect() } else { part.to_vec() };
            out.push(String::from_utf16_lossy(&part));
        }
        out
    } else {
        b.split(|x| *x == 0)
            .map(|p| if enc == 3 { String::from_utf8_lossy(p).into_owned() } else { p.iter().map(|c| *c as char).collect() })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now_tags() -> Vec<(String, String)> {
        stamp_tags(&["ISP", "DC"], false, Some("sig"), 0, "")
    }

    #[test]
    fn every_stage_has_a_version() {
        // The table of stage versions stays whole: every token the chain can
        // carry, the resampler and the modulator have one.
        for t in crate::audio::converter::dsp::lab::CHAIN_ORDER {
            assert!(stage_version(t).is_some(), "no version for stage {t}");
        }
        for t in [STAGE_FIR, STAGE_DSD] {
            assert!(stage_version(t).is_some(), "no version for stage {t}");
        }
        assert!(AURA_RENDER >= 1);
    }

    #[test]
    fn the_stamp_names_the_version_the_generation_and_the_stages() {
        let t = now_tags();
        assert_eq!(t[0], (KEY_APP_VERSION.to_string(), APP_VERSION.to_string()));
        assert_eq!(t[1], (KEY_RENDER.to_string(), AURA_RENDER.to_string()));
        // FIR first, then the chain in its order (DC before ISP).
        assert_eq!(t[2], (KEY_STAGES.to_string(), "FIR:1,DC:1,ISP:1".to_string()));
        assert_eq!(t[3].0, KEY_SETTINGS);
        assert_eq!(t[3].1.len(), 64);
        let dsd = stamp_tags(&[], true, None, 0, "");
        assert_eq!(dsd.len(), 3);
        assert_eq!(dsd[2].1, "FIR:1,DSD:1");
        assert_eq!(vendor(), format!("AuraEngine {}", APP_VERSION));
    }

    /// Original Ambience is in the stamp with its version: a render by an
    /// older one of it is outdated.
    #[test]
    fn original_ambience_is_stamped_and_an_older_one_is_outdated() {
        let mut t = stamp_tags(&["AMB", "CUE"], false, None, 0, "");
        let now = format!("AMB:{}", crate::player::ambience::STAGE_VERSION);
        assert!(t[2].1.split(',').any(|s| s == now), "{}", t[2].1);
        assert_eq!(verdict(Some(&t), false), Verdict::Valid);
        t[2].1 = t[2].1.replace(&now, "AMB:0");
        assert_eq!(verdict(Some(&t), false), Verdict::Older { made_by: APP_VERSION.into() });
    }

    /// Hybrid-Phase sensitivity is stamped only off step 0 and only with HP
    /// or aHP in the chain; the stages and their versions stay as they are.
    #[test]
    fn the_hp_sensitivity_is_stamped_off_step_zero() {
        let sens = |t: &[(String, String)]| t.iter().find(|(k, _)| k == KEY_HP_SENS).map(|(_, v)| v.clone());
        let zero = stamp_tags(&["HP", "aHP"], false, None, 0, "");
        assert_eq!(sens(&zero), None);
        let up = stamp_tags(&["HP", "aHP"], false, None, 2, "");
        assert_eq!(sens(&up).as_deref(), Some("+2"));
        assert_eq!(up[..3], zero[..]);
        assert_eq!(sens(&stamp_tags(&["HP"], false, Some("sig"), -1, "")).as_deref(), Some("-1"));
        assert_eq!(sens(&stamp_tags(&["TFS"], false, None, 2, "")), None);
        assert_eq!(verdict(Some(&up), false), Verdict::Valid);
    }

    /// The detector is stamped only with HP or aHP in the chain; a render
    /// from the detector alone (no key, or `v6`) stops counting only while
    /// the kit is there now, and only with HP or aHP; the kit's and the
    /// kicks' renders always count, and nothing else changes.
    #[test]
    fn the_detector_is_stamped_and_a_render_without_the_kit_stops_counting_with_the_kit() {
        let net = |t: &[(String, String)]| t.iter().find(|(k, _)| k == KEY_HP_NET).map(|(_, v)| v.clone());
        let plain = stamp_tags(&["HP"], false, None, 0, "");
        assert_eq!(net(&plain), None);
        for v in ["v6", "kick", "kit:drumsep", "kit:bands"] {
            let t = stamp_tags(&["HP", "ISP"], false, Some("sig"), 0, v);
            assert_eq!(net(&t).as_deref(), Some(v));
            assert_eq!(t[..4], stamp_tags(&["HP", "ISP"], false, Some("sig"), 0, "")[..]);
            assert_eq!(net(&stamp_tags(&["aHP"], false, None, 0, v)).as_deref(), Some(v));
            assert_eq!(net(&stamp_tags(&["ISP", "TFS"], false, None, 0, v)), None);
            assert_eq!(net(&stamp_tags(&[], true, None, 0, v)), None);
        }
        for chain in [&["HP"][..], &["aHP", "DC"][..]] {
            let v6 = stamp_tags(chain, false, None, 0, "v6");
            assert_eq!(verdict(Some(&stamp_tags(chain, false, None, 0, "")), true), Verdict::NoKit);
            assert_eq!(verdict(Some(&v6), true), Verdict::NoKit);
            assert_eq!(verdict(Some(&v6), false), Verdict::Valid);
            for made in ["kick", "kit:drumsep", "kit:bands"] {
                assert_eq!(verdict(Some(&stamp_tags(chain, false, None, 0, made)), true), Verdict::Valid);
            }
        }
        assert_eq!(verdict(Some(&now_tags()), true), Verdict::Valid);
        assert_eq!(verdict(Some(&stamp_tags(&["TFS"], false, None, 0, "")), true), Verdict::Valid);
        assert_eq!(verdict(Some(&stamp_tags(&[], true, None, 0, "")), true), Verdict::Valid);
        // An older generation says so first.
        let mut t = stamp_tags(&["HP"], false, None, 0, "v6");
        t[1].1 = (AURA_RENDER - 1).to_string();
        assert_eq!(verdict(Some(&t), true), Verdict::Older { made_by: APP_VERSION.into() });
        assert_eq!(Verdict::NoKit.tip().unwrap(), "Made without the drum kit — convert again");
    }

    #[test]
    fn the_rule_takes_generation_and_stages_not_the_app_version() {
        assert_eq!(verdict(Some(&now_tags()), false), Verdict::Valid);
        assert_eq!(verdict(None, false), Verdict::NoStamp);
        assert_eq!(verdict(Some(&[("AURAENGINE_LAB".into(), "1".into())]), false), Verdict::NoStamp);
        // Another app version with the same sound: still valid.
        let mut t = now_tags();
        t[0].1 = "0.0.1".into();
        assert_eq!(verdict(Some(&t), false), Verdict::Valid);
        // An older generation.
        let mut t = now_tags();
        t[1].1 = (AURA_RENDER - 1).to_string();
        assert_eq!(verdict(Some(&t), false), Verdict::Older { made_by: APP_VERSION.into() });
        // A 1.7.x render (generation 1) is not current from 1.8.0 on.
        let mut t = now_tags();
        t[0].1 = "1.7.1".into();
        t[1].1 = "1".into();
        assert_eq!(verdict(Some(&t), false), Verdict::Older { made_by: "1.7.1".into() });
        // An older version of a stage that ran.
        let mut t = now_tags();
        t[2].1 = "FIR:1,DC:0,ISP:1".into();
        t[0].1 = "1.6.9".into();
        let v = verdict(Some(&t), false);
        assert_eq!(v, Verdict::Older { made_by: "1.6.9".into() });
        assert_eq!(v.tip().unwrap(), "Made by 1.6.9 — convert again");
        assert_eq!(Verdict::NoStamp.tip().unwrap(), "Made before 1.7.0 — convert again");
        // A newer build: a newer stage version or a stage this build lacks.
        let mut t = now_tags();
        t[1].1 = (AURA_RENDER + 1).to_string();
        t[2].1 = "FIR:9,NEW:3".into();
        assert_eq!(verdict(Some(&t), false), Verdict::Valid);
    }

    fn flac_with(blocks: &[(u8, Vec<u8>)]) -> Vec<u8> {
        let mut b = b"fLaC".to_vec();
        for (n, (kind, body)) in blocks.iter().enumerate() {
            let last = if n + 1 == blocks.len() { 0x80 } else { 0 };
            b.push(last | kind);
            b.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
            b.extend_from_slice(body);
        }
        // A frame's sync code after the metadata: never read.
        b.extend_from_slice(&[0xFF, 0xF8, 0, 0]);
        b
    }

    fn vorbis(vendor: &str, tags: &[(String, String)]) -> Vec<u8> {
        let mut b = (vendor.len() as u32).to_le_bytes().to_vec();
        b.extend_from_slice(vendor.as_bytes());
        b.extend_from_slice(&(tags.len() as u32).to_le_bytes());
        for (k, v) in tags {
            let e = format!("{k}={v}");
            b.extend_from_slice(&(e.len() as u32).to_le_bytes());
            b.extend_from_slice(e.as_bytes());
        }
        b
    }

    fn write(dir: &tempfile::TempDir, name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let p = dir.path().join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    /// A render is known by its stamp or by the shape of its name; a "384k"
    /// in anyone's name, or a 384 kHz file without a stamp, is not one.
    #[test]
    fn a_render_is_known_by_its_stamp_or_its_name() {
        let r = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
        assert_eq!(render_rates_in_name("Song [AE · 48k→384k · Kaiser 1G · f64 · ISP·AHR].flac"), r("48k", "384k"));
        assert_eq!(render_rates_in_name("Song [AE · 44.1k→705.6k · AURA 30M · f64].flac"), r("44.1k", "705.6k"));
        assert_eq!(render_rates_in_name("ANIMA_STRIKE_AE_-_48k→384k_-_Kaiser_1G_-_f64.flac"), r("48k", "384k"));
        for foreign in [
            "Artist - Album 384k.flac",
            "Track_384k_24bit.flac",
            "48k→384k upsample.flac",
            "MAE_-_48k-384k_-_Kaiser.flac",
            "AE_-_384k→48k_-_Kaiser.flac",
            "AE_-_48k→384k_-_Sinc.flac",
            "AE · 48k→384k · Kaiserish.flac",
            "AE_-_x→384k_-_Kaiser.flac",
        ] {
            assert_eq!(render_rates_in_name(foreign), None, "{foreign}");
        }

        let dir = tempfile::tempdir().unwrap();
        let named = write(&dir, "Old_AE_-_48k→384k_-_Kaiser_1G.flac", &flac_with(&[(0, vec![0; 34])]));
        assert_eq!(
            render_note(&named).as_deref(),
            Some("Already an AuraEngine render (48k→384k) — upsampling it again adds nothing; BIT-PERFECT plays it as made")
        );
        let stamped = write(&dir, "renamed.flac", &flac_with(&[(0, vec![0; 34]), (4, vorbis("AuraEngine 1.7.0", &now_tags()))]));
        assert!(render_note(&stamped).is_some_and(|n| n.starts_with("Already an AuraEngine render — ")));
        let plain = write(&dir, "Master 384k.flac", &flac_with(&[(0, vec![0; 34])]));
        assert_eq!(render_note(&plain), None);
        let foreign_tags = vec![("TITLE".to_string(), "x".to_string())];
        let tagged = write(&dir, "tagged 384k.flac", &flac_with(&[(0, vec![0; 34]), (4, vorbis("libFLAC", &foreign_tags))]));
        assert_eq!(render_note(&tagged), None);
    }

    #[test]
    fn reads_the_stamp_from_the_headers_alone() {
        let dir = tempfile::tempdir().unwrap();
        let tags = now_tags();
        // STREAMINFO, PADDING, then VORBIS_COMMENT.
        let ours = write(&dir, "a.flac", &flac_with(&[(0, vec![0; 34]), (1, vec![0; 100]), (4, vorbis("AuraEngine 1.7.0", &tags))]));
        assert_eq!(read_render_stamp(&ours).unwrap().unwrap(), tags);
        assert!(playable(&ours));
        // Our render from before the stamp: STREAMINFO only.
        let old = write(&dir, "old.flac", &flac_with(&[(0, vec![0; 34])]));
        assert_eq!(read_render_stamp(&old).unwrap(), None);
        assert_eq!(check(&old), Verdict::NoStamp);
        // An old lab render: tags, no stamp.
        let lab = write(&dir, "lab.flac", &flac_with(&[(0, vec![0; 34]), (4, vorbis("AuraEngine", &[("AURAENGINE_LAB".into(), "1".into())]))]));
        assert_eq!(check(&lab), Verdict::NoStamp);
        // A foreign FLAC with ordinary tags.
        let foreign = write(&dir, "f.flac", &flac_with(&[(0, vec![0; 34]), (4, vorbis("reference libFLAC 1.4.3", &[("TITLE".into(), "x".into())]))]));
        assert_eq!(read_render_stamp(&foreign).unwrap().unwrap(), vec![("TITLE".to_string(), "x".to_string())]);
        assert!(!playable(&foreign));
        // A broken block header: a size past the end of the file.
        let mut broken = flac_with(&[(0, vec![0; 34])]);
        broken[5..8].copy_from_slice(&[0xFF, 0xFF, 0xFF]);
        let broken = write(&dir, "b.flac", &broken);
        assert!(read_render_stamp(&broken).is_err());
        assert!(!playable(&broken));
        // A cut VORBIS_COMMENT body.
        let mut cut = vorbis("v", &tags);
        cut.truncate(cut.len() - 3);
        let cut = write(&dir, "c.flac", &flac_with(&[(4, cut)]));
        assert!(read_render_stamp(&cut).is_err());
        // Not a FLAC or DSF; no file.
        let mp3 = write(&dir, "s.mp3", b"ID3\x03\0\0\0\0\0\0");
        assert_eq!(read_render_stamp(&mp3).unwrap(), None);
        assert!(!playable(&dir.path().join("none.flac")));
    }

    #[test]
    fn reads_the_stamp_of_a_dsf() {
        let dir = tempfile::tempdir().unwrap();
        let tags = stamp_tags(&["XTC"], true, None, 0, "");
        let id3 = crate::audio::dsd::dsf_write::id3v2_tag(&[("TPE1", "Ärtist"), ("TIT2", "Тitle")], &tags);
        let mut b = b"DSD ".to_vec();
        b.extend_from_slice(&28u64.to_le_bytes());
        let total = 28 + 64 + id3.len() as u64;
        b.extend_from_slice(&total.to_le_bytes());
        b.extend_from_slice(&(28u64 + 64).to_le_bytes());
        b.extend_from_slice(&[0u8; 64]); // stands for the fmt and data chunks
        b.extend_from_slice(&id3);
        let p = write(&dir, "a.dsf", &b);
        assert_eq!(read_render_stamp(&p).unwrap().unwrap(), tags);
        assert!(playable(&p));
        // No metadata chunk: made before the stamp.
        let mut none = b[..28 + 64].to_vec();
        none[20..28].copy_from_slice(&0u64.to_le_bytes());
        let none = write(&dir, "n.dsf", &none);
        assert_eq!(check(&none), Verdict::NoStamp);
        // A tag size past the end.
        let mut cut = b.clone();
        cut.truncate(b.len() - 5);
        let cut = write(&dir, "c.dsf", &cut);
        assert!(read_render_stamp(&cut).is_err());
    }

    #[test]
    fn reads_utf8_and_latin1_txxx() {
        // ID3v2.4 with syncsafe frame sizes, UTF-8 and Latin-1 bodies.
        let mut frames = Vec::new();
        for (enc, body) in [(3u8, "AURA_RENDER\01".as_bytes().to_vec()), (0u8, b"K\0v\xe9".to_vec())] {
            let mut f = vec![enc];
            f.extend_from_slice(&body);
            frames.extend_from_slice(b"TXXX");
            frames.extend_from_slice(&[0, 0, 0, f.len() as u8]);
            frames.extend_from_slice(&[0, 0]);
            frames.extend_from_slice(&f);
        }
        frames.extend_from_slice(&[0; 8]); // padding
        let t = parse_id3_txxx(&frames, 4);
        assert_eq!(t, vec![("AURA_RENDER".to_string(), "1".to_string()), ("K".to_string(), "vé".to_string())]);
    }
}
