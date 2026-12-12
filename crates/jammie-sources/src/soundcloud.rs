//! SoundCloud, with credentials the operator supplies in settings:
//!
//! * **Connected account** (OAuth 2.1 + PKCE with the operator's own SoundCloud app): the
//!   official API (`api.soundcloud.com`) with the user's token, kept fresh by the server through
//!   a [`TokenSource`].
//! * Otherwise api-v2 with a `client_id` and/or a manually copied OAuth token.
//!
//! Jammie does not extract SoundCloud's internal web client id. Without credentials, SoundCloud
//! search/metadata is unavailable (`Error::NotConfigured`); pasting a SoundCloud URL still works
//! for downloads/streams through yt-dlp.

use std::sync::Arc;
use std::time::Duration;

use jammie_api::{ProviderResults, RemoteAlbum, RemoteArtist, RemoteArtistDetail, RemoteProvider, RemoteTrack};
use jammie_core::cache::ProviderCache;
use jammie_core::http::Http;
use jammie_core::throttle::Throttle;
use jammie_core::{Error, Result};
use serde_json::Value;

use crate::sources::TokenSource;
use crate::util::{self, jint, jstr};
use crate::{ParsedUrl, Provider, RemotePlaylist, SearchKinds, UrlKind};

const API: &str = "https://api-v2.soundcloud.com";
/// Official API (used with a connected account).
pub const PUBLIC_API: &str = "https://api.soundcloud.com";
const TTL: Duration = Duration::from_secs(24 * 3600);

#[derive(Clone)]
pub struct SoundCloud {
    http: Http,
    cache: ProviderCache,
    client_id: Option<String>,
    oauth_token: Option<String>,
    user: Option<Arc<dyn TokenSource>>,
    public_api: String,
}

impl SoundCloud {
    pub fn new(client: reqwest::Client, cache: ProviderCache, client_id: Option<String>, oauth_token: Option<String>) -> Self {
        let clean = |s: Option<String>| s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        let http = Http::new(client, "soundcloud").with_throttle(Arc::new(Throttle::per_second(4.0)));
        Self { http, cache, client_id: clean(client_id), oauth_token: clean(oauth_token), user: None, public_api: PUBLIC_API.into() }
    }

    /// Use a connected account (official API) instead of api-v2.
    pub fn with_user_auth(mut self, user: Option<Arc<dyn TokenSource>>) -> Self {
        self.user = user;
        self
    }

    /// Override the official API base URL (mock servers in tests).
    pub fn with_api_base(mut self, base: Option<String>) -> Self {
        if let Some(b) = base.filter(|b| !b.is_empty()) {
            self.public_api = b.trim_end_matches('/').to_string();
        }
        self
    }

    fn connected_user(&self) -> Option<&Arc<dyn TokenSource>> {
        self.user.as_ref().filter(|u| u.is_connected())
    }

    /// Credentials present (search/metadata available).
    pub fn is_configured(&self) -> bool {
        self.connected_user().is_some() || self.client_id.is_some() || self.oauth_token.is_some()
    }

    pub fn has_oauth(&self) -> bool {
        self.connected_user().is_some() || self.oauth_token.is_some()
    }

    /// Requests go through a connected account and the official API.
    pub fn uses_user_account(&self) -> bool {
        self.connected_user().is_some()
    }

