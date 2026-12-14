use crate::common::*;
use crate::library::{ArtistSummary, TrackSummary};
use crate::remote::{DiscographyEntry, DiscographySource, RemoteTrack};

dto_enum! {
    pub enum SeedKind { Artist, Album, Track, Genre, Tag, Playlist }

    pub enum RadioPreset {
        /// Default weights.
        Balanced,
        /// Favour what you already play and rate highly.
        Familiar,
        /// Favour rarely played tracks, new additions, and remote tracks from similar artists.
        Discovery,
        /// Favour non-singles, low play counts from familiar artists.
        DeepCuts,
        /// Genre fit above everything (default for genre seeds and genre mixes).
        Genre,
    }
}

dto! {
    pub struct Seed {
        pub kind: SeedKind,
        pub id: String,
    }

    /// A song by name, from any source (library or online).
    pub struct SongRef {
        pub title: String,
        pub artist: String,
    }

    /// Feature weights (0..=2, 1 = default emphasis). Every score is a sum of
    /// `weight × feature value`; see docs/RECOMMENDATIONS.md.
    pub struct RadioWeights {
        /// Genre similarity to the seed profile; for genre seeds, how firmly the track
        /// belongs to the seed genre.
        pub genre: f32,
        /// Track is by a seed artist.
        pub same_artist: f32,
        /// Track's artist is similar to a seed artist (Last.fm / MusicBrainz / co-listening).
        pub similar_artist: f32,
        /// Played in the same listening sessions as seed tracks.
        pub co_listen: f32,
        /// Shares user tags with the seeds.
        pub tags: f32,
        /// Your rating / loved status.
        pub rating: f32,
        /// How often you play it.
        pub popularity: f32,
        /// Not played recently.
        pub freshness: f32,
        /// Release year close to the seeds.
        pub era: f32,
        /// Rarely or never played, or recently added.
        pub novelty: f32,
    }

    #[derive(Default)]
    #[serde(default)]
    #[cfg_attr(test, ts(optional_fields))]
    pub struct RadioRequest {
        pub seeds: Vec<Seed>,
        /// Number of tracks (default 50, max 500).
        pub size: Option<u32>,
        pub preset: Option<RadioPreset>,
        /// Overrides preset weights.
        pub weights: Option<RadioWeights>,
        /// Also suggest tracks by similar artists that are not in the library (streamed remotely).
        /// Same as `discovery: 1/6`.
        pub include_remote: Option<bool>,
        /// Share of the radio (0..=0.5) for music you don't have, streamed: songs by the seeds'
        /// artists that you're missing and songs by similar artists new to you. Overrides
        /// `include_remote`.
        pub discovery: Option<f32>,
        /// Already queued/played — never returned, nor are other versions of the same song.
        pub exclude_track_ids: Vec<Id>,
        /// Skip tracks played within this many hours (default 6).
        pub avoid_recent_hours: Option<u32>,
        /// Max tracks per artist (default 3 per 50).
        pub max_per_artist: Option<u32>,
        /// Deterministic output for the same seed value.
        pub random_seed: Option<i64>,
        /// 0 = pure score order, 1 = heavy shuffle among good candidates (default 0.3).
        pub variety: Option<f32>,
        /// Songs (from any source) to find similar songs for (Last.fm's similar tracks, else
        /// Deezer's artist radio). Track seeds count too. With no seeds, the radio is only these.
        pub similar_to: Option<Vec<SongRef>>,
        /// Only tracks from these years (inclusive). Music you don't have is left out (no year known).
        pub year_from: Option<i32>,
        pub year_to: Option<i32>,
    }

    /// One contribution to a track's score.
    pub struct Reason {
        /// Feature key (matches a `RadioWeights` field).
        pub feature: String,
        /// Human-readable, e.g. "Shares shoegaze, dream pop".
        pub label: String,
        /// weight × value, the amount this feature added to the score.
        pub contribution: f32,
        /// Raw feature value 0..1 before weighting.
        pub value: f32,
    }

    pub struct RadioTrack {
        pub track: Option<TrackSummary>,
        pub remote: Option<RemoteTrack>,
        pub score: f32,
        pub reasons: Vec<Reason>,
    }

    pub struct WeightedArtist {
        pub artist: ArtistRef,
        pub weight: f32,
        pub why: String,
    }

    pub struct YearRange {
        pub from: i32,
        pub to: i32,
    }

    /// What the engine derived from the seeds.
    pub struct SeedProfile {
        pub labels: Vec<String>,
        pub genres: Vec<GenreWeight>,
        pub artists: Vec<WeightedArtist>,
        pub tags: Vec<TagRef>,
        pub era: Option<YearRange>,
    }

    pub struct FilterCount {
        pub reason: String,
        pub count: i32,
    }

    pub struct RadioExplain {
        pub profile: SeedProfile,
        pub weights: RadioWeights,
        pub candidates: i32,
        pub filtered: Vec<FilterCount>,
        pub took_ms: i32,
    }

    pub struct RadioResponse {
        pub title: String,
        pub tracks: Vec<RadioTrack>,
        pub explain: RadioExplain,
    }

    /// A pre-built radio on the home screen ("Shoegaze mix", "Rediscover 2019", …).
    pub struct MixSummary {
        pub id: String,
        pub title: String,
        pub subtitle: String,
        pub request: RadioRequest,
        pub covers: Vec<String>,
        pub color: Option<String>,
    }

    pub struct SimilarArtist {
        /// Present when the artist is in the library.
        pub artist: Option<ArtistSummary>,
        pub name: String,
        pub mbid: Option<String>,
        pub image_url: Option<String>,
        pub score: f32,
        pub reasons: Vec<Reason>,
    }

    /// A release by a library artist that the library doesn't have.
    pub struct MissingRelease {
        pub artist: ArtistRef,
        pub entry: DiscographyEntry,
    }

    /// Missing releases across the library (Discover). Discographies are fetched in the
    /// background, so the list grows as `artists_checked` approaches `artists_total`.
    pub struct MissingReleases {
        pub releases: Vec<MissingRelease>,
        pub artists_checked: i32,
        pub artists_total: i32,
    }

    /// Songs for Discover. They take a while to find: `pending` means a fresh list is being
    /// made (ask again shortly); `songs` holds the previous list meanwhile, if any.
    pub struct DiscoverSongs {
        pub songs: Vec<RadioTrack>,
        pub pending: bool,
    }

    /// "Don't recommend this again": an artist, or one of its songs when `title` is given.
    /// `undo: true` takes it back.
    #[cfg_attr(test, ts(optional_fields))]
    pub struct NotInterested {
        pub artist: String,
        pub title: Option<String>,
        #[serde(default)]
        pub undo: Option<bool>,
    }

    /// Releases to look up on the streaming providers (Discover, the ones on screen).
    pub struct LookupSourcesRequest {
        pub entry_ids: Vec<Id>,
    }

    /// A release's sources after a lookup.
    pub struct EntrySources {
        pub id: Id,
        pub sources: Vec<DiscographySource>,
    }

    pub struct SimilarArtists {
        pub in_library: Vec<SimilarArtist>,
        pub not_in_library: Vec<SimilarArtist>,
    }

    /// A named weight preset (`GET /radio/presets`).
    pub struct PresetInfo {
        pub preset: RadioPreset,
        pub weights: RadioWeights,
        pub description: String,
    }
}
