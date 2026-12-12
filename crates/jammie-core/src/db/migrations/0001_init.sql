-- Jammie schema v1. Timestamps are unix milliseconds. IDs are ULID strings.
-- jm_now() is a custom function registered on every connection (unix ms).

-------------------------------------------------------------------------------
-- Owner / devices
-------------------------------------------------------------------------------
CREATE TABLE owner (
  id             INTEGER PRIMARY KEY CHECK (id = 1),
  username       TEXT NOT NULL,
  password_hash  TEXT NOT NULL,
  created_at     INTEGER NOT NULL,
  updated_at     INTEGER NOT NULL
);

CREATE TABLE devices (
  id             TEXT PRIMARY KEY,
  name           TEXT NOT NULL,
  platform       TEXT NOT NULL DEFAULT 'web',      -- web|desktop|android|ios|cli|other
  token_hash     TEXT NOT NULL UNIQUE,             -- hex sha256 of the bearer token
  created_at     INTEGER NOT NULL,
  last_seen_at   INTEGER,
  last_ip        TEXT,
  user_agent     TEXT,
  revoked_at     INTEGER,
  settings       TEXT NOT NULL DEFAULT '{}',       -- per-device prefs (stream/offline quality…)
  sync_cursor    INTEGER NOT NULL DEFAULT 0        -- last cursor the device acknowledged
);

-------------------------------------------------------------------------------
-- Library
-------------------------------------------------------------------------------
CREATE TABLE artists (
  id              TEXT PRIMARY KEY,
  name            TEXT NOT NULL,
  name_fold       TEXT NOT NULL,             -- text::match_key(name)
  sort_name       TEXT NOT NULL,
  sort_key        TEXT NOT NULL,
  aliases         TEXT NOT NULL DEFAULT '[]',  -- json array of alternative names (other scripts)
  disambiguation  TEXT,
  kind            TEXT,                -- person|group|orchestra|choir|character|other
  country         TEXT,
  begin_date      TEXT,
  end_date        TEXT,
  bio             TEXT,
  bio_source      TEXT,
  image_hash      TEXT,
  mbid            TEXT,
  rating          INTEGER CHECK (rating BETWEEN 0 AND 10),
  loved_at        INTEGER,
  metadata_state  TEXT NOT NULL DEFAULT 'pending',  -- pending|matched|review|unmatched|manual
  provenance      TEXT NOT NULL DEFAULT '{}',
  enriched_at     INTEGER,
  created_at      INTEGER NOT NULL,
  updated_at      INTEGER NOT NULL
);
CREATE UNIQUE INDEX artists_mbid ON artists(mbid) WHERE mbid IS NOT NULL;
CREATE INDEX artists_sort ON artists(sort_key);
CREATE INDEX artists_name_fold ON artists(name_fold);

CREATE TABLE albums (
  id                   TEXT PRIMARY KEY,
  title                TEXT NOT NULL,
  title_fold           TEXT NOT NULL,      -- text::match_key(title)
  sort_key             TEXT NOT NULL,
  artist_credit        TEXT NOT NULL,      -- display string, e.g. "A & B feat. C"
  album_type           TEXT NOT NULL DEFAULT 'album', -- album|ep|single|compilation|live|soundtrack|remix|mixtape|broadcast|other
  secondary_types      TEXT NOT NULL DEFAULT '[]',     -- json array
  release_date         TEXT,               -- YYYY | YYYY-MM | YYYY-MM-DD (original release)
  year                 INTEGER,
  label                TEXT,
  catalog_number       TEXT,
  country              TEXT,
  comment              TEXT,
  cover_hash           TEXT,
  cover_color          TEXT,               -- '#rrggbb'
  mb_release_group_id  TEXT,
  mb_release_id        TEXT,
  rating               INTEGER CHECK (rating BETWEEN 0 AND 10),
  loved_at             INTEGER,
  metadata_state       TEXT NOT NULL DEFAULT 'pending',
  provenance           TEXT NOT NULL DEFAULT '{}',
  enriched_at          INTEGER,
  added_at             INTEGER NOT NULL,
  created_at           INTEGER NOT NULL,
  updated_at           INTEGER NOT NULL
);
CREATE INDEX albums_rg ON albums(mb_release_group_id) WHERE mb_release_group_id IS NOT NULL;
CREATE INDEX albums_added ON albums(added_at);
CREATE INDEX albums_sort ON albums(sort_key);
CREATE INDEX albums_year ON albums(year);
CREATE INDEX albums_title_fold ON albums(title_fold);

