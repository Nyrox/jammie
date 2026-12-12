-- v2: bookkeeping used by the server's enrichment, discography and Last.fm sync.

-- Canonical-tracklist positions the library lacks (json [MissingTrack]), filled by identification.
ALTER TABLE albums ADD COLUMN missing_tracks TEXT NOT NULL DEFAULT '[]';
-- When the artist's discography (remote_albums) was last refreshed.
ALTER TABLE artists ADD COLUMN discography_refreshed_at INTEGER;
-- Last time similar artists were fetched.
ALTER TABLE artists ADD COLUMN similar_refreshed_at INTEGER;

-- Snapshot of Last.fm loved tracks at the last successful two-way sync. Lets us tell
-- "unloved remotely" apart from "loved locally since".
CREATE TABLE lastfm_loved_snapshot (
  artist_key  TEXT NOT NULL,
  title_key   TEXT NOT NULL,
  artist      TEXT NOT NULL,
  title       TEXT NOT NULL,
  loved_at    INTEGER,
  PRIMARY KEY (artist_key, title_key)
);

-- Love/unlove actions waiting to be pushed to Last.fm.
CREATE TABLE lastfm_outbox (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  action      TEXT NOT NULL,          -- love|unlove
  artist      TEXT NOT NULL,
  title       TEXT NOT NULL,
  created_at  INTEGER NOT NULL,
  attempts    INTEGER NOT NULL DEFAULT 0
);

-- Indexes for loved lists and per-device history.
CREATE INDEX IF NOT EXISTS tracks_loved ON tracks(loved_at) WHERE loved_at IS NOT NULL;
CREATE INDEX IF NOT EXISTS albums_loved ON albums(loved_at) WHERE loved_at IS NOT NULL;
CREATE INDEX IF NOT EXISTS plays_device ON plays(device_id, started_at);
