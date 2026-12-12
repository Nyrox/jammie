//! Spotify Web API — **metadata only**. Every track returned here has `streamable: false`;
//! playback/downloads go through [`crate::matcher`] to another provider.
//!
//! Requests use the connected user's token (Authorization Code + PKCE, kept fresh by the
//! server through a [`TokenSource`]) when an account is connected, else app-only client
//! credentials (client id + secret).

use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use jammie_api::{AlbumType, ProviderResults, RemoteAlbum, RemoteArtist, RemoteArtistDetail, RemoteProvider, RemoteTrack};
use jammie_core::cache::ProviderCache;
use jammie_core::http::Http;
use jammie_core::throttle::Throttle;
use jammie_core::{Error, Result};
use serde_json::Value;
use tokio::sync::Mutex;

use crate::sources::TokenSource;
use crate::util::{self, jint, jstr};
use crate::{ParsedUrl, Provider, RemotePlaylist, SearchKinds, UrlKind};

pub const API: &str = "https://api.spotify.com/v1";
pub const ACCOUNTS: &str = "https://accounts.spotify.com";
const TTL: Duration = Duration::from_secs(24 * 3600);

#[derive(Clone)]
pub struct Spotify {
    http: Http,
    cache: ProviderCache,
    client_id: Option<String>,
    client_secret: Option<String>,
    /// Client-credentials token cache.
    token: Arc<Mutex<Option<(String, Instant)>>>,
    user: Option<Arc<dyn TokenSource>>,
    api: String,
    accounts: String,
}

/// Which credentials a bearer token came from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Via {
    User,
    App,
}

impl Spotify {
    pub fn new(client: reqwest::Client, cache: ProviderCache, client_id: Option<String>, client_secret: Option<String>) -> Self {
        let clean = |s: Option<String>| s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        let http = Http::new(client, "spotify").with_throttle(Arc::new(Throttle::per_second(8.0)));
        Self {
            http,
            cache,
            client_id: clean(client_id),
            client_secret: clean(client_secret),
            token: Arc::default(),
            user: None,
            api: API.into(),
            accounts: ACCOUNTS.into(),
        }
    }

    /// Use the connected user's token (preferred over client credentials).
    pub fn with_user_auth(mut self, user: Option<Arc<dyn TokenSource>>) -> Self {
        self.user = user;
        self
    }

    /// Override the API / accounts base URLs (mock servers in tests).
    pub fn with_endpoints(mut self, api: Option<String>, accounts: Option<String>) -> Self {
        if let Some(a) = api.filter(|a| !a.is_empty()) {
            self.api = a.trim_end_matches('/').to_string();
        }
        if let Some(a) = accounts.filter(|a| !a.is_empty()) {
            self.accounts = a.trim_end_matches('/').to_string();
        }
        self
    }

    fn connected_user(&self) -> Option<&Arc<dyn TokenSource>> {
        self.user.as_ref().filter(|u| u.is_connected())
    }

    fn has_app_credentials(&self) -> bool {
        self.client_id.is_some() && self.client_secret.is_some()
    }

    /// A connected account, or client id + secret.
    pub fn is_configured(&self) -> bool {
        self.connected_user().is_some() || self.has_app_credentials()
    }

    /// Requests go through a connected user account (rather than app-only credentials).
    pub fn uses_user_account(&self) -> bool {
        self.connected_user().is_some()
    }

