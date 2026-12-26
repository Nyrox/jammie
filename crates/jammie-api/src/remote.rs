use crate::common::*;
use crate::library::{AlbumSummary, TrackSummary};

dto_enum! {
    /// External music sources. Spotify is discovery/metadata only — its tracks are always
    /// resolved to one of the others before playing or downloading.
    pub enum RemoteProvider { Youtube, Soundcloud, Bandcamp, Spotify }

    pub enum AcquireKind { Track, Album, Playlist }
}

dto! {
    pub struct RemoteTrack {
        pub provider: RemoteProvider,
        pub id: String,
        pub url: String,
        pub title: String,
        /// Display credit.
        pub artist: String,
        pub artists: Vec<String>,
        pub album: Option<String>,
        pub album_id: Option<String>,
        pub duration_ms: Option<i64>,
        pub artwork_url: Option<String>,
        pub isrc: Option<String>,
        pub track_number: Option<i32>,
        pub disc_number: Option<i32>,
        pub year: Option<i32>,
        /// Can be played through `/media/remote/...` (false for Spotify).
        pub streamable: bool,
        /// Library track this corresponds to, if known.
        pub library_track_id: Option<Id>,
    }

    pub struct RemoteAlbum {
        pub provider: RemoteProvider,
        pub id: String,
        pub url: String,
        pub title: String,
        pub artist: String,
        pub artist_id: Option<String>,
        pub year: Option<i32>,
        pub release_date: Option<String>,
        pub artwork_url: Option<String>,
        pub track_count: Option<i32>,
        pub album_type: Option<AlbumType>,
        /// Empty in search results; filled by album lookups.
        pub tracks: Vec<RemoteTrack>,
        pub library_album_id: Option<Id>,
    }

    pub struct RemoteArtist {
        pub provider: RemoteProvider,
        pub id: String,
        pub url: String,
        pub name: String,
        pub image_url: Option<String>,
        pub followers: Option<i64>,
        pub genres: Vec<String>,
        pub library_artist_id: Option<Id>,
    }

    pub struct ProviderResults {
        pub provider: RemoteProvider,
        pub tracks: Vec<RemoteTrack>,
        pub albums: Vec<RemoteAlbum>,
        pub artists: Vec<RemoteArtist>,
        /// Set when the provider failed or is not configured; other providers still return.
        pub error: Option<String>,
    }

    pub struct RemoteSearchResponse {
        pub results: Vec<ProviderResults>,
    }

    #[derive(Default, utoipa::IntoParams)]
    #[serde(default)]
    #[cfg_attr(test, ts(optional_fields))]
    #[into_params(parameter_in = Query)]
    pub struct RemoteSearchQuery {
        pub q: String,
        /// Comma separated providers; default all configured.
        pub providers: Option<String>,
        /// Comma separated: track,album,artist. Default all.
        pub kinds: Option<String>,
        pub limit: Option<u32>,
    }

    pub struct RemoteArtistDetail {
        pub artist: RemoteArtist,
        pub albums: Vec<RemoteAlbum>,
        pub top_tracks: Vec<RemoteTrack>,
    }

    pub struct DiscographySource {
        pub provider: RemoteProvider,
        pub id: String,
        pub url: String,
        pub title: String,
        pub confidence: f32,
        pub track_count: Option<i32>,
    }

    /// One release in an artist's discography, with library status and where else to get it.
    pub struct DiscographyEntry {
        pub id: Id,
        pub title: String,
        pub album_type: Option<AlbumType>,
        pub secondary_types: Vec<String>,
        pub year: Option<i32>,
        pub release_date: Option<String>,
        pub cover_url: Option<String>,
        pub mb_release_group_id: Option<String>,
        pub track_count: Option<i32>,
        pub library_album: Option<AlbumSummary>,
        pub sources: Vec<DiscographySource>,
        pub dismissed: bool,
    }

    pub struct Discography {
        pub artist_id: Id,
        pub refreshed_at: Option<i64>,
        /// A refresh job is running; poll or wait for the `changed` event.
        pub refreshing: bool,
        pub entries: Vec<DiscographyEntry>,
    }

    /// Find a track on external providers.
    #[cfg_attr(test, ts(optional_fields))]
    pub struct ResolveTrackRequest {
        pub title: String,
        pub artist: String,
        pub album: Option<String>,
        pub duration_ms: Option<i64>,
        pub isrc: Option<String>,
        pub providers: Option<Vec<RemoteProvider>>,
    }

    pub struct ResolvedTrack {
        pub track: RemoteTrack,
        /// 0..1
        pub score: f32,
        /// Human-readable reasons, e.g. "duration within 1s", "title exact".
        pub reasons: Vec<String>,
    }

    /// Songs to match on a best-effort basis (`POST /remote/match`): at most 25.
    #[cfg_attr(test, ts(optional_fields))]
    pub struct MatchTracksRequest {
        pub tracks: Vec<RemoteTrack>,
        /// Only what the library knows, without asking any provider (answers at once).
        pub local: Option<bool>,
    }

    /// What's known about an online song after matching (one per requested track, same order).
    pub struct TrackMatch {
        /// The song as asked for (same provider, id and url), with its names, album and artwork
        /// filled in where a catalogue knows it better, and `library_track_id` set when the
        /// library has the song (from any source).
        pub track: RemoteTrack,
        /// The library's copy, when it has the song.
        pub library: Option<TrackSummary>,
        /// The same song on a source the settings rank above `track`'s, to download from
        /// instead. Only looked for when the library doesn't have the song.
        pub preferred: Option<RemoteTrack>,
    }

    #[cfg_attr(test, ts(optional_fields))]
    pub struct ResolveAlbumRequest {
        pub title: String,
        pub artist: String,
        pub year: Option<i32>,
        pub track_count: Option<i32>,
        pub providers: Option<Vec<RemoteProvider>>,
    }

    pub struct ResolvedAlbum {
        pub album: RemoteAlbum,
        pub score: f32,
        pub reasons: Vec<String>,
    }

    /// Download something into the library.
    #[cfg_attr(test, ts(optional_fields))]
    pub struct AcquireRequest {
        pub provider: RemoteProvider,
        pub kind: AcquireKind,
        /// Provider id (video id, Bandcamp URL, Spotify id…).
        pub id: String,
        /// Attach the result to this library album (e.g. completing a partial album).
        pub target_album_id: Option<Id>,
    }

    /// Download whatever an URL points to (YouTube video/playlist, SoundCloud track/set,
    /// Bandcamp track/album, Spotify track/album/playlist).
    pub struct AcquireUrlRequest {
        pub url: String,
    }

    /// Download a discography entry using its best source, or the one picked by `provider` (and
    /// `source_id`: that exact album on `provider`, even when it isn't a stored source).
    #[cfg_attr(test, ts(optional_fields))]
    pub struct AcquireDiscographyRequest {
        pub entry_id: Id,
        pub provider: Option<RemoteProvider>,
        pub source_id: Option<String>,
    }

    /// A playlist on a remote provider (preview before importing).
    pub struct RemotePlaylistPreview {
        pub title: String,
        pub description: Option<String>,
        pub artwork_url: Option<String>,
        pub url: String,
        pub tracks: Vec<RemoteTrack>,
    }

    /// What a pasted URL points at (`POST /remote/parse-url`).
    pub struct UrlPreview {
        /// track | album | artist | playlist
        pub kind: String,
        pub provider: RemoteProvider,
        pub id: String,
        pub track: Option<RemoteTrack>,
        pub album: Option<RemoteAlbum>,
        pub artist: Option<RemoteArtistDetail>,
        pub playlist: Option<RemotePlaylistPreview>,
    }
}
