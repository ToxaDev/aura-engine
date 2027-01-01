//! AcoustID: a fingerprint and the file's length in, the recordings that sound
//! like it out (with how sure, 0..1). Three calls a second per user; the
//! application key is Aura Engine's own.

use serde::Deserialize;

pub const KEY: &str = "UwMvzmu6td";
pub const BASE: &str = "https://api.acoustid.org/v2/lookup";

pub fn lookup_url(key: &str, duration_s: f64, fingerprint: &str) -> String {
    format!(
        "{BASE}?client={key}&meta=recordings+compress&duration={}&fingerprint={fingerprint}&format=json",
        duration_s.round().max(1.0) as u64
    )
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub recording: String,
    pub score: f64,
    pub title: String,
    /// Seconds, when AcoustID knows it.
    pub duration: Option<f64>,
}

#[derive(Deserialize)]
struct Answer {
    status: String,
    #[serde(default)]
    results: Vec<Result_>,
    #[serde(default)]
    error: Option<Error>,
}
#[derive(Deserialize)]
struct Error {
    code: i64,
    message: String,
}
#[derive(Deserialize)]
struct Result_ {
    score: f64,
    #[serde(default)]
    recordings: Vec<Rec>,
}
#[derive(Deserialize)]
struct Rec {
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    duration: Option<f64>,
}

/// The recordings, best first, one entry per recording (its best score).
pub fn parse(body: &[u8]) -> Result<Vec<Hit>, String> {
    let a: Answer = serde_json::from_slice(body).map_err(|e| format!("AcoustID answer: {e}"))?;
    if a.status != "ok" {
        let e = a.error.map(|e| format!("{} ({})", e.message, e.code)).unwrap_or_else(|| a.status.clone());
        return Err(format!("AcoustID: {e}"));
    }
    let mut results = a.results;
    results.sort_by(|x, y| y.score.total_cmp(&x.score));
    let mut hits: Vec<Hit> = Vec::new();
    for r in results {
        for rec in r.recordings {
            match hits.iter_mut().find(|h| h.recording == rec.id) {
                Some(h) if h.score >= r.score => {}
                Some(h) => h.score = r.score,
                None => hits.push(Hit { recording: rec.id, score: r.score, title: rec.title, duration: rec.duration }),
            }
        }
    }
    hits.sort_by(|a, b| b.score.total_cmp(&a.score));
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_come_best_first_and_once() {
        let body = br#"{"status":"ok","results":[
            {"id":"a","score":0.62,"recordings":[{"id":"r2","title":"Get Lucky","duration":248}]},
            {"id":"b","score":0.97,"recordings":[{"id":"r1","title":"Get Lucky","duration":369},{"id":"r2"}]},
            {"id":"c","score":0.5}]}"#;
        let h = parse(body).unwrap();
        assert_eq!(h.len(), 2);
        assert_eq!((h[0].recording.as_str(), h[0].score), ("r1", 0.97));
        assert_eq!((h[1].recording.as_str(), h[1].score), ("r2", 0.97));
    }

    #[test]
    fn errors_say_why() {
        // As the service answers (checked 08.12.2026).
        let e = parse(br#"{"error": {"code": 4, "message": "invalid API key"}, "status": "error"}"#).unwrap_err();
        assert!(e.contains("invalid API key"), "{e}");
        assert_eq!(parse(br#"{"results": [], "status": "ok"}"#).unwrap(), vec![]);
        assert!(lookup_url(KEY, 368.6, "AQAB").contains("duration=369&fingerprint=AQAB"));
    }
}
