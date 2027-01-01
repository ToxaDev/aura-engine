//! A track from the listener's own music server or from Soulseek into the
//! library (Discovery, `js/medialib/discovery-subsonic.js`, `discovery-courier.js`): the file is put in one
//! of the music folders as `<folder>/<Artist>/<Album>/<NN> - <Title>.<ext>`,
//! with the album's cover as `cover.jpg` beside it when the album has none.
//!
//! The page says what the track is and where its file and cover are; this
//! only writes. It writes inside a music folder of the library and nowhere
//! else, never over a file that is there (the track already there is the
//! answer; a file of its name that is another recording keeps its name, and
//! the track goes beside it as "… (2)"), and never deletes anything but its own unfinished `.part`.
//! Upgrade (`replace_track`) is the one exception: a better copy takes a
//! file's place, the old file going to the Recycle Bin.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

/// What the page asks for.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportAsk {
    /// The music folder to put it in: one of the library's (`lib_roots`).
    pub root: String,
    pub artist: String,
    pub album: String,
    /// The track's number on its album, when known.
    pub track: Option<u32>,
    pub title: String,
    /// The file's type as the server names it (`flac`, `mp3`, …).
    pub ext: String,
    /// Where the file is (the server's download address).
    #[serde(default)]
    pub audio_url: String,
    /// Or a finished file on this computer (Soulseek's downloads folder,
    /// `courier_wait`): copied in, the original left where it is.
    #[serde(default)]
    pub audio_path: Option<String>,
    /// The album's cover, large (Deezer's), when known.
    pub cover_url: Option<String>,
}

/// What came of it.
#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Imported {
    pub path: String,
    /// The track was there already: nothing was written.
    pub existed: bool,
    /// A cover.jpg was written beside it.
    pub cover: bool,
}

/// The audio types the library reads; anything else is refused.
const AUDIO: &[&str] = &[
    "flac", "mp3", "m4a", "aac", "ogg", "oga", "opus", "wav", "aif", "aiff", "dsf", "dff", "wv", "ape", "alac", "mka",
];
/// No track this big: a server that sends more is sending something else.
const MAX_AUDIO: u64 = 4 * 1024 * 1024 * 1024;
const MAX_COVER: usize = 25 * 1024 * 1024;

/// One part of a path from a name, by the rules (`rules/40-brainz.js`,
/// `import_clean_name`): what Windows cannot have in a name made `_`, no
/// leading or trailing dots and spaces, no device names (CON, NUL, COM1…),
/// at most 120 characters; `fallback` for nothing left. Whatever the rules
/// say, a part that is not a safe name is `fallback`.
pub fn clean_name(s: &str, fallback: &str) -> String {
    match rule("import_clean_name", &serde_json::json!({ "s": s, "fallback": fallback })) {
        Ok(serde_json::Value::String(n)) if safe_part(&n) => n,
        _ => fallback.to_string(),
    }
}

/// A rule's answer; an engine that fails is told once in the log.
fn rule(name: &str, arg: &serde_json::Value) -> Result<serde_json::Value, String> {
    static TOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    aura_rules::call(name, arg).inspect_err(|e| {
        if !TOLD.swap(true, std::sync::atomic::Ordering::Relaxed) {
            eprintln!("[import] rule {name}: {e}");
        }
    })
}

