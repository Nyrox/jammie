use axum::Json;
use axum::extract::{Path, Query, Request, State};
use axum::response::Response;
use jammie_api::*;
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::auth::AuthDevice;
use crate::error::{ApiResult, Res};
use crate::state::AppState;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(stream))
        .routes(routes!(playback))
        .routes(routes!(download))
        .routes(routes!(remote_stream))
        .routes(routes!(art))
        .routes(routes!(remote_art))
}

#[utoipa::path(get, path = "/media/tracks/{id}/stream", tag = "media", params(StreamQuery),
    responses((status = 200, description = "audio bytes (Range supported)"), (status = 206), (status = 307, description = "redirect to a presigned URL")))]
async fn stream(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Query(q): Query<StreamQuery>, req: Request) -> Res<Response> {
    let quality = q.quality.unwrap_or(StreamQuality::Original);
    Ok(crate::media::deliver(&s, &id, quality, q.codecs.as_deref(), q.source.as_deref(), None, req).await?)
}

#[utoipa::path(get, path = "/media/tracks/{id}/playback", tag = "media", params(StreamQuery), responses((status = 200, body = PlaybackInfo)))]
async fn playback(State(s): State<AppState>, dev: AuthDevice, Path(id): Path<String>, Query(q): Query<StreamQuery>) -> ApiResult<PlaybackInfo> {
    let quality = match q.quality {
        Some(q) => q,
        None => device_quality(&s, &dev.id, false).await,
    };
    Ok(Json(crate::media::playback_info(&s, &id, quality, q.codecs.as_deref(), q.source.as_deref()).await?))
}

/// The device's configured stream/offline quality.
pub async fn device_quality(s: &AppState, device_id: &str, offline: bool) -> StreamQuality {
    let id = device_id.to_string();
    s.db
        .read(move |c| {
            let v: String = c.query_row("SELECT settings FROM devices WHERE id = ?1", [id], |r| r.get(0))?;
            let ds = crate::auth::device_settings_from_json(&v);
            Ok(if offline { ds.offline_quality } else { ds.stream_quality })
        })
        .await
        .unwrap_or(StreamQuality::Original)
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DownloadQuery {
    pub quality: Option<StreamQuality>,
    pub codecs: Option<String>,
}

#[utoipa::path(get, path = "/media/tracks/{id}/download", tag = "media", params(DownloadQuery),
    responses((status = 200, description = "audio file with Content-Disposition and ETag (offline sync)")))]
async fn download(State(s): State<AppState>, dev: AuthDevice, Path(id): Path<String>, Query(q): Query<DownloadQuery>, req: Request) -> Res<Response> {
    let quality = match q.quality {
        Some(q) => q,
        None => device_quality(&s, &dev.id, true).await,
    };
    let name = crate::media::download_name(&s, &id).await?;
    let etag = crate::media::offline_etag(&s, &id, quality).await?;
    let mut res = crate::media::deliver(&s, &id, quality, q.codecs.as_deref(), None, Some(name), req).await?;
    if let Some(e) = etag {
        if let Ok(v) = axum::http::HeaderValue::from_str(&format!("\"{e}\"")) {
            res.headers_mut().insert(axum::http::header::ETAG, v);
        }
    }
    Ok(res)
}

#[utoipa::path(get, path = "/media/remote/{provider}/{id}/stream", tag = "media",
    responses((status = 200, description = "proxied audio (Range supported)")))]
async fn remote_stream(State(s): State<AppState>, _d: AuthDevice, Path((provider, id)): Path<(String, String)>, req: Request) -> Res<Response> {
    let p = crate::api::remote::parse_provider(&provider)?;
    let headers = req.headers().clone();
    Ok(crate::media::proxy_remote(&s, p, &id, &headers, req).await?)
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ArtQuery {
    /// 64 | 128 | 256 | 512 | 1024 (rounded up); omitted = original.
    pub size: Option<u32>,
}

#[utoipa::path(get, path = "/media/art/{hash}", tag = "media", params(ArtQuery), responses((status = 200, description = "image")))]
async fn art(State(s): State<AppState>, _d: AuthDevice, Path(hash): Path<String>, Query(q): Query<ArtQuery>, req: Request) -> Res<Response> {
    Ok(crate::media::art(&s, &hash, q.size, req).await?)
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RemoteArtQuery {
    pub url: String,
    pub size: Option<u32>,
}

#[utoipa::path(get, path = "/media/remote-art", tag = "media", params(RemoteArtQuery), responses((status = 200, description = "image")))]
async fn remote_art(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<RemoteArtQuery>, req: Request) -> Res<Response> {
    Ok(crate::media::remote_art(&s, &q.url, q.size, req).await?)
}
