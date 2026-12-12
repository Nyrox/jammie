Implement a music server + client. Think Jellyfin + Client with additional features

## Major Features

- Stores your own music library in S3-compatible blob storage
- Browsing of artists, albums, songs and playback
- Built-in search supporting search, plaýback, and download from Youtube, Soundcloud, Bandcamp, Spotify - using user API keys/login if neccesary.
  - For music in the library, it should show you other albums by the same artist and automatically find it on different sources with the ability to listen directly from the source or download to library
- The app should understand when you have the same song/album from multiple sources
    - And be able to show them as 1 item
- Importing existing music library from Jellyfin
- Automatic metadata generation from musicbrainz with manual editing UI / overrides directly in the app
  - When downloading music from Soundcloud/YouTube this happens automatically
- Ability to add custom tags to songs and albums and rate music
- Support ratemymusic for more accurate genre detection
- Automatic generation of playlists/radios/suggestions from an artist, song or genre
  - Smart search, partial terms, genre, artist, song name, etc.
  - Powerful recommendation engine. Should not be magic. Ideally you can understand the inputs and outputs.
- Synchronisation between devices 
  - Initial client web-only, but protocol must support both native desktop app and mobile
  - Each client should support downloading music locally to work without a server connection, so it must keep its own state, but server is authoritive

## Architecture / Stack

- Backend: Rust
- Frontend: TypeScript, React, Zustand
- Single Pod deployment as a docker container; Kubernetes native
- S3 compatible storage for media
- SQLite for application storage, metadata, indexing etc.
- In-memory / on-disk caching, no external kv store

## UI Screens

Non-exhaustive list of UI patterns:

- Most played songs / albums
- List of random releases from library
- List of releases by date-added
- Artist page with albums/songs
- Similar artists from artist
- Playback / Queue management: Add tracks to front and back of queue, shuffle, repeat etc.

## Nice-to-have features

- LastFM integration (liked songs synchronisation both ways)

## Considerations

- Must support non-english artist and song names flawlessly, as well as special characters

## Development

Be opinionated and go out of your way to build a feature complete application. Don`t cut corners. Ask the operator for major architectural or design decisions. 