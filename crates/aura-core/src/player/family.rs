//! A device that takes none of a family's rate: the source goes over to the
//! other family. Aura upsamples by an integer factor within a family (44.1
//! or 48 kHz × FS), so a device that refuses 176.4 kHz in exclusive mode but
//! takes 192 kHz (an AirPulse A100: 44.1/48/96/192 only) had no sound at FS4
//! for a CD. The output rates the device refused are kept in the rack
//! (`PlayerSettings::refused_rates`); a track whose output rate is among them,
//! and whose rate in the other family is not, is decoded and then resampled
//! to that family (44.1 → 48 kHz, 88.2 → 96 kHz, …) — once, whole, before
//! its source stages — and from there plays as a source of that family:
//! FS by an integer factor, positions, seeks and CUE at its own rate.
//!
//! The same once-at-decode resampling brings a source at or above the FS's
//! output rate down to it (a 24/352.8 download at FS4 plays at 176.4 kHz,
//! not 705.6), and the FS is held to the device's highest (`device_fs`):
//! the rates a device takes are asked once per device (`probed_refusals`),
//! so a DAC that goes to 192 kHz plays FS8 as FS4. The file is never
//! changed: on a DAC that takes more it plays higher.

use super::settings::PlayerSettings;

/// The start of the note a swapped variant carries (`Variant::notes`): the
/// status says why the rate is not the family's (`dsdNote`).
pub const NOTE: &str = "RATE: ";

/// A rate's counterpart in the other family at the same multiple:
/// 44 100 ↔ 48 000, 88 200 ↔ 96 000, … 705 600 ↔ 768 000. None outside both.
pub fn counterpart(rate: u32) -> Option<u32> {
    for (base, other) in [(44_100u32, 48_000u32), (48_000, 44_100)] {
        let mut m = 1u32;
        while m <= 64 {
            if base * m == rate {
                return Some(other * m);
            }
            m *= 2;
        }
    }
    None
}

/// The rate a source at `src_rate` is resampled to under `s` (None: it
/// plays as it is). See `target_for`.
pub fn swap_to(src_rate: u32, s: &PlayerSettings) -> Option<u32> {
    target_for(src_rate, s.fs_multiplier, &s.refused_rates)
}

/// The rate a source at `src` is resampled to so that it plays at the FS
/// asked (`fs`) and at a rate the device takes. The output rate is the
/// source family's base × FS — or the other family's where the device
/// refused that one. A source below it plays as it is (upsampled by the
/// FS's integer factor); a source at or above it — or in the family the
/// device refused — is resampled once, at decode, to the highest rate of
/// the output's family under the output rate (out / 2 at most: the chain
/// upsamples by an integer factor of 2 or more, there is no ×1 filter), and
/// never up past its own multiple (a CD swapped to 48 kHz, not to 96).
/// None: it plays as it is — also where both families' rates at this FS
/// are refused (the device's error stands) or the rate is no family's.
pub fn target_for(src: u32, fs: u32, refused: &[u32]) -> Option<u32> {
    if fs < 2 {
        return None;
    }
    let base = crate::audio::converter::pipeline::prepare::detect_family(src)?;
    let other = if base == 44_100 { 48_000 } else { 44_100 };
    let (fam, out) = [base, other].into_iter().map(|b| (b, b * fs)).find(|(_, o)| !refused.contains(o))?;
    if fam == base && src < out {
        return None;
    }
    Some((fam * (src / base)).min(out / 2))
}

/// The highest FS the device takes at all: the largest multiple at which
/// it refused not both families' rates. None: no ceiling known (nothing
/// refused at ×32, or everything refused — nothing to go by).
pub fn device_fs(refused: &[u32]) -> Option<u32> {
    if refused.is_empty() {
        return None;
    }
    let mut m = 32u32;
    while m >= 2 {
        if !(refused.contains(&(44_100 * m)) && refused.contains(&(48_000 * m))) {
            return (m < 32).then_some(m);
        }
        m /= 2;
    }
    None
}

/// The highest PCM rate the device takes, as `refused` tells it (None:
/// no ceiling known).
pub fn device_ceiling(refused: &[u32]) -> Option<u32> {
    let m = device_fs(refused)?;
    [48_000 * m, 44_100 * m].into_iter().find(|r| !refused.contains(r))
}

