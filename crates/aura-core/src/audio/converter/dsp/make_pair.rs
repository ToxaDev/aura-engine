//! The stored rungs made on the listener's own computer: the pair (linear and
//! minimum phase) of a length and a design rate, by the formula the shipped
//! files were made with (`fir-optimizer/optimize.py`), so nothing has to be
//! downloaded.
//!
//! Linear: a sinc at the wall under a Kaiser window, β 14, unit gain at DC.
//! Minimum: the same magnitude with its cepstrum folded onto positive time.
//! Both are kept under the shipped names, where every lookup finds them.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use rayon::prelude::*;
use rustfft::num_complex::Complex;
use rustfft::FftPlanner;

use super::filter::{blob_name, find_blob, offered_at, taps_label};

/// The window of every rung of a million taps and more (`KAISER_BETA_LONG`),
/// and the 5k one's by its design rate (`short_filter_beta`, as shipped).
fn beta(taps: usize, design_rate: u32) -> Option<f64> {
    match (taps, design_rate) {
        (1_000_000..=30_000_000, _) => Some(14.0),
        (5_000, 88_200) => Some(21.44),
        (5_000, 96_000) => Some(21.48),
        (5_000, 176_400) => Some(22.11),
        (5_000, 192_000) => Some(22.26),
        (5_000, 352_800) => Some(22.82),
        (5_000, 384_000) => Some(22.96),
        (5_000, 705_600) => Some(22.26),
        (5_000, 768_000) => Some(20.45),
        _ => None,
    }
}
/// Under the logarithm, as the script has it.
const LOG_FLOOR: f64 = 1e-300;

/// Whether the pair of `taps` at `design_rate` is one made here.
pub fn can_make(taps: usize, design_rate: u32) -> bool {
    beta(taps, design_rate).is_some() && taps_label(taps).is_some() && offered_at(taps, design_rate)
}

/// Whether both files of the pair are installed.
pub fn installed(taps: usize, design_rate: u32) -> bool {
    ["linear_phase", "minimum_phase"].iter().all(|p| find_blob(taps, design_rate, p).is_some())
}

/// The transform's length: twice the filter's or more, as the script's.
fn fft_len(n: usize) -> usize {
    let mult = if n < 5_000_000 {
        8
    } else if n < 20_000_000 {
        4
    } else {
        2
    };
    (mult * n).next_power_of_two().max(1 << 23)
}

/// Memory the making holds at its peak, MB: the transform, its scratch and
/// its twiddles, and the two filters.
pub fn make_mb(taps: usize) -> u64 {
    (fft_len(taps) as u64 * 48 + taps as u64 * 24) / (1024 * 1024)
}

