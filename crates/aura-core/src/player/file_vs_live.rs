//! A track played live against the same track converted, same rack. Heavy
//! (the full filter on the CPU, minutes); run by hand, one test at a time:
//!   AURA_FILTER_DIR=…/fir-optimizer/output [AURA_FVL_SETTINGS=<the rack as
//!   the page sends it>] cargo test --profile fast <test> -- --ignored --nocapture
//! - `live_chain_dump` (AURA_FVL_SRC, AURA_FVL_OUT): the live chain's whole
//!   output as interleaved f32 stereo at the chain's rate, no header.
//! - `converter_file_dump` (AURA_FVL_SRC, AURA_FVL_WORK, AURA_FVL_GPU=1 for
//!   the card): the converter's file, as the app's batch makes it, next to a
//!   copy of the source in the work folder.
//! - `level_parity_table` (AURA_FVL_LIST, paths separated by '|'): per track,
//!   the live gain before and after the output-peak probe against the scalar
//!   the converter's output stage takes on the finished render.

use std::io::Write;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use super::chain::{build_chain, prepare_variant, Resources};
use super::settings::PlayerSettings;

fn rack() -> PlayerSettings {
    match std::env::var("AURA_FVL_SETTINGS") {
        Ok(j) => serde_json::from_str(&j).expect("AURA_FVL_SETTINGS must be the page's JSON"),
        Err(_) => PlayerSettings::default(),
    }
}

#[test]
#[ignore]
fn converter_file_dump() {
    let src = std::path::PathBuf::from(std::env::var("AURA_FVL_SRC").expect("AURA_FVL_SRC: the track"));
    let work = std::path::PathBuf::from(std::env::var("AURA_FVL_WORK").expect("AURA_FVL_WORK: a folder"));
    std::fs::create_dir_all(&work).unwrap();
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("flac");
    let copy = work.join(format!("src.{ext}"));
    std::fs::copy(&src, &copy).expect("copy the track");
    let mut cs = rack().to_engine();
    cs.use_gpu = std::env::var("AURA_FVL_GPU").map(|v| v == "1").unwrap_or(false);
    cs.precision = 64;
    let cancel = AtomicBool::new(false);
    let t0 = std::time::Instant::now();
    let prep = crate::audio::converter::pipeline::prepare::prepare_audio_phase(&copy, &mut cs, &cancel, None)
        .expect("prepare");
    let state = Arc::new(crate::audio::converter::state::FileConvState::new());
    let out = crate::audio::converter::process::process_one_prepared(&copy, prep, &cs, state).expect("convert");
    eprintln!("[FVL] converted in {:.1} s: {}", t0.elapsed().as_secs_f64(), out);
}

fn read_whole(chain: &mut super::chain::Chain, n: usize) -> (Vec<f64>, Vec<f64>) {
    let mut l = vec![0.0f64; n];
    let mut r = vec![0.0f64; n];
    let mut done = 0;
    while done < n {
        let e = (done + (1 << 16)).min(n);
        let got = chain.stage.read(&mut l[done..e], &mut r[done..e]);
        if got == 0 { break; }
        done += got.min(e - done);
    }
    (l, r)
}

