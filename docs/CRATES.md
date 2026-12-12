# Internal crate interfaces

The server consumes these crates through the public API sketched here. Implementations may add
helpers and extra fields, but **must provide at least these items with these shapes**. All async
fns return `jammie_core::Result<T>`. All network clients take a `reqwest::Client` built with
`jammie_core::http::build_client(&user_agent)` and use `jammie_core::http::Http` (retries,
Retry-After, throttling) and `jammie_core::cache::ProviderCache` (cache responses; MusicBrainz and
RYM entries for ≥ 30 days, search results ≤ 1 day). Every type that crosses the boundary derives
`Debug, Clone, Serialize, Deserialize`.

Rules for crate authors:
* Do **not** edit `jammie-core` or `jammie-api`. If something is missing there, add a local helper.
* Live-network tests must be `#[ignore]` (run with `cargo test -- --ignored`). Unit tests must run
  offline, using recorded fixtures in `tests/fixtures/` where parsing is non-trivial.
* Text matching uses `jammie_core::text` (`fold`, `match_key`, `clean_title`, `title_similarity`,
  `artist_similarity`, `version_markers`).

---

## `jammie-media`

```rust
pub struct MediaTools { pub ffmpeg: String, pub ffprobe: String }
impl MediaTools {
    pub fn new(ffmpeg: impl Into<String>, ffprobe: impl Into<String>) -> Self;
    pub async fn versions(&self) -> (Option<String>, Option<String>);       // ffmpeg, ffprobe
    pub async fn probe(&self, path: &Path) -> Result<Probe>;                 // lofty tags + ffprobe streams
    pub async fn fingerprint(&self, path: &Path) -> Result<Fingerprint>;     // chromaprint, first 120 s
    pub async fn loudness(&self, path: &Path) -> Result<Loudness>;           // EBU R128
    pub async fn transcode(&self, input: &Path, output: &Path, opts: &TranscodeOptions) -> Result<()>;
    pub async fn convert_download(&self, input: &Path, output: &Path, target: DownloadFormat) -> Result<()>;
}
pub struct Probe { container, codec, mime, extension, duration_ms: Option<i64>, bitrate: Option<i32>,
                   sample_rate, bit_depth, channels: Option<i32>, lossless: bool,
                   tags: TagSet, pictures: Vec<Picture> }
pub struct TagSet { /* title, artist, artists, album, album_artist, album_artists, track/disc numbers
                       and totals, date, original_date, genres, label, catalog_number, isrc, barcode,
                       comment, lyrics, bpm, key, compilation, musicbrainz ids (track, recording,
                       release, release group, artist ids, album artist ids), acoustid_id,
                       release_type, release_country, media, replaygain, sort fields, extra map */ }
pub struct Picture { pub mime: String, pub kind: PictureKind, pub data: Vec<u8> }
pub struct Fingerprint { pub fingerprint: String /* AcoustID compressed base64 */, pub duration_secs: u32 }
pub struct Loudness { pub integrated_lufs: f32, pub true_peak_dbtp: f32, pub gain_db: f32 /* -18 LUFS ref */ , pub peak: f32 }
pub enum TranscodeCodec { Opus, Aac, Mp3 }  pub struct TranscodeOptions { codec, bitrate_kbps: u32 }
pub fn write_tags(path: &Path, tags: &TagSet, cover: Option<&Picture>) -> Result<()>;
pub fn is_audio_file(path: &Path) -> bool;
pub fn quality_score(codec: &str, lossless: bool, bitrate: Option<i32>, sample_rate: Option<i32>, bit_depth: Option<i32>) -> i32;
pub fn quality_tier(...) -> jammie_api::QualityTier;
pub async fn sha256_file(path: &Path) -> Result<(String, u64)>;
pub mod artwork { process(bytes) -> Result<Artwork{ ext, mime, width, height, color }>, resize(bytes, max_px, Format) -> Result<Vec<u8>> }
```

---

## `jammie-metadata`

