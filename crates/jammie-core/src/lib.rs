//! Shared foundation for Jammie: configuration, database, text normalisation, ids, HTTP.

pub mod cache;
pub mod config;
pub mod db;
pub mod error;
pub mod http;
pub mod ids;
pub mod text;
pub mod throttle;
pub mod time;

pub use error::{Error, Result};

/// Version string reported by the server and used in the HTTP user agent.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
