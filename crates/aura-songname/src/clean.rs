//! The junk taken off a line before it is read as "artist - title": what the
//! web, file sharing and file names add to a song's name. Nothing here asks
//! the network.
//!
//! Each bracketed or tacked-on piece is sorted: junk (sites, "Official
//! Video", bit rates) goes; a featured artist, a version ("Live", "Remix"),
//! a remaster note and a year go into their own fields; anything else (a
//! title's own brackets, "(I Can't Get No) Satisfaction") stays.
//!
//! The lists of words gather our own cleaners (the organizer's junk.rs,
//! Discovery's cleanTerm and songKey) and the kinds of junk Web Scrobbler's
//! metadata-filter handles for YouTube and streaming titles (written anew
//! here, no code taken).

use regex::Regex;
use std::sync::LazyLock;

/// What came off, by kind. `text` is what is left to read.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Cleaned {
    pub text: String,
    pub featuring: Vec<String>,
    pub version: Vec<String>,
    pub remaster: Option<String>,
    pub year: Option<u32>,
    pub track: Option<u32>,
    pub dropped: Vec<String>,
}

/// What a piece of text (a bracket's inside, a tail after " - ") is.
#[derive(Debug, PartialEq)]
pub(crate) enum Kind {
    Junk,
    Feat(Vec<String>),
    Version(String),
    Remaster(String),
    Year(u32),
    Keep,
}

fn re(s: &str) -> Regex {
    Regex::new(s).expect("pattern")
}

/// Top-level domains that mark a site name (organizer's junk.rs, plus a few).
const TLDS: &str = "ru|com|net|org|info|me|fm|biz|ws|cc|to|tv|su|ua|by|kz|io|pro|club|online|xyz|site|uz|am|live|music|top|be";

static URL: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(?:https?://|www\.)\S+"));
static DOMAIN: LazyLock<Regex> =
    LazyLock::new(|| re(&format!(r"(?i)(?:^|[\s(\[{{|,])([\p{{L}}\p{{N}}][\p{{L}}\p{{N}}-]*\.(?:{TLDS}))(?:/\S*)?(?:$|[\s)\]}}|,])")));
static HASHTAG: LazyLock<Regex> = LazyLock::new(|| re(r"(?:^|\s)[#@][\p{L}_][\p{L}\p{N}_]*"));
static LONG_ID: LazyLock<Regex> = LazyLock::new(|| re(r"\b\d{5,}\b"));
static EXT: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\.(?:mp3|flac|m4a|aac|ogg|oga|opus|wav|wv|ape|dsf|dff|alac|aiff?|wma|mp4|webm|mkv|mka|tta)$"));
static FEAT_HEAD: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)^(?:feat\.?|ft\.?|featuring|with|при\s+уч(?:\.|астии)|уч\.|при\s+участии)\s+(.+)$"));
/// "Title feat. X" / "Artist ft. X", the credit to the end.
pub(crate) static FEAT_TAIL: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\s+(?:feat\.?|ft\.|featuring|при\s+уч(?:\.|астии))\s+(.+)$|\s+(?:feat|ft)\s+(\p{Lu}.*)$"));
static PROD: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^(?:prod(?:\.|uced)?(?:\s+by)?|произв\.?)\s"));
static PROD_TAIL: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\s+\(?(?:prod\.\s*|produced\s+|prod\s+)(?:by\s+)?[^()\[\]]*\)?$"));
static YEAR: LazyLock<Regex> = LazyLock::new(|| re(r"^\s*((?:19|20)\d{2})\s*$"));