    /// Search endpoint and extra query for `tracks` / `albums` / `users`.
    fn search_path(&self, kind: &str) -> (String, Vec<(&'static str, String)>) {
        if self.uses_user_account() {
            let path = match kind {
                "albums" => "/playlists",
                "users" => "/users",
                _ => "/tracks",
            };
            (path.to_string(), vec![("linked_partitioning", "true".into())])
        } else {
            (format!("/search/{kind}"), vec![])
        }
    }

    async fn get(&self, path: impl Into<String> + Send, query: Vec<(&'static str, String)>) -> Result<Value> {
        let path: String = path.into();
        if let Some(user) = self.connected_user() {
            let url = if path.starts_with("http") { path } else { format!("{}{path}", self.public_api) };
            for attempt in 0..2 {
                let token = if attempt == 0 { user.access_token().await? } else { user.refresh().await? };
                let token = token.ok_or_else(|| Error::NotConfigured("SoundCloud account is not connected".into()))?;
                let res = self
                    .http
                    .json(|| {
                        self.http
                            .client
                            .get(&url)
                            .query(&query)
                            .header("Accept", "application/json; charset=utf-8")
                            .header("Authorization", format!("OAuth {token}"))
                    })
                    .await;
                match res {
                    Err(Error::Unauthorized(_)) if attempt == 0 => continue,
                    r => return r,
                }
            }
            unreachable!()
        }
        if !self.is_configured() {
            return Err(Error::NotConfigured(
                "SoundCloud needs a connected account, a client id or an OAuth token (Settings → Integrations)".into(),
            ));
        }
        let url = if path.starts_with("http") { path.to_string() } else { format!("{API}{path}") };
        let mut q: Vec<(String, String)> = query.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
        if let Some(id) = &self.client_id {
            q.push(("client_id".into(), id.clone()));
        }
        self.http
            .json(|| {
                let mut r = self.http.client.get(&url).query(&q).header("Accept", "application/json");
                if let Some(t) = &self.oauth_token {
                    r = r.header("Authorization", format!("OAuth {t}"));
                }
                r
            })
            .await
    }

    /// The connected account's username (`GET /me` on the official API).
    pub async fn me(&self) -> Result<String> {
        if !self.uses_user_account() {
            return Err(Error::NotConfigured("no SoundCloud account is connected".into()));
        }
        let v = self.get("/me", vec![]).await?;
        jstr(&v, "username").or_else(|| jstr(&v, "full_name")).or_else(|| jstr(&v, "permalink")).ok_or_else(|| Error::upstream("soundcloud", "/me without a username"))
    }

    /// Resolve a soundcloud.com permalink to its API object.
    pub async fn resolve(&self, url: &str) -> Result<Value> {
        let key = format!("sc:resolve:{url}");
        self.cache.get_or_fetch(&key, Some(TTL), || self.get("/resolve", vec![("url", url.to_string())])).await
    }

    async fn object(&self, kind: &str, id: &str) -> Result<Value> {
        if id.starts_with("http") || id.contains("soundcloud.com") {
            let u = util::parse_loose_url(id).map(|u| u.to_string()).unwrap_or_else(|| id.to_string());
            return self.resolve(&u).await;
        }
        let key = format!("sc:{kind}:{id}");
        self.cache.get_or_fetch(&key, Some(TTL), || self.get(format!("/{kind}/{id}"), vec![])).await
    }

    /// Fill in tracks that playlists return as id-only stubs.
    async fn hydrate_tracks(&self, tracks: &[Value]) -> Result<Vec<Value>> {
        let missing: Vec<String> = tracks
            .iter()
            .filter(|t| t.get("title").is_none())
            .filter_map(|t| jint(t, "id").map(|i| i.to_string()))
            .collect();
        let mut full: std::collections::HashMap<String, Value> = std::collections::HashMap::new();
        for chunk in missing.chunks(50) {
            let v = self.get("/tracks", vec![("ids", chunk.join(","))]).await?;
            for t in v.as_array().cloned().unwrap_or_default() {
                if let Some(id) = jint(&t, "id") {
                    full.insert(id.to_string(), t);
                }
            }
        }
        Ok(tracks
            .iter()
            .filter_map(|t| {
                if t.get("title").is_some() {
                    Some(t.clone())
                } else {
                    jint(t, "id").and_then(|id| full.get(&id.to_string()).cloned())
                }
            })
            .collect())
    }
}

#[async_trait::async_trait]
impl Provider for SoundCloud {
    fn kind(&self) -> RemoteProvider {
        RemoteProvider::Soundcloud
    }

    fn parse_url(&self, url: &str) -> Option<ParsedUrl> {
        parse_soundcloud_url(url)
    }

    async fn search(&self, q: &str, kinds: SearchKinds, limit: usize) -> Result<ProviderResults> {
        let mut out = crate::empty_results(RemoteProvider::Soundcloud);
        let q = q.trim();
        if q.is_empty() {
            return Ok(out);
        }
        let lim = limit.clamp(1, 50).to_string();
        let flavour = if self.uses_user_account() { "v1" } else { "v2" };
        let search = |kind: &'static str| {
            let lim = lim.clone();
            async move {
                let key = format!("sc:search:{flavour}:{kind}:{lim}:{q}");
                let (path, mut query) = self.search_path(kind);
                query.push(("q", q.to_string()));
                query.push(("limit", lim));
                self.cache.get_or_fetch(&key, Some(TTL), || self.get(path.clone(), query.clone())).await
            }
        };
        if kinds.tracks {
            out.tracks = parse::search_tracks(&search("tracks").await?);
        }
        if kinds.albums {
            out.albums = parse::search_albums(&search("albums").await?);
        }
        if kinds.artists {
            out.artists = parse::search_users(&search("users").await?);
        }
        Ok(out)
    }

    async fn track(&self, id: &str) -> Result<RemoteTrack> {
        let v = self.object("tracks", id).await?;
        parse::track(&v).ok_or_else(|| Error::not_found(format!("soundcloud track {id}")))
    }

    async fn album(&self, id: &str) -> Result<RemoteAlbum> {
        let mut v = self.object("playlists", id).await?;
        if let Some(tracks) = v.get("tracks").and_then(Value::as_array).cloned() {
            v["tracks"] = Value::Array(self.hydrate_tracks(&tracks).await?);
        }
        parse::album(&v).ok_or_else(|| Error::not_found(format!("soundcloud set {id}")))
    }

    async fn artist(&self, id: &str) -> Result<RemoteArtistDetail> {
        let user = self.object("users", id).await?;
        let artist = parse::user(&user).ok_or_else(|| Error::not_found(format!("soundcloud user {id}")))?;
        let uid = artist.id.clone();
        // The official API has no albums/top-tracks lists: playlists and uploads instead.
        let (albums_path, top_path) = if self.uses_user_account() {
            (format!("/users/{uid}/playlists"), format!("/users/{uid}/tracks"))
        } else {
            (format!("/users/{uid}/albums"), format!("/users/{uid}/toptracks"))
        };
        let (albums, tracks) = tokio::join!(
            self.get(albums_path, vec![("limit", "50".into())]),
            self.get(top_path, vec![("limit", "20".into())]),
        );
        let albums = albums.map(|v| parse::search_albums(&v)).unwrap_or_default();
        let top_tracks = match tracks {
            Ok(v) => parse::search_tracks(&v),
            Err(_) => self
                .get(&format!("/users/{uid}/tracks"), vec![("limit", "20".into())])
                .await
                .map(|v| parse::search_tracks(&v))
                .unwrap_or_default(),
        };
        Ok(RemoteArtistDetail { artist, albums, top_tracks })
    }

    async fn playlist(&self, id: &str) -> Result<RemotePlaylist> {
        let mut v = self.object("playlists", id).await?;
        if let Some(tracks) = v.get("tracks").and_then(Value::as_array).cloned() {
            v["tracks"] = Value::Array(self.hydrate_tracks(&tracks).await?);
        }
        let album = parse::album(&v).ok_or_else(|| Error::not_found(format!("soundcloud playlist {id}")))?;
        Ok(RemotePlaylist {
            provider: RemoteProvider::Soundcloud,
            id: album.id,
            url: album.url,
            title: album.title,
            description: jstr(&v, "description"),
            artwork_url: album.artwork_url,
            owner: Some(album.artist),
            tracks: album.tracks,
        })
    }
}

/// Recognise soundcloud.com URLs. Sets are reported as playlists (albums are sets too; use
/// [`Provider::album`] on them to get `album_type`). `id` is the canonical URL.
pub fn parse_soundcloud_url(s: &str) -> Option<ParsedUrl> {
    let u = util::parse_loose_url(s)?;
    let host = u.host_str()?.to_ascii_lowercase();
    if !(host == "soundcloud.com" || host == "www.soundcloud.com" || host == "m.soundcloud.com" || host == "on.soundcloud.com") {
        return None;
    }
    let segs: Vec<&str> = u.path().trim_matches('/').split('/').filter(|s| !s.is_empty()).collect();
    let canonical = |n: usize| format!("https://soundcloud.com/{}", segs[..n].join("/"));
    let mk = |kind, id| Some(ParsedUrl { provider: RemoteProvider::Soundcloud, kind, id });
    if host == "on.soundcloud.com" {
        // Short links need resolution; treat as a track URL (yt-dlp/resolve follow the redirect).
        return mk(UrlKind::Track, u.to_string());
    }
    const RESERVED: &[&str] = &["discover", "search", "stream", "you", "charts", "upload", "settings", "pages", "tags", "people"];
    match segs.as_slice() {
        [user] if !RESERVED.contains(user) => mk(UrlKind::Artist, canonical(1)),
        [user, "sets", _set, ..] if !RESERVED.contains(user) => mk(UrlKind::Playlist, canonical(3)),
        [user, "albums" | "tracks" | "sets" | "popular-tracks" | "reposts" | "likes"] if !RESERVED.contains(user) => {
            mk(UrlKind::Artist, canonical(1))
        }
        [user, _track, ..] if !RESERVED.contains(user) => mk(UrlKind::Track, canonical(2)),
        _ => None,
    }
}

/// api-v2 JSON → API types (pure).
pub mod parse {
    use super::*;