/// Per track (AURA_FVL_LIST, separated by '|'): the gain the live chain
/// plays at against the gain the converter's output stage takes on the
/// finished render of the same rack — the level the two differ by.
#[test]
#[ignore]
fn level_parity_table() {
    use crate::audio::converter::dsp::{lab::isp, true_peak};
    let list = std::env::var("AURA_FVL_LIST").expect("AURA_FVL_LIST");
    let s = rack();
    let db = |x: f64| 20.0 * x.max(1e-12).log10();
    let dir = tempfile::tempdir().unwrap();
    let res = Resources::new(dir.path().to_path_buf());
    for path in list.split('|').filter(|p| !p.is_empty()) {
        let cancel = AtomicBool::new(false);
        let v = Arc::new(prepare_variant(Path::new(path), &s, false, &cancel).expect("prepare"));
        let target = 10f64.powf(v.tp_target_dbtp / 20.0);
        let live = build_chain(&res, 1, "fvl", &v, &s, 0, None, None, 0).expect("chain");
        // The converter's output stage on the real render: the limiter's own
        // refusal rule, then the true-peak scalar.
        let probe = PlayerSettings { isp: false, ..s.clone() };
        let mut c = build_chain(&res, 1, "fvl", &v, &probe, 0, None, None, 0).expect("chain");
        let (mut l, mut r) = read_whole(&mut c, v.src.len() * v.l);
        let g0 = c.gain;
        for x in l.iter_mut().chain(r.iter_mut()) { *x /= g0; }
        let tp_raw = true_peak::measure_true_peak(&l, &r);
        let rep = if s.isp { isp::limit_output(&mut l, &mut r, target, v.out_rate) } else { None };
        let local = rep.as_ref().map_or(true, |p| p.fell_back.is_none());
        let tp_after = true_peak::measure_true_peak(&l, &r);
        let conv_gain = if tp_after > target { target / tp_after } else { 1.0 };
        // The gain the player took before the output-peak probe: from the
        // source's own 4× peaks and its local/global verdict.
        let over = db(v.tp_pred_lin) - v.tp_target_dbtp;
        let old_gain = if over <= 0.0 || (s.isp && v.lim_local && over <= 6.0) { 1.0 } else { target / v.tp_pred_lin };
        let name = Path::new(path).file_name().unwrap().to_string_lossy();
        eprintln!(
            "[FVL] {name} | src TP {:+.2} {} → old live gain {:+.2} dB | output TP {:+.2}, limiter {} ({}) | converter gain {:+.2} dB | new live gain {:+.2} dB | live − file: old {:+.2}, new {:+.2} dB",
            db(v.tp_pred_lin), if v.lim_local { "local" } else { "global" }, db(old_gain),
            db(tp_raw), if local { "local" } else { "refused" },
            rep.as_ref().and_then(|p| p.fell_back).unwrap_or("-"),
            db(conv_gain), db(live.gain), db(old_gain) - db(conv_gain), db(live.gain) - db(conv_gain)
        );
    }
}

/// The disk chain as the player plays a converted file (AURA_FVL_SRC: the
/// converted file): decoded the player's way, read 8192 frames at a time,
/// written like `live_chain_dump` to AURA_FVL_OUT.
#[test]
#[ignore]
fn disk_chain_dump() {
    let src = std::env::var("AURA_FVL_SRC").expect("AURA_FVL_SRC: the converted file");
    let out = std::env::var("AURA_FVL_OUT").expect("AURA_FVL_OUT: the f32 file to write");
    let disk = super::chain::disk_file(Path::new(&src)).expect("decode");
    let mut chain = super::chain::build_file_chain(1, disk, 0.0, Path::new(&src), None);
    let mut f = std::io::BufWriter::with_capacity(1 << 22, std::fs::File::create(&out).unwrap());
    let mut bl = vec![0.0f64; 8192];
    let mut br = vec![0.0f64; 8192];
    let mut done = 0usize;
    let mut buf = Vec::with_capacity(8192 * 8);
    loop {
        let n = chain.stage.read(&mut bl, &mut br);
        if n == 0 {
            break;
        }
        buf.clear();
        for i in 0..n {
            buf.extend_from_slice(&(bl[i] as f32).to_le_bytes());
            buf.extend_from_slice(&(br[i] as f32).to_le_bytes());
        }
        f.write_all(&buf).unwrap();
        done += n;
    }
    f.flush().unwrap();
    eprintln!("[FVL] disk chain: rate {} gain {} wrote {} frames", chain.out_rate, chain.gain, done);
}

