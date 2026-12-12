# Recommendations

Jammie's recommendations are built to be explainable. There is no trained model and no
hidden state: every list is a set of inputs you can see, ten named features with weights you
can edit, and per-item reasons that add up to the score. The code is in
`crates/jammie-server/src/reco/`.

## Inputs

| Input | Where it comes from |
|---|---|
| **Genres** | Per-source genres (`entity_genres`: you, RateYourMusic, MusicBrainz, Discogs, Bandcamp, Spotify, Last.fm, Jellyfin/file tags) merged into `effective_genres` with fixed source weights (you 1.0, RYM 1.0, MusicBrainz 0.75, Discogs 0.65, Bandcamp 0.6, Spotify 0.5, Last.fm 0.45, file tags 0.4). Your own genre edits replace everything else. Genres form a tree (664 built in), so "shoegaze" also relates to its parents. |
| **Artist similarity** | `artist_similarity`, refreshed by enrichment from Last.fm, MusicBrainz relations and co-occurrence on releases, each row with its source and a 0..1 score. |
| **Listening history** | `plays` (each play, with device and time) and `track_stats` (play/skip counts, last played, plays imported from Jellyfin). |
| **Your judgements** | Ratings (0–10, half stars), loved tracks and albums, tags. |
| **Library facts** | Release year, date added. |

Nothing leaves the server except the enrichment lookups themselves (MusicBrainz, Last.fm…).

## Radio

`POST /radio` with seeds (artists, albums, tracks, genres, tags, playlists), an optional
preset or custom weights, and options (size, variety, artist limit, avoid recently played,
include remote tracks).

### 1. Seed profile

The seeds become a profile, returned as `explain.profile`:

- **genres**: union of the seeds' genre weights; ancestors added at half weight per level;
  normalised to a maximum of 1;
- **artists**: seed artists, plus library artists similar to them (score and source kept as
  the explanation, e.g. "similar to Slowdive (lastfm 82%)");
- **tags**: tags on the seeds;
- **era**: the seeds' release-year span, padded by 3–4 years.

A genre seed also becomes a hard requirement: candidates must carry that genre or one of
its sub-genres.

### 2. Candidates

Up to 4,000 library tracks: tracks by seed and similar artists, tracks in the profile's
strongest genres, tracks sharing tags, and tracks you played in the same listening sessions
as the seeds. With a thin profile (new library, no metadata yet) the rest of the library is
added.

### 3. Filters (counted in `explain.filtered`)

Already queued, another version of a seed song, played within the last
`avoid_recent_hours` (default 6), rated 1½ stars or lower (unless loved), skipped more often
than finished (3+ skips), outside the seed genre, score ≤ 0, duplicate song (same
`song_group`, so a song on an album and a compilation counts once), artist limit reached.

### 4. Features and score

Each feature is a number (mostly 0..1) with a human-readable label:

| Feature | Value | Example reason |
|---|---|---|
| `genre` | cosine similarity between the track's genre vector (own genres, else its album's, with ancestors) and the profile | "Shares shoegaze, dream pop" |
| `same_artist` | 1 if a main artist is a seed artist | "By Slowdive" |
| `similar_artist` | best similarity score among the track's artists | "similar to Slowdive (lastfm 82%)" |
| `co_listen` | n / (n + 2), n = sessions (same device, ±45 min) shared with seed tracks | "Played alongside the seeds 3×" |
| `tags` | shared tags / min(profile tags, 3) | "Tagged night drive" |
| `rating` | loved = 1; otherwise (rating − 5) / 5 (album rating × 0.8), so low ratings are negative | "Rated ★★★★½" |
| `popularity` | plays / (plays + 5) | "Played 12×" |
| `freshness` | 1 − e^(−hours since last play / 336) (played tracks only) | "Last played 3 months ago" |
| `era` | 1 inside the profile's span, e^(−years outside / 6) beyond | "From 1994, the seeds' era" |
| `novelty` | never played = 1; else 1 / (1 + plays), or recently added (≤ 30 days) | "Added 5 days ago and never played" |

**score = Σ weight × value.** Every non-trivial contribution is returned on the track as
a `Reason { feature, label, value, contribution }`, sorted by size. The UI shows that
breakdown.

### 5. Presets

| Feature | Balanced | Familiar | Discovery | Deep cuts |
|---|---|---|---|---|
| genre | 1.0 | 0.8 | 1.0 | 0.9 |
| same_artist | 0.6 | 1.0 | 0.2 | 0.7 |
| similar_artist | 0.9 | 0.6 | 1.0 | 0.7 |
| co_listen | 0.7 | 1.0 | 0.3 | 0.2 |
| tags | 0.5 | 0.5 | 0.4 | 0.4 |
| rating | 0.5 | 0.9 | 0.2 | 0.3 |
| popularity | 0.3 | 0.8 | 0.0 | **−0.6** |
| freshness | 0.4 | 0.1 | 0.6 | 0.9 |
| era | 0.3 | 0.3 | 0.2 | 0.3 |
| novelty | 0.3 | 0.0 | 1.0 | 0.6 |

Custom weights (−2..2) override the preset. `GET /radio/presets` returns this table.

### 6. Selection

- **Variety** (0..1, default 0.3): each candidate's score is multiplied by
  `1 − variety × r`, with `r` a deterministic pseudo-random number from `random_seed` and
  the track id. Variety 0 is pure score order; the same seed always gives the same radio.
- Top N after that, respecting one version per song and the per-artist limit (default 3 per
  50 tracks).
- Reordered so the same artist doesn't play twice in a row when avoidable.
- A single track seed is played first.

### 7. Remote suggestions (optional)

With `include_remote: true`, about one in six slots may go to tracks by **similar artists
you don't have**: their best-known track (Last.fm top tracks, or the provider's top result)
is matched on a streamable provider (YouTube, SoundCloud, Bandcamp; never Spotify). It is
added only when the match confidence is at least 0.72. These are streamed, not downloaded,
and carry the reasons `similar_artist` plus "Not in your library (streamed)".

## Mixes (home screen)

`GET /recommendations/mixes` builds named radio requests from the last 60 days of
listening (falling back to library composition):

- **⟨Genre⟩ mix** for your top three genres;
- **⟨Artist⟩ radio** for your top two artists;
- **Discovery mix**, **Deep cuts** and **On repeat**: the Discovery, Deep cuts and Familiar
  presets seeded with your top five artists.

Mixes use the day as the random seed, so they stay stable for a day and change the next.
Playing a mix calls the same radio engine, with the same explanations.

## Similar artists

`GET /artists/{id}/similar` scores library artists as

```
1.0 × external similarity  +  0.5 × genre cosine (≥ 0.45)  +  0.4 × co-listening n/(n+3)
```

with each term returned as a reason. Artists you don't have are listed separately, with the
source of the similarity.

`GET /recommendations/artists` aggregates "not in your library" similar artists over your 25
most played or loved artists (affinity 1.0 for the first down to 0.3 for the last):
score = Σ similarity × affinity, with reasons such as "Similar to Low (74%)".

## Tuning

The constants live in one place per feature (`reco/radio.rs`, `reco/similar.rs`,
`reco/mixes.rs`). When changing one, update this document: the point is that anyone can
check why a track was suggested.
