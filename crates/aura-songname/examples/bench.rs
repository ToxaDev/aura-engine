//! How long a line takes: every corpus line read 200 times.
fn main() {
    let lines: Vec<&str> = include_str!("../tests/corpus.tsv").lines().filter(|l| !l.starts_with('#')).map(|l| l.split('\t').next().unwrap()).collect();
    let _ = aura_songname::parse("warm up");
    let t = std::time::Instant::now();
    for _ in 0..200 {
        for l in &lines {
            std::hint::black_box(aura_songname::parse(l));
        }
    }
    let n = lines.len() * 200;
    println!("{n} lines, {:.1} µs a line", t.elapsed().as_secs_f64() * 1e6 / n as f64);
}
