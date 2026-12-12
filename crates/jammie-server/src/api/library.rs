use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use jammie_api::*;
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::api::{rd, wr};
use crate::auth::AuthDevice;
use crate::error::{ApiResult, Res};
use crate::library::list::{self, ListParams};
use crate::library::{detail, edit, genres, merge, summary, tags};
use crate::state::AppState;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(library_stats))
        .routes(routes!(duplicates))
        .routes(routes!(list_artists))
        .routes(routes!(artist_letters))
        .routes(routes!(get_artist, patch_artist, delete_artist))
        .routes(routes!(clear_artist_override))
        .routes(routes!(merge_artists))
        .routes(routes!(artist_tracks))
        .routes(routes!(list_albums))
        .routes(routes!(album_letters))
        .routes(routes!(get_album, patch_album, delete_album))
        .routes(routes!(clear_album_override))
        .routes(routes!(merge_albums))
        .routes(routes!(list_tracks, bulk_patch_tracks))
        .routes(routes!(get_track, patch_track, delete_track))
        .routes(routes!(clear_track_override))
        .routes(routes!(merge_tracks))
        .routes(routes!(split_track))
        .routes(routes!(move_source))
        .routes(routes!(prefer_source))
        .routes(routes!(delete_source))
        .routes(routes!(artists_ops::rating))
        .routes(routes!(artists_ops::loved))
        .routes(routes!(artists_ops::set_tags))
        .routes(routes!(artists_ops::set_genres))
        .routes(routes!(artists_ops::add_link))
        .routes(routes!(albums_ops::rating))
        .routes(routes!(albums_ops::loved))
        .routes(routes!(albums_ops::set_tags))
        .routes(routes!(albums_ops::set_genres))
        .routes(routes!(albums_ops::add_link))
        .routes(routes!(tracks_ops::rating))
        .routes(routes!(tracks_ops::loved))
        .routes(routes!(tracks_ops::set_tags))
        .routes(routes!(tracks_ops::set_genres))
        .routes(routes!(tracks_ops::add_link))
        .routes(routes!(list_genres, create_genre))
        .routes(routes!(get_genre, update_genre, delete_genre))
        .routes(routes!(list_tags, create_tag))
        .routes(routes!(get_tag, update_tag, delete_tag))
}

