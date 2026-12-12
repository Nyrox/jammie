use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use jammie_api::*;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::auth::AuthDevice;
use crate::error::{ApiResult, Res};
use crate::state::AppState;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list))
        .routes(routes!(get_job))
        .routes(routes!(children))
        .routes(routes!(cancel))
        .routes(routes!(retry))
        .routes(routes!(clear_finished))
}

#[utoipa::path(get, path = "/jobs", tag = "jobs", params(JobsQuery), responses((status = 200, body = Page<Job>)))]
async fn list(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<JobsQuery>) -> ApiResult<Page<Job>> {
    let statuses: Vec<String> = q
        .status
        .as_deref()
        .map(|v| v.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect())
        .unwrap_or_default();
    let limit = q.limit.unwrap_or(50).clamp(1, 500);
    let offset = crate::util::parse_offset_cursor(q.cursor.as_deref());
    let roots = q.roots.unwrap_or(q.parent_id.is_none());
    let (items, total) = s.jobs.list(statuses, q.kind, q.parent_id, roots, limit, offset).await?;
    let next = offset + items.len() as i64;
    Ok(Json(Page { next_cursor: (next < total).then(|| crate::util::offset_cursor(next)), total: Some(total), items }))
}

#[utoipa::path(get, path = "/jobs/{id}", tag = "jobs", responses((status = 200, body = Job)))]
async fn get_job(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>) -> ApiResult<Job> {
    Ok(Json(s.jobs.get(&id).await?))
}

#[utoipa::path(get, path = "/jobs/{id}/children", tag = "jobs", responses((status = 200, body = Vec<Job>)))]
async fn children(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>) -> ApiResult<Vec<Job>> {
    Ok(Json(s.jobs.children(&id).await?))
}

#[utoipa::path(post, path = "/jobs/{id}/cancel", tag = "jobs", responses((status = 204)))]
async fn cancel(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>) -> Res<StatusCode> {
    s.jobs.cancel(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(post, path = "/jobs/{id}/retry", tag = "jobs", responses((status = 200, body = Job)))]
async fn retry(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>) -> ApiResult<Job> {
    Ok(Json(s.jobs.retry(&id).await?))
}

#[utoipa::path(delete, path = "/jobs/finished", tag = "jobs", responses((status = 204)))]
async fn clear_finished(State(s): State<AppState>, _d: AuthDevice) -> Res<StatusCode> {
    s.jobs.clear_finished().await?;
    Ok(StatusCode::NO_CONTENT)
}
