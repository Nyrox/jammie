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
        .routes(routes!(match_tracks))
        .routes(routes!(resolve_album))
        .routes(routes!(parse_url))
        .routes(routes!(artist_elsewhere))
        .routes(routes!(genre_online))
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

/// Link remote items to what the library already has: by stored source id, ISRC, else by
/// artist and title compared loosely (a copy from any source counts).
pub fn annotate_tracks(c: &Connection, tracks: &mut [RemoteTrack]) -> Result<()> {
    for t in tracks.iter_mut() {
        t.library_track_id = crate::songmatch::library_match(c, t)?;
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

#[derive(serde::Deserialize, utoipa::IntoParams)]
struct GenreOnlineQuery {
    /// How many songs (default 20, at most 60).
    limit: Option<usize>,
}

/// A genre's most played songs online (Last.fm's chart for its name) as playable copies, owned
/// ones marked. Empty without Last.fm.
#[utoipa::path(get, path = "/genres/{id}/online", tag = "genres", params(GenreOnlineQuery), responses((status = 200, body = Vec<RemoteTrack>)))]
async fn genre_online(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Query(q): Query<GenreOnlineQuery>) -> ApiResult<Vec<RemoteTrack>> {
    let name: Option<String> = rd(&s, move |c| Ok(c.query_row("SELECT name FROM genres WHERE id = ?1", [id], |r| r.get(0)).optional()?)).await?;
    let name = name.ok_or_else(|| Error::not_found("genre"))?;
    let want = q.limit.unwrap_or(20).clamp(1, 60);
    let songs = crate::reco::songs::genre_chart(&s, &[name]).await;
    let mut seen = std::collections::HashSet::new();
    let tracks: Vec<RemoteTrack> = crate::reco::songs::resolve(&s, &songs, want, "genre", 1.0)
        .await
        .into_iter()
        .filter_map(|r| r.remote)
        .filter(|t| seen.insert((t.provider, t.id.clone())))
        .collect();
    Ok(Json(
        rd(&s, move |c| {
            let mut v = tracks;
            annotate_tracks(c, &mut v)?;
            Ok(v)
        })
        .await?,
    ))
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

/// Songs as well as they can be made out (best effort, never an error for a song that can't):
/// names, album and artwork from a catalogue for bare uploads, the library's copy from any
/// source, and the same song on a source the settings rank higher. At most 25 at a time.
/// `local` answers at once with only what the library knows.
#[utoipa::path(post, path = "/remote/match", tag = "remote", request_body = MatchTracksRequest, responses((status = 200, body = Vec<TrackMatch>)))]
async fn match_tracks(State(s): State<AppState>, _d: AuthDevice, Json(req): Json<MatchTracksRequest>) -> ApiResult<Vec<TrackMatch>> {
    if req.tracks.len() > 25 {
        return Err(Error::invalid("at most 25 songs at a time").into());
    }
    Ok(Json(crate::songmatch::match_tracks(&s, req.tracks, req.local.unwrap_or(false)).await))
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
    // Providers unreachable: nothing found (album pages ask on their own, and can do without).
    match jammie_sources::matcher::resolve_album(&integ.sources, &q, &providers, 6).await {
        Ok(v) => Ok(Json(v)),
        Err(e) if matches!(e, Error::Upstream { .. }) || e.is_transient() => {
            tracing::debug!(error = %e, "album lookup failed");
            Ok(Json(vec![]))
        }
        Err(e) => Err(e.into()),
    }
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

#[utoipa::path(get, path = "/artists/{id}/elsewhere", tag = "remote", responses((status = 200, body = Vec<RemoteArtist>)))]
/// A library artist's page on each enabled provider, to browse what they have there: the
/// artist's own links first (MusicBrainz lists official pages), else a search whose result has
/// exactly the artist's name. Providers that don't know the artist are left out.
async fn artist_elsewhere(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>) -> ApiResult<Vec<RemoteArtist>> {
    let id2 = id.clone();
    let (name, links): (String, Vec<String>) = rd(&s, move |c| {
        let name: String = c
            .query_row("SELECT name FROM artists WHERE id = ?1", [&id2], |r| r.get(0))
            .optional()?
            .ok_or_else(|| Error::not_found("artist"))?;
        let mut st = c.prepare("SELECT url FROM external_links WHERE entity_type = 'artist' AND entity_id = ?1 AND url IS NOT NULL")?;
        let links = st.query_map([&id2], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?;
        Ok((name, links))
    })
    .await?;
    let sources = s.integrations.get(&s.settings).sources.clone();
    let key = text::artist_key(&name);
    let lookups = sources.priority().into_iter().map(|p| {
        let (sources, name, key) = (sources.clone(), name.clone(), key.clone());
        let linked = links
            .iter()
            .filter_map(|u| sources.parse_url(u).filter(|x| x.provider == p && x.kind == jammie_sources::UrlKind::Artist).map(|x| (x.id, u.clone())))
            .next();
        async move {
            if let Some((rid, url)) = linked {
                return Some(RemoteArtist { provider: p, id: rid, url, name, image_url: None, followers: None, genres: vec![], library_artist_id: None });
            }
            let res = tokio::time::timeout(std::time::Duration::from_secs(15), sources.search(p, &name, SearchKinds::ARTISTS, 5)).await.ok()?.ok()?;
            res.artists.into_iter().find(|a| text::artist_key(&a.name) == key)
        }
    });
    let mut found: Vec<RemoteArtist> = futures::future::join_all(lookups).await.into_iter().flatten().collect();
    for a in &mut found {
        a.library_artist_id = Some(id.clone());
    }
    Ok(Json(found))
}
