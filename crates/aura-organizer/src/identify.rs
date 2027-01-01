//! One file to a release: by the MusicBrainz id it already carries, else by
//! its sound (AcoustID), else by its tags or name (a search, never sure
//! enough to apply without a look).

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use crate::acoustid;
use crate::cache::Cache;
use crate::http::{paced_get, Http, Pace};
use serde_json::json;

use crate::matcher::Choice;
use crate::musicbrainz::{self as mb, Recording};
use crate::rules;

pub struct Services {
    pub http: Box<dyn Http>,
    pub ua: String,
    pub key: String,
    pub acoustid: Pace,
    pub musicbrainz: Pace,
    pub cache: Cache,
}

impl Services {
    pub fn new(http: Box<dyn Http>, version: &str, cache_dir: PathBuf) -> Services {
        Services {
            http,
            ua: crate::user_agent(version),
            key: acoustid::KEY.into(),
            acoustid: Pace::new(Duration::from_millis(340)),
            musicbrainz: Pace::new(Duration::from_millis(1050)),
            // MusicBrainz changes slowly; a month old answer is still good.
            cache: Cache::new(cache_dir, Duration::from_secs(30 * 24 * 3600)),
        }
    }

    fn get(&self, pace: &Pace, url: &str) -> Result<Vec<u8>, String> {
        if let Some(b) = self.cache.get(url) {
            return Ok(b);
        }
        let (status, body) = paced_get(self.http.as_ref(), pace, url, &self.ua)?;
        match status {
            200 => {
                let _ = self.cache.put(url, &body);
                Ok(body)
            }
            // AcoustID says why in its body.
            400 if url.starts_with(acoustid::BASE) => Ok(body),
            404 => Err("not found".into()),
            s => Err(format!("HTTP {s}")),
        }
    }

    pub fn recording(&self, id: &str) -> Result<Recording, String> {
        mb::parse_recording(&self.get(&self.musicbrainz, &mb::recording_url(id))?)
    }

    pub fn by_sound(&self, duration_s: f64, fingerprint: &str) -> Result<Vec<acoustid::Hit>, String> {
        let url = acoustid::lookup_url(&self.key, duration_s, fingerprint);
        // Kept like the rest (by the address's hash): a run that starts again
        // where the last one stopped asks nothing twice.
        if let Some(b) = self.cache.get(&url) {
            return acoustid::parse(&b);
        }
        let (status, body) = paced_get(self.http.as_ref(), &self.acoustid, &url, &self.ua)?;
        if status != 200 && status != 400 {
            return Err(format!("AcoustID: HTTP {status}"));
        }
        let hits = acoustid::parse(&body)?;
        if status == 200 {
            let _ = self.cache.put(&url, &body);
        }
        Ok(hits)
    }

    pub fn search(&self, artist: &str, title: &str) -> Result<Vec<Recording>, String> {
        mb::parse_search(&self.get(&self.musicbrainz, &mb::search_url(artist, title))?)
    }
}

/// What the engine knows of a file before the lookups.
#[derive(Clone, Debug, Default)]
pub struct Known {
    pub duration: Option<f64>,
    /// A MusicBrainz recording id from the tags (Picard, beets, an earlier pass).
    pub mb_recording: Option<String>,
    pub artist: String,
    pub title: String,
    pub stem: String,
    /// The fingerprint, if made (`fingerprint::Print`).
    pub fingerprint: Option<String>,
}

/// How a file was named.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Via {
    Tags,
    Sound,
    Search,
}

#[derive(serde::Deserialize)]
struct Hit {
    recording: String,
    sure: f64,
}

#[derive(serde::Deserialize)]
struct Found {
    id: String,
    sure: f64,
}

#[derive(serde::Deserialize)]
struct Terms {
    artist: String,
    title: String,
}