    /// App-only token (client credentials), cached until shortly before it expires.
    async fn app_token(&self) -> Result<String> {
        let (Some(id), Some(secret)) = (&self.client_id, &self.client_secret) else {
            return Err(Error::NotConfigured(
                "Spotify: connect your account, or set the client id and secret (Settings → Integrations)".into(),
            ));
        };
        let mut g = self.token.lock().await;
        if let Some((t, exp)) = g.as_ref()
            && Instant::now() + Duration::from_secs(60) < *exp
        {
            return Ok(t.clone());
        }
        let basic = base64::engine::general_purpose::STANDARD.encode(format!("{id}:{secret}"));
        let url = format!("{}/api/token", self.accounts);
        let v: Value = self
            .http
            .json(|| {
                self.http
                    .client
                    .post(&url)
                    .header("Authorization", format!("Basic {basic}"))
                    .form(&[("grant_type", "client_credentials")])
            })
            .await
            .map_err(|e| match e {
                Error::Upstream { message, .. } if message.contains("invalid_client") => {
                    Error::Unauthorized("Spotify rejected the client id/secret".into())
                }
                e => e,
            })?;
        let t = jstr(&v, "access_token").ok_or_else(|| Error::upstream("spotify", "token response without access_token"))?;
        let ttl = jint(&v, "expires_in").unwrap_or(3600).max(120) as u64;
        *g = Some((t.clone(), Instant::now() + Duration::from_secs(ttl)));
        Ok(t)
    }

    /// Bearer token for the next request: the user's (refreshed when `refresh_user`), falling
    /// back to client credentials when the user token is unavailable and a secret is set.
    async fn bearer(&self, refresh_user: bool) -> Result<(String, Via)> {
        if let Some(u) = self.connected_user() {
            let res = if refresh_user { u.refresh().await } else { u.access_token().await };
            match res {
                Ok(Some(t)) => return Ok((t, Via::User)),
                Ok(None) => {}
                Err(e) if self.has_app_credentials() => {
                    tracing::warn!(error = %e, "spotify user token unavailable; using client credentials");
                }
                Err(e) => return Err(e),
            }
        }
        Ok((self.app_token().await?, Via::App))
    }

