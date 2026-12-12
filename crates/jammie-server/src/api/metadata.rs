//! Metadata API: identification and match review, covers, enrichment jobs, discographies and
//! the Last.fm account connection.

use std::collections::HashSet;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use jammie_api::*;
use jammie_core::Error;
use rusqlite::params;
use serde::Deserialize;
use serde_json::json;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::api::{rd, wr};
use crate::auth::AuthDevice;
use crate::enrich::{self, album, discography};
use crate::error::{ApiErr, ApiResult, Res};
use crate::jobs::EnqueueOpts;
use crate::library::{self, detail, summary};
use crate::oauth::{Service, reason};
use crate::settings::secret;
use crate::state::AppState;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(identify_album))
        .routes(routes!(apply_match))
        .routes(routes!(enrich_album))
        .routes(routes!(album_covers))
        .routes(routes!(upload_cover))
        .routes(routes!(cover_from_url))
        .routes(routes!(enrich_artist))
        .routes(routes!(get_discography))
        .routes(routes!(refresh_discography))
        .routes(routes!(dismiss_discography_entry))
        .routes(routes!(review_queue))
        .routes(routes!(dismiss_review))
        .routes(routes!(identify_all))
        .routes(routes!(lastfm_auth_url))
        .routes(routes!(lastfm_callback))
        .routes(routes!(lastfm_disconnect))
        .routes(routes!(lastfm_sync))
        .routes(routes!(lastfm_import_preview))
        .routes(routes!(lastfm_import))
}

fn job_ref(id: String) -> Json<JobRef> {
    Json(JobRef { job_id: id })
}

// ---------------------------------------------------------------- identification

#[utoipa::path(
    post,
    path = "/albums/{id}/identify",
    tag = "metadata",
    request_body = IdentifyRequest,
    responses((status = 200, body = IdentifyResponse))
)]
/// Search MusicBrainz for the album (optionally with other search terms, or a specific release
/// id/URL). The candidates replace the stored review candidates; nothing is applied.
async fn identify_album(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Json(req): Json<IdentifyRequest>) -> ApiResult<IdentifyResponse> {
    let id2 = id.clone();
    let (row, mut local, fps, titles) = rd(&s, move |c| {
        let row = album::load_row(c, &id2)?.ok_or_else(|| Error::not_found("album"))?;
        let (local, fps, titles) = album::load_local(c, &id2, &row)?;
        Ok((row, local, fps, titles))
    })
    .await?;
    let candidates: Vec<MatchCandidate> = if let Some(rel) = req.release.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
        let rid = album::parse_release_id(rel).ok_or_else(|| Error::invalid("not a MusicBrainz release id or URL"))?;
        let integ = s.integrations.get(&s.settings);
        let release = integ.meta.mb.release(&rid).await?;
        let m = jammie_metadata::matcher::score_release(&local, &release);
        vec![album::to_candidate(&m, &titles)]
    } else {
        let artist = req.artist.as_deref().map(str::trim).filter(|v| !v.is_empty());
        let title = req.album.as_deref().map(str::trim).filter(|v| !v.is_empty());
        if artist.is_some() || title.is_some() {
            // Manual search: don't anchor on ids from the (possibly wrong) tags.
            if let Some(a) = artist {
                local.artist = a.to_string();
            }
            if let Some(t) = title {
                local.title = t.to_string();
            }
            local.mb_release_id = None;
            local.mb_release_group_id = None;
        }
        let results = album::identify(&s, &local, &fps, 8).await?;
        results.iter().map(|m| album::to_candidate(m, &titles)).collect()
    };
    let (id2, c2) = (id.clone(), candidates.clone());
    wr(&s, move |tx| album::store_candidates(tx, &id2, &c2)).await?;
    Ok(Json(IdentifyResponse { candidates, current_release_id: row.mb_release_id }))
}

#[utoipa::path(
    post,
    path = "/albums/{id}/apply-match",
    tag = "metadata",
    request_body = ApplyMatchRequest,
    responses((status = 200, body = AlbumDetail))
)]
/// Apply a MusicBrainz release to the album (fields the user edited are kept).
async fn apply_match(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Json(req): Json<ApplyMatchRequest>) -> ApiResult<AlbumDetail> {
    album::apply_by_release_id(&s, &id, &req.release_id).await?;
    Ok(Json(rd(&s, move |c| detail::album(c, &id)).await?))
}

#[utoipa::path(post, path = "/albums/{id}/enrich", tag = "metadata", responses((status = 200, body = JobRef)))]
/// Re-identify the album and refresh genres and cover.
async fn enrich_album(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>) -> ApiResult<JobRef> {
    let job = enrich::enqueue_album(&s, &id, true, false).await?.ok_or_else(|| Error::not_found("album"))?;
    Ok(job_ref(job))
}

// ---------------------------------------------------------------- covers

