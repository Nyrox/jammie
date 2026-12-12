//! Bandcamp: public search (`bcsearch_public_api` autocomplete), the mobile API for band
//! discographies and tracklists (incl. mp3-128 stream URLs), item pages (`data-tralbum`) for
//! URLs, and — with the operator's `identity` cookie — the fan collection plus lossless
//! downloads of purchased items.
//!
//! Ids: tracks `t:{band_id}:{track_id}`, albums `a:{band_id}:{album_id}`, artists `{band_id}`.
//! Page URLs are accepted wherever an id is.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use jammie_api::{ProviderResults, RemoteAlbum, RemoteArtist, RemoteArtistDetail, RemoteProvider, RemoteTrack};
use jammie_core::cache::ProviderCache;
use jammie_core::http::{BROWSER_UA, Http};
use jammie_core::throttle::Throttle;
use jammie_core::{Error, Result};
use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::util::{self, jint, jstr};
use crate::ytdlp::ResolvedStream;
use crate::{ParsedUrl, Provider, RemotePlaylist, SearchKinds, UrlKind};

const SEARCH_URL: &str = "https://bandcamp.com/api/bcsearch_public_api/1/autocomplete_elastic";
const MOBILE: &str = "https://bandcamp.com/api/mobile/24";
const TTL: Duration = Duration::from_secs(24 * 3600);

/// Lossless/lossy formats Bandcamp offers for purchased downloads.
pub const PURCHASE_FORMATS: &[&str] = &["flac", "alac", "wav", "aiff-lossless", "mp3-320", "mp3-v0", "aac-hi", "vorbis"];

/// An item in the fan's collection (purchased or free download).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BandcampPurchase {
    /// `album` or `track`.
    pub item_type: String,
    pub item_id: i64,
    pub band_id: i64,
    /// Provider id usable with [`Provider::album`]/[`Provider::track`] (`a:…` / `t:…`).
    pub id: String,
    pub title: String,
    pub artist: String,
    pub url: Option<String>,
    pub artwork_url: Option<String>,
    pub purchased: Option<String>,
    /// Signed link to the download page (needs the identity cookie).
    pub redownload_url: Option<String>,
}

/// Collection snapshot and when it was fetched.
type CachedPurchases = (Instant, Vec<BandcampPurchase>);

#[derive(Debug, Clone)]
struct FanInfo {
    fan_id: i64,
    username: Option<String>,
}

#[derive(Clone)]
pub struct Bandcamp {
    http: Http,
    cache: ProviderCache,
    identity: Option<String>,
    fan: Arc<Mutex<Option<FanInfo>>>,
    purchases: Arc<Mutex<Option<CachedPurchases>>>,
}

/// Parsed Bandcamp track/album id (`t:{band}:{id}` / `a:{band}:{id}`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemId {
    pub kind: char,
    pub band_id: i64,
    pub id: i64,
}

impl ItemId {
    pub fn parse(s: &str) -> Option<ItemId> {
        let mut it = s.trim().splitn(3, ':');
        let kind = match it.next()? {
            "t" | "track" => 't',
            "a" | "album" => 'a',
            _ => return None,
        };
        Some(ItemId { kind, band_id: it.next()?.parse().ok()?, id: it.next()?.parse().ok()? })
    }
    pub fn format(&self) -> String {
        format!("{}:{}:{}", self.kind, self.band_id, self.id)
    }
}

pub(crate) fn art_url(art_id: i64) -> String {
    format!("https://f4.bcbits.com/img/a{art_id:010}_10.jpg")
}

pub(crate) fn image_url(image_id: i64) -> String {
    format!("https://f4.bcbits.com/img/{image_id:010}_10.jpg")
}

impl Bandcamp {
    pub fn new(client: reqwest::Client, cache: ProviderCache, identity_cookie: Option<String>) -> Self {
        let identity = identity_cookie
            .map(|c| c.trim().trim_start_matches("identity=").trim_end_matches(';').to_string())
            .filter(|c| !c.is_empty());
        let http = Http::new(client, "bandcamp").with_throttle(Arc::new(Throttle::per_second(3.0)));
        Self { http, cache, identity, fan: Arc::default(), purchases: Arc::default() }
    }

    /// An identity cookie is configured (fan collection / purchased downloads available).
    pub fn has_identity(&self) -> bool {
        self.identity.is_some()
    }

    fn cookie(&self) -> Option<String> {
        self.identity.as_ref().map(|c| format!("identity={c}"))
    }

    async fn search_raw(&self, q: &str, filter: &str) -> Result<Value> {
        let key = format!("bc:search:{filter}:{q}");
        let body = json!({"search_text": q, "search_filter": filter, "full_page": false, "fan_id": null});
        self.cache
            .get_or_fetch(&key, Some(TTL), || async {
                self.http.json(|| self.http.client.post(SEARCH_URL).header("User-Agent", BROWSER_UA).json(&body)).await
            })
            .await
    }

    async fn band_details(&self, band_id: i64) -> Result<Value> {
        let key = format!("bc:band:{band_id}");
        self.cache
            .get_or_fetch(&key, Some(TTL), || async {
                let v: Value = self
                    .http
                    .json(|| self.http.client.post(format!("{MOBILE}/band_details")).json(&json!({"band_id": band_id})))
                    .await?;
                mobile_error(&v)?;
                Ok(v)
            })
            .await
    }

