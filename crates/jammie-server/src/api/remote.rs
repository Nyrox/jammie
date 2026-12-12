use axum::Json;
use axum::extract::{Path, Query, State};
use jammie_api::*;
use jammie_core::{Error, Result, text};
use jammie_sources::SearchKinds;
use jammie_sources::matcher::{AlbumQuery, TrackQuery};
use rusqlite::{Connection, OptionalExtension, params};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::api::rd;
use crate::auth::AuthDevice;
use crate::error::ApiResult;
use crate::state::AppState;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(search))
        .routes(routes!(album))
        .routes(routes!(artist))
        .routes(routes!(track))
        .routes(routes!(resolve_track))
        .routes(routes!(resolve_album))
        .routes(routes!(parse_url))
}

pub fn provider_str(p: RemoteProvider) -> &'static str {
    match p {
        RemoteProvider::Youtube => "youtube",
        RemoteProvider::Soundcloud => "soundcloud",
        RemoteProvider::Bandcamp => "bandcamp",
        RemoteProvider::Spotify => "spotify",
    }
}

pub fn parse_provider(s: &str) -> Result<RemoteProvider> {
    Ok(match s.to_ascii_lowercase().as_str() {
        "youtube" | "yt" | "ytmusic" => RemoteProvider::Youtube,
        "soundcloud" | "sc" => RemoteProvider::Soundcloud,
        "bandcamp" | "bc" => RemoteProvider::Bandcamp,
        "spotify" => RemoteProvider::Spotify,
        other => return Err(Error::invalid(format!("unknown provider {other}"))),
    })
}

fn parse_providers(s: Option<&str>, all: Vec<RemoteProvider>) -> Vec<RemoteProvider> {
    match s.map(str::trim).filter(|s| !s.is_empty()) {
        Some(list) => list.split(',').filter_map(|p| parse_provider(p.trim()).ok()).collect(),
        None => all,
    }
}

/// Link remote items to what the library already has (by stored source id, else by names).
pub fn annotate_tracks(c: &Connection, tracks: &mut [RemoteTrack]) -> Result<()> {
    for t in tracks.iter_mut() {
        let p = provider_str(t.provider);
        // Bandcamp search ids are `t:<album id>:<track id>`; downloads store the track id.
        let short = match t.provider {
            RemoteProvider::Bandcamp => t.id.strip_prefix("t:").and_then(|rest| rest.rsplit(':').next()).unwrap_or(&t.id),
            _ => &t.id,
        };
        let by_source: Option<String> = c
            .query_row(
                "SELECT track_id FROM sources WHERE provider = ?1 AND external_id IN (?2, ?3) LIMIT 1",
                params![p, t.id, short],
                |r| r.get(0),
            )
            .optional()?;
        t.library_track_id = match by_source {
            Some(id) => Some(id),
            None => library_track_by_name(c, &t.artist, &t.title)?,
        };
    }
    Ok(())
}

/// A library track with this title by this artist (or artist credit), compared loosely.
pub fn library_track_by_name(c: &Connection, artist: &str, title: &str) -> Result<Option<String>> {
    Ok(c.query_row(
        "SELECT t.id FROM tracks t JOIN track_artists ta ON ta.track_id = t.id JOIN artists ar ON ar.id = ta.artist_id
         WHERE t.title_fold = ?1 AND (ar.name_fold = ?2 OR jm_match_key(t.artist_credit) = ?2) LIMIT 1",
        params![text::match_key(&text::clean_title(title)), text::match_key(artist)],
        |r| r.get(0),
    )
    .optional()?)
}

