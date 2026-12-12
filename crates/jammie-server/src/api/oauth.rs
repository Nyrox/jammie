//! Account sign-in flows: Spotify and SoundCloud (OAuth Authorization Code + PKCE), the redirect
//! URIs to register with each service, and Jellyfin Quick Connect. (Last.fm's flow lives with
//! the rest of the Last.fm endpoints in `api::metadata`.)
//!
//! Callbacks are top-level browser navigations authenticated by the session cookie. They always
//! redirect back to `/settings/integrations?{service}=connected|error&reason=…`.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use jammie_api::*;
use jammie_core::{Error, time};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::api::metadata::{back_to_settings, lastfm_callback_url, origin};
use crate::auth::AuthDevice;
use crate::error::{ApiErr, ApiResult, Res};
use crate::oauth::{self, Grant, Service, reason};
use crate::settings::secret;
use crate::state::AppState;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(redirect_uris))
        .routes(routes!(spotify_auth_url))
        .routes(routes!(spotify_callback))
        .routes(routes!(spotify_disconnect))
        .routes(routes!(soundcloud_auth_url))
        .routes(routes!(soundcloud_callback))
        .routes(routes!(soundcloud_disconnect))
        .routes(routes!(quick_connect_start))
        .routes(routes!(quick_connect_poll))
}

fn callback_url(s: &AppState, headers: &HeaderMap, service: Service) -> String {
    format!("{}/api/v1/integrations/{}/callback", origin(s, headers), service.as_str())
}

#[utoipa::path(get, path = "/integrations/redirect-uris", tag = "settings", responses((status = 200, body = RedirectUris)))]
/// Redirect URIs to register in each service's developer console.
async fn redirect_uris(State(s): State<AppState>, _d: AuthDevice, headers: HeaderMap) -> ApiResult<RedirectUris> {
    Ok(Json(RedirectUris {
        spotify: callback_url(&s, &headers, Service::Spotify),
        soundcloud: callback_url(&s, &headers, Service::Soundcloud),
        lastfm: lastfm_callback_url(&s, &headers),
        from_public_url: s.cfg.public_url.as_deref().is_some_and(|u| !u.trim().is_empty()),
    }))
}

#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct OauthCallback {
    code: Option<String>,
    state: Option<String>,
    /// Set by the service when the user declined (`access_denied`) or the request was invalid.
    error: Option<String>,
}

/// Validate a callback: signed in, known `state` for this service and device, no error, a code.
fn check_callback(s: &AppState, service: Service, auth: Result<AuthDevice, ApiErr>, q: OauthCallback) -> Result<(String, std::sync::Arc<oauth::Pending>), &'static str> {
    let d = auth.map_err(|_| reason::NOT_SIGNED_IN)?;
    let pending = q.state.as_deref().and_then(|st| s.integrations.oauth.take(st, service, &d.id)).ok_or(reason::INVALID_STATE)?;
    if let Some(e) = q.error {
        tracing::info!(service = service.as_str(), error = %e, "sign-in not completed");
        return Err(if e == "access_denied" { reason::ACCESS_DENIED } else { reason::PROVIDER_ERROR });
    }
    let code = q.code.filter(|c| !c.trim().is_empty()).ok_or(reason::MISSING_CODE)?;
    Ok((code, pending))
}

