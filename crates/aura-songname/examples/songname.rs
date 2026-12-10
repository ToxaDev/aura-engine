//! Lines from the arguments or stdin, each read and printed:
//! `cargo run -p aura-songname --example songname -- "KAZKA - Плакала (Official Video)"`

use std::io::BufRead;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let lines: Vec<String> = if args.is_empty() { std::io::stdin().lock().lines().map_while(Result::ok).collect() } else { args };
    for l in lines {
        let c = aura_songname::clean(&l);
        let p = aura_songname::parse(&l);
        println!("{l}\n  clean: {:?}\n  artist: {:?}\n  title: {:?}\n  version: {:?}  feat: {:?}  remaster: {:?}  year: {:?}  track: {:?}\n  method: {:?}  confidence: {:.2}  dropped: {:?}", c.text, p.artist, p.title, p.version, p.featuring, p.remaster, p.year, p.track, p.method, p.confidence, p.dropped);
    }
}
