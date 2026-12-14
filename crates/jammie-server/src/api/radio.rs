use axum::Json;
use axum::extract::{Path, Query, State};
use jammie_api::*;
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::api::rd;
use crate::auth::AuthDevice;
use crate::error::ApiResult;
use crate::library;
use crate::reco;
use crate::state::AppState;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(radio))
        .routes(routes!(presets))
        .routes(routes!(mixes))
        .routes(routes!(recommended_artists))
        .routes(routes!(missing_releases))
        .routes(routes!(missing_sources))
        .routes(routes!(missing_songs))
        .routes(routes!(new_songs))
        .routes(routes!(not_interested))
        .routes(routes!(similar_artists))
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct LimitQuery {
    pub limit: Option<u32>,
}

#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PageQuery {
    pub limit: Option<u32>,
    /// Items to skip (for "show more").
    pub offset: Option<u32>,
}

/// Generate an explainable radio from seeds. Every track lists the weighted features that put it there.
#[utoipa::path(post, path = "/radio", tag = "radio", request_body = RadioRequest, responses((status = 200, body = RadioResponse)))]
async fn radio(State(s): State<AppState>, _d: AuthDevice, Json(req): Json<RadioRequest>) -> ApiResult<RadioResponse> {
    Ok(Json(reco::generate(&s, req).await?))
}

#[utoipa::path(get, path = "/radio/presets", tag = "radio", responses((status = 200, body = Vec<PresetInfo>)))]
async fn presets(_d: AuthDevice) -> ApiResult<Vec<PresetInfo>> {
    Ok(Json(reco::presets()))
}

#[utoipa::path(get, path = "/recommendations/mixes", tag = "radio", responses((status = 200, body = Vec<MixSummary>)))]
async fn mixes(State(s): State<AppState>, _d: AuthDevice) -> ApiResult<Vec<MixSummary>> {
    Ok(Json(rd(&s, reco::mixes::list).await?))
}

/// Artists you don't have yet, aggregated over your most played artists, with a picture
/// (Deezer, looked up once and kept).
#[utoipa::path(get, path = "/recommendations/artists", tag = "radio", params(PageQuery), responses((status = 200, body = Vec<SimilarArtist>)))]
async fn recommended_artists(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<PageQuery>) -> ApiResult<Vec<SimilarArtist>> {
    let limit = crate::util::clamp_limit(q.limit, 40, 200) as usize;
    let offset = q.offset.unwrap_or(0).min(1000) as usize;
    // Artists you've heard on Last.fm aren't new to you (fetch extra to make up for them).
    let heard = reco::songs::heard_on_lastfm(&s).await;
    let extra = if heard.is_empty() { 0 } else { 2 * (offset + limit) };
    let mut list: Vec<SimilarArtist> = rd(&s, move |c| reco::similar::recommended(c, offset + limit + extra))
        .await?
        .into_iter()
        .filter(|a| a.artist.is_some() || !heard.contains(&jammie_core::text::compact_artist_key(&a.name)))
        .skip(offset)
        .take(limit)
        .collect();
    let deezer = s.integrations.get(&s.settings).meta.deezer.clone();
    let lookups = list.iter().map(|a| {
        let (deezer, name, has) = (deezer.clone(), a.name.clone(), a.image_url.is_some());
        async move {
            if has {
                return None;
            }
            tokio::time::timeout(std::time::Duration::from_secs(5), deezer.artist_image(&name)).await.ok()?.ok()?
        }
    });
    let found: Vec<Option<String>> = futures::future::join_all(lookups).await;
    let mut store = Vec::new();
    for (a, url) in list.iter_mut().zip(found) {
        if let Some(u) = url {
            store.push((a.name.clone(), u.clone()));
            a.image_url = Some(u);
        }
    }
    if !store.is_empty() {
        let _ = crate::api::wr(&s, move |c| {
            for (name, url) in &store {
                c.execute(
                    "UPDATE artist_similarity SET other_image_url = ?2 WHERE other_artist_id IS NULL AND other_image_url IS NULL AND jm_match_key(other_name) = jm_match_key(?1)",
                    rusqlite::params![name, url],
                )?;
            }
            Ok(())
        })
        .await;
    }
    Ok(Json(list))
}

