//! Asks the router to forward a TCP port to this machine, prints what it
//! said, then removes the mapping.
//!
//! `cargo run --example portmap -p aura-courier -- 50300`

use std::time::Duration;

use aura_courier::portmap::{PortMap, PortMapState};

#[tokio::main]
async fn main() {
    let port: u16 = std::env::args().nth(1).and_then(|p| p.parse().ok()).unwrap_or(50300);
    let map = PortMap::spawn(port, |s| println!("{s}"));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while map.state() == PortMapState::Pending && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    println!("result: {}", map.state());
    map.release().await;
    println!("mapping removed");
}
