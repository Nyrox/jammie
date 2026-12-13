use crate::common::*;

dto_enum! {
    pub enum JobStatus { Queued, Running, Done, Failed, Cancelled }
}

dto! {
    pub struct JobCounts {
        pub queued: i32,
        pub running: i32,
        pub done: i32,
        pub failed: i32,
        pub cancelled: i32,
    }

    pub struct Job {
        pub id: Id,
        /// e.g. `ingest.batch`, `download.album`, `enrich.album`, `import.jellyfin`
        pub kind: String,
        pub status: JobStatus,
        pub title: String,
        /// 0..1
        pub progress: f32,
        pub progress_text: Option<String>,
        pub error: Option<String>,
        pub result: Option<serde_json::Value>,
        pub parent_id: Option<Id>,
        pub attempts: i32,
        pub created_at: i64,
        pub started_at: Option<i64>,
        pub finished_at: Option<i64>,
        pub updated_at: i64,
        /// For parent jobs: status counts of children.
        pub children: Option<JobCounts>,
    }

    #[derive(Default, utoipa::IntoParams)]
    #[serde(default)]
    #[cfg_attr(test, ts(optional_fields))]
    #[into_params(parameter_in = Query)]
    pub struct JobsQuery {
        /// Comma separated statuses.
        pub status: Option<String>,
        pub kind: Option<String>,
        pub parent_id: Option<String>,
        /// Only top-level jobs (default true).
        pub roots: Option<bool>,
        pub limit: Option<u32>,
        pub cursor: Option<String>,
    }

    pub struct JobRef {
        pub job_id: Id,
    }
}