/// Remove deleted objects from storage in the background (never blocks the request).
pub fn collect_garbage(s: &AppState, g: edit::Garbage) {
    if g.object_keys.is_empty() {
        return;
    }
    let storage = s.storage.clone();
    tokio::spawn(async move {
        for k in g.object_keys {
            if let Err(e) = storage.delete(&k).await {
                tracing::warn!(key = %k, error = %e, "failed to delete object");
            }
        }
    });
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DeleteQuery {
    /// Also delete the audio objects from storage (default true).
    #[serde(default)]
    pub delete_files: Option<bool>,
}

// ---------------------------------------------------------------- stats & duplicates

#[utoipa::path(get, path = "/library/stats", tag = "library", responses((status = 200, body = LibraryStats)))]
async fn library_stats(State(s): State<AppState>, _d: AuthDevice) -> ApiResult<LibraryStats> {
    Ok(Json(
        rd(&s, |c| {
            Ok(c.query_row(
                "SELECT
                   (SELECT COUNT(*) FROM artists WHERE id IN (SELECT artist_id FROM album_artists UNION SELECT artist_id FROM track_artists)),
                   (SELECT COUNT(*) FROM albums),
                   (SELECT COUNT(*) FROM tracks),
                   (SELECT COUNT(*) FROM sources WHERE kind = 'file'),
                   (SELECT COUNT(*) FROM sources WHERE kind = 'remote'),
                   (SELECT COALESCE(SUM(size_bytes), 0) FROM sources WHERE kind = 'file'),
                   (SELECT COALESCE(SUM(duration_ms), 0) FROM tracks),
                   (SELECT COUNT(DISTINCT track_id) FROM sources WHERE lossless = 1),
                   (SELECT COUNT(*) FROM albums WHERE metadata_state = 'review'),
                   (SELECT COUNT(*) FROM albums WHERE metadata_state = 'pending'),
                   (SELECT COUNT(*) FROM plays)",
                [],
                |r| {
                    Ok(LibraryStats {
                        artists: r.get(0)?,
                        albums: r.get(1)?,
                        tracks: r.get(2)?,
                        file_sources: r.get(3)?,
                        remote_sources: r.get(4)?,
                        total_bytes: r.get(5)?,
                        total_duration_ms: r.get(6)?,
                        lossless_tracks: r.get(7)?,
                        needs_review: r.get(8)?,
                        pending_metadata: r.get(9)?,
                        plays: r.get(10)?,
                    })
                },
            )?)
        })
        .await?,
    ))
}

#[utoipa::path(get, path = "/library/duplicates", tag = "library", responses((status = 200, body = Vec<DuplicateGroup>)))]
async fn duplicates(State(s): State<AppState>, _d: AuthDevice) -> ApiResult<Vec<DuplicateGroup>> {
    Ok(Json(rd(&s, |c| merge::find_duplicates(c, 200)).await?))
}

// ---------------------------------------------------------------- artists

#[utoipa::path(get, path = "/artists", tag = "library", params(ListQuery), responses((status = 200, body = Page<ArtistSummary>)))]
async fn list_artists(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<ListQuery>) -> ApiResult<Page<ArtistSummary>> {
    let lp = ListParams::from_query(&q, 100);
    Ok(Json(rd(&s, move |c| list::artists(c, &lp)).await?))
}

#[utoipa::path(get, path = "/artists/letters", tag = "library", params(ListQuery), responses((status = 200, body = LetterIndex)))]
async fn artist_letters(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<ListQuery>) -> ApiResult<LetterIndex> {
    Ok(Json(rd(&s, move |c| list::letters_for(c, list::Kind::Artists, q.q.as_deref())).await?))
}

#[utoipa::path(get, path = "/artists/{id}", tag = "library", responses((status = 200, body = ArtistDetail)))]
async fn get_artist(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>) -> ApiResult<ArtistDetail> {
    Ok(Json(rd(&s, move |c| detail::artist(c, &id)).await?))
}

#[utoipa::path(patch, path = "/artists/{id}", tag = "library", request_body = ArtistPatch, responses((status = 200, body = ArtistDetail)))]
async fn patch_artist(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Json(p): Json<ArtistPatch>) -> ApiResult<ArtistDetail> {
    let id2 = id.clone();
    wr(&s, move |tx| edit::patch_artist(tx, &id2, &p)).await?;
    Ok(Json(rd(&s, move |c| detail::artist(c, &id)).await?))
}

#[utoipa::path(delete, path = "/artists/{id}", tag = "library", params(DeleteQuery), responses((status = 204)))]
async fn delete_artist(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Query(q): Query<DeleteQuery>) -> Res<StatusCode> {
    let g = wr(&s, move |tx| edit::delete_artist(tx, &id)).await?;
    if q.delete_files.unwrap_or(true) {
        collect_garbage(&s, g);
    }
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(delete, path = "/artists/{id}/overrides/{field}", tag = "library", responses((status = 200, body = ArtistDetail)))]
async fn clear_artist_override(State(s): State<AppState>, _d: AuthDevice, Path((id, field)): Path<(String, String)>) -> ApiResult<ArtistDetail> {
    let id2 = id.clone();
    wr(&s, move |tx| edit::revert_override(tx, "artist", &id2, &field)).await?;
    crate::enrich::schedule_artist(&s, &id, true).await;
    Ok(Json(rd(&s, move |c| detail::artist(c, &id)).await?))
}

#[utoipa::path(post, path = "/artists/{id}/merge", tag = "library", request_body = MergeRequest, responses((status = 200, body = ArtistDetail)))]
async fn merge_artists(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Json(req): Json<MergeRequest>) -> ApiResult<ArtistDetail> {
    let id2 = id.clone();
    wr(&s, move |tx| merge::merge_artists(tx, &id2, &req.ids)).await?;
    Ok(Json(rd(&s, move |c| detail::artist(c, &id)).await?))
}

#[utoipa::path(get, path = "/artists/{id}/tracks", tag = "library", params(ListQuery), responses((status = 200, body = Page<TrackSummary>)))]
async fn artist_tracks(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Query(q): Query<ListQuery>) -> ApiResult<Page<TrackSummary>> {
    let mut lp = ListParams::from_query(&q, 200);
    let filter = format!("artist_id:{id}");
    lp.q = Some(match lp.q.take() {
        Some(q) => format!("{filter} {q}"),
        None => filter,
    });
    if lp.sort.is_none() {
        lp.sort = Some("album".into());
    }
    Ok(Json(rd(&s, move |c| list::tracks(c, &lp)).await?))
}

// ---------------------------------------------------------------- albums

#[utoipa::path(get, path = "/albums", tag = "library", params(ListQuery), responses((status = 200, body = Page<AlbumSummary>)))]
async fn list_albums(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<ListQuery>) -> ApiResult<Page<AlbumSummary>> {
    let lp = ListParams::from_query(&q, 100);
    Ok(Json(rd(&s, move |c| list::albums(c, &lp)).await?))
}

#[utoipa::path(get, path = "/albums/letters", tag = "library", params(ListQuery), responses((status = 200, body = LetterIndex)))]
async fn album_letters(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<ListQuery>) -> ApiResult<LetterIndex> {
    Ok(Json(rd(&s, move |c| list::letters_for(c, list::Kind::Albums, q.q.as_deref())).await?))
}

#[utoipa::path(get, path = "/albums/{id}", tag = "library", responses((status = 200, body = AlbumDetail)))]
async fn get_album(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>) -> ApiResult<AlbumDetail> {
    Ok(Json(rd(&s, move |c| detail::album(c, &id)).await?))
}

#[utoipa::path(patch, path = "/albums/{id}", tag = "library", request_body = AlbumPatch, responses((status = 200, body = AlbumDetail)))]
async fn patch_album(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Json(p): Json<AlbumPatch>) -> ApiResult<AlbumDetail> {
    let id2 = id.clone();
    let rg_changed = p.mb_release_group_id.is_some();
    wr(&s, move |tx| edit::patch_album(tx, &id2, &p)).await?;
    if rg_changed {
        crate::enrich::schedule_album(&s, &id, true).await;
    }
    Ok(Json(rd(&s, move |c| detail::album(c, &id)).await?))
}

#[utoipa::path(delete, path = "/albums/{id}", tag = "library", params(DeleteQuery), responses((status = 204)))]
async fn delete_album(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Query(q): Query<DeleteQuery>) -> Res<StatusCode> {
    let g = wr(&s, move |tx| edit::delete_album(tx, &id)).await?;
    if q.delete_files.unwrap_or(true) {
        collect_garbage(&s, g);
    }
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(delete, path = "/albums/{id}/overrides/{field}", tag = "library", responses((status = 200, body = AlbumDetail)))]
async fn clear_album_override(State(s): State<AppState>, _d: AuthDevice, Path((id, field)): Path<(String, String)>) -> ApiResult<AlbumDetail> {
    let id2 = id.clone();
    wr(&s, move |tx| edit::revert_override(tx, "album", &id2, &field)).await?;
    crate::enrich::schedule_album(&s, &id, true).await;
    Ok(Json(rd(&s, move |c| detail::album(c, &id)).await?))
}

#[utoipa::path(post, path = "/albums/{id}/merge", tag = "library", request_body = MergeRequest, responses((status = 200, body = AlbumDetail)))]
async fn merge_albums(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Json(req): Json<MergeRequest>) -> ApiResult<AlbumDetail> {
    let id2 = id.clone();
    wr(&s, move |tx| merge::merge_albums(tx, &id2, &req.ids)).await?;
    Ok(Json(rd(&s, move |c| detail::album(c, &id)).await?))
}

// ---------------------------------------------------------------- tracks

#[utoipa::path(get, path = "/tracks", tag = "library", params(ListQuery), responses((status = 200, body = Page<TrackSummary>)))]
async fn list_tracks(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<ListQuery>) -> ApiResult<Page<TrackSummary>> {
    let lp = ListParams::from_query(&q, 200);
    Ok(Json(rd(&s, move |c| list::tracks(c, &lp)).await?))
}

#[utoipa::path(patch, path = "/tracks", tag = "library", request_body = BulkTrackPatch, responses((status = 200, body = Vec<TrackSummary>)))]
async fn bulk_patch_tracks(State(s): State<AppState>, _d: AuthDevice, Json(req): Json<BulkTrackPatch>) -> ApiResult<Vec<TrackSummary>> {
    let ids = req.track_ids.clone();
    wr(&s, move |tx| edit::bulk_patch_tracks(tx, &req.track_ids, &req.patch)).await?;
    Ok(Json(rd(&s, move |c| summary::track_summaries(c, &ids)).await?))
}

#[utoipa::path(get, path = "/tracks/{id}", tag = "library", responses((status = 200, body = TrackDetail)))]
async fn get_track(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>) -> ApiResult<TrackDetail> {
    Ok(Json(rd(&s, move |c| detail::track(c, &id)).await?))
}

#[utoipa::path(patch, path = "/tracks/{id}", tag = "library", request_body = TrackPatch, responses((status = 200, body = TrackDetail)))]
async fn patch_track(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Json(p): Json<TrackPatch>) -> ApiResult<TrackDetail> {
    let id2 = id.clone();
    wr(&s, move |tx| edit::patch_track(tx, &id2, &p)).await?;
    Ok(Json(rd(&s, move |c| detail::track(c, &id)).await?))
}

#[utoipa::path(delete, path = "/tracks/{id}", tag = "library", params(DeleteQuery), responses((status = 204)))]
async fn delete_track(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Query(q): Query<DeleteQuery>) -> Res<StatusCode> {
    let g = wr(&s, move |tx| edit::delete_track(tx, &id)).await?;
    if q.delete_files.unwrap_or(true) {
        collect_garbage(&s, g);
    }
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(delete, path = "/tracks/{id}/overrides/{field}", tag = "library", responses((status = 200, body = TrackDetail)))]
async fn clear_track_override(State(s): State<AppState>, _d: AuthDevice, Path((id, field)): Path<(String, String)>) -> ApiResult<TrackDetail> {
    let id2 = id.clone();
    wr(&s, move |tx| edit::revert_override(tx, "track", &id2, &field)).await?;
    Ok(Json(rd(&s, move |c| detail::track(c, &id)).await?))
}

#[utoipa::path(post, path = "/tracks/{id}/merge", tag = "library", request_body = MergeRequest, responses((status = 200, body = TrackDetail)))]
async fn merge_tracks(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Json(req): Json<MergeRequest>) -> ApiResult<TrackDetail> {
    let id2 = id.clone();
    wr(&s, move |tx| merge::merge_tracks(tx, &id2, &req.ids)).await?;
    Ok(Json(rd(&s, move |c| detail::track(c, &id)).await?))
}

#[utoipa::path(post, path = "/tracks/{id}/split", tag = "library", request_body = SplitSourcesRequest, responses((status = 200, body = TrackDetail)))]
async fn split_track(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Json(req): Json<SplitSourcesRequest>) -> ApiResult<TrackDetail> {
    let new_id = wr(&s, move |tx| merge::split_sources(tx, &id, &req.source_ids)).await?;
    Ok(Json(rd(&s, move |c| detail::track(c, &new_id)).await?))
}

#[utoipa::path(post, path = "/sources/{id}/move", tag = "library", request_body = MoveSourceRequest, responses((status = 204)))]
async fn move_source(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Json(req): Json<MoveSourceRequest>) -> Res<StatusCode> {
    wr(&s, move |tx| merge::move_source(tx, &id, &req.track_id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(post, path = "/sources/{id}/prefer", tag = "library", responses((status = 204)))]
async fn prefer_source(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>) -> Res<StatusCode> {
    wr(&s, move |tx| {
        let track: String = tx.query_row("SELECT track_id FROM sources WHERE id = ?1", [&id], |r| r.get(0))?;
        edit::set_preferred_source(tx, &track, Some(&id))
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(delete, path = "/sources/{id}", tag = "library", responses((status = 204)))]
async fn delete_source(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>) -> Res<StatusCode> {
    let g = wr(&s, move |tx| edit::delete_source(tx, &id)).await?;
    collect_garbage(&s, g);
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------- per-entity actions

/// Shared implementations for rating / loved / tags / genres / links.
pub mod ops {
    use super::*;
    use crate::library::et_str;

    pub async fn rating(s: &AppState, et: EntityType, id: String, r: SetRating) -> Res<StatusCode> {
        wr(s, move |tx| edit::set_rating(tx, et, &id, r.rating)).await?;
        Ok(StatusCode::NO_CONTENT)
    }

    pub async fn loved(s: &AppState, et: EntityType, id: String, l: SetLoved) -> Res<StatusCode> {
        let id2 = id.clone();
        let changed = wr(s, move |tx| edit::set_loved(tx, et, &id2, l.loved)).await?;
        if changed && et == EntityType::Track {
            crate::lastfm::on_loved_changed(s, &id, l.loved).await;
        }
        Ok(StatusCode::NO_CONTENT)
    }

    pub async fn set_tags(s: &AppState, et: EntityType, id: String, t: SetTags) -> Res<Json<Vec<TagRef>>> {
        crate::library::music_table(et)?;
        Ok(Json(
            wr(s, move |tx| {
                crate::library::ensure_exists(tx, et, &id)?;
                tags::set_for(tx, et_str(et), &id, &t.tags)
            })
            .await?,
        ))
    }

    pub async fn set_genres(s: &AppState, et: EntityType, id: String, g: SetGenres) -> Res<Json<Vec<GenreWeight>>> {
        crate::library::music_table(et)?;
        Ok(Json(
            wr(s, move |tx| {
                crate::library::ensure_exists(tx, et, &id)?;
                genres::set_user(tx, et_str(et), &id, &g.genres)?;
                summary::genre_weights(tx, et_str(et), &id)
            })
            .await?,
        ))
    }

    pub async fn add_link(s: &AppState, et: EntityType, id: String, l: AddLink) -> Res<Json<Vec<ExternalLink>>> {
        let id2 = id.clone();
        let link = wr(s, move |tx| edit::add_link(tx, et, &id2, &l.provider, &l.url)).await?;
        // A pasted RYM link is used for genres right away.
        if link.provider == "rym" && et == EntityType::Album {
            crate::enrich::schedule_album(s, &id, true).await;
        }
        Ok(Json(rd(s, move |c| summary::external_links(c, et_str(et), &id)).await?))
    }
}

macro_rules! entity_ops {
    ($m:ident, $et:expr, $tag:tt, $rating:tt, $loved:tt, $tags:tt, $genres:tt, $links:tt) => {
        pub mod $m {
            use super::*;

            #[utoipa::path(put, path = $rating, tag = $tag, request_body = SetRating, responses((status = 204)))]
            pub async fn rating(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Json(r): Json<SetRating>) -> Res<StatusCode> {
                ops::rating(&s, $et, id, r).await
            }

            #[utoipa::path(put, path = $loved, tag = $tag, request_body = SetLoved, responses((status = 204)))]
            pub async fn loved(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Json(l): Json<SetLoved>) -> Res<StatusCode> {
                ops::loved(&s, $et, id, l).await
            }

            #[utoipa::path(put, path = $tags, tag = $tag, request_body = SetTags, responses((status = 200, body = Vec<TagRef>)))]
            pub async fn set_tags(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Json(t): Json<SetTags>) -> Res<Json<Vec<TagRef>>> {
                ops::set_tags(&s, $et, id, t).await
            }

            #[utoipa::path(put, path = $genres, tag = $tag, request_body = SetGenres, responses((status = 200, body = Vec<GenreWeight>)))]
            pub async fn set_genres(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Json(g): Json<SetGenres>) -> Res<Json<Vec<GenreWeight>>> {
                ops::set_genres(&s, $et, id, g).await
            }

            #[utoipa::path(post, path = $links, tag = $tag, request_body = AddLink, responses((status = 200, body = Vec<ExternalLink>)))]
            pub async fn add_link(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Json(l): Json<AddLink>) -> Res<Json<Vec<ExternalLink>>> {
                ops::add_link(&s, $et, id, l).await
            }
        }
    };
}

entity_ops!(artists_ops, EntityType::Artist, "library", "/artists/{id}/rating", "/artists/{id}/loved", "/artists/{id}/tags", "/artists/{id}/genres", "/artists/{id}/links");
entity_ops!(albums_ops, EntityType::Album, "library", "/albums/{id}/rating", "/albums/{id}/loved", "/albums/{id}/tags", "/albums/{id}/genres", "/albums/{id}/links");
entity_ops!(tracks_ops, EntityType::Track, "library", "/tracks/{id}/rating", "/tracks/{id}/loved", "/tracks/{id}/tags", "/tracks/{id}/genres", "/tracks/{id}/links");

// ---------------------------------------------------------------- genres

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct GenresQuery {
    /// Include genres not used by any library entity.
    #[serde(default)]
    pub all: Option<bool>,
}

#[utoipa::path(get, path = "/genres", tag = "genres", params(GenresQuery), responses((status = 200, body = Vec<GenreNode>)))]
async fn list_genres(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<GenresQuery>) -> ApiResult<Vec<GenreNode>> {
    Ok(Json(rd(&s, move |c| genres::list(c, q.all.unwrap_or(false))).await?))
}

#[utoipa::path(post, path = "/genres", tag = "genres", request_body = CreateGenre, responses((status = 200, body = GenreNode)))]
async fn create_genre(State(s): State<AppState>, _d: AuthDevice, Json(req): Json<CreateGenre>) -> ApiResult<GenreNode> {
    Ok(Json(wr(&s, move |tx| genres::create(tx, &req.name, req.parent_id.as_deref())).await?))
}

#[utoipa::path(get, path = "/genres/{id}", tag = "genres", responses((status = 200, body = GenreDetail)))]
async fn get_genre(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>) -> ApiResult<GenreDetail> {
    Ok(Json(rd(&s, move |c| genres::detail(c, &id)).await?))
}

#[utoipa::path(patch, path = "/genres/{id}", tag = "genres", request_body = UpdateGenre, responses((status = 200, body = GenreNode)))]
async fn update_genre(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Json(req): Json<UpdateGenre>) -> ApiResult<GenreNode> {
    Ok(Json(
        wr(&s, move |tx| genres::update(tx, &id, req.name.as_deref(), req.parent_id.as_deref(), req.description.as_deref())).await?,
    ))
}

#[utoipa::path(delete, path = "/genres/{id}", tag = "genres", responses((status = 204)))]
async fn delete_genre(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>) -> Res<StatusCode> {
    wr(&s, move |tx| genres::delete(tx, &id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------- tags

#[utoipa::path(get, path = "/tags", tag = "tags", responses((status = 200, body = Vec<Tag>)))]
async fn list_tags(State(s): State<AppState>, _d: AuthDevice) -> ApiResult<Vec<Tag>> {
    Ok(Json(rd(&s, tags::list).await?))
}

#[utoipa::path(post, path = "/tags", tag = "tags", request_body = CreateTag, responses((status = 200, body = Tag)))]
async fn create_tag(State(s): State<AppState>, _d: AuthDevice, Json(req): Json<CreateTag>) -> ApiResult<Tag> {
    Ok(Json(wr(&s, move |tx| tags::create(tx, &req.name, req.color.as_deref())).await?))
}

#[utoipa::path(get, path = "/tags/{id}", tag = "tags", responses((status = 200, body = TagDetail)))]
async fn get_tag(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>) -> ApiResult<TagDetail> {
    Ok(Json(rd(&s, move |c| tags::detail(c, &id)).await?))
}

#[utoipa::path(patch, path = "/tags/{id}", tag = "tags", request_body = UpdateTag, responses((status = 200, body = Tag)))]
async fn update_tag(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Json(req): Json<UpdateTag>) -> ApiResult<Tag> {
    Ok(Json(wr(&s, move |tx| tags::update(tx, &id, req.name.as_deref(), req.color.as_deref())).await?))
}

#[utoipa::path(delete, path = "/tags/{id}", tag = "tags", responses((status = 204)))]
async fn delete_tag(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>) -> Res<StatusCode> {
    wr(&s, move |tx| tags::delete(tx, &id)).await?;
    Ok(StatusCode::NO_CONTENT)
}