/// The standard PCM rates a device is asked about (`probed_refusals`).
pub const PROBED: [u32; 12] =
    [44_100, 48_000, 88_200, 96_000, 176_400, 192_000, 352_800, 384_000, 705_600, 768_000, 1_411_200, 1_536_000];

/// The rates of `PROBED` a probe found no exclusive format for. Empty when
/// it found none or every one refused (a busy or odd device: nothing to go
/// by), or said "unknown" (ASIO).
fn refusals_of(found: &[(u32, String)]) -> Vec<u32> {
    let refused: Vec<u32> = found.iter().filter(|(_, f)| f == "unsupported").map(|(r, _)| *r).collect();
    if refused.len() == found.len() {
        return Vec::new();
    }
    refused
}

/// The rates the device `id` takes no exclusive format of, asked once per
/// device (`output::probe_formats`: IsFormatSupported, no stream opened)
/// and kept for the session; the default device (no id) is asked each
/// time, as it can be any device. Empty: nothing known.
pub fn probed_refusals(id: Option<&str>) -> Vec<u32> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static SEEN: OnceLock<Mutex<HashMap<String, Vec<u32>>>> = OnceLock::new();
    let seen = SEEN.get_or_init(Default::default);
    if let Some(d) = id {
        if let Some(r) = seen.lock().unwrap_or_else(|e| e.into_inner()).get(d) {
            return r.clone();
        }
    }
    let t = std::time::Instant::now();
    let refused = probe(id);
    if refused.is_empty() {
        crate::aelog!("[PLAYER] the device refused no rate asked (exclusive; {} ms)", t.elapsed().as_millis());
    } else {
        crate::aelog!(
            "[PLAYER] the device takes {} (exclusive; asked in {} ms){}",
            PROBED.iter().filter(|r| !refused.contains(r)).map(|r| khz(*r)).collect::<Vec<_>>().join("/") + " kHz",
            t.elapsed().as_millis(),
            device_ceiling(&refused).map_or(String::new(), |c| format!(": no rate above {} kHz", khz(c)))
        );
    }
    if let Some(d) = id {
        seen.lock().unwrap_or_else(|e| e.into_inner()).insert(d.to_string(), refused.clone());
    }
    refused
}

/// Of `PROBED`, the rates the device `id` takes; empty when nothing is
/// known of it (busy, odd: every rate refused, or none).
pub fn taken_rates(id: &str) -> Vec<u32> {
    let refused = probed_refusals(Some(id));
    if refused.is_empty() {
        return Vec::new();
    }
    PROBED.into_iter().filter(|r| !refused.contains(r)).collect()
}

#[cfg(not(test))]
fn probe(id: Option<&str>) -> Vec<u32> {
    match super::output::probe_formats(id, &PROBED) {
        Ok(found) => refusals_of(&found),
        Err(e) => {
            crate::aelog!("[PLAYER] the device's rates are not known ({e}): its refusals will tell");
            Vec::new()
        }
    }
}

/// Tests ask no real device.
#[cfg(test)]
fn probe(_id: Option<&str>) -> Vec<u32> {
    Vec::new()
}

/// Whether an output error is the device refusing the rate itself (every
/// format of it), the one a family's other rate may cure.
pub fn is_rate_refusal(e: &str) -> bool {
    e.contains("[AUDCLNT_E_UNSUPPORTED_FORMAT]") || e.starts_with("No format accepted by the device at")
}

/// The note a resampled variant carries: why, what it plays at, the
/// source's rates and the device's ceiling where one is known.
pub fn note(from: u32, to: u32, fs: u32, refused: &[u32]) -> String {
    let played = super::radio::chain::out_rate_for(to, fs).map_or(0, |(o, _)| o);
    let ceiling = device_ceiling(refused).map_or(String::new(), |c| format!(" (the device's ceiling {} kHz)", khz(c)));
    let base = crate::audio::converter::pipeline::prepare::detect_family(from).unwrap_or(0);
    let wanted = base * fs;
    if refused.contains(&wanted) && from < wanted {
        // Below the output rate, its family's rate refused: the other family.
        return format!(
            "{NOTE}the device takes no {} kHz: plays {} kHz, the source resampled {} → {} kHz{ceiling}",
            khz(wanted),
            khz(played),
            khz(from),
            khz(to)
        );
    }
    format!("{NOTE}the source resampled {} → {} kHz to play at FS{fs}: {} kHz{ceiling}", khz(from), khz(to), khz(played))
}

