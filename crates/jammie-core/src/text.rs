//! Text normalisation for search, matching and sorting.
//!
//! Display strings are never modified — these functions produce *keys*.
//! Design goals: non-Latin scripts work natively, accents/case never matter, and transliterated
//! input (typing `bjork`, `kino`, `sigur ros`) finds `Björk`, `Кино`, `Sigur Rós`.

use once_cell::sync::Lazy;
use regex::Regex;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// Latin, Greek and Cyrillic base characters: combining marks on these are diacritics we fold
/// away. On other scripts (Devanagari, Thai, Hebrew points, Japanese dakuten…) marks carry
/// meaning and are preserved.
fn is_lgc(c: char) -> bool {
    matches!(c as u32,
        0x0041..=0x024F   // Basic Latin letters … Latin Extended-B
        | 0x0250..=0x02AF // IPA
        | 0x0370..=0x03FF // Greek
        | 0x0400..=0x052F // Cyrillic + supplement
        | 0x1E00..=0x1EFF // Latin Extended Additional
        | 0x1F00..=0x1FFF // Greek Extended
        | 0x2C60..=0x2C7F // Latin Extended-C
        | 0xA720..=0xA7FF // Latin Extended-D
        | 0xAB30..=0xAB6F // Latin Extended-E
    )
}

/// Punctuation variants that should compare equal.
fn canonical_punct(c: char) -> char {
    match c {
        '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' | '\u{2032}' | '\u{00B4}' | '\u{0060}' => '\'',
        '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' | '\u{2033}' | '\u{00AB}' | '\u{00BB}' => '"',
        '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' | '\u{2015}' | '\u{2212}' => '-',
        '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}' => ' ',
        _ => c,
    }
}

/// Case-, accent- and width-insensitive form, script preserving.
///
/// `"Björk"` → `"bjork"`, `"ＡＢＣ"` → `"abc"`, `"Straße"` → `"strasse"`, `"Кино"` → `"кино"`,
/// `"ガ"` stays `"ガ"`.
pub fn fold(s: &str) -> String {
    let nfkc: String = s.nfkc().map(canonical_punct).collect();
    let folded = caseless::default_case_fold_str(&nfkc);
    let mut out = String::with_capacity(folded.len());
    let mut last_base_lgc = false;
    for c in folded.nfd() {
        if is_combining_mark(c) {
            if !last_base_lgc {
                out.push(c);
            }
        } else {
            last_base_lgc = is_lgc(c);
            out.push(c);
        }
    }
    let composed: String = out.nfc().collect();
    collapse_whitespace(&composed)
}

/// ASCII transliteration of the folded form. `"Кино"` → `"kino"`, `"Sigur Rós"` → `"sigur ros"`.
pub fn translit(s: &str) -> String {
    let f = fold(s);
    let t = any_ascii::any_ascii(&f).to_lowercase();
    collapse_whitespace(&t)
}

/// Whether the transliterated form differs meaningfully (i.e. worth indexing separately).
pub fn needs_translit(s: &str) -> bool {
    !s.is_ascii()
}

/// Collapse runs of whitespace into single spaces and trim.
pub fn collapse_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for c in s.chars() {
        if c.is_whitespace() {
            if !prev_space {
                out.push(' ');
            }
            prev_space = true;
        } else {
            out.push(c);
            prev_space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// Key for equality matching of names/titles: folded + transliterated, punctuation removed,
/// `&`/`+` → `and`. Falls back to the folded string for names made only of symbols (`!!!`, `†‡†`).
pub fn match_key(s: &str) -> String {
    let t = translit(s);
    let mut out = String::with_capacity(t.len());
    for word in t.split(' ') {
        let w: String = match word {
            "&" | "+" | "'n'" | "n'" => "and".to_string(),
            w => w.chars().filter(|c| c.is_alphanumeric()).collect(),
        };
        if !w.is_empty() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&w);
        }
    }
    let out = out.replace('&', "and");
    if out.is_empty() { fold(s) } else { out }
}

