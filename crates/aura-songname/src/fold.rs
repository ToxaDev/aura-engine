//! Text folded for comparing: lower case, ё as е, Latin accents off,
//! punctuation as spaces, "&" as "and". Two spellings of one name fold the
//! same; the folded text is never shown.

/// `s` folded: "Beyoncé & JAY-Z" → "beyonce and jay z".
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        match c {
            'ё' => out.push('е'),
            'й' => out.push('и'),
            '&' | '+' => out.push_str(" and "),
            c if c.is_alphanumeric() => match plain(c) {
                Some(p) => out.push_str(p),
                None => out.push(c),
            },
            // An apostrophe joins: "don't" → "dont".
            '\'' | '’' | '`' | 'ʼ' => {}
            _ => out.push(' '),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The words of `s`, folded.
pub fn words(s: &str) -> Vec<String> {
    fold(s).split(' ').filter(|w| !w.is_empty()).map(str::to_string).collect()
}

/// A Latin letter with a mark, as the plain letter(s).
fn plain(c: char) -> Option<&'static str> {
    Some(match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'æ' => "ae",
        'ç' | 'ć' | 'č' => "c",
        'ď' | 'đ' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => "e",
        'ğ' => "g",
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' | 'ı' => "i",
        'ł' => "l",
        'ñ' | 'ń' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => "o",
        'œ' => "oe",
        'ř' => "r",
        'ś' | 'š' | 'ş' => "s",
        'ß' => "ss",
        'ť' | 'ţ' => "t",
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' => "u",
        'ý' | 'ÿ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        _ => return None,
    })
}

/// How alike two texts are, 0..1, by their folded words (Dice over word
/// sets, with a word counting as found when the other text has it or, for
/// words of 4+ letters, one a letter away: typos in hand-typed names).
pub fn similarity(a: &str, b: &str) -> f32 {
    let (wa, wb) = (words(a), words(b));
    if wa.is_empty() || wb.is_empty() {
        return if wa.is_empty() && wb.is_empty() { 1.0 } else { 0.0 };
    }
    if wa == wb {
        return 1.0;
    }
    // Written together or apart: "Ice Cube" and "IceCube".
    if wa.concat() == wb.concat() {
        return 0.97;
    }
    let found = |w: &String, other: &[String]| other.iter().any(|o| o == w || (w.chars().count() >= 4 && near(w, o)));
    let hits = wa.iter().filter(|w| found(w, &wb)).count() + wb.iter().filter(|w| found(w, &wa)).count();
    hits as f32 / (wa.len() + wb.len()) as f32
}

/// One edit (a letter added, dropped or changed, or two swapped) apart.
fn near(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (n, m) = (a.len(), b.len());
    if n.abs_diff(m) > 1 || b.len() < 4 {
        return false;
    }
    let mut i = 0;
    while i < n.min(m) && a[i] == b[i] {
        i += 1;
    }
    if i == n.min(m) {
        return true;
    }
    if n == m {
        // Changed, or two neighbours swapped.
        a[i + 1..] == b[i + 1..] || (i + 1 < n && a[i] == b[i + 1] && a[i + 1] == b[i] && a[i + 2..] == b[i + 2..])
    } else if n > m {
        a[i + 1..] == b[i..]
    } else {
        a[i..] == b[i + 1..]
    }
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