fn khz(rate: u32) -> String {
    let k = rate as f64 / 1000.0;
    if k.fract() == 0.0 { format!("{k:.0}") } else { format!("{k}") }
}

/// Run `f` (a preparation that decodes the track on this thread) with the
/// decode resampling the track to the other family where `s` asks for it
/// (`swap_to`). Returns what `f` did and the swap made, if any.
pub fn decoding<R>(s: &PlayerSettings, f: impl FnOnce() -> R) -> (R, Option<(u32, u32)>) {
    let made = std::rc::Rc::new(std::cell::Cell::new(None));
    let (rack, seen) = (s.clone(), made.clone());
    let r = crate::audio::converter::decode::with_decoded(
        move |l: &mut Vec<f64>, r: &mut Vec<f64>, rate: &mut u32| {
            let Some(to) = swap_to(*rate, &rack) else { return Ok(()) };
            let t = std::time::Instant::now();
            let (nl, nr) = resample(l, r, *rate, to)?;
            let fs = rack.fs_multiplier;
            crate::aelog!(
                "[PLAYER] the source resampled {} -> {} Hz in {} ms, plays {} Hz (FS{fs}){}",
                *rate,
                to,
                t.elapsed().as_millis(),
                super::radio::chain::out_rate_for(to, fs).map_or(0, |(o, _)| o),
                device_ceiling(&rack.refused_rates).map_or(String::new(), |c| format!("; the device's ceiling {c} Hz"))
            );
            seen.set(Some((*rate, to)));
            (*l, *r, *rate) = (nl, nr, to);
            Ok(())
        },
        f,
    );
    (r, made.get())
}

/// Both channels from `from` to `to` Hz: rubato's synchronous FFT resampler
/// in f64 — a Blackman-Harris² windowed sinc some 4 000 taps long at the
/// source rate, the exact rational ratio (147:160 between the families) —
/// its delay taken off, `round(n · to / from)` frames out.
pub fn resample(l: &[f64], r: &[f64], from: u32, to: u32) -> Result<(Vec<f64>, Vec<f64>), String> {
    use rubato::{FftFixedInOut, Resampler};
    let n = l.len().min(r.len());
    let want = ((n as u128 * to as u128 + from as u128 / 2) / from as u128) as usize;
    let mut rs = FftFixedInOut::<f64>::new(from as usize, to as usize, 4096, 2).map_err(|e| format!("Resampler: {e}"))?;
    let chunk = rs.input_frames_next();
    let delay = rs.output_delay();
    let mut out_l = Vec::with_capacity(want + delay + 2 * chunk);
    let mut out_r = Vec::with_capacity(want + delay + 2 * chunk);
    let mut inp = vec![vec![0.0f64; chunk]; 2];
    let mut out = rs.output_buffer_allocate(true);
    let mut pos = 0usize;
    while out_l.len() < want + delay {
        let take = n.saturating_sub(pos).min(chunk);
        for (b, src) in inp.iter_mut().zip([l, r]) {
            b[..take].copy_from_slice(&src[pos..pos + take]);
            b[take..].fill(0.0);
        }
        pos += take;
        let (_, made) = rs.process_into_buffer(&inp, &mut out, None).map_err(|e| format!("Resampler: {e}"))?;
        out_l.extend_from_slice(&out[0][..made]);
        out_r.extend_from_slice(&out[1][..made]);
    }
    out_l.drain(..delay);
    out_r.drain(..delay);
    out_l.truncate(want);
    out_r.truncate(want);
    Ok((out_l, out_r))
}

/// The rate a stream (a station, a track played as it downloads) decoded at
/// `src` is played from under `s`: its own, or — where the device refused
/// its family's output rate and takes the other's (`target_for`) — the
/// other family's, to which it is resampled as it is decoded
/// (`StreamResampler`). A stream steps its FS up on its own when it is at
/// or above the output rate (`radio::chain::out_rate_for`): only a change
/// of family is taken from `target_for`. BIT-PERFECT plays as decoded.
pub fn stream_rate(src: u32, s: &PlayerSettings) -> u32 {
    if s.mode == super::settings::Mode::Direct {
        return src;
    }
    family_swap(src, s.fs_multiplier, &s.refused_rates).unwrap_or(src)
}

/// The other family's rate `target_for` takes a source at `src` to, where
/// it takes it to the other family at all (None: it stays in its own).
pub fn family_swap(src: u32, fs: u32, refused: &[u32]) -> Option<u32> {
    let family = crate::audio::converter::pipeline::prepare::detect_family;
    target_for(src, fs, refused).filter(|to| family(*to).is_some() && family(*to) != family(src))
}

