//! Try the module from a console:
//!
//! ```text
//! set SLSKD_URL=http://localhost:5030
//! set SLSKD_API_KEY=<the key from slskd.yml>
//! cargo run --profile fast -p aura-courier --example fetch -- "Daft Punk - Get Lucky"
//! ```
//!
//! Add `--list` to only print what the search found, best first.

use std::time::Duration;

use aura_courier::{FetchConfig, FetchOutcome, TrackFetcher};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let list = args.iter().any(|a| a == "--list");
    let track = args.iter().filter(|a| *a != "--list").cloned().collect::<Vec<_>>().join(" ");
    let url = std::env::var("SLSKD_URL").unwrap_or_else(|_| "http://localhost:5030".into());
    let mut cfg = FetchConfig::new(url);
    if let Ok(key) = std::env::var("SLSKD_API_KEY") {
        cfg = cfg.with_api_key(key);
    }
    let fetcher = match TrackFetcher::new(cfg) {
        Ok(f) => f,
        Err(e) => return eprintln!("{e}"),
    };

    if list {
        match fetcher.search(&track).await {
            Ok(found) if found.is_empty() => println!("not found"),
            Ok(found) => {
                for c in found.iter().take(20) {
                    let slot = if c.peer.has_free_slot { "free" } else { "queue" };
                    println!("{:<14} {:<6} q={:<4} {}  [{}]", c.quality.to_string(), slot, c.peer.queue_length, c.filename, c.username);
                }
            }
            Err(e) => eprintln!("{e}"),
        }
        return;
    }

    match fetcher.fetch(&track).await {
        Ok(FetchOutcome::Started(dl)) => {
            println!("found {} copies; downloading {} ({}) from {}", dl.found, dl.file_name(), dl.quality, dl.username);
            let end = fetcher
                .wait(&dl, Duration::from_secs(1), |s| println!("  {:?} {:.0}% ({} B/s)", s.state, s.percent, s.speed as u64))
                .await;
            match end {
                Ok(s) => println!("{:?}; in slskd's downloads: {}", s.state, dl.expected_relative_path()),
                Err(e) => eprintln!("{e}"),
            }
        }
        Ok(FetchOutcome::NotFound) => println!("not found"),
        Ok(FetchOutcome::Unavailable { found }) => println!("{found} copies found, but no peer would send one now"),
        Err(e) => eprintln!("{e}"),
    }
}