CREATE TABLE album_artists (
  album_id     TEXT NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
  artist_id    TEXT NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
  position     INTEGER NOT NULL DEFAULT 0,
  join_phrase  TEXT NOT NULL DEFAULT '',
  role         TEXT NOT NULL DEFAULT 'main',  -- main|featured
  PRIMARY KEY (album_id, artist_id, role)
);
CREATE INDEX album_artists_artist ON album_artists(artist_id);

-- Editions (MusicBrainz releases) we have seen for an album. Informational.
CREATE TABLE album_editions (
  album_id       TEXT NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
  mb_release_id  TEXT NOT NULL,
  title          TEXT,
  disambiguation TEXT,
  date           TEXT,
  country        TEXT,
  format         TEXT,
  track_count    INTEGER,
  PRIMARY KEY (album_id, mb_release_id)
);

CREATE TABLE tracks (
  id               TEXT PRIMARY KEY,
  album_id         TEXT NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
  disc_number      INTEGER NOT NULL DEFAULT 1,
  disc_title       TEXT,
  track_number     INTEGER,
  title            TEXT NOT NULL,
  title_fold       TEXT NOT NULL,       -- text::match_key(title)
  sort_key         TEXT NOT NULL,
  artist_credit    TEXT NOT NULL,
  duration_ms      INTEGER,
  mb_recording_id  TEXT,
  mb_track_id      TEXT,
  isrc             TEXT,
  song_group       TEXT NOT NULL,       -- same song across albums shares this value
  is_bonus         INTEGER NOT NULL DEFAULT 0,
  edition          TEXT,
  lyrics           TEXT,
  bpm              REAL,
  musical_key      TEXT,
  rating           INTEGER CHECK (rating BETWEEN 0 AND 10),
  loved_at         INTEGER,
  metadata_state   TEXT NOT NULL DEFAULT 'pending',
  provenance       TEXT NOT NULL DEFAULT '{}',
  added_at         INTEGER NOT NULL,
  created_at       INTEGER NOT NULL,
  updated_at       INTEGER NOT NULL
);
CREATE INDEX tracks_album ON tracks(album_id, disc_number, track_number);
CREATE INDEX tracks_song_group ON tracks(song_group);
CREATE INDEX tracks_mbrec ON tracks(mb_recording_id) WHERE mb_recording_id IS NOT NULL;
CREATE INDEX tracks_isrc ON tracks(isrc) WHERE isrc IS NOT NULL;
CREATE INDEX tracks_added ON tracks(added_at);
CREATE INDEX tracks_title_fold ON tracks(title_fold);

CREATE TABLE track_artists (
  track_id     TEXT NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
  artist_id    TEXT NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
  position     INTEGER NOT NULL DEFAULT 0,
  join_phrase  TEXT NOT NULL DEFAULT '',
  role         TEXT NOT NULL DEFAULT 'main',
  PRIMARY KEY (track_id, artist_id, role)
);
CREATE INDEX track_artists_artist ON track_artists(artist_id);

