//! CUE sheets: one audio file (a vinyl side, a whole CD) and a `.cue` beside
//! it that cuts it into tracks.
//!
//! A track of a sheet is named by a path of its own, the sheet's path with the
//! track's number under it and the audio file's extension:
//! `D:\Rips\Side A.cue\03.flac`. Everything that keys on a track's path (the
//! library, the queue, the analysis caches) then keeps one entry per track;
//! what opens the audio (`decode`, the tag and cover readers) asks
//! `resolve` and reads the frames of the real file between the track's start
//! and its end.
//!
//! A track runs from its INDEX 01 to the next track's INDEX 01 in the same
//! file (the pregap, INDEX 00, stays with the track before it, as players
//! commonly do); the last track of a file runs to the file's end. Times are
//! in CD frames, 1/75 s.

use std::path::{Path, PathBuf};

/// CD frames per second: the unit of a sheet's times.
pub const CD_FPS: u64 = 75;

/// Audio files a sheet may name (or that stand in for a name it gives with
/// another extension: a sheet made for "CDImage.wav" beside a FLAC).
const AUDIO: [&str; 6] = ["flac", "wav", "ape", "wv", "m4a", "mp3"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sheet {
    pub performer: String,
    pub title: String,
    pub genre: String,
    pub date: String,
    pub disc_no: u32,
    pub tracks: Vec<Track>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub number: u32,
    pub title: String,
    pub performer: String,
    pub composer: String,
    /// The audio file, as found on the disk.
    pub file: PathBuf,
    /// INDEX 01, in CD frames.
    pub start: u64,
    /// The next track's INDEX 01 in the same file; None: the file's end.
    pub end: Option<u64>,
}

/// A track's piece of its file.
#[derive(Clone, Debug, PartialEq)]
pub struct Slice {
    pub file: PathBuf,
    pub start: u64,
    pub end: Option<u64>,
}

/// Seconds of the file a track is decoded with on either side of it (where
/// the file has them): the filters see the music around the track as it is,
/// so a track's first and last samples are the ones the whole side plays
/// there, and two tracks of one side join as the side does.
pub const MARGIN_S: u64 = 3;

/// Where a track is in what it decodes to (`Slice::with_margins`), in frames
/// at its file's rate: after `lead` frames of the file before it, `len`
/// frames long.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub lead: u64,
    pub len: u64,
}

impl Window {
    /// The window at a rate `num / den` times the file's (an output rate).
    pub fn at(&self, num: u64, den: u64) -> (u64, u64) {
        let d = den.max(1);
        (self.lead * num / d, self.len * num / d)
    }
}

impl Slice {
    /// The slice in frames of a file at `rate` (the end: None to the end).
    pub fn frames(&self, rate: u32) -> (u64, Option<u64>) {
        let f = |c: u64| c * rate as u64 / CD_FPS;
        (f(self.start), self.end.map(f))
    }

    /// The frames of a file of `file_frames` at `rate` a track decodes to,
    /// `from..to`, with up to `MARGIN_S` of the file on either side, and
    /// where the track is in them.
    pub fn with_margins(&self, rate: u32, file_frames: u64) -> (u64, u64, Window) {
        let (s, e) = self.frames(rate);
        let e = e.unwrap_or(file_frames).min(file_frames);
        let s = s.min(e);
        let m = MARGIN_S * rate as u64;
        let (lead, tail) = (m.min(s), m.min(file_frames - e));
        (s - lead, e + tail, Window { lead, len: e - s })
    }
}

/// Seconds of the file before a sheet's track in what it decodes to (the
/// lead of its window, 0 for any other path), from the sheet alone: what a
/// view of a track's decoded whole adds to the track's own time. The last
/// path is kept, as a view asks many times a second.
pub fn lead_s(path: &Path) -> f64 {
    static LAST: std::sync::Mutex<Option<(PathBuf, f64)>> = std::sync::Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((p, s)) = last.as_ref() {
        if p == path {
            return *s;
        }
    }
    let s = resolve(path).map_or(0.0, |t| (t.start as f64 / CD_FPS as f64).min(MARGIN_S as f64));
    *last = Some((path.to_path_buf(), s));
    s
}

/// The window of a sheet's track in what it decodes to, and its file's rate;
/// None for any other path.
pub fn window(path: &Path) -> Option<(Window, u32)> {
    let s = resolve(path)?;
    let (n, rate, _) = crate::audio::converter::decode::probe_input_frames(&s.file)?;
    Some((s.with_margins(rate, n).2, rate))
}

