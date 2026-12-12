use axum::Json;
use axum::extract::State;
use jammie_api::*;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::auth::AuthDevice;
use crate::error::ApiResult;
use crate::jobs::EnqueueOpts;
use crate::state::AppState;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(reindex))
        .routes(routes!(backup))
        .routes(routes!(backups))
        .routes(routes!(rescan_quality))
}

#[utoipa::path(post, path = "/admin/reindex", tag = "admin", responses((status = 200, body = JobRef)))]
async fn reindex(State(s): State<AppState>, _d: AuthDevice) -> ApiResult<JobRef> {
    let job_id = s
        .jobs
        .enqueue("maintenance.search_reindex", "Rebuild search index", serde_json::json!({}), EnqueueOpts { dedupe_key: Some("reindex".into()), ..Default::default() })
        .await?;
    Ok(Json(JobRef { job_id }))
}

#[utoipa::path(post, path = "/admin/backup", tag = "admin", responses((status = 200, body = StatusMessage)))]
async fn backup(State(s): State<AppState>, _d: AuthDevice) -> ApiResult<StatusMessage> {
    Ok(Json(match crate::backup::run(&s).await {
        Ok(key) => StatusMessage { ok: true, message: format!("Backup stored as {key}") },
        Err(e) => StatusMessage { ok: false, message: e.to_string() },
    }))
}

#[utoipa::path(get, path = "/admin/backups", tag = "admin", responses((status = 200, body = Vec<BackupInfo>)))]
async fn backups(State(s): State<AppState>, _d: AuthDevice) -> ApiResult<Vec<BackupInfo>> {
    Ok(Json(crate::backup::list(&s.storage).await?))
}

#[utoipa::path(post, path = "/admin/rescan-quality", tag = "admin", responses((status = 200, body = JobRef)))]
async fn rescan_quality(State(s): State<AppState>, _d: AuthDevice) -> ApiResult<JobRef> {
    let job_id = s
        .jobs
        .enqueue("maintenance.rescan", "Re-analyse audio (quality, loudness, fingerprints)", serde_json::json!({}), EnqueueOpts { dedupe_key: Some("rescan".into()), ..Default::default() })
        .await?;
    Ok(Json(JobRef { job_id }))
}
