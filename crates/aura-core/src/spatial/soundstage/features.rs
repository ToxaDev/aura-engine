//! What the page's auto-placement reads of each object: its level against
//! the mix, where its spectrum sits, how much of the time it sounds, how
//! sharp its attacks are, and its spectrum in 24 bands (for which objects
//! mask which). For a stereo track also where it stands (its left/right
//! balance). The tempo, for the echo, from the drums.

use rustfft::num_complex::Complex32;
use rustfft::FftPlanner;
use serde_json::{json, Value};

const N: usize = 4096;
const HOP: usize = 1024;
const NB: usize = 24;
/// Frames looked at, at most (spread over the track).
const MAX_FRAMES: usize = 1500;

fn edges() -> Vec<f64> {
    (0..=NB).map(|k| 40.0 * (16_000f64 / 40.0).powf(k as f64 / NB as f64)).collect()
}

/// One object's measures; `l`/`r` the same slice for a mono object.
pub fn analyse(l: &[f32], r: &[f32], mix_rms: f64) -> Value {
    let n = l.len().min(r.len());
    let frames = if n > N { (n - N) / HOP } else { 0 };
    let step = (frames / MAX_FRAMES).max(1);
    let fft = FftPlanner::<f32>::new().plan_fft_forward(N);
    let win: Vec<f32> = (0..N).map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / N as f64).cos()) as f32).collect();
    let mut spec = vec![0f64; N / 2 + 1];
    let mut env = Vec::new();
    let mut flux = Vec::new();
    let mut prev: Option<Vec<f32>> = None;
    let mut buf = vec![Complex32::new(0.0, 0.0); N];
    let mut fi = 0;
    while fi < frames {
        let s0 = fi * HOP;
        let mut e = 0f64;
        for i in 0..N {
            let v = 0.5 * (l[s0 + i] + r[s0 + i]) * win[i];
            e += (v as f64) * (v as f64);
            buf[i] = Complex32::new(v, 0.0);
        }
        fft.process(&mut buf);
        let mag: Vec<f32> = buf[..N / 2 + 1].iter().map(|c| c.norm()).collect();
        for (s, m) in spec.iter_mut().zip(&mag) {
            *s += (*m as f64) * (*m as f64);
        }
        env.push((e / N as f64).sqrt());
        if let Some(p) = &prev {
            flux.push(mag.iter().zip(p).map(|(a, b)| (a - b).max(0.0) as f64).sum::<f64>());
        }
        prev = Some(mag);
        fi += step;
    }
    let rms = {
        let s: f64 = l[..n].iter().zip(&r[..n]).map(|(a, b)| (0.5 * (a + b)) as f64).map(|v| v * v).sum();
        (s / n.max(1) as f64).sqrt() + 1e-12
    };
    let peak = l[..n].iter().chain(&r[..n]).fold(0f32, |m, v| m.max(v.abs())) as f64;
    let df = 44_100.0 / N as f64;
    let e = edges();
    let mut bands = vec![0f64; NB];
    for (k, s) in spec.iter().enumerate() {
        let f = k as f64 * df;
        if let Some(b) = (0..NB).find(|&b| f >= e[b] && f < e[b + 1]) {
            bands[b] += s;
        }
    }
    let tot: f64 = bands.iter().sum::<f64>() + 1e-20;
    let centroid = spec.iter().enumerate().map(|(k, s)| k as f64 * df * s).sum::<f64>() / (spec.iter().sum::<f64>() + 1e-20);
    let loud = env.iter().cloned().fold(0f64, f64::max) + 1e-12;
    let active = if env.is_empty() { 0.0 } else { env.iter().filter(|v| **v > loud * 10f64.powf(-35.0 / 20.0)).count() as f64 / env.len() as f64 };
    let mean_env = env.iter().sum::<f64>() / env.len().max(1) as f64;
    let transient = if flux.len() > 2 { flux.iter().sum::<f64>() / flux.len() as f64 / (mean_env * (N as f64).sqrt() + 1e-12) } else { 0.0 };
    // where it stands (−1 … 1), by the scene's own pan law (`origin`)
    let pan = origin(&l[..n], &r[..n]);
    let r2 = |v: f64, d: i32| (v * 10f64.powi(d)).round() / 10f64.powi(d);
    json!({
        "rmsDb": r2(20.0 * (rms / mix_rms.max(1e-12)).log10(), 2),
        "centroid": r2(centroid, 1),
        "active": r2(active, 3),
        "transient": r2(transient, 4),
        "crestDb": r2(20.0 * ((peak + 1e-12) / rms).log10(), 2),
        "pan": r2(pan, 3),
        "bands": bands.iter().map(|b| r2(b / tot, 5)).collect::<Vec<f64>>(),
    })
}