/// Exchange the code, look up the account name and store the grant.
async fn finish(s: &AppState, service: Service, code: &str, p: &oauth::Pending) -> Result<(), &'static str> {
    let ep = s.integrations.oauth.endpoints();
    let http = &s.http;
    let st = s.settings.get();
    let verifier = p.verifier.as_deref().unwrap_or_default();
    let tokens = match service {
        Service::Spotify => {
            let id = st.integrations.spotify_client_id.clone().ok_or(reason::NOT_CONFIGURED)?;
            oauth::spotify::exchange(http, &ep, &id, code, &p.redirect_uri, verifier).await
        }
        Service::Soundcloud => {
            let id = st.integrations.soundcloud_client_id.clone().ok_or(reason::NOT_CONFIGURED)?;
            let sec = s.settings.secret(secret::SOUNDCLOUD_CLIENT_SECRET).ok_or(reason::NOT_CONFIGURED)?;
            oauth::soundcloud::exchange(http, &ep, &id, &sec, code, &p.redirect_uri, verifier).await
        }
        Service::Lastfm => return Err(reason::PROVIDER_ERROR),
    };
    let tokens = tokens.map_err(|e| {
        tracing::warn!(service = service.as_str(), error = %e.into_error(service), "token exchange failed");
        reason::EXCHANGE_FAILED
    })?;
    let account = match service {
        Service::Spotify => oauth::spotify::account_name(http, &ep, &tokens.access_token).await,
        _ => oauth::soundcloud::account_name(http, &ep, &tokens.access_token).await,
    }
    .map_err(|e| {
        tracing::warn!(service = service.as_str(), error = %e, "could not read the connected account");
        reason::ACCOUNT_FAILED
    })?;
    let grant = Grant::new(tokens, account, time::now_ms());
    s.settings.set_grant(service, Some(&grant)).await.map_err(|e| {
        tracing::warn!(service = service.as_str(), error = %e, "could not store the grant");
        reason::STORAGE_FAILED
    })?;
    tracing::info!(service = service.as_str(), account = %grant.account, "account connected");
    Ok(())
}

async fn callback(s: AppState, service: Service, auth: Result<AuthDevice, ApiErr>, q: OauthCallback) -> Response {
    let result = match check_callback(&s, service, auth, q) {
        Ok((code, pending)) => finish(&s, service, &code, &pending).await,
        Err(r) => Err(r),
    };
    back_to_settings(service, result)
}

// ---------------------------------------------------------------- Spotify

#[utoipa::path(get, path = "/integrations/spotify/auth-url", tag = "settings", responses((status = 200, body = AuthUrl)))]
/// Spotify consent page (Authorization Code + PKCE). Needs only the app's client id.
async fn spotify_auth_url(State(s): State<AppState>, d: AuthDevice, headers: HeaderMap) -> ApiResult<AuthUrl> {
    let id = s.settings.get().integrations.spotify_client_id.ok_or_else(|| Error::NotConfigured("Spotify client ID".into()))?;
    let redirect = callback_url(&s, &headers, Service::Spotify);
    let pkce = oauth::pkce();
    let state = s.integrations.oauth.begin(Service::Spotify, &d.id, &redirect, Some(pkce.verifier));
    let ep = s.integrations.oauth.endpoints();
    Ok(Json(AuthUrl { url: oauth::spotify::authorize_url(&ep, &id, &redirect, &state, &pkce.challenge) }))
}

#[utoipa::path(
    get,
    path = "/integrations/spotify/callback",
    tag = "settings",
    params(OauthCallback),
    responses((status = 303, description = "Back to the integration settings"))
)]
/// Spotify redirects here after the consent page.
async fn spotify_callback(State(s): State<AppState>, auth: Result<AuthDevice, ApiErr>, Query(q): Query<OauthCallback>) -> Response {
    callback(s, Service::Spotify, auth, q).await
}

#[utoipa::path(post, path = "/integrations/spotify/disconnect", tag = "settings", responses((status = 204)))]
/// Forget the connected Spotify account (client credentials still work if a secret is set).
async fn spotify_disconnect(State(s): State<AppState>, _d: AuthDevice) -> Res<StatusCode> {
    s.settings.set_grant(Service::Spotify, None).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------- SoundCloud

#[utoipa::path(get, path = "/integrations/soundcloud/auth-url", tag = "settings", responses((status = 200, body = AuthUrl)))]
/// SoundCloud consent page (OAuth 2.1 + PKCE). Needs the app's client id and secret.
async fn soundcloud_auth_url(State(s): State<AppState>, d: AuthDevice, headers: HeaderMap) -> ApiResult<AuthUrl> {
    let id = s.settings.get().integrations.soundcloud_client_id.ok_or_else(|| Error::NotConfigured("SoundCloud client ID".into()))?;
    if !s.settings.has_secret(secret::SOUNDCLOUD_CLIENT_SECRET) {
        return Err(Error::NotConfigured("SoundCloud client secret".into()).into());
    }
    let redirect = callback_url(&s, &headers, Service::Soundcloud);
    let pkce = oauth::pkce();
    let state = s.integrations.oauth.begin(Service::Soundcloud, &d.id, &redirect, Some(pkce.verifier));
    let ep = s.integrations.oauth.endpoints();
    Ok(Json(AuthUrl { url: oauth::soundcloud::authorize_url(&ep, &id, &redirect, &state, &pkce.challenge) }))
}

#[utoipa::path(
    get,
    path = "/integrations/soundcloud/callback",
    tag = "settings",
    params(OauthCallback),
    responses((status = 303, description = "Back to the integration settings"))
)]
/// SoundCloud redirects here after the consent page.
async fn soundcloud_callback(State(s): State<AppState>, auth: Result<AuthDevice, ApiErr>, Query(q): Query<OauthCallback>) -> Response {
    callback(s, Service::Soundcloud, auth, q).await
}