-- A concrete playable instance of a track.
CREATE TABLE sources (
  id             TEXT PRIMARY KEY,
  track_id       TEXT NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
  kind           TEXT NOT NULL,          -- file|remote
  provider       TEXT NOT NULL,          -- origin: upload|folder|jellyfin|youtube|soundcloud|bandcamp|...
  external_id    TEXT,                   -- provider id (video id, soundcloud id, bandcamp track url…)
  external_url   TEXT,
  object_hash    TEXT,                   -- sha256 of the stored bytes (kind=file)
  object_key     TEXT,                   -- key in the bucket
  size_bytes     INTEGER,
  container      TEXT,
  codec          TEXT,                   -- flac|alac|wav|mp3|aac|opus|vorbis|...
  bitrate        INTEGER,                -- bits/s
  sample_rate    INTEGER,
  bit_depth      INTEGER,
  channels       INTEGER,
  lossless       INTEGER NOT NULL DEFAULT 0,
  duration_ms    INTEGER,
  fingerprint    TEXT,                   -- chromaprint (compressed, base64)
  acoustid       TEXT,
  loudness_lufs  REAL,
  track_gain_db  REAL,
  track_peak     REAL,
  original_tags  TEXT,                   -- json
  original_path  TEXT,
  quality_score  INTEGER NOT NULL DEFAULT 0,
  preferred      INTEGER NOT NULL DEFAULT 0,
  import_batch   TEXT,
  added_at       INTEGER NOT NULL
);
CREATE INDEX sources_track ON sources(track_id);
CREATE UNIQUE INDEX sources_hash ON sources(object_hash) WHERE object_hash IS NOT NULL;
CREATE UNIQUE INDEX sources_remote ON sources(provider, external_id) WHERE kind = 'remote';
CREATE INDEX sources_fingerprint ON sources(acoustid) WHERE acoustid IS NOT NULL;

CREATE TABLE external_links (
  entity_type  TEXT NOT NULL,           -- artist|album|track
  entity_id    TEXT NOT NULL,
  provider     TEXT NOT NULL,           -- musicbrainz|spotify|youtube|soundcloud|bandcamp|discogs|rym|lastfm|jellyfin|deezer|wikidata|wikipedia|homepage
  external_id  TEXT NOT NULL,
  url          TEXT,
  confidence   REAL NOT NULL DEFAULT 1.0,
  verified     INTEGER NOT NULL DEFAULT 0,
  created_at   INTEGER NOT NULL,
  PRIMARY KEY (entity_type, entity_id, provider, external_id)
);
CREATE INDEX external_links_lookup ON external_links(provider, external_id);

-- Discography entries for an artist, including albums not in the library.
CREATE TABLE remote_albums (
  id                   TEXT PRIMARY KEY,
  artist_id            TEXT NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
  title                TEXT NOT NULL,
  album_type           TEXT,
  secondary_types      TEXT NOT NULL DEFAULT '[]',
  release_date         TEXT,
  year                 INTEGER,
  mb_release_group_id  TEXT,
  cover_url            TEXT,
  track_count          INTEGER,
  library_album_id     TEXT REFERENCES albums(id) ON DELETE SET NULL,
  sources              TEXT NOT NULL DEFAULT '[]',   -- json [{provider,id,url,title,confidence,track_count}]
  dismissed            INTEGER NOT NULL DEFAULT 0,
  refreshed_at         INTEGER NOT NULL
);
CREATE INDEX remote_albums_artist ON remote_albums(artist_id);
CREATE UNIQUE INDEX remote_albums_rg ON remote_albums(artist_id, mb_release_group_id) WHERE mb_release_group_id IS NOT NULL;

-------------------------------------------------------------------------------
-- Metadata overrides & match review
-------------------------------------------------------------------------------
CREATE TABLE field_overrides (
  entity_type  TEXT NOT NULL,
  entity_id    TEXT NOT NULL,
  field        TEXT NOT NULL,
  value        TEXT,                    -- json
  updated_at   INTEGER NOT NULL,
  PRIMARY KEY (entity_type, entity_id, field)
);

CREATE TABLE match_candidates (
  entity_type  TEXT NOT NULL,
  entity_id    TEXT NOT NULL,
  provider     TEXT NOT NULL,
  external_id  TEXT NOT NULL,
  score        REAL NOT NULL,
  data         TEXT NOT NULL,           -- json summary for the review UI
  created_at   INTEGER NOT NULL,
  PRIMARY KEY (entity_type, entity_id, provider, external_id)
);

-------------------------------------------------------------------------------
-- Genres & tags
-------------------------------------------------------------------------------
CREATE TABLE genres (
  id           TEXT PRIMARY KEY,         -- slug, e.g. 'dream-pop'
  name         TEXT NOT NULL,
  parent_id    TEXT REFERENCES genres(id) ON DELETE SET NULL,
  description  TEXT,
  builtin      INTEGER NOT NULL DEFAULT 0,
  created_at   INTEGER NOT NULL
);
CREATE INDEX genres_parent ON genres(parent_id);

