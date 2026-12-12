//! Remote sources (YouTube, SoundCloud, Bandcamp, Spotify) wired from settings.

use std::path::Path;
use std::sync::Arc;

use jammie_api::RemoteProvider;
use jammie_core::cache::ProviderCache;
use jammie_sources::{Sources, SourcesConfig};

use crate::settings::{SettingsStore, secret};

pub type SourcesSlot = Arc<Sources>;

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
) -> SourcesSlot {
    let s = settings.get();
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
        priority,
        disabled: vec![],
        ..Default::default()
    };
    Arc::new(Sources::new(client.clone(), cache.clone(), cfg))
}
