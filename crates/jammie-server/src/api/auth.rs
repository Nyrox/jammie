use std::net::SocketAddr;
use std::time::Duration;

use axum::Json;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use jammie_api::*;
use jammie_core::{Error, time};
use rusqlite::params;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::api::{rd, wr};
use crate::auth::{self as a, AuthDevice};
use crate::error::{ApiErr, ApiResult, Res};
use crate::state::AppState;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(server_info))
        .routes(routes!(setup))
        .routes(routes!(login))
        .routes(routes!(logout))
        .routes(routes!(me))
        .routes(routes!(change_password))
        .routes(routes!(media_token))
        .routes(routes!(extension_token))
        .routes(routes!(list_devices))
        .routes(routes!(update_device, revoke_device))
}

/// Client address: the closest proxy's `X-Forwarded-For` entry when present (ingress), else the peer.
pub fn client_ip(headers: &HeaderMap, peer: Option<SocketAddr>) -> Option<String> {
    headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit(',').next())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| peer.map(|p| p.ip().to_string()))
}

fn user_agent(headers: &HeaderMap) -> Option<String> {
    headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).map(|s| s.chars().take(300).collect())
}

/// Failed login attempts per IP (exponential delay, lockout after 10 in 15 min).
static FAILS: once_cell::sync::Lazy<moka::sync::Cache<String, u32>> =
    once_cell::sync::Lazy::new(|| moka::sync::Cache::builder().time_to_live(Duration::from_secs(15 * 60)).max_capacity(10_000).build());

fn check_lockout(ip: &str) -> Res<()> {
    if FAILS.get(ip).unwrap_or(0) >= 10 {
        return Err(ApiErr(Error::RateLimited("too many failed logins — try again in 15 minutes".into())));
    }
    Ok(())
}

async fn features(s: &AppState) -> Features {
    let integ = s.integrations.get(&s.settings);
    let tools = s.tools.load();
    let has = |k: &str| s.settings.has_secret(k);
    Features {
        storage: s.storage.kind.to_string(),
        ffmpeg: tools.ffmpeg.is_some(),
        ytdlp: tools.ytdlp.is_some(),
        ytdlp_version: tools.ytdlp.clone(),
        spotify: integ.sources.is_configured(jammie_api::RemoteProvider::Spotify),
        soundcloud: true,
        bandcamp: true,
        bandcamp_purchases: has(crate::settings::secret::BANDCAMP_COOKIE),
        youtube: tools.ytdlp.is_some(),
        lastfm: integ.meta.lastfm.is_some(),
        lastfm_connected: integ.lastfm_session(&s.settings).is_some(),
        acoustid: integ.meta.acoustid.is_some(),
        discogs: integ.meta.discogs.is_some(),
        rym: integ.meta.rym.is_some(),
        folder_import: !s.cfg.import_roots.is_empty(),
    }
}

#[utoipa::path(get, path = "/server/info", tag = "auth", security(()), responses((status = 200, body = ServerInfo)))]
async fn server_info(State(s): State<AppState>) -> ApiResult<ServerInfo> {
    Ok(Json(ServerInfo {
        name: "Jammie".into(),
        version: jammie_core::VERSION.into(),
        setup_required: !a::owner_exists(&s).await?,
        features: features(&s).await,
    }))
}

async fn issue(
    s: &AppState,
    headers: &HeaderMap,
    peer: Option<SocketAddr>,
    device_name: Option<String>,
    platform: Option<String>,
) -> Res<Response> {
    let (token, id) = a::create_device(s, device_name, platform, user_agent(headers), client_ip(headers, peer)).await?;
    let device = a::load_device(s, &id, &id).await?;
    let cookie = a::session_cookie(&token, s.cfg.secure_cookies);
    Ok(([(header::SET_COOKIE, cookie)], Json(LoginResponse { token, device })).into_response())
}

#[utoipa::path(post, path = "/auth/setup", tag = "auth", security(()), request_body = SetupRequest, responses((status = 200, body = LoginResponse)))]
async fn setup(
    State(s): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<SetupRequest>,
) -> Res<Response> {
    if a::owner_exists(&s).await? {
        return Err(ApiErr(Error::Conflict("setup was already completed".into())));
    }
    a::create_owner(&s, &req.username, &req.password).await?;
    tracing::info!("owner account created");
    issue(&s, &headers, Some(peer), req.device_name, req.platform).await
}

#[utoipa::path(post, path = "/auth/login", tag = "auth", security(()), request_body = LoginRequest, responses((status = 200, body = LoginResponse)))]
async fn login(
    State(s): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<LoginRequest>,
) -> Res<Response> {
    let ip = client_ip(&headers, Some(peer)).unwrap_or_default();
    check_lockout(&ip)?;
    if let Err(e) = a::check_credentials(&s, &req.username, &req.password).await {
        let n = FAILS.get(&ip).unwrap_or(0) + 1;
        FAILS.insert(ip.clone(), n);
        tracing::warn!(%ip, attempts = n, "failed login");
        return Err(e.into());
    }
    FAILS.invalidate(&ip);
    issue(&s, &headers, Some(peer), req.device_name, req.platform).await
}