CREATE TABLE genre_aliases (
  alias     TEXT PRIMARY KEY,            -- folded alias
  genre_id  TEXT NOT NULL REFERENCES genres(id) ON DELETE CASCADE
);

CREATE TABLE entity_genres (
  entity_type  TEXT NOT NULL,            -- artist|album|track
  entity_id    TEXT NOT NULL,
  genre_id     TEXT NOT NULL REFERENCES genres(id) ON DELETE CASCADE,
  source       TEXT NOT NULL,            -- user|rym|musicbrainz|discogs|lastfm|file|spotify|bandcamp|jellyfin
  weight       REAL NOT NULL DEFAULT 1.0,
  is_primary   INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (entity_type, entity_id, genre_id, source)
);
CREATE INDEX entity_genres_genre ON entity_genres(genre_id);

-- Materialised merge of entity_genres (see library::genres::recompute).
CREATE TABLE effective_genres (
  entity_type  TEXT NOT NULL,
  entity_id    TEXT NOT NULL,
  genre_id     TEXT NOT NULL REFERENCES genres(id) ON DELETE CASCADE,
  weight       REAL NOT NULL,
  PRIMARY KEY (entity_type, entity_id, genre_id)
);
CREATE INDEX effective_genres_genre ON effective_genres(genre_id, entity_type);

CREATE TABLE tags (
  id          TEXT PRIMARY KEY,
  name        TEXT NOT NULL,
  name_fold   TEXT NOT NULL UNIQUE,
  color       TEXT,
  created_at  INTEGER NOT NULL,
  updated_at  INTEGER NOT NULL
);

CREATE TABLE entity_tags (
  tag_id       TEXT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  entity_type  TEXT NOT NULL,
  entity_id    TEXT NOT NULL,
  created_at   INTEGER NOT NULL,
  PRIMARY KEY (tag_id, entity_type, entity_id)
);
CREATE INDEX entity_tags_entity ON entity_tags(entity_type, entity_id);

-------------------------------------------------------------------------------
-- Similarity
-------------------------------------------------------------------------------
CREATE TABLE artist_similarity (
  artist_id        TEXT NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
  source           TEXT NOT NULL,         -- lastfm|musicbrainz|cooccurrence|genre|spotify|deezer
  other_name       TEXT NOT NULL,
  other_artist_id  TEXT REFERENCES artists(id) ON DELETE SET NULL,
  other_mbid       TEXT,
  other_image_url  TEXT,
  score            REAL NOT NULL,         -- 0..1
  updated_at       INTEGER NOT NULL,
  PRIMARY KEY (artist_id, source, other_name)
);
CREATE INDEX artist_similarity_other ON artist_similarity(other_artist_id);

-------------------------------------------------------------------------------
-- Listening
-------------------------------------------------------------------------------
CREATE TABLE plays (
  id             TEXT PRIMARY KEY,        -- client generated (idempotent)
  track_id       TEXT REFERENCES tracks(id) ON DELETE SET NULL,
  song_group     TEXT,
  album_id       TEXT,
  started_at     INTEGER NOT NULL,
  ms_played      INTEGER NOT NULL,
  duration_ms    INTEGER,
  completed      INTEGER NOT NULL DEFAULT 0,
  skipped        INTEGER NOT NULL DEFAULT 0,
  device_id      TEXT,
  context_type   TEXT,
  context_id     TEXT,
  source_kind    TEXT,
  remote         TEXT,                    -- json RemoteTrackRef when not in library
  scrobbled_at   INTEGER,
  imported_from  TEXT
);
CREATE INDEX plays_track ON plays(track_id, started_at);
CREATE INDEX plays_time ON plays(started_at);
CREATE INDEX plays_song ON plays(song_group, started_at);
CREATE INDEX plays_album ON plays(album_id, started_at);
CREATE INDEX plays_scrobble ON plays(scrobbled_at) WHERE scrobbled_at IS NULL;