    fn artwork(v: &Value) -> Option<String> {
        jstr(v, "artwork_url")
            .or_else(|| jstr(v, "user.avatar_url"))
            .map(|u| u.replace("-large.", "-t500x500."))
    }

    fn year(v: &Value) -> Option<i32> {
        ["release_date", "display_date", "published_at", "created_at"]
            .iter()
            .find_map(|k| jstr(v, k))
            .and_then(|d| d.get(..4)?.parse().ok())
    }

    pub fn track(v: &Value) -> Option<RemoteTrack> {
        if jstr(v, "kind").as_deref().is_some_and(|k| k != "track") {
            return None;
        }
        let id = jint(v, "id")?.to_string();
        let title = jstr(v, "title")?;
        let artist = jstr(v, "publisher_metadata.artist").or_else(|| jstr(v, "user.username")).unwrap_or_default();
        let url = jstr(v, "permalink_url").unwrap_or_else(|| format!("https://api.soundcloud.com/tracks/{id}"));
        let mut t = crate::remote_track(RemoteProvider::Soundcloud, id, url, title, vec![artist]);
        t.album = jstr(v, "publisher_metadata.album_title").or_else(|| jstr(v, "publisher_metadata.release_title"));
        t.isrc = jstr(v, "publisher_metadata.isrc");
        t.duration_ms = jint(v, "full_duration").or_else(|| jint(v, "duration"));
        t.artwork_url = artwork(v);
        t.year = year(v);
        let policy = jstr(v, "policy").unwrap_or_default();
        // api-v2: `policy`; official API: `access` (playable | preview | blocked).
        let access = jstr(v, "access").unwrap_or_default();
        t.streamable = v.get("streamable").and_then(Value::as_bool).unwrap_or(true) && policy != "BLOCK" && access != "blocked";
        Some(t)
    }

