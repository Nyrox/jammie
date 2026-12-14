//! Last.fm API: artist info/bio, similar artists/tracks, tags, plus the authenticated flows
//! (web auth → session key, scrobbling, now playing, love/unlove, loved tracks).
//!
//! Last.fm quirks handled here: numbers arrive as strings, single results arrive as an object
//! instead of a one-element array, and errors are JSON bodies (sometimes with HTTP 200).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use jammie_core::cache::ProviderCache;
use jammie_core::http::Http;
use jammie_core::throttle::Throttle;
use jammie_core::{Error, Result, text};
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};

const API: &str = "https://ws.audioscrobbler.com/2.0/";
const INFO_TTL: Duration = Duration::from_secs(7 * 24 * 3600);

/// Last.fm asks for ≤ 5 req/s averaged; stay well under.
static THROTTLE: Lazy<Arc<Throttle>> = Lazy::new(|| Arc::new(Throttle::new(Duration::from_millis(250))));

// ---------------------------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LfmArtistInfo {
    pub name: String,
    pub mbid: Option<String>,
    pub url: Option<String>,
    /// Short bio (HTML links stripped, "Read more" suffix removed).
    pub bio_summary: Option<String>,
    /// Full bio.
    pub bio: Option<String>,
    pub listeners: Option<i64>,
    pub playcount: Option<i64>,
    /// (tag, weight 0–100)
    pub tags: Vec<(String, u32)>,
    pub similar: Vec<LfmSimilar>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LfmSimilar {
    pub name: String,
    pub mbid: Option<String>,
    /// 0..1
    pub score: f32,
    pub url: Option<String>,
}

