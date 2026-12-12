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

#[utoipa::path(patch, path = "/settings", tag = "settings", request_body = SettingsPatch, responses((status = 200, body = Settings)))]
async fn patch_settings(State(s): State<AppState>, _d: AuthDevice, Json(p): Json<SettingsPatch>) -> ApiResult<Settings> {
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
    s.settings.apply_patch(p).await?;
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
        "spotify" => match src.search(RemoteProvider::Spotify, "Radiohead", SearchKinds::TRACKS, 1).await {
            Ok(r) if r.error.is_none() => ok("Spotify credentials work."),
            Ok(r) => fail(r.error.unwrap_or_default()),
            Err(e) => fail(e),
        },
        "soundcloud" => match src.search(RemoteProvider::Soundcloud, "Radiohead", SearchKinds::TRACKS, 1).await {
            Ok(r) if r.error.is_none() => ok("SoundCloud search works."),
            Ok(r) => fail(r.error.unwrap_or_default()),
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
                    Ok(None) => fail("The Bandcamp identity cookie was not accepted."),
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
                match v {
                    Some(v) => ok(format!("YouTube Music search works; yt-dlp {v} available for playback.")),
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
            Some(d) => match d.find_release("Radiohead", "OK Computer", Some(1997)).await {
                Ok(Some(_)) => ok("Discogs token works."),
                Ok(None) => fail("Discogs answered but found nothing — check the token."),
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