fn bessel_i0(x: f64) -> f64 {
    let x2 = (x * 0.5) * (x * 0.5);
    let (mut term, mut sum) = (1.0f64, 1.0f64);
    for k in 1u32..=200 {
        term *= x2 / (k as f64 * k as f64);
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

/// Σh with the rounding carried along (Neumaier).
fn sum(h: impl Iterator<Item = f64>) -> f64 {
    let (mut s, mut c) = (0.0f64, 0.0f64);
    for v in h {
        let t = s + v;
        c += if s.abs() >= v.abs() { (s - t) + v } else { (v - t) + s };
        s = t;
    }
    s + c
}

/// The linear-phase filter, `taps` long, designed at `design_rate`.
pub fn linear(taps: usize, design_rate: u32) -> Vec<f64> {
    let mut h = crate::audio::ideal::sinc_taps(taps, design_rate);
    let centre = (taps - 1) as f64 / 2.0;
    let beta = beta(taps, design_rate).unwrap_or(14.0);
    let i0 = bessel_i0(beta);
    h.par_chunks_mut(1 << 16).enumerate().for_each(|(c, out)| {
        for (k, v) in out.iter_mut().enumerate() {
            let r = ((c << 16) + k) as f64 / centre - 1.0;
            *v *= bessel_i0(beta * (1.0 - r * r).max(0.0).sqrt()) / i0;
        }
    });
    let s = sum(h.iter().copied());
    h.par_iter_mut().for_each(|v| *v /= s);
    h
}

/// Its minimum-phase partner. `step` hears of each of the four transforms.
pub fn minimum(lin: &[f64], cancel: &AtomicBool, step: &dyn Fn(usize)) -> Result<Vec<f64>, String> {
    let m = fft_len(lin.len());
    let half = m / 2;
    let zero = Complex::new(0.0, 0.0);
    let fft = FftPlanner::<f64>::new().plan_fft_forward(m);
    let mut scratch = vec![zero; fft.get_inplace_scratch_len()];
    let mut buf = vec![zero; m];
    let mut run = |buf: &mut Vec<Complex<f64>>, i: usize| -> Result<(), String> {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".into());
        }
        fft.process_with_scratch(buf, &mut scratch);
        step(i);
        Ok(())
    };
    buf.par_iter_mut().zip(lin.par_iter()).for_each(|(b, &x)| b.re = x);
    run(&mut buf, 1)?;
    // log|H| is real and even: its forward transform is its inverse's, × m.
    buf.par_iter_mut().for_each(|c| *c = Complex::new((c.norm() + LOG_FLOOR).ln(), 0.0));
    run(&mut buf, 2)?;
    let scale = 1.0 / m as f64;
    buf.par_iter_mut().enumerate().for_each(|(i, c)| {
        let w = if i == 0 || i == half {
            1.0
        } else if i < half {
            2.0
        } else {
            0.0
        };
        *c = Complex::new(c.re * scale * w, 0.0);
    });
    run(&mut buf, 3)?;
    // The inverse: the forward transform of the conjugate, its real part.
    buf.par_iter_mut().for_each(|c| *c = c.exp().conj());
    run(&mut buf, 4)?;
    let s = sum(buf[..lin.len()].iter().map(|c| c.re));
    Ok(buf[..lin.len()].par_iter().map(|c| c.re / s).collect())
}

fn save(dir: &Path, name: &str, h: &[f64]) -> Result<(), String> {
    let part = dir.join(format!("{name}.part"));
    let done = crate::audio::dsp_core::save_npy_f64(&part, h)
        .and_then(|_| std::fs::rename(&part, dir.join(name)).map_err(|e| format!("cannot keep {name}: {e}")));
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done
}

/// Make the pair of `taps` at `design_rate` in `dir`, unless it is installed.
/// `progress`: 0..1. A file is only ever there whole.
pub fn make(taps: usize, design_rate: u32, dir: &Path, cancel: &AtomicBool, progress: &dyn Fn(f64)) -> Result<(), String> {
    if !can_make(taps, design_rate) {
        return Err("no filter of this length is made here".into());
    }
    // One at a time: two makers of the same pair would write the same files.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    if installed(taps, design_rate) {
        progress(1.0);
        return Ok(());
    }
    let est = make_mb(taps);
    let _ram = crate::audio::memory::try_reserve_ram(est)
        .ok_or_else(|| format!("making this filter takes {:.1} GB of free memory", est as f64 / 1024.0))?;
    let t0 = std::time::Instant::now();
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    let name = |phase: &str| blob_name(taps, design_rate, phase).ok_or("no filter of this length is made here");
    let lin = linear(taps, design_rate);
    progress(0.1);
    let min = minimum(&lin, cancel, &|i| progress(0.1 + 0.2 * i as f64))?;
    save(dir, &name("linear_phase")?, &lin)?;
    save(dir, &name("minimum_phase")?, &min)?;
    progress(1.0);
    crate::aelog!("[FILTER] {} at {} Hz made here in {:.1} s", taps_label(taps).unwrap_or("?"), design_rate, t0.elapsed().as_secs_f64());
    Ok(())
}

/// Where the pair is kept: the folder downloads went to.
pub fn dir() -> Result<PathBuf, String> {
    crate::filters_dl::dest_dir()
}

/// Make the pair where it is missing, in the background, on a thread below
/// the music's: `taps` at each of `design_rates`, in turn.
fn in_background(wants: Vec<(usize, u32)>) {
    let _ = std::thread::Builder::new().name("make-filters".into()).spawn(move || {
        crate::audio::os_thread::set_priority(crate::audio::os_thread::BELOW_NORMAL);
        let never = AtomicBool::new(false);
        for (taps, rate) in wants {
            let made = dir().and_then(|d| make(taps, rate, &d, &never, &|_| {}));
            if let Err(e) = made {
                crate::aelog!("[FILTER] {} at {} Hz not made: {}", taps_label(taps).unwrap_or("?"), rate, e);
                return;
            }
        }
    });
}