    async fn tralbum_details(&self, item: ItemId) -> Result<Value> {
        // Short TTL: the response carries signed stream URLs.
        let key = format!("bc:tralbum:{}", item.format());
        self.cache
            .get_or_fetch(&key, Some(Duration::from_secs(1800)), || async {
                let v: Value = self
                    .http
                    .json(|| {
                        self.http.client.get(format!("{MOBILE}/tralbum_details")).query(&[
                            ("band_id", item.band_id.to_string()),
                            ("tralbum_type", item.kind.to_string()),
                            ("tralbum_id", item.id.to_string()),
                        ])
                    })
                    .await?;
                mobile_error(&v)?;
                Ok(v)
            })
            .await
    }

    async fn page(&self, url: &str) -> Result<String> {
        let u = util::parse_loose_url(url).ok_or_else(|| Error::invalid(format!("not a URL: {url}")))?;
        if !matches!(u.scheme(), "http" | "https") {
            return Err(Error::invalid("bandcamp URLs must be http(s)"));
        }
        self.http
            .text(|| {
                let mut r = self.http.client.get(u.as_str()).header("User-Agent", BROWSER_UA);
                if let Some(c) = self.cookie() {
                    r = r.header("Cookie", c);
                }
                r
            })
            .await
    }

    /// Map a track/album page URL to its ids (cached forever; ids never change).
    async fn item_from_url(&self, url: &str) -> Result<ItemId> {
        let key = format!("bc:url:{url}");
        let s: String = self
            .cache
            .get_or_fetch(&key, None, || async {
                let html = self.page(url).await?;
                let item = parse::page_item(&html).ok_or_else(|| Error::not_found(format!("no bandcamp release at {url}")))?;
                Ok(item.format())
            })
            .await?;
        ItemId::parse(&s).ok_or_else(|| Error::other("bad cached bandcamp id"))
    }

    async fn band_from_url(&self, url: &str) -> Result<i64> {
        let key = format!("bc:bandurl:{url}");
        self.cache
            .get_or_fetch(&key, None, || async {
                let html = self.page(url).await?;
                parse::page_band_id(&html).ok_or_else(|| Error::not_found(format!("no bandcamp artist at {url}")))
            })
            .await
    }

    pub(crate) async fn item(&self, id: &str) -> Result<ItemId> {
        if let Some(i) = ItemId::parse(id) {
            return Ok(i);
        }
        if id.contains('.') || id.contains('/') {
            return self.item_from_url(id).await;
        }
        Err(Error::invalid(format!("not a bandcamp id: {id}")))
    }

    /// Canonical page URL of a track/album id (for yt-dlp downloads).
    pub async fn canonical_url(&self, id: &str) -> Result<String> {
        if id.starts_with("http") {
            return Ok(id.to_string());
        }
        let item = self.item(id).await?;
        let v = self.tralbum_details(item).await?;
        jstr(&v, "bandcamp_url").ok_or_else(|| Error::not_found(format!("bandcamp url for {id}")))
    }

    /// mp3-128 stream of a track (Bandcamp's public stream; full length for most releases).
    pub async fn resolve_stream(&self, id: &str) -> Result<ResolvedStream> {
        let item = self.item(id).await?;
        if item.kind != 't' {
            return Err(Error::invalid("only bandcamp tracks can be streamed"));
        }
        let key = format!("bc:tralbum:{}", item.format());
        let mut v = self.tralbum_details(item).await?;
        // A cached response may hold an expired signature; refetch once if needed.
        if parse::stream(&v, item.id).is_none_or(|s| !s.is_fresh(Duration::from_secs(120))) {
            self.cache.invalidate(&key).await;
            v = self.tralbum_details(item).await?;
        }
        parse::stream(&v, item.id).ok_or_else(|| Error::not_found("this bandcamp track has no public stream"))
    }

    async fn fan(&self) -> Result<FanInfo> {
        let Some(cookie) = self.cookie() else {
            return Err(Error::NotConfigured("Bandcamp identity cookie is not set".into()));
        };
        let mut g = self.fan.lock().await;
        if let Some(f) = g.as_ref() {
            return Ok(f.clone());
        }
        let v: Value = self
            .http
            .json(|| self.http.client.get("https://bandcamp.com/api/fan/2/collection_summary").header("Cookie", &cookie))
            .await?;
        let fan_id = jint(&v, "fan_id")
            .or_else(|| jint(&v, "collection_summary.fan_id"))
            .ok_or_else(|| Error::Unauthorized("Bandcamp identity cookie was rejected (no fan id)".into()))?;
        let f = FanInfo { fan_id, username: jstr(&v, "collection_summary.username") };
        *g = Some(f.clone());
        Ok(f)
    }

    /// Bandcamp username of the configured identity.
    pub async fn fan_username(&self) -> Result<Option<String>> {
        Ok(self.fan().await?.username)
    }

    /// The fan's collection (purchases and free downloads). Cached for 10 minutes.
    pub async fn purchases(&self) -> Result<Vec<BandcampPurchase>> {
        let mut g = self.purchases.lock().await;
        if let Some((at, items)) = g.as_ref()
            && at.elapsed() < Duration::from_secs(600)
        {
            return Ok(items.clone());
        }
        let fan = self.fan().await?;
        let cookie = self.cookie().unwrap_or_default();
        let mut token = format!("{}::a::", util::now_ms() / 1000 + 86_400);
        let mut out = Vec::new();
        for _ in 0..200 {
            let body = json!({"fan_id": fan.fan_id, "older_than_token": token, "count": 100});
            let v: Value = self
                .http
                .json(|| {
                    self.http
                        .client
                        .post("https://bandcamp.com/api/fancollection/1/collection_items")
                        .header("Cookie", &cookie)
                        .json(&body)
                })
                .await?;
            let page = parse::collection(&v);
            let n = page.len();
            out.extend(page);
            let more = v.get("more_available").and_then(Value::as_bool).unwrap_or(false);
            match jstr(&v, "last_token") {
                Some(t) if more && n > 0 && t != token => token = t,
                _ => break,
            }
        }
        *g = Some((Instant::now(), out.clone()));
        Ok(out)
    }

