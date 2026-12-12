//! Playback planning and media delivery: original files (range proxied from storage or
//! redirected to presigned URLs), cached transcodes, remote-provider stream proxying, artwork.

use std::path::PathBuf;
use std::time::Duration;

use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use jammie_api::{PlaybackInfo, RemoteProvider, StreamQuality};
use jammie_core::{Error, Result, ids};
use jammie_media::{TranscodeCodec, TranscodeOptions};
use rusqlite::OptionalExtension;
use tower::ServiceExt;
use tower_http::services::ServeFile;

use crate::diskcache::Area;
use crate::state::AppState;

/// A playable source as stored.
#[derive(Debug, Clone)]
pub struct SourceRow {
    pub id: String,
    pub track_id: String,
    pub kind: String,
    pub provider: String,
    pub external_id: Option<String>,
    pub object_key: Option<String>,
    pub object_hash: Option<String>,
    pub codec: Option<String>,
    pub container: Option<String>,
    pub bitrate: Option<i32>,
    pub lossless: bool,
    pub size_bytes: Option<i64>,
    pub duration_ms: Option<i64>,
    pub gain_db: Option<f64>,
    pub peak: Option<f64>,
    pub quality_score: i32,
    pub preferred: bool,
}

impl SourceRow {
    pub fn extension(&self) -> String {
        self.object_key
            .as_deref()
            .and_then(|k| k.rsplit_once('.').map(|(_, e)| e.to_string()))
            .unwrap_or_else(|| self.container.clone().unwrap_or_else(|| "bin".into()))
    }
    pub fn mime(&self) -> &'static str {
        jammie_media::mime_for_extension(&self.extension())
    }
}

const SOURCE_SELECT: &str = "SELECT id, track_id, kind, provider, external_id, object_key, object_hash, codec, container, bitrate,
    lossless, size_bytes, duration_ms, track_gain_db, track_peak, quality_score, preferred FROM sources";

fn row_to_source(r: &rusqlite::Row) -> rusqlite::Result<SourceRow> {
    Ok(SourceRow {
        id: r.get(0)?,
        track_id: r.get(1)?,
        kind: r.get(2)?,
        provider: r.get(3)?,
        external_id: r.get(4)?,
        object_key: r.get(5)?,
        object_hash: r.get(6)?,
        codec: r.get(7)?,
        container: r.get(8)?,
        bitrate: r.get(9)?,
        lossless: r.get::<_, i64>(10)? != 0,
        size_bytes: r.get(11)?,
        duration_ms: r.get(12)?,
        gain_db: r.get(13)?,
        peak: r.get(14)?,
        quality_score: r.get(15)?,
        preferred: r.get::<_, i64>(16)? != 0,
    })
}

pub async fn sources_of(s: &AppState, track_id: &str) -> Result<Vec<SourceRow>> {
    let id = track_id.to_string();
    s.db
        .read(move |c| {
            let mut st = c.prepare_cached(&format!("{SOURCE_SELECT} WHERE track_id = ?1"))?;
            Ok(st.query_map([id], row_to_source)?.collect::<Result<Vec<_>, _>>()?)
        })
        .await
}

/// Pick a source: an explicit one, else the preferred one, else the best stored file, else a
/// streamable remote source (in the user's provider priority order).
pub fn choose(sources: &[SourceRow], explicit: Option<&str>, priority: &[RemoteProvider]) -> Option<SourceRow> {
    if let Some(id) = explicit {
        return sources.iter().find(|s| s.id == id).cloned();
    }
    let rank_remote = |p: &str| {
        priority
            .iter()
            .position(|x| crate::api::remote::provider_str(*x) == p)
            .map(|i| 100 - i as i32)
            .unwrap_or(0)
    };
    sources
        .iter()
        .filter(|s| s.kind == "file" || s.provider != "spotify")
        .max_by_key(|s| (s.preferred, s.kind == "file", if s.kind == "file" { s.quality_score } else { rank_remote(&s.provider) }))
        .cloned()
}

