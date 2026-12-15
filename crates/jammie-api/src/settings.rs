use crate::radio::RadioWeights;
use crate::remote::RemoteProvider;

dto! {
    pub struct LibrarySettings {
        /// Look up metadata online on Jammie's own initiative: identifying new albums, artist
        /// info and images, genres, discographies. Off: metadata services are only contacted when
        /// the user asks (Identify, Refresh). Playback and downloads are unaffected.
        #[serde(default = "crate::settings::yes")]
        pub online_metadata: bool,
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

    /// An account connected through an OAuth redirect flow. The access and refresh tokens stay
    /// in the server's secret store and are never sent to clients.
    pub struct ConnectedAccount {
        /// Display name (or id) of the account.
        pub name: String,
        /// When the account was connected (unix ms).
        pub connected_at: i64,
        /// Expiry of the current access token (unix ms). Jammie refreshes it automatically.
        pub expires_at: Option<i64>,
    }

    pub struct SpotifySettings {
        /// Client ID of the operator's Spotify app. Enough on its own once an account is connected.
        pub client_id: Option<String>,
        /// Optional: enables app-only (client credentials) access without a connected account.
        pub client_secret_set: bool,
        /// Account connected with "Connect Spotify" (Authorization Code + PKCE).
        pub account: Option<ConnectedAccount>,
    }

    /// SoundCloud needs no setup. Connecting your account is optional: the `oauth_token` cookie
    /// of a soundcloud.com session (`POST /integrations/soundcloud/test` reports whose it is).
    pub struct SoundcloudSettings {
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

    /// A song shown on Discord instead of what's playing (`DiscordMode::Custom`).
    pub struct DiscordSong {
        pub title: String,
        pub artist: String,
        pub album: Option<String>,
        /// Public image URL (cover art).
        pub image_url: Option<String>,
        pub duration_ms: Option<i64>,
    }

    /// Discord Rich Presence: what you're listening to on your Discord profile.
    pub struct DiscordSettings {
        pub mode: DiscordMode,
        /// Application ID of a Discord application (its name shows as "Listening to …").
        pub app_id: Option<String>,
        pub custom: Option<DiscordSong>,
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
        pub discord: DiscordSettings,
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
    #[cfg_attr(test, ts(optional_fields))]
    pub struct SettingsPatch {
        pub library: Option<LibrarySettings>,
        pub playback: Option<PlaybackSettings>,
        pub radio_defaults: Option<RadioWeights>,
        pub spotify_client_id: Option<String>,
        pub spotify_client_secret: Option<String>,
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
        pub discord_mode: Option<DiscordMode>,
        /// `""` clears.
        pub discord_app_id: Option<String>,
        pub discord_custom: Option<DiscordSong>,
    }

    /// Where to send the browser to connect an account (Last.fm, Spotify).
    pub struct AuthUrl {
        pub url: String,
    }

    /// Redirect (callback) URIs to register with each service. Derived from `JAMMIE_PUBLIC_URL`,
    /// else from the address the request came in on.
    pub struct RedirectUris {
        pub spotify: String,
        pub lastfm: String,
        /// `JAMMIE_PUBLIC_URL` is set. Otherwise the URIs follow the address this page was
        /// opened with, and must be opened the same way when connecting.
        pub from_public_url: bool,
    }

    /// Start a Jellyfin Quick Connect sign-in.
    pub struct QuickConnectStart {
        /// Jellyfin server URL.
        pub url: String,
    }

    /// A pending Quick Connect sign-in. The Quick Connect secret stays on the server.
    pub struct QuickConnectSession {
        /// Handle for polling `GET /integrations/jellyfin/quick-connect/{id}`.
        pub id: String,
        /// Code to enter in Jellyfin (user menu → Quick Connect).
        pub code: String,
        /// Normalised server URL.
        pub url: String,
        /// The code stops working at this time (unix ms).
        pub expires_at: i64,
    }

    pub struct QuickConnectStatus {
        pub state: QuickConnectState,
        /// Jellyfin access token once authorized: pass it as `JellyfinConnect.api_key`.
        pub access_token: Option<String>,
        pub user_id: Option<String>,
        pub user_name: Option<String>,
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
        /// The address other devices on the network (the Android app) can use, when the server
        /// listens on all interfaces.
        pub lan_url: Option<String>,
    }

    /// A database backup stored in the bucket.
    pub struct BackupInfo {
        pub key: String,
        pub size: i64,
        pub created_at: i64,
    }
}

dto_enum! {
    /// Off; show what's playing; or show a chosen song while anything plays.
    pub enum DiscordMode {
        Off,
        On,
        Custom,
    }
}

dto_enum! {
    pub enum QuickConnectState {
        /// Waiting for the user to enter the code in Jellyfin.
        Pending,
        /// Approved; `access_token` is set.
        Authorized,
        /// The code expired, was never issued to this device, or the server forgot it.
        Expired,
    }
}

pub(crate) fn yes() -> bool {
    true
}
