//! The Jammie query language, shared by search, library filters and smart playlists.
//!
//! ```text
//! free text  "exact phrase"  -excluded
//! artist:"my bloody"  album:loveless  title:soon  genre:shoegaze  tag:summer
//! year:1991  year:1988..1995  year:>2000  rating:>=8  rating:4*  plays:>10  duration:>5m
//! added:<30d  played:>1y  played:never  loved:true  is:lossless|hires|remote|local|loved|rated|unrated|bonus|single
//! source:youtube  type:ep  label:4ad  artist_id:<id>  album_id:<id>  sort:plays|added|rating|year|random|title
//! ```
//! Negate any filter with a leading `-`.

use std::collections::{HashMap, HashSet};

use jammie_api::{ParsedQuery, QueryFilter};
use jammie_core::db::util::Params;
use jammie_core::{Result, text, time};
use rusqlite::Connection;

#[derive(Debug, Clone, PartialEq)]
pub struct Term {
    pub text: String,
    pub phrase: bool,
    pub negated: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Filter {
    pub field: String,
    pub op: Op,
    pub value: String,
    pub negated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Eq,
    Gt,
    Ge,
    Lt,
    Le,
    Range,
}

impl Op {
    fn as_str(&self) -> &'static str {
        match self {
            Op::Eq => "=",
            Op::Gt => ">",
            Op::Ge => ">=",
            Op::Lt => "<",
            Op::Le => "<=",
            Op::Range => "range",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Query {
    pub terms: Vec<Term>,
    pub filters: Vec<Filter>,
    pub sort: Option<String>,
    pub warnings: Vec<String>,
}

pub const FIELDS: &[&str] = &[
    "artist", "album", "title", "genre", "tag", "year", "rating", "plays", "added", "played", "loved", "is", "source",
    "type", "label", "duration", "artist_id", "album_id", "country", "sort", "track",
];

fn split_tokens(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    for c in input.chars() {
        match c {
            '"' | '“' | '”' => {
                in_quote = !in_quote;
                cur.push('"');
            }
            c if c.is_whitespace() && !in_quote => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn unquote(s: &str) -> (String, bool) {
    let t = s.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        (t[1..t.len() - 1].to_string(), true)
    } else {
        (t.trim_matches('"').to_string(), false)
    }
}

pub fn parse(input: &str) -> Query {
    let mut q = Query::default();
    for tok in split_tokens(input) {
        let (negated, body) = match tok.strip_prefix('-') {
            Some(rest) if !rest.is_empty() => (true, rest.to_string()),
            _ => (false, tok.clone()),
        };
        if let Some((field, value)) = body.split_once(':') {
            let field_l = field.to_ascii_lowercase();
            if FIELDS.contains(&field_l.as_str()) && !value.is_empty() {
                let (value, _) = unquote(value);
                if field_l == "sort" {
                    q.sort = Some(value.to_ascii_lowercase());
                    continue;
                }
                let (op, v) = if let Some(r) = value.strip_prefix(">=") {
                    (Op::Ge, r.to_string())
                } else if let Some(r) = value.strip_prefix("<=") {
                    (Op::Le, r.to_string())
                } else if let Some(r) = value.strip_prefix('>') {
                    (Op::Gt, r.to_string())
                } else if let Some(r) = value.strip_prefix('<') {
                    (Op::Lt, r.to_string())
                } else if value.contains("..") {
                    (Op::Range, value.clone())
                } else {
                    (Op::Eq, value.clone())
                };
                q.filters.push(Filter { field: field_l, op, value: v, negated });
                continue;
            }
        }
        let (text, phrase) = unquote(&body);
        if !text.trim().is_empty() {
            q.terms.push(Term { text, phrase, negated });
        }
    }
    q
}

impl Query {
    pub fn is_empty(&self) -> bool {
        self.terms.is_empty() && self.filters.is_empty()
    }

    pub fn has_text(&self) -> bool {
        self.terms.iter().any(|t| !t.negated)
    }

    pub fn free_text(&self) -> String {
        self.terms.iter().filter(|t| !t.negated).map(|t| t.text.as_str()).collect::<Vec<_>>().join(" ")
    }

    pub fn to_api(&self) -> ParsedQuery {
        ParsedQuery {
            terms: self.terms.iter().filter(|t| !t.phrase).map(|t| format!("{}{}", if t.negated { "-" } else { "" }, t.text)).collect(),
            phrases: self.terms.iter().filter(|t| t.phrase).map(|t| t.text.clone()).collect(),
            filters: self
                .filters
                .iter()
                .map(|f| QueryFilter { field: f.field.clone(), op: f.op.as_str().into(), value: f.value.clone(), negated: f.negated })
                .collect(),
            sort: self.sort.clone(),
            warnings: self.warnings.clone(),
        }
    }
}

/// What the generated SQL fragments are evaluated against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// `FROM tracks t JOIN albums a ON a.id = t.album_id LEFT JOIN track_stats st ON st.track_id = t.id`
    Track,
    /// `FROM albums a`
    Album,
    /// `FROM artists ar`
    Artist,
}

impl Scope {
    pub fn entity(&self) -> &'static str {
        match self {
            Scope::Track => "track",
            Scope::Album => "album",
            Scope::Artist => "artist",
        }
    }
    fn id_col(&self) -> &'static str {
        match self {
            Scope::Track => "t.id",
            Scope::Album => "a.id",
            Scope::Artist => "ar.id",
        }
    }
}

/// FTS5 string literal.
pub fn fts_quote(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// Build an FTS MATCH expression for a single user term (optionally restricted to a column).
/// Returns (table, expression). Terms shorter than 3 characters use the word index with prefix
/// matching; longer ones use the trigram index (substring match).
pub fn fts_expr(term: &str, column: Option<&str>) -> (&'static str, String) {
    let folded = text::fold(term);
    let col = |e: String| match column {
        Some(c) => format!("{c} : {e}"),
        None => e,
    };
    if folded.chars().count() >= 3 {
        ("search_fts", col(fts_quote(&folded)))
    } else {
        // Each word as a prefix query.
        let words: Vec<String> = folded
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(|w| format!("{}*", fts_quote(w)))
            .collect();
        if words.is_empty() {
            ("search_fts", col(fts_quote(&folded)))
        } else {
            ("search_words", col(words.join(" ")))
        }
    }
}

fn fts_in(scope: Scope, table: &str, expr: String, p: &mut Params) -> String {
    let ph = p.push(expr);
    format!(
        "{} IN (SELECT entity_id FROM {table} WHERE {table} MATCH {ph} AND entity_type = '{}')",
        scope.id_col(),
        scope.entity()
    )
}

/// Parse durations like `5m`, `300s`, `3:30`, `1h` into ms.
fn parse_duration(v: &str) -> Option<i64> {
    let v = v.trim().to_ascii_lowercase();
    if v.contains(':') {
        return text::parse_duration_ms(&v);
    }
    let (num, unit) = v.split_at(v.find(|c: char| c.is_alphabetic()).unwrap_or(v.len()));
    let n: f64 = num.parse().ok()?;
    let mult = match unit {
        "" | "s" | "sec" => 1_000.0,
        "m" | "min" => 60_000.0,
        "h" => 3_600_000.0,
        _ => return None,
    };
    Some((n * mult) as i64)
}

/// Parse ages like `30d`, `2w`, `6m` (months), `1y`, `12h` into ms.
fn parse_age(v: &str) -> Option<i64> {
    let v = v.trim().to_ascii_lowercase();
    let (num, unit) = v.split_at(v.find(|c: char| c.is_alphabetic()).unwrap_or(v.len()));
    let n: f64 = num.parse().ok()?;
    let mult = match unit {
        "h" => time::HOUR,
        "" | "d" => time::DAY,
        "w" => 7 * time::DAY,
        "m" | "mo" => 30 * time::DAY,
        "y" => 365 * time::DAY,
        _ => return None,
    } as f64;
    Some((n * mult) as i64)
}

fn num_cmp(expr: &str, f: &Filter, p: &mut Params, parse: impl Fn(&str) -> Option<f64>) -> Option<String> {
    match f.op {
        Op::Range => {
            let (a, b) = f.value.split_once("..")?;
            let (a, b) = (parse(a)?, parse(b)?);
            Some(format!("{expr} BETWEEN {} AND {}", p.push(a), p.push(b)))
        }
        op => {
            let v = parse(&f.value)?;
            Some(format!("{expr} {} {}", op.as_str(), p.push(v)))
        }
    }
}

/// Genre lookup for `genre:` filters (expands to all sub-genres).
pub struct GenreIndex {
    by_id: HashMap<String, (String, Option<String>)>,
    aliases: HashMap<String, String>,
    children: HashMap<String, Vec<String>>,
}

impl GenreIndex {
    pub fn load(c: &Connection) -> Result<GenreIndex> {
        let mut by_id = HashMap::new();
        let mut children: HashMap<String, Vec<String>> = HashMap::new();
        let mut st = c.prepare("SELECT id, name, parent_id FROM genres")?;
        for row in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?)))? {
            let (id, name, parent) = row?;
            if let Some(p) = &parent {
                children.entry(p.clone()).or_default().push(id.clone());
            }
            by_id.insert(id, (name, parent));
        }
        let mut aliases = HashMap::new();
        let mut st = c.prepare("SELECT alias, genre_id FROM genre_aliases")?;
        for row in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (a, g) = row?;
            aliases.insert(a, g);
        }
        Ok(GenreIndex { by_id, aliases, children })
    }

    /// Resolve user input to genre ids (exact slug/alias first, else substring on names),
    /// including descendants.
    pub fn resolve(&self, input: &str) -> Vec<String> {
        let slug = text::slug(input);
        let folded = text::fold(input);
        let mut roots: Vec<String> = Vec::new();
        if self.by_id.contains_key(&slug) {
            roots.push(slug.clone());
        } else if let Some(g) = self.aliases.get(&folded).or_else(|| self.aliases.get(&slug)) {
            roots.push(g.clone());
        } else {
            roots = self
                .by_id
                .iter()
                .filter(|(id, (name, _))| id.contains(&slug) || text::fold(name).contains(&folded))
                .map(|(id, _)| id.clone())
                .collect();
        }
        let mut out: HashSet<String> = HashSet::new();
        let mut stack = roots;
        while let Some(g) = stack.pop() {
            if out.insert(g.clone()) {
                if let Some(kids) = self.children.get(&g) {
                    stack.extend(kids.iter().cloned());
                }
            }
        }
        out.into_iter().collect()
    }

    pub fn name(&self, id: &str) -> Option<&str> {
        self.by_id.get(id).map(|(n, _)| n.as_str())
    }

    pub fn parent(&self, id: &str) -> Option<&str> {
        self.by_id.get(id).and_then(|(_, p)| p.as_deref())
    }

    #[cfg(test)]
    pub fn for_tests(genres: &[(&str, Option<&str>)]) -> GenreIndex {
        let mut by_id = HashMap::new();
        let mut children: HashMap<String, Vec<String>> = HashMap::new();
        for (id, parent) in genres {
            if let Some(p) = parent {
                children.entry(p.to_string()).or_default().push(id.to_string());
            }
            by_id.insert(id.to_string(), (id.to_string(), parent.map(str::to_string)));
        }
        GenreIndex { by_id, aliases: HashMap::new(), children }
    }

    /// A top-level genre with sub-genres ("Rock", "Electronic"): too broad to be a mix of its own.
    pub fn is_umbrella(&self, id: &str) -> bool {
        self.parent(id).is_none() && self.children.get(id).is_some_and(|k| !k.is_empty())
    }

    pub fn ancestors(&self, id: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = self.parent(id).map(str::to_string);
        while let Some(c) = cur {
            if out.contains(&c) {
                break;
            }
            cur = self.parent(&c).map(str::to_string);
            out.push(c);
        }
        out
    }
}

