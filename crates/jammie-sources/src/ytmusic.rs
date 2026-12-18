//! YouTube Music via the InnerTube API used by music.youtube.com (`WEB_REMIX` client).
//!
//! No API key or login is needed for search and browse. Streams and downloads go through
//! [`crate::YtDlp`]. Response parsing lives in [`parse`] (pure functions, tested offline against
//! recorded fixtures).

use std::sync::Arc;
use std::time::Duration;

use jammie_api::{ProviderResults, RemoteAlbum, RemoteArtist, RemoteArtistDetail, RemoteProvider, RemoteTrack};
use jammie_core::cache::ProviderCache;
use jammie_core::http::{BROWSER_UA, Http};
use jammie_core::throttle::Throttle;
use jammie_core::{Error, Result};
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{Value, json};

use crate::util::{self, jpath, jstr};
use crate::{ParsedUrl, Provider, RemotePlaylist, SearchKinds, UrlKind};

const API: &str = "https://music.youtube.com/youtubei/v1/";
const ORIGIN: &str = "https://music.youtube.com";

/// Search filter params (protobuf blobs used by the web client).
const PARAM_SONGS: &str = "EgWKAQIIAWoKEAkQBRAKEAMQBA==";
const PARAM_ALBUMS: &str = "EgWKAQIYAWoKEAkQBRAKEAMQBA==";
const PARAM_ARTISTS: &str = "EgWKAQIgAWoKEAkQBRAKEAMQBA==";

const SEARCH_TTL: Duration = Duration::from_secs(24 * 3600);
const BROWSE_TTL: Duration = Duration::from_secs(3 * 24 * 3600);
/// Hard cap on playlist pagination.
const MAX_PLAYLIST_ITEMS: usize = 5000;

#[derive(Clone)]
pub struct YouTubeMusic {
    http: Http,
    cache: ProviderCache,
}

impl YouTubeMusic {
    pub fn new(client: reqwest::Client, cache: ProviderCache) -> Self {
        let http = Http::new(client, "youtube").with_throttle(Arc::new(Throttle::per_second(5.0)));
        Self { http, cache }
    }

    async fn call(&self, endpoint: &str, mut body: Value) -> Result<Value> {
        let version = client_version();
        body["context"] = json!({
            "client": { "clientName": "WEB_REMIX", "clientVersion": version, "hl": "en", "gl": "US" }
        });
        let url = format!("{API}{endpoint}?prettyPrint=false");
        let body = Arc::new(body);
        self.http
            .json(|| {
                self.http
                    .client
                    .post(&url)
                    .header("User-Agent", BROWSER_UA)
                    .header("Origin", ORIGIN)
                    .header("Referer", format!("{ORIGIN}/"))
                    .header("Accept-Language", "en-US,en;q=0.8")
                    .header("X-YouTube-Client-Name", "67")
                    .header("X-YouTube-Client-Version", version.clone())
                    .json(body.as_ref())
            })
            .await
    }

    async fn browse(&self, browse_id: &str, params: Option<&str>) -> Result<Value> {
        let mut body = json!({ "browseId": browse_id });
        if let Some(p) = params {
            body["params"] = Value::String(p.to_string());
        }
        self.call("browse", body).await
    }

    async fn search_raw(&self, q: &str, params: &str) -> Result<Value> {
        self.call("search", json!({ "query": q, "params": params })).await
    }

    pub async fn search_tracks(&self, q: &str, limit: usize) -> Result<Vec<RemoteTrack>> {
        let key = format!("ytm:search:tracks:{q}");
        let mut v: Vec<RemoteTrack> = self
            .cache
            .get_or_fetch(&key, Some(SEARCH_TTL), || async {
                Ok(parse::search_tracks(&self.search_raw(q, PARAM_SONGS).await?))
            })
            .await?;
        v.truncate(limit);
        Ok(v)
    }

    pub async fn search_albums(&self, q: &str, limit: usize) -> Result<Vec<RemoteAlbum>> {
        let key = format!("ytm:search:albums:{q}");
        let mut v: Vec<RemoteAlbum> = self
            .cache
            .get_or_fetch(&key, Some(SEARCH_TTL), || async {
                Ok(parse::search_albums(&self.search_raw(q, PARAM_ALBUMS).await?))
            })
            .await?;
        v.truncate(limit);
        Ok(v)
    }

    pub async fn search_artists(&self, q: &str, limit: usize) -> Result<Vec<RemoteArtist>> {
        let key = format!("ytm:search:artists:{q}");
        let mut v: Vec<RemoteArtist> = self
            .cache
            .get_or_fetch(&key, Some(SEARCH_TTL), || async {
                Ok(parse::search_artists(&self.search_raw(q, PARAM_ARTISTS).await?))
            })
            .await?;
        v.truncate(limit);
        Ok(v)
    }

    /// Map an `OLAK5uy_…` album playlist id to its `MPREb_…` browse id.
    pub async fn album_browse_id(&self, id: &str) -> Result<String> {
        let id = id.trim().trim_start_matches("VL");
        if id.starts_with("MPREb_") {
            return Ok(id.to_string());
        }
        let key = format!("ytm:albumid:{id}");
        self.cache
            .get_or_fetch(&key, None, || async {
                let v = self.browse(&format!("VL{id}"), None).await?;
                let raw = v.to_string();
                MPREB_RE
                    .find(&raw)
                    .map(|m| m.as_str().to_string())
                    .ok_or_else(|| Error::not_found(format!("youtube: no album found for playlist {id}")))
            })
            .await
    }

    async fn playlist_full(&self, id: &str) -> Result<RemotePlaylist> {
        let id = id.trim().trim_start_matches("VL").to_string();
        let first = self.browse(&format!("VL{id}"), None).await?;
        let (mut pl, mut token) = parse::playlist(&first, &id)?;
        while let Some(t) = token.take() {
            if pl.tracks.len() >= MAX_PLAYLIST_ITEMS {
                break;
            }
            let v = self.call("browse", json!({ "continuation": t })).await?;
            let (more, next) = parse::continuation_tracks(&v);
            if more.is_empty() {
                break;
            }
            pl.tracks.extend(more);
            token = next;
        }
        Ok(pl)
    }
}

