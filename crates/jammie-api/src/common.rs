use std::collections::BTreeMap;

pub type Id = String;

dto_enum! {
    /// Kinds of first-class entities.
    pub enum EntityType { Artist, Album, Track, Playlist, Tag, Genre }

    /// Metadata identification state of an entity.
    pub enum MetadataState {
        /// Not yet identified (enrichment queued).
        Pending,
        /// Identified automatically.
        Matched,
        /// Ambiguous — candidates waiting for the user (see `/metadata/review`).
        Review,
        /// No match found; metadata comes from tags only.
        Unmatched,
        /// Edited/confirmed by the user.
        Manual,
    }

    pub enum AlbumType { Album, Ep, Single, Compilation, Live, Soundtrack, Remix, Mixtape, Broadcast, Other }

    /// Coarse audio quality bucket of the best available source.
    pub enum QualityTier {
        /// Lossless above 16-bit/48 kHz.
        HiRes,
        Lossless,
        /// Lossy ≥ 256 kbps (or Opus ≥ 160).
        High,
        /// Lossy ≥ 128 kbps.
        Standard,
        Low,
        /// Only streamable from an external source.
        Remote,
        /// No playable source.
        None,
    }

    pub enum SortOrder { Asc, Desc }
}

/// Cursor-paginated list.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Page<T> {
    pub items: Vec<T>,
    /// Pass as `cursor` to fetch the next page. `null` = no more items.
    pub next_cursor: Option<String>,
    /// Total item count when cheaply known.
    pub total: Option<i64>,
}

dto! {
    /// Error body: `{ "error": { "code": "not_found", "message": "…" } }`.
    pub struct ApiError {
        pub error: ApiErrorBody,
    }

    pub struct ApiErrorBody {
        pub code: String,
        pub message: String,
    }

    /// Reference to an artist that may or may not be in the library.
    pub struct ArtistRef {
        pub id: Option<Id>,
        pub name: String,
    }

    /// One part of an artist credit ("A", " & ", "B", " feat. ", "C").
    pub struct CreditPart {
        pub artist_id: Option<Id>,
        pub name: String,
        pub join_phrase: String,
    }

    pub struct GenreRef {
        pub id: String,
        pub name: String,
    }

    /// Effective genre with merged weight (0..1) and contributing sources.
    pub struct GenreWeight {
        pub id: String,
        pub name: String,
        pub weight: f32,
        /// e.g. `["rym", "musicbrainz"]`
        pub sources: Vec<String>,
    }

    pub struct TagRef {
        pub id: Id,
        pub name: String,
        pub color: Option<String>,
    }

    pub struct ExternalLink {
        /// musicbrainz | spotify | youtube | soundcloud | bandcamp | discogs | rym | lastfm | jellyfin | deezer | wikidata | wikipedia | homepage
        pub provider: String,
        pub external_id: String,
        pub url: Option<String>,
        pub confidence: f32,
        pub verified: bool,
    }

    pub struct QualityBadge {
        pub tier: QualityTier,
        pub codec: Option<String>,
        /// bits per second
        pub bitrate: Option<i32>,
        pub sample_rate: Option<i32>,
        pub bit_depth: Option<i32>,
    }

    pub struct PlayStats {
        pub play_count: i64,
        pub skip_count: i64,
        pub ms_played: i64,
        pub first_played_at: Option<i64>,
        pub last_played_at: Option<i64>,
    }

    /// Generic `{ ok, message }` result for test/ping style endpoints.
    pub struct StatusMessage {
        pub ok: bool,
        pub message: String,
    }

    /// Field → origin (`file`, `musicbrainz`, `user`, …) for the metadata editor.
    pub struct Provenance {
        pub fields: BTreeMap<String, String>,
    }
}
