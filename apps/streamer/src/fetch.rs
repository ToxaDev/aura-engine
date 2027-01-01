//! Discovery's Soulseek on the streamer: the app's commands
//! (`aura_discovery::courier`) and the import of a finished track into a
//! music folder. Its events go to every open page. As everywhere here, what
//! a page sends counts only inside the music folders: Soulseek's own folder
//! and the shared folders are music folders or nothing, and a file is
//! imported only from Soulseek's downloads.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use aura_discovery::courier::{self as hub, Emit};
use aura_discovery::import::{import_track, replace_track, ImportAsk, ReplaceAsk};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::server::Shared;

/// The commands answered here.
const COMMANDS: &[&str] = &[
    "courier_info",
    "courier_init",
    "courier_sign_in",
    "courier_sign_out",
    "courier_set_downloads_dir",
    "courier_set_shared",
    "courier_fetch",
    "courier_wait",
    "courier_cancel",
    "courier_partial",
    "courier_net",
    "lib_import_track",
    "lib_replace_track",
    "brainz_fetch",
    "brainz_token_get",
    "brainz_token_set",
    "brainz_token_check",
    "dlq_call",
];

pub fn handles(cmd: &str) -> bool {
    COMMANDS.contains(&cmd)
}

/// The request's arguments, as the pages send them (camelCase).
fn args<T: DeserializeOwned>(v: Value) -> Result<T, String> {
    serde_json::from_value(v).map_err(|e| format!("bad arguments: {e}"))
}

