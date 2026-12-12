use axum::Json;
use axum::extract::{Query, State};
use jammie_api::*;
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::api::{rd, wr};
use crate::auth::AuthDevice;
use crate::error::ApiResult;
use crate::plays;
use crate::state::AppState;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(home))
        .routes(routes!(recently_added))
        .routes(routes!(random_albums))
        .routes(routes!(recent))
        .routes(routes!(top_tracks))
        .routes(routes!(top_albums))
        .routes(routes!(top_artists))
        .routes(routes!(overview))
        .routes(routes!(history, report))
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PageQuery {
    pub limit: Option<u32>,
    pub cursor: Option<String>,
    pub seed: Option<i64>,
}

#[utoipa::path(get, path = "/browse/home", tag = "browse", responses((status = 200, body = HomeFeed)))]
async fn home(State(s): State<AppState>, _d: AuthDevice) -> ApiResult<HomeFeed> {
    Ok(Json(
        rd(&s, |c| {
            let mixes = crate::reco::mixes::list(c).unwrap_or_default();
            plays::home(c, mixes)
        })
        .await?,
    ))
}

#[utoipa::path(get, path = "/browse/recently-added", tag = "browse", params(PageQuery), responses((status = 200, body = Page<AlbumSummary>)))]
async fn recently_added(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<PageQuery>) -> ApiResult<Page<AlbumSummary>> {
    let limit = crate::util::clamp_limit(q.limit, 50, 200);
    let offset = crate::util::parse_offset_cursor(q.cursor.as_deref());
    Ok(Json(rd(&s, move |c| plays::recently_added(c, limit, offset)).await?))
}

#[utoipa::path(get, path = "/browse/random-albums", tag = "browse", params(PageQuery), responses((status = 200, body = Vec<AlbumSummary>)))]
async fn random_albums(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<PageQuery>) -> ApiResult<Vec<AlbumSummary>> {
    let limit = crate::util::clamp_limit(q.limit, 24, 200);
    let seed = q.seed.unwrap_or_else(|| fastrand::i64(0..i64::MAX));
    Ok(Json(rd(&s, move |c| plays::random_albums(c, limit, seed)).await?))
}

#[utoipa::path(get, path = "/browse/recent", tag = "browse", params(PageQuery), responses((status = 200, body = Vec<RecentContext>)))]
async fn recent(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<PageQuery>) -> ApiResult<Vec<RecentContext>> {
    let limit = crate::util::clamp_limit(q.limit, 20, 100) as usize;
    Ok(Json(rd(&s, move |c| plays::recent_contexts(c, limit)).await?))
}

#[utoipa::path(get, path = "/stats/top-tracks", tag = "browse", params(StatsQuery), responses((status = 200, body = Vec<TopTrack>)))]
async fn top_tracks(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<StatsQuery>) -> ApiResult<Vec<TopTrack>> {
    let (r, l) = (q.range.unwrap_or(StatsRange::Month), crate::util::clamp_limit(q.limit, 50, 500));
    Ok(Json(rd(&s, move |c| plays::top_tracks(c, r, l)).await?))
}

#[utoipa::path(get, path = "/stats/top-albums", tag = "browse", params(StatsQuery), responses((status = 200, body = Vec<TopAlbum>)))]
async fn top_albums(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<StatsQuery>) -> ApiResult<Vec<TopAlbum>> {
    let (r, l) = (q.range.unwrap_or(StatsRange::Month), crate::util::clamp_limit(q.limit, 50, 500));
    Ok(Json(rd(&s, move |c| plays::top_albums(c, r, l)).await?))
}

#[utoipa::path(get, path = "/stats/top-artists", tag = "browse", params(StatsQuery), responses((status = 200, body = Vec<TopArtist>)))]
async fn top_artists(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<StatsQuery>) -> ApiResult<Vec<TopArtist>> {
    let (r, l) = (q.range.unwrap_or(StatsRange::Month), crate::util::clamp_limit(q.limit, 50, 500));
    Ok(Json(rd(&s, move |c| plays::top_artists(c, r, l)).await?))
}

#[utoipa::path(get, path = "/stats/overview", tag = "browse", params(StatsQuery), responses((status = 200, body = ListeningOverview)))]
async fn overview(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<StatsQuery>) -> ApiResult<ListeningOverview> {
    let r = q.range.unwrap_or(StatsRange::Month);
    Ok(Json(rd(&s, move |c| plays::overview(c, r)).await?))
}

#[utoipa::path(get, path = "/plays", tag = "browse", params(PageQuery), responses((status = 200, body = Page<PlayHistoryItem>)))]
async fn history(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<PageQuery>) -> ApiResult<Page<PlayHistoryItem>> {
    let limit = crate::util::clamp_limit(q.limit, 50, 500);
    let offset = crate::util::parse_offset_cursor(q.cursor.as_deref());
    Ok(Json(rd(&s, move |c| plays::history(c, limit, offset)).await?))
}

#[utoipa::path(post, path = "/plays", tag = "browse", request_body = ReportPlays, responses((status = 200, body = ReportPlaysResult)))]
async fn report(State(s): State<AppState>, dev: AuthDevice, Json(req): Json<ReportPlays>) -> ApiResult<ReportPlaysResult> {
    if req.plays.len() > 5000 {
        return Err(jammie_core::Error::invalid("too many plays in one report").into());
    }
    let id = dev.id.clone();
    let res = wr(&s, move |tx| plays::record(tx, &id, &req.plays)).await?;
    if res.accepted > 0 {
        crate::lastfm::on_plays_recorded(&s).await;
    }
    Ok(Json(res))
}