/// The FS the converter renders at for a device that refused `refused`:
/// the one the player plays at (`PlayerSettings::for_output`), no higher
/// than the device's highest (`device_fs`).
pub fn converter_fs(fs: u32, refused: &[u32]) -> u32 {
    device_fs(refused).map_or(fs, |top| fs.min(top))
}

/// Until what this returns is dropped, each track a conversion's thread
/// decodes is resampled to the other family where the player would play it
/// from there (`family_swap`): on a device that refuses 176.4 kHz (an
/// AirPulse A100) a CD at FS4 is rendered from 48 kHz at 192 kHz, the rate
/// and the sound the player plays it at, not at 176.4 kHz, which the device
/// refuses. A source the converter takes as it is otherwise (its own
/// family, below the output rate) is decoded as before. None: nothing
/// refused, nothing to do.
pub fn converting(fs: u32, refused: Vec<u32>) -> Option<crate::audio::converter::decode::DecodedHookOn> {
    if refused.is_empty() {
        return None;
    }
    Some(crate::audio::converter::decode::decoded_hook(
        move |l: &mut Vec<f64>, r: &mut Vec<f64>, rate: &mut u32| {
            let Some(to) = family_swap(*rate, fs, &refused) else { return Ok(()) };
            let t = std::time::Instant::now();
            let (nl, nr) = resample(l, r, *rate, to)?;
            crate::aelog!(
                "[CONV] the device takes no {} Hz: the source resampled {} -> {} Hz in {} ms, as the player plays it (FS{fs})",
                crate::audio::converter::pipeline::prepare::detect_family(*rate).unwrap_or(0) * fs,
                *rate,
                to,
                t.elapsed().as_millis()
            );
            (*l, *r, *rate) = (nl, nr, to);
            Ok(())
        },
    ))
}

/// A stream's frames from one family's rate to the other's as they come
/// (`stream_rate`): rubato's synchronous FFT resampler in f64, the exact
/// ratio (147:160), its delay taken off the front. What is short of its
/// next block waits for the next frames.
pub struct StreamResampler {
    rs: rubato::FftFixedIn<f64>,
    pend: [Vec<f64>; 2],
    drop: usize,
    pub from: u32,
    pub to: u32,
}

impl StreamResampler {
    pub fn new(from: u32, to: u32) -> Result<StreamResampler, String> {
        use rubato::Resampler;
        let rs = rubato::FftFixedIn::<f64>::new(from as usize, to as usize, 1024, 2, 2).map_err(|e| format!("Resampler: {e}"))?;
        let drop = rs.output_delay();
        Ok(StreamResampler { rs, pend: [Vec::new(), Vec::new()], drop, from, to })
    }