/// Words that make a piece a version: another recording, kept apart.
static VERSION: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?ix)\b(?:
        live|remix(?:ed)?|rmx|mix|edit|re-?edit|extended|club|dub|acoustic|unplugged|instrumental|
        karaoke|cover|version|ver\.|demo|reprise|sped\s*up|speed\s*up|slowed|reverb|nightcore|bootleg|
        mash-?up|vip|rework|flip|orchestral|piano|a\s*cappella|acapella|sessions?|stripped|
        ремикс|ремейк|кавер|акустика|акустическая|акустическая\s+версия|live-версия|концерт|
        живое\s+исполнение|минус(?:овка)?|инструментал|версия|караоке|ускоренная|замедленная
    )\b")
});
/// A remaster's note: same recording, said again.
static REMASTER: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?ix)\b(?:remaster(?:ed)?|re-?master(?:ed)?|ремастер(?:инг)?|remastered\s+version|
        (?:19|20)\d{2}\s+(?:re)?mix|mono|stereo|deluxe|anniversary|expanded|bonus\s+track|digitally|
        hd\s+remaster|single\s+version|album\s+version|original\s+mix|original\s+version)\b")
});
/// What only junk says.
static JUNK: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?ix)(?:^|\b)(?:
        official|officiel|oficial|video|videoclip|clip|audio|lyrics?|lyric|visuali[sz]er|
        hd|hq|uhd|4k|8k|1080p?|720p?|480p|mv|m/v|pv|teaser|trailer|premiere|exclusive|explicit|clean|
        out\s+now|new\s+(?:song|single|track|hit)|full\s+(?:song|track|version\s+hd)|free\s+download|
        download|tiktok|shorts|bass\s*boost(?:ed)?|8d|\d{2,3}\s*(?:kbps|kbit(?:/s)?|kb/s)|kbps|kbit|vbr|cbr|320k?|256k?|192k?|128k?|flac|mp3|wav|
        skachat|besplatno|muzofon|zaycev|hitmo|klickaud|mp3party|soundcloud|youtube|vevo|upgrade|restored|remastered\s+in\s+4k|eurovision|евровидение|sanremo|
        клип|видео|видеоклип|премьера(?:\s+(?:клипа|песни|трека))?|текст(?:\s+песни)?|слова|караоке\s+онлайн|
        скачать|бесплатно|слушать(?:\s+онлайн)?|новинка|хит|хиты|лучшие\s+песни|аудио|official\s+music|
        ost|o\.s\.t\.?|soundtrack|саундтрек|из\s+(?:к/?ф|фильма|сериала)|from\s+the|from\s+[\x22\u{201C}«]|
        prod(?:\.|uced)?(?:\s+by)?|cover\s+art|album|альбом|ep|lp|single|сингл|\d{4}\s+hits?
    )(?:\b|$)")
});

/// A film or game the song is from: "(Inception OST)", "(From "Interstellar")".
static SOURCE: LazyLock<Regex> = LazyLock::new(|| {
    re(r#"(?ix)(?:^|\b)(?:ost|o\.s\.t\.?|soundtrack|саундтрек|из\s+(?:к/?ф|м/?ф|т/?с|фильма|сериала|мультфильма|игры)|from\s+(?:the\s+)?(?:["\u{201C}«]|motion\s+picture|film|movie|game|series|netflix))(?:\b|$)"#)
});

/// What a piece of text is (see `Kind`).
pub(crate) fn classify(inner: &str) -> Kind {
    let t = inner.trim().trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '|' | ':' | '~' | '*' | '/'));
    if t.is_empty() {
        return Kind::Junk;
    }
    if let Some(c) = YEAR.captures(t) {
        return Kind::Year(c[1].parse().unwrap_or(0));
    }
    if is_site(t) || PROD.is_match(t) {
        return Kind::Junk;
    }
    if let Some(c) = FEAT_HEAD.captures(t) {
        return Kind::Feat(names(&c[1]));
    }
    if SOURCE.is_match(t) {
        return Kind::Junk;
    }
    // "Official Remix" is a remix; "Original Mix" says nothing.
    if REMASTER.is_match(t) && !has_version(&REMASTER.replace_all(t, "")) {
        return Kind::Remaster(t.to_string());
    }
    if has_version(t) {
        // "Sped Up / TikTok Version" is sped up; a bare "Version" alone says nothing.
        let v = JUNK.replace_all(t, " ");
        let v = v.split_whitespace().collect::<Vec<_>>().join(" ");
        let v = v.trim_matches(|c: char| !c.is_alphanumeric() && c != ')' && c != '.').to_string();
        if !v.is_empty() && !matches!(v.to_lowercase().as_str(), "version" | "версия") {
            return Kind::Version(v);
        }
        return Kind::Junk;
    }
    if is_junk(t) {
        return Kind::Junk;
    }
    Kind::Keep
}

