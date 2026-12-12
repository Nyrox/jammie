//! Database backups: consistent snapshots (`VACUUM INTO`) uploaded to object storage under
//! `backups/`, with retention. On start-up an empty data directory restores the newest backup
//! (see `JAMMIE_BACKUP_RESTORE`), which makes the pod's volume effectively disposable.

use std::path::Path;

use jammie_core::{Error, Result, time};
pub use jammie_api::BackupInfo;

use crate::state::AppState;
use crate::storage::Storage;

const PREFIX: &str = "backups/";

pub async fn list(storage: &Storage) -> Result<Vec<BackupInfo>> {
    let mut v: Vec<BackupInfo> = storage
        .list(PREFIX)
        .await?
        .into_iter()
        .filter(|m| m.location.as_ref().ends_with(".db"))
        .map(|m| BackupInfo { key: storage.key_of(&m), size: m.size as i64, created_at: m.last_modified.timestamp_millis() })
        .collect();
    v.sort_by(|a, b| b.key.cmp(&a.key));
    Ok(v)
}

/// Snapshot the database and upload it. Returns the object key.
pub async fn run(s: &AppState) -> Result<String> {
    let tmp = s.cache.temp_dir()?.join(format!("backup-{}.db", time::now_ms()));
    s.db.snapshot_to(tmp.clone()).await?;
    let stamp = chrono_like(time::now_ms());
    let key = format!("{PREFIX}jammie-{stamp}.db");
    let res = s.storage.put_file(&key, &tmp).await;
    let _ = tokio::fs::remove_file(&tmp).await;
    res?;
    // Retention.
    let keep = s.cfg.backup.keep.max(1);
    let all = list(&s.storage).await?;
    for old in all.iter().skip(keep) {
        let _ = s.storage.delete(&old.key).await;
    }
    tracing::info!(%key, "database backup uploaded");
    Ok(key)
}

/// `YYYYMMDD-HHMMSS` (UTC) without pulling in a date library.
fn chrono_like(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}{m:02}{d:02}-{:02}{:02}{:02}", rem / 3600, (rem % 3600) / 60, rem % 60)
}

/// Download the newest backup to `dest` (only used when the database file doesn't exist).
pub async fn restore_latest(storage: &Storage, dest: &Path) -> Result<Option<String>> {
    let all = list(storage).await?;
    let Some(latest) = all.first() else { return Ok(None) };
    let tmp = dest.with_extension("restoring");
    storage.get_to_file(&latest.key, &tmp).await?;
    // Sanity check: SQLite header.
    let head = tokio::fs::read(&tmp).await?;
    if !head.starts_with(b"SQLite format 3\0") {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(Error::other(format!("backup {} is not a SQLite database", latest.key)));
    }
    tokio::fs::rename(&tmp, dest).await?;
    Ok(Some(latest.key.clone()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn stamps() {
        assert_eq!(super::chrono_like(0), "19700101-000000");
        assert_eq!(super::chrono_like(1_700_000_000_000), "20231114-221320");
    }
}
