//! Getting slskd itself: the latest release from GitHub for this OS and CPU,
//! unpacked into a folder of the app's. Not needed when the app ships slskd.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Deserialize;

const LATEST: &str = "https://api.github.com/repos/slskd/slskd/releases/latest";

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

/// The executable of an slskd already unpacked under `dir` (newest version folder).
pub fn find_installed(dir: &Path) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("slskd-")))
        .map(|p| p.join(BINARY))
        .filter(|b| b.is_file())
        .collect();
    found.sort();
    found.pop()
}

/// Downloads the latest slskd for this platform into `dir/slskd-<version>/`
/// and returns its executable. Does nothing if that version is there already.
pub async fn install_slskd(dir: &Path) -> Result<PathBuf, String> {
    let rid = runtime_id().ok_or("slskd has no build for this OS and CPU")?;
    let http = reqwest::Client::builder()
        .user_agent(concat!("aura-courier/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;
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
    let tmp = dir.join(format!(".slskd-{}.partial", rel.tag_name));
    let _ = std::fs::remove_dir_all(&tmp);
    unzip(&bytes, &tmp)?;
    if !tmp.join(BINARY).is_file() {
        return Err(format!("{} holds no {BINARY}", asset.name));
    }
    std::fs::rename(&tmp, &target).map_err(|e| e.to_string())?;
    Ok(exe)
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
}