    /// GET an API path (or absolute `next` URL), refreshing the token once on 401.
    async fn get(&self, path: impl Into<String> + Send, query: Vec<(&'static str, String)>) -> Result<Value> {
        let path: String = path.into();
        let url = if path.starts_with("https://") || path.starts_with("http://") { path } else { format!("{}{path}", self.api) };
        let mut refresh_user = false;
        for attempt in 0..2 {
            let (token, via) = self.bearer(refresh_user).await?;
            let res = self.http.json(|| self.http.client.get(&url).query(&query).bearer_auth(&token)).await;
            match res {
                Err(Error::Unauthorized(_)) if attempt == 0 => match via {
                    Via::User => refresh_user = true,
                    Via::App => *self.token.lock().await = None,
                },
                r => return r,
            }
        }
        unreachable!()
    }

    /// The connected account's display name (or id), via `GET /me`.
    pub async fn me(&self) -> Result<String> {
        if self.connected_user().is_none() {
            return Err(Error::NotConfigured("no Spotify account is connected".into()));
        }
        let v = self.get("/me", vec![]).await?;
        jstr(&v, "display_name").filter(|n| !n.is_empty()).or_else(|| jstr(&v, "id")).ok_or_else(|| Error::upstream("spotify", "/me without a name"))
    }

    async fn cached(&self, key: &str, path: String, query: Vec<(&'static str, String)>) -> Result<Value> {
        self.cache.get_or_fetch(key, Some(TTL), || self.get(path.clone(), query.clone())).await
    }

    /// Full track objects (with ISRC) for up to 50 ids per request; best effort.
    pub async fn tracks_by_ids(&self, ids: &[String]) -> Result<Vec<RemoteTrack>> {
        let mut out = Vec::new();
        for chunk in ids.chunks(50) {
            let v = self.get("/tracks", vec![("ids", chunk.join(","))]).await?;
            out.extend(v.get("tracks").and_then(Value::as_array).into_iter().flatten().filter_map(parse::track));
        }
        Ok(out)
    }

    async fn fill_isrc(&self, tracks: &mut [RemoteTrack]) {
        let ids: Vec<String> = tracks.iter().filter(|t| t.isrc.is_none()).map(|t| t.id.clone()).collect();
        if ids.is_empty() {
            return;
        }
        match self.tracks_by_ids(&ids).await {
            Ok(full) => {
                for t in tracks.iter_mut() {
                    if let Some(f) = full.iter().find(|f| f.id == t.id) {
                        t.isrc = f.isrc.clone();
                    }
                }
            }
            Err(e) => tracing::debug!("spotify isrc enrichment skipped: {e}"),
        }
    }

    async fn paginate(&self, first: &Value, items_path: &str, cap: usize) -> Result<Vec<Value>> {
        let page = util::jpath(first, items_path).cloned().unwrap_or(Value::Null);
        let mut items = page.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
        let mut next = jstr(&page, "next");
        while let Some(url) = next.take() {
            if items.len() >= cap || !url.starts_with(&self.api) {
                break;
            }
            let v = self.get(url, vec![]).await?;
            items.extend(v.get("items").and_then(Value::as_array).cloned().unwrap_or_default());
            next = jstr(&v, "next");
        }
        Ok(items)
    }
}

#[async_trait::async_trait]
impl Provider for Spotify {
    fn kind(&self) -> RemoteProvider {
        RemoteProvider::Spotify
    }

    fn parse_url(&self, url: &str) -> Option<ParsedUrl> {
        parse_spotify_url(url)
    }

    async fn search(&self, q: &str, kinds: SearchKinds, limit: usize) -> Result<ProviderResults> {
        let mut out = crate::empty_results(RemoteProvider::Spotify);
        let q = q.trim();
        if q.is_empty() {
            return Ok(out);
        }
        let mut types = Vec::new();
        if kinds.tracks {
            types.push("track");
        }
        if kinds.albums {
            types.push("album");
        }
        if kinds.artists {
            types.push("artist");
        }
        let types = types.join(",");
        let limit = limit.clamp(1, 50);
        let key = format!("sp:search:{types}:{limit}:{q}");
        let v = match self.cached(&key, "/search".into(), vec![("q", q.into()), ("type", types.clone()), ("limit", limit.to_string())]).await {
            // Apps in development mode may be capped at a smaller page size.
            Err(Error::Upstream { message, .. }) if message.contains("400") && limit > 10 => {
                self.cached(&format!("sp:search:{types}:10:{q}"), "/search".into(), vec![("q", q.into()), ("type", types), ("limit", "10".into())]).await?
            }
            r => r?,
        };
        out.tracks = parse::items(&v, "tracks").iter().filter_map(parse::track).collect();
        out.albums = parse::items(&v, "albums").iter().filter_map(parse::album).collect();
        out.artists = parse::items(&v, "artists").iter().filter_map(parse::artist).collect();
        Ok(out)
    }

    async fn track(&self, id: &str) -> Result<RemoteTrack> {
        let id = spotify_id(id, "track")?;
        let v = self.cached(&format!("sp:track:{id}"), format!("/tracks/{id}"), vec![]).await?;
        parse::track(&v).ok_or_else(|| Error::not_found(format!("spotify track {id}")))
    }

    async fn album(&self, id: &str) -> Result<RemoteAlbum> {
        let id = spotify_id(id, "album")?;
        let key = format!("sp:album:{id}");
        self.cache
            .get_or_fetch(&key, Some(TTL), || async {
                let v = self.get(format!("/albums/{id}"), vec![]).await?;
                let mut a = parse::album(&v).ok_or_else(|| Error::not_found(format!("spotify album {id}")))?;
                let items = self.paginate(&v, "tracks", 1000).await?;
                a.tracks = items.iter().filter_map(|t| parse::album_track(t, &a)).collect();
                self.fill_isrc(&mut a.tracks).await;
                Ok(a)
            })
            .await
    }

    async fn artist(&self, id: &str) -> Result<RemoteArtistDetail> {
        let id = spotify_id(id, "artist")?;
        let key = format!("sp:artist:{id}");
        self.cache
            .get_or_fetch(&key, Some(TTL), || async {
                let (a, albums, top) = tokio::join!(
                    self.get(format!("/artists/{id}"), vec![]),
                    self.get(
                        format!("/artists/{id}/albums"),
                        vec![("include_groups", "album,single,compilation".into()), ("limit", "50".into())]
                    ),
                    self.get(format!("/artists/{id}/top-tracks"), vec![("market", "US".into())]),
                );
                let artist = parse::artist(&a?).ok_or_else(|| Error::not_found(format!("spotify artist {id}")))?;
                let albums = match albums {
                    Ok(first) => {
                        let wrapped = serde_json::json!({ "albums": first });
                        self.paginate(&wrapped, "albums", 300).await.unwrap_or_default().iter().filter_map(parse::album).collect()
                    }
                    Err(e) => {
                        tracing::debug!("spotify artist albums failed: {e}");
                        vec![]
                    }
                };
                // top-tracks may be unavailable to newer apps; best effort.
                let top_tracks = top
                    .map(|v| v.get("tracks").and_then(Value::as_array).into_iter().flatten().filter_map(parse::track).collect())
                    .unwrap_or_default();
                Ok(RemoteArtistDetail { artist, albums, top_tracks })
            })
            .await
    }

    async fn playlist(&self, id: &str) -> Result<RemotePlaylist> {
        let id = spotify_id(id, "playlist")?;
        let key = format!("sp:playlist:{id}");
        self.cache
            .get_or_fetch(&key, Some(Duration::from_secs(6 * 3600)), || async {
                let v = self.get(format!("/playlists/{id}"), vec![]).await?;
                // The paging object is `tracks` (classic) or `items` (newer API revisions).
                let field = if v.get("tracks").is_some_and(Value::is_object) { "tracks" } else { "items" };
                let entries = self.paginate(&v, field, 10_000).await?;
                let tracks = entries
                    .iter()
                    .filter_map(|e| e.get("track").or_else(|| e.get("item")).filter(|t| !t.is_null()))
                    .filter_map(parse::track)
                    .collect();
                Ok(RemotePlaylist {
                    provider: RemoteProvider::Spotify,
                    id: id.clone(),
                    url: jstr(&v, "external_urls.spotify").unwrap_or_else(|| format!("https://open.spotify.com/playlist/{id}")),
                    title: jstr(&v, "name").unwrap_or_default(),
                    description: jstr(&v, "description").filter(|d| !d.is_empty()).map(|d| html_escape::decode_html_entities(&d).into_owned()),
                    artwork_url: parse::image(&v),
                    owner: jstr(&v, "owner.display_name").or_else(|| jstr(&v, "owner.id")),
                    tracks,
                })
            })
            .await
    }
}

/// Accept a bare id, `spotify:{kind}:{id}` or an open.spotify.com URL.
fn spotify_id(s: &str, kind: &str) -> Result<String> {
    let s = s.trim();
    if let Some(p) = parse_spotify_url(s) {
        return Ok(p.id);
    }
    if !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Ok(s.to_string());
    }
    Err(Error::invalid(format!("not a spotify {kind} id: {s}")))
}

/// `open.spotify.com/[intl-xx/]{track|album|artist|playlist}/{id}` or `spotify:{kind}:{id}`.
pub fn parse_spotify_url(s: &str) -> Option<ParsedUrl> {
    let s = s.trim();
    let (kind, id) = if let Some(rest) = s.strip_prefix("spotify:") {
        let mut it = rest.split(':');
        let kind = it.next()?;
        let id = it.next()?;
        // spotify:user:x:playlist:id
        if kind == "user" {
            let _ = it.next()?;
            ("playlist".to_string(), it.next()?.to_string())
        } else {
            (kind.to_string(), id.to_string())
        }
    } else {
        let u = util::parse_loose_url(s)?;
        let host = u.host_str()?.to_ascii_lowercase();
        if host != "open.spotify.com" && host != "play.spotify.com" {
            return None;
        }
        let segs: Vec<&str> = u.path().trim_matches('/').split('/').filter(|s| !s.is_empty() && !s.starts_with("intl-")).collect();
        match segs.as_slice() {
            [kind, id, ..] if *kind != "user" => (kind.to_string(), id.to_string()),
            ["user", _, "playlist", id, ..] => ("playlist".to_string(), id.to_string()),
            _ => return None,
        }
    };
    let kind = match kind.as_str() {
        "track" => UrlKind::Track,
        "album" => UrlKind::Album,
        "artist" => UrlKind::Artist,
        "playlist" => UrlKind::Playlist,
        _ => return None,
    };
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    Some(ParsedUrl { provider: RemoteProvider::Spotify, kind, id })
}

/// Web API JSON → API types (pure).
pub mod parse {
    use super::*;