CREATE TABLE track_stats (
  track_id         TEXT PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
  play_count       INTEGER NOT NULL DEFAULT 0,
  skip_count       INTEGER NOT NULL DEFAULT 0,
  imported_plays   INTEGER NOT NULL DEFAULT 0,  -- counts imported without individual events (Jellyfin)
  ms_played        INTEGER NOT NULL DEFAULT 0,
  first_played_at  INTEGER,
  last_played_at   INTEGER
);

CREATE TRIGGER plays_stats AFTER INSERT ON plays WHEN NEW.track_id IS NOT NULL BEGIN
  INSERT INTO track_stats (track_id, play_count, skip_count, ms_played, first_played_at, last_played_at)
  VALUES (NEW.track_id, NEW.completed, NEW.skipped, NEW.ms_played, NEW.started_at, NEW.started_at)
  ON CONFLICT(track_id) DO UPDATE SET
    play_count = play_count + NEW.completed,
    skip_count = skip_count + NEW.skipped,
    ms_played = ms_played + NEW.ms_played,
    first_played_at = MIN(COALESCE(first_played_at, NEW.started_at), NEW.started_at),
    last_played_at = MAX(COALESCE(last_played_at, NEW.started_at), NEW.started_at);
END;

-------------------------------------------------------------------------------
-- Playlists
-------------------------------------------------------------------------------
CREATE TABLE playlists (
  id           TEXT PRIMARY KEY,
  name         TEXT NOT NULL,
  description  TEXT,
  kind         TEXT NOT NULL DEFAULT 'manual',   -- manual|smart|radio
  smart_query  TEXT,                              -- query language string (kind=smart)
  smart_sort   TEXT,
  smart_limit  INTEGER,
  radio_spec   TEXT,                              -- json RadioRequest (kind=radio)
  cover_hash   TEXT,
  pinned       INTEGER NOT NULL DEFAULT 0,
  created_at   INTEGER NOT NULL,
  updated_at   INTEGER NOT NULL
);

CREATE TABLE playlist_items (
  id           TEXT PRIMARY KEY,
  playlist_id  TEXT NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
  position     TEXT NOT NULL,                     -- fractional index key
  track_id     TEXT REFERENCES tracks(id) ON DELETE SET NULL,
  remote       TEXT,                              -- json RemoteTrack when not in library
  added_at     INTEGER NOT NULL
);
CREATE INDEX playlist_items_order ON playlist_items(playlist_id, position);
CREATE INDEX playlist_items_track ON playlist_items(track_id);

-------------------------------------------------------------------------------
-- Jobs
-------------------------------------------------------------------------------
CREATE TABLE jobs (
  id             TEXT PRIMARY KEY,
  kind           TEXT NOT NULL,
  status         TEXT NOT NULL,          -- queued|running|done|failed|cancelled
  title          TEXT NOT NULL,
  payload        TEXT NOT NULL,
  result         TEXT,
  error          TEXT,
  progress       REAL NOT NULL DEFAULT 0,
  progress_text  TEXT,
  parent_id      TEXT,
  dedupe_key     TEXT,
  priority       INTEGER NOT NULL DEFAULT 0,
  attempts       INTEGER NOT NULL DEFAULT 0,
  max_attempts   INTEGER NOT NULL DEFAULT 3,
  run_after      INTEGER NOT NULL,
  created_at     INTEGER NOT NULL,
  started_at     INTEGER,
  finished_at    INTEGER,
  updated_at     INTEGER NOT NULL
);
CREATE INDEX jobs_queue ON jobs(status, priority DESC, run_after);
CREATE INDEX jobs_parent ON jobs(parent_id);
CREATE UNIQUE INDEX jobs_dedupe ON jobs(dedupe_key) WHERE dedupe_key IS NOT NULL AND status IN ('queued','running');

-------------------------------------------------------------------------------
-- Settings & provider cache
-------------------------------------------------------------------------------
CREATE TABLE settings (
  key         TEXT PRIMARY KEY,
  value       TEXT NOT NULL,             -- json
  updated_at  INTEGER NOT NULL
);

