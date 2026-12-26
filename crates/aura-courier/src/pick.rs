//! Which file of a search to download: does it match the asked track, how
//! good is its sound, how soon will its peer send it.
//!
//! Pure functions over the search answers, so all of it is tested without a
//! server.

use crate::dto::{SearchFile, SearchResponse};
use crate::{Codec, Quality, QualityPolicy};

/// One file that matched, with everything the choice is made on.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    /// The peer that has it.
    pub username: String,
    /// The peer's full path (what the download asks for).
    pub filename: String,
    pub size: u64,
    pub quality: Quality,
    /// Seconds, when the peer told.
    pub duration_secs: Option<u32>,
    pub peer: PeerInfo,
    /// 0..=1: the share of the file's own name made of asked words (the rest
    /// is noise such as "remastered" or "live").
    pub match_score: f32,
}

/// How quickly a peer is likely to start sending.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerInfo {
    pub has_free_slot: bool,
    pub queue_length: i64,
    /// Bytes per second.
    pub upload_speed: i64,
}

/// Words that mean another version of a song; a file whose name has one of
/// them, when the query does not, goes behind the others.
const OTHER_VERSION: &[&str] = &[
    "remix", "rmx", "live", "karaoke", "instrumental", "acapella", "acappella", "cover", "bootleg",
    "mashup", "rework", "nightcore", "slowed", "sped", "minus", "минус", "ремикс", "караоке", "концерт",
];

/// A file shorter than this is a preview or a jingle, not the track.
const MIN_DURATION_SECS: u32 = 30;

/// A peer's queue of at most this many files counts as short…
pub const SHORT_QUEUE: i64 = 10;
/// …and of more than this many as long: such peers go behind the others of a class.
pub const LONG_QUEUE: i64 = 50;
/// A peer reporting an upload speed below this (bytes/s) goes behind the faster ones.
pub const SLOW_PEER_BPS: i64 = 50 * 1024;

/// 0 empty queue, 1 short, 2 middling, 3 long.
fn queue_bucket(queue_length: i64) -> u8 {
    match queue_length.max(0) {
        0 => 0,
        q if q <= SHORT_QUEUE => 1,
        q if q <= LONG_QUEUE => 2,
        _ => 3,
    }
}

impl PeerInfo {
    /// How soon and fast this peer is likely to send, smaller first: a free
    /// slot, then the queue's length class, then a line that is not slow.
    /// (A peer that never measured its speed reports 0: not counted as slow.)
    pub fn wait_key(&self) -> (bool, u8, bool) {
        (!self.has_free_slot, queue_bucket(self.queue_length), self.upload_speed > 0 && self.upload_speed < SLOW_PEER_BPS)
    }
}

/// The words of a text, lowercased; letters and digits of any script, `ё` as `е`.
pub(crate) fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            for low in ch.to_lowercase() {
                cur.push(if low == 'ё' { 'е' } else { low });
            }
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The words of a query, as [`words`], but a word written with a leading `*`
/// keeps it: Soulseek's wildcard, "any start" (`*eatles` for an artist the
/// server will not search for by name).
pub(crate) fn query_words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut star = false;
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            for low in ch.to_lowercase() {
                cur.push(if low == 'ё' { 'е' } else { low });
            }
        } else {
            if !cur.is_empty() {
                out.push(if star { format!("*{cur}") } else { std::mem::take(&mut cur) });
                cur.clear();
            }
            star = ch == '*';
        }
    }
    if !cur.is_empty() {
        out.push(if star { format!("*{cur}") } else { cur });
    }
    out
}

/// Whether the asked word `q` is among the path's words (`*x`: a word ending in `x`).
fn in_path(q: &str, path_words: &[String]) -> bool {
    match q.strip_prefix('*') {
        Some(end) => path_words.iter().any(|w| w.len() > end.len() && w.ends_with(end)),
        None => path_words.iter().any(|w| w == q),
    }
}

/// Size and rate units a number in a folder name carries ("Music (16 TB)",
/// "24bit 96 kHz"): not words of a title or a name, so an asked short word
/// such as an artist's initials is not found in them.
const UNITS: &[&str] = &["tb", "gb", "mb", "kb", "khz", "hz", "kbps", "bit"];

