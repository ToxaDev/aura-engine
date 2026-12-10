//! A track from the listener's own music server or from Soulseek into the
//! library (Discovery, `js/medialib/discovery-subsonic.js`, `discovery-courier.js`): the file is put in one
//! of the music folders as `<folder>/<Artist>/<Album>/<NN> - <Title>.<ext>`,
//! with the album's cover as `cover.jpg` beside it when the album has none.
//!
//! The page says what the track is and where its file and cover are; this
//! only writes. It writes inside a music folder of the library and nowhere
//! else, never over a file that is there (a track already there is the
//! answer), and never deletes anything but its own unfinished `.part`.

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

/// One part of a path from a name: what Windows cannot have in a name
/// made `_`, no leading or trailing dots and spaces, no device names
/// (CON, NUL, COM1…), at most 120 characters; `fallback` for nothing left.
pub fn clean_name(s: &str, fallback: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c })
        .collect();
    out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = out.trim_matches(|c: char| c == '.' || c == ' ').to_string();
    let mut out: String = trimmed.chars().take(120).collect();
    out = out.trim_end_matches(|c: char| c == '.' || c == ' ').to_string();
    if out.is_empty() || out.chars().all(|c| c == '_') {
        return fallback.to_string();
    }
    let stem = out.split('.').next().unwrap_or("").to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit());
    if device {
        out.push('_');
    }
    out
}

/// The file's type, checked: lower case, one of AUDIO.
pub fn clean_ext(ext: &str) -> Result<String, String> {
    let e = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    if AUDIO.contains(&e.as_str()) { Ok(e) } else { Err(format!("“{ext}” is not an audio type the library reads")) }
}

/// Where the track goes: `<root>/<Artist>/<Album>/<NN - ><Title>.<ext>`.
pub fn target_of(root: &Path, ask: &ImportAsk) -> Result<(PathBuf, PathBuf), String> {
    let ext = clean_ext(&ask.ext)?;
    let dir = root.join(clean_name(&ask.artist, "Unknown Artist")).join(clean_name(&ask.album, "Unknown Album"));
    let title = clean_name(&ask.title, "Unknown Track");
    let name = match ask.track.filter(|n| *n > 0) {
        Some(n) => format!("{n:02} - {title}.{ext}"),
        None => format!("{title}.{ext}"),
    };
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
    if file.exists() {
        return Ok(Imported { path: file.display().to_string(), existed: true, cover: false });
    }
    // The Organizer leaves the album's folder, the file and its source alone
    // until the track is in (aura_core::library::busy).
    let part = file.with_extension(format!("{}.part", file.extension().and_then(|e| e.to_str()).unwrap_or("")));
    let _busy = aura_core::library::busy::hold([Some(dir.clone()), Some(file.clone()), Some(part), local.clone()].into_iter().flatten());
    tokio::fs::create_dir_all(&dir).await.map_err(|e| format!("Cannot make the album's folder: {e}"))?;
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
