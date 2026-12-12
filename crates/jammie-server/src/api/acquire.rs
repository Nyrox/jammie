use axum::Json;
use axum::extract::State;
use jammie_api::*;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::acquire;
use crate::auth::AuthDevice;
use crate::error::ApiResult;
use crate::state::AppState;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(acquire_item))
        .routes(routes!(acquire_url))
        .routes(routes!(acquire_discography))
        .routes(routes!(bandcamp_collection))
}

/// Download a remote track, album or playlist into the library. Spotify items are matched
/// to a downloadable provider first (Spotify audio itself is never downloaded).
#[utoipa::path(post, path = "/acquire", tag = "remote", request_body = AcquireRequest, responses((status = 200, body = JobRef)))]
async fn acquire_item(State(s): State<AppState>, _d: AuthDevice, Json(req): Json<AcquireRequest>) -> ApiResult<JobRef> {
    Ok(Json(JobRef { job_id: acquire::enqueue(&s, req, None).await? }))
}

/// Download whatever a YouTube / SoundCloud / Bandcamp / Spotify URL points to.
#[utoipa::path(post, path = "/acquire/url", tag = "remote", request_body = AcquireUrlRequest, responses((status = 200, body = JobRef)))]
async fn acquire_url(State(s): State<AppState>, _d: AuthDevice, Json(req): Json<AcquireUrlRequest>) -> ApiResult<JobRef> {
    Ok(Json(JobRef { job_id: acquire::enqueue_url(&s, &req.url).await? }))
}

/// Download a release from an artist's discography using its best (or the chosen) source.
#[utoipa::path(post, path = "/acquire/discography", tag = "remote", request_body = AcquireDiscographyRequest, responses((status = 200, body = JobRef)))]
async fn acquire_discography(State(s): State<AppState>, _d: AuthDevice, Json(req): Json<AcquireDiscographyRequest>) -> ApiResult<JobRef> {
    Ok(Json(JobRef { job_id: acquire::enqueue_discography(&s, req).await? }))
}

/// Download every purchase in your Bandcamp collection that isn't in the library yet.
#[utoipa::path(post, path = "/imports/bandcamp-collection", tag = "imports", responses((status = 200, body = JobRef)))]
async fn bandcamp_collection(State(s): State<AppState>, _d: AuthDevice) -> ApiResult<JobRef> {
    Ok(Json(JobRef { job_id: acquire::enqueue_bandcamp_collection(&s).await? }))
}