/// The frames a track plays: a sheet's track its own (`window`), any other
/// `total`, the frames it decoded to.
pub fn track_frames(path: &Path, total: u64) -> u64 {
    window(path).map_or(total, |(w, _)| w.len)
}

pub fn is_sheet(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cue"))
}

/// The path that names track `number` of the sheet `cue`.
pub fn track_path(cue: &Path, number: u32, ext: &str) -> PathBuf {
    cue.join(format!("{number:02}.{}", ext.to_lowercase()))
}

/// The sheet and track number a track's path names, when it names one.
pub fn sheet_of(path: &Path) -> Option<(&Path, u32)> {
    let cue = path.parent()?;
    if !is_sheet(cue) {
        return None;
    }
    let n = path.file_stem()?.to_str()?.parse().ok()?;
    Some((cue, n))
}

/// What a track's path plays: its file and its piece of it. None for any
/// path that names no track of a sheet (an ordinary file plays whole).
pub fn resolve(path: &Path) -> Option<Slice> {
    let (cue, n) = sheet_of(path)?;
    let sheet = read(cue).ok()?;
    let t = sheet.tracks.into_iter().find(|t| t.number == n)?;
    Some(Slice { file: t.file, start: t.start, end: t.end })
}

/// Whether `path` is on the disk: a file, or a track of a sheet whose file is.
pub fn exists(path: &Path) -> bool {
    path.exists() || resolve(path).is_some_and(|s| s.file.is_file())
}

/// The file to open for `path`: a track's file, or the path itself.
pub fn real(path: &Path) -> std::borrow::Cow<'_, Path> {
    match resolve(path) {
        Some(s) => std::borrow::Cow::Owned(s.file),
        None => std::borrow::Cow::Borrowed(path),
    }
}

/// The folder a track's file is in: a sheet's track, the sheet's folder (a
/// conversion of it is written there); any other path, its own folder.
pub fn folder(path: &Path) -> &Path {
    match sheet_of(path) {
        Some((cue, _)) => cue.parent().unwrap_or(Path::new(".")),
        None => path.parent().unwrap_or(Path::new(".")),
    }
}

/// The name a conversion of a sheet's track starts with, "03 Breathe" (what
/// a file system cannot hold in a name left out); None for any other path.
pub fn file_stem(path: &Path) -> Option<String> {
    let (cue, n) = sheet_of(path)?;
    let sheet = read(cue).ok()?;
    let t = sheet.tracks.iter().find(|t| t.number == n)?;
    let title: String = t.title.chars().filter(|c| !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') && !c.is_control()).collect();
    let title = title.trim().trim_end_matches('.');
    Some(if title.is_empty() { format!("{n:02}") } else { format!("{n:02} {title}") })
}

/// The tags a sheet gives a track of it (Vorbis names), over its file's.
pub fn vorbis_tags(path: &Path) -> Vec<(String, String)> {
    let Some((cue, n)) = sheet_of(path) else { return Vec::new() };
    let Ok(sheet) = read(cue) else { return Vec::new() };
    let Some(t) = sheet.tracks.iter().find(|t| t.number == n) else { return Vec::new() };
    let artist = if t.performer.is_empty() { &sheet.performer } else { &t.performer };
    [
        ("TITLE", t.title.clone()),
        ("ARTIST", artist.clone()),
        ("ALBUMARTIST", sheet.performer.clone()),
        ("ALBUM", sheet.title.clone()),
        ("COMPOSER", t.composer.clone()),
        ("GENRE", sheet.genre.clone()),
        ("DATE", sheet.date.clone()),
        ("TRACKNUMBER", n.to_string()),
    ]
    .into_iter()
    .filter(|(_, v)| !v.is_empty())
    .map(|(k, v)| (k.to_string(), v))
    .collect()
}

pub fn read(cue: &Path) -> Result<Sheet, String> {
    let bytes = std::fs::read(cue).map_err(|e| format!("{}: {e}", cue.display()))?;
    let text = crate::audio::tag_text::legacy_text(&bytes);
    Ok(parse(&text, cue))
}

/// "mm:ss:ff" in CD frames.
fn msf(s: &str) -> Option<u64> {
    let mut p = s.split(':').map(|x| x.trim().parse::<u64>());
    let (m, s, f) = (p.next()?.ok()?, p.next()?.ok()?, p.next()?.ok()?);
    (p.next().is_none() && s < 60 && f < CD_FPS).then_some((m * 60 + s) * CD_FPS + f)
}

/// The words of a line, a quoted one kept whole.
fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut quoted, mut any) = (false, false);
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The audio file a FILE line names, as it is on the disk: the name itself,
/// else the same name with another audio extension, else — the sheet naming
/// one file — the sheet's own name with one.
fn find_file(dir: &Path, name: &str, cue: &Path, only: bool) -> Option<PathBuf> {
    // A sheet written on another machine may carry a full path.
    let named = Path::new(name.trim());
    let base = named.file_name().map(PathBuf::from).unwrap_or_default();
    let p = dir.join(&base);
    if p.is_file() {
        return Some(p);
    }
    let with_ext = |stem: &Path| AUDIO.iter().map(|e| stem.with_extension(e)).find(|p| p.is_file());
    with_ext(&p).or_else(|| if only { with_ext(cue) } else { None })
}

