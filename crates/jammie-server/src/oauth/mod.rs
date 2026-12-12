//! Sign-in flows for external services: OAuth 2 Authorization Code + PKCE
//! (Spotify), Last.fm web auth, and Jellyfin Quick Connect.
//!
//! * `state` values are random, single-use, bound to the device that started the flow and held
//!   in memory for [`STATE_TTL`]. PKCE verifiers never leave the server.
//! * Tokens live only in the settings secret store ([`Grant`]); clients only see the account
//!   name and expiry.
//! * Access tokens are refreshed on demand by [`StoredToken`] under a per-service lock (refresh
//!   tokens may rotate, so two concurrent refreshes would race). Refreshed tokens are persisted
//!   without rebuilding the provider clients: those ask the [`TokenSource`] on every request.

pub mod jellyfin;
pub mod spotify;

use std::sync::Arc;
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;
use base64::Engine as _;
use jammie_core::{Error, Result, ids, time};
use jammie_sources::sources::TokenSource;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::settings::{SettingsStore, secret};

/// How long a started sign-in may take.
pub const STATE_TTL: Duration = Duration::from_secs(10 * 60);
/// Refresh access tokens this long before they expire.
const REFRESH_MARGIN_MS: i64 = 60 * time::SECOND;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Service {
    Spotify,
    Lastfm,
}

impl Service {
    pub fn as_str(self) -> &'static str {
        match self {
            Service::Spotify => "spotify",
            Service::Lastfm => "lastfm",
        }
    }

    /// Display name.
    pub fn label(self) -> &'static str {
        match self {
            Service::Spotify => "Spotify",
            Service::Lastfm => "Last.fm",
        }
    }

    /// Secret holding the service's [`Grant`] (Last.fm keeps a session key instead).
    pub fn grant_secret(self) -> Option<&'static str> {
        match self {
            Service::Spotify => Some(secret::SPOTIFY_GRANT),
            Service::Lastfm => None,
        }
    }
}

/// Tokens of a connected account, stored as JSON in the secret store.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Grant {
    pub access_token: String,
    pub refresh_token: Option<String>,
    /// Access token expiry (unix ms); `None` = not reported.
    pub expires_at: Option<i64>,
    pub scope: Option<String>,
    /// Display name of the account.
    pub account: String,
    pub connected_at: i64,
}

impl Grant {
    pub fn new(t: TokenResponse, account: String, now: i64) -> Grant {
        Grant {
            access_token: t.access_token,
            refresh_token: t.refresh_token.filter(|r| !r.is_empty()),
            expires_at: t.expires_in.map(|s| now + s * time::SECOND),
            scope: t.scope,
            account,
            connected_at: now,
        }
    }

    /// Expired, or about to.
    pub fn needs_refresh(&self, now: i64) -> bool {
        self.expires_at.is_some_and(|e| e - REFRESH_MARGIN_MS <= now)
    }

    /// Take a refresh response. The refresh token is kept when the server didn't rotate it.
    pub fn refreshed(mut self, t: TokenResponse, now: i64) -> Grant {
        self.access_token = t.access_token;
        if let Some(r) = t.refresh_token.filter(|r| !r.is_empty()) {
            self.refresh_token = Some(r);
        }
        self.expires_at = t.expires_in.map(|s| now + s * time::SECOND);
        if t.scope.is_some() {
            self.scope = t.scope;
        }
        self
    }
}

/// Token endpoint response (RFC 6749 §5.1).
#[derive(Debug, Clone, Deserialize)]
pub struct TokenResponse {
    pub access_token: String,
    #[serde(default)]
    pub expires_in: Option<i64>,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
}

/// A failed token request.
#[derive(Debug)]
pub enum TokenError {
    /// The authorization server answered with an OAuth error (`invalid_grant`, …).
    Rejected { error: String, description: Option<String> },
    Other(Error),
}

impl TokenError {
    pub fn into_error(self, service: Service) -> Error {
        match self {
            TokenError::Rejected { error, description } => {
                let detail = description.map(|d| format!(": {d}")).unwrap_or_default();
                Error::Unauthorized(format!("{} rejected the request ({error}{detail})", service.label()))
            }
            TokenError::Other(e) => e,
        }
    }
}

impl From<reqwest::Error> for TokenError {
    fn from(e: reqwest::Error) -> Self {
        TokenError::Other(Error::Http(e))
    }
}

