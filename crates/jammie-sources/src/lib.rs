//! External music sources for Jammie.
//!
//! * [`YouTubeMusic`] — InnerTube (`music.youtube.com/youtubei/v1`, `WEB_REMIX` client): search,
//!   albums, artists with discography, playlists.
//! * [`SoundCloud`] — api-v2 using the operator's own client id / OAuth token.
//! * [`Bandcamp`] — public search + mobile API (tracklists, mp3-128 streams), fan collection and
//!   purchased lossless downloads with the operator's `identity` cookie.
//! * [`Spotify`] — Web API with client credentials. **Metadata only**: Spotify items are never
//!   streamable; they are resolved to another provider with [`matcher`].
//! * [`YtDlp`] — stream resolution and downloads for YouTube / SoundCloud / Bandcamp.
//! * [`Sources`] — the aggregate the server talks to.

pub mod bandcamp;
pub mod matcher;
pub mod soundcloud;
pub mod sources;
pub mod spotify;
pub(crate) mod util;
pub mod ytdlp;
pub mod ytmusic;

pub use bandcamp::{Bandcamp, BandcampPurchase};
pub use jammie_api::{
    ProviderResults, RemoteAlbum, RemoteArtist, RemoteArtistDetail, RemoteProvider, RemoteSearchResponse,
    RemoteTrack, ResolvedAlbum, ResolvedTrack,
};
pub use soundcloud::SoundCloud;
pub use sources::{Sources, SourcesConfig};
pub use spotify::Spotify;
pub use ytdlp::{DownloadOptions, DownloadProgress, DownloadedItem, ResolvedStream, YtDlp, YtInfo};
pub use ytmusic::YouTubeMusic;

use jammie_core::Result;
use serde::{Deserialize, Serialize};

/// What a provider URL points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UrlKind {
    Track,
    Album,
    Artist,
    Playlist,
}

/// A recognised provider URL. `id` is accepted by the matching [`Provider`] method.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedUrl {
    pub provider: RemoteProvider,
    pub kind: UrlKind,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemotePlaylist {
    pub provider: RemoteProvider,
    pub id: String,
    pub url: String,
    pub title: String,
    pub description: Option<String>,
    pub artwork_url: Option<String>,
    pub owner: Option<String>,
    pub tracks: Vec<RemoteTrack>,
}

/// Which result kinds a search should return.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchKinds {
    pub tracks: bool,
    pub albums: bool,
    pub artists: bool,
}

impl SearchKinds {
    pub const ALL: SearchKinds = SearchKinds { tracks: true, albums: true, artists: true };
    pub const TRACKS: SearchKinds = SearchKinds { tracks: true, albums: false, artists: false };
    pub const ALBUMS: SearchKinds = SearchKinds { tracks: false, albums: true, artists: false };
    pub const ARTISTS: SearchKinds = SearchKinds { tracks: false, albums: false, artists: true };

    /// Parse a comma separated list (`track,album,artist`, plurals accepted). Empty → all.
    pub fn parse(s: Option<&str>) -> SearchKinds {
        let Some(s) = s.map(str::trim).filter(|s| !s.is_empty()) else { return Self::ALL };
        let mut k = SearchKinds { tracks: false, albums: false, artists: false };
        for part in s.split(',').map(|p| p.trim().to_ascii_lowercase()) {
            match part.trim_end_matches('s') {
                "track" | "song" => k.tracks = true,
                "album" => k.albums = true,
                "artist" => k.artists = true,
                _ => {}
            }
        }
        if !(k.tracks || k.albums || k.artists) { Self::ALL } else { k }
    }
}

/// Common interface of all external providers.
#[async_trait::async_trait]
pub trait Provider: Send + Sync {
    fn kind(&self) -> RemoteProvider;
    /// Recognise a URL belonging to this provider (no network access).
    fn parse_url(&self, url: &str) -> Option<ParsedUrl>;
    async fn search(&self, q: &str, kinds: SearchKinds, limit: usize) -> Result<ProviderResults>;
    async fn track(&self, id: &str) -> Result<RemoteTrack>;
    /// Album including its tracks.
    async fn album(&self, id: &str) -> Result<RemoteAlbum>;
    /// Artist with discography and top tracks (where the provider has them).
    async fn artist(&self, id: &str) -> Result<RemoteArtistDetail>;
    async fn playlist(&self, id: &str) -> Result<RemotePlaylist>;
}