    /// Find the collection entry for a track/album id, if the fan owns it.
    pub async fn find_purchase(&self, id: &str) -> Result<Option<BandcampPurchase>> {
        if !self.has_identity() {
            return Ok(None);
        }
        let item = self.item(id).await?;
        let all = self.purchases().await?;
        Ok(all.into_iter().find(|p| p.item_id == item.id && p.item_type.starts_with(item.kind)))
    }

    /// Download a purchased item in `format` (see [`PURCHASE_FORMATS`]) into `dest_dir`.
    /// Albums arrive as zips and are extracted (zip-slip safe). Returns the audio files written.
    pub async fn download_purchase<F>(&self, p: &BandcampPurchase, format: &str, dest_dir: &Path, progress: F) -> Result<Vec<PathBuf>>
    where
        F: Fn(u64, Option<u64>) + Send + Sync,
    {
        let cookie = self.cookie().ok_or_else(|| Error::NotConfigured("Bandcamp identity cookie is not set".into()))?;
        let page_url = p
            .redownload_url
            .clone()
            .ok_or_else(|| Error::not_found(format!("no download link for “{}” in the collection", p.title)))?;
        let html = self.http.text(|| self.http.client.get(&page_url).header("Cookie", &cookie).header("User-Agent", BROWSER_UA)).await?;
        let blob = parse::data_attr(&html, "data-blob").ok_or_else(|| Error::upstream("bandcamp", "download page has no data-blob"))?;
        let formats = parse::download_formats(&blob);
        let url = formats
            .iter()
            .find(|(f, _)| f == format)
            .map(|(_, u)| u.clone())
            .ok_or_else(|| {
                let have: Vec<&str> = formats.iter().map(|(f, _)| f.as_str()).collect();
                Error::invalid(format!("format {format} not offered (available: {})", have.join(", ")))
            })?;
        // The stat endpoint returns the final (CDN) URL once the file is prepared.
        let final_url = match self.stat_download(&url, &cookie).await {
            Ok(Some(u)) => u,
            _ => url,
        };
        tokio::fs::create_dir_all(dest_dir).await?;
        let tmp = dest_dir.join(format!(".jammie-bc-{}.part", jammie_core::ids::new_id()));
        let resp = self.http.send(|| self.http.client.get(&final_url).header("Cookie", &cookie).header("User-Agent", BROWSER_UA)).await?;
        let total = resp.content_length();
        let mut resp = resp;
        let mut file = std::fs::File::create(&tmp)?;
        let mut done = 0u64;
        let mut head = Vec::new();
        while let Some(chunk) = resp.chunk().await? {
            if head.len() < 4 {
                head.extend_from_slice(&chunk[..chunk.len().min(4)]);
            }
            file.write_all(&chunk)?;
            done += chunk.len() as u64;
            progress(done, total);
        }
        file.flush()?;
        drop(file);
        if head.starts_with(b"PK\x03\x04") {
            let dest = dest_dir.to_path_buf();
            let tmp2 = tmp.clone();
            let files = tokio::task::spawn_blocking(move || extract_zip(&tmp2, &dest))
                .await
                .map_err(|e| Error::other(format!("unzip task: {e}")))?;
            let _ = tokio::fs::remove_file(&tmp).await;
            files
        } else {
            let name = format!("{}.{}", sanitize(&p.title), extension_for(format));
            let path = dest_dir.join(name);
            tokio::fs::rename(&tmp, &path).await?;
            Ok(vec![path])
        }
    }

    async fn stat_download(&self, url: &str, cookie: &str) -> Result<Option<String>> {
        if !url.contains("/download/") {
            return Ok(None);
        }
        let stat = format!("{}&.vrs=1&.rand={}", url.replacen("/download/", "/statdownload/", 1), util::now_ms());
        let text = self.http.text(|| self.http.client.get(&stat).header("Cookie", cookie).header("User-Agent", BROWSER_UA)).await?;
        Ok(parse::stat_download_url(&text))
    }
}

fn mobile_error(v: &Value) -> Result<()> {
    if v.get("error").and_then(Value::as_bool) == Some(true) {
        let msg = jstr(v, "error_message").unwrap_or_else(|| "unknown error".into());
        if msg.to_ascii_lowercase().contains("no such") || msg.contains("not found") {
            return Err(Error::not_found(format!("bandcamp: {msg}")));
        }
        return Err(Error::upstream("bandcamp", msg));
    }
    Ok(())
}

fn extension_for(format: &str) -> &'static str {
    match format {
        "flac" => "flac",
        "alac" | "aac-hi" => "m4a",
        "wav" => "wav",
        "aiff-lossless" => "aiff",
        "vorbis" => "ogg",
        _ => "mp3",
    }
}

fn sanitize(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c }).collect();
    let t = t.trim().trim_matches('.').to_string();
    if t.is_empty() { "track".into() } else { t.chars().take(150).collect() }
}

const AUDIO_EXT: &[&str] = &["flac", "mp3", "m4a", "wav", "aiff", "aif", "ogg", "opus", "alac"];