```rust
// MusicBrainz — 1 req/s global throttle, cache 30 days.
pub struct MusicBrainz;
impl MusicBrainz {
    pub fn new(client: reqwest::Client, cache: ProviderCache) -> Self;
    pub async fn release(&self, id: &str) -> Result<MbRelease>;              // inc=recordings+artist-credits+release-groups+labels+media+genres+tags+isrcs+url-rels
    pub async fn release_group(&self, id: &str) -> Result<MbReleaseGroup>;  // inc=genres+tags+releases+artist-credits+url-rels
    pub async fn recording(&self, id: &str) -> Result<MbRecording>;         // inc=releases+artist-credits+isrcs+genres+tags
    pub async fn artist(&self, id: &str) -> Result<MbArtist>;               // inc=genres+tags+url-rels+aliases
    pub async fn artist_release_groups(&self, artist_id: &str) -> Result<Vec<MbReleaseGroupSummary>>; // all pages
    pub async fn search_releases(&self, artist: &str, album: &str, track_count: Option<usize>, limit: usize) -> Result<Vec<MbReleaseSummary>>;
    pub async fn search_recordings(&self, artist: &str, title: &str, limit: usize) -> Result<Vec<MbRecordingSummary>>;
    pub async fn search_artists(&self, name: &str, limit: usize) -> Result<Vec<MbArtistSummary>>;
}
// MbRelease: id, title, date, country, status, barcode, disambiguation, artist_credit: Vec<MbCredit{artist_id,name,join_phrase}>,
//   release_group: MbReleaseGroupSummary{id,title,primary_type,secondary_types,first_release_date}, labels: Vec<(label, catno)>,
//   media: Vec<MbMedium{position, format, title, tracks: Vec<MbTrack{id, position, number, title, length_ms, recording_id, artist_credit, isrcs}>}>,
//   genres: Vec<(name, count)>, tags: Vec<(name, count)>, urls: Vec<(type, url)>
// MbArtist: id, name, sort_name, kind, country, disambiguation, begin, end, genres, tags, urls, aliases (incl. locale-primary)

pub struct AcoustId;  impl { new(client, api_key); lookup(fingerprint, duration_secs) -> Result<Vec<AcoustIdMatch{ id, score, recordings: Vec<AcoustIdRecording{ id, title, duration_ms, artists, release_group_ids, release_ids }> }>> }

pub struct CoverArtArchive; impl { new(client); release_images(release_id) -> Result<Vec<CoverImage{url, thumbnail_url, front, width?, height?}>>;
                                   release_group_front(rg_id) -> Result<Option<CoverImage>>; fetch(url) -> Result<Vec<u8>> }

pub struct LastFm; impl {
    new(client, cache, api_key: String, api_secret: Option<String>);
    artist_info(name, mbid: Option<&str>) -> Result<LfmArtistInfo{ name, mbid, url, bio_summary, bio, listeners, playcount, tags: Vec<(String,u32)> }>;
    similar_artists(name, mbid, limit) -> Result<Vec<LfmSimilar{ name, mbid, score /*0..1*/, url }>>;
    artist_top_tags / album_top_tags(artist, album) / track_top_tags(artist, track) -> Result<Vec<(String, u32)>>;
    artist_top_tracks(name, limit) -> Result<Vec<LfmTrack{ name, artist, mbid, playcount, listeners, url, duration_ms }>>;
    similar_tracks(artist, track, limit) -> Result<Vec<LfmTrack + score>>;
    auth_url(callback: &str) -> String;  get_session(token) -> Result<LfmSession{ name, key }>;
    scrobble(sk, &[Scrobble{ artist, track, album, album_artist, timestamp_secs, duration_secs, mbid }]) -> Result<()>;  // batches of 50
    now_playing(sk, &Scrobble) -> Result<()>;  love(sk, artist, track) / unlove(...) -> Result<()>;
    loved_tracks(user) -> Result<Vec<LfmLoved{ artist, title, mbid, loved_at_ms }>>;
}

pub struct Discogs; impl { new(client, cache, token); find_release(artist, title, year) -> Result<Option<DiscogsRelease{ id, master_id, title, year, genres, styles, url, cover_url }>> }

pub struct Deezer; impl { new(client, cache); artist_image(name) -> Result<Option<String>>; album_cover(artist, album) -> Result<Option<String>> }

pub struct Wikidata; impl { new(client, cache); entity_image(qid) -> Result<Option<String>>; wikipedia_extract(qid, lang) -> Result<Option<(String /*text*/, String /*url*/)>> }

// RateYourMusic — opt-in; min interval configurable (≥ 10 s); cookie optional; cache forever.
pub struct Rym; impl {
    new(client, cache, cookie: Option<String>, min_interval: Duration);
    find_album(artist, album, year: Option<i32>) -> Result<Option<RymRelease>>;
    release_by_url(url) -> Result<RymRelease>;   // { url, title, artist, year, primary_genres, secondary_genres, descriptors, rating, ratings_count }
    find_artist(name) -> Result<Option<RymArtist{ url, name, genres }>>;
    // Detect Cloudflare challenges → Error::Upstream("rym blocked: …") — never hammer.
}

pub mod genres {
    pub struct GenreDef { pub slug: &'static str, pub name: &'static str, pub parent: Option<&'static str>, pub aliases: &'static [&'static str] }
    pub fn builtin() -> &'static [GenreDef];                 // ≥ 400 genres in a tree (rock › alternative rock › shoegaze …)
    pub fn canonicalize(tag: &str) -> Option<&'static GenreDef>;   // "hiphop", "Hip Hop", "hip-hop" → hip-hop
    pub fn is_junk_tag(tag: &str) -> bool;                   // "seen live", "favorites", "female vocalists", years, "awesome"
}

pub mod matcher {   // beets-style album identification
    pub struct LocalAlbum { title, artist, year: Option<i32>, track_count, tracks: Vec<LocalTrack{ key: String, title, artist, duration_ms: Option<i64>, disc: i32, number: Option<i32>, mb_recording_id: Option<String> }>, mb_release_id: Option<String>, mb_release_group_id: Option<String>, barcode, catalog_number, label }
    pub struct ReleaseMatch { release: MbRelease, score: f32 /*0..1*/, distance: Vec<DistancePart{name, value, weight}>, mapping: Vec<TrackAssignment{ local_key, disc, position, mb_track_id, recording_id, title, distance }>, extra_local: Vec<String>, missing: Vec<(i32 disc, i32 position, String title)> }
    pub fn score_release(local: &LocalAlbum, release: &MbRelease) -> ReleaseMatch;
    pub async fn identify(mb: &MusicBrainz, acoustid: Option<&AcoustId>, local: &LocalAlbum, fingerprints: &[(String /*key*/, String /*fp*/, u32 /*secs*/)], limit: usize) -> Result<Vec<ReleaseMatch>>;
}
```

