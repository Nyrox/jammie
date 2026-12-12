//! Jellyfin import: connect (API key or username/password), enumerate music libraries, download
//! the original files (`/Items/{id}/Download`), carry over metadata, play counts, favourites,
//! ratings and playlists. Re-running is cheap and idempotent: tracks already imported from the
//! same Jellyfin item are not downloaded again (their user data is refreshed).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::time::Duration;

use futures::StreamExt;
use jammie_api::{CreatePlaylist, JellyfinConnect, JellyfinImportRequest, JellyfinLibrary, JellyfinServerInfo, JellyfinUser};
use jammie_core::{Error, Result, ids, time};
use reqwest::{Method, StatusCode};
use rusqlite::{OptionalExtension, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::AsyncWriteExt;

use super::file::{self, ExternalRef, Hints, ImportReport, ImportSession};
use crate::jobs::{EnqueueOpts, JobCtx};
use crate::playlists::{self, NewItem};
use crate::state::AppState;

pub const KIND_IMPORT: &str = "import.jellyfin";
pub const KIND_ALBUM: &str = "import.jellyfin_album";

const PAGE: usize = 500;
const LOOSE_CHUNK: usize = 50;
const ITEM_FIELDS: &str = "ProviderIds,Genres,Path,MediaSources,ParentId,DateCreated,PremiereDate,ProductionYear,AlbumArtists,ArtistItems";

/// Credentials kept in job payloads (an access token — never the password).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JfConn {
    pub url: String,
    pub token: String,
    pub user_id: String,
}

/// Payload of `import.jellyfin`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JellyfinJob {
    pub conn: JfConn,
    #[serde(default)]
    pub server_id: String,
    #[serde(default)]
    pub server_name: String,
    #[serde(default)]
    pub library_ids: Vec<String>,
    #[serde(default)]
    pub import_play_counts: bool,
    #[serde(default)]
    pub import_favorites: bool,
    #[serde(default)]
    pub import_playlists: bool,
}

/// Payload of `import.jellyfin_album`: one album's tracks (or a chunk of album-less tracks).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JellyfinAlbumJob {
    pub conn: JfConn,
    pub title: String,
    pub tracks: Vec<JfTrack>,
    #[serde(default)]
    pub import_play_counts: bool,
    #[serde(default)]
    pub import_favorites: bool,
}

/// Condensed Jellyfin audio item.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct JfTrack {
    pub id: String,
    pub name: Option<String>,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub album_id: Option<String>,
    pub album_artist: Option<String>,
    /// (name, jellyfin id)
    pub album_artists: Vec<(String, String)>,
    pub index: Option<i32>,
    pub disc: Option<i32>,
    pub year: Option<i32>,
    pub premiere_date: Option<String>,
    pub genres: Vec<String>,
    pub provider_ids: BTreeMap<String, String>,
    pub path: Option<String>,
    pub container: Option<String>,
    pub size: Option<i64>,
    pub has_album_image: bool,
    pub has_image: bool,
    pub play_count: Option<i64>,
    pub last_played: Option<i64>,
    pub favorite: bool,
    pub rating: Option<i32>,
}