/// Translate the query into SQL WHERE fragments for `scope`. Unknown/invalid filters become
/// warnings on the returned query copy.
pub fn to_sql(q: &mut Query, scope: Scope, p: &mut Params, genres: &GenreIndex) -> Vec<String> {
    let mut w: Vec<String> = Vec::new();
    let id = scope.id_col();
    let now = time::now_ms();

    for t in &q.terms {
        let (table, expr) = fts_expr(&t.text, None);
        let clause = fts_in(scope, table, expr, p);
        w.push(if t.negated { format!("NOT ({clause})") } else { clause });
    }

    let mut warnings = Vec::new();
    for f in &q.filters {
        let clause: Option<String> = match f.field.as_str() {
            "artist" | "album" | "title" | "track" => {
                let col = match (f.field.as_str(), scope) {
                    ("artist", Scope::Artist) => "name",
                    ("artist", _) => "artist",
                    ("album", Scope::Album) | ("title", Scope::Album) => "name",
                    ("album", Scope::Track) => "album",
                    ("title", Scope::Track) | ("track", Scope::Track) => "name",
                    ("track", Scope::Album) => {
                        // Albums containing a track with this title.
                        let (table, expr) = fts_expr(&f.value, Some("name"));
                        let ph = p.push(expr);
                        w.push(format!(
                            "{}a.id IN (SELECT t2.album_id FROM tracks t2 WHERE t2.id IN (SELECT entity_id FROM {table} WHERE {table} MATCH {ph} AND entity_type = 'track'))",
                            if f.negated { "NOT " } else { "" }
                        ));
                        continue;
                    }
                    _ => "",
                };
                if col.is_empty() {
                    warnings.push(format!("{}: not applicable here", f.field));
                    None
                } else {
                    let (table, expr) = fts_expr(&f.value, Some(col));
                    Some(fts_in(scope, table, expr, p))
                }
            }
            "genre" => {
                let ids = genres.resolve(&f.value);
                if ids.is_empty() {
                    warnings.push(format!("unknown genre \"{}\"", f.value));
                    Some("0".into())
                } else {
                    let list = p.push_list(ids);
                    Some(match scope {
                        Scope::Track => format!(
                            "(EXISTS (SELECT 1 FROM effective_genres eg WHERE eg.entity_type = 'track' AND eg.entity_id = t.id AND eg.genre_id IN ({list}))
                              OR EXISTS (SELECT 1 FROM effective_genres eg WHERE eg.entity_type = 'album' AND eg.entity_id = t.album_id AND eg.genre_id IN ({list})))"
                        ),
                        Scope::Album => format!(
                            "EXISTS (SELECT 1 FROM effective_genres eg WHERE eg.entity_type = 'album' AND eg.entity_id = a.id AND eg.genre_id IN ({list}))"
                        ),
                        Scope::Artist => format!(
                            "EXISTS (SELECT 1 FROM effective_genres eg WHERE eg.entity_type = 'artist' AND eg.entity_id = ar.id AND eg.genre_id IN ({list}))"
                        ),
                    })
                }
            }
            "tag" => {
                let ph = p.push(text::fold(&f.value));
                let tag_ids = format!("SELECT id FROM tags WHERE name_fold = {ph}");
                Some(match scope {
                    Scope::Track => format!(
                        "EXISTS (SELECT 1 FROM entity_tags et WHERE et.tag_id IN ({tag_ids}) AND (
                            (et.entity_type = 'track' AND et.entity_id = t.id) OR (et.entity_type = 'album' AND et.entity_id = t.album_id)
                            OR (et.entity_type = 'artist' AND et.entity_id IN (SELECT artist_id FROM track_artists WHERE track_id = t.id))))"
                    ),
                    Scope::Album => format!(
                        "EXISTS (SELECT 1 FROM entity_tags et WHERE et.tag_id IN ({tag_ids}) AND et.entity_type = 'album' AND et.entity_id = a.id)"
                    ),
                    Scope::Artist => format!(
                        "EXISTS (SELECT 1 FROM entity_tags et WHERE et.tag_id IN ({tag_ids}) AND et.entity_type = 'artist' AND et.entity_id = ar.id)"
                    ),
                })
            }
            "year" => {
                let expr = match scope {
                    Scope::Artist => "(SELECT MIN(a2.year) FROM album_artists aa2 JOIN albums a2 ON a2.id = aa2.album_id WHERE aa2.artist_id = ar.id)",
                    _ => "a.year",
                };
                num_cmp(expr, f, p, |s| s.trim().parse::<f64>().ok())
            }
            "rating" => {
                let expr = match scope {
                    Scope::Track => "COALESCE(t.rating, -1)",
                    Scope::Album => "COALESCE(a.rating, -1)",
                    Scope::Artist => "COALESCE(ar.rating, -1)",
                };
                num_cmp(expr, f, p, |s| {
                    let s = s.trim();
                    match s.strip_suffix('*') {
                        Some(stars) => stars.parse::<f64>().ok().map(|v| v * 2.0),
                        None => s.parse::<f64>().ok(),
                    }
                })
            }
            "plays" => {
                let expr = match scope {
                    Scope::Track => "(COALESCE(st.play_count, 0) + COALESCE(st.imported_plays, 0))",
                    Scope::Album => "(SELECT COALESCE(SUM(s.play_count + s.imported_plays), 0) FROM tracks t2 JOIN track_stats s ON s.track_id = t2.id WHERE t2.album_id = a.id)",
                    Scope::Artist => "(SELECT COALESCE(SUM(s.play_count + s.imported_plays), 0) FROM track_artists ta2 JOIN track_stats s ON s.track_id = ta2.track_id WHERE ta2.artist_id = ar.id)",
                };
                num_cmp(expr, f, p, |s| s.trim().parse::<f64>().ok())
            }
            "duration" => {
                let expr = match scope {
                    Scope::Track => "COALESCE(t.duration_ms, 0)",
                    Scope::Album => "(SELECT COALESCE(SUM(t2.duration_ms), 0) FROM tracks t2 WHERE t2.album_id = a.id)",
                    Scope::Artist => {
                        warnings.push("duration: not applicable to artists".into());
                        ""
                    }
                };
                if expr.is_empty() { None } else { num_cmp(expr, f, p, |s| parse_duration(s).map(|v| v as f64)) }
            }
            "added" | "played" => {
                let expr = match (f.field.as_str(), scope) {
                    ("added", Scope::Track) => "t.added_at",
                    ("added", Scope::Album) => "a.added_at",
                    ("added", Scope::Artist) => "ar.created_at",
                    ("played", Scope::Track) => "st.last_played_at",
                    ("played", Scope::Album) => "(SELECT MAX(s.last_played_at) FROM tracks t2 JOIN track_stats s ON s.track_id = t2.id WHERE t2.album_id = a.id)",
                    _ => "(SELECT MAX(s.last_played_at) FROM track_artists ta2 JOIN track_stats s ON s.track_id = ta2.track_id WHERE ta2.artist_id = ar.id)",
                };
                let v = f.value.trim().to_ascii_lowercase();
                if v == "never" {
                    Some(format!("{expr} IS NULL"))
                } else if let (Op::Eq, Ok(year)) = (f.op, v.parse::<i32>()) {
                    // added:2024 — during that calendar year (approximation in UTC).
                    let start = (year as i64 - 1970) * 365 * time::DAY + ((year as i64 - 1969) / 4) * time::DAY;
                    Some(format!("{expr} BETWEEN {} AND {}", p.push(start), p.push(start + 366 * time::DAY)))
                } else if let Some(age) = parse_age(&v) {
                    let cutoff = now - age;
                    // "<30d" = less than 30 days ago = timestamp newer than cutoff.
                    Some(match f.op {
                        Op::Lt | Op::Le | Op::Eq => format!("{expr} >= {}", p.push(cutoff)),
                        Op::Gt | Op::Ge => format!("({expr} < {} OR {expr} IS NULL)", p.push(cutoff)),
                        Op::Range => {
                            warnings.push(format!("{}: ranges not supported", f.field));
                            "1".into()
                        }
                    })
                } else {
                    warnings.push(format!("{}: can't understand \"{}\" (try 30d, 6m, 1y, never)", f.field, f.value));
                    None
                }
            }
            "loved" => {
                let col = match scope {
                    Scope::Track => "t.loved_at",
                    Scope::Album => "a.loved_at",
                    Scope::Artist => "ar.loved_at",
                };
                let yes = !matches!(f.value.to_ascii_lowercase().as_str(), "false" | "no" | "0");
                Some(if yes { format!("{col} IS NOT NULL") } else { format!("{col} IS NULL") })
            }
            "is" => {
                let v = f.value.to_ascii_lowercase();
                let tracks_cond = |cond: &str| match scope {
                    Scope::Track => format!("EXISTS (SELECT 1 FROM sources s WHERE s.track_id = t.id AND {cond})"),
                    Scope::Album => format!("EXISTS (SELECT 1 FROM sources s JOIN tracks t2 ON t2.id = s.track_id WHERE t2.album_id = a.id AND {cond})"),
                    Scope::Artist => format!("EXISTS (SELECT 1 FROM sources s JOIN track_artists ta2 ON ta2.track_id = s.track_id WHERE ta2.artist_id = ar.id AND {cond})"),
                };
                let own = |col: &str| match scope {
                    Scope::Track => format!("t.{col}"),
                    Scope::Album => format!("a.{col}"),
                    Scope::Artist => format!("ar.{col}"),
                };
                match v.as_str() {
                    "lossless" => Some(tracks_cond("s.lossless = 1")),
                    "hires" | "hi-res" => Some(tracks_cond("s.lossless = 1 AND (s.bit_depth > 16 OR s.sample_rate > 48000)")),
                    "lossy" => Some(format!("NOT {}", tracks_cond("s.lossless = 1"))),
                    "local" | "file" | "downloaded" => Some(tracks_cond("s.kind = 'file'")),
                    "remote" => Some(format!("NOT {}", tracks_cond("s.kind = 'file'"))),
                    "loved" => Some(format!("{} IS NOT NULL", own("loved_at"))),
                    "rated" => Some(format!("{} IS NOT NULL", own("rating"))),
                    "unrated" => Some(format!("{} IS NULL", own("rating"))),
                    "bonus" if scope == Scope::Track => Some("t.is_bonus = 1".into()),
                    "compilation" if scope != Scope::Artist => Some("a.album_type = 'compilation'".into()),
                    // Singles in effect: typed single, or a one-track release with nothing missing
                    // (remix singles, lone downloaded songs). An album held as one track still lists
                    // its missing tracks once identified, so it doesn't count.
                    "single" if scope != Scope::Artist => Some(
                        "(a.album_type = 'single' OR (a.missing_tracks = '[]' AND (SELECT COUNT(*) FROM tracks t1 WHERE t1.album_id = a.id) = 1))".into(),
                    ),
                    "review" if scope == Scope::Album => Some("a.metadata_state = 'review'".into()),
                    "unmatched" if scope != Scope::Artist => Some(format!("{} IN ('unmatched','pending')", own("metadata_state"))),
                    _ => {
                        warnings.push(format!("is:{v} is not supported"));
                        None
                    }
                }
            }
            "source" => {
                let ph = p.push(f.value.to_ascii_lowercase());
                Some(match scope {
                    Scope::Track => format!("EXISTS (SELECT 1 FROM sources s WHERE s.track_id = t.id AND s.provider = {ph})"),
                    Scope::Album => format!("EXISTS (SELECT 1 FROM sources s JOIN tracks t2 ON t2.id = s.track_id WHERE t2.album_id = a.id AND s.provider = {ph})"),
                    Scope::Artist => format!("EXISTS (SELECT 1 FROM sources s JOIN track_artists ta2 ON ta2.track_id = s.track_id WHERE ta2.artist_id = ar.id AND s.provider = {ph})"),
                })
            }
            "type" => {
                if scope == Scope::Artist {
                    let ph = p.push(f.value.to_ascii_lowercase());
                    Some(format!("ar.kind = {ph}"))
                } else {
                    let ph = p.push(f.value.to_ascii_lowercase());
                    Some(format!("a.album_type = {ph}"))
                }
            }
            "label" | "country" if scope != Scope::Artist => {
                let ph = p.push(format!("%{}%", text::fold(&f.value)));
                Some(format!("jm_fold(a.{}) LIKE {ph}", f.field))
            }
            "country" => {
                let ph = p.push(f.value.to_ascii_uppercase());
                Some(format!("ar.country = {ph}"))
            }
            "artist_id" => {
                let ph = p.push(f.value.clone());
                Some(match scope {
                    Scope::Track => format!(
                        "(t.id IN (SELECT track_id FROM track_artists WHERE artist_id = {ph}) OR t.album_id IN (SELECT album_id FROM album_artists WHERE artist_id = {ph} AND role = 'main'))"
                    ),
                    Scope::Album => format!("a.id IN (SELECT album_id FROM album_artists WHERE artist_id = {ph})"),
                    Scope::Artist => format!("ar.id = {ph}"),
                })
            }
            "album_id" => {
                let ph = p.push(f.value.clone());
                Some(match scope {
                    Scope::Track => format!("t.album_id = {ph}"),
                    Scope::Album => format!("a.id = {ph}"),
                    Scope::Artist => format!("ar.id IN (SELECT artist_id FROM album_artists WHERE album_id = {ph})"),
                })
            }
            other => {
                warnings.push(format!("{other}: not applicable here"));
                None
            }
        };
        if let Some(c) = clause {
            w.push(if f.negated { format!("NOT ({c})") } else { c });
        }
    }
    let _ = id;
    q.warnings.extend(warnings);
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses() {
        let q = parse(r#"slowdive -live artist:"my bloody" genre:shoegaze year:1990..1995 rating:>=8 sort:plays "only shallow""#);
        assert_eq!(q.terms.len(), 3);
        assert_eq!(q.terms[1], Term { text: "live".into(), phrase: false, negated: true });
        assert_eq!(q.terms[2], Term { text: "only shallow".into(), phrase: true, negated: false });
        assert_eq!(q.filters[0].field, "artist");
        assert_eq!(q.filters[0].value, "my bloody");
        assert_eq!(q.filters[2].op, Op::Range);
        assert_eq!(q.filters[3].op, Op::Ge);
        assert_eq!(q.filters[3].value, "8");
        assert_eq!(q.sort.as_deref(), Some("plays"));
    }

    #[test]
    fn unknown_field_is_text() {
        let q = parse("AC:DC");
        assert_eq!(q.terms.len(), 1);
        assert!(q.filters.is_empty());
    }

    #[test]
    fn fts_expressions() {
        assert_eq!(fts_expr("Björk", None), ("search_fts", "\"bjork\"".to_string()));
        assert_eq!(fts_expr("ab", None), ("search_words", "\"ab\"*".to_string()));
        assert_eq!(fts_expr("宇多田", Some("artist")), ("search_fts", "artist : \"宇多田\"".to_string()));
        assert_eq!(fts_expr("a\"b\"c", None).1, "\"a\"\"b\"\"c\"");
    }

    #[test]
    fn durations_and_ages() {
        assert_eq!(parse_duration("5m"), Some(300_000));
        assert_eq!(parse_duration("3:30"), Some(210_000));
        assert_eq!(parse_age("30d"), Some(30 * time::DAY));
        assert_eq!(parse_age("1y"), Some(365 * time::DAY));
    }
}