    pub fn items(v: &Value, kind: &str) -> Vec<Value> {
        util::jpath(v, &format!("{kind}.items")).and_then(Value::as_array).map(|a| a.iter().filter(|x| !x.is_null()).cloned().collect()).unwrap_or_default()
    }

    pub fn image(v: &Value) -> Option<String> {
        // Images are ordered widest first.
        v.get("images")?.as_array()?.iter().find_map(|i| jstr(i, "url"))
    }

    fn names(v: &Value) -> Vec<String> {
        v.get("artists").and_then(Value::as_array).into_iter().flatten().filter_map(|a| jstr(a, "name")).collect()
    }

    fn year(date: Option<&str>) -> Option<i32> {
        date.and_then(|d| d.get(..4)?.parse().ok())
    }

    fn url(v: &Value, kind: &str, id: &str) -> String {
        jstr(v, "external_urls.spotify").unwrap_or_else(|| format!("https://open.spotify.com/{kind}/{id}"))
    }

    pub fn album_type(v: &Value) -> Option<AlbumType> {
        let n = jint(v, "total_tracks").unwrap_or(0);
        match jstr(v, "album_type").or_else(|| jstr(v, "album_group")).as_deref() {
            // Spotify files EPs under "single".
            Some("single") if n >= 4 => Some(AlbumType::Ep),
            Some(t) => crate::album_type_from_label(t),
            None => None,
        }
    }