/// Whether `s` is safe as one part of a path in a music folder: something,
/// not `.` or `..`, nothing Windows cannot have in a name, no trailing dot
/// or space, not a device name itself, at most 255 characters. The rules name the
/// file; this only refuses a name that would leave its folder or break.
fn safe_part(s: &str) -> bool {
    if s.is_empty() || s.chars().count() > 255 || s.ends_with(['.', ' ']) || s.starts_with(' ') {
        return false;
    }
    if s.chars().any(|c| c.is_control() || "<>:\"/\\|?*".contains(c)) {
        return false;
    }
    let n = s.to_ascii_uppercase();
    let device = matches!(n.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((n.starts_with("COM") || n.starts_with("LPT")) && n.len() == 4 && n.as_bytes()[3].is_ascii_digit());
    !device
}

/// The file's type, checked: lower case, one of AUDIO.
pub fn clean_ext(ext: &str) -> Result<String, String> {
    let e = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    if AUDIO.contains(&e.as_str()) { Ok(e) } else { Err(format!("“{ext}” is not an audio type the library reads")) }
}

/// Where the track goes, by the rules (`import_target`):
/// `<root>/<Artist>/<Album>/<NN - ><Title>.<ext>`. Each part the rules give
/// is checked (`safe_part`), the file keeps the checked type: nothing is
/// written outside its album's folder of the music folder.
pub fn target_of(root: &Path, ask: &ImportAsk) -> Result<(PathBuf, PathBuf), String> {
    let ext = clean_ext(&ask.ext)?;
    let arg = serde_json::json!({ "artist": ask.artist, "album": ask.album, "title": ask.title, "track": ask.track, "ext": ext });
    let v = rule("import_target", &arg).map_err(|e| format!("The library's naming rules failed: {e}"))?;
    let part = |k: &str| v[k].as_str().filter(|s| safe_part(s)).map(str::to_string);
    let (Some(artist), Some(album), Some(name)) = (part("artist"), part("album"), part("name")) else {
        return Err("The library's naming rules gave no usable name.".to_string());
    };
    if !name.to_ascii_lowercase().ends_with(&format!(".{ext}")) {
        return Err("The library's naming rules gave the file another type.".to_string());
    }
    let dir = root.join(artist).join(album);
    let file = dir.join(name);
    Ok((dir, file))
}

/// The same folder, whatever the case and the slashes (Windows paths).
fn same_dir(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        let s = p.to_string_lossy().replace('/', "\\");
        s.trim_end_matches('\\').to_lowercase()
    };
    norm(a) == norm(b)
}

/// `root` as the library's own music folder, or why not.
pub fn library_root(root: &str, roots: &[PathBuf]) -> Result<PathBuf, String> {
    let want = Path::new(root);
    roots
        .iter()
        .find(|r| same_dir(r, want))
        .cloned()
        .ok_or_else(|| "That folder is not one of the library's music folders.".to_string())
}

fn http_url(s: &str) -> Result<reqwest::Url, String> {
    let u = reqwest::Url::parse(s.trim()).map_err(|_| "The server gave no address for the file.".to_string())?;
    match u.scheme() {
        "http" | "https" => Ok(u),
        _ => Err("The server's address must be http or https.".to_string()),
    }
}

/// A home server is often plain http on the local network: unlike the
/// app's other clients, this one does not insist on https.
fn client() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(format!("AuraEngine/{}", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_default()
    })
}

/// The file at `url` into `file`, through `file.part`: a broken download
/// leaves nothing in the library.
async fn download(url: reqwest::Url, file: &Path) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;
    let mut resp = client().get(url).send().await.map_err(|e| format!("The server cannot be reached: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("The server answered {}.", resp.status()));
    }
    let ctype = resp.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    if ctype.starts_with("text/") || ctype.contains("json") || ctype.contains("xml") {
        // Subsonic says what went wrong (a password, a missing track) as a
        // document, not as an error status.
        return Err("The server sent an answer, not the file: check the account in Discovery settings.".to_string());
    }
    let part = file.with_extension(format!("{}.part", file.extension().and_then(|e| e.to_str()).unwrap_or("")));
    let mut out = tokio::fs::File::create(&part).await.map_err(|e| format!("Cannot write in the music folder: {e}"))?;
    let mut got: u64 = 0;
    let result = async {
        while let Some(chunk) = resp.chunk().await.map_err(|e| format!("The download broke off: {e}"))? {
            got += chunk.len() as u64;
            if got > MAX_AUDIO {
                return Err("The server sends more than a track can be.".to_string());
            }
            out.write_all(&chunk).await.map_err(|e| format!("Cannot write in the music folder: {e}"))?;
        }
        out.flush().await.map_err(|e| e.to_string())?;
        if got == 0 {
            return Err("The server sent an empty file.".to_string());
        }
        Ok(())
    }
    .await;
    drop(out);
    if let Err(e) = result {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(e);
    }
    tokio::fs::rename(&part, file).await.map_err(|e| {
        let _ = std::fs::remove_file(&part);
        format!("Cannot put the file in place: {e}")
    })
}

