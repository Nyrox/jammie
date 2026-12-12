//! Placing a track (with one source) into the library: find-or-create album → track → source.
//!
//! This is where "the same song/album from several sources shows as one item" happens:
//! * albums match by MusicBrainz ids, else by edition-insensitive title + overlapping main
//!   artist (compilations by title only);
//! * tracks match by recording id / ISRC / position+title / title+duration, never across
//!   version markers (live, remix, …);
//! * sources dedupe by content hash (files) or provider id (remote).

use std::collections::HashSet;
use std::path::Path;

use jammie_api::AlbumType;
use jammie_core::{Result, ids, text, time};
use jammie_media::TagSet;
use once_cell::sync::Lazy;
use regex::Regex;
use rusqlite::{Connection, OptionalExtension, params};

use crate::library::credits::{self, Credit};
use crate::library::summary::{album_type_str, parse_album_type};
use crate::library::{self, genres};

/// MusicBrainz id of the special "Various Artists" artist.
pub const VARIOUS_ARTISTS_MBID: &str = "89ad4ac3-39f7-470e-963a-56509c546377";

/// Normalised metadata of one track as read from tags / provider metadata.
#[derive(Debug, Clone, Default)]
pub struct TrackMeta {
    pub title: String,
    pub artists: Vec<Credit>,
    pub album: String,
    pub album_artists: Vec<Credit>,
    pub album_type: Option<AlbumType>,
    pub secondary_types: Vec<String>,
    pub compilation: bool,
    pub disc_number: i32,
    pub disc_title: Option<String>,
    pub track_number: Option<i32>,
    pub duration_ms: Option<i64>,
    pub release_date: Option<String>,
    pub year: Option<i32>,
    pub isrc: Option<String>,
    pub mb_recording_id: Option<String>,
    pub mb_track_id: Option<String>,
    pub mb_release_id: Option<String>,
    pub mb_release_group_id: Option<String>,
    pub label: Option<String>,
    pub catalog_number: Option<String>,
    pub country: Option<String>,
    pub comment: Option<String>,
    pub lyrics: Option<String>,
    pub bpm: Option<f32>,
    pub musical_key: Option<String>,
    /// Raw genre strings (resolved against the taxonomy when placed).
    pub genres: Vec<String>,
    /// Which source the genres came from (`file`, `bandcamp`, `jellyfin`, …).
    pub genre_source: String,
}

/// A playable instance to attach to the track.
#[derive(Debug, Clone, Default)]
pub struct NewSource {
    /// `file` | `remote`
    pub kind: String,
    /// Origin: upload | folder | jellyfin | youtube | soundcloud | bandcamp | …
    pub provider: String,
    pub external_id: Option<String>,
    pub external_url: Option<String>,
    pub object_hash: Option<String>,
    pub object_key: Option<String>,
    pub size_bytes: Option<i64>,
    pub container: Option<String>,
    pub codec: Option<String>,
    pub bitrate: Option<i32>,
    pub sample_rate: Option<i32>,
    pub bit_depth: Option<i32>,
    pub channels: Option<i32>,
    pub lossless: bool,
    pub duration_ms: Option<i64>,
    /// `jammie_media::Fingerprint::to_storage()` form.
    pub fingerprint: Option<String>,
    pub acoustid: Option<String>,
    pub loudness_lufs: Option<f64>,
    pub track_gain_db: Option<f64>,
    pub track_peak: Option<f64>,
    /// JSON of the original `TagSet`.
    pub original_tags: Option<String>,
    pub original_path: Option<String>,
    pub quality_score: i32,
    pub import_batch: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct PlaceOptions {
    /// Force the track onto this album (e.g. "download into this album").
    pub target_album_id: Option<String>,
    /// Where the metadata came from (`upload`, `folder`, `jellyfin`, `youtube`, …).
    pub origin: String,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Placed {
    pub album_id: String,
    pub track_id: String,
    pub source_id: Option<String>,
    pub new_album: bool,
    pub new_track: bool,
    /// The source already existed (nothing was added).
    pub duplicate: bool,
}

// ------------------------------------------------------------------------------------------
// Title helpers
// ------------------------------------------------------------------------------------------

static BRACKET_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s*[\(\[\{]([^\(\)\[\]\{\}]*)[\)\]\}]").unwrap());
static DASH_SUFFIX_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s+[-–—:]\s+([^-–—:]+)$").unwrap());
static EDITION_WORDS: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)\b(deluxe|expanded|edition|remaster(ed)?|anniversary|bonus|special|collector'?s|reissue|legacy|platinum|limited|explicit|clean|japan(ese)?|international|u\.?s\.?|u\.?k\.?|anniversary|re-?issue|re-?master(ed)?|version|extended|complete|definitive|super)\b",
    )
    .unwrap()
});
static KEEP_WORDS: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b(live|remix(es)?|acoustic|instrumental|demos?|unplugged|karaoke|session|sessions|rehearsals?|covers?|reworks?|dub)\b").unwrap()
});

fn is_edition_text(inner: &str) -> bool {
    let t = inner.trim();
    !t.is_empty() && EDITION_WORDS.is_match(t) && !KEEP_WORDS.is_match(t)
}