// ------------------------------------------------------------------------------------------
// Wire types
// ------------------------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct JfNameId {
    name: Option<String>,
    id: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct JfUserData {
    play_count: Option<i64>,
    is_favorite: bool,
    last_played_date: Option<String>,
    rating: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct JfMediaSource {
    size: Option<i64>,
    container: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct JfItem {
    id: String,
    name: Option<String>,
    #[serde(rename = "Type")]
    kind: Option<String>,
    album: Option<String>,
    album_id: Option<String>,
    album_artist: Option<String>,
    album_artists: Vec<JfNameId>,
    artists: Vec<String>,
    index_number: Option<i32>,
    parent_index_number: Option<i32>,
    production_year: Option<i32>,
    premiere_date: Option<String>,
    genres: Vec<String>,
    provider_ids: HashMap<String, Option<String>>,
    user_data: Option<JfUserData>,
    path: Option<String>,
    container: Option<String>,
    media_sources: Vec<JfMediaSource>,
    media_type: Option<String>,
    collection_type: Option<String>,
    image_tags: HashMap<String, String>,
    album_primary_image_tag: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct JfPage {
    items: Vec<JfItem>,
    total_record_count: Option<i64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct JfSystemInfo {
    server_name: Option<String>,
    version: Option<String>,
    id: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct JfUser {
    id: String,
    name: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct JfAuth {
    user: JfUser,
    access_token: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct JfVirtualFolder {
    name: String,
    item_id: Option<String>,
    collection_type: Option<String>,
}

/// Parse Jellyfin timestamps (`2023-05-01T12:34:56.1234567Z`) to Unix ms.
pub fn parse_jf_date(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.len() < 19 || s.starts_with("0001") {
        return None;
    }
    let num = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (h, mi, se) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    // Days from civil (Howard Hinnant).
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 86_400) + h * 3600 + mi * 60 + se) * 1000)
}

// ------------------------------------------------------------------------------------------
// Client
// ------------------------------------------------------------------------------------------

pub struct Client {
    http: reqwest::Client,
    base: String,
    token: Option<String>,
}

/// Normalise a server URL (`jellyfin.local:8096/` → `http://jellyfin.local:8096`).
pub fn normalize_url(raw: &str) -> Result<String> {
    let raw = raw.trim().trim_end_matches('/');
    if raw.is_empty() {
        return Err(Error::invalid("Jellyfin URL is required"));
    }
    let with_scheme = if raw.contains("://") { raw.to_string() } else { format!("http://{raw}") };
    let u = url::Url::parse(&with_scheme).map_err(|_| Error::invalid("invalid Jellyfin URL"))?;
    if !matches!(u.scheme(), "http" | "https") || u.host_str().is_none() {
        return Err(Error::invalid("Jellyfin URL must be http(s)"));
    }
    Ok(with_scheme.trim_end_matches('/').to_string())
}

impl Client {
    pub fn new(http: reqwest::Client, url: &str, token: Option<String>) -> Result<Self> {
        Ok(Client { http, base: normalize_url(url)?, token })
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    fn auth_header(&self) -> String {
        let mut h = format!(
            "MediaBrowser Client=\"Jammie\", Device=\"Jammie Server\", DeviceId=\"jammie-import\", Version=\"{}\"",
            env!("CARGO_PKG_VERSION")
        );
        if let Some(t) = &self.token {
            h.push_str(&format!(", Token=\"{t}\""));
        }
        h
    }

    fn request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        let mut rb = self.http.request(method, format!("{}{}", self.base, path)).header("Authorization", self.auth_header());
        if let Some(t) = &self.token {
            rb = rb.header("X-Emby-Token", t);
        }
        rb
    }

    fn status_error(status: StatusCode, what: &str) -> Error {
        match status {
            StatusCode::UNAUTHORIZED => Error::Unauthorized("Jellyfin rejected the credentials".into()),
            StatusCode::FORBIDDEN => Error::Forbidden(format!("Jellyfin denied access to {what}")),
            StatusCode::NOT_FOUND => Error::not_found(format!("Jellyfin {what}")),
            s => Error::upstream("jellyfin", format!("{what}: HTTP {s}")),
        }
    }

    async fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, String)]) -> Result<T> {
        let resp = self.request(Method::GET, path).query(query).send().await?;
        if !resp.status().is_success() {
            return Err(Self::status_error(resp.status(), path));
        }
        let bytes = resp.bytes().await?;
        serde_json::from_slice(&bytes).map_err(|e| Error::upstream("jellyfin", format!("unexpected response from {path}: {e}")))
    }

    pub async fn authenticate(&mut self, username: &str, password: &str) -> Result<(String, String)> {
        let body = serde_json::json!({ "Username": username, "Pw": password });
        let resp = self.request(Method::POST, "/Users/AuthenticateByName").json(&body).send().await?;
        if !resp.status().is_success() {
            return Err(Self::status_error(resp.status(), "login"));
        }
        let a: JfAuth = resp.json().await.map_err(|e| Error::upstream("jellyfin", format!("login response: {e}")))?;
        if a.access_token.is_empty() {
            return Err(Error::upstream("jellyfin", "login returned no token"));
        }
        self.token = Some(a.access_token.clone());
        Ok((a.user.id, a.access_token))
    }

    async fn items(&self, query: &[(&str, String)]) -> Result<JfPage> {
        self.get("/Items", query).await
    }

    /// Stream an item's original file into `dest`.
    pub async fn download(&self, item_id: &str, dest: &Path, cancel: &tokio_util::sync::CancellationToken) -> Result<u64> {
        let mut resp = self.request(Method::GET, &format!("/Items/{item_id}/Download")).timeout(Duration::from_secs(3600)).send().await?;
        if matches!(resp.status(), StatusCode::FORBIDDEN | StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED) {
            // Download permission off: the static stream is the same bytes.
            resp = self
                .request(Method::GET, &format!("/Audio/{item_id}/stream"))
                .query(&[("static", "true")])
                .timeout(Duration::from_secs(3600))
                .send()
                .await?;
        }
        if !resp.status().is_success() {
            return Err(Self::status_error(resp.status(), "download"));
        }
        let tmp = dest.with_extension("part");
        let mut f = tokio::fs::File::create(&tmp).await?;
        let mut stream = resp.bytes_stream();
        let mut n = 0u64;
        let res: Result<()> = async {
            while let Some(chunk) = stream.next().await {
                if cancel.is_cancelled() {
                    return Err(Error::Cancelled);
                }
                let chunk = chunk?;
                n += chunk.len() as u64;
                f.write_all(&chunk).await?;
            }
            f.flush().await?;
            Ok(())
        }
        .await;
        drop(f);
        if let Err(e) = res {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(e);
        }
        if n == 0 {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(Error::upstream("jellyfin", "empty download"));
        }
        tokio::fs::rename(&tmp, dest).await?;
        Ok(n)
    }
}

/// Validate credentials and describe the server. `api_key` accepts a server API key or a user
/// access token (Quick Connect); otherwise username/password log in. Returns the info, a
/// token-based connection (`user_id` = the token's/logged-in user, else the first user) and the
/// server id.
pub async fn connect(s: &AppState, req: &JellyfinConnect) -> Result<(JellyfinServerInfo, JfConn, String)> {
    let mut client = Client::new(s.http.clone(), &req.url, None)?;
    let mut login_user: Option<String> = None;
    let api_key = req.api_key.as_deref().map(str::trim).filter(|k| !k.is_empty());
    let username = req.username.as_deref().map(str::trim).filter(|u| !u.is_empty());
    match (api_key, username) {
        (Some(k), _) => client.token = Some(k.to_string()),
        (None, Some(u)) => {
            let (uid, _) = client.authenticate(u, req.password.as_deref().unwrap_or("")).await?;
            login_user = Some(uid);
        }
        (None, None) => return Err(Error::invalid("an API key or a username is required")),
    }
    let info: JfSystemInfo = client.get("/System/Info", &[]).await?;

    // `api_key` may be a server API key (no user) or a user access token (e.g. from Quick
    // Connect): `/Users/Me` tells them apart and preselects the token's user.
    let me: Option<JfUser> = client.get::<JfUser>("/Users/Me", &[]).await.ok().filter(|u| !u.id.is_empty());
    if login_user.is_none() {
        login_user = me.as_ref().map(|u| u.id.clone());
    }

    // Users: all (API key / admin), else just the token's user.
    let users: Vec<JellyfinUser> = match client.get::<Vec<JfUser>>("/Users", &[]).await {
        Ok(v) if !v.is_empty() => v.into_iter().map(|u| JellyfinUser { id: u.id, name: u.name }).collect(),
        other => match me {
            Some(u) => vec![JellyfinUser { id: u.id, name: u.name }],
            None => return Err(other.err().unwrap_or_else(|| Error::upstream("jellyfin", "no users visible to these credentials"))),
        },
    };
    let user_id = login_user.clone().or_else(|| users.first().map(|u| u.id.clone()));

    // Libraries: server-wide (admin) or the user's views.
    let mut libraries: Vec<JellyfinLibrary> = match client.get::<Vec<JfVirtualFolder>>("/Library/VirtualFolders", &[]).await {
        Ok(v) => v
            .into_iter()
            .filter_map(|f| f.item_id.map(|id| JellyfinLibrary { id, name: f.name, collection_type: f.collection_type }))
            .collect(),
        Err(_) => {
            let uid = user_id.clone().unwrap_or_default();
            let page = match client.get::<JfPage>("/UserViews", &[("userId", uid.clone())]).await {
                Ok(p) => p,
                Err(_) => client.get::<JfPage>(&format!("/Users/{uid}/Views"), &[]).await?,
            };
            page.items
                .into_iter()
                .map(|i| JellyfinLibrary { id: i.id, name: i.name.unwrap_or_default(), collection_type: i.collection_type })
                .collect()
        }
    };
    let music: Vec<JellyfinLibrary> =
        libraries.iter().filter(|l| l.collection_type.as_deref().is_some_and(|c| c.eq_ignore_ascii_case("music"))).cloned().collect();
    if !music.is_empty() {
        libraries = music;
    }

    let mut q = vec![("Recursive", "true".to_string()), ("IncludeItemTypes", "Audio".to_string()), ("Limit", "0".to_string())];
    if let Some(u) = &user_id {
        q.push(("userId", u.clone()));
    }
    let track_count = client.items(&q).await.ok().and_then(|p| p.total_record_count);

    let token = client.token.clone().unwrap_or_default();
    let server_id = info.id.clone().unwrap_or_default();
    let out = JellyfinServerInfo {
        server_name: info.server_name.unwrap_or_else(|| "Jellyfin".into()),
        version: info.version.unwrap_or_default(),
        user_id: login_user,
        users,
        libraries,
        track_count,
    };
    Ok((out, JfConn { url: client.base.clone(), token, user_id: user_id.unwrap_or_default() }, server_id))
}

/// Validate a request and enqueue the import job.
pub async fn start(s: &AppState, req: &JellyfinImportRequest) -> Result<String> {
    if req.user_id.trim().is_empty() {
        return Err(Error::invalid("choose the Jellyfin user to import"));
    }
    let (info, mut conn, server_id) = connect(s, &req.connect).await?;
    if !info.users.iter().any(|u| u.id == req.user_id) && info.user_id.as_deref() != Some(req.user_id.as_str()) {
        return Err(Error::invalid("unknown Jellyfin user"));
    }
    conn.user_id = req.user_id.clone();
    let job = JellyfinJob {
        conn,
        server_id: server_id.clone(),
        server_name: info.server_name.clone(),
        library_ids: req.library_ids.clone(),
        import_play_counts: req.import_play_counts,
        import_favorites: req.import_favorites,
        import_playlists: req.import_playlists,
    };
    s.jobs
        .enqueue(
            KIND_IMPORT,
            format!("Import from Jellyfin ({})", info.server_name),
            &job,
            EnqueueOpts { dedupe_key: Some(format!("{KIND_IMPORT}:{}:{}", server_id, req.user_id)), ..Default::default() },
        )
        .await
}

fn condense(i: JfItem) -> JfTrack {
    let ud = i.user_data.unwrap_or_default();
    let ms = i.media_sources.first();
    JfTrack {
        id: i.id,
        name: i.name,
        artists: i.artists.into_iter().filter(|a| !a.trim().is_empty()).collect(),
        album: i.album.filter(|a| !a.trim().is_empty()),
        album_id: i.album_id.filter(|a| !a.is_empty()),
        album_artist: i.album_artist.filter(|a| !a.trim().is_empty()),
        album_artists: i.album_artists.into_iter().filter_map(|a| Some((a.name?, a.id?))).collect(),
        index: i.index_number,
        disc: i.parent_index_number,
        year: i.production_year,
        premiere_date: i.premiere_date,
        genres: i.genres,
        provider_ids: i.provider_ids.into_iter().filter_map(|(k, v)| v.filter(|v| !v.is_empty()).map(|v| (k, v))).collect(),
        path: i.path,
        container: ms.and_then(|m| m.container.clone()).or(i.container),
        size: ms.and_then(|m| m.size),
        has_album_image: i.album_primary_image_tag.is_some(),
        has_image: i.image_tags.contains_key("Primary"),
        play_count: ud.play_count,
        last_played: ud.last_played_date.as_deref().and_then(parse_jf_date),
        favorite: ud.is_favorite,
        rating: ud.rating.filter(|r| r.is_finite()).map(|r| r.round().clamp(0.0, 10.0) as i32),
    }
}

/// Hints for a Jellyfin track (its metadata is what the user curated in Jellyfin).
pub fn hints_for(t: &JfTrack, base: &str, play_counts: bool, favorites: bool) -> Hints {
    let pid = |k: &str| t.provider_ids.get(k).cloned();
    let date = t.premiere_date.as_deref().map(|d| d.get(..10).unwrap_or(d).to_string()).or_else(|| t.year.map(|y| y.to_string()));
    let cover_url = match (&t.album_id, t.has_album_image, t.has_image) {
        (Some(a), true, _) => Some(format!("{base}/Items/{a}/Images/Primary")),
        (_, _, true) => Some(format!("{base}/Items/{}/Images/Primary", t.id)),
        _ => None,
    };
    // Last three path components give the importer `Artist/Album/file` fallbacks.
    let relative_path = t.path.as_deref().map(|p| {
        let parts: Vec<&str> = p.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
        parts[parts.len().saturating_sub(3)..].join("/")
    });
    let mut links = vec![ExternalRef {
        entity: "track".into(),
        provider: "jellyfin".into(),
        external_id: t.id.clone(),
        url: Some(format!("{base}/web/#/details?id={}", t.id)),
        name: None,
    }];
    if let Some(a) = &t.album_id {
        links.push(ExternalRef {
            entity: "album".into(),
            provider: "jellyfin".into(),
            external_id: a.clone(),
            url: Some(format!("{base}/web/#/details?id={a}")),
            name: None,
        });
    }
    for (name, id) in &t.album_artists {
        links.push(ExternalRef {
            entity: "artist".into(),
            provider: "jellyfin".into(),
            external_id: id.clone(),
            url: Some(format!("{base}/web/#/details?id={id}")),
            name: Some(name.clone()),
        });
    }
    let album_artists: Vec<String> = t.album_artists.iter().map(|(n, _)| n.clone()).collect();
    Hints {
        title: t.name.clone(),
        artists: t.artists.clone(),
        album: t.album.clone(),
        album_artist: t.album_artist.clone().or_else(|| album_artists.first().cloned()),
        album_artists: if album_artists.len() > 1 { album_artists } else { vec![] },
        track_number: t.index,
        disc_number: t.disc,
        release_date: date,
        genres: t.genres.clone(),
        genre_source: Some("jellyfin".into()),
        mb_release_id: pid("MusicBrainzAlbum"),
        mb_release_group_id: pid("MusicBrainzReleaseGroup"),
        cover_url,
        provider: Some("jellyfin".into()),
        external_id: Some(t.id.clone()),
        external_url: Some(format!("{base}/web/#/details?id={}", t.id)),
        relative_path,
        original_path: t.path.clone(),
        links,
        play_count: if play_counts { t.play_count } else { None },
        last_played: if play_counts { t.last_played } else { None },
        favorite: favorites && t.favorite,
        rating: if favorites { t.rating.filter(|r| *r > 0) } else { None },
        ..Default::default()
    }
}

fn extension_for(t: &JfTrack) -> String {
    let from_path = t
        .path
        .as_deref()
        .and_then(|p| p.rsplit(['/', '\\']).next())
        .and_then(|f| f.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()))
        .filter(|e| e.len() <= 5 && e.chars().all(|c| c.is_ascii_alphanumeric()));
    from_path
        .or_else(|| t.container.as_deref().and_then(|c| c.split(',').next()).map(|c| c.trim().to_ascii_lowercase()))
        .filter(|e| !e.is_empty())
        .unwrap_or_else(|| "bin".into())
}

