//! Periodic housekeeping: search reindex, cache eviction, orphan cleanup, backups.

use jammie_core::Result;
use serde_json::Value;

use crate::jobs::JobCtx;

pub async fn job_reindex(ctx: JobCtx) -> Result<Option<Value>> {
    crate::search::reindex_all(&ctx.state).await?;
    let mut total = 0;
    loop {
        ctx.check()?;
        let n = crate::search::index_pending(&ctx.state, 500).await?;
        total += n;
        if n == 0 {
            break;
        }
        ctx.progress(0.5, format!("{total} items indexed")).await;
    }
    Ok(Some(serde_json::json!({ "indexed": total })))
}

/// Background housekeeping loop.
pub fn spawn_scheduler(s: crate::state::AppState) {
    use std::time::Duration;
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(300));
        let mut last_backup = jammie_core::time::now_ms();
        let mut last_hourly = 0i64;
        let mut last_ytdlp_check = 0i64;
        let mut library_seq = -1i64;
        loop {
            tick.tick().await;
            let now = jammie_core::time::now_ms();
            if let Err(e) = s.db.maintenance().await {
                tracing::warn!(error = %e, "db maintenance failed");
            }
            // Smart playlists are materialised; refresh them after library changes.
            let seq = s
                .db
                .read(|c| Ok(c.query_row("SELECT COALESCE(MAX(seq), 0) FROM change_log WHERE entity IN ('track', 'album', 'artist')", [], |r| r.get::<_, i64>(0))?))
                .await
                .unwrap_or(0);
            if seq != library_seq {
                library_seq = seq;
                // Artists credited only on songs (not on an identified album) are never queued by
                // album identification: look them up too (this is what finds and merges
                // duplicates like "Kanye West" / "Ye").
                let never: Vec<String> = s
                    .db
                    .read(|c| {
                        let mut st = c.prepare(
                            "SELECT a.id FROM artists a WHERE a.enriched_at IS NULL AND a.metadata_state = 'pending'
                               AND EXISTS(SELECT 1 FROM track_artists ta WHERE ta.artist_id = a.id)
                               AND NOT EXISTS(SELECT 1 FROM jobs j WHERE j.dedupe_key = 'enrich.artist:' || a.id AND j.status IN ('queued', 'running'))
                             ORDER BY a.created_at LIMIT 20",
                        )?;
                        Ok(st.query_map([], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?)
                    })
                    .await
                    .unwrap_or_default();
                for id in never {
                    crate::enrich::schedule_artist(&s, &id, false).await;
                }
                match s.db.write(|tx| crate::playlists::refresh_all_smart(tx)).await {
                    Ok(n) if n > 0 => tracing::debug!(updated = n, "smart playlists refreshed"),
                    Ok(_) => {}
                    Err(e) => tracing::warn!(error = %e, "smart playlist refresh failed"),
                }
            }
            if now - last_hourly >= jammie_core::time::HOUR {
                last_hourly = now;
                let _ = s.provider_cache.purge_expired().await;
                let _ = s.db.write(|tx| Ok(crate::library::edit::gc_artists(tx)?)).await;
                crate::reco::discover::warm(&s).await;
                // Discover lists what's missing across the library: keep discographies fresh.
                match crate::enrich::discography::enqueue_stale(&s).await {
                    Ok(n) if n > 0 => tracing::info!(artists = n, "queued discography refreshes"),
                    Ok(_) => {}
                    Err(e) => tracing::warn!(error = %e, "could not queue discography refreshes"),
                }
                let _ = s
                    .db
                    .write(|tx| {
                        Ok(tx.execute(
                            "DELETE FROM sync_ops WHERE received_at < ?1",
                            [jammie_core::time::now_ms() - 30 * jammie_core::time::DAY],
                        )?)
                    })
                    .await;
            }
            // The first tick runs at start-up, so this also checks once per start.
            if s.cfg.ytdlp_auto_update && now - last_ytdlp_check >= jammie_core::time::DAY {
                last_ytdlp_check = now;
                if let Err(e) = auto_update_ytdlp(&s).await {
                    tracing::warn!(error = %e, "yt-dlp auto-update failed; will retry tomorrow");
                }
            }
            let hours = s.cfg.backup.interval_hours;
            if hours > 0 && now - last_backup >= hours as i64 * jammie_core::time::HOUR {
                last_backup = now;
                if let Err(e) = crate::backup::run(&s).await {
                    tracing::error!(error = %e, "scheduled backup failed");
                }
            }
        }
    });
}

