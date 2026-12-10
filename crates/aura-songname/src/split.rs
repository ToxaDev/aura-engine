//! A cleaned line read as artist and title: by a separator, by quotes, by
//! "Title by Artist", by a page title's known shape (Spotify, Яндекс Музыка,
//! Shazam), and, the strongest hint, by the artists the library already has.

use crate::clean::{names, tidy, FEAT_TAIL};
use crate::fold::fold;
use crate::Hints;
use regex::Regex;
use std::sync::LazyLock;

/// How the split was found; each says how sure it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize), serde(rename_all = "camelCase"))]
pub enum Method {
    /// A page title or share text of a known service.
    Template,
    /// An artist the library has, found in the line.
    Library,
    /// "Artist - Title".
    Separator,
    /// `Artist "Title"`.
    Quotes,
    /// "Title by Artist".
    By,
    /// Only a title: no artist in the line.
    TitleOnly,
    /// A music catalog named the song (`resolve`).
    Catalog,
}

pub(crate) struct Split {
    pub artist: Option<String>,
    pub title: String,
    pub featuring: Vec<String>,
    pub method: Method,
}

fn re(s: &str) -> Regex {
    Regex::new(s).expect("pattern")
}

/// Page titles and share texts: (pattern, artist group, title group).
static TEMPLATES: LazyLock<Vec<(Regex, usize, usize)>> = LazyLock::new(|| {
    vec![
        // "Blinding Lights - song and lyrics by The Weeknd | Spotify"
        (re(r"(?i)^(.+?) - song(?: and lyrics)? by (.+?)(?: \| Spotify)?$"), 2, 1),
        // "I used Shazam to discover Blinding Lights by The Weeknd."
        (re(r"(?i)^(?:i used shazam to discover|i found|check out|listen to|слушай|я нашел(?:\(ла\))?|я нашла)\s+(.+?) by (.+?)(?:\s+on shazam| on spotify| on apple music)?[.!]?$"), 2, 1),
        // "Blinding Lights by The Weeknd on Apple Music"
        (re(r"(?i)^(.+?) by (.+?) on (?:apple music|spotify|deezer|tidal|soundcloud|youtube music)$"), 2, 1),
        // "Плакала — KAZKA. Слушать онлайн на Яндекс Музыке"
        (re(r"(?i)^(.+?) - (.+?)\.? (?:Слушать|Listen)\b.*(?:Яндекс|Yandex).*$"), 2, 1),
        // "KAZKA - Плакала - YouTube Music" (the site taken off; the rest is read as usual)
    ]
});

/// A page title or share text of a known service: (artist, title), raw.
pub(crate) fn template(line: &str) -> Option<(String, String)> {
    TEMPLATES.iter().find_map(|(re, a, t)| re.captures(line.trim()).map(|m| (m[*a].to_string(), m[*t].to_string())))
}

