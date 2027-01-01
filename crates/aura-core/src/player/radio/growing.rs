//! A file being downloaded, played while it grows (Discovery's Download and
//! play over Soulseek): the stream's bytes are the file's, read as they land
//! on the disk, and the stream ends where the file does.
//!
//! * Its address is `aura-growing:<size>:<path>` (`url`), played as a
//!   station's is (`player_radio`); `aura-growing:<size>:<skip_ms>:<path>`
//!   plays it on from `skip_ms` (the row's Play after a Stop: what was
//!   heard is decoded and dropped before the output, `RadioShared::lead_to_drop`). Only a path the app put on the list
//!   (`allow`, from the download it runs) is read: a page cannot name any
//!   file on the disk.
//! * Soulseek sends a file from its start to its end, so the decoder reads
//!   it as it would a station; a read at the file's end waits for more. No
//!   byte for `STALL` (the sender gone, another copy taken instead): the
//!   stream fails as a station's that broke.
//! * All `size` bytes in: once the decoder has handed on its last frames,
//!   the live source is closed (its reader reads silence past them), and
//!   once what was ahead of the device is heard the session ends, as a
//!   track ends.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::net::{Connected, Pipe};
use super::RadioShared;

/// The address's scheme.
pub const SCHEME: &str = "aura-growing:";
/// No new byte for this long: the download is taken as broken.
const STALL: Duration = Duration::from_secs(45);
/// The file not there yet (the sender's first bytes on their way): waited for this long.
const OPEN_WAIT: Duration = Duration::from_secs(20);
/// How often the file is looked at again at its end.
const POLL: Duration = Duration::from_millis(150);
/// Paths allowed, newest last; a few are kept.
const KEEP: usize = 16;

static ALLOWED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// `path` may be played while it grows (the app found it for a download of its own).
pub fn allow(path: &Path) {
    let mut a = ALLOWED.lock().unwrap_or_else(|e| e.into_inner());
    a.retain(|p| p != path);
    a.push(path.to_path_buf());
    let over = a.len().saturating_sub(KEEP);
    a.drain(..over);
}

pub(crate) fn allowed(path: &Path) -> bool {
    ALLOWED.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|p| p == path)
}

/// The address that plays `path`, `size` bytes when whole.
pub fn url(path: &Path, size: u64) -> String {
    format!("{}{}:{}", SCHEME, size, path.display())
}

/// The size, the milliseconds to skip (0: none) and the path an address
/// names (None: not a growing file's). The skip is an all-digit field after
/// the size; a path never is one (a Windows path holds a ':' of its own).
pub fn parse(url: &str) -> Option<(u64, u64, PathBuf)> {
    let rest = url.strip_prefix(SCHEME)?;
    let (size, rest) = rest.split_once(':')?;
    let size: u64 = size.parse().ok()?;
    let (skip_ms, path) = match rest.split_once(':') {
        Some((ms, path)) if !ms.is_empty() && ms.bytes().all(|b| b.is_ascii_digit()) => (ms.parse().ok()?, path),
        _ => (0, rest),
    };
    (size > 0 && !path.is_empty()).then(|| (size, skip_ms, PathBuf::from(path)))
}

/// What the decoder is told the bytes are, by the file's extension.
fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("flac") => "audio/flac",
        Some("mp3") => "audio/mpeg",
        Some("ogg" | "oga" | "opus") => "audio/ogg",
        Some("wav") => "audio/wav",
        _ => "",
    }
}