#[derive(Debug, Clone, PartialEq)]
pub enum Delivery {
    Original,
    Transcode(TranscodeOptions),
    Remote { provider: RemoteProvider, id: String },
}

/// Codecs a client can decode (lowercase). Default when the client doesn't say: what every
/// current browser plays.
pub fn parse_codecs(s: Option<&str>) -> Vec<String> {
    match s.filter(|s| !s.trim().is_empty()) {
        Some(s) => s.split(',').map(|c| c.trim().to_ascii_lowercase()).filter(|c| !c.is_empty()).collect(),
        None => ["mp3", "aac", "opus", "vorbis", "flac", "wav"].iter().map(|s| s.to_string()).collect(),
    }
}

fn codec_supported(codec: &str, supported: &[String]) -> bool {
    let c = codec.to_ascii_lowercase();
    supported.iter().any(|s| s == &c || (s == "aac" && c == "mp4a") || (s == "wav" && c.starts_with("pcm")))
}

pub fn target_kbps(s: &AppState, q: StreamQuality) -> Option<u32> {
    let p = s.settings.get().playback;
    match q {
        StreamQuality::Original => None,
        StreamQuality::High => Some(p.high_kbps.clamp(32, 512) as u32),
        StreamQuality::Medium => Some(p.medium_kbps.clamp(32, 512) as u32),
        StreamQuality::Low => Some(p.low_kbps.clamp(24, 512) as u32),
    }
}

fn transcode_codec(s: &AppState, supported: &[String]) -> TranscodeCodec {
    let pref = TranscodeCodec::parse(&s.settings.get().playback.transcode_codec).unwrap_or(TranscodeCodec::Opus);
    let ok = |c: TranscodeCodec| codec_supported(c.name(), supported);
    if ok(pref) {
        return pref;
    }
    [TranscodeCodec::Opus, TranscodeCodec::Aac, TranscodeCodec::Mp3].into_iter().find(|c| ok(*c)).unwrap_or(TranscodeCodec::Mp3)
}

/// Decide how to deliver a source to a client.
pub fn plan(s: &AppState, src: &SourceRow, quality: StreamQuality, supported: &[String]) -> Result<Delivery> {
    if src.kind == "remote" {
        let provider = crate::api::remote::parse_provider(&src.provider)?;
        if provider == RemoteProvider::Spotify {
            return Err(Error::invalid("Spotify tracks can't be streamed — resolve them to another provider"));
        }
        let id = src.external_id.clone().ok_or_else(|| Error::invalid("remote source without id"))?;
        return Ok(Delivery::Remote { provider, id });
    }
    let codec = src.codec.clone().unwrap_or_default();
    let playable = codec_supported(&codec, supported);
    match target_kbps(s, quality) {
        None if playable => Ok(Delivery::Original),
        None => Ok(Delivery::Transcode(TranscodeOptions {
            codec: transcode_codec(s, supported),
            bitrate_kbps: target_kbps(s, StreamQuality::High).unwrap_or(192),
        })),
        Some(kbps) => {
            let src_kbps = src.bitrate.map(|b| (b / 1000) as u32);
            let small_enough = !src.lossless && src_kbps.is_some_and(|b| b as f32 <= kbps as f32 * 1.15);
            if playable && small_enough {
                Ok(Delivery::Original)
            } else {
                Ok(Delivery::Transcode(TranscodeOptions { codec: transcode_codec(s, supported), bitrate_kbps: kbps }))
            }
        }
    }
}

pub fn quality_str(q: StreamQuality) -> &'static str {
    match q {
        StreamQuality::Original => "original",
        StreamQuality::High => "high",
        StreamQuality::Medium => "medium",
        StreamQuality::Low => "low",
    }
}

pub fn remote_stream_url(provider: RemoteProvider, id: &str) -> String {
    format!(
        "/api/v1/media/remote/{}/{}/stream",
        crate::api::remote::provider_str(provider),
        url::form_urlencoded::byte_serialize(id.as_bytes()).collect::<String>()
    )
}

