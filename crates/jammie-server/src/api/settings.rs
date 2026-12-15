use axum::Json;
use axum::extract::{Path, State};
use jammie_api::*;
use jammie_core::Error;
use jammie_sources::SearchKinds;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::auth::AuthDevice;
use crate::error::ApiResult;
use crate::state::AppState;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(get_settings, patch_settings))
        .routes(routes!(test_integration))
        .routes(routes!(update_ytdlp))
}

#[utoipa::path(get, path = "/settings", tag = "settings", responses((status = 200, body = Settings)))]
async fn get_settings(State(s): State<AppState>, _d: AuthDevice) -> ApiResult<Settings> {
    Ok(Json(s.settings.to_api()))
}

/// Normalise pasted values (a whole `Cookie:` header for Bandcamp, a full browser cookie export
/// for YouTube, …) and reject values that can't be right. `""` (clear) is left alone.
fn normalize_patch(p: &mut SettingsPatch) -> jammie_core::Result<()> {
    fn present(v: &Option<String>) -> Option<&str> {
        v.as_deref().map(str::trim).filter(|v| !v.is_empty())
    }
    if let Some(raw) = present(&p.youtube_cookies) {
        let (clean, _) = crate::remote::sanitize_youtube_cookies(raw)?;
        p.youtube_cookies = Some(clean);
    }
    if let Some(raw) = present(&p.bandcamp_identity_cookie) {
        p.bandcamp_identity_cookie = Some(bandcamp_identity(raw)?);
    }
    if let Some(raw) = present(&p.rym_cookie) {
        let v = raw.strip_prefix("Cookie:").or_else(|| raw.strip_prefix("cookie:")).unwrap_or(raw);
        let v = v.split(['\r', '\n']).map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("; ");
        if !v.contains('=') {
            return Err(Error::invalid("paste the Cookie header of a rateyourmusic.com request (name=value pairs)"));
        }
        p.rym_cookie = Some(v);
    }
    if let Some(raw) = present(&p.discogs_token) {
        if raw.len() < 20 || !raw.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(Error::invalid("that doesn't look like a Discogs personal access token (40 letters and digits from discogs.com/settings/developers)"));
        }
    }
    if let Some(raw) = present(&p.acoustid_api_key) {
        if raw.len() < 6 || !raw.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(Error::invalid("that doesn't look like an AcoustID application API key (letters and digits from acoustid.org/my-applications)"));
        }
    }
    if present(&p.spotify_client_id).is_some_and(|v| v.chars().any(char::is_whitespace)) {
        return Err(Error::invalid("the Spotify client ID can't contain spaces"));
    }
    if present(&p.soundcloud_oauth_token).is_some_and(|v| v.contains(char::is_whitespace) || v.contains('=')) {
        return Err(Error::invalid("paste only the value of the oauth_token cookie (no spaces, no \"oauth_token=\")"));
    }
    Ok(())
}

/// The `identity` cookie value from what the user pasted: the bare value, `identity=…`, or a
/// whole `Cookie:` header.
fn bandcamp_identity(raw: &str) -> jammie_core::Result<String> {
    let raw = raw.trim();
    let raw = raw.strip_prefix("Cookie:").or_else(|| raw.strip_prefix("cookie:")).unwrap_or(raw).trim();
    let value = if raw.contains("identity=") {
        raw.split(';').map(str::trim).find_map(|c| c.strip_prefix("identity=")).unwrap_or("")
    } else if raw.contains(';') || raw.contains('=') {
        return Err(Error::invalid("no identity cookie in there: paste the value of the cookie named “identity”"));
    } else {
        raw
    };
    let value = value.trim().trim_matches('"');
    if value.len() < 20 || value.chars().any(|c| c.is_whitespace() || c == ';') {
        return Err(Error::invalid("that doesn't look like Bandcamp's identity cookie (a long value starting with a digit and %09)"));
    }
    Ok(value.to_string())
}

#[utoipa::path(patch, path = "/settings", tag = "settings", request_body = SettingsPatch, responses((status = 200, body = Settings)))]
async fn patch_settings(State(s): State<AppState>, _d: AuthDevice, Json(mut p): Json<SettingsPatch>) -> ApiResult<Settings> {
    normalize_patch(&mut p)?;
    if let Some(l) = &p.library {
        if !(0.0..=1.0).contains(&l.auto_apply_threshold) {
            return Err(Error::invalid("auto_apply_threshold must be between 0 and 1").into());
        }
        if !["best", "opus", "m4a", "mp3"].contains(&l.download_format.as_str()) {
            return Err(Error::invalid("download_format must be best, opus, m4a or mp3").into());
        }
    }
    if let Some(pb) = &p.playback {
        if !["opus", "aac", "mp3"].contains(&pb.transcode_codec.as_str()) {
            return Err(Error::invalid("transcode_codec must be opus, aac or mp3").into());
        }
    }
    let discord = p.discord_mode.is_some() || p.discord_app_id.is_some() || p.discord_custom.is_some();
    s.settings.apply_patch(p).await?;
    if discord {
        crate::discord::refresh(&s);
    }
    Ok(Json(s.settings.to_api()))
}