#[utoipa::path(post, path = "/integrations/soundcloud/disconnect", tag = "settings", responses((status = 204)))]
/// Sign out of SoundCloud (best effort) and forget the tokens.
async fn soundcloud_disconnect(State(s): State<AppState>, _d: AuthDevice) -> Res<StatusCode> {
    if let Some(g) = s.settings.grant(Service::Soundcloud) {
        oauth::soundcloud::sign_out(&s.http, &s.integrations.oauth.endpoints(), &g.access_token).await;
    }
    s.settings.set_grant(Service::Soundcloud, None).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------- Jellyfin Quick Connect

#[utoipa::path(
    post,
    path = "/integrations/jellyfin/quick-connect",
    tag = "imports",
    request_body = QuickConnectStart,
    responses((status = 200, body = QuickConnectSession))
)]
/// Ask a Jellyfin server for a Quick Connect code to approve in Jellyfin.
async fn quick_connect_start(State(s): State<AppState>, d: AuthDevice, Json(b): Json<QuickConnectStart>) -> ApiResult<QuickConnectSession> {
    Ok(Json(oauth::jellyfin::start(&s.http, &s.integrations.oauth, &d.id, &b.url).await?))
}

#[utoipa::path(
    get,
    path = "/integrations/jellyfin/quick-connect/{id}",
    tag = "imports",
    responses((status = 200, body = QuickConnectStatus))
)]
/// Poll a Quick Connect sign-in (every few seconds). Once approved, `access_token` is the
/// Jellyfin token to pass as `JellyfinConnect.api_key`.
async fn quick_connect_poll(State(s): State<AppState>, d: AuthDevice, Path(id): Path<String>) -> ApiResult<QuickConnectStatus> {
    Ok(Json(oauth::jellyfin::poll(&s.http, &s.integrations.oauth, &d.id, &id).await?))
}

#[cfg(test)]
mod tests {
    //! The sign-in flows end to end through the router, against mock Spotify / SoundCloud
    //! servers on loopback. No real service is contacted.

    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use axum::Form;
    use axum::body::Body;
    use axum::http::{Request, header};
    use axum::response::IntoResponse;
    use axum::routing::{get, post};
    use jammie_sources::SearchKinds;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use super::*;
    use crate::oauth::Endpoints;

    #[derive(Default)]
    struct Mock {
        /// The access token the APIs currently accept.
        valid: String,
        /// Answer to the next refresh: new access token + rotated refresh token, or an OAuth error.
        refresh: Option<Result<(String, Option<String>), String>>,
        /// Every form posted to a token endpoint.
        forms: Vec<HashMap<String, String>>,
        sign_outs: usize,
    }
    type Shared = Arc<Mutex<Mock>>;

    async fn token(State(m): State<Shared>, Form(f): Form<HashMap<String, String>>) -> Response {
        let mut m = m.lock().unwrap();
        m.forms.push(f.clone());
        let bad = |e: &str| (StatusCode::BAD_REQUEST, Json(json!({ "error": e, "error_description": "mock says no" }))).into_response();
        match f.get("grant_type").map(String::as_str) {
            Some("authorization_code") if f.get("code").map(String::as_str) == Some("good-code") => {
                m.valid = "access-1".into();
                Json(json!({ "access_token": "access-1", "token_type": "Bearer", "expires_in": 3600, "refresh_token": "refresh-1", "scope": "x" }))
                    .into_response()
            }
            Some("authorization_code") => bad("invalid_grant"),
            Some("refresh_token") => match m.refresh.take() {
                Some(Ok((access, rotated))) => {
                    m.valid = access.clone();
                    Json(json!({ "access_token": access, "token_type": "Bearer", "expires_in": 3600, "refresh_token": rotated })).into_response()
                }
                Some(Err(e)) => bad(&e),
                None => bad("invalid_request"),
            },
            _ => bad("unsupported_grant_type"),
        }
    }