#[utoipa::path(get, path = "/albums/{id}/covers", tag = "metadata", responses((status = 200, body = Vec<CoverCandidate>)))]
/// Cover art candidates from Cover Art Archive (identified release and release group), Deezer
/// and Discogs.
async fn album_covers(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>) -> ApiResult<Vec<CoverCandidate>> {
    let id2 = id.clone();
    let row = rd(&s, move |c| album::load_row(c, &id2)?.ok_or_else(|| Error::not_found("album"))).await?;
    let integ = s.integrations.get(&s.settings);
    let mut out: Vec<CoverCandidate> = Vec::new();
    let mut notes = Vec::new();
    if let Some(rid) = &row.mb_release_id {
        if let Some(imgs) = enrich::soft(&mut notes, "coverartarchive", integ.meta.caa.release_images(rid).await) {
            let mut imgs = imgs;
            imgs.sort_by_key(|i| (!i.front, i.back));
            for i in imgs {
                out.push(CoverCandidate {
                    url: i.large_url.clone().unwrap_or(i.url.clone()),
                    thumbnail_url: i.thumbnail_url.clone(),
                    source: "coverartarchive".into(),
                    width: i.width,
                    height: i.height,
                });
            }
        }
    }
    if let Some(rg) = &row.mb_release_group_id {
        if let Some(Some(i)) = enrich::soft(&mut notes, "coverartarchive", integ.meta.caa.release_group_front(rg).await) {
            out.push(CoverCandidate {
                url: i.large_url.clone().unwrap_or(i.url.clone()),
                thumbnail_url: i.thumbnail_url.clone(),
                source: "coverartarchive".into(),
                width: i.width,
                height: i.height,
            });
        }
    }
    let title = jammie_core::text::clean_title(&row.title);
    if let Some(Some(u)) = enrich::soft(&mut notes, "deezer", integ.meta.deezer.album_cover(&row.main_artist, &title).await) {
        out.push(CoverCandidate { url: u, thumbnail_url: None, source: "deezer".into(), width: None, height: None });
    }
    if let Some(d) = &integ.meta.discogs {
        if let Some(Some(r)) = enrich::soft(&mut notes, "discogs", d.find_release(&row.main_artist, &title, row.year).await) {
            if let Some(u) = r.cover_url.filter(|u| !u.is_empty()) {
                out.push(CoverCandidate { url: u, thumbnail_url: None, source: "discogs".into(), width: None, height: None });
            }
        }
    }
    let mut seen = HashSet::new();
    out.retain(|c| seen.insert(c.url.clone()));
    Ok(Json(out))
}

/// Store a user-chosen cover and pin it (a `cover` override keeps enrichment away from it).
async fn set_user_cover(s: &AppState, id: String, art: crate::artwork::StoredArt) -> ApiResult<AlbumDetail> {
    Ok(Json(
        wr(s, move |tx| {
            library::ensure_exists(tx, EntityType::Album, &id)?;
            let before = library::edit::Before::load(tx, "album", &id)?;
            crate::artwork::set_album_cover(tx, &id, &art, "user", true)?;
            library::edit::record_override(tx, "album", &id, "cover", json!(art.hash), &before)?;
            detail::album(tx, &id)
        })
        .await?,
    ))
}

#[utoipa::path(
    put,
    path = "/albums/{id}/cover",
    tag = "metadata",
    request_body(content = String, content_type = "image/*", description = "Raw image bytes (JPEG, PNG or WebP)"),
    responses((status = 200, body = AlbumDetail))
)]
/// Upload a cover image.
async fn upload_cover(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, body: Bytes) -> ApiResult<AlbumDetail> {
    if body.is_empty() {
        return Err(Error::invalid("empty body: send the image bytes").into());
    }
    if !library::exists_async(&s, EntityType::Album, &id).await? {
        return Err(Error::not_found("album").into());
    }
    let art = crate::artwork::store(&s, body.to_vec()).await?;
    set_user_cover(&s, id, art).await
}

#[utoipa::path(post, path = "/albums/{id}/cover/url", tag = "metadata", request_body = SetCoverUrl, responses((status = 200, body = AlbumDetail)))]
/// Download an image (e.g. one of `/covers`) and use it as the cover.
async fn cover_from_url(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>, Json(req): Json<SetCoverUrl>) -> ApiResult<AlbumDetail> {
    if !library::exists_async(&s, EntityType::Album, &id).await? {
        return Err(Error::not_found("album").into());
    }
    let art = crate::artwork::store_url(&s, req.url.trim()).await?;
    set_user_cover(&s, id, art).await
}

// ---------------------------------------------------------------- artists & discography

#[utoipa::path(post, path = "/artists/{id}/enrich", tag = "metadata", responses((status = 200, body = JobRef)))]
/// Refresh artist info (MusicBrainz, bio, image, genres, similar artists).
async fn enrich_artist(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>) -> ApiResult<JobRef> {
    let job = enrich::enqueue_artist(&s, &id, true).await?.ok_or_else(|| Error::not_found("artist"))?;
    Ok(job_ref(job))
}

#[utoipa::path(get, path = "/artists/{id}/discography", tag = "metadata", responses((status = 200, body = Discography)))]
/// The artist's discography with library status and found sources. A stale discography is
/// refreshed in the background (`refreshing` is true while that job is queued or running).
async fn get_discography(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>) -> ApiResult<Discography> {
    let id2 = id.clone();
    let mut d = rd(&s, move |c| discography::load(c, &id2)).await?;
    let lib = s.settings.get().library.clone();
    if lib.online_metadata && !d.refreshing && discography::is_stale(d.refreshed_at, lib.discography_refresh_days) {
        match enrich::enqueue_discography(&s, &id, false).await {
            Ok(_) => d.refreshing = true,
            Err(e) => tracing::warn!(artist = %id, error = %e, "could not queue discography refresh"),
        }
    }
    Ok(Json(d))
}