/// The design rates of the two families at ×2 .. ×16.
const RATES: [u32; 8] = [88_200, 96_000, 176_400, 192_000, 352_800, 384_000, 705_600, 768_000];

/// What the player needs stored beside Auto, made once by the first start
/// that misses it: 5k (the output-peak probe) and 1M (what a computer too
/// slow for Auto steps down to), at every factor. The apps call it; ~130 MB.
pub fn prepare_small() {
    let wants: Vec<_> = [5_000, 1_000_000]
        .iter()
        .flat_map(|&t| RATES.iter().map(move |&r| (t, r)))
        .filter(|&(t, r)| can_make(t, r) && !installed(t, r))
        .collect();
    if !wants.is_empty() {
        in_background(wants);
    }
}

/// A chain had to step down, and this computer carries `taps`, a longer rung
/// than the ones it has: it is made for the tracks after it. Asked once each.
pub fn prepare_step(taps: usize, design_rate: u32) {
    static ASKED: std::sync::Mutex<Vec<(usize, u32)>> = std::sync::Mutex::new(Vec::new());
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    if cfg!(test) || asked.contains(&(taps, design_rate)) || !can_make(taps, design_rate) || installed(taps, design_rate) {
        return;
    }
    asked.push((taps, design_rate));
    in_background(vec![(taps, design_rate)]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_made_here() {
        assert!(can_make(5_000, 768_000) && can_make(1_000_000, 88_200) && can_make(30_000_000, 352_800));
        assert!(!can_make(5_000, 1_411_200) && !can_make(100_000_000, 705_600));
    }

    #[test]
    fn the_linear_filter_is_symmetric_with_unit_gain() {
        let h = linear(1_000_000, 352_800);
        assert_eq!(h.len(), 1_000_000);
        assert!((sum(h.iter().copied()) - 1.0).abs() < 1e-14);
        assert!((0..1000).all(|i| (h[i] - h[999_999 - i]).abs() < 1e-18));
    }

    /// Against the shipped files: `AURA_PAIR_DIR=<their folder>`, `AURA_PAIR=<taps>,<rate>`.
    #[test]
    #[ignore = "needs the shipped filters"]
    fn against_the_shipped_pair() {
        let dir = std::env::var("AURA_PAIR_DIR").expect("AURA_PAIR_DIR");
        let which = std::env::var("AURA_PAIR").expect("AURA_PAIR");
        let (taps, rate) = which.split_once(',').map(|(a, b)| (a.parse::<usize>().unwrap(), b.parse::<u32>().unwrap())).unwrap();
        let load = |p: &str| crate::audio::dsp_core::load_npy_f64(&format!("{dir}/{}", blob_name(taps, rate, p).unwrap())).unwrap();
        // The error's energy and its largest tap, against the filter's own.
        let diff = |a: &[f64], b: &[f64]| {
            let (mut e, mut t, mut w, mut p) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
            for (x, y) in a.iter().zip(b) {
                e += (x - y) * (x - y);
                t += y * y;
                w = w.max((x - y).abs());
                p = p.max(y.abs());
            }
            (10.0 * (e / t).log10(), 20.0 * (w / p).log10())
        };
        let t = std::time::Instant::now();
        let lin = linear(taps, rate);
        let t_lin = t.elapsed().as_secs_f64();
        let min = minimum(&lin, &AtomicBool::new(false), &|_| {}).unwrap();
        println!("{taps} at {rate}: linear {t_lin:.1} s, both {:.1} s, {} MB", t.elapsed().as_secs_f64(), make_mb(taps));
        if let Ok(out) = std::env::var("AURA_PAIR_OUT") {
            save(Path::new(&out), &blob_name(taps, rate, "minimum_phase").unwrap(), &min).unwrap();
        }
        let (l, m) = (diff(&lin, &load("linear_phase")), diff(&min, &load("minimum_phase")));
        println!("  linear {:.1} dB (worst tap {:.1}), minimum {:.1} dB (worst tap {:.1})", l.0, l.1, m.0, m.1);
        // The minimum one takes its phase from the stopband, which is rounding noise: |H| is the same to 1e-6 dB.
        assert!(l.0 < -250.0 && m.0 < -60.0);
    }
}
