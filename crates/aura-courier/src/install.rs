//! Getting slskd itself, unpacked into a folder of the app's. Not needed when
//! the app ships slskd.
//!
//! Where a build of ours exists for this OS and CPU, it is the Aura Engine
//! build of slskd (https://github.com/ToxaDev/slskd, branch `aura`): the
//! official release with one line changed, so a file still downloading may be
//! read by other programs (slskd on Windows otherwise keeps it to itself and
//! the player cannot play a track while it downloads). Its version is pinned
//! here and each archive is checked against its SHA-256 before it is used.
//! Elsewhere it is the latest official release, as before.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest, Sha256};

const LATEST: &str = "https://api.github.com/repos/slskd/slskd/releases/latest";

/// The Aura Engine build of slskd this version of the module installs.
pub const AURA_RELEASE: &str = "0.26.2-aura.2";
const AURA_DOWNLOAD: &str = "https://github.com/ToxaDev/slskd/releases/download";

/// SHA-256 of each archive of [`AURA_RELEASE`], by runtime id.
const AURA_SHA256: &[(&str, &str)] = &[
    ("win-x64", "ac372870654af77d8d3a432cc8223cfd2bb334ab273be44d0ae45747a57347c1"),
    ("linux-x64", "279f70508dccd00c336ae284a901e5034bfc8bf26827e0196d8be508bf599cf2"),
    ("linux-arm64", "064dc9eb66e343f7b0fda1fbd0e682a74d600929addc20003fde87bb84bd06a4"),
    ("osx-x64", "ea751d9040cab3470f36ebd41784ff760534e1ec93ce83be42049f296257901c"),
    ("osx-arm64", "b8a676c474d7e3a24c7848a1335791853f8b8b5b010f215d57257599258dc12f"),
];

/// The SHA-256 of our build's archive for this runtime, if we build one for it.
fn aura_sha256(rid: &str) -> Option<&'static str> {
    AURA_SHA256.iter().find(|(r, _)| *r == rid).map(|(_, s)| *s)
}

/// Whether `exe` is an Aura Engine build of slskd (its folder `slskd-<v>-aura.<n>`).
pub fn is_aura(exe: &Path) -> bool {
    exe.parent().and_then(|d| d.file_name()).is_some_and(|n| n.to_string_lossy().contains("-aura."))
}

/// Whether the slskd at `exe` should give way to our build: an earlier build
/// of ours (0.26.2-aura.1 before aura.2), or an official one no newer than
/// ours (a newer one may have moved its data on, which an older slskd should
/// not read) — and there is a build of ours for this OS and CPU.
pub fn wants_aura(exe: &Path) -> bool {
    let version = |s: &str| -> Option<Vec<u64>> { s.split('-').next()?.split('.').map(|n| n.parse().ok()).collect() };
    let build = |s: &str| -> u64 { s.rsplit_once("-aura.").and_then(|(_, n)| n.parse().ok()).unwrap_or(0) };
    let Some(name) = exe.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned()) else { return false };
    let Some(v) = name.strip_prefix("slskd-") else { return false };
    let older = if is_aura(exe) {
        (version(v), build(v)) < (version(AURA_RELEASE), build(AURA_RELEASE))
    } else {
        version(v).is_some_and(|v| Some(v) <= version(AURA_RELEASE))
    };
    older && runtime_id().and_then(aura_sha256).is_some()
}

/// slskd's executable name on this OS.
pub const BINARY: &str = if cfg!(windows) { "slskd.exe" } else { "slskd" };

/// slskd's name for this OS and CPU in its release files (`slskd-<v>-<rid>.zip`).
pub fn runtime_id() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("win-x64"),
        ("windows", "aarch64") => Some("win-arm64"),
        ("linux", "x86_64") => Some("linux-x64"),
        ("linux", "aarch64") => Some("linux-arm64"),
        ("linux", "arm") => Some("linux-arm"),
        ("macos", "x86_64") => Some("osx-x64"),
        ("macos", "aarch64") => Some("osx-arm64"),
        _ => None,
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

/// The executable of an slskd already unpacked under `dir`: an Aura Engine
/// build before an official one, then the newest version folder.
pub fn find_installed(dir: &Path) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("slskd-")))
        .map(|p| p.join(BINARY))
        .filter(|b| b.is_file())
        .collect();
    found.sort_by_key(|b| (is_aura(b), b.clone()));
    found.pop()
}

