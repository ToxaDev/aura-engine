//! The library itself: every music file in the music folders with its tags,
//! kept on disk (`library-index.json` in the app's data) so a restart does not read
//! them all again, grouped into albums, artists and genres for the remote. A
//! scan reads only what is new or changed since the last one (by size and time).
//! Covers come out small (`covers/`), so a grid of them is light over Wi-Fi.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::dupes::{self, Dupes};
use super::tags::{self as library_tags, Tags};
use crate::audio::cuesheet;

/// What the player can open (the same list as the app's file picker).
pub const AUDIO_EXT: [&str; 10] = ["wav", "flac", "mp3", "ogg", "oga", "opus", "aac", "m4a", "dsf", "dff"];

/// A finished scan older than this is done again (only the changes are read)
/// when a page next asks. A minute: a track downloaded by the app shows in the
/// remote's lists (the streamer keeps an index of its own) within one, and back.
const FRESH: Duration = Duration::from_secs(60);
/// The side of a cover in the grid, in pixels (a tile is ~200 CSS px, ×2 for a
/// sharp screen).
const COVER_SIDE: u32 = 400;
/// Folders deeper than this are not walked (a link back up would never end).
const MAX_DEPTH: usize = 24;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub path: String,
    pub size: u64,
    pub mtime: u64,
    /// When the file came into being (created, else changed): "recently added".
    pub added: u64,
    /// The track's own id, whatever its path (identity.rs).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(flatten)]
    pub tags: Tags,
}

#[derive(Clone, Debug)]
pub struct Album {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub year: String,
    pub genres: Vec<String>,
    /// Indices into the tracks, in disc and track order.
    pub tracks: Vec<usize>,
    pub duration_s: f64,
    pub tag: String,
    pub hi_res: bool,
    pub dsd: bool,
    pub added: u64,
    pub folder: String,
    /// The cover's address (it changes with the file it comes from), if any.
    pub cover: Option<String>,
    cover_from: Option<CoverSrc>,
    /// Lower-case words to search in.
    hay: String,
}

/// Where an album's picture is: inside one of its files, or a file of its own.
#[derive(Clone, Debug)]
enum CoverSrc {
    Track(usize),
    File(PathBuf),
}

#[derive(Default)]
struct Built {
    tracks: Vec<Track>,
    albums: Vec<Album>,
    by_id: HashMap<String, usize>,
    /// Track → its album.
    album_of: Vec<usize>,
    /// The copies among the tracks (dupes.rs).
    dupes: Dupes,
}

#[derive(Default)]
struct Scan {
    running: bool,
    again: bool,
    last: Option<Instant>,
    error: Option<String>,
    /// The scan runs by itself (a page asked for the status, the minute was
    /// over) and has found nothing to read yet: the pages do not say it reads.
    quiet: bool,
}

pub struct Index {
    file: Option<PathBuf>,
    /// Who each track is, whatever its path (identity.rs).
    pub identity: super::identity::Identity,
    /// The names its makers gave each track (names.rs).
    pub names: super::names::Names,
    naming: std::sync::atomic::AtomicBool,
    /// What follows the moves a scan finds (the plays go along).
    on_moves: Mutex<Option<super::organizer::OnMoved>>,
    printing: std::sync::atomic::AtomicBool,
    /// The music folders of the last scan; the first is the preferred one
    /// (the copy kept there is the main one).
    roots: Mutex<Vec<PathBuf>>,
    covers: Option<PathBuf>,
    built: RwLock<Arc<Built>>,
    /// Goes up each time `built` is replaced: the pages draw their lists again
    /// only when it moved, not after every scan.
    rev: AtomicU64,
    /// Files that could not be read, with their size and time: not read (nor
    /// logged) again until one of them changes.
    unread: Mutex<HashMap<String, (u64, u64)>>,
    scan: Mutex<Scan>,
    done: AtomicUsize,
    total: AtomicUsize,
}