#[async_trait::async_trait]
impl Provider for YouTubeMusic {
    fn kind(&self) -> RemoteProvider {
        RemoteProvider::Youtube
    }

    fn parse_url(&self, url: &str) -> Option<ParsedUrl> {
        parse_youtube_url(url)
    }

    async fn search(&self, q: &str, kinds: SearchKinds, limit: usize) -> Result<ProviderResults> {
        let q = q.trim();
        let mut out = crate::empty_results(RemoteProvider::Youtube);
        if q.is_empty() {
            return Ok(out);
        }
        let (t, a, r) = tokio::join!(
            async { if kinds.tracks { self.search_tracks(q, limit).await.map(Some) } else { Ok(None) } },
            async { if kinds.albums { self.search_albums(q, limit).await.map(Some) } else { Ok(None) } },
            async { if kinds.artists { self.search_artists(q, limit).await.map(Some) } else { Ok(None) } },
        );
        // Fail only if everything failed.
        let mut errors = vec![];
        match t {
            Ok(v) => out.tracks = v.unwrap_or_default(),
            Err(e) => errors.push(e),
        }
        match a {
            Ok(v) => out.albums = v.unwrap_or_default(),
            Err(e) => errors.push(e),
        }
        match r {
            Ok(v) => out.artists = v.unwrap_or_default(),
            Err(e) => errors.push(e),
        }
        if let Some(e) = errors.into_iter().next() {
            if out.tracks.is_empty() && out.albums.is_empty() && out.artists.is_empty() {
                return Err(e);
            }
            out.error = Some(e.to_string());
        }
        Ok(out)
    }

    async fn track(&self, id: &str) -> Result<RemoteTrack> {
        let id = video_id_from(id).ok_or_else(|| Error::invalid(format!("not a YouTube video id: {id}")))?;
        let key = format!("ytm:track:{id}");
        self.cache
            .get_or_fetch(&key, Some(BROWSE_TTL), || async {
                let v = self.call("next", json!({ "videoId": id, "isAudioOnly": true })).await?;
                parse::next_track(&v, &id).ok_or_else(|| Error::not_found(format!("youtube video {id}")))
            })
            .await
    }

    async fn album(&self, id: &str) -> Result<RemoteAlbum> {
        let raw_id = match parse_youtube_url(id) {
            Some(p) if p.kind == UrlKind::Album => p.id,
            _ => id.trim().to_string(),
        };
        if !(raw_id.starts_with("MPREb_") || raw_id.starts_with("OLAK5uy_") || raw_id.starts_with("VLOLAK5uy_")) {
            return Err(Error::invalid(format!("not a YouTube Music album id: {raw_id}")));
        }
        let browse_id = self.album_browse_id(&raw_id).await?;
        let key = format!("ytm:album:{browse_id}");
        self.cache
            .get_or_fetch(&key, Some(BROWSE_TTL), || async {
                let v = self.browse(&browse_id, None).await?;
                parse::album(&v, &browse_id)
            })
            .await
    }

    async fn artist(&self, id: &str) -> Result<RemoteArtistDetail> {
        let channel = match parse_youtube_url(id) {
            Some(p) if p.kind == UrlKind::Artist => p.id,
            _ => id.trim().to_string(),
        };
        if !channel.starts_with("UC") {
            return Err(Error::invalid(format!("not a YouTube channel id: {channel}")));
        }
        let key = format!("ytm:artist:{channel}");
        self.cache
            .get_or_fetch(&key, Some(BROWSE_TTL), || async {
                let v = self.browse(&channel, None).await?;
                let page = parse::artist(&v, &channel)?;
                let mut albums = page.albums;
                // The artist page shows a handful of songs without durations; the artist's "Songs"
                // playlist has many more, in popularity order, with durations.
                let mut top_tracks = page.top_tracks;
                if let Some(bid) = &page.songs_browse {
                    match self.browse(bid, None).await.and_then(|v| parse::playlist(&v, bid.trim_start_matches("VL"))) {
                        Ok((pl, _)) => {
                            for t in top_tracks.iter_mut().filter(|t| t.duration_ms.is_none()) {
                                t.duration_ms = pl.tracks.iter().find(|x| x.id == t.id).and_then(|x| x.duration_ms);
                            }
                            // One per song: the list may hold a song's video and its audio.
                            let key = |t: &RemoteTrack| jammie_core::text::match_key(&jammie_core::text::clean_title(&t.title));
                            for t in pl.tracks {
                                if top_tracks.len() >= 50 {
                                    break;
                                }
                                if !top_tracks.iter().any(|x| x.id == t.id || key(x) == key(&t)) {
                                    top_tracks.push(t);
                                }
                            }
                        }
                        Err(e) => tracing::debug!(error = %e, "youtube: no songs list for the artist"),
                    }
                }
                // Carousels only show a few items; follow "more" links for full discographies.
                for (browse_id, params, default_type) in &page.more {
                    match self.browse(browse_id, params.as_deref()).await {
                        Ok(full) => {
                            let more = parse::two_row_albums(&full, *default_type, &page.artist.name, &channel);
                            for a in more {
                                if !albums.iter().any(|x: &RemoteAlbum| x.id == a.id) {
                                    albums.push(a);
                                }
                            }
                        }
                        Err(e) => tracing::warn!(error = %e, "youtube: failed to load full discography"),
                    }
                }
                Ok(RemoteArtistDetail { artist: page.artist, albums, top_tracks })
            })
            .await
    }

