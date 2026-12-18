//! Durable background job queue (SQLite-backed) with per-class worker pools, progress events,
//! cancellation, retries with backoff and parent/child grouping.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use dashmap::DashMap;
use futures::future::BoxFuture;
use jammie_api::{Job, JobCounts, JobStatus, ServerMessage};
use jammie_core::db::Db;
use jammie_core::{Error, Result, ids, time};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::{Notify, Semaphore};
use tokio_util::sync::CancellationToken;

use crate::events::Events;
use crate::state::AppState;

pub mod registry;

/// Worker pool a job kind runs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Class {
    /// Network-bound downloads (yt-dlp, Jellyfin, Bandcamp).
    Download,
    /// CPU-bound analysis (fingerprints, loudness, transcodes).
    Analysis,
    /// Metadata lookups (throttled upstream anyway).
    Enrich,
    General,
}

pub type Handler = fn(JobCtx) -> BoxFuture<'static, Result<Option<Value>>>;

pub struct JobSpec {
    pub kind: &'static str,
    pub class: Class,
    pub max_attempts: i32,
    pub handler: Handler,
}

#[derive(Default, Clone)]
pub struct EnqueueOpts {
    pub parent_id: Option<String>,
    pub priority: i32,
    /// Only one queued/running job per key; enqueue returns the existing id.
    pub dedupe_key: Option<String>,
    pub delay: Option<Duration>,
}

#[derive(Clone)]
pub struct JobQueue {
    db: Db,
    events: Events,
    notify: Arc<Notify>,
    cancels: Arc<DashMap<String, CancellationToken>>,
    registry: Arc<HashMap<&'static str, JobSpec>>,
    last_emit: Arc<DashMap<String, i64>>,
}

pub struct JobCtx {
    pub id: String,
    pub kind: String,
    pub payload: Value,
    pub state: AppState,
    pub cancel: CancellationToken,
    pub attempt: i32,
}

impl JobCtx {
    pub fn payload<T: DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_value(self.payload.clone()).map_err(|e| Error::invalid(format!("bad job payload: {e}")))
    }

    pub fn check(&self) -> Result<()> {
        if self.cancel.is_cancelled() { Err(Error::Cancelled) } else { Ok(()) }
    }

    /// Report progress (0..1). Cheap to call often: DB writes and events are throttled.
    pub async fn progress(&self, fraction: f32, text: impl Into<String>) {
        self.state.jobs.report_progress(&self.id, fraction, Some(text.into())).await;
    }

    pub async fn set_title(&self, title: impl Into<String>) {
        let (id, t) = (self.id.clone(), title.into());
        let _ = self.state.db.write(move |tx| Ok(tx.execute("UPDATE jobs SET title = ?1 WHERE id = ?2", params![t, id])?)).await;
    }

    pub async fn child(&self, kind: &str, title: impl Into<String>, payload: impl Serialize) -> Result<String> {
        self.state
            .jobs
            .enqueue(kind, title, payload, EnqueueOpts { parent_id: Some(self.id.clone()), ..Default::default() })
            .await
    }
}

const JOB_SELECT: &str = "SELECT j.*,
    (SELECT COUNT(*) FROM jobs c WHERE c.parent_id = j.id) AS child_total,
    (SELECT COUNT(*) FROM jobs c WHERE c.parent_id = j.id AND c.status = 'queued') AS c_queued,
    (SELECT COUNT(*) FROM jobs c WHERE c.parent_id = j.id AND c.status = 'running') AS c_running,
    (SELECT COUNT(*) FROM jobs c WHERE c.parent_id = j.id AND c.status = 'done') AS c_done,
    (SELECT COUNT(*) FROM jobs c WHERE c.parent_id = j.id AND c.status = 'failed') AS c_failed,
    (SELECT COUNT(*) FROM jobs c WHERE c.parent_id = j.id AND c.status = 'cancelled') AS c_cancelled
  FROM jobs j";