fn secs(t: std::io::Result<SystemTime>) -> u64 {
    t.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn is_audio(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXT.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// Hidden and system folders are not music.
pub fn is_hidden(name: &str) -> bool {
    name.starts_with('.') || name.starts_with('$') || name.eq_ignore_ascii_case("System Volume Information")
}

/// The converter's own output (`… [AE · …].flac`): it plays in its track's
/// place, it is not a track of its own (as in the converter's album scan).
fn is_render(p: &Path) -> bool {
    p.file_name().is_some_and(|n| n.to_string_lossy().contains("[AE \u{b7} "))
}

/// FNV-1a: a short id that stays the same from run to run.
pub fn short_hash(s: &str) -> String {
    hash(s)
}

fn hash(s: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    format!("{h:016x}")
}

/// "24/96", "16/44.1", "DSD64", or the file's kind for a lossy one.
pub fn format_tag(t: &Tags, path: &str) -> String {
    if !t.dsd.is_empty() {
        return t.dsd.clone();
    }
    if t.bits > 0 && t.sample_rate > 0 {
        let k = t.sample_rate as f64 / 1000.0;
        let k = if (k - k.round()).abs() < 1e-9 { format!("{}", k.round() as u32) } else { format!("{k:.1}") };
        return format!("{}/{k}", t.bits);
    }
    Path::new(path).extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default()
}

pub fn hi_res(t: &Tags) -> bool {
    !t.dsd.is_empty() || (t.bits > 16 && t.sample_rate >= 44_100) || (t.bits >= 16 && t.sample_rate > 48_000)
}

/// A cover image next to the files (what the engine's `probe_cover` looks for).
fn folder_art(dir: &Path) -> Option<PathBuf> {
    for stem in ["cover", "folder", "front", "album"] {
        for ext in ["jpg", "jpeg", "png"] {
            let p = dir.join(format!("{stem}.{ext}"));
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// Each track's folder (a sheet's track: the sheet's folder).
fn track_dir(t: &Track) -> PathBuf {
    let dir = Path::new(&t.path).parent().map(Path::to_path_buf).unwrap_or_default();
    if cuesheet::is_sheet(&dir) {
        return dir.parent().map(Path::to_path_buf).unwrap_or_default();
    }
    dir
}

/// Each track's album key and folder: the rules' (`library_album_keys`: its
/// folder, the one above a "CD1", and its album tag); without their answer,
/// its folder and album tag.
fn album_keys(tracks: &[Track]) -> Vec<(String, PathBuf)> {
    let dirs: Vec<PathBuf> = tracks.iter().map(track_dir).collect();
    let facts: Vec<Value> = tracks
        .iter()
        .zip(&dirs)
        .map(|(t, d)| {
            json!({
                "dir": d.display().to_string(),
                "name": d.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                "up": if d.file_name().is_some() { d.parent().map(|u| u.display().to_string()) } else { None },
                "album": t.tags.album,
            })
        })
        .collect();
    let answer = super::rule::call("library_album_keys", &json!({ "t": facts })).and_then(|v| {
        let keys: Vec<String> = serde_json::from_value(v["keys"].clone()).ok()?;
        let up: Vec<bool> = serde_json::from_value(v["up"].clone()).ok()?;
        (keys.len() == tracks.len() && up.len() == tracks.len()).then_some((keys, up))
    });
    match answer {
        Some((keys, up)) => keys
            .into_iter()
            .zip(up)
            .zip(dirs)
            .map(|((k, u), d)| (k, if u { d.parent().map(Path::to_path_buf).unwrap_or(d) } else { d }))
            .collect(),
        None => tracks
            .iter()
            .zip(dirs)
            .map(|(t, d)| (format!("{}\0{}", d.display().to_string().to_lowercase(), t.tags.album.to_lowercase()), d))
            .collect(),
    }
}

/// Each album's title, artist and year: the rules' (`library_album_names`);
/// without their answer, its first track's tags (else the folder's name).
fn album_names(tracks: &[Track], groups: &[(String, Vec<usize>)], dirs: &HashMap<String, PathBuf>) -> Vec<(String, String, String)> {
    let folder = |key: &str| dirs[key].file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let facts: Vec<Value> = groups
        .iter()
        .map(|(key, idx)| {
            let t: Vec<Value> = idx
                .iter()
                .map(|&i| {
                    let g = &tracks[i].tags;
                    json!({ "album": g.album, "aa": g.album_artist, "ar": g.artist, "year": g.year })
                })
                .collect();
            json!({ "folder": folder(key), "t": t })
        })
        .collect();
    #[derive(Deserialize)]
    struct Named {
        title: String,
        artist: String,
        year: String,
    }
    let answer = super::rule::call("library_album_names", &json!({ "albums": facts }))
        .and_then(|v| serde_json::from_value::<Vec<Named>>(v).ok())
        .filter(|v| v.len() == groups.len());
    match answer {
        Some(v) => v.into_iter().map(|n| (n.title, n.artist, n.year)).collect(),
        None => groups
            .iter()
            .map(|(key, idx)| {
                let g = &tracks[idx[0]].tags;
                let title = if g.album.is_empty() { folder(key) } else { g.album.clone() };
                let artist = if g.album_artist.is_empty() { g.artist.clone() } else { g.album_artist.clone() };
                (title, artist, g.year.clone())
            })
            .collect(),
    }
}

fn group(tracks: Vec<Track>, roots: &[PathBuf]) -> Built {
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut dirs: HashMap<String, PathBuf> = HashMap::new();
    for (i, (key, dir)) in album_keys(&tracks).into_iter().enumerate() {
        dirs.entry(key.clone()).or_insert(dir);
        groups.entry(key).or_default().push(i);
    }
    let mut groups: Vec<(String, Vec<usize>)> = groups.into_iter().collect();
    for (_, idx) in &mut groups {
        idx.sort_by(|&a, &b| {
            let (x, y) = (&tracks[a], &tracks[b]);
            // Two sides' sheets of one album, each numbered from 1: side by side.
            let sheet = |t: &Track| cuesheet::sheet_of(Path::new(&t.path)).map(|(c, _)| c.display().to_string().to_lowercase()).unwrap_or_default();
            (x.tags.disc_no, sheet(x), x.tags.track_no, x.path.to_lowercase()).cmp(&(y.tags.disc_no, sheet(y), y.tags.track_no, y.path.to_lowercase()))
        });
    }
    let names = album_names(&tracks, &groups, &dirs);
    let mut albums = Vec::with_capacity(groups.len());
    for ((key, idx), (title, artist, year)) in groups.into_iter().zip(names) {
        let dir = &dirs[&key];
        let first = &tracks[idx[0]];
        let mut genres: Vec<String> = Vec::new();
        for &i in &idx {
            // One name per genre however it was spelled; "Hip-Hop/Rap" and
            // "Pop, Rock" are two each (Anton 12.12).
            let raw = &tracks[i].tags.genre;
            let whole = super::tags::canonical_genre(raw);
            let parts: Vec<String> = if whole == "Rap & Hip-Hop" && raw.contains('/') {
                vec![whole]
            } else {
                raw.split([';', '\0', '/', ',']).map(str::trim).filter(|g| !g.is_empty()).map(super::tags::canonical_genre).collect()
            };
            for g in parts {
                if !genres.iter().any(|x| x.eq_ignore_ascii_case(&g)) {
                    genres.push(g);
                }
            }
        }
        // The best format of its files names the album.
        let best = idx
            .iter()
            .map(|&i| &tracks[i])
            .max_by_key(|t| (!t.tags.dsd.is_empty(), t.tags.sample_rate, t.tags.bits))
            .unwrap();
        let tag = format_tag(&best.tags, &best.path);
        let cover_from = idx.iter().copied().find(|&i| tracks[i].tags.art).map(CoverSrc::Track).or_else(|| {
            folder_art(dir).or_else(|| cuesheet::real(Path::new(&first.path)).parent().and_then(folder_art)).map(CoverSrc::File)
        });
        let id = hash(&key);
        let cover = cover_from.as_ref().map(|src| {
            let (from, when) = match src {
                CoverSrc::Track(i) => (tracks[*i].path.clone(), tracks[*i].mtime),
                CoverSrc::File(f) => (f.display().to_string(), std::fs::metadata(f).map(|m| secs(m.modified())).unwrap_or(0)),
            };
            format!("/api/lib/cover/{id}?v={}", &hash(&format!("{from}{when}"))[..8])
        });
        let mut hay = format!("{title} {artist} {year} {}", genres.join(" "));
        for &i in &idx {
            let t = &tracks[i].tags;
            hay.push_str(&format!(" {} {} {}", t.title, t.artist, t.composer));
        }
        albums.push(Album {
            id,
            title,
            artist,
            year,
            genres,
            duration_s: idx.iter().map(|&i| tracks[i].tags.duration_s).sum(),
            hi_res: hi_res(&best.tags),
            dsd: !best.tags.dsd.is_empty(),
            added: idx.iter().map(|&i| tracks[i].added).max().unwrap_or(0),
            folder: dir.display().to_string(),
            tag,
            cover,
            cover_from,
            hay: hay.to_lowercase(),
            tracks: idx,
        });
    }
    let by_id = albums.iter().enumerate().map(|(i, a)| (a.id.clone(), i)).collect();
    let mut album_of = vec![0; tracks.len()];
    for (a, al) in albums.iter().enumerate() {
        for &i in &al.tracks {
            album_of[i] = a;
        }
    }
    let dupes = dupes::find(&tracks, &albums, &album_of, roots);
    Built { tracks, albums, by_id, album_of, dupes }
}

/// Every word of `q` is somewhere in `hay`.
fn matches(hay: &str, words: &[String]) -> bool {
    words.iter().all(|w| hay.contains(w.as_str()))
}

/// The words of a search (the rules' `library_search_words`); without their
/// answer, the query's words in lower case.
fn words(q: Option<&str>) -> Vec<String> {
    let q = q.unwrap_or("");
    if q.trim().is_empty() {
        return Vec::new();
    }
    super::rule::call("library_search_words", &json!({ "q": q }))
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_else(|| q.to_lowercase().split_whitespace().map(str::to_string).collect())
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AlbumQuery {
    pub q: Option<String>,
    pub genre: Option<String>,
    pub artist: Option<String>,
    pub hi_res: bool,
    pub dsd: bool,
    /// "added" (the default), "title", "artist", "year".
    pub sort: Option<String>,
    /// Show the copies too (DUPES: SHOWN); by default only main copies.
    pub dupes: bool,
}

impl Index {
    pub fn open(file: Option<PathBuf>, covers: Option<PathBuf>) -> Arc<Index> {
        Self::open_in(file, covers, Vec::new())
    }

    /// Opened for the music folders `roots` (the first is the preferred one).
    pub fn open_in(file: Option<PathBuf>, covers: Option<PathBuf>, roots: Vec<PathBuf>) -> Arc<Index> {
        let tracks: Vec<Track> =
            file.as_ref().and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let identity = super::identity::Identity::open(file.as_ref().map(|f| f.with_file_name("library-identity.json")));
        let names = super::names::Names::open(file.as_ref().map(|f| f.with_file_name("library-names.json")));
        Arc::new(Index {
            identity,
            names,
            naming: std::sync::atomic::AtomicBool::new(false),
            on_moves: Mutex::new(None),
            printing: std::sync::atomic::AtomicBool::new(false),
            file,
            covers,
            built: RwLock::new(Arc::new(group(tracks, &roots))),
            rev: AtomicU64::new(1),
            unread: Mutex::new(HashMap::new()),
            roots: Mutex::new(roots),
            scan: Mutex::new(Scan::default()),
            done: AtomicUsize::new(0),
            total: AtomicUsize::new(0),
        })
    }

    fn built(&self) -> Arc<Built> {
        self.built.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// The lists change: `built` replaced, and the revision moves on.
    fn set_built(&self, b: Built) {
        *self.built.write().unwrap_or_else(|p| p.into_inner()) = Arc::new(b);
        self.rev.fetch_add(1, Ordering::SeqCst);
    }

    /// The revision of the lists (it moves only when they change).
    pub fn rev(&self) -> u64 {
        self.rev.load(Ordering::SeqCst)
    }

    /// Scan `roots` on a thread of its own, unless one runs (then once more
    /// after it, for the folders as they are now). Asked for by the user: it
    /// shows, also when a quiet one is running.
    pub fn rescan(self: &Arc<Self>, roots: impl Fn() -> Vec<PathBuf> + Send + 'static) {
        self.rescan_as(false, roots);
    }

    /// A scan of the app's own (a move followed): quiet until it finds files
    /// to read.
    pub fn rescan_quiet(self: &Arc<Self>, roots: impl Fn() -> Vec<PathBuf> + Send + 'static) {
        self.rescan_as(true, roots);
    }

    fn rescan_as(self: &Arc<Self>, quiet: bool, roots: impl Fn() -> Vec<PathBuf> + Send + 'static) {
        {
            let mut s = self.scan.lock().unwrap_or_else(|p| p.into_inner());
            if s.running {
                s.again = true;
                if !quiet {
                    s.quiet = false;
                }
                return;
            }
            s.running = true;
            s.quiet = quiet;
        }
        let me = self.clone();
        std::thread::Builder::new()
            .name("library-scan".into())
            .spawn(move || loop {
                let r = me.scan_now(&roots());
                let mut s = me.scan.lock().unwrap_or_else(|p| p.into_inner());
                s.error = r.err();
                s.last = Some(Instant::now());
                if !std::mem::take(&mut s.again) {
                    s.running = false;
                    s.quiet = false;
                    drop(s);
                    me.print_all();
                    break;
                }
            })
            .ok();
    }

    /// The tracks in `dir` and every folder under it (as last scanned).
    pub fn tracks_under(&self, dir: &Path) -> Vec<Track> {
        self.built().tracks.iter().filter(|t| Path::new(&t.path).starts_with(dir)).cloned().collect()
    }

    /// Tracks by path as the lists show them, with their album (id, artist,
    /// cover) and when they came; None for a path the library does not have.
    pub fn tracks_by_path(&self, paths: &[&str]) -> Vec<Option<Value>> {
        let b = self.built();
        let at: HashMap<&str, usize> = b.tracks.iter().enumerate().map(|(i, t)| (t.path.as_str(), i)).collect();
        let idx: Vec<Option<usize>> = paths.iter().map(|p| at.get(p).copied()).collect();
        let found: Vec<usize> = idx.iter().flatten().copied().collect();
        let mut shown: HashMap<usize, (super::names::Name, String)> =
            found.iter().copied().zip(self.shown_names(&b, &found)).filter_map(|(i, s)| Some((i, s?))).collect();
        idx.into_iter()
            .map(|i| {
                i.map(|i| {
                    let mut v = Self::track_json(&b, i, shown.remove(&i).as_ref());
                    let a = &b.albums[b.album_of[i]];
                    v["albumId"] = json!(a.id);
                    v["albumArtist"] = json!(a.artist);
                    v["cover"] = json!(a.cover);
                    v["year"] = json!(a.year);
                    v["added"] = json!(b.tracks[i].added);
                    v
                })
            })
            .collect()
    }

    /// The paths of the tracks shown (copies hidden), newest first, added at
    /// `since` or later (0: all).
    pub fn paths_since(&self, since: u64) -> Vec<String> {
        let b = self.built();
        let mut v: Vec<(u64, &str)> =
            b.tracks.iter().enumerate().filter(|(i, t)| !b.dupes.hidden[*i] && t.added >= since).map(|(_, t)| (t.added, t.path.as_str())).collect();
        v.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
        v.into_iter().map(|(_, p)| p.to_string()).collect()
    }

    /// Scan when it never was, or long ago.
    pub fn freshen(self: &Arc<Self>, roots: impl Fn() -> Vec<PathBuf> + Send + 'static) {
        let stale = {
            let s = self.scan.lock().unwrap_or_else(|p| p.into_inner());
            !s.running && s.last.is_none_or(|t| t.elapsed() > FRESH)
        };
        if stale {
            self.rescan_as(true, roots);
        }
    }

    /// The scan itself, on this thread.
    pub fn scan_now(&self, roots: &[PathBuf]) -> Result<(), String> {
        let (mut files, mut cues) = (Vec::new(), Vec::new());
        for r in roots {
            walk(r, 0, &mut files, &mut cues);
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));
        files.dedup_by(|a, b| a.0 == b.0);
        let before = self.built();
        let known: HashMap<&str, &Track> = before.tracks.iter().map(|t| (t.path.as_str(), t)).collect();
        let unread = self.unread.lock().unwrap_or_else(|p| p.into_inner()).clone();
        // A file the index has as it is now: not read again. A FLAC from an
        // index older than its audio MD5 is read once more.
        let kept = |k: &Track, path: &str, size: u64, mtime: u64| {
            k.size == size && k.mtime == mtime && !(k.tags.md5.is_none() && library_tags::is_flac(Path::new(path))) && k.tags.kbps.is_some()
        };
        let failed_before = |path: &str, size: u64, mtime: u64| unread.get(path) == Some(&(size, mtime));
        // Something to read: the scan says so from now on.
        let todo = files
            .iter()
            .filter(|(path, meta)| {
                let (size, mtime) = (meta.len(), secs(meta.modified()));
                !known.get(path.as_str()).is_some_and(|k| kept(k, path, size, mtime)) && !failed_before(path, size, mtime)
            })
            .count();
        if todo > 0 {
            self.scan.lock().unwrap_or_else(|p| p.into_inner()).quiet = false;
        }
        self.total.store(files.len(), Ordering::Relaxed);
        self.done.store(0, Ordering::Relaxed);
        let failed: Mutex<HashMap<String, (u64, u64)>> = Mutex::new(HashMap::new());
        let tracks: Vec<Track> = files
            .par_iter()
            .filter_map(|(path, meta)| {
                let size = meta.len();
                let mtime = secs(meta.modified());
                let t = match known.get(path.as_str()) {
                    Some(k) if kept(k, path, size, mtime) => Some((*k).clone()),
                    None if failed_before(path, size, mtime) => {
                        failed.lock().unwrap_or_else(|p| p.into_inner()).insert(path.clone(), (size, mtime));
                        None
                    }
                    k => match library_tags::read(Path::new(path)) {
                        Ok(tags) => Some(Track {
                            path: path.clone(),
                            size,
                            mtime,
                            // Copied in: its creation is when it came.
                            added: k.map(|k| k.added).unwrap_or_else(|| match secs(meta.created()) {
                                0 => mtime,
                                c => c,
                            }),
                            // Its id, kept until identity.rs says otherwise.
                            id: k.map(|k| k.id.clone()).unwrap_or_default(),
                            tags,
                        }),
                        Err(e) => {
                            crate::aelog!("[LIBRARY]: {e}");
                            failed.lock().unwrap_or_else(|p| p.into_inner()).insert(path.clone(), (size, mtime));
                            None
                        }
                    },
                };
                self.done.fetch_add(1, Ordering::Relaxed);
                t
            })
            .collect();
        drop(known);
        // Only the files still there and still unreadable are remembered.
        *self.unread.lock().unwrap_or_else(|p| p.into_inner()) = failed.into_inner().unwrap_or_else(|p| p.into_inner());
        let mut tracks = with_sheets(tracks, &cues);
        let moves = self.identity.reconcile(&before.tracks, &mut tracks);
        let changed = tracks.len() != before.tracks.len()
            || tracks.iter().zip(before.tracks.iter()).any(|(a, b)| a.path != b.path || a.mtime != b.mtime || a.size != b.size || a.tags != b.tags || a.id != b.id);
        drop(before);
        let roots_moved = {
            let mut r = self.roots.lock().unwrap_or_else(|p| p.into_inner());
            let moved = r.as_slice() != roots;
            *r = roots.to_vec();
            moved
        };
        if changed {
            self.save(&tracks);
        }
        if changed || roots_moved {
            self.set_built(group(tracks, roots));
        }
        self.tell_moves(&moves);
        Ok(())
    }

    /// What is told of the moves a scan or a print finds.
    pub fn on_moves(&self, f: super::organizer::OnMoved) {
        *self.on_moves.lock().unwrap_or_else(|p| p.into_inner()) = Some(f);
    }

    fn tell_moves(&self, moves: &[(String, String)]) {
        if moves.is_empty() {
            return;
        }
        let f = self.on_moves.lock().unwrap_or_else(|p| p.into_inner()).clone();
        if let Some(f) = f {
            f(moves);
        }
    }

    /// Prints the sound of the tracks not printed yet, one file at a time on
    /// a thread of its own (one such thread at once). A new file that sounds
    /// as a track gone takes that track's id: its plays and rows follow.
    pub fn print_all(self: &Arc<Self>) {
        if self.printing.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        std::thread::Builder::new()
            .name("library-prints".into())
            .spawn(move || {
                let todo = me.identity.to_print(&me.built().tracks);
                let mut joined = Vec::new();
                for (id, path, size, mtime) in todo {
                    // A CUE sheet's track: its sound is part of another file.
                    if crate::audio::cuesheet::sheet_of(Path::new(&path)).is_some() {
                        continue;
                    }
                    let raw = super::organizer::print_raw(Path::new(&path), 40).map(|p| p.0).unwrap_or_default();
                    if raw.is_empty() {
                        // Kept as printed (empty): not decoded again until it changes.
                        me.identity.printed(&id, &path, size, mtime, &[]);
                        continue;
                    }
                    if let Some((from, to, _)) = me.identity.printed(&id, &path, size, mtime, &raw) {
                        joined.push((from, to));
                    }
                }
                if !joined.is_empty() {
                    me.take_ids();
                    me.tell_moves(&joined);
                }
                me.printing.store(false, Ordering::SeqCst);
                me.name_all();
            })
            .ok();
    }

    /// Looks up the names of the tracks not named yet (names.rs), one after
    /// another at MusicBrainz's pace, on a thread of its own (one at once).
    /// Offline or refused: it stops, and tries again after the next scan.
    pub fn name_all(self: &Arc<Self>) {
        if !self.names.on() || self.naming.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        std::thread::Builder::new()
            .name("library-names".into())
            .spawn(move || {
                let cache = me.file.as_ref().map(|f| f.with_file_name("organizer").join("cache")).unwrap_or_else(|| std::env::temp_dir().join("aura-names"));
                match super::organizer::services(cache) {
                    Ok(services) => {
                        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                        let todo: Vec<Track> = me
                            .built()
                            .tracks
                            .iter()
                            .filter(|t| me.names.wanted(&t.id, now) && crate::audio::cuesheet::sheet_of(Path::new(&t.path)).is_none())
                            .cloned()
                            .collect();
                        for t in todo {
                            if !me.names.on() {
                                break;
                            }
                            let k = aura_organizer::identify::Known {
                                duration: (t.tags.duration_s > 0.0).then_some(t.tags.duration_s),
                                mb_recording: None,
                                artist: t.tags.artist.clone(),
                                title: t.tags.title.clone(),
                                stem: Path::new(&t.path).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
                                fingerprint: super::organizer::print_file(Path::new(&t.path)),
                            };
                            match aura_organizer::identify::candidates(&services, &k) {
                                Ok((_, c)) => {
                                    let best = aura_organizer::identify::choose(&c, k.duration, &HashMap::new());
                                    me.names.found(&t.id, best.as_ref().and_then(super::names::name_of));
                                }
                                Err(e) => {
                                    crate::aelog!("[LIBRARY]: names: {e}");
                                    if !e.contains("busy") {
                                        break;
                                    }
                                    std::thread::sleep(Duration::from_secs(5));
                                }
                            }
                        }
                    }
                    Err(e) => crate::aelog!("[LIBRARY]: names: {e}"),
                }
                me.naming.store(false, Ordering::SeqCst);
            })
            .ok();
    }

    /// The index takes the ids identity.rs holds (after a join by sound).
    fn take_ids(&self) {
        let b = self.built();
        let tracks: Vec<Track> = b
            .tracks
            .iter()
            .map(|t| Track { id: self.identity.id_of(&t.path).unwrap_or_else(|| t.id.clone()), ..t.clone() })
            .collect();
        drop(b);
        self.save(&tracks);
        let roots = self.roots.lock().unwrap_or_else(|p| p.into_inner()).clone();
        self.set_built(group(tracks, &roots));
    }

    /// A track by its id, as the lists show it (None: not on the disk now).
    pub fn track_by_id(&self, id: &str) -> Option<Value> {
        let path = self.identity.path_of(id)?;
        self.tracks_by_path(&[path.as_str()]).pop().flatten()
    }

    /// `gone` left the disk (moved to the Recycle Bin): out of the index now,
    /// without waiting for a scan.
    pub fn forget(&self, gone: &[String]) {
        if gone.is_empty() {
            return;
        }
        let gone: std::collections::HashSet<&str> = gone.iter().map(String::as_str).collect();
        let b = self.built();
        let tracks: Vec<Track> = b.tracks.iter().filter(|t| !gone.contains(t.path.as_str())).cloned().collect();
        drop(b);
        self.save(&tracks);
        let roots = self.roots.lock().unwrap_or_else(|p| p.into_inner()).clone();
        self.set_built(group(tracks, &roots));
    }

    /// The Duplicates page, for the files inside `scope` (all without one).
    pub fn dupes_page(&self, scope: Option<&str>) -> Value {
        let b = self.built();
        let mut v = dupes::page(&b.dupes, &b.tracks, &b.albums, &b.album_of, scope.map(Path::new));
        v["roots"] = json!(self.roots.lock().unwrap_or_else(|p| p.into_inner()).clone());
        v
    }

    /// How many other copies each of `paths` has (0: none, or not in the index).
    pub fn copy_counts(&self, paths: &[&str]) -> Vec<usize> {
        let b = self.built();
        let at: HashMap<&str, usize> = b.tracks.iter().enumerate().map(|(i, t)| (t.path.as_str(), i)).collect();
        paths
            .iter()
            .map(|p| at.get(p).and_then(|i| b.dupes.group_of.get(i)).map_or(0, |&g| b.dupes.groups[g].members.len() - 1))
            .collect()
    }

    /// What the index knows of `path`: its size and time, and whether another
    /// copy of it that is not in `going` is still on the disk.
    pub fn copy_check(&self, path: &str, going: &std::collections::HashSet<String>) -> Result<(u64, u64), String> {
        let b = self.built();
        let i = b.tracks.iter().position(|t| t.path == path).ok_or("not in the library index")?;
        let g = *b.dupes.group_of.get(&i).ok_or("it has no copy")?;
        let other = b.dupes.groups[g]
            .members
            .iter()
            .filter(|&&m| m != i)
            .map(|&m| &b.tracks[m])
            .any(|t| !going.contains(&t.path) && std::fs::metadata(&t.path).is_ok_and(|m| m.len() == t.size));
        if !other {
            return Err("the last copy stays".into());
        }
        Ok((b.tracks[i].size, b.tracks[i].mtime))
    }

    fn save(&self, tracks: &[Track]) {
        let Some(file) = &self.file else { return };
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = file.with_extension("json.tmp");
        let ok = serde_json::to_vec(tracks).ok().is_some_and(|b| std::fs::write(&tmp, b).is_ok());
        if !ok || std::fs::rename(&tmp, file).is_err() {
            crate::aelog!("[LIBRARY] the library index was not saved");
        }
    }

    pub fn status(&self) -> Value {
        let b = self.built();
        let s = self.scan.lock().unwrap_or_else(|p| p.into_inner());
        json!({
            "scanning": s.running,
            // A scan of its own that has found nothing to read: not shown.
            "quiet": s.running && s.quiet,
            // Moves only when the lists change: a page draws them again then.
            "rev": self.rev(),
            "done": self.done.load(Ordering::Relaxed),
            "total": self.total.load(Ordering::Relaxed),
            "scanned": s.last.is_some(),
            "error": s.error,
            "tracks": b.tracks.len(),
            "albums": b.albums.len(),
            // Copies hidden from the lists (not the main copy of their track).
            "copies": b.dupes.hidden_count(),
            // Albums folded into another's card.
            "albumCopies": (0..b.albums.len()).filter(|&a| b.dupes.album_hidden(a)).count(),
            // The last move of a track the library saw (pages follow them: lib_moves).
            "moveSeq": self.identity.moves_since(u64::MAX).1,
            // Tracks whose sound is printed, of all.
            "prints": self.identity.progress().0,
            // Tracks named by MusicBrainz, and looked up.
            "named": self.names.progress().0,
        })
    }

    fn album_json(b: &Built, ai: usize) -> Value {
        let a = &b.albums[ai];
        let mut v = json!({
            "id": a.id, "title": a.title, "artist": a.artist, "year": a.year, "genres": a.genres,
            "tracks": a.tracks.len(), "durationS": a.duration_s, "tag": a.tag, "hiRes": a.hi_res,
            "dsd": a.dsd, "added": a.added, "cover": a.cover, "folder": a.folder,
        });
        // The same album elsewhere: the card shown names the others (×N);
        // a folded one names the one shown.
        if let Some(&k) = b.dupes.album_twin.get(&ai) {
            let t = &b.dupes.twins[k];
            if t.main == ai {
                v["copies"] = json!(t.copies.len());
                v["copyFolders"] = json!(t.copies.iter().map(|&c| b.albums[c].folder.clone()).collect::<Vec<_>>());
            } else {
                v["copyOf"] = json!(b.albums[t.main].id);
            }
        }
        v
    }

    pub fn albums(&self, q: &AlbumQuery) -> Value {
        let b = self.built();
        let w = words(q.q.as_deref());
        let mut list: Vec<usize> = (0..b.albums.len())
            .filter(|&i| q.dupes || !b.dupes.album_hidden(i))
            .filter(|&i| {
                let a = &b.albums[i];
                matches(&a.hay, &w)
                    && q.genre.as_ref().is_none_or(|g| a.genres.iter().any(|x| x.eq_ignore_ascii_case(g)))
                    && q.artist.as_ref().is_none_or(|n| a.artist.eq_ignore_ascii_case(n))
                    && (!q.hi_res || a.hi_res)
                    && (!q.dsd || a.dsd)
            })
            .collect();
        let key = |s: &str| s.to_lowercase();
        let al = |i: usize| &b.albums[i];
        match q.sort.as_deref().unwrap_or("added") {
            "title" => list.sort_by_key(|&i| key(&al(i).title)),
            "artist" => list.sort_by_key(|&i| (key(&al(i).artist), al(i).year.clone(), key(&al(i).title))),
            "year" => list.sort_by(|&x, &y| al(y).year.cmp(&al(x).year).then_with(|| key(&al(x).title).cmp(&key(&al(y).title)))),
            _ => list.sort_by(|&x, &y| al(y).added.cmp(&al(x).added).then_with(|| key(&al(x).title).cmp(&key(&al(y).title)))),
        }
        Value::Array(list.into_iter().map(|i| Self::album_json(&b, i)).collect())
    }

    /// The names to show for tracks `idx` (names.rs), in one call of the rules.
    fn shown_names(&self, b: &Built, idx: &[usize]) -> Vec<Option<(super::names::Name, String)>> {
        let items: Vec<(&str, &str, &str)> = idx.iter().map(|&i| {
            let t = &b.tracks[i];
            (t.id.as_str(), t.tags.title.as_str(), t.tags.artist.as_str())
        }).collect();
        self.names.shown(&items)
    }

    fn track_json(b: &Built, i: usize, shown: Option<&(super::names::Name, String)>) -> Value {
        let t = &b.tracks[i];
        let mut v = json!({
            "path": t.path, "id": t.id, "title": t.tags.title, "artist": t.tags.artist, "album": t.tags.album,
            "trackNo": t.tags.track_no, "discNo": t.tags.disc_no, "durationS": t.tags.duration_s,
            "tag": format_tag(&t.tags, &t.path), "hiRes": hi_res(&t.tags),
            "kbps": t.tags.kbps.unwrap_or(0), "mode": t.tags.mode, "rate": t.tags.sample_rate,
        });
        // The names its makers gave it (names.rs), the file's own kept beside.
        if let Some((n, title)) = shown {
            v["fileTitle"] = json!(t.tags.title);
            v["fileArtist"] = json!(t.tags.artist);
            v["title"] = json!(title);
            v["artist"] = json!(n.artist);
            v["mbid"] = json!(n.mbid);
        }
        // Its copies elsewhere (×N); a hidden copy names its main one.
        let copies = b.dupes.copies_of(&b.tracks, i);
        if !copies.is_empty() {
            v["copies"] = json!(copies);
            if b.dupes.hidden[i] {
                v["copyOf"] = json!(b.tracks[b.dupes.groups[b.dupes.group_of[&i]].main].path);
            }
        }
        v
    }

    pub fn album(&self, id: &str) -> Result<Value, String> {
        let b = self.built();
        let a = b.by_id.get(id).map(|&i| &b.albums[i]).ok_or("No such album")?;
        let mut v = Self::album_json(&b, b.by_id[id]);
        let shown = self.shown_names(&b, &a.tracks);
        v["list"] = Value::Array(a.tracks.iter().zip(&shown).map(|(&i, s)| Self::track_json(&b, i, s.as_ref())).collect());
        Ok(v)
    }

    /// Album artists, with how many albums each and one cover.
    pub fn artists(&self, q: Option<&str>, dupes: bool) -> Value {
        let b = self.built();
        let w = words(q);
        let mut by: BTreeMap<String, (String, usize, usize, Option<String>)> = BTreeMap::new();
        for (ai, a) in b.albums.iter().enumerate() {
            if a.artist.is_empty() || !matches(&a.artist.to_lowercase(), &w) || (!dupes && b.dupes.album_hidden(ai)) {
                continue;
            }
            let e = by.entry(a.artist.to_lowercase()).or_insert_with(|| (a.artist.clone(), 0, 0, None));
            e.1 += 1;
            e.2 += Self::shown_tracks(&b, a, dupes);
            if e.3.is_none() {
                e.3 = a.cover.clone();
            }
        }
        Value::Array(by.into_values().map(|(name, albums, tracks, cover)| json!({ "name": name, "albums": albums, "tracks": tracks, "cover": cover })).collect())
    }

    /// Genres, the most albums first.
    /// An album's tracks as counted: without the hidden copies, unless shown.
    fn shown_tracks(b: &Built, a: &Album, dupes: bool) -> usize {
        if dupes { a.tracks.len() } else { a.tracks.iter().filter(|&&i| !b.dupes.hidden[i]).count() }
    }

    pub fn genres(&self, dupes: bool) -> Value {
        let b = self.built();
        let mut by: HashMap<String, (String, usize, usize, Option<String>)> = HashMap::new();
        for (ai, a) in b.albums.iter().enumerate() {
            if !dupes && b.dupes.album_hidden(ai) {
                continue;
            }
            for g in &a.genres {
                let e = by.entry(g.to_lowercase()).or_insert_with(|| (g.clone(), 0, 0, None));
                e.1 += 1;
                e.2 += Self::shown_tracks(&b, a, dupes);
                if e.3.is_none() {
                    e.3 = a.cover.clone();
                }
            }
        }
        let mut v: Vec<_> = by.into_values().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
        Value::Array(v.into_iter().map(|(name, albums, tracks, cover)| json!({ "name": name, "albums": albums, "tracks": tracks, "cover": cover })).collect())
    }

    /// Albums, artists and tracks that have every word of `q`.
    pub fn search(&self, q: &str, dupes: bool) -> Value {
        let w = words(Some(q));
        if w.is_empty() {
            return json!({ "albums": [], "artists": [], "tracks": [] });
        }
        let b = self.built();
        let albums: Vec<Value> = (0..b.albums.len())
            .filter(|&i| (dupes || !b.dupes.album_hidden(i)) && matches(&b.albums[i].hay, &w))
            .take(48)
            .map(|i| Self::album_json(&b, i))
            .collect();
        let shown_idx: Vec<usize> = (0..b.tracks.len()).filter(|&i| dupes || !b.dupes.hidden[i]).collect();
        let shown = self.shown_names(&b, &shown_idx);
        let tracks: Vec<Value> = shown_idx
            .iter()
            .zip(&shown)
            .filter(|(&i, s)| {
                let g = &b.tracks[i].tags;
                let n = s.as_ref().map(|(n, _)| format!(" {} {}", n.title, n.artist)).unwrap_or_default();
                matches(&format!("{} {} {} {}{n}", g.title, g.artist, g.album, g.composer).to_lowercase(), &w)
            })
            .take(100)
            .map(|(&i, s)| Self::track_json(&b, i, s.as_ref()))
            .collect();
        json!({ "albums": albums, "artists": self.artists(Some(q), dupes), "tracks": tracks })
    }

    /// An album's cover, small, as JPEG; made once and kept in `covers/`.
    pub fn cover(&self, id: &str) -> Option<Vec<u8>> {
        let b = self.built();
        let a = b.by_id.get(id).map(|&i| &b.albums[i])?;
        let v = a.cover.as_deref()?.rsplit('=').next()?.to_string();
        let kept = self.covers.as_ref().map(|d| d.join(format!("{id}-{v}.jpg")));
        if let Some(bytes) = kept.as_ref().and_then(|k| std::fs::read(k).ok()) {
            return Some(bytes);
        }
        let raw = match a.cover_from.as_ref()? {
            CoverSrc::Track(i) => crate::player::probe::probe_cover(Path::new(&b.tracks[*i].path))?.0,
            CoverSrc::File(f) => std::fs::read(f).ok()?,
        };
        let small = shrink(&raw).unwrap_or(raw);
        if let Some(k) = kept {
            if let Some(d) = k.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(k, &small);
        }
        Some(small)
    }
}

/// A picture made `COVER_SIDE` on its longer side (never larger), as JPEG.
fn shrink(raw: &[u8]) -> Option<Vec<u8>> {
    let img = image::load_from_memory(raw).ok()?;
    let img = if img.width() > COVER_SIDE || img.height() > COVER_SIDE { img.thumbnail(COVER_SIDE, COVER_SIDE) } else { img };
    let mut out = Vec::new();
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85);
    img.to_rgb8().write_with_encoder(enc).ok()?;
    Some(out)
}

/// The tracks of the CUE sheets `cues` in place of the files they cut: a file
/// a sheet cuts into two tracks or more leaves the list, each of its tracks
/// comes in under its own path (`cuesheet::track_path`), with the sheet's
/// names over the file's tags. A track has no audio MD5 of its own (its
/// file's would make the tracks of one side copies of each other).
fn with_sheets(mut tracks: Vec<Track>, cues: &[PathBuf]) -> Vec<Track> {
    if cues.is_empty() {
        return tracks;
    }
    let key = |p: &Path| p.display().to_string().to_lowercase();
    let mut cut: HashMap<String, ()> = HashMap::new();
    let mut add = Vec::new();
    // Each sheet with the files it cuts in two tracks or more.
    let sheets: Vec<(&PathBuf, cuesheet::Sheet, Vec<PathBuf>)> = cues
        .iter()
        .filter_map(|cue| {
            let sheet = cuesheet::read(cue).ok()?;
            let mut files: Vec<PathBuf> = sheet.tracks.iter().map(|t| t.file.clone()).collect();
            files.dedup();
            files.retain(|f| sheet.tracks.iter().filter(|t| &t.file == f).count() > 1);
            (!files.is_empty()).then_some((cue, sheet, files))
        })
        .collect();
    let images: std::collections::HashSet<String> = sheets.iter().flat_map(|(_, _, f)| f.iter().map(|f| key(f))).collect();
    for (cue, sheet, files) in &sheets {
        // A folder that has its tracks as files of their own besides the
        // image (a rip kept both ways) keeps them, and its image whole.
        let dir = cue.parent().map(|d| key(d)).unwrap_or_default();
        if tracks.iter().any(|t| {
            let p = Path::new(&t.path);
            p.parent().map(|d| key(d)) == Some(dir.clone()) && !images.contains(&key(p))
        }) {
            continue;
        }
        let cue_mtime = std::fs::metadata(cue).map(|m| secs(m.modified())).unwrap_or(0);
        for file in files {
            let ts: Vec<&cuesheet::Track> = sheet.tracks.iter().filter(|t| &t.file == file).collect();
            let k = key(file);
            let base = match tracks.iter().find(|t| key(Path::new(&t.path)) == k) {
                Some(t) => t.clone(),
                None => {
                    let Ok(meta) = std::fs::metadata(file) else { continue };
                    let Ok(tags) = library_tags::read(file) else { continue };
                    let mtime = secs(meta.modified());
                    Track { path: file.display().to_string(), size: meta.len(), mtime, added: mtime, id: String::new(), tags }
                }
            };
            cut.insert(k, ());
            let ext = file.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
            for t in ts {
                let mut tags = base.tags.clone();
                let end_s = t.end.map(|e| e as f64 / cuesheet::CD_FPS as f64).unwrap_or(base.tags.duration_s);
                tags.duration_s = (end_s - t.start as f64 / cuesheet::CD_FPS as f64).max(0.0);
                tags.track_no = t.number;
                tags.md5 = Some(String::new());
                let pick = |a: &str, b: &str| if a.is_empty() { b.to_string() } else { a.to_string() };
                if !t.title.is_empty() {
                    tags.title = t.title.clone();
                }
                tags.artist = pick(&t.performer, &pick(&sheet.performer, &tags.artist));
                tags.album = pick(&sheet.title, &tags.album);
                tags.album_artist = pick(&sheet.performer, &tags.album_artist);
                tags.composer = pick(&t.composer, &tags.composer);
                tags.genre = pick(&sheet.genre, &tags.genre);
                tags.year = pick(&sheet.date, &tags.year);
                if sheet.disc_no > 0 {
                    tags.disc_no = sheet.disc_no;
                }
                add.push(Track {
                    path: cuesheet::track_path(cue, t.number, &ext).display().to_string(),
                    size: base.size,
                    mtime: base.mtime.max(cue_mtime),
                    added: base.added,
                    id: String::new(),
                    tags,
                });
            }
        }
    }
    tracks.retain(|t| !cut.contains_key(&key(Path::new(&t.path))));
    tracks.extend(add);
    tracks.sort_by(|a, b| a.path.cmp(&b.path));
    tracks
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<(String, std::fs::Metadata)>, cues: &mut Vec<PathBuf>) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if is_hidden(&e.file_name().to_string_lossy()) {
            continue;
        }
        let p = e.path();
        let Ok(meta) = std::fs::metadata(&p) else { continue };
        if meta.is_dir() {
            walk(&p, depth + 1, out, cues);
        } else if is_audio(&p) && !is_render(&p) {
            out.push((p.display().to_string(), meta));
        } else if cuesheet::is_sheet(&p) {
            cues.push(p);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A stereo WAV of silence.
    pub fn write_wav(p: &Path, rate: u32, bits: u16, frames: u32) {
        let block = 2 * bits / 8;
        let data = frames * block as u32;
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * block as u32).to_le_bytes());
        b.extend_from_slice(&block.to_le_bytes());
        b.extend_from_slice(&bits.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data.to_le_bytes());
        b.resize(b.len() + data as usize, 0);
        std::fs::write(p, b).unwrap();
    }

    pub struct Tree(pub PathBuf);
    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn tree(name: &str) -> Tree {
        let d = std::env::temp_dir().join(format!("aura-idx-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for sub in ["Alpha", "Beta/CD1", "Beta/CD2", ".hidden"] {
            std::fs::create_dir_all(d.join("music").join(sub)).unwrap();
        }
        write_wav(&d.join("music/Alpha/01 One.wav"), 96_000, 24, 960);
        write_wav(&d.join("music/Alpha/02 Two.wav"), 96_000, 24, 960);
        write_wav(&d.join("music/Beta/CD1/01 Three.wav"), 44_100, 16, 441);
        write_wav(&d.join("music/Beta/CD2/01 Four.wav"), 44_100, 16, 441);
        write_wav(&d.join("music/.hidden/x.wav"), 44_100, 16, 441);
        write_wav(&d.join("music/Alpha/01 One [AE \u{b7} 96k \u{b7} 1G].wav"), 96_000, 24, 960);
        std::fs::write(d.join("music/Beta/cover.jpg"), b"not really").unwrap();
        Tree(d)
    }

    #[test]
    fn folders_make_albums_discs_join_theirs_and_formats_name_them() {
        let t = tree("albums");
        let idx = Index::open(Some(t.0.join("state/index.json")), None);
        idx.scan_now(&[t.0.join("music")]).unwrap();
        let all = idx.albums(&AlbumQuery { sort: Some("title".into()), ..Default::default() });
        let all = all.as_array().unwrap();
        assert_eq!(all.len(), 2, "{all:?}");
        assert_eq!(all[0]["title"], "Alpha");
        assert_eq!(all[0]["tag"], "24/96");
        assert_eq!(all[0]["hiRes"], true);
        assert!(all[0]["cover"].is_null());
        assert_eq!(all[1]["title"], "Beta");
        assert_eq!(all[1]["tracks"], 2, "CD1 and CD2 are one album");
        assert_eq!(all[1]["tag"], "16/44.1");
        assert!(all[1]["cover"].as_str().unwrap().starts_with("/api/lib/cover/"));
        let hi = idx.albums(&AlbumQuery { hi_res: true, ..Default::default() });
        assert_eq!(hi.as_array().unwrap().len(), 1);
        let one = idx.album(all[0]["id"].as_str().unwrap()).unwrap();
        let names: Vec<_> = one["list"].as_array().unwrap().iter().map(|x| x["title"].as_str().unwrap().to_string()).collect();
        assert_eq!(names, ["01 One", "02 Two"]);
        let found = idx.search("four", false);
        assert_eq!(found["tracks"].as_array().unwrap().len(), 1);
        assert_eq!(found["albums"][0]["title"], "Beta");
        assert!(idx.search("alpha nothing", false)["albums"].as_array().unwrap().is_empty(), "every word must match");
    }

    #[test]
    fn a_side_with_its_cuesheet_is_an_album_of_its_tracks() {
        let t = Tree(std::env::temp_dir().join(format!("aura-lib-cuesheet-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&t.0);
        let dir = t.0.join("music/Vinyl");
        std::fs::create_dir_all(&dir).unwrap();
        // 10 s at 44.1k; the sheet names a .wav that is there.
        write_wav(&dir.join("Side A.wav"), 44_100, 16, 441_000);
        std::fs::write(
            dir.join("Side A.cue"),
            "PERFORMER \"Band\"
TITLE \"Record\"
FILE \"Side A.wav\" WAVE
 TRACK 01 AUDIO
  TITLE \"First\"
  INDEX 01 00:00:00
 TRACK 02 AUDIO
  TITLE \"Second\"
  INDEX 01 00:04:00
",
        )
        .unwrap();
        // A rip kept both ways: its tracks as files, and the image with its
        // sheet. The files stay the tracks, the image is not cut.
        let both = t.0.join("music/Both");
        std::fs::create_dir_all(&both).unwrap();
        write_wav(&both.join("01 One.wav"), 44_100, 16, 4_410);
        write_wav(&both.join("image.wav"), 44_100, 16, 441_000);
        std::fs::write(
            both.join("image.cue"),
            "TITLE \"Both\"
FILE \"image.wav\" WAVE
 TRACK 01 AUDIO
  INDEX 01 00:00:00
 TRACK 02 AUDIO
  INDEX 01 00:04:00
",
        )
        .unwrap();
        let idx = Index::open(Some(t.0.join("state/index.json")), None);
        idx.scan_now(&[t.0.join("music")]).unwrap();
        let all = idx.albums(&AlbumQuery::default());
        let all = all.as_array().unwrap();
        assert_eq!(all.len(), 2, "{all:?}");
        let both = all.iter().find(|a| a["tracks"] == 2 && a["title"] != "Record");
        assert!(both.is_some(), "the files and the whole image: {all:?}");
        let all: Vec<&Value> = all.iter().filter(|a| a["title"] == "Record").collect();
        assert_eq!(all.len(), 1, "{all:?}");
        assert_eq!(all[0]["title"], "Record");
        assert_eq!(all[0]["tracks"], 2, "the file itself is not a track");
        let one = idx.album(all[0]["id"].as_str().unwrap()).unwrap();
        let list = one["list"].as_array().unwrap();
        let names: Vec<_> = list.iter().map(|x| x["title"].as_str().unwrap().to_string()).collect();
        assert_eq!(names, ["First", "Second"]);
        assert_eq!(list[0]["artist"], "Band");
        assert!((list[0]["durationS"].as_f64().unwrap() - 4.0).abs() < 1e-9);
        assert!((list[1]["durationS"].as_f64().unwrap() - 6.0).abs() < 1e-6);
        let p = list[1]["path"].as_str().unwrap();
        assert!(p.ends_with("02.wav"), "{p}");
        // The track plays its piece of the file.
        let a = crate::audio::converter::decode::decode_file(Path::new(p)).unwrap();
        // Its 6 s with the 3 s of the side before it; nothing after the side's end.
        assert_eq!(a.samples_l.len(), 9 * 44_100);
        // The Soundstage takes the same stretch apart, so its scene lines up.
        let (sl, _) = crate::spatial::decode::decode_44k(Path::new(p), &|| false).unwrap();
        assert_eq!(sl.len(), a.samples_l.len());
        assert!(sl.iter().zip(&a.samples_l).all(|(x, y)| (*x as f64 - y).abs() < 1e-6));
        assert!((crate::audio::cuesheet::lead_s(Path::new(p)) - 3.0).abs() < 1e-9);
        assert_eq!(crate::audio::converter::decode::probe_input_frames(Path::new(p)).map(|x| x.0), Some(9 * 44_100));
        let w = crate::audio::cuesheet::window(Path::new(p)).unwrap();
        assert_eq!(w, (crate::audio::cuesheet::Window { lead: 3 * 44_100, len: 6 * 44_100 }, 44_100));
        assert_eq!(crate::audio::cuesheet::track_frames(Path::new(p), 0), 6 * 44_100);
        let info = crate::player::probe::probe(1, Path::new(p)).unwrap();
        assert_eq!((info.title.as_str(), info.album.as_str()), ("Second", "Record"));
        assert!((info.duration_s - 6.0).abs() < 1e-6);
    }

    #[test]
    fn the_index_is_kept_and_only_changes_are_read_again() {
        let t = tree("kept");
        let file = t.0.join("state/index.json");
        Index::open(Some(file.clone()), None).scan_now(&[t.0.join("music")]).unwrap();
        let again = Index::open(Some(file.clone()), None);
        assert_eq!(again.status()["tracks"], 4, "read back from disk without a scan");
        std::fs::remove_file(t.0.join("music/Alpha/02 Two.wav")).unwrap();
        write_wav(&t.0.join("music/Alpha/03 New.wav"), 192_000, 24, 1920);
        again.scan_now(&[t.0.join("music")]).unwrap();
        let a = again.albums(&AlbumQuery { q: Some("alpha".into()), ..Default::default() });
        assert_eq!(a[0]["tracks"], 2);
        assert_eq!(a[0]["tag"], "24/192", "the best file names the album");
    }

    #[test]
    fn the_revision_moves_only_when_the_lists_change() {
        let t = tree("rev");
        let music = [t.0.join("music")];
        let idx = Index::open(None, None);
        idx.scan_now(&music).unwrap();
        let r0 = idx.rev();
        assert_eq!(idx.status()["rev"], r0);
        idx.scan_now(&music).unwrap();
        idx.scan_now(&music).unwrap();
        assert_eq!(idx.rev(), r0, "nothing changed: the lists stay as they are");
        write_wav(&t.0.join("music/Alpha/03 Three.wav"), 96_000, 24, 960);
        idx.scan_now(&music).unwrap();
        let r1 = idx.rev();
        assert!(r1 > r0, "a file added");
        write_wav(&t.0.join("music/Alpha/03 Three.wav"), 96_000, 24, 1920);
        idx.scan_now(&music).unwrap();
        let r2 = idx.rev();
        assert!(r2 > r1, "a file changed");
        std::fs::remove_file(t.0.join("music/Alpha/03 Three.wav")).unwrap();
        idx.scan_now(&music).unwrap();
        assert!(idx.rev() > r2, "a file gone");
        let r3 = idx.rev();
        idx.forget(&[t.0.join("music").join("Alpha").join("02 Two.wav").display().to_string()]);
        assert!(idx.rev() > r3, "a file sent to the Recycle Bin");
    }

    #[test]
    fn a_file_that_cannot_be_read_is_not_read_again_until_it_changes() {
        let t = tree("unread");
        let music = [t.0.join("music")];
        let bad = t.0.join("music").join("Alpha").join("09 Bad.wav");
        let good = t.0.join("good.wav");
        write_wav(&good, 44_100, 16, 441);
        let len = std::fs::metadata(&good).unwrap().len() as usize;
        std::fs::write(&bad, vec![0x5a; len]).unwrap();
        let idx = Index::open(None, None);
        idx.scan_now(&music).unwrap();
        assert_eq!(idx.status()["tracks"], 4);
        assert!(idx.unread.lock().unwrap().contains_key(&bad.display().to_string()));
        let r0 = idx.rev();
        // The same size and time, readable now: it is not read (the size and
        // time say it did not change).
        let when = std::fs::metadata(&bad).unwrap().modified().unwrap();
        std::fs::copy(&good, &bad).unwrap();
        std::fs::File::options().write(true).open(&bad).unwrap().set_modified(when).unwrap();
        idx.scan_now(&music).unwrap();
        assert_eq!(idx.status()["tracks"], 4, "not read again");
        assert_eq!(idx.rev(), r0);
        assert!(idx.unread.lock().unwrap().contains_key(&bad.display().to_string()), "still remembered");
        // Changed: read, and in the lists.
        let later = when + Duration::from_secs(10);
        std::fs::File::options().write(true).open(&bad).unwrap().set_modified(later).unwrap();
        idx.scan_now(&music).unwrap();
        assert_eq!(idx.status()["tracks"], 5);
        assert!(idx.rev() > r0);
        assert!(idx.unread.lock().unwrap().is_empty());
    }

    #[test]
    fn a_scan_of_its_own_is_quiet_until_it_finds_files_to_read() {
        let t = tree("quiet");
        let music = [t.0.join("music")];
        let idx = Index::open(None, None);
        idx.scan_now(&music).unwrap();
        let quiet_scan = |idx: &Index| {
            let mut s = idx.scan.lock().unwrap();
            s.running = true;
            s.quiet = true;
        };
        quiet_scan(&idx);
        assert_eq!(idx.status()["quiet"], true);
        idx.scan_now(&music).unwrap();
        assert_eq!(idx.status()["quiet"], true, "nothing to read: still quiet");
        write_wav(&t.0.join("music/Alpha/03 Three.wav"), 96_000, 24, 960);
        idx.scan_now(&music).unwrap();
        assert_eq!(idx.status()["quiet"], false, "a new file: the scan shows");
        // The user asks for a scan while a quiet one runs: it shows.
        quiet_scan(&idx);
        idx.rescan(|| Vec::new());
        let s = idx.scan.lock().unwrap();
        assert!(!s.quiet && s.again && s.running);
    }

    #[test]
    fn tags_name_rates_as_people_say_them() {
        let t = |bits, rate, dsd: &str| Tags { bits, sample_rate: rate, dsd: dsd.into(), ..Default::default() };
        assert_eq!(format_tag(&t(16, 44_100, ""), "a.flac"), "16/44.1");
        assert_eq!(format_tag(&t(24, 88_200, ""), "a.flac"), "24/88.2");
        assert_eq!(format_tag(&t(0, 44_100, ""), "a.mp3"), "MP3");
        assert_eq!(format_tag(&t(0, 2_822_400, "DSD64"), "a.dsf"), "DSD64");
        assert!(!hi_res(&t(16, 44_100, "")));
        assert!(hi_res(&t(24, 48_000, "")));
        assert!(!hi_res(&t(0, 96_000, "")), "a lossy file is not hi-res");
        let disc_folder = |name: &str| {
            let t = json!({ "t": [{ "dir": format!("X/{name}"), "name": name, "up": "X", "album": "" }] });
            aura_rules::call("library_album_keys", &t).unwrap()["up"][0] == json!(true)
        };
        assert!(disc_folder("CD1") && disc_folder("Disc 2") && disc_folder("disk-3"));
        assert!(!disc_folder("CDs") && !disc_folder("Discovery"));
    }

    #[test]
    fn a_cover_comes_out_small_and_is_kept() {
        let t = tree("cover");
        let mut big = image::RgbImage::new(1200, 900);
        big.put_pixel(0, 0, image::Rgb([255, 0, 0]));
        big.save(t.0.join("music/Alpha/folder.png")).unwrap();
        let idx = Index::open(None, Some(t.0.join("covers")));
        idx.scan_now(&[t.0.join("music")]).unwrap();
        let a = idx.albums(&AlbumQuery { q: Some("alpha".into()), ..Default::default() });
        let id = a[0]["id"].as_str().unwrap();
        let jpg = idx.cover(id).unwrap();
        let img = image::load_from_memory(&jpg).unwrap();
        assert_eq!((img.width(), img.height()), (400, 300));
        assert_eq!(std::fs::read_dir(t.0.join("covers")).unwrap().count(), 1);
        assert!(idx.cover("nope").is_none());
    }

    /// Two music folders with the same album, and a hi-res Numb besides.
    pub fn twins(name: &str) -> Tree {
        let d = std::env::temp_dir().join(format!("aura-dup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for sub in ["E/Linkin Park/Meteora", "C/Meteora", "E/Hi"] {
            std::fs::create_dir_all(d.join(sub)).unwrap();
        }
        for dir in ["E/Linkin Park/Meteora", "C/Meteora"] {
            write_wav(&d.join(dir).join("01 Numb.wav"), 44_100, 16, 441);
            write_wav(&d.join(dir).join("02 Faint.wav"), 44_100, 16, 882);
        }
        write_wav(&d.join("E/Hi/01 - Numb.wav"), 96_000, 24, 960);
        Tree(d)
    }

    #[test]
    fn an_exact_copy_is_hidden_and_its_album_folds_into_one_card() {
        let t = twins("exact");
        let idx = Index::open(None, None);
        let (e, c) = (t.0.join("E"), t.0.join("C"));
        idx.scan_now(&[e.clone(), c.clone()]).unwrap();
        assert_eq!(idx.status()["copies"], 2);
        assert_eq!(idx.status()["albumCopies"], 1);
        let shown = idx.albums(&AlbumQuery { sort: Some("title".into()), ..Default::default() });
        let metes: Vec<_> = shown.as_array().unwrap().iter().filter(|a| a["title"] == "Meteora").collect();
        assert_eq!(metes.len(), 1, "one card: {shown:?}");
        assert!(metes[0]["folder"].as_str().unwrap().starts_with(e.to_str().unwrap()), "the first music folder is preferred");
        assert_eq!(metes[0]["copies"], 1);
        let all = idx.albums(&AlbumQuery { dupes: true, ..Default::default() });
        assert_eq!(all.as_array().unwrap().iter().filter(|a| a["title"] == "Meteora").count(), 2);
        // Search: the main Numb and the 24/96 one (another version, not a copy).
        let found = idx.search("numb", false);
        let tracks = found["tracks"].as_array().unwrap();
        assert_eq!(tracks.len(), 2, "{tracks:?}");
        let main = tracks.iter().find(|x| x["tag"] == "16/44.1").unwrap();
        assert_eq!(main["copies"].as_array().unwrap().len(), 1);
        assert!(main.get("copyOf").is_none());
        assert_eq!(idx.search("numb", true)["tracks"].as_array().unwrap().len(), 3);
        let page = idx.dupes_page(None);
        assert_eq!(page["groups"].as_array().unwrap().len(), 2);
        assert_eq!(page["groups"][0]["kind"], "exact");
        assert_eq!(page["groups"][0]["twin"], 0);
        assert_eq!(page["twins"].as_array().unwrap().len(), 1);
        assert_eq!(page["twins"][0]["folders"].as_array().unwrap().len(), 2);
        assert_eq!(page["versions"].as_array().unwrap().len(), 1, "16/44.1 and 24/96 Numb");
        assert_eq!(page["versions"][0]["members"].as_array().unwrap().len(), 2);
        // A scope: groups with a file inside it.
        assert_eq!(idx.dupes_page(Some(t.0.join("E/Hi").to_str().unwrap()))["groups"].as_array().unwrap().len(), 0);
        assert_eq!(idx.dupes_page(Some(c.to_str().unwrap()))["groups"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn another_rate_is_not_a_copy_and_the_preferred_folder_keeps_the_main_one() {
        let t = twins("rate");
        let idx = Index::open(None, None);
        // C first now: the main copies move there.
        idx.scan_now(&[t.0.join("C"), t.0.join("E")]).unwrap();
        let shown = idx.albums(&AlbumQuery::default());
        let m = shown.as_array().unwrap().iter().find(|a| a["title"] == "Meteora").unwrap().clone();
        assert!(m["folder"].as_str().unwrap().starts_with(t.0.join("C").to_str().unwrap()));
        let hi = idx.search("numb", false)["tracks"].as_array().unwrap().iter().find(|x| x["tag"] == "24/96").unwrap().clone();
        assert!(hi.get("copies").is_none(), "another rate is never a copy");
    }

    fn tr(path: &str, size: u64, rate: u32, md5: Option<&str>) -> Track {
        Track {
            path: path.into(),
            size,
            mtime: 1,
            added: 1,
            id: String::new(),
            tags: Tags {
                title: "Lose Yourself".into(),
                artist: "Eminem".into(),
                sample_rate: rate,
                bits: 16,
                channels: 2,
                duration_s: 326.0,
                md5: md5.map(str::to_string),
                ..Default::default()
            },
        }
    }

    #[test]
    fn flac_audio_of_one_md5_is_the_same_track_with_other_tags() {
        let md5 = "0102030405060708090a0b0c0d0e0f10";
        let b = group(
            vec![
                tr("E:/M/8 Mile/01 Lose Yourself.flac", 38_600_000, 44_100, Some(md5)),
                tr("E:/M/Curtain Call/05 Lose Yourself.flac", 37_400_000, 44_100, Some(md5)),
                tr("E:/M/Hi/05 Lose Yourself.flac", 90_000_000, 96_000, Some(md5)),
                tr("E:/M/Blank/05 Lose Yourself.flac", 30_000_000, 44_100, Some("")),
            ],
            &[],
        );
        assert_eq!(b.dupes.groups.len(), 1, "{:?}", b.dupes.groups);
        let g = &b.dupes.groups[0];
        assert_eq!(g.kind, dupes::Kind::Audio);
        assert_eq!(g.members, [0, 1]);
        assert_eq!(b.dupes.hidden_count(), 1);
        assert!(!b.dupes.group_of.contains_key(&3), "a blank MD5 matches nothing");
        // The other rate and the blank one are other versions, for the eyes only.
        assert_eq!(b.dupes.versions.len(), 1);
    }

    #[test]
    fn a_copy_with_conversions_beside_it_stays_the_main_one() {
        let t = twins("conv");
        let c = t.0.join("C").join("Meteora");
        std::fs::write(c.join("01 Numb [AE \u{b7} 384k \u{b7} Kaiser 10M \u{b7} f64].flac"), b"x").unwrap();
        let idx = Index::open(None, None);
        idx.scan_now(&[t.0.join("E"), t.0.join("C")]).unwrap();
        let page = idx.dupes_page(None);
        let numb = page["groups"].as_array().unwrap().iter().find(|g| g["durationS"].as_f64().unwrap() < 0.015).unwrap().clone();
        let main = &numb["members"][0];
        assert!(main["path"].as_str().unwrap().starts_with(c.to_str().unwrap()), "{numb}");
        assert_eq!(main["conversions"], 1);
    }
}

#[cfg(test)]
mod probe_scan {
    /// A real folder scanned: `AURA_SCAN=<root> AURA_Q=<words> cargo test … -- --ignored`.
    #[test]
    #[ignore]
    fn scan_a_real_folder() {
        let (Ok(root), Ok(q)) = (std::env::var("AURA_SCAN"), std::env::var("AURA_Q")) else { return };
        let roots = vec![std::path::PathBuf::from(root)];
        let file = std::env::var("AURA_INDEX").ok().map(std::path::PathBuf::from);
        let idx = super::Index::open_in(file, None, roots.clone());
        println!("loaded {}", idx.status());
        let r = idx.scan_now(&roots);
        println!("scan: {r:?}; status {}", idx.status());
        for w in q.split('|') {
            let v = idx.search(w, false);
            let all = idx.search(w, true);
            println!("q={w}: shown {:?}", v["tracks"].as_array().map(|a| a.iter().map(|t| format!("{} | {}", t["title"], t["path"])).collect::<Vec<_>>()));
            println!("q={w}: with copies {}", all["tracks"].as_array().map_or(0, |a| a.len()));
        }
    }
}