    async fn playlist(&self, id: &str) -> Result<RemotePlaylist> {
        let pid = match parse_youtube_url(id) {
            Some(p) if matches!(p.kind, UrlKind::Playlist | UrlKind::Album) => p.id,
            _ => id.trim().to_string(),
        };
        let key = format!("ytm:playlist:{pid}");
        self.cache
            .get_or_fetch(&key, Some(Duration::from_secs(6 * 3600)), || self.playlist_full(&pid))
            .await
    }
}

static MPREB_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"MPREb_[A-Za-z0-9_-]+").unwrap());
static VIDEO_ID_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[A-Za-z0-9_-]{11}$").unwrap());

/// Accept a bare 11-char video id or any YouTube video URL.
pub fn video_id_from(s: &str) -> Option<String> {
    let t = s.trim();
    if VIDEO_ID_RE.is_match(t) {
        return Some(t.to_string());
    }
    match parse_youtube_url(t) {
        Some(p) if p.kind == UrlKind::Track => Some(p.id),
        _ => None,
    }
}

/// Recognise YouTube / YouTube Music URLs.
pub fn parse_youtube_url(s: &str) -> Option<ParsedUrl> {
    let u = util::parse_loose_url(s)?;
    let host = u.host_str()?.to_ascii_lowercase();
    let host = host.trim_start_matches("www.").trim_start_matches("m.");
    let mk = |kind, id: String| Some(ParsedUrl { provider: RemoteProvider::Youtube, kind, id });
    if host == "youtu.be" {
        let id = u.path().trim_start_matches('/').split('/').next()?.to_string();
        return VIDEO_ID_RE.is_match(&id).then_some(()).and_then(|_| mk(UrlKind::Track, id));
    }
    if host != "youtube.com" && host != "music.youtube.com" {
        return None;
    }
    let segs: Vec<&str> = u.path().trim_matches('/').split('/').filter(|s| !s.is_empty()).collect();
    let q = |k: &str| u.query_pairs().find(|(kk, _)| kk == k).map(|(_, v)| v.into_owned());
    match segs.as_slice() {
        ["watch"] => {
            if let Some(v) = q("v").filter(|v| VIDEO_ID_RE.is_match(v)) {
                return mk(UrlKind::Track, v);
            }
            playlist_kind(q("list")?)
        }
        ["shorts" | "embed" | "live" | "v", id] if VIDEO_ID_RE.is_match(id) => mk(UrlKind::Track, id.to_string()),
        ["playlist"] => playlist_kind(q("list")?),
        ["browse", id] if id.starts_with("MPREb_") => mk(UrlKind::Album, id.to_string()),
        ["browse", id] if id.starts_with("VL") => playlist_kind(id.trim_start_matches("VL").to_string()),
        ["browse", id] if id.starts_with("UC") => mk(UrlKind::Artist, id.to_string()),
        ["channel", id] if id.starts_with("UC") => mk(UrlKind::Artist, id.to_string()),
        _ => None,
    }
}

fn playlist_kind(list: String) -> Option<ParsedUrl> {
    let kind = if list.starts_with("OLAK5uy_") { UrlKind::Album } else { UrlKind::Playlist };
    Some(ParsedUrl { provider: RemoteProvider::Youtube, kind, id: list })
}

/// `1.YYYYMMDD.01.00` dated a week ago — InnerTube rejects very old client versions.
fn client_version() -> String {
    let days = util::now_ms().div_euclid(86_400_000) - 7;
    let (y, m, d) = util::civil_from_days(days);
    format!("1.{y:04}{m:02}{d:02}.01.00")
}

pub fn video_url(id: &str) -> String {
    format!("https://music.youtube.com/watch?v={id}")
}

/// InnerTube response parsing (pure, offline-testable).
pub mod parse {
    use super::*;
    use jammie_api::AlbumType;

    #[derive(Debug, Clone, Default)]
    pub(crate) struct Run {
        pub text: String,
        pub browse_id: Option<String>,
        pub page_type: Option<String>,
        pub video_id: Option<String>,
    }

    impl Run {
        fn is_artist(&self) -> bool {
            self.page_type.as_deref().is_some_and(|p| p.ends_with("_ARTIST") || p.ends_with("_USER_CHANNEL"))
                || self.browse_id.as_deref().is_some_and(|b| b.starts_with("UC"))
        }
        fn is_album(&self) -> bool {
            self.page_type.as_deref() == Some("MUSIC_PAGE_TYPE_ALBUM")
                || self.browse_id.as_deref().is_some_and(|b| b.starts_with("MPREb_"))
        }
    }

    pub(crate) fn runs(v: Option<&Value>) -> Vec<Run> {
        let Some(arr) = v.and_then(|v| v.get("runs")).and_then(Value::as_array) else { return vec![] };
        arr.iter()
            .map(|r| {
                let be = jpath(r, "navigationEndpoint.browseEndpoint");
                Run {
                    text: r.get("text").and_then(Value::as_str).unwrap_or_default().to_string(),
                    browse_id: be.and_then(|b| jstr(b, "browseId")),
                    page_type: be.and_then(|b| {
                        jstr(b, "browseEndpointContextSupportedConfigs.browseEndpointContextMusicConfig.pageType")
                    }),
                    video_id: jstr(r, "navigationEndpoint.watchEndpoint.videoId"),
                }
            })
            .collect()
    }

    fn runs_text(v: Option<&Value>) -> String {
        runs(v).iter().map(|r| r.text.as_str()).collect::<String>().trim().to_string()
    }

    /// Split runs at " • " separators.
    pub(crate) fn groups(rs: Vec<Run>) -> Vec<Vec<Run>> {
        let mut out: Vec<Vec<Run>> = vec![vec![]];
        for r in rs {
            if r.text.trim() == "•" {
                out.push(vec![]);
            } else {
                out.last_mut().unwrap().push(r);
            }
        }
        out.retain(|g| g.iter().any(|r| !r.text.trim().is_empty()));
        out
    }

