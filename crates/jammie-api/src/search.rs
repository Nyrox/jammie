use crate::common::*;
use crate::library::{AlbumSummary, ArtistSummary, TrackSummary};
use crate::playlists::PlaylistSummary;

dto! {
    #[derive(Default, utoipa::IntoParams)]
    #[serde(default)]
    #[cfg_attr(test, ts(optional_fields))]
    #[into_params(parameter_in = Query)]
    pub struct SearchQuery {
        pub q: String,
        /// Comma separated entity types to include (default all).
        pub types: Option<String>,
        pub limit: Option<u32>,
    }

    pub struct QueryFilter {
        /// artist | album | title | genre | tag | year | rating | plays | added | played | loved | is | source | type
        pub field: String,
        /// = | > | >= | < | <= | range | contains
        pub op: String,
        pub value: String,
        pub negated: bool,
    }

    /// How the server understood the query (shown under the search box).
    pub struct ParsedQuery {
        pub terms: Vec<String>,
        pub phrases: Vec<String>,
        pub filters: Vec<QueryFilter>,
        pub sort: Option<String>,
        pub warnings: Vec<String>,
    }

    pub struct TopHit {
        pub kind: EntityType,
        pub id: String,
    }

    pub struct SearchResponse {
        pub query: ParsedQuery,
        pub top: Option<TopHit>,
        pub artists: Vec<ArtistSummary>,
        pub albums: Vec<AlbumSummary>,
        pub tracks: Vec<TrackSummary>,
        pub playlists: Vec<PlaylistSummary>,
        pub genres: Vec<GenreRef>,
        pub tags: Vec<TagRef>,
        /// True when the fuzzy fallback was used (no direct matches).
        pub fuzzy: bool,
        pub took_ms: i32,
    }

    pub struct Suggestion {
        pub kind: EntityType,
        pub id: String,
        pub label: String,
        pub sublabel: Option<String>,
        pub image: Option<String>,
    }
}