#[test]
#[ignore]
fn live_chain_dump() {
    let src = std::env::var("AURA_FVL_SRC").expect("AURA_FVL_SRC: the track");
    let out = std::env::var("AURA_FVL_OUT").expect("AURA_FVL_OUT: the f32 file to write");
    let s = rack();
    let cancel = AtomicBool::new(false);
    let t0 = std::time::Instant::now();
    let v = Arc::new(prepare_variant(Path::new(&src), &s, false, &cancel).expect("prepare"));
    let dir = tempfile::tempdir().unwrap();
    let res = Resources::new(dir.path().to_path_buf());
    // AURA_FVL_GPU=1: the card's convolver, as the player takes it for 30M.
    let gpu = if std::env::var("AURA_FVL_GPU").map(|v| v == "1").unwrap_or(false) {
        Some(super::gpu::ctx::GpuPolyCtx::try_build().expect("AURA_FVL_GPU=1 but no card"))
    } else {
        None
    };
    let mut chain = build_chain(&res, 1, "fvl", &v, &s, 0, gpu, None, 0).expect("chain");
    eprintln!(
        "[FVL] rate {} L {} tokens {:?} gpu {} | tp_pred {:+.2} dBTP, target {:+.2} dBTP, lim_local {}, gain {:+.2} dB | prepared in {:.1} s",
        chain.out_rate, v.l, chain.tokens, chain.gpu_on, chain.tp_pred_db, v.tp_target_dbtp, v.lim_local,
        20.0 * chain.gain.log10(), t0.elapsed().as_secs_f64()
    );
    let total = v.src.len() * v.l;
    let mut f = std::io::BufWriter::with_capacity(1 << 22, std::fs::File::create(&out).unwrap());
    // The renderer reads 8192 frames at a time; AURA_FVL_BLOCK to match it.
    let block = std::env::var("AURA_FVL_BLOCK").ok().and_then(|b| b.parse().ok()).unwrap_or(1 << 16);
    let mut bl = vec![0.0f64; block];
    let mut br = vec![0.0f64; block];
    let mut done = 0usize;
    let mut buf = Vec::with_capacity(block * 8);
    while done < total {
        let want = (total - done).min(block);
        let n = chain.stage.read(&mut bl[..want], &mut br[..want]).min(want);
        if n == 0 {
            break;
        }
        buf.clear();
        for i in 0..n {
            buf.extend_from_slice(&(bl[i] as f32).to_le_bytes());
            buf.extend_from_slice(&(br[i] as f32).to_le_bytes());
        }
        f.write_all(&buf).unwrap();
        done += n;
    }
    f.flush().unwrap();
    eprintln!("[FVL] wrote {} frames ({:.1} s) in {:.1} s", done, done as f64 / chain.out_rate as f64, t0.elapsed().as_secs_f64());
}

/// Two tracks of one side of a CUE sheet joined as the player plays them,
/// against the whole side played through the same place (AURA_CUE_TRACK: a
/// track's path, `<x.cue>\NN.<ext>`; the next one follows it). The rack:
/// AURA_FVL_SETTINGS, else plain linear phase at ×2 with no level stages, so
/// only the join can differ. Prints the largest difference around the join.
#[test]
#[ignore]
fn cuesheet_join_against_the_whole_side() {
    use super::settings::Phase;
    let a = std::path::PathBuf::from(std::env::var("AURA_CUE_TRACK").expect("AURA_CUE_TRACK"));
    let (cue, n) = crate::audio::cuesheet::sheet_of(&a).expect("a track of a sheet");
    let ext = a.extension().unwrap().to_string_lossy().to_string();
    let b = crate::audio::cuesheet::track_path(cue, n + 1, &ext);
    let s = match std::env::var("AURA_FVL_SETTINGS") {
        Ok(_) => rack(),
        Err(_) => PlayerSettings {
            fs_multiplier: 2, taps: 64_000, phase: Phase::Linear, declip: false, isp: false,
            adaptive_headroom: false, adaptive_apodizer: false, apodizing: 0, headroom_db: 0.0, use_gpu: false,
            ..PlayerSettings::default()
        },
    };
    let dir = tempfile::tempdir().unwrap();
    let res = Resources::new(dir.path().to_path_buf());
    let cancel = AtomicBool::new(false);
    let key = |p: &Path| format!("t1:{}", p.display());
    let va = Arc::new(prepare_variant(&a, &s, false, &cancel).expect("prepare a"));
    let vb = Arc::new(prepare_variant(&b, &s, false, &cancel).expect("prepare b"));
    let slice = crate::audio::cuesheet::resolve(&b).unwrap();
    let vw = Arc::new(prepare_variant(&slice.file, &s, false, &cancel).expect("prepare the side"));
    let out = va.out_rate as u64;
    let side = (out / 5) as usize; // 0.2 s either side of the join
    let (wa, _) = crate::audio::cuesheet::window(&a).unwrap();
    let (_, rate) = crate::audio::cuesheet::window(&b).unwrap();
    let l = va.l as u64;
    let mut ca = build_chain(&res, 1, &key(&a), &va, &s, wa.len * l - side as u64, None, None, 0).expect("chain a");
    let mut cb = build_chain(&res, 1, &key(&b), &vb, &s, 0, None, None, 0).expect("chain b");
    let join = slice.frames(rate).0 * l;
    let mut cw = build_chain(&res, 1, &key(&slice.file), &vw, &s, join - side as u64, None, None, 0).expect("chain side");
    let (mut al, _) = read_whole(&mut ca, side);
    let (bl, _) = read_whole(&mut cb, side);
    let (wl, _) = read_whole(&mut cw, 2 * side);
    for x in al.iter_mut() { *x /= ca.gain; }
    let joined: Vec<f64> = al.iter().copied().chain(bl.iter().map(|x| x / cb.gain)).collect();
    let whole: Vec<f64> = wl.iter().map(|x| x / cw.gain).collect();
    let (mut worst, mut at) = (0.0f64, 0usize);
    for (i, (j, w)) in joined.iter().zip(&whole).enumerate() {
        if (j - w).abs() > worst { worst = (j - w).abs(); at = i; }
    }
    let peak = whole.iter().fold(0.0f64, |m, x| m.max(x.abs()));
    eprintln!(
        "[CUE] join {}→{}: largest difference {:.3e} ({:.1} dBFS) at {:+.2} ms from the join; the side's peak there {:.3}; gains {:.4} {:.4} {:.4}",
        n, n + 1, worst, 20.0 * worst.max(1e-18).log10(), (at as f64 - side as f64) * 1000.0 / out as f64, peak, ca.gain, cb.gain, cw.gain
    );
}

