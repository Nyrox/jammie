use crate::radio::RadioWeights;
use crate::remote::RemoteProvider;

dto! {
    pub struct LibrarySettings {
        /// Identify new albums against MusicBrainz automatically.
        pub auto_identify: bool,
        /// Apply a MusicBrainz match automatically at or above this score (0..1).
        pub auto_apply_threshold: f32,
        /// Order in which external providers are tried for playback/downloads.
        pub source_priority: Vec<RemoteProvider>,
        /// `best` keeps the original stream (Opus/AAC); `opus` / `m4a` / `mp3` convert.
        pub download_format: String,
        pub fetch_artist_images: bool,
        /// Refresh artist discographies older than this many days when the artist page opens.
        pub discography_refresh_days: i32,
        /// Also look for each discography entry on external providers.
        pub discography_find_sources: bool,
    }

    pub struct PlaybackSettings {
        /// opus | aac | mp3
        pub transcode_codec: String,
        pub high_kbps: i32,
        pub medium_kbps: i32,
        pub low_kbps: i32,
    }

    pub struct SpotifySettings {
        pub client_id: Option<String>,
        pub client_secret_set: bool,
    }

    pub struct SoundcloudSettings {
        /// Optional; a public client id is discovered automatically otherwise.
        pub client_id: Option<String>,
        pub oauth_token_set: bool,
    }

    pub struct BandcampSettings {
        /// `identity` cookie of a logged-in Bandcamp session (enables purchased FLAC downloads).
        pub identity_cookie_set: bool,
        pub fan_username: Option<String>,
    }

    pub struct YoutubeSettings {
        /// Netscape cookies.txt (helps with age-gated content / rate limits).
        pub cookies_set: bool,
    }

    pub struct LastfmSettings {
        pub api_key: Option<String>,
        pub api_secret_set: bool,
        /// Connected account name (after the auth flow).
        pub username: Option<String>,
        pub scrobble: bool,
        /// Two-way sync of loved tracks.
        pub sync_loved: bool,
    }

    pub struct AcoustidSettings {
        pub api_key_set: bool,
    }

    pub struct DiscogsSettings {
        pub token_set: bool,
    }

    pub struct RymSettings {
        /// Opt-in RateYourMusic genre lookups. RYM has no API; this is a slow, cached scraper
        /// that may stop working at any time.
        pub enabled: bool,
        pub cookie_set: bool,
        pub min_interval_secs: i32,
    }

    pub struct Integrations {
        pub spotify: SpotifySettings,
        pub soundcloud: SoundcloudSettings,
        pub bandcamp: BandcampSettings,
        pub youtube: YoutubeSettings,
        pub lastfm: LastfmSettings,
        pub acoustid: AcoustidSettings,
        pub discogs: DiscogsSettings,
        pub rym: RymSettings,
    }

    /// All runtime settings. Secrets are write-only: responses only say whether they are set.
    pub struct Settings {
        pub library: LibrarySettings,
        pub playback: PlaybackSettings,
        pub integrations: Integrations,
        pub radio_defaults: RadioWeights,
    }

    /// Partial update. Secrets: send a value to set, `""` to clear, omit to keep.
    #[derive(Default)]
    #[serde(default)]
    #[ts(optional_fields)]
    pub struct SettingsPatch {
        pub library: Option<LibrarySettings>,
        pub playback: Option<PlaybackSettings>,
        pub radio_defaults: Option<RadioWeights>,
        pub spotify_client_id: Option<String>,
        pub spotify_client_secret: Option<String>,
        pub soundcloud_client_id: Option<String>,
        pub soundcloud_oauth_token: Option<String>,
        pub bandcamp_identity_cookie: Option<String>,
        pub youtube_cookies: Option<String>,
        pub lastfm_api_key: Option<String>,
        pub lastfm_api_secret: Option<String>,
        pub lastfm_scrobble: Option<bool>,
        pub lastfm_sync_loved: Option<bool>,
        pub acoustid_api_key: Option<String>,
        pub discogs_token: Option<String>,
        pub rym_enabled: Option<bool>,
        pub rym_cookie: Option<String>,
        pub rym_min_interval_secs: Option<i32>,
    }

    pub struct AuthUrl {
        pub url: String,
    }

    pub struct Features {
        pub storage: String,
        pub ffmpeg: bool,
        pub ytdlp: bool,
        pub ytdlp_version: Option<String>,
        pub spotify: bool,
        pub soundcloud: bool,
        pub bandcamp: bool,
        pub bandcamp_purchases: bool,
        pub youtube: bool,
        pub lastfm: bool,
        pub lastfm_connected: bool,
        pub acoustid: bool,
        pub discogs: bool,
        pub rym: bool,
        pub folder_import: bool,
    }

    pub struct ServerInfo {
        pub name: String,
        pub version: String,
        /// No owner account yet — show the setup screen.
        pub setup_required: bool,
        pub features: Features,
    }

    /// A database backup stored in the bucket.
    pub struct BackupInfo {
        pub key: String,
        pub size: i64,
        pub created_at: i64,
    }
}