    fn group_text(g: &[Run]) -> String {
        g.iter().map(|r| r.text.as_str()).collect::<String>().trim().to_string()
    }

    const TYPE_LABELS: &[&str] =
        &["song", "video", "episode", "album", "single", "ep", "artist", "playlist", "podcast", "profile", "station"];

    fn is_type_label(s: &str) -> bool {
        TYPE_LABELS.contains(&s.trim().to_ascii_lowercase().as_str())
    }

    fn is_stat(s: &str) -> bool {
        let l = s.to_ascii_lowercase();
        ["plays", "views", "subscribers", "monthly audience", "listeners", "songs", "song"]
            .iter()
            .any(|w| l.ends_with(w))
    }

    /// Artist names from an artist group: separate runs when linked individually, otherwise
    /// the whole text (never split names like "Simon & Garfunkel" ourselves).
    fn artist_names(g: &[Run]) -> Vec<String> {
        let parts: Vec<String> = g
            .iter()
            .map(|r| r.text.trim().to_string())
            .filter(|t| !t.is_empty() && !matches!(t.as_str(), "&" | "," | "and" | "x" | "X" | "×" | "feat." | "ft."))
            .collect();
        if parts.is_empty() { vec![] } else { parts }
    }

    #[derive(Default)]
    struct Byline {
        artists: Vec<String>,
        artist_display: Option<String>,
        artist_id: Option<String>,
        album: Option<(String, Option<String>)>,
        duration_ms: Option<i64>,
        year: Option<i32>,
        label: Option<String>,
    }

    fn byline(rs: Vec<Run>) -> Byline {
        let mut b = Byline::default();
        for (i, g) in groups(rs).into_iter().enumerate() {
            let text = group_text(&g);
            if i == 0 && is_type_label(&text) {
                b.label = Some(text);
                continue;
            }
            if g.iter().any(Run::is_album) {
                let r = g.iter().find(|r| r.is_album()).unwrap();
                b.album = Some((text.clone(), r.browse_id.clone()));
            } else if let Some(d) = util::duration_text_ms(&text) {
                b.duration_ms = Some(d);
            } else if text.len() == 4 && text.chars().all(|c| c.is_ascii_digit()) {
                b.year = text.parse().ok();
            } else if is_stat(&text) {
                continue;
            } else if b.artists.is_empty() {
                b.artist_id = g.iter().find(|r| r.is_artist()).and_then(|r| r.browse_id.clone());
                b.artists = artist_names(&g);
                b.artist_display = Some(text);
            }
        }
        b
    }

    /// Largest thumbnail under `v`, upscaled where the CDN allows it.
    pub(crate) fn thumbnail(v: &Value) -> Option<String> {
        let thumbs = util::find_first(v, "thumbnails")?.as_array()?;
        let url = thumbs.last()?.get("url")?.as_str()?;
        Some(upscale(url))
    }

