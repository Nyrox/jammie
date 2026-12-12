//! Owner account, device tokens, request authentication and media tokens.

use std::time::Duration;

use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{Method, header};
use hmac::{Hmac, KeyInit, Mac};
use jammie_api::{Device, DeviceSettings, StreamQuality};
use jammie_core::db::util::json_col;
use jammie_core::{Error, Result, ids, time};
use rusqlite::{OptionalExtension, params};
use sha2::Sha256;

use crate::error::ApiErr;
use crate::settings::secret;
use crate::state::AppState;

pub const COOKIE_NAME: &str = "jammie_session";

/// An authenticated device (the owner is implied — Jammie is single-user).
#[derive(Debug, Clone)]
pub struct AuthDevice {
    pub id: String,
    pub name: String,
    pub platform: String,
    /// Authenticated through the session cookie (CSRF checks apply).
    pub via_cookie: bool,
}

pub async fn hash_password(password: &str) -> Result<String> {
    let pw = password.to_string();
    tokio::task::spawn_blocking(move || {
        Argon2::default()
            .hash_password(pw.as_bytes())
            .map(|h| h.to_string())
            .map_err(|e| Error::other(format!("password hashing failed: {e}")))
    })
    .await
    .map_err(|e| Error::other(e))?
}

pub async fn verify_password(password: &str, hash: &str) -> bool {
    let pw = password.to_string();
    let h = hash.to_string();
    tokio::task::spawn_blocking(move || {
        PasswordHash::new(&h).map(|parsed| Argon2::default().verify_password(pw.as_bytes(), &parsed).is_ok()).unwrap_or(false)
    })
    .await
    .unwrap_or(false)
}

pub fn validate_new_password(pw: &str) -> Result<()> {
    if pw.chars().count() < 8 {
        return Err(Error::invalid("password must be at least 8 characters"));
    }
    Ok(())
}

pub async fn owner_exists(state: &AppState) -> Result<bool> {
    state.db.read(|c| Ok(c.query_row("SELECT COUNT(*) FROM owner", [], |r| r.get::<_, i64>(0))? > 0)).await
}

pub async fn create_owner(state: &AppState, username: &str, password: &str) -> Result<()> {
    let username = username.trim().to_string();
    if username.is_empty() {
        return Err(Error::invalid("username is required"));
    }
    validate_new_password(password)?;
    let hash = hash_password(password).await?;
    state
        .db
        .write(move |tx| {
            let n: i64 = tx.query_row("SELECT COUNT(*) FROM owner", [], |r| r.get(0))?;
            if n > 0 {
                return Err(Error::Conflict("owner account already exists".into()));
            }
            let now = time::now_ms();
            tx.execute(
                "INSERT INTO owner (id, username, password_hash, created_at, updated_at) VALUES (1, ?1, ?2, ?3, ?3)",
                params![username, hash, now],
            )?;
            Ok(())
        })
        .await
}

pub async fn check_credentials(state: &AppState, username: &str, password: &str) -> Result<()> {
    let row: Option<(String, String)> = state
        .db
        .read(|c| {
            Ok(c.query_row("SELECT username, password_hash FROM owner WHERE id = 1", [], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?)
        })
        .await?;
    let Some((user, hash)) = row else {
        return Err(Error::Unauthorized("setup required".into()));
    };
    // Always run the hash check to keep timing uniform.
    let ok = verify_password(password, &hash).await;
    if !ok || !user.eq_ignore_ascii_case(username.trim()) {
        tokio::time::sleep(Duration::from_millis(300)).await;
        return Err(Error::Unauthorized("invalid username or password".into()));
    }
    Ok(())
}

pub async fn set_password(state: &AppState, new_password: &str) -> Result<()> {
    validate_new_password(new_password)?;
    let hash = hash_password(new_password).await?;
    state
        .db
        .write(move |tx| {
            tx.execute("UPDATE owner SET password_hash = ?1, updated_at = ?2 WHERE id = 1", params![hash, time::now_ms()])?;
            Ok(())
        })
        .await
}

/// Register a device and return its bearer token (shown once).
pub async fn create_device(
    state: &AppState,
    name: Option<String>,
    platform: Option<String>,
    user_agent: Option<String>,
    ip: Option<String>,
) -> Result<(String, String)> {
    let token = ids::random_token(32);
    let token_hash = ids::sha256_hex(&token);
    let id = ids::new_id();
    let platform = platform
        .map(|p| p.to_ascii_lowercase())
        .filter(|p| ["web", "desktop", "android", "ios", "cli", "other"].contains(&p.as_str()))
        .unwrap_or_else(|| "web".into());
    let name = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| default_device_name(user_agent.as_deref(), &platform));
    let id2 = id.clone();
    state
        .db
        .write(move |tx| {
            tx.execute(
                "INSERT INTO devices (id, name, platform, token_hash, created_at, last_seen_at, last_ip, user_agent)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6, ?7)",
                params![id2, name.trim(), platform, token_hash, time::now_ms(), ip, user_agent],
            )?;
            Ok(())
        })
        .await?;
    Ok((token, id))
}

