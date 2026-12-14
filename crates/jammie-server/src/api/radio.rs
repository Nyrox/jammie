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

/// Artists you don't have yet, aggregated over your most played artists.
#[utoipa::path(get, path = "/recommendations/artists", tag = "radio", params(LimitQuery), responses((status = 200, body = Vec<SimilarArtist>)))]
async fn recommended_artists(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<LimitQuery>) -> ApiResult<Vec<SimilarArtist>> {
    let limit = crate::util::clamp_limit(q.limit, 40, 200) as usize;
    Ok(Json(rd(&s, move |c| reco::similar::recommended(c, limit)).await?))
}

/// Releases by your artists that you don't have (all types), interleaved across artists.
/// Discographies are refreshed in the background; `artists_checked` shows how far.
#[utoipa::path(get, path = "/recommendations/missing", tag = "radio", params(LimitQuery), responses((status = 200, body = MissingReleases)))]
async fn missing_releases(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<LimitQuery>) -> ApiResult<MissingReleases> {
    let limit = crate::util::clamp_limit(q.limit, 120, 500) as usize;
    Ok(Json(rd(&s, move |c| reco::discover::missing_releases(c, limit)).await?))
}

/// Best-known songs by your most played artists that you don't have, playable (cached a few hours).
#[utoipa::path(get, path = "/recommendations/missing-songs", tag = "radio", responses((status = 200, body = DiscoverSongs)))]
async fn missing_songs(State(s): State<AppState>, _d: AuthDevice) -> ApiResult<DiscoverSongs> {
    Ok(Json(reco::discover::songs(&s, reco::discover::SongList::Missing).await?))
}

/// A playable song by each artist new to you (similar to the ones you play), with why.
#[utoipa::path(get, path = "/recommendations/new-songs", tag = "radio", responses((status = 200, body = DiscoverSongs)))]
async fn new_songs(State(s): State<AppState>, _d: AuthDevice) -> ApiResult<DiscoverSongs> {
    Ok(Json(reco::discover::songs(&s, reco::discover::SongList::New).await?))
}

/// "Don't recommend this again" (or with `undo`, take it back) for an artist or a song.
#[utoipa::path(post, path = "/recommendations/not-interested", tag = "radio", request_body = NotInterested, responses((status = 204)))]
async fn not_interested(State(s): State<AppState>, _d: AuthDevice, Json(b): Json<NotInterested>) -> crate::error::Res<axum::http::StatusCode> {
    let undo = b.undo.unwrap_or(false);
    crate::api::wr(&s, move |c| reco::blocked::set(c, &b.artist, b.title.as_deref(), undo)).await?;
    Ok(axum::http::StatusCode::NO_CONTENT)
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
