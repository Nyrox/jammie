//! Genre mixes against a real (temp) database: precise genres beat crowd tags, and mixes pick
//! specific genres.

use jammie_api::*;
use jammie_core::db::Db;
use jammie_core::time;
use rusqlite::{Connection, params};

use super::{mixes, radio};
use crate::library::genres;

fn artist(c: &Connection, id: &str) {
    c.execute(
        "INSERT INTO artists (id, name, name_fold, sort_name, sort_key, created_at, updated_at) VALUES (?1, ?1, ?1, ?1, ?1, 0, 0)",
        [id],
    )
    .unwrap();
}

/// An album of `n` tracks by `artist`, each played `plays` times over the last days.
fn album(c: &Connection, id: &str, artist: &str, n: usize, plays: usize) {
    let now = time::now_ms();
    c.execute(
        "INSERT INTO albums (id, title, title_fold, sort_key, artist_credit, added_at, created_at, updated_at) VALUES (?1, ?1, ?1, ?1, ?2, ?3, 0, 0)",
        params![id, artist, now - 400 * time::DAY],
    )
    .unwrap();
    c.execute("INSERT INTO album_artists (album_id, artist_id) VALUES (?1, ?2)", [id, artist]).unwrap();
    for i in 0..n {
        let t = format!("{id}-t{i}");
        c.execute(
            "INSERT INTO tracks (id, album_id, title, title_fold, sort_key, artist_credit, song_group, added_at, created_at, updated_at)
             VALUES (?1, ?2, ?1, ?1, ?1, ?3, ?1, ?4, 0, 0)",
            params![t, id, artist, now - 400 * time::DAY],
        )
        .unwrap();
        c.execute("INSERT INTO track_artists (track_id, artist_id) VALUES (?1, ?2)", [&t, artist]).unwrap();
        for p in 0..plays {
            c.execute(
                "INSERT INTO plays (id, track_id, song_group, album_id, started_at, ms_played, completed) VALUES (?1, ?2, ?2, ?3, ?4, 1000, 1)",
                params![format!("{t}-p{p}"), t, id, now - (2 + p as i64) * time::DAY],
            )
            .unwrap();
        }
    }
}

fn genre(c: &Connection, et: &str, id: &str, source: &str, items: &[(&str, f32, bool)]) {
    let items: Vec<(String, f32, bool)> = items.iter().map(|(g, w, p)| (g.to_string(), *w, *p)).collect();
    genres::set_source(c, et, id, source, &items, true).unwrap();
}

/// A house DJ and a death metal band whose albums carry crowd "EDM" tags.
async fn library() -> (tempfile::TempDir, Db) {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("jammie.db"), 2).await.unwrap();
    db.write(|c| {
        genres::seed_builtin(c)?;
        artist(c, "dj");
        artist(c, "band");
        // RYM release genres.
        album(c, "deep", "dj", 30, 4);
        genre(c, "album", "deep", "rym", &[("Deep House", 1.0, true)]);
        genre(c, "album", "deep", "musicbrainz", &[("Electronic", 1.0, false)]);
        // No RYM release page: the artist's RYM genres lead.
        album(c, "edm", "dj", 30, 0);
        genre(c, "album", "edm", "musicbrainz", &[("EDM", 1.0, false)]);
        genre(c, "artist", "dj", "rym", &[("House", 1.0, true), ("EDM", 0.8, false)]);
        // Metal with a strong-enough crowd EDM tag to survive the merged genres.
        album(c, "metal1", "band", 30, 2);
        genre(c, "album", "metal1", "rym", &[("Death Metal", 1.0, true)]);
        genre(c, "album", "metal1", "lastfm", &[("EDM", 1.0, false)]);
        album(c, "metal2", "band", 30, 0);
        genre(c, "album", "metal2", "musicbrainz", &[("Death Metal", 1.0, false)]);
        genre(c, "album", "metal2", "lastfm", &[("EDM", 1.0, false)]);
        genre(c, "artist", "band", "rym", &[("Death Metal", 1.0, true)]);
        Ok(())
    })
    .await
    .unwrap();
    (dir, db)
}

#[tokio::test]
async fn genre_radio_ignores_crowd_tags_on_other_genres() {
    let (_dir, db) = library().await;
    // The merged genres do put EDM on both metal albums: the old engine let them in.
    let merged: i64 = db
        .read(|c| Ok(c.query_row("SELECT COUNT(*) FROM effective_genres WHERE genre_id = 'edm' AND entity_id IN ('metal1', 'metal2')", [], |r| r.get(0))?))
        .await
        .unwrap();
    assert_eq!(merged, 2);

    let req = RadioRequest { seeds: vec![Seed { kind: SeedKind::Genre, id: "edm".into() }], size: Some(50), random_seed: Some(7), ..Default::default() };
    let r = db.read(move |c| radio::local(c, &req)).await.unwrap();
    assert_eq!(r.weights.genre, 2.0, "genre seeds default to the Genre preset");
    let ids: Vec<String> = r.tracks.iter().filter_map(|t| t.track.as_ref().map(|t| t.id.clone())).collect();
    assert!(!ids.is_empty());
    assert!(ids.iter().all(|t| t.starts_with("edm-")), "only the EDM album fits: {ids:?}");
    let reason = &r.tracks[0].reasons.iter().find(|x| x.feature == "genre").unwrap().label;
    assert!(reason.contains("EDM"), "{reason}");
    // 30 deep house + 60 metal tracks: none of them carry EDM firmly.
    let off: i32 = r.filtered.iter().filter(|f| f.reason == "outside the seed genre" || f.reason == "seed genre is only a minor genre").map(|f| f.count).sum();
    assert_eq!(off, 90, "{:?}", r.filtered);
}

