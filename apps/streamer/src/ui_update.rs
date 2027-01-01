//! The interface update (Anton 25.12), for the streamer: the app's signed
//! interface pack of this version (`aura-engine-ui-v<version>-p<N>.zip` on
//! its release) brings the rules (`rules/*.js`, run by `aura_rules`), so the
//! streamer decides as the app does without a new build, and (from 2.4.8,
//! Anton 30.12) the app's pages the remote is made of: a fix to the media
//! library or Discovery reaches the remote with the same pack.
//!
//! The pack is checked as the app checks it: an Ed25519 signature with the
//! app updates' key over
//! `aura-engine-ui-v1\n<tag>\n<N>\n<asset>\n<sha256 hex>\n`, at every start
//! and when downloaded. Kept in `<data>/streamer/ui`; a newer one found on the
//! release (looked for at start and every 6 hours) is taken at once.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use aura_core::update_sig::verify_ed25519;

const CURRENT: &str = env!("CARGO_PKG_VERSION");
const MESSAGE_DOMAIN: &str = "aura-engine-ui-v1";
const MAX_ZIP_BYTES: u64 = 64 << 20;
const MAX_SIG_BYTES: u64 = 4 << 10;
const MAX_RULES_BYTES: u64 = 8 << 20;
const MAX_PAGES_BYTES: u64 = 128 << 20;

/// A pack's contents: the rules, and every file of it (`desktop-app/src`'s
/// paths, "js/player.js").
struct Pack {
    rules: Vec<(String, String)>,
    pages: HashMap<String, Vec<u8>>,
}

type Pages = Arc<HashMap<String, Vec<u8>>>;
static PAGES: RwLock<Option<Pages>> = RwLock::new(None);

/// The file at `path` from the interface update in use, if one is and has it.
pub fn page(path: &str) -> Option<Vec<u8>> {
    let p = PAGES.read().ok()?.clone()?;
    p.get(path).cloned()
}

pub(crate) fn set_pages(pages: Option<HashMap<String, Vec<u8>>>) {
    if let Ok(mut g) = PAGES.write() {
        *g = pages.map(Arc::new);
    }
}
const EVERY: Duration = Duration::from_secs(6 * 3600);

fn release_url() -> String {
    format!("https://api.github.com/repos/ToxaDev/aura-engine/releases/tags/v{CURRENT}")
}

fn asset_name(patch: u32) -> String {
    format!("aura-engine-ui-v{CURRENT}-p{patch}.zip")
}

/// The patch of a pack of this version by its file name.
fn patch_of(name: &str) -> Option<u32> {
    name.strip_prefix(&format!("aura-engine-ui-v{CURRENT}-p"))?.strip_suffix(".zip")?.parse().ok()
}

fn message(patch: u32, asset: &str, sha: &str) -> String {
    format!("{MESSAGE_DOMAIN}\nv{CURRENT}\n{patch}\n{asset}\n{sha}\n")
}

fn dir() -> Option<PathBuf> {
    aura_core::app_dir::root().map(|d| d.join("streamer").join("ui"))
}

/// The rules and the pages in a pack's bytes, once its signature holds.
fn rules_of(zip: &[u8], sig: &str, patch: u32, key: &[u8; 32]) -> Result<Pack, String> {
    let asset = asset_name(patch);
    let sha = aura_core::checksum::sha256_bytes(zip);
    verify_ed25519(key, message(patch, &asset, &sha).as_bytes(), sig.trim())?;
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(zip)).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let mut pages = HashMap::new();
    let mut total = 0u64;
    let mut all = 0u64;
    for i in 0..z.len() {
        let mut e = z.by_index(i).map_err(|e| e.to_string())?;
        let name = e.name().replace('\\', "/");
        if e.is_dir() || name.split('/').any(|part| part == ".." || part.is_empty()) || name.contains(':') {
            continue;
        }
        let mut b = Vec::new();
        (&mut e).take(MAX_PAGES_BYTES - all + 1).read_to_end(&mut b).map_err(|e| e.to_string())?;
        all += b.len() as u64;
        if all > MAX_PAGES_BYTES {
            return Err("the pages are too big".into());
        }
        pages.insert(name.clone(), b);
        let Some(n) = name.strip_prefix("rules/").filter(|n| !n.contains('/') && !n.contains('\\') && n.ends_with(".js")).map(String::from) else {
            continue;
        };
        let s = String::from_utf8(pages[&name].clone()).map_err(|e| e.to_string())?;
        total += s.len() as u64;
        if total > MAX_RULES_BYTES {
            return Err("the rules are too big".into());
        }
        out.push((n, s));
    }
    out.sort();
    if out.is_empty() {
        return Err("no rules in it".into());
    }
    Ok(Pack { rules: out, pages })
}

/// The highest pack kept that holds, with its rules.
fn best_kept(dir: &Path, key: &[u8; 32]) -> Option<(u32, Pack)> {
    let mut patches: Vec<u32> = std::fs::read_dir(dir).ok()?.flatten().filter_map(|e| patch_of(&e.file_name().to_string_lossy())).collect();
    patches.sort_unstable_by(|a, b| b.cmp(a));
    for p in patches {
        let zip = dir.join(asset_name(p));
        let sig = dir.join(format!("{}.sig", asset_name(p)));
        let got = (|| -> Result<_, String> {
            let z = std::fs::read(&zip).map_err(|e| e.to_string())?;
            let s = std::fs::read_to_string(&sig).map_err(|e| e.to_string())?;
            rules_of(&z, &s, p, key)
        })();
        match got {
            Ok(r) => return Some((p, r)),
            Err(e) => aura_core::aelog!("[UI] pack {p} ignored: {e}"),
        }
    }
    None
}

