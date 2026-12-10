//! What years of downloads leave in names and tags: site names, bit rates,
//! "Track 01", underscores for spaces, a track number glued to the front.
//! Cleaned here without the network; what is left decides whether a file
//! needs a look.

/// Top-level domains that mark a site name ("zaycev.net", "www.mp3-site.ru").
const TLDS: [&str; 22] = [
    "ru", "com", "net", "org", "info", "me", "fm", "biz", "ws", "cc", "to", "tv", "su", "ua", "by", "kz", "io", "pro", "club", "online", "xyz", "site",
];
/// Words that only junk carries.
const WORDS: [&str; 14] = [
    "www", "http", "kbps", "kbit", "vbr", "cbr", "320k", "skachat", "скачать", "free download", "download", "mp3", "muzofon", "zaycev",
];

fn has_domain(s: &str) -> bool {
    let low = s.to_lowercase();
    low.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '[' | ']' | '{' | '}' | ',' | '|' | '/'))
        .any(|w| {
            let w = w.trim_matches(|c: char| !c.is_alphanumeric());
            match w.rsplit_once('.') {
                Some((name, tld)) => !name.is_empty() && name.chars().any(|c| c.is_alphabetic()) && TLDS.contains(&tld),
                None => false,
            }
        })
}

/// Junk inside a bracket, or a bare piece of text.
pub fn is_junk(s: &str) -> bool {
    let low = s.to_lowercase();
    has_domain(&low) || WORDS.iter().any(|w| low.contains(w)) || low.trim().trim_end_matches("kbps").trim().parse::<u32>().map_or(false, |n| matches!(n, 128 | 192 | 256 | 320))
}

/// The text without junk: bracketed site names and bit rates, a trailing
/// "- www.site.ru", underscores used for spaces, doubled spaces.
pub fn clean(s: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let close = match c {
            '(' => Some(')'),
            '[' => Some(']'),
            '{' => Some('}'),
            _ => None,
        };
        if let Some(close) = close {
            if let Some(j) = chars[i + 1..].iter().position(|&x| x == close) {
                let inner: String = chars[i + 1..i + 1 + j].iter().collect();
                if is_junk(&inner) {
                    i += j + 2;
                    continue;
                }
            }
        }
        out.push(c);
        i += 1;
    }
    // Underscores stand for spaces when the text has none of its own.
    if out.contains('_') && out.matches(' ').count() < out.matches('_').count() {
        out = out.replace('_', " ");
    }
    // A bare site name at either end, after a dash or alone.
    let parts: Vec<&str> = out.split(" - ").collect();
    let kept: Vec<&str> = parts.iter().copied().filter(|p| !is_junk(p) || parts.len() == 1).collect();
    let mut out = kept.join(" - ");
    let words: Vec<&str> = out.split_whitespace().collect();
    let words: Vec<&str> = words.into_iter().filter(|w| !has_domain(w)).collect();
    out = words.join(" ");
    out.trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '_' | ',' | '|')).to_string()
}

/// "Track 01", "Audio Track", "Unknown", digits: a title that says nothing.
pub fn is_placeholder(title: &str) -> bool {
    let t = title.trim().to_lowercase();
    if t.is_empty() || t.chars().all(|c| c.is_ascii_digit() || c.is_whitespace() || c == '-' || c == '.') {
        return true;
    }
    let stripped = t.trim_end_matches(|c: char| c.is_ascii_digit() || c.is_whitespace() || c == '#' || c == '.');
    matches!(stripped, "track" | "audio track" | "audiotrack" | "unknown" | "untitled" | "трек" | "дорожка" | "неизвестен" | "без названия" | "unknown title" | "new recording")
}

