//! Tag reading/writing via lofty, normalised into [`TagSet`].

use std::collections::BTreeMap;
use std::path::Path;

use jammie_core::{Error, Result};
use lofty::config::WriteOptions;
use lofty::picture::{MimeType, Picture as LoftyPicture, PictureType};
use lofty::prelude::*;
use lofty::tag::Tag;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TagSet {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub album_artists: Vec<String>,
    pub track_number: Option<i32>,
    pub track_total: Option<i32>,
    pub disc_number: Option<i32>,
    pub disc_total: Option<i32>,
    pub disc_subtitle: Option<String>,
    pub date: Option<String>,
    pub original_date: Option<String>,
    pub genres: Vec<String>,
    pub label: Option<String>,
    pub catalog_number: Option<String>,
    pub isrc: Option<String>,
    pub barcode: Option<String>,
    pub comment: Option<String>,
    pub lyrics: Option<String>,
    pub bpm: Option<f32>,
    pub key: Option<String>,
    pub composer: Option<String>,
    pub compilation: bool,
    pub mb_track_id: Option<String>,
    pub mb_recording_id: Option<String>,
    pub mb_release_id: Option<String>,
    pub mb_release_group_id: Option<String>,
    pub mb_artist_ids: Vec<String>,
    pub mb_album_artist_ids: Vec<String>,
    pub acoustid_id: Option<String>,
    pub release_type: Option<String>,
    pub release_country: Option<String>,
    pub media: Option<String>,
    pub replaygain_track_gain: Option<f32>,
    pub replaygain_track_peak: Option<f32>,
    pub replaygain_album_gain: Option<f32>,
    pub sort_artist: Option<String>,
    pub sort_album_artist: Option<String>,
    pub sort_album: Option<String>,
    pub sort_title: Option<String>,
    /// Unmapped text frames (key → value), kept for provenance/debugging.
    pub extra: BTreeMap<String, String>,
}

impl TagSet {
    pub fn is_empty(&self) -> bool {
        self.title.is_none() && self.artist.is_none() && self.album.is_none()
    }

    /// Fill missing fields from `other` (used to merge ffprobe tags under lofty tags).
    pub fn fill_from(&mut self, other: &TagSet) {
        macro_rules! fill {
            ($($f:ident),*) => { $( if self.$f.is_none() { self.$f = other.$f.clone(); } )* };
        }
        fill!(
            title, artist, album, album_artist, track_number, track_total, disc_number, disc_total, date,
            original_date, label, catalog_number, isrc, barcode, comment, lyrics, bpm, key, composer, mb_track_id,
            mb_recording_id, mb_release_id, mb_release_group_id, acoustid_id, release_type, release_country
        );
        if self.genres.is_empty() {
            self.genres = other.genres.clone();
        }
        if self.artists.is_empty() {
            self.artists = other.artists.clone();
        }
        if self.album_artists.is_empty() {
            self.album_artists = other.album_artists.clone();
        }
    }

    /// Build from a flat key/value map (ffprobe `format.tags`, yt-dlp metadata …). Keys are
    /// matched case-insensitively against common Vorbis/ID3/iTunes spellings.
    pub fn from_map<'a>(map: impl IntoIterator<Item = (&'a str, &'a str)>) -> TagSet {
        let mut t = TagSet::default();
        for (k, v) in map {
            let v = v.trim();
            if v.is_empty() {
                continue;
            }
            let key = k.to_ascii_lowercase().replace([' ', '-'], "_");
            let s = || Some(v.to_string());
            match key.as_str() {
                "title" => t.title = s(),
                "artist" => t.artist = s(),
                "artists" => t.artists = split_multi(v),
                "album" => t.album = s(),
                "album_artist" | "albumartist" => t.album_artist = s(),
                "track" | "tracknumber" | "track_number" => {
                    let (n, total) = parse_pair(v);
                    t.track_number = n;
                    t.track_total = t.track_total.or(total);
                }
                "tracktotal" | "totaltracks" => t.track_total = v.parse().ok(),
                "disc" | "discnumber" | "disc_number" => {
                    let (n, total) = parse_pair(v);
                    t.disc_number = n;
                    t.disc_total = t.disc_total.or(total);
                }
                "disctotal" | "totaldiscs" => t.disc_total = v.parse().ok(),
                "date" | "year" | "release_date" => t.date = s(),
                "originaldate" | "original_date" | "originalyear" => t.original_date = s(),
                "genre" => t.genres = split_genres(v),
                "label" | "publisher" | "organization" => t.label = s(),
                "catalognumber" | "catalog_number" => t.catalog_number = s(),
                "isrc" | "tsrc" => t.isrc = s(),
                "barcode" | "upc" => t.barcode = s(),
                "comment" | "description" => t.comment = s(),
                "lyrics" | "unsyncedlyrics" => t.lyrics = s(),
                "bpm" | "tbpm" => t.bpm = v.parse().ok(),
                "composer" => t.composer = s(),
                "compilation" | "tcmp" => t.compilation = v == "1" || v.eq_ignore_ascii_case("true"),
                "musicbrainz_trackid" | "musicbrainz_recordingid" | "musicbrainz_track_id" => t.mb_recording_id = s(),
                "musicbrainz_releasetrackid" => t.mb_track_id = s(),
                "musicbrainz_albumid" | "musicbrainz_album_id" => t.mb_release_id = s(),
                "musicbrainz_releasegroupid" | "musicbrainz_release_group_id" => t.mb_release_group_id = s(),
                "musicbrainz_artistid" | "musicbrainz_artist_id" => t.mb_artist_ids = split_multi(v),
                "musicbrainz_albumartistid" | "musicbrainz_album_artist_id" => t.mb_album_artist_ids = split_multi(v),
                "acoustid_id" => t.acoustid_id = s(),
                "releasetype" | "musicbrainz_albumtype" => t.release_type = s(),
                "releasecountry" | "musicbrainz_album_release_country" => t.release_country = s(),
                "media" => t.media = s(),
                _ => {
                    t.extra.insert(k.to_string(), v.to_string());
                }
            }
        }
        if t.artists.is_empty() {
            if let Some(a) = &t.artist {
                t.artists = vec![a.clone()];
            }
        }
        t
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PictureKind {
    Front,
    Back,
    Other,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Picture {
    pub mime: String,
    pub kind: PictureKind,
    #[serde(skip)]
    pub data: Vec<u8>,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Picture").field("mime", &self.mime).field("kind", &self.kind).field("bytes", &self.data.len()).finish()
    }
}

/// "3/12" → (Some(3), Some(12)); "3" → (Some(3), None).
fn parse_pair(v: &str) -> (Option<i32>, Option<i32>) {
    let mut it = v.split('/');
    let a = it.next().and_then(|s| s.trim().parse().ok());
    let b = it.next().and_then(|s| s.trim().parse().ok());
    (a, b)
}

fn split_multi(v: &str) -> Vec<String> {
    v.split(|c| c == ';' || c == '\0')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Split a genre tag into genres. ID3v1 numeric references like "(17)" are dropped.
pub fn split_genres(v: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in v.split(|c| matches!(c, ';' | ',' | '|' | '\0' | '/')) {
        let p = part.trim().trim_matches(|c| c == '(' || c == ')').trim();
        if p.is_empty() || p.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if !out.iter().any(|g| g.eq_ignore_ascii_case(p)) {
            out.push(p.to_string());
        }
    }
    out
}

fn get(tag: &Tag, key: ItemKey) -> Option<String> {
    tag.get_string(key).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

fn get_all(tag: &Tag, key: ItemKey) -> Vec<String> {
    tag.get_strings(key).flat_map(split_multi).collect()
}

fn get_f32(tag: &Tag, key: ItemKey) -> Option<f32> {
    // ReplayGain values look like "-6.54 dB".
    get(tag, key).and_then(|s| s.trim_end_matches("dB").trim_end_matches("db").trim().parse().ok())
}

fn tagset_from_lofty(tag: &Tag) -> TagSet {
    let mut t = TagSet {
        title: get(tag, ItemKey::TrackTitle),
        artist: get(tag, ItemKey::TrackArtist),
        artists: get_all(tag, ItemKey::TrackArtists),
        album: get(tag, ItemKey::AlbumTitle),
        album_artist: get(tag, ItemKey::AlbumArtist),
        album_artists: get_all(tag, ItemKey::AlbumArtists),
        disc_subtitle: get(tag, ItemKey::SetSubtitle),
        date: get(tag, ItemKey::RecordingDate).or_else(|| get(tag, ItemKey::ReleaseDate)).or_else(|| get(tag, ItemKey::Year)),
        original_date: get(tag, ItemKey::OriginalReleaseDate),
        genres: tag.get_strings(ItemKey::Genre).flat_map(split_genres).collect(),
        label: get(tag, ItemKey::Label).or_else(|| get(tag, ItemKey::Publisher)),
        catalog_number: get(tag, ItemKey::CatalogNumber),
        isrc: get(tag, ItemKey::Isrc),
        barcode: get(tag, ItemKey::Barcode),
        comment: get(tag, ItemKey::Comment),
        lyrics: get(tag, ItemKey::Lyrics).or_else(|| get(tag, ItemKey::UnsyncLyrics)),
        bpm: get_f32(tag, ItemKey::Bpm).or_else(|| get_f32(tag, ItemKey::IntegerBpm)),
        key: get(tag, ItemKey::InitialKey),
        composer: get(tag, ItemKey::Composer),
        compilation: get(tag, ItemKey::FlagCompilation).is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true")),
        mb_track_id: get(tag, ItemKey::MusicBrainzTrackId),
        mb_recording_id: get(tag, ItemKey::MusicBrainzRecordingId),
        mb_release_id: get(tag, ItemKey::MusicBrainzReleaseId),
        mb_release_group_id: get(tag, ItemKey::MusicBrainzReleaseGroupId),
        mb_artist_ids: get_all(tag, ItemKey::MusicBrainzArtistId),
        mb_album_artist_ids: get_all(tag, ItemKey::MusicBrainzReleaseArtistId),
        acoustid_id: get(tag, ItemKey::AcoustId),
        release_type: get(tag, ItemKey::MusicBrainzReleaseType),
        release_country: get(tag, ItemKey::ReleaseCountry),
        media: get(tag, ItemKey::OriginalMediaType),
        replaygain_track_gain: get_f32(tag, ItemKey::ReplayGainTrackGain),
        replaygain_track_peak: get_f32(tag, ItemKey::ReplayGainTrackPeak),
        replaygain_album_gain: get_f32(tag, ItemKey::ReplayGainAlbumGain),
        sort_artist: get(tag, ItemKey::TrackArtistSortOrder),
        sort_album_artist: get(tag, ItemKey::AlbumArtistSortOrder),
        sort_album: get(tag, ItemKey::AlbumTitleSortOrder),
        sort_title: get(tag, ItemKey::TrackTitleSortOrder),
        ..Default::default()
    };
    let (n, total) = get(tag, ItemKey::TrackNumber).map(|v| parse_pair(&v)).unwrap_or((None, None));
    t.track_number = n;
    t.track_total = get(tag, ItemKey::TrackTotal).and_then(|v| v.parse().ok()).or(total);
    let (n, total) = get(tag, ItemKey::DiscNumber).map(|v| parse_pair(&v)).unwrap_or((None, None));
    t.disc_number = n;
    t.disc_total = get(tag, ItemKey::DiscTotal).and_then(|v| v.parse().ok()).or(total);
    if t.artists.is_empty() {
        if let Some(a) = &t.artist {
            t.artists = vec![a.clone()];
        }
    }
    if t.album_artists.is_empty() {
        if let Some(a) = &t.album_artist {
            t.album_artists = vec![a.clone()];
        }
    }
    t
}

/// Read tags + embedded pictures + basic properties with lofty (blocking).
pub(crate) fn read_lofty(path: &Path) -> Result<(TagSet, Vec<Picture>, lofty::properties::FileProperties)> {
    let tagged = lofty::read_from_path(path).map_err(|e| Error::invalid(format!("cannot read tags: {e}")))?;
    let props = tagged.properties().clone();
    let mut tags = TagSet::default();
    let mut pictures = Vec::new();
    let primary = tagged.primary_tag().or_else(|| tagged.first_tag());
    if let Some(tag) = primary {
        tags = tagset_from_lofty(tag);
    }
    // Merge in other tag types (e.g. ID3v1 alongside ID3v2) for missing fields.
    for tag in tagged.tags() {
        let other = tagset_from_lofty(tag);
        tags.fill_from(&other);
        for p in tag.pictures() {
            let kind = match p.pic_type() {
                PictureType::CoverFront => PictureKind::Front,
                PictureType::CoverBack => PictureKind::Back,
                _ => PictureKind::Other,
            };
            let mime = p.mime_type().map(|m| m.as_str().to_string()).unwrap_or_else(|| "image/jpeg".into());
            if !pictures.iter().any(|x: &Picture| x.data.len() == p.data().len()) {
                pictures.push(Picture { mime, kind, data: p.data().to_vec() });
            }
        }
    }
    // Front cover first.
    pictures.sort_by_key(|p| match p.kind {
        PictureKind::Front => 0,
        PictureKind::Other => 1,
        PictureKind::Back => 2,
    });
    Ok((tags, pictures, props))
}

/// Read only the tags of a file (blocking-safe async wrapper).
pub async fn read_tags(path: &Path) -> Result<TagSet> {
    let p = path.to_path_buf();
    tokio::task::spawn_blocking(move || read_lofty(&p).map(|(t, _, _)| t)).await.map_err(|e| Error::other(e))?
}

/// Write `tags` (and optionally a front cover) into the file at `path`, replacing existing
/// values for every field that is set. Used for exports — stored originals are never modified.
pub fn write_tags(path: &Path, tags: &TagSet, cover: Option<&Picture>) -> Result<()> {
    let mut tagged = lofty::read_from_path(path).map_err(|e| Error::invalid(format!("cannot open for tagging: {e}")))?;
    let tag_type = tagged.primary_tag_type();
    if tagged.tag(tag_type).is_none() {
        tagged.insert_tag(Tag::new(tag_type));
    }
    let tag = tagged.tag_mut(tag_type).expect("tag inserted above");
    let mut set = |key: ItemKey, v: &Option<String>| {
        if let Some(v) = v {
            tag.remove_key(key.clone());
            tag.insert_text(key, v.clone());
        }
    };
    set(ItemKey::TrackTitle, &tags.title);
    set(ItemKey::TrackArtist, &tags.artist);
    set(ItemKey::AlbumTitle, &tags.album);
    set(ItemKey::AlbumArtist, &tags.album_artist);
    set(ItemKey::TrackNumber, &tags.track_number.map(|n| n.to_string()));
    set(ItemKey::TrackTotal, &tags.track_total.map(|n| n.to_string()));
    set(ItemKey::DiscNumber, &tags.disc_number.map(|n| n.to_string()));
    set(ItemKey::DiscTotal, &tags.disc_total.map(|n| n.to_string()));
    set(ItemKey::RecordingDate, &tags.date);
    set(ItemKey::OriginalReleaseDate, &tags.original_date);
    set(ItemKey::Label, &tags.label);
    set(ItemKey::CatalogNumber, &tags.catalog_number);
    set(ItemKey::Isrc, &tags.isrc);
    set(ItemKey::Comment, &tags.comment);
    set(ItemKey::Lyrics, &tags.lyrics);
    set(ItemKey::MusicBrainzRecordingId, &tags.mb_recording_id);
    set(ItemKey::MusicBrainzTrackId, &tags.mb_track_id);
    set(ItemKey::MusicBrainzReleaseId, &tags.mb_release_id);
    set(ItemKey::MusicBrainzReleaseGroupId, &tags.mb_release_group_id);
    if !tags.genres.is_empty() {
        tag.remove_key(ItemKey::Genre);
        tag.insert_text(ItemKey::Genre, tags.genres.join("; "));
    }
    if let Some(g) = tags.replaygain_track_gain {
        tag.remove_key(ItemKey::ReplayGainTrackGain);
        tag.insert_text(ItemKey::ReplayGainTrackGain, format!("{g:.2} dB"));
    }
    if let Some(p) = tags.replaygain_track_peak {
        tag.remove_key(ItemKey::ReplayGainTrackPeak);
        tag.insert_text(ItemKey::ReplayGainTrackPeak, format!("{p:.6}"));
    }
    if let Some(c) = cover {
        tag.remove_picture_type(PictureType::CoverFront);
        let mime = match c.mime.as_str() {
            "image/png" => MimeType::Png,
            "image/gif" => MimeType::Gif,
            "image/bmp" => MimeType::Bmp,
            _ => MimeType::Jpeg,
        };
        tag.push_picture(LoftyPicture::unchecked(c.data.clone()).pic_type(PictureType::CoverFront).mime_type(mime).build());
    }
    tagged
        .save_to_path(path, WriteOptions::default())
        .map_err(|e| Error::other(format!("failed to write tags: {e}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn genre_splitting() {
        assert_eq!(split_genres("Rock; Pop"), vec!["Rock", "Pop"]);
        assert_eq!(split_genres("Hip-Hop/Rap"), vec!["Hip-Hop", "Rap"]);
        assert_eq!(split_genres("(17)"), Vec::<String>::new());
        assert_eq!(split_genres("Drum & Bass"), vec!["Drum & Bass"]);
        assert_eq!(split_genres("Rock, rock"), vec!["Rock"]);
    }

    #[test]
    fn map_parsing() {
        let t = TagSet::from_map([
            ("TITLE", "Кино"),
            ("track", "3/12"),
            ("MUSICBRAINZ_TRACKID", "abc"),
            ("album_artist", "Виктор Цой"),
        ]);
        assert_eq!(t.title.as_deref(), Some("Кино"));
        assert_eq!(t.track_number, Some(3));
        assert_eq!(t.track_total, Some(12));
        assert_eq!(t.mb_recording_id.as_deref(), Some("abc"));
        assert_eq!(t.album_artist.as_deref(), Some("Виктор Цой"));
    }
}
