//! Every job kind the server knows, with its worker pool and retry policy.
//! Feature modules contribute their own kinds through `job_specs()`.

use super::{Class, JobSpec};

/// `spec!("kind", Class::X, max_attempts, path::to::handler)` where the handler is
/// `async fn(JobCtx) -> Result<Option<serde_json::Value>>`.
#[macro_export]
macro_rules! job_spec {
    ($kind:expr, $class:expr, $attempts:expr, $f:path) => {
        $crate::jobs::JobSpec { kind: $kind, class: $class, max_attempts: $attempts, handler: |ctx| Box::pin($f(ctx)) }
    };
}

pub fn specs() -> Vec<JobSpec> {
    let mut v = vec![
        crate::job_spec!("maintenance.search_reindex", Class::General, 1, crate::maintenance::job_reindex),
        crate::job_spec!("maintenance.rescan", Class::Analysis, 1, crate::maintenance::job_rescan),
    ];
    v.extend(crate::ingest::job_specs());
    v.extend(crate::enrich::job_specs());
    v.extend(crate::lastfm::job_specs());
    v.extend(crate::acquire::job_specs());
    v.extend(crate::playlists::job_specs());
    let _ = Class::General;
    v
}
