//! Remote sources (YouTube, SoundCloud, Bandcamp, Spotify) wired from settings.

use std::path::Path;
use std::sync::Arc;

use jammie_api::RemoteProvider;
use jammie_core::cache::ProviderCache;
use jammie_core::{Error, Result};
use jammie_sources::sources::UserAuth;
use jammie_sources::{Sources, SourcesConfig};

use crate::oauth::{OauthState, Service, StoredToken};
use crate::settings::{SettingsStore, secret};

pub type SourcesSlot = Arc<Sources>;

/// Cookie domains yt-dlp needs for YouTube (sign-in cookies live on google.com).
const YOUTUBE_COOKIE_DOMAINS: &[&str] = &["youtube.com", "youtu.be", "youtube-nocookie.com", "google.com"];

/// Validate an uploaded cookies.txt (Netscape format) and keep only YouTube/Google cookies, so
/// a full browser export doesn't end up on the server. Returns the cleaned file and the number
/// of cookies kept.
pub fn sanitize_youtube_cookies(raw: &str) -> Result<(String, usize)> {
    let mut out = String::from("# Netscape HTTP Cookie File\n");
    let (mut seen, mut kept) = (0usize, 0usize);
    for line in raw.lines() {
        let line = line.trim_end_matches('\r');
        // `#HttpOnly_` marks HttpOnly cookies; any other `#` line is a comment.
        let entry = match line.strip_prefix("#HttpOnly_") {
            Some(rest) => rest,
            None if line.trim().is_empty() || line.starts_with('#') => continue,
            None => line,
        };
        let fields: Vec<&str> = entry.split('\t').collect();
        if fields.len() != 7 || fields[0].is_empty() || fields[5].is_empty() {
            continue;
        }
        seen += 1;
        let domain = fields[0].trim_start_matches('.').to_ascii_lowercase();
        if YOUTUBE_COOKIE_DOMAINS.iter().any(|d| domain == *d || domain.ends_with(&format!(".{d}"))) {
            out.push_str(line);
            out.push('\n');
            kept += 1;
        }
    }
    if seen == 0 {
        return Err(Error::invalid(
            "not a cookies.txt file: expected the Netscape format (one cookie per line, 7 tab-separated fields)",
        ));
    }
    if kept == 0 {
        return Err(Error::invalid("the file has no youtube.com cookies; export them while signed in to YouTube"));
    }
    Ok((out, kept))
}

/// Write the YouTube cookies (Netscape format) to a private file yt-dlp can read.
fn cookies_file(settings: &SettingsStore, work_dir: &Path) -> Option<std::path::PathBuf> {
    let cookies = settings.secret(secret::YOUTUBE_COOKIES)?;
    if cookies.trim().is_empty() {
        return None;
    }
    let path = work_dir.join("youtube-cookies.txt");
    let _ = std::fs::create_dir_all(work_dir);
    let body = if cookies.starts_with("# Netscape") || cookies.starts_with("# HTTP Cookie File") {
        cookies
    } else {
        format!("# Netscape HTTP Cookie File\n{cookies}")
    };
    if std::fs::write(&path, body).is_err() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Some(path)
}

pub fn build_sources(
    settings: &SettingsStore,
    client: &reqwest::Client,
    cache: &ProviderCache,
    ytdlp: &str,
    work_dir: &Path,
    oauth: &OauthState,
) -> SourcesSlot {
    let s = settings.get();
    // Always attached: they report "not connected" until an account is connected, and read the
    // current tokens from the settings store on every request.
    let user_auth = |service: Service| UserAuth::new(Arc::new(StoredToken::new(service, settings.clone(), client.clone(), oauth.clone())));
    let i = &s.integrations;
    let mut priority: Vec<RemoteProvider> = s.library.source_priority.clone();
    priority.retain(|p| *p != RemoteProvider::Spotify);
    let cfg = SourcesConfig {
        ytdlp_binary: ytdlp.to_string(),
        work_dir: work_dir.to_path_buf(),
        ffmpeg: None,
        youtube_cookies_file: cookies_file(settings, work_dir),
        soundcloud_client_id: i.soundcloud_client_id.clone().filter(|v| !v.is_empty()),
        soundcloud_oauth_token: settings.secret(secret::SOUNDCLOUD_OAUTH),
        bandcamp_identity_cookie: settings.secret(secret::BANDCAMP_COOKIE),
        spotify_client_id: i.spotify_client_id.clone().filter(|v| !v.is_empty()),
        spotify_client_secret: settings.secret(secret::SPOTIFY_CLIENT_SECRET),
        spotify_user_auth: user_auth(Service::Spotify),
        soundcloud_user_auth: user_auth(Service::Soundcloud),
        api_bases: oauth.endpoints().api_bases(),
        priority,
        disabled: vec![],
        ..Default::default()
    };
    Arc::new(Sources::new(client.clone(), cache.clone(), cfg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn youtube_cookies_are_validated_and_filtered() {
        let raw = "# Netscape HTTP Cookie File\r\n# comment\r\n\
.youtube.com\tTRUE\t/\tTRUE\t1800000000\tPREF\tf6=40000000\r\n\
#HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t1800000000\tLOGIN_INFO\tabc\r\n\
.google.com\tTRUE\t/\tTRUE\t1800000000\tSID\txyz\r\n\
.bank.example\tTRUE\t/\tTRUE\t1800000000\tsession\tsecret\r\n\
notyoutube.com\tFALSE\t/\tFALSE\t0\tx\ty\n";
        let (clean, kept) = sanitize_youtube_cookies(raw).unwrap();
        assert_eq!(kept, 3);
        assert!(clean.starts_with("# Netscape HTTP Cookie File\n"));
        assert!(clean.contains("#HttpOnly_.youtube.com\t"));
        assert!(!clean.contains("bank.example") && !clean.contains("notyoutube"), "unrelated cookies are dropped");
        assert!(!clean.contains('\r'));

        assert!(matches!(sanitize_youtube_cookies("SID=abc; HSID=def"), Err(Error::Invalid(m)) if m.contains("Netscape")));
        let other = ".example.org\tTRUE\t/\tFALSE\t0\ta\tb\n";
        assert!(matches!(sanitize_youtube_cookies(other), Err(Error::Invalid(m)) if m.contains("youtube.com")));
    }
}
