//! The rules against real lines (tests/corpus.tsv): the share read right
//! is printed and must not fall; every miss is listed.

use aura_songname::{fold, parse, parse_with, Hints};

fn eq(a: &str, b: &str) -> bool {
    fold(a) == fold(b)
}

#[test]
fn corpus() {
    run(include_str!("corpus.tsv"), "corpus", 95);
}

/// Lines the rules were not tuned on (see the file's head).
#[test]
fn holdout() {
    run(include_str!("holdout.tsv"), "holdout", 85);
}

fn run(text: &str, name: &str, floor: usize) {
    let (mut n, mut ok, mut ok_at) = (0, 0, 0);
    let mut miss = Vec::new();
    for line in text.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()) {
        let f: Vec<&str> = line.split('\t').collect();
        let (input, artist, title) = (f[0], f.get(1).copied().unwrap_or(""), f.get(2).copied().unwrap_or(""));
        let version: Vec<&str> = f.get(3).map(|v| v.split(';').filter(|s| !s.is_empty()).collect()).unwrap_or_default();
        let feat: Vec<&str> = f.get(4).map(|v| v.split(';').filter(|s| !s.is_empty()).collect()).unwrap_or_default();
        let p = parse(input);
        n += 1;
        let a_ok = eq(p.artist.as_deref().unwrap_or(""), artist);
        let t_ok = eq(&p.title, title);
        let v_ok = p.version.len() == version.len() && p.version.iter().zip(&version).all(|(a, b)| eq(a, b));
        let f_ok = p.featuring.len() == feat.len() && p.featuring.iter().zip(&feat).all(|(a, b)| eq(a, b));
        if a_ok && t_ok {
            ok_at += 1;
        }
        if a_ok && t_ok && v_ok && f_ok {
            ok += 1;
        } else {
            miss.push(format!("{input:?}\n    got  {:?} | {:?} | v{:?} | f{:?}  ({:.2})\n    want {:?} | {:?} | v{:?} | f{:?}", p.artist.as_deref().unwrap_or(""), p.title, p.version, p.featuring, p.confidence, artist, title, version, feat));
        }
    }
    for m in &miss {
        println!("{m}");
    }
    println!("{name}: {ok}/{n} all fields, {ok_at}/{n} artist and title");
    assert!(ok * 100 >= n * floor, "{name}: {ok}/{n}");
}

#[test]
fn library_hints() {
    let h = Hints::new(["Scorpions", "Pink Floyd", "The Weeknd", "Кино", "KAZKA", "Тима Белорусских"]);
    let cases = [
        ("Wind Of Change - Scorpions [Lyrics]", "Scorpions", "Wind Of Change"),
        ("Pink Floyd Time", "Pink Floyd", "Time"),
        ("weeknd blinding lights", "weeknd", "blinding lights"),
        ("blinding lights the weeknd", "the weeknd", "blinding lights"),
        ("Кино Группа крови (HD)", "Кино", "Группа крови"),
        ("Плакала - KAZKA", "KAZKA", "Плакала"),
        ("Незабудка Тима Белорусских", "Тима Белорусских", "Незабудка"),
    ];
    for (input, a, t) in cases {
        let p = parse_with(input, &h);
        assert_eq!((p.artist.as_deref().unwrap_or(""), p.title.as_str()), (a, t), "{input}");
        assert!(p.confidence >= 0.9, "{input}: {}", p.confidence);
    }
    let h = Hints::default().with_context(Some("MORGENSHTERN"));
    assert_eq!(parse_with("01. SHOW.flac", &h).artist.as_deref(), Some("MORGENSHTERN"));
}