/// Lower-case provider name (`youtube`, `soundcloud`, …).
pub fn provider_name(p: RemoteProvider) -> &'static str {
    match p {
        RemoteProvider::Youtube => "youtube",
        RemoteProvider::Soundcloud => "soundcloud",
        RemoteProvider::Bandcamp => "bandcamp",
        RemoteProvider::Spotify => "spotify",
    }
}

/// Parse a provider name.
pub fn parse_provider(s: &str) -> Option<RemoteProvider> {
    match s.trim().to_ascii_lowercase().as_str() {
        "youtube" | "yt" | "ytmusic" | "youtube_music" | "youtubemusic" => Some(RemoteProvider::Youtube),
        "soundcloud" | "sc" => Some(RemoteProvider::Soundcloud),
        "bandcamp" | "bc" => Some(RemoteProvider::Bandcamp),
        "spotify" => Some(RemoteProvider::Spotify),
        _ => None,
    }
}

/// Empty result set for a provider.
pub(crate) fn empty_results(provider: RemoteProvider) -> ProviderResults {
    ProviderResults { provider, tracks: vec![], albums: vec![], artists: vec![], error: None }
}

/// Construct a `RemoteTrack` with defaults for the optional fields.
pub(crate) fn remote_track(provider: RemoteProvider, id: String, url: String, title: String, artists: Vec<String>) -> RemoteTrack {
    let artist = util::join_artists(&artists);
    RemoteTrack {
        provider,
        id,
        url,
        title,
        artist,
        artists,
        album: None,
        album_id: None,
        duration_ms: None,
        artwork_url: None,
        isrc: None,
        track_number: None,
        disc_number: None,
        year: None,
        streamable: provider != RemoteProvider::Spotify,
        library_track_id: None,
    }
}

/// Construct a `RemoteAlbum` with defaults for the optional fields.
pub(crate) fn remote_album(provider: RemoteProvider, id: String, url: String, title: String, artist: String) -> RemoteAlbum {
    RemoteAlbum {
        provider,
        id,
        url,
        title,
        artist,
        artist_id: None,
        year: None,
        release_date: None,
        artwork_url: None,
        track_count: None,
        album_type: None,
        tracks: vec![],
        library_album_id: None,
    }
}

/// iTunes-style release type from a track count when the provider does not say.
pub(crate) fn album_type_from_count(n: usize) -> Option<jammie_api::AlbumType> {
    use jammie_api::AlbumType;
    match n {
        0 => None,
        1..=3 => Some(AlbumType::Single),
        4..=6 => Some(AlbumType::Ep),
        _ => Some(AlbumType::Album),
    }
}

/// Map provider release-type labels ("Album", "Single", "EP", "compilation", …).
pub(crate) fn album_type_from_label(s: &str) -> Option<jammie_api::AlbumType> {
    use jammie_api::AlbumType;
    match s.trim().to_ascii_lowercase().as_str() {
        "album" => Some(AlbumType::Album),
        "single" => Some(AlbumType::Single),
        "ep" => Some(AlbumType::Ep),
        "compilation" => Some(AlbumType::Compilation),
        "live" | "live album" => Some(AlbumType::Live),
        "soundtrack" => Some(AlbumType::Soundtrack),
        "mixtape" | "mixtape/street" => Some(AlbumType::Mixtape),
        "remix" => Some(AlbumType::Remix),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_and_names() {
        assert_eq!(SearchKinds::parse(Some("tracks, album")), SearchKinds { tracks: true, albums: true, artists: false });
        assert_eq!(SearchKinds::parse(None), SearchKinds::ALL);
        assert_eq!(SearchKinds::parse(Some("bogus")), SearchKinds::ALL);
        assert_eq!(parse_provider("YouTube"), Some(RemoteProvider::Youtube));
        assert_eq!(provider_name(RemoteProvider::Bandcamp), "bandcamp");
    }
}