pub fn annotate_albums(c: &Connection, albums: &mut [RemoteAlbum]) -> Result<()> {
    for a in albums.iter_mut() {
        a.library_album_id = c
            .query_row(
                "SELECT entity_id FROM external_links WHERE entity_type = 'album' AND provider = ?1 AND external_id = ?2 LIMIT 1",
                params![provider_str(a.provider), a.id],
                |r| r.get(0),
            )
            .optional()?;
        if a.library_album_id.is_none() {
            a.library_album_id = c
                .query_row(
                    "SELECT al.id FROM albums al JOIN album_artists aa ON aa.album_id = al.id JOIN artists ar ON ar.id = aa.artist_id
                     WHERE al.title_fold = ?1 AND ar.name_fold = ?2 LIMIT 1",
                    params![text::match_key(&text::clean_title(&a.title)), text::match_key(&a.artist)],
                    |r| r.get(0),
                )
                .optional()?;
        }
        annotate_tracks(c, &mut a.tracks)?;
    }
    Ok(())
}

pub fn annotate_artists(c: &Connection, artists: &mut [RemoteArtist]) -> Result<()> {
    for a in artists.iter_mut() {
        a.library_artist_id = c
            .query_row(
                "SELECT id FROM artists WHERE name_fold = ?1 AND (id IN (SELECT artist_id FROM album_artists) OR id IN (SELECT artist_id FROM track_artists)) LIMIT 1",
                [text::match_key(&a.name)],
                |r| r.get(0),
            )
            .optional()?;
    }
    Ok(())
}

#[utoipa::path(get, path = "/remote/search", tag = "remote", params(RemoteSearchQuery), responses((status = 200, body = RemoteSearchResponse)))]
async fn search(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<RemoteSearchQuery>) -> ApiResult<RemoteSearchResponse> {
    if q.q.trim().is_empty() {
        return Ok(Json(RemoteSearchResponse { results: vec![] }));
    }
    let integ = s.integrations.get(&s.settings);
    let providers = parse_providers(q.providers.as_deref(), integ.sources.enabled());
    let kinds = SearchKinds::parse(q.kinds.as_deref());
    let limit = q.limit.unwrap_or(10).clamp(1, 50) as usize;
    let mut res = integ.sources.search_all(q.q.trim(), kinds, &providers, limit).await;
    let annotated = rd(&s, move |c| {
        for r in res.results.iter_mut() {
            annotate_tracks(c, &mut r.tracks)?;
            annotate_albums(c, &mut r.albums)?;
            annotate_artists(c, &mut r.artists)?;
        }
        Ok(res)
    })
    .await?;
    Ok(Json(annotated))
}

#[utoipa::path(get, path = "/remote/{provider}/albums/{id}", tag = "remote", responses((status = 200, body = RemoteAlbum)))]
async fn album(State(s): State<AppState>, _d: AuthDevice, Path((provider, id)): Path<(String, String)>) -> ApiResult<RemoteAlbum> {
    let p = parse_provider(&provider)?;
    let integ = s.integrations.get(&s.settings);
    let a = integ.sources.album(p, &id).await?;
    Ok(Json(
        rd(&s, move |c| {
            let mut v = [a];
            annotate_albums(c, &mut v)?;
            let [a] = v;
            Ok(a)
        })
        .await?,
    ))
}

#[utoipa::path(get, path = "/remote/{provider}/artists/{id}", tag = "remote", responses((status = 200, body = RemoteArtistDetail)))]
async fn artist(State(s): State<AppState>, _d: AuthDevice, Path((provider, id)): Path<(String, String)>) -> ApiResult<RemoteArtistDetail> {
    let p = parse_provider(&provider)?;
    let integ = s.integrations.get(&s.settings);
    let mut d = integ.sources.artist(p, &id).await?;
    let d = rd(&s, move |c| {
        let mut a = [d.artist.clone()];
        annotate_artists(c, &mut a)?;
        d.artist = a[0].clone();
        annotate_albums(c, &mut d.albums)?;
        annotate_tracks(c, &mut d.top_tracks)?;
        Ok(d)
    })
    .await?;
    Ok(Json(d))
}

#[utoipa::path(get, path = "/remote/{provider}/tracks/{id}", tag = "remote", responses((status = 200, body = RemoteTrack)))]
async fn track(State(s): State<AppState>, _d: AuthDevice, Path((provider, id)): Path<(String, String)>) -> ApiResult<RemoteTrack> {
    let p = parse_provider(&provider)?;
    let integ = s.integrations.get(&s.settings);
    let t = integ.sources.track(p, &id).await?;
    Ok(Json(
        rd(&s, move |c| {
            let mut v = [t];
            annotate_tracks(c, &mut v)?;
            let [t] = v;
            Ok(t)
        })
        .await?,
    ))
}

