//! Imports (uploads, server folders, Jellyfin), exports and album zip downloads.

use std::path::PathBuf;

use axum::Json;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use jammie_api::*;
use jammie_core::{Error, ids};
use serde::Deserialize;
use tokio::io::AsyncWriteExt;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::auth::AuthDevice;
use crate::error::{ApiResult, Res, invalid};
use crate::ingest::jobs::{ImportFilesJob, KIND_FILES, KIND_FOLDER, staging_dir};
use crate::ingest::{export, jellyfin, paths};
use crate::jobs::EnqueueOpts;
use crate::state::AppState;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        // Uploads are streamed to disk: no body size limit on this route only.
        .merge(OpenApiRouter::new().routes(routes!(upload)).layer(DefaultBodyLimit::disable()))
        .routes(routes!(list_folders))
        .routes(routes!(import_folder))
        .routes(routes!(jellyfin_connect))
        .routes(routes!(jellyfin_import))
        .routes(routes!(export_folder))
        .routes(routes!(album_zip))
}

/// Multipart form of `POST /imports/upload` (documentation only).
#[allow(dead_code)]
#[derive(utoipa::ToSchema)]
struct UploadForm {
    /// Audio files (and optionally cover images). The file name may carry a relative path
    /// (`Artist/Album/01 Title.flac`) which is used for tag fallbacks and folder artwork.
    #[schema(value_type = Vec<String>, format = Binary)]
    files: Vec<Vec<u8>>,
}

fn unique_path(dir: &std::path::Path, rel: PathBuf) -> PathBuf {
    let p = dir.join(&rel);
    if !p.exists() {
        return p;
    }
    let stem = rel.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "file".into());
    let ext = rel.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let parent = p.parent().map(|x| x.to_path_buf()).unwrap_or_else(|| dir.to_path_buf());
    (2..).map(|i| parent.join(format!("{stem} ({i}){ext}"))).find(|c| !c.exists()).expect("unbounded")
}

async fn receive(dir: &std::path::Path, mp: &mut Multipart) -> Res<(i32, i64)> {
    let mut files = 0i32;
    let mut bytes = 0i64;
    while let Some(mut field) = mp.next_field().await.map_err(|e| invalid(format!("bad multipart body: {e}")))? {
        let name = field.name().unwrap_or("").trim_end_matches("[]").to_string();
        if name != "files" && name != "file" {
            continue;
        }
        let raw = field.file_name().map(str::to_string).unwrap_or_default();
        let rel = paths::sanitize_relative(&raw).unwrap_or_else(|| PathBuf::from(format!("file-{}", files + 1)));
        let dest = unique_path(dir, rel);
        if let Some(p) = dest.parent() {
            tokio::fs::create_dir_all(p).await.map_err(Error::from)?;
        }
        let mut f = tokio::fs::File::create(&dest).await.map_err(Error::from)?;
        while let Some(chunk) = field.chunk().await.map_err(|e| invalid(format!("upload interrupted: {e}")))? {
            bytes += chunk.len() as i64;
            f.write_all(&chunk).await.map_err(Error::from)?;
        }
        f.flush().await.map_err(Error::from)?;
        files += 1;
    }
    Ok((files, bytes))
}

/// Upload audio files (multipart field `files`, repeatable). They are staged on the server and
/// imported by an `import.files` job.
#[utoipa::path(post, path = "/imports/upload", tag = "imports",
    request_body(content = inline(UploadForm), content_type = "multipart/form-data"),
    responses((status = 200, body = UploadResult)))]
