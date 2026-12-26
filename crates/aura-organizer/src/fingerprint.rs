//! A file's Chromaprint fingerprint, as `fpcalc` makes it: the first 120 s of
//! the sound, algorithm 2, compressed and in URL-safe base64. AcoustID takes
//! it with the file's length in whole seconds.

use base64::Engine;
use rusty_chromaprint::{Configuration, FingerprintCompressor, Fingerprinter};

/// How much of a file is heard: AcoustID's own tools take 120 s.
pub const SECONDS: u32 = 120;

pub struct Print {
    config: Configuration,
    fp: Fingerprinter,
    left: u64,
}

impl Print {
    /// For interleaved 16-bit sound at `rate` with `channels` channels.
    pub fn new(rate: u32, channels: u32) -> Result<Print, String> {
        if rate == 0 || channels == 0 {
            return Err("no sound format".into());
        }
        let config = Configuration::preset_test2();
        let mut fp = Fingerprinter::new(&config);
        fp.start(rate, channels).map_err(|e| format!("fingerprint: {e:?}"))?;
        Ok(Print { config, fp, left: rate as u64 * channels as u64 * SECONDS as u64 })
    }

    /// Feeds sound; true while more is wanted.
    pub fn feed(&mut self, samples: &[i16]) -> bool {
        let take = (self.left as usize).min(samples.len());
        if take > 0 {
            self.fp.consume(&samples[..take]);
            self.left -= take as u64;
        }
        self.left > 0
    }

    /// Feeds float sound (−1..1), as a decoder gives it.
    pub fn feed_f32(&mut self, samples: &[f32]) -> bool {
        let take = (self.left as usize).min(samples.len());
        let v: Vec<i16> = samples[..take].iter().map(|&s| (s.clamp(-1.0, 1.0) * 32767.0).round() as i16).collect();
        self.feed(&v)
    }

    /// The raw fingerprint and its compressed text form.
    pub fn finish(mut self) -> (Vec<u32>, String) {
        self.fp.finish();
        let raw = self.fp.fingerprint().to_vec();
        let text = encode(&self.config, &raw);
        (raw, text)
    }
}

pub fn encode(config: &Configuration, raw: &[u32]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(FingerprintCompressor::from(config).compress(raw))
}

/// The share of bits two raw fingerprints differ in (over the shorter one):
/// the same recording stays well under 0.1, different ones sit near 0.5.
pub fn bit_error(a: &[u32], b: &[u32]) -> f64 {
    let n = a.len().min(b.len());
    if n == 0 {
        return 1.0;
    }
    let bits: u32 = a.iter().zip(b).take(n).map(|(x, y)| (x ^ y).count_ones()).sum();
    bits as f64 / (32 * n) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, secs: u32, f: f32) -> Vec<i16> {
        (0..rate * secs * 2)
            .map(|i| {
                let t = (i / 2) as f32 / rate as f32;
                let env = 0.5 + 0.5 * (t * 1.3).sin();
                ((f * t * std::f32::consts::TAU).sin() * env * 12000.0 + (f * 2.71 * t * std::f32::consts::TAU).sin() * 6000.0) as i16
            })
            .collect()
    }

    #[test]
    fn the_same_sound_prints_alike_and_another_does_not() {
        let mut a = Print::new(44100, 2).unwrap();
        a.feed(&tone(44100, 30, 440.0));
        let (ra, ta) = a.finish();
        let mut b = Print::new(48000, 2).unwrap();
        b.feed(&tone(48000, 30, 440.0));
        let (rb, _) = b.finish();
        let mut c = Print::new(44100, 2).unwrap();
        c.feed(&tone(44100, 30, 97.0));
        let (rc, _) = c.finish();
        assert!(!ta.is_empty() && ta.starts_with("AQ"), "{ta}");
        assert!(bit_error(&ra, &rb) < 0.15, "{}", bit_error(&ra, &rb));
        assert!(bit_error(&ra, &rc) > 0.2, "{}", bit_error(&ra, &rc));
    }

    #[test]
    fn it_stops_wanting_sound_after_120_s() {
        let mut p = Print::new(11025, 1).unwrap();
        assert!(p.feed(&vec![0i16; 119 * 11025]));
        assert!(!p.feed(&vec![0i16; 5 * 11025]));
    }
}