pub async fn playback_info(s: &AppState, track_id: &str, quality: StreamQuality, codecs: Option<&str>, source: Option<&str>) -> Result<PlaybackInfo> {
    let sources = sources_of(s, track_id).await?;
    if sources.is_empty() && !crate::library::exists_async(s, jammie_api::EntityType::Track, track_id).await? {
        return Err(Error::not_found("track"));
    }
    let priority = s.settings.get().library.source_priority;
    let src = choose(&sources, source, &priority).ok_or_else(|| Error::not_found("no playable source for this track"))?;
    let supported = parse_codecs(codecs);
    let d = plan(s, &src, quality, &supported)?;
    let codecs_q = codecs.map(|c| format!("&codecs={}", url::form_urlencoded::byte_serialize(c.as_bytes()).collect::<String>())).unwrap_or_default();
    Ok(match d {
        Delivery::Original => PlaybackInfo {
            track_id: track_id.into(),
            source_id: src.id.clone(),
            url: format!("/api/v1/media/tracks/{track_id}/stream?source={}&quality={}{codecs_q}", src.id, quality_str(quality)),
            mime: src.mime().into(),
            codec: src.codec.clone().unwrap_or_default(),
            bitrate: src.bitrate,
            transcoded: false,
            duration_ms: src.duration_ms,
            gain_db: src.gain_db.map(|v| v as f32),
            peak: src.peak.map(|v| v as f32),
            size_bytes: src.size_bytes,
        },
        Delivery::Transcode(o) => PlaybackInfo {
            track_id: track_id.into(),
            source_id: src.id.clone(),
            url: format!("/api/v1/media/tracks/{track_id}/stream?source={}&quality={}{codecs_q}", src.id, quality_str(quality)),
            mime: o.codec.mime().into(),
            codec: o.codec.name().into(),
            bitrate: Some(o.bitrate_kbps as i32 * 1000),
            transcoded: true,
            duration_ms: src.duration_ms,
            gain_db: src.gain_db.map(|v| v as f32),
            peak: src.peak.map(|v| v as f32),
            size_bytes: None,
        },
        Delivery::Remote { provider, id } => PlaybackInfo {
            track_id: track_id.into(),
            source_id: src.id.clone(),
            url: remote_stream_url(provider, &id),
            mime: "audio/*".into(),
            codec: src.codec.clone().unwrap_or_default(),
            bitrate: src.bitrate,
            transcoded: false,
            duration_ms: src.duration_ms,
            gain_db: None,
            peak: None,
            size_bytes: None,
        },
    })
}

/// Parse a single `Range: bytes=…` header against a known size.
pub fn parse_range(h: Option<&HeaderValue>, size: u64) -> Option<std::ops::Range<u64>> {
    let v = h?.to_str().ok()?.trim().strip_prefix("bytes=")?;
    if v.contains(',') || size == 0 {
        return None;
    }
    let (a, b) = v.split_once('-')?;
    let (start, end) = if a.is_empty() {
        let n: u64 = b.parse().ok()?;
        (size.saturating_sub(n), size - 1)
    } else {
        let start: u64 = a.parse().ok()?;
        let end: u64 = if b.is_empty() { size - 1 } else { b.parse::<u64>().ok()?.min(size - 1) };
        (start, end)
    };
    (start <= end && start < size).then_some(start..end + 1)
}

/// Local copy of the original object (cached), for transcoding / zips / tag writing.
pub async fn local_original(s: &AppState, src: &SourceRow) -> Result<PathBuf> {
    let (key, hash) = match (&src.object_key, &src.object_hash) {
        (Some(k), Some(h)) => (k.clone(), h.clone()),
        _ => return Err(Error::invalid("source has no stored file")),
    };
    let name = format!("{hash}.{}", src.extension());
    let storage = s.storage.clone();
    s.cache.get_or_create(Area::Originals, &name, move |tmp| async move { storage.get_to_file(&key, &tmp).await }).await
}