    /// Frames at `from` in, frames at `to` out (into `out_l`, `out_r`, cleared first).
    pub fn push(&mut self, l: &[f64], r: &[f64], out_l: &mut Vec<f64>, out_r: &mut Vec<f64>) {
        use rubato::Resampler;
        out_l.clear();
        out_r.clear();
        self.pend[0].extend_from_slice(l);
        self.pend[1].extend_from_slice(&r[..r.len().min(l.len())]);
        let have = self.pend[0].len().min(self.pend[1].len());
        let mut used = 0;
        while have - used >= self.rs.input_frames_next() {
            let n = self.rs.input_frames_next();
            let Ok(out) = self.rs.process(&[&self.pend[0][used..used + n], &self.pend[1][used..used + n]], None) else { break };
            used += n;
            let d = self.drop.min(out[0].len());
            self.drop -= d;
            out_l.extend_from_slice(&out[0][d..]);
            out_r.extend_from_slice(&out[1][d..]);
        }
        self.pend[0].drain(..used);
        self.pend[1].drain(..used);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A100 at FS4: a 44.1 kHz stream (a track played as it downloads, a
    /// station) is played from 48 kHz — 192 kHz out, which it takes, not
    /// 176.4 kHz, which it refuses; BIT-PERFECT and a device that takes the
    /// rate play it as decoded.
    #[test]
    fn a_stream_goes_to_the_other_family_where_the_device_refused_its_rate() {
        use super::super::settings::Mode;
        let s = |fs: u32, refused: &[u32], mode: Mode| PlayerSettings {
            fs_multiplier: fs,
            refused_rates: refused.to_vec(),
            mode,
            ..PlayerSettings::default()
        };
        let a100 = A100.to_vec();
        let at = |src: u32, st: &PlayerSettings| {
            let r = stream_rate(src, st);
            (r, super::super::radio::chain::out_rate_for(r, st.fs_multiplier).unwrap().0)
        };
        assert_eq!(at(44_100, &s(4, &a100, Mode::Aura)), (48_000, 192_000));
        assert_eq!(at(88_200, &s(4, &a100, Mode::Aura)), (96_000, 192_000));
        assert_eq!(at(48_000, &s(4, &a100, Mode::Aura)), (48_000, 192_000));
        assert_eq!(at(44_100, &s(4, &[], Mode::Aura)), (44_100, 176_400));
        assert_eq!(at(44_100, &s(4, &MOJO2, Mode::Aura)), (44_100, 176_400));
        assert_eq!(stream_rate(44_100, &s(4, &a100, Mode::Direct)), 44_100);
        // A stream at or above the output rate steps its FS up as before.
        assert_eq!(stream_rate(192_000, &s(2, &[], Mode::Aura)), 192_000);
        // Both families refused at this FS: the device's error stands.
        assert_eq!(stream_rate(44_100, &s(4, &[176_400, 192_000], Mode::Aura)), 44_100);
    }

    /// The stream's resampler: in pieces of any size, the frames out keep
    /// the rate's ratio and a tone stays where it was.
    #[test]
    fn the_stream_resampler_keeps_time_and_level() {
        let n = 44_100usize;
        let tone: Vec<f64> = (0..n).map(|i| 0.5 * (2.0 * std::f64::consts::PI * 1000.0 * i as f64 / 44_100.0).sin()).collect();
        let mut rs = StreamResampler::new(44_100, 48_000).unwrap();
        let (mut l, mut r) = (Vec::new(), Vec::new());
        let (mut got_l, mut got_r) = (Vec::new(), Vec::new());
        let mut at = 0;
        for size in [1usize, 333, 4_608, 1_152, 65_536].iter().cycle() {
            if at >= n {
                break;
            }
            let e = (at + size).min(n);
            rs.push(&tone[at..e], &tone[at..e], &mut l, &mut r);
            got_l.extend_from_slice(&l);
            got_r.extend_from_slice(&r);
            at = e;
        }
        assert_eq!(got_l, got_r);
        let want = n * 48_000 / 44_100;
        assert!(got_l.len() <= want && got_l.len() + 2 * 1024 * 48_000 / 44_100 + 2 >= want, "{} of {}", got_l.len(), want);
        // The same tone at 48 kHz, in place (the delay is off the front).
        let mid = 10_000..got_l.len() - 2_000;
        let err = mid
            .clone()
            .map(|i| (got_l[i] - 0.5 * (2.0 * std::f64::consts::PI * 1000.0 * i as f64 / 48_000.0).sin()).abs())
            .fold(0.0f64, f64::max);
        assert!(err < 1e-3, "off by {err}");
    }

    #[test]
    fn counterparts_pair_the_families_at_the_same_multiple() {
        assert_eq!(counterpart(44_100), Some(48_000));
        assert_eq!(counterpart(176_400), Some(192_000));
        assert_eq!(counterpart(705_600), Some(768_000));
        assert_eq!(counterpart(192_000), Some(176_400));
        assert_eq!(counterpart(32_000), None);
    }

    /// A100 (exclusive): 44.1/48/96/192 kHz only.
    const A100: [u32; 8] = [88_200, 176_400, 352_800, 384_000, 705_600, 768_000, 1_411_200, 1_536_000];
    /// Mojo 2: PCM up to 768 kHz.
    const MOJO2: [u32; 2] = [1_411_200, 1_536_000];

    /// What a source at `src` plays as on a device that refused `refused`
    /// at the page's FS `fs`: the rate it is resampled to (None: as it is)
    /// and the output rate.
    fn plays(src: u32, fs: u32, refused: &[u32]) -> (Option<u32>, u32) {
        let fs = device_fs(refused).map_or(fs, |m| fs.min(m));
        let to = target_for(src, fs, refused);
        let (out, _) = super::super::radio::chain::out_rate_for(to.unwrap_or(src), fs).unwrap();
        (to, out)
    }

    #[test]
    fn a_source_swaps_only_when_its_rate_is_refused_and_the_other_is_not() {
        // A100: 176.4 refused, 192 taken — a CD at FS4 goes to 48 kHz.
        assert_eq!(target_for(44_100, 4, &[176_400]), Some(48_000));
        // A 48 kHz file is untouched; so is a CD at FS2 (88.2 not refused).
        assert_eq!(target_for(48_000, 4, &[176_400]), None);
        assert_eq!(target_for(44_100, 2, &[176_400]), None);
        // Both refused: as it is (the device's error stands).
        assert_eq!(target_for(44_100, 8, &[352_800, 384_000]), None);
        // And the other way: a device that takes only the 44.1 family.
        assert_eq!(target_for(48_000, 4, &[192_000]), Some(44_100));
        assert_eq!(target_for(44_100, 4, &[]), None);
        // Not a family: as it is (the chain says why).
        assert_eq!(target_for(32_000, 4, &[]), None);
    }

    /// A source at or above the FS's output rate comes down to half of it
    /// (the chain upsamples ×2 at least): FS4 plays a 24/192 file at 192 kHz,
    /// not at 384.
    #[test]
    fn a_source_at_or_above_the_output_rate_comes_down_to_it() {
        assert_eq!(target_for(192_000, 4, &[]), Some(96_000));
        assert_eq!(target_for(176_400, 4, &[]), Some(88_200));
        assert_eq!(target_for(352_800, 4, &[]), Some(88_200));
        assert_eq!(target_for(768_000, 8, &[]), Some(192_000));
        assert_eq!(target_for(96_000, 2, &[]), Some(48_000));
        // Below it: as it is.
        assert_eq!(target_for(96_000, 4, &[]), None);
        assert_eq!(target_for(176_400, 8, &[]), None);
        // Down and into the other family at once: 352.8 on a device that
        // takes no 176.4 kHz but 192.
        assert_eq!(target_for(352_800, 4, &[176_400]), Some(96_000));
    }

    #[test]
    fn the_device_ceiling_is_the_highest_fs_it_takes() {
        assert_eq!(device_fs(&A100), Some(4));
        assert_eq!(device_ceiling(&A100), Some(192_000));
        assert_eq!(device_fs(&MOJO2), Some(16));
        assert_eq!(device_ceiling(&MOJO2), Some(768_000));
        assert_eq!(device_fs(&[]), None, "nothing known: no ceiling");
        assert_eq!(device_fs(&[176_400]), None, "one family refused: the other plays at that FS");
        let all: Vec<u32> = PROBED.to_vec();
        assert_eq!(device_fs(&all), None, "everything refused: nothing to go by");
    }

    #[test]
    fn a100_plays_every_rate_at_192_khz_at_most() {
        let k = 1_000u32;
        let cases: [(u32, [(Option<u32>, u32); 3]); 9] = [
            // src: FS2, FS4, FS8
            (44_100, [(Some(48 * k), 96 * k), (Some(48 * k), 192 * k), (Some(48 * k), 192 * k)]),
            (48 * k, [(None, 96 * k), (None, 192 * k), (None, 192 * k)]),
            (88_200, [(Some(48 * k), 96 * k), (Some(96 * k), 192 * k), (Some(96 * k), 192 * k)]),
            (96 * k, [(Some(48 * k), 96 * k), (None, 192 * k), (None, 192 * k)]),
            (176_400, [(Some(48 * k), 96 * k), (Some(96 * k), 192 * k), (Some(96 * k), 192 * k)]),
            (192 * k, [(Some(48 * k), 96 * k), (Some(96 * k), 192 * k), (Some(96 * k), 192 * k)]),
            (352_800, [(Some(48 * k), 96 * k), (Some(96 * k), 192 * k), (Some(96 * k), 192 * k)]),
            (384 * k, [(Some(48 * k), 96 * k), (Some(96 * k), 192 * k), (Some(96 * k), 192 * k)]),
            (705_600, [(Some(48 * k), 96 * k), (Some(96 * k), 192 * k), (Some(96 * k), 192 * k)]),
        ];
        for (src, want) in cases {
            for (fs, w) in [2, 4, 8].into_iter().zip(want) {
                let got = plays(src, fs, &A100);
                assert_eq!(got, w, "{src} Hz at FS{fs}");
                assert!(!A100.contains(&got.1), "{src} Hz at FS{fs} plays at a refused rate");
            }
        }
    }

    /// The converter renders a CD at the rate the player plays it at: on an
    /// A100 at FS4 or FS8, from 48 kHz at 192 kHz (not 176.4 kHz, which the
    /// A100 refuses); with nothing refused, as before.
    #[test]
    fn the_converter_renders_at_the_rate_the_player_plays() {
        let rendered = |src: u32, fs: u32, refused: &[u32]| {
            let fs = converter_fs(fs, refused);
            let from = family_swap(src, fs, refused).unwrap_or(src);
            let base = crate::audio::converter::pipeline::prepare::detect_family(from).unwrap();
            (from, base * fs)
        };
        for fs in [4, 8] {
            assert_eq!(rendered(44_100, fs, &A100), (48_000, 192_000), "CD at FS{fs} on the A100");
            assert_eq!(rendered(44_100, fs, &A100).1, plays(44_100, fs, &A100).1, "the player's rate at FS{fs}");
            assert_eq!(rendered(88_200, fs, &A100), (96_000, 192_000), "88.2 at FS{fs} on the A100");
        }
        assert_eq!(rendered(48_000, 8, &A100), (48_000, 192_000));
        assert_eq!(rendered(44_100, 4, &[]), (44_100, 176_400), "nothing refused: as before");
        assert_eq!(rendered(44_100, 8, &[]), (44_100, 352_800));
    }

    #[test]
    fn mojo2_plays_the_fs_asked_up_to_768_khz() {
        let k = 1_000u32;
        // FS4.
        assert_eq!(plays(44_100, 4, &MOJO2), (None, 176_400));
        assert_eq!(plays(48 * k, 4, &MOJO2), (None, 192 * k));
        assert_eq!(plays(88_200, 4, &MOJO2), (None, 176_400));
        assert_eq!(plays(96 * k, 4, &MOJO2), (None, 192 * k));
        assert_eq!(plays(176_400, 4, &MOJO2), (Some(88_200), 176_400));
        assert_eq!(plays(192 * k, 4, &MOJO2), (Some(96 * k), 192 * k));
        assert_eq!(plays(352_800, 4, &MOJO2), (Some(88_200), 176_400));
        assert_eq!(plays(384 * k, 4, &MOJO2), (Some(96 * k), 192 * k));
        assert_eq!(plays(705_600, 4, &MOJO2), (Some(88_200), 176_400));
        assert_eq!(plays(768 * k, 4, &MOJO2), (Some(96 * k), 192 * k));
        // FS16 and FS32 (its ceiling ×16): 768 kHz at most.
        assert_eq!(plays(44_100, 16, &MOJO2), (None, 705_600));
        assert_eq!(plays(192 * k, 16, &MOJO2), (None, 768 * k));
        assert_eq!(plays(768 * k, 16, &MOJO2), (Some(384 * k), 768 * k));
        assert_eq!(plays(44_100, 32, &MOJO2), (None, 705_600));
        assert_eq!(plays(705_600, 32, &MOJO2), (Some(352_800), 705_600));
    }

    #[test]
    fn a_probe_that_refused_everything_tells_nothing() {
        let f = |r: &[(u32, &str)]| refusals_of(&r.iter().map(|(a, b)| (*a, b.to_string())).collect::<Vec<_>>());
        assert_eq!(f(&[(44_100, "int24"), (88_200, "unsupported")]), vec![88_200]);
        assert!(f(&[(44_100, "unsupported"), (88_200, "unsupported")]).is_empty());
        assert!(f(&[(44_100, "unknown (ASIO)")]).is_empty());
    }

    #[test]
    fn refusals_are_the_rate_errors_only() {
        assert!(is_rate_refusal("A100 does not accept 176400 Hz in exclusive mode (tried int16). Pick a lower FS multiplier. [AUDCLNT_E_UNSUPPORTED_FORMAT]"));
        assert!(is_rate_refusal("No format accepted by the device at 176400 Hz"));
        assert!(!is_rate_refusal("A100 is busy: another application is playing through it"));
    }

    #[test]
    fn the_note_names_the_rates() {
        assert_eq!(note(44_100, 48_000, 4, &[176_400]), "RATE: the device takes no 176.4 kHz: plays 192 kHz, the source resampled 44.1 → 48 kHz");
        assert_eq!(
            note(352_800, 96_000, 4, &A100),
            "RATE: the source resampled 352.8 → 96 kHz to play at FS4: 192 kHz (the device's ceiling 192 kHz)"
        );
        assert_eq!(note(192_000, 96_000, 4, &MOJO2), "RATE: the source resampled 192 → 96 kHz to play at FS4: 192 kHz (the device's ceiling 768 kHz)");
    }

    /// Amplitude of the sine at `f` Hz in `y` (rate `rate`), over its middle.
    pub(super) fn level_at(y: &[f64], rate: u32, f: f64) -> f64 {
        let (a, b) = (y.len() / 5, y.len() * 4 / 5);
        let w = 2.0 * std::f64::consts::PI * f / rate as f64;
        let (mut s, mut c, mut wsum) = (0.0, 0.0, 0.0);
        for (i, &v) in y.iter().enumerate().take(b).skip(a) {
            // Blackman-Harris window: no leakage from the edges of the span.
            let x = (i - a) as f64 / (b - a) as f64 * 2.0 * std::f64::consts::PI;
            let win = 0.35875 - 0.48829 * x.cos() + 0.14128 * (2.0 * x).cos() - 0.01168 * (3.0 * x).cos();
            s += v * win * (w * i as f64).sin();
            c += v * win * (w * i as f64).cos();
            wsum += win;
        }
        2.0 * (s * s + c * c).sqrt() / wsum
    }

    /// Down to the FS's rate (2:1, 4:1, 352.8 → 96 kHz across the
    /// families): a sine in the band (to 0.45 of the new rate) keeps its
    /// level, phase and place (< 1e-6 sample by sample: the delay is taken
    /// off), a tone above the new Nyquist leaves no alias above -140 dB.
    #[test]
    fn downsampling_keeps_the_band_and_stops_the_rest() {
        use std::f64::consts::PI;
        for (from, to) in [(192_000u32, 96_000u32), (352_800, 176_400), (352_800, 96_000), (384_000, 96_000), (705_600, 176_400), (768_000, 192_000)] {
            let n = from as usize / 4;
            let tone = |f: f64| -> Vec<f64> { (0..n).map(|i| 0.5 * (2.0 * PI * f * i as f64 / from as f64).sin()).collect() };
            for k in [0.1, 0.45] {
                let f = k * to as f64;
                let x = tone(f);
                let (l, r) = resample(&x, &x, from, to).unwrap();
                assert_eq!(l.len(), (n as u64 * to as u64 / from as u64) as usize);
                assert_eq!(l, r);
                let m = l.len();
                let err = l[m / 5..m * 4 / 5].iter().enumerate().fold(0.0f64, |e, (j, &y)| {
                    let i = j + m / 5;
                    e.max((y - 0.5 * (2.0 * PI * f * i as f64 / to as f64).sin()).abs())
                });
                assert!(err < 1e-6, "{from} -> {to}, {f} Hz: max error {err}");
            }
            for k in [0.55, 0.6, 0.8] {
                let f = k * to as f64;
                let x = tone(f);
                let (l, _) = resample(&x, &x, from, to).unwrap();
                let alias = 20.0 * (level_at(&l, to, to as f64 - f) / 0.5).log10();
                assert!(alias < -140.0, "{from} -> {to}, {f} Hz: alias at {alias:.1} dB");
            }
        }
    }

    /// A sine keeps its frequency, level and phase across the families, the
    /// length is the exact ratio's, and nothing is shifted in time.
    #[test]
    fn resampling_keeps_the_signal_in_place() {
        let (from, to) = (44_100u32, 48_000u32);
        let n = 44_100;
        let f = 1_000.0;
        let x: Vec<f64> = (0..n).map(|i| 0.5 * (2.0 * std::f64::consts::PI * f * i as f64 / from as f64).sin()).collect();
        let (l, r) = resample(&x, &x, from, to).unwrap();
        assert_eq!(l.len(), 48_000);
        assert_eq!(l, r);
        let mut err = 0.0f64;
        // Away from the edges (the track's start and end are cut, as any filter cuts them).
        for (i, &y) in l.iter().enumerate().take(44_000).skip(4_000) {
            let want = 0.5 * (2.0 * std::f64::consts::PI * f * i as f64 / to as f64).sin();
            err = err.max((y - want).abs());
        }
        assert!(err < 1e-6, "max error {err}");
        // Back again: the same samples.
        let (b, _) = resample(&l, &r, to, from).unwrap();
        assert_eq!(b.len(), n);
        let back = b.iter().zip(&x).take(40_000).skip(4_000).fold(0.0f64, |m, (a, b)| m.max((a - b).abs()));
        assert!(back < 1e-6, "round trip error {back}");
    }
}