/// The path's words with the unit after a number left out (see [`UNITS`]).
fn path_words_of(path: &str) -> Vec<String> {
    let all = words(path);
    let mut out = Vec::with_capacity(all.len());
    for (i, w) in all.iter().enumerate() {
        let after_number = i > 0 && all[i - 1].chars().all(|c| c.is_ascii_digit());
        if after_number && UNITS.contains(&w.as_str()) {
            continue;
        }
        out.push(w.clone());
    }
    out
}

/// The text slskd should search for: the query's words, once each, in order.
/// Soulseek matches words, and punctuation or "feat." variants only lose results.
pub(crate) fn search_text(query: &str) -> String {
    let mut seen: Vec<String> = Vec::new();
    for w in query_words(query) {
        if !seen.contains(&w) {
            seen.push(w);
        }
    }
    seen.join(" ")
}

/// The last segment of a peer's path (they use `\`, some `/`).
pub(crate) fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// The extension, lowercased, from the name (slskd's `extension` is often empty).
fn extension(file: &SearchFile) -> String {
    let from_name = file_name(&file.filename)
        .rsplit_once('.')
        .map(|(_, e)| e.to_lowercase())
        .unwrap_or_default();
    if !from_name.is_empty() {
        return from_name;
    }
    file.extension.clone().unwrap_or_default().trim_start_matches('.').to_lowercase()
}

/// What a file is, from its extension and what the peer said of it.
/// `None`: not audio.
pub(crate) fn quality_of(file: &SearchFile) -> Option<Quality> {
    let codec = match extension(file).as_str() {
        "flac" => Codec::Flac,
        "wav" | "wave" => Codec::Wav,
        "aif" | "aiff" | "aifc" => Codec::Aiff,
        "ape" => Codec::Ape,
        "wv" => Codec::WavPack,
        "alac" => Codec::Alac,
        "dsf" | "dff" => Codec::Dsd,
        "mp3" => Codec::Mp3,
        "m4a" | "aac" | "mp4" => Codec::Aac,
        "ogg" | "oga" => Codec::Vorbis,
        "opus" => Codec::Opus,
        "wma" => Codec::Wma,
        _ => return None,
    };
    // A peer that left out the bitrate still gives size and length.
    let bitrate_kbps = file.bit_rate.filter(|&b| b > 0).or_else(|| {
        let secs = file.length.filter(|&l| l > 0)?;
        Some((file.size.saturating_mul(8) / u64::from(secs) / 1000) as u32)
    });
    Some(Quality {
        codec,
        bit_depth: file.bit_depth.filter(|&b| b > 0),
        sample_rate: file.sample_rate.filter(|&s| s > 0),
        bitrate_kbps,
    })
}

/// How much of `name_words` the asked words cover, if every asked word is in
/// the path at all (`None` otherwise: the file is not this track).
fn match_score(query: &[String], path_words: &[String], name_words: &[String]) -> Option<f32> {
    if query.is_empty() || !query.iter().all(|q| in_path(q, path_words)) {
        return None;
    }
    // Track numbers and the extension are not noise.
    let meaningful: Vec<&String> = name_words
        .iter()
        .take(name_words.len().saturating_sub(1))
        .filter(|w| !w.chars().all(|c| c.is_ascii_digit()))
        .collect();
    if meaningful.is_empty() {
        return Some(0.5);
    }
    let asked = meaningful.iter().filter(|w| query.contains(w)).count();
    Some(asked as f32 / meaningful.len() as f32)
}

/// Whether the file's name says it is another version of the song than asked.
fn is_other_version(query: &[String], name_words: &[String]) -> bool {
    name_words.iter().any(|w| OTHER_VERSION.contains(&w.as_str()) && !query.contains(w))
}