/// A file on this computer into `file`, through `file.part` as `download`
/// does; the original stays where it is.
async fn copy_in(src: &Path, file: &Path) -> Result<(), String> {
    let meta = tokio::fs::metadata(src).await.map_err(|e| format!("The downloaded file is not there: {e}"))?;
    if !meta.is_file() || meta.len() == 0 {
        return Err("The downloaded file is empty.".to_string());
    }
    if meta.len() > MAX_AUDIO {
        return Err("The downloaded file is bigger than a track can be.".to_string());
    }
    let part = file.with_extension(format!("{}.part", file.extension().and_then(|e| e.to_str()).unwrap_or("")));
    if let Err(e) = tokio::fs::copy(src, &part).await {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(format!("Cannot write in the music folder: {e}"));
    }
    tokio::fs::rename(&part, file).await.map_err(|e| {
        let _ = std::fs::remove_file(&part);
        format!("Cannot put the file in place: {e}")
    })
}

/// The album's cover as `cover.jpg`, when it is a JPEG and the album has
/// none. Whether it was written; a cover that cannot be had is no error.
async fn cover(url: &str, dir: &Path) -> bool {
    let target = dir.join("cover.jpg");
    if target.exists() || dir.join("folder.jpg").exists() {
        return false;
    }
    let Ok(url) = http_url(url) else { return false };
    let Ok(resp) = client().get(url).timeout(Duration::from_secs(30)).send().await else { return false };
    if !resp.status().is_success() {
        return false;
    }
    let Ok(bytes) = resp.bytes().await else { return false };
    if bytes.len() > MAX_COVER || !is_jpeg(&bytes) {
        return false;
    }
    tokio::fs::write(&target, &bytes).await.is_ok()
}

pub fn is_jpeg(b: &[u8]) -> bool {
    b.len() > 3 && b[0] == 0xFF && b[1] == 0xD8 && b[2] == 0xFF
}

/// Whether the file `there` is another recording than `title`, by its own
/// tags and the rules (`courier_other_recording`, `import_other_take`: a
/// remix, a live take); one that cannot be read or has no title is taken for
/// the track, as before.
fn is_other(there: &Path, title: &str) -> bool {
    let Ok(tags) = aura_core::library::tags::read(there) else { return false };
    titled_other(title, &tags.title)
}

fn titled_other(asked: &str, tag: &str) -> bool {
    let arg = serde_json::json!({ "asked": asked, "tag": tag });
    ["courier_other_recording", "import_other_take"].iter().any(|r| rule(r, &arg).ok().and_then(|v| v.as_bool()).unwrap_or(false))
}

/// The place of the downloaded file `src` where `file` is its name: `file`,
/// or its first " (2)", " (3)"… that is free or is the track already. Only
/// for a `src` that is the track itself: no copies of a doubtful one. A
/// remix under the song's name was given as the song each time, the right
/// file never came in, and the row offered Download again (Anton 30.12).
fn place_for(file: &Path, src: &Path, other: impl Fn(&Path) -> bool) -> PathBuf {
    if !file.exists() || other(src) {
        return file.to_path_buf();
    }
    let size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).ok();
    let stem = file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = file.extension().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let mut at = file.to_path_buf();
    for n in 2..100 {
        if !at.exists() || size(&at) == size(src) || !other(&at) {
            return at;
        }
        at = file.with_file_name(format!("{stem} ({n}).{ext}"));
    }
    file.to_path_buf()
}

