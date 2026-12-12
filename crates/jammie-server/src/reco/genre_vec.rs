//! Genre vectors for recommendations, most precise source first.
//!
//! `effective_genres` blends every source, so a weak crowd tag (Last.fm's "electronic" on a
//! metal album) survives the merge and is enough to pull that album into an EDM mix. To decide
//! what genre a track *is*, recommendations trust, in order:
//!
//! 1. your own genre edits (track, then album);
//! 2. RateYourMusic's release genres (primary 1.0, secondary 0.6);
//! 3. the main artist's own genres (yours, else RateYourMusic's), refined by the album's merged
//!    genres at half weight, but only those in a genre family (same top-level genre) the
//!    artist's genres already have: "technical death metal" refines a death metal artist,
//!    a crowd "EDM" tag on their album does not;
//! 4. the merged genres (track, else album; artist for artist seeds).
//!
//! Vectors are direct (no ancestors); `expand` adds the parent context for cosine similarity.

use std::collections::{HashMap, HashSet};

use jammie_core::Result;
use jammie_core::db::util::Params;
use rusqlite::Connection;

use crate::search::query::GenreIndex;

pub type Vector = HashMap<String, f32>;

/// Weight of the album's merged genres next to the artist's curated genres (step 3, same family only).
const MERGED_UNDER_ARTIST: f32 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Basis {
    User,
    Rym,
    ArtistRym,
    Merged,
}

impl Basis {
    pub fn label(self) -> &'static str {
        match self {
            Basis::User => "your genres",
            Basis::Rym => "RateYourMusic",
            Basis::ArtistRym => "artist on RateYourMusic",
            Basis::Merged => "merged sources",
        }
    }
}

#[derive(Debug, Clone)]
pub struct GenreVec {
    pub genres: Vector,
    pub basis: Basis,
}

#[derive(Default)]
struct Rows {
    user: HashMap<String, Vector>,
    rym: HashMap<String, Vector>,
    merged: HashMap<String, Vector>,
}

fn load_rows(c: &Connection, et: &str, ids: &[String]) -> Result<Rows> {
    let mut rows = Rows::default();
    let ids: Vec<&String> = {
        let mut seen = HashSet::new();
        ids.iter().filter(|i| seen.insert(i.as_str())).collect()
    };
    for chunk in ids.chunks(900) {
        let mut ps = Params::new();
        let list = ps.push_list(chunk.iter().map(|s| (*s).clone()));
        let mut st = c.prepare(&format!(
            "SELECT entity_id, genre_id, source, weight FROM entity_genres
             WHERE entity_type = '{et}' AND source IN ('user', 'rym') AND entity_id IN ({list})"
        ))?;
        for r in st.query_map(&ps.as_params()[..], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, f64>(3)? as f32))
        })? {
            let (id, g, src, w) = r?;
            let map = if src == "user" { &mut rows.user } else { &mut rows.rym };
            let e = map.entry(id).or_default().entry(g).or_insert(0.0);
            *e = e.max(w);
        }
        let mut st = c.prepare(&format!("SELECT entity_id, genre_id, weight FROM effective_genres WHERE entity_type = '{et}' AND entity_id IN ({list})"))?;
        for r in st.query_map(&ps.as_params()[..], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, f64>(2)? as f32)))? {
            let (id, g, w) = r?;
            rows.merged.entry(id).or_default().insert(g, w);
        }
    }
    Ok(rows)
}

/// Precise genre vectors for a batch of tracks / albums / artists.
pub struct Lookup<'a> {
    gi: &'a GenreIndex,
    tracks: Rows,
    albums: Rows,
    artists: Rows,
}

/// Top-level genre of a genre (itself for roots, including genres outside the tree).
fn root(gi: &GenreIndex, g: &str) -> String {
    gi.ancestors(g).pop().unwrap_or_else(|| g.to_string())
}