/// The session's network side for a growing file.
pub async fn run(shared: &Arc<RadioShared>, to_decoder: &Sender<Connected>, size: u64, path: PathBuf) {
    use super::{ERR_OTHER, ERR_UNREACHABLE, STOPPED};
    let stopped = || shared.stop.load(Ordering::Acquire);
    if !allowed(&path) {
        shared.fail_kind(ERR_UNREACHABLE, format!("{}: not a download being played", path.display()));
        return;
    }
    let t0 = Instant::now();
    let mut f = loop {
        match std::fs::File::open(&path) {
            Ok(f) => break f,
            Err(_) if t0.elapsed() < OPEN_WAIT && !stopped() => tokio::time::sleep(POLL).await,
            Err(e) => {
                if !stopped() {
                    shared.fail_kind(ERR_UNREACHABLE, format!("{}: {}", path.display(), e));
                }
                return;
            }
        }
    };
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ct = content_type(&path).to_string();
    {
        let mut i = shared.info.lock().unwrap();
        i.connected = true;
        i.connects = 1;
        i.stream_url = path.display().to_string();
        i.content_type = ct.clone();
        i.icy_name = name.clone();
        if i.t_connected_ms.is_none() {
            i.t_connected_ms = Some(shared.t0.elapsed().as_millis() as u64);
        }
    }
    shared.set_title(&name, "file");
    crate::aelog!("[RADIO] growing file: {} ({} bytes when whole, {})", path.display(), size, ct);
    let pipe = Pipe::new();
    if to_decoder.send(Connected { pipe: pipe.clone(), content_type: ct, url: path.display().to_string(), n: 1, gap: false }).is_err() {
        return;
    }
    let mut buf = vec![0u8; 256 * 1024];
    let (mut got, mut grew) = (0u64, Instant::now());
    while got < size {
        if stopped() {
            pipe.finish();
            return;
        }
        match f.read(&mut buf) {
            Ok(0) => {
                if grew.elapsed() > STALL {
                    pipe.finish();
                    shared.fail_kind(ERR_OTHER, format!("the download stopped at {} of {} bytes", got, size));
                    return;
                }
                tokio::time::sleep(POLL).await;
            }
            Ok(n) => {
                let n = n.min((size - got) as usize);
                pipe.write(&buf[..n]);
                got += n as u64;
                grew = Instant::now();
            }
            Err(e) => {
                pipe.finish();
                shared.fail_kind(ERR_OTHER, format!("read {}: {}", path.display(), e));
                return;
            }
        }
    }
    drop(f);
    pipe.finish();
    shared.info.lock().unwrap().connected = false;
    crate::aelog!("[RADIO] growing file: all {} bytes in after {:.1} s; it plays out", size, t0.elapsed().as_secs_f64());
    // The decoder's last frames handed on: the pipe empty and the source's
    // end still for a second.
    let (mut last, mut still) = (-1i64, 0u32);
    let live = loop {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if stopped() {
            return;
        }
        let Some(live) = shared.live.get() else { continue };
        let end = live.end();
        still = if pipe.pending() == 0 && end == last { still + 1 } else { 0 };
        last = end;
        if still >= 4 {
            break live.clone();
        }
    };
    live.close();
    while live.ahead() > 0 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if stopped() {
            return;
        }
    }
    // What the render keeps ahead of the device, and the device's own buffer.
    let tail = shared.render_ahead_s().unwrap_or(2.0) + 1.0;
    tokio::time::sleep(Duration::from_secs_f64(tail)).await;
    if !stopped() {
        crate::aelog!("[RADIO] growing file: played to its end");
        shared.fail_kind(STOPPED, "the track has ended".into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_names_its_size_and_path() {
        let p = Path::new(r"C:\Users\A\AppData\Local\AuraEngine\courier\slskd\incomplete\peer\Music\A - B.flac");
        let u = url(p, 31_457_280);
        assert_eq!(parse(&u), Some((31_457_280, 0, p.to_path_buf())));
        assert_eq!(parse("http://x/y.flac"), None);
        assert_eq!(parse("aura-growing:0:x.flac"), None);
        assert_eq!(parse("aura-growing:12:"), None);
        assert_eq!(parse("aura-growing:12:500:"), None);
    }

    #[test]
    fn an_address_may_say_where_to_play_on_from() {
        let p = r"C:\Users\A\Music\A - B.flac";
        assert_eq!(parse(&format!("aura-growing:99:83250:{p}")), Some((99, 83_250, PathBuf::from(p))));
        // The old address, a Windows path: its drive is not a skip.
        assert_eq!(parse(&format!("aura-growing:99:{p}")), Some((99, 0, PathBuf::from(p))));
        assert_eq!(parse("aura-growing:99:0:/m/a.flac"), Some((99, 0, PathBuf::from("/m/a.flac"))));
        assert_eq!(parse("aura-growing:99:/m/1:2.flac"), Some((99, 0, PathBuf::from("/m/1:2.flac"))));
    }

    #[test]
    fn the_skipped_start_is_dropped_once_across_the_decoders_blocks() {
        use crate::player::settings::PlayerSettings;
        let sh = RadioShared::new(r"aura-growing:99:1500:C:\m\a.flac", &PlayerSettings::default());
        // 1.5 s at 44.1 kHz = 66 150 frames, in blocks of 4096.
        let mut dropped = 0;
        let mut kept = 0;
        for _ in 0..20 {
            let d = sh.lead_to_drop(4096, 44_100);
            dropped += d;
            kept += 4096 - d;
        }
        assert_eq!(dropped, 66_150);
        assert_eq!(kept, 20 * 4096 - 66_150);
        let plain = RadioShared::new(r"aura-growing:99:C:\m\a.flac", &PlayerSettings::default());
        assert_eq!(plain.lead_to_drop(4096, 44_100), 0);
    }

    #[test]
    fn only_a_path_the_app_allowed_is_read() {
        let p = Path::new("/tmp/aura-growing-test/a.flac");
        assert!(!allowed(p));
        allow(p);
        assert!(allowed(p));
        for i in 0..KEEP {
            allow(&PathBuf::from(format!("/tmp/aura-growing-test/{i}.flac")));
        }
        assert!(!allowed(p), "the oldest falls off the list");
    }

    #[test]
    fn the_decoder_is_told_the_format_by_the_extension() {
        assert_eq!(content_type(Path::new("x/A.FLAC")), "audio/flac");
        assert_eq!(content_type(Path::new("x/A.mp3")), "audio/mpeg");
        assert_eq!(content_type(Path::new("x/A.m4a")), "");
    }
}
