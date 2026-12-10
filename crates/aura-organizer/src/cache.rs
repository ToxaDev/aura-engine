//! Answers kept on disk, one file per address: a second pass over the same
//! music, a resumed scan or an undo asks the network nothing.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub struct Cache {
    dir: PathBuf,
    max_age: Duration,
}

/// FNV-1a 64, hex: a short stable name for an address.
pub fn key(s: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

impl Cache {
    pub fn new(dir: impl Into<PathBuf>, max_age: Duration) -> Cache {
        Cache { dir: dir.into(), max_age }
    }
    fn file(&self, url: &str) -> PathBuf {
        let k = key(url);
        self.dir.join(&k[..2]).join(format!("{k}.json"))
    }
    pub fn get(&self, url: &str) -> Option<Vec<u8>> {
        let f = self.file(url);
        let meta = std::fs::metadata(&f).ok()?;
        let age = meta.modified().ok().and_then(|m| SystemTime::now().duration_since(m).ok()).unwrap_or_default();
        if age > self.max_age {
            return None;
        }
        std::fs::read(f).ok()
    }
    /// Written whole or not at all (a temporary beside it, then renamed).
    pub fn put(&self, url: &str, body: &[u8]) -> Result<(), String> {
        let f = self.file(url);
        let dir = f.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let tmp = f.with_extension("tmp");
        std::fs::write(&tmp, body).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &f).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_and_found_again() {
        let d = std::env::temp_dir().join(format!("aura-org-cache-{}", std::process::id()));
        let c = Cache::new(&d, Duration::from_secs(3600));
        assert!(c.get("https://x/1").is_none());
        c.put("https://x/1", b"{\"a\":1}").unwrap();
        assert_eq!(c.get("https://x/1").unwrap(), b"{\"a\":1}");
        assert!(c.get("https://x/2").is_none());
        let old = Cache::new(&d, Duration::ZERO);
        std::thread::sleep(Duration::from_millis(20));
        assert!(old.get("https://x/1").is_none());
        let _ = std::fs::remove_dir_all(d);
        assert_ne!(key("a"), key("b"));
    }
}
