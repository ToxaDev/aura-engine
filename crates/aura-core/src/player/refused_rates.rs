//! The output rates a device refused, remembered across sessions.
//!
//! A device that takes none of a family's rate (`family`: an AirPulse A100
//! refuses 176.4 kHz in exclusive mode) was found out again by the first
//! track of every session: the stream failed to open, and the track was
//! resampled and started again, ~1 s later. The refusals are kept per device
//! (its endpoint id) in `player-cache\refused-rates.json`; a new session on
//! the same device starts from them. An entry older than `MAX_AGE` is
//! forgotten, so a device whose formats changed (another driver, a firmware)
//! is asked again within a month; another device is another entry. The
//! default device (no id) is never remembered: it can be any device. A cache
//! file that cannot be read is an empty one: nothing fails for it.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// How long a refusal is believed.
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Entry {
    rates: Vec<u32>,
    /// When the last of them was refused (Unix seconds).
    at: u64,
}

pub struct Store {
    file: Option<PathBuf>,
    map: Mutex<Option<HashMap<String, Entry>>>,
}

fn now_s() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Store {
    pub fn new(file: Option<PathBuf>) -> Self {
        Store { file, map: Mutex::new(None) }
    }

    fn loaded(&self) -> std::sync::MutexGuard<'_, Option<HashMap<String, Entry>>> {
        let mut g = self.map.lock().unwrap_or_else(|e| e.into_inner());
        if g.is_none() {
            let m = self
                .file
                .as_ref()
                .and_then(|f| std::fs::read(f).ok())
                .and_then(|b| serde_json::from_slice::<HashMap<String, Entry>>(&b).ok())
                .unwrap_or_default();
            *g = Some(m);
        }
        g
    }

    /// The rates `device` refused within `MAX_AGE` of `now` (Unix seconds).
    pub fn get_at(&self, device: &str, now: u64) -> Vec<u32> {
        let g = self.loaded();
        g.as_ref()
            .and_then(|m| m.get(device))
            .filter(|e| now.saturating_sub(e.at) <= MAX_AGE.as_secs())
            .map(|e| e.rates.clone())
            .unwrap_or_default()
    }

    pub fn get(&self, device: &str) -> Vec<u32> {
        self.get_at(device, now_s())
    }

    /// `device` refused `rate` at `now`: kept with what it refused before
    /// (unless that has run out), and written.
    pub fn add_at(&self, device: &str, rate: u32, now: u64) {
        let mut g = self.loaded();
        let m = g.get_or_insert_with(HashMap::new);
        let e = m.entry(device.to_string()).or_default();
        if now.saturating_sub(e.at) > MAX_AGE.as_secs() {
            e.rates.clear();
        }
        if !e.rates.contains(&rate) {
            e.rates.push(rate);
        }
        e.at = now;
        if let Some(f) = &self.file {
            let _ = write_atomic(f, m);
        }
    }

    pub fn add(&self, device: &str, rate: u32) {
        self.add_at(device, rate, now_s())
    }
}

fn write_atomic(file: &std::path::Path, m: &HashMap<String, Entry>) -> std::io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(m).map_err(std::io::Error::other)?)?;
    std::fs::rename(&tmp, file)
}

/// The app's store, beside the player's other caches. Unit tests keep it in
/// memory only and never touch the user's folder.
pub fn global() -> &'static Store {
    static STORE: OnceLock<Store> = OnceLock::new();
    STORE.get_or_init(|| {
        let file = if cfg!(test) {
            None
        } else {
            Some(
                crate::app_dir::root()
                    .map(|d| d.join("player-cache"))
                    .unwrap_or_else(|| std::env::temp_dir().join("AuraEngine").join("player-cache"))
                    .join("refused-rates.json"),
            )
        };
        Store::new(file)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_file(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("aura-refused-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join("refused-rates.json")
    }

    #[test]
    fn a_refusal_survives_a_restart_for_its_device_only() {
        let f = tmp_file("restart");
        let s = Store::new(Some(f.clone()));
        s.add_at("dev-a", 176_400, 1_000);
        s.add_at("dev-a", 176_400, 1_000);
        let s2 = Store::new(Some(f.clone()));
        assert_eq!(s2.get_at("dev-a", 2_000), vec![176_400]);
        assert!(s2.get_at("dev-b", 2_000).is_empty(), "another device asks again");
        let _ = std::fs::remove_dir_all(f.parent().unwrap());
    }

    #[test]
    fn an_old_refusal_is_asked_again() {
        let s = Store::new(None);
        s.add_at("dev", 176_400, 1_000);
        let later = 1_000 + MAX_AGE.as_secs() + 1;
        assert!(s.get_at("dev", later).is_empty());
        s.add_at("dev", 352_800, later);
        assert_eq!(s.get_at("dev", later), vec![352_800], "the run-out one is not kept beside the new");
    }

    #[test]
    fn a_corrupt_file_is_an_empty_store() {
        let f = tmp_file("corrupt");
        std::fs::write(&f, b"{ not json").unwrap();
        let s = Store::new(Some(f.clone()));
        assert!(s.get_at("dev", 1).is_empty());
        s.add_at("dev", 176_400, 1);
        assert_eq!(Store::new(Some(f.clone())).get_at("dev", 2), vec![176_400]);
        let _ = std::fs::remove_dir_all(f.parent().unwrap());
    }
}