/// The rules at start: `AURA_WEB_DIR`'s (working on them), else the
/// interface update kept, else the ones built in.
pub fn rules_init() {
    if let Some(d) = std::env::var_os("AURA_WEB_DIR").map(|r| PathBuf::from(r).join("desktop-app").join("src").join("rules")) {
        if let Some(files) = aura_rules::from_dir(&d) {
            take_dir(files, &d.display().to_string());
            return;
        }
    }
    let kept = crate::update::active_pubkey().zip(dir()).and_then(|(k, d)| best_kept(&d, &k));
    match kept {
        Some((p, pack)) => take(pack, &format!("interface update {p}")),
        None => take_builtin(),
    }
}

fn take(pack: Pack, source: &str) {
    let n = pack.rules.len();
    let pages = pack.pages.len();
    for e in aura_rules::init(Some(pack.rules), source) {
        aura_core::aelog!("[Rules] not run: {e}");
    }
    set_pages(Some(pack.pages));
    aura_core::aelog!("[Rules] {n} files, {}; {pages} pages for the remote", aura_rules::source());
}

fn take_dir(files: Vec<(String, String)>, source: &str) {
    let n = files.len();
    for e in aura_rules::init(Some(files), source) {
        aura_core::aelog!("[Rules] not run: {e}");
    }
    aura_core::aelog!("[Rules] {n} files, {}", aura_rules::source());
}

fn take_builtin() {
    for e in aura_rules::init(None, "built in") {
        aura_core::aelog!("[Rules] not run: {e}");
    }
    aura_core::aelog!("[Rules] built in");
}

/// The patch of the interface update in use, 0 for none.
pub fn patch_now() -> u32 {
    aura_rules::source().strip_prefix("interface update ").and_then(|p| p.parse().ok()).unwrap_or(0)
}

/// Looks for a newer interface update on this version's release, at start and
/// every 6 hours (a release build only; working on the rules, never).
/// `taken`: told the patch when one came into use, for the pages open.
pub async fn keep_checking(taken: impl Fn(u32) + Send + 'static) {
    if std::env::var_os("AURA_WEB_DIR").is_some() || !crate::update::is_release_build() {
        return;
    }
    loop {
        let was = patch_now();
        if let Err(e) = check_once().await {
            aura_core::aelog!("[UI] interface update check: {e}");
        }
        if patch_now() != was {
            taken(patch_now());
        }
        tokio::time::sleep(EVERY).await;
    }
}

async fn get(client: &reqwest::Client, url: &str, cap: u64) -> Result<Vec<u8>, String> {
    let r = client.get(url).send().await.map_err(|e| e.to_string())?;
    if !r.status().is_success() {
        return Err(format!("HTTP {}", r.status()));
    }
    if r.content_length().unwrap_or(0) > cap {
        return Err("too big".into());
    }
    let b = r.bytes().await.map_err(|e| e.to_string())?;
    if b.len() as u64 > cap {
        return Err("too big".into());
    }
    Ok(b.to_vec())
}

async fn check_once() -> Result<(), String> {
    let key = crate::update::active_pubkey().ok_or("no key")?;
    let dir = dir().ok_or("no data folder")?;
    let client = reqwest::Client::builder()
        .user_agent(crate::update::user_agent())
        .timeout(Duration::from_secs(60))
        .https_only(true)
        .build()
        .map_err(|e| e.to_string())?;
    let rel: serde_json::Value = serde_json::from_slice(&get(&client, &release_url(), 4 << 20).await?).map_err(|e| e.to_string())?;
    let assets = rel["assets"].as_array().cloned().unwrap_or_default();
    let url_of = |n: &str| assets.iter().find(|a| a["name"].as_str() == Some(n)).and_then(|a| a["browser_download_url"].as_str()).map(String::from);
    let best = assets
        .iter()
        .filter_map(|a| patch_of(a["name"].as_str()?))
        .filter(|p| url_of(&format!("{}.sig", asset_name(*p))).is_some())
        .max();
    let Some(p) = best.filter(|p| *p > patch_now()) else { return Ok(()) };
    let name = asset_name(p);
    let (zu, su) = (url_of(&name).ok_or("no zip")?, url_of(&format!("{name}.sig")).ok_or("no sig")?);
    let zip = get(&client, &zu, MAX_ZIP_BYTES).await?;
    let sig = String::from_utf8(get(&client, &su, MAX_SIG_BYTES).await?).map_err(|e| e.to_string())?;
    let pack = rules_of(&zip, &sig, p, &key)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(&name), &zip).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(format!("{name}.sig")), sig.as_bytes()).map_err(|e| e.to_string())?;
    // Older packs and other versions' go.
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n != name && n != format!("{name}.sig") && n.starts_with("aura-engine-ui-") {
            let _ = std::fs::remove_file(e.path());
        }
    }
    aura_core::aelog!("[UI] interface update {p} for {CURRENT}");
    take(pack, &format!("interface update {p}"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pack_name_of_this_version_gives_its_patch() {
        assert_eq!(patch_of(&asset_name(3)), Some(3));
        assert_eq!(patch_of("aura-engine-ui-v0.0.1-p3.zip"), None);
        assert_eq!(patch_of(&format!("{}.sig", asset_name(3))), None);
    }

    #[test]
    fn a_pack_with_a_wrong_signature_gives_nothing() {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            z.start_file("rules/50-x.js", zip::write::FileOptions::default()).unwrap();
            std::io::Write::write_all(&mut z, b"rules.x = () => 1;").unwrap();
            z.finish().unwrap();
        }
        let key = [7u8; 32];
        assert!(rules_of(buf.get_ref(), "AAAA", 1, &key).is_err());
    }
}