#[utoipa::path(post, path = "/artists/{id}/discography/refresh", tag = "metadata", responses((status = 200, body = JobRef)))]
/// Refresh the discography now (bypasses caches).
async fn refresh_discography(State(s): State<AppState>, _d: AuthDevice, Path(id): Path<String>) -> ApiResult<JobRef> {
    Ok(job_ref(enrich::enqueue_discography(&s, &id, true).await?))
}

#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct DismissQuery {
    /// Bring a dismissed entry back.
    #[serde(default)]
    undo: Option<bool>,
}

#[utoipa::path(
    post,
    path = "/artists/{id}/discography/{entry_id}/dismiss",
    tag = "metadata",
    params(DismissQuery),
    responses((status = 204))
)]
/// Hide a discography entry ("not interested"); `?undo=true` shows it again.
async fn dismiss_discography_entry(
    State(s): State<AppState>,
    _d: AuthDevice,
    Path((id, entry_id)): Path<(String, String)>,
    Query(q): Query<DismissQuery>,
) -> Res<StatusCode> {
    let dismissed = !q.undo.unwrap_or(false);
    wr(&s, move |tx| {
        discography::dismiss(tx, &id, &entry_id, dismissed)?;
        // Touch the artist so clients get a `changed` event.
        tx.execute("UPDATE artists SET updated_at = ?1 WHERE id = ?2", params![jammie_core::time::now_ms(), id])?;
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------- review

#[utoipa::path(get, path = "/metadata/review", tag = "metadata", responses((status = 200, body = Vec<ReviewItem>)))]
/// Albums that need attention: ambiguous or low-confidence matches first, then albums
/// MusicBrainz doesn't know.
async fn review_queue(State(s): State<AppState>, _d: AuthDevice) -> ApiResult<Vec<ReviewItem>> {
    let threshold = s.settings.get().library.auto_apply_threshold;
    Ok(Json(
        rd(&s, move |c| {
            let mut st = c.prepare(
                "SELECT a.id, a.metadata_state,
                        (SELECT COUNT(*) FROM match_candidates m WHERE m.entity_type = 'album' AND m.entity_id = a.id),
                        (SELECT MAX(score) FROM match_candidates m WHERE m.entity_type = 'album' AND m.entity_id = a.id)
                 FROM albums a WHERE a.metadata_state IN ('review', 'unmatched')
                 ORDER BY a.metadata_state = 'unmatched', a.added_at DESC LIMIT 1000",
            )?;
            let rows: Vec<(String, String, i64, Option<f64>)> =
                st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<std::result::Result<_, _>>()?;
            let ids: Vec<String> = rows.iter().map(|r| r.0.clone()).collect();
            let mut sums: std::collections::HashMap<String, AlbumSummary> =
                summary::album_summaries(c, &ids)?.into_iter().map(|a| (a.id.clone(), a)).collect();
            Ok(rows
                .into_iter()
                .filter_map(|(id, state, count, best)| {
                    let album = sums.remove(&id)?;
                    let best = best.map(|b| b as f32);
                    let reason = match (state.as_str(), best) {
                        ("unmatched", _) | (_, None) => "No matching release found on MusicBrainz".to_string(),
                        (_, Some(b)) if b >= threshold => "Several releases match equally well".to_string(),
                        (_, Some(b)) => format!("Best match is {:.0}% (auto-apply needs {:.0}%)", b * 100.0, threshold * 100.0),
                    };
                    Some(ReviewItem { album, candidate_count: count as i32, best_score: best, reason })
                })
                .collect())
        })
        .await?,
    ))
}

#[utoipa::path(
    post,
    path = "/metadata/review/dismiss",
    tag = "metadata",
    request_body = DismissReviewRequest,
    responses((status = 200, body = DismissReviewResult))
)]
/// Dismiss albums from the review queue: their tags are kept as they are and marked `manual`,
/// so "identify all" skips them (Identify on the album still works). `undo: true` returns
/// dismissed albums to the queue (`review` if they have candidates, else `unmatched`).
async fn dismiss_review(State(s): State<AppState>, _d: AuthDevice, Json(b): Json<DismissReviewRequest>) -> ApiResult<DismissReviewResult> {
    if b.album_ids.len() > 5000 {
        return Err(Error::invalid("at most 5000 albums at once").into());
    }
    let undo = b.undo.unwrap_or(false);
    let changed = wr(&s, move |tx| {
        let now = jammie_core::time::now_ms();
        let sql = if undo {
            "UPDATE albums SET updated_at = ?1, metadata_state = CASE WHEN EXISTS (SELECT 1 FROM match_candidates m
                 WHERE m.entity_type = 'album' AND m.entity_id = albums.id) THEN 'review' ELSE 'unmatched' END
             WHERE id = ?2 AND metadata_state = 'manual'"
        } else {
            "UPDATE albums SET metadata_state = 'manual', updated_at = ?1 WHERE id = ?2 AND metadata_state IN ('review', 'unmatched')"
        };
        let mut st = tx.prepare(sql)?;
        let mut n = 0;
        for id in &b.album_ids {
            n += st.execute(params![now, id])?;
        }
        Ok(n as i32)
    })
    .await?;
    Ok(Json(DismissReviewResult { changed }))
}

#[utoipa::path(post, path = "/metadata/identify-all", tag = "metadata", responses((status = 200, body = JobRef)))]
/// Queue identification of every pending or unmatched album.
async fn identify_all(State(s): State<AppState>, _d: AuthDevice) -> ApiResult<JobRef> {
    let job = s
        .jobs
        .enqueue("metadata.identify_all", "Identify all albums awaiting review", json!({}), EnqueueOpts {
            dedupe_key: Some("metadata.identify_all".into()),
            ..Default::default()
        })
        .await?;
    Ok(job_ref(job))
}