    fn authorized(m: &Shared, h: &axum::http::HeaderMap, scheme: &str) -> bool {
        let want = format!("{scheme} {}", m.lock().unwrap().valid);
        h.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) == Some(want.as_str())
    }

    async fn spotify_me(State(m): State<Shared>, h: axum::http::HeaderMap) -> Response {
        if !authorized(&m, &h, "Bearer") {
            return (StatusCode::UNAUTHORIZED, Json(json!({ "error": { "status": 401, "message": "expired" } }))).into_response();
        }
        Json(json!({ "id": "u1", "display_name": "Marko" })).into_response()
    }

    async fn spotify_search(State(m): State<Shared>, h: axum::http::HeaderMap) -> Response {
        if !authorized(&m, &h, "Bearer") {
            return (StatusCode::UNAUTHORIZED, Json(json!({ "error": { "status": 401, "message": "expired" } }))).into_response();
        }
        let track = json!({ "type": "track", "id": "t1", "name": "Alison", "artists": [{ "name": "Slowdive" }], "album": { "id": "a1", "name": "Souvlaki", "images": [] } });
        Json(json!({ "tracks": { "items": [track] } })).into_response()
    }

    async fn soundcloud_me(State(m): State<Shared>, h: axum::http::HeaderMap) -> Response {
        if !authorized(&m, &h, "OAuth") {
            return (StatusCode::UNAUTHORIZED, Json(json!({ "code": 401 }))).into_response();
        }
        Json(json!({ "kind": "user", "id": 7, "username": "forss" })).into_response()
    }

    async fn sign_out(State(m): State<Shared>) -> StatusCode {
        m.lock().unwrap().sign_outs += 1;
        StatusCode::OK
    }

    async fn serve_mock(m: Shared) -> String {
        let app = axum::Router::new()
            .route("/api/token", post(token))
            .route("/oauth/token", post(token))
            .route("/v1/me", get(spotify_me))
            .route("/v1/search", get(spotify_search))
            .route("/me", get(soundcloud_me))
            .route("/sign-out", post(sign_out))
            .with_state(m);
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        format!("http://{addr}")
    }

    struct Harness {
        s: AppState,
        app: axum::Router,
        /// Session token of the browser doing the sign-in.
        token: String,
        mock: Shared,
        _dir: tempfile::TempDir,
    }

    async fn harness() -> Harness {
        let dir = tempfile::tempdir().unwrap();
        let s = crate::app::build_state(crate::api::metadata::tests::config(dir.path())).await.expect("state");
        let mock = Shared::default();
        let base = serve_mock(mock.clone()).await;
        s.integrations.oauth.set_endpoints(Endpoints {
            spotify_accounts: base.clone(),
            spotify_api: format!("{base}/v1"),
            soundcloud_secure: base.clone(),
            soundcloud_api: base,
        });
        s.settings.update(|_| {}).await.unwrap(); // rebuild clients with the mock endpoints
        let (token, _) = crate::auth::create_device(&s, Some("browser".into()), None, None, None).await.unwrap();
        Harness { app: crate::api::router(s.clone()), s, token, mock, _dir: dir }
    }

    impl Harness {
        async fn call(&self, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
            let mut req = Request::builder().method(method).uri(format!("/api/v1{path}")).header(header::AUTHORIZATION, format!("Bearer {}", self.token));
            let body = match body {
                Some(v) => {
                    req = req.header(header::CONTENT_TYPE, "application/json");
                    Body::from(v.to_string())
                }
                None => Body::empty(),
            };
            let res = self.app.clone().oneshot(req.body(body).unwrap()).await.unwrap();
            let status = res.status();
            let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
            (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
        }

        /// Start a sign-in; returns the consent URL's query.
        async fn auth_url(&self, service: &str) -> HashMap<String, String> {
            let (st, v) = self.call("GET", &format!("/integrations/{service}/auth-url"), None).await;
            assert_eq!(st, StatusCode::OK, "{v}");
            url::Url::parse(v["url"].as_str().unwrap()).unwrap().query_pairs().into_owned().collect()
        }

        /// The browser coming back from the service (top-level GET with the session cookie);
        /// returns where we send it next.
        async fn callback(&self, service: &str, query: &str, session: Option<&str>) -> String {
            let mut req = Request::builder().uri(format!("/api/v1/integrations/{service}/callback?{query}"));
            if let Some(t) = session {
                req = req.header(header::COOKIE, format!("{}={t}", crate::auth::COOKIE_NAME));
            }
            let res = self.app.clone().oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
            assert_eq!(res.status(), StatusCode::SEE_OTHER);
            res.headers()[header::LOCATION].to_str().unwrap().to_string()
        }

        async fn connect(&self, service: &str) -> HashMap<String, String> {
            let q = self.auth_url(service).await;
            let loc = self.callback(service, &format!("code=good-code&state={}", q["state"]), Some(&self.token)).await;
            assert_eq!(loc, format!("/settings/integrations?{service}=connected"));
            q
        }

        async fn account(&self, service: &str) -> Value {
            let (_, v) = self.call("GET", "/settings", None).await;
            v["integrations"][service]["account"].clone()
        }
    }

    #[tokio::test]
    async fn spotify_connect_refresh_and_disconnect() {
        let h = harness().await;
        let (st, _) = h.call("GET", "/integrations/spotify/auth-url", None).await;
        assert_eq!(st, StatusCode::PRECONDITION_FAILED, "needs a client id");
        let (st, _) = h.call("PATCH", "/settings", Some(json!({ "spotify_client_id": "my-app" }))).await;
        assert_eq!(st, StatusCode::OK);

        let (_, uris) = h.call("GET", "/integrations/redirect-uris", None).await;
        let redirect = "https://music.example.org/api/v1/integrations/spotify/callback";
        assert_eq!(uris["spotify"], redirect);
        assert_eq!(uris["soundcloud"], "https://music.example.org/api/v1/integrations/soundcloud/callback");
        assert_eq!(uris["lastfm"], "https://music.example.org/api/v1/integrations/lastfm/callback");
        assert_eq!(uris["from_public_url"], true);

        let q = h.auth_url("spotify").await;
        assert_eq!((q["client_id"].as_str(), q["redirect_uri"].as_str()), ("my-app", redirect));

        // Forged state; another device; a state burned by a failed attempt.
        let cb = |state: &str| format!("code=good-code&state={state}");
        assert_eq!(h.callback("spotify", &cb("forged"), Some(&h.token)).await, "/settings/integrations?spotify=error&reason=invalid_state");
        let (other, _) = crate::auth::create_device(&h.s, Some("other".into()), None, None, None).await.unwrap();
        assert_eq!(h.callback("spotify", &cb(&q["state"]), Some(&other)).await, "/settings/integrations?spotify=error&reason=invalid_state");
        assert_eq!(h.callback("spotify", &cb(&q["state"]), Some(&h.token)).await, "/settings/integrations?spotify=error&reason=invalid_state");
        // Not signed in: still a redirect (the page explains), not a JSON 401.
        let q = h.auth_url("spotify").await;
        assert_eq!(h.callback("spotify", &cb(&q["state"]), None).await, "/settings/integrations?spotify=error&reason=not_signed_in");
        // Declined on the consent page.
        let q = h.auth_url("spotify").await;
        assert_eq!(
            h.callback("spotify", &format!("error=access_denied&state={}", q["state"]), Some(&h.token)).await,
            "/settings/integrations?spotify=error&reason=access_denied"
        );
        // A code the token endpoint rejects.
        let q = h.auth_url("spotify").await;
        assert_eq!(
            h.callback("spotify", &format!("code=bad-code&state={}", q["state"]), Some(&h.token)).await,
            "/settings/integrations?spotify=error&reason=exchange_failed"
        );
        assert!(h.account("spotify").await.is_null());

        let v0 = h.s.settings.version();
        let q = h.connect("spotify").await;
        assert!(h.s.settings.version() > v0, "connecting rebuilds the provider clients");
        // PKCE: the verifier sent server-to-server matches the challenge sent through the browser.
        let form = h.mock.lock().unwrap().forms.last().cloned().unwrap();
        assert_eq!(crate::oauth::pkce_challenge(&form["code_verifier"]), q["code_challenge"]);
        assert_eq!((form["client_id"].as_str(), form["redirect_uri"].as_str()), ("my-app", redirect));
        assert!(!form.contains_key("client_secret"), "public client: no secret needed");

        // Settings show the account, never the tokens.
        let (_, settings) = h.call("GET", "/settings", None).await;
        let acct = &settings["integrations"]["spotify"]["account"];
        assert_eq!(acct["name"], "Marko");
        assert!(acct["expires_at"].as_i64().unwrap() > time::now_ms() + 3_000_000);
        let text = settings.to_string();
        assert!(!text.contains("access-1") && !text.contains("refresh-1"), "{text}");

        // Catalog requests use the user's token: no client secret configured.
        let integ = h.s.integrations.get(&h.s.settings);
        let search = |q: &'static str| {
            let integ = integ.clone();
            async move { integ.sources.search(RemoteProvider::Spotify, q, SearchKinds::TRACKS, 5).await }
        };
        assert_eq!(search("first").await.unwrap().tracks[0].title, "Alison");

        // An expired access token is refreshed first and stored without rebuilding the clients.
        let mut g = h.s.settings.grant(Service::Spotify).unwrap();
        let stale = Grant { connected_at: 1, access_token: "stale".into(), ..g.clone() };
        assert!(!h.s.settings.store_refreshed_grant(Service::Spotify, &stale).await.unwrap(), "refresh of an older connection is dropped");
        g.expires_at = Some(time::now_ms() - 1);
        assert!(h.s.settings.store_refreshed_grant(Service::Spotify, &g).await.unwrap());
        h.mock.lock().unwrap().refresh = Some(Ok(("access-2".into(), None)));
        let v1 = h.s.settings.version();
        search("second").await.unwrap();
        let g = h.s.settings.grant(Service::Spotify).unwrap();
        assert_eq!((g.access_token.as_str(), g.refresh_token.as_deref()), ("access-2", Some("refresh-1")));
        assert_eq!(h.s.settings.version(), v1, "a refresh does not rebuild the clients");
        assert!(Arc::ptr_eq(&integ, &h.s.integrations.get(&h.s.settings)));
        let form = h.mock.lock().unwrap().forms.last().cloned().unwrap();
        assert_eq!((form["grant_type"].as_str(), form["refresh_token"].as_str()), ("refresh_token", "refresh-1"));

        // A token rejected before its expiry (401) is refreshed once; a rotated refresh token is kept.
        {
            let mut m = h.mock.lock().unwrap();
            m.valid = "access-3".into();
            m.refresh = Some(Ok(("access-3".into(), Some("refresh-2".into()))));
        }
        search("third").await.unwrap();
        let g = h.s.settings.grant(Service::Spotify).unwrap();
        assert_eq!((g.access_token.as_str(), g.refresh_token.as_deref()), ("access-3", Some("refresh-2")));

        // The Test button names the account.
        let (_, t) = h.call("POST", "/integrations/spotify/test", None).await;
        assert_eq!(t["ok"], true, "{t}");
        assert!(t["message"].as_str().unwrap().contains("Marko"), "{t}");

        // Access revoked at spotify.com: the refresh fails with invalid_grant and the account
        // is disconnected.
        {
            let mut m = h.mock.lock().unwrap();
            m.valid = "nothing".into();
            m.refresh = Some(Err("invalid_grant".into()));
        }
        assert!(matches!(search("fourth").await, Err(Error::Unauthorized(_))));
        assert!(h.s.settings.grant(Service::Spotify).is_none());
        assert!(h.account("spotify").await.is_null());

        // Reconnect, then disconnect.
        h.connect("spotify").await;
        assert_eq!(h.account("spotify").await["name"], "Marko");
        let (st, _) = h.call("POST", "/integrations/spotify/disconnect", None).await;
        assert_eq!(st, StatusCode::NO_CONTENT);
        assert!(h.account("spotify").await.is_null());
        assert!(!h.s.integrations.get(&h.s.settings).sources.is_configured(RemoteProvider::Spotify));

        // A different client id orphans the tokens.
        h.connect("spotify").await;
        let (_, s) = h.call("PATCH", "/settings", Some(json!({ "spotify_client_id": "another-app" }))).await;
        assert!(s["integrations"]["spotify"]["account"].is_null());
    }

    #[tokio::test]
    async fn soundcloud_connect_and_disconnect() {
        let h = harness().await;
        h.call("PATCH", "/settings", Some(json!({ "soundcloud_client_id": "sc-app" }))).await;
        let (st, _) = h.call("GET", "/integrations/soundcloud/auth-url", None).await;
        assert_eq!(st, StatusCode::PRECONDITION_FAILED, "needs the client secret too");
        let (_, s) = h.call("PATCH", "/settings", Some(json!({ "soundcloud_client_secret": "sc-secret" }))).await;
        assert_eq!(s["integrations"]["soundcloud"]["client_secret_set"], true);
        assert!(!s.to_string().contains("sc-secret"));

        let q = h.connect("soundcloud").await;
        assert!(!q.contains_key("client_secret"), "the secret never goes through the browser");
        let form = h.mock.lock().unwrap().forms.last().cloned().unwrap();
        assert_eq!(form["client_secret"], "sc-secret");
        assert_eq!(crate::oauth::pkce_challenge(&form["code_verifier"]), q["code_challenge"]);
        assert_eq!(form["redirect_uri"], "https://music.example.org/api/v1/integrations/soundcloud/callback");
        assert_eq!(h.account("soundcloud").await["name"], "forss");

        let integ = h.s.integrations.get(&h.s.settings);
        assert!(integ.sources.soundcloud().uses_user_account());
        let (_, t) = h.call("POST", "/integrations/soundcloud/test", None).await;
        assert_eq!(t["ok"], true, "{t}");
        assert!(t["message"].as_str().unwrap().contains("forss"));

        let (st, _) = h.call("POST", "/integrations/soundcloud/disconnect", None).await;
        assert_eq!(st, StatusCode::NO_CONTENT);
        assert_eq!(h.mock.lock().unwrap().sign_outs, 1, "signed out on SoundCloud's side");
        assert!(h.account("soundcloud").await.is_null());
        assert!(!h.s.integrations.get(&h.s.settings).sources.soundcloud().uses_user_account());
    }

    #[tokio::test]
    async fn lastfm_callback_needs_a_valid_state() {
        let h = harness().await;
        h.call("PATCH", "/settings", Some(json!({ "lastfm_api_key": "KEY", "lastfm_api_secret": "SECRET" }))).await;
        let (st, v) = h.call("GET", "/integrations/lastfm/auth-url", None).await;
        assert_eq!(st, StatusCode::OK, "{v}");
        let q: HashMap<String, String> = url::Url::parse(v["url"].as_str().unwrap()).unwrap().query_pairs().into_owned().collect();
        let cb = url::Url::parse(&q["cb"]).unwrap();
        assert_eq!(cb.path(), "/api/v1/integrations/lastfm/callback");
        let state = cb.query_pairs().find(|(k, _)| k == "state").map(|(_, v)| v.into_owned()).expect("state in the callback URL");

        let fail = |r: &str| format!("/settings/integrations?lastfm=error&reason={r}");
        assert_eq!(h.callback("lastfm", "token=t", Some(&h.token)).await, fail("invalid_state"));
        assert_eq!(h.callback("lastfm", &format!("state={state}&token=t"), None).await, fail("not_signed_in"));
        assert_eq!(h.callback("lastfm", &format!("state={state}"), Some(&h.token)).await, fail("missing_code"));
        assert_eq!(h.callback("lastfm", &format!("state={state}&token=t"), Some(&h.token)).await, fail("invalid_state"), "single use");
    }

    #[tokio::test]
    async fn quick_connect_routes() {
        let h = harness().await;
        let (st, _) = h.call("POST", "/integrations/jellyfin/quick-connect", Some(json!({ "url": "" }))).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let (st, v) = h.call("GET", "/integrations/jellyfin/quick-connect/unknown", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(v["state"], "expired");
    }
}