/// POST a form to a token endpoint (no retries: authorization codes are single-use and refresh
/// tokens may rotate).
pub async fn token_request(http: &reqwest::Client, service: Service, url: &str, form: &[(&str, &str)]) -> Result<TokenResponse, TokenError> {
    let resp = http.post(url).header("Accept", "application/json").form(form).timeout(Duration::from_secs(20)).send().await?;
    let status = resp.status();
    let body = resp.text().await?;
    if status.is_success() {
        return serde_json::from_str::<TokenResponse>(&body)
            .map_err(|e| TokenError::Other(Error::upstream(service.as_str(), format!("unexpected token response: {e}"))));
    }
    #[derive(Deserialize)]
    struct OauthErr {
        error: String,
        #[serde(default)]
        error_description: Option<String>,
    }
    match serde_json::from_str::<OauthErr>(&body) {
        Ok(e) => Err(TokenError::Rejected { error: e.error, description: e.error_description }),
        Err(_) => {
            let snippet: String = body.chars().take(200).collect();
            Err(TokenError::Other(Error::upstream(service.as_str(), format!("token endpoint returned HTTP {status}: {snippet}"))))
        }
    }
}

/// A PKCE pair (RFC 7636, `S256`).
pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
}

fn b64url(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// `BASE64URL(SHA256(verifier))`.
pub fn pkce_challenge(verifier: &str) -> String {
    b64url(&Sha256::digest(verifier.as_bytes()))
}

/// New PKCE pair: a 43-character verifier from 32 bytes of OS randomness.
pub fn pkce() -> Pkce {
    let bytes = hex::decode(ids::random_token(32)).expect("random_token is hex");
    let verifier = b64url(&bytes);
    let challenge = pkce_challenge(&verifier);
    Pkce { verifier, challenge }
}

/// A sign-in in progress.
#[derive(Debug, Clone)]
pub struct Pending {
    pub service: Service,
    pub device_id: String,
    pub verifier: Option<String>,
    /// Exactly the `redirect_uri` sent with the authorization request.
    pub redirect_uri: String,
    /// Origin to send the browser back to when the callback arrives on another one.
    pub return_to: Option<String>,
    /// The callback arrives on a loopback address the device's session cookie doesn't reach
    /// (see [`OauthState::begin_loopback`]): the single-use `state` alone identifies the flow.
    pub cookieless: bool,
    expires: Instant,
}

/// Why a callback was rejected (the `reason` in the redirect back to the settings page).
pub mod reason {
    pub const NOT_SIGNED_IN: &str = "not_signed_in";
    pub const INVALID_STATE: &str = "invalid_state";
    pub const ACCESS_DENIED: &str = "access_denied";
    pub const PROVIDER_ERROR: &str = "provider_error";
    pub const MISSING_CODE: &str = "missing_code";
    pub const NOT_CONFIGURED: &str = "not_configured";
    pub const EXCHANGE_FAILED: &str = "exchange_failed";
    pub const ACCOUNT_FAILED: &str = "account_failed";
    pub const STORAGE_FAILED: &str = "storage_failed";
}

/// Service endpoints (overridable for mock servers in tests).
#[derive(Debug, Clone)]
pub struct Endpoints {
    /// `https://accounts.spotify.com`
    pub spotify_accounts: String,
    /// `https://api.spotify.com/v1`
    pub spotify_api: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Endpoints {
            spotify_accounts: jammie_sources::spotify::ACCOUNTS.into(),
            spotify_api: jammie_sources::spotify::API.into(),
        }
    }
}

impl Endpoints {
    /// Overrides for the provider clients (`None` where the real service is used).
    pub fn api_bases(&self) -> jammie_sources::sources::ApiBases {
        let d = Endpoints::default();
        let differ = |a: &str, b: &str| (a != b).then(|| a.to_string());
        jammie_sources::sources::ApiBases {
            spotify_api: differ(&self.spotify_api, &d.spotify_api),
            spotify_accounts: differ(&self.spotify_accounts, &d.spotify_accounts),
        }
    }
}

/// In-memory sign-in state shared by the API handlers and the token sources (lives in
/// [`crate::integrations::IntegrationsHandle`], so it survives client rebuilds).
#[derive(Clone)]
pub struct OauthState {
    pending: moka::sync::Cache<String, Arc<Pending>>,
    state_ttl: Duration,
    pub(crate) quick_connect: moka::sync::Cache<String, Arc<tokio::sync::Mutex<jellyfin::Session>>>,
    spotify_lock: Arc<tokio::sync::Mutex<()>>,
    endpoints: Arc<ArcSwap<Endpoints>>,
}

impl Default for OauthState {
    fn default() -> Self {
        Self::new()
    }
}

impl OauthState {
    pub fn new() -> Self {
        OauthState {
            pending: moka::sync::Cache::builder().max_capacity(1_000).time_to_live(STATE_TTL).build(),
            state_ttl: STATE_TTL,
            quick_connect: moka::sync::Cache::builder().max_capacity(100).time_to_live(jellyfin::CODE_TTL).build(),
            spotify_lock: Arc::default(),
            endpoints: Arc::new(ArcSwap::from_pointee(Endpoints::default())),
        }
    }

