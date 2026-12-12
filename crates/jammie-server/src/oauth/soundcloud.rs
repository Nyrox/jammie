//! SoundCloud OAuth 2.1: Authorization Code + PKCE with the operator's own app (client id and
//! secret from soundcloud.com/you/apps). Access tokens are short-lived and refreshed with the
//! refresh token; the connected account then uses the official API.

use std::time::Duration;

use jammie_core::{Error, Result};
use serde_json::Value;

use super::{Endpoints, Service, TokenError, TokenResponse, token_request};

/// Authorization server.
pub const SECURE: &str = "https://secure.soundcloud.com";

/// Consent page URL.
pub fn authorize_url(ep: &Endpoints, client_id: &str, redirect_uri: &str, state: &str, challenge: &str) -> String {
    let mut u = url::Url::parse(&format!("{}/authorize", ep.soundcloud_secure)).expect("valid SoundCloud URL");
    u.query_pairs_mut()
        .append_pair("client_id", client_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("response_type", "code")
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", state);
    u.to_string()
}

fn token_url(ep: &Endpoints) -> String {
    format!("{}/oauth/token", ep.soundcloud_secure)
}

/// Exchange the authorization code (confidential client: secret + PKCE verifier).
pub async fn exchange(
    http: &reqwest::Client,
    ep: &Endpoints,
    client_id: &str,
    client_secret: &str,
    code: &str,
    redirect_uri: &str,
    verifier: &str,
) -> Result<TokenResponse, TokenError> {
    token_request(
        http,
        Service::Soundcloud,
        &token_url(ep),
        &[
            ("grant_type", "authorization_code"),
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("redirect_uri", redirect_uri),
            ("code_verifier", verifier),
            ("code", code),
        ],
    )
    .await
}

pub async fn refresh(http: &reqwest::Client, ep: &Endpoints, client_id: &str, client_secret: &str, refresh_token: &str) -> Result<TokenResponse, TokenError> {
    token_request(
        http,
        Service::Soundcloud,
        &token_url(ep),
        &[
            ("grant_type", "refresh_token"),
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("refresh_token", refresh_token),
        ],
    )
    .await
}

/// Username of the token's account (`GET /me`).
pub async fn account_name(http: &reqwest::Client, ep: &Endpoints, access_token: &str) -> Result<String> {
    let resp = http
        .get(format!("{}/me", ep.soundcloud_api))
        .header("Authorization", format!("OAuth {access_token}"))
        .header("Accept", "application/json; charset=utf-8")
        .timeout(Duration::from_secs(20))
        .send()
        .await?;
    if !resp.status().is_success() {
        return Err(Error::upstream("soundcloud", format!("/me returned HTTP {}", resp.status())));
    }
    let v: Value = resp.json().await?;
    ["username", "full_name", "permalink"]
        .iter()
        .find_map(|k| v.get(*k).and_then(Value::as_str).filter(|s| !s.is_empty()))
        .map(str::to_string)
        .ok_or_else(|| Error::upstream("soundcloud", "/me without a username"))
}

/// Invalidate the session on SoundCloud's side (best effort, on disconnect).
pub async fn sign_out(http: &reqwest::Client, ep: &Endpoints, access_token: &str) {
    let res = http
        .post(format!("{}/sign-out", ep.soundcloud_secure))
        .json(&serde_json::json!({ "access_token": access_token }))
        .timeout(Duration::from_secs(10))
        .send()
        .await;
    if let Err(e) = res {
        tracing::debug!(error = %e, "soundcloud sign-out failed (ignored)");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authorize_url_carries_pkce_and_state() {
        let u = url::Url::parse(&authorize_url(&Endpoints::default(), "cid", "http://127.0.0.1:4533/api/v1/integrations/soundcloud/callback", "st", "ch")).unwrap();
        assert_eq!(u.host_str(), Some("secure.soundcloud.com"));
        let q: std::collections::HashMap<String, String> = u.query_pairs().into_owned().collect();
        assert_eq!(q["response_type"], "code");
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["code_challenge"], "ch");
        assert_eq!(q["state"], "st");
        assert_eq!(q["redirect_uri"], "http://127.0.0.1:4533/api/v1/integrations/soundcloud/callback");
        assert!(!q.contains_key("client_secret"), "the secret never goes through the browser");
    }
}