/// The track into the library (see the module's head), into one of `roots`.
/// A finished file on this computer is taken only where `source_ok` says
/// (the streamer: only Soulseek's downloads). The page reads the folders
/// again after it (`lib_rescan`) and plays the path.
pub async fn import_track(ask: ImportAsk, roots: &[PathBuf], source_ok: &(dyn Fn(&Path) -> bool + Sync)) -> Result<Imported, String> {
    let root = library_root(&ask.root, roots)?;
    let (dir, file) = target_of(&root, &ask)?;
    let local = ask.audio_path.as_deref().map(str::trim).filter(|p| !p.is_empty()).map(PathBuf::from);
    if local.as_deref().is_some_and(|p| !source_ok(p)) {
        return Err("That file is not one Soulseek downloaded.".to_string());
    }
    let audio = match &local {
        Some(_) => None,
        None => Some(http_url(&ask.audio_url)?),
    };
    let file = match &local {
        Some(src) if file.exists() => {
            let (f, s, title) = (file.clone(), src.clone(), ask.title.clone());
            tokio::task::spawn_blocking(move || place_for(&f, &s, |p| is_other(p, &title))).await.unwrap_or(file)
        }
        _ => file,
    };
    if file.exists() {
        if local.is_some() {
            aura_core::player::radio::growing::allow(&file);
        }
        return Ok(Imported { path: file.display().to_string(), existed: true, cover: false });
    }
    // The Organizer leaves the album's folder, the file and its source alone
    // until the track is in (aura_core::library::busy).
    let part = file.with_extension(format!("{}.part", file.extension().and_then(|e| e.to_str()).unwrap_or("")));
    let _busy = aura_core::library::busy::hold([Some(dir.clone()), Some(file.clone()), Some(part), local.clone()].into_iter().flatten());
    tokio::fs::create_dir_all(&dir).await.map_err(|e| format!("Cannot make the album's folder: {e}"))?;
    // A Soulseek download's file: its amplitude may be asked for by the
    // address of a growing file still (a track that played as it downloaded
    // plays on to its end; seek-wave.js), so the new place is allowed too.
    if local.is_some() {
        aura_core::player::radio::growing::allow(&file);
    }
    match (local, audio) {
        (Some(src), _) => copy_in(&src, &file).await?,
        (None, Some(url)) => download(url, &file).await?,
        (None, None) => unreachable!("an address or a path"),
    }
    let cover = match ask.cover_url.as_deref() {
        Some(u) if !u.trim().is_empty() => cover(u, &dir).await,
        _ => false,
    };
    Ok(Imported { path: file.display().to_string(), existed: false, cover })
}

/// Upgrade: a better copy Soulseek downloaded takes a library file's place.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplaceAsk {
    /// The file there is now.
    pub old: String,
    /// The better copy, finished (Soulseek's downloads).
    pub source: String,
}

/// What came of it.
#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Replaced {
    /// The new file: the old one's folder and name, the copy's type.
    pub path: String,
    /// Where the old file went: the Recycle Bin (None), or the folder it was
    /// moved to when the bin would not take it.
    pub kept_in: Option<String>,
}

/// The folder a replaced file goes to when the Recycle Bin will not take
/// it: `.aura-replaced` in the music folder it is in (else beside it).
pub const REPLACED_DIR: &str = ".aura-replaced";

/// Where the copy goes: the old file's folder, its name, the copy's type;
/// a name another file has already gets " (2)", " (3)"…
pub fn replace_target(old: &Path, ext: &str) -> PathBuf {
    let dir = old.parent().unwrap_or(Path::new(""));
    let stem = old.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let first = dir.join(format!("{stem}.{ext}"));
    if same_dir(&first, old) || !first.exists() {
        return first;
    }
    (2..1000).map(|n| dir.join(format!("{stem} ({n}).{ext}"))).find(|p| !p.exists()).unwrap_or(first)
}

