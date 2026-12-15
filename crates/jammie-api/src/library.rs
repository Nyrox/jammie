use std::collections::BTreeMap;

use crate::common::*;
use crate::remote::RemoteProvider;

dto_enum! {
    pub enum SourceKind {
        /// Audio stored in our bucket.
        File,
        /// Streamed from an external provider on demand.
        Remote,
    }

    pub enum ArtistSort { Name, Added, Played, LastPlayed, AlbumCount, TrackCount, Rating, Random }
    pub enum AlbumSort { Title, Artist, Year, Added, Played, LastPlayed, Rating, Duration, Random, Complete }
    pub enum TrackSort { Title, Artist, Album, Year, Added, Played, LastPlayed, Rating, Duration, Random }
}

dto! {
    pub struct ArtistSummary {
        pub id: Id,
        pub name: String,
        pub sort_name: String,
        pub disambiguation: Option<String>,
        /// Image hash; fetch `/api/v1/media/art/{hash}?size=…`.
        pub image: Option<String>,
        pub album_count: i32,
        pub track_count: i32,
        pub rating: Option<u8>,
        pub loved: bool,
        pub play_count: i64,
        /// Top genres (≤ 3).
        pub genres: Vec<GenreRef>,
        pub added_at: i64,
    }

    pub struct ArtistDetail {
        pub artist: ArtistSummary,
        pub kind: Option<String>,
        pub country: Option<String>,
        pub begin_date: Option<String>,
        pub end_date: Option<String>,
        pub bio: Option<String>,
        pub bio_source: Option<String>,
        pub mbid: Option<String>,
        pub genres: Vec<GenreWeight>,
        pub tags: Vec<TagRef>,
        pub links: Vec<ExternalLink>,
        /// Albums where this artist is a main credit.
        pub albums: Vec<AlbumSummary>,
        /// Albums where the artist only appears on some tracks / is featured.
        pub appears_on: Vec<AlbumSummary>,
        pub top_tracks: Vec<TrackSummary>,
        pub stats: PlayStats,
        pub metadata_state: MetadataState,
        pub overrides: Vec<String>,
        pub provenance: BTreeMap<String, String>,
    }

    pub struct AlbumSummary {
        pub id: Id,
        pub title: String,
        pub artist_credit: String,
        pub artists: Vec<ArtistRef>,
        pub album_type: AlbumType,
        pub year: Option<i32>,
        pub release_date: Option<String>,
        pub cover: Option<String>,
        /// Dominant cover colour `#rrggbb`.
        pub cover_color: Option<String>,
        pub track_count: i32,
        pub duration_ms: i64,
        pub added_at: i64,
        pub rating: Option<u8>,
        pub loved: bool,
        pub play_count: i64,
        pub quality: QualityBadge,
        /// Distinct origins of the album's sources, e.g. `["file", "youtube"]`.
        pub providers: Vec<String>,
        pub metadata_state: MetadataState,
    }

    pub struct Disc {
        pub number: i32,
        pub title: Option<String>,
        pub tracks: Vec<TrackSummary>,
    }

    /// A MusicBrainz release (edition) merged into this album.
    pub struct Edition {
        pub mb_release_id: String,
        pub title: Option<String>,
        pub disambiguation: Option<String>,
        pub date: Option<String>,
        pub country: Option<String>,
        pub format: Option<String>,
        pub track_count: Option<i32>,
    }

    /// A track the canonical tracklist has but the library lacks.
    pub struct MissingTrack {
        pub disc_number: i32,
        pub track_number: i32,
        pub title: String,
        pub duration_ms: Option<i64>,
        pub mb_recording_id: Option<String>,
    }

    pub struct AlbumDetail {
        pub album: AlbumSummary,
        pub secondary_types: Vec<String>,
        pub label: Option<String>,
        pub catalog_number: Option<String>,
        pub country: Option<String>,
        pub comment: Option<String>,
        pub mb_release_group_id: Option<String>,
        pub mb_release_id: Option<String>,
        pub discs: Vec<Disc>,
        pub genres: Vec<GenreWeight>,
        pub tags: Vec<TagRef>,
        pub links: Vec<ExternalLink>,
        pub editions: Vec<Edition>,
        pub missing_tracks: Vec<MissingTrack>,
        /// Other library albums by the same main artist (for "more by").
        pub more_by_artist: Vec<AlbumSummary>,
        pub stats: PlayStats,
        pub overrides: Vec<String>,
        pub provenance: BTreeMap<String, String>,
    }

    pub struct TrackSummary {
        pub id: Id,
        pub album_id: Id,
        pub album_title: String,
        pub album_artist_credit: String,
        pub title: String,
        pub artist_credit: String,
        pub artists: Vec<ArtistRef>,
        pub disc_number: i32,
        pub track_number: Option<i32>,
        pub duration_ms: Option<i64>,
        pub year: Option<i32>,
        pub cover: Option<String>,
        pub cover_color: Option<String>,
        pub rating: Option<u8>,
        pub loved: bool,
        pub play_count: i64,
        pub last_played_at: Option<i64>,
        pub is_bonus: bool,
        pub quality: QualityBadge,
        /// Distinct origins of this track's sources.
        pub providers: Vec<String>,
        /// ReplayGain-style gain (dB) of the source that will be played, for loudness normalisation.
        pub gain_db: Option<f32>,
        pub peak: Option<f32>,
        /// Tracks sharing this value are the same song on different albums.
        pub song_group: String,
        pub added_at: i64,
    }

    pub struct SourceInfo {
        pub id: Id,
        pub kind: SourceKind,
        /// Where it came from: upload | folder | jellyfin | youtube | soundcloud | bandcamp | …
        pub origin: String,
        pub external_id: Option<String>,
        pub external_url: Option<String>,
        pub container: Option<String>,
        pub codec: Option<String>,
        pub bitrate: Option<i32>,
        pub sample_rate: Option<i32>,
        pub bit_depth: Option<i32>,
        pub channels: Option<i32>,
        pub lossless: bool,
        pub duration_ms: Option<i64>,
        pub size_bytes: Option<i64>,
        pub quality: QualityTier,
        pub quality_score: i32,
        /// Pinned by the user as the source to play.
        pub preferred: bool,
        pub loudness_lufs: Option<f32>,
        pub gain_db: Option<f32>,
        pub has_fingerprint: bool,
        pub original_path: Option<String>,
        pub added_at: i64,
    }

    pub struct TrackDetail {
        pub track: TrackSummary,
        pub album: AlbumSummary,
        pub mb_recording_id: Option<String>,
        pub mb_track_id: Option<String>,
        pub isrc: Option<String>,
        pub lyrics: Option<String>,
        pub bpm: Option<f32>,
        pub musical_key: Option<String>,
        pub disc_title: Option<String>,
        pub edition: Option<String>,
        pub sources: Vec<SourceInfo>,
        pub genres: Vec<GenreWeight>,
        pub tags: Vec<TagRef>,
        pub links: Vec<ExternalLink>,
        /// Same song on other albums (shared `song_group`).
        pub other_appearances: Vec<TrackSummary>,
        pub stats: PlayStats,
        pub metadata_state: MetadataState,
        pub overrides: Vec<String>,
        pub provenance: BTreeMap<String, String>,
    }

    /// One sung word with its start time (word-synced lyrics).
    pub struct LyricWord {
        pub time_ms: i64,
        pub text: String,
    }

    /// A line of lyrics. `time_ms` is set for synced lyrics.
    pub struct LyricLine {
        pub time_ms: Option<i64>,
        pub text: String,
        /// Romanized (Japanese lines).
        pub romaji: Option<String>,
        /// Word timings, when the source has them.
        pub words: Vec<LyricWord>,
    }

    pub struct Lyrics {
        pub synced: bool,
        pub instrumental: bool,
        pub lines: Vec<LyricLine>,
        /// "LRCLIB" or "Tags".
        pub source: String,
    }

    /// The song to get lyrics for: a library track, or an online song by name.
    #[derive(Default, utoipa::IntoParams)]
    #[serde(default)]
    #[cfg_attr(test, ts(optional_fields))]
    #[into_params(parameter_in = Query)]
    pub struct LyricsQuery {
        pub track_id: Option<String>,
        pub title: Option<String>,
        pub artist: Option<String>,
        pub album: Option<String>,
        pub duration_ms: Option<i64>,
    }

    /// List query for artists/albums/tracks. `q` accepts the search query language as a filter.
    #[derive(Default, utoipa::IntoParams)]
    #[serde(default)]
    #[cfg_attr(test, ts(optional_fields))]
    #[into_params(parameter_in = Query)]
    pub struct ListQuery {
        pub limit: Option<u32>,
        pub cursor: Option<String>,
        pub sort: Option<String>,
        pub order: Option<SortOrder>,
        /// Filter expression, e.g. `genre:shoegaze year:1990..1995`.
        pub q: Option<String>,
        /// Seed for `sort=random` so pages are stable.
        pub seed: Option<i64>,
        /// Restrict to sort-key initial letter (`A`–`Z` or `#`).
        pub letter: Option<String>,
    }

    /// A–Z jump bar data: letter → offset of first item.
    pub struct LetterIndex {
        pub letters: Vec<LetterOffset>,
    }

    pub struct LetterOffset {
        pub letter: String,
        pub offset: i64,
    }

    /// Credit input used when editing artists of an album/track.
    #[cfg_attr(test, ts(optional_fields))]
    pub struct CreditInput {
        /// Existing artist id. When absent, the artist is looked up by name or created.
        pub artist_id: Option<Id>,
        pub name: String,
        #[serde(default)]
        pub join_phrase: String,
    }

    /// Manual edits. Every provided field becomes a user override that enrichment never touches.
    /// Send `""` to clear a text field.
    #[derive(Default)]
    #[serde(default)]
    #[cfg_attr(test, ts(optional_fields))]
    pub struct ArtistPatch {
        pub name: Option<String>,
        pub sort_name: Option<String>,
        pub disambiguation: Option<String>,
        pub kind: Option<String>,
        pub country: Option<String>,
        pub begin_date: Option<String>,
        pub end_date: Option<String>,
        pub bio: Option<String>,
        pub mbid: Option<String>,
    }

    #[derive(Default)]
    #[serde(default)]
    #[cfg_attr(test, ts(optional_fields))]
    pub struct AlbumPatch {
        pub title: Option<String>,
        pub artists: Option<Vec<CreditInput>>,
        pub album_type: Option<AlbumType>,
        pub secondary_types: Option<Vec<String>>,
        pub release_date: Option<String>,
        pub label: Option<String>,
        pub catalog_number: Option<String>,
        pub country: Option<String>,
        pub comment: Option<String>,
        pub mb_release_group_id: Option<String>,
    }

    #[derive(Default)]
    #[serde(default)]
    #[cfg_attr(test, ts(optional_fields))]
    pub struct TrackPatch {
        pub title: Option<String>,
        pub artists: Option<Vec<CreditInput>>,
        pub disc_number: Option<i32>,
        pub disc_title: Option<String>,
        pub track_number: Option<i32>,
        pub lyrics: Option<String>,
        pub bpm: Option<f32>,
        pub musical_key: Option<String>,
        pub isrc: Option<String>,
        pub mb_recording_id: Option<String>,
    }

    /// Apply the same patch to many tracks (e.g. fix the artist of a whole album).
    pub struct BulkTrackPatch {
        pub track_ids: Vec<Id>,
        pub patch: TrackPatch,
    }

    /// Merge the listed entities *into* the entity addressed by the path.
    pub struct MergeRequest {
        pub ids: Vec<Id>,
    }

    pub struct MoveSourceRequest {
        pub track_id: Id,
    }

    /// Split the listed sources off into a new track on the same album.
    pub struct SplitSourcesRequest {
        pub source_ids: Vec<Id>,
    }

    pub struct SetRating {
        /// 0..=10 (half stars), `null` clears.
        pub rating: Option<u8>,
    }

    pub struct SetLoved {
        pub loved: bool,
    }

    /// Replace the entity's tags. Unknown tag names are created.
    pub struct SetTags {
        pub tags: Vec<String>,
    }

    /// Replace the user's genre override. Empty list = remove override (automatic genres apply).
    pub struct SetGenres {
        pub genres: Vec<String>,
    }

    pub struct Tag {
        pub id: Id,
        pub name: String,
        pub color: Option<String>,
        pub artist_count: i32,
        pub album_count: i32,
        pub track_count: i32,
        pub created_at: i64,
    }

    #[cfg_attr(test, ts(optional_fields))]
    pub struct CreateTag {
        pub name: String,
        pub color: Option<String>,
    }

    #[derive(Default)]
    #[serde(default)]
    #[cfg_attr(test, ts(optional_fields))]
    pub struct UpdateTag {
        pub name: Option<String>,
        pub color: Option<String>,
    }

    pub struct TagDetail {
        pub tag: Tag,
        pub artists: Vec<ArtistSummary>,
        pub albums: Vec<AlbumSummary>,
        pub tracks: Vec<TrackSummary>,
    }

    pub struct GenreNode {
        pub id: String,
        pub name: String,
        pub parent_id: Option<String>,
        pub artist_count: i32,
        pub album_count: i32,
        pub track_count: i32,
    }

    pub struct GenreDetail {
        pub genre: GenreNode,
        pub description: Option<String>,
        /// Root first.
        pub ancestors: Vec<GenreRef>,
        pub children: Vec<GenreNode>,
        /// Genres frequently co-occurring with this one in the library.
        pub related: Vec<GenreWeight>,
        pub top_artists: Vec<ArtistSummary>,
        pub top_albums: Vec<AlbumSummary>,
        pub top_tracks: Vec<TrackSummary>,
    }

    #[cfg_attr(test, ts(optional_fields))]
    pub struct CreateGenre {
        pub name: String,
        pub parent_id: Option<String>,
    }

    #[derive(Default)]
    #[serde(default)]
    #[cfg_attr(test, ts(optional_fields))]
    pub struct UpdateGenre {
        pub name: Option<String>,
        /// `""` makes it a root genre.
        pub parent_id: Option<String>,
        pub description: Option<String>,
    }

    /// Candidate duplicates the library could not merge automatically.
    pub struct DuplicateGroup {
        pub kind: EntityType,
        pub reason: String,
        pub score: f32,
        pub items: Vec<DuplicateItem>,
    }

    pub struct DuplicateItem {
        pub id: Id,
        pub label: String,
        pub sublabel: Option<String>,
        pub cover: Option<String>,
        pub source_count: i32,
    }

    pub struct LibraryStats {
        pub artists: i64,
        pub albums: i64,
        pub tracks: i64,
        pub file_sources: i64,
        pub remote_sources: i64,
        pub total_bytes: i64,
        pub total_duration_ms: i64,
        pub lossless_tracks: i64,
        pub needs_review: i64,
        pub pending_metadata: i64,
        pub plays: i64,
    }

    /// Paste-a-link: link an external page (Bandcamp/RYM/Discogs/…) to an entity.
    pub struct AddLink {
        pub provider: String,
        pub url: String,
    }

    /// Preferred source for streaming to "remote" providers when the library has none.
    pub struct ProviderPreference {
        pub providers: Vec<RemoteProvider>,
    }
}
