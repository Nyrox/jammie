//! Metadata enrichment: album identification (MusicBrainz + AcoustID), genres (MusicBrainz,
//! RateYourMusic, Discogs, Last.fm), artist info (aliases, bio, image, similar artists) and
//! artist discographies with automatic source discovery.
//!
//! Everything runs as background jobs (`enrich.album`, `enrich.artist`, `discography.refresh`,
//! `metadata.identify_all`). User edits recorded in `field_overrides` are never overwritten.

pub mod album;
pub mod artist;
pub mod discography;

use jammie_api::AlbumType;
use jammie_core::{Result, time};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::jobs::{Class, EnqueueOpts, JobCtx, JobSpec};
use crate::state::AppState;

/// Entities enriched more recently than this are skipped by non-forced scheduling.
pub const FRESH_DAYS: i64 = 30;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AlbumJob {
    pub album_id: String,
    /// Re-identify even when already matched / recently enriched.
    pub force: bool,
    /// Only refresh genres (e.g. after the user picked a match manually).
    pub genres_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ArtistJob {
    pub artist_id: String,
    pub force: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DiscographyJob {
    pub artist_id: String,
    /// Bypass caches (MusicBrainz browse cache, "already searched" source markers).
    pub force: bool,
}

pub fn job_specs() -> Vec<JobSpec> {
    vec![
        crate::job_spec!("enrich.album", Class::Enrich, 3, album::job),
        crate::job_spec!("enrich.artist", Class::Enrich, 3, artist::job),
        crate::job_spec!("discography.refresh", Class::Enrich, 2, discography::job),
        crate::job_spec!("discography.popularity", Class::Enrich, 2, discography::job_popularity),
        crate::job_spec!("similar.refresh", Class::Enrich, 2, artist::job_similar),
        crate::job_spec!("metadata.identify_all", Class::General, 1, job_identify_all),
    ]
}

fn recently(enriched_at: Option<i64>) -> bool {
    enriched_at.is_some_and(|t| time::now_ms() - t < FRESH_DAYS * time::DAY)
}

/// Queue (or re-queue) enrichment of an album. Cheap to call repeatedly: a queued job is reused,
/// and recently enriched albums are skipped unless `force`.
pub async fn schedule_album(s: &AppState, album_id: &str, force: bool) {
    let _ = enqueue_album(s, album_id, force, false).await;
}

/// Same as [`schedule_album`] but returns the job id (None when skipped).
pub async fn enqueue_album(s: &AppState, album_id: &str, force: bool, genres_only: bool) -> Result<Option<String>> {
    let id = album_id.to_string();
    let row: Option<(String, String, Option<i64>, i64)> = s
        .db
        .read(move |c| {
            Ok(c.query_row(
                "SELECT title, metadata_state, enriched_at,
                        (SELECT COUNT(*) FROM tracks t WHERE t.album_id = albums.id AND t.mb_track_id IS NULL AND t.is_bonus = 0)
                 FROM albums WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?)
        })
        .await?;
    let Some((title, state, enriched_at, unmapped)) = row else { return Ok(None) };
    if !force && !s.settings.get().library.online_metadata {
        return Ok(None);
    }
    // Skip recently enriched albums unless new tracks arrived (they need mapping/identifying).
    if !force && !genres_only && state != "pending" && unmapped == 0 && recently(enriched_at) {
        return Ok(None);
    }
    let kind_title = if genres_only { format!("Refresh genres of “{title}”") } else { format!("Identify “{title}”") };
    let job = s
        .jobs
        .enqueue(
            "enrich.album",
            kind_title,
            AlbumJob { album_id: album_id.to_string(), force, genres_only },
            EnqueueOpts { dedupe_key: Some(format!("enrich.album:{album_id}")), ..Default::default() },
        )
        .await;
    match job {
        Ok(j) => Ok(Some(j)),
        Err(e) => {
            tracing::warn!(album = %album_id, error = %e, "could not queue album enrichment");
            Err(e)
        }
    }
}

/// Queue enrichment of an artist (bio, image, aliases, genres, similar artists).
pub async fn schedule_artist(s: &AppState, artist_id: &str, force: bool) {
    let _ = enqueue_artist(s, artist_id, force).await;
}

pub async fn enqueue_artist(s: &AppState, artist_id: &str, force: bool) -> Result<Option<String>> {
    let id = artist_id.to_string();
    let row: Option<(String, Option<i64>)> = s
        .db
        .read(move |c| {
            Ok(c.query_row("SELECT name, enriched_at FROM artists WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?)
        })
        .await?;
    let Some((name, enriched_at)) = row else { return Ok(None) };
    if !force && (recently(enriched_at) || !s.settings.get().library.online_metadata) {
        return Ok(None);
    }
    let j = s
        .jobs
        .enqueue(
            "enrich.artist",
            format!("Artist info for {name}"),
            ArtistJob { artist_id: artist_id.to_string(), force },
            // Ahead of album identification: artists take a few lookups, albums many (and an
            // artist's turn is what merges duplicates).
            EnqueueOpts { dedupe_key: Some(format!("enrich.artist:{artist_id}")), priority: 1, ..Default::default() },
        )
        .await?;
    Ok(Some(j))
}

/// Queue a discography refresh for an artist (`force` = user asked: bypass caches).
pub async fn enqueue_discography(s: &AppState, artist_id: &str, force: bool) -> Result<String> {
    let id = artist_id.to_string();
    let name: String = s
        .db
        .read(move |c| {
            c.query_row("SELECT name FROM artists WHERE id = ?1", [id], |r| r.get(0))
                .optional()?
                .ok_or_else(|| jammie_core::Error::not_found("artist"))
        })
        .await?;
    s.jobs
        .enqueue(
            "discography.refresh",
            format!("Discography of {name}"),
            DiscographyJob { artist_id: artist_id.to_string(), force },
            EnqueueOpts { dedupe_key: Some(discography_dedupe(artist_id)), ..Default::default() },
        )
        .await
}

pub fn discography_dedupe(artist_id: &str) -> String {
    format!("discography:{artist_id}")
}

/// Queue identification for every album that is pending or unmatched.
pub async fn job_identify_all(ctx: JobCtx) -> Result<Option<Value>> {
    let ids: Vec<String> = ctx
        .state
        .db
        .read(|c| {
            let mut st = c.prepare("SELECT id FROM albums WHERE metadata_state IN ('pending', 'unmatched', 'review') ORDER BY added_at DESC")?;
            Ok(st.query_map([], |r| r.get(0))?.collect::<std::result::Result<Vec<String>, _>>()?)
        })
        .await?;
    let total = ids.len();
    for (i, id) in ids.iter().enumerate() {
        ctx.check()?;
        enqueue_album(&ctx.state, id, true, false).await?;
        if i % 25 == 0 {
            ctx.progress(i as f32 / total.max(1) as f32, format!("{i} of {total} queued")).await;
        }
    }
    Ok(Some(serde_json::json!({ "queued": total })))
}

// ---------------------------------------------------------------- shared helpers

/// "Various Artists" and friends (same rule the matcher uses to drop the artist from searches).
pub fn is_various(s: &str) -> bool {
    let k = jammie_core::text::match_key(s);
    matches!(k.as_str(), "various artists" | "various" | "va" | "v a" | "verschiedene interpreten" | "artistes divers")
}

/// Map MusicBrainz release-group types to Jammie's album type.
pub fn album_type_from_mb(primary: Option<&str>, secondary: &[String]) -> AlbumType {
    let has = |t: &str| secondary.iter().any(|s| s.eq_ignore_ascii_case(t));
    if has("Compilation") {
        AlbumType::Compilation
    } else if has("Live") {
        AlbumType::Live
    } else if has("Soundtrack") {
        AlbumType::Soundtrack
    } else if has("Remix") || has("DJ-mix") {
        AlbumType::Remix
    } else if has("Mixtape/Street") {
        AlbumType::Mixtape
    } else {
        match primary.map(|p| p.to_ascii_lowercase()).as_deref() {
            Some("ep") => AlbumType::Ep,
            Some("single") => AlbumType::Single,
            Some("broadcast") => AlbumType::Broadcast,
            Some("other") => AlbumType::Other,
            _ => AlbumType::Album,
        }
    }
}

/// Record a user override without a `previous` snapshot (tests; real edits go through
/// `library::edit::record_override`).
#[cfg(test)]
pub(crate) fn record_override(c: &Connection, et: &str, id: &str, field: &str, value: Value) -> Result<()> {
    c.execute(
        "INSERT INTO field_overrides (entity_type, entity_id, field, value, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(entity_type, entity_id, field) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![et, id, field, value.to_string(), time::now_ms()],
    )?;
    Ok(())
}

/// Insert or refresh an automatically discovered external link (never downgrades a verified one).
pub(crate) fn upsert_link(c: &Connection, et: &str, id: &str, provider: &str, external_id: &str, url: Option<&str>, confidence: f32) -> Result<()> {
    c.execute(
        "INSERT INTO external_links (entity_type, entity_id, provider, external_id, url, confidence, verified, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7)
         ON CONFLICT(entity_type, entity_id, provider, external_id) DO UPDATE SET
           url = COALESCE(external_links.url, excluded.url),
           confidence = CASE WHEN external_links.verified = 1 THEN external_links.confidence ELSE MAX(external_links.confidence, excluded.confidence) END",
        params![et, id, provider, external_id, url, confidence as f64, time::now_ms()],
    )?;
    Ok(())
}

/// Store a MusicBrainz url-relationship as an external link (provider inferred from the host).
/// Generic shop/homepage links are skipped for releases (`keep_homepage=false`).
pub(crate) fn link_from_url(c: &Connection, et: &str, id: &str, url: &str, keep_homepage: bool) -> Result<()> {
    if let Ok((provider, external_id, url)) = crate::library::edit::parse_link("", url) {
        if provider == "homepage" && !keep_homepage {
            return Ok(());
        }
        upsert_link(c, et, id, &provider, &external_id, Some(&url), 0.9)?;
    }
    Ok(())
}

/// First external link of a provider for an entity (verified first).
pub(crate) fn link_of(c: &Connection, et: &str, id: &str, provider: &str) -> Result<Option<(String, Option<String>, bool)>> {
    Ok(c.query_row(
        "SELECT external_id, url, verified FROM external_links WHERE entity_type = ?1 AND entity_id = ?2 AND provider = ?3
         ORDER BY verified DESC, confidence DESC LIMIT 1",
        params![et, id, provider],
        |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0)),
    )
    .optional()?)
}

/// Errors from optional providers (RYM, Discogs, Last.fm) never fail a job: they're logged and
/// collected into the job result so the UI can show them.
pub(crate) fn soft<T>(notes: &mut Vec<String>, service: &str, r: Result<T>) -> Option<T> {
    match r {
        Ok(v) => Some(v),
        Err(jammie_core::Error::NotFound(_)) => None,
        Err(e) => {
            tracing::info!(%service, error = %e, "optional metadata source failed");
            notes.push(format!("{service}: {e}"));
            None
        }
    }
}

#[cfg(test)]
pub(crate) mod testutil {
    use jammie_core::db::Db;

    /// Fresh database with the genre taxonomy seeded.
    pub async fn db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(dir.path().join("t.db"), 2).await.unwrap();
        db.write(|tx| {
            crate::library::genres::seed_builtin(tx)?;
            Ok(())
        })
        .await
        .unwrap();
        (dir, db)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn album_types() {
        assert_eq!(album_type_from_mb(Some("Album"), &[]), AlbumType::Album);
        assert_eq!(album_type_from_mb(Some("Album"), &["Compilation".into()]), AlbumType::Compilation);
        assert_eq!(album_type_from_mb(Some("Album"), &["Live".into()]), AlbumType::Live);
        assert_eq!(album_type_from_mb(Some("EP"), &[]), AlbumType::Ep);
        assert_eq!(album_type_from_mb(Some("Single"), &["Remix".into()]), AlbumType::Remix);
        assert_eq!(album_type_from_mb(None, &[]), AlbumType::Album);
    }
}