/// Every file in `responses` that is the asked track and allowed by `policy`,
/// best first.
pub(crate) fn rank(query: &str, responses: &[SearchResponse], policy: &QualityPolicy) -> Vec<Candidate> {
    let q = query_words(query);
    let mut out: Vec<(Candidate, bool)> = Vec::new();
    for r in responses {
        let peer = PeerInfo {
            has_free_slot: r.has_free_upload_slot,
            queue_length: r.queue_length,
            upload_speed: r.upload_speed,
        };
        for f in &r.files {
            if f.is_locked || f.size == 0 {
                continue;
            }
            let Some(quality) = quality_of(f) else { continue };
            if !policy.allows(&quality) {
                continue;
            }
            if f.length.is_some_and(|l| l > 0 && l < MIN_DURATION_SECS) {
                continue;
            }
            let path_words = path_words_of(&f.filename);
            let name_words = words(file_name(&f.filename));
            let Some(match_score) = match_score(&q, &path_words, &name_words) else { continue };
            let other = is_other_version(&q, &name_words);
            out.push((
                Candidate {
                    username: r.username.clone(),
                    filename: f.filename.clone(),
                    size: f.size,
                    quality,
                    duration_secs: f.length.filter(|&l| l > 0),
                    peer: peer.clone(),
                    match_score,
                },
                other,
            ));
        }
    }
    out.sort_by(|(a, a_other), (b, b_other)| {
        // The asked version first; then the sound class (hi-res lossless,
        // lossless, good lossy, the rest); within a class a peer that sends
        // now (a free slot, a short queue, not a slow line) beats a slightly
        // better file behind a long queue; then the finer quality, the closer
        // name and the faster peer.
        a_other
            .cmp(b_other)
            .then(b.quality.tier(policy).cmp(&a.quality.tier(policy)))
            .then(a.peer.wait_key().cmp(&b.peer.wait_key()))
            .then(b.quality.score().cmp(&a.quality.score()))
            .then(b.match_score.total_cmp(&a.match_score))
            .then(a.peer.queue_length.cmp(&b.peer.queue_length))
            .then(b.peer.upload_speed.cmp(&a.peer.upload_speed))
    });
    // One copy of a file per peer is enough (a peer can share a folder twice).
    let mut seen: Vec<(String, String)> = Vec::new();
    out.into_iter()
        .map(|(c, _)| c)
        .filter(|c| {
            let key = (c.username.clone(), file_name(&c.filename).to_lowercase());
            if seen.contains(&key) {
                false
            } else {
                seen.push(key);
                true
            }
        })
        .collect()
}

// ---------------------------------------------------------------- albums

/// One peer's folder of an album: its tracks, ready to download.
#[derive(Debug, Clone, PartialEq)]
pub struct AlbumFolder {
    pub username: String,
    /// The peer's path of the folder (`@@abc\Music\Artist\Album`).
    pub folder: String,
    pub peer: PeerInfo,
    /// Its audio files the policy allows, in name order.
    pub files: Vec<Candidate>,
}

impl AlbumFolder {
    /// The sound class most of its files are in.
    pub fn tier(&self, policy: &QualityPolicy) -> u8 {
        let mut count = [0usize; 4];
        for f in &self.files {
            count[usize::from(f.quality.tier(policy).min(3))] += 1;
        }
        (0..4u8).rev().max_by_key(|&t| count[usize::from(t)]).unwrap_or(0)
    }

    /// The file of this folder that is the track `title`, if any: every word
    /// of the title (without "(Remastered)", "feat. …") is in the file's name;
    /// another version (remix, live…) only when the title asks for it.
    pub fn find_track(&self, title: &str) -> Option<Candidate> {
        let q = words(&title_core(title));
        if q.is_empty() {
            return None;
        }
        self.files
            .iter()
            .filter_map(|c| {
                let name_words = words(file_name(&c.filename));
                if !q.iter().all(|w| name_words.contains(w)) {
                    return None;
                }
                let score = match_score(&q, &name_words, &name_words)?;
                Some((is_other_version(&q, &name_words), score, c))
            })
            .min_by(|(ao, a_score, _), (bo, b_score, _)| ao.cmp(bo).then(b_score.total_cmp(a_score)))
            .map(|(_, score, c)| Candidate { match_score: score, ..c.clone() })
    }
}

/// A title without what is often added to it: bracketed notes ("(Remastered
/// 2011)", "[Live]") and the featured artists ("feat. X", "ft. X").
pub(crate) fn title_core(title: &str) -> String {
    let mut out = String::new();
    let mut depth = 0usize;
    for ch in title.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    // The markers are ASCII, so a byte match is a char boundary.
    let cut = [" feat.", " feat ", " ft.", " ft ", " featuring "]
        .iter()
        .filter_map(|m| out.as_bytes().windows(m.len()).position(|w| w.eq_ignore_ascii_case(m.as_bytes())))
        .min();
    match cut {
        Some(i) => out[..i].trim().to_string(),
        None => out.trim().to_string(),
    }
}