    pub fn track(v: &Value) -> Option<RemoteTrack> {
        if jstr(v, "type").as_deref().is_some_and(|t| t != "track") {
            return None;
        }
        let id = jstr(v, "id")?;
        let mut t = crate::remote_track(RemoteProvider::Spotify, id.clone(), url(v, "track", &id), jstr(v, "name")?, names(v));
        t.album = jstr(v, "album.name");
        t.album_id = jstr(v, "album.id");
        t.duration_ms = jint(v, "duration_ms");
        t.artwork_url = v.get("album").and_then(image);
        t.isrc = jstr(v, "external_ids.isrc").map(|s| s.to_ascii_uppercase());
        t.track_number = jint(v, "track_number").map(|n| n as i32);
        t.disc_number = jint(v, "disc_number").map(|n| n as i32);
        t.year = year(jstr(v, "album.release_date").as_deref());
        t.streamable = false;
        Some(t)
    }

    /// Simplified track from an album's tracklist.
    pub fn album_track(v: &Value, album: &RemoteAlbum) -> Option<RemoteTrack> {
        let mut t = track(v)?;
        t.album = Some(album.title.clone());
        t.album_id = Some(album.id.clone());
        t.artwork_url = album.artwork_url.clone();
        t.year = album.year;
        Some(t)
    }

    pub fn album(v: &Value) -> Option<RemoteAlbum> {
        let id = jstr(v, "id")?;
        let artists = names(v);
        let mut a = crate::remote_album(RemoteProvider::Spotify, id.clone(), url(v, "album", &id), jstr(v, "name")?, util::join_artists(&artists));
        a.artist_id = jstr(v, "artists.0.id");
        a.release_date = jstr(v, "release_date");
        a.year = year(a.release_date.as_deref());
        a.artwork_url = image(v);
        a.track_count = jint(v, "total_tracks").map(|n| n as i32);
        a.album_type = album_type(v);
        Some(a)
    }