CREATE TABLE provider_cache (
  key         TEXT PRIMARY KEY,
  value       TEXT NOT NULL,             -- json
  fetched_at  INTEGER NOT NULL,
  expires_at  INTEGER                    -- NULL = never
);
CREATE INDEX provider_cache_expiry ON provider_cache(expires_at) WHERE expires_at IS NOT NULL;

-------------------------------------------------------------------------------
-- Sync
-------------------------------------------------------------------------------
CREATE TABLE change_log (
  seq        INTEGER PRIMARY KEY AUTOINCREMENT,
  entity     TEXT NOT NULL,
  entity_id  TEXT NOT NULL,
  op         TEXT NOT NULL,              -- upsert|delete
  at         INTEGER NOT NULL
);
CREATE UNIQUE INDEX change_log_entity ON change_log(entity, entity_id);

CREATE TABLE device_pins (
  device_id    TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
  entity_type  TEXT NOT NULL,            -- album|playlist|track|artist
  entity_id    TEXT NOT NULL,
  quality      TEXT NOT NULL DEFAULT 'original',
  created_at   INTEGER NOT NULL,
  PRIMARY KEY (device_id, entity_type, entity_id)
);

CREATE TABLE sync_ops (
  op_id        TEXT PRIMARY KEY,
  device_id    TEXT NOT NULL,
  received_at  INTEGER NOT NULL,
  result       TEXT NOT NULL
);

CREATE TABLE playback_sessions (
  device_id   TEXT PRIMARY KEY REFERENCES devices(id) ON DELETE CASCADE,
  state       TEXT NOT NULL,             -- json PlaybackState
  updated_at  INTEGER NOT NULL
);

-------------------------------------------------------------------------------
-- Search
-------------------------------------------------------------------------------
CREATE TABLE search_dirty (
  entity_type  TEXT NOT NULL,
  entity_id    TEXT NOT NULL,
  PRIMARY KEY (entity_type, entity_id)
) WITHOUT ROWID;

-- Substring / partial matching, script agnostic (works for CJK).
CREATE VIRTUAL TABLE search_fts USING fts5(
  entity_type UNINDEXED, entity_id UNINDEXED,
  name, artist, album, extra,
  tokenize = 'trigram'
);
-- Word / prefix matching for short terms.
CREATE VIRTUAL TABLE search_words USING fts5(
  entity_type UNINDEXED, entity_id UNINDEXED,
  name, artist, album, extra,
  tokenize = 'unicode61 remove_diacritics 2'
);
-- Maps entity -> rowid in both FTS tables (same rowid used in both).
CREATE TABLE search_docs (
  rowid        INTEGER PRIMARY KEY,
  entity_type  TEXT NOT NULL,
  entity_id    TEXT NOT NULL,
  UNIQUE (entity_type, entity_id)
);

-------------------------------------------------------------------------------
-- Change tracking triggers (sync feed) and search dirtiness
-------------------------------------------------------------------------------
-- Helper pattern: upsert into change_log moves the entity to the end of the feed.
CREATE TRIGGER artists_ci AFTER INSERT ON artists BEGIN
  DELETE FROM change_log WHERE entity = 'artist' AND entity_id = NEW.id;
  INSERT INTO change_log(entity, entity_id, op, at) VALUES ('artist', NEW.id, 'upsert', jm_now());
  INSERT OR IGNORE INTO search_dirty VALUES ('artist', NEW.id);
END;
CREATE TRIGGER artists_cu AFTER UPDATE ON artists BEGIN
  DELETE FROM change_log WHERE entity = 'artist' AND entity_id = NEW.id;
  INSERT INTO change_log(entity, entity_id, op, at) VALUES ('artist', NEW.id, 'upsert', jm_now());
  INSERT OR IGNORE INTO search_dirty VALUES ('artist', NEW.id);
END;
CREATE TRIGGER artists_cd AFTER DELETE ON artists BEGIN
  DELETE FROM change_log WHERE entity = 'artist' AND entity_id = OLD.id;
  INSERT INTO change_log(entity, entity_id, op, at) VALUES ('artist', OLD.id, 'delete', jm_now());
  INSERT OR IGNORE INTO search_dirty VALUES ('artist', OLD.id);