// ---------------------------------------------------------------- Last.fm account

/// Externally visible origin: `JAMMIE_PUBLIC_URL`, else the request's (proxy-aware) host.
pub(crate) fn origin(s: &AppState, headers: &HeaderMap) -> String {
    origin_from(s.cfg.public_url.as_deref(), headers)
}

fn origin_from(public_url: Option<&str>, headers: &HeaderMap) -> String {
    if let Some(u) = public_url.filter(|u| !u.is_empty()) {
        return u.trim_end_matches('/').to_string();
    }
    let h = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).map(|v| v.split(',').next().unwrap_or("").trim().to_string());
    let host = h("x-forwarded-host").filter(|v| !v.is_empty()).or_else(|| h(header::HOST.as_str())).unwrap_or_else(|| "localhost".into());
    let proto = h("x-forwarded-proto").filter(|p| p == "https" || p == "http").unwrap_or_else(|| "http".into());
    format!("{proto}://{host}")
}

/// Where every sign-in callback sends the browser back to.
pub(crate) const SETTINGS_BACK: &str = "/settings/integrations";

/// `/settings/integrations?{service}=connected` or `…={service}=error&reason={reason}`.
pub(crate) fn back_to_settings(service: Service, result: std::result::Result<(), &str>) -> Response {
    back_to_settings_at(None, service, result)
}

/// [`back_to_settings`] on another origin (`http://localhost:8484`), or this one with `None`.
pub(crate) fn back_to_settings_at(origin: Option<&str>, service: Service, result: std::result::Result<(), &str>) -> Response {
    let svc = service.as_str();
    let base = origin.map(|o| o.trim_end_matches('/')).unwrap_or_default();
    match result {
        Ok(()) => see_other(&format!("{base}{SETTINGS_BACK}?{svc}=connected")),
        Err(reason) => see_other(&format!("{base}{SETTINGS_BACK}?{svc}=error&reason={reason}")),
    }
}

/// Last.fm callback URL (without the per-flow `state`).
pub(crate) fn lastfm_callback_url(s: &AppState, headers: &HeaderMap) -> String {
    format!("{}/api/v1/integrations/lastfm/callback", origin(s, headers))
}

#[utoipa::path(get, path = "/integrations/lastfm/auth-url", tag = "settings", responses((status = 200, body = AuthUrl)))]
/// URL to send the browser to for connecting a Last.fm account. The callback carries a
/// single-use `state` bound to this device (Last.fm passes the callback URL back unchanged and
/// appends `&token=`).
async fn lastfm_auth_url(State(s): State<AppState>, d: AuthDevice, headers: HeaderMap) -> ApiResult<AuthUrl> {
    let integ = s.integrations.get(&s.settings);
    let lfm = integ.meta.lastfm.as_ref().ok_or_else(|| Error::NotConfigured("Last.fm API key".into()))?;
    if !lfm.can_authenticate() {
        return Err(Error::NotConfigured("Last.fm API secret".into()).into());
    }
    let cb = lastfm_callback_url(&s, &headers);
    let state = s.integrations.oauth.begin(Service::Lastfm, &d.id, &cb, None);
    Ok(Json(AuthUrl { url: lfm.auth_url(&format!("{cb}?state={state}")) }))
}

#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct CallbackQuery {
    token: Option<String>,
    state: Option<String>,
}

pub(crate) fn see_other(location: &str) -> Response {
    (StatusCode::SEE_OTHER, [(header::LOCATION, location.to_string())]).into_response()
}

#[utoipa::path(
    get,
    path = "/integrations/lastfm/callback",
    tag = "settings",
    params(CallbackQuery),
    responses((status = 303, description = "Back to the integration settings"))
)]
/// Last.fm redirects here after the user granted access; stores the session. A top-level
/// browser navigation: it authenticates with the session cookie and always redirects back to
/// the settings page (`?lastfm=connected`, or `?lastfm=error&reason=…`).
async fn lastfm_callback(State(s): State<AppState>, auth: std::result::Result<AuthDevice, ApiErr>, Query(q): Query<CallbackQuery>) -> Response {
    let fail = |r: &str| back_to_settings(Service::Lastfm, Err(r));
    let Ok(d) = auth else { return fail(reason::NOT_SIGNED_IN) };
    if q.state.as_deref().and_then(|st| s.integrations.oauth.take(st, Service::Lastfm, &d.id)).is_none() {
        return fail(reason::INVALID_STATE);
    }
    let Some(token) = q.token.filter(|t| !t.trim().is_empty()) else {
        return fail(reason::MISSING_CODE);
    };
    let integ = s.integrations.get(&s.settings);
    let Some(lfm) = integ.meta.lastfm.as_ref() else {
        return fail(reason::NOT_CONFIGURED);
    };
    let session = match lfm.get_session(token.trim()).await {
        Ok(sess) => sess,
        Err(e) => {
            tracing::warn!(error = %e, "last.fm authentication failed");
            return fail(reason::EXCHANGE_FAILED);
        }
    };
    let previous = s.settings.get().integrations.lastfm_username;
    let user = session.name.clone();
    let stored = async {
        s.settings.set_secret(secret::LASTFM_SESSION, Some(session.key)).await?;
        s.settings.update(|st| st.integrations.lastfm_username = Some(user.clone())).await?;
        if previous.as_deref().is_none_or(|p| !p.eq_ignore_ascii_case(&user)) {
            // A different account: its loved tracks have nothing to do with our snapshot.
            s.db.write(|tx| crate::lastfm::reset_sync_state(tx)).await?;
        }
        Ok::<_, Error>(())
    }
    .await;
    if let Err(e) = stored {
        tracing::warn!(error = %e, "could not store the Last.fm session");
        return fail(reason::STORAGE_FAILED);
    }
    if s.settings.get().integrations.lastfm_sync_loved {
        let _ = crate::lastfm::enqueue_sync(&s).await;
    }
    crate::lastfm::on_plays_recorded(&s).await;
    back_to_settings(Service::Lastfm, Ok(()))
}