/// Match key for artist names: also drops a leading English article ("The Beatles" ≡ "Beatles").
/// [`artist_key`] with only letters and digits: "purity://filter" and "Purity Filter" agree.
pub fn compact_artist_key(s: &str) -> String {
    artist_key(s).chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Whether two artist credits name the same artist, ignoring case, punctuation and spacing
/// ("purity://filter" = "Purity Filter"); a credit that contains the other counts
/// ("Kim Petras & SOPHIE" names Kim Petras).
pub fn same_artist(a: &str, b: &str) -> bool {
    let (a, b) = (compact_artist_key(a), compact_artist_key(b));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    a == b || (b.chars().count() >= 3 && a.contains(&b)) || (a.chars().count() >= 3 && b.contains(&a))
}

pub fn artist_key(s: &str) -> String {
    let k = match_key(s);
    k.strip_prefix("the ").map(str::to_string).unwrap_or(k)
}

const ARTICLES: &[&str] = &[
    "the ", "a ", "an ", "le ", "la ", "les ", "l'", "el ", "los ", "las ", "die ", "der ", "das ",
    "il ", "lo ", "gli ", "de ", "het ", "een ", "os ", "as ",
];

/// Key for alphabetical ordering. Leading articles and punctuation are ignored, text is
/// transliterated so mixed-script libraries interleave sensibly, and digit runs are zero padded
/// so "2 Unlimited" sorts before "10cc".
pub fn sort_key(s: &str) -> String {
    let mut t = translit(s);
    for a in ARTICLES {
        if let Some(rest) = t.strip_prefix(a) {
            if !rest.trim().is_empty() {
                t = rest.to_string();
            }
            break;
        }
    }
    let trimmed = t.trim_start_matches(|c: char| !c.is_alphanumeric());
    let base = if trimmed.is_empty() { t.as_str() } else { trimmed };
    let mut out = String::with_capacity(base.len() + 8);
    let mut digits = String::new();
    for c in base.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
        } else {
            if !digits.is_empty() {
                out.push_str(&format!("{:0>8}", digits));
                digits.clear();
            }
            out.push(c);
        }
    }
    if !digits.is_empty() {
        out.push_str(&format!("{:0>8}", digits));
    }
    out
}

/// First letter bucket for A–Z jump bars: 'A'..'Z' or '#'.
pub fn index_letter(sort_key: &str) -> char {
    match sort_key.chars().next() {
        Some(c) if c.is_ascii_alphabetic() => c.to_ascii_uppercase(),
        _ => '#',
    }
}

static NOISE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?ix)
        \s*[\(\[\{【]\s*(?:
            official\s*(?:music\s*)?(?:video|audio|lyric\s*video|visuali[sz]er|mv|clip)?
          | (?:music|lyric|lyrics)\s*video | lyrics? | audio | video | visuali[sz]er | mv | m/v
          | hd | hq | 4k | 1080p | 720p | explicit | clean | dirty
          | (?:\d{4}\s*)?(?:digital(?:ly)?\s*)?remaster(?:ed)?(?:\s*\d{4})?(?:\s*version)?
          | (?:feat\.?|ft\.?|featuring|with)\s+[^\)\]\}】]*
          | free\s*download | out\s*now
        )\s*[\)\]\}】]
        | \s+-\s+(?:\d{4}\s*)?(?:digital(?:ly)?\s*)?remaster(?:ed)?(?:\s*\d{4})?(?:\s*version)?\s*$
        | \s+(?:feat\.?|ft\.?|featuring)\s+.*$
        ",
    )
    .unwrap()
});

/// Remove noise that differs between sources but not between recordings:
/// `"Song (Official Music Video) [HD]"` → `"Song"`, `"Song - 2011 Remaster"` → `"Song"`,
/// `"Song (feat. X)"` → `"Song"`. Version markers (Live, Remix, Acoustic…) are kept.
pub fn clean_title(s: &str) -> String {
    let mut cur = s.to_string();
    for _ in 0..4 {
        let next = NOISE_RE.replace_all(&cur, "").to_string();
        if next == cur {
            break;
        }
        cur = next;
    }
    let cur = collapse_whitespace(&cur);
    let cur = cur.trim_matches(|c: char| c == '-' || c == '|' || c.is_whitespace()).to_string();
    if cur.is_empty() { collapse_whitespace(s) } else { cur }
}

static VERSION_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)\b(live|remix|rmx|acoustic|unplugged|instrumental|demo|edit|radio edit|extended|club mix|dub|cover|karaoke|sped up|slowed|reverb|nightcore|8d|orchestral|piano version|a cappella|acapella|session|rehearsal|mono|stereo|reprise|interlude|version)\b",
    )
    .unwrap()
});

/// Version markers present in a title (lowercased), used to avoid matching e.g. a live
/// recording to the studio version.
pub fn version_markers(s: &str) -> Vec<String> {
    let mut v: Vec<String> = VERSION_RE
        .find_iter(&clean_title(s))
        .map(|m| m.as_str().to_lowercase())
        .collect();
    v.sort();
    v.dedup();
    v
}

static FEAT_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\s*[\(\[]?\s*\b(?:feat\.?|ft\.?|featuring)\s+([^\)\]]+?)\s*[\)\]]?\s*$").unwrap()
});

/// Split featured artists out of a title or artist string:
/// `"Song (feat. A & B)"` → `("Song", ["A", "B"])`.
pub fn split_featured(s: &str) -> (String, Vec<String>) {
    if let Some(caps) = FEAT_RE.captures(s) {
        let whole = caps.get(0).unwrap();
        let main = s[..whole.start()].trim().to_string();
        let feats = caps[1]
            .split(|c| c == ',' || c == '&' || c == '、')
            .flat_map(|p| p.split(" and "))
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect();
        if !main.is_empty() {
            return (main, feats);
        }
    }
    (s.trim().to_string(), vec![])
}

static TITLE_FEAT_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?ix)
          [\(\[【]\s*(?:feat\.?|ft\.?|featuring|with)\s+([^\)\]】]+?)\s*[\)\]】]
        | \s(?:feat\.|ft\.|featuring)\s+([^\(\[【]+?)\s*(?:[\(\[【]|$)
        ",
    )
    .unwrap()
});

/// Featured artists named in a track title: `"Song (feat. A & B) [Remix]"` → `["A", "B"]`,
/// `"Song ft. A"` → `["A"]`. A bracketed `(with A)` counts too; a bare "with" in the title
/// ("Dancing with Myself") doesn't.
pub fn featured_in_title(title: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for caps in TITLE_FEAT_RE.captures_iter(title) {
        let Some(m) = caps.get(1).or_else(|| caps.get(2)) else { continue };
        for p in m.as_str().split(|c| c == ',' || c == '&' || c == '、').flat_map(|p| p.split(" and ")) {
            let p = p.trim();
            if !p.is_empty() && !out.iter().any(|o| artist_key(o) == artist_key(p)) {
                out.push(p.to_string());
            }
        }
    }
    out
}

/// Similarity of two titles in 0..=1, robust to noise, accents, scripts and word order.
pub fn title_similarity(a: &str, b: &str) -> f64 {
    let ka = match_key(&clean_title(a));
    let kb = match_key(&clean_title(b));
    key_similarity(&ka, &kb)
}

/// Similarity of two artist names in 0..=1.
pub fn artist_similarity(a: &str, b: &str) -> f64 {
    key_similarity(&artist_key(a), &artist_key(b))
}

/// Similarity of two already-normalised keys.
pub fn key_similarity(ka: &str, kb: &str) -> f64 {
    if ka.is_empty() || kb.is_empty() {
        return 0.0;
    }
    if ka == kb {
        return 1.0;
    }
    let lev = strsim::normalized_levenshtein(ka, kb);
    let jw = strsim::jaro_winkler(ka, kb) * 0.95;
    let ta: std::collections::BTreeSet<&str> = ka.split(' ').collect();
    let tb: std::collections::BTreeSet<&str> = kb.split(' ').collect();
    let inter = ta.intersection(&tb).count() as f64;
    let token = if ta.is_empty() || tb.is_empty() { 0.0 } else { inter / (ta.len().max(tb.len()) as f64) };
    // One fully contains the other ("song" vs "song album version").
    let contain = if (ka.contains(kb) || kb.contains(ka)) && ka.len().min(kb.len()) >= 4 { 0.88 } else { 0.0 };
    lev.max(jw).max(token).max(contain)
}

/// Parse a duration like `"3:45"`, `"1:02:03"` or `"225"` (seconds) into milliseconds.
pub fn parse_duration_ms(s: &str) -> Option<i64> {
    let parts: Vec<&str> = s.trim().split(':').collect();
    let mut total = 0f64;
    for p in &parts {
        total = total * 60.0 + p.trim().parse::<f64>().ok()?;
    }
    Some((total * 1000.0).round() as i64)
}

/// Format milliseconds as `m:ss` or `h:mm:ss`.
pub fn format_duration(ms: i64) -> String {
    let s = ms / 1000;
    let (h, m, s) = (s / 3600, (s / 60) % 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// URL/genre style slug: `"Dream Pop"` → `"dream-pop"`, `"Hip-Hop"` → `"hip-hop"`,
/// `"J-Pop"` → `"j-pop"`. Non-Latin text is kept (folded) rather than dropped.
pub fn slug(s: &str) -> String {
    let f = fold(s).replace('&', " and ");
    let mut out = String::with_capacity(f.len());
    let mut dash = false;
    for c in f.chars() {
        if c.is_alphanumeric() {
            out.push(c);
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_artist_ignores_punctuation_and_accepts_credits_naming_them() {
        assert!(same_artist("purity://filter", "Purity Filter"));
        assert!(same_artist("The Chats", "Chats"));
        assert!(same_artist("Kim Petras & SOPHIE", "Kim Petras"));
        assert!(!same_artist("Jonathan Cloud", "Charli XCX"));
        assert!(!same_artist("DJ Mza", "Gorillaz"));
        assert!(!same_artist("", "X"));
    }

    #[test]
    fn folding() {
        assert_eq!(fold("Björk"), "bjork");
        assert_eq!(fold("  Sigur   Rós "), "sigur ros");
        assert_eq!(fold("Straße"), "strasse");
        assert_eq!(fold("ＡＢＣ"), "abc");
        assert_eq!(fold("Кино"), "кино");
        assert_eq!(fold("Mötley Crüe"), "motley crue");
        assert_eq!(fold("Don’t"), "don't");
        // Japanese voiced marks preserved.
        assert_eq!(fold("ガガ"), "ガガ");
        // Devanagari vowel signs preserved.
        assert_eq!(fold("हिन्दी"), "हिन्दी");
        assert_eq!(fold("İstanbul"), "istanbul");
        assert_eq!(fold("Ελληνικά"), "ελληνικα");
    }

    #[test]
    fn transliteration() {
        assert_eq!(translit("Кино"), "kino");
        assert_eq!(translit("Sigur Rós"), "sigur ros");
        assert_eq!(translit("Motörhead"), "motorhead");
        assert!(translit("ポルノグラフィティ").starts_with("porunogura"));
        assert_eq!(translit("Ørjan"), "orjan");
    }

    #[test]
    fn match_keys() {
        assert_eq!(match_key("Simon & Garfunkel"), match_key("Simon and Garfunkel"));
        assert_eq!(match_key("AC/DC"), "acdc");
        assert_eq!(match_key("!!!"), "!!!");
        assert_eq!(artist_key("The Beatles"), artist_key("Beatles"));
        assert_eq!(match_key("Björk"), match_key("Bjork"));
    }

    #[test]
    fn sorting() {
        assert!(sort_key("2 Unlimited") < sort_key("10cc"));
        assert_eq!(sort_key("The Beatles"), "beatles");
        assert_eq!(sort_key("...And You Will Know Us by the Trail of Dead").chars().next(), Some('a'));
        assert_eq!(sort_key("The"), "the");
        assert_eq!(index_letter(&sort_key("Æther")), 'A');
        assert_eq!(index_letter(&sort_key("坂本龍一")), 'B');
    }

    #[test]
    fn cleaning() {
        assert_eq!(clean_title("Song (Official Music Video) [HD]"), "Song");
        assert_eq!(clean_title("Song - 2011 Remaster"), "Song");
        assert_eq!(clean_title("Song (Remastered 2009)"), "Song");
        assert_eq!(clean_title("Song (feat. Someone)"), "Song");
        assert_eq!(clean_title("Song ft. Someone"), "Song");
        assert_eq!(clean_title("Song (Live at Wembley)"), "Song (Live at Wembley)");
        assert_eq!(clean_title("Song (Official Audio)"), "Song");
        assert_eq!(clean_title("(Official Video)"), "(Official Video)");
        assert_eq!(version_markers("Song (Live)"), vec!["live"]);
        assert!(version_markers("Song (Official Video)").is_empty());
    }

    #[test]
    fn featured() {
        let (m, f) = split_featured("Song (feat. A & B)");
        assert_eq!(m, "Song");
        assert_eq!(f, vec!["A", "B"]);
        let (m, f) = split_featured("Artist feat. Other");
        assert_eq!(m, "Artist");
        assert_eq!(f, vec!["Other"]);
        let (m, f) = split_featured("Plain");
        assert_eq!(m, "Plain");
        assert!(f.is_empty());
    }

    #[test]
    fn featured_in_titles() {
        assert_eq!(featured_in_title("桜吹雪 (feat. Björk Guðmundsdóttir)"), vec!["Björk Guðmundsdóttir"]);
        assert_eq!(featured_in_title("Song (feat. A & B) [Remix]"), vec!["A", "B"]);
        assert_eq!(featured_in_title("Song [ft. Кино]"), vec!["Кино"]);
        assert_eq!(featured_in_title("Song ft. A, B"), vec!["A", "B"]);
        assert_eq!(featured_in_title("Song feat. A (Live)"), vec!["A"]);
        assert_eq!(featured_in_title("Song (with A)"), vec!["A"]);
        assert!(featured_in_title("Dancing with Myself").is_empty());
        assert!(featured_in_title("Left Feet").is_empty());
        assert!(featured_in_title("Plain").is_empty());
    }

    #[test]
    fn similarity() {
        assert!(title_similarity("Only Shallow", "Only Shallow (Official Video)") > 0.99);
        assert!(title_similarity("Soon", "Sometimes") < 0.7);
        assert!(artist_similarity("The Beatles", "Beatles") > 0.99);
        assert!(title_similarity("Кино", "Kino") > 0.99);
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("Dream Pop"), "dream-pop");
        assert_eq!(slug("Hip-Hop"), "hip-hop");
        assert_eq!(slug("Drum & Bass"), "drum-and-bass");
        assert_eq!(slug("J-Pop"), "j-pop");
        assert_eq!(slug("Música Popular Brasileira"), "musica-popular-brasileira");
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration_ms("3:45"), Some(225_000));
        assert_eq!(parse_duration_ms("1:02:03"), Some(3_723_000));
        assert_eq!(format_duration(225_000), "3:45");
    }
}
