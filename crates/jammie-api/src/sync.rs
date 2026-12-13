use crate::auth::Device;
use crate::common::*;
use crate::library::{AlbumSummary, ArtistSummary, TrackSummary};
use crate::playback::{PlayReport, StreamQuality};
use crate::playlists::{AddPlaylistItems, CreatePlaylist, MovePlaylistItems, PlaylistDetail, UpdatePlaylist};

dto_enum! {
    pub enum ChangeOp { Upsert, Delete }
    pub enum OpStatus {
        Applied,
        /// Already applied earlier (same op_id) — treat as success.
        Duplicate,
        /// Could not be applied (e.g. entity deleted); the client should drop it and refetch.
        Rejected,
    }
}

dto! {
    #[derive(Default, utoipa::IntoParams)]
    #[serde(default)]
    #[cfg_attr(test, ts(optional_fields))]
    #[into_params(parameter_in = Query)]
    pub struct ChangesQuery {
        /// Cursor from the previous response (0 = full sync).
        pub since: Option<i64>,
        pub limit: Option<u32>,
        /// Comma separated entity kinds to include: artist,album,track,playlist,tag
        pub entities: Option<String>,
    }

    pub struct AlbumSync {
        pub album: AlbumSummary,
        pub track_ids: Vec<Id>,
        pub genres: Vec<GenreRef>,
        pub tags: Vec<TagRef>,
    }

    pub struct TrackSync {
        pub track: TrackSummary,
        pub tags: Vec<TagRef>,
    }

    pub struct ArtistSync {
        pub artist: ArtistSummary,
        pub tags: Vec<TagRef>,
    }

    #[serde(tag = "type", content = "data", rename_all = "snake_case")]
    pub enum SyncPayload {
        Artist(ArtistSync),
        Album(AlbumSync),
        Track(TrackSync),
        Playlist(PlaylistDetail),
        Tag(TagRef),
    }

    pub struct Change {
        pub seq: i64,
        pub op: ChangeOp,
        /// artist | album | track | playlist | tag
        pub entity: String,
        pub id: Id,
        /// Present for upserts.
        pub payload: Option<SyncPayload>,
    }

    pub struct ChangesResponse {
        pub changes: Vec<Change>,
        /// Store and send back as `since`.
        pub cursor: i64,
        pub has_more: bool,
    }

    pub struct DevicePin {
        pub entity_type: EntityType,
        pub entity_id: Id,
        pub quality: StreamQuality,
    }

    /// A concrete file the device should hold for its pins.
    pub struct OfflineTrack {
        pub track_id: Id,
        pub quality: StreamQuality,
        /// Changes when the file to download changes (source or quality) — use as cache key.
        pub etag: String,
        pub size_bytes: Option<i64>,
        pub codec: Option<String>,
    }

    pub struct PinsResponse {
        pub pins: Vec<DevicePin>,
        pub tracks: Vec<OfflineTrack>,
        pub total_bytes: i64,
    }

    pub struct SetPins {
        pub pins: Vec<DevicePin>,
    }

    /// A mutation recorded by a client (possibly while offline).
    #[serde(tag = "action", rename_all = "snake_case")]
    pub enum SyncAction {
        SetRating { entity: EntityType, id: Id, rating: Option<u8> },
        SetLoved { entity: EntityType, id: Id, loved: bool },
        SetTags { entity: EntityType, id: Id, tags: Vec<String> },
        CreatePlaylist { playlist: CreatePlaylist },
        UpdatePlaylist { id: Id, patch: UpdatePlaylist },
        DeletePlaylist { id: Id },
        AddPlaylistItems { playlist_id: Id, items: AddPlaylistItems },
        MovePlaylistItems { playlist_id: Id, items: MovePlaylistItems },
        RemovePlaylistItems { playlist_id: Id, item_ids: Vec<Id> },
        ReportPlays { plays: Vec<PlayReport> },
        Pin { pin: DevicePin },
        Unpin { entity_type: EntityType, entity_id: Id },
    }

    pub struct SyncOp {
        /// Client-generated ULID; makes the op idempotent.
        pub op_id: Id,
        /// Client time the mutation happened (ms).
        pub at: i64,
        pub action: SyncAction,
    }

    pub struct PushRequest {
        pub ops: Vec<SyncOp>,
    }

    pub struct OpResult {
        pub op_id: Id,
        pub status: OpStatus,
        pub error: Option<String>,
    }

    pub struct PushResponse {
        pub results: Vec<OpResult>,
        /// Cursor after applying; pull from your previous cursor to receive the canonical state.
        pub cursor: i64,
    }

    pub struct SyncStatus {
        pub cursor: i64,
        pub device: Device,
        pub server_time: i64,
    }
}
