//! Acquisition from remote providers: download to the library, or add as stream-only.

use jammie_api::*;
use jammie_core::Result;

use crate::jobs::EnqueueOpts;
use crate::state::AppState;

pub fn job_specs() -> Vec<crate::jobs::JobSpec> {
    vec![]
}

/// Queue a download of one remote track into the library.
pub async fn enqueue_remote_track(s: &AppState, t: &RemoteTrack, parent: Option<&str>) -> Result<String> {
    let title = format!("Download “{}” by {}", t.title, t.artist);
    s.jobs
        .enqueue(
            "acquire.track",
            title,
            serde_json::json!({ "provider": t.provider, "id": t.id, "track": t }),
            EnqueueOpts {
                parent_id: parent.map(str::to_string),
                dedupe_key: Some(format!("acquire:{}:{}", crate::api::remote::provider_str(t.provider), t.id)),
                ..Default::default()
            },
        )
        .await
}
