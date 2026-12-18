//! MusicBrainz web service v2 client (JSON).
//!
//! * Strict global 1 request/second throttle shared by every instance (MusicBrainz etiquette).
//! * Lookups are cached for 30 days, searches for 1 day.
//! * Raw JSON is parsed leniently into clean, serialisable types (`Mb*`).

use std::sync::Arc;
use std::time::Duration;

use jammie_core::cache::ProviderCache;
use jammie_core::http::Http;
use jammie_core::throttle::Throttle;
use jammie_core::{Result, text};
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};

const BASE: &str = "https://musicbrainz.org/ws/2";
const LOOKUP_TTL: Duration = Duration::from_secs(30 * 24 * 3600);
const SEARCH_TTL: Duration = Duration::from_secs(24 * 3600);

/// One request per second across the whole process.
static THROTTLE: Lazy<Arc<Throttle>> = Lazy::new(|| Arc::new(Throttle::new(Duration::from_millis(1050))));

// ---------------------------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MbCredit {
    pub artist_id: String,
    /// Name as credited on this release/track (may differ from the canonical name).
    pub name: String,
    pub join_phrase: String,
    /// Canonical artist name.
    pub artist_name: String,
    pub sort_name: String,
    pub disambiguation: Option<String>,
}

/// Render an artist credit as a display string ("A & B feat. C").
pub fn credit_string(credits: &[MbCredit]) -> String {
    let mut s = String::new();
    for c in credits {
        s.push_str(if c.name.is_empty() { &c.artist_name } else { &c.name });
        s.push_str(&c.join_phrase);
    }
    s.trim().to_string()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MbTag {
    pub name: String,
    pub count: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MbUrl {
    /// Relationship type, e.g. `discogs`, `wikidata`, `bandcamp`, `official homepage`, `free streaming`.
    pub kind: String,
    pub url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MbReleaseGroupSummary {
    pub id: String,
    pub title: String,
    pub primary_type: Option<String>,
    pub secondary_types: Vec<String>,
    pub first_release_date: Option<String>,
    pub disambiguation: Option<String>,
    pub artist_credit: Vec<MbCredit>,
    /// Present when the release group was embedded with genres (release lookups).
    pub genres: Vec<MbTag>,
    pub tags: Vec<MbTag>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MbLabelInfo {
    pub label_id: Option<String>,
    pub name: Option<String>,
    pub catalog_number: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MbTrack {
    pub id: String,
    pub position: i32,
    /// Printed track number ("A1", "3").
    pub number: String,
    pub title: String,
    pub length_ms: Option<i64>,
    pub recording_id: String,
    pub recording_title: String,
    pub recording_disambiguation: Option<String>,
    pub artist_credit: Vec<MbCredit>,
    pub isrcs: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MbMedium {
    pub position: i32,
    pub format: Option<String>,
    pub title: Option<String>,
    pub track_count: i32,
    pub tracks: Vec<MbTrack>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MbRelease {
    pub id: String,
    pub title: String,
    pub date: Option<String>,
    pub country: Option<String>,
    pub status: Option<String>,
    pub barcode: Option<String>,
    pub disambiguation: Option<String>,
    pub packaging: Option<String>,
    pub artist_credit: Vec<MbCredit>,
    pub release_group: MbReleaseGroupSummary,
    pub labels: Vec<MbLabelInfo>,
    pub media: Vec<MbMedium>,
    pub genres: Vec<MbTag>,
    pub tags: Vec<MbTag>,
    pub urls: Vec<MbUrl>,
    /// Cover Art Archive has a front image for this release.
    pub has_front_cover: bool,
}

impl MbRelease {
    pub fn artist(&self) -> String {
        credit_string(&self.artist_credit)
    }
    pub fn track_count(&self) -> usize {
        self.media.iter().map(|m| m.tracks.len()).sum()
    }
    pub fn tracks(&self) -> impl Iterator<Item = (&MbMedium, &MbTrack)> {
        self.media.iter().flat_map(|m| m.tracks.iter().map(move |t| (m, t)))
    }
    /// Formats joined, e.g. `2×CD` or `CD + DVD`.
    pub fn format_summary(&self) -> Option<String> {
        format_summary(self.media.iter().map(|m| m.format.clone().unwrap_or_else(|| "Unknown".into())))
    }
    /// Year of this release, falling back to the release group's first release.
    pub fn year(&self) -> Option<i32> {
        self.date.as_deref().and_then(jammie_core::time::year_of)
    }
    pub fn original_year(&self) -> Option<i32> {
        self.release_group.first_release_date.as_deref().and_then(jammie_core::time::year_of).or_else(|| self.year())
    }
    /// Genres of the release merged with those of its release group (summed counts).
    pub fn all_genres(&self) -> Vec<MbTag> {
        merge_tags(&[&self.genres, &self.release_group.genres])
    }
    pub fn url(&self) -> String {
        format!("https://musicbrainz.org/release/{}", self.id)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MbReleaseSummary {
    pub id: String,
    pub title: String,
    pub date: Option<String>,
    pub country: Option<String>,
    pub status: Option<String>,
    pub barcode: Option<String>,
    pub disambiguation: Option<String>,
    pub track_count: i32,
    pub formats: Vec<String>,
    pub artist_credit: Vec<MbCredit>,
    pub release_group: Option<MbReleaseGroupSummary>,
    pub labels: Vec<MbLabelInfo>,
    /// Search relevance (0–100) when returned by a search.
    pub score: Option<i32>,
}

impl MbReleaseSummary {
    pub fn artist(&self) -> String {
        credit_string(&self.artist_credit)
    }
    pub fn format_summary(&self) -> Option<String> {
        format_summary(self.formats.iter().cloned())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MbReleaseGroup {
    pub id: String,
    pub title: String,
    pub primary_type: Option<String>,
    pub secondary_types: Vec<String>,
    pub first_release_date: Option<String>,
    pub disambiguation: Option<String>,
    pub artist_credit: Vec<MbCredit>,
    pub genres: Vec<MbTag>,
    pub tags: Vec<MbTag>,
    pub urls: Vec<MbUrl>,
    pub releases: Vec<MbReleaseSummary>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MbRecording {
    pub id: String,
    pub title: String,
    pub length_ms: Option<i64>,
    pub disambiguation: Option<String>,
    pub artist_credit: Vec<MbCredit>,
    pub isrcs: Vec<String>,
    pub genres: Vec<MbTag>,
    pub tags: Vec<MbTag>,
    pub releases: Vec<MbReleaseSummary>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MbRecordingSummary {
    pub id: String,
    pub title: String,
    pub length_ms: Option<i64>,
    pub disambiguation: Option<String>,
    pub artist_credit: Vec<MbCredit>,
    pub isrcs: Vec<String>,
    pub releases: Vec<MbReleaseSummary>,
    pub score: Option<i32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MbAlias {
    pub name: String,
    pub sort_name: Option<String>,
    pub locale: Option<String>,
    pub primary: bool,
    pub kind: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MbArtist {
    pub id: String,
    pub name: String,
    pub sort_name: String,
    /// Person | Group | Orchestra | Choir | Character | Other
    pub kind: Option<String>,
    pub gender: Option<String>,
    /// ISO 3166-1 code.
    pub country: Option<String>,
    pub area: Option<String>,
    pub begin_area: Option<String>,
    pub disambiguation: Option<String>,
    pub begin: Option<String>,
    pub end: Option<String>,
    pub ended: bool,
    pub genres: Vec<MbTag>,
    pub tags: Vec<MbTag>,
    pub urls: Vec<MbUrl>,
    pub aliases: Vec<MbAlias>,
}

impl MbArtist {
    /// First URL relationship of the given type.
    pub fn url_of(&self, kind: &str) -> Option<&str> {
        self.urls.iter().find(|u| u.kind.eq_ignore_ascii_case(kind)).map(|u| u.url.as_str())
    }
    /// Wikidata entity id (`Q…`) from the url relationships.
    pub fn wikidata_qid(&self) -> Option<String> {
        self.urls
            .iter()
            .filter(|u| u.url.contains("wikidata.org/wiki/"))
            .find_map(|u| u.url.rsplit('/').next().map(str::to_string))
            .filter(|q| q.starts_with('Q'))
    }
    /// Primary alias for a locale (e.g. "en" for an English sort/display variant).
    pub fn alias_for_locale(&self, locale: &str) -> Option<&MbAlias> {
        self.aliases
            .iter()
            .filter(|a| a.locale.as_deref().is_some_and(|l| l.eq_ignore_ascii_case(locale) || l.starts_with(&format!("{locale}_"))))
            .max_by_key(|a| a.primary)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MbArtistSummary {
    pub id: String,
    pub name: String,
    pub sort_name: String,
    pub kind: Option<String>,
    pub country: Option<String>,
    pub disambiguation: Option<String>,
    pub begin: Option<String>,
    pub end: Option<String>,
    pub score: Option<i32>,
    /// Other names (e.g. "Kanye West" for "Ye"), as search results carry them.
    #[serde(default)]
    pub aliases: Vec<String>,
}

fn format_summary(formats: impl Iterator<Item = String>) -> Option<String> {
    let mut groups: Vec<(String, usize)> = Vec::new();
    for f in formats {
        match groups.iter_mut().find(|(n, _)| *n == f) {
            Some(g) => g.1 += 1,
            None => groups.push((f, 1)),
        }
    }
    if groups.is_empty() {
        return None;
    }
    Some(
        groups
            .into_iter()
            .map(|(f, n)| if n > 1 { format!("{n}×{f}") } else { f })
            .collect::<Vec<_>>()
            .join(" + "),
    )
}

/// Merge several tag lists, summing counts per (folded) name. Sorted by count desc.
pub fn merge_tags(lists: &[&[MbTag]]) -> Vec<MbTag> {
    let mut out: Vec<MbTag> = Vec::new();
    for list in lists {
        for t in list.iter() {
            let key = text::fold(&t.name);
            match out.iter_mut().find(|o| text::fold(&o.name) == key) {
                Some(o) => o.count += t.count,
                None => out.push(t.clone()),
            }
        }
    }
    out.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    out
}

// ---------------------------------------------------------------------------------------------
// Raw JSON shapes (lenient)
// ---------------------------------------------------------------------------------------------

mod raw {
    use serde::Deserialize;

    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Artist {
        pub id: String,
        pub name: String,
        #[serde(rename = "sort-name")]
        pub sort_name: String,
        pub disambiguation: Option<String>,
        #[serde(rename = "type")]
        pub kind: Option<String>,
        pub gender: Option<String>,
        pub country: Option<String>,
        pub area: Option<Area>,
        #[serde(rename = "begin-area")]
        pub begin_area: Option<Area>,
        #[serde(rename = "life-span")]
        pub life_span: Option<LifeSpan>,
        pub genres: Vec<Tag>,
        pub tags: Vec<Tag>,
        pub relations: Vec<Relation>,
        pub aliases: Vec<Alias>,
        pub score: Option<i32>,
    }

    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Area {
        pub name: Option<String>,
    }

    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct LifeSpan {
        pub begin: Option<String>,
        pub end: Option<String>,
        pub ended: Option<bool>,
    }

    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Alias {
        pub name: String,
        #[serde(rename = "sort-name")]
        pub sort_name: Option<String>,
        pub locale: Option<String>,
        pub primary: Option<bool>,
        #[serde(rename = "type")]
        pub kind: Option<String>,
    }

    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Tag {
        pub name: String,
        pub count: Option<i64>,
    }

    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Relation {
        #[serde(rename = "type")]
        pub kind: String,
        #[serde(rename = "target-type")]
        pub target_type: Option<String>,
        pub url: Option<Url>,
    }

    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Url {
        pub resource: String,
    }

    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Credit {
        pub name: String,
        pub joinphrase: String,
        pub artist: Artist,
    }

    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct ReleaseGroup {
        pub id: String,
        pub title: String,
        #[serde(rename = "primary-type")]
        pub primary_type: Option<String>,
        #[serde(rename = "secondary-types")]
        pub secondary_types: Vec<String>,
        #[serde(rename = "first-release-date")]
        pub first_release_date: Option<String>,
        pub disambiguation: Option<String>,
        #[serde(rename = "artist-credit")]
        pub artist_credit: Vec<Credit>,
        pub genres: Vec<Tag>,
        pub tags: Vec<Tag>,
        pub relations: Vec<Relation>,
        pub releases: Vec<Release>,
        pub score: Option<i32>,
    }

    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Label {
        pub id: Option<String>,
        pub name: Option<String>,
    }

    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct LabelInfo {
        #[serde(rename = "catalog-number")]
        pub catalog_number: Option<String>,
        pub label: Option<Label>,
    }

    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Recording {
        pub id: String,
        pub title: String,
        pub length: Option<i64>,
        pub disambiguation: Option<String>,
        #[serde(rename = "artist-credit")]
        pub artist_credit: Vec<Credit>,
        pub isrcs: Vec<String>,
        pub genres: Vec<Tag>,
        pub tags: Vec<Tag>,
        pub releases: Vec<Release>,
        pub score: Option<i32>,
    }

    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Track {
        pub id: String,
        pub position: Option<i32>,
        pub number: Option<String>,
        pub title: String,
        pub length: Option<i64>,
        pub recording: Option<Recording>,
        #[serde(rename = "artist-credit")]
        pub artist_credit: Vec<Credit>,
    }

    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Medium {
        pub position: Option<i32>,
        pub format: Option<String>,
        pub title: Option<String>,
        #[serde(rename = "track-count")]
        pub track_count: Option<i32>,
        pub tracks: Vec<Track>,
        /// Search results use `track` for a partial track list.
        pub track: Vec<Track>,
    }

    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct CoverArt {
        pub front: Option<bool>,
    }

    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Release {
        pub id: String,
        pub title: String,
        pub date: Option<String>,
        pub country: Option<String>,
        pub status: Option<String>,
        pub barcode: Option<String>,
        pub disambiguation: Option<String>,
        pub packaging: Option<String>,
        #[serde(rename = "artist-credit")]
        pub artist_credit: Vec<Credit>,
        #[serde(rename = "release-group")]
        pub release_group: Option<ReleaseGroup>,
        #[serde(rename = "label-info")]
        pub label_info: Vec<LabelInfo>,
        pub media: Vec<Medium>,
        #[serde(rename = "track-count")]
        pub track_count: Option<i32>,
        pub genres: Vec<Tag>,
        pub tags: Vec<Tag>,
        pub relations: Vec<Relation>,
        #[serde(rename = "cover-art-archive")]
        pub cover_art_archive: Option<CoverArt>,
        pub score: Option<i32>,
    }

    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct ReleaseSearch {
        pub releases: Vec<Release>,
    }

    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct RecordingSearch {
        pub recordings: Vec<Recording>,
    }

    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct ArtistSearch {
        pub artists: Vec<Artist>,
    }

    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct ReleaseGroupBrowse {
        #[serde(rename = "release-group-count")]
        pub count: i64,
        #[serde(rename = "release-groups")]
        pub release_groups: Vec<ReleaseGroup>,
    }
}

fn nonempty(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn conv_tags(tags: Vec<raw::Tag>) -> Vec<MbTag> {
    let mut v: Vec<MbTag> = tags
        .into_iter()
        .filter(|t| !t.name.trim().is_empty())
        .map(|t| MbTag { name: t.name, count: t.count.unwrap_or(0).max(0) as u32 })
        .collect();
    v.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    v
}

fn conv_urls(rels: Vec<raw::Relation>) -> Vec<MbUrl> {
    rels.into_iter()
        .filter_map(|r| r.url.map(|u| MbUrl { kind: r.kind, url: u.resource }))
        .filter(|u| !u.url.is_empty())
        .collect()
}

fn conv_credits(credits: Vec<raw::Credit>) -> Vec<MbCredit> {
    credits
        .into_iter()
        .map(|c| MbCredit {
            artist_id: c.artist.id,
            name: if c.name.is_empty() { c.artist.name.clone() } else { c.name },
            join_phrase: c.joinphrase,
            sort_name: if c.artist.sort_name.is_empty() { c.artist.name.clone() } else { c.artist.sort_name },
            artist_name: c.artist.name,
            disambiguation: nonempty(c.artist.disambiguation),
        })
        .collect()
}

fn conv_rg_summary(rg: raw::ReleaseGroup) -> MbReleaseGroupSummary {
    MbReleaseGroupSummary {
        id: rg.id,
        title: rg.title,
        primary_type: nonempty(rg.primary_type),
        secondary_types: rg.secondary_types,
        first_release_date: nonempty(rg.first_release_date),
        disambiguation: nonempty(rg.disambiguation),
        artist_credit: conv_credits(rg.artist_credit),
        genres: conv_tags(rg.genres),
        tags: conv_tags(rg.tags),
    }
}

fn conv_labels(li: Vec<raw::LabelInfo>) -> Vec<MbLabelInfo> {
    li.into_iter()
        .map(|l| MbLabelInfo {
            label_id: l.label.as_ref().and_then(|x| x.id.clone()),
            name: l.label.and_then(|x| nonempty(x.name)),
            catalog_number: nonempty(l.catalog_number).filter(|c| !c.eq_ignore_ascii_case("[none]")),
        })
        .collect()
}

fn conv_track(t: raw::Track, idx: usize, release_credit: &[MbCredit]) -> MbTrack {
    let rec = t.recording.unwrap_or_default();
    let credit = if !t.artist_credit.is_empty() {
        conv_credits(t.artist_credit)
    } else if !rec.artist_credit.is_empty() {
        conv_credits(rec.artist_credit)
    } else {
        release_credit.to_vec()
    };
    MbTrack {
        position: t.position.unwrap_or(idx as i32 + 1),
        number: t.number.unwrap_or_else(|| (idx + 1).to_string()),
        title: if t.title.is_empty() { rec.title.clone() } else { t.title },
        length_ms: t.length.or(rec.length).filter(|l| *l > 0),
        recording_id: rec.id,
        recording_title: rec.title,
        recording_disambiguation: nonempty(rec.disambiguation),
        artist_credit: credit,
        isrcs: rec.isrcs,
        id: t.id,
    }
}

fn conv_release_summary(r: raw::Release) -> MbReleaseSummary {
    let formats = r.media.iter().filter_map(|m| m.format.clone()).collect();
    let media_tracks: i32 = r.media.iter().map(|m| m.track_count.unwrap_or(0)).sum();
    MbReleaseSummary {
        id: r.id,
        title: r.title,
        date: nonempty(r.date),
        country: nonempty(r.country),
        status: nonempty(r.status),
        barcode: nonempty(r.barcode),
        disambiguation: nonempty(r.disambiguation),
        track_count: r.track_count.filter(|c| *c > 0).unwrap_or(media_tracks),
        formats,
        artist_credit: conv_credits(r.artist_credit),
        release_group: r.release_group.map(conv_rg_summary),
        labels: conv_labels(r.label_info),
        score: r.score,
    }
}

fn conv_release(r: raw::Release) -> MbRelease {
    let artist_credit = conv_credits(r.artist_credit);
    let media = r
        .media
        .into_iter()
        .enumerate()
        .map(|(i, m)| {
            let tracks: Vec<raw::Track> = if m.tracks.is_empty() { m.track } else { m.tracks };
            let tracks: Vec<MbTrack> =
                tracks.into_iter().enumerate().map(|(ti, t)| conv_track(t, ti, &artist_credit)).collect();
            MbMedium {
                position: m.position.unwrap_or(i as i32 + 1),
                format: nonempty(m.format),
                title: nonempty(m.title),
                track_count: m.track_count.unwrap_or(tracks.len() as i32),
                tracks,
            }
        })
        .collect();
    MbRelease {
        id: r.id,
        title: r.title,
        date: nonempty(r.date),
        country: nonempty(r.country),
        status: nonempty(r.status),
        barcode: nonempty(r.barcode),
        disambiguation: nonempty(r.disambiguation),
        packaging: nonempty(r.packaging),
        release_group: r.release_group.map(conv_rg_summary).unwrap_or_default(),
        labels: conv_labels(r.label_info),
        media,
        genres: conv_tags(r.genres),
        tags: conv_tags(r.tags),
        urls: conv_urls(r.relations),
        has_front_cover: r.cover_art_archive.and_then(|c| c.front).unwrap_or(false),
        artist_credit,
    }
}

fn conv_release_group(rg: raw::ReleaseGroup) -> MbReleaseGroup {
    MbReleaseGroup {
        id: rg.id,
        title: rg.title,
        primary_type: nonempty(rg.primary_type),
        secondary_types: rg.secondary_types,
        first_release_date: nonempty(rg.first_release_date),
        disambiguation: nonempty(rg.disambiguation),
        artist_credit: conv_credits(rg.artist_credit),
        genres: conv_tags(rg.genres),
        tags: conv_tags(rg.tags),
        urls: conv_urls(rg.relations),
        releases: rg.releases.into_iter().map(conv_release_summary).collect(),
    }
}

fn conv_recording(r: raw::Recording) -> MbRecording {
    MbRecording {
        id: r.id,
        title: r.title,
        length_ms: r.length.filter(|l| *l > 0),
        disambiguation: nonempty(r.disambiguation),
        artist_credit: conv_credits(r.artist_credit),
        isrcs: r.isrcs,
        genres: conv_tags(r.genres),
        tags: conv_tags(r.tags),
        releases: r.releases.into_iter().map(conv_release_summary).collect(),
    }
}

fn conv_recording_summary(r: raw::Recording) -> MbRecordingSummary {
    MbRecordingSummary {
        id: r.id,
        title: r.title,
        length_ms: r.length.filter(|l| *l > 0),
        disambiguation: nonempty(r.disambiguation),
        artist_credit: conv_credits(r.artist_credit),
        isrcs: r.isrcs,
        releases: r.releases.into_iter().map(conv_release_summary).collect(),
        score: r.score,
    }
}

fn conv_artist(a: raw::Artist) -> MbArtist {
    let ls = a.life_span.unwrap_or_default();
    MbArtist {
        sort_name: if a.sort_name.is_empty() { a.name.clone() } else { a.sort_name },
        id: a.id,
        name: a.name,
        kind: nonempty(a.kind),
        gender: nonempty(a.gender),
        country: nonempty(a.country),
        area: a.area.and_then(|x| nonempty(x.name)),
        begin_area: a.begin_area.and_then(|x| nonempty(x.name)),
        disambiguation: nonempty(a.disambiguation),
        begin: nonempty(ls.begin),
        end: nonempty(ls.end),
        ended: ls.ended.unwrap_or(false),
        genres: conv_tags(a.genres),
        tags: conv_tags(a.tags),
        urls: conv_urls(a.relations),
        aliases: a
            .aliases
            .into_iter()
            .map(|x| MbAlias {
                name: x.name,
                sort_name: nonempty(x.sort_name),
                locale: nonempty(x.locale),
                primary: x.primary.unwrap_or(false),
                kind: nonempty(x.kind),
            })
            .collect(),
    }
}

fn conv_artist_summary(a: raw::Artist) -> MbArtistSummary {
    let ls = a.life_span.unwrap_or_default();
    MbArtistSummary {
        sort_name: if a.sort_name.is_empty() { a.name.clone() } else { a.sort_name },
        id: a.id,
        name: a.name,
        kind: nonempty(a.kind),
        country: nonempty(a.country),
        disambiguation: nonempty(a.disambiguation),
        begin: nonempty(ls.begin),
        end: nonempty(ls.end),
        score: a.score,
        aliases: a.aliases.into_iter().map(|x| x.name).collect(),
    }
}

// Public parse entry points (also used by tests and by callers holding raw JSON).

pub fn parse_release(json: &str) -> Result<MbRelease> {
    Ok(conv_release(crate::de::parse("musicbrainz", json)?))
}
pub fn parse_release_group(json: &str) -> Result<MbReleaseGroup> {
    Ok(conv_release_group(crate::de::parse("musicbrainz", json)?))
}
pub fn parse_recording(json: &str) -> Result<MbRecording> {
    Ok(conv_recording(crate::de::parse("musicbrainz", json)?))
}
pub fn parse_artist(json: &str) -> Result<MbArtist> {
    Ok(conv_artist(crate::de::parse("musicbrainz", json)?))
}
pub fn parse_release_search(json: &str) -> Result<Vec<MbReleaseSummary>> {
    let r: raw::ReleaseSearch = crate::de::parse("musicbrainz", json)?;
    Ok(r.releases.into_iter().map(conv_release_summary).collect())
}
pub fn parse_recording_search(json: &str) -> Result<Vec<MbRecordingSummary>> {
    let r: raw::RecordingSearch = crate::de::parse("musicbrainz", json)?;
    Ok(r.recordings.into_iter().map(conv_recording_summary).collect())
}
pub fn parse_artist_search(json: &str) -> Result<Vec<MbArtistSummary>> {
    let r: raw::ArtistSearch = crate::de::parse("musicbrainz", json)?;
    Ok(r.artists.into_iter().map(conv_artist_summary).collect())
}
fn parse_rg_browse(json: &str) -> Result<(i64, Vec<MbReleaseGroupSummary>)> {
    let r: raw::ReleaseGroupBrowse = crate::de::parse("musicbrainz", json)?;
    Ok((r.count, r.release_groups.into_iter().map(conv_rg_summary).collect()))
}

/// Does `artist` plausibly name this credit (script/accents-insensitive, any credited artist)?
fn artist_matches(artist: &str, credit: &[MbCredit]) -> bool {
    text::artist_similarity(artist, &credit_string(credit)) >= 0.85
        || credit.iter().any(|c| {
            text::artist_similarity(artist, &c.artist_name) >= 0.85 || text::artist_similarity(artist, &c.sort_name) >= 0.85
        })
}

/// Escape a term for a Lucene phrase query.
fn phrase(s: &str) -> String {
    let cleaned: String = s.chars().map(|c| if c == '"' || c == '\\' { ' ' } else { c }).collect();
    format!("\"{}\"", jammie_core::text::collapse_whitespace(&cleaned))
}

/// Escape free terms for Lucene (no quotes).
fn terms(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if "+-&|!(){}[]^\"~*?:\\/".contains(c) {
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    jammie_core::text::collapse_whitespace(&out)
}

// ---------------------------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------------------------

#[derive(Clone)]
pub struct MusicBrainz {
    http: Http,
    cache: ProviderCache,
    base: String,
}

impl MusicBrainz {
    pub fn new(client: reqwest::Client, cache: ProviderCache) -> Self {
        Self {
            http: Http::new(client, "musicbrainz").with_throttle(THROTTLE.clone()).with_retries(5),
            cache,
            base: BASE.to_string(),
        }
    }

    /// Point at a mirror (e.g. a self-hosted MusicBrainz). Mirrors are not throttled as strictly.
    pub fn with_base_url(mut self, base: impl Into<String>) -> Self {
        self.base = base.into().trim_end_matches('/').to_string();
        self
    }

    async fn get_raw(&self, path: &str, query: &[(&str, String)]) -> Result<String> {
        let url = format!("{}/{}", self.base, path);
        let mut q: Vec<(&str, String)> = query.to_vec();
        q.push(("fmt", "json".into()));
        self.http.text(|| self.http.client.get(&url).query(&q).header("Accept", "application/json")).await
    }

    pub async fn release(&self, id: &str) -> Result<MbRelease> {
        let key = format!("mb:release:{id}");
        self.cache
            .get_or_fetch(&key, Some(LOOKUP_TTL), || async {
                let body = self
                    .get_raw(
                        &format!("release/{id}"),
                        &[("inc", "recordings+artist-credits+release-groups+labels+media+genres+tags+isrcs+url-rels".into())],
                    )
                    .await?;
                parse_release(&body)
            })
            .await
    }

    pub async fn release_group(&self, id: &str) -> Result<MbReleaseGroup> {
        let key = format!("mb:release-group:{id}");
        self.cache
            .get_or_fetch(&key, Some(LOOKUP_TTL), || async {
                let body = self
                    .get_raw(
                        &format!("release-group/{id}"),
                        &[("inc", "genres+tags+releases+artist-credits+url-rels+media".into())],
                    )
                    .await?;
                parse_release_group(&body)
            })
            .await
    }

    pub async fn recording(&self, id: &str) -> Result<MbRecording> {
        let key = format!("mb:recording:{id}");
        self.cache
            .get_or_fetch(&key, Some(LOOKUP_TTL), || async {
                let body = self
                    .get_raw(&format!("recording/{id}"), &[("inc", "releases+release-groups+artist-credits+isrcs+genres+tags+media".into())])
                    .await?;
                parse_recording(&body)
            })
            .await
    }

    pub async fn artist(&self, id: &str) -> Result<MbArtist> {
        let key = format!("mb:artist:{id}");
        self.cache
            .get_or_fetch(&key, Some(LOOKUP_TTL), || async {
                let body = self.get_raw(&format!("artist/{id}"), &[("inc", "genres+tags+url-rels+aliases".into())]).await?;
                parse_artist(&body)
            })
            .await
    }

    /// Every release group credited to the artist (all pages). Cached 7 days.
    pub async fn artist_release_groups(&self, artist_id: &str) -> Result<Vec<MbReleaseGroupSummary>> {
        let key = format!("mb:artist-rgs:{artist_id}");
        self.cache
            .get_or_fetch(&key, Some(Duration::from_secs(7 * 24 * 3600)), || async {
                let mut out = Vec::new();
                let mut offset = 0i64;
                loop {
                    let body = self
                        .get_raw(
                            "release-group",
                            &[
                                ("artist", artist_id.to_string()),
                                ("limit", "100".into()),
                                ("offset", offset.to_string()),
                                ("inc", "artist-credits".into()),
                            ],
                        )
                        .await?;
                    let (count, page) = parse_rg_browse(&body)?;
                    let n = page.len() as i64;
                    out.extend(page);
                    offset += n;
                    if n == 0 || offset >= count || offset >= 2000 {
                        break;
                    }
                }
                Ok(out)
            })
            .await
    }

    /// Search releases by artist and album title. `track_count` is used as a ranking hint.
    pub async fn search_releases(
        &self,
        artist: &str,
        album: &str,
        track_count: Option<usize>,
        limit: usize,
    ) -> Result<Vec<MbReleaseSummary>> {
        let album_clean = text::clean_title(album);
        let key = format!("mb:search-release:{}|{}|{limit}", text::fold(artist), text::fold(&album_clean));
        let mut results: Vec<MbReleaseSummary> = self
            .cache
            .get_or_fetch(&key, Some(SEARCH_TTL), || async {
                let mut q = format!("release:{}", phrase(&album_clean));
                if !artist.trim().is_empty() {
                    q.push_str(&format!(" AND artist:{}", phrase(artist)));
                }
                let body = self.get_raw("release", &[("query", q), ("limit", limit.clamp(1, 100).to_string())]).await?;
                let mut res = parse_release_search(&body)?;
                if res.is_empty() {
                    // Looser: unquoted terms (handles punctuation / subtitle differences).
                    let mut q = format!("release:({})", terms(&album_clean));
                    if !artist.trim().is_empty() {
                        q.push_str(&format!(" AND artist:({})", terms(artist)));
                    }
                    let body = self.get_raw("release", &[("query", q), ("limit", limit.clamp(1, 100).to_string())]).await?;
                    res = parse_release_search(&body)?;
                }
                if res.is_empty() && !artist.trim().is_empty() {
                    // The artist may be tagged in another script ("Kino" vs "Кино"): search the
                    // title alone and keep results whose artist matches after transliteration.
                    let q = format!("release:{}", phrase(&album_clean));
                    let body = self.get_raw("release", &[("query", q), ("limit", "50".into())]).await?;
                    res = parse_release_search(&body)?
                        .into_iter()
                        .filter(|r| artist_matches(artist, &r.artist_credit))
                        .collect();
                }
                Ok(res)
            })
            .await?;
        if let Some(tc) = track_count {
            // Stable re-rank: matching track count first among equally scored results.
            results.sort_by_key(|r| {
                let s = r.score.unwrap_or(0);
                let diff = (r.track_count - tc as i32).abs().min(20);
                (-(s - diff * 2), diff)
            });
        }
        results.truncate(limit);
        Ok(results)
    }

    pub async fn search_recordings(&self, artist: &str, title: &str, limit: usize) -> Result<Vec<MbRecordingSummary>> {
        let title_clean = text::clean_title(title);
        let key = format!("mb:search-recording:{}|{}|{limit}", text::fold(artist), text::fold(&title_clean));
        self.cache
            .get_or_fetch(&key, Some(SEARCH_TTL), || async {
                let mut q = format!("recording:{}", phrase(&title_clean));
                if !artist.trim().is_empty() {
                    q.push_str(&format!(" AND artist:{}", phrase(artist)));
                }
                let body = self.get_raw("recording", &[("query", q), ("limit", limit.clamp(1, 100).to_string())]).await?;
                let mut res = parse_recording_search(&body)?;
                if res.is_empty() && !artist.trim().is_empty() {
                    let q = format!("recording:{}", phrase(&title_clean));
                    let body = self.get_raw("recording", &[("query", q), ("limit", "50".into())]).await?;
                    res = parse_recording_search(&body)?
                        .into_iter()
                        .filter(|r| artist_matches(artist, &r.artist_credit))
                        .take(limit)
                        .collect();
                }
                Ok(res)
            })
            .await
    }

    pub async fn search_artists(&self, name: &str, limit: usize) -> Result<Vec<MbArtistSummary>> {
        let key = format!("mb:search-artist:{}|{limit}", text::fold(name));
        self.cache
            .get_or_fetch(&key, Some(SEARCH_TTL), || async {
                let q = format!("artist:{} OR alias:{}", phrase(name), phrase(name));
                let body = self.get_raw("artist", &[("query", q), ("limit", limit.clamp(1, 100).to_string())]).await?;
                parse_artist_search(&body)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RELEASE: &str = include_str!("../tests/fixtures/mb_release_loveless.json");
    const RELEASE_2CD: &str = include_str!("../tests/fixtures/mb_release_loveless_2cd.json");

    #[test]
    fn parses_release() {
        let r = parse_release(RELEASE).unwrap();
        assert_eq!(r.id, "2fd724cb-63f0-4c50-a7bc-7a156d3d3f5a");
        assert_eq!(r.title, "Loveless");
        assert_eq!(r.track_count(), 11);
        assert_eq!(r.release_group.id, "cb76227e-3ac0-3002-9a10-615a5b73cc59");
        assert_eq!(r.release_group.primary_type.as_deref(), Some("Album"));
        assert_eq!(r.original_year(), Some(1991));
        let first = &r.media[0].tracks[0];
        assert_eq!(first.title, "Only Shallow");
        assert_eq!(first.recording_id, "af87f70f-14e1-452b-ba66-b3e1be7fbdf1");
        assert!(first.length_ms.unwrap() > 250_000);
        assert!(!first.isrcs.is_empty());
        assert_eq!(r.artist_credit[0].artist_name, "My Bloody Valentine");
        assert!(r.all_genres().iter().any(|g| g.name == "shoegaze"));
        assert!(r.urls.iter().any(|u| u.kind == "discogs"));
        assert_eq!(r.labels[0].name.as_deref(), Some("Creation Records"));
    }

    #[test]
    fn parses_multi_disc_release() {
        let r = parse_release(RELEASE_2CD).unwrap();
        assert_eq!(r.media.len(), 2);
        assert_eq!(r.track_count(), 22);
        assert_eq!(r.media[1].position, 2);
        assert!(r.format_summary().unwrap().contains('2') || r.format_summary().unwrap().contains('+'));
    }

    #[test]
    fn parses_artist_with_unicode() {
        let a = parse_artist(include_str!("../tests/fixtures/mb_artist_sigur_ros.json")).unwrap();
        assert_eq!(a.name, "Sigur Rós");
        assert_eq!(a.country.as_deref(), Some("IS"));
        assert_eq!(a.kind.as_deref(), Some("Group"));
        assert_eq!(a.begin.as_deref(), Some("1994-01-04"));
        assert!(a.genres.iter().any(|g| g.name.contains("post-rock")));
        assert!(!a.aliases.is_empty());
        assert!(a.wikidata_qid().is_some());
    }

    #[test]
    fn parses_searches_and_browse() {
        let rs = parse_release_search(include_str!("../tests/fixtures/mb_search_release.json")).unwrap();
        assert!(rs.len() >= 3);
        assert!(rs.iter().all(|r| r.title == "Loveless"));
        assert_eq!(rs[0].score, Some(100));
        assert!(rs[0].release_group.is_some());
        let rec = parse_recording_search(include_str!("../tests/fixtures/mb_search_recording.json")).unwrap();
        assert!(rec.iter().any(|r| r.title == "Only Shallow"));
        let ar = parse_artist_search(include_str!("../tests/fixtures/mb_search_artist.json")).unwrap();
        assert_eq!(ar[0].name, "Sigur Rós");
        let (count, rgs) = parse_rg_browse(include_str!("../tests/fixtures/mb_browse_rg.json")).unwrap();
        assert!(count > 100);
        assert_eq!(rgs.len(), 100);
        assert!(rgs.iter().any(|g| g.primary_type.as_deref() == Some("Album")));
        let rg = parse_release_group(include_str!("../tests/fixtures/mb_release_group.json")).unwrap();
        assert!(rg.releases.len() > 5);
        assert!(rg.genres.iter().any(|g| g.name == "shoegaze"));
        let recording = parse_recording(include_str!("../tests/fixtures/mb_recording.json")).unwrap();
        assert!(!recording.releases.is_empty());
    }

    #[test]
    fn lenient_on_missing_fields() {
        let r = parse_release(r#"{"id":"x","title":"Ø","media":[{"tracks":[{"title":"Ä"}]}]}"#).unwrap();
        assert_eq!(r.title, "Ø");
        assert_eq!(r.media[0].tracks[0].title, "Ä");
        assert_eq!(r.media[0].tracks[0].position, 1);
        assert!(parse_release("not json").is_err());
    }

    #[test]
    fn credit_rendering() {
        let c = vec![
            MbCredit { name: "A".into(), join_phrase: " & ".into(), ..Default::default() },
            MbCredit { name: "B".into(), join_phrase: " feat. ".into(), ..Default::default() },
            MbCredit { name: "Ç".into(), ..Default::default() },
        ];
        assert_eq!(credit_string(&c), "A & B feat. Ç");
    }

    #[test]
    fn transliterated_artist_matching() {
        let credit = vec![MbCredit { name: "Кино".into(), artist_name: "Кино".into(), sort_name: "Kino".into(), ..Default::default() }];
        assert!(artist_matches("Kino", &credit));
        assert!(artist_matches("КИНО", &credit));
        assert!(!artist_matches("Aquarium", &credit));
    }

    #[test]
    fn query_escaping() {
        assert_eq!(phrase("A \"B\" C"), "\"A B C\"");
        assert_eq!(terms("AC/DC: Live!"), "AC DC Live");
    }

    #[tokio::test]
    #[ignore]
    async fn live_lookup() {
        let mb = MusicBrainz::new(
            jammie_core::http::build_client(&jammie_core::http::user_agent(None)),
            ProviderCache::memory_only(),
        );
        let r = mb.release("2fd724cb-63f0-4c50-a7bc-7a156d3d3f5a").await.unwrap();
        assert_eq!(r.title, "Loveless");
        let s = mb.search_releases("My Bloody Valentine", "Loveless", Some(11), 5).await.unwrap();
        assert!(!s.is_empty());
        let rgs = mb.artist_release_groups("f6f2326f-6b25-4170-b89d-e235b25508e8").await.unwrap();
        assert!(rgs.len() > 100);
    }
}