/// Extract a (downloaded, untrusted) zip into `dest`. Only entries with safe relative names are
/// written; returns the audio files (cover images etc. are extracted but not returned).
fn extract_zip(zip_path: &Path, dest: &Path) -> Result<Vec<PathBuf>> {
    let f = std::fs::File::open(zip_path)?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|e| Error::upstream("bandcamp", format!("bad zip: {e}")))?;
    let mut out = Vec::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| Error::upstream("bandcamp", format!("bad zip entry: {e}")))?;
        if entry.is_dir() || entry.is_symlink() {
            continue;
        }
        let Some(rel) = entry.enclosed_name() else { continue };
        // Flatten: Bandcamp zips are flat; ignore any directory structure.
        let Some(name) = rel.file_name() else { continue };
        let path = dest.join(name);
        let mut w = std::fs::File::create(&path)?;
        std::io::copy(&mut entry, &mut w)?;
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if AUDIO_EXT.contains(&ext.as_str()) {
            out.push(path);
        }
    }
    out.sort();
    Ok(out)
}

#[async_trait::async_trait]
impl Provider for Bandcamp {
    fn kind(&self) -> RemoteProvider {
        RemoteProvider::Bandcamp
    }

    fn parse_url(&self, url: &str) -> Option<ParsedUrl> {
        parse_bandcamp_url(url)
    }

    async fn search(&self, q: &str, kinds: SearchKinds, limit: usize) -> Result<ProviderResults> {
        let mut out = crate::empty_results(RemoteProvider::Bandcamp);
        let q = q.trim();
        if q.is_empty() {
            return Ok(out);
        }
        let opt = |on: bool, f: &'static str| async move { if on { Some(self.search_raw(q, f).await) } else { None } };
        let (t, a, b) = tokio::join!(opt(kinds.tracks, "t"), opt(kinds.albums, "a"), opt(kinds.artists, "b"));
        let mut errors = Vec::new();
        let mut take = |r: Option<Result<Value>>| match r {
            Some(Ok(v)) => Some(v),
            Some(Err(e)) => {
                errors.push(e);
                None
            }
            None => None,
        };
        let (t, a, b) = (take(t), take(a), take(b));
        if let Some(v) = t {
            out.tracks = parse::search(&v).tracks.into_iter().take(limit).collect();
        }
        if let Some(v) = a {
            out.albums = parse::search(&v).albums.into_iter().take(limit).collect();
        }
        if let Some(v) = b {
            out.artists = parse::search(&v).artists.into_iter().take(limit).collect();
        }
        if out.tracks.is_empty() && out.albums.is_empty() && out.artists.is_empty() && !errors.is_empty() {
            return Err(errors.remove(0));
        }
        Ok(out)
    }

    async fn track(&self, id: &str) -> Result<RemoteTrack> {
        let item = self.item(id).await?;
        if item.kind != 't' {
            return Err(Error::invalid(format!("{id} is an album, not a track")));
        }
        let v = self.tralbum_details(item).await?;
        parse::tralbum(&v)
            .and_then(|a| a.tracks.into_iter().find(|t| t.id == item.format()))
            .ok_or_else(|| Error::not_found(format!("bandcamp track {id}")))
    }

    async fn album(&self, id: &str) -> Result<RemoteAlbum> {
        let item = self.item(id).await?;
        let v = self.tralbum_details(item).await?;
        parse::tralbum(&v).ok_or_else(|| Error::not_found(format!("bandcamp release {id}")))
    }

    async fn artist(&self, id: &str) -> Result<RemoteArtistDetail> {
        let band_id = match id.trim().parse::<i64>() {
            Ok(n) => n,
            Err(_) => self.band_from_url(id).await?,
        };
        let v = self.band_details(band_id).await?;
        parse::band(&v).ok_or_else(|| Error::not_found(format!("bandcamp artist {id}")))
    }

    async fn playlist(&self, _id: &str) -> Result<RemotePlaylist> {
        Err(Error::invalid("Bandcamp has no playlists"))
    }
}

/// Recognise Bandcamp URLs: `*.bandcamp.com` track/album/artist pages. Custom domains are
/// recognised when the path is `/track/…` or `/album/…`. `id` is the page URL.
pub fn parse_bandcamp_url(s: &str) -> Option<ParsedUrl> {
    let u = util::parse_loose_url(s)?;
    let host = u.host_str()?.to_ascii_lowercase();
    let segs: Vec<&str> = u.path().trim_matches('/').split('/').filter(|s| !s.is_empty()).collect();
    let is_bc = host.ends_with(".bandcamp.com") && host != "www.bandcamp.com" && host != "daily.bandcamp.com";
    const OTHERS: &[&str] = &["spotify.com", "youtube.com", "youtu.be", "soundcloud.com", "apple.com", "deezer.com", "tidal.com", "discogs.com", "musicbrainz.org", "rateyourmusic.com", "last.fm"];
    if !is_bc && (host == "bandcamp.com" || OTHERS.iter().any(|o| host == *o || host.ends_with(&format!(".{o}")))) {
        return None;
    }
    let origin = format!("https://{host}");
    let mk = |kind, id| Some(ParsedUrl { provider: RemoteProvider::Bandcamp, kind, id });
    match segs.as_slice() {
        ["track", slug, ..] => mk(UrlKind::Track, format!("{origin}/track/{slug}")),
        ["album", slug, ..] => mk(UrlKind::Album, format!("{origin}/album/{slug}")),
        [] | ["music"] | ["releases"] if is_bc => mk(UrlKind::Artist, format!("{origin}/music")),
        _ => None,
    }
}

/// Response parsing (pure).
pub mod parse {
    use super::*;

    /// Grouped search results.
    #[derive(Debug, Default)]
    pub struct SearchResults {
        pub tracks: Vec<RemoteTrack>,
        pub albums: Vec<RemoteAlbum>,
        pub artists: Vec<RemoteArtist>,
    }

    pub fn search(v: &Value) -> SearchResults {
        let mut out = SearchResults::default();
        let results = util::jpath(v, "auto.results").and_then(Value::as_array).cloned().unwrap_or_default();
        for r in &results {
            match jstr(r, "type").as_deref() {
                Some("t") => out.tracks.extend(search_track(r)),
                Some("a") => out.albums.extend(search_album(r)),
                Some("b") => out.artists.extend(search_band(r)),
                _ => {}
            }
        }
        out
    }