#[utoipa::path(post, path = "/integrations/lastfm/disconnect", tag = "settings", responses((status = 204)))]
/// Forget the Last.fm session (scrobbling and loved sync stop).
async fn lastfm_disconnect(State(s): State<AppState>, _d: AuthDevice) -> Res<StatusCode> {
    s.settings.set_secret(secret::LASTFM_SESSION, None).await?;
    s.settings.update(|st| st.integrations.lastfm_username = None).await?;
    wr(&s, |tx| crate::lastfm::reset_sync_state(tx)).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(post, path = "/integrations/lastfm/sync", tag = "settings", responses((status = 200, body = JobRef)))]
/// Sync loved tracks with Last.fm now (and send pending scrobbles).
async fn lastfm_sync(State(s): State<AppState>, _d: AuthDevice) -> ApiResult<JobRef> {
    let integ = s.integrations.get(&s.settings);
    if integ.lastfm_session(&s.settings).is_none() {
        return Err(Error::NotConfigured("Last.fm account is not connected".into()).into());
    }
    if !s.settings.get().integrations.lastfm_sync_loved {
        return Err(Error::invalid("loved-track sync is turned off in settings").into());
    }
    crate::lastfm::on_plays_recorded(&s).await;
    Ok(job_ref(crate::lastfm::enqueue_sync(&s).await?))
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct LastfmImportQuery {
    /// Minimum number of plays (default 10).
    min_plays: Option<u32>,
}

#[utoipa::path(get, path = "/imports/lastfm/preview", tag = "imports", params(LastfmImportQuery), responses((status = 200, body = LastfmImportPreview)))]
/// How many of the connected Last.fm user's most played tracks reach `min_plays`, and how many of
/// those are already in the library. Reads Last.fm only; no source lookups or downloads.
async fn lastfm_import_preview(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<LastfmImportQuery>) -> ApiResult<LastfmImportPreview> {
    let min = q.min_plays.unwrap_or(10);
    if min == 0 {
        return Err(Error::invalid("the minimum play count must be at least 1").into());
    }
    Ok(Json(crate::lastfm::import_preview(&s, min).await?))
}

#[utoipa::path(post, path = "/imports/lastfm", tag = "imports", request_body = LastfmImportRequest, responses((status = 200, body = JobRef)))]
/// Import the most played Last.fm tracks: missing ones are matched on YouTube/SoundCloud/Bandcamp
/// and downloaded (one child job each). Tracks already in the library are skipped.
async fn lastfm_import(State(s): State<AppState>, _d: AuthDevice, Json(req): Json<LastfmImportRequest>) -> ApiResult<JobRef> {
    Ok(job_ref(crate::lastfm::enqueue_import(&s, req).await?))
}

#[cfg(test)]
pub(crate) mod tests {
    //! Endpoint tests against a full `AppState` in a temp dir. Nothing here touches the network:
    //! jobs are only queued (the queue isn't started) and Last.fm isn't configured.

    use std::path::Path as FsPath;

    use axum::body::Body;
    use axum::http::Request;
    use jammie_core::config::{BackupConfig, Config, StorageConfig, WorkerConfig};
    use jammie_core::{ids, text, time};
    use tower::ServiceExt;

    use super::*;

    pub(crate) fn config(root: &FsPath) -> Config {
        Config {
            listen: "127.0.0.1:0".into(),
            public_url: Some("https://music.example.org".into()),
            data_dir: root.join("data"),
            cache_dir: root.join("cache"),
            cache_max_bytes: 1 << 30,
            storage: StorageConfig::Filesystem { root: root.join("media") },
            owner_username: None,
            owner_password: None,
            ffmpeg: "jammie-test-no-ffmpeg".into(),
            ffprobe: "jammie-test-no-ffprobe".into(),
            ytdlp: "jammie-test-no-ytdlp".into(),
            ytdlp_auto_update: false,
            web_dir: None,
            secure_cookies: false,
            http_contact: None,
            import_roots: vec![],
            backup: BackupConfig { interval_hours: 0, keep: 1, restore_on_empty: false },
            workers: WorkerConfig { downloads: 1, analysis: 1, general: 1 },
            log_json: false,
        }
    }

    /// A 32×32 24-bit BMP (smallest accepted cover size).
    fn bmp() -> Vec<u8> {
        let (w, h) = (32u32, 32u32);
        let data = w * h * 3;
        let mut b = Vec::new();
        b.extend_from_slice(b"BM");
        b.extend_from_slice(&(54 + data).to_le_bytes());
        b.extend_from_slice(&[0; 4]);
        b.extend_from_slice(&54u32.to_le_bytes());
        b.extend_from_slice(&40u32.to_le_bytes());
        b.extend_from_slice(&w.to_le_bytes());
        b.extend_from_slice(&h.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&24u16.to_le_bytes());
        b.extend_from_slice(&[0; 4]);
        b.extend_from_slice(&data.to_le_bytes());
        b.extend_from_slice(&[0; 16]);
        for _ in 0..(w * h) {
            b.extend_from_slice(&[0xcc, 0x66, 0x33]);
        }
        b
    }

    struct Api {
        app: axum::Router,
        token: String,
    }

    impl Api {
        async fn call(&self, method: &str, path: &str, body: Option<serde_json::Value>) -> (StatusCode, serde_json::Value) {
            let mut req = Request::builder().method(method).uri(format!("/api/v1{path}")).header(header::AUTHORIZATION, format!("Bearer {}", self.token));
            let body = match body {
                Some(v) => {
                    req = req.header(header::CONTENT_TYPE, "application/json");
                    Body::from(v.to_string())
                }
                None => Body::empty(),
            };
            self.send(req.body(body).unwrap()).await
        }

        async fn send(&self, req: Request<Body>) -> (StatusCode, serde_json::Value) {
            let res = self.app.clone().oneshot(req).await.unwrap();
            let status = res.status();
            let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
            (status, serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null))
        }
    }

    #[tokio::test]
    async fn metadata_endpoints() {
        let dir = tempfile::tempdir().unwrap();
        let s = crate::app::build_state(config(dir.path())).await.expect("state");
        let (token, _device) = crate::auth::create_device(&s, Some("test".into()), None, None, None).await.unwrap();
        let api = Api { app: crate::api::router(s.clone()), token };

        // Library: one artist, two albums (one needs review), a discography.
        let (artist, album, review_album) = s
            .db
            .write(|tx| {
                let now = time::now_ms();
                let artist = ids::new_id();
                tx.execute(
                    "INSERT INTO artists (id, name, name_fold, sort_name, sort_key, discography_refreshed_at, created_at, updated_at)
                     VALUES (?1, 'Slowdive', 'slowdive', 'Slowdive', 'slowdive', ?2, ?2, ?2)",
                    params![artist, now],
                )?;
                let mut albums = Vec::new();
                for (title, state) in [("Souvlaki", "matched"), ("Pygmalion", "review")] {
                    let id = ids::new_id();
                    tx.execute(
                        "INSERT INTO albums (id, title, title_fold, sort_key, artist_credit, metadata_state, added_at, created_at, updated_at)
                         VALUES (?1, ?2, ?3, ?3, 'Slowdive', ?4, ?5, ?5, ?5)",
                        params![id, title, text::match_key(title), state, now],
                    )?;
                    tx.execute("INSERT INTO album_artists (album_id, artist_id, position, role) VALUES (?1, ?2, 0, 'main')", params![id, artist])?;
                    albums.push(id);
                }
                let cand = MatchCandidate {
                    provider: "musicbrainz".into(),
                    release_id: "r1".into(),
                    release_group_id: None,
                    title: "Pygmalion".into(),
                    artist: "Slowdive".into(),
                    date: None,
                    country: None,
                    label: None,
                    catalog_number: None,
                    format: None,
                    track_count: 9,
                    disambiguation: None,
                    score: 0.6,
                    distance: vec![],
                    mapping: vec![],
                    cover_url: None,
                };
                album::store_candidates(tx, &albums[1], &[cand])?;
                let rgs = vec![
                    jammie_metadata::MbReleaseGroupSummary { id: "rg1".into(), title: "Souvlaki".into(), primary_type: Some("Album".into()), first_release_date: Some("1993".into()), ..Default::default() },
                    jammie_metadata::MbReleaseGroupSummary { id: "rg2".into(), title: "Just for a Day".into(), primary_type: Some("Album".into()), first_release_date: Some("1991".into()), ..Default::default() },
                ];
                discography::upsert_release_groups(tx, &artist, &rgs)?;
                Ok((artist, albums[0].clone(), albums[1].clone()))
            })
            .await
            .unwrap();

        // Fresh discography: served as is, nothing queued.
        let (st, d) = api.call("GET", &format!("/artists/{artist}/discography"), None).await;
        assert_eq!(st, StatusCode::OK, "{d}");
        let d: Discography = serde_json::from_value(d).unwrap();
        assert!(!d.refreshing);
        assert_eq!(d.entries.len(), 2);
        assert_eq!(d.entries[0].library_album.as_ref().map(|a| a.id.clone()), Some(album.clone()));
        let just = d.entries[1].id.clone();

        // Dismiss and undo.
        let (st, _) = api.call("POST", &format!("/artists/{artist}/discography/{just}/dismiss"), None).await;
        assert_eq!(st, StatusCode::NO_CONTENT);
        let (_, d) = api.call("GET", &format!("/artists/{artist}/discography"), None).await;
        assert!(serde_json::from_value::<Discography>(d).unwrap().entries[1].dismissed);
        let (st, _) = api.call("POST", &format!("/artists/{artist}/discography/{just}/dismiss?undo=true"), None).await;
        assert_eq!(st, StatusCode::NO_CONTENT);
        let (st, _) = api.call("POST", &format!("/artists/{artist}/discography/nope/dismiss"), None).await;
        assert_eq!(st, StatusCode::NOT_FOUND);

        // Stale discography: a refresh is queued (once) and reported.
        let a2 = artist.clone();
        s.db.write(move |tx| Ok(tx.execute("UPDATE artists SET discography_refreshed_at = 0 WHERE id = ?1", [a2])?)).await.unwrap();
        let (_, d) = api.call("GET", &format!("/artists/{artist}/discography"), None).await;
        assert!(serde_json::from_value::<Discography>(d).unwrap().refreshing);
        let (_, d) = api.call("GET", &format!("/artists/{artist}/discography"), None).await;
        assert!(serde_json::from_value::<Discography>(d).unwrap().refreshing);
        let (st, j) = api.call("POST", &format!("/artists/{artist}/discography/refresh"), None).await;
        assert_eq!(st, StatusCode::OK);
        let queued: i64 = s
            .db
            .read(|c| Ok(c.query_row("SELECT COUNT(*) FROM jobs WHERE kind = 'discography.refresh'", [], |r| r.get(0))?))
            .await
            .unwrap();
        assert_eq!(queued, 1, "deduplicated: {j}");

        // Review queue.
        let (st, r) = api.call("GET", "/metadata/review", None).await;
        assert_eq!(st, StatusCode::OK);
        let r: Vec<ReviewItem> = serde_json::from_value(r).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].album.id, review_album);
        assert_eq!(r[0].candidate_count, 1);
        assert!(r[0].reason.contains("60%"), "{}", r[0].reason);

        // Dismissing takes it out of the queue (kept as manual); undo puts it back.
        let state = |id: String| {
            let db = s.db.clone();
            async move { db.read(move |c| Ok(c.query_row("SELECT metadata_state FROM albums WHERE id = ?1", [id], |r| r.get::<_, String>(0))?)).await.unwrap() }
        };
        let dismiss = |undo: bool| json!({ "album_ids": [review_album.clone(), album.clone(), "nope"], "undo": undo });
        let (st, d) = api.call("POST", "/metadata/review/dismiss", Some(dismiss(false))).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(d["changed"], 1, "only the album awaiting review changes: {d}");
        assert_eq!(state(review_album.clone()).await, "manual");
        assert_eq!(state(album.clone()).await, "matched");
        let (_, r) = api.call("GET", "/metadata/review", None).await;
        assert_eq!(r.as_array().unwrap().len(), 0);
        let (st, d) = api.call("POST", "/metadata/review/dismiss", Some(dismiss(true))).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(d["changed"], 1);
        assert_eq!(state(review_album.clone()).await, "review", "it has a candidate");
        assert_eq!(state(album.clone()).await, "matched");

        // Jobs.
        let (st, j1) = api.call("POST", &format!("/albums/{album}/enrich"), None).await;
        assert_eq!(st, StatusCode::OK);
        let (_, j2) = api.call("POST", &format!("/albums/{album}/enrich"), None).await;
        assert_eq!(j1["job_id"], j2["job_id"], "one queued identification per album");
        let (st, _) = api.call("POST", "/albums/nope/enrich", None).await;
        assert_eq!(st, StatusCode::NOT_FOUND);
        let (st, _) = api.call("POST", &format!("/artists/{artist}/enrich"), None).await;
        assert_eq!(st, StatusCode::OK);
        let (st, _) = api.call("POST", "/metadata/identify-all", None).await;
        assert_eq!(st, StatusCode::OK);

        // Cover upload pins the cover with an override.
        let req = Request::builder()
            .method("PUT")
            .uri(format!("/api/v1/albums/{album}/cover"))
            .header(header::AUTHORIZATION, format!("Bearer {}", api.token))
            .header(header::CONTENT_TYPE, "image/bmp")
            .body(Body::from(bmp()))
            .unwrap();
        let (st, detail) = api.send(req).await;
        assert_eq!(st, StatusCode::OK, "{detail}");
        assert!(detail["album"]["cover"].is_string(), "{detail}");
        let al = album.clone();
        let (hash, overridden): (Option<String>, i64) = s
            .db
            .read(move |c| {
                Ok(c.query_row(
                    "SELECT cover_hash, (SELECT COUNT(*) FROM field_overrides WHERE entity_type = 'album' AND entity_id = a.id AND field = 'cover') FROM albums a WHERE id = ?1",
                    [al],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .await
            .unwrap();
        assert!(hash.is_some());
        assert_eq!(overridden, 1);

        // Last.fm without an API key.
        let (st, _) = api.call("GET", "/integrations/lastfm/auth-url", None).await;
        assert_eq!(st, StatusCode::PRECONDITION_FAILED);
        let (st, _) = api.call("POST", "/integrations/lastfm/sync", None).await;
        assert_eq!(st, StatusCode::PRECONDITION_FAILED);
        let (st, _) = api.call("POST", "/integrations/lastfm/disconnect", None).await;
        assert_eq!(st, StatusCode::NO_CONTENT);
        // Importing most played tracks needs a connected account and a sensible threshold.
        let (st, _) = api.call("GET", "/imports/lastfm/preview?min_plays=5", None).await;
        assert_eq!(st, StatusCode::PRECONDITION_FAILED);
        let (st, _) = api.call("GET", "/imports/lastfm/preview?min_plays=0", None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let (st, _) = api.call("POST", "/imports/lastfm", Some(json!({ "min_plays": 5 }))).await;
        assert_eq!(st, StatusCode::PRECONDITION_FAILED);
        let (st, _) = api.call("POST", "/imports/lastfm", Some(json!({ "min_plays": 0 }))).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        // The generic integration test route still resolves next to the Last.fm routes.
        let (st, _) = api.call("POST", "/integrations/musicbrainz/test", None).await;
        assert_ne!(st, StatusCode::NOT_FOUND);
        let req = Request::builder()
            .uri("/api/v1/integrations/lastfm/callback")
            .header(header::AUTHORIZATION, format!("Bearer {}", api.token))
            .body(Body::empty())
            .unwrap();
        let res = api.app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(res.headers()[header::LOCATION], "/settings/integrations?lastfm=error&reason=invalid_state");
    }

    fn job_ctx(s: &AppState, kind: &str, payload: serde_json::Value) -> crate::jobs::JobCtx {
        crate::jobs::JobCtx {
            id: ids::new_id(),
            kind: kind.into(),
            payload,
            state: s.clone(),
            cancel: tokio_util::sync::CancellationToken::new(),
            attempt: 1,
        }
    }

    /// Full pipeline against the real services: identify + apply + cover, artist info,
    /// discography. Run with `cargo test -p jammie-server live_enrichment -- --ignored`.
    #[tokio::test]
    #[ignore = "live: queries MusicBrainz, Cover Art Archive, Wikidata and Deezer"]
    async fn live_enrichment() {
        let dir = tempfile::tempdir().unwrap();
        let s = crate::app::build_state(config(dir.path())).await.expect("state");
        s.settings.update(|st| st.library.discography_find_sources = false).await.unwrap();
        let tracks = [
            ("Alison", 231_000),
            ("Machine Gun", 267_000),
            ("40 Days", 195_000),
            ("Sing", 289_000),
            ("Here She Comes", 137_000),
            ("Souvlaki Space Station", 359_000),
            ("When the Sun Hits", 286_000),
            ("Altogether", 260_000),
            ("Melon Yellow", 232_000),
            ("Dagger", 214_000),
        ];
        let album = s
            .db
            .write(move |tx| {
                let now = time::now_ms();
                let album = ids::new_id();
                tx.execute(
                    "INSERT INTO albums (id, title, title_fold, sort_key, artist_credit, added_at, created_at, updated_at)
                     VALUES (?1, 'Souvlaki', 'souvlaki', 'souvlaki', 'Slowdive', ?2, ?2, ?2)",
                    params![album, now],
                )?;
                crate::library::credits::set_album_credits(tx, &album, &[crate::library::credits::Credit::named("Slowdive")])?;
                for (i, (title, ms)) in tracks.iter().enumerate() {
                    let t = ids::new_id();
                    tx.execute(
                        "INSERT INTO tracks (id, album_id, track_number, title, title_fold, sort_key, artist_credit, duration_ms, song_group, added_at, created_at, updated_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?5, 'Slowdive', ?6, ?1, ?7, ?7, ?7)",
                        params![t, album, i as i64 + 1, title, text::match_key(title), ms, now],
                    )?;
                    crate::library::credits::set_track_credits(tx, &t, &[crate::library::credits::Credit::named("Slowdive")])?;
                }
                Ok(album)
            })
            .await
            .unwrap();

        let out = album::job(job_ctx(&s, "enrich.album", json!({ "album_id": album }))).await.unwrap();
        eprintln!("album job: {}", out.clone().unwrap_or_default());
        let al = album.clone();
        let (state, rg, cover, artist): (String, Option<String>, Option<String>, String) = s
            .db
            .read(move |c| {
                Ok(c.query_row(
                    "SELECT metadata_state, mb_release_group_id, cover_hash, (SELECT artist_id FROM album_artists WHERE album_id = a.id) FROM albums a WHERE id = ?1",
                    [al],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(state, "matched");
        assert!(rg.is_some());
        assert!(cover.is_some(), "cover from Cover Art Archive");

        let out = crate::enrich::artist::job(job_ctx(&s, "enrich.artist", json!({ "artist_id": artist }))).await.unwrap();
        eprintln!("artist job: {}", out.clone().unwrap_or_default());
        let a = artist.clone();
        let (mbid, bio): (Option<String>, Option<String>) =
            s.db.read(move |c| Ok(c.query_row("SELECT mbid, bio FROM artists WHERE id = ?1", [a], |r| Ok((r.get(0)?, r.get(1)?)))?)).await.unwrap();
        assert!(mbid.is_some());
        assert!(bio.is_some_and(|b| b.len() > 100));

        let out = discography::job(job_ctx(&s, "discography.refresh", json!({ "artist_id": artist }))).await.unwrap();
        eprintln!("discography job: {}", out.clone().unwrap_or_default());
        let a = artist.clone();
        let d = s.db.read(move |c| discography::load(c, &a)).await.unwrap();
        assert!(d.entries.len() >= 5);
        assert!(d.entries.iter().any(|e| e.library_album.as_ref().is_some_and(|l| l.id == album)));
    }

    #[test]
    fn origin_prefers_public_url_then_forwarded_headers() {
        let mut h = HeaderMap::new();
        h.insert(header::HOST, "10.0.0.2:8080".parse().unwrap());
        h.insert("x-forwarded-host", "music.example.net".parse().unwrap());
        h.insert("x-forwarded-proto", "https".parse().unwrap());
        assert_eq!(origin_from(None, &h), "https://music.example.net");
        assert_eq!(origin_from(Some("https://jammie.example.org/"), &h), "https://jammie.example.org");
        let mut h = HeaderMap::new();
        h.insert(header::HOST, "localhost:4533".parse().unwrap());
        assert_eq!(origin_from(None, &h), "http://localhost:4533");
    }
}