pub fn parse(text: &str, cue: &Path) -> Sheet {
    let dir = cue.parent().unwrap_or(Path::new(""));
    let files = text.lines().filter(|l| l.trim_start().to_uppercase().starts_with("FILE ")).count();
    let mut sheet = Sheet::default();
    let mut file: Option<PathBuf> = None;
    let mut cur: Option<Track> = None;
    let mut tracks: Vec<Track> = Vec::new();
    for line in text.lines() {
        let w = words(line);
        let Some(cmd) = w.first().map(|s| s.to_uppercase()) else { continue };
        let arg = |i: usize| w.get(i).cloned().unwrap_or_default();
        match cmd.as_str() {
            "FILE" => {
                if let Some(t) = cur.take() {
                    tracks.push(t);
                }
                file = find_file(dir, &arg(1), cue, files == 1);
            }
            "TRACK" => {
                if let Some(t) = cur.take() {
                    tracks.push(t);
                }
                // Only audio tracks, of a file that is there.
                let audio = arg(2).eq_ignore_ascii_case("AUDIO");
                cur = match (&file, arg(1).parse::<u32>()) {
                    (Some(f), Ok(n)) if audio => Some(Track { number: n, file: f.clone(), start: u64::MAX, ..Default::default() }),
                    _ => None,
                };
            }
            "INDEX" => {
                if let (Some(t), Ok(1)) = (cur.as_mut(), arg(1).parse::<u32>()) {
                    if let Some(f) = msf(&arg(2)) {
                        t.start = f;
                    }
                }
            }
            "TITLE" | "PERFORMER" | "SONGWRITER" => {
                let v = arg(1).trim().to_string();
                match (cur.as_mut(), cmd.as_str()) {
                    (Some(t), "TITLE") => t.title = v,
                    (Some(t), "PERFORMER") => t.performer = v,
                    (Some(t), _) => t.composer = v,
                    (None, "TITLE") => sheet.title = v,
                    (None, "PERFORMER") => sheet.performer = v,
                    (None, _) => {}
                }
            }
            "REM" if cur.is_none() => {
                let v = w[2.min(w.len())..].join(" ").trim().to_string();
                match arg(1).to_uppercase().as_str() {
                    "GENRE" => sheet.genre = v,
                    "DATE" => sheet.date = v,
                    "DISCNUMBER" => sheet.disc_no = v.parse().unwrap_or(0),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    if let Some(t) = cur.take() {
        tracks.push(t);
    }
    // A track without its INDEX 01 is no track; numbers once each.
    tracks.retain(|t| t.start != u64::MAX);
    let mut seen = std::collections::HashSet::new();
    tracks.retain(|t| seen.insert(t.number));
    for i in 0..tracks.len() {
        let next = tracks.get(i + 1).filter(|n| n.file == tracks[i].file).map(|n| n.start);
        tracks[i].end = next.filter(|&e| e > tracks[i].start);
    }
    sheet.tracks = tracks;
    sheet
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn dir(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("aura-cuesheet-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    const SIDE: &str = "REM GENRE Rock\r\nREM DATE 1973\r\nPERFORMER \"Pink Floyd\"\r\nTITLE \"The Dark Side\"\r\nFILE \"Side A.wav\" WAVE\r\n  TRACK 01 AUDIO\r\n    TITLE \"Speak to Me\"\r\n    INDEX 01 00:00:00\r\n  TRACK 02 AUDIO\r\n    TITLE \"Breathe\"\r\n    PERFORMER \"Floyd\"\r\n    INDEX 00 01:05:00\r\n    INDEX 01 01:07:30\r\n  TRACK 03 AUDIO\r\n    TITLE \"On the Run\"\r\n    INDEX 01 03:50:74\r\n";

    #[test]
    fn a_side_cuts_into_its_tracks_with_the_pregap_before() {
        let d = dir("side");
        // The sheet names a WAV; the rip is a FLAC.
        std::fs::write(d.0.join("Side A.flac"), b"x").unwrap();
        let cue = d.0.join("Side A.cue");
        let s = parse(SIDE, &cue);
        assert_eq!((s.performer.as_str(), s.title.as_str(), s.genre.as_str(), s.date.as_str()), ("Pink Floyd", "The Dark Side", "Rock", "1973"));
        assert_eq!(s.tracks.len(), 3);
        let t = &s.tracks;
        assert_eq!(t[0].file, d.0.join("Side A.flac"));
        assert_eq!((t[0].start, t[0].end), (0, Some(67 * 75 + 30)));
        assert_eq!((t[1].title.as_str(), t[1].performer.as_str()), ("Breathe", "Floyd"));
        assert_eq!((t[1].start, t[1].end), (67 * 75 + 30, Some(230 * 75 + 74)));
        assert_eq!(t[2].end, None);
        let sl = Slice { file: t[1].file.clone(), start: t[1].start, end: t[1].end };
        assert_eq!(sl.frames(44_100), ((67 * 75 + 30) * 588, Some((230 * 75 + 74) * 588)));
    }

    #[test]
    fn a_track_path_names_its_sheet_and_resolves_to_its_piece() {
        let d = dir("path");
        std::fs::write(d.0.join("Side A.flac"), b"x").unwrap();
        let cue = d.0.join("Side A.cue");
        std::fs::write(&cue, SIDE).unwrap();
        let p = track_path(&cue, 2, "FLAC");
        assert_eq!(p.file_name().unwrap(), "02.flac");
        assert_eq!(sheet_of(&p), Some((cue.as_path(), 2)));
        let s = resolve(&p).unwrap();
        assert_eq!((s.file, s.start), (d.0.join("Side A.flac"), 67 * 75 + 30));
        assert_eq!(real(&p).as_ref(), d.0.join("Side A.flac").as_path());
        assert!(resolve(&d.0.join("Side A.flac")).is_none());
        assert!(resolve(&track_path(&cue, 9, "flac")).is_none());
    }

    #[test]
    fn a_sheet_in_windows_1251_reads_in_cyrillic() {
        let d = dir("cp1251");
        std::fs::write(d.0.join("rip.flac"), b"x").unwrap();
        let cue = d.0.join("rip.cue");
        // "Кино" / "Группа крови" in Windows-1251.
        let mut b = b"PERFORMER \"".to_vec();
        b.extend([0xCA, 0xE8, 0xED, 0xEE]);
        b.extend(b"\"\r\nFILE \"rip.flac\" WAVE\r\n TRACK 01 AUDIO\r\n  TITLE \"");
        b.extend([0xC3, 0xF0, 0xF3, 0xEF, 0xEF, 0xE0, 0x20, 0xEA, 0xF0, 0xEE, 0xE2, 0xE8]);
        b.extend(b"\"\r\n  INDEX 01 00:00:00\r\n");
        std::fs::write(&cue, b).unwrap();
        let s = read(&cue).unwrap();
        assert_eq!(s.performer, "Кино");
        assert_eq!(s.tracks[0].title, "Группа крови");
    }

    #[test]
    fn tracks_of_a_missing_file_or_data_tracks_are_left_out() {
        let d = dir("missing");
        std::fs::write(d.0.join("b.flac"), b"x").unwrap();
        let cue = d.0.join("two.cue");
        let text = "FILE \"a.flac\" WAVE\n TRACK 01 AUDIO\n  INDEX 01 00:00:00\nFILE \"b.flac\" WAVE\n TRACK 02 MODE1/2352\n  INDEX 01 00:00:00\n TRACK 03 AUDIO\n  INDEX 01 00:00:00\n TRACK 04 AUDIO\n  INDEX 01 02:00:00\n";
        let s = parse(text, &cue);
        let n: Vec<u32> = s.tracks.iter().map(|t| t.number).collect();
        assert_eq!(n, vec![3, 4]);
        assert_eq!(s.tracks[0].end, Some(120 * 75));
    }
}
