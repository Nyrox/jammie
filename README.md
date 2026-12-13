Jammie is your own music box. 🎵

- You find songs. It looks them up on Spotify, but only to see what songs exist.
- You want a song. It goes and fetches it from Bandcamp, YouTube or SoundCloud.
- It keeps your songs in a big toy box in the cloud (S3) and writes down every song's name in a notebook (SQLite).
- It figures out what kind of music each song is: rock, jazz, sad, happy. It asks MusicBrainz, Last.fm and Discogs. It can also peek at RateYourMusic if you say it's okay.
- It plays your songs on your phone and computer and remembers where you stopped.
- It's only for you. Just one grown-up account.

The big machine part is written in Rust (crates/). The pretty buttons you press are in web/.