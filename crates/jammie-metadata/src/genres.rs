//! Built-in genre taxonomy (a tree of ~670 genres with aliases), tag canonicalisation and a
//! junk-tag filter for crowd-sourced tags (Last.fm "seen live", "female vocalists", years…).
//!
//! The tree lives in `genres_data.txt`: one genre per line, two-space indentation per level,
//! `Name | alias, alias`.

use std::collections::HashMap;

use jammie_core::text;
use once_cell::sync::Lazy;
use regex::Regex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenreDef {
    pub slug: &'static str,
    pub name: &'static str,
    /// Parent slug (`None` for top-level genres).
    pub parent: Option<&'static str>,
    pub aliases: &'static [&'static str],
}

const DATA: &str = include_str!("genres_data.txt");

struct Taxonomy {
    defs: Vec<GenreDef>,
    by_slug: HashMap<&'static str, usize>,
    by_key: HashMap<String, usize>,
    /// Keys that two different genres tried to claim (kept for the self-test).
    #[cfg_attr(not(test), allow(dead_code))]
    conflicts: Vec<(String, &'static str, &'static str)>,
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// Slug for a display name: apostrophes dropped, then `text::slug`.
fn make_slug(name: &str) -> String {
    let n: String = name.chars().filter(|c| *c != '\'' && *c != '’').collect();
    text::slug(&n)
}

/// Normalised lookup key: folded, `&`/`'n'` → "and", punctuation → space, apostrophes dropped.
pub fn genre_key(s: &str) -> String {
    let f = text::fold(s);
    let f = f.replace("'n'", " and ").replace("’n’", " and ").replace('&', " and ");
    let mut out = String::with_capacity(f.len());
    for c in f.chars() {
        if c == '\'' || c == '’' || c == '!' {
            continue;
        }
        if c.is_alphanumeric() || c.is_whitespace() {
            out.push(c);
        } else {
            out.push(' ');
        }
    }
    text::collapse_whitespace(&out)
}

static TAXONOMY: Lazy<Taxonomy> = Lazy::new(|| {
    let mut defs: Vec<GenreDef> = Vec::new();
    let mut stack: Vec<(usize, &'static str)> = Vec::new(); // (depth, slug)
    for raw_line in DATA.lines() {
        if raw_line.trim().is_empty() || raw_line.trim_start().starts_with('#') {
            continue;
        }
        let indent = raw_line.len() - raw_line.trim_start().len();
        let depth = indent / 2;
        let line: &'static str = raw_line.trim();
        let (name, aliases) = match line.split_once('|') {
            Some((n, a)) => (n.trim(), a.split(',').map(str::trim).filter(|a| !a.is_empty()).collect::<Vec<&'static str>>()),
            None => (line, vec![]),
        };
        while stack.last().is_some_and(|(d, _)| *d >= depth) {
            stack.pop();
        }
        let slug = leak(make_slug(name));
        defs.push(GenreDef {
            slug,
            name,
            parent: stack.last().map(|(_, s)| *s),
            aliases: Box::leak(aliases.into_boxed_slice()),
        });
        stack.push((depth, slug));
    }
    let mut by_slug = HashMap::new();
    let mut by_key: HashMap<String, usize> = HashMap::new();
    let mut conflicts = Vec::new();
    for (i, d) in defs.iter().enumerate() {
        by_slug.insert(d.slug, i);
    }
    // Names first (they win over aliases), then aliases, then no-space variants.
    let claim = |key: String, i: usize, by_key: &mut HashMap<String, usize>, conflicts: &mut Vec<_>| {
        if key.is_empty() {
            return;
        }
        match by_key.get(&key) {
            Some(&j) if j != i => conflicts.push((key, defs[j].slug, defs[i].slug)),
            Some(_) => {}
            None => {
                by_key.insert(key, i);
            }
        }
    };
    for (i, d) in defs.iter().enumerate() {
        claim(genre_key(d.name), i, &mut by_key, &mut conflicts);
        claim(genre_key(&d.slug.replace('-', " ")), i, &mut by_key, &mut conflicts);
    }
    for (i, d) in defs.iter().enumerate() {
        for a in d.aliases {
            claim(genre_key(a), i, &mut by_key, &mut conflicts);
        }
    }
    let mut nospace: Vec<(String, usize)> = Vec::new();
    for (k, &i) in by_key.iter() {
        if k.contains(' ') {
            nospace.push((k.replace(' ', ""), i));
        }
    }
    nospace.sort();
    for (k, i) in nospace {
        // No-space variants are a convenience: silently skip ambiguous ones.
        by_key.entry(k).or_insert(i);
    }
    Taxonomy { defs, by_slug, by_key, conflicts }
});

/// All built-in genres, parents before children.
pub fn builtin() -> &'static [GenreDef] {
    &TAXONOMY.defs
}

pub fn by_slug(slug: &str) -> Option<&'static GenreDef> {
    TAXONOMY.by_slug.get(slug).map(|&i| &TAXONOMY.defs[i])
}

/// Map a free-form tag/genre string to a built-in genre:
/// `"hiphop"`, `"Hip Hop"`, `"hip-hop"` → hip-hop; `"Drum & Bass"` → drum-and-bass.
pub fn canonicalize(tag: &str) -> Option<&'static GenreDef> {
    let key = genre_key(tag);
    if key.is_empty() {
        return None;
    }
    let t = &*TAXONOMY;
    let lookup = |k: &str| t.by_key.get(k).map(|&i| &t.defs[i]);
    lookup(&key)
        .or_else(|| key.strip_suffix(" music").and_then(lookup))
        .or_else(|| lookup(&key.replace(' ', "")))
        .or_else(|| {
            // Plural forms ("soundtracks", "ballads").
            key.strip_suffix('s').filter(|k| k.len() > 3).and_then(lookup)
        })
}

/// Ancestors of a genre, root first (excluding the genre itself).
pub fn ancestors(slug: &str) -> Vec<&'static GenreDef> {
    let mut out = Vec::new();
    let mut cur = by_slug(slug).and_then(|g| g.parent);
    while let Some(p) = cur {
        let Some(g) = by_slug(p) else { break };
        out.push(g);
        cur = g.parent;
        if out.len() > 16 {
            break;
        }
    }
    out.reverse();
    out
}

/// Direct children of a genre.
pub fn children(slug: &str) -> Vec<&'static GenreDef> {
    builtin().iter().filter(|g| g.parent == Some(slug)).collect()
}

/// Top-level genre of a genre (itself if it is a root).
pub fn root_of(slug: &str) -> Option<&'static GenreDef> {
    ancestors(slug).into_iter().next().or_else(|| by_slug(slug))
}

/// Number of edges between two genres in the tree (`None` if in different trees / unknown).
pub fn tree_distance(a: &str, b: &str) -> Option<u32> {
    if a == b {
        return by_slug(a).map(|_| 0);
    }
    let mut pa: Vec<&str> = ancestors(a).iter().map(|g| g.slug).collect();
    pa.push(by_slug(a)?.slug);
    let mut pb: Vec<&str> = ancestors(b).iter().map(|g| g.slug).collect();
    pb.push(by_slug(b)?.slug);
    let common = pa.iter().zip(pb.iter()).take_while(|(x, y)| x == y).count();
    if common == 0 {
        return None;
    }
    Some(((pa.len() - common) + (pb.len() - common)) as u32)
}

