//! Metadata providers for Jammie: MusicBrainz (+ AcoustID, Cover Art Archive), Last.fm,
//! Discogs, Deezer, Wikidata/Wikipedia, the opt-in RateYourMusic scraper, a built-in genre
//! taxonomy and a beets-style album matcher.
//!
//! All clients take a `reqwest::Client` built by `jammie_core::http::build_client` and cache
//! responses through `jammie_core::cache::ProviderCache`.

pub mod acoustid;
pub mod coverart;
pub mod deezer;
pub mod discogs;
pub mod genres;
pub mod lastfm;
pub mod listenbrainz;
pub mod lrclib;
pub mod matcher;
pub mod musicbrainz;
pub mod rym;
pub mod wikidata;

mod de;

pub use acoustid::{AcoustId, AcoustIdMatch, AcoustIdRecording};
pub use coverart::{CoverArtArchive, CoverImage};
pub use deezer::{Deezer, DzArtist, DzTrack};
pub use listenbrainz::{LbSimilarArtist, ListenBrainz};
pub use lrclib::{LrcLib, LrcRecord};
pub use discogs::{Discogs, DiscogsRelease};
pub use lastfm::{LastFm, LfmAlbum, LfmArtistInfo, LfmLoved, LfmSession, LfmSimilar, LfmTrack, Scrobble};
pub use matcher::{DistancePart, LocalAlbum, LocalTrack, MissingTrack, ReleaseMatch, TrackAssignment};
pub use musicbrainz::{
    MbAlias, MbArtist, MbArtistSummary, MbCredit, MbLabelInfo, MbMedium, MbRecording, MbRecordingSummary,
    MbRelease, MbReleaseGroup, MbReleaseGroupSummary, MbReleaseSummary, MbTag, MbTrack, MbUrl, MusicBrainz,
};
pub use rym::{Rym, RymArtist, RymRelease};
pub use wikidata::Wikidata;
