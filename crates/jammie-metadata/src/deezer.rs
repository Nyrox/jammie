//! Deezer public API (no key) — used for artist images and fallback album covers.

use std::time::Duration;

use jammie_core::cache::ProviderCache;
use jammie_core::http::Http;
use jammie_core::{Error, Result, text};
use serde::{Deserialize, Serialize};

const TTL: Duration = Duration::from_secs(30 * 24 * 3600);

#[derive(Deserialize, Default)]
#[serde(default)]
struct Envelope<T> {
    data: Vec<T>,
    error: Option<DeezerError>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct DeezerError {
    code: i64,
    message: String,
}

#[derive(Deserialize, Serialize, Default, Clone, Debug)]
#[serde(default)]
pub struct DzArtist {
    pub id: i64,
    pub name: String,
    pub picture_xl: Option<String>,
    pub picture_big: Option<String>,
    pub nb_fan: i64,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub struct DzAlbum {
    pub id: i64,
    pub title: String,
    pub cover_xl: Option<String>,
    pub cover_big: Option<String>,
    pub artist: DzAlbumArtist,
}

#[derive(Deserialize, Serialize, Default, Clone, Debug)]
#[serde(default)]
pub struct DzAlbumArtist {
    pub name: String,
}

/// A track from `artist/{id}/top`.
#[derive(Deserialize, Serialize, Default, Clone, Debug)]
#[serde(default)]
pub struct DzTrack {
    pub id: i64,
    pub title: String,
    /// Seconds.
    pub duration: i64,
    /// Deezer's popularity rank (higher = more played).
    pub rank: i64,
    pub artist: DzAlbumArtist,
}

fn check<T>(env: Envelope<T>) -> Result<Vec<T>> {
    if let Some(e) = env.error {
        return Err(match e.code {
            4 => Error::RateLimited("deezer".into()),
            _ => Error::upstream("deezer", format!("{} ({})", e.message, e.code)),
        });
    }
    Ok(env.data)
}

/// Deezer serves a generic silhouette when an artist has no picture: its path has an empty hash.
fn is_placeholder(url: &str) -> bool {
    url.contains("/images/artist//") || url.contains("/images/cover//")
}

/// Pick the best artist image: name must match closely; most fans wins.
pub fn pick_artist_image(name: &str, artists: &[DzArtist]) -> Option<String> {
    artists
        .iter()
        .filter(|a| text::artist_similarity(name, &a.name) >= 0.92)
        .max_by_key(|a| a.nb_fan)
        .and_then(|a| a.picture_xl.clone().or_else(|| a.picture_big.clone()))
        .filter(|u| !is_placeholder(u))
}

pub fn pick_album_cover(artist: &str, album: &str, albums: &[DzAlbum]) -> Option<String> {
    albums
        .iter()
        .map(|a| (a, text::title_similarity(album, &a.title) * 0.6 + text::artist_similarity(artist, &a.artist.name) * 0.4))
        .filter(|(_, s)| *s >= 0.85)
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        .and_then(|(a, _)| a.cover_xl.clone().or_else(|| a.cover_big.clone()))
        .filter(|u| !is_placeholder(u))
}

#[derive(Clone)]
pub struct Deezer {
    http: Http,
    cache: ProviderCache,
}

impl Deezer {
    pub fn new(client: reqwest::Client, cache: ProviderCache) -> Self {
        Self { http: Http::new(client, "deezer"), cache }
    }

    pub async fn artist_image(&self, name: &str) -> Result<Option<String>> {
        let key = format!("deezer:artist-image:{}", text::fold(name));
        self.cache
            .get_or_fetch(&key, Some(TTL), || async {
                let env: Envelope<DzArtist> = self
                    .http
                    .json(|| self.http.client.get("https://api.deezer.com/search/artist").query(&[("q", name), ("limit", "10")]))
                    .await?;
                Ok(pick_artist_image(name, &check(env)?))
            })
            .await
    }

    /// The Deezer artist with this name (the most followed of the exact matches).
    pub async fn find_artist(&self, name: &str) -> Result<Option<DzArtist>> {
        let key = format!("deezer:artist:{}", text::fold(name));
        self.cache
            .get_or_fetch(&key, Some(TTL), || async {
                let env: Envelope<DzArtist> = self
                    .http
                    .json(|| self.http.client.get("https://api.deezer.com/search/artist").query(&[("q", name), ("limit", "10")]))
                    .await?;
                Ok(check(env)?.into_iter().filter(|a| text::artist_similarity(name, &a.name) >= 0.92).max_by_key(|a| a.nb_fan))
            })
            .await
    }