/// Library track already imported from this Jellyfin item: (track id, album id).
async fn imported_track(s: &AppState, item_id: &str) -> Result<Option<(String, String)>> {
    let id = item_id.to_string();
    s.db.read(move |c| {
        Ok(c.query_row(
            "SELECT s.track_id, t.album_id FROM sources s JOIN tracks t ON t.id = s.track_id
             WHERE s.provider = 'jellyfin' AND s.external_id = ?1 AND s.kind = 'file' LIMIT 1",
            [&id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
    })
    .await
}

// ------------------------------------------------------------------------------------------
// Jobs
// ------------------------------------------------------------------------------------------

/// One album (or chunk): download + import each missing track; refresh user data of the rest.
pub async fn job_album(ctx: JobCtx) -> Result<Option<Value>> {
    let job: JellyfinAlbumJob = ctx.payload()?;
    let s = ctx.state.clone();
    let client = Client::new(s.http.clone(), &job.conn.url, Some(job.conn.token.clone()))?;
    let session = ImportSession::new(&s, "jellyfin", &ctx.id);
    let tmp = s.cache.temp_dir()?;
    let mut report = ImportReport::default();
    let mut last_err: Option<Error> = None;
    let total = job.tracks.len().max(1);
    for (i, t) in job.tracks.iter().enumerate() {
        if let Err(e) = ctx.check() {
            let _ = tokio::fs::remove_dir_all(&tmp).await;
            return Err(e);
        }
        let label = t.name.clone().unwrap_or_else(|| t.id.clone());
        ctx.progress(i as f32 / total as f32, label.clone()).await;
        let hints = hints_for(t, client.base(), job.import_play_counts, job.import_favorites);
        let res: Result<super::Placed> = async {
            if let Some((track_id, album_id)) = imported_track(&s, &t.id).await? {
                // Imported by an earlier, interrupted run: finish() must still see the album.
                session.touch(&album_id);
                let placed = super::Placed { album_id, track_id, duplicate: true, ..Default::default() };
                let (p, h) = (placed.clone(), hints.clone());
                s.db.write(move |tx| file::apply_extras(tx, &p, &h, "jellyfin")).await?;
                return Ok(placed);
            }
            let dest = tmp.join(format!("{}.{}", ids::sha256_hex(&t.id).get(..16).unwrap_or("track"), extension_for(t)));
            let mut dl = client.download(&t.id, &dest, &ctx.cancel).await;
            if matches!(&dl, Err(e) if e.is_transient()) {
                tokio::time::sleep(Duration::from_secs(3)).await;
                dl = client.download(&t.id, &dest, &ctx.cancel).await;
            }
            dl?;
            let r = session.import(&dest, Some(&hints)).await;
            let _ = tokio::fs::remove_file(&dest).await;
            r
        }
        .await;
        if let Err(e) = &res {
            if matches!(e, Error::Cancelled) {
                let _ = tokio::fs::remove_dir_all(&tmp).await;
                return Err(Error::Cancelled);
            }
            tracing::info!(item = %t.id, error = %e, "jellyfin track import failed");
        }
        report.record(t.path.as_deref().unwrap_or(&label), &res);
        if let Err(e) = res {
            last_err = Some(e);
        }
    }
    session.finish().await;
    let _ = tokio::fs::remove_dir_all(&tmp).await;
    // Everything failed for a transient reason (server down…): let the queue retry later.
    if report.failed == report.total && report.total > 0 {
        if let Some(e) = last_err.filter(|e| e.is_transient()) {
            return Err(e);
        }
    }
    Ok(Some(serde_json::to_value(&report)?))
}

/// Parent job: enumerate, fan out per album, then favourites and playlists.
pub async fn job_import(ctx: JobCtx) -> Result<Option<Value>> {
    let job: JellyfinJob = ctx.payload()?;
    let s = ctx.state.clone();
    let client = Client::new(s.http.clone(), &job.conn.url, Some(job.conn.token.clone()))?;
    let uid = job.conn.user_id.clone();

    // Libraries.
    let libraries: Vec<Option<String>> = if job.library_ids.is_empty() { vec![None] } else { job.library_ids.iter().cloned().map(Some).collect() };

    // 1. Enumerate audio items.
    ctx.progress(0.0, "Reading the Jellyfin library…").await;
    let mut tracks: Vec<JfTrack> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for lib in &libraries {
        let mut start = 0usize;
        loop {
            ctx.check()?;
            let mut q = vec![
                ("userId", uid.clone()),
                ("Recursive", "true".to_string()),
                ("IncludeItemTypes", "Audio".to_string()),
                ("Fields", ITEM_FIELDS.to_string()),
                ("EnableUserData", "true".to_string()),
                ("EnableImages", "true".to_string()),
                ("SortBy", "AlbumArtist,Album,ParentIndexNumber,IndexNumber,SortName".to_string()),
                ("StartIndex", start.to_string()),
                ("Limit", PAGE.to_string()),
            ];
            if let Some(l) = lib {
                q.push(("ParentId", l.clone()));
            }
            let page = client.items(&q).await?;
            let n = page.items.len();
            for it in page.items {
                if it.kind.as_deref().is_some_and(|k| k != "Audio") || it.media_type.as_deref().is_some_and(|m| m != "Audio") {
                    continue;
                }
                if seen.insert(it.id.clone()) {
                    tracks.push(condense(it));
                }
            }
            start += n;
            let total = page.total_record_count.unwrap_or(0) as usize;
            ctx.progress(0.0, format!("Reading the Jellyfin library… {} tracks", tracks.len())).await;
            if n == 0 || (total > 0 && start >= total) || n < PAGE {
                break;
            }
        }
    }

    // 2. Group per album; tracks already imported only get their user data refreshed here.
    let mut groups: BTreeMap<String, Vec<JfTrack>> = BTreeMap::new();
    let mut refreshed = 0usize;
    let mut loose: Vec<JfTrack> = Vec::new();
    let mut extras: Vec<(super::Placed, Hints)> = Vec::new();
    for t in tracks {
        if let Some((track_id, album_id)) = imported_track(&s, &t.id).await? {
            let h = hints_for(&t, client.base(), job.import_play_counts, job.import_favorites);
            extras.push((super::Placed { album_id, track_id, duplicate: true, ..Default::default() }, h));
            refreshed += 1;
            continue;
        }
        match &t.album_id {
            Some(a) => groups.entry(a.clone()).or_default().push(t),
            None => loose.push(t),
        }
    }
    // Batched: one transaction per 500 tracks.
    while !extras.is_empty() {
        let batch: Vec<(super::Placed, Hints)> = extras.drain(..extras.len().min(500)).collect();
        s.db.write(move |tx| {
            for (p, h) in &batch {
                file::apply_extras(tx, p, h, "jellyfin")?;
            }
            Ok(())
        })
        .await?;
    }
    let mut payloads: Vec<(String, String, JellyfinAlbumJob)> = Vec::new();
    for (album_id, ts) in groups {
        let first = &ts[0];
        let title = match (&first.album_artist, &first.album) {
            (Some(a), Some(b)) => format!("{a} – {b}"),
            (_, Some(b)) => b.clone(),
            _ => "Jellyfin album".to_string(),
        };
        payloads.push((
            format!("{KIND_ALBUM}:{}:{album_id}", job.server_id),
            title.clone(),
            JellyfinAlbumJob { conn: job.conn.clone(), title, tracks: ts, import_play_counts: job.import_play_counts, import_favorites: job.import_favorites },
        ));
    }
    for (i, chunk) in loose.chunks(LOOSE_CHUNK).enumerate() {
        let title = format!("Jellyfin tracks without album ({})", i + 1);
        payloads.push((
            format!("{KIND_ALBUM}:{}:loose:{}", job.server_id, chunk[0].id),
            title.clone(),
            JellyfinAlbumJob {
                conn: job.conn.clone(),
                title,
                tracks: chunk.to_vec(),
                import_play_counts: job.import_play_counts,
                import_favorites: job.import_favorites,
            },
        ));
    }

    // 3. Fan out and wait.
    let mut child_ids = Vec::new();
    for (key, title, p) in &payloads {
        ctx.check()?;
        let id = s
            .jobs
            .enqueue(KIND_ALBUM, format!("Jellyfin: {title}"), p, EnqueueOpts { parent_id: Some(ctx.id.clone()), dedupe_key: Some(key.clone()), ..Default::default() })
            .await?;
        child_ids.push(id);
    }
    let mut report = ImportReport { duplicates: refreshed, total: refreshed, ..Default::default() };
    let n_children = child_ids.len().max(1);
    for (i, id) in child_ids.iter().enumerate() {
        let j = s.jobs.wait(id, &ctx.cancel).await?;
        if let Some(r) = j.result.and_then(|v| serde_json::from_value::<ImportReport>(v).ok()) {
            merge_report(&mut report, r);
        } else if let Some(e) = j.error {
            report.failed += 1;
            report.total += 1;
            if report.errors.len() < 1000 {
                report.errors.push(file::FileError { path: j.title.clone(), error: e });
            }
        }
        ctx.progress(0.05 + 0.85 * (i + 1) as f32 / n_children as f32, format!("{}/{} albums", i + 1, child_ids.len())).await;
    }

    // 4. Favourite albums / artists.
    let mut favorites = 0usize;
    if job.import_favorites {
        ctx.progress(0.92, "Importing favourites…").await;
        for (kind, table) in [("MusicAlbum", "album"), ("MusicArtist", "artist")] {
            let page = client
                .items(&[
                    ("userId", uid.clone()),
                    ("Recursive", "true".into()),
                    ("IncludeItemTypes", kind.into()),
                    ("Filters", "IsFavorite".into()),
                    ("EnableUserData", "true".into()),
                    ("Limit", "10000".into()),
                ])
                .await;
            let Ok(page) = page else { continue };
            for it in page.items {
                let name = it.name.clone().unwrap_or_default();
                let when = it.user_data.as_ref().and_then(|u| u.last_played_date.as_deref()).and_then(parse_jf_date);
                let (jid, t) = (it.id.clone(), table.to_string());
                favorites += s
                    .db
                    .write(move |tx| {
                        let local: Option<String> = tx
                            .query_row(
                                "SELECT entity_id FROM external_links WHERE entity_type = ?1 AND provider = 'jellyfin' AND external_id = ?2 LIMIT 1",
                                params![t, jid],
                                |r| r.get(0),
                            )
                            .optional()?;
                        let local = match (local, t.as_str()) {
                            (Some(l), _) => Some(l),
                            (None, "artist") => tx
                                .query_row("SELECT id FROM artists WHERE name_fold = ?1 LIMIT 1", [jammie_core::text::match_key(&name)], |r| r.get(0))
                                .optional()?,
                            _ => None,
                        };
                        let Some(local) = local else { return Ok(0usize) };
                        let now = time::now_ms();
                        let sql = format!("UPDATE {t}s SET loved_at = ?1, updated_at = ?2 WHERE id = ?3 AND loved_at IS NULL");
                        Ok(tx.execute(&sql, params![when.unwrap_or(now), now, local])?)
                    })
                    .await?;
            }
        }
    }

    // 5. Playlists.
    let mut playlists_synced = 0usize;
    if job.import_playlists {
        ctx.progress(0.95, "Importing playlists…").await;
        playlists_synced = import_playlists(&ctx, &client, &uid).await.unwrap_or_else(|e| {
            tracing::warn!(error = %e, "jellyfin playlist import failed");
            0
        });
    }

    let summary = format!("{}; {} playlists", report.summary(), playlists_synced);
    s.events.notify(if report.failed > 0 { "warning" } else { "info" }, format!("Jellyfin import finished: {summary}"));
    let mut v = serde_json::to_value(&report)?;
    if let Value::Object(m) = &mut v {
        m.insert("playlists".into(), Value::from(playlists_synced));
        m.insert("favorites".into(), Value::from(favorites));
        m.insert("server".into(), Value::from(job.server_name.clone()));
    }
    Ok(Some(v))
}

fn merge_report(into: &mut ImportReport, r: ImportReport) {
    into.total += r.total;
    into.imported += r.imported;
    into.duplicates += r.duplicates;
    into.failed += r.failed;
    into.skipped += r.skipped;
    into.new_albums += r.new_albums;
    into.new_tracks += r.new_tracks;
    for a in r.album_ids {
        if into.album_ids.len() < 500 && !into.album_ids.contains(&a) {
            into.album_ids.push(a);
        }
    }
    for e in r.errors {
        if into.errors.len() < 1000 {
            into.errors.push(e);
        }
    }
}

/// Recreate (or re-sync) the user's audio playlists. Items not in the library are dropped.
async fn import_playlists(ctx: &JobCtx, client: &Client, uid: &str) -> Result<usize> {
    let s = &ctx.state;
    let page = client
        .items(&[("userId", uid.to_string()), ("Recursive", "true".into()), ("IncludeItemTypes", "Playlist".into()), ("Limit", "10000".into())])
        .await?;
    let mut n = 0;
    for pl in page.items {
        ctx.check()?;
        if pl.media_type.as_deref().is_some_and(|m| m != "Audio") {
            continue;
        }
        let mut item_ids: Vec<String> = Vec::new();
        let mut start = 0usize;
        loop {
            let items: JfPage = client
                .get(
                    &format!("/Playlists/{}/Items", pl.id),
                    &[("userId", uid.to_string()), ("StartIndex", start.to_string()), ("Limit", PAGE.to_string())],
                )
                .await?;
            let k = items.items.len();
            item_ids.extend(items.items.into_iter().filter(|i| i.kind.as_deref().is_none_or(|t| t == "Audio")).map(|i| i.id));
            start += k;
            if k < PAGE {
                break;
            }
        }
        let name = pl.name.clone().unwrap_or_else(|| "Jellyfin playlist".into());
        let jid = pl.id.clone();
        let synced = s
            .db
            .write(move |tx| {
                let mut tracks = Vec::new();
                {
                    let mut st = tx.prepare_cached(
                        "SELECT track_id FROM sources WHERE provider = 'jellyfin' AND external_id = ?1 AND kind = 'file' LIMIT 1",
                    )?;
                    for i in &item_ids {
                        if let Some(t) = st.query_row([i], |r| r.get::<_, String>(0)).optional()? {
                            tracks.push(t);
                        }
                    }
                }
                if tracks.is_empty() {
                    return Ok(false);
                }
                let existing: Option<String> = tx
                    .query_row(
                        "SELECT l.entity_id FROM external_links l JOIN playlists p ON p.id = l.entity_id
                         WHERE l.entity_type = 'playlist' AND l.provider = 'jellyfin' AND l.external_id = ?1 LIMIT 1",
                        [&jid],
                        |r| r.get(0),
                    )
                    .optional()?;
                match existing {
                    Some(id) => playlists::replace_items(tx, &id, tracks.into_iter().map(NewItem::Track).collect())?,
                    None => {
                        let req = CreatePlaylist {
                            id: None,
                            name: name.clone(),
                            description: Some("Imported from Jellyfin".into()),
                            kind: None,
                            smart_query: None,
                            smart_sort: None,
                            smart_limit: None,
                            radio: None,
                            track_ids: tracks,
                        };
                        let id = playlists::create(tx, &req, None)?;
                        tx.execute(
                            "INSERT OR IGNORE INTO external_links (entity_type, entity_id, provider, external_id, url, confidence, verified, created_at)
                             VALUES ('playlist', ?1, 'jellyfin', ?2, NULL, 1.0, 1, ?3)",
                            params![id, jid, time::now_ms()],
                        )?;
                    }
                }
                Ok(true)
            })
            .await?;
        n += synced as usize;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(parse_jf_date("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_jf_date("2023-05-01T12:34:56.1234567Z"), Some(1_682_944_496_000));
        assert_eq!(parse_jf_date("0001-01-01T00:00:00.0000000Z"), None);
    }

    #[test]
    fn urls() {
        assert_eq!(normalize_url("jellyfin.local:8096/").unwrap(), "http://jellyfin.local:8096");
        assert_eq!(normalize_url("https://jf.example.com/jellyfin/").unwrap(), "https://jf.example.com/jellyfin");
        assert!(normalize_url("ftp://x").is_err());
    }

    #[test]
    fn track_hints() {
        let t = JfTrack {
            id: "abc".into(),
            name: Some("Звезда по имени Солнце".into()),
            artists: vec!["Кино".into()],
            album: Some("Звезда по имени Солнце".into()),
            album_id: Some("alb".into()),
            album_artists: vec![("Кино".into(), "art".into())],
            index: Some(1),
            path: Some("/media/music/Кино/Звезда по имени Солнце/01 - Звезда по имени Солнце.flac".into()),
            has_album_image: true,
            play_count: Some(12),
            favorite: true,
            ..Default::default()
        };
        let h = hints_for(&t, "http://jf", true, false);
        assert_eq!(h.relative_path.as_deref(), Some("Кино/Звезда по имени Солнце/01 - Звезда по имени Солнце.flac"));
        assert_eq!(h.cover_url.as_deref(), Some("http://jf/Items/alb/Images/Primary"));
        assert_eq!(h.play_count, Some(12));
        assert!(!h.favorite);
        assert_eq!(h.album_artist.as_deref(), Some("Кино"));
        assert_eq!(extension_for(&t), "flac");
        assert_eq!(h.links.len(), 3);
    }
}