pub async fn transcoded(s: &AppState, src: &SourceRow, o: TranscodeOptions) -> Result<PathBuf> {
    let hash = src.object_hash.clone().ok_or_else(|| Error::invalid("source has no stored file"))?;
    let name = format!("{hash}-{}-{}.{}", o.codec.name(), o.bitrate_kbps, o.codec.extension());
    if let Some(p) = s.cache.get(Area::Transcodes, &name) {
        return Ok(p);
    }
    let input = local_original(s, src).await?;
    let media = s.media.clone();
    s.cache
        .get_or_create(Area::Transcodes, &name, move |tmp| async move { media.transcode(&input, &tmp, &o).await })
        .await
}

async fn serve_path(path: PathBuf, req: Request, mime: &str, extra: &[(header::HeaderName, String)]) -> Response {
    let res = ServeFile::new(path).oneshot(req).await.unwrap_or_else(|e| match e {});
    let mut res = res.map(Body::new);
    if res.status().is_success() {
        if let Ok(v) = HeaderValue::from_str(mime) {
            res.headers_mut().insert(header::CONTENT_TYPE, v);
        }
        for (k, v) in extra {
            if let Ok(v) = HeaderValue::from_str(v) {
                res.headers_mut().insert(k.clone(), v);
            }
        }
    }
    res
}

/// Stream an object from storage honouring `Range`.
async fn proxy_object(s: &AppState, src: &SourceRow, headers: &HeaderMap, extra: &[(header::HeaderName, String)]) -> Result<Response> {
    let key = src.object_key.clone().ok_or_else(|| Error::invalid("source has no stored file"))?;
    let size = match src.size_bytes {
        Some(n) if n > 0 => n as u64,
        _ => s.storage.head(&key).await?.size,
    };
    let etag = format!("\"{}\"", src.object_hash.clone().unwrap_or_default());
    if headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) == Some(etag.as_str()) {
        return Ok(StatusCode::NOT_MODIFIED.into_response());
    }
    let range = parse_range(headers.get(header::RANGE), size);
    if headers.contains_key(header::RANGE) && range.is_none() {
        return Ok((StatusCode::RANGE_NOT_SATISFIABLE, [(header::CONTENT_RANGE, format!("bytes */{size}"))]).into_response());
    }
    let (total, served, stream) = s.storage.get_stream(&key, range.clone()).await?;
    let mut res = Response::new(Body::from_stream(stream));
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(src.mime()));
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(served.end - served.start));
    h.insert(header::ETAG, HeaderValue::from_str(&etag).unwrap_or(HeaderValue::from_static("\"x\"")));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=86400"));
    for (k, v) in extra {
        if let Ok(v) = HeaderValue::from_str(v) {
            h.insert(k.clone(), v);
        }
    }
    if range.is_some() {
        h.insert(header::CONTENT_RANGE, HeaderValue::from_str(&format!("bytes {}-{}/{}", served.start, served.end - 1, total)).unwrap());
        *res.status_mut() = StatusCode::PARTIAL_CONTENT;
    }
    Ok(res)
}

/// Serve a track (stream or download).
pub async fn deliver(
    s: &AppState,
    track_id: &str,
    quality: StreamQuality,
    codecs: Option<&str>,
    source: Option<&str>,
    download_name: Option<String>,
    req: Request,
) -> Result<Response> {
    let sources = sources_of(s, track_id).await?;
    let priority = s.settings.get().library.source_priority;
    let src = choose(&sources, source, &priority).ok_or_else(|| Error::not_found("no playable source for this track"))?;
    let supported = parse_codecs(codecs);
    let d = plan(s, &src, quality, &supported)?;
    let disposition = |ext: &str| -> Vec<(header::HeaderName, String)> {
        download_name
            .as_ref()
            .map(|n| vec![(header::CONTENT_DISPOSITION, content_disposition(&format!("{n}.{ext}")))])
            .unwrap_or_default()
    };
    match d {
        Delivery::Original => {
            let extra = disposition(&src.extension());
            // Presigned redirect for plain streaming when configured (S3 serves ranges itself).
            if s.storage.redirect && download_name.is_none() {
                if let Some(key) = &src.object_key {
                    if let Some(url) = s.storage.presign(key, Duration::from_secs(3600)).await {
                        return Ok((StatusCode::TEMPORARY_REDIRECT, [(header::LOCATION, url), (header::CACHE_CONTROL, "no-store".into())]).into_response());
                    }
                }
            }
            let name = format!("{}.{}", src.object_hash.clone().unwrap_or_default(), src.extension());
            if let Some(local) = s.cache.get(Area::Originals, &name) {
                let mut extra = extra;
                extra.push((header::ETAG, format!("\"{}\"", src.object_hash.clone().unwrap_or_default())));
                return Ok(serve_path(local, req, src.mime(), &extra).await);
            }
            proxy_object(s, &src, req.headers(), &extra).await
        }
        Delivery::Transcode(o) => {
            let path = transcoded(s, &src, o).await?;
            let mut extra = disposition(o.codec.extension());
            extra.push((header::CACHE_CONTROL, "private, max-age=86400".into()));
            Ok(serve_path(path, req, o.codec.mime(), &extra).await)
        }
        Delivery::Remote { provider, id } => {
            let headers = req.headers().clone();
            proxy_remote(s, provider, &id, &headers, req).await
        }
    }
}

