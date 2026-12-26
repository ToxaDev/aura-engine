//! The junk taken off a line before it is read as "artist - title": what the
//! web, file sharing and file names add to a song's name. Nothing here asks
//! the network. The rules are JavaScript (`rules/10-songname.js`,
//! `songname_clean`): sites, "Official Video", bit rates go; a featured
//! artist, a version, a remaster note and a year go into their own fields; a
//! title's own brackets stay.

use serde_json::json;

/// What came off, by kind. `text` is what is left to read.
#[derive(Debug, Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Cleaned {
    pub text: String,
    pub featuring: Vec<String>,
    pub version: Vec<String>,
    pub remaster: Option<String>,
    pub year: Option<u32>,
    pub track: Option<u32>,
    pub dropped: Vec<String>,
}

/// A line's junk off. Leaves "artist - title" (or a title) in `text`.
pub fn clean(line: &str) -> Cleaned {
    crate::call("songname_clean", &json!(line))
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_else(|| Cleaned { text: line.trim().to_string(), ..Cleaned::default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a piece of text (a bracket's inside, a tail after " - ") is.
    #[derive(Debug, PartialEq)]
    enum Kind {
        Junk,
        Feat(Vec<String>),
        Version(String),
        Remaster(String),
        Year(u32),
        Keep,
    }

    fn classify(t: &str) -> Kind {
        let v = crate::call("songname_classify", &json!(t)).expect("rules");
        let s = |i: usize| v[i].as_str().unwrap_or_default().to_string();
        match v[0].as_str().unwrap_or_default() {
            "junk" => Kind::Junk,
            "feat" => Kind::Feat(v[1].as_array().unwrap().iter().map(|n| n.as_str().unwrap().to_string()).collect()),
            "version" => Kind::Version(s(1)),
            "remaster" => Kind::Remaster(s(1)),
            "year" => Kind::Year(v[1].as_u64().unwrap() as u32),
            _ => Kind::Keep,
        }
    }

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
        // Cyrillic words end where a Unicode word ends (JavaScript's own \b is ASCII).
        assert_eq!(classify("Ремикс"), Kind::Version("Ремикс".into()));
        assert_eq!(classify("Акустическая версия"), Kind::Version("Акустическая версия".into()));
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
    fn percent_and_dots() {
        assert_eq!(clean("Pink%20Floyd%20-%20Time").text, "Pink Floyd - Time");
        assert_eq!(clean("%D0%9A%D0%B8%D0%BD%D0%BE%20-%20%D0%93%D1%80%D1%83%D0%BF%D0%BF%D0%B0").text, "Кино - Группа");
        assert_eq!(clean("Pink.Floyd.-.Time").text, "Pink Floyd - Time");
    }

    #[test]
    fn odd_input_does_not_panic() {
        for s in ["", " ", "%", "%2", "%20%", "%й%20", "%FF%20", "(((", ")))", "[", "*", "- - -", "01", "🎵", "a - ", " - b", "\u{FEFF}"] {
            let _ = crate::parse(s);
        }
    }
}
