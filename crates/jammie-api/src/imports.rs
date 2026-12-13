dto! {
    /// Connection details for a Jellyfin server. Either an API key, or username + password.
    #[derive(Default)]
    #[serde(default)]
    #[cfg_attr(test, ts(optional_fields))]
    pub struct JellyfinConnect {
        pub url: String,
        pub api_key: Option<String>,
        pub username: Option<String>,
        pub password: Option<String>,
    }

    pub struct JellyfinLibrary {
        pub id: String,
        pub name: String,
        pub collection_type: Option<String>,
    }

    pub struct JellyfinUser {
        pub id: String,
        pub name: String,
    }

    pub struct JellyfinServerInfo {
        pub server_name: String,
        pub version: String,
        /// User the credentials belong to (password login) — preselect it.
        pub user_id: Option<String>,
        pub users: Vec<JellyfinUser>,
        pub libraries: Vec<JellyfinLibrary>,
        pub track_count: Option<i64>,
    }

    pub struct JellyfinImportRequest {
        pub connect: JellyfinConnect,
        /// Whose play counts / favourites / playlists to import.
        pub user_id: String,
        pub library_ids: Vec<String>,
        pub import_play_counts: bool,
        pub import_favorites: bool,
        pub import_playlists: bool,
    }

    /// Import audio files from a directory on the server (must be under `JAMMIE_IMPORT_ROOTS`).
    #[cfg_attr(test, ts(optional_fields))]
    pub struct FolderImportRequest {
        pub path: String,
        #[serde(default)]
        pub delete_after_import: bool,
    }

    pub struct FolderEntry {
        pub name: String,
        pub path: String,
        pub is_dir: bool,
        pub size_bytes: Option<i64>,
    }

    pub struct FolderListing {
        pub path: String,
        pub parent: Option<String>,
        pub roots: Vec<String>,
        pub entries: Vec<FolderEntry>,
    }

    pub struct UploadResult {
        pub job_id: String,
        pub files: i32,
        pub bytes: i64,
    }

    /// Import the connected Last.fm user's most played tracks (all time) with at least
    /// `min_plays` plays: tracks not in the library are matched on YouTube/SoundCloud/Bandcamp
    /// (source priority order) and downloaded.
    pub struct LastfmImportRequest {
        pub min_plays: u32,
    }

    /// What a Last.fm import would do (no downloads, no source lookups).
    pub struct LastfmImportPreview {
        pub username: String,
        pub min_plays: u32,
        /// Tracks with at least `min_plays` plays.
        pub tracks: u32,
        pub in_library: u32,
        /// `tracks - in_library`: what the import would look for.
        pub missing: u32,
        /// The first few missing ones, most played first.
        pub sample: Vec<LastfmTopTrack>,
        /// Only the first `LASTFM_IMPORT_MAX_TRACKS` most played tracks are considered.
        pub truncated: bool,
    }

    pub struct LastfmTopTrack {
        pub artist: String,
        pub title: String,
        pub plays: i64,
    }

    /// Write the library as `Artist/Album/NN Title.ext` with tags to a server directory.
    #[cfg_attr(test, ts(optional_fields))]
    pub struct ExportRequest {
        pub path: String,
        /// Restrict to these album ids (default: everything).
        pub album_ids: Option<Vec<String>>,
        #[serde(default)]
        pub write_tags: bool,
    }
}