fn default_device_name(ua: Option<&str>, platform: &str) -> String {
    let ua = ua.unwrap_or("");
    let browser = if ua.contains("Firefox") {
        "Firefox"
    } else if ua.contains("Edg/") {
        "Edge"
    } else if ua.contains("Chrome") {
        "Chrome"
    } else if ua.contains("Safari") {
        "Safari"
    } else {
        ""
    };
    let os = if ua.contains("Android") {
        "Android"
    } else if ua.contains("iPhone") || ua.contains("iPad") {
        "iOS"
    } else if ua.contains("Mac OS") {
        "macOS"
    } else if ua.contains("Windows") {
        "Windows"
    } else if ua.contains("Linux") {
        "Linux"
    } else {
        ""
    };
    match (browser, os) {
        ("", "") => format!("{} device", platform),
        (b, "") => b.to_string(),
        ("", o) => o.to_string(),
        (b, o) => format!("{b} on {o}"),
    }
}

pub async fn revoke_device(state: &AppState, device_id: &str) -> Result<()> {
    let id = device_id.to_string();
    let n = state
        .db
        .write(move |tx| Ok(tx.execute("UPDATE devices SET revoked_at = ?1 WHERE id = ?2 AND revoked_at IS NULL", params![time::now_ms(), id])?))
        .await?;
    if n == 0 {
        return Err(Error::not_found("device"));
    }
    state.auth_cache.invalidate_all();
    state.sessions.disconnect(device_id);
    Ok(())
}

/// Resolve a bearer/cookie token to a device.
pub async fn device_for_token(state: &AppState, token: &str) -> Result<Option<AuthDevice>> {
    if let Some(d) = state.auth_cache.get(token) {
        return Ok(Some(d));
    }
    // Media tokens: m.<device>.<exp>.<sig>
    if let Some(rest) = token.strip_prefix("m.") {
        return Ok(verify_media_token(state, rest).await);
    }
    let hash = ids::sha256_hex(token);
    let dev: Option<AuthDevice> = state
        .db
        .read(move |c| {
            Ok(c.query_row(
                "SELECT id, name, platform FROM devices WHERE token_hash = ?1 AND revoked_at IS NULL",
                [hash],
                |r| Ok(AuthDevice { id: r.get(0)?, name: r.get(1)?, platform: r.get(2)?, via_cookie: false }),
            )
            .optional()?)
        })
        .await?;
    if let Some(d) = &dev {
        state.auth_cache.insert(token.to_string(), d.clone());
        touch_device(state, &d.id);
    }
    Ok(dev)
}

/// Update `last_seen_at` at most every 5 minutes per device.
fn touch_device(state: &AppState, id: &str) {
    let now = time::now_ms();
    let due = state.last_seen.get(id).map(|t| now - *t > 5 * time::MINUTE).unwrap_or(true);
    if due {
        state.last_seen.insert(id.to_string(), now);
        let db = state.db.clone();
        let id = id.to_string();
        tokio::spawn(async move {
            let _ = db.write(move |tx| Ok(tx.execute("UPDATE devices SET last_seen_at = ?1 WHERE id = ?2", params![now, id])?)).await;
        });
    }
}

type HmacSha256 = Hmac<Sha256>;