    pub fn endpoints(&self) -> Arc<Endpoints> {
        self.endpoints.load_full()
    }

    /// Point the flows and provider clients at mock servers. Callers must bump the settings
    /// version afterwards so the clients are rebuilt.
    #[cfg(test)]
    pub fn set_endpoints(&self, e: Endpoints) {
        self.endpoints.store(Arc::new(e));
    }

    fn lock(&self, _service: Service) -> &tokio::sync::Mutex<()> {
        &self.spotify_lock
    }

    /// Remember a new sign-in; returns the `state` to send along.
    pub fn begin(&self, service: Service, device_id: &str, redirect_uri: &str, verifier: Option<String>) -> String {
        let state = ids::random_token(24);
        let expires = Instant::now() + self.state_ttl;
        let p = Pending {
            service,
            device_id: device_id.to_string(),
            verifier,
            redirect_uri: redirect_uri.to_string(),
            return_to: None,
            cookieless: false,
            expires,
        };
        self.pending.insert(state.clone(), Arc::new(p));
        state
    }

    /// Like [`begin`](Self::begin) for a callback on `http://127.0.0.1` while the device uses
    /// Jammie as `http://localhost` (Spotify refuses `localhost` redirect URIs). Browsers keep
    /// cookies per host, so the callback arrives without the session: [`take_cookieless`]
    /// accepts it on the strength of the random, single-use, short-lived `state`, and the
    /// browser is then sent back to `return_to`.
    ///
    /// [`take_cookieless`]: Self::take_cookieless
    pub fn begin_loopback(&self, service: Service, device_id: &str, redirect_uri: &str, verifier: Option<String>, return_to: &str) -> String {
        let state = ids::random_token(24);
        let p = Pending {
            service,
            device_id: device_id.to_string(),
            verifier,
            redirect_uri: redirect_uri.to_string(),
            return_to: Some(return_to.trim_end_matches('/').to_string()),
            cookieless: true,
            expires: Instant::now() + self.state_ttl,
        };
        self.pending.insert(state.clone(), Arc::new(p));
        state
    }

    /// Consume a `state` started with [`begin_loopback`](Self::begin_loopback), for a callback
    /// without a session. Single use either way.
    pub fn take_cookieless(&self, state: &str, service: Service) -> Option<Arc<Pending>> {
        if state.is_empty() || state.len() > 128 {
            return None;
        }
        let p = self.pending.remove(state)?;
        (p.service == service && p.cookieless && Instant::now() < p.expires).then_some(p)
    }

    /// Consume a `state`: it must exist (not expired), belong to `service` and to the device
    /// completing the flow. Single use either way.
    pub fn take(&self, state: &str, service: Service, device_id: &str) -> Option<Arc<Pending>> {
        if state.is_empty() || state.len() > 128 {
            return None;
        }
        // `remove` is atomic (a state can't be used twice concurrently) but may still return an
        // entry the cache hasn't evicted yet, hence the explicit expiry check.
        let p = self.pending.remove(state)?;
        (p.service == service && (p.device_id == device_id || p.cookieless) && Instant::now() < p.expires).then_some(p)
    }
}

/// Access token of a connected account, refreshed on demand. Handed to the provider clients.
pub struct StoredToken {
    service: Service,
    settings: SettingsStore,
    http: reqwest::Client,
    oauth: OauthState,
}

impl StoredToken {
    pub fn new(service: Service, settings: SettingsStore, http: reqwest::Client, oauth: OauthState) -> Self {
        StoredToken { service, settings, http, oauth }
    }

    async fn token(&self, force: bool) -> Result<Option<String>> {
        let Some(seen) = self.settings.grant(self.service) else { return Ok(None) };
        if !force && !seen.needs_refresh(time::now_ms()) {
            return Ok(Some(seen.access_token));
        }
        let _guard = self.oauth.lock(self.service).lock().await;
        // Another request may have refreshed (or the user disconnected) while we waited.
        let Some(current) = self.settings.grant(self.service) else { return Ok(None) };
        let now = time::now_ms();
        if !current.needs_refresh(now) && (!force || current.access_token != seen.access_token) {
            return Ok(Some(current.access_token));
        }
        let g = refresh_grant(&self.settings, &self.http, &self.oauth.endpoints(), self.service, current).await?;
        Ok(Some(g.access_token))
    }
}

#[async_trait::async_trait]
impl TokenSource for StoredToken {
    fn is_connected(&self) -> bool {
        self.service.grant_secret().is_some_and(|n| self.settings.has_secret(n))
    }

    async fn access_token(&self) -> Result<Option<String>> {
        self.token(false).await
    }

    async fn refresh(&self) -> Result<Option<String>> {
        self.token(true).await
    }
}