/// Split edition noise off an album title: `"OK Computer (Collector's Edition)"` →
/// `("OK Computer", Some("Collector's Edition"))`. Live/remix/acoustic qualifiers are kept.
pub fn album_base(title: &str) -> (String, Option<String>) {
    let mut base = title.trim().to_string();
    let mut editions: Vec<String> = Vec::new();
    for _ in 0..4 {
        let mut changed = false;
        if let Some(c) = BRACKET_RE.captures_iter(&base).last() {
            let whole = c.get(0).unwrap();
            if whole.end() == base.len() && is_edition_text(&c[1]) {
                editions.insert(0, c[1].trim().to_string());
                base = base[..whole.start()].trim_end().to_string();
                changed = true;
            }
        }
        if !changed {
            if let Some(c) = DASH_SUFFIX_RE.captures(&base) {
                if is_edition_text(&c[1]) {
                    let whole = c.get(0).unwrap();
                    editions.insert(0, c[1].trim().to_string());
                    base = base[..whole.start()].trim_end().to_string();
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    if base.trim().is_empty() {
        return (title.trim().to_string(), None);
    }
    let ed = if editions.is_empty() { None } else { Some(editions.join(", ")) };
    (base, ed)
}

/// Key used to compare album titles across editions and sources.
pub fn album_key(title: &str) -> String {
    let (base, _) = album_base(title);
    text::match_key(&text::clean_title(&base))
}

/// Version markers that make recordings distinct (generic "version" ignored).
fn markers(title: &str) -> Vec<String> {
    let mut m = text::version_markers(title);
    m.retain(|x| x != "version");
    m
}

/// "Various Artists" in its common spellings/languages.
pub fn is_various_name(name: &str) -> bool {
    matches!(
        text::match_key(name).as_str(),
        "various artists" | "various" | "va" | "v a" | "various artist" | "verschiedene interpreten" | "artistes divers"
            | "varios artistas" | "сборник" | "разные исполнители" | "vari artisti" | "オムニバス"
    )
}

pub fn various_artists_credit() -> Credit {
    Credit { name: "Various Artists".into(), mbid: Some(VARIOUS_ARTISTS_MBID.into()), ..Default::default() }
}

fn clean_mbid(v: Option<&String>) -> Option<String> {
    v.map(|s| s.trim().to_ascii_lowercase()).filter(|s| ids::looks_like_mbid(s))
}

fn clean_isrc(v: Option<&str>) -> Option<String> {
    let s: String = v?.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_uppercase();
    (s.len() == 12).then_some(s)
}

fn non_empty(v: Option<&String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Normalise free-form dates (incl. ISO datetimes like `2003-05-12T00:00:00Z`).
pub fn norm_date(v: &str) -> Option<String> {
    let v = v.trim();
    let v = if v.len() > 10 && v.as_bytes().get(10) == Some(&b'T') { &v[..10] } else { v };
    time::normalize_date(v).or_else(|| time::year_of(v).map(|y| y.to_string()))
}

/// Parse a MusicBrainz-style release type (`"album;live"`, `"Album/Compilation"`).
pub fn parse_release_type(v: &str) -> (Option<AlbumType>, Vec<String>) {
    let parts: Vec<String> = v
        .split(|c| matches!(c, ';' | '/' | ',' | '+'))
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let Some(primary) = parts.first() else { return (None, vec![]) };
    let secondary: Vec<String> = parts[1..].to_vec();
    let known = ["album", "ep", "single", "compilation", "live", "soundtrack", "remix", "mixtape", "broadcast", "other"];
    let mut ty = known.contains(&primary.as_str()).then(|| parse_album_type(primary));
    if matches!(ty, None | Some(AlbumType::Album)) {
        for s in &secondary {
            let t = match s.as_str() {
                "compilation" => Some(AlbumType::Compilation),
                "live" => Some(AlbumType::Live),
                "soundtrack" => Some(AlbumType::Soundtrack),
                "remix" => Some(AlbumType::Remix),
                "mixtape/street" | "mixtape" | "dj-mix" => Some(AlbumType::Mixtape),
                _ => None,
            };
            if t.is_some() {
                ty = t;
                break;
            }
        }
    }
    (ty, secondary)
}

// ------------------------------------------------------------------------------------------
// Path / file-name heuristics (used when tags are missing)
// ------------------------------------------------------------------------------------------

static DISC_TRACK_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(\d{1,2})[-.](\d{1,3})[\s._-]+(.+)$").unwrap());
static TRACK_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(\d{1,3})(?:[\s._]*-[\s._]*|[\s._]+)(.+)$").unwrap());
static DISC_DIR_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)^(?:cd|disc|disk)\s*[-_ ]?\s*(\d{1,2})(?:\b.*)?$").unwrap());
static TECH_BRACKET_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\s*[\[\(][^\]\)]*\b(flac|mp3|aac|ogg|opus|alac|wav|320|256|v0|v2|lossless|hi-?res|24[- ]?bit|16[- ]?bit|\d{2}(?:\.\d)?\s*khz|web|cd|vinyl|cassette|sacd|dsd)\b[^\]\)]*[\]\)]").unwrap()
});
static YEAR_PREFIX_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\(?((?:19|20)\d{2})\)?\s*[-–._]\s*(.+)$").unwrap());
static YEAR_SUFFIX_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(.+?)\s*[\(\[]((?:19|20)\d{2})[\)\]]$").unwrap());

/// `"01 - Title"` → (None, Some(1), "Title"); `"1-03 Title"` → (Some(1), Some(3), "Title").
pub fn parse_file_stem(stem: &str) -> (Option<i32>, Option<i32>, String) {
    let s = stem.trim().replace('_', " ");
    let s = s.trim();
    if let Some(c) = DISC_TRACK_RE.captures(s) {
        return (c[1].parse().ok(), c[2].parse().ok(), c[3].trim().to_string());
    }
    if let Some(c) = TRACK_RE.captures(s) {
        let rest = c[2].trim().trim_start_matches(['-', '.', ' ']).trim().to_string();
        if !rest.is_empty() {
            return (None, c[1].parse().ok(), rest);
        }
    }
    (None, None, s.to_string())
}

/// Album (+ year, artist) guessed from a folder name like `"Artist - 2003 - Album [FLAC]"`.
pub fn parse_album_dir(name: &str, artist_hint: Option<&str>) -> (String, Option<i32>) {
    let mut s = TECH_BRACKET_RE.replace_all(name, "").trim().to_string();
    let mut year = None;
    if let Some(a) = artist_hint {
        let ak = text::match_key(a);
        if let Some((pre, rest)) = s.split_once(" - ") {
            if text::match_key(pre) == ak && !rest.trim().is_empty() {
                s = rest.trim().to_string();
            }
        }
    }
    if let Some(c) = YEAR_PREFIX_RE.captures(&s) {
        year = c[1].parse().ok();
        s = c[2].trim().to_string();
    } else if let Some(c) = YEAR_SUFFIX_RE.captures(&s) {
        year = c[2].parse().ok();
        s = c[1].trim().to_string();
    }
    (s, year)
}

/// Disc number of a `CD1` / `Disc 2` / `disk_3` folder name.
pub fn parse_disc_dir(name: &str) -> Option<i32> {
    DISC_DIR_RE.captures(name.trim()).and_then(|c| c[1].parse().ok())
}

fn is_generic_dir(name: &str) -> bool {
    let k = text::match_key(name);
    k.is_empty()
        || ids::looks_like_id(name)
        || matches!(
            k.as_str(),
            "music" | "musik" | "audio" | "downloads" | "download" | "unknown" | "unknown album" | "new folder" | "staging" | "tmp" | "temp" | "upload" | "uploads"
        )
}

// ------------------------------------------------------------------------------------------
// Tags → TrackMeta
// ------------------------------------------------------------------------------------------

