//! LRCLIB (no key): community lyrics, line-synced (LRC) and sometimes word-synced.

use std::time::Duration;

use jammie_core::Result;
use jammie_core::cache::ProviderCache;
use jammie_core::http::Http;
use jammie_core::text;
use serde::{Deserialize, Serialize};

const TTL: Duration = Duration::from_secs(30 * 24 * 3600);
/// Songs without lyrics are looked up again after this long.
const MISS_TTL: Duration = Duration::from_secs(3 * 24 * 3600);

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LrcRecord {
    pub id: i64,
    pub track_name: String,
    pub artist_name: String,
    pub album_name: Option<String>,
    /// Seconds.
    pub duration: Option<f64>,
    pub instrumental: bool,
    pub plain_lyrics: Option<String>,
    /// LRC, possibly with `<mm:ss.xx>` word timings.
    pub synced_lyrics: Option<String>,
}

#[derive(Clone)]
pub struct LrcLib {
    http: Http,
    cache: ProviderCache,
}

impl LrcLib {
    pub fn new(client: reqwest::Client, cache: ProviderCache) -> Self {
        Self { http: Http::new(client, "lrclib"), cache }
    }

    /// Lyrics for a song: the exact match (title, artist, album, duration), else the best search
    /// hit by that artist with a close duration (synced preferred).
    pub async fn find(&self, title: &str, artist: &str, album: Option<&str>, duration_ms: Option<i64>) -> Result<Option<LrcRecord>> {
        let key = format!("lrclib:{}|{}|{}|{}", text::fold(artist), text::fold(title), text::fold(album.unwrap_or("")), duration_ms.unwrap_or(0) / 2000);
        if let Some(hit) = self.cache.get::<Option<LrcRecord>>(&key).await {
            return Ok(hit);
        }
        let found = self.lookup(title, artist, album, duration_ms).await?;
        self.cache.put(&key, &found, Some(if found.is_some() { TTL } else { MISS_TTL })).await;
        Ok(found)
    }

    async fn lookup(&self, title: &str, artist: &str, album: Option<&str>, duration_ms: Option<i64>) -> Result<Option<LrcRecord>> {
        if let Some(d) = duration_ms.filter(|d| *d > 0) {
            let secs = (d / 1000).to_string();
            let mut q: Vec<(&str, &str)> = vec![("track_name", title), ("artist_name", artist), ("duration", &secs)];
            if let Some(a) = album.filter(|a| !a.is_empty()) {
                q.push(("album_name", a));
            }
            if let Ok(r) = self.http.json::<LrcRecord>(|| self.http.client.get("https://lrclib.net/api/get").query(&q)).await
                && (r.synced_lyrics.is_some() || r.plain_lyrics.is_some() || r.instrumental)
            {
                return Ok(Some(r));
            }
        }
        let list: Vec<LrcRecord> = self
            .http
            .json(|| self.http.client.get("https://lrclib.net/api/search").query(&[("track_name", title), ("artist_name", artist)]))
            .await
            .unwrap_or_default();
        let close = |r: &LrcRecord| match (duration_ms, r.duration) {
            (Some(d), Some(rd)) if d > 0 => ((d as f64 / 1000.0) - rd).abs() <= 3.0,
            _ => true,
        };
        let by_artist = |r: &LrcRecord| text::artist_similarity(artist, &r.artist_name) >= 0.8 && text::title_similarity(title, &r.track_name) >= 0.8;
        let mut hits: Vec<LrcRecord> = list.into_iter().filter(|r| by_artist(r) && close(r) && (r.synced_lyrics.is_some() || r.plain_lyrics.is_some())).collect();
        // Synced first.
        hits.sort_by_key(|r| r.synced_lyrics.is_none());
        Ok(hits.into_iter().next())
    }
}