/// RFC 6266 / 5987 Content-Disposition that keeps non-ASCII names intact.
pub fn content_disposition(name: &str) -> String {
    let ascii: String = name.chars().map(|c| if c.is_ascii() && c != '"' && c != '\\' && !c.is_control() { c } else { '_' }).collect();
    let encoded: String = url::form_urlencoded::byte_serialize(name.as_bytes()).collect::<String>().replace('+', "%20");
    format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{encoded}")
}

/// Proxy a remote provider stream (progressive HTTP with Range pass-through; HLS is remuxed
/// to a cached file first).
pub async fn proxy_remote(s: &AppState, provider: RemoteProvider, id: &str, headers: &HeaderMap, req: Request) -> Result<Response> {
    let integ = s.integrations.get(&s.settings);
    let stream = integ.sources.resolve_stream(provider, id).await?;
    if stream.is_hls() {
        let name = format!("remote-{}", &ids::sha256_hex(format!("{}:{id}", crate::api::remote::provider_str(provider)))[..32]);
        let ext = if stream.codec.as_deref().is_some_and(|c| c.contains("opus")) { "ogg" } else { "m4a" };
        let name = format!("{name}.{ext}");
        let media = s.media.clone();
        let url = stream.url.clone();
        let hdrs = stream.headers.clone();
        let fmt = if ext == "ogg" { "ogg" } else { "mp4" };
        let path = s
            .cache
            .get_or_create(Area::Transcodes, &name, move |tmp| async move {
                let mut args: Vec<String> = vec!["-hide_banner".into(), "-loglevel".into(), "error".into(), "-y".into()];
                if !hdrs.is_empty() {
                    let joined: String = hdrs.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
                    args.push("-headers".into());
                    args.push(joined);
                }
                args.extend(["-i".into(), url, "-vn".into(), "-c:a".into(), "copy".into()]);
                if fmt == "mp4" {
                    args.extend(["-movflags".into(), "+faststart".into()]);
                }
                args.extend(["-f".into(), fmt.into(), tmp.to_string_lossy().to_string()]);
                let out = tokio::process::Command::new(&media.ffmpeg).args(&args).kill_on_drop(true).output().await?;
                if !out.status.success() {
                    return Err(Error::upstream("ffmpeg", String::from_utf8_lossy(&out.stderr).trim().to_string()));
                }
                Ok(())
            })
            .await?;
        let mime = if ext == "ogg" { "audio/ogg" } else { "audio/mp4" };
        return Ok(serve_path(path, req, mime, &[]).await);
    }
    let mut rb = s.http.get(&stream.url);
    for (k, v) in &stream.headers {
        rb = rb.header(k.as_str(), v.as_str());
    }
    if let Some(r) = headers.get(header::RANGE) {
        rb = rb.header(header::RANGE, r.clone());
    }
    let up = rb.send().await?;
    let status = up.status();
    if !(status.is_success() || status == reqwest::StatusCode::PARTIAL_CONTENT) {
        return Err(Error::upstream(crate::api::remote::provider_str(provider), format!("stream returned HTTP {status}")));
    }
    let mut res = Response::new(Body::empty());
    *res.status_mut() = StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::OK);
    let h = res.headers_mut();
    for name in [header::CONTENT_LENGTH, header::CONTENT_RANGE, header::ACCEPT_RANGES] {
        if let Some(v) = up.headers().get(name.as_str()) {
            if let Ok(v) = HeaderValue::from_bytes(v.as_bytes()) {
                h.insert(name, v);
            }
        }
    }
    let upstream_ct = up.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("");
    let ct = if upstream_ct.starts_with("audio/") { upstream_ct.to_string() } else { stream.mime().to_string() };
    h.insert(header::CONTENT_TYPE, HeaderValue::from_str(&ct).unwrap_or(HeaderValue::from_static("audio/mpeg")));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    *res.body_mut() = Body::from_stream(up.bytes_stream());
    Ok(res)
}

