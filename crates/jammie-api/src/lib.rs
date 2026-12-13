//! Jammie wire protocol: every JSON type exchanged between server and clients.
//!
//! * `cargo test -p jammie-api` regenerates the TypeScript bindings in `web/src/api/gen/`.
//!   ts-rs is a dev-dependency: the `TS` derives and `#[ts(...)]` attributes only exist
//!   under `cfg(test)`, so write them as `#[cfg_attr(test, ts(...))]`.
//! * Types also derive `utoipa::ToSchema`; the server publishes an OpenAPI document at
//!   `/api/v1/openapi.json` for native clients.
//!
//! Conventions: ids are ULID strings, timestamps are unix milliseconds, enums are snake_case
//! strings. Response `Option`s are always present (as `null`); request `Option`s may be omitted.

/// Apply the standard derives to DTO items.
macro_rules! dto {
    ($($item:item)*) => { $(
        #[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
        #[cfg_attr(test, derive(ts_rs::TS), ts(export))]
        $item
    )* };
}

/// Apply the standard derives to simple string enums.
macro_rules! dto_enum {
    ($($item:item)*) => { $(
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
        #[serde(rename_all = "snake_case")]
        #[cfg_attr(test, derive(ts_rs::TS), ts(export))]
        $item
    )* };
}

pub mod auth;
pub mod browse;
pub mod common;
pub mod imports;
pub mod jobs;
pub mod library;
pub mod metadata;
pub mod playback;
pub mod playlists;
pub mod radio;
pub mod remote;
pub mod search;
pub mod settings;
pub mod sync;
pub mod ws;

pub use auth::*;
pub use browse::*;
pub use common::*;
pub use imports::*;
pub use jobs::*;
pub use library::*;
pub use metadata::*;
pub use playback::*;
pub use playlists::*;
pub use radio::*;
pub use remote::*;
pub use search::*;
pub use settings::*;
pub use sync::*;
pub use ws::*;
