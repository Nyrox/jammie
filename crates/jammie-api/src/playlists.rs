use crate::common::*;
use crate::library::TrackSummary;
use crate::radio::RadioRequest;
use crate::remote::RemoteTrack;

dto_enum! {
    pub enum PlaylistKind {
        Manual,
        /// Defined by a query-language expression, re-evaluated on read.
        Smart,
        /// Snapshot of a generated radio (can be regenerated).
        Radio,
    }

    pub enum InsertMode { Start, End, Before, After }
}

dto! {
    pub struct PlaylistSummary {
        pub id: Id,
        pub name: String,
        pub description: Option<String>,
        pub kind: PlaylistKind,
        pub track_count: i32,
        pub duration_ms: i64,
        /// Up to four album cover hashes for a mosaic.
        pub covers: Vec<String>,
        pub cover: Option<String>,
        pub pinned: bool,
        pub created_at: i64,
        pub updated_at: i64,
    }

    pub struct PlaylistItem {
        pub id: Id,
        /// Fractional index; sort ascending (byte order).
        pub position: String,
        pub added_at: i64,
        pub track: Option<TrackSummary>,
        pub remote: Option<RemoteTrack>,
    }

    pub struct PlaylistDetail {
        pub playlist: PlaylistSummary,
        pub items: Vec<PlaylistItem>,
        pub smart_query: Option<String>,
        pub smart_sort: Option<String>,
        pub smart_limit: Option<i32>,
        pub radio: Option<RadioRequest>,
    }

    #[derive(Default)]
    #[serde(default)]
    #[cfg_attr(test, ts(optional_fields))]
    pub struct CreatePlaylist {
        /// Client-generated id (offline creation). Server generates one when absent.
        pub id: Option<Id>,
        pub name: String,
        pub description: Option<String>,
        pub kind: Option<PlaylistKind>,
        pub smart_query: Option<String>,
        pub smart_sort: Option<String>,
        pub smart_limit: Option<i32>,
        pub radio: Option<RadioRequest>,
        pub track_ids: Vec<Id>,
    }

    #[derive(Default)]
    #[serde(default)]
    #[cfg_attr(test, ts(optional_fields))]
    pub struct UpdatePlaylist {
        pub name: Option<String>,
        pub description: Option<String>,
        pub smart_query: Option<String>,
        pub smart_sort: Option<String>,
        pub smart_limit: Option<i32>,
        pub pinned: Option<bool>,
    }

    #[cfg_attr(test, ts(optional_fields))]
    pub struct InsertPosition {
        pub mode: InsertMode,
        /// Anchor item for before/after.
        pub item_id: Option<Id>,
    }

    #[derive(Default)]
    #[serde(default)]
    #[cfg_attr(test, ts(optional_fields))]
    pub struct AddPlaylistItems {
        pub track_ids: Vec<Id>,
        pub remote: Vec<RemoteTrack>,
        /// Default: end.
        pub at: Option<InsertPosition>,
        /// Client-generated ids for the new items (offline). Must match the item count.
        pub item_ids: Option<Vec<Id>>,
    }

    pub struct MovePlaylistItems {
        pub item_ids: Vec<Id>,
        pub at: InsertPosition,
    }

    pub struct RemovePlaylistItems {
        pub item_ids: Vec<Id>,
    }

    /// Import a playlist from Spotify / YouTube / SoundCloud / Bandcamp by URL.
    #[cfg_attr(test, ts(optional_fields))]
    pub struct ImportPlaylistRequest {
        pub url: String,
        pub name: Option<String>,
        /// Queue downloads for tracks not in the library.
        #[serde(default)]
        pub download_missing: bool,
    }
}
