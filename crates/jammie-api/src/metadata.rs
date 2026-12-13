use crate::common::*;
use crate::library::AlbumSummary;

dto! {
    pub struct DistancePart {
        /// e.g. `tracks`, `title`, `artist`, `year`, `durations`, `track_titles`
        pub name: String,
        /// 0 = perfect, 1 = worst.
        pub value: f32,
        pub weight: f32,
    }

    pub struct TrackMapping {
        pub track_id: Id,
        pub track_title: String,
        pub matched_position: Option<String>,
        pub matched_title: Option<String>,
        pub distance: f32,
    }

    /// A MusicBrainz release the album could be.
    pub struct MatchCandidate {
        pub provider: String,
        pub release_id: String,
        pub release_group_id: Option<String>,
        pub title: String,
        pub artist: String,
        pub date: Option<String>,
        pub country: Option<String>,
        pub label: Option<String>,
        pub catalog_number: Option<String>,
        pub format: Option<String>,
        pub track_count: i32,
        pub disambiguation: Option<String>,
        /// 0..1, higher is better.
        pub score: f32,
        pub distance: Vec<DistancePart>,
        pub mapping: Vec<TrackMapping>,
        pub cover_url: Option<String>,
    }

    pub struct IdentifyResponse {
        pub candidates: Vec<MatchCandidate>,
        pub current_release_id: Option<String>,
    }

    #[cfg_attr(test, ts(optional_fields))]
    pub struct IdentifyRequest {
        /// Override search terms (manual search).
        pub artist: Option<String>,
        pub album: Option<String>,
        /// Look up a specific release id or MusicBrainz URL.
        pub release: Option<String>,
    }

    pub struct ApplyMatchRequest {
        pub release_id: String,
    }

    pub struct CoverCandidate {
        pub url: String,
        pub thumbnail_url: Option<String>,
        /// coverartarchive | embedded | folder | bandcamp | youtube | spotify | deezer | …
        pub source: String,
        pub width: Option<i32>,
        pub height: Option<i32>,
    }

    pub struct SetCoverUrl {
        pub url: String,
    }

    pub struct ReviewItem {
        pub album: AlbumSummary,
        pub candidate_count: i32,
        pub best_score: Option<f32>,
        pub reason: String,
    }

    /// Take albums out of the review queue and keep their tags as they are (`manual`, so
    /// identification leaves them alone). `undo: true` puts dismissed albums back.
    #[cfg_attr(test, ts(optional_fields))]
    pub struct DismissReviewRequest {
        pub album_ids: Vec<Id>,
        #[serde(default)]
        pub undo: Option<bool>,
    }

    pub struct DismissReviewResult {
        /// Albums whose state changed.
        pub changed: i32,
    }
}
