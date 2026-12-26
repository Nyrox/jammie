//! Jammie — self-hosted music server.

mod api;
mod acquire;
mod app;
mod artwork;
mod auth;
mod backup;
mod discord;
mod diskcache;
mod enrich;
mod error;
mod events;
mod ingest;
mod integrations;
mod jobs;
mod lastfm;
mod library;
mod maintenance;
mod media;
mod oauth;
mod playlists;
mod plays;
mod reco;
mod relay;
mod remote;
mod search;
mod settings;
mod songmatch;
mod state;
mod storage;
mod sync;
mod util;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "jammie", version = jammie_core::VERSION, about = "Self-hosted music server")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run the server (default). Configuration comes from `JAMMIE_*` environment variables.
    Serve,
    /// Print the OpenAPI document (JSON) and exit.
    Openapi,
    /// Reset the owner password (prompts are not used: pass the new password as an argument).
    ResetPassword { password: String },
    /// Revoke every device token (everyone must log in again).
    RevokeAll,
    /// Check configuration, database and storage, then exit.
    Check,
}

fn main() -> anyhow::Result<()> {
    jammie_core::http::install_crypto_provider();
    let cli = Cli::parse();
    if let Some(Command::Openapi) = cli.command {
        println!("{}", api::openapi_json());
        return Ok(());
    }
    let cfg = jammie_core::config::Config::from_env()?;
    app::init_tracing(&cfg);
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().thread_name("jammie").build()?;
    rt.block_on(async move {
        match cli.command.unwrap_or(Command::Serve) {
            Command::Serve => app::serve(cfg).await,
            Command::ResetPassword { password } => app::reset_password(cfg, &password).await,
            Command::RevokeAll => app::revoke_all(cfg).await,
            Command::Check => app::check(cfg).await,
            Command::Openapi => unreachable!(),
        }
    })
}