/// The album's folders in `responses`, best first: every word of `album`
/// in the folder's path, `artist`'s words anywhere in the path. Order: the
/// album itself before a live or remix one, the sound class of most of its
/// files, a peer that sends soon (free slot, short queue, not slow), more
/// files, finer quality, a faster peer.
pub(crate) fn album_folders(artist: &str, album: &str, responses: &[SearchResponse], policy: &QualityPolicy) -> Vec<AlbumFolder> {
    let album_words = words(album);
    let artist_words = words(artist);
    if album_words.is_empty() {
        return Vec::new();
    }
    let mut folders: Vec<AlbumFolder> = Vec::new();
    for r in responses {
        let peer = PeerInfo { has_free_slot: r.has_free_upload_slot, queue_length: r.queue_length, upload_speed: r.upload_speed };
        for f in &r.files {
            if f.is_locked || f.size == 0 || f.length.is_some_and(|l| l > 0 && l < MIN_DURATION_SECS) {
                continue;
            }
            let Some(quality) = quality_of(f) else { continue };
            if !policy.allows(&quality) {
                continue;
            }
            let name = file_name(&f.filename);
            let folder = f.filename[..f.filename.len() - name.len()].trim_end_matches(['\\', '/']).to_string();
            let folder_words = words(&folder);
            if !album_words.iter().all(|w| folder_words.contains(w)) {
                continue;
            }
            let path_words = words(&f.filename);
            if !artist_words.iter().all(|w| path_words.contains(w)) {
                continue;
            }
            let c = Candidate {
                username: r.username.clone(),
                filename: f.filename.clone(),
                size: f.size,
                quality,
                duration_secs: f.length.filter(|&l| l > 0),
                peer: peer.clone(),
                match_score: 1.0,
            };
            match folders.iter_mut().find(|a| a.username == r.username && a.folder == folder) {
                Some(a) => a.files.push(c),
                None => folders.push(AlbumFolder { username: r.username.clone(), folder, peer: peer.clone(), files: vec![c] }),
            }
        }
    }
    let asked: Vec<String> = artist_words.into_iter().chain(album_words).collect();
    for a in &mut folders {
        a.files.sort_by(|x, y| x.filename.cmp(&y.filename));
    }
    let key = |a: &AlbumFolder| {
        let last = words(file_name(&a.folder));
        let best = a.files.iter().map(|c| c.quality.score()).max().unwrap_or(0);
        (
            is_other_version(&asked, &last),
            std::cmp::Reverse(a.tier(policy)),
            a.peer.wait_key(),
            std::cmp::Reverse(a.files.len()),
            std::cmp::Reverse(best),
            std::cmp::Reverse(a.peer.upload_speed),
        )
    };
    folders.sort_by(|a, b| key(a).cmp(&key(b)));
    folders
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, size: u64) -> SearchFile {
        SearchFile {
            filename: name.to_string(),
            size,
            extension: None,
            bit_rate: None,
            bit_depth: None,
            sample_rate: None,
            length: Some(240),
            is_locked: false,
        }
    }

    fn peer(user: &str, free: bool, queue: i64, files: Vec<SearchFile>) -> SearchResponse {
        SearchResponse {
            username: user.to_string(),
            files,
            has_free_upload_slot: free,
            queue_length: queue,
            upload_speed: 1_000_000,
        }
    }

    #[test]
    fn words_split_any_script_and_fold_yo() {
        assert_eq!(words("Ёлка — Прованс (feat. X)"), ["елка", "прованс", "feat", "x"]);
        assert_eq!(search_text("Daft Punk - Daft Punk!"), "daft punk");
    }

    #[test]
    fn file_name_takes_either_separator() {
        assert_eq!(file_name(r"@@a\Music\Daft Punk\01 One More Time.flac"), "01 One More Time.flac");
        assert_eq!(file_name("a/b/c.mp3"), "c.mp3");
    }

    #[test]
    fn hires_flac_beats_cd_flac_beats_mp3() {
        let mut hi = file(r"u\Daft Punk\Get Lucky.flac", 90_000_000);
        hi.bit_depth = Some(24);
        hi.sample_rate = Some(96_000);
        let mut cd = file(r"u\Daft Punk\Get Lucky.flac", 30_000_000);
        cd.bit_depth = Some(16);
        cd.sample_rate = Some(44_100);
        let mut mp3 = file(r"u\Daft Punk\Get Lucky.mp3", 9_000_000);
        mp3.bit_rate = Some(320);
        let r = vec![peer("mp3", true, 0, vec![mp3]), peer("cd", true, 0, vec![cd]), peer("hi", true, 0, vec![hi])];
        let got: Vec<_> = rank("Daft Punk Get Lucky", &r, &QualityPolicy::default()).into_iter().map(|c| c.username).collect();
        assert_eq!(got, ["hi", "cd", "mp3"]);
    }

    #[test]
    fn free_slot_wins_within_one_class() {
        let mut a = file(r"u\Artist\Song.flac", 30_000_000);
        a.bit_depth = Some(16);
        a.sample_rate = Some(48_000);
        let mut b = file(r"u\Artist\Song.flac", 30_000_000);
        b.bit_depth = Some(16);
        b.sample_rate = Some(44_100);
        let r = vec![peer("busy", false, 40, vec![a]), peer("free", true, 0, vec![b])];
        assert_eq!(rank("artist song", &r, &QualityPolicy::default())[0].username, "free");
    }

    #[test]
    fn initials_are_not_found_in_a_size_and_a_wildcard_finds_the_name() {
        let r = vec![
            peer("disk", true, 0, vec![file(r"@@d\Music (16 TB)\Other Band\Junk.flac", 30_000_000)]),
            peer("fan", true, 0, vec![file(r"@@f\The Beatles\McCartney\Junk.flac", 30_000_000)]),
        ];
        let users = |q: &str| rank(q, &r, &QualityPolicy::default()).into_iter().map(|c| c.username).collect::<Vec<_>>();
        // "TB": the artist's initials, not the "16 TB" of a disk's folder.
        assert!(users("tb junk").is_empty());
        // Soulseek's wildcard: "*eatles" is a word ending in "eatles".
        assert_eq!(users("*eatles junk"), ["fan"]);
        assert_eq!(search_text("*eatles Junk"), "*eatles junk");
        // The title searched alone, the artist's name required in the path.
        assert_eq!(users("junk beatles"), ["fan"]);
        assert!(users("*junk").is_empty(), "a wildcard is not the whole word");
    }

    #[test]
    fn needs_every_word_somewhere_in_the_path() {
        let r = vec![peer("p", true, 0, vec![file(r"u\Other\Song.flac", 1), file(r"u\Artist\Album\Song.flac", 1)])];
        let got = rank("artist song", &r, &QualityPolicy::default());
        assert_eq!(got.len(), 1);
        assert!(got[0].filename.contains("Artist"));
    }

    #[test]
    fn remix_goes_behind_unless_asked() {
        let r = vec![peer(
            "p",
            true,
            0,
            vec![file(r"u\A\Song (Remix).flac", 1), file(r"u\A\Song.mp3", 1)],
        )];
        assert!(rank("a song", &r, &QualityPolicy::default())[0].filename.ends_with("Song.mp3"));
        assert!(rank("a song remix", &r, &QualityPolicy::default())[0].filename.contains("Remix"));
    }

    #[test]
    fn skips_locked_short_and_non_audio() {
        let mut locked = file(r"u\A\Song.flac", 1);
        locked.is_locked = true;
        let mut short = file(r"u\A\Song.flac", 1);
        short.length = Some(10);
        let cover = file(r"u\A\Song.jpg", 1);
        let r = vec![peer("p", true, 0, vec![locked, short, cover])];
        assert!(rank("a song", &r, &QualityPolicy::default()).is_empty());
    }

    #[test]
    fn bitrate_from_size_and_length() {
        let f = file(r"u\A\Song.mp3", 9_600_000); // 240 s
        assert_eq!(quality_of(&f).unwrap().bitrate_kbps, Some(320));
    }

    #[test]
    fn lossless_only_drops_lossy() {
        let r = vec![peer("p", true, 0, vec![file(r"u\A\Song.mp3", 1)])];
        let policy = QualityPolicy { lossless_only: true, ..QualityPolicy::default() };
        assert!(rank("a song", &r, &policy).is_empty());
    }

    #[test]
    fn min_bitrate_drops_low_lossy() {
        let mut low = file(r"u\A\Song.mp3", 1);
        low.bit_rate = Some(128);
        let r = vec![peer("p", true, 0, vec![low])];
        let policy = QualityPolicy { min_lossy_kbps: 192, ..QualityPolicy::default() };
        assert!(rank("a song", &r, &policy).is_empty());
    }

    #[test]
    fn one_copy_per_peer() {
        let r = vec![peer("p", true, 0, vec![file(r"u\A\Song.flac", 1), file(r"u\Backup\A\Song.flac", 1)])];
        assert_eq!(rank("a song", &r, &QualityPolicy::default()).len(), 1);
    }

    fn album_peer(user: &str, free: bool, queue: i64, folder: &str, tracks: &[&str], ext: &str) -> SearchResponse {
        let files = tracks
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let mut f = file(&format!("{folder}\\{:02} {t}.{ext}", i + 1), 30_000_000);
                if ext == "flac" {
                    f.bit_depth = Some(16);
                    f.sample_rate = Some(44_100);
                } else {
                    f.bit_rate = Some(320);
                }
                f
            })
            .collect();
        peer(user, free, queue, files)
    }

    const RAM: &[&str] = &["Give Life Back to Music", "The Game of Love", "Giorgio by Moroder", "Get Lucky"];

    #[test]
    fn an_album_comes_from_one_folder_of_one_peer() {
        let r = vec![
            album_peer("mp3", true, 0, r"@@a\Music\Daft Punk\Random Access Memories", RAM, "mp3"),
            album_peer("busy", false, 300, r"@@b\Daft Punk\Random Access Memories (2013)", RAM, "flac"),
            album_peer("free", true, 0, r"@@c\Daft Punk - Random Access Memories", RAM, "flac"),
            album_peer("live", true, 0, r"@@d\Daft Punk\Random Access Memories Live", RAM, "flac"),
            // Another album that shares a word.
            album_peer("other", true, 0, r"@@e\Daft Punk\Discovery", &["Random Access"], "flac"),
        ];
        let got = album_folders("Daft Punk", "Random Access Memories", &r, &QualityPolicy::default());
        let users: Vec<_> = got.iter().map(|a| a.username.as_str()).collect();
        assert_eq!(users, ["free", "busy", "mp3", "live"]);
        assert_eq!(got[0].files.len(), 4);
        let t = got[0].find_track("Get Lucky (feat. Pharrell Williams)").unwrap();
        assert!(t.filename.ends_with("04 Get Lucky.flac"));
        assert!(got[0].find_track("Instant Crush").is_none());
    }

    #[test]
    fn a_track_in_a_folder_by_its_title() {
        let r = vec![album_peer("p", true, 0, r"@@a\A\Album", &["Song", "Song (Remix)", "Other Song Two"], "flac")];
        let a = &album_folders("A", "Album", &r, &QualityPolicy::default())[0];
        assert!(a.find_track("Song").unwrap().filename.ends_with("01 Song.flac"));
        assert!(a.find_track("Song - Remix").unwrap().filename.contains("Remix"));
        assert!(a.find_track("Song [Remastered 2011]").unwrap().filename.ends_with("01 Song.flac"));
        assert!(a.find_track("").is_none());
    }

    #[test]
    fn titles_lose_brackets_and_featured_artists() {
        assert_eq!(title_core("Get Lucky (feat. Pharrell Williams)"), "Get Lucky");
        assert_eq!(title_core("Song feat. X"), "Song");
        assert_eq!(title_core("Song ft. X [Live]"), "Song");
        assert_eq!(title_core("Lift"), "Lift");
    }

    #[test]
    fn a_long_queue_goes_behind_a_short_one_in_a_class() {
        let mut a = file(r"u\Artist\Song.flac", 30_000_000);
        a.bit_depth = Some(16);
        a.sample_rate = Some(48_000);
        let mut b = a.clone();
        b.sample_rate = Some(44_100);
        // Both busy; the better file behind 200 waiting goes after 3 waiting.
        let r = vec![peer("long", false, 200, vec![a]), peer("short", false, 3, vec![b])];
        assert_eq!(rank("artist song", &r, &QualityPolicy::default())[0].username, "short");
        assert_eq!(queue_bucket(0), 0);
        assert_eq!(queue_bucket(SHORT_QUEUE), 1);
        assert_eq!(queue_bucket(LONG_QUEUE + 1), 3);
    }
}