    fn search_track(r: &Value) -> Option<RemoteTrack> {
        let band_id = jint(r, "band_id")?;
        let id = ItemId { kind: 't', band_id, id: jint(r, "id")? };
        let artist = jstr(r, "band_name").unwrap_or_default();
        let mut t = crate::remote_track(RemoteProvider::Bandcamp, id.format(), jstr(r, "item_url_path")?, jstr(r, "name")?, vec![artist]);
        t.album = jstr(r, "album_name");
        t.album_id = jint(r, "album_id").map(|a| ItemId { kind: 'a', band_id, id: a }.format());
        t.artwork_url = jint(r, "art_id").map(art_url).or_else(|| jstr(r, "img"));
        Some(t)
    }

    fn search_album(r: &Value) -> Option<RemoteAlbum> {
        let band_id = jint(r, "band_id")?;
        let id = ItemId { kind: 'a', band_id, id: jint(r, "id")? };
        let mut a = crate::remote_album(
            RemoteProvider::Bandcamp,
            id.format(),
            jstr(r, "item_url_path")?,
            jstr(r, "name")?,
            jstr(r, "band_name").unwrap_or_default(),
        );
        a.artist_id = Some(band_id.to_string());
        a.artwork_url = jint(r, "art_id").map(art_url).or_else(|| jstr(r, "img"));
        Some(a)
    }