    pub fn search_tracks(v: &Value) -> Vec<RemoteTrack> {
        collection(v).iter().filter_map(track).collect()
    }

    fn collection(v: &Value) -> Vec<Value> {
        match v {
            Value::Array(a) => a.clone(),
            _ => v.get("collection").and_then(Value::as_array).cloned().unwrap_or_default(),
        }
    }

    pub fn album(v: &Value) -> Option<RemoteAlbum> {
        if jstr(v, "kind").as_deref().is_some_and(|k| k != "playlist" && k != "system-playlist") {
            return None;
        }
        let id = jint(v, "id").map(|i| i.to_string()).or_else(|| jstr(v, "urn"))?;
        let title = jstr(v, "title")?;
        let artist = jstr(v, "user.username").unwrap_or_default();
        let url = jstr(v, "permalink_url").unwrap_or_else(|| format!("https://api.soundcloud.com/playlists/{id}"));
        let mut a = crate::remote_album(RemoteProvider::Soundcloud, id.clone(), url, title.clone(), artist);
        a.artist_id = jint(v, "user.id").map(|i| i.to_string());
        a.year = year(v);
        a.release_date = jstr(v, "release_date").and_then(|d| d.get(..10).map(str::to_string));
        a.artwork_url = artwork(v);
        a.track_count = jint(v, "track_count").map(|n| n as i32);
        let set_type = jstr(v, "set_type").unwrap_or_default();
        a.album_type = crate::album_type_from_label(&set_type);
        let tracks: Vec<RemoteTrack> = v
            .get("tracks")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(track)
            .enumerate()
            .map(|(i, mut t)| {
                t.track_number = Some(i as i32 + 1);
                t.album.get_or_insert_with(|| title.clone());
                t.album_id = Some(id.clone());
                t
            })
            .collect();
        if a.track_count.is_none() && !tracks.is_empty() {
            a.track_count = Some(tracks.len() as i32);
        }
        if a.album_type.is_none() && v.get("is_album").and_then(Value::as_bool) == Some(true) {
            a.album_type = crate::album_type_from_count(a.track_count.unwrap_or(0) as usize);
        }
        a.tracks = tracks;
        Some(a)
    }