/// Recordings a file could be, with how sure each is by sound or tags. The
/// network calls happen here; which answers are worth a lookup and how sure
/// each is are the rules' (`rules/20-organizer.js`); `choose` then picks with
/// the folder's votes.
pub fn candidates(s: &Services, k: &Known) -> Result<(Via, Vec<(Recording, f64)>), String> {
    if let Some(id) = k.mb_recording.as_deref() {
        if let Some(sure) = rules::call::<Option<f64>>("organizer_tag_sure", json!(id)).flatten() {
            if let Ok(r) = s.recording(id) {
                return Ok((Via::Tags, vec![(r, sure)]));
            }
        }
    }
    if let (Some(fp), Some(d)) = (k.fingerprint.as_deref(), k.duration) {
        let hits = s.by_sound(d, fp)?;
        let list: Vec<_> = hits.iter().map(|h| json!({ "recording": h.recording, "score": h.score })).collect();
        let mut v = Vec::new();
        for h in rules::call::<Vec<Hit>>("organizer_sound_hits", json!(list)).unwrap_or_default() {
            if let Ok(r) = s.recording(&h.recording) {
                v.push((r, h.sure));
            }
        }
        if !v.is_empty() {
            return Ok((Via::Sound, v));
        }
    }
    let terms = json!({ "artist": k.artist, "title": k.title, "stem": k.stem });
    let Some(t) = rules::call::<Option<Terms>>("organizer_search_terms", terms).flatten() else {
        return Ok((Via::Search, vec![]));
    };
    let found = s.search(&t.artist, &t.title)?;
    let list: Vec<_> = found.iter().map(|r| json!({ "id": r.id, "score": r.score })).collect();
    let mut v = Vec::new();
    for f in rules::call::<Vec<Found>>("organizer_search_hits", json!(list)).unwrap_or_default() {
        if let Ok(full) = s.recording(&f.id) {
            v.push((full, f.sure));
        }
    }
    Ok((Via::Search, v))
}

/// The best choice over a file's candidate recordings.
pub fn choose(cands: &[(Recording, f64)], duration: Option<f64>, votes: &HashMap<String, f64>) -> Option<Choice> {
    rules::call::<Option<Choice>>("organizer_choose_best", json!({ "cands": cands, "duration": duration, "votes": votes })).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Fake {
        calls: Mutex<Vec<String>>,
    }
    impl Http for Fake {
        fn get(&self, url: &str, ua: &str) -> Result<(u16, Vec<u8>), String> {
            assert!(ua.starts_with("AuraEngine/"));
            self.calls.lock().unwrap().push(url.to_string());
            if url.starts_with(acoustid::BASE) {
                return Ok((200, br#"{"status":"ok","results":[{"id":"x","score":0.96,"recordings":[{"id":"833f00e1-781f-4edd-90e4-e52712618862"}]}]}"#.to_vec()));
            }
            if url.contains("833f00e1-781f-4edd-90e4-e52712618862") {
                return Ok((200, include_bytes!("../tests/fixtures/mb-get-lucky-album.json").to_vec()));
            }
            Ok((404, vec![]))
        }
    }

    fn services(tag: &str) -> Services {
        let dir = std::env::temp_dir().join(format!("aura-org-id-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = Services::new(Box::new(Fake { calls: Mutex::new(vec![]) }), "2.3.0", dir);
        s.acoustid = Pace::new(Duration::ZERO);
        s.musicbrainz = Pace::new(Duration::ZERO);
        s
    }

    #[test]
    fn by_sound_then_the_album() {
        let s = services("sound");
        let k = Known { duration: Some(369.4), fingerprint: Some("AQAB".into()), stem: "get lucky".into(), ..Default::default() };
        let (via, c) = candidates(&s, &k).unwrap();
        assert_eq!(via, Via::Sound);
        let ch = choose(&c, k.duration, &HashMap::new()).unwrap();
        assert_eq!(ch.album, "Random Access Memories");
        assert!(ch.confidence > 0.9);
        // The recording is cached: a second pass asks MusicBrainz nothing.
        let (_, _) = candidates(&s, &k).unwrap();
        // (The fake counts its calls only through the boxed trait object; the cache file is the proof.)
        assert!(s.cache.get(&mb::recording_url("833f00e1-781f-4edd-90e4-e52712618862")).is_some());
    }

    #[test]
    fn by_the_id_in_the_tags() {
        let s = services("tags");
        let k = Known { duration: Some(369.0), mb_recording: Some("833f00e1-781f-4edd-90e4-e52712618862".into()), ..Default::default() };
        let (via, c) = candidates(&s, &k).unwrap();
        assert_eq!(via, Via::Tags);
        assert_eq!(c.len(), 1);
    }

    #[test]
    fn nothing_to_go_by() {
        let s = services("none");
        let k = Known { duration: Some(30.0), stem: "track03".into(), title: "Track 03".into(), ..Default::default() };
        let (via, c) = candidates(&s, &k).unwrap();
        assert_eq!(via, Via::Search);
        assert!(c.is_empty());
    }
}