END;

CREATE TRIGGER albums_ci AFTER INSERT ON albums BEGIN
  DELETE FROM change_log WHERE entity = 'album' AND entity_id = NEW.id;
  INSERT INTO change_log(entity, entity_id, op, at) VALUES ('album', NEW.id, 'upsert', jm_now());
  INSERT OR IGNORE INTO search_dirty VALUES ('album', NEW.id);
END;
CREATE TRIGGER albums_cu AFTER UPDATE ON albums BEGIN
  DELETE FROM change_log WHERE entity = 'album' AND entity_id = NEW.id;
  INSERT INTO change_log(entity, entity_id, op, at) VALUES ('album', NEW.id, 'upsert', jm_now());
  INSERT OR IGNORE INTO search_dirty VALUES ('album', NEW.id);
  INSERT OR IGNORE INTO search_dirty SELECT 'track', id FROM tracks WHERE album_id = NEW.id AND (OLD.title IS NOT NEW.title);
END;
CREATE TRIGGER albums_cd AFTER DELETE ON albums BEGIN
  DELETE FROM change_log WHERE entity = 'album' AND entity_id = OLD.id;
  INSERT INTO change_log(entity, entity_id, op, at) VALUES ('album', OLD.id, 'delete', jm_now());
  INSERT OR IGNORE INTO search_dirty VALUES ('album', OLD.id);
END;

CREATE TRIGGER tracks_ci AFTER INSERT ON tracks BEGIN
  DELETE FROM change_log WHERE entity = 'track' AND entity_id = NEW.id;
  INSERT INTO change_log(entity, entity_id, op, at) VALUES ('track', NEW.id, 'upsert', jm_now());
  INSERT OR IGNORE INTO search_dirty VALUES ('track', NEW.id);
END;
CREATE TRIGGER tracks_cu AFTER UPDATE ON tracks BEGIN
  DELETE FROM change_log WHERE entity = 'track' AND entity_id = NEW.id;
  INSERT INTO change_log(entity, entity_id, op, at) VALUES ('track', NEW.id, 'upsert', jm_now());
  INSERT OR IGNORE INTO search_dirty VALUES ('track', NEW.id);
END;
CREATE TRIGGER tracks_cd AFTER DELETE ON tracks BEGIN
  DELETE FROM change_log WHERE entity = 'track' AND entity_id = OLD.id;
  INSERT INTO change_log(entity, entity_id, op, at) VALUES ('track', OLD.id, 'delete', jm_now());
  INSERT OR IGNORE INTO search_dirty VALUES ('track', OLD.id);
END;

-- Sources change the track's representation (quality badges, availability).
CREATE TRIGGER sources_ci AFTER INSERT ON sources BEGIN
  UPDATE tracks SET updated_at = jm_now() WHERE id = NEW.track_id;
END;
CREATE TRIGGER sources_cu AFTER UPDATE ON sources BEGIN
  UPDATE tracks SET updated_at = jm_now() WHERE id IN (NEW.track_id, OLD.track_id);
END;
CREATE TRIGGER sources_cd AFTER DELETE ON sources BEGIN
  UPDATE tracks SET updated_at = jm_now() WHERE id = OLD.track_id;
END;

CREATE TRIGGER playlists_ci AFTER INSERT ON playlists BEGIN
  DELETE FROM change_log WHERE entity = 'playlist' AND entity_id = NEW.id;
  INSERT INTO change_log(entity, entity_id, op, at) VALUES ('playlist', NEW.id, 'upsert', jm_now());
  INSERT OR IGNORE INTO search_dirty VALUES ('playlist', NEW.id);
END;
CREATE TRIGGER playlists_cu AFTER UPDATE ON playlists BEGIN
  DELETE FROM change_log WHERE entity = 'playlist' AND entity_id = NEW.id;
  INSERT INTO change_log(entity, entity_id, op, at) VALUES ('playlist', NEW.id, 'upsert', jm_now());
  INSERT OR IGNORE INTO search_dirty VALUES ('playlist', NEW.id);