#[utoipa::path(post, path = "/auth/logout", tag = "auth", responses((status = 204)))]
async fn logout(State(s): State<AppState>, dev: AuthDevice) -> Res<Response> {
    a::revoke_device(&s, &dev.id).await?;
    Ok((StatusCode::NO_CONTENT, [(header::SET_COOKIE, a::clear_cookie(s.cfg.secure_cookies))]).into_response())
}

#[utoipa::path(get, path = "/auth/me", tag = "auth", responses((status = 200, body = Me)))]
async fn me(State(s): State<AppState>, dev: AuthDevice) -> ApiResult<Me> {
    let username: String = rd(&s, |c| Ok(c.query_row("SELECT username FROM owner WHERE id = 1", [], |r| r.get(0))?)).await?;
    Ok(Json(Me { username, device: a::load_device(&s, &dev.id, &dev.id).await? }))
}

#[utoipa::path(put, path = "/auth/password", tag = "auth", request_body = ChangePassword, responses((status = 204)))]
async fn change_password(State(s): State<AppState>, _dev: AuthDevice, Json(req): Json<ChangePassword>) -> Res<StatusCode> {
    a::check_credentials(&s, &rd(&s, |c| Ok(c.query_row("SELECT username FROM owner WHERE id = 1", [], |r| r.get::<_, String>(0))?)).await?, &req.current_password)
        .await
        .map_err(|_| ApiErr(Error::Forbidden("current password is wrong".into())))?;
    a::set_password(&s, &req.new_password).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(post, path = "/auth/media-token", tag = "auth", responses((status = 200, body = MediaToken)))]
async fn media_token(State(s): State<AppState>, dev: AuthDevice) -> ApiResult<MediaToken> {
    let (token, expires_at) = a::issue_media_token(&s, &dev.id, Duration::from_secs(12 * 3600));
    Ok(Json(MediaToken { token, expires_at }))
}

/// A device token for the Jammie browser extension (it keeps the server's YouTube cookies current).
/// Handed to the extension by the signed-in page; it shows up under Devices and can be revoked there.
#[utoipa::path(post, path = "/auth/extension-token", tag = "auth", responses((status = 200, body = LoginResponse)))]
async fn extension_token(State(s): State<AppState>, _dev: AuthDevice, headers: HeaderMap) -> ApiResult<LoginResponse> {
    let (token, id) = a::create_device(&s, Some("Browser extension".into()), Some("other".into()), user_agent(&headers), None).await?;
    let device = a::load_device(&s, &id, &id).await?;
    Ok(Json(LoginResponse { token, device }))
}

#[utoipa::path(get, path = "/devices", tag = "auth", responses((status = 200, body = Vec<Device>)))]
async fn list_devices(State(s): State<AppState>, dev: AuthDevice) -> ApiResult<Vec<Device>> {
    let online = s.sessions.online_ids();
    let cur = dev.id.clone();
    Ok(Json(
        rd(&s, move |c| {
            let mut st = c.prepare(&format!("{} WHERE d.revoked_at IS NULL ORDER BY d.last_seen_at DESC", a::DEVICE_SELECT))?;
            let rows = st.query_map([], |r| {
                let id: String = r.get("id")?;
                a::row_to_device(r, &cur, online.contains(&id))
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .await?,
    ))
}

#[utoipa::path(patch, path = "/devices/{id}", tag = "auth", request_body = UpdateDevice, responses((status = 200, body = Device)))]
async fn update_device(State(s): State<AppState>, dev: AuthDevice, Path(id): Path<String>, Json(req): Json<UpdateDevice>) -> ApiResult<Device> {
    let id2 = id.clone();
    wr(&s, move |tx| {
        if let Some(n) = req.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            tx.execute("UPDATE devices SET name = ?1 WHERE id = ?2 AND revoked_at IS NULL", params![n.chars().take(80).collect::<String>(), id2])?;
        }
        if let Some(st) = &req.settings {
            tx.execute("UPDATE devices SET settings = ?1 WHERE id = ?2", params![serde_json::to_string(st)?, id2])?;
        }
        Ok(())
    })
    .await?;
    s.auth_cache.invalidate_all();
    let _ = time::now_ms();
    Ok(Json(a::load_device(&s, &id, &dev.id).await?))
}

#[utoipa::path(delete, path = "/devices/{id}", tag = "auth", responses((status = 204)))]
async fn revoke_device(State(s): State<AppState>, _dev: AuthDevice, Path(id): Path<String>) -> Res<StatusCode> {
    a::revoke_device(&s, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