    static SIZE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"=w\d+-h\d+").unwrap());
    static S_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"=s\d+").unwrap());

    pub(crate) fn upscale(url: &str) -> String {
        let url = if url.starts_with("//") { format!("https:{url}") } else { url.to_string() };
        if url.contains("googleusercontent.com") || url.contains("ggpht.com") {
            let u = SIZE_RE.replace(&url, "=w544-h544").to_string();
            S_RE.replace(&u, "=s544").to_string()
        } else {
            url
        }
    }

    fn flex(item: &Value, i: usize) -> Option<&Value> {
        jpath(item, &format!("flexColumns.{i}.musicResponsiveListItemFlexColumnRenderer.text"))
    }

    fn fixed(item: &Value, i: usize) -> Option<&Value> {
        jpath(item, &format!("fixedColumns.{i}.musicResponsiveListItemFixedColumnRenderer.text"))
    }

    fn item_video_id(item: &Value) -> Option<String> {
        jstr(item, "playlistItemData.videoId")
            .or_else(|| runs(flex(item, 0)).into_iter().find_map(|r| r.video_id))
            .or_else(|| {
                jstr(
                    item,
                    "overlay.musicItemThumbnailOverlayRenderer.content.musicPlayButtonRenderer.playNavigationEndpoint.watchEndpoint.videoId",
                )
            })
    }

    fn item_browse(item: &Value) -> (Option<String>, Option<String>) {
        let be = jpath(item, "navigationEndpoint.browseEndpoint");
        (
            be.and_then(|b| jstr(b, "browseId")),
            be.and_then(|b| jstr(b, "browseEndpointContextSupportedConfigs.browseEndpointContextMusicConfig.pageType")),
        )
    }

    /// A list item representing a song/video → track.
    fn list_item_track(item: &Value, album_ctx: Option<&RemoteAlbum>) -> Option<RemoteTrack> {
        let video_id = item_video_id(item)?;
        let title = runs_text(flex(item, 0));
        if title.is_empty() {
            return None;
        }
        // Columns after the title: combine all into one byline (artists, album, duration, plays).
        let mut all = vec![];
        let ncols = item.get("flexColumns").and_then(Value::as_array).map_or(0, Vec::len);
        for i in 1..ncols {
            let rs = runs(flex(item, i));
            if rs.is_empty() {
                continue;
            }
            if !all.is_empty() {
                all.push(Run { text: " • ".into(), ..Default::default() });
            }
            all.extend(rs);
        }
        let b = byline(all);
        let mut artists = b.artists;
        if artists.is_empty()
            && let Some(a) = album_ctx {
                artists = vec![a.artist.clone()];
            }
        let mut t = crate::remote_track(RemoteProvider::Youtube, video_id.clone(), video_url(&video_id), title, artists);
        if let Some(d) = b.artist_display.filter(|d| !d.is_empty()) {
            t.artist = d;
        }
        t.duration_ms = b
            .duration_ms
            .or_else(|| fixed(item, 0).and_then(|f| util::duration_text_ms(&runs_text(Some(f)))));
        match (b.album, album_ctx) {
            (Some((name, id)), _) => {
                t.album = Some(name);
                t.album_id = id;
            }
            (None, Some(a)) => {
                t.album = Some(a.title.clone());
                t.album_id = Some(a.id.clone());
            }
            _ => {}
        }
        t.year = b.year.or(album_ctx.and_then(|a| a.year));
        t.artwork_url = album_ctx.and_then(|a| a.artwork_url.clone()).or_else(|| thumbnail(item));
        Some(t)
    }

    /// Songs from a filtered search response.
    pub fn search_tracks(v: &Value) -> Vec<RemoteTrack> {
        shelf_items(v).into_iter().filter_map(|it| list_item_track(it, None)).collect()
    }

    fn shelf_items(v: &Value) -> Vec<&Value> {
        util::find_all(v, "musicShelfRenderer")
            .into_iter()
            .flat_map(|s| s.get("contents").and_then(Value::as_array).into_iter().flatten())
            .filter_map(|c| c.get("musicResponsiveListItemRenderer"))
            .collect()
    }

    /// Albums from a filtered search response.
    pub fn search_albums(v: &Value) -> Vec<RemoteAlbum> {
        shelf_items(v)
            .into_iter()
            .filter_map(|it| {
                let (bid, pt) = item_browse(it);
                let bid = bid?;
                if !(bid.starts_with("MPREb_") || pt.as_deref() == Some("MUSIC_PAGE_TYPE_ALBUM")) {
                    return None;
                }
                let title = runs_text(flex(it, 0));
                let b = byline(runs(flex(it, 1)));
                let mut a = crate::remote_album(
                    RemoteProvider::Youtube,
                    bid.clone(),
                    format!("{ORIGIN}/browse/{bid}"),
                    title,
                    b.artist_display.clone().unwrap_or_default(),
                );
                a.artist_id = b.artist_id;
                a.year = b.year;
                a.album_type = b.label.as_deref().and_then(crate::album_type_from_label);
                a.artwork_url = thumbnail(it);
                Some(a)
            })
            .collect()
    }

    /// Artists from a filtered search response.
    pub fn search_artists(v: &Value) -> Vec<RemoteArtist> {
        shelf_items(v)
            .into_iter()
            .filter_map(|it| {
                let (bid, _) = item_browse(it);
                let bid = bid.filter(|b| b.starts_with("UC"))?;
                let name = runs_text(flex(it, 0));
                let sub = runs_text(flex(it, 1));
                let followers = sub.split('•').map(str::trim).find(|p| is_stat(p)).and_then(util::parse_count);
                Some(RemoteArtist {
                    provider: RemoteProvider::Youtube,
                    url: format!("{ORIGIN}/channel/{bid}"),
                    id: bid,
                    name,
                    image_url: thumbnail(it),
                    followers,
                    genres: vec![],
                    library_artist_id: None,
                })
            })
            .collect()
    }

    /// Album page (`browse` of an `MPREb_` id).
    pub fn album(v: &Value, browse_id: &str) -> Result<RemoteAlbum> {
        let header = util::find_first(v, "musicResponsiveHeaderRenderer")
            .or_else(|| util::find_first(v, "musicDetailHeaderRenderer"))
            .ok_or_else(|| Error::upstream("youtube", "album page without header"))?;
        let title = runs_text(header.get("title"));
        let sub = byline(runs(header.get("subtitle")));
        let strap = runs(header.get("straplineTextOne"));
        let artist_id = strap.iter().find(|r| r.is_artist()).and_then(|r| r.browse_id.clone()).or(sub.artist_id.clone());
        let artist = if strap.is_empty() { sub.artist_display.clone().unwrap_or_default() } else { group_text(&strap) };
        let playlist_id = jstr(v, "microformat.microformatDataRenderer.urlCanonical")
            .and_then(|u| util::query_param(&u, "list"))
            .or_else(|| {
                util::find_all(v, "playlistId")
                    .into_iter()
                    .filter_map(util::as_string)
                    .find(|p| p.starts_with("OLAK5uy_"))
            });
        let url = match &playlist_id {
            Some(p) => format!("{ORIGIN}/playlist?list={p}"),
            None => format!("{ORIGIN}/browse/{browse_id}"),
        };
        let mut a = crate::remote_album(RemoteProvider::Youtube, browse_id.to_string(), url, title, artist);
        a.artist_id = artist_id;
        a.year = sub.year;
        a.album_type = sub.label.as_deref().and_then(crate::album_type_from_label);
        a.artwork_url = header.get("thumbnail").and_then(thumbnail).or_else(|| {
            jpath(v, "microformat.microformatDataRenderer.thumbnail").and_then(thumbnail)
        });
        // Tracks live in the secondary column (fall back to the whole document).
        let scope = jpath(v, "contents.twoColumnBrowseResultsRenderer.secondaryContents").unwrap_or(v);
        let items: Vec<&Value> = util::find_all(scope, "musicShelfRenderer")
            .into_iter()
            .flat_map(|s| s.get("contents").and_then(Value::as_array).into_iter().flatten())
            .filter_map(|c| c.get("musicResponsiveListItemRenderer"))
            .collect();
        let ctx = a.clone();
        let mut tracks = vec![];
        for (i, it) in items.into_iter().enumerate() {
            if let Some(mut t) = list_item_track(it, Some(&ctx)) {
                t.track_number = runs_text(it.get("index")).parse().ok().or(Some(i as i32 + 1));
                t.disc_number = Some(1);
                tracks.push(t);
            }
        }
        a.track_count = Some(tracks.len() as i32);
        if a.album_type.is_none() {
            a.album_type = crate::album_type_from_count(tracks.len());
        }
        a.tracks = tracks;
        Ok(a)
    }

    pub(crate) struct ArtistPage {
        pub artist: RemoteArtist,
        pub albums: Vec<RemoteAlbum>,
        pub top_tracks: Vec<RemoteTrack>,
        /// Full-discography browse endpoints: (browse id, params, default album type).
        pub more: Vec<(String, Option<String>, Option<AlbumType>)>,
        /// The full "Songs" playlist: its rows carry durations, the artist page's don't.
        pub songs_browse: Option<String>,
    }

    fn shelf_kind(title: &str) -> Option<Option<AlbumType>> {
        match title.trim().to_ascii_lowercase().as_str() {
            "albums" => Some(Some(AlbumType::Album)),
            "singles & eps" | "singles" => Some(Some(AlbumType::Single)),
            "eps" => Some(Some(AlbumType::Ep)),
            "compilations" => Some(Some(AlbumType::Compilation)),
            "live" | "live albums" => Some(Some(AlbumType::Live)),
            _ => None,
        }
    }

    /// Artist channel page.
    pub(crate) fn artist(v: &Value, channel_id: &str) -> Result<ArtistPage> {
        let header = util::find_first(v, "musicImmersiveHeaderRenderer")
            .or_else(|| util::find_first(v, "musicVisualHeaderRenderer"))
            .or_else(|| util::find_first(v, "musicResponsiveHeaderRenderer"))
            .ok_or_else(|| Error::upstream("youtube", "artist page without header"))?;
        let name = runs_text(header.get("title"));
        let followers = jpath(header, "subscriptionButton.subscribeButtonRenderer.subscriberCountText")
            .map(|t| runs_text(Some(t)))
            .and_then(|s| util::parse_count(&s));
        let artist = RemoteArtist {
            provider: RemoteProvider::Youtube,
            id: channel_id.to_string(),
            url: format!("{ORIGIN}/channel/{channel_id}"),
            name: name.clone(),
            image_url: header.get("thumbnail").and_then(thumbnail),
            followers,
            genres: vec![],
            library_artist_id: None,
        };
        let mut albums = vec![];
        let mut top_tracks = vec![];
        let mut more = vec![];
        let mut songs_browse = None;
        let sections = jpath(v, "contents.singleColumnBrowseResultsRenderer.tabs.0.tabRenderer.content.sectionListRenderer.contents")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for s in &sections {
            if let Some(shelf) = s.get("musicShelfRenderer") {
                let title = runs_text(shelf.get("title"));
                if title.to_ascii_lowercase().contains("song") {
                    songs_browse = jstr(shelf, "title.runs.0.navigationEndpoint.browseEndpoint.browseId")
                        .or_else(|| jstr(shelf, "bottomEndpoint.browseEndpoint.browseId"));
                    for it in shelf.get("contents").and_then(Value::as_array).into_iter().flatten() {
                        if let Some(t) = it.get("musicResponsiveListItemRenderer").and_then(|i| list_item_track(i, None)) {
                            top_tracks.push(t);
                        }
                    }
                }
            } else if let Some(car) = s.get("musicCarouselShelfRenderer") {
                let title_v = jpath(car, "header.musicCarouselShelfBasicHeaderRenderer.title");
                let title = runs_text(title_v);
                let Some(default_type) = shelf_kind(&title) else { continue };
                if let Some(be) = title_v.and_then(|t| jpath(t, "runs.0.navigationEndpoint.browseEndpoint"))
                    && let Some(bid) = jstr(be, "browseId") {
                        more.push((bid, jstr(be, "params"), default_type));
                    }
                albums.extend(two_row_albums(car, default_type, &name, channel_id));
            }
        }
        let mut seen = std::collections::HashSet::new();
        albums.retain(|a: &RemoteAlbum| seen.insert(a.id.clone()));
        Ok(ArtistPage { artist, albums, top_tracks, more, songs_browse })
    }

    /// Album tiles (`musicTwoRowItemRenderer`) anywhere under `v`.
    pub fn two_row_albums(v: &Value, default_type: Option<AlbumType>, artist: &str, artist_id: &str) -> Vec<RemoteAlbum> {
        util::find_all(v, "musicTwoRowItemRenderer")
            .into_iter()
            .filter_map(|it| {
                let title_runs = runs(it.get("title"));
                let bid = jstr(it, "navigationEndpoint.browseEndpoint.browseId")
                    .or_else(|| title_runs.iter().find_map(|r| r.browse_id.clone()))?;
                if !bid.starts_with("MPREb_") {
                    return None;
                }
                let title = title_runs.iter().map(|r| r.text.as_str()).collect::<String>();
                let sub = byline(runs(it.get("subtitle")));
                let mut a = crate::remote_album(
                    RemoteProvider::Youtube,
                    bid.clone(),
                    format!("{ORIGIN}/browse/{bid}"),
                    title.trim().to_string(),
                    sub.artist_display.clone().unwrap_or_else(|| artist.to_string()),
                );
                a.artist_id = sub.artist_id.or_else(|| Some(artist_id.to_string()));
                a.year = sub.year;
                a.album_type = sub.label.as_deref().and_then(crate::album_type_from_label).or(default_type);
                a.artwork_url = it.get("thumbnailRenderer").and_then(thumbnail);
                Some(a)
            })
            .collect()
    }

    /// First page of a playlist (`browse` of `VL<id>`), plus continuation token.
    pub fn playlist(v: &Value, id: &str) -> Result<(RemotePlaylist, Option<String>)> {
        let header = util::find_first(v, "musicResponsiveHeaderRenderer")
            .or_else(|| util::find_first(v, "musicDetailHeaderRenderer"));
        let title = header.map(|h| runs_text(h.get("title"))).filter(|t| !t.is_empty()).or_else(|| {
            jstr(v, "microformat.microformatDataRenderer.title")
        });
        let Some(title) = title else {
            return Err(Error::not_found(format!("youtube playlist {id}")));
        };
        let description = header
            .and_then(|h| util::find_first(h, "musicDescriptionShelfRenderer"))
            .map(|d| runs_text(d.get("description")))
            .filter(|d| !d.is_empty());
        let owner = header.map(|h| runs_text(h.get("straplineTextOne"))).filter(|o| !o.is_empty());
        let shelf = util::find_first(v, "musicPlaylistShelfRenderer");
        let contents = shelf.and_then(|s| s.get("contents")).and_then(Value::as_array).cloned().unwrap_or_default();
        let (tracks, mut token) = items_and_token(&contents);
        if token.is_none() {
            token = shelf.and_then(|s| jstr(s, "continuations.0.nextContinuationData.continuation"));
        }
        Ok((
            RemotePlaylist {
                provider: RemoteProvider::Youtube,
                id: id.to_string(),
                url: format!("{ORIGIN}/playlist?list={id}"),
                title,
                description,
                artwork_url: header.and_then(|h| h.get("thumbnail")).and_then(thumbnail),
                owner,
                tracks,
            },
            token,
        ))
    }

    fn items_and_token(contents: &[Value]) -> (Vec<RemoteTrack>, Option<String>) {
        let mut tracks = vec![];
        let mut token = None;
        for c in contents {
            if let Some(it) = c.get("musicResponsiveListItemRenderer") {
                if let Some(t) = list_item_track(it, None) {
                    tracks.push(t);
                }
            } else if let Some(t) = jstr(c, "continuationItemRenderer.continuationEndpoint.continuationCommand.token") {
                token = Some(t);
            }
        }
        (tracks, token)
    }

    /// Items of a playlist continuation response.
    pub fn continuation_tracks(v: &Value) -> (Vec<RemoteTrack>, Option<String>) {
        let items: Vec<Value> = util::find_all(v, "continuationItems")
            .into_iter()
            .filter_map(Value::as_array)
            .flatten()
            .cloned()
            .collect();
        if !items.is_empty() {
            return items_and_token(&items);
        }
        // Legacy shape: continuationContents.musicPlaylistShelfContinuation.
        let legacy = util::find_first(v, "musicPlaylistShelfContinuation");
        let contents = legacy.and_then(|l| l.get("contents")).and_then(Value::as_array).cloned().unwrap_or_default();
        let (tracks, _) = items_and_token(&contents);
        let token = legacy.and_then(|l| jstr(l, "continuations.0.nextContinuationData.continuation"));
        (tracks, token)
    }

    /// Track metadata from the `next` endpoint (watch queue entry for the video).
    pub fn next_track(v: &Value, video_id: &str) -> Option<RemoteTrack> {
        let p = util::find_all(v, "playlistPanelVideoRenderer")
            .into_iter()
            .find(|p| jstr(p, "videoId").as_deref() == Some(video_id))
            .or_else(|| util::find_first(v, "playlistPanelVideoRenderer"))?;
        let title = runs_text(p.get("title"));
        let b = byline(runs(p.get("longBylineText")));
        let mut artists = b.artists;
        if artists.is_empty() {
            artists = vec![runs_text(p.get("shortBylineText"))];
        }
        let mut t = crate::remote_track(
            RemoteProvider::Youtube,
            video_id.to_string(),
            video_url(video_id),
            title,
            artists,
        );
        if let Some(d) = b.artist_display {
            t.artist = d;
        }
        t.duration_ms = util::duration_text_ms(&runs_text(p.get("lengthText"))).or(b.duration_ms);
        if let Some((name, id)) = b.album {
            t.album = Some(name);
            t.album_id = id;
        }
        t.year = b.year;
        t.artwork_url = p.get("thumbnail").and_then(thumbnail);
        Some(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Value {
        let p = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
        serde_json::from_str(&std::fs::read_to_string(&p).unwrap_or_else(|_| panic!("missing {p}"))).unwrap()
    }

    #[test]
    fn urls() {
        let p = parse_youtube_url("https://music.youtube.com/watch?v=xtxjm7ciwmc&list=RDAMVM").unwrap();
        assert_eq!((p.kind, p.id.as_str()), (UrlKind::Track, "xtxjm7ciwmc"));
        let p = parse_youtube_url("youtu.be/xtxjm7ciwmc").unwrap();
        assert_eq!(p.kind, UrlKind::Track);
        let p = parse_youtube_url("https://music.youtube.com/playlist?list=OLAK5uy_nKtIaxN8Znbqf4zNGETLX1vRdXEmNTiSk").unwrap();
        assert_eq!(p.kind, UrlKind::Album);
        let p = parse_youtube_url("https://www.youtube.com/playlist?list=PLYlt1Li96VzJ_DqApI1euDvUawJt55T_r").unwrap();
        assert_eq!(p.kind, UrlKind::Playlist);
        let p = parse_youtube_url("https://music.youtube.com/browse/MPREb_fHXcMhv5Thh").unwrap();
        assert_eq!(p.kind, UrlKind::Album);
        let p = parse_youtube_url("https://music.youtube.com/channel/UC2o9vA6xBUQE6Tmk86oYQig").unwrap();
        assert_eq!(p.kind, UrlKind::Artist);
        assert!(parse_youtube_url("https://example.com/watch?v=xtxjm7ciwmc").is_none());
        assert_eq!(video_id_from("xtxjm7ciwmc").as_deref(), Some("xtxjm7ciwmc"));
        assert!(client_version().starts_with("1.20"));
    }

    #[test]
    fn search_songs_non_english() {
        let tracks = parse::search_tracks(&fixture("ytm_search_songs_ru.json"));
        assert!(tracks.len() >= 5);
        let t = &tracks[0];
        assert_eq!(t.title, "Группа крови");
        assert_eq!(t.artist, "Кино");
        assert_eq!(t.album.as_deref(), Some("Группа крови"));
        assert_eq!(t.album_id.as_deref(), Some("MPREb_OLmD8O5IYNS"));
        assert_eq!(t.duration_ms, Some(285_000));
        assert_eq!(t.id, "xtxjm7ciwmc");
        assert!(t.streamable);
        assert!(t.artwork_url.as_deref().unwrap().contains("w544-h544"));
        // Combined credit kept whole.
        assert!(tracks.iter().any(|t| t.artist == "Виктор Цой & Группа Кино"));
    }

    #[test]
    fn search_songs_english() {
        let tracks = parse::search_tracks(&fixture("ytm_search_songs.json"));
        let t = tracks.iter().find(|t| t.title == "When the Sun Hits").unwrap();
        assert_eq!(t.artist, "Slowdive");
        assert_eq!(t.album.as_deref(), Some("Souvlaki"));
        assert_eq!(t.duration_ms, Some(288_000));
    }

    #[test]
    fn search_albums_and_artists() {
        let albums = parse::search_albums(&fixture("ytm_search_albums.json"));
        let a = albums.iter().find(|a| a.title == "Souvlaki").unwrap();
        assert_eq!(a.artist, "Slowdive");
        assert_eq!(a.artist_id.as_deref(), Some("UC2o9vA6xBUQE6Tmk86oYQig"));
        assert_eq!(a.album_type, Some(jammie_api::AlbumType::Album));
        assert!(a.id.starts_with("MPREb_"));
        // Multi-artist credit.
        assert!(albums.iter().any(|a| a.artist == "feva. & Kanslor"));
        let ja = parse::search_albums(&fixture("ytm_search_albums_ja.json"));
        assert!(!ja.is_empty());
        assert!(ja.iter().any(|a| a.artist.contains("宇多田ヒカル") || a.artist.contains("Utada")));
        let artists = parse::search_artists(&fixture("ytm_search_artists.json"));
        assert_eq!(artists[0].name, "Slowdive");
        assert_eq!(artists[0].followers, Some(3_790_000));
    }

    #[test]
    fn album_page() {
        let a = parse::album(&fixture("ytm_album.json"), "MPREb_fHXcMhv5Thh").unwrap();
        assert_eq!(a.title, "Souvlaki");
        assert_eq!(a.artist, "Slowdive");
        assert_eq!(a.year, Some(1994));
        assert_eq!(a.tracks.len(), 19);
        assert_eq!(a.url, "https://music.youtube.com/playlist?list=OLAK5uy_nKtIaxN8Znbqf4zNGETLX1vRdXEmNTiSk");
        let t = &a.tracks[0];
        assert_eq!((t.title.as_str(), t.track_number, t.duration_ms), ("Alison", Some(1), Some(233_000)));
        assert_eq!(t.artist, "Slowdive");
        assert_eq!(t.album.as_deref(), Some("Souvlaki"));
        assert_eq!(a.tracks[18].track_number, Some(19));
    }

    #[test]
    fn artist_page() {
        let p = parse::artist(&fixture("ytm_artist_kino.json"), "UCL9NQ06h7I0CRUcGxPWMtkQ").unwrap();
        // With hl=en YouTube Music shows the channel's localized (romanized) name; the
        // releases and tracks keep their original Cyrillic titles.
        assert_eq!(p.artist.name, "Kino");
        assert!(!p.top_tracks.is_empty());
        assert!(!p.albums.is_empty());
        assert_eq!(p.more.len(), 1, "albums carousel links to the full discography");
        let full = parse::two_row_albums(
            &fixture("ytm_artist_albums.json"),
            Some(jammie_api::AlbumType::Album),
            "Кино",
            "UCL9NQ06h7I0CRUcGxPWMtkQ",
        );
        assert!(full.len() > 10);
        let g = full.iter().find(|a| a.title == "Группа крови").unwrap();
        assert_eq!(g.year, Some(1988));
        assert_eq!(g.artist, "Кино");
    }

    #[test]
    fn playlist_pages() {
        let (pl, token) = parse::playlist(&fixture("ytm_playlist.json"), "RDCLAK5uy_nwousilOXg-bLqinsmjg489Ubhml0-wPI").unwrap();
        assert_eq!(pl.title, "Shoegazing");
        assert!(pl.tracks.len() >= 50);
        assert_eq!(pl.tracks[0].title, "Only Shallow");
        assert_eq!(pl.tracks[0].artist, "my bloody valentine");
        assert!(token.is_some());
        let (more, _) = parse::continuation_tracks(&fixture("ytm_playlist_cont.json"));
        assert!(more.len() >= 50);
    }

    #[test]
    fn next_endpoint_track() {
        let t = parse::next_track(&fixture("ytm_next.json"), "xtxjm7ciwmc").unwrap();
        assert_eq!(t.title, "Группа крови");
        assert_eq!(t.artist, "Кино");
        assert_eq!(t.album.as_deref(), Some("Группа крови"));
        assert_eq!(t.year, Some(1988));
        assert_eq!(t.duration_ms, Some(285_000));
    }

    #[tokio::test]
    #[ignore = "live network"]
    async fn live_youtube_music() {
        let yt = YouTubeMusic::new(jammie_core::http::build_client("jammie-test"), ProviderCache::memory_only());
        let r = yt.search("Sigur Rós", SearchKinds::ALL, 5).await.unwrap();
        assert!(!r.tracks.is_empty() && !r.albums.is_empty() && !r.artists.is_empty());
        let album = yt.album("OLAK5uy_nKtIaxN8Znbqf4zNGETLX1vRdXEmNTiSk").await.unwrap();
        assert_eq!(album.title, "Souvlaki");
        let artist = yt.artist("UC2o9vA6xBUQE6Tmk86oYQig").await.unwrap();
        assert!(artist.albums.len() >= 5);
        let t = yt.track("xtxjm7ciwmc").await.unwrap();
        assert_eq!(t.artist, "Кино");
        let pl = yt.playlist("RDCLAK5uy_nwousilOXg-bLqinsmjg489Ubhml0-wPI").await.unwrap();
        assert!(pl.tracks.len() > 100);
    }
}
