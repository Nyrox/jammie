-- v5: artists and songs not to recommend again ("Don't recommend this again").
-- key: the artist's name without case or punctuation (text::compact_artist_key), or that plus
-- U+0001 plus the song title's match key.
CREATE TABLE reco_blocked (
  kind        TEXT NOT NULL,   -- artist | track
  key         TEXT NOT NULL,
  label       TEXT NOT NULL,   -- as shown when it was blocked
  created_at  INTEGER NOT NULL,
  PRIMARY KEY (kind, key)
);