fn parse_status(s: &str) -> JobStatus {
    match s {
        "running" => JobStatus::Running,
        "done" => JobStatus::Done,
        "failed" => JobStatus::Failed,
        "cancelled" => JobStatus::Cancelled,
        _ => JobStatus::Queued,
    }
}

pub fn status_str(s: JobStatus) -> &'static str {
    match s {
        JobStatus::Queued => "queued",
        JobStatus::Running => "running",
        JobStatus::Done => "done",
        JobStatus::Failed => "failed",
        JobStatus::Cancelled => "cancelled",
    }
}

pub fn row_to_job(r: &rusqlite::Row) -> rusqlite::Result<Job> {
    let status: String = r.get("status")?;
    let result: Option<String> = r.get("result")?;
    let total: i64 = r.get("child_total")?;
    Ok(Job {
        id: r.get("id")?,
        kind: r.get("kind")?,
        status: parse_status(&status),
        title: r.get("title")?,
        progress: r.get::<_, f64>("progress")? as f32,
        progress_text: r.get("progress_text")?,
        error: r.get("error")?,
        result: result.and_then(|s| serde_json::from_str(&s).ok()),
        parent_id: r.get("parent_id")?,
        attempts: r.get("attempts")?,
        created_at: r.get("created_at")?,
        started_at: r.get("started_at")?,
        finished_at: r.get("finished_at")?,
        updated_at: r.get("updated_at")?,
        children: if total > 0 {
            Some(JobCounts {
                queued: r.get("c_queued")?,
                running: r.get("c_running")?,
                done: r.get("c_done")?,
                failed: r.get("c_failed")?,
                cancelled: r.get("c_cancelled")?,
            })
        } else {
            None
        },
    })
}

impl JobQueue {
    pub fn new(db: Db, events: Events) -> Self {
        let registry = registry::specs().into_iter().map(|s| (s.kind, s)).collect();
        Self {
            db,
            events,
            notify: Arc::new(Notify::new()),
            cancels: Arc::new(DashMap::new()),
            registry: Arc::new(registry),
            last_emit: Arc::new(DashMap::new()),
        }
    }