/// An album from `artist.gettopalbums`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LfmAlbum {
    pub name: String,
    pub mbid: Option<String>,
    pub playcount: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LfmTrack {
    pub name: String,
    pub artist: String,
    pub artist_mbid: Option<String>,
    pub mbid: Option<String>,
    pub playcount: Option<i64>,
    pub listeners: Option<i64>,
    pub url: Option<String>,
    pub duration_ms: Option<i64>,
    /// Similarity 0..1 for `similar_tracks`, rank-derived otherwise.
    pub score: f32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LfmSession {
    pub name: String,
    pub key: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Scrobble {
    pub artist: String,
    pub track: String,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    /// Unix seconds when the track *started* playing.
    pub timestamp_secs: i64,
    pub duration_secs: Option<i64>,
    pub track_number: Option<i32>,
    pub mbid: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LfmLoved {
    pub artist: String,
    pub title: String,
    pub mbid: Option<String>,
    pub loved_at_ms: Option<i64>,
}

// ---------------------------------------------------------------------------------------------
// Raw shapes
// ---------------------------------------------------------------------------------------------

mod raw {
    use serde::Deserialize;

    use crate::de::{num, one_or_many, opt_num, opt_string};

    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct ErrorBody {
        #[serde(deserialize_with = "opt_num")]
        pub error: Option<f64>,
        pub message: Option<String>,
    }

    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct ArtistInfoResp {
        pub artist: Option<ArtistInfo>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct ArtistInfo {
        pub name: String,
        #[serde(deserialize_with = "opt_string")]
        pub mbid: Option<String>,
        #[serde(deserialize_with = "opt_string")]
        pub url: Option<String>,
        pub stats: Option<Stats>,
        pub similar: Option<SimilarList>,
        pub tags: Option<TagList>,
        pub bio: Option<Bio>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Stats {
        #[serde(deserialize_with = "opt_num")]
        pub listeners: Option<f64>,
        #[serde(deserialize_with = "opt_num")]
        pub playcount: Option<f64>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct SimilarList {
        #[serde(deserialize_with = "one_or_many")]
        pub artist: Vec<SimilarArtist>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct SimilarArtist {
        pub name: String,
        #[serde(deserialize_with = "opt_string")]
        pub mbid: Option<String>,
        #[serde(rename = "match", deserialize_with = "opt_num")]
        pub score: Option<f64>,
        #[serde(deserialize_with = "opt_string")]
        pub url: Option<String>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct TagList {
        #[serde(deserialize_with = "one_or_many")]
        pub tag: Vec<Tag>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Tag {
        pub name: String,
        #[serde(deserialize_with = "opt_num")]
        pub count: Option<f64>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Bio {
        pub summary: Option<String>,
        pub content: Option<String>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct SimilarArtistsResp {
        pub similarartists: Option<SimilarList>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct TopTagsResp {
        pub toptags: Option<TagList>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct TrackArtist {
        pub name: String,
        #[serde(rename = "#text")]
        pub text: Option<String>,
        #[serde(deserialize_with = "opt_string")]
        pub mbid: Option<String>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Track {
        pub name: String,
        #[serde(deserialize_with = "opt_string")]
        pub mbid: Option<String>,
        #[serde(deserialize_with = "opt_num")]
        pub playcount: Option<f64>,
        #[serde(deserialize_with = "opt_num")]
        pub listeners: Option<f64>,
        #[serde(deserialize_with = "opt_string")]
        pub url: Option<String>,
        #[serde(deserialize_with = "opt_num")]
        pub duration: Option<f64>,
        #[serde(rename = "match", deserialize_with = "opt_num")]
        pub score: Option<f64>,
        pub artist: Option<TrackArtist>,
        pub date: Option<Date>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Date {
        #[serde(deserialize_with = "opt_num")]
        pub uts: Option<f64>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct TrackList {
        #[serde(deserialize_with = "one_or_many")]
        pub track: Vec<Track>,
        #[serde(rename = "@attr")]
        pub attr: Option<Attr>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Attr {
        #[serde(deserialize_with = "num", rename = "totalPages")]
        pub total_pages: f64,
        #[serde(deserialize_with = "num")]
        pub page: f64,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct TopTracksResp {
        pub toptracks: Option<TrackList>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct TopAlbumsResp {
        pub topalbums: Option<AlbumList>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct AlbumList {
        #[serde(deserialize_with = "one_or_many")]
        pub album: Vec<TopAlbum>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct TopAlbum {
        pub name: String,
        #[serde(deserialize_with = "opt_string")]
        pub mbid: Option<String>,
        #[serde(deserialize_with = "opt_num")]
        pub playcount: Option<f64>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct SimilarTracksResp {
        pub similartracks: Option<TrackList>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct TagTracksResp {
        pub tracks: Option<TrackList>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct LovedResp {
        pub lovedtracks: Option<TrackList>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct SessionResp {
        pub session: Option<Session>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Session {
        pub name: String,
        pub key: String,
    }
}

static LINK_RE: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"(?s)<a [^>]*>.*?</a>\.?").unwrap());
static TAG_RE: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"<[^>]+>").unwrap());

/// Strip Last.fm's "Read more on Last.fm" link and any HTML; decode entities.
pub fn clean_bio(s: &str) -> Option<String> {
    let s = LINK_RE.replace_all(s, "");
    let s = TAG_RE.replace_all(&s, "");
    let s = html_escape::decode_html_entities(&s).trim().to_string();
    let s = s.trim_end_matches("User-contributed text is available under the Creative Commons By-SA License; additional terms may apply.").trim();
    if s.is_empty() { None } else { Some(s.to_string()) }
}

fn conv_tags(list: Option<raw::TagList>) -> Vec<(String, u32)> {
    list.map(|l| l.tag)
        .unwrap_or_default()
        .into_iter()
        .filter(|t| !t.name.trim().is_empty())
        .map(|t| (t.name.trim().to_string(), t.count.unwrap_or(0.0).clamp(0.0, 100.0) as u32))
        .collect()
}

fn conv_similar(list: Option<raw::SimilarList>) -> Vec<LfmSimilar> {
    list.map(|l| l.artist)
        .unwrap_or_default()
        .into_iter()
        .filter(|a| !a.name.is_empty())
        .map(|a| LfmSimilar { name: a.name, mbid: a.mbid, score: a.score.unwrap_or(0.0).clamp(0.0, 1.0) as f32, url: a.url })
        .collect()
}

fn conv_tracks(list: Option<raw::TrackList>) -> Vec<LfmTrack> {
    let tracks = list.map(|l| l.track).unwrap_or_default();
    let n = tracks.len().max(1) as f32;
    tracks
        .into_iter()
        .enumerate()
        .filter(|(_, t)| !t.name.is_empty())
        .map(|(i, t)| {
            let artist = t.artist.unwrap_or_default();
            LfmTrack {
                name: t.name,
                artist: if artist.name.is_empty() { artist.text.unwrap_or_default() } else { artist.name },
                artist_mbid: artist.mbid,
                mbid: t.mbid,
                playcount: t.playcount.map(|v| v as i64),
                listeners: t.listeners.map(|v| v as i64),
                url: t.url,
                // track.getSimilar returns seconds; 0 means unknown.
                duration_ms: t.duration.filter(|d| *d > 0.0).map(|d| if d > 10_000.0 { d as i64 } else { (d * 1000.0) as i64 }),
                score: t.score.map(|s| s as f32).unwrap_or(1.0 - i as f32 / n),
            }
        })
        .collect()
}

pub fn parse_artist_info(json: &str) -> Result<LfmArtistInfo> {
    check_error(json)?;
    let r: raw::ArtistInfoResp = crate::de::parse("lastfm", json)?;
    let a = r.artist.ok_or_else(|| Error::not_found("lastfm artist"))?;
    let bio = a.bio.unwrap_or_default();
    Ok(LfmArtistInfo {
        name: a.name,
        mbid: a.mbid,
        url: a.url,
        bio_summary: bio.summary.as_deref().and_then(clean_bio),
        bio: bio.content.as_deref().and_then(clean_bio),
        listeners: a.stats.as_ref().and_then(|s| s.listeners).map(|v| v as i64),
        playcount: a.stats.as_ref().and_then(|s| s.playcount).map(|v| v as i64),
        tags: conv_tags(a.tags),
        similar: conv_similar(a.similar),
    })
}

pub fn parse_similar_artists(json: &str) -> Result<Vec<LfmSimilar>> {
    check_error(json)?;
    let r: raw::SimilarArtistsResp = crate::de::parse("lastfm", json)?;
    Ok(conv_similar(r.similarartists))
}

pub fn parse_top_tags(json: &str) -> Result<Vec<(String, u32)>> {
    check_error(json)?;
    let r: raw::TopTagsResp = crate::de::parse("lastfm", json)?;
    Ok(conv_tags(r.toptags))
}

/// `artist.gettopalbums`, most played first.
pub fn parse_top_albums(json: &str) -> Result<Vec<LfmAlbum>> {
    check_error(json)?;
    let r: raw::TopAlbumsResp = crate::de::parse("lastfm", json)?;
    Ok(r.topalbums
        .unwrap_or_default()
        .album
        .into_iter()
        .filter(|a| !a.name.trim().is_empty() && a.name != "(null)")
        .map(|a| LfmAlbum { name: a.name, mbid: a.mbid, playcount: a.playcount.map(|v| v as i64) })
        .collect())
}

pub fn parse_top_tracks(json: &str) -> Result<Vec<LfmTrack>> {
    check_error(json)?;
    let r: raw::TopTracksResp = crate::de::parse("lastfm", json)?;
    Ok(conv_tracks(r.toptracks))
}

/// One page of `user.gettoptracks`: (tracks with the user's own play counts, total pages).
pub fn parse_user_top_tracks(json: &str) -> Result<(Vec<LfmTrack>, u32)> {
    check_error(json)?;
    let r: raw::TopTracksResp = crate::de::parse("lastfm", json)?;
    let pages = r.toptracks.as_ref().and_then(|l| l.attr.as_ref()).map(|a| a.total_pages as u32).unwrap_or(1);
    Ok((conv_tracks(r.toptracks), pages))
}

pub fn parse_similar_tracks(json: &str) -> Result<Vec<LfmTrack>> {
    check_error(json)?;
    let r: raw::SimilarTracksResp = crate::de::parse("lastfm", json)?;
    Ok(conv_tracks(r.similartracks))
}

/// Returns (loved tracks on this page, total pages).
pub fn parse_loved(json: &str) -> Result<(Vec<LfmLoved>, u32)> {
    check_error(json)?;
    let r: raw::LovedResp = crate::de::parse("lastfm", json)?;
    let list = r.lovedtracks.unwrap_or_default();
    let pages = list.attr.as_ref().map(|a| a.total_pages as u32).unwrap_or(1);
    let loved = list
        .track
        .into_iter()
        .filter(|t| !t.name.is_empty())
        .map(|t| {
            let artist = t.artist.unwrap_or_default();
            LfmLoved {
                artist: if artist.name.is_empty() { artist.text.unwrap_or_default() } else { artist.name },
                title: t.name,
                mbid: t.mbid,
                loved_at_ms: t.date.and_then(|d| d.uts).map(|s| (s * 1000.0) as i64),
            }
        })
        .collect();
    Ok((loved, pages))
}

/// Map a Last.fm error body to our error type. Ok(()) when the body is not an error.
fn check_error(json: &str) -> Result<()> {
    let Ok(e) = serde_json::from_str::<raw::ErrorBody>(json) else { return Ok(()) };
    let Some(code) = e.error else { return Ok(()) };
    let msg = e.message.unwrap_or_default();
    Err(match code as i64 {
        6 | 7 => Error::NotFound(format!("lastfm: {msg}")),
        4 | 9 | 10 | 14 | 15 | 26 => Error::Unauthorized(format!("lastfm: {msg}")),
        29 => Error::RateLimited("lastfm".into()),
        11 | 16 => Error::upstream("lastfm", format!("temporarily unavailable: {msg}")),
        c => Error::upstream("lastfm", format!("error {c}: {msg}")),
    })
}

/// Last.fm request signature: md5 of sorted `name+value` pairs (excluding `format`/`callback`) + secret.
pub fn sign(params: &BTreeMap<String, String>, secret: &str) -> String {
    let mut s = String::new();
    for (k, v) in params {
        if k == "format" || k == "callback" {
            continue;
        }
        s.push_str(k);
        s.push_str(v);
    }
    s.push_str(secret);
    format!("{:x}", md5::compute(s.as_bytes()))
}

// ---------------------------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------------------------

#[derive(Clone)]
pub struct LastFm {
    http: Http,
    cache: ProviderCache,
    api_key: String,
    api_secret: Option<String>,
}

impl LastFm {
    pub fn new(client: reqwest::Client, cache: ProviderCache, api_key: String, api_secret: Option<String>) -> Self {
        Self {
            http: Http::new(client, "lastfm").with_throttle(THROTTLE.clone()),
            cache,
            api_key,
            api_secret: api_secret.filter(|s| !s.trim().is_empty()),
        }
    }

    pub fn can_authenticate(&self) -> bool {
        self.api_secret.is_some()
    }

    /// Unsigned GET returning the raw body (errors mapped).
    async fn get(&self, method: &str, params: &[(&str, &str)]) -> Result<String> {
        if self.api_key.trim().is_empty() {
            return Err(Error::NotConfigured("Last.fm API key".into()));
        }
        let mut q: Vec<(&str, &str)> = vec![("method", method), ("api_key", &self.api_key), ("format", "json")];
        q.extend_from_slice(params);
        let mut attempt = 0;
        loop {
            if let Some(t) = self.http.throttle() {
                t.wait().await;
            }
            let resp = self.http.client.get(API).query(&q).send().await?;
            let status = resp.status();
            let body = resp.text().await?;
            match check_error(&body) {
                Ok(()) if status.is_success() => return Ok(body),
                Ok(()) => return Err(Error::upstream("lastfm", format!("HTTP {status}"))),
                Err(e @ (Error::RateLimited(_) | Error::Upstream { .. })) if attempt < 3 => {
                    attempt += 1;
                    tracing::debug!(error = %e, attempt, "lastfm transient error, retrying");
                    tokio::time::sleep(Duration::from_millis(800 * 2u64.pow(attempt))).await;
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Signed POST (auth + write methods).
    async fn post_signed(&self, method: &str, params: Vec<(String, String)>) -> Result<String> {
        let secret = self.api_secret.as_deref().ok_or_else(|| Error::NotConfigured("Last.fm API secret".into()))?;
        let mut map: BTreeMap<String, String> = params.into_iter().collect();
        map.insert("method".into(), method.into());
        map.insert("api_key".into(), self.api_key.clone());
        let sig = sign(&map, secret);
        map.insert("api_sig".into(), sig);
        map.insert("format".into(), "json".into());
        if let Some(t) = self.http.throttle() {
            t.wait().await;
        }
        let resp = self.http.client.post(API).form(&map).send().await?;
        let status = resp.status();
        let body = resp.text().await?;
        check_error(&body)?;
        if !status.is_success() {
            return Err(Error::upstream("lastfm", format!("HTTP {status}")));
        }
        Ok(body)
    }

    fn artist_params<'a>(name: &'a str, mbid: Option<&'a str>) -> Vec<(&'a str, &'a str)> {
        match mbid.filter(|m| !m.is_empty()) {
            Some(m) => vec![("mbid", m)],
            None => vec![("artist", name), ("autocorrect", "1")],
        }
    }

    pub async fn artist_info(&self, name: &str, mbid: Option<&str>) -> Result<LfmArtistInfo> {
        let key = format!("lastfm:artist-info:{}|{}", text::fold(name), mbid.unwrap_or(""));
        self.cache
            .get_or_fetch(&key, Some(INFO_TTL), || async {
                match self.get("artist.getinfo", &Self::artist_params(name, mbid)).await {
                    // MBIDs unknown to Last.fm: retry by name.
                    Err(Error::NotFound(_)) if mbid.is_some() => {
                        parse_artist_info(&self.get("artist.getinfo", &Self::artist_params(name, None)).await?)
                    }
                    other => parse_artist_info(&other?),
                }
            })
            .await
    }

    pub async fn similar_artists(&self, name: &str, mbid: Option<&str>, limit: usize) -> Result<Vec<LfmSimilar>> {
        let key = format!("lastfm:similar-artists:{}|{}|{limit}", text::fold(name), mbid.unwrap_or(""));
        let limit_s = limit.to_string();
        self.cache
            .get_or_fetch(&key, Some(INFO_TTL), || async {
                let mut p = Self::artist_params(name, mbid);
                p.push(("limit", &limit_s));
                match self.get("artist.getsimilar", &p).await {
                    Err(Error::NotFound(_)) if mbid.is_some() => {
                        let mut p = Self::artist_params(name, None);
                        p.push(("limit", &limit_s));
                        parse_similar_artists(&self.get("artist.getsimilar", &p).await?)
                    }
                    other => parse_similar_artists(&other?),
                }
            })
            .await
    }

    pub async fn artist_top_tags(&self, name: &str, mbid: Option<&str>) -> Result<Vec<(String, u32)>> {
        let key = format!("lastfm:artist-tags:{}|{}", text::fold(name), mbid.unwrap_or(""));
        self.cache
            .get_or_fetch(&key, Some(INFO_TTL), || async {
                parse_top_tags(&self.get("artist.gettoptags", &Self::artist_params(name, mbid)).await?)
            })
            .await
    }

    pub async fn album_top_tags(&self, artist: &str, album: &str) -> Result<Vec<(String, u32)>> {
        let key = format!("lastfm:album-tags:{}|{}", text::fold(artist), text::fold(album));
        self.cache
            .get_or_fetch(&key, Some(INFO_TTL), || async {
                parse_top_tags(
                    &self.get("album.gettoptags", &[("artist", artist), ("album", album), ("autocorrect", "1")]).await?,
                )
            })
            .await
    }

    pub async fn track_top_tags(&self, artist: &str, track: &str) -> Result<Vec<(String, u32)>> {
        let key = format!("lastfm:track-tags:{}|{}", text::fold(artist), text::fold(track));
        self.cache
            .get_or_fetch(&key, Some(INFO_TTL), || async {
                parse_top_tags(
                    &self.get("track.gettoptags", &[("artist", artist), ("track", track), ("autocorrect", "1")]).await?,
                )
            })
            .await
    }

    /// An artist's most played albums (with play counts), most first.
    pub async fn artist_top_albums(&self, name: &str, limit: usize) -> Result<Vec<LfmAlbum>> {
        let key = format!("lastfm:top-albums:{}|{limit}", text::fold(name));
        let limit_s = limit.to_string();
        self.cache
            .get_or_fetch(&key, Some(INFO_TTL), || async {
                parse_top_albums(&self.get("artist.gettopalbums", &[("artist", name), ("autocorrect", "1"), ("limit", &limit_s)]).await?)
            })
            .await
    }

    pub async fn artist_top_tracks(&self, name: &str, limit: usize) -> Result<Vec<LfmTrack>> {
        let key = format!("lastfm:top-tracks:{}|{limit}", text::fold(name));
        let limit_s = limit.to_string();
        self.cache
            .get_or_fetch(&key, Some(INFO_TTL), || async {
                parse_top_tracks(
                    &self.get("artist.gettoptracks", &[("artist", name), ("autocorrect", "1"), ("limit", &limit_s)]).await?,
                )
            })
            .await
    }

    pub async fn similar_tracks(&self, artist: &str, track: &str, limit: usize) -> Result<Vec<LfmTrack>> {
        let key = format!("lastfm:similar-tracks:{}|{}|{limit}", text::fold(artist), text::fold(track));
        let limit_s = limit.to_string();
        self.cache
            .get_or_fetch(&key, Some(INFO_TTL), || async {
                parse_similar_tracks(
                    &self
                        .get("track.getsimilar", &[("artist", artist), ("track", track), ("autocorrect", "1"), ("limit", &limit_s)])
                        .await?,
                )
            })
            .await
    }

    /// The most played tracks of a tag (genre) on Last.fm, most first.
    pub async fn tag_top_tracks(&self, tag: &str, limit: usize) -> Result<Vec<LfmTrack>> {
        let key = format!("lastfm:tag-top-tracks:{}|{limit}", text::fold(tag));
        let limit_s = limit.to_string();
        self.cache
            .get_or_fetch(&key, Some(INFO_TTL), || async {
                let body = self.get("tag.gettoptracks", &[("tag", tag), ("limit", &limit_s)]).await?;
                check_error(&body)?;
                let r: raw::TagTracksResp = crate::de::parse("lastfm", &body)?;
                Ok(conv_tracks(r.tracks))
            })
            .await
    }

    /// Names of the artists a user has scrobbled (most played first, up to `limit`).
    pub async fn user_top_artists(&self, user: &str, limit: usize) -> Result<Vec<String>> {
        let key = format!("lastfm:user-top-artists:{}|{limit}", text::fold(user));
        let limit_s = limit.min(1000).to_string();
        self.cache
            .get_or_fetch(&key, Some(std::time::Duration::from_secs(24 * 3600)), || async {
                let body = self.get("user.gettopartists", &[("user", user), ("period", "overall"), ("limit", &limit_s)]).await?;
                check_error(&body)?;
                let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| jammie_core::Error::upstream("lastfm", e.to_string()))?;
                Ok(v["topartists"]["artist"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|x| x["name"].as_str().map(str::to_string)).collect())
                    .unwrap_or_default())
            })
            .await
    }

    // --- Authentication -----------------------------------------------------------------------

    /// URL to send the user to. Last.fm redirects back to `callback?token=…`.
    pub fn auth_url(&self, callback: &str) -> String {
        let mut u = url::Url::parse("https://www.last.fm/api/auth/").expect("static url");
        u.query_pairs_mut().append_pair("api_key", &self.api_key).append_pair("cb", callback);
        u.to_string()
    }

    /// Exchange the callback token for a permanent session key.
    pub async fn get_session(&self, token: &str) -> Result<LfmSession> {
        let body = self.post_signed("auth.getSession", vec![("token".into(), token.into())]).await?;
        let r: raw::SessionResp = crate::de::parse("lastfm", &body)?;
        let s = r.session.ok_or_else(|| Error::upstream("lastfm", "no session in response"))?;
        Ok(LfmSession { name: s.name, key: s.key })
    }

    // --- Scrobbling ---------------------------------------------------------------------------

    fn scrobble_params(s: &Scrobble, idx: Option<usize>) -> Vec<(String, String)> {
        let k = |name: &str| match idx {
            Some(i) => format!("{name}[{i}]"),
            None => name.to_string(),
        };
        let mut p = vec![(k("artist"), s.artist.clone()), (k("track"), s.track.clone())];
        if idx.is_some() {
            p.push((k("timestamp"), s.timestamp_secs.to_string()));
        }
        if let Some(a) = s.album.as_ref().filter(|a| !a.is_empty()) {
            p.push((k("album"), a.clone()));
        }
        if let Some(a) = s.album_artist.as_ref().filter(|a| !a.is_empty() && **a != s.artist) {
            p.push((k("albumArtist"), a.clone()));
        }
        if let Some(d) = s.duration_secs.filter(|d| *d > 0) {
            p.push((k("duration"), d.to_string()));
        }
        if let Some(n) = s.track_number {
            p.push((k("trackNumber"), n.to_string()));
        }
        if let Some(m) = s.mbid.as_ref().filter(|m| !m.is_empty()) {
            p.push((k("mbid"), m.clone()));
        }
        p
    }

    /// Submit scrobbles (batched by 50, the API maximum).
    pub async fn scrobble(&self, session_key: &str, scrobbles: &[Scrobble]) -> Result<()> {
        for chunk in scrobbles.chunks(50) {
            let mut params = vec![("sk".to_string(), session_key.to_string())];
            for (i, s) in chunk.iter().enumerate() {
                params.extend(Self::scrobble_params(s, Some(i)));
            }
            self.post_signed("track.scrobble", params).await?;
        }
        Ok(())
    }

    pub async fn now_playing(&self, session_key: &str, s: &Scrobble) -> Result<()> {
        let mut params = vec![("sk".to_string(), session_key.to_string())];
        params.extend(Self::scrobble_params(s, None));
        self.post_signed("track.updateNowPlaying", params).await.map(|_| ())
    }

    pub async fn love(&self, session_key: &str, artist: &str, track: &str) -> Result<()> {
        self.post_signed(
            "track.love",
            vec![("sk".into(), session_key.into()), ("artist".into(), artist.into()), ("track".into(), track.into())],
        )
        .await
        .map(|_| ())
    }

    pub async fn unlove(&self, session_key: &str, artist: &str, track: &str) -> Result<()> {
        self.post_signed(
            "track.unlove",
            vec![("sk".into(), session_key.into()), ("artist".into(), artist.into()), ("track".into(), track.into())],
        )
        .await
        .map(|_| ())
    }

    /// A user's most played tracks of all time, most played first, down to `min_plays` plays
    /// (`playcount` is the user's own count). Stops after `max_pages` pages of 1000. Not cached.
    pub async fn user_top_tracks(&self, user: &str, min_plays: i64, max_pages: u32) -> Result<Vec<LfmTrack>> {
        let mut out = Vec::new();
        let mut page = 1u32;
        loop {
            let page_s = page.to_string();
            let body = self.get("user.gettoptracks", &[("user", user), ("period", "overall"), ("limit", "1000"), ("page", &page_s)]).await?;
            let (items, pages) = parse_user_top_tracks(&body)?;
            let n = items.len();
            let mut below = false;
            for t in items {
                if t.playcount.unwrap_or(0) >= min_plays {
                    out.push(t);
                } else {
                    below = true;
                }
            }
            if below || n == 0 || page >= pages || page >= max_pages {
                break;
            }
            page += 1;
        }
        Ok(out)
    }

    /// All loved tracks of a user (every page). Not cached — used for two-way sync.
    pub async fn loved_tracks(&self, user: &str) -> Result<Vec<LfmLoved>> {
        let mut out = Vec::new();
        let mut page = 1u32;
        loop {
            let page_s = page.to_string();
            let body = self.get("user.getlovedtracks", &[("user", user), ("limit", "1000"), ("page", &page_s)]).await?;
            let (items, pages) = parse_loved(&body)?;
            let empty = items.is_empty();
            out.extend(items);
            if empty || page >= pages || page >= 100 {
                break;
            }
            page += 1;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_albums() {
        let json = r#"{"topalbums":{"album":[
            {"name":"Demon Days","playcount":"51234567","mbid":"m1","artist":{"name":"Gorillaz"}},
            {"name":"(null)","playcount":"3"},
            {"name":"Plastic Beach","playcount":40123456,"mbid":""}],
            "@attr":{"artist":"Gorillaz"}}}"#;
        let a = parse_top_albums(json).unwrap();
        assert_eq!(a.len(), 2);
        assert_eq!((a[0].name.as_str(), a[0].playcount, a[0].mbid.as_deref()), ("Demon Days", Some(51_234_567), Some("m1")));
        assert_eq!((a[1].playcount, a[1].mbid.as_deref()), (Some(40_123_456), None));
    }

    #[test]
    fn parses_user_top_tracks() {
        let (t, pages) = parse_user_top_tracks(include_str!("../tests/fixtures/lastfm_user_top_tracks.json")).unwrap();
        assert_eq!(pages, 7);
        assert_eq!(t.len(), 3);
        assert_eq!((t[0].artist.as_str(), t[0].name.as_str(), t[0].playcount), ("100 gecs", "money machine", Some(212)));
        assert_eq!(t[0].duration_ms, Some(115_000));
        assert_eq!((t[1].artist.as_str(), t[1].name.as_str()), ("Кино", "Группа крови"));
        assert_eq!(t[1].duration_ms, None, "0 means unknown");
        assert_eq!(t[2].playcount, Some(4));
    }

    #[test]
    fn parses_artist_info() {
        let a = parse_artist_info(include_str!("../tests/fixtures/lastfm_artist_info.json")).unwrap();
        assert_eq!(a.name, "Sigur Rós");
        assert_eq!(a.listeners, Some(1_861_230));
        assert_eq!(a.tags[0].0, "post-rock");
        assert_eq!(a.similar.len(), 2);
        assert!((a.similar[0].score - 1.0).abs() < 1e-6);
        let bio = a.bio_summary.unwrap();
        assert!(bio.starts_with("Sigur Rós is"));
        assert!(!bio.contains("<a"));
        assert!(!bio.contains("Read more"));
    }

    #[test]
    fn single_object_instead_of_array() {
        let t = parse_top_tags(r#"{"toptags":{"tag":{"name":"shoegaze","count":"100"},"@attr":{"artist":"x"}}}"#).unwrap();
        assert_eq!(t, vec![("shoegaze".to_string(), 100)]);
        let t = parse_top_tags(r#"{"toptags":{"tag":[],"@attr":{"artist":"x"}}}"#).unwrap();
        assert!(t.is_empty());
    }

    #[test]
    fn parses_tracks_and_loved() {
        let sim = parse_similar_tracks(include_str!("../tests/fixtures/lastfm_similar_tracks.json")).unwrap();
        assert_eq!(sim[0].artist, "Slowdive");
        assert_eq!(sim[0].duration_ms, Some(371_000));
        assert!(sim[0].score > sim[1].score);
        let (loved, pages) = parse_loved(include_str!("../tests/fixtures/lastfm_loved.json")).unwrap();
        assert_eq!(pages, 3);
        assert_eq!(loved[0].artist, "宇多田ヒカル");
        assert_eq!(loved[0].loved_at_ms, Some(1_700_000_000_000));
    }

    #[test]
    fn maps_errors() {
        assert!(matches!(parse_artist_info(r#"{"error":6,"message":"The artist you supplied could not be found"}"#), Err(Error::NotFound(_))));
        assert!(matches!(parse_top_tags(r#"{"error":10,"message":"Invalid API key"}"#), Err(Error::Unauthorized(_))));
        assert!(matches!(parse_top_tags(r#"{"error":"29","message":"Rate limit"}"#), Err(Error::RateLimited(_))));
    }

    #[test]
    fn signature() {
        // Reference: md5("api_key" + key + "methodauth.getSession" + "token" + tok + secret)
        let mut m = BTreeMap::new();
        m.insert("api_key".to_string(), "abc".to_string());
        m.insert("method".to_string(), "auth.getSession".to_string());
        m.insert("token".to_string(), "tok".to_string());
        m.insert("format".to_string(), "json".to_string());
        let expected = format!("{:x}", md5::compute("api_keyabcmethodauth.getSessiontokentoksecret"));
        assert_eq!(sign(&m, "secret"), expected);
    }

    #[test]
    fn scrobble_params_indexed() {
        let s = Scrobble { artist: "Björk".into(), track: "Jóga".into(), timestamp_secs: 10, album: Some("Homogenic".into()), ..Default::default() };
        let p = LastFm::scrobble_params(&s, Some(3));
        assert!(p.contains(&("artist[3]".to_string(), "Björk".to_string())));
        assert!(p.contains(&("timestamp[3]".to_string(), "10".to_string())));
        let p = LastFm::scrobble_params(&s, None);
        assert!(!p.iter().any(|(k, _)| k == "timestamp"));
    }

    #[test]
    fn auth_url_is_encoded() {
        let l = LastFm::new(jammie_core::http::build_client("test"), ProviderCache::memory_only(), "KEY".into(), Some("s".into()));
        let u = l.auth_url("https://jammie.example/api/v1/integrations/lastfm/callback");
        assert!(u.starts_with("https://www.last.fm/api/auth/?api_key=KEY&cb=https%3A%2F%2Fjammie.example"));
    }
}