    pub fn search_albums(v: &Value) -> Vec<RemoteAlbum> {
        collection(v).iter().filter_map(album).collect()
    }

    pub fn user(v: &Value) -> Option<RemoteArtist> {
        if jstr(v, "kind").as_deref().is_some_and(|k| k != "user") {
            return None;
        }
        let id = jint(v, "id")?.to_string();
        Some(RemoteArtist {
            provider: RemoteProvider::Soundcloud,
            url: jstr(v, "permalink_url").unwrap_or_else(|| format!("https://api.soundcloud.com/users/{id}")),
            id,
            name: jstr(v, "username").or_else(|| jstr(v, "full_name"))?,
            image_url: jstr(v, "avatar_url").map(|u| u.replace("-large.", "-t500x500.")),
            followers: jint(v, "followers_count"),
            genres: vec![],
            library_artist_id: None,
        })
    }

    pub fn search_users(v: &Value) -> Vec<RemoteArtist> {
        collection(v).iter().filter_map(user).collect()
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
        let p = parse_soundcloud_url("https://soundcloud.com/forss/flickermood?in=x").unwrap();
        assert_eq!((p.kind, p.id.as_str()), (UrlKind::Track, "https://soundcloud.com/forss/flickermood"));
        let p = parse_soundcloud_url("soundcloud.com/forss/sets/soulhack").unwrap();
        assert_eq!(p.kind, UrlKind::Playlist);
        let p = parse_soundcloud_url("https://soundcloud.com/forss").unwrap();
        assert_eq!(p.kind, UrlKind::Artist);
        let p = parse_soundcloud_url("https://soundcloud.com/forss/albums").unwrap();
        assert_eq!(p.kind, UrlKind::Artist);
        assert!(parse_soundcloud_url("https://soundcloud.com/discover").is_none());
        assert!(parse_soundcloud_url("https://example.com/forss/x").is_none());
    }