---

## `jammie-sources`

May depend on `jammie-api` for `RemoteProvider`, `RemoteTrack`, `RemoteAlbum`, `RemoteArtist`,
`RemoteArtistDetail`, `ProviderResults`, `RemoteSearchResponse`, `ResolvedTrack`, `ResolvedAlbum`.

```rust
pub enum UrlKind { Track, Album, Artist, Playlist }
pub struct ParsedUrl { pub provider: RemoteProvider, pub kind: UrlKind, pub id: String }
pub struct RemotePlaylist { pub provider, pub id, pub url, pub title, pub description: Option<String>, pub artwork_url: Option<String>, pub tracks: Vec<RemoteTrack> }
pub struct SearchKinds { pub tracks: bool, pub albums: bool, pub artists: bool }

#[async_trait]
pub trait Provider: Send + Sync {
    fn kind(&self) -> RemoteProvider;
    fn parse_url(&self, url: &str) -> Option<ParsedUrl>;
    async fn search(&self, q: &str, kinds: SearchKinds, limit: usize) -> Result<ProviderResults>;
    async fn track(&self, id: &str) -> Result<RemoteTrack>;
    async fn album(&self, id: &str) -> Result<RemoteAlbum>;              // with tracks
    async fn artist(&self, id: &str) -> Result<RemoteArtistDetail>;      // discography + top tracks
    async fn playlist(&self, id: &str) -> Result<RemotePlaylist>;
}

pub struct YouTubeMusic;  // InnerTube (music.youtube.com/youtubei/v1, WEB_REMIX) — search songs/albums/artists, album browse (MPREb_…/OLAK5uy_…), artist pages.
pub struct SoundCloud;    // api-v2 with the web player's client id (read from soundcloud.com, cached, re-read on 401); a pasted session oauth_token adds the user's own data (/me, likes, private playlists).
pub struct Bandcamp;      // bcsearch_public_api autocomplete, tralbum JSON (data-tralbum), band discography (mobile API / /music page), mp3-128 stream URLs; optional identity cookie for fan collection + purchased FLAC downloads.
pub struct Spotify;       // Web API with the connected user's token (TokenSource, PKCE) or client credentials; metadata only (search, track incl. ISRC, album, artist albums, playlist).

pub struct YtDlp;  impl {
    new(binary: String, work_dir: PathBuf, cookies_file: Option<PathBuf>);
    version() -> Option<String>;  update() -> Result<String>;   // downloads latest release binary into work_dir, switches to it
    resolve_stream(url) -> Result<ResolvedStream{ url, headers: Vec<(String,String)>, expires_at_ms: Option<i64>, codec, container, bitrate, duration_ms, filesize }>;
    download(url, dest_dir, &DownloadOptions{ format: "best"|"opus"|"m4a"|"mp3", playlist: bool }, progress: impl Fn(DownloadProgress{ index, total, fraction, title }) + Send + Sync) -> Result<Vec<DownloadedItem{ path, info: YtInfo{ id, title, track, artist, album, album_artist, track_number, release_year, uploader, duration_ms, thumbnail, webpage_url, extractor, playlist_title, playlist_index } }>>;
}

pub struct Sources { … }   // holds all providers + YtDlp; built by the server from settings
impl Sources {
    pub fn provider(&self, p: RemoteProvider) -> Option<&dyn Provider>;
    pub fn enabled(&self) -> Vec<RemoteProvider>;
    pub fn parse_url(&self, url: &str) -> Option<ParsedUrl>;
    pub async fn search_all(&self, q: &str, kinds: SearchKinds, providers: &[RemoteProvider], limit: usize) -> RemoteSearchResponse; // concurrent, per-provider errors captured
    pub async fn resolve_stream(&self, provider: RemoteProvider, id: &str) -> Result<ResolvedStream>;  // Spotify → Error::Invalid; Bandcamp: mp3-128 URL directly; YT/SC: yt-dlp, cached until expiry
    pub async fn download_track(&self, provider, id, dest, opts, progress) -> Result<Vec<DownloadedItem>>;
    pub async fn download_album(&self, provider, id, dest, opts, progress) -> Result<Vec<DownloadedItem>>;  // Bandcamp purchased → FLAC if cookie & owned
    pub fn bandcamp(&self) -> &Bandcamp; pub fn ytdlp(&self) -> &YtDlp;
}

pub mod matcher {
    pub struct TrackQuery { title, artist, album: Option<String>, duration_ms: Option<i64>, isrc: Option<String> }
    pub struct AlbumQuery { title, artist, year: Option<i32>, track_count: Option<i32> }
    pub fn score_track(q: &TrackQuery, c: &RemoteTrack) -> (f32, Vec<String>);    // reasons are human-readable
    pub fn score_album(q: &AlbumQuery, c: &RemoteAlbum) -> (f32, Vec<String>);
    pub async fn resolve_track(s: &Sources, q: &TrackQuery, providers: &[RemoteProvider], limit: usize) -> Result<Vec<ResolvedTrack>>;
    pub async fn resolve_album(s: &Sources, q: &AlbumQuery, providers: &[RemoteProvider], limit: usize) -> Result<Vec<ResolvedAlbum>>;
}
```