/// Build normalised metadata from file tags. `path_hint` (original/relative path) is used for
/// fallbacks when tags are missing: `Artist/Album (Year)/CD2/03 - Title.flac`.
pub fn meta_from_tags(tags: &TagSet, probe_duration_ms: Option<i64>, path_hint: Option<&Path>) -> TrackMeta {
    let stem = path_hint.and_then(|p| p.file_stem()).and_then(|s| s.to_str()).unwrap_or("");
    let (file_disc, file_track, file_rest) = parse_file_stem(stem);
    // Folder structure: [.., artist, album, (disc dir)?, file]
    let dirs: Vec<String> = path_hint
        .map(|p| {
            p.parent()
                .map(|d| d.components().filter_map(|c| c.as_os_str().to_str().map(str::to_string)).collect())
                .unwrap_or_default()
        })
        .unwrap_or_default();
    let mut dir_disc = None;
    let mut album_dir: Option<&String> = dirs.last();
    let mut artist_dir: Option<&String> = dirs.len().checked_sub(2).and_then(|i| dirs.get(i));
    if let Some(last) = dirs.last() {
        if let Some(d) = parse_disc_dir(last) {
            dir_disc = Some(d);
            album_dir = dirs.len().checked_sub(2).and_then(|i| dirs.get(i));
            artist_dir = dirs.len().checked_sub(3).and_then(|i| dirs.get(i));
        }
    }
    let album_dir = album_dir.filter(|d| !is_generic_dir(d));
    let artist_dir = artist_dir.filter(|d| !is_generic_dir(d));

    // Title (+ "Artist - Title" file names when there is no artist tag).
    let mut file_artist = None;
    let mut file_title = file_rest.clone();
    if tags.artist.is_none() && tags.artists.is_empty() {
        if let Some((a, t)) = file_rest.split_once(" - ") {
            if !a.trim().is_empty() && !t.trim().is_empty() {
                file_artist = Some(a.trim().to_string());
                file_title = t.trim().to_string();
            }
        }
    }
    let title = non_empty(tags.title.as_ref()).unwrap_or_else(|| if file_title.is_empty() { "Untitled".into() } else { file_title });

    // Artists.
    let artist_display = non_empty(tags.artist.as_ref())
        .or(file_artist)
        .or_else(|| non_empty(tags.album_artist.as_ref()))
        .or_else(|| artist_dir.cloned());
    let mut artists = credits::credits_from_tags(artist_display.as_deref(), &tags.artists, &tags.mb_artist_ids);
    // "Song (feat. X)" with artist "A": credit X as well. The title keeps its text.
    for f in jammie_core::text::featured_in_title(&title) {
        let key = jammie_core::text::artist_key(&f);
        if !artists.iter().any(|c| jammie_core::text::artist_key(&c.name) == key) {
            artists.push(credits::Credit { name: f, featured: true, ..Default::default() });
        }
    }
    if let (Some(sort), 1) = (non_empty(tags.sort_artist.as_ref()), artists.iter().filter(|c| !c.featured).count()) {
        if let Some(c) = artists.iter_mut().find(|c| !c.featured) {
            c.sort_name = Some(sort);
        }
    }

    // Album artists / compilation.
    let album_artist_display = non_empty(tags.album_artist.as_ref());
    let mut compilation = tags.compilation || album_artist_display.as_deref().is_some_and(is_various_name);
    let mut album_artists = if compilation {
        vec![various_artists_credit()]
    } else if album_artist_display.is_some() || !tags.album_artists.is_empty() {
        credits::credits_from_tags(album_artist_display.as_deref(), &tags.album_artists, &tags.mb_album_artist_ids)
    } else {
        artists.iter().filter(|c| !c.featured).cloned().collect()
    };
    if album_artists.is_empty() {
        album_artists = artists.clone();
    }
    if album_artists.iter().any(|c| is_various_name(&c.name)) {
        compilation = true;
        album_artists = vec![various_artists_credit()];
    }
    if let (Some(sort), false) = (non_empty(tags.sort_album_artist.as_ref()), compilation) {
        if album_artists.len() == 1 {
            album_artists[0].sort_name = Some(sort);
        }
    }

    // Album (tag → folder → single named after the track).
    let main_artist = credits::main_name(&album_artists).to_string();
    let mut dir_year = None;
    let mut album_type = None;
    let mut secondary_types = Vec::new();
    if let Some(rt) = tags.release_type.as_deref() {
        let (t, s) = parse_release_type(rt);
        album_type = t;
        secondary_types = s;
    }
    let album = match non_empty(tags.album.as_ref()) {
        Some(a) => a,
        None => match album_dir {
            Some(d) => {
                let (a, y) = parse_album_dir(d, Some(&main_artist));
                dir_year = y;
                if a.is_empty() { title.clone() } else { a }
            }
            None => {
                album_type.get_or_insert(AlbumType::Single);
                title.clone()
            }
        },
    };
    if compilation && album_type.is_none() {
        album_type = Some(AlbumType::Compilation);
    }

    let release_date = tags
        .original_date
        .as_deref()
        .and_then(norm_date)
        .or_else(|| tags.date.as_deref().and_then(norm_date))
        .or_else(|| dir_year.map(|y| y.to_string()));
    let year = release_date.as_deref().and_then(time::year_of);

    TrackMeta {
        title,
        artists,
        album,
        album_artists,
        album_type,
        secondary_types,
        compilation,
        disc_number: tags.disc_number.or(file_disc).or(dir_disc).filter(|d| *d > 0).unwrap_or(1),
        disc_title: non_empty(tags.disc_subtitle.as_ref()),
        track_number: tags.track_number.or(file_track).filter(|n| *n > 0),
        duration_ms: probe_duration_ms.filter(|d| *d > 0),
        release_date,
        year,
        isrc: clean_isrc(tags.isrc.as_deref()),
        mb_recording_id: clean_mbid(tags.mb_recording_id.as_ref()),
        mb_track_id: clean_mbid(tags.mb_track_id.as_ref()),
        mb_release_id: clean_mbid(tags.mb_release_id.as_ref()),
        mb_release_group_id: clean_mbid(tags.mb_release_group_id.as_ref()),
        label: non_empty(tags.label.as_ref()),
        catalog_number: non_empty(tags.catalog_number.as_ref()),
        country: non_empty(tags.release_country.as_ref()).map(|c| c.to_ascii_uppercase()),
        comment: non_empty(tags.comment.as_ref()),
        lyrics: tags.lyrics.as_ref().map(|l| l.trim_end().to_string()).filter(|l| !l.trim().is_empty()),
        bpm: tags.bpm.filter(|b| *b > 0.0),
        musical_key: non_empty(tags.key.as_ref()),
        genres: tags.genres.clone(),
        genre_source: "file".into(),
    }
}

// ------------------------------------------------------------------------------------------
// Matching
// ------------------------------------------------------------------------------------------

/// Existing artist ids for a credit (no creation): MBID, name key (incl. "The …"), aliases.
fn existing_artist_ids(c: &Connection, cr: &Credit) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    if let Some(m) = cr.mbid.as_deref() {
        let mut st = c.prepare_cached("SELECT id FROM artists WHERE mbid = ?1")?;
        out.extend(st.query_map([m], |r| r.get::<_, String>(0))?.filter_map(|r| r.ok()));
    }
    let key = text::match_key(&cr.name);
    let akey = text::artist_key(&cr.name);
    let the_key = format!("the {akey}");
    let mut st = c.prepare_cached("SELECT id FROM artists WHERE name_fold IN (?1, ?2, ?3)")?;
    out.extend(st.query_map(params![key, akey, the_key], |r| r.get::<_, String>(0))?.filter_map(|r| r.ok()));
    let mut st = c.prepare_cached(
        "SELECT a.id FROM artists a, json_each(a.aliases) j WHERE a.aliases != '[]' AND jm_match_key(j.value) = ?1",
    )?;
    out.extend(st.query_map([&key], |r| r.get::<_, String>(0))?.filter_map(|r| r.ok()));
    out.sort();
    out.dedup();
    Ok(out)
}