fn ok(msg: impl Into<String>) -> StatusMessage {
    StatusMessage { ok: true, message: msg.into() }
}
fn fail(msg: impl std::fmt::Display) -> StatusMessage {
    StatusMessage { ok: false, message: msg.to_string() }
}

#[utoipa::path(post, path = "/integrations/{name}/test", tag = "settings", responses((status = 200, body = StatusMessage)))]
async fn test_integration(State(s): State<AppState>, _d: AuthDevice, Path(name): Path<String>) -> ApiResult<StatusMessage> {
    let integ = s.integrations.get(&s.settings);
    let src = &integ.sources;
    let m = &integ.meta;
    let res = match name.as_str() {
        "musicbrainz" => match m.mb.search_artists("Radiohead", 1).await {
            Ok(v) if !v.is_empty() => ok("MusicBrainz is reachable."),
            Ok(_) => fail("MusicBrainz answered but returned nothing."),
            Err(e) => fail(e),
        },
        "spotify" if src.spotify().uses_user_account() => match src.spotify().me().await {
            Ok(name) => ok(format!("Spotify works: connected as {name}.")),
            Err(e) => fail(e),
        },
        "spotify" => match src.search(RemoteProvider::Spotify, "Radiohead", SearchKinds::TRACKS, 1).await {
            Ok(_) => ok("Spotify works with app-only credentials. Connect your account to import private playlists."),
            Err(e) => fail(e),
        },
        "soundcloud" if src.soundcloud().has_account() => match src.soundcloud().me().await {
            Ok(name) => ok(format!("SoundCloud works: signed in as {name}.")),
            Err(Error::Unauthorized(_)) => fail(Error::invalid("SoundCloud didn't accept the token: it may have expired (sign out and in on soundcloud.com, then copy it again)")),
            Err(e) => fail(e),
        },
        "soundcloud" => match src.search(RemoteProvider::Soundcloud, "Radiohead", SearchKinds::TRACKS, 1).await {
            Ok(_) => ok("SoundCloud search works. Connect your account to use your likes and playlists."),
            Err(e) => fail(e),
        },
        "bandcamp" => {
            if s.settings.has_secret(crate::settings::secret::BANDCAMP_COOKIE) {
                match src.bandcamp().fan_username().await {
                    Ok(Some(u)) => {
                        let u2 = u.clone();
                        let _ = s.settings.update(move |st| st.integrations.bandcamp_fan_username = Some(u2)).await;
                        ok(format!("Logged in to Bandcamp as {u}."))
                    }
                    Ok(None) => ok("Bandcamp accepted the identity cookie (it didn't say which fan you are)."),
                    Err(jammie_core::Error::Unauthorized(_)) => {
                        fail("Bandcamp did not accept the identity cookie. Log in at bandcamp.com and copy it again (it changes when you log out).")
                    }
                    Err(e) => fail(e),
                }
            } else {
                match src.search(RemoteProvider::Bandcamp, "Radiohead", SearchKinds::ALBUMS, 1).await {
                    Ok(r) if r.error.is_none() => ok("Bandcamp search works (add your identity cookie for purchases)."),
                    Ok(r) => fail(r.error.unwrap_or_default()),
                    Err(e) => fail(e),
                }
            }
        }
        "youtube" => match src.search(RemoteProvider::Youtube, "Radiohead", SearchKinds::TRACKS, 1).await {
            Ok(r) if r.error.is_none() => {
                let v = s.tools.load().ytdlp.clone();
                let cookies = s
                    .settings
                    .secret(crate::settings::secret::YOUTUBE_COOKIES)
                    .map(|c| format!(" yt-dlp uses your cookies.txt ({} cookies).", c.lines().filter(|l| l.contains('\t')).count()))
                    .unwrap_or_default();
                match v {
                    Some(v) => ok(format!("YouTube Music search works; yt-dlp {v} available for playback.{cookies}")),
                    None => fail("YouTube Music search works, but yt-dlp is missing so playback and downloads won't."),
                }
            }
            Ok(r) => fail(r.error.unwrap_or_default()),
            Err(e) => fail(e),
        },
        "lastfm" => match &m.lastfm {
            None => fail("Add a Last.fm API key first."),
            Some(l) => match l.artist_info("Radiohead", None).await {
                Ok(_) => {
                    if integ.lastfm_session(&s.settings).is_some() {
                        ok("Last.fm API key works and your account is connected.")
                    } else {
                        ok("Last.fm API key works. Connect your account to scrobble and sync loved tracks.")
                    }
                }
                Err(e) => fail(e),
            },
        },
        "acoustid" => match &m.acoustid {
            None => fail("Add an AcoustID API key first."),
            Some(a) => match a.lookup("AQAAAA", 30).await {
                Ok(_) => ok("AcoustID key accepted."),
                Err(jammie_core::Error::Unauthorized(msg)) => fail(format!("AcoustID rejected the key: {msg}")),
                Err(e) if e.code() == "invalid" => ok("AcoustID key accepted."),
                Err(e) => fail(e),
            },
        },
        "discogs" => match &m.discogs {
            None => fail("Add a Discogs token first."),
            Some(d) => match d.identity().await {
                Ok(user) => ok(format!("Discogs token works: signed in as {user}.")),
                Err(jammie_core::Error::Unauthorized(_)) => fail("Discogs rejected the token. Generate a new one at discogs.com/settings/developers."),
                Err(e) => fail(e),
            },
        },
        "rym" => match &m.rym {
            None => fail("Enable RateYourMusic first."),
            Some(r) => match r.find_album("Radiohead", "OK Computer", Some(1997)).await {
                Ok(Some(rel)) => ok(format!("RateYourMusic works ({} genres found).", rel.primary_genres.len() + rel.secondary_genres.len())),
                Ok(None) => fail("RateYourMusic answered but found nothing."),
                Err(e) => fail(format!("{e} — RYM usually needs your browser cookie to pass its bot protection.")),
            },
        },
        "ytdlp" => match src.ytdlp().version().await {
            Some(v) => ok(format!("yt-dlp {v}")),
            None => fail("yt-dlp is not installed or not executable (JAMMIE_YTDLP)."),
        },
        other => return Err(Error::not_found(format!("integration {other}")).into()),
    };
    Ok(Json(res))
}