/// A file name's own guess: "(01. )Artist - Title" → (artist, title), the
/// number and junk taken off.
pub fn split_name(stem: &str) -> (Option<String>, String) {
    let s = clean(stem);
    // A leading track number: "01 ", "01. ", "01 - ", "1-01 ".
    let t = s.trim_start();
    let digits = t.find(|c: char| !(c.is_ascii_digit() || c == '-')).unwrap_or(t.len());
    let rest = if digits > 0 && digits <= 5 && t[..digits].chars().any(|c| c.is_ascii_digit()) {
        t[digits..].trim_start_matches(|c: char| matches!(c, '.' | ' ' | '-' | ')' | '_'))
    } else {
        t
    };
    match rest.split_once(" - ") {
        Some((a, b)) if !a.trim().is_empty() && !b.trim().is_empty() => (Some(a.trim().to_string()), b.trim().to_string()),
        _ => (None, rest.trim().to_string()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Problem {
    JunkInName,
    JunkInTags,
    NoTitle,
    NoArtist,
    NoAlbum,
    NoYear,
    NoCover,
}

/// What is wrong with a file before any lookup.
pub fn problems(stem: &str, title: &str, artist: &str, album: &str, year: &str, comment: &str, has_cover: bool) -> Vec<Problem> {
    let mut v = Vec::new();
    if clean(stem) != stem.trim() {
        v.push(Problem::JunkInName);
    }
    if [title, artist, album].iter().any(|t| clean(t) != t.trim()) || (!comment.is_empty() && is_junk(comment)) {
        v.push(Problem::JunkInTags);
    }
    if is_placeholder(title) {
        v.push(Problem::NoTitle);
    }
    if artist.trim().is_empty() || is_placeholder(artist) {
        v.push(Problem::NoArtist);
    }
    if album.trim().is_empty() {
        v.push(Problem::NoAlbum);
    }
    if year.trim().is_empty() {
        v.push(Problem::NoYear);
    }
    if !has_cover {
        v.push(Problem::NoCover);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_names_and_rates_go() {
        assert_eq!(clean("01_coldplay_-_viva_la_vida_(zaycev.net)"), "01 coldplay - viva la vida");
        assert_eq!(clean("Nothing Else Matters [320kbps]"), "Nothing Else Matters");
        assert_eq!(clean("Metallica - Nothing Else Matters - www.mp3-site.ru"), "Metallica - Nothing Else Matters");
        assert_eq!(clean("Song (muzofon.com) [VBR]"), "Song");
    }

    #[test]
    fn real_titles_stay() {
        for t in ["Get Lucky (radio edit)", "Time", "Группа крови", "Mr. Brightside", "Ain't No Sunshine (Live)", "1979", "St. Elsewhere", "Heroes [2017 Remaster]", "AC/DC - T.N.T."] {
            assert_eq!(clean(t), t, "{t}");
        }
    }

    #[test]
    fn placeholders() {
        assert!(is_placeholder("Track 01"));
        assert!(is_placeholder("Дорожка 7"));
        assert!(is_placeholder("03"));
        assert!(is_placeholder(""));
        assert!(!is_placeholder("Time"));
        assert!(!is_placeholder("1979 Remastered"));
    }

    #[test]
    fn names_give_artist_and_title() {
        assert_eq!(split_name("01 - Pink Floyd - Time"), (Some("Pink Floyd".into()), "Time".into()));
        assert_eq!(split_name("kino_-_gruppa_krovi"), (Some("kino".into()), "gruppa krovi".into()));
        assert_eq!(split_name("track03"), (None, "track03".into()));
        assert_eq!(split_name("1-05 Money"), (None, "Money".into()));
    }

    #[test]
    fn problems_are_named() {
        let p = problems("01_coldplay_-_viva_la_vida_(zaycev.net)", "Track 01", "", "", "", "Downloaded from www.mp3-site.ru", false);
        assert!(p.contains(&Problem::JunkInName));
        assert!(p.contains(&Problem::JunkInTags));
        assert!(p.contains(&Problem::NoTitle));
        assert!(p.contains(&Problem::NoCover));
        assert!(problems("08. Get Lucky", "Get Lucky", "Daft Punk", "Random Access Memories", "2013", "", true).is_empty());
    }
}