/// A version word other than a bare "Version" ("Long Version" has one).
fn has_version(t: &str) -> bool {
    VERSION.find_iter(t).any(|m| !matches!(m.as_str().to_lowercase().as_str(), "version" | "версия" | "ver."))
        || VERSION.is_match(t) && {
            let rest = VERSION.replace_all(t, " ");
            rest.chars().any(char::is_alphabetic) && !is_junk(&rest)
        }
}

/// Junk all through: every word of `t` is a junk word, a site, a year or a
/// number ("Official Music Video HD 2019", "320 kbps", "zaycev.net").
pub(crate) fn is_junk(t: &str) -> bool {
    let rest = JUNK.replace_all(t, " ");
    let rest = URL.replace_all(&rest, " ");
    let rest = DOMAIN.replace_all(&rest, " ");
    let left: Vec<&str> = rest
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !w.chars().all(|c| c.is_ascii_digit()))
        .filter(|w| !matches!(w.to_lowercase().as_str(), "and" | "the" | "of" | "in" | "with" | "by" | "и" | "в" | "на" | "с" | "x" | "full" | "new" | "version" | "music" | "song" | "track" | "песня" | "трек" | "музыка" | "official"))
        .collect();
    left.is_empty() && JUNK.is_match(t) || is_site(t)
}

fn is_site(t: &str) -> bool {
    let t = t.trim();
    URL.find(t).is_some_and(|m| m.start() == 0 && m.end() == t.len())
        || DOMAIN.captures(t).is_some_and(|c| c.get(1).is_some_and(|m| m.as_str().len() + 2 >= t.len()))
}

/// "A, B & C" → [A, B, C].
pub(crate) fn names(s: &str) -> Vec<String> {
    static SPLIT: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\s*(?:,|&|\band\b|\s+и\s+|\s+x\s+|\s+×\s+|/|;)\s*"));
    SPLIT.split(s.trim().trim_end_matches(['.', ')'])).map(str::trim).filter(|n| !n.is_empty()).map(str::to_string).collect()
}

