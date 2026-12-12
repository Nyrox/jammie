//! Spotify Authorization Code with PKCE. The operator registers an app once (client id only; no
//! secret needed) with our redirect URI; the connected account's token is then used for catalog
//! requests and for reading the user's private playlists.

use std::time::Duration;

use jammie_core::{Error, Result};
use serde_json::Value;

use super::{Endpoints, Service, TokenError, TokenResponse, token_request};

/// Private and collaborative playlists can be imported; the catalog needs no scope.
pub const SCOPES: &str = "playlist-read-private playlist-read-collaborative";

/// Consent page URL.
pub fn authorize_url(ep: &Endpoints, client_id: &str, redirect_uri: &str, state: &str, challenge: &str) -> String {
    let mut u = url::Url::parse(&format!("{}/authorize", ep.spotify_accounts)).expect("valid accounts URL");
    u.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", client_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("scope", SCOPES)
        .append_pair("state", state)
        .append_pair("code_challenge_method", "S256")
        .append_pair("code_challenge", challenge)
        // Always show which account is being connected (helps when switching accounts).
        .append_pair("show_dialog", "true");
    u.to_string()
}

fn token_url(ep: &Endpoints) -> String {
    format!("{}/api/token", ep.spotify_accounts)
}

/// Exchange the authorization code (public client: client id + PKCE verifier, no secret).
pub async fn exchange(http: &reqwest::Client, ep: &Endpoints, client_id: &str, code: &str, redirect_uri: &str, verifier: &str) -> Result<TokenResponse, TokenError> {
    token_request(
        http,
        Service::Spotify,
        &token_url(ep),
        &[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("client_id", client_id),
            ("code_verifier", verifier),
        ],
    )
    .await
}

/// New access token from the refresh token (Spotify may rotate the refresh token).
pub async fn refresh(http: &reqwest::Client, ep: &Endpoints, client_id: &str, refresh_token: &str) -> Result<TokenResponse, TokenError> {
    token_request(
        http,
        Service::Spotify,
        &token_url(ep),
        &[("grant_type", "refresh_token"), ("refresh_token", refresh_token), ("client_id", client_id)],
    )
    .await
}

/// Display name (or id) of the token's account.
pub async fn account_name(http: &reqwest::Client, ep: &Endpoints, access_token: &str) -> Result<String> {
    let resp = http.get(format!("{}/me", ep.spotify_api)).bearer_auth(access_token).timeout(Duration::from_secs(20)).send().await?;
    if !resp.status().is_success() {
        return Err(Error::upstream("spotify", format!("/me returned HTTP {}", resp.status())));
    }
    let v: Value = resp.json().await?;
    let name = v.get("display_name").and_then(Value::as_str).filter(|n| !n.is_empty()).or_else(|| v.get("id").and_then(Value::as_str));
    name.map(str::to_string).ok_or_else(|| Error::upstream("spotify", "/me without a name"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authorize_url_carries_pkce_and_state() {
        let ep = Endpoints::default();
        let u = url::Url::parse(&authorize_url(&ep, "cid", "https://music.example.org/api/v1/integrations/spotify/callback", "st", "ch")).unwrap();
        assert_eq!(u.host_str(), Some("accounts.spotify.com"));
        assert_eq!(u.path(), "/authorize");
        let q: std::collections::HashMap<String, String> = u.query_pairs().into_owned().collect();
        assert_eq!(q["response_type"], "code");
        assert_eq!(q["client_id"], "cid");
        assert_eq!(q["redirect_uri"], "https://music.example.org/api/v1/integrations/spotify/callback");
        assert_eq!(q["state"], "st");
        assert_eq!(q["code_challenge"], "ch");
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["scope"], SCOPES);
        assert!(!q.contains_key("client_secret"));
    }
}