/// Exchange the refresh token and persist the result. A refresh token the service no longer
/// accepts (`invalid_grant`: access revoked, or expired) disconnects the account.
pub async fn refresh_grant(settings: &SettingsStore, http: &reqwest::Client, ep: &Endpoints, service: Service, grant: Grant) -> Result<Grant> {
    let label = service.label();
    let Some(rt) = grant.refresh_token.clone() else {
        settings.remove_grant_if(service, grant.connected_at).await?;
        return Err(Error::Unauthorized(format!("the {label} session expired; connect the account again")));
    };
    let st = settings.get();
    let res = match service {
        Service::Spotify => {
            let id = st.integrations.spotify_client_id.clone().ok_or_else(|| Error::NotConfigured("Spotify client ID".into()))?;
            spotify::refresh(http, ep, &id, &rt).await
        }
        Service::Lastfm => return Err(Error::invalid("Last.fm sessions do not expire")),
    };
    match res {
        Ok(t) => {
            let g = grant.refreshed(t, time::now_ms());
            if !settings.store_refreshed_grant(service, &g).await? {
                return Err(Error::Unauthorized(format!("the {label} account was disconnected")));
            }
            tracing::debug!(service = service.as_str(), "access token refreshed");
            Ok(g)
        }
        Err(TokenError::Rejected { error, description }) if error == "invalid_grant" => {
            tracing::warn!(service = service.as_str(), ?description, "refresh token rejected; disconnecting the account");
            settings.remove_grant_if(service, grant.connected_at).await?;
            Err(Error::Unauthorized(format!("{label} access was revoked or has expired; connect the account again")))
        }
        Err(e) => Err(e.into_error(service)),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn pkce_matches_rfc7636_example() {
        // RFC 7636, appendix B.
        assert_eq!(pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        let p = pkce();
        assert_eq!(p.verifier.len(), 43);
        assert!(p.verifier.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
        assert_eq!(p.challenge, pkce_challenge(&p.verifier));
        assert_ne!(pkce().verifier, p.verifier);
    }

    #[test]
    fn state_is_single_use_and_bound_to_service_and_device() {
        let o = OauthState::new();
        let s1 = o.begin(Service::Spotify, "dev1", "https://x/cb", Some("v".into()));
        assert_eq!(s1.len(), 48);
        assert!(o.take(&s1, Service::Spotify, "dev2").is_none(), "other device");
        assert!(o.take(&s1, Service::Spotify, "dev1").is_none(), "burned by the failed attempt");

        let s2 = o.begin(Service::Spotify, "dev1", "https://x/cb", Some("v".into()));
        assert!(o.take(&s2, Service::Lastfm, "dev1").is_none(), "other service");

        let s3 = o.begin(Service::Spotify, "dev1", "https://x/cb", Some("verifier".into()));
        let p = o.take(&s3, Service::Spotify, "dev1").expect("valid");
        assert_eq!(p.verifier.as_deref(), Some("verifier"));
        assert_eq!(p.redirect_uri, "https://x/cb");
        assert!(o.take(&s3, Service::Spotify, "dev1").is_none(), "single use");
        assert!(o.take("", Service::Spotify, "dev1").is_none());
        assert!(o.take("unknown", Service::Spotify, "dev1").is_none());
    }

    #[test]
    fn state_expires() {
        let o = OauthState { state_ttl: Duration::from_millis(30), ..OauthState::new() };
        let s = o.begin(Service::Spotify, "d", "u", None);
        std::thread::sleep(Duration::from_millis(80));
        assert!(o.take(&s, Service::Spotify, "d").is_none());
    }

    #[test]
    fn grant_refresh_bookkeeping() {
        let t = |access: &str, refresh: Option<&str>, exp: Option<i64>| TokenResponse {
            access_token: access.into(),
            expires_in: exp,
            refresh_token: refresh.map(str::to_string),
            scope: None,
        };
        let g = Grant::new(t("a1", Some("r1"), Some(3600)), "Marko".into(), 1_000);
        assert_eq!(g.expires_at, Some(1_000 + 3_600_000));
        assert!(!g.needs_refresh(1_000));
        assert!(g.needs_refresh(1_000 + 3_600_000 - 59_000), "inside the margin");
        let g2 = g.clone().refreshed(t("a2", None, Some(60)), 5_000);
        assert_eq!((g2.access_token.as_str(), g2.refresh_token.as_deref()), ("a2", Some("r1")), "kept when not rotated");
        let g3 = g2.refreshed(t("a3", Some("r2"), None), 6_000);
        assert_eq!(g3.refresh_token.as_deref(), Some("r2"), "rotated");
        assert_eq!(g3.expires_at, None);
        assert!(!g3.needs_refresh(i64::MAX - 1_000_000));
        assert_eq!(g3.account, "Marko");
    }
}
