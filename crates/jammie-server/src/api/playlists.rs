use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use jammie_api::*;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::api::{no_content, rd, wr};
use crate::auth::AuthDevice;
use crate::error::{ApiResult, Res};
use crate::jobs::EnqueueOpts;
use crate::playlists::{self, NewItem};
use crate::state::AppState;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list, create))
        .routes(routes!(import))
        .routes(routes!(get, patch, delete))
        .routes(routes!(add_items))
        .routes(routes!(move_items))
        .routes(routes!(remove_items))
        .routes(routes!(regenerate))
}

async fn detail_of(s: &AppState, id: String) -> ApiResult<PlaylistDetail> {
    Ok(Json(rd(s, move |c| playlists::detail(c, &id)).await?))
}

#[utoipa::path(get, path = "/playlists", tag = "playlists", responses((status = 200, body = Vec<PlaylistSummary>)))]
async fn list(State(s): State<AppState>, _d: AuthDevice) -> ApiResult<Vec<PlaylistSummary>> {
    Ok(Json(rd(&s, playlists::list).await?))
}

/// Create a manual, smart or radio playlist. Radio playlists are generated now and stored as a snapshot.
#[utoipa::path(post, path = "/playlists", tag = "playlists", request_body = CreatePlaylist, responses((status = 200, body = PlaylistDetail)))]
async fn create(State(s): State<AppState>, _d: AuthDevice, Json(req): Json<CreatePlaylist>) -> ApiResult<PlaylistDetail> {
    let radio_items = match (req.kind, &req.radio) {
        (Some(PlaylistKind::Radio), Some(r)) => Some(playlists::radio_items(&crate::reco::generate(&s, r.clone()).await?.tracks)),
        _ => None,
    };
    let id = wr(&s, move |tx| playlists::create(tx, &req, radio_items)).await?;
    detail_of(&s, id).await
}

/// Import a playlist (or album) from a Spotify / YouTube / SoundCloud / Bandcamp URL. Tracks
/// already in the library are linked; others are matched to a streamable source.
#[utoipa::path(post, path = "/playlists/import", tag = "playlists", request_body = ImportPlaylistRequest, responses((status = 200, body = JobRef)))]
async fn import(State(s): State<AppState>, _d: AuthDevice, Json(req): Json<ImportPlaylistRequest>) -> ApiResult<JobRef> {
    let url = req.url.trim().to_string();
    if url.is_empty() || url.len() > 2048 {
        return Err(jammie_core::Error::invalid("url is required").into());
    }
    let integ = s.integrations.get(&s.settings);
    if integ.sources.parse_url(&url).is_none() {
        return Err(jammie_core::Error::invalid("not a recognised Spotify, YouTube, SoundCloud or Bandcamp URL").into());
    }
    let payload = playlists::ImportPayload { url: url.clone(), name: req.name, download_missing: req.download_missing };
    let job_id = s
        .jobs
        .enqueue("playlist.import", format!("Import playlist {url}"), payload, EnqueueOpts { dedupe_key: Some(format!("playlist-import:{url}")), ..Default::default() })
        .await?;
    Ok(Json(JobRef { job_id }))
}

/// Smart playlists are re-evaluated on read.
#[utoipa::path(get, path = "/playlists/{id}", tag = "playlists", responses((status = 200, body = PlaylistDetail)))]
async fn get(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>) -> ApiResult<PlaylistDetail> {
    let kind = {
        let id = id.clone();
        rd(&s, move |c| Ok(playlists::row(c, &id)?.kind)).await?
    };
    if kind == "smart" {
        let id2 = id.clone();
        wr(&s, move |tx| playlists::refresh_smart(tx, &id2)).await?;
    }
    detail_of(&s, id).await
}

#[utoipa::path(patch, path = "/playlists/{id}", tag = "playlists", request_body = UpdatePlaylist, responses((status = 200, body = PlaylistDetail)))]
async fn patch(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Json(req): Json<UpdatePlaylist>) -> ApiResult<PlaylistDetail> {
    let id2 = id.clone();
    wr(&s, move |tx| playlists::update(tx, &id2, &req)).await?;
    detail_of(&s, id).await
}

#[utoipa::path(delete, path = "/playlists/{id}", tag = "playlists", responses((status = 204)))]
async fn delete(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>) -> Res<StatusCode> {
    wr(&s, move |tx| playlists::delete(tx, &id)).await?;
    Ok(no_content())
}

/// Add library and/or remote tracks. With `item_ids`, items are created with those ids
/// (track ids first, then remote), so offline replays are idempotent.
#[utoipa::path(post, path = "/playlists/{id}/items", tag = "playlists", request_body = AddPlaylistItems, responses((status = 200, body = PlaylistDetail)))]
async fn add_items(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Json(req): Json<AddPlaylistItems>) -> ApiResult<PlaylistDetail> {
    let id2 = id.clone();
    wr(&s, move |tx| {
        let mut items: Vec<NewItem> = req.track_ids.iter().cloned().map(NewItem::Track).collect();
        items.extend(playlists::remote_to_items(tx, req.remote.clone())?);
        playlists::add(tx, &id2, items, req.at.as_ref(), req.item_ids.as_deref())
    })
    .await?;
    detail_of(&s, id).await
}

#[utoipa::path(post, path = "/playlists/{id}/items/move", tag = "playlists", request_body = MovePlaylistItems, responses((status = 200, body = PlaylistDetail)))]
async fn move_items(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Json(req): Json<MovePlaylistItems>) -> ApiResult<PlaylistDetail> {
    let id2 = id.clone();
    wr(&s, move |tx| playlists::move_items(tx, &id2, &req)).await?;
    detail_of(&s, id).await
}

#[utoipa::path(post, path = "/playlists/{id}/items/remove", tag = "playlists", request_body = RemovePlaylistItems, responses((status = 200, body = PlaylistDetail)))]
async fn remove_items(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Json(req): Json<RemovePlaylistItems>) -> ApiResult<PlaylistDetail> {
    let id2 = id.clone();
    wr(&s, move |tx| playlists::remove_items(tx, &id2, &req.item_ids)).await?;
    detail_of(&s, id).await
}

/// Regenerate a radio playlist from its stored request (new random seed), or re-evaluate a smart playlist.
#[utoipa::path(post, path = "/playlists/{id}/regenerate", tag = "playlists", responses((status = 200, body = PlaylistDetail)))]
async fn regenerate(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>) -> ApiResult<PlaylistDetail> {
    let row = {
        let id = id.clone();
        rd(&s, move |c| playlists::row(c, &id)).await?
    };
    match row.kind.as_str() {
        "radio" => {
            let mut req: RadioRequest = row
                .radio_spec
                .as_deref()
                .and_then(|j| serde_json::from_str(j).ok())
                .ok_or_else(|| jammie_core::Error::invalid("this radio playlist has no stored request"))?;
            req.random_seed = Some(jammie_core::time::now_ms());
            let items = playlists::radio_items(&crate::reco::generate(&s, req).await?.tracks);
            let id2 = id.clone();
            wr(&s, move |tx| playlists::replace_items(tx, &id2, items)).await?;
        }
        "smart" => {
            let id2 = id.clone();
            wr(&s, move |tx| playlists::refresh_smart(tx, &id2)).await?;
        }
        _ => return Err(jammie_core::Error::invalid("only radio and smart playlists can be regenerated").into()),
    }
    detail_of(&s, id).await
}