/// Downloads slskd for this platform into `dir/slskd-<version>/` and returns
/// its executable: our build ([`AURA_RELEASE`], checked against its SHA-256)
/// where there is one, else the latest official release. Does nothing if that
/// version is there already.
pub async fn install_slskd(dir: &Path) -> Result<PathBuf, String> {
    let rid = runtime_id().ok_or("slskd has no build for this OS and CPU")?;
    let http = reqwest::Client::builder()
        .user_agent(concat!("aura-courier/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;
    if let Some(sum) = aura_sha256(rid) {
        let target = dir.join(format!("slskd-{AURA_RELEASE}"));
        let exe = target.join(BINARY);
        if exe.is_file() {
            return Ok(exe);
        }
        let name = format!("slskd-{AURA_RELEASE}-{rid}.zip");
        let bytes = http
            .get(format!("{AURA_DOWNLOAD}/{AURA_RELEASE}/{name}"))
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| format!("{name}: {e}"))?
            .bytes()
            .await
            .map_err(|e| format!("{name}: {e}"))?;
        if !sha256_is(&bytes, sum) {
            return Err(format!("{name}: not the file this version expects (SHA-256)"));
        }
        return unpack(&bytes, dir, AURA_RELEASE, &name, &target);
    }
    let rel: Release = http
        .get(LATEST)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("release list: {e}"))?
        .json()
        .await
        .map_err(|e| format!("release list: {e}"))?;
    let suffix = format!("-{rid}.zip");
    let asset = rel
        .assets
        .iter()
        .find(|a| a.name.ends_with(&suffix))
        .ok_or_else(|| format!("slskd {} has no {rid} build", rel.tag_name))?;
    let target = dir.join(format!("slskd-{}", rel.tag_name.trim_start_matches('v')));
    let exe = target.join(BINARY);
    if exe.is_file() {
        return Ok(exe);
    }
    let bytes = http
        .get(&asset.browser_download_url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("{}: {e}", asset.name))?
        .bytes()
        .await
        .map_err(|e| format!("{}: {e}", asset.name))?;
    unpack(&bytes, dir, &rel.tag_name, &asset.name, &target)
}

fn sha256_is(bytes: &[u8], hex: &str) -> bool {
    let got: String = Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect();
    got.eq_ignore_ascii_case(hex)
}

/// Unpacks an slskd archive next to `target` and moves it there whole.
fn unpack(bytes: &[u8], dir: &Path, tag: &str, name: &str, target: &Path) -> Result<PathBuf, String> {
    let tmp = dir.join(format!(".slskd-{tag}.partial"));
    let _ = std::fs::remove_dir_all(&tmp);
    unzip(bytes, &tmp)?;
    if !tmp.join(BINARY).is_file() {
        return Err(format!("{name} holds no {BINARY}"));
    }
    std::fs::rename(&tmp, target).map_err(|e| e.to_string())?;
    Ok(target.join(BINARY))
}

fn unzip(bytes: &[u8], to: &Path) -> Result<(), String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|e| e.to_string())?;
        // Only paths that stay inside `to`.
        let Some(rel) = f.enclosed_name().map(|p| p.to_path_buf()) else { continue };
        let out = to.join(rel);
        if f.is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut buf = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut buf).map_err(|e| e.to_string())?;
        std::fs::write(&out, buf).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        if let Some(mode) = f.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&out, std::fs::Permissions::from_mode(mode));
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let exe = to.join(BINARY);
        if exe.is_file() {
            let _ = std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_runtime_id_here() {
        assert!(runtime_id().is_some());
    }

    #[test]
    fn unzip_skips_escaping_paths() {
        use std::io::Write;
        let mut buf = Vec::new();
        {
            let mut z = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
            let o = zip::write::FileOptions::default();
            z.start_file(BINARY, o).unwrap();
            z.write_all(b"x").unwrap();
            z.start_file("../evil", o).unwrap();
            z.write_all(b"y").unwrap();
            z.finish().unwrap();
        }
        let dir = std::env::temp_dir().join(format!("aura-courier-unzip-{}", std::process::id()));
        unzip(&buf, &dir.join("out")).unwrap();
        assert!(dir.join("out").join(BINARY).is_file());
        assert!(!dir.join("evil").exists());
        assert_eq!(find_installed(&dir), None);
        std::fs::rename(dir.join("out"), dir.join("slskd-1.0.0")).unwrap();
        assert_eq!(find_installed(&dir), Some(dir.join("slskd-1.0.0").join(BINARY)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn our_build_comes_before_an_official_one() {
        let dir = std::env::temp_dir().join(format!("aura-courier-aura-{}", std::process::id()));
        for v in ["slskd-0.26.2-aura.2", "slskd-0.27.0"] {
            std::fs::create_dir_all(dir.join(v)).unwrap();
            std::fs::write(dir.join(v).join(BINARY), b"x").unwrap();
        }
        let found = find_installed(&dir).unwrap();
        assert_eq!(found, dir.join("slskd-0.26.2-aura.2").join(BINARY));
        assert!(is_aura(&found));
        assert!(!wants_aura(&found));
        let ours_here = runtime_id().and_then(aura_sha256).is_some();
        assert_eq!(wants_aura(&dir.join("slskd-0.26.2").join(BINARY)), ours_here);
        assert_eq!(wants_aura(&dir.join("slskd-0.25.9").join(BINARY)), ours_here);
        assert!(!wants_aura(&dir.join("slskd-0.27.0").join(BINARY)), "a newer official one stays");
        assert_eq!(wants_aura(&dir.join("slskd-0.26.2-aura.1").join(BINARY)), ours_here, "an earlier build of ours gives way");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn every_build_of_ours_has_a_real_sha256() {
        for (rid, sum) in AURA_SHA256 {
            assert!(sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit()), "{rid}");
        }
        assert!(sha256_is(b"abc", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
        assert!(!sha256_is(b"abd", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
    }
}