fn media_sig(state: &AppState, device_id: &str, exp: i64) -> String {
    let key = state.settings.secret(secret::SERVER_SECRET).unwrap_or_default();
    let mut mac = HmacSha256::new_from_slice(key.as_bytes()).expect("hmac key");
    mac.update(format!("{device_id}:{exp}").as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

/// Short-lived token usable as `?token=` on media URLs (e.g. for external players).
pub fn issue_media_token(state: &AppState, device_id: &str, ttl: Duration) -> (String, i64) {
    let exp = time::now_ms() + ttl.as_millis() as i64;
    (format!("m.{device_id}.{exp}.{}", media_sig(state, device_id, exp)), exp)
}

async fn verify_media_token(state: &AppState, rest: &str) -> Option<AuthDevice> {
    let mut parts = rest.splitn(3, '.');
    let (dev, exp, sig) = (parts.next()?, parts.next()?.parse::<i64>().ok()?, parts.next()?);
    if exp < time::now_ms() || media_sig(state, dev, exp) != sig {
        return None;
    }
    let id = dev.to_string();
    state
        .db
        .read(move |c| {
            Ok(c.query_row("SELECT id, name, platform FROM devices WHERE id = ?1 AND revoked_at IS NULL", [id], |r| {
                Ok(AuthDevice { id: r.get(0)?, name: r.get(1)?, platform: r.get(2)?, via_cookie: false })
            })
            .optional()?)
        })
        .await
        .ok()
        .flatten()
}

pub fn cookie_value(parts: &Parts) -> Option<String> {
    for v in parts.headers.get_all(header::COOKIE) {
        let Ok(s) = v.to_str() else { continue };
        for c in s.split(';') {
            if let Some((k, v)) = c.trim().split_once('=') {
                if k == COOKIE_NAME && !v.is_empty() {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

fn query_token(parts: &Parts) -> Option<String> {
    let q = parts.uri.query()?;
    url::form_urlencoded::parse(q.as_bytes()).find(|(k, _)| k == "token").map(|(_, v)| v.to_string())
}

pub fn session_cookie(token: &str, secure: bool) -> String {
    format!(
        "{COOKIE_NAME}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}{}",
        400 * 24 * 3600,
        if secure { "; Secure" } else { "" }
    )
}

pub fn clear_cookie(secure: bool) -> String {
    format!("{COOKIE_NAME}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{}", if secure { "; Secure" } else { "" })
}

impl FromRequestParts<AppState> for AuthDevice {
    type Rejection = ApiErr;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let bearer = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
            .map(|s| s.trim().to_string());
        let path = parts.uri.path();
        let allow_query = path.starts_with("/api/v1/media/") || path == "/api/v1/ws" || path.ends_with("/download.zip");
        let (token, via_cookie) = if let Some(t) = bearer {
            (Some(t), false)
        } else if let Some(t) = cookie_value(parts) {
            (Some(t), true)
        } else if allow_query {
            (query_token(parts), false)
        } else {
            (None, false)
        };
        let Some(token) = token else {
            return Err(ApiErr(Error::Unauthorized("authentication required".into())));
        };
        let Some(mut dev) = device_for_token(state, &token).await? else {
            return Err(ApiErr(Error::Unauthorized("invalid or revoked token".into())));
        };
        dev.via_cookie = via_cookie;
        // CSRF defence for cookie auth: state-changing requests (and the websocket, which is
        // a GET but carries commands both ways) must be same-origin.
        let is_ws = path == "/api/v1/ws";
        if via_cookie && (is_ws || !matches!(parts.method, Method::GET | Method::HEAD | Method::OPTIONS)) {
            if let Some(origin) = parts.headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
                let host = parts.headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
                let origin_host = origin.split("://").nth(1).unwrap_or(origin);
                let public_ok = state
                    .cfg
                    .public_url
                    .as_deref()
                    .map(|u| u.trim_end_matches('/').eq_ignore_ascii_case(origin.trim_end_matches('/')))
                    .unwrap_or(false);
                if !origin_host.eq_ignore_ascii_case(host) && !public_ok {
                    return Err(ApiErr(Error::Forbidden("cross-origin request rejected".into())));
                }
            }
        }
        Ok(dev)
    }
}

pub fn device_settings_from_json(v: &str) -> DeviceSettings {
    serde_json::from_str(v).unwrap_or(DeviceSettings {
        stream_quality: StreamQuality::Original,
        offline_quality: StreamQuality::High,
    })
}

pub fn row_to_device(r: &rusqlite::Row, current: &str, online: bool) -> rusqlite::Result<Device> {
    let id: String = r.get("id")?;
    let settings: String = r.get("settings")?;
    let _ = json_col::<serde_json::Value>;
    Ok(Device {
        current: id == current,
        online,
        name: r.get("name")?,
        platform: r.get("platform")?,
        created_at: r.get("created_at")?,
        last_seen_at: r.get("last_seen_at")?,
        last_ip: r.get("last_ip")?,
        user_agent: r.get("user_agent")?,
        settings: device_settings_from_json(&settings),
        pin_count: r.get("pin_count")?,
        sync_cursor: r.get("sync_cursor")?,
        id,
    })
}

pub const DEVICE_SELECT: &str = "SELECT d.*, (SELECT COUNT(*) FROM device_pins p WHERE p.device_id = d.id) AS pin_count FROM devices d";

pub async fn load_device(state: &AppState, id: &str, current: &str) -> Result<Device> {
    let (id, cur) = (id.to_string(), current.to_string());
    let online = state.sessions.is_online(&id);
    state
        .db
        .read(move |c| {
            Ok(c.query_row(&format!("{DEVICE_SELECT} WHERE d.id = ?1 AND d.revoked_at IS NULL"), [&id], |r| {
                row_to_device(r, &cur, online)
            })
            .optional()?
            .ok_or_else(|| Error::not_found("device"))?)
        })
        .await
}