#[tokio::test]
async fn mixes_pick_specific_genres() {
    let (_dir, db) = library().await;
    let mixes = db.read(mixes::list).await.unwrap();
    let genre_mixes: Vec<&str> = mixes.iter().filter(|m| m.id.starts_with("genre:")).map(|m| m.title.as_str()).collect();
    // Deep House (most played, from RYM) instead of House or Electronic; Death Metal instead of
    // Metal; never both a genre and its parent.
    assert_eq!(genre_mixes.first(), Some(&"Deep House mix"), "{genre_mixes:?}");
    assert!(genre_mixes.contains(&"Death Metal mix"), "{genre_mixes:?}");
    for umbrella in ["Electronic mix", "Metal mix", "House mix"] {
        assert!(!genre_mixes.contains(&umbrella), "{genre_mixes:?}");
    }
    let deep = mixes.iter().find(|m| m.title == "Deep House mix").unwrap();
    assert_eq!(deep.request.preset, Some(RadioPreset::Genre));
}

#[tokio::test]
async fn artist_radio_leaves_out_other_genres() {
    let (_dir, db) = library().await;
    // The metal albums are candidates (their merged genres include EDM), but their precise
    // genres share nothing with the DJ's.
    let req = RadioRequest { seeds: vec![Seed { kind: SeedKind::Artist, id: "dj".into() }], size: Some(100), random_seed: Some(3), ..Default::default() };
    let r = db.read(move |c| radio::local(c, &req)).await.unwrap();
    let ids: Vec<String> = r.tracks.iter().filter_map(|t| t.track.as_ref().map(|t| t.id.clone())).collect();
    assert!(!ids.is_empty());
    assert!(ids.iter().all(|t| !t.starts_with("metal")), "{ids:?}");
    assert!(r.filtered.iter().any(|f| f.reason == "different genre from the seeds"), "{:?}", r.filtered);
}

#[tokio::test]
async fn excluded_tracks_also_exclude_their_other_versions() {
    let (_dir, db) = library().await;
    // edm-t1 is another version (same song group) of edm-t0.
    db.write(|c| Ok(c.execute("UPDATE tracks SET song_group = 'edm-t0' WHERE id = 'edm-t1'", [])?)).await.unwrap();
    let req = RadioRequest {
        seeds: vec![Seed { kind: SeedKind::Genre, id: "edm".into() }],
        size: Some(50),
        random_seed: Some(7),
        exclude_track_ids: vec!["edm-t0".into(), "edm-t2".into()],
        ..Default::default()
    };
    let r = db.read(move |c| radio::local(c, &req)).await.unwrap();
    let ids: Vec<String> = r.tracks.iter().filter_map(|t| t.track.as_ref().map(|t| t.id.clone())).collect();
    assert!(!ids.is_empty());
    for gone in ["edm-t0", "edm-t1", "edm-t2"] {
        assert!(!ids.iter().any(|t| t == gone), "{gone} in {ids:?}");
    }
    assert!(r.filtered.iter().any(|f| f.reason == "another version of a queued track" && f.count == 1), "{:?}", r.filtered);
}

#[test]
fn discovery_share_and_spread() {
    use super::radio::discovery_share;
    let req = |d: Option<f32>, r: Option<bool>| RadioRequest { discovery: d, include_remote: r, ..Default::default() };
    assert_eq!(discovery_share(&req(None, None)), 0.0);
    assert!((discovery_share(&req(None, Some(true))) - 1.0 / 6.0).abs() < 1e-6);
    assert_eq!(discovery_share(&req(Some(0.9), Some(false))), 0.9);
    assert_eq!(discovery_share(&req(Some(1.5), Some(false))), 1.0, "clamped");
    assert_eq!(discovery_share(&req(Some(0.0), Some(true))), 0.0, "discovery overrides include_remote");

    let lib = |i: usize| RadioTrack { track: None, remote: None, score: i as f32, reasons: vec![] };
    let rem = |i: usize| RadioTrack { track: None, remote: None, score: -(i as f32) - 1.0, reasons: vec![] };
    let out = super::spread((0..10).map(lib).collect(), (0..3).map(rem).collect(), 10);
    assert_eq!(out.len(), 10, "same length");
    let remote_at: Vec<usize> = out.iter().enumerate().filter(|(_, t)| t.score < 0.0).map(|(i, _)| i).collect();
    assert_eq!(remote_at.len(), 3);
    assert!(remote_at.windows(2).all(|w| w[1] - w[0] >= 2), "spread out: {remote_at:?}");
    let kept: Vec<f32> = out.iter().filter(|t| t.score >= 0.0).map(|t| t.score).collect();
    assert_eq!(kept, vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0], "best library tracks kept, in order");
}
