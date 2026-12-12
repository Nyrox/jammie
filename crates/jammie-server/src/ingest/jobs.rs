//! `import.files` (an uploaded/staged batch) and `import.folder` (a server directory).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use futures::StreamExt;
use jammie_api::FolderImportRequest;
use jammie_core::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::file::{Hints, ImportReport, ImportSession};
use super::paths;
use crate::jobs::JobCtx;
use crate::state::AppState;

pub const KIND_FILES: &str = "import.files";
pub const KIND_FOLDER: &str = "import.folder";

/// Payload of `import.files`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportFilesJob {
    /// Import batch id; the files live in `<cache>/staging/<batch>/` unless `dir` is given.
    pub batch: String,
    #[serde(default)]
    pub dir: Option<String>,
    /// Origin recorded on the sources (default `upload`).
    #[serde(default)]
    pub origin: Option<String>,
    /// Keep the staged files afterwards (default: delete them).
    #[serde(default)]
    pub keep: bool,
}

/// Sidecar files removed with `delete_after_import` once a folder holds no more audio.
const SIDECARS: &[&str] = &["cue", "log", "m3u", "m3u8", "nfo", "txt", "sfv", "md5", "accurip", "ffp", "pls", "url", "db", "ini"];

pub fn staging_dir(s: &AppState, batch: &str) -> PathBuf {
    s.cache.staging_dir().join(crate::util::safe_component(batch))
}

/// Candidate files under `dir`: audio by extension, plus extension-less files (probe decides).
/// Returns (audio candidates, number of other non-image files).
fn collect(dir: &Path) -> (Vec<PathBuf>, usize) {
    let mut files = Vec::new();
    let mut other = 0;
    for e in walkdir::WalkDir::new(dir).follow_links(false).sort_by_file_name().into_iter().flatten() {
        if !e.file_type().is_file() {
            continue;
        }
        let p = e.path();
        let name = e.file_name().to_string_lossy();
        if name.starts_with('.') || name.ends_with(".part") || name.ends_with(".tmp") {
            continue;
        }
        if jammie_media::is_audio_file(p) || p.extension().is_none() {
            files.push(p.to_path_buf());
        } else if !jammie_media::is_cover_file(p) {
            other += 1;
        }
    }
    (files, other)
}

fn concurrency(s: &AppState) -> usize {
    s.cfg.workers.analysis.clamp(1, 4)
}

/// Import a list of files with bounded concurrency, retrying transient failures once.
/// `rel` maps a file to (relative path for metadata fallbacks, original path to record).
async fn run_batch(
    ctx: &JobCtx,
    session: &ImportSession,
    files: &[PathBuf],
    rel: impl Fn(&Path) -> (String, String),
    report: &mut ImportReport,
    imported_ok: &mut Vec<PathBuf>,
) -> Result<()> {
    let total = files.len().max(1);
    let done = AtomicUsize::new(0);
    let done = &done;
    // Everything that awaits shared resources (the DB writer above all) must happen *inside*
    // the buffered futures: awaiting in the loop body would stop polling an in-flight import
    // that may be holding the writer lock — a deadlock.
    let mut stream = futures::stream::iter(files.iter().cloned().map(|f| {
        let (relative, original) = rel(&f);
        async move {
            if ctx.cancel.is_cancelled() {
                return (f, relative, Err(Error::Cancelled));
            }
            let hints = Hints { relative_path: Some(relative.clone()), original_path: Some(original), ..Default::default() };
            let mut res = session.import(&f, Some(&hints)).await;
            if matches!(&res, Err(e) if e.is_transient()) && !ctx.cancel.is_cancelled() {
                tokio::time::sleep(Duration::from_secs(2)).await;
                res = session.import(&f, Some(&hints)).await;
            }
            let n = done.fetch_add(1, Ordering::SeqCst) + 1;
            ctx.progress(n as f32 / total as f32, format!("{n}/{} · {relative}", files.len())).await;
            (f, relative, res)
        }
    }))
    .buffer_unordered(concurrency(&ctx.state));
    while let Some((f, relative, res)) = stream.next().await {
        if matches!(res, Err(Error::Cancelled)) {
            continue;
        }
        if let Err(e) = &res {
            tracing::info!(path = %relative, error = %e, "import failed");
        } else {
            imported_ok.push(f);
        }
        report.record(&relative, &res);
    }
    ctx.check()
}

