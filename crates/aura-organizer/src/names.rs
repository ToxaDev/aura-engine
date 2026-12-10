//! Folder and file names from tags: the layout templates and what Windows
//! (and every other system) allows in a name. Cyrillic, accents and other
//! scripts stay as they are.

/// How a release is laid out under the music folder (`/` between folders).
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Layout {
    pub album: String,
    pub single: String,
    pub compilation: String,
}

impl Default for Layout {
    fn default() -> Self {
        Layout {
            album: "{albumartist}/{year} - {album}/{track}. {title}".into(),
            single: "{albumartist}/Singles/{year} - {title}".into(),
            compilation: "Various Artists/{year} - {album}/{track}. {artist} - {title}".into(),
        }
    }
}

pub struct Fields<'a> {
    pub artist: &'a str,
    pub album_artist: &'a str,
    pub album: &'a str,
    pub title: &'a str,
    pub year: Option<u32>,
    pub track: u32,
    pub disc: u32,
    /// The release has more than one disc: tracks read "2-05".
    pub discs: bool,
}

const RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];
/// A name part's longest form, in characters (paths stay well under the
/// long-path limits of every system).
const MAX: usize = 120;

/// One folder or file name: no `< > : " / \ | ? *` or control characters,
/// no dot or space at the end, not a device name.
pub fn safe(part: &str) -> String {
    let mut s = String::new();
    for c in part.chars() {
        match c {
            ':' => s.push_str(" -"),
            '/' | '\\' | '|' => s.push('-'),
            '"' | '\u{201C}' | '\u{201D}' | '\u{201E}' => s.push('\''),
            // MusicBrainz writes typographic dashes and quotes; names keep plain ones.
            '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' | '\u{2015}' | '\u{2212}' => s.push('-'),
            '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{2032}' => s.push('\''),
            '\u{2026}' => s.push_str("..."),
            '\u{00A0}' | '\u{2007}' | '\u{202F}' => s.push(' '),
            '<' | '>' | '?' | '*' => {}
            c if c.is_control() => {}
            c => s.push(c),
        }
    }
    let mut s: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > MAX {
        s = s.chars().take(MAX).collect();
    }
    let s = s.trim_end_matches(['.', ' ']).trim_start().to_string();
    let stem = s.split('.').next().unwrap_or("").to_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        return format!("{s}_");
    }
    if s.is_empty() {
        "_".into()
    } else {
        s
    }
}

/// The relative path (folders and file, `/` between) for `f` by `template`,
/// with `ext` added. A missing year takes its " - " along.
pub fn render(template: &str, f: &Fields, ext: &str) -> String {
    let track = match (f.track, f.discs) {
        (0, _) => String::new(),
        (t, true) => format!("{}-{t:02}", f.disc.max(1)),
        (t, false) => format!("{t:02}"),
    };
    let year = f.year.map(|y| y.to_string()).unwrap_or_default();
    let parts: Vec<String> = template
        .split('/')
        .map(|p| {
            let mut p = p.to_string();
            if year.is_empty() {
                p = p.replace("{year} - ", "").replace(" - {year}", "").replace("({year})", "");
            }
            if track.is_empty() {
                p = p.replace("{track}. ", "").replace("{track} - ", "").replace("{track} ", "");
            }
            let p = p
                .replace("{albumartist}", if f.album_artist.is_empty() { f.artist } else { f.album_artist })
                .replace("{artist}", f.artist)
                .replace("{album}", f.album)
                .replace("{title}", f.title)
                .replace("{year}", &year)
                .replace("{track}", &track)
                .replace("{disc}", &f.disc.to_string());
            safe(&p)
        })
        .collect();
    let ext = ext.trim_start_matches('.').to_lowercase();
    format!("{}.{ext}", parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f<'a>(title: &'a str, year: Option<u32>, track: u32) -> Fields<'a> {
        Fields { artist: "Pink Floyd", album_artist: "Pink Floyd", album: "The Dark Side of the Moon", title, year, track, disc: 1, discs: false }
    }

    #[test]
    fn typographic_marks_become_plain() {
        assert_eq!(safe("Don\u{2019}t Stop \u{2010} Live"), "Don't Stop - Live");
        assert_eq!(safe("A\u{2014}B\u{00A0}C \u{201C}D\u{201D}"), "A-B C 'D'");
        assert_eq!(safe("Wait\u{2026}"), "Wait");
    }

    #[test]
    fn album_paths() {
        let l = Layout::default();
        assert_eq!(render(&l.album, &f("Time", Some(1973), 4), "FLAC"), "Pink Floyd/1973 - The Dark Side of the Moon/04. Time.flac");
        assert_eq!(render(&l.album, &f("Time", None, 4), "mp3"), "Pink Floyd/The Dark Side of the Moon/04. Time.mp3");
        let mut two = f("Time", Some(1973), 4);
        two.discs = true;
        two.disc = 2;
        assert_eq!(render(&l.album, &two, "flac"), "Pink Floyd/1973 - The Dark Side of the Moon/2-04. Time.flac");
        let s = Fields { artist: "Daft Punk feat. Pharrell Williams", album_artist: "Daft Punk", album: "Get Lucky", title: "Get Lucky (radio edit)", year: Some(2013), track: 1, disc: 1, discs: false };
        assert_eq!(render(&l.single, &s, "flac"), "Daft Punk/Singles/2013 - Get Lucky (radio edit).flac");
    }

    #[test]
    fn names_windows_takes() {
        assert_eq!(safe("AC/DC"), "AC-DC");
        assert_eq!(safe("What? Why: Because"), "What Why - Because");
        assert_eq!(safe("Ends with dots..."), "Ends with dots");
        assert_eq!(safe("CON"), "CON_");
        assert_eq!(safe("  Группа   крови "), "Группа крови");
        assert_eq!(safe(""), "_");
        assert_eq!(safe(&"x".repeat(300)).len(), 120);
    }
}