/// A CUE sheet's track converted in RAM and through segments (the route a
/// file takes when memory is short) makes the same file: the segments cut
/// the side's margins off where RAM does (`GiantRender::keep`). Needs the
/// filters (AURA_FILTER_DIR); about a minute on the CPU.
#[test]
#[ignore]
fn cuesheet_track_converts_alike_in_ram_and_in_segments() {
    use crate::audio::converter::pipeline::segmented::SegPlan;
    let dir = tempfile::tempdir().unwrap();
    // 20 s of noise at 44.1 kHz, 16 bit
    let (rate, frames) = (44_100u32, 20 * 44_100u32);
    let mut wav = Vec::new();
    let data = frames * 4;
    for (k, v) in [(b"RIFF", 36 + data), (b"WAVE", 0)] {
        wav.extend_from_slice(k);
        if k == b"RIFF" {
            wav.extend_from_slice(&v.to_le_bytes());
        }
    }
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 4).to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data.to_le_bytes());
    let mut x = 0x2545_f491u32;
    for _ in 0..frames * 2 {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        wav.extend_from_slice(&((x as i32 >> 20) as i16).to_le_bytes());
    }
    std::fs::write(dir.path().join("side.wav"), wav).unwrap();
    std::fs::write(
        dir.path().join("side.cue"),
        "FILE \"side.wav\" WAVE\n TRACK 01 AUDIO\n  TITLE \"One\"\n  INDEX 01 00:00:00\n TRACK 02 AUDIO\n  TITLE \"Two\"\n  INDEX 01 00:08:00\n TRACK 03 AUDIO\n  TITLE \"Three\"\n  INDEX 01 00:15:00\n",
    )
    .unwrap();
    let track = dir.path().join("side.cue").join("02.wav");
    let run = |segmented: bool| {
        let mut cs = rack().to_engine();
        cs.use_gpu = false;
        cs.precision = 64;
        let cancel = AtomicBool::new(false);
        let mut prep = crate::audio::converter::pipeline::prepare::prepare_audio_phase(&track, &mut cs, &cancel, None).expect("prepare");
        if segmented {
            prep.seg_plan = Some(SegPlan { segmented: true, seg_input_samples: 1 << 16 });
        }
        let state = Arc::new(crate::audio::converter::state::FileConvState::new());
        let out = crate::audio::converter::process::process_one_prepared(&track, prep, &cs, state).expect("convert");
        let a = crate::audio::converter::decode::decode_file(Path::new(&out)).expect("read the file");
        std::fs::remove_file(&out).unwrap();
        (a.samples_l, a.samples_r, a.sample_rate)
    };
    let (ml, mr, out_rate) = run(false);
    let (sl, sr, _) = run(true);
    // track 02 is 7 s
    assert_eq!(ml.len(), 7 * out_rate as usize);
    assert_eq!((sl.len(), sr.len()), (ml.len(), mr.len()));
    let worst = ml.iter().zip(&sl).chain(mr.iter().zip(&sr)).fold(0f64, |m, (a, b)| m.max((a - b).abs()));
    eprintln!("[CUE] in RAM vs segments: worst {worst:.3e} over {} frames at {out_rate}", ml.len());
    // the dither is the only difference: a few steps of the last bit
    assert!(worst < 1e-5, "{worst}");
}
