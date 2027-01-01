//! Text folded for comparing: lower case, ё as е, Latin accents off,
//! punctuation as spaces, "&" as "and". Two spellings of one name fold the
//! same; the folded text is never shown. The rules are in
//! `rules/10-songname.js` (`songname_fold`, `songname_similarity`).

use serde_json::json;

/// `s` folded: "Beyoncé & JAY-Z" → "beyonce and jay z".
pub fn fold(s: &str) -> String {
    crate::call("songname_fold", &json!([s]))
        .and_then(|v| v.get(0).and_then(|f| f.as_str()).map(str::to_string))
        .unwrap_or_else(|| s.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" "))
}

/// How alike two texts are, 0..1, by their folded words (Dice over word
/// sets, with a word counting as found when the other text has it or, for
/// words of 4+ letters, one a letter away: typos in hand-typed names).
pub fn similarity(a: &str, b: &str) -> f32 {
    crate::call("songname_similarity", &json!({ "a": a, "b": b }))
        .and_then(|v| v.as_f64())
        .map_or_else(|| if fold(a) == fold(b) { 1.0 } else { 0.0 }, |x| x as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds() {
        assert_eq!(fold("Beyoncé & JAY-Z"), "beyonce and jay z");
        assert_eq!(fold("Ёлка — Прованс"), "елка прованс");
        assert_eq!(fold("Don’t Stop Me Now"), "dont stop me now");
        assert_eq!(fold("RÜFÜS DU SOL"), "rufus du sol");
    }

    #[test]
    fn alike() {
        assert_eq!(similarity("The Weeknd", "the weeknd"), 1.0);
        assert!(similarity("Blinding Lihgts", "Blinding Lights") > 0.99);
        assert!(similarity("Metalica", "Metallica") > 0.99);
        assert!(similarity("IceCube", "Ice Cube") > 0.9);
        assert!(similarity("Time", "Money") < 0.01);
        assert!(similarity("Get Lucky", "Lucky") > 0.6);
    }
}