#[utoipa::path(post, path = "/remote/resolve/track", tag = "remote", request_body = ResolveTrackRequest, responses((status = 200, body = Vec<ResolvedTrack>)))]
async fn resolve_track(State(s): State<AppState>, _d: AuthDevice, Json(req): Json<ResolveTrackRequest>) -> ApiResult<Vec<ResolvedTrack>> {
    let integ = s.integrations.get(&s.settings);
    let providers = req.providers.clone().unwrap_or_else(|| integ.sources.priority());
    let q = TrackQuery { title: req.title, artist: req.artist, album: req.album, duration_ms: req.duration_ms, isrc: req.isrc };
    Ok(Json(jammie_sources::matcher::resolve_track(&integ.sources, &q, &providers, 8).await?))
}

#[utoipa::path(post, path = "/remote/resolve/album", tag = "remote", request_body = ResolveAlbumRequest, responses((status = 200, body = Vec<ResolvedAlbum>)))]
async fn resolve_album(State(s): State<AppState>, _d: AuthDevice, Json(req): Json<ResolveAlbumRequest>) -> ApiResult<Vec<ResolvedAlbum>> {
    let integ = s.integrations.get(&s.settings);
    let providers = req.providers.clone().unwrap_or_else(|| integ.sources.priority());
    let q = AlbumQuery { title: req.title, artist: req.artist, year: req.year, track_count: req.track_count };
    Ok(Json(jammie_sources::matcher::resolve_album(&integ.sources, &q, &providers, 6).await?))
}

#[utoipa::path(post, path = "/remote/parse-url", tag = "remote", request_body = AcquireUrlRequest, responses((status = 200, body = UrlPreview)))]
async fn parse_url(State(s): State<AppState>, _d: AuthDevice, Json(req): Json<AcquireUrlRequest>) -> ApiResult<UrlPreview> {
    let integ = s.integrations.get(&s.settings);
    let parsed = integ.sources.parse_url(req.url.trim()).ok_or_else(|| Error::invalid("not a YouTube, SoundCloud, Bandcamp or Spotify link"))?;
    let mut out = UrlPreview { kind: String::new(), provider: parsed.provider, id: parsed.id.clone(), track: None, album: None, artist: None, playlist: None };
    match parsed.kind {
        jammie_sources::UrlKind::Track => {
            out.kind = "track".into();
            out.track = Some(integ.sources.track(parsed.provider, &parsed.id).await?);
        }
        jammie_sources::UrlKind::Album => {
            out.kind = "album".into();
            out.album = Some(integ.sources.album(parsed.provider, &parsed.id).await?);
        }
        jammie_sources::UrlKind::Artist => {
            out.kind = "artist".into();
            out.artist = Some(integ.sources.artist(parsed.provider, &parsed.id).await?);
        }
        jammie_sources::UrlKind::Playlist => {
            out.kind = "playlist".into();
            let p = integ.sources.playlist(parsed.provider, &parsed.id).await?;
            out.playlist = Some(RemotePlaylistPreview { title: p.title, description: p.description, artwork_url: p.artwork_url, url: p.url, tracks: p.tracks });
        }
    }
    let out = rd(&s, move |c| {
        let mut out = out;
        if let Some(t) = out.track.take() {
            let mut v = [t];
            annotate_tracks(c, &mut v)?;
            let [t] = v;
            out.track = Some(t);
        }
        if let Some(a) = out.album.take() {
            let mut v = [a];
            annotate_albums(c, &mut v)?;
            let [a] = v;
            out.album = Some(a);
        }
        if let Some(p) = out.playlist.as_mut() {
            annotate_tracks(c, &mut p.tracks)?;
        }
        Ok(out)
    })
    .await?;
    Ok(Json(out))
}
