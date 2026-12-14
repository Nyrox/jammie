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

### Precise genres

The merged `effective_genres` are good for browsing but let weak crowd tags through (a
Last.fm "electronic" on a metal album). To decide what genre a track *is*, recommendations
use the most precise source available (`reco/genre_vec.rs`):

1. your own genre edits (track, then album);
2. RateYourMusic's release genres (primary 1.0, secondary 0.6);
3. the main artist's own genres (yours, else RateYourMusic's), refined by the album's merged
   genres at half weight, but only merged genres in a family (same top-level genre) the
   artist's genres already have;
4. the merged genres (track, else album).

Genre reasons name the basis, e.g. "Deep House (RateYourMusic)".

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

A genre seed also becomes a hard requirement. A candidate's **genre fit** is its strongest
precise-genre weight on the seed genre or a sub-genre (× 0.9 per level below the seed); it
must be at least **0.45**. A seed genre that is only a minor tag on a track does not make
it part of that genre. Genre seeds default to the **Genre** preset.

### 2. Candidates

Up to 4,000 library tracks: tracks by seed and similar artists, tracks in the profile's
strongest genres, tracks sharing tags, and tracks you played in the same listening sessions
as the seeds. With a thin profile (new library, no metadata yet) the rest of the library is
added. Genre seeds instead take every track whose track, album or main artist carries a
seed genre, strongest first.

### 3. Filters (counted in `explain.filtered`)

Already queued (`exclude_track_ids`), another version of a queued or seed song, played within the last
`avoid_recent_hours` (default 6), rated 1½ stars or lower (unless loved), skipped more often
than finished (3+ skips), outside the seed genre, seed genre is only a minor genre (fit
< 0.45), different genre from the seeds (non-genre radios: genre similarity < 0.15 and not by
a seed artist), score ≤ 0, duplicate song (same
`song_group`, so a song on an album and a compilation counts once), artist limit reached.

### 4. Features and score

Each feature is a number (mostly 0..1) with a human-readable label:

| Feature | Value | Example reason |
|---|---|---|
| `genre` | genre seeds: the genre fit above; otherwise cosine similarity between the track's precise genres (with ancestors) and the profile | "Deep House (RateYourMusic)", "Shares shoegaze, dream pop" |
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

| Feature | Balanced | Familiar | Discovery | Deep cuts | Genre |
|---|---|---|---|---|---|
| genre | 1.4 | 1.2 | 1.5 | 1.3 | **2.0** |
| same_artist | 0.6 | 1.0 | 0.2 | 0.7 | 0.0 |
| similar_artist | 0.9 | 0.6 | 1.0 | 0.7 | 0.2 |
| co_listen | 0.7 | 1.0 | 0.3 | 0.2 | 0.2 |
| tags | 0.5 | 0.5 | 0.4 | 0.4 | 0.2 |
| rating | 0.5 | 0.9 | 0.2 | 0.3 | 0.4 |
| popularity | 0.3 | 0.8 | 0.0 | **−0.4** | 0.15 |
| freshness | 0.2 | 0.1 | 0.3 | 0.5 | 0.15 |
| era | 0.3 | 0.3 | 0.2 | 0.3 | 0.0 |
| novelty | 0.15 | 0.0 | 0.6 | 0.35 | 0.1 |

Genre carries the most weight in every preset: freshness and novelty break ties between
tracks that fit, they cannot lift an off-genre track above one that fits. In the Genre preset
everything except genre adds up to well under the gap between a perfect fit and the minimum
fit. Genre seeds use it unless another preset is chosen.

Custom weights (−2..2) override the preset. `GET /radio/presets` returns this table.

### 6. Selection

- **Variety** (0..1, default 0.3): each candidate's score is multiplied by
  `1 − variety × r`, with `r` a deterministic pseudo-random number from `random_seed` and
  the track id. Variety 0 is pure score order; the same seed always gives the same radio.
- Top N after that, respecting one version per song and the per-artist limit (default 3 per
  50 tracks).
- Reordered so the same artist doesn't play twice in a row when avoidable.
- A single track seed is played first.

### 7. Music you don't have (optional)