/// Characters and spellings that only get in the way: zero widths, emoji,
/// typographic dashes and quotes, HTML entities, %20, underscores or dots
/// used for spaces, a file extension.
pub(crate) fn prep(s: &str) -> String {
    let mut s = s.to_string();
    if s.contains('%') && s.contains("%20") {
        s = percent_decode(&s);
    }
    for (e, c) in [("&amp;", "&"), ("&quot;", "\""), ("&#39;", "'"), ("&#039;", "'"), ("&apos;", "'"), ("&lt;", "<"), ("&gt;", ">"), ("&nbsp;", " ")] {
        s = s.replace(e, c);
    }
    let s = EXT.replace(s.trim(), "").into_owned();
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{FEFF}' | '\u{FE0E}' | '\u{FE0F}' | '\u{20E3}' => {}
            '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{3000}' | '\t' | '\n' | '\r' => out.push(' '),
            '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' | '\u{2015}' | '\u{2212}' | '\u{FE58}' | '\u{FE63}' | '\u{FF0D}' => out.push('-'),
            '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{2032}' | '\u{00B4}' | '`' => out.push('\''),
            '\u{3010}' | '\u{300C}' | '\u{300E}' | '\u{FF08}' => out.push('['),
            '\u{3011}' | '\u{300D}' | '\u{300F}' | '\u{FF09}' => out.push(']'),
            '\u{FF5C}' | '¦' => out.push('|'),
            // Emoji, music notes, stars, arrows, boxes.
            '\u{1F000}'..='\u{1FAFF}' | '\u{2600}'..='\u{27BF}' | '\u{2B00}'..='\u{2BFF}' | '\u{2190}'..='\u{21FF}' | '\u{25A0}'..='\u{25FF}' | '\u{E000}'..='\u{F8FF}' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    // Underscores for spaces: "kino_-_gruppa_krovi", "Whip _ Nae Nae" (a
    // slash Windows does not allow in a file name).
    if out.contains('_') {
        out = out.replace(" _ ", " / ");
        if out.contains("_-_") || out.matches('_').count() >= out.matches(' ').count() {
            out = out.replace('_', " ");
        }
    }
    // Dots for spaces: "Pink.Floyd.-.Time" (no spaces at all, 3+ dots).
    if !out.contains(' ') && out.matches('.').count() >= 3 {
        out = out.replace('.', " ");
    }
    // A dash between spaces, however many: " -- ", " - - ".
    static DASHES: LazyLock<Regex> = LazyLock::new(|| re(r"\s+[-~]+(?:\s+-+)*\s+|\s+-{2,}|-{2,}\s+"));
    let out = DASHES.replace_all(&out, " - ");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = |c: u8| (c as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// Sites, hashtags, long IDs and junk words lying loose in the line.
fn loose_junk(s: &str, c: &mut Cleaned) -> String {
    let mut s = URL.replace_all(s, " ").into_owned();
    while let Some(m) = DOMAIN.captures(&s).and_then(|c| c.get(1)) {
        c.dropped.push(m.as_str().to_string());
        s.replace_range(m.range(), " ");
    }
    let s = HASHTAG.replace_all(&s, " ");
    let s = LONG_ID.replace_all(&s, " ");
    // Junk words standing loose at the ends: "... Official Video HD", "скачать бесплатно ...".
    static LOOSE: LazyLock<Regex> = LazyLock::new(|| {
        re(r"(?ix)\b(?:скачать(?:\s+бесплатно)?(?:\s+mp3)?|бесплатно|слушать\s+онлайн|текст\s+песни|free\s+download|
            \d{3}\s*kbps|kbps|\bmp3\b|official\s+(?:music\s+)?(?:video|audio|clip|lyric\s+video|visuali[sz]er)|
            lyric\s+video|lyrics\s+video|music\s+video|audio\s+officiel|клип\s+\d{4}|премьера\s+(?:клипа|песни|трека)|
            новинка\s+\d{4}|хит\s+\d{4})\b")
    });
    LOOSE.replace_all(&s, " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

fn take(kind: Kind, piece: &str, c: &mut Cleaned) -> bool {
    match kind {
        Kind::Junk => c.dropped.push(piece.trim().to_string()),
        Kind::Feat(n) => c.featuring.extend(n),
        Kind::Version(v) => c.version.push(v),
        Kind::Remaster(r) => c.remaster = Some(r),
        Kind::Year(y) => c.year = Some(y),
        Kind::Keep => return false,
    }
    true
}

/// Brackets sorted: what is not the title's own goes to its field. An
/// unclosed bracket at the end (a cut file name) is read the same.
fn brackets(s: &str, c: &mut Cleaned) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let close = match chars[i] {
            '(' => Some(')'),
            '[' => Some(']'),
            '{' => Some('}'),
            '*' => Some('*'),
            _ => None,
        };
        if let Some(close) = close {
            let end = chars[i + 1..].iter().position(|&x| x == close).map(|j| i + 1 + j);
            let inner: String = chars[i + 1..end.unwrap_or(chars.len())].iter().collect();
            // An unclosed bracket only if it runs to the end and is not the title's own.
            if end.is_some() || !inner.contains(['(', '[']) {
                // "*OFFICIAL ANTHEM*" is decoration; "(Кино - Группа крови)" the name again.
                let kind = match classify(&inner) {
                    Kind::Keep if close == '*' || inner.contains(" - ") => Kind::Junk,
                    k => k,
                };
                let keep = matches!(kind, Kind::Keep);
                if !keep || end.is_none() && is_junk(&inner) {
                    take(kind, &inner, c);
                    i = end.map_or(chars.len(), |e| e + 1);
                    out.push(' ');
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ").replace("( ", "(").replace(" )", ")")
}

/// A leading track number ("01 ", "03. ", "2-09. ", "A1. ") or year
/// ("2026 - "). A bare number before a word stays when it is not padded:
/// "99 Luftballons", "1979".
fn leading_number(s: &str, c: &mut Cleaned) -> String {
    static TRACK: LazyLock<Regex> = LazyLock::new(|| {
        re(r"^(?:(?:\d{1,2}-)?(\d{1,3})\s*(?:[.)]\s*-?|\s+-|_)\s*|(?:\d-)?(0\d)\s+|(?:\d-)(\d{2})\s+|[A-D](\d{1,2})[.)]\s*)(\S)")
    });
    static LEAD_YEAR: LazyLock<Regex> = LazyLock::new(|| re(r"^((?:19|20)\d{2})\s*(?:-|\.)\s+(\S)"));
    let mut s = s.trim().to_string();
    if let Some(m) = LEAD_YEAR.captures(&s) {
        c.year = c.year.or(m[1].parse().ok());
        let at = m.get(2).map_or(0, |g| g.start());
        s = s[at..].to_string();
    }
    if let Some(m) = TRACK.captures(&s) {
        let n = m.get(1).or(m.get(2)).or(m.get(3)).or(m.get(4)).and_then(|g| g.as_str().parse().ok());
        // "1. " is a track; "1979. " is not (the year rule took it).
        if n.is_some() {
            c.track = n;
            let at = m.get(5).map_or(0, |g| g.start());
            s = s[at..].to_string();
        }
    }
    s
}

/// Pieces after " - " or " | " that are junk, a version, a remaster or a
/// featured artist: "Song - Remastered 2011", "Artist - Song | Official Video",
/// "Song - Live at Wembley". A piece that is a plain name stays.
fn tails(s: &str, c: &mut Cleaned) -> String {
    // " | ", " // ", " • ": what follows is about the video, not the song,
    // unless it is the only other piece and says something ("Kazka | Плакала").
    static BAR: LazyLock<Regex> = LazyLock::new(|| re(r"\s*(?:\||//|•|·|\\\\)\s*"));
    let mut parts: Vec<String> = BAR.split(s).map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
    let mut head = if parts.is_empty() { String::new() } else { parts.remove(0) };
    let mut kept_bar = None;
    for p in parts {
        let kind = classify(&p);
        if matches!(kind, Kind::Keep) {
            if kept_bar.is_none() && !head.contains(" - ") {
                kept_bar = Some(p);
            } else {
                c.dropped.push(p);
            }
        } else {
            take(kind, &p, c);
        }
    }
    if let Some(p) = kept_bar {
        head = format!("{head} - {p}");
    }
    // " - " tails, from the end, while they are not names.
    let mut pieces: Vec<String> = head.split(" - ").map(str::to_string).collect();
    while pieces.len() > 1 {
        let last = pieces.last().unwrap().clone();
        let kind = classify(&last);
        // A tail goes when it is a note ("Live at Wembley", "2011 Remaster"),
        // not a title that has a version word in it ("Wind Of Change Remix").
        let note = match &kind {
            Kind::Keep => false,
            // "Prince - 1999" is a title; "Sade - Smooth Operator - 1984" a note.
            Kind::Year(_) => pieces.len() > 2,
            Kind::Version(_) | Kind::Remaster(_) => {
                let w = last.split_whitespace().count();
                w <= 2 || VERSION.find(&last).is_some_and(|m| m.start() == 0) || REMASTER.find(&last).is_some_and(|m| m.start() <= 5)
            }
            _ => true,
        };
        if !note {
            break;
        }
        take(kind, &last, c);
        pieces.pop();
    }
    // Junk heads ("zaycev.net - Artist - Song", "Премьера клипа! - ...").
    while pieces.len() > 1 && matches!(classify(&pieces[0]), Kind::Junk) {
        c.dropped.push(pieces.remove(0));
    }
    pieces.join(" - ")
}

/// Junk words at either end, one by one: "NEW!!! ...", "... Official MV",
/// "... (Remaster) Lyrics", "... 4K Remaster", "... 1080p".
fn edge_junk(s: &str, c: &mut Cleaned) -> String {
    static WORD: LazyLock<Regex> = LazyLock::new(|| {
        re(r"(?ix)^(?:official|officiel|oficial|video|audio|lyrics?|visuali[sz]er|hd|hq|uhd|4k|8k|1080p?|720p?|mv|m/v|pv|clip|клип|премьера|new|новинка|upgrade|explicit|текст|full|exclusive|эксклюзив|teaser|remaster(?:ed)?|ремастер)$")
    });
    let strip = |w: &str| w.trim_matches(|ch: char| !ch.is_alphanumeric()).to_string();
    let mut w: Vec<&str> = s.split_whitespace().collect();
    let mut changed = true;
    while changed && w.len() > 1 {
        changed = false;
        for end in [true, false] {
            let i = if end { w.len() - 1 } else { 0 };
            if w.len() < 2 || w[i].contains(['(', ')', '[', ']']) {
                continue;
            }
            let t = strip(w[i]);
            if WORD.is_match(&t) {
                if t.to_lowercase().starts_with("remaster") || t.to_lowercase() == "ремастер" {
                    // "2017 Remaster": the year goes with it.
                    if end && i >= 2 && YEAR.is_match(w[i - 1]) {
                        c.remaster.get_or_insert(format!("{} {t}", w[i - 1]));
                        w.remove(i);
                        w.remove(i - 1);
                        changed = true;
                        continue;
                    }
                    c.remaster.get_or_insert(t.clone());
                } else {
                    c.dropped.push(w[i].to_string());
                }
                w.remove(i);
                changed = true;
            }
        }
    }
    w.join(" ")
}

/// A version said without brackets at the end of the line: "Song Live",
/// "Song Remix", "Song Acoustic Version" — only these clear words, never a
/// word a title often ends with.
fn bare_version(s: &str, c: &mut Cleaned) -> String {
    static TAIL: LazyLock<Regex> = LazyLock::new(|| {
        re(r"(?i)\s+((?:\S+\s+)?(?:remix|rmx|radio\s+edit|extended\s+mix|club\s+mix|acoustic\s+version|instrumental|sped\s+up|slowed(?:\s*\+\s*reverb)?|nightcore|ремикс|минус(?:овка)?))$")
    });
    match TAIL.captures(s) {
        Some(m) if m.get(0).unwrap().start() > 0 => {
            let whole = m.get(0).unwrap();
            let v = m[1].trim().to_string();
            // "Song Club Mix" → "Club Mix"; "Song Remix" → "Remix".
            let first = v.split_whitespace().next().unwrap_or("");
            let v = if VERSION.is_match(first) || first.eq_ignore_ascii_case("radio") || first.eq_ignore_ascii_case("extended") || first.eq_ignore_ascii_case("club") || first.eq_ignore_ascii_case("acoustic") { v } else {
                // The word before belongs to the title ("Wake Me Up Remix" → "Wake Me Up", "Remix").
                let rest = v[first.len()..].trim().to_string();
                c.version.push(rest);
                return format!("{} {first}", &s[..whole.start()]).trim().to_string();
            };
            c.version.push(v);
            s[..whole.start()].trim().to_string()
        }
        _ => s.to_string(),
    }
}

/// A line's junk off. Leaves "artist - title" (or a title) in `text`.
pub fn clean(line: &str) -> Cleaned {
    let mut c = Cleaned::default();
    let s = prep(line);
    let s = brackets(&s, &mut c);
    let s = loose_junk(&s, &mut c);
    let s = edge_junk(&s, &mut c);
    let s = leading_number(&s, &mut c);
    let s = tails(&s, &mut c);
    let s = edge_junk(&s, &mut c);
    let s = bare_version(&s, &mut c);
    let s = PROD_TAIL.replace(&s, "").into_owned();
    // A track number glued to the front of what is left ("01 - Artist - Song" after tails).
    let s = leading_number(&s, &mut c);
    c.text = tidy(&s);
    c
}

/// Ends without dangling separators, quotes around the whole, double spaces.
pub(crate) fn tidy(s: &str) -> String {
    static EMPTY: LazyLock<Regex> = LazyLock::new(|| re(r"[(\[{]\s*[,;.]?\s*[)\]}]"));
    let s = EMPTY.replace_all(s, " ");
    let mut t = s.split_whitespace().collect::<Vec<_>>().join(" ");
    loop {
        let before = t.len();
        t = t.trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '|' | ':' | '~' | '*' | ',' | ';' | '/' | '\\' | '•' | '_' | '+' | '=' | '>' | '<' | '!')).to_string();
        for (a, b) in [('"', '"'), ('«', '»'), ('\u{201C}', '\u{201D}'), ('\u{201E}', '\u{201C}'), ('\'', '\''), ('(', ')'), ('[', ']')] {
            if t.starts_with(a) && t.ends_with(b) && t.chars().count() > 2 {
                let inner = &t[a.len_utf8()..t.len() - b.len_utf8()];
                if !inner.contains([a, b]) {
                    t = inner.trim().to_string();
                }
            }
        }
        if t.len() == before {
            break;
        }
    }
    // A bracket left open at the end, or closed without an opening.
    if t.matches('(').count() < t.matches(')').count() && t.ends_with(')') {
        t.pop();
    }
    if t.matches('(').count() > t.matches(')').count() {
        if let Some(i) = t.rfind('(') {
            t = t[..i].trim_end().to_string();
        }
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        assert_eq!(classify("Official Music Video"), Kind::Junk);
        assert_eq!(classify("zaycev.net"), Kind::Junk);
        assert_eq!(classify("320 kbps"), Kind::Junk);
        assert_eq!(classify("Live"), Kind::Version("Live".into()));
        assert_eq!(classify("Stargate Radio Mix"), Kind::Version("Stargate Radio Mix".into()));
        assert_eq!(classify("Official Remix"), Kind::Version("Remix".into()));
        assert_eq!(classify("2017 Remaster"), Kind::Remaster("2017 Remaster".into()));
        assert_eq!(classify("Remastered 2009 Version"), Kind::Remaster("Remastered 2009 Version".into()));
        assert_eq!(classify("feat. Pharrell Williams"), Kind::Feat(vec!["Pharrell Williams".into()]));
        assert_eq!(classify("2019"), Kind::Year(2019));
        assert_eq!(classify("Can't Stop Thinking"), Kind::Keep);
        assert_eq!(classify("The Sun Is Up Where Are You"), Kind::Keep);
        assert_eq!(classify("Премьера клипа, 2024"), Kind::Junk);
    }

    #[test]
    fn organizer_cases_still_hold() {
        assert_eq!(clean("01_coldplay_-_viva_la_vida_(zaycev.net)").text, "coldplay - viva la vida");
        assert_eq!(clean("Nothing Else Matters [320kbps]").text, "Nothing Else Matters");
        assert_eq!(clean("Metallica - Nothing Else Matters - www.mp3-site.ru").text, "Metallica - Nothing Else Matters");
        assert_eq!(clean("Song (muzofon.com) [VBR]").text, "Song");
        assert_eq!(clean("AC/DC - T.N.T.").text, "AC/DC - T.N.T.");
        assert_eq!(clean("Mr. Brightside").text, "Mr. Brightside");
        assert_eq!(clean("1979").text, "1979");
        assert_eq!(clean("99 Luftballons").text, "99 Luftballons");
    }

    #[test]
    fn odd_input_does_not_panic() {
        for s in ["", " ", "%", "%2", "%20%", "%й%20", "(((", ")))", "[", "*", "- - -", "01", "🎵", "a - ", " - b", "\u{FEFF}"] {
            let _ = crate::parse(s);
        }
    }
}