/// The better copy in the old file's place (see `replace_target`), the old
/// file to the Recycle Bin (`to_bin`), or, when the bin will not take it,
/// into `.aura-replaced` of its music folder. The copy is written first
/// beside it: nothing is lost if anything fails on the way. A file Soulseek
/// did not download is taken only where `source_ok` says.
pub async fn replace_track(
    ask: ReplaceAsk,
    roots: &[PathBuf],
    source_ok: &(dyn Fn(&Path) -> bool + Sync),
    to_bin: &(dyn Fn(&Path) -> Result<(), String> + Sync),
) -> Result<Replaced, String> {
    let old = PathBuf::from(ask.old.trim());
    let src = PathBuf::from(ask.source.trim());
    if !old.is_file() {
        return Err("The track's file is not there any more.".to_string());
    }
    if aura_core::audio::cuesheet::sheet_of(&old).is_some() {
        return Err("A track of a CUE sheet shares its file with the others: it is not replaced.".to_string());
    }
    if !source_ok(&src) {
        return Err("That file is not one Soulseek downloaded.".to_string());
    }
    let ext = clean_ext(&src.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default())?;
    let target = replace_target(&old, &ext);
    let dir = old.parent().map(Path::to_path_buf).unwrap_or_default();
    let staged = dir.join(format!(".{}.upgrade.{ext}", old.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()));
    let _busy = aura_core::library::busy::hold([old.clone(), target.clone(), staged.clone()]);
    copy_in(&src, &staged).await?;
    // The old file out of the way: the bin, else the music folder's own corner.
    let kept_in = match to_bin(&old) {
        Ok(()) => None,
        Err(bin) => {
            let root = roots.iter().find(|r| old.ancestors().any(|a| same_dir(a, r))).cloned().unwrap_or_else(|| dir.clone());
            let keep = root.join(REPLACED_DIR);
            let name = old.file_name().map(|n| n.to_os_string()).unwrap_or_default();
            let moved = std::fs::create_dir_all(&keep).and_then(|_| {
                let mut to = keep.join(&name);
                let mut n = 2;
                while to.exists() {
                    to = keep.join(format!("{} ({n}){}", Path::new(&name).file_stem().unwrap_or_default().to_string_lossy(), old.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default()));
                    n += 1;
                }
                std::fs::rename(&old, &to)
            });
            if let Err(e) = moved {
                let _ = std::fs::remove_file(&staged);
                return Err(format!("The old file cannot be moved away ({bin}; {e}): nothing was changed."));
            }
            Some(keep.display().to_string())
        }
    };
    tokio::fs::rename(&staged, &target).await.map_err(|e| {
        format!("The new file stays as {} ({e})", staged.display())
    })?;
    Ok(Replaced { path: target.display().to_string(), kept_in })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask() -> ImportAsk {
        ImportAsk {
            root: "D:\\Music".into(),
            artist: "AC/DC".into(),
            album: "Back in Black".into(),
            track: Some(6),
            title: "Back in Black".into(),
            ext: "FLAC".into(),
            audio_url: "http://nas:4533/rest/download.view?id=1".into(),
            audio_path: None,
            cover_url: None,
        }
    }

    #[test]
    fn upgrade_puts_the_copy_under_the_old_name_and_bins_the_old_file() {
        let dir = std::env::temp_dir().join(format!("aura-upgrade-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Album")).unwrap();
        let old = dir.join("Album").join("03 - Song.mp3");
        std::fs::write(&old, b"mp3 old").unwrap();
        let src = dir.join("peer copy.flac");
        std::fs::write(&src, b"fLaC new").unwrap();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let binned = std::sync::Mutex::new(Vec::new());
        let bin = |p: &Path| {
            binned.lock().unwrap().push(p.to_path_buf());
            std::fs::remove_file(p).map_err(|e| e.to_string())
        };
        let ask = |o: &Path, s: &Path| ReplaceAsk { old: o.display().to_string(), source: s.display().to_string() };
        let r = rt.block_on(replace_track(ask(&old, &src), &[dir.clone()], &|_| true, &bin)).unwrap();
        assert_eq!(r.path, dir.join("Album").join("03 - Song.flac").display().to_string());
        assert_eq!(r.kept_in, None);
        assert_eq!(std::fs::read(dir.join("Album").join("03 - Song.flac")).unwrap(), b"fLaC new");
        assert!(!old.exists() && src.exists(), "the old file is binned, the download stays");
        assert_eq!(binned.lock().unwrap().as_slice(), [old.clone()]);

        // The same type: the copy takes the very name once the old file is away.
        let flac = dir.join("Album").join("03 - Song.flac");
        let r = rt.block_on(replace_track(ask(&flac, &src), &[dir.clone()], &|_| true, &bin)).unwrap();
        assert_eq!(r.path, flac.display().to_string());
        assert!(flac.exists());

        // The bin refuses: the old file goes to the music folder's .aura-replaced.
        let wav = dir.join("Album").join("04 - Other.wav");
        std::fs::write(&wav, b"wav old").unwrap();
        let r = rt.block_on(replace_track(ask(&wav, &src), &[dir.clone()], &|_| true, &|_| Err("no bin".into()))).unwrap();
        assert_eq!(r.kept_in.as_deref(), Some(dir.join(REPLACED_DIR).display().to_string().as_str()));
        assert_eq!(std::fs::read(dir.join(REPLACED_DIR).join("04 - Other.wav")).unwrap(), b"wav old");
        assert!(dir.join("Album").join("04 - Other.flac").exists());

        // A name another file has already: " (2)".
        let mp3 = dir.join("Album").join("03 - Song.mp3");
        std::fs::write(&mp3, b"mp3 again").unwrap();
        assert_eq!(replace_target(&mp3, "flac"), dir.join("Album").join("03 - Song (2).flac"));
        // Not from Soulseek's downloads, or no file there: nothing happens.
        assert!(rt.block_on(replace_track(ask(&mp3, &src), &[dir.clone()], &|_| false, &bin)).is_err());
        assert!(rt.block_on(replace_track(ask(&dir.join("gone.mp3"), &src), &[dir.clone()], &|_| true, &bin)).is_err());
        assert!(mp3.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn another_recording_under_the_tracks_name_does_not_stand_for_it() {
        let dir = std::env::temp_dir().join(format!("aura-place-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (src, file, two) = (dir.join("peer.mp3"), dir.join("Song.mp3"), dir.join("Song (2).mp3"));
        std::fs::write(&src, b"the song").unwrap();
        assert_eq!(place_for(&file, &src, |_| true), file, "free");
        std::fs::write(&file, b"a remix of it").unwrap();
        assert_eq!(place_for(&file, &src, |_| false), file, "the track is there");
        let remix = |p: &Path| p == file;
        assert_eq!(place_for(&file, &src, remix), two, "a remix is there");
        assert_eq!(place_for(&file, &src, |_| true), file, "the new file is no better: no copy of it");
        std::fs::write(&two, b"the song").unwrap();
        assert_eq!(place_for(&file, &src, remix), two, "the track is there: no third");
        assert!(titled_other("Free Your Mind", "Free Your Mind (Tom Gasco & Elvix Garcia Remix)"));
        assert!(!titled_other("Free Your Mind", "Free Your Mind"));
        assert!(!titled_other("Closer (feat. Halsey)", "Closer"));
        assert!(!titled_other("Song", "Song (2011 Remaster)"));
        assert!(!titled_other("Song", ""));
        assert!(!is_other(&file, "Song"), "a file that cannot be read is the track, as before");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_downloaded_file_is_copied_in_and_left_where_it_was() {
        let dir = std::env::temp_dir().join(format!("aura-import-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("peer track.flac");
        std::fs::write(&src, b"fLaC data").unwrap();
        let file = dir.join("01 - Track.flac");
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        rt.block_on(copy_in(&src, &file)).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"fLaC data");
        assert!(src.exists(), "the original stays");
        assert!(!dir.join("01 - Track.flac.part").exists());
        let empty = dir.join("empty.flac");
        std::fs::write(&empty, b"").unwrap();
        assert!(rt.block_on(copy_in(&empty, &dir.join("x.flac"))).is_err());
        assert!(rt.block_on(copy_in(&dir.join("missing.flac"), &dir.join("y.flac"))).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_from_elsewhere_is_refused_where_the_caller_says() {
        let dir = std::env::temp_dir().join(format!("aura-import-src-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut a = ask();
        a.root = dir.display().to_string();
        a.audio_path = Some("C:\\Users\\me\\secret.flac".into());
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let r = rt.block_on(import_track(a, &[dir.clone()], &|_| false));
        assert!(r.unwrap_err().contains("not one Soulseek downloaded"));
        assert!(std::fs::read_dir(&dir).unwrap().next().is_none(), "nothing written");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_ask_with_a_path_needs_no_address() {
        let a: ImportAsk = serde_json::from_str(
            r#"{"root":"D:\\Music","artist":"A","album":"B","track":1,"title":"T","ext":"flac","audioPath":"C:\\dl\\t.flac"}"#,
        )
        .unwrap();
        assert_eq!(a.audio_path.as_deref(), Some("C:\\dl\\t.flac"));
        assert!(a.audio_url.is_empty());
    }

    #[test]
    fn a_track_goes_under_its_artist_and_album_with_its_number() {
        let (dir, file) = target_of(Path::new("D:\\Music"), &ask()).unwrap();
        assert_eq!(dir, Path::new("D:\\Music").join("AC_DC").join("Back in Black"));
        assert_eq!(file.file_name().unwrap().to_str().unwrap(), "06 - Back in Black.flac");
        let mut a = ask();
        a.track = None;
        assert_eq!(target_of(Path::new("M"), &a).unwrap().1.file_name().unwrap().to_str().unwrap(), "Back in Black.flac");
    }

    #[test]
    fn names_lose_what_a_path_cannot_have() {
        assert_eq!(clean_name("What? Why: \"Now\"", "x"), "What_ Why_ _Now_");
        assert_eq!(clean_name("..\\..\\Windows", "x"), "_.._Windows");
        assert_eq!(clean_name("  Album.  ", "x"), "Album");
        assert_eq!(clean_name("", "Unknown Album"), "Unknown Album");
        assert_eq!(clean_name("///", "Unknown Artist"), "Unknown Artist");
        assert_eq!(clean_name("CON", "x"), "CON_");
        assert_eq!(clean_name("com1.live", "x"), "com1.live_");
        assert_eq!(clean_name("COMA", "x"), "COMA");
        assert_eq!(clean_name("Тина Кароль", "x"), "Тина Кароль");
        assert_eq!(clean_name(&"a".repeat(300), "x").chars().count(), 120);
        assert_eq!(clean_name("a\u{0}b\tc", "x"), "a_b_c");
    }

    #[test]
    fn a_name_the_rules_give_is_used_only_when_it_is_safe() {
        for ok in ["AC_DC", "06 - Back in Black.flac", "Тина Кароль", "CON_", "com1.live_", "_.._Windows"] {
            assert!(safe_part(ok), "{ok:?}");
        }
        for bad in ["", ".", "..", "a/b", "a\\b", "x.", "x ", " x", "CON", "com1", "a\u{0}b", "a:b", "a".repeat(256).as_str()] {
            assert!(!safe_part(bad), "{bad:?}");
        }
    }

    #[test]
    fn only_audio_types_and_only_the_library_s_folders() {
        assert_eq!(clean_ext(".FLAC").unwrap(), "flac");
        assert!(clean_ext("exe").is_err());
        assert!(clean_ext("flac\\..\\x").is_err());
        let roots = vec![PathBuf::from("D:\\Music"), PathBuf::from("E:/Lossless/")];
        assert_eq!(library_root("d:\\music\\", &roots).unwrap(), PathBuf::from("D:\\Music"));
        assert_eq!(library_root("E:\\Lossless", &roots).unwrap(), PathBuf::from("E:/Lossless/"));
        assert!(library_root("C:\\Windows", &roots).is_err());
        assert!(library_root("D:\\Music\\..\\Windows", &roots).is_err());
    }

    #[test]
    fn addresses_are_http_and_covers_jpeg() {
        assert!(http_url("http://192.168.1.5:4533/rest/download.view?id=1").is_ok());
        assert!(http_url("https://music.example/rest").is_ok());
        assert!(http_url("file:///C:/x").is_err());
        assert!(http_url("not a url").is_err());
        assert!(is_jpeg(&[0xFF, 0xD8, 0xFF, 0xE0, 0]));
        assert!(!is_jpeg(b"\x89PNG\r\n"));
    }
}