/// Artwork from the bucket, optionally resized (JPEG), cached on disk.
pub async fn art(s: &AppState, hash: &str, size: Option<u32>, req: Request) -> Result<Response> {
    if hash.len() != 64 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(Error::not_found("artwork"));
    }
    let size = size.map(|v| match v {
        0..=64 => 64,
        65..=128 => 128,
        129..=256 => 256,
        257..=512 => 512,
        _ => 1024,
    });
    let key = crate::storage::Storage::art_key(hash);
    let storage = s.storage.clone();
    let original = s
        .cache
        .get_or_create(Area::Art, hash, move |tmp| async move { storage.get_to_file(&key, &tmp).await })
        .await?;
    let immutable = [(header::CACHE_CONTROL, "public, max-age=31536000, immutable".to_string())];
    match size {
        None => {
            let bytes = tokio::fs::read(&original).await?;
            let mime = image_mime(&bytes);
            Ok(serve_path(original, req, mime, &immutable).await)
        }
        Some(px) => {
            let name = format!("{hash}-{px}.jpg");
            let path = s
                .cache
                .get_or_create(Area::Art, &name, move |tmp| async move {
                    let bytes = tokio::fs::read(&original).await?;
                    let out = tokio::task::spawn_blocking(move || jammie_media::artwork::resize_jpeg(&bytes, px))
                        .await
                        .map_err(|e| Error::other(e.to_string()))??;
                    tokio::fs::write(&tmp, out).await?;
                    Ok(())
                })
                .await?;
            Ok(serve_path(path, req, "image/jpeg", &immutable).await)
        }
    }
}

fn image_mime(b: &[u8]) -> &'static str {
    if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png"
    } else if b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        "image/webp"
    } else if b.starts_with(b"GIF8") {
        "image/gif"
    } else {
        "image/jpeg"
    }
}

/// Is this host safe to fetch server-side (not loopback/private/link-local)?
pub async fn public_host(url: &url::Url) -> bool {
    let Some(host) = url.host_str() else { return false };
    if host.eq_ignore_ascii_case("localhost") || host.ends_with(".local") || host.ends_with(".internal") {
        return false;
    }
    let port = url.port_or_known_default().unwrap_or(443);
    let Ok(addrs) = tokio::net::lookup_host((host, port)).await else { return false };
    let mut any = false;
    for a in addrs {
        any = true;
        let ip = a.ip();
        let bad = match ip {
            std::net::IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_unspecified() || v4.is_broadcast() || v4.octets()[0] == 100 && (v4.octets()[1] & 0xc0) == 64,
            std::net::IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified() || (v6.segments()[0] & 0xfe00) == 0xfc00 || (v6.segments()[0] & 0xffc0) == 0xfe80,
        };
        if bad {
            return false;
        }
    }
    any
}