/// " - " parts: artist, then title. Other separators normalized earlier.
pub(crate) fn split(text: &str, hints: &Hints) -> Split {
    let text = text.trim();

    let parts: Vec<&str> = text.split(" - ").map(str::trim).filter(|p| !p.is_empty()).collect();

    // The library's artists: one part is one of them.
    if !hints.is_empty() && parts.len() >= 2 {
        if let Some(i) = parts.iter().position(|p| hints.knows(p) || hints.knows(&strip_feat(p).0)) {
            let title: Vec<&str> = parts.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, p)| *p).collect();
            return finish(Some(parts[i].to_string()), title.join(" - "), Method::Library);
        }
    }
    // ... or the line starts or ends with one, no separator ("Pink Floyd Time").
    if !hints.is_empty() && parts.len() == 1 {
        if let Some((artist, rest)) = hints.prefix(text).or_else(|| hints.suffix(text)) {
            if !rest.trim().is_empty() {
                return finish(Some(artist), rest, Method::Library);
            }
        }
    }

    // `"Yesterday" - The Beatles`: the quoted half is the title.
    if parts.len() == 2 {
        static WHOLE: LazyLock<Regex> = LazyLock::new(|| re(r#"^["«“„'][^"»”“']+["»”“']$"#));
        if WHOLE.is_match(parts[0]) && !WHOLE.is_match(parts[1]) {
            return finish(Some(parts[1].to_string()), parts[0].to_string(), Method::Quotes);
        }
    }

    if parts.len() >= 2 {
        // "Artist - Album - Title": the middle goes only when it is a number.
        let artist = parts[0].to_string();
        let last = parts.len() - 1;
        let title = parts[1..]
            .iter()
            .enumerate()
            .filter(|(i, p)| *i + 1 == last || !p.chars().all(|c| c.is_ascii_digit() || c == '.'))
            .map(|(_, p)| *p)
            .collect::<Vec<_>>()
            .join(" - ");
        return finish(Some(artist), title, Method::Separator);
    }

    // `Кино "Группа крови"`, `Кино «Группа крови»`, `"Song" by Artist`.
    static QUOTED: LazyLock<Regex> = LazyLock::new(|| re(r#"^(.*?)\s*(?:["«“„]([^"»”“]+)["»”“]|(?:^|\s)'([^'\s][^']*[^'\s])'(?:\s|$))\s*(.*)$"#));
    // Words that only say what follows is a song.
    static FILLER: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^(?:песня|песню|трек|композиция|song|track|the song|сингл|single)$"));
    if let Some(m) = QUOTED.captures(text) {
        let title = m.get(2).or(m.get(3)).map_or("", |g| g.as_str()).trim();
        let (before, after) = (m[1].trim(), m[4].trim());
        let before = if FILLER.is_match(before) { "" } else { before };
        if before.is_empty() && !after.is_empty() && !after.starts_with('(') && !after.to_lowercase().starts_with("by ") && after.split_whitespace().count() <= 4 {
            return finish(Some(after.to_string()), title.to_string(), Method::Quotes);
        }
        static BY: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^(?:by|от|-)\s+(.+)$"));
        if before.is_empty() {
            if let Some(b) = BY.captures(after) {
                return finish(Some(b[1].to_string()), title.to_string(), Method::Quotes);
            }
            if after.is_empty() {
                return finish(None, title.to_string(), Method::TitleOnly);
            }
        } else if after.is_empty() || after.starts_with('(') {
            return finish(Some(before.trim_end_matches([':', '-', ',']).to_string()), format!("{title} {after}"), Method::Quotes);
        }
    }

    // "Title by Artist": the last " by ", when the artist side is short.
    static BY: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^(.+) by (.+)$"));
    if let Some(m) = BY.captures(text) {
        let artist = m[2].trim();
        // "Stand by Me", "Killed by Death": a title's own "by" has a short word after it.
        if artist.split_whitespace().count() <= 4 && artist.chars().count() > 2 && !matches!(fold(artist).as_str(), "me" | "you" | "death" | "night" | "day" | "your side" | "my side") {
            return finish(Some(artist.to_string()), m[1].to_string(), Method::By);
        }
    }

    // "Artist: Title", "Artist — Title" written "Artist-Title" with no spaces
    // is left alone: "Jay-Z", "A-ha".
    static COLON: LazyLock<Regex> = LazyLock::new(|| re(r"^([^:]{2,40}):\s+(.{2,})$"));
    if let Some(m) = COLON.captures(text) {
        if m[1].split_whitespace().count() <= 4 {
            return finish(Some(m[1].to_string()), m[2].to_string(), Method::Separator);
        }
    }

    finish(None, text.to_string(), Method::TitleOnly)
}

/// "A feat. B" → ("A", ["B"]).
fn strip_feat(s: &str) -> (String, Vec<String>) {
    match FEAT_TAIL.captures(s) {
        Some(m) => {
            let who = m.get(1).or(m.get(2)).map_or("", |g| g.as_str());
            (s[..m.get(0).unwrap().start()].trim().to_string(), names(who))
        }
        None => (s.to_string(), Vec::new()),
    }
}

pub(crate) fn finish(artist: Option<String>, title: String, method: Method) -> Split {
    let mut featuring = Vec::new();
    let artist = artist.map(|a| {
        let (a, f) = strip_feat(&tidy(&a));
        featuring.extend(f);
        a
    });
    let (title, f) = strip_feat(&tidy(&title));
    featuring.extend(f);
    let artist = artist.filter(|a| !a.is_empty());
    Split { artist, title: tidy(&title), featuring, method }
}
