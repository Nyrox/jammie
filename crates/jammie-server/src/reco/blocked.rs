//! "Don't recommend this again": artists and songs left out of every recommendation (Discover,
//! recommended artists, radio's music you don't have). Releases use their own `dismissed` flag.

use std::collections::HashSet;

use jammie_api::RemoteTrack;
use jammie_core::{Result, text, time};
use rusqlite::{Connection, params};

fn artist_key(name: &str) -> String {
    text::compact_artist_key(name)
}

fn track_key(artist: &str, title: &str) -> String {
    format!("{}\u{1}{}", artist_key(artist), text::match_key(&text::clean_title(title)))
}

/// What not to recommend.
#[derive(Debug, Default)]
pub struct Blocked {
    artists: HashSet<String>,
    tracks: HashSet<String>,
}

impl Blocked {
    pub fn load(c: &Connection) -> Result<Blocked> {
        let mut b = Blocked::default();
        let mut st = c.prepare("SELECT kind, key FROM reco_blocked")?;
        for r in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (kind, key) = r?;
            if kind == "artist" { b.artists.insert(key) } else { b.tracks.insert(key) };
        }
        Ok(b)
    }

    /// An artist credit naming a blocked artist ("A & B" with A blocked counts).
    pub fn artist(&self, credit: &str) -> bool {
        let k = artist_key(credit);
        !k.is_empty() && self.artists.iter().any(|a| *a == k || (a.chars().count() >= 3 && k.contains(a.as_str())))
    }

    pub fn track(&self, t: &RemoteTrack) -> bool {
        self.artist(&t.artist) || self.tracks.contains(&track_key(&t.artist, &t.title))
    }
}

/// Block (or with `undo`, unblock) an artist, or one of its songs when `title` is given.
pub fn set(c: &Connection, artist: &str, title: Option<&str>, undo: bool) -> Result<()> {
    let (kind, key, label) = match title.map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => ("track", track_key(artist, t), format!("{artist} – {t}")),
        None => ("artist", artist_key(artist), artist.trim().to_string()),
    };
    if key.is_empty() {
        return Err(jammie_core::Error::invalid("artist is required"));
    }
    if undo {
        c.execute("DELETE FROM reco_blocked WHERE kind = ?1 AND key = ?2", params![kind, key])?;
    } else {
        c.execute(
            "INSERT OR IGNORE INTO reco_blocked (kind, key, label, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![kind, key, label, time::now_ms()],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(artist: &str, title: &str) -> RemoteTrack {
        serde_json::from_value(serde_json::json!({
            "provider": "youtube", "id": "x", "url": "", "title": title, "artist": artist, "artists": [artist],
            "album": null, "album_id": null, "duration_ms": null, "artwork_url": null, "isrc": null,
            "track_number": null, "disc_number": null, "year": null, "streamable": true, "library_track_id": null
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn blocks_songs_and_artists_until_undone() {
        let dir = tempfile::tempdir().unwrap();
        let s = crate::app::build_state(crate::api::metadata::tests::config(dir.path())).await.expect("state");
        let check = |s: &crate::state::AppState| {
            let db = s.db.clone();
            async move {
                let b = db.read(Blocked::load).await.unwrap();
                (
                    b.track(&song("Kim Petras", "Coconuts (Official Video)")),
                    b.track(&song("Kim Petras", "Heart to Break")),
                    b.track(&song("Purity Filter", "Chrysalis")),
                    b.track(&song("purity://filter & A. G. Cook", "Other")),
                )
            }
        };
        s.db.write(|c| set(c, "Kim Petras", Some("Coconuts"), false)).await.unwrap();
        assert_eq!(check(&s).await, (true, false, false, false), "one song");
        s.db.write(|c| set(c, "purity://filter", None, false)).await.unwrap();
        assert_eq!(check(&s).await, (true, false, true, true), "the artist, in any spelling or credit");
        s.db.write(|c| set(c, "purity://filter", None, true)).await.unwrap();
        s.db.write(|c| set(c, "Kim Petras", Some("Coconuts"), true)).await.unwrap();
        assert_eq!(check(&s).await, (false, false, false, false), "undone");
        assert!(s.db.write(|c| set(c, "  ", None, false)).await.is_err());
    }
}