`discovery` (0–0.5; `include_remote: true` means 1/6) is the share of the radio for streamed
music you don't have, about half from each of:

- **songs by the radio's artists that you're missing**: their best-known songs on Last.fm
  (top ten) that the library doesn't have, up to three per artist, reason "One of X's
  best-known songs (#n on Last.fm), not in your library";
- **songs by similar artists new to you**: one best-known track each of the seed artists'
  similar artists that the library doesn't have (Last.fm top tracks, or the provider's top
  result), reasons `similar_artist` plus "Not in your library (streamed)".

The radio's artists are the seed artists, or for genre and tag seeds the artists it picked
most. Matches need a confidence of at least 0.72 on a streamable provider (YouTube,
SoundCloud, Bandcamp; never Spotify) *and* the artist asked for, so covers and bootleg
uploads by others don't count. Each artist's lookups have 12 seconds; slow ones are left out.
The radio keeps its length: fewer library tracks, with these spread evenly between them.

### 8. Endless mode (client)

The player's repeat button cycles **off → repeat all → endless**. In endless mode, whenever
fewer than 5 entries are left after the current one, the web client asks for a radio of 25
and appends it. Seeds: the radio or mix that is playing (with its preset and weights, if the
client still has them), else the album, artist, playlist, genre or tag the queue was started
from; if that yields nothing new, the last 5 library tracks in the queue. Every library track
queued so far (and everything endless mode added since the queue was started, even if removed
again) goes into `exclude_track_ids`; the client additionally drops remote tracks already
queued and songs matching a queued one by main artist + title without version notes.

## Discover: missing from your artists

`GET /recommendations/missing` lists releases by library artists that the library doesn't
have, from each artist's discography (MusicBrainz release groups plus streaming providers'
album lists). Discographies are refreshed in the background: every hour, artists whose
discography is unknown or older than 30 days are queued (most played first, at low priority).

Ordering is round-robin across artists so one prolific artist doesn't fill the page: each
artist's albums and EPs come before its singles and other releases, newest first, and every
round starts with the artists you play most (plays + 20 × loved tracks). Releases you dismiss
(here or on the artist's Discography tab) stay hidden.

**Popular songs you don't have** (`/recommendations/missing-songs`): for your 15 most played
artists (affinity 1.0 down to 0.3), their ten best-known songs on Last.fm; up to two per artist
that the library doesn't have (by artist + title, then by the matched source) are matched to a
streamable source. Score = affinity × (1 − rank/10).

**New to you** (`/recommendations/new-songs`): the recommended artists below (minus any the
library has, compared without punctuation: "Purity Filter" is "purity://filter"), one song each,
picked like radio's remote suggestions.

Without Last.fm, "missing" songs are the artist's most played songs on YouTube Music instead.
Songs are matched on YouTube Music first (where nearly all well-known songs are, with
durations), and on SoundCloud and Bandcamp only when it has no match by the right artist: far
fewer requests than searching every provider for every song.

Both song lists need dozens of lookups, so they are made in the background (hourly, and when
asked for after six hours) and served from the cache; meanwhile the previous list is returned
with `pending`. A match only counts when its artist is the one asked for, so someone else's
upload of the song (a cover, a bootleg) is skipped; radio's remote suggestions apply the same
check.

## Don't recommend this again

Right-clicking a recommended song or artist offers "Don't recommend this again" (the song, or
everything by the artist); missing releases use their own dismiss. Blocked artists and songs
(`reco_blocked`, compared without case or punctuation; a credit naming a blocked artist
counts) are left out of recommended artists, both Discover song lists and radio's music you
don't have.

## Mixes (home screen)

`GET /recommendations/mixes` builds named radio requests from the last 60 days of
listening (falling back to library composition):

- **⟨Genre⟩ mix** for your top three *specific* genres (Genre preset, variety 0.3). Genres
  are counted from each album's precise genres (so RateYourMusic's sub-genres lead when you
  have them), weighted by plays in the window plus a little library composition. Umbrella
  genres ("Rock", "Electronic") never become mixes; a sub-genre holding ≥ 40% of its parent's
  listening replaces the parent; two mixes are never a genre and its ancestor; a genre needs
  at least 25 library tracks that fit it firmly;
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