static JUNK_EXACT: &[&str] = &[
    "seen live", "favorites", "favourites", "favorite", "favourite", "my favorites", "my favourite", "favorite songs",
    "favourite songs", "favorite albums", "favourite albums", "favorite artists", "albums i own", "love", "loved",
    "loved tracks", "love it", "awesome", "beautiful", "amazing", "cool", "good", "great", "best", "epic", "perfect",
    "under 2000 listeners", "spotify", "lastfm", "last fm", "check out", "to listen", "to check out", "male vocalists",
    "female vocalists", "female vocalist", "male vocalist", "female vocals", "male vocals", "female fronted",
    "female", "male", "singer", "band", "bands", "music", "song", "songs", "album", "albums", "classic", "classics",
    "oldies", "all", "other", "others", "misc", "miscellaneous", "unknown", "none", "various", "various artists", "va",
    "compilation", "compilations", "cover", "covers", "live", "instrumental", "acoustic", "remix", "remixes", "chill",
    "mellow", "sad", "happy", "relax", "relaxing", "party", "sexy", "melancholic", "melancholy", "atmospheric",
    "energetic", "catchy", "fun", "summer", "winter", "autumn", "spring", "night", "driving", "workout", "study",
    "sleep", "rain", "romantic songs", "guitar", "guitar virtuoso", "piano rock", "vocal", "vocals", "genius",
    "legend", "legends", "masterpiece", "hits", "top 40", "radio", "new", "debut", "seen in concert", "wishlist",
];

static NATIONALITIES: &[&str] = &[
    "british", "english", "scottish", "welsh", "irish", "american", "usa", "us", "uk", "canadian", "canada",
    "australian", "australia", "new zealand", "german", "germany", "deutsch", "french", "france", "italian", "italy",
    "spanish", "spain", "portuguese", "portugal", "dutch", "netherlands", "belgian", "belgium", "swiss", "austrian",
    "swedish", "sweden", "norwegian", "norway", "danish", "denmark", "finnish", "finland", "icelandic", "iceland",
    "polish", "poland", "czech", "russian", "russia", "ukrainian", "ukraine", "greek", "greece", "turkish people",
    "hungarian", "romanian", "serbian", "croatian", "japanese", "japan", "korean", "korea", "south korea", "chinese",
    "china", "taiwanese", "taiwan", "hong kong", "indian", "india", "indonesian", "thai", "vietnamese", "filipino",
    "mexican people", "argentinian", "argentina", "chilean", "colombian", "peruvian", "venezuelan", "cuban",
    "jamaican", "nigerian", "ghanaian", "south african", "egyptian", "moroccan", "israeli", "iranian", "lebanese",
    "europe", "european", "scandinavian", "nordic", "usa music", "uk music", "brasil", "estonian", "latvian",
    "lithuanian", "slovak", "slovenian", "bulgarian",
];

static JUNK_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?x)^(
            \d{4}s? | \d{2}s | \d{2}\s?s | \d{4}\s\d{4}            # years, decades: 1991, 80s, 1980s
          | .*\bseen\b.*\blive\b.* | .*favou?rit.* | .*albums?\si\sown.* | .*\blistened\b.* | .*\bto\s(buy|listen|check).*
          | my\s.* | i\s.* | .*\bi\s(own|like|love)\b.* | .*\btop\s\d+.* | .*\bbest\sof\b.* | .*\bspotify\b.*
          | .*\bbillboard\b.* | .*\bgrammy.* | .*\blisteners\b.* | .*\bvocalists?\b.* | .*\bhttps?\b.*
          | .*\bawesome\b.* | .*\bbeautiful\b.* | .*\bcheck\b.* | .*\bplaylist\b.* | .*\bsoundcloud\b.* | .*\byoutube\b.*
        )$",
    )
    .unwrap()
});

/// Is this a crowd-sourced tag that says nothing about genre?
/// Tags that canonicalise to a known genre are never junk.
pub fn is_junk_tag(tag: &str) -> bool {
    let key = genre_key(tag);
    if key.is_empty() || key.chars().count() > 40 || !key.chars().any(|c| c.is_alphabetic()) {
        return true;
    }
    if canonicalize(tag).is_some() {
        return false;
    }
    JUNK_EXACT.contains(&key.as_str()) || NATIONALITIES.contains(&key.as_str()) || JUNK_RE.is_match(&key)
}

