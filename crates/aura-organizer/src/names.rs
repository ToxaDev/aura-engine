//! Folder and file names from tags: the layout templates and what Windows
//! (and every other system) allows in a name. The rules are the interface's
//! `rules/20-organizer.js` (`organizer_safe`, `organizer_render`); here they
//! are called.

use serde_json::json;

use crate::rules;

/// How a release is laid out under the music folder (`/` between folders).
/// A part left empty takes the rules' own template.
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Layout {
    pub album: String,
    pub single: String,
    pub compilation: String,
}

impl Default for Layout {
    /// The rules' own layout (empty, so the rules' own, if they cannot say).
    fn default() -> Self {
        // Read as a map: Layout's own reading starts from this default.
        let mut m: std::collections::HashMap<String, String> = rules::call("organizer_layout_default", json!(null)).unwrap_or_default();
        let mut take = |k: &str| m.remove(k).unwrap_or_default();
        Layout { album: take("album"), single: take("single"), compilation: take("compilation") }
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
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

/// One folder or file name: no `< > : " / \ | ? *` or control characters,
/// no dot or space at the end, not a device name ("_" if the rules fail).
pub fn safe(part: &str) -> String {
    rules::call("organizer_safe", json!(part)).unwrap_or_else(|| "_".into())
}

/// The relative path (folders and file, `/` between) for `f` by `template`,
/// with `ext` added. A missing year takes its " - " along. Empty if the rules
/// fail (the plan then moves nothing).
pub fn render(template: &str, f: &Fields, ext: &str) -> String {
    rules::call("organizer_render", json!({ "template": template, "fields": f, "ext": ext })).unwrap_or_default()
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
        // No track number: the "NN. " goes with it.
        assert_eq!(render(&l.album, &f("Time", Some(1973), 0), "flac"), "Pink Floyd/1973 - The Dark Side of the Moon/Time.flac");
    }

    #[test]
    fn names_windows_takes() {
        assert_eq!(safe("AC/DC"), "AC-DC");
        assert_eq!(safe("What? Why: Because"), "What Why - Because");
        assert_eq!(safe("Ends with dots..."), "Ends with dots");
        assert_eq!(safe("CON"), "CON_");
        assert_eq!(safe("con.txt"), "con.txt_");
        assert_eq!(safe("  Группа   крови "), "Группа крови");
        assert_eq!(safe(""), "_");
        assert_eq!(safe("a\u{0007}b"), "ab");
        assert_eq!(safe(&"x".repeat(300)).len(), 120);
    }
}
