use crate::common::*;
use crate::library::TrackSummary;
use crate::remote::RemoteTrack;

dto_enum! {
    /// Stream/download quality. `original` serves the stored file untouched; the others
    /// transcode (Opus by default, AAC for clients that ask for it).
    pub enum StreamQuality { Original, High, Medium, Low }

    /// `endless` keeps the queue going: when it runs low, the client appends a radio built
    /// from the queue's context (or its latest tracks), never repeating anything already queued.
    pub enum RepeatMode {
        Off,
        /// Repeat the whole queue. (`one` is the retired repeat-one mode, read as `all`.)
        #[serde(alias = "one")]
        All,
        Endless,
    }
}

dto! {
    /// What the server will send for a stream request (`GET /media/tracks/{id}/playback`).
    pub struct PlaybackInfo {
        pub track_id: Id,
        pub source_id: Id,
        pub url: String,
        pub mime: String,
        pub codec: String,
        pub bitrate: Option<i32>,
        pub transcoded: bool,
        pub duration_ms: Option<i64>,
        pub gain_db: Option<f32>,
        pub peak: Option<f32>,
        pub size_bytes: Option<i64>,
    }

    #[derive(Default, utoipa::IntoParams)]
    #[serde(default)]
    #[cfg_attr(test, ts(optional_fields))]
    #[into_params(parameter_in = Query)]
    pub struct StreamQuery {
        pub quality: Option<StreamQuality>,
        /// Comma separated codecs the client can decode (opus,aac,mp3,flac,vorbis,alac).
        pub codecs: Option<String>,
        /// Play a specific source instead of the best one.
        pub source: Option<String>,
        /// Media token for clients that cannot send headers/cookies.
        pub token: Option<String>,
    }

    pub struct PlayContext {
        /// album | playlist | artist | radio | search | queue | genre | tag
        pub kind: String,
        pub id: Option<String>,
    }

    /// A finished (or abandoned) listen, reported by the client. Idempotent by `id`.
    #[cfg_attr(test, ts(optional_fields))]
    pub struct PlayReport {
        /// Client-generated ULID.
        pub id: Id,
        pub track_id: Option<Id>,
        pub remote: Option<RemoteTrack>,
        pub started_at: i64,
        pub ms_played: i64,
        pub duration_ms: Option<i64>,
        /// Counted as a play (≥ 50% or ≥ 4 min) — also the scrobble rule.
        pub completed: bool,
        /// Skipped early (< 30 s and < 50%).
        pub skipped: bool,
        pub context: Option<PlayContext>,
    }

    pub struct ReportPlays {
        pub plays: Vec<PlayReport>,
    }

    pub struct ReportPlaysResult {
        pub accepted: i32,
        pub duplicates: i32,
    }

    pub struct PlayHistoryItem {
        pub id: Id,
        pub started_at: i64,
        pub ms_played: i64,
        pub completed: bool,
        pub skipped: bool,
        pub track: Option<TrackSummary>,
        pub remote: Option<RemoteTrack>,
        pub device_name: Option<String>,
        pub context: Option<PlayContext>,
    }

    /// One entry in a play queue. `uid` is unique per entry (the same track can be queued twice).
    #[cfg_attr(test, ts(optional_fields))]
    pub struct QueueEntry {
        pub uid: String,
        pub track_id: Option<Id>,
        pub remote: Option<RemoteTrack>,
        /// Inserted via "play next" (kept ahead of the regular queue).
        #[serde(default)]
        pub priority: bool,
    }

    /// Full playback state of a device. Persisted server-side so another device can resume it.
    pub struct PlaybackState {
        pub queue: Vec<QueueEntry>,
        pub index: i32,
        pub position_ms: i64,
        pub playing: bool,
        pub volume: f32,
        pub shuffle: bool,
        pub repeat: RepeatMode,
        pub context: Option<PlayContext>,
        pub updated_at: i64,
    }

    /// A device's live session as seen by other devices.
    pub struct SessionInfo {
        pub device_id: Id,
        pub device_name: String,
        pub platform: String,
        pub online: bool,
        pub state: Option<PlaybackState>,
        pub now_playing: Option<TrackSummary>,
        pub now_playing_remote: Option<RemoteTrack>,
    }

    /// Remote-control commands (Spotify-Connect style) sent to another device.
    #[serde(tag = "command", rename_all = "snake_case")]
    pub enum RemoteCommand {
        Play,
        Pause,
        Toggle,
        Next,
        Previous,
        Seek { position_ms: i64 },
        SetVolume { volume: f32 },
        SetShuffle { shuffle: bool },
        SetRepeat { repeat: RepeatMode },
        /// Replace the queue and start playing.
        PlayQueue { entries: Vec<QueueEntry>, index: i32, position_ms: i64 },
        /// Add entries to the queue (`next` = play next, else append).
        Enqueue { entries: Vec<QueueEntry>, next: bool },
        /// Ask the target to take over playback from `from_device_id` (it fetches that state).
        TakeOver { from_device_id: Id },
        /// Ask the target to stop; used when transferring away.
        Stop,
    }

    pub struct CommandRequest {
        pub command: RemoteCommand,
    }
}