END;
CREATE TRIGGER playlists_cd AFTER DELETE ON playlists BEGIN
  DELETE FROM change_log WHERE entity = 'playlist' AND entity_id = OLD.id;
  INSERT INTO change_log(entity, entity_id, op, at) VALUES ('playlist', OLD.id, 'delete', jm_now());
  INSERT OR IGNORE INTO search_dirty VALUES ('playlist', OLD.id);
END;

-- Playlist items are synced as part of their playlist (the playlist row is bumped).
CREATE TRIGGER playlist_items_ci AFTER INSERT ON playlist_items BEGIN
  UPDATE playlists SET updated_at = jm_now() WHERE id = NEW.playlist_id;
END;
CREATE TRIGGER playlist_items_cu AFTER UPDATE ON playlist_items BEGIN
  UPDATE playlists SET updated_at = jm_now() WHERE id IN (NEW.playlist_id, OLD.playlist_id);
END;
CREATE TRIGGER playlist_items_cd AFTER DELETE ON playlist_items BEGIN
  UPDATE playlists SET updated_at = jm_now() WHERE id = OLD.playlist_id;
END;

CREATE TRIGGER tags_ci AFTER INSERT ON tags BEGIN
  DELETE FROM change_log WHERE entity = 'tag' AND entity_id = NEW.id;
  INSERT INTO change_log(entity, entity_id, op, at) VALUES ('tag', NEW.id, 'upsert', jm_now());
  INSERT OR IGNORE INTO search_dirty VALUES ('tag', NEW.id);
END;
CREATE TRIGGER tags_cu AFTER UPDATE ON tags BEGIN
  DELETE FROM change_log WHERE entity = 'tag' AND entity_id = NEW.id;
  INSERT INTO change_log(entity, entity_id, op, at) VALUES ('tag', NEW.id, 'upsert', jm_now());
  INSERT OR IGNORE INTO search_dirty VALUES ('tag', NEW.id);
END;
CREATE TRIGGER tags_cd AFTER DELETE ON tags BEGIN
  DELETE FROM change_log WHERE entity = 'tag' AND entity_id = OLD.id;
  INSERT INTO change_log(entity, entity_id, op, at) VALUES ('tag', OLD.id, 'delete', jm_now());
  INSERT OR IGNORE INTO search_dirty VALUES ('tag', OLD.id);
END;

-- Tag assignments / genres / overrides bump the owning entity so its synced representation refreshes.
CREATE TRIGGER entity_tags_ci AFTER INSERT ON entity_tags BEGIN
  UPDATE artists SET updated_at = jm_now() WHERE NEW.entity_type = 'artist' AND id = NEW.entity_id;
  UPDATE albums  SET updated_at = jm_now() WHERE NEW.entity_type = 'album'  AND id = NEW.entity_id;
  UPDATE tracks  SET updated_at = jm_now() WHERE NEW.entity_type = 'track'  AND id = NEW.entity_id;
END;
CREATE TRIGGER entity_tags_cd AFTER DELETE ON entity_tags BEGIN
  UPDATE artists SET updated_at = jm_now() WHERE OLD.entity_type = 'artist' AND id = OLD.entity_id;
  UPDATE albums  SET updated_at = jm_now() WHERE OLD.entity_type = 'album'  AND id = OLD.entity_id;
  UPDATE tracks  SET updated_at = jm_now() WHERE OLD.entity_type = 'track'  AND id = OLD.entity_id;
END;
CREATE TRIGGER effective_genres_ci AFTER INSERT ON effective_genres BEGIN
  INSERT OR IGNORE INTO search_dirty VALUES (NEW.entity_type, NEW.entity_id);
END;
CREATE TRIGGER effective_genres_cd AFTER DELETE ON effective_genres BEGIN
  INSERT OR IGNORE INTO search_dirty VALUES (OLD.entity_type, OLD.entity_id);
END;
CREATE TRIGGER artist_name_cu AFTER UPDATE OF name ON artists BEGIN
  INSERT OR IGNORE INTO search_dirty SELECT 'album', album_id FROM album_artists WHERE artist_id = NEW.id;
  INSERT OR IGNORE INTO search_dirty SELECT 'track', track_id FROM track_artists WHERE artist_id = NEW.id;
END;
