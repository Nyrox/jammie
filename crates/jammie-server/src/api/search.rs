use axum::Json;
use axum::extract::{Query, State};
use jammie_api::*;
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::api::rd;
use crate::auth::AuthDevice;
use crate::error::ApiResult;
use crate::state::AppState;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(search)).routes(routes!(suggest))
}

#[utoipa::path(get, path = "/search", tag = "search", params(SearchQuery), responses((status = 200, body = SearchResponse)))]
async fn search(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<SearchQuery>) -> ApiResult<SearchResponse> {
    let limit = q.limit.unwrap_or(20).clamp(1, 200) as usize;
    Ok(Json(rd(&s, move |c| crate::search::search(c, &q.q, q.types.as_deref(), limit)).await?))
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SuggestQuery {
    pub q: String,
    pub limit: Option<u32>,
}

#[utoipa::path(get, path = "/search/suggest", tag = "search", params(SuggestQuery), responses((status = 200, body = Vec<Suggestion>)))]
async fn suggest(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<SuggestQuery>) -> ApiResult<Vec<Suggestion>> {
    if q.q.trim().is_empty() {
        return Ok(Json(vec![]));
    }
    let limit = q.limit.unwrap_or(8).clamp(1, 30) as usize;
    Ok(Json(rd(&s, move |c| crate::search::suggest(c, &q.q, limit)).await?))
}