/// `JAMMIE_YTDLP_AUTO_UPDATE`: install the latest yt-dlp release (into `<data>/tools`) when it
/// differs from the version in use. Sites change often and old yt-dlp versions stop working.
async fn auto_update_ytdlp(s: &crate::state::AppState) -> Result<()> {
    let integ = s.integrations.get(&s.settings);
    let yt = integ.sources.ytdlp();
    let current = yt.version().await;
    // `/releases/latest` redirects to `/releases/tag/<version>`.
    let resp = s.http.get("https://github.com/yt-dlp/yt-dlp/releases/latest").send().await?;
    let latest = resp.url().path_segments().and_then(|mut p| p.next_back()).map(str::to_string);
    if latest.is_some() && latest == current {
        tracing::debug!(version = ?current, "yt-dlp is up to date");
        return Ok(());
    }
    let v = yt.update().await?;
    tracing::info!(from = ?current, to = %v, "yt-dlp auto-updated");
    crate::app::refresh_tools(s).await;
    Ok(())
}

/// Re-analyse stored files: quality score from stored fields for all sources, and loudness /
/// fingerprints for files missing them (downloads the original into the cache).
pub async fn job_rescan(ctx: JobCtx) -> Result<Option<Value>> {
    let s = ctx.state.clone();
    let rescored = s
        .db
        .write(|tx| {
            let mut st = tx.prepare("SELECT id, codec, lossless, bitrate, sample_rate, bit_depth FROM sources WHERE kind = 'file'")?;
            let rows: Vec<(String, Option<String>, bool, Option<i32>, Option<i32>, Option<i32>)> = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0, r.get(3)?, r.get(4)?, r.get(5)?)))?
                .collect::<std::result::Result<_, _>>()?;
            let mut n = 0;
            for (id, codec, lossless, br, sr, bd) in rows {
                let q = jammie_media::quality_score(codec.as_deref().unwrap_or(""), lossless, br, sr, bd);
                n += tx.execute("UPDATE sources SET quality_score = ?1 WHERE id = ?2 AND quality_score != ?1", rusqlite::params![q, id])?;
            }
            Ok(n)
        })
        .await?;
    let todo: Vec<String> = s
        .db
        .read(|c| {
            let mut st = c.prepare("SELECT id FROM sources WHERE kind = 'file' AND (loudness_lufs IS NULL OR fingerprint IS NULL)")?;
            Ok(st.query_map([], |r| r.get(0))?.collect::<std::result::Result<Vec<String>, _>>()?)
        })
        .await?;
    let total = todo.len();
    let mut analysed = 0;
    for (i, sid) in todo.into_iter().enumerate() {
        ctx.check()?;
        ctx.progress(i as f32 / total.max(1) as f32, format!("Analysing {}/{total}", i + 1)).await;
        let sid2 = sid.clone();
        let src = s
            .db
            .read(move |c| {
                let track: String = c.query_row("SELECT track_id FROM sources WHERE id = ?1", [&sid2], |r| r.get(0))?;
                Ok(track)
            })
            .await?;
        let rows = crate::media::sources_of(&s, &src).await?;
        let Some(row) = rows.into_iter().find(|r| r.id == sid) else { continue };
        let Ok(path) = crate::media::local_original(&s, &row).await else { continue };
        let loud = s.media.loudness(&path).await.ok();
        let fp = s.media.fingerprint(&path, row.duration_ms).await.ok();
        let sid3 = sid.clone();
        s.db
            .write(move |tx| {
                if let Some(l) = loud {
                    tx.execute(
                        "UPDATE sources SET loudness_lufs = ?1, track_gain_db = ?2, track_peak = ?3 WHERE id = ?4",
                        rusqlite::params![l.integrated_lufs as f64, l.gain_db as f64, l.peak as f64, sid3],
                    )?;
                }
                if let Some(f) = fp {
                    tx.execute("UPDATE sources SET fingerprint = ?1 WHERE id = ?2 AND fingerprint IS NULL", rusqlite::params![f.to_storage(), sid3])?;
                }
                Ok(())
            })
            .await?;
        analysed += 1;
    }
    Ok(Some(serde_json::json!({ "rescored": rescored, "analysed": analysed })))
}