/// A rough tempo (BPM) from the onset envelope's autocorrelation; None when
/// it is not clear.
pub fn tempo(drums: &[f32]) -> Option<f64> {
    let hop = 512;
    let n = drums.len() / hop;
    if n < 400 {
        return None;
    }
    let e: Vec<f64> = (0..n)
        .map(|i| (drums[i * hop..(i + 1) * hop].iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / hop as f64).sqrt())
        .collect();
    let mut o: Vec<f64> = e.windows(2).map(|w| ((w[1] + 1e-6).ln() - (w[0] + 1e-6).ln()).max(0.0)).collect();
    let m = o.iter().sum::<f64>() / o.len() as f64;
    for v in o.iter_mut() {
        *v -= m;
    }
    let fps = 44_100.0 / hop as f64;
    let ac = |lag: usize| o.iter().zip(&o[lag..]).map(|(a, b)| a * b).sum::<f64>();
    let a0 = ac(0) + 1e-12;
    let (lo, hi) = ((60.0 * fps / 180.0) as usize, (60.0 * fps / 70.0) as usize + 1);
    let (best, v) = (lo..=hi.min(o.len() - 1)).map(|k| (k, ac(k))).fold((0, f64::MIN), |b, x| if x.1 > b.1 { x } else { b });
    (best > 0 && v / a0 > 0.1).then(|| (60.0 * fps / best as f64 * 10.0).round() / 10.0)
}

/// Where a stereo source stands: the pan (−1 … 1) the scene's constant-power
/// law gives its left and right powers (a source panned there reads back as
/// itself); a side-only one stands in the middle.
pub fn origin(l: &[f32], r: &[f32]) -> f64 {
    let (el, er) = l.iter().zip(r).fold((0f64, 0f64), |(a, b), (x, y)| (a + (*x as f64).powi(2), b + (*y as f64).powi(2)));
    if el + er <= 0.0 {
        return 0.0;
    }
    (er.sqrt().atan2(el.sqrt()) / std::f64::consts::FRAC_PI_4 - 1.0).clamp(-1.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_beat_at_120_is_found() {
        let sr = 44_100;
        let mut x = vec![0f32; sr * 20];
        let beat = sr / 2;
        for k in 0..40 {
            for i in 0..2000 {
                x[k * beat + i] = (0.9 * (-(i as f32) / 300.0).exp() * ((i as f32) * 0.2).sin()) as f32;
            }
        }
        let t = tempo(&x).unwrap();
        assert!((t - 120.0).abs() < 2.0, "{t}");
    }

    #[test]
    fn a_left_object_stands_left() {
        let l: Vec<f32> = (0..50_000).map(|i| (i as f32 * 0.03).sin()).collect();
        let r: Vec<f32> = l.iter().map(|v| v * 0.25).collect();
        let v = analyse(&l, &r, 0.5);
        assert!(v["pan"].as_f64().unwrap() < -0.5);
        assert_eq!(v["bands"].as_array().unwrap().len(), NB);
    }
}