    // Fixture handcrafted from the documented api-v2 shapes (no credentials available here).
    #[test]
    fn search_shapes() {
        let tracks = parse::search_tracks(&fixture("sc_search_tracks.json"));
        assert_eq!(tracks.len(), 2);
        let t = &tracks[0];
        assert_eq!(t.title, "Группа крови");
        assert_eq!(t.artist, "Кино");
        assert_eq!(t.isrc.as_deref(), Some("RUA001234567"));
        assert_eq!(t.duration_ms, Some(285_000));
        assert_eq!(t.year, Some(1988));
        assert!(t.artwork_url.as_deref().unwrap().contains("t500x500"));
        assert!(!tracks[1].streamable, "BLOCK policy is not streamable");
        let albums = parse::search_albums(&fixture("sc_search_albums.json"));
        assert_eq!(albums[0].album_type, Some(jammie_api::AlbumType::Album));
        assert_eq!(albums[0].tracks.len(), 2);
        assert_eq!(albums[0].tracks[1].track_number, Some(2));
        assert_eq!(albums[0].artist, "Sigur Rós");
        let users = parse::search_users(&fixture("sc_search_users.json"));
        assert_eq!(users[0].name, "Sigur Rós");
        assert_eq!(users[0].followers, Some(120_000));
    }

    #[tokio::test]
    async fn unconfigured_errors_cleanly() {
        let sc = SoundCloud::new(jammie_core::http::build_client("t"), ProviderCache::memory_only(), None, Some("  ".into()));
        assert!(!sc.is_configured());
        let e = sc.search("x", SearchKinds::ALL, 5).await.unwrap_err();
        assert!(matches!(e, Error::NotConfigured(_)));
    }

    struct Connected;

    #[async_trait::async_trait]
    impl TokenSource for Connected {
        fn is_connected(&self) -> bool {
            true
        }
        async fn access_token(&self) -> Result<Option<String>> {
            Ok(Some("user-token".into()))
        }
        async fn refresh(&self) -> Result<Option<String>> {
            Ok(Some("user-token".into()))
        }
    }

    /// Official API mock: wants `Authorization: OAuth user-token`, no client_id.
    fn mock_api(line: &str, head: &str) -> (u16, String) {
        if !head.contains("authorization: oauth user-token\r\n") || line.contains("client_id=") {
            return (401, r#"{"code":401,"message":"invalid token"}"#.into());
        }
        if line.starts_with("GET /me ") {
            (200, r#"{"kind":"user","id":7,"username":"forss","permalink":"forss"}"#.into())
        } else if line.starts_with("GET /tracks?") && line.contains("linked_partitioning=true") && line.contains("q=flickermood") {
            (
                200,
                r#"{"collection":[{"kind":"track","id":1,"title":"Flickermood","access":"playable","user":{"username":"Forss"}},{"kind":"track","id":2,"title":"Blocked","access":"blocked","user":{"username":"Forss"}}],"next_href":null}"#.into(),
            )
        } else {
            (404, "{}".into())
        }
    }

    #[tokio::test]
    async fn connected_account_uses_the_official_api() {
        let base = crate::spotify::mock::serve(mock_api).await;
        let sc = SoundCloud::new(jammie_core::http::build_client("t"), ProviderCache::memory_only(), Some("app-id".into()), Some("pasted".into()))
            .with_user_auth(Some(Arc::new(Connected)))
            .with_api_base(Some(base));
        assert!(sc.is_configured() && sc.uses_user_account() && sc.has_oauth());
        assert_eq!(sc.me().await.unwrap(), "forss");
        let r = sc.search("flickermood", SearchKinds::TRACKS, 5).await.unwrap();
        assert_eq!(r.tracks.len(), 2);
        assert_eq!(r.tracks[0].title, "Flickermood");
        assert!(r.tracks[0].streamable);
        assert!(!r.tracks[1].streamable, "access=blocked");
    }

    #[tokio::test]
    #[ignore = "live network; needs JAMMIE_TEST_SC_CLIENT_ID or JAMMIE_TEST_SC_OAUTH"]
    async fn live_soundcloud() {
        let sc = SoundCloud::new(
            jammie_core::http::build_client("jammie-test"),
            ProviderCache::memory_only(),
            std::env::var("JAMMIE_TEST_SC_CLIENT_ID").ok(),
            std::env::var("JAMMIE_TEST_SC_OAUTH").ok(),
        );
        let r = sc.search("Кино", SearchKinds::ALL, 5).await.unwrap();
        assert!(!r.tracks.is_empty());
        let t = sc.track(&r.tracks[0].url).await.unwrap();
        assert_eq!(t.id, r.tracks[0].id);
    }
}
