//! Jellyfin Quick Connect: Jammie asks the Jellyfin server for a code, the user approves it in
//! Jellyfin (user menu → Quick Connect), and Jammie exchanges the approved request for an access
//! token. The import wizard passes that token as `JellyfinConnect.api_key`; Jammie does not
//! store it.
//!
//! The Quick Connect secret stays on the server; clients poll with an opaque handle bound to the
//! device that started the sign-in.

use std::sync::Arc;
use std::time::Duration;

use jammie_api::{QuickConnectSession, QuickConnectState, QuickConnectStatus};
use jammie_core::{Error, Result, ids, time};
use reqwest::StatusCode;
use serde::Deserialize;

use super::OauthState;

/// Jellyfin forgets Quick Connect requests after 10 minutes.
pub const CODE_TTL: Duration = Duration::from_secs(10 * 60);
const TIMEOUT: Duration = Duration::from_secs(15);
/// Same device id as the importer's client, so the token's session matches later requests.
const DEVICE_ID: &str = "jammie-import";

#[derive(Debug, Clone)]
struct Authorized {
    token: String,
    user_id: Option<String>,
    user_name: Option<String>,
}

/// A Quick Connect sign-in in progress.
#[derive(Debug)]
pub struct Session {
    device_id: String,
    base: String,
    secret: String,
    expires_at: i64,
    result: Option<Authorized>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct QcResult {
    authenticated: bool,
    secret: String,
    code: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct JfUser {
    id: String,
    name: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct AuthResult {
    access_token: String,
    user: Option<JfUser>,
}

fn auth_header() -> String {
    format!(
        "MediaBrowser Client=\"Jammie\", Device=\"Jammie Server\", DeviceId=\"{DEVICE_ID}\", Version=\"{}\"",
        env!("CARGO_PKG_VERSION")
    )
}

fn get(http: &reqwest::Client, url: String) -> reqwest::RequestBuilder {
    http.get(url).header("Authorization", auth_header()).timeout(TIMEOUT)
}

fn post(http: &reqwest::Client, url: String) -> reqwest::RequestBuilder {
    http.post(url).header("Authorization", auth_header()).timeout(TIMEOUT)
}

fn disabled() -> Error {
    Error::NotConfigured("Quick Connect is turned off on this Jellyfin server (Dashboard → General → Quick Connect)".into())
}

/// Ask the Jellyfin server at `url` for a Quick Connect code.
pub async fn start(http: &reqwest::Client, oauth: &OauthState, device_id: &str, url: &str) -> Result<QuickConnectSession> {
    let base = crate::ingest::jellyfin::normalize_url(url)?;
    let resp = get(http, format!("{base}/QuickConnect/Enabled")).send().await?;
    match resp.status() {
        s if s.is_success() => {
            let body = resp.text().await?;
            if body.trim() != "true" {
                return Err(disabled());
            }
        }
        StatusCode::NOT_FOUND => return Err(Error::invalid("this server does not offer Quick Connect (Jellyfin 10.7 or newer needed)")),
        s => return Err(Error::upstream("jellyfin", format!("Quick Connect status: HTTP {s}"))),
    }
    // Jellyfin 10.9+ uses POST; 10.7/10.8 used GET.
    let mut resp = post(http, format!("{base}/QuickConnect/Initiate")).send().await?;
    if matches!(resp.status(), StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED) {
        resp = get(http, format!("{base}/QuickConnect/Initiate")).send().await?;
    }
    match resp.status() {
        s if s.is_success() => {}
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => return Err(disabled()),
        s => return Err(Error::upstream("jellyfin", format!("Quick Connect: HTTP {s}"))),
    }
    let r: QcResult = resp.json().await.map_err(|e| Error::upstream("jellyfin", format!("Quick Connect response: {e}")))?;
    if r.secret.is_empty() || r.code.is_empty() {
        return Err(Error::upstream("jellyfin", "Quick Connect returned no code"));
    }
    let id = ids::random_token(16);
    let expires_at = time::now_ms() + CODE_TTL.as_millis() as i64;
    let session = Session { device_id: device_id.to_string(), base: base.clone(), secret: r.secret, expires_at, result: None };
    oauth.quick_connect.insert(id.clone(), Arc::new(tokio::sync::Mutex::new(session)));
    Ok(QuickConnectSession { id, code: r.code, url: base, expires_at })
}

fn status(state: QuickConnectState, a: Option<&Authorized>) -> QuickConnectStatus {
    QuickConnectStatus {
        state,
        access_token: a.map(|a| a.token.clone()),
        user_id: a.and_then(|a| a.user_id.clone()),
        user_name: a.and_then(|a| a.user_name.clone()),
    }
}

/// Check whether the code was approved; exchanges it for an access token once it is.
pub async fn poll(http: &reqwest::Client, oauth: &OauthState, device_id: &str, id: &str) -> Result<QuickConnectStatus> {
    let expired = || status(QuickConnectState::Expired, None);
    let Some(entry) = oauth.quick_connect.get(id) else { return Ok(expired()) };
    let mut s = entry.lock().await;
    if s.device_id != device_id {
        return Ok(expired());
    }
    if let Some(a) = &s.result {
        return Ok(status(QuickConnectState::Authorized, Some(a)));
    }
    if time::now_ms() > s.expires_at {
        oauth.quick_connect.invalidate(id);
        return Ok(expired());
    }
    let resp = get(http, format!("{}/QuickConnect/Connect", s.base)).query(&[("secret", s.secret.as_str())]).send().await?;
    match resp.status() {
        st if st.is_success() => {}
        // Unknown or expired request.
        StatusCode::NOT_FOUND | StatusCode::UNAUTHORIZED => {
            oauth.quick_connect.invalidate(id);
            return Ok(expired());
        }
        st => return Err(Error::upstream("jellyfin", format!("Quick Connect status: HTTP {st}"))),
    }
    let r: QcResult = resp.json().await.map_err(|e| Error::upstream("jellyfin", format!("Quick Connect response: {e}")))?;
    if !r.authenticated {
        return Ok(status(QuickConnectState::Pending, None));
    }
    let resp = post(http, format!("{}/Users/AuthenticateWithQuickConnect", s.base))
        .json(&serde_json::json!({ "Secret": s.secret }))
        .send()
        .await?;
    if !resp.status().is_success() {
        return Err(Error::upstream("jellyfin", format!("Quick Connect sign-in: HTTP {}", resp.status())));
    }
    let a: AuthResult = resp.json().await.map_err(|e| Error::upstream("jellyfin", format!("sign-in response: {e}")))?;
    if a.access_token.is_empty() {
        return Err(Error::upstream("jellyfin", "Quick Connect sign-in returned no token"));
    }
    let auth = Authorized {
        token: a.access_token,
        user_id: a.user.as_ref().map(|u| u.id.clone()).filter(|v| !v.is_empty()),
        user_name: a.user.map(|u| u.name).filter(|v| !v.is_empty()),
    };
    let out = status(QuickConnectState::Authorized, Some(&auth));
    s.result = Some(auth);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::Json;
    use axum::extract::{Query, State};
    use axum::http::HeaderMap;
    use axum::routing::{get as aget, post as apost};
    use serde_json::{Value, json};

    use super::*;

    #[derive(Clone, Default)]
    struct Mock {
        polls: Arc<AtomicUsize>,
        enabled: bool,
        legacy_get_initiate: bool,
    }

    fn device_ok(h: &HeaderMap) -> bool {
        h.get("authorization").and_then(|v| v.to_str().ok()).is_some_and(|v| v.contains("DeviceId=\"jammie-import\""))
    }

    /// Fake Jellyfin: the second status poll reports the code as approved.
    async fn jellyfin(mock: Mock) -> String {
        async fn enabled(State(m): State<Mock>) -> String {
            m.enabled.to_string()
        }
        async fn initiate_post(State(m): State<Mock>, h: HeaderMap) -> Result<Json<Value>, StatusCode> {
            if m.legacy_get_initiate {
                return Err(StatusCode::METHOD_NOT_ALLOWED);
            }
            if !device_ok(&h) {
                return Err(StatusCode::BAD_REQUEST);
            }
            Ok(Json(json!({ "Authenticated": false, "Secret": "s3cret", "Code": "123456" })))
        }
        async fn initiate_get() -> Json<Value> {
            Json(json!({ "Authenticated": false, "Secret": "old-secret", "Code": "654321" }))
        }
        async fn connect(State(m): State<Mock>, Query(q): Query<std::collections::HashMap<String, String>>) -> Result<Json<Value>, StatusCode> {
            if q.get("secret").map(String::as_str) != Some("s3cret") {
                return Err(StatusCode::NOT_FOUND);
            }
            let n = m.polls.fetch_add(1, Ordering::SeqCst);
            Ok(Json(json!({ "Authenticated": n >= 1, "Secret": "s3cret", "Code": "123456" })))
        }
        async fn auth(h: HeaderMap, Json(b): Json<Value>) -> Result<Json<Value>, StatusCode> {
            if b["Secret"] != "s3cret" || !device_ok(&h) {
                return Err(StatusCode::UNAUTHORIZED);
            }
            Ok(Json(json!({ "AccessToken": "jf-token", "User": { "Id": "u1", "Name": "marko" }, "ServerId": "x" })))
        }
        let app = axum::Router::new()
            .route("/QuickConnect/Enabled", aget(enabled))
            .route("/QuickConnect/Initiate", apost(initiate_post).get(initiate_get))
            .route("/QuickConnect/Connect", aget(connect))
            .route("/Users/AuthenticateWithQuickConnect", apost(auth))
            .with_state(mock);
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn quick_connect_flow() {
        let http = jammie_core::http::build_client("test");
        let oauth = OauthState::new();
        let base = jellyfin(Mock { enabled: true, ..Default::default() }).await;

        let sess = start(&http, &oauth, "dev1", &format!("{base}/")).await.unwrap();
        assert_eq!(sess.code, "123456");
        assert_eq!(sess.url, base, "normalised");
        assert!(sess.expires_at > time::now_ms());

        // Other devices can't see (or consume) the sign-in.
        assert_eq!(poll(&http, &oauth, "dev2", &sess.id).await.unwrap().state, QuickConnectState::Expired);
        assert_eq!(poll(&http, &oauth, "dev1", "nope").await.unwrap().state, QuickConnectState::Expired);

        let p = poll(&http, &oauth, "dev1", &sess.id).await.unwrap();
        assert_eq!((p.state, p.access_token), (QuickConnectState::Pending, None));
        let p = poll(&http, &oauth, "dev1", &sess.id).await.unwrap();
        assert_eq!(p.state, QuickConnectState::Authorized);
        assert_eq!(p.access_token.as_deref(), Some("jf-token"));
        assert_eq!(p.user_name.as_deref(), Some("marko"));
        assert_eq!(p.user_id.as_deref(), Some("u1"));
        // Repeated polls return the same result without asking Jellyfin again.
        let again = poll(&http, &oauth, "dev1", &sess.id).await.unwrap();
        assert_eq!(again, p);
    }

    #[tokio::test]
    async fn quick_connect_disabled_and_legacy_servers() {
        let http = jammie_core::http::build_client("test");
        let oauth = OauthState::new();
        let off = jellyfin(Mock::default()).await;
        assert!(matches!(start(&http, &oauth, "d", &off).await, Err(Error::NotConfigured(_))));

        let legacy = jellyfin(Mock { enabled: true, legacy_get_initiate: true, ..Default::default() }).await;
        assert_eq!(start(&http, &oauth, "d", &legacy).await.unwrap().code, "654321", "falls back to GET /QuickConnect/Initiate");

        assert!(matches!(start(&http, &oauth, "d", "ftp://x").await, Err(Error::Invalid(_))));
    }
}