    /// Artists Deezer relates to this one, most related first (keyless, with pictures).
    pub async fn related_artists(&self, name: &str) -> Result<Vec<DzArtist>> {
        let Some(a) = self.find_artist(name).await? else { return Ok(vec![]) };
        let key = format!("deezer:related:{}", a.id);
        self.cache
            .get_or_fetch(&key, Some(TTL), || async {
                let env: Envelope<DzArtist> =
                    self.http.json(|| self.http.client.get(format!("https://api.deezer.com/artist/{}/related", a.id)).query(&[("limit", "50")])).await?;
                check(env)
            })
            .await
    }

    /// Deezer's radio for an artist: songs by it and similar artists, in Deezer's order.
    pub async fn artist_radio(&self, name: &str) -> Result<Vec<DzTrack>> {
        let Some(a) = self.find_artist(name).await? else { return Ok(vec![]) };
        let key = format!("deezer:radio:{}", a.id);
        self.cache
            .get_or_fetch(&key, Some(Duration::from_secs(7 * 24 * 3600)), || async {
                let env: Envelope<DzTrack> =
                    self.http.json(|| self.http.client.get(format!("https://api.deezer.com/artist/{}/radio", a.id)).query(&[("limit", "50")])).await?;
                check(env)
            })
            .await
    }

    /// An artist's most played tracks on Deezer, with a popularity rank.
    pub async fn top_tracks(&self, name: &str, limit: usize) -> Result<Vec<DzTrack>> {
        let Some(a) = self.find_artist(name).await? else { return Ok(vec![]) };
        let key = format!("deezer:top:{}|{limit}", a.id);
        let limit_s = limit.to_string();
        self.cache
            .get_or_fetch(&key, Some(Duration::from_secs(7 * 24 * 3600)), || async {
                let env: Envelope<DzTrack> =
                    self.http.json(|| self.http.client.get(format!("https://api.deezer.com/artist/{}/top", a.id)).query(&[("limit", limit_s.as_str())])).await?;
                check(env)
            })
            .await
    }

    pub async fn album_cover(&self, artist: &str, album: &str) -> Result<Option<String>> {
        let key = format!("deezer:album-cover:{}|{}", text::fold(artist), text::fold(album));
        self.cache
            .get_or_fetch(&key, Some(TTL), || async {
                let q = format!("artist:\"{}\" album:\"{}\"", artist.replace('"', " "), text::clean_title(album).replace('"', " "));
                let env: Envelope<DzAlbum> = self
                    .http
                    .json(|| self.http.client.get("https://api.deezer.com/search/album").query(&[("q", q.as_str()), ("limit", "10")]))
                    .await?;
                Ok(pick_album_cover(artist, album, &check(env)?))
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_artist_image() {
        let env: Envelope<DzArtist> = serde_json::from_str(include_str!("../tests/fixtures/deezer_artist_search.json")).unwrap();
        let artists = check(env).unwrap();
        let img = pick_artist_image("Sigur Rós", &artists).unwrap();
        assert!(img.contains("183b360fc18532949fb9ec16b2bee57c"));
        // Transliterated input still matches.
        assert!(pick_artist_image("Sigur Ros", &artists).is_some());
        assert!(pick_artist_image("Nobody Here", &artists).is_none());
    }

    #[test]
    fn picks_album_cover() {
        let env: Envelope<DzAlbum> = serde_json::from_str(include_str!("../tests/fixtures/deezer_album_search.json")).unwrap();
        let albums = check(env).unwrap();
        assert!(pick_album_cover("My Bloody Valentine", "Loveless", &albums).is_some());
    }

    #[test]
    fn detects_errors_and_placeholders() {
        let env: Envelope<DzArtist> = serde_json::from_str(r#"{"error":{"type":"Exception","message":"Quota limit exceeded","code":4}}"#).unwrap();
        assert!(matches!(check(env), Err(Error::RateLimited(_))));
        let a = DzArtist { name: "X".into(), picture_xl: Some("https://e-cdns-images.dzcdn.net/images/artist//1000x1000-000000-80-0-0.jpg".into()), ..Default::default() };
        assert!(pick_artist_image("X", &[a]).is_none());
    }
}
