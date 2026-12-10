//! Paths being written right now: a track coming into the library (Soulseek,
//! a music server), the downloads folder while a download runs. The
//! Organizer leaves them alone until the writing ends: it does not count such
//! a folder as left empty, does not offer it for the Recycle Bin, does not
//! move an album that is still arriving, and does not remove the folder a
//! track is about to be copied into.
//!
//! A writer holds its paths with [`hold`] for as long as it writes; the
//! guard lets go when dropped. Two more safeguards need no writer: a file
//! with an unfinished download's name (`.part`, `.crdownload`, …) counts as
//! music on its way, and a folder changed in the last [`FRESH_FOLDER`] is
//! not called empty yet.

use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

/// A folder changed this recently may still be filling (a download that has
/// made its folder and not yet its file): it is not called empty.
pub const FRESH_FOLDER: Duration = Duration::from_secs(10 * 60);

/// Endings of files still being written by a download.
const PARTIAL_EXT: &[&str] = &["part", "partial", "crdownload", "download", "incomplete", "tmp", "!qb", "aria2"];

static BUSY: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// A path as compared here: one separator, no trailing one; on Windows any case.
fn key(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = s.trim_end_matches('/').to_string();
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

/// While this lives, its paths are busy.
#[must_use = "the paths are busy only while the guard lives"]
pub struct Busy(Vec<String>);

impl Drop for Busy {
    fn drop(&mut self) {
        let mut all = BUSY.lock().unwrap_or_else(|e| e.into_inner());
        for k in &self.0 {
            if let Some(i) = all.iter().position(|x| x == k) {
                all.remove(i);
            }
        }
    }
}

/// Marks `paths` (files or folders) busy until the guard is dropped.
pub fn hold<I, P>(paths: I) -> Busy
where
    I: IntoIterator<Item = P>,
    P: AsRef<Path>,
{
    let keys: Vec<String> = paths.into_iter().map(|p| key(p.as_ref())).filter(|k| !k.is_empty()).collect();
    BUSY.lock().unwrap_or_else(|e| e.into_inner()).extend(keys.iter().cloned());
    Busy(keys)
}

/// Whether `p` is busy, is inside a busy folder, or holds a busy path.
pub fn touches(p: &Path) -> bool {
    let k = key(p);
    let all = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    all.iter().any(|b| b == &k || within(b, &k) || within(&k, b))
}

/// `inner` is below `outer`.
fn within(inner: &str, outer: &str) -> bool {
    inner.len() > outer.len() && inner.starts_with(outer) && inner.as_bytes()[outer.len()] == b'/'
}

/// A file still being written by a download, by its name.
pub fn is_partial(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| PARTIAL_EXT.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// Whether `dir` (or anything right in it) changed in the last [`FRESH_FOLDER`].
pub fn is_fresh(dir: &Path) -> bool {
    fresh_at(dir, SystemTime::now())
}

fn fresh_at(dir: &Path, now: SystemTime) -> bool {
    let young = |t: Option<SystemTime>| t.is_some_and(|t| now.duration_since(t).map_or(true, |age| age < FRESH_FOLDER));
    let Ok(meta) = std::fs::metadata(dir) else { return false };
    if young(meta.modified().ok()) || young(meta.created().ok()) {
        return true;
    }
    std::fs::read_dir(dir).is_ok_and(|rd| rd.flatten().any(|e| e.metadata().is_ok_and(|m| young(m.modified().ok()))))
}

/// Why the Organizer must leave `dir` alone now, if it must. `empty`: the
/// folder holds no file at all (then a fresh one may be a download's new
/// folder; a fresh one with files is judged as it is).
pub fn why_not_now(dir: &Path, empty: bool) -> Option<&'static str> {
    if touches(dir) {
        Some("a download is writing into it")
    } else if empty && is_fresh(dir) {
        Some("made a moment ago (a download may be about to fill it)")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_path_its_folders_and_its_insides_are_busy_until_let_go() {
        let base = std::env::temp_dir().join("aura-busy-test-1");
        let file = base.join("Artist").join("Album").join("01 - T.flac.part");
        {
            let _g = hold([&file]);
            assert!(touches(&file));
            assert!(touches(&base.join("Artist").join("Album")), "its folder");
            assert!(touches(&base.join("Artist")), "and the one above");
            assert!(!touches(&base.join("Other")));
            assert!(!touches(&base.join("Artist").join("Album 2")), "a name that only starts alike");
        }
        assert!(!touches(&file), "let go with the guard");
        let dir = base.join("Downloads");
        let _g = hold([&dir]);
        assert!(touches(&dir.join("peer").join("x.flac")), "inside a busy folder");
    }

    #[test]
    fn unfinished_downloads_by_their_names() {
        assert!(is_partial(Path::new("a/01 - T.flac.part")));
        assert!(is_partial(Path::new("a/x.CRDOWNLOAD")));
        assert!(!is_partial(Path::new("a/01 - T.flac")));
        assert!(!is_partial(Path::new("a/cover.jpg")));
    }

    #[test]
    fn a_folder_just_made_is_fresh_an_old_one_is_not() {
        let d = std::env::temp_dir().join(format!("aura-busy-fresh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert!(is_fresh(&d));
        assert!(why_not_now(&d, true).is_some());
        assert!(why_not_now(&d, false).is_none(), "fresh with files: judged as it is");
        assert!(!fresh_at(&d, SystemTime::now() + FRESH_FOLDER + Duration::from_secs(60)));
        let _ = std::fs::remove_dir_all(&d);
    }
}