impl<'a> Lookup<'a> {
    pub fn load(c: &Connection, gi: &'a GenreIndex, track_ids: &[String], album_ids: &[String], artist_ids: &[String]) -> Result<Lookup<'a>> {
        Ok(Lookup {
            gi,
            tracks: load_rows(c, "track", track_ids)?,
            albums: load_rows(c, "album", album_ids)?,
            artists: load_rows(c, "artist", artist_ids)?,
        })
    }

    /// Genre vector of a track (or album, or artist when the others are `None`); see the module docs.
    pub fn resolve(&self, track: Option<&str>, album: Option<&str>, artist: Option<&str>) -> Option<GenreVec> {
        let found = |v: &Vector, basis| (!v.is_empty()).then(|| GenreVec { genres: v.clone(), basis });
        if let Some(v) = track.and_then(|t| self.tracks.user.get(t)).and_then(|v| found(v, Basis::User)) {
            return Some(v);
        }
        if let Some(v) = album.and_then(|a| self.albums.user.get(a)).and_then(|v| found(v, Basis::User)) {
            return Some(v);
        }
        if let Some(v) = album.and_then(|a| self.albums.rym.get(a)).and_then(|v| found(v, Basis::Rym)) {
            return Some(v);
        }
        let merged = track
            .and_then(|t| self.tracks.merged.get(t))
            .filter(|v| !v.is_empty())
            .or_else(|| album.and_then(|a| self.albums.merged.get(a)).filter(|v| !v.is_empty()));
        if let Some(a) = artist {
            let curated = self
                .artists
                .user
                .get(a)
                .filter(|v| !v.is_empty())
                .map(|v| (v, Basis::User))
                .or_else(|| self.artists.rym.get(a).filter(|v| !v.is_empty()).map(|v| (v, Basis::ArtistRym)));
            if let Some((v, basis)) = curated {
                let mut genres = v.clone();
                let families: HashSet<String> = v.keys().map(|g| root(self.gi, g)).collect();
                for (g, w) in merged.into_iter().flatten().filter(|(g, _)| families.contains(&root(self.gi, g))) {
                    let e = genres.entry(g.clone()).or_insert(0.0);
                    *e = e.max(w * MERGED_UNDER_ARTIST);
                }
                let basis = if track.is_none() && album.is_none() && basis == Basis::ArtistRym { Basis::Rym } else { basis };
                return Some(GenreVec { genres, basis });
            }
            if track.is_none() && album.is_none() {
                return self.artists.merged.get(a).and_then(|v| found(v, Basis::Merged));
            }
        }
        merged.map(|v| GenreVec { genres: v.clone(), basis: Basis::Merged })
    }
}

/// Precise vector for one entity (profile seeds).
pub fn single(c: &Connection, gi: &GenreIndex, track: Option<&str>, album: Option<&str>, artist: Option<&str>) -> Result<Option<GenreVec>> {
    let one = |v: Option<&str>| v.map(|s| vec![s.to_string()]).unwrap_or_default();
    let l = Lookup::load(c, gi, &one(track), &one(album), &one(artist))?;
    Ok(l.resolve(track, album, artist))
}

/// Add ancestors at half weight per level (for cosine similarity).
pub fn expand(v: &Vector, gi: &GenreIndex) -> Vector {
    let mut out = v.clone();
    for (g, w) in v {
        for (d, anc) in gi.ancestors(g).into_iter().enumerate() {
            let aw = w * 0.5f32.powi(d as i32 + 1);
            let e = out.entry(anc).or_insert(0.0);
            *e = e.max(aw);
        }
    }
    out
}

/// Per level below the seed genre: a sub-genre of the seed still counts almost fully.
pub const SUBGENRE_DECAY: f32 = 0.9;

/// How firmly a track belongs to the seed genres: its strongest weight on a seed genre (or a
/// sub-genre, `SUBGENRE_DECAY` per level). `required` maps genre id → depth below its seed.
pub fn fit(v: &Vector, required: &HashMap<String, u32>) -> Option<(f32, String)> {
    v.iter()
        .filter_map(|(g, w)| required.get(g).map(|d| (w * SUBGENRE_DECAY.powi(*d as i32), g.clone())))
        .max_by(|a, b| a.0.total_cmp(&b.0).then_with(|| b.1.cmp(&a.1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vector(items: &[(&str, f32)]) -> Vector {
        items.iter().map(|(g, w)| (g.to_string(), *w)).collect()
    }

    fn lookup(gi: &GenreIndex) -> Lookup<'_> {
        let mut albums = Rows::default();
        albums.rym.insert("al-rym".into(), vector(&[("deep-house", 1.0)]));
        albums.merged.insert("al-rym".into(), vector(&[("electronic", 1.0), ("metal", 0.3)]));
        albums.merged.insert("al-plain".into(), vector(&[("electronic", 1.0), ("metal", 0.3), ("tech-death", 0.8)]));
        albums.user.insert("al-user".into(), vector(&[("techno", 1.0)]));
        albums.rym.insert("al-user".into(), vector(&[("house", 1.0)]));
        let mut artists = Rows::default();
        artists.rym.insert("ar-metal".into(), vector(&[("death-metal", 1.0)]));
        artists.merged.insert("ar-plain".into(), vector(&[("rock", 1.0)]));
        Lookup { gi, tracks: Rows::default(), albums, artists }
    }

    #[test]
    fn precedence() {
        let gi = GenreIndex::for_tests(&[("electronic", None), ("metal", None), ("death-metal", Some("metal")), ("tech-death", Some("death-metal"))]);
        let l = lookup(&gi);
        let v = l.resolve(Some("t"), Some("al-user"), None).unwrap();
        assert_eq!((v.basis, v.genres.contains_key("techno")), (Basis::User, true));
        let v = l.resolve(Some("t"), Some("al-rym"), Some("ar-metal")).unwrap();
        assert_eq!(v.basis, Basis::Rym);
        assert_eq!(v.genres, vector(&[("deep-house", 1.0)]));
        // No release genres on RYM: the artist's RYM genres lead; merged genres refine them at
        // half weight, only within the same family (metal, not electronic).
        let v = l.resolve(Some("t"), Some("al-plain"), Some("ar-metal")).unwrap();
        assert_eq!(v.basis, Basis::ArtistRym);
        assert_eq!(v.genres["death-metal"], 1.0);
        assert_eq!(v.genres["tech-death"], 0.4);
        assert_eq!(v.genres["metal"], 0.15);
        assert!(!v.genres.contains_key("electronic"));
        let v = l.resolve(Some("t"), Some("al-plain"), Some("ar-plain")).unwrap();
        assert_eq!(v.basis, Basis::Merged);
        let v = l.resolve(None, None, Some("ar-plain")).unwrap();
        assert_eq!((v.basis, v.genres.contains_key("rock")), (Basis::Merged, true));
        assert!(l.resolve(Some("t"), Some("missing"), None).is_none());
    }

    #[test]
    fn fit_uses_strongest_seed_genre() {
        let req: HashMap<String, u32> = [("edm".to_string(), 0), ("house".to_string(), 1), ("deep-house".to_string(), 2)].into();
        let (f, g) = fit(&vector(&[("deep-house", 1.0), ("metal", 1.0)]), &req).unwrap();
        assert_eq!(g, "deep-house");
        assert!((f - 0.81).abs() < 1e-5);
        assert!(fit(&vector(&[("metal", 1.0)]), &req).is_none());
        let (f, _) = fit(&vector(&[("edm", 0.3), ("metal", 1.0)]), &req).unwrap();
        assert!((f - 0.3).abs() < 1e-5);
    }
}