/// Artist keys (names + aliases + mbids) of an album's main artists.
fn album_artist_keys(c: &Connection, album_id: &str) -> Result<(HashSet<String>, HashSet<String>, bool)> {
    let mut st = c.prepare_cached(
        "SELECT ar.name, ar.aliases, ar.mbid FROM album_artists aa JOIN artists ar ON ar.id = aa.artist_id
         WHERE aa.album_id = ?1 AND aa.role = 'main'",
    )?;
    let rows: Vec<(String, String, Option<String>)> =
        st.query_map([album_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
    let mut keys = HashSet::new();
    let mut mbids = HashSet::new();
    let mut various = false;
    for (name, aliases, mbid) in rows {
        various |= is_various_name(&name) || mbid.as_deref() == Some(VARIOUS_ARTISTS_MBID);
        keys.insert(text::artist_key(&name));
        for a in serde_json::from_str::<Vec<String>>(&aliases).unwrap_or_default() {
            keys.insert(text::artist_key(&a));
        }
        if let Some(m) = mbid {
            mbids.insert(m);
        }
    }
    Ok((keys, mbids, various))
}

struct AlbumCandidate {
    id: String,
    title: String,
    year: Option<i32>,
    rg: Option<String>,
    album_type: String,
    added_at: i64,
}

/// Find the library album for `meta`. Returns (album id, incoming title carries edition noise
/// that the stored title doesn't — i.e. this is another edition of the album).
fn find_album(c: &Connection, meta: &TrackMeta) -> Result<Option<(String, bool)>> {
    // 1. MusicBrainz release / release group.
    if let Some(rel) = &meta.mb_release_id {
        let hit: Option<String> = c
            .query_row(
                "SELECT id FROM albums WHERE mb_release_id = ?1 UNION ALL SELECT album_id FROM album_editions WHERE mb_release_id = ?1 LIMIT 1",
                [rel],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = hit {
            return Ok(Some((id, false)));
        }
    }
    if let Some(rg) = &meta.mb_release_group_id {
        let hit: Option<String> =
            c.query_row("SELECT id FROM albums WHERE mb_release_group_id = ?1 ORDER BY added_at LIMIT 1", [rg], |r| r.get(0)).optional()?;
        if let Some(id) = hit {
            let (_, incoming_ed) = album_base(&meta.album);
            return Ok(Some((id, incoming_ed.is_some())));
        }
    }

    // 2. Title (edition-insensitive) + artist overlap.
    let (base, incoming_edition) = album_base(&meta.album);
    let want_key = album_key(&meta.album);
    if want_key.is_empty() {
        return Ok(None);
    }
    let base_key = text::match_key(&base);
    let raw_key = text::match_key(&meta.album);
    let mut cand_ids: Vec<String> = Vec::new();
    {
        let mut st = c.prepare_cached("SELECT id FROM albums WHERE title_fold IN (?1, ?2) LIMIT 200")?;
        cand_ids.extend(st.query_map(params![raw_key, base_key], |r| r.get::<_, String>(0))?.filter_map(|r| r.ok()));
        // Stored titles with edition noise share the base key as prefix ("x" → "x deluxe edition").
        let upper = format!("{base_key}\u{10FFFF}");
        let mut st = c.prepare_cached("SELECT id FROM albums WHERE title_fold >= ?1 AND title_fold < ?2 LIMIT 500")?;
        cand_ids.extend(st.query_map(params![format!("{base_key} "), upper], |r| r.get::<_, String>(0))?.filter_map(|r| r.ok()));
    }
    if !meta.compilation {
        let mut artist_ids = Vec::new();
        for cr in meta.album_artists.iter().filter(|c| !c.featured) {
            artist_ids.extend(existing_artist_ids(c, cr)?);
        }
        let mut st = c.prepare_cached("SELECT album_id FROM album_artists WHERE artist_id = ?1 AND role = 'main'")?;
        for a in &artist_ids {
            cand_ids.extend(st.query_map([a], |r| r.get::<_, String>(0))?.filter_map(|r| r.ok()));
        }
    }
    cand_ids.sort();
    cand_ids.dedup();
    if cand_ids.is_empty() {
        return Ok(None);
    }

    let incoming_keys: HashSet<String> =
        meta.album_artists.iter().filter(|c| !c.featured).map(|c| text::artist_key(&c.name)).collect();
    let incoming_mbids: HashSet<String> = meta.album_artists.iter().filter_map(|c| c.mbid.clone()).collect();
    let mut matches: Vec<(AlbumCandidate, bool)> = Vec::new();
    for id in cand_ids {
        let cand: Option<AlbumCandidate> = c
            .query_row(
                "SELECT id, title, year, mb_release_group_id, album_type, added_at FROM albums WHERE id = ?1",
                [&id],
                |r| {
                    Ok(AlbumCandidate {
                        id: r.get(0)?,
                        title: r.get(1)?,
                        year: r.get(2)?,
                        rg: r.get(3)?,
                        album_type: r.get(4)?,
                        added_at: r.get(5)?,
                    })
                },
            )
            .optional()?;
        let Some(cand) = cand else { continue };
        if album_key(&cand.title) != want_key {
            continue;
        }
        if let (Some(a), Some(b)) = (&cand.rg, &meta.mb_release_group_id) {
            if a != b {
                continue;
            }
        }
        let (keys, mbids, various) = album_artist_keys(c, &cand.id)?;
        let cand_is_comp = various || cand.album_type == "compilation";
        if meta.compilation {
            if !cand_is_comp {
                continue;
            }
        } else {
            let overlap = keys.iter().any(|k| incoming_keys.contains(k)) || mbids.iter().any(|m| incoming_mbids.contains(m));
            if !overlap || cand_is_comp && various {
                continue;
            }
        }
        let (_, cand_edition) = album_base(&cand.title);
        // Same-titled albums years apart are different albums (e.g. self-titled records),
        // unless one of them is explicitly a re-edition.
        if let (Some(a), Some(b)) = (cand.year, meta.year) {
            if (a - b).abs() > 2 && cand_edition.is_none() && incoming_edition.is_none() && cand.rg.is_none() {
                continue;
            }
        }
        let other_edition = text::match_key(&cand.title) != raw_key && incoming_edition.is_some();
        matches.push((cand, other_edition));
    }
    // Prefer exact title, then release-group agreement, then the oldest album.
    matches.sort_by_key(|(cand, _)| {
        (
            text::match_key(&cand.title) != raw_key,
            !(cand.rg.is_some() && cand.rg == meta.mb_release_group_id),
            cand.added_at,
        )
    });
    Ok(matches.into_iter().next().map(|(c, ed)| (c.id, ed)))
}

struct TrackRow {
    id: String,
    disc: i32,
    number: Option<i32>,
    title: String,
    duration: Option<i64>,
    rec: Option<String>,
    isrc: Option<String>,
}

fn find_track(c: &Connection, album_id: &str, meta: &TrackMeta, other_edition: bool) -> Result<Option<String>> {
    let mut st = c.prepare_cached(
        "SELECT id, disc_number, track_number, title, duration_ms, mb_recording_id, isrc FROM tracks WHERE album_id = ?1",
    )?;
    let rows: Vec<TrackRow> = st
        .query_map([album_id], |r| {
            Ok(TrackRow {
                id: r.get(0)?,
                disc: r.get(1)?,
                number: r.get(2)?,
                title: r.get(3)?,
                duration: r.get(4)?,
                rec: r.get(5)?,
                isrc: r.get(6)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    let m_in = markers(&meta.title);
    let same_version = |t: &TrackRow| markers(&t.title) == m_in;

    // 1. Recording id.
    if let Some(rec) = &meta.mb_recording_id {
        if let Some(t) = rows.iter().find(|t| t.rec.as_deref() == Some(rec)) {
            return Ok(Some(t.id.clone()));
        }
    }
    // 2. ISRC (same version).
    if let Some(isrc) = &meta.isrc {
        if let Some(t) = rows.iter().find(|t| t.isrc.as_deref() == Some(isrc) && same_version(t)) {
            return Ok(Some(t.id.clone()));
        }
    }
    // A different recording id on both sides means a different recording.
    let rec_conflict = |t: &TrackRow| matches!((&t.rec, &meta.mb_recording_id), (Some(a), Some(b)) if a != b);
    // 3. Position + similar title.
    if let Some(n) = meta.track_number {
        if let Some(t) = rows.iter().find(|t| {
            t.disc == meta.disc_number
                && t.number == Some(n)
                && same_version(t)
                && !rec_conflict(t)
                && text::title_similarity(&t.title, &meta.title) >= 0.85
        }) {
            return Ok(Some(t.id.clone()));
        }
    }
    // 4. Title + duration.
    let mut best: Option<(f64, &TrackRow)> = None;
    for t in rows.iter().filter(|t| same_version(t) && !rec_conflict(t)) {
        let positions_compatible = other_edition
            || meta.track_number.is_none()
            || t.number.is_none()
            || (t.disc == meta.disc_number && t.number == meta.track_number)
            || t.disc != meta.disc_number;
        if !positions_compatible {
            continue;
        }
        let sim = text::title_similarity(&t.title, &meta.title);
        let ok = match (t.duration, meta.duration_ms) {
            (Some(a), Some(b)) => sim >= 0.92 && (a - b).abs() <= 7_000,
            _ => sim >= 0.97,
        };
        if ok && best.as_ref().is_none_or(|(s, _)| sim > *s) {
            best = Some((sim, t));
        }
    }
    Ok(best.map(|(_, t)| t.id.clone()))
}

// ------------------------------------------------------------------------------------------
// Writes
// ------------------------------------------------------------------------------------------

fn create_album(c: &Connection, meta: &TrackMeta, origin: &str) -> Result<String> {
    let id = ids::new_id();
    let now = time::now_ms();
    let (base, _) = album_base(&meta.album);
    let title = if base.trim().is_empty() { meta.album.trim().to_string() } else { base };
    let album_artists = if meta.album_artists.is_empty() { meta.artists.clone() } else { meta.album_artists.clone() };
    let album_type = meta.album_type.unwrap_or(if meta.compilation { AlbumType::Compilation } else { AlbumType::Album });
    c.execute(
        "INSERT INTO albums (id, title, title_fold, sort_key, artist_credit, album_type, secondary_types, release_date, year,
                             label, catalog_number, country, comment, mb_release_group_id, mb_release_id,
                             metadata_state, added_at, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, 'pending', ?16, ?16, ?16)",
        params![
            id,
            title,
            text::match_key(&title),
            text::sort_key(&title),
            credits::credit_string(&album_artists),
            album_type_str(album_type),
            serde_json::to_string(&meta.secondary_types)?,
            meta.release_date,
            meta.year,
            meta.label,
            meta.catalog_number,
            meta.country,
            meta.comment,
            meta.mb_release_group_id,
            meta.mb_release_id,
            now
        ],
    )?;
    credits::set_album_credits(c, &id, &album_artists)?;
    let mut fields = vec!["title", "artists", "album_type"];
    for (f, present) in [
        ("release_date", meta.release_date.is_some()),
        ("label", meta.label.is_some()),
        ("catalog_number", meta.catalog_number.is_some()),
        ("country", meta.country.is_some()),
        ("comment", meta.comment.is_some()),
    ] {
        if present {
            fields.push(f);
        }
    }
    library::set_provenance(c, "albums", &id, &fields, origin)?;
    Ok(id)
}

/// Fill empty album fields from new metadata (never overwriting values or user overrides).
fn fill_album_gaps(c: &Connection, album_id: &str, meta: &TrackMeta, origin: &str) -> Result<()> {
    let ov = library::overridden(c, "album", album_id)?;
    let mut changed: Vec<&str> = Vec::new();
    let text_fields: [(&str, &Option<String>); 7] = [
        ("release_date", &meta.release_date),
        ("label", &meta.label),
        ("catalog_number", &meta.catalog_number),
        ("country", &meta.country),
        ("comment", &meta.comment),
        ("mb_release_group_id", &meta.mb_release_group_id),
        ("mb_release_id", &meta.mb_release_id),
    ];
    for (field, val) in text_fields {
        if let Some(v) = val {
            if ov.contains(field) {
                continue;
            }
            let n = c.execute(&format!("UPDATE albums SET {field} = ?1 WHERE id = ?2 AND {field} IS NULL"), params![v, album_id])?;
            if n > 0 {
                changed.push(field);
            }
        }
    }
    if !ov.contains("release_date") {
        if let Some(y) = meta.year {
            c.execute("UPDATE albums SET year = ?1 WHERE id = ?2 AND year IS NULL", params![y, album_id])?;
        }
    }
    library::set_provenance(c, "albums", album_id, &changed, origin)
}

/// When a clean title arrives for an album stored under an edition title, prefer the clean one.
fn maybe_clean_album_title(c: &Connection, album_id: &str, meta: &TrackMeta) -> Result<()> {
    let (_, incoming_ed) = album_base(&meta.album);
    if incoming_ed.is_some() {
        return Ok(());
    }
    let current: String = c.query_row("SELECT title FROM albums WHERE id = ?1", [album_id], |r| r.get(0))?;
    let (base, ed) = album_base(&current);
    if ed.is_none() || library::overridden(c, "album", album_id)?.contains("title") {
        return Ok(());
    }
    if album_key(&base) == album_key(&meta.album) {
        let t = meta.album.trim();
        c.execute(
            "UPDATE albums SET title = ?1, title_fold = ?2, sort_key = ?3, updated_at = ?4 WHERE id = ?5",
            params![t, text::match_key(t), text::sort_key(t), time::now_ms(), album_id],
        )?;
    }
    Ok(())
}

fn create_track(c: &Connection, album_id: &str, meta: &TrackMeta, edition: Option<&str>, is_bonus: bool, origin: &str) -> Result<String> {
    let id = ids::new_id();
    let now = time::now_ms();
    let artists = if meta.artists.is_empty() { meta.album_artists.clone() } else { meta.artists.clone() };
    let title = meta.title.trim();
    let title = if title.is_empty() { "Untitled" } else { title };
    c.execute(
        "INSERT INTO tracks (id, album_id, disc_number, disc_title, track_number, title, title_fold, sort_key, artist_credit,
                             duration_ms, mb_recording_id, mb_track_id, isrc, song_group, is_bonus, edition, lyrics, bpm,
                             musical_key, metadata_state, added_at, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, 'pending', ?20, ?20, ?20)",
        params![
            id,
            album_id,
            meta.disc_number.max(1),
            meta.disc_title,
            meta.track_number,
            title,
            text::match_key(title),
            text::sort_key(title),
            credits::credit_string(&artists),
            meta.duration_ms,
            meta.mb_recording_id,
            meta.mb_track_id,
            meta.isrc,
            library::song_group(credits::main_name(&artists), title),
            is_bonus as i64,
            edition,
            meta.lyrics,
            meta.bpm.map(|b| b as f64),
            meta.musical_key,
            now
        ],
    )?;
    credits::set_track_credits(c, &id, &artists)?;
    let mut fields = vec!["title", "artists"];
    if meta.track_number.is_some() {
        fields.push("track_number");
    }
    if meta.lyrics.is_some() {
        fields.push("lyrics");
    }
    library::set_provenance(c, "tracks", &id, &fields, origin)?;
    Ok(id)
}

fn fill_track_gaps(c: &Connection, track_id: &str, meta: &TrackMeta, origin: &str) -> Result<()> {
    let ov = library::overridden(c, "track", track_id)?;
    let mut changed: Vec<&str> = Vec::new();
    let text_fields: [(&str, &Option<String>); 6] = [
        ("mb_recording_id", &meta.mb_recording_id),
        ("mb_track_id", &meta.mb_track_id),
        ("isrc", &meta.isrc),
        ("lyrics", &meta.lyrics),
        ("musical_key", &meta.musical_key),
        ("disc_title", &meta.disc_title),
    ];
    for (field, val) in text_fields {
        if let Some(v) = val {
            if ov.contains(field) {
                continue;
            }
            if c.execute(&format!("UPDATE tracks SET {field} = ?1 WHERE id = ?2 AND {field} IS NULL"), params![v, track_id])? > 0 {
                changed.push(field);
            }
        }
    }
    if let (Some(n), false) = (meta.track_number, ov.contains("track_number")) {
        if c.execute("UPDATE tracks SET track_number = ?1 WHERE id = ?2 AND track_number IS NULL", params![n, track_id])? > 0 {
            changed.push("track_number");
        }
    }
    if let (Some(b), false) = (meta.bpm, ov.contains("bpm")) {
        c.execute("UPDATE tracks SET bpm = ?1 WHERE id = ?2 AND bpm IS NULL", params![b as f64, track_id])?;
    }
    if let Some(d) = meta.duration_ms {
        c.execute("UPDATE tracks SET duration_ms = ?1 WHERE id = ?2 AND duration_ms IS NULL", params![d, track_id])?;
    }
    library::set_provenance(c, "tracks", track_id, &changed, origin)
}

fn insert_source(c: &Connection, track_id: &str, s: &NewSource) -> Result<String> {
    let id = ids::new_id();
    c.execute(
        "INSERT INTO sources (id, track_id, kind, provider, external_id, external_url, object_hash, object_key, size_bytes,
                              container, codec, bitrate, sample_rate, bit_depth, channels, lossless, duration_ms, fingerprint,
                              acoustid, loudness_lufs, track_gain_db, track_peak, original_tags, original_path, quality_score,
                              preferred, import_batch, added_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25,
                 0, ?26, ?27)",
        params![
            id,
            track_id,
            if s.kind == "remote" { "remote" } else { "file" },
            s.provider,
            s.external_id,
            s.external_url,
            s.object_hash,
            s.object_key,
            s.size_bytes,
            s.container,
            s.codec,
            s.bitrate,
            s.sample_rate,
            s.bit_depth,
            s.channels,
            s.lossless as i64,
            s.duration_ms,
            s.fingerprint,
            s.acoustid,
            s.loudness_lufs,
            s.track_gain_db,
            s.track_peak,
            s.original_tags,
            s.original_path,
            s.quality_score,
            s.import_batch,
            time::now_ms()
        ],
    )?;
    Ok(id)
}

/// Merge raw genre strings into the album's assignment for `source` (unknown genres ignored).
pub(crate) fn add_album_genres(c: &Connection, album_id: &str, source: &str, raw: &[String]) -> Result<()> {
    if raw.is_empty() {
        return Ok(());
    }
    let source = if source.is_empty() { "file" } else { source };
    let mut st = c.prepare_cached(
        "SELECT genre_id, weight, is_primary FROM entity_genres WHERE entity_type = 'album' AND entity_id = ?1 AND source = ?2",
    )?;
    let mut items: Vec<(String, f32, bool)> = st
        .query_map(params![album_id, source], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)? as f32, r.get::<_, i64>(2)? != 0)))?
        .collect::<Result<_, _>>()?;
    let before = items.len();
    for g in raw {
        let g = g.trim();
        if g.is_empty() {
            continue;
        }
        let resolved = genres::resolve(c, g, false)?;
        match resolved {
            Some(id) if !items.iter().any(|(x, _, _)| *x == id) => items.push((id, 1.0, false)),
            _ => {}
        }
    }
    if items.len() != before {
        genres::set_source(c, "album", album_id, source, &items, false)?;
    }
    Ok(())
}

/// Find or create album → track → source for one incoming track.
pub fn place(tx: &Connection, meta: &TrackMeta, src: &NewSource, opts: &PlaceOptions) -> Result<Placed> {
    let origin = if opts.origin.is_empty() { src.provider.as_str() } else { opts.origin.as_str() };
    // Hand-built metadata (provider results) may lack an album or title: a track without an
    // album is its own single.
    let fixed;
    let meta = if meta.album.trim().is_empty() || meta.title.trim().is_empty() || meta.artists.is_empty() || meta.album_artists.is_empty() {
        let mut m = meta.clone();
        if m.title.trim().is_empty() {
            m.title = "Untitled".into();
        }
        if m.artists.is_empty() {
            m.artists = if m.album_artists.is_empty() { vec![Credit::named("Unknown Artist")] } else { m.album_artists.clone() };
        }
        if m.album.trim().is_empty() {
            m.album = m.title.clone();
            m.album_type.get_or_insert(AlbumType::Single);
        }
        if m.album_artists.is_empty() {
            m.album_artists = m.artists.iter().filter(|c| !c.featured).cloned().collect();
        }
        fixed = m;
        &fixed
    } else {
        meta
    };

    // Duplicate sources.
    if let Some(h) = src.object_hash.as_deref().filter(|h| !h.is_empty()) {
        let hit: Option<(String, String, String)> = tx
            .query_row(
                "SELECT s.id, s.track_id, t.album_id FROM sources s JOIN tracks t ON t.id = s.track_id WHERE s.object_hash = ?1",
                [h],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        if let Some((sid, tid, aid)) = hit {
            return Ok(Placed { album_id: aid, track_id: tid, source_id: Some(sid), duplicate: true, ..Default::default() });
        }
    }
    // A source with the same provider id: same recording. Remote twice / file twice = duplicate;
    // a file for a stream-only track lands on that track.
    let mut known_track: Option<(String, String)> = None;
    if let Some(ext) = src.external_id.as_deref().filter(|e| !e.is_empty()) {
        let mut st = tx.prepare_cached(
            "SELECT s.id, s.kind, s.track_id, t.album_id FROM sources s JOIN tracks t ON t.id = s.track_id
             WHERE s.provider = ?1 AND s.external_id = ?2",
        )?;
        let rows: Vec<(String, String, String, String)> =
            st.query_map(params![src.provider, ext], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<Result<_, _>>()?;
        let want_kind = if src.kind == "remote" { "remote" } else { "file" };
        if let Some((sid, _, tid, aid)) = rows.iter().find(|r| r.1 == want_kind) {
            return Ok(Placed { album_id: aid.clone(), track_id: tid.clone(), source_id: Some(sid.clone()), duplicate: true, ..Default::default() });
        }
        if let Some((_, _, tid, aid)) = rows.first() {
            if opts.target_album_id.as_deref().is_none_or(|t| t == aid) {
                known_track = Some((aid.clone(), tid.clone()));
            }
        }
    }

    let (album_id, track_id, new_album, new_track) = if let Some((aid, tid)) = known_track {
        fill_track_gaps(tx, &tid, meta, origin)?;
        (aid, tid, false, false)
    } else {
        // Album.
        let target = match &opts.target_album_id {
            Some(t) => {
                library::ensure_exists(tx, jammie_api::EntityType::Album, t)?;
                Some((t.clone(), album_base(&meta.album).1.is_some()))
            }
            None => find_album(tx, meta)?,
        };
        let (album_id, other_edition, new_album) = match target {
            Some((id, ed)) => {
                fill_album_gaps(tx, &id, meta, origin)?;
                maybe_clean_album_title(tx, &id, meta)?;
                (id, ed, false)
            }
            None => (create_album(tx, meta, origin)?, false, true),
        };
        // Track.
        match find_track(tx, &album_id, meta, other_edition)? {
            Some(tid) => {
                fill_track_gaps(tx, &tid, meta, origin)?;
                (album_id, tid, new_album, false)
            }
            None => {
                let (_, edition) = album_base(&meta.album);
                let had_tracks: bool = !new_album
                    && tx.query_row("SELECT EXISTS(SELECT 1 FROM tracks WHERE album_id = ?1)", [&album_id], |r| r.get(0))?;
                let is_bonus = other_edition && had_tracks;
                let tid = create_track(tx, &album_id, meta, edition.as_deref(), is_bonus, origin)?;
                (album_id, tid, new_album, true)
            }
        }
    };

    let source_id = insert_source(tx, &track_id, src)?;
    add_album_genres(tx, &album_id, &meta.genre_source, &meta.genres)?;
    Ok(Placed { album_id, track_id, source_id: Some(source_id), new_album, new_track, duplicate: false })
}

#[cfg(test)]
mod tests {
    use super::*;
    use jammie_core::db::Db;

    async fn db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(dir.path().join("t.db"), 2).await.unwrap();
        db.write(|tx| {
            crate::library::genres::seed_builtin(tx)?;
            Ok(())
        })
        .await
        .unwrap();
        (dir, db)
    }

    fn meta(artist: &str, album: &str, title: &str, n: Option<i32>, dur: Option<i64>) -> TrackMeta {
        let tags = TagSet {
            title: Some(title.into()),
            artist: Some(artist.into()),
            album: Some(album.into()),
            track_number: n,
            ..Default::default()
        };
        meta_from_tags(&tags, dur, None)
    }

    fn file(hash: &str) -> NewSource {
        NewSource {
            kind: "file".into(),
            provider: "upload".into(),
            object_hash: Some(hash.into()),
            object_key: Some(format!("audio/{hash}.flac")),
            codec: Some("flac".into()),
            lossless: true,
            quality_score: 1000,
            ..Default::default()
        }
    }

    async fn put(db: &Db, m: TrackMeta, s: NewSource) -> Placed {
        db.write(move |tx| place(tx, &m, &s, &PlaceOptions { target_album_id: None, origin: "upload".into() })).await.unwrap()
    }

    async fn count(db: &Db, sql: &'static str) -> i64 {
        db.read(move |c| Ok(c.query_row(sql, [], |r| r.get(0))?)).await.unwrap()
    }

    #[test]
    fn edition_noise() {
        assert_eq!(album_base("OK Computer (Collector's Edition)"), ("OK Computer".into(), Some("Collector's Edition".into())));
        assert_eq!(album_base("Loveless [Remastered]").0, "Loveless");
        assert_eq!(album_base("Abbey Road - 2019 Remix").0, "Abbey Road - 2019 Remix");
        assert_eq!(album_base("Nevermind (Deluxe Edition) [Remastered]").0, "Nevermind");
        assert_eq!(album_base("Alive (Live)").0, "Alive (Live)");
        assert_eq!(album_base("Пачка сигарет (Remastered 2014)").0, "Пачка сигарет");
        assert_eq!(album_key("Speak for Yourself - Deluxe Edition"), album_key("Speak For Yourself"));
    }

    #[test]
    fn file_names() {
        assert_eq!(parse_file_stem("01 - Только ты"), (None, Some(1), "Только ты".into()));
        assert_eq!(parse_file_stem("2-05 夜に駆ける"), (Some(2), Some(5), "夜に駆ける".into()));
        assert_eq!(parse_file_stem("1979"), (None, None, "1979".into()));
        assert_eq!(parse_file_stem("07. AC_DC - Back in Black").2, "AC DC - Back in Black");
        assert_eq!(parse_album_dir("Кино - 1988 - Группа крови [FLAC]", Some("Кино")), ("Группа крови".into(), Some(1988)));
        assert_eq!(parse_album_dir("Loveless (1991)", None), ("Loveless".into(), Some(1991)));
    }

    #[test]
    fn tags_fallbacks() {
        let m = meta_from_tags(&TagSet::default(), Some(1000), Some(Path::new("My Bloody Valentine/Loveless (1991)/CD1/05 - When You Sleep.flac")));
        assert_eq!(m.title, "When You Sleep");
        assert_eq!(m.album, "Loveless");
        assert_eq!(m.year, Some(1991));
        assert_eq!(m.disc_number, 1);
        assert_eq!(m.track_number, Some(5));
        assert_eq!(m.artists[0].name, "My Bloody Valentine");
        let m = meta_from_tags(
            &TagSet { title: Some("Song".into()), artist: Some("X".into()), album_artist: Some("Various Artists".into()), album: Some("Hits".into()), ..Default::default() },
            None,
            None,
        );
        assert!(m.compilation);
        assert_eq!(m.album_type, Some(AlbumType::Compilation));
        let m = meta_from_tags(&TagSet { title: Some("Single".into()), artist: Some("Y".into()), ..Default::default() }, None, None);
        assert_eq!(m.album, "Single");
        assert_eq!(m.album_type, Some(AlbumType::Single));
    }

    #[tokio::test]
    async fn same_album_from_two_sources_is_one_item() {
        let (_d, db) = db().await;
        let a = put(&db, meta("Кино", "Группа крови", "Группа крови", Some(1), Some(286_000)), file("h1")).await;
        assert!(a.new_album && a.new_track);
        // Transliterated tags from another source, no track number, slightly different duration.
        let mut m = meta("Kino", "Gruppa krovi", "Gruppa krovi", None, Some(283_000));
        m.genre_source = "bandcamp".into();
        let b = put(&db, m, NewSource { kind: "remote".into(), provider: "bandcamp".into(), external_id: Some("t:kino:1".into()), ..Default::default() }).await;
        assert_eq!(a.album_id, b.album_id);
        assert_eq!(a.track_id, b.track_id);
        assert!(!b.new_track);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM sources").await, 2);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM artists").await, 1);
    }

    #[tokio::test]
    async fn japanese_titles_and_positions() {
        let (_d, db) = db().await;
        let a = put(&db, meta("YOASOBI", "THE BOOK", "夜に駆ける", Some(2), Some(261_000)), file("j1")).await;
        let b = put(&db, meta("YOASOBI", "THE BOOK", "夜に駆ける", Some(2), Some(261_500)), file("j2")).await;
        assert_eq!(a.track_id, b.track_id);
        let c = put(&db, meta("YOASOBI", "THE BOOK", "群青", Some(3), Some(250_000)), file("j3")).await;
        assert_eq!(a.album_id, c.album_id);
        assert_ne!(a.track_id, c.track_id);
    }

    #[tokio::test]
    async fn editions_merge_and_mark_bonus() {
        let (_d, db) = db().await;
        let a = put(&db, meta("Nirvana", "Nevermind", "Lithium", Some(5), Some(257_000)), file("n1")).await;
        let b = put(&db, meta("Nirvana", "Nevermind (Deluxe Edition)", "Lithium", Some(5), Some(256_000)), file("n2")).await;
        assert_eq!(a.album_id, b.album_id);
        assert_eq!(a.track_id, b.track_id);
        let c = put(&db, meta("Nirvana", "Nevermind (Deluxe Edition)", "Endless, Nameless", Some(13), Some(400_000)), file("n3")).await;
        assert_eq!(a.album_id, c.album_id);
        let (bonus, edition): (i64, Option<String>) = db
            .read(move |conn| Ok(conn.query_row("SELECT is_bonus, edition FROM tracks WHERE id = ?1", [&c.track_id], |r| Ok((r.get(0)?, r.get(1)?)))?))
            .await
            .unwrap();
        assert_eq!(bonus, 1);
        assert_eq!(edition.as_deref(), Some("Deluxe Edition"));
    }

    #[tokio::test]
    async fn live_is_not_studio() {
        let (_d, db) = db().await;
        let a = put(&db, meta("Radiohead", "Singles", "Creep", None, Some(238_000)), file("r1")).await;
        let b = put(&db, meta("Radiohead", "Singles", "Creep (Live)", None, Some(238_000)), file("r2")).await;
        assert_eq!(a.album_id, b.album_id);
        assert_ne!(a.track_id, b.track_id);
        let groups = count(&db, "SELECT COUNT(DISTINCT song_group) FROM tracks").await;
        assert_eq!(groups, 2);
    }

    #[tokio::test]
    async fn duplicate_hash_and_remote() {
        let (_d, db) = db().await;
        let a = put(&db, meta("AC/DC", "Back in Black", "Hells Bells", Some(1), Some(312_000)), file("d1")).await;
        let b = put(&db, meta("AC/DC", "Something Else", "Other", Some(1), None), file("d1")).await;
        assert!(b.duplicate);
        assert_eq!(a.track_id, b.track_id);
        let r = NewSource { kind: "remote".into(), provider: "youtube".into(), external_id: Some("vid".into()), ..Default::default() };
        let c = put(&db, meta("AC/DC", "Back in Black", "Hells Bells", Some(1), Some(312_000)), r.clone()).await;
        assert!(!c.duplicate);
        let d = put(&db, meta("AC/DC", "Back in Black", "Hells Bells", Some(1), Some(312_000)), r).await;
        assert!(d.duplicate);
        // A downloaded file of the stream-only video lands on the same track.
        let f = NewSource { external_id: Some("vid".into()), provider: "youtube".into(), ..file("d2") };
        let e = put(&db, meta("AC/DC", "Hells Bells (Official Video)", "Hells Bells (Official Video)", None, Some(313_000)), f).await;
        assert_eq!(e.track_id, a.track_id);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM albums").await, 1);
        let name: String = db.read(|c| Ok(c.query_row("SELECT name FROM artists", [], |r| r.get(0))?)).await.unwrap();
        assert_eq!(name, "AC/DC");
    }

    #[tokio::test]
    async fn same_title_different_artists_and_years() {
        let (_d, db) = db().await;
        let a = put(&db, meta("Weezer", "Weezer", "Buddy Holly", Some(4), None), file("w1")).await;
        let mut m = meta("Weezer", "Weezer", "Island in the Sun", Some(4), None);
        m.year = Some(2001);
        let mut m0 = meta("Weezer", "Weezer", "My Name Is Jonas", Some(1), None);
        m0.year = Some(1994);
        let a2 = put(&db, m0, file("w0")).await;
        assert_eq!(a.album_id, a2.album_id); // first album had no year yet
        let b = put(&db, m, file("w2")).await;
        assert_ne!(a.album_id, b.album_id);
        let c = put(&db, meta("Peter Gabriel", "Weezer", "x", Some(1), None), file("w3")).await;
        assert_ne!(c.album_id, a.album_id);
    }

    #[tokio::test]
    async fn compilations_group_by_title() {
        let (_d, db) = db().await;
        let mk = |artist: &str, title: &str| {
            meta_from_tags(
                &TagSet {
                    title: Some(title.into()),
                    artist: Some(artist.into()),
                    album: Some("Now 1".into()),
                    compilation: true,
                    ..Default::default()
                },
                None,
                None,
            )
        };
        let a = put(&db, mk("A", "One"), file("c1")).await;
        let b = put(&db, mk("B", "Two"), file("c2")).await;
        assert_eq!(a.album_id, b.album_id);
        let credit: String = db.read(move |c| Ok(c.query_row("SELECT artist_credit FROM albums", [], |r| r.get(0))?)).await.unwrap();
        assert_eq!(credit, "Various Artists");
    }

    #[tokio::test]
    async fn file_genres_accumulate() {
        let (_d, db) = db().await;
        let mut m = meta("Slowdive", "Souvlaki", "Alison", Some(1), None);
        m.genres = vec!["Shoegaze".into()];
        let a = put(&db, m, file("g1")).await;
        let mut m = meta("Slowdive", "Souvlaki", "Machine Gun", Some(2), None);
        m.genres = vec!["Dream Pop".into(), "seen live".into()];
        put(&db, m, file("g2")).await;
        let id = a.album_id.clone();
        let n: i64 = db
            .read(move |c| Ok(c.query_row("SELECT COUNT(*) FROM effective_genres WHERE entity_id = ?1", [&id], |r| r.get(0))?))
            .await
            .unwrap();
        assert_eq!(n, 2);
    }
}