/// External artwork (provider thumbnails), fetched once and cached on disk.
pub async fn remote_art(s: &AppState, url: &str, size: Option<u32>, req: Request) -> Result<Response> {
    let parsed = url::Url::parse(url).map_err(|_| Error::invalid("invalid url"))?;
    if !matches!(parsed.scheme(), "http" | "https") || !public_host(&parsed).await {
        return Err(Error::invalid("url not allowed"));
    }
    let name = ids::sha256_hex(url);
    let http = s.http.clone();
    let u = url.to_string();
    let path = s
        .cache
        .get_or_create(Area::RemoteArt, &name, move |tmp| async move {
            let resp = http.get(&u).timeout(Duration::from_secs(20)).send().await?;
            if !resp.status().is_success() {
                return Err(Error::upstream("artwork", format!("HTTP {}", resp.status())));
            }
            let ct = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
            if !ct.starts_with("image/") {
                return Err(Error::invalid("not an image"));
            }
            let bytes = resp.bytes().await?;
            if bytes.len() > crate::artwork::MAX_ART_BYTES {
                return Err(Error::invalid("image too large"));
            }
            tokio::fs::write(&tmp, &bytes).await?;
            Ok(())
        })
        .await?;
    let cache = [(header::CACHE_CONTROL, "public, max-age=604800".to_string())];
    match size {
        None => {
            let bytes = tokio::fs::read(&path).await?;
            Ok(serve_path(path, req, image_mime(&bytes), &cache).await)
        }
        Some(px) => {
            let px = px.clamp(32, 1024);
            let rname = format!("{name}-{px}.jpg");
            let src = path.clone();
            let out = s
                .cache
                .get_or_create(Area::RemoteArt, &rname, move |tmp| async move {
                    let bytes = tokio::fs::read(&src).await?;
                    let out = tokio::task::spawn_blocking(move || jammie_media::artwork::resize_jpeg(&bytes, px))
                        .await
                        .map_err(|e| Error::other(e.to_string()))??;
                    tokio::fs::write(&tmp, out).await?;
                    Ok(())
                })
                .await?;
            Ok(serve_path(out, req, "image/jpeg", &cache).await)
        }
    }
}

/// "Artist - Title" for download file names.
pub async fn download_name(s: &AppState, track_id: &str) -> Result<String> {
    let id = track_id.to_string();
    let (artist, title): (String, String) = s
        .db
        .read(move |c| {
            Ok(c.query_row("SELECT artist_credit, title FROM tracks WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?
                .ok_or_else(|| Error::not_found("track"))?)
        })
        .await?;
    Ok(crate::util::safe_component(&format!("{artist} - {title}")))
}

/// Stable ETag for an offline download of a track at a quality.
pub async fn offline_etag(s: &AppState, track_id: &str, quality: StreamQuality) -> Result<Option<String>> {
    let sources = sources_of(s, track_id).await?;
    let priority = s.settings.get().library.source_priority;
    Ok(choose(&sources, None, &priority).map(|src| etag_for(s, &src, quality)))
}

/// ETag of an offline file: changes when the chosen source, the quality or its bitrate changes.
pub fn etag_for(s: &AppState, src: &SourceRow, quality: StreamQuality) -> String {
    let base = src.object_hash.clone().unwrap_or_else(|| format!("{}:{}", src.provider, src.external_id.clone().unwrap_or_default()));
    let kbps = target_kbps(s, quality).map(|k| k.to_string()).unwrap_or_default();
    format!("{}-{}{}", &ids::sha256_hex(base)[..16], quality_str(quality), kbps)
}

/// Sources of many tracks at once (pins, sync).
pub fn sources_for_many(c: &rusqlite::Connection, track_ids: &[String]) -> Result<std::collections::HashMap<String, Vec<SourceRow>>> {
    let mut out: std::collections::HashMap<String, Vec<SourceRow>> = std::collections::HashMap::new();
    for chunk in track_ids.chunks(900) {
        let mut ps = jammie_core::db::util::Params::new();
        let list = ps.push_list(chunk.iter().cloned());
        let mut st = c.prepare(&format!("{SOURCE_SELECT} WHERE track_id IN ({list})"))?;
        for r in st.query_map(&ps.as_params()[..], row_to_source)? {
            let r = r?;
            out.entry(r.track_id.clone()).or_default().push(r);
        }
    }
    Ok(out)
}