/// Releases by your artists that you don't have (all types), interleaved across artists.
/// Discographies are refreshed in the background; `artists_checked` shows how far.
#[utoipa::path(get, path = "/recommendations/missing", tag = "radio", params(LimitQuery), responses((status = 200, body = MissingReleases)))]
async fn missing_releases(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<LimitQuery>) -> ApiResult<MissingReleases> {
    let limit = crate::util::clamp_limit(q.limit, 120, 500) as usize;
    Ok(Json(rd(&s, move |c| reco::discover::missing_releases(c, limit)).await?))
}

/// Best-known songs by your most played artists that you don't have, playable (cached a few hours).
/// `page` 0 (your 10 most played artists) is kept fresh in the background; later pages are made
/// when asked for and kept for a few hours.
#[utoipa::path(get, path = "/recommendations/missing-songs", tag = "radio", params(SongsPage), responses((status = 200, body = DiscoverSongs)))]
async fn missing_songs(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<SongsPage>) -> ApiResult<DiscoverSongs> {
    Ok(Json(match q.page.unwrap_or(0) {
        0 => reco::discover::songs(&s, reco::discover::SongList::Missing).await?,
        p => reco::discover::missing_songs_page(&s, p.min(100) as usize).await?,
    }))
}

/// A playable song by each artist new to you (similar to the ones you play), with why.
/// `page` 0 is kept fresh in the background; later pages ("show more") are made when asked for
/// (a few seconds) and kept for a few hours.
#[utoipa::path(get, path = "/recommendations/new-songs", tag = "radio", params(SongsPage), responses((status = 200, body = DiscoverSongs)))]
async fn new_songs(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<SongsPage>) -> ApiResult<DiscoverSongs> {
    Ok(Json(match q.page.unwrap_or(0) {
        0 => reco::discover::songs(&s, reco::discover::SongList::New).await?,
        p => reco::discover::new_songs_page(&s, p.min(40) as usize).await?,
    }))
}

#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SongsPage {
    pub page: Option<u32>,
}

/// "Don't recommend this again" (or with `undo`, take it back) for an artist or a song.
#[utoipa::path(post, path = "/recommendations/not-interested", tag = "radio", request_body = NotInterested, responses((status = 204)))]
async fn not_interested(State(s): State<AppState>, _d: AuthDevice, Json(b): Json<NotInterested>) -> crate::error::Res<axum::http::StatusCode> {
    let undo = b.undo.unwrap_or(false);
    crate::api::wr(&s, move |c| reco::blocked::set(c, &b.artist, b.title.as_deref(), undo)).await?;
    Ok(axum::http::StatusCode::NO_CONTENT)
}

/// Look missing releases up on the streaming providers (those not looked up yet), so they can be
/// fetched straight away; at most 24, four at a time.
#[utoipa::path(post, path = "/recommendations/missing/sources", tag = "radio", request_body = LookupSourcesRequest, responses((status = 200, body = Vec<EntrySources>)))]
async fn missing_sources(State(s): State<AppState>, _d: AuthDevice, Json(b): Json<LookupSourcesRequest>) -> ApiResult<Vec<EntrySources>> {
    use futures::StreamExt;
    let ids: Vec<String> = b.entry_ids.into_iter().take(24).collect();
    let out: Vec<EntrySources> = futures::stream::iter(ids)
        .map(|id| {
            let s = s.clone();
            async move {
                let looked = tokio::time::timeout(std::time::Duration::from_secs(20), crate::enrich::discography::lookup_entry_sources(&s, &id)).await;
                match looked {
                    Ok(Ok(sources)) => Some(EntrySources { id, sources }),
                    _ => None,
                }
            }
        })
        .buffer_unordered(4)
        .filter_map(|x| async move { x })
        .collect()
        .await;
    Ok(Json(out))
}

#[utoipa::path(get, path = "/artists/{id}/similar", tag = "library", params(LimitQuery), responses((status = 200, body = SimilarArtists)))]
async fn similar_artists(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Query(q): Query<LimitQuery>) -> ApiResult<SimilarArtists> {
    let limit = crate::util::clamp_limit(q.limit, 24, 100) as usize;
    Ok(Json(
        rd(&s, move |c| {
            library::ensure_exists(c, EntityType::Artist, &id)?;
            reco::similar::for_artist(c, &id, limit)
        })
        .await?,
    ))
}