fn to(v: impl serde::Serialize) -> Result<Value, String> {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

fn to_pages(s: &Shared) -> Emit {
    let s = s.clone();
    Arc::new(move |name: &str, payload| s.emit(name, payload))
}

/// `p` is inside `dir`, both as the disk has them (no `..`, no links out).
fn inside(p: &Path, dir: &Path) -> bool {
    match (p.canonicalize(), dir.canonicalize()) {
        (Ok(p), Ok(d)) => p.starts_with(d),
        _ => false,
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Init {
    install: Option<bool>,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SignIn {
    name: String,
    pass: String,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Dir {
    dir: Option<String>,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Dirs {
    dirs: Vec<String>,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fetch {
    query: String,
    artist: Option<String>,
    album: Option<String>,
    title: Option<String>,
    #[serde(default)]
    need: Option<String>,
    #[serde(default)]
    resume: Option<hub::Resume>,
    #[serde(default)]
    take: Option<String>,
    /// Upgrade: only a copy better than this file is fetched.
    #[serde(default)]
    better_than: Option<hub::BetterThan>,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Id {
    id: String,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct BrainzAsk {
    ask: aura_discovery::brainz::Ask,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Token {
    token: Option<String>,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Import {
    ask: ImportAsk,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Replace {
    ask: ReplaceAsk,
}

pub async fn call(s: &Shared, cmd: &str, a: Value) -> Result<Value, String> {
    let c = &*s.courier;
    match cmd {
        "courier_info" => to(hub::courier_info(c).await?),
        "courier_init" => {
            let a: Init = args(a)?;
            to(hub::courier_init(&to_pages(s), c, a.install).await?)
        }
        "courier_sign_in" => {
            let a: SignIn = args(a)?;
            to(hub::courier_sign_in(&to_pages(s), c, a.name, a.pass).await?)
        }
        "courier_sign_out" => to(hub::courier_sign_out(c).await?),
        "courier_set_downloads_dir" => {
            let a: Dir = args(a)?;
            let dir = a.dir.filter(|d| !d.trim().is_empty());
            if dir.as_deref().is_some_and(|d| !s.lib.allowed(d)) {
                return Err("On the streamer, Soulseek's folder is its own or one inside a music folder.".into());
            }
            to(hub::courier_set_downloads_dir(c, dir).await?)
        }
        "courier_set_shared" => {
            let a: Dirs = args(a)?;
            let dirs = a.dirs.into_iter().filter(|d| s.lib.allowed(d)).collect();
            to(hub::courier_set_shared(c, dirs).await?)
        }
        "courier_fetch" => {
            let a: Fetch = args(a)?;
            to(hub::courier_fetch(&to_pages(s), c, a.query, a.artist, a.album, a.title, a.need, a.resume, a.take, a.better_than).await?)
        }
        "courier_wait" => {
            let a: Id = args(a)?;
            to(hub::courier_wait(&to_pages(s), c, a.id).await?)
        }
        "courier_cancel" => {
            let a: Id = args(a)?;
            to(hub::courier_cancel(c, a.id).await?)
        }
        "courier_partial" => {
            let a: Id = args(a)?;
            to(hub::courier_partial(c, a.id).await?)
        }
        "courier_net" => to(hub::courier_net(c)),
        // The download queue, the same for every page (queue.rs).
        "dlq_call" => {
            #[derive(serde::Deserialize)]
            struct Q {
                cmd: String,
                #[serde(default)]
                args: Value,
            }
            let a: Q = args(a)?;
            let c2 = s.courier.clone();
            aura_discovery::queue::shared(|| c2.queue_file("streamer")).command(&a.cmd, &a.args)
        }
        "lib_import_track" => {
            let a: Import = args(a)?;
            let downloads: Option<PathBuf> = c.downloads_dir().await;
            let from_soulseek = move |p: &Path| downloads.as_deref().is_some_and(|d| inside(p, d));
            to(import_track(a.ask, &s.lib.roots(), &from_soulseek).await?)
        }
        // Upgrade from the remote: only a file of the music folders is
        // replaced, only by one Soulseek downloaded.
        "lib_replace_track" => {
            let a: Replace = args(a)?;
            if !s.lib.allowed(a.ask.old.trim()) {
                return Err("On the streamer, only a file in a music folder is upgraded.".into());
            }
            let downloads: Option<PathBuf> = c.downloads_dir().await;
            let from_soulseek = move |p: &Path| downloads.as_deref().is_some_and(|d| inside(p, d));
            let to_bin = |p: &Path| {
                std::thread::scope(|sc| sc.spawn(|| aura_core::filters_dl::storage::to_recycle_bin(p)).join()).unwrap_or_else(|_| Err("The Recycle Bin failed.".into()))
            };
            to(replace_track(a.ask, &s.lib.roots(), &from_soulseek, &to_bin).await?)
        }
        // Discovery's catalogue, asked by the server for every page (one pace,
        // one disk cache, the streamer's own token).
        "brainz_fetch" => to(brainz().fetch(args::<BrainzAsk>(a)?.ask).await?),
        "brainz_token_get" => to(brainz().token_info()),
        "brainz_token_set" => to(brainz().set_token(args::<Token>(a)?.token)?),
        "brainz_token_check" => to(brainz().check_token(args::<Token>(a)?.token).await),
        _ => Err(format!("{cmd} is not available on the streamer")),
    }
}

/// The download queue, run here: files only from Soulseek's downloads,
/// only into the music folders, as the commands above.
pub fn start_queue(s: &Shared) {
    let c = s.courier.clone();
    let q = aura_discovery::queue::shared(|| c.queue_file("streamer"));
    let (l1, l2, l3) = (s.lib.clone(), s.lib.clone(), s.lib.clone());
    q.start(aura_discovery::queue::Host {
        courier: s.courier.clone(),
        emit: to_pages(s),
        spawn: Arc::new(|f| {
            tokio::spawn(f);
        }),
        roots: Arc::new(move || l1.roots()),
        downloads_only: true,
        to_bin: Arc::new(|p: &Path| {
            std::thread::scope(|sc| sc.spawn(|| aura_core::filters_dl::storage::to_recycle_bin(p)).join()).unwrap_or_else(|_| Err("The Recycle Bin failed.".into()))
        }),
        same: Arc::new(move |a: &str, b: &str| aura_core::library::same_recording(&l2.index, a, b).map(|x| x.0)),
        arrived: Arc::new(move |from: &str, to: &str| {
            if !from.is_empty() {
                let _ = l3.command("lib_moved", serde_json::json!({ "pairs": [[from, to]] }));
            }
            let _ = l3.command("lib_rescan", serde_json::json!({}));
        }),
    });
}

fn brainz() -> &'static aura_discovery::brainz::Brainz {
    aura_discovery::brainz::shared(aura_discovery::brainz::default_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_counts_only_inside_its_folder() {
        let dir = std::env::temp_dir().join(format!("aura-fetch-{}", std::process::id()));
        let sub = dir.join("dl");
        std::fs::create_dir_all(&sub).unwrap();
        let f = sub.join("t.flac");
        std::fs::write(&f, b"x").unwrap();
        assert!(inside(&f, &sub));
        assert!(!inside(&sub.join("..").join("t.flac"), &sub));
        assert!(!inside(&dir, &sub));
        assert!(!inside(&sub.join("missing.flac"), &sub));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn its_commands_are_the_app_s() {
        for c in ["courier_info", "courier_fetch", "courier_wait", "lib_import_track", "lib_replace_track", "brainz_fetch", "brainz_token_check"] {
            assert!(handles(c), "{c}");
        }
        assert!(!handles("courier_reveal") && !handles("lib_roots"));
    }
}
