use crate::common::*;
use crate::library::{AlbumSummary, ArtistSummary, TrackSummary};
use crate::playlists::PlaylistSummary;

dto_enum! {
    pub enum StatsRange { Week, Month, Quarter, Year, All }
}

dto! {
    #[derive(Default, utoipa::IntoParams)]
    #[serde(default)]
    #[ts(optional_fields)]
    #[into_params(parameter_in = Query)]
    pub struct StatsQuery {
        pub range: Option<StatsRange>,
        pub limit: Option<u32>,
    }

    pub struct TopTrack {
        pub track: TrackSummary,
        pub plays: i64,
        pub ms_played: i64,
    }

    pub struct TopAlbum {
        pub album: AlbumSummary,
        pub plays: i64,
        pub ms_played: i64,
    }

    pub struct TopArtist {
        pub artist: ArtistSummary,
        pub plays: i64,
        pub ms_played: i64,
    }

    pub struct DayStat {
        /// `YYYY-MM-DD` (server local time = UTC)
        pub day: String,
        pub plays: i64,
        pub ms_played: i64,
    }

    pub struct GenreStat {
        pub genre: GenreRef,
        pub plays: i64,
    }

    pub struct ListeningOverview {
        pub range: StatsRange,
        pub plays: i64,
        pub ms_played: i64,
        pub distinct_tracks: i64,
        pub distinct_artists: i64,
        pub skips: i64,
        pub by_day: Vec<DayStat>,
        /// 24 buckets (UTC hour).
        pub by_hour: Vec<i64>,
        pub top_genres: Vec<GenreStat>,
    }

    /// Something recently listened to, collapsed by context.
    pub struct RecentContext {
        /// album | playlist | artist | radio | track
        pub kind: String,
        pub id: Option<String>,
        pub played_at: i64,
        pub album: Option<AlbumSummary>,
        pub playlist: Option<PlaylistSummary>,
        pub artist: Option<ArtistSummary>,
        pub track: Option<TrackSummary>,
        pub label: Option<String>,
    }

    /// Everything the home screen needs in one round trip.
    pub struct HomeFeed {
        pub recently_added: Vec<AlbumSummary>,
        pub random_albums: Vec<AlbumSummary>,
        pub recent: Vec<RecentContext>,
        pub top_albums_month: Vec<TopAlbum>,
        pub top_tracks_month: Vec<TopTrack>,
        /// Highly rated / often played, but not heard in a long time.
        pub rediscover: Vec<AlbumSummary>,
        pub loved_tracks: Vec<TrackSummary>,
        pub mixes: Vec<crate::radio::MixSummary>,
    }
}