async fn upload(State(s): State<AppState>, _d: AuthDevice, mut mp: Multipart) -> ApiResult<UploadResult> {
    let batch = ids::new_id();
    let dir = staging_dir(&s, &batch);
    tokio::fs::create_dir_all(&dir).await.map_err(Error::from)?;
    let received = receive(&dir, &mut mp).await;
    let (files, bytes) = match received {
        Ok((0, _)) => {
            let _ = tokio::fs::remove_dir_all(&dir).await;
            return Err(invalid("no files in the upload (use the multipart field `files`)"));
        }
        Ok(v) => v,
        Err(e) => {
            let _ = tokio::fs::remove_dir_all(&dir).await;
            return Err(e);
        }
    };
    let title = if files == 1 { "Import 1 uploaded file".to_string() } else { format!("Import {files} uploaded files") };
    let job = ImportFilesJob { batch: batch.clone(), dir: None, origin: None, keep: false };
    let job_id = match s.jobs.enqueue(KIND_FILES, title, &job, EnqueueOpts::default()).await {
        Ok(id) => id,
        Err(e) => {
            let _ = tokio::fs::remove_dir_all(&dir).await;
            return Err(e.into());
        }
    };
    Ok(Json(UploadResult { job_id, files, bytes }))
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct FolderQuery {
    /// Folder to list; omit to list the configured import roots.
    #[serde(default)]
    pub path: Option<String>,
}

/// Browse server folders under `JAMMIE_IMPORT_ROOTS` (directories and audio files).
#[utoipa::path(get, path = "/imports/folders", tag = "imports", params(FolderQuery), responses((status = 200, body = FolderListing)))]
async fn list_folders(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<FolderQuery>) -> ApiResult<FolderListing> {
    let listing = tokio::task::spawn_blocking(move || paths::list(&s, q.path.as_deref()))
        .await
        .map_err(|e| Error::other(e.to_string()))??;
    Ok(Json(listing))
}

/// Import a server folder (recursively) or a single file inside an import root.
#[utoipa::path(post, path = "/imports/folder", tag = "imports", request_body = FolderImportRequest, responses((status = 200, body = JobRef)))]
async fn import_folder(State(s): State<AppState>, _d: AuthDevice, Json(req): Json<FolderImportRequest>) -> ApiResult<JobRef> {
    let (s2, p) = (s.clone(), req.path.clone());
    let (canon, _) = tokio::task::spawn_blocking(move || paths::resolve_existing(&s2, &p)).await.map_err(|e| Error::other(e.to_string()))??;
    let shown = paths::display(&canon);
    let payload = FolderImportRequest { path: shown.clone(), delete_after_import: req.delete_after_import };
    let job_id = s
        .jobs
        .enqueue(KIND_FOLDER, format!("Import {shown}"), &payload, EnqueueOpts { dedupe_key: Some(format!("{KIND_FOLDER}:{shown}")), ..Default::default() })
        .await?;
    Ok(Json(JobRef { job_id }))
}

/// Check Jellyfin credentials and list users and music libraries.
#[utoipa::path(post, path = "/imports/jellyfin/connect", tag = "imports", request_body = JellyfinConnect, responses((status = 200, body = JellyfinServerInfo)))]
async fn jellyfin_connect(State(s): State<AppState>, _d: AuthDevice, Json(req): Json<JellyfinConnect>) -> ApiResult<JellyfinServerInfo> {
    let (info, _, _) = jellyfin::connect(&s, &req).await?;
    Ok(Json(info))
}

/// Import a Jellyfin server's music (files, play counts, favourites, playlists).
#[utoipa::path(post, path = "/imports/jellyfin", tag = "imports", request_body = JellyfinImportRequest, responses((status = 200, body = JobRef)))]
async fn jellyfin_import(State(s): State<AppState>, _d: AuthDevice, Json(req): Json<JellyfinImportRequest>) -> ApiResult<JobRef> {
    let job_id = jellyfin::start(&s, &req).await?;
    Ok(Json(JobRef { job_id }))
}

/// Export albums as `Artist/Album (Year)/NN Title.ext` to a server folder (relative paths go
/// under `<data>/exports`; absolute paths must be inside an import root).
#[utoipa::path(post, path = "/exports/folder", tag = "imports", request_body = ExportRequest, responses((status = 200, body = JobRef)))]
async fn export_folder(State(s): State<AppState>, _d: AuthDevice, Json(req): Json<ExportRequest>) -> ApiResult<JobRef> {
    let (s2, p) = (s.clone(), req.path.clone());
    let target = tokio::task::spawn_blocking(move || paths::resolve_export_dir(&s2, &p)).await.map_err(|e| Error::other(e.to_string()))??;
    let title = match &req.album_ids {
        Some(a) if a.len() == 1 => "Export 1 album".to_string(),
        Some(a) if !a.is_empty() => format!("Export {} albums", a.len()),
        _ => "Export library".to_string(),
    };
    let payload = ExportRequest { path: target.to_string_lossy().to_string(), album_ids: req.album_ids.clone(), write_tags: req.write_tags };
    let job_id = s.jobs.enqueue(export::KIND_EXPORT, title, &payload, EnqueueOpts::default()).await?;
    Ok(Json(JobRef { job_id }))
}

/// Download an album as a zip (stored, tagged copies + cover). Streams; no size limit.
#[utoipa::path(get, path = "/albums/{id}/download.zip", tag = "imports",
    responses((status = 200, description = "Zip archive", content_type = "application/zip")))]
async fn album_zip(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>) -> Res<Response> {
    let (name, body) = crate::ingest::zip::album_zip(&s, &id).await?;
    let mut resp = body.into_response();
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/zip"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Ok(v) = HeaderValue::from_str(&crate::ingest::zip::content_disposition(&name)) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    Ok(resp)
}
