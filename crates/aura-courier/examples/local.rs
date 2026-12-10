//! The whole flow on a desktop, as the player will run it: slskd is fetched
//! and started by the module, the first run signs in (and so registers the
//! name), later runs log in by themselves, then the track is downloaded.
//!
//! ```text
//! cargo run --profile fast -p aura-courier --example local -- --data D:\aura-courier-test "Daft Punk - Get Lucky"
//! ```
//!
//! Options: `--data <folder>` the module's folder (default `./aura-courier-data`),
//! `--share <folder>` (repeatable) the folders to share, `--downloads <folder>`.
//! The first run asks for a Soulseek name and password on the console (or takes
//! them from SOULSEEK_USER / SOULSEEK_PASSWORD).

use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use aura_courier::install::{find_installed, install_slskd};
use aura_courier::local::{LocalSlskd, SignInError};
use aura_courier::FetchOutcome;

fn ask(prompt: &str) -> String {
    print!("{prompt}");
    let _ = std::io::stdout().flush();
    let mut s = String::new();
    let _ = std::io::stdin().read_line(&mut s);
    s.trim().to_string()
}

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let mut data = PathBuf::from("aura-courier-data");
    let mut shares: Vec<PathBuf> = Vec::new();
    let mut downloads: Option<PathBuf> = None;
    let mut words: Vec<String> = Vec::new();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--data" => data = args.next().map(PathBuf::from).unwrap_or(data),
            "--share" => shares.extend(args.next().map(PathBuf::from)),
            "--downloads" => downloads = args.next().map(PathBuf::from),
            _ => words.push(a),
        }
    }
    let track = words.join(" ");

    let bin_dir = data.join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let binary = match find_installed(&bin_dir) {
        Some(b) => b,
        None => {
            println!("downloading slskd…");
            match install_slskd(&bin_dir).await {
                Ok(b) => b,
                Err(e) => return eprintln!("slskd: {e}"),
            }
        }
    };
    println!("slskd: {}", binary.display());

    let local = match LocalSlskd::open(&data, binary) {
        Ok(l) => l,
        Err(e) => return eprintln!("{e}"),
    };
    if !shares.is_empty() {
        if let Err(e) = local.set_shared_dirs(shares).await {
            return eprintln!("{e}");
        }
    }
    if downloads.is_some() {
        let _ = local.set_downloads_dir(downloads).await;
    }
    println!("shared: {:?}", local.settings().await.shared_dirs);
    println!("downloads: {}", local.downloads_dir().await.display());

    let fetcher = match local.start().await {
        Ok(f) => {
            println!("logged in as {}", local.username().await.unwrap_or_default());
            f
        }
        Err(SignInError::NoAccount) => loop {
            println!("first run: a Soulseek name and password (a free name is registered by this login)");
            let user = std::env::var("SOULSEEK_USER").unwrap_or_else(|_| ask("name: "));
            let pass = std::env::var("SOULSEEK_PASSWORD").unwrap_or_else(|_| ask("password: "));
            match local.sign_in(&user, &pass).await {
                Ok(f) => {
                    println!("signed in as {user}; saved for the next runs");
                    break f;
                }
                Err(e) => {
                    eprintln!("{e}");
                    if std::env::var("SOULSEEK_USER").is_ok() {
                        return;
                    }
                }
            }
        },
        Err(e) => return eprintln!("{e}"),
    };

    if track.is_empty() {
        println!("no track given; slskd stays up until Enter");
        ask("");
        local.stop().await;
        return;
    }
    println!("searching: {track}");
    match fetcher.fetch(&track).await {
        Ok(FetchOutcome::Started(dl)) => {
            println!("found {} copies; downloading {} ({}) from {}", dl.found, dl.file_name(), dl.quality, dl.username);
            let end = fetcher
                .wait(&dl, Duration::from_secs(1), |s| println!("  {:?} {:.0}% ({} KB/s)", s.state, s.percent, s.speed as u64 / 1024))
                .await;
            match end {
                Ok(s) => println!("{:?}: {}", s.state, local.downloads_dir().await.join(dl.expected_relative_path()).display()),
                Err(e) => eprintln!("{e}"),
            }
        }
        Ok(FetchOutcome::NotFound) => println!("not found"),
        Ok(FetchOutcome::Unavailable { found }) => println!("{found} copies found, but no peer would send one now"),
        Err(e) => eprintln!("{e}"),
    }
    local.stop().await;
}
