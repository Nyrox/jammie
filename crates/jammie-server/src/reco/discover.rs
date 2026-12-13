//! Discover: music by your artists that you don't have, and music new to you.

use jammie_api::*;
use jammie_core::Result;
use rusqlite::{Connection, params};

use crate::library::summary::parse_album_type;

/// Releases by library artists the library doesn't have (from the background-refreshed
/// discographies), dismissed ones left out. Interleaved across artists: each artist's albums
/// and EPs before its singles and the rest, newest first; rounds go most-played artist first.
pub fn missing_releases(c: &Connection, limit: usize) -> Result<MissingReleases> {
    let mut st = c.prepare(
        "WITH affinity AS (
           SELECT ta.artist_id, SUM(COALESCE(ts.play_count, 0) + COALESCE(ts.imported_plays, 0)) + 20 * COUNT(t.loved_at) + COUNT(*) AS w
           FROM track_artists ta JOIN tracks t ON t.id = ta.track_id LEFT JOIN track_stats ts ON ts.track_id = ta.track_id
           GROUP BY ta.artist_id
         ),
         missing AS (
           SELECT ra.*, a.name AS artist_name, COALESCE(f.w, 0) AS w,
                  ROW_NUMBER() OVER (PARTITION BY ra.artist_id ORDER BY
                    CASE ra.album_type WHEN 'album' THEN 0 WHEN 'ep' THEN 1 ELSE 2 END, ra.year IS NULL, ra.year DESC, ra.release_date DESC) AS rn
           FROM remote_albums ra JOIN artists a ON a.id = ra.artist_id LEFT JOIN affinity f ON f.artist_id = ra.artist_id
           WHERE ra.library_album_id IS NULL AND ra.dismissed = 0
             AND (ra.mb_release_group_id IS NULL OR NOT EXISTS (SELECT 1 FROM albums al WHERE al.mb_release_group_id = ra.mb_release_group_id))
         )
         SELECT id, title, album_type, secondary_types, release_date, year, mb_release_group_id, cover_url, track_count, sources,
                artist_id, artist_name
         FROM missing ORDER BY rn, w DESC, artist_name LIMIT ?1",
    )?;
    let releases = st
        .query_map(params![limit as i64], |r| {
            let atype: Option<String> = r.get(2)?;
            let secondary: String = r.get(3)?;
            let sources: String = r.get(9)?;
            Ok(MissingRelease {
                artist: ArtistRef { id: Some(r.get(10)?), name: r.get(11)? },
                entry: DiscographyEntry {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    album_type: atype.as_deref().map(parse_album_type),
                    secondary_types: serde_json::from_str(&secondary).unwrap_or_default(),
                    year: r.get(5)?,
                    release_date: r.get(4)?,
                    cover_url: r.get(7)?,
                    mb_release_group_id: r.get(6)?,
                    track_count: r.get(8)?,
                    library_album: None,
                    sources: serde_json::from_str(&sources).unwrap_or_default(),
                    dismissed: false,
                },
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let (checked, total): (i64, i64) = c.query_row(
        "SELECT COUNT(a.discography_refreshed_at), COUNT(*) FROM artists a
         WHERE EXISTS (SELECT 1 FROM album_artists aa WHERE aa.artist_id = a.id AND aa.role = 'main')",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(MissingReleases { releases, artists_checked: checked as i32, artists_total: total as i32 })
}

#[cfg(test)]
mod tests {
    use jammie_core::{ids, time};
    use rusqlite::params;

    #[tokio::test]
    async fn missing_releases_interleave_artists_and_skip_owned_or_dismissed() {
        let dir = tempfile::tempdir().unwrap();
        let s = crate::app::build_state(crate::api::metadata::tests::config(dir.path())).await.expect("state");
        let res = s
            .db
            .write(|c| {
                let now = time::now_ms();
                let mut artists = vec![];
                for (name, plays) in [("Loved", 50), ("Rare", 1)] {
                    let (ar, al, t) = (ids::new_id(), ids::new_id(), ids::new_id());
                    c.execute("INSERT INTO artists (id, name, name_fold, sort_name, sort_key, created_at, updated_at) VALUES (?1, ?2, ?2, ?2, ?2, ?3, ?3)", params![ar, name, now])?;
                    c.execute("INSERT INTO albums (id, title, title_fold, sort_key, artist_credit, mb_release_group_id, added_at, created_at, updated_at) VALUES (?1, 'Owned', 'owned', 'owned', ?2, ?3, ?4, ?4, ?4)", params![al, name, format!("rg-owned-{name}"), now])?;
                    c.execute("INSERT INTO album_artists (album_id, artist_id) VALUES (?1, ?2)", params![al, ar])?;
                    c.execute("INSERT INTO tracks (id, album_id, title, title_fold, sort_key, artist_credit, song_group, added_at, created_at, updated_at) VALUES (?1, ?2, 't', 't', 't', ?3, ?1, ?4, ?4, ?4)", params![t, al, name, now])?;
                    c.execute("INSERT INTO track_artists (track_id, artist_id) VALUES (?1, ?2)", params![t, ar])?;
                    c.execute("INSERT INTO track_stats (track_id, play_count) VALUES (?1, ?2)", params![t, plays])?;
                    c.execute("UPDATE artists SET discography_refreshed_at = ?2 WHERE id = ?1 AND name = 'Loved'", params![ar, now])?;
                    artists.push(ar);
                }
                let entry = |artist: &str, title: &str, kind: &str, year: i32, rg: &str, dismissed: i64| -> rusqlite::Result<usize> {
                    c.execute(
                        "INSERT INTO remote_albums (id, artist_id, title, album_type, year, mb_release_group_id, dismissed, refreshed_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0)",
                        params![ids::new_id(), artist, title, kind, year, rg, dismissed],
                    )
                };
                entry(&artists[0], "Loved single", "single", 2024, "rg1", 0)?;
                entry(&artists[0], "Loved album", "album", 2020, "rg2", 0)?;
                entry(&artists[0], "Loved owned", "album", 2019, "rg-owned-Loved", 0)?;
                entry(&artists[0], "Loved dismissed", "album", 2025, "rg3", 1)?;
                entry(&artists[1], "Rare album", "album", 2010, "rg4", 0)?;
                Ok(super::missing_releases(c, 10)?)
            })
            .await
            .unwrap();
        let titles: Vec<&str> = res.releases.iter().map(|r| r.entry.title.as_str()).collect();
        assert_eq!(titles, vec!["Loved album", "Rare album", "Loved single"]);
        assert_eq!(res.releases[0].artist.name, "Loved");
        assert_eq!((res.artists_checked, res.artists_total), (1, 2));
    }
}