fn rel_string(p: &Path, base: &Path) -> String {
    p.strip_prefix(base).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

pub async fn job_files(ctx: JobCtx) -> Result<Option<Value>> {
    let job: ImportFilesJob = ctx.payload()?;
    let s = ctx.state.clone();
    let dir = match &job.dir {
        Some(d) => PathBuf::from(d),
        None => staging_dir(&s, &job.batch),
    };
    if !dir.is_dir() {
        return Err(Error::not_found("staged upload"));
    }
    let (files, other) = {
        let d = dir.clone();
        tokio::task::spawn_blocking(move || collect(&d)).await.map_err(|e| Error::other(e.to_string()))?
    };
    let origin = job.origin.clone().unwrap_or_else(|| "upload".into());
    let session = ImportSession::new(&s, &origin, &job.batch);
    let mut report = ImportReport { skipped: other, ..Default::default() };
    let mut ok = Vec::new();
    let res = run_batch(&ctx, &session, &files, |f| (rel_string(f, &dir), rel_string(f, &dir)), &mut report, &mut ok).await;
    session.finish().await;
    // Staging is disposable: remove it when done or cancelled (a retry would find nothing to do
    // for already-imported files anyway, but a failed run keeps them for the retry).
    let finished = res.is_ok() || matches!(res, Err(Error::Cancelled));
    if !job.keep && (finished || ctx.attempt >= 2) {
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }
    res?;
    notify(&s, &report);
    Ok(Some(serde_json::to_value(&report)?))
}

pub async fn job_folder(ctx: JobCtx) -> Result<Option<Value>> {
    let req: FolderImportRequest = ctx.payload()?;
    let s = ctx.state.clone();
    let (target, root) = {
        let (s2, p) = (s.clone(), req.path.clone());
        tokio::task::spawn_blocking(move || paths::resolve_existing(&s2, &p)).await.map_err(|e| Error::other(e.to_string()))??
    };
    ctx.set_title(format!("Import {}", paths::display(&target))).await;
    let (files, other) = if target.is_file() {
        (vec![target.clone()], 0)
    } else {
        let d = target.clone();
        tokio::task::spawn_blocking(move || collect(&d)).await.map_err(|e| Error::other(e.to_string()))?
    };
    let batch = jammie_core::ids::new_id();
    let session = ImportSession::new(&s, "folder", &batch);
    let mut report = ImportReport { skipped: other, ..Default::default() };
    let mut ok = Vec::new();
    let res = run_batch(
        &ctx,
        &session,
        &files,
        |f| (rel_string(f, &root), paths::display(f)),
        &mut report,
        &mut ok,
    )
    .await;
    session.finish().await;
    if req.delete_after_import && !ok.is_empty() {
        let (t, r) = (target.clone(), root.clone());
        let removed = tokio::task::spawn_blocking(move || delete_imported(&ok, &t, &r))
            .await
            .map_err(|e| Error::other(e.to_string()))?;
        tracing::info!(files = removed, "deleted imported files");
    }
    res?;
    notify(&s, &report);
    Ok(Some(serde_json::to_value(&report)?))
}

/// Delete imported audio files; then, in folders without remaining audio, delete artwork and
/// sidecar files and remove empty folders (never the import root itself).
fn delete_imported(files: &[PathBuf], target: &Path, root: &Path) -> usize {
    let mut removed = 0;
    let mut dirs: Vec<PathBuf> = Vec::new();
    for f in files {
        if std::fs::remove_file(f).is_ok() {
            removed += 1;
        }
        if let Some(d) = f.parent() {
            if !dirs.iter().any(|x| x == d) {
                dirs.push(d.to_path_buf());
            }
        }
    }
    // Deepest first so parents become empty.
    dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    for d in dirs {
        let mut cur = Some(d.as_path());
        while let Some(dir) = cur {
            if !dir.starts_with(target) || dir == root {
                break;
            }
            let Ok(rd) = std::fs::read_dir(dir) else { break };
            let entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            if entries.iter().any(|p| p.is_dir() || jammie_media::is_audio_file(p)) {
                break;
            }
            let leftovers_ok = entries.iter().all(|p| {
                let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
                jammie_media::is_cover_file(p) || SIDECARS.contains(&ext.as_str())
                    || p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))
            });
            if !leftovers_ok {
                break;
            }
            for p in &entries {
                let _ = std::fs::remove_file(p);
            }
            if std::fs::remove_dir(dir).is_err() {
                break;
            }
            cur = dir.parent();
        }
    }
    removed
}

fn notify(s: &AppState, r: &ImportReport) {
    if r.total == 0 {
        s.events.notify("warning", "Import finished: no audio files found");
    } else {
        let level = if r.failed > 0 { "warning" } else { "info" };
        s.events.notify(level, format!("Import finished: {}", r.summary()));
    }
}