    pub async fn enqueue(
        &self,
        kind: &str,
        title: impl Into<String>,
        payload: impl Serialize,
        opts: EnqueueOpts,
    ) -> Result<String> {
        let spec = self.registry.get(kind).ok_or_else(|| Error::other(format!("unknown job kind {kind}")))?;
        let max_attempts = spec.max_attempts;
        let payload = serde_json::to_string(&payload)?;
        let (kind, title) = (kind.to_string(), title.into());
        let id = ids::new_id();
        let id2 = id.clone();
        let now = time::now_ms();
        let run_after = now + opts.delay.map(|d| d.as_millis() as i64).unwrap_or(0);
        let out = self
            .db
            .write(move |tx| {
                if let Some(key) = &opts.dedupe_key {
                    let existing: Option<String> = tx
                        .query_row(
                            "SELECT id FROM jobs WHERE dedupe_key = ?1 AND status IN ('queued','running')",
                            [key],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if let Some(e) = existing {
                        return Ok((e, false));
                    }
                }
                tx.execute(
                    "INSERT INTO jobs (id, kind, status, title, payload, parent_id, dedupe_key, priority, max_attempts, run_after, created_at, updated_at)
                     VALUES (?1, ?2, 'queued', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)",
                    params![id2, kind, title, payload, opts.parent_id, opts.dedupe_key, opts.priority, max_attempts, run_after, now],
                )?;
                Ok((id2, true))
            })
            .await?;
        if out.1 {
            self.emit(&out.0, true).await;
            self.notify.notify_one();
        }
        Ok(out.0)
    }

    pub async fn get(&self, id: &str) -> Result<Job> {
        let id = id.to_string();
        self.db
            .read(move |c| {
                Ok(c.query_row(&format!("{JOB_SELECT} WHERE j.id = ?1"), [id], row_to_job)
                    .optional()?
                    .ok_or_else(|| Error::not_found("job"))?)
            })
            .await
    }

    pub async fn children(&self, id: &str) -> Result<Vec<Job>> {
        let id = id.to_string();
        self.db
            .read(move |c| {
                let mut st = c.prepare(&format!("{JOB_SELECT} WHERE j.parent_id = ?1 ORDER BY j.created_at"))?;
                Ok(st.query_map([id], row_to_job)?.collect::<Result<Vec<_>, _>>()?)
            })
            .await
    }

    pub async fn list(
        &self,
        statuses: Vec<String>,
        kind: Option<String>,
        parent: Option<String>,
        roots: bool,
        limit: u32,
        offset: i64,
    ) -> Result<(Vec<Job>, i64)> {
        self.db
            .read(move |c| {
                let mut p = jammie_core::db::util::Params::new();
                let mut w = vec!["1=1".to_string()];
                if !statuses.is_empty() {
                    w.push(format!("j.status IN ({})", p.push_list(statuses)));
                }
                if let Some(k) = kind {
                    w.push(format!("j.kind LIKE {}", p.push(format!("{k}%"))));
                }
                if let Some(pid) = parent {
                    w.push(format!("j.parent_id = {}", p.push(pid)));
                } else if roots {
                    w.push("j.parent_id IS NULL".into());
                }
                let where_ = w.join(" AND ");
                let total: i64 =
                    c.query_row(&format!("SELECT COUNT(*) FROM jobs j WHERE {where_}"), &p.as_params()[..], |r| r.get(0))?;
                let sql = format!(
                    "{JOB_SELECT} WHERE {where_} ORDER BY CASE j.status WHEN 'running' THEN 0 WHEN 'queued' THEN 1 ELSE 2 END, j.created_at DESC LIMIT {limit} OFFSET {offset}"
                );
                let mut st = c.prepare(&sql)?;
                let jobs = st.query_map(&p.as_params()[..], row_to_job)?.collect::<Result<Vec<_>, _>>()?;
                Ok((jobs, total))
            })
            .await
    }

    /// Cancel a job and its children.
    pub async fn cancel(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        let ids: Vec<String> = self
            .db
            .write(move |tx| {
                let mut all = vec![id.clone()];
                let mut frontier = vec![id];
                while let Some(cur) = frontier.pop() {
                    let mut st = tx.prepare("SELECT id FROM jobs WHERE parent_id = ?1")?;
                    let kids: Vec<String> = st.query_map([&cur], |r| r.get(0))?.collect::<Result<_, _>>()?;
                    all.extend(kids.iter().cloned());
                    frontier.extend(kids);
                }
                let now = time::now_ms();
                for j in &all {
                    tx.execute(
                        "UPDATE jobs SET status = 'cancelled', finished_at = ?1, updated_at = ?1 WHERE id = ?2 AND status = 'queued'",
                        params![now, j],
                    )?;
                }
                Ok(all)
            })
            .await?;
        for j in &ids {
            if let Some(t) = self.cancels.get(j) {
                t.cancel();
            }
            self.emit(j, true).await;
        }
        Ok(())
    }

    pub async fn retry(&self, id: &str) -> Result<Job> {
        let id2 = id.to_string();
        let n = self
            .db
            .write(move |tx| {
                Ok(tx.execute(
                    "UPDATE jobs SET status = 'queued', error = NULL, attempts = 0, progress = 0, progress_text = NULL,
                     run_after = jm_now(), finished_at = NULL, updated_at = jm_now()
                     WHERE id = ?1 AND status IN ('failed', 'cancelled')",
                    [id2],
                )?)
            })
            .await?;
        if n == 0 {
            return Err(Error::Conflict("only failed or cancelled jobs can be retried".into()));
        }
        self.notify.notify_one();
        self.emit(id, true).await;
        self.get(id).await
    }

    pub async fn clear_finished(&self) -> Result<usize> {
        self.db
            .write(|tx| {
                Ok(tx.execute(
                    "DELETE FROM jobs WHERE status IN ('done','failed','cancelled')
                     AND (parent_id IS NULL OR parent_id NOT IN (SELECT id FROM jobs WHERE status IN ('queued','running')))",
                    [],
                )?)
            })
            .await
    }

    pub(crate) async fn report_progress(&self, id: &str, fraction: f32, text: Option<String>) {
        let now = time::now_ms();
        let due = self.last_emit.get(id).map(|t| now - *t >= 400).unwrap_or(true);
        if !due {
            return;
        }
        self.last_emit.insert(id.to_string(), now);
        let id2 = id.to_string();
        let f = fraction.clamp(0.0, 1.0) as f64;
        let _ = self
            .db
            .write(move |tx| {
                Ok(tx.execute(
                    "UPDATE jobs SET progress = ?1, progress_text = COALESCE(?2, progress_text), updated_at = ?3 WHERE id = ?4",
                    params![f, text, now, id2],
                )?)
            })
            .await;
        self.emit(id, false).await;
    }

    /// Broadcast the job (and its parent, whose child counts changed).
    async fn emit(&self, id: &str, with_parent: bool) {
        if let Ok(job) = self.get(id).await {
            let parent = job.parent_id.clone();
            self.events.broadcast(ServerMessage::Job { job });
            if with_parent {
                if let Some(p) = parent {
                    if let Ok(pj) = self.get(&p).await {
                        self.events.broadcast(ServerMessage::Job { job: pj });
                    }
                }
            }
        }
    }

    /// Start the dispatcher. Jobs left `running` by a crash are re-queued.
    pub fn start(&self, state: AppState) {
        let q = self.clone();
        let w = state.cfg.workers.clone();
        let pools: HashMap<Class, Arc<Semaphore>> = [
            (Class::Download, w.downloads.max(1)),
            (Class::Analysis, w.analysis.max(1)),
            (Class::Enrich, 2),
            (Class::General, w.general.max(1)),
        ]
        .into_iter()
        .map(|(c, n)| (c, Arc::new(Semaphore::new(n))))
        .collect();
        tokio::spawn(async move {
            let _ = q
                .db
                .write(|tx| Ok(tx.execute("UPDATE jobs SET status = 'queued', updated_at = jm_now() WHERE status = 'running'", [])?))
                .await;
            loop {
                for (class, sem) in &pools {
                    let kinds: Vec<String> =
                        q.registry.values().filter(|s| s.class == *class).map(|s| s.kind.to_string()).collect();
                    while sem.available_permits() > 0 {
                        let Ok(Some((id, kind, payload, attempt))) = q.claim(kinds.clone()).await else { break };
                        let permit = sem.clone().acquire_owned().await.expect("semaphore");
                        let q2 = q.clone();
                        let st = state.clone();
                        tokio::spawn(async move {
                            q2.run(st, id, kind, payload, attempt).await;
                            drop(permit);
                        });
                    }
                }
                tokio::select! {
                    _ = q.notify.notified() => {},
                    _ = tokio::time::sleep(Duration::from_secs(2)) => {},
                }
            }
        });
    }

    async fn claim(&self, kinds: Vec<String>) -> Result<Option<(String, String, Value, i32)>> {
        if kinds.is_empty() {
            return Ok(None);
        }
        let claimed = self
            .db
            .write(move |tx| {
                let mut p = jammie_core::db::util::Params::new();
                let list = p.push_list(kinds);
                let now = p.push(time::now_ms());
                let row: Option<(String, String, String, i32)> = tx
                    .query_row(
                        &format!(
                            "SELECT id, kind, payload, attempts FROM jobs WHERE status = 'queued' AND kind IN ({list})
                             AND run_after <= {now}
                             AND (parent_id IS NULL OR parent_id NOT IN (SELECT id FROM jobs WHERE status = 'cancelled'))
                             ORDER BY priority DESC, created_at LIMIT 1"
                        ),
                        &p.as_params()[..],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()?;
                let Some((id, kind, payload, attempts)) = row else { return Ok(None) };
                let now = time::now_ms();
                tx.execute(
                    "UPDATE jobs SET status = 'running', started_at = ?1, updated_at = ?1, attempts = attempts + 1, error = NULL WHERE id = ?2",
                    params![now, id],
                )?;
                Ok(Some((id, kind, serde_json::from_str(&payload).unwrap_or(Value::Null), attempts + 1)))
            })
            .await?;
        if let Some((id, ..)) = &claimed {
            self.emit(id, true).await;
        }
        Ok(claimed)
    }

    async fn run(&self, state: AppState, id: String, kind: String, payload: Value, attempt: i32) {
        let Some(spec) = self.registry.get(kind.as_str()) else { return };
        let token = CancellationToken::new();
        self.cancels.insert(id.clone(), token.clone());
        let ctx = JobCtx { id: id.clone(), kind: kind.clone(), payload, state, cancel: token.clone(), attempt };
        let started = std::time::Instant::now();
        let fut = (spec.handler)(ctx);
        // A job that hangs (a stuck upstream call) would hold its pool's slot for good and stall
        // everything queued behind it: give each class a time limit.
        let limit = match spec.class {
            Class::Enrich => Duration::from_secs(10 * 60),
            Class::Analysis | Class::General => Duration::from_secs(60 * 60),
            Class::Download => Duration::from_secs(3 * 60 * 60),
        };
        let mut handle = tokio::spawn(fut);
        let res = match tokio::time::timeout(limit, &mut handle).await {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => Err(Error::other(format!("job panicked: {e}"))),
            Err(_) => {
                handle.abort();
                tracing::warn!(job = %id, %kind, minutes = limit.as_secs() / 60, "job timed out");
                // Usually a busy upstream (MusicBrainz answering 503): try again later.
                Err(Error::upstream("jobs", format!("timed out after {} minutes", limit.as_secs() / 60)))
            }
        };
        self.cancels.remove(&id);
        self.last_emit.remove(&id);
        let now = time::now_ms();
        let (status, result, error, retry_at) = match res {
            Ok(v) => ("done", v.map(|v| v.to_string()), None, None),
            Err(_) if token.is_cancelled() => ("cancelled", None, None, None),
            Err(Error::Cancelled) => ("cancelled", None, None, None),
            Err(e) if e.is_transient() && attempt < spec.max_attempts => {
                let backoff = 30_000i64 * 2i64.pow((attempt - 1).clamp(0, 6) as u32);
                ("queued", None, Some(format!("{e} (retrying)")), Some(now + backoff))
            }
            Err(e) => ("failed", None, Some(e.to_string()), None),
        };
        tracing::info!(job = %id, %kind, status, elapsed_ms = started.elapsed().as_millis() as u64, error = ?error, "job finished");
        let id2 = id.clone();
        let _ = self
            .db
            .write(move |tx| {
                if status == "queued" {
                    tx.execute(
                        "UPDATE jobs SET status = 'queued', error = ?1, run_after = ?2, updated_at = ?3 WHERE id = ?4",
                        params![error, retry_at, now, id2],
                    )?;
                } else {
                    tx.execute(
                        "UPDATE jobs SET status = ?1, result = ?2, error = ?3, finished_at = ?4, updated_at = ?4,
                         progress = CASE WHEN ?1 = 'done' THEN 1.0 ELSE progress END WHERE id = ?5",
                        params![status, result, error, now, id2],
                    )?;
                }
                Ok(())
            })
            .await;
        self.emit(&id, true).await;
        self.notify.notify_one();
    }

    /// Wait until a job reaches a terminal state (used by parent jobs orchestrating children).
    pub async fn wait(&self, id: &str, cancel: &CancellationToken) -> Result<Job> {
        loop {
            let j = self.get(id).await?;
            if matches!(j.status, JobStatus::Done | JobStatus::Failed | JobStatus::Cancelled) {
                return Ok(j);
            }
            tokio::select! {
                _ = cancel.cancelled() => return Err(Error::Cancelled),
                _ = tokio::time::sleep(Duration::from_millis(750)) => {},
            }
        }
    }
}