/// Display name for an arbitrary (non built-in) genre string: canonical name when known,
/// otherwise title-cased words (preserving non-Latin text and existing capitals like "IDM").
pub fn display_name(tag: &str) -> String {
    if let Some(g) = canonicalize(tag) {
        return g.name.to_string();
    }
    let t = text::collapse_whitespace(tag.trim());
    let lowercase_input = t.chars().filter(|c| c.is_alphabetic()).all(|c| !c.is_uppercase());
    if !lowercase_input {
        return t;
    }
    t.split(' ')
        .map(|w| {
            let mut out = String::new();
            let mut cap = true;
            for c in w.chars() {
                if cap && c.is_alphabetic() {
                    out.extend(c.to_uppercase());
                    cap = false;
                } else {
                    out.push(c);
                    if c == '-' || c == '/' {
                        cap = true;
                    }
                }
            }
            out
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taxonomy_is_large_and_consistent() {
        let defs = builtin();
        assert!(defs.len() >= 400, "only {} genres", defs.len());
        let mut slugs = std::collections::HashSet::new();
        for d in defs {
            assert!(slugs.insert(d.slug), "duplicate slug {}", d.slug);
            if let Some(p) = d.parent {
                assert!(by_slug(p).is_some(), "{} has unknown parent {p}", d.slug);
            }
            assert!(!d.slug.is_empty());
        }
        assert!(TAXONOMY.conflicts.is_empty(), "alias conflicts: {:?}", TAXONOMY.conflicts);
    }

    #[test]
    fn canonicalisation() {
        for (input, slug) in [
            ("hiphop", "hip-hop"),
            ("Hip Hop", "hip-hop"),
            ("hip-hop", "hip-hop"),
            ("rap", "hip-hop"),
            ("Drum & Bass", "drum-and-bass"),
            ("drum'n'bass", "drum-and-bass"),
            ("dnb", "drum-and-bass"),
            ("R&B", "r-and-b"),
            ("rnb", "r-and-b"),
            ("Shoegazing", "shoegaze"),
            ("shoegaze", "shoegaze"),
            ("post rock", "post-rock"),
            ("postrock", "post-rock"),
            ("Electronica", "electronic"),
            ("synthpop", "synth-pop"),
            ("Neue Deutsche Härte", "neue-deutsche-harte"),
            ("kpop", "k-pop"),
            ("Soundtracks", "soundtrack"),
            ("Jazz Music", "jazz"),
            ("singer/songwriter", "singer-songwriter"),
            ("Rock'n'Roll", "rock-and-roll"),
            ("Forro", "forro"),
            ("Musique Concrete", "musique-concrete"),
            ("lo-fi beats", "lo-fi-hip-hop"),
        ] {
            assert_eq!(canonicalize(input).map(|g| g.slug), Some(slug), "{input}");
        }
        assert!(canonicalize("seen live").is_none());
        assert!(canonicalize("").is_none());
    }

    #[test]
    fn tree_navigation() {
        let anc: Vec<&str> = ancestors("shoegaze").iter().map(|g| g.slug).collect();
        assert_eq!(anc, vec!["rock", "alternative-rock"]);
        assert_eq!(root_of("liquid-funk").unwrap().slug, "electronic");
        assert_eq!(tree_distance("shoegaze", "dream-pop"), Some(2));
        assert_eq!(tree_distance("shoegaze", "shoegaze"), Some(0));
        assert_eq!(tree_distance("shoegaze", "techno"), None);
        assert!(children("rock").iter().any(|g| g.slug == "alternative-rock"));
    }

    #[test]
    fn junk_tags() {
        for junk in ["seen live", "favorites", "Female Vocalists", "1991", "80s", "1980s", "british", "albums I own", "my top 10", "spotify", "under 2000 listeners", "", "!!!", "Awesome guitar"] {
            assert!(is_junk_tag(junk), "{junk:?} should be junk");
        }
        for genre in ["shoegaze", "post-rock", "Brazilian", "Hip Hop", "zolo", "ambient", "japanese hip hop", "Icelandic folk"] {
            assert!(!is_junk_tag(genre), "{genre:?} should not be junk");
        }
    }

    #[test]
    fn display_names() {
        assert_eq!(display_name("hip hop"), "Hip Hop");
        assert_eq!(display_name("zolo"), "Zolo");
        assert_eq!(display_name("post-something"), "Post-Something");
        assert_eq!(display_name("IDM-ish"), "IDM-ish");
        assert_eq!(display_name("ロック"), "ロック");
    }
}
