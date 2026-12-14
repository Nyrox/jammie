-- v4: how popular each discography release is (Last.fm play count; 0 = not among the
-- artist's top albums), so Discover can list what's missing most popular first, and when an
-- artist's numbers were last looked up.
ALTER TABLE remote_albums ADD COLUMN popularity INTEGER;
ALTER TABLE artists ADD COLUMN popularity_refreshed_at INTEGER;