#[utoipa::path(post, path = "/integrations/ytdlp/update", tag = "settings", responses((status = 200, body = StatusMessage)))]
async fn update_ytdlp(State(s): State<AppState>, _d: AuthDevice) -> ApiResult<StatusMessage> {
    let integ = s.integrations.get(&s.settings);
    let res = match integ.sources.ytdlp().update().await {
        Ok(v) => ok(format!("yt-dlp updated to {v}")),
        Err(e) => fail(e),
    };
    crate::app::refresh_tools(&s).await;
    Ok(Json(res))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bandcamp_identity_is_extracted() {
        let v = "7%09Q3Jtq0bZ1u2nQ%3D%09%7B%22id%22%3A1%7D";
        assert_eq!(bandcamp_identity(v).unwrap(), v);
        assert_eq!(bandcamp_identity(&format!("identity={v};")).unwrap(), v);
        assert_eq!(bandcamp_identity(&format!("Cookie: client_id=abc; identity={v}; js_logged_in=1")).unwrap(), v);
        assert_eq!(bandcamp_identity(&format!("  \"{v}\"  ")).unwrap(), v);
        assert!(bandcamp_identity("client_id=abc; session=def").is_err());
        assert!(bandcamp_identity("short").is_err());
        assert!(bandcamp_identity("has spaces in the middle of it, not a cookie").is_err());
    }

    #[test]
    fn patch_values_are_normalised_or_rejected() {
        let mut p = SettingsPatch {
            rym_cookie: Some("Cookie: ulv=abc\n  session=xyz".into()),
            discogs_token: Some("".into()),
            youtube_cookies: Some(".youtube.com\tTRUE\t/\tTRUE\t0\tPREF\tx\n.other.org\tTRUE\t/\tTRUE\t0\ta\tb\n".into()),
            ..Default::default()
        };
        normalize_patch(&mut p).unwrap();
        assert_eq!(p.rym_cookie.as_deref(), Some("ulv=abc; session=xyz"));
        assert_eq!(p.discogs_token.as_deref(), Some(""), "clearing is left alone");
        let yt = p.youtube_cookies.unwrap();
        assert!(yt.contains("PREF") && !yt.contains("other.org"));

        for bad in [
            SettingsPatch { discogs_token: Some("not a token".into()), ..Default::default() },
            SettingsPatch { acoustid_api_key: Some("a b".into()), ..Default::default() },
            SettingsPatch { youtube_cookies: Some("SID=1".into()), ..Default::default() },
            SettingsPatch { rym_cookie: Some("nothing".into()), ..Default::default() },
            SettingsPatch { spotify_client_id: Some("abc def".into()), ..Default::default() },
        ] {
            let mut b = bad.clone();
            assert!(matches!(normalize_patch(&mut b), Err(Error::Invalid(_))), "{bad:?}");
        }
        let mut ok = SettingsPatch { discogs_token: Some("abcdefghijABCDEFGHIJ0123456789abcdefghij".into()), ..Default::default() };
        normalize_patch(&mut ok).unwrap();
    }
}