    fn search_band(r: &Value) -> Option<RemoteArtist> {
        Some(RemoteArtist {
            provider: RemoteProvider::Bandcamp,
            id: jint(r, "id")?.to_string(),
            url: jstr(r, "item_url_root")?,
            name: jstr(r, "name")?,
            image_url: jint(r, "img_id").map(image_url).or_else(|| jstr(r, "img")),
            followers: None,
            genres: r
                .get("tag_names")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|t| t.as_str().map(str::to_string)).collect())
                .unwrap_or_default(),
            library_artist_id: None,
        })
    }

    /// `tralbum_details` → album (for a `t` item: a one-track release).
    pub fn tralbum(v: &Value) -> Option<RemoteAlbum> {
        let band_id = jint(v, "band.band_id").or_else(|| jint(v, "tracks.0.band_id"))?;
        let kind = jstr(v, "type").and_then(|t| t.chars().next()).unwrap_or('a');
        let tid = jint(v, "id")?;
        // For a track, its album (if any) is the parent release.
        let (album_item, album_title) = match (kind, jint(v, "album_id")) {
            ('t', Some(aid)) => (ItemId { kind: 'a', band_id, id: aid }, jstr(v, "album_title")),
            _ => (ItemId { kind, band_id, id: tid }, jstr(v, "title")),
        };
        let title = jstr(v, "title")?;
        let band_name = jstr(v, "band.name").unwrap_or_default();
        let artist = jstr(v, "tralbum_artist").filter(|s| !s.is_empty()).unwrap_or_else(|| band_name.clone());
        let url = jstr(v, "bandcamp_url").unwrap_or_else(|| format!("https://bandcamp.com/EmbeddedPlayer/{}={tid}", if kind == 't' { "track" } else { "album" }));
        let release_date = jint(v, "release_date").filter(|d| *d > 0).map(util::date_from_unix);
        let year = release_date.as_deref().and_then(util::year_in);
        let artwork = jint(v, "art_id").filter(|a| *a > 0).map(art_url);
        let mut a = crate::remote_album(RemoteProvider::Bandcamp, ItemId { kind, band_id, id: tid }.format(), url.clone(), title.clone(), artist.clone());
        a.artist_id = Some(band_id.to_string());
        a.release_date = release_date;
        a.year = year;
        a.artwork_url = artwork.clone();
        let tracks: Vec<RemoteTrack> = v
            .get("tracks")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|t| {
                let track_id = jint(t, "track_id")?;
                let id = ItemId { kind: 't', band_id: jint(t, "band_id").unwrap_or(band_id), id: track_id };
                let t_artist = jstr(t, "artist").filter(|s| !s.is_empty()).unwrap_or_else(|| artist.clone());
                let t_url = jstr(t, "track_url").unwrap_or_else(|| if kind == 't' { url.clone() } else { format!("https://bandcamp.com/EmbeddedPlayer/track={track_id}") });
                let mut rt = crate::remote_track(RemoteProvider::Bandcamp, id.format(), t_url, jstr(t, "title")?, vec![t_artist]);
                rt.album = album_title.clone().or_else(|| Some(title.clone()));
                rt.album_id = if kind == 't' && jint(v, "album_id").is_none() { None } else { Some(album_item.format()) };
                rt.duration_ms = t.get("duration").and_then(Value::as_f64).filter(|d| *d > 0.0).map(|d| (d * 1000.0).round() as i64);
                rt.track_number = jint(t, "track_num").map(|n| n as i32);
                rt.artwork_url = jint(t, "art_id").filter(|a| *a > 0).map(art_url).or_else(|| artwork.clone());
                rt.year = year;
                rt.streamable = t.get("is_streamable").and_then(Value::as_bool).unwrap_or(true) && jstr(t, "streaming_url.mp3-128").is_some();
                Some(rt)
            })
            .collect();
        a.track_count = Some(tracks.len() as i32);
        a.album_type = if kind == 't' { Some(jammie_api::AlbumType::Single) } else { crate::album_type_from_count(tracks.len()) };
        a.tracks = tracks;
        Some(a)
    }

    /// Stream of `track_id` from a `tralbum_details` response.
    pub fn stream(v: &Value, track_id: i64) -> Option<ResolvedStream> {
        let t = v.get("tracks")?.as_array()?.iter().find(|t| jint(t, "track_id") == Some(track_id))?;
        let url = jstr(t, "streaming_url.mp3-128")?;
        Some(ResolvedStream {
            expires_at_ms: Some(stream_expiry(&url)),
            available_at_ms: None,
            url,
            headers: vec![],
            codec: Some("mp3".into()),
            container: Some("mp3".into()),
            bitrate: Some(128),
            duration_ms: t.get("duration").and_then(Value::as_f64).map(|d| (d * 1000.0) as i64),
            filesize: None,
            protocol: Some("https".into()),
        })
    }

    /// CDN URLs carry `token=<unix>_…` (the expiry); `stream_redirect` links are re-signed on
    /// each redirect, so assume an hour.
    pub(crate) fn stream_expiry(url: &str) -> i64 {
        let fallback = util::now_ms() + 3_600_000;
        util::query_param(url, "token")
            .and_then(|t| t.split('_').next()?.parse::<i64>().ok())
            .map(|ts| (ts * 1000).min(util::now_ms() + 24 * 3_600_000))
            .unwrap_or(fallback)
    }

    /// `band_details` → artist + discography.
    pub fn band(v: &Value) -> Option<RemoteArtistDetail> {
        let band_id = jint(v, "id")?;
        let name = jstr(v, "name")?;
        let url = jstr(v, "bandcamp_url").unwrap_or_else(|| format!("https://bandcamp.com/EmbeddedPlayer/band={band_id}"));
        let artist = RemoteArtist {
            provider: RemoteProvider::Bandcamp,
            id: band_id.to_string(),
            url: url.clone(),
            name: name.clone(),
            image_url: jint(v, "bio_image_id").filter(|i| *i > 0).map(image_url),
            followers: None,
            genres: vec![],
            library_artist_id: None,
        };
        let albums = v
            .get("discography")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|d| {
                let kind = match jstr(d, "item_type")?.as_str() {
                    "album" => 'a',
                    "track" => 't',
                    _ => return None,
                };
                let item_id = jint(d, "item_id")?;
                let item = ItemId { kind, band_id: jint(d, "band_id").unwrap_or(band_id), id: item_id };
                let artist = jstr(d, "artist_name").or_else(|| jstr(d, "band_name")).unwrap_or_else(|| name.clone());
                let path = if kind == 'a' { "album" } else { "track" };
                let mut a = crate::remote_album(
                    RemoteProvider::Bandcamp,
                    item.format(),
                    format!("https://bandcamp.com/EmbeddedPlayer/{path}={item_id}"),
                    jstr(d, "title")?,
                    artist,
                );
                a.artist_id = Some(band_id.to_string());
                a.release_date = jstr(d, "release_date").and_then(|s| util::parse_human_date(&s));
                a.year = a.release_date.as_deref().and_then(util::year_in);
                a.artwork_url = jint(d, "art_id").filter(|a| *a > 0).map(art_url);
                if kind == 't' {
                    a.album_type = Some(jammie_api::AlbumType::Single);
                    a.track_count = Some(1);
                }
                Some(a)
            })
            .collect();
        Some(RemoteArtistDetail { artist, albums, top_tracks: vec![] })
    }

    /// Raw (html-unescaped) value of a `data-…="…"` attribute.
    pub fn data_attr(html: &str, attr: &str) -> Option<Value> {
        let re = Regex::new(&format!(r#"{}="([^"]*)""#, regex::escape(attr))).ok()?;
        let raw = re.captures(html)?.get(1)?.as_str();
        serde_json::from_str(&html_escape::decode_html_entities(raw)).ok()
    }

    /// Ids of the release a track/album page shows.
    pub fn page_item(html: &str) -> Option<ItemId> {
        let t = data_attr(html, "data-tralbum")?;
        let kind = match jstr(&t, "item_type")?.as_str() {
            "track" => 't',
            "album" => 'a',
            _ => return None,
        };
        let band_id = jint(&t, "current.band_id").or_else(|| data_attr(html, "data-band").and_then(|b| jint(&b, "id")))?;
        Some(ItemId { kind, band_id, id: jint(&t, "id")? })
    }

    pub fn page_band_id(html: &str) -> Option<i64> {
        static BAND_ID: Lazy<Regex> = Lazy::new(|| Regex::new(r#"band_id(?:&quot;|"|\\")\s*:\s*(\d+)"#).unwrap());
        data_attr(html, "data-band")
            .and_then(|b| jint(&b, "id"))
            .or_else(|| BAND_ID.captures(html).and_then(|c| c[1].parse().ok()))
    }

    /// Fan collection page → purchases.
    pub fn collection(v: &Value) -> Vec<BandcampPurchase> {
        let urls = v.get("redownload_urls").cloned().unwrap_or(Value::Null);
        v.get("items")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|it| {
                let item_type = match jstr(it, "tralbum_type").as_deref() {
                    Some("t") => "track".to_string(),
                    Some("a") => "album".to_string(),
                    Some(_) => return None,
                    None => jstr(it, "item_type")?,
                };
                if item_type != "album" && item_type != "track" {
                    return None;
                }
                let item_id = jint(it, "item_id").or_else(|| jint(it, "tralbum_id"))?;
                let band_id = jint(it, "band_id")?;
                let sale = match (jstr(it, "sale_item_type"), jint(it, "sale_item_id")) {
                    (Some(t), Some(id)) => jstr(&urls, &format!("{t}{id}")),
                    _ => None,
                };
                Some(BandcampPurchase {
                    id: ItemId { kind: if item_type == "track" { 't' } else { 'a' }, band_id, id: item_id }.format(),
                    item_type,
                    item_id,
                    band_id,
                    title: jstr(it, "item_title").or_else(|| jstr(it, "album_title"))?,
                    artist: jstr(it, "band_name").unwrap_or_default(),
                    url: jstr(it, "item_url"),
                    artwork_url: jint(it, "item_art_id").filter(|a| *a > 0).map(art_url).or_else(|| jstr(it, "item_art_url")),
                    purchased: jstr(it, "purchased"),
                    redownload_url: sale,
                })
            })
            .collect()
    }

    /// Download page `data-blob` → `(format, url)` pairs.
    pub fn download_formats(blob: &Value) -> Vec<(String, String)> {
        let items = blob.get("digital_items").or_else(|| blob.get("download_items")).and_then(Value::as_array);
        let Some(first) = items.and_then(|a| a.first()) else { return vec![] };
        let Some(downloads) = first.get("downloads").and_then(Value::as_object) else { return vec![] };
        let mut out: Vec<(String, String)> = downloads.iter().filter_map(|(k, d)| Some((k.clone(), jstr(d, "url")?))).collect();
        out.sort_by_key(|(f, _)| PURCHASE_FORMATS.iter().position(|p| p == f).unwrap_or(99));
        out
    }

    /// `statdownload` response (JSON or JS-wrapped) → final URL.
    pub fn stat_download_url(text: &str) -> Option<String> {
        static RE: Lazy<Regex> = Lazy::new(|| Regex::new(r#""download_url"\s*:\s*"([^"]+)""#).unwrap());
        let raw = RE.captures(text)?.get(1)?.as_str();
        serde_json::from_str::<String>(&format!("\"{raw}\"")).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jammie_api::AlbumType;

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }
    fn json_fixture(name: &str) -> Value {
        serde_json::from_str(&fixture(name)).unwrap()
    }

    #[test]
    fn ids_and_urls() {
        let i = ItemId::parse("t:1809843359:2204722484").unwrap();
        assert_eq!((i.kind, i.band_id, i.id), ('t', 1809843359, 2204722484));
        assert_eq!(i.format(), "t:1809843359:2204722484");
        assert!(ItemId::parse("x:1:2").is_none());
        let p = parse_bandcamp_url("https://kinogroup.bandcamp.com/track/--28?from=search").unwrap();
        assert_eq!((p.kind, p.id.as_str()), (UrlKind::Track, "https://kinogroup.bandcamp.com/track/--28"));
        assert_eq!(parse_bandcamp_url("kinogroup.bandcamp.com/album/--5").unwrap().kind, UrlKind::Album);
        assert_eq!(parse_bandcamp_url("https://slowdive.bandcamp.com/").unwrap().kind, UrlKind::Artist);
        assert_eq!(parse_bandcamp_url("https://store.sigurros.com/album/tta").unwrap().kind, UrlKind::Album);
        assert!(parse_bandcamp_url("https://open.spotify.com/album/abc").is_none());
        assert!(parse_bandcamp_url("https://bandcamp.com/someone").is_none());
        assert_eq!(art_url(854073127), "https://f4.bcbits.com/img/a0854073127_10.jpg");
    }

    #[test]
    fn search_non_latin() {
        let r = parse::search(&json_fixture("bc_search_tracks.json"));
        let t = &r.tracks[0];
        assert_eq!(t.title, "Кукушка");
        assert_eq!(t.artist, "Кино");
        assert_eq!(t.id, "t:1809843359:3575739508");
        assert_eq!(t.album.as_deref(), Some("Кино"));
        assert_eq!(t.album_id.as_deref(), Some("a:1809843359:549669932"));
        assert_eq!(t.url, "https://kinogroup.bandcamp.com/track/--28");
        assert!(t.streamable);
        // Tracks without an album.
        assert!(r.tracks.iter().any(|t| t.album_id.is_none()));

        let r = parse::search(&json_fixture("bc_search_albums.json"));
        assert!(r.albums.iter().any(|a| a.artist == "Sigur Rós" && a.title == "ÁTTA"), "diacritics intact");
        let r = parse::search(&json_fixture("bc_search_bands.json"));
        assert_eq!(r.artists[0].name, "Slowdive");
        assert!(r.artists[0].genres.contains(&"shoegaze".to_string()));
        assert_eq!(r.artists[0].image_url.as_deref(), Some("https://f4.bcbits.com/img/0032714254_10.jpg"));
        let r = parse::search(&json_fixture("bc_search_all.json"));
        assert!(r.tracks.iter().any(|t| t.title.contains("ゆらゆら帝国")));
    }

    #[test]
    fn tralbum_and_stream() {
        let v = json_fixture("bc_tralbum_details.json");
        let a = parse::tralbum(&v).unwrap();
        assert_eq!(a.id, "a:1809843359:549669932");
        assert_eq!(a.title, "Кино");
        assert_eq!(a.artist, "Кино");
        assert_eq!(a.url, "https://kinogroup.bandcamp.com/album/--5");
        assert_eq!(a.release_date.as_deref(), Some("2021-01-12"));
        assert_eq!(a.year, Some(2021));
        assert_eq!(a.tracks.len(), 8);
        assert_eq!(a.album_type, Some(AlbumType::Album));
        let t = &a.tracks[0];
        assert_eq!(t.title, "Жду ответа");
        assert_eq!(t.track_number, Some(1));
        assert_eq!(t.duration_ms, Some(356_507));
        assert_eq!(t.album_id.as_deref(), Some("a:1809843359:549669932"));
        assert_eq!(t.url, "https://kinogroup.bandcamp.com/track/--24");
        let s = parse::stream(&v, 2204722484).unwrap();
        assert!(s.url.contains("stream_redirect") && s.url.contains("mp3-128"));
        assert_eq!(s.bitrate, Some(128));
        assert!(s.expires_at_ms.unwrap() > util::now_ms());
        assert!(parse::stream(&v, 1).is_none());
    }

    #[test]
    fn band_discography() {
        let d = parse::band(&json_fixture("bc_band_details.json")).unwrap();
        assert_eq!(d.artist.name, "Кино");
        assert_eq!(d.artist.url, "https://kinogroup.bandcamp.com");
        assert_eq!(d.albums.len(), 15);
        assert_eq!(d.albums[0].title, "46");
        assert_eq!(d.albums[0].release_date.as_deref(), Some("2025-12-12"));
        assert!(d.albums.iter().any(|a| a.title.contains("Жёлтые Воды")));
        assert!(d.albums.iter().all(|a| a.id.starts_with("a:1809843359:") || a.id.starts_with("t:")));
    }

    #[test]
    fn page_data() {
        let html = fixture("bc_track_page.html");
        let item = parse::page_item(&html).unwrap();
        assert_eq!(item, ItemId { kind: 't', band_id: 1809843359, id: 3575739508 });
        assert_eq!(parse::page_band_id(&html), Some(1809843359));
        let t = parse::data_attr(&html, "data-tralbum").unwrap();
        assert_eq!(jstr(&t, "current.title").as_deref(), Some("Кукушка"));
        let file = jstr(&t, "trackinfo.0.file.mp3-128").unwrap();
        let exp = parse::stream_expiry(&file);
        assert!(exp <= util::now_ms() + 24 * 3_600_000);
    }

    // Shapes of the fan endpoints (no identity cookie available here): handcrafted.
    #[test]
    fn collection_and_downloads() {
        let v = json!({
            "more_available": false, "last_token": "1700000000:123:a::",
            "items": [
                {"fan_id": 1, "item_id": 549669932, "item_type": "album", "tralbum_type": "a", "band_id": 1809843359,
                 "item_title": "Кино", "band_name": "Кино", "item_url": "https://kinogroup.bandcamp.com/album/--5",
                 "item_art_id": 3585339111i64, "sale_item_id": 42, "sale_item_type": "r", "purchased": "12 Jan 2021 10:00:00 GMT"},
                {"fan_id": 1, "item_id": 7, "item_type": "package", "tralbum_type": "p", "band_id": 1, "item_title": "Tee"}
            ],
            "redownload_urls": {"r42": "https://bandcamp.com/download?from=collection&payment_id=42&sig=abc&sitem_id=9"}
        });
        let p = parse::collection(&v);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].id, "a:1809843359:549669932");
        assert_eq!(p[0].redownload_url.as_deref(), Some("https://bandcamp.com/download?from=collection&payment_id=42&sig=abc&sitem_id=9"));
        let blob = json!({"digital_items": [{"downloads": {
            "mp3-320": {"url": "https://p4.bcbits.com/download/album/x/mp3-320/1?id=1&sig=s"},
            "flac": {"url": "https://p4.bcbits.com/download/album/x/flac/1?id=1&sig=s"}}}]});
        let f = parse::download_formats(&blob);
        assert_eq!(f[0].0, "flac");
        assert_eq!(f.len(), 2);
        assert_eq!(
            parse::stat_download_url(r#"if ( window.Downloads ) { Downloads.statResult ( {"result":"ok","download_url":"https:\/\/p4.bcbits.com\/download\/album\/x?a=1"} ) };"#).as_deref(),
            Some("https://p4.bcbits.com/download/album/x?a=1")
        );
    }

    #[test]
    fn zip_extraction_is_contained() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("a.zip");
        {
            let f = std::fs::File::create(&zip_path).unwrap();
            let mut w = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            w.start_file("Кино - Кино - 01 Жду ответа.flac", opts).unwrap();
            w.write_all(b"fLaC").unwrap();
            w.start_file("cover.jpg", opts).unwrap();
            w.write_all(b"jpg").unwrap();
            w.start_file("../evil.flac", opts).unwrap();
            w.write_all(b"x").unwrap();
            w.finish().unwrap();
        }
        let out = dir.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        let files = extract_zip(&zip_path, &out).unwrap();
        assert_eq!(files.len(), 1);
        assert!(files[0].ends_with("Кино - Кино - 01 Жду ответа.flac"));
        assert!(out.join("cover.jpg").exists());
        assert!(!dir.path().join("evil.flac").exists());
    }

    #[tokio::test]
    #[ignore = "live network"]
    async fn live_bandcamp() {
        let bc = Bandcamp::new(jammie_core::http::build_client(BROWSER_UA), ProviderCache::memory_only(), None);
        let r = bc.search("Кино", SearchKinds::ALL, 10).await.unwrap();
        assert!(r.tracks.iter().any(|t| t.artist == "Кино"), "{:?}", r.tracks);
        let t = r.tracks.iter().find(|t| t.artist == "Кино").unwrap();
        let full = bc.track(&t.id).await.unwrap();
        assert!(full.duration_ms.unwrap() > 0);
        let s = bc.resolve_stream(&t.id).await.unwrap();
        assert!(s.url.starts_with("https://"));
        let by_url = bc.album("https://kinogroup.bandcamp.com/album/--5").await.unwrap();
        assert_eq!(by_url.tracks.len(), 8);
        let artist = bc.artist(by_url.artist_id.as_deref().unwrap()).await.unwrap();
        assert!(!artist.albums.is_empty());
        let artist = bc.artist("https://kinogroup.bandcamp.com/").await.unwrap();
        assert_eq!(artist.artist.name, "Кино");
    }
}
