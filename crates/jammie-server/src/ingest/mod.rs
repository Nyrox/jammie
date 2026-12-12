//! Getting music into the library: staging, analysis, matching and committing files.
//!
//! * [`place`] — matching metadata onto albums/tracks and attaching sources (pure SQL).
//! * [`file`] — analysing one audio file (probe, hash, fingerprint, loudness, artwork), uploading
//!   it to the bucket and placing it.
//! * jobs: `import.files` (uploaded batches), `import.folder` (server folders),
//!   `import.jellyfin` (+ per-album children), `export.folder`.
//! * [`zip`] — streamed album downloads.

use crate::jobs::{Class, JobSpec};

pub mod export;
pub mod file;
pub mod jellyfin;
pub mod jobs;
pub mod paths;
pub mod place;
pub mod zip;

#[cfg(test)]
mod tests;

// Public API for other modules (acquisition from remote providers, maintenance).
#[allow(unused_imports)]
pub use file::{ExternalRef, Hints, ImportReport, ImportSession, import_file};
#[allow(unused_imports)]
pub use place::{NewSource, PlaceOptions, Placed, TrackMeta, meta_from_tags, place};

pub fn job_specs() -> Vec<JobSpec> {
    vec![
        crate::job_spec!(jobs::KIND_FILES, Class::Analysis, 2, jobs::job_files),
        crate::job_spec!(jobs::KIND_FOLDER, Class::Analysis, 2, jobs::job_folder),
        crate::job_spec!(jellyfin::KIND_IMPORT, Class::General, 1, jellyfin::job_import),
        crate::job_spec!(jellyfin::KIND_ALBUM, Class::Download, 4, jellyfin::job_album),
        crate::job_spec!(export::KIND_EXPORT, Class::General, 1, export::job_export),
    ]
}