    pub fn artist(v: &Value) -> Option<RemoteArtist> {
        let id = jstr(v, "id")?;
        Some(RemoteArtist {
            provider: RemoteProvider::Spotify,
            url: url(v, "artist", &id),
            id,
            name: jstr(v, "name")?,
            image_url: image(v),
            followers: jint(v, "followers.total"),
            genres: v.get("genres").and_then(Value::as_array).into_iter().flatten().filter_map(|g| g.as_str().map(str::to_string)).collect(),
            library_artist_id: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Value {
        let p = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    #[test]
    fn urls() {
        let p = parse_spotify_url("https://open.spotify.com/intl-de/track/4uLU6hMCjMI75M1A2tKUQC?si=x").unwrap();
        assert_eq!((p.kind, p.id.as_str()), (UrlKind::Track, "4uLU6hMCjMI75M1A2tKUQC"));
        assert_eq!(parse_spotify_url("spotify:album:1DFixLWuPkv3KT3TnV35m3").unwrap().kind, UrlKind::Album);
        assert_eq!(parse_spotify_url("open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M").unwrap().kind, UrlKind::Playlist);
        assert_eq!(parse_spotify_url("spotify:user:someone:playlist:37i9dQZF1DXcBWIGoYBM5M").unwrap().kind, UrlKind::Playlist);
        assert!(parse_spotify_url("https://open.spotify.com/show/abc").is_none());
        assert!(parse_spotify_url("https://example.com/track/abc").is_none());
        assert_eq!(spotify_id("4uLU6hMCjMI75M1A2tKUQC", "track").unwrap(), "4uLU6hMCjMI75M1A2tKUQC");
        assert!(spotify_id("../x", "track").is_err());
    }

    // Handcrafted from the Web API reference (no credentials available here).
    #[test]
    fn search_and_objects() {
        let v = fixture("sp_search.json");
        let t: Vec<RemoteTrack> = parse::items(&v, "tracks").iter().filter_map(parse::track).collect();
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].title, "Группа крови");
        assert_eq!(t[0].artist, "Кино");
        assert_eq!(t[0].isrc.as_deref(), Some("RUA108800001"));
        assert_eq!(t[0].duration_ms, Some(285_000));
        assert_eq!(t[0].year, Some(1988));
        assert!(!t[0].streamable, "spotify is never streamable");
        assert_eq!(t[1].artist, "Sigur Rós & Steindór Andersen");
        let a: Vec<RemoteAlbum> = parse::items(&v, "albums").iter().filter_map(parse::album).collect();
        assert_eq!(a[0].title, "宇多田ヒカル SINGLE COLLECTION VOL.1");
        assert_eq!(a[0].album_type, Some(AlbumType::Compilation));
        assert_eq!(a[1].album_type, Some(AlbumType::Ep), "4+ track 'single' is an EP");
        let ar: Vec<RemoteArtist> = parse::items(&v, "artists").iter().filter_map(parse::artist).collect();
        assert_eq!(ar[0].name, "Sigur Rós");
        assert_eq!(ar[0].followers, Some(2_000_000));
        assert_eq!(ar[0].genres, vec!["icelandic rock", "post-rock"]);
        assert_eq!(ar[0].image_url.as_deref(), Some("https://i.scdn.co/image/large"));

        let alb = fixture("sp_album.json");
        let album = parse::album(&alb).unwrap();
        let tracks: Vec<RemoteTrack> = parse::items(&alb, "tracks").iter().filter_map(|t| parse::album_track(t, &album)).collect();
        assert_eq!(album.release_date.as_deref(), Some("1988-01-05"));
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[1].track_number, Some(2));
        assert_eq!(tracks[1].album.as_deref(), Some("Группа крови"));
        assert_eq!(tracks[1].artwork_url, album.artwork_url);
    }

    #[tokio::test]
    async fn unconfigured() {
        let s = Spotify::new(jammie_core::http::build_client("t"), ProviderCache::memory_only(), Some("id".into()), None);
        assert!(!s.is_configured());
        assert!(matches!(s.search("x", SearchKinds::ALL, 5).await, Err(Error::NotConfigured(_))));
    }

    /// Token source double: hands out `token-N`, counting refreshes.
    struct FakeTokens {
        connected: bool,
        refreshes: std::sync::atomic::AtomicUsize,
    }

    #[async_trait::async_trait]
    impl TokenSource for FakeTokens {
        fn is_connected(&self) -> bool {
            self.connected
        }
        async fn access_token(&self) -> Result<Option<String>> {
            Ok(Some(format!("token-{}", self.refreshes.load(std::sync::atomic::Ordering::SeqCst))))
        }
        async fn refresh(&self) -> Result<Option<String>> {
            let n = self.refreshes.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            Ok(Some(format!("token-{n}")))
        }
    }

    /// Mock Web API: accepts only `Bearer token-1`, so the first request (token-0) gets a 401
    /// and the client must refresh once.
    fn mock_me(line: &str, head: &str) -> (u16, String) {
        match (line.starts_with("GET /v1/me "), head.contains("authorization: bearer token-1\r\n")) {
            (true, true) => (200, r#"{"id":"u1","display_name":"Marko"}"#.into()),
            (true, false) => (401, r#"{"error":{"status":401,"message":"The access token expired"}}"#.into()),
            _ => (404, "{}".into()),
        }
    }

    #[tokio::test]
    async fn user_token_is_preferred_and_refreshed_on_401() {
        let api = format!("{}/v1", mock::serve(mock_me).await);
        let tokens = Arc::new(FakeTokens { connected: true, refreshes: Default::default() });
        let s = Spotify::new(jammie_core::http::build_client("t"), ProviderCache::memory_only(), Some("id".into()), None)
            .with_user_auth(Some(tokens.clone()))
            .with_endpoints(Some(api), None);
        assert!(s.is_configured(), "a connected account needs no client secret");
        assert!(s.uses_user_account());
        assert_eq!(s.me().await.unwrap(), "Marko");
        assert_eq!(tokens.refreshes.load(std::sync::atomic::Ordering::SeqCst), 1);

        let gone = Arc::new(FakeTokens { connected: false, refreshes: Default::default() });
        let s = Spotify::new(jammie_core::http::build_client("t"), ProviderCache::memory_only(), Some("id".into()), None).with_user_auth(Some(gone));
        assert!(!s.is_configured(), "a disconnected account does not count");
    }

    #[tokio::test]
    #[ignore = "live network; needs JAMMIE_TEST_SPOTIFY_ID/SECRET"]
    async fn live_spotify() {
        let s = Spotify::new(
            jammie_core::http::build_client("jammie-test"),
            ProviderCache::memory_only(),
            std::env::var("JAMMIE_TEST_SPOTIFY_ID").ok(),
            std::env::var("JAMMIE_TEST_SPOTIFY_SECRET").ok(),
        );
        let r = s.search("Кино Группа крови", SearchKinds::ALL, 5).await.unwrap();
        let t = s.track(&r.tracks[0].id).await.unwrap();
        assert!(t.isrc.is_some());
        let a = s.album(t.album_id.as_deref().unwrap()).await.unwrap();
        assert!(!a.tracks.is_empty());
    }
}

/// Minimal HTTP/1.1 mock server for client tests (no network beyond loopback, no extra
/// dependencies): one response per connection.
#[cfg(test)]
pub(crate) mod mock {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Serve `handler(request_line, lowercased_head_and_body) -> (status, json)` on a random
    /// loopback port; returns `http://127.0.0.1:port`.
    pub async fn serve(handler: fn(&str, &str) -> (u16, String)) -> String {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = l.accept().await {
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 8192];
                    loop {
                        match sock.read(&mut chunk).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buf.extend_from_slice(&chunk[..n]),
                        }
                        let text = String::from_utf8_lossy(&buf);
                        if let Some(end) = text.find("\r\n\r\n") {
                            let len = text[..end]
                                .lines()
                                .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
                                .unwrap_or(0);
                            if buf.len() >= end + 4 + len {
                                break;
                            }
                        }
                    }
                    let text = String::from_utf8_lossy(&buf).to_string();
                    let line = text.lines().next().unwrap_or("").to_string();
                    let (status, body) = handler(&line, &text.to_ascii_lowercase());
                    let resp = format!(
                        "HTTP/1.1 {status} Mock\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                    let _ = sock.shutdown().await;
                });
            }
        });
        format!("http://{addr}")
    }
}
