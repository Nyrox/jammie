//! Process bootstrap: configuration → state → background services → HTTP server.

use std::net::SocketAddr;
use std::time::Duration;

use anyhow::Context;
use dashmap::DashMap;
use jammie_core::cache::ProviderCache;
use jammie_core::config::Config;
use jammie_core::db::Db;
use jammie_core::{http, time};
use jammie_media::MediaTools;
use tracing_subscriber::EnvFilter;

use crate::diskcache::DiskCache;
use crate::events::Events;
use crate::integrations::IntegrationsHandle;
use crate::jobs::JobQueue;
use crate::settings::SettingsStore;
use crate::state::{AppState, Inner, ToolInfo, auth_cache};
use crate::storage::Storage;
use crate::sync::sessions::Sessions;

pub fn init_tracing(cfg: &Config) {
    let filter = EnvFilter::try_from_env("JAMMIE_LOG")
        .or_else(|_| EnvFilter::try_from_default_env())
        .unwrap_or_else(|_| EnvFilter::new("info,tower_http=warn,hyper=warn,reqwest=warn,discord_rich_presence=error"));
    let b = tracing_subscriber::fmt().with_env_filter(filter).with_target(false);
    if cfg.log_json {
        b.json().init();
    } else {
        b.init();
    }
}

async fn open_db(cfg: &Config, storage: &Storage) -> anyhow::Result<Db> {
    std::fs::create_dir_all(&cfg.data_dir).with_context(|| format!("creating {}", cfg.data_dir.display()))?;
    let path = cfg.db_path();
    if !path.exists() && cfg.backup.restore_on_empty {
        match crate::backup::restore_latest(storage, &path).await {
            Ok(Some(key)) => tracing::warn!(%key, "database was missing — restored the latest backup from storage"),
            Ok(None) => {}
            Err(e) => tracing::error!(error = %e, "restoring the latest backup failed; starting with an empty database"),
        }
    }
    let readers = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(4, 16);
    Ok(Db::open(&path, readers).await.context("opening database")?)
}

pub async fn build_state(cfg: Config) -> anyhow::Result<AppState> {
    let storage = Storage::from_config(&cfg).context("configuring storage")?;
    let db = open_db(&cfg, &storage).await?;
    let repaired = db
        .write(|tx| {
            let n = crate::library::genres::seed_builtin(tx)?;
            if n > 0 {
                tracing::info!(genres = n, "seeded genre taxonomy");
            }
            // Artist lookups go ahead of album identification (also those queued before that rule).
            tx.execute("UPDATE jobs SET priority = 1 WHERE kind = 'enrich.artist' AND status = 'queued' AND priority < 1", [])?;
            let mut repaired = crate::library::credits::repair_joined_artists(tx)?;
            repaired.extend(crate::library::credits::repair_with_joined_artists(tx)?);
            Ok(repaired)
        })
        .await?;
    let settings = SettingsStore::load(db.clone()).await?;
    let cache = DiskCache::new(cfg.cache_dir.clone(), cfg.cache_max_bytes)?;
    let media = MediaTools::new(cfg.ffmpeg.clone(), cfg.ffprobe.clone());
    let events = Events::new();
    let jobs = JobQueue::new(db.clone(), events.clone());
    let provider_cache = ProviderCache::new(db.clone());
    let client = http::build_client(&http::user_agent(cfg.http_contact.as_deref()));
    let work_dir = cfg.data_dir.join("tools");
    let integrations = IntegrationsHandle::new(client.clone(), provider_cache.clone(), cfg.ytdlp.clone(), work_dir);
    let sessions = Sessions::new(events.clone());
    let state = AppState::new(Inner {
        cfg,
        db,
        storage,
        cache,
        media,
        events,
        jobs,
        settings,
        provider_cache,
        http: client,
        auth_cache: auth_cache(),
        last_seen: DashMap::new(),
        sessions,
        integrations,
        tools: arc_swap::ArcSwap::from_pointee(ToolInfo::default()),
        started_at: time::now_ms(),
    });
    refresh_tools(&state).await;
    // Albums whose joined artist credits were just split: identify them again with the real artists.
    for album in repaired {
        if let Err(e) = crate::enrich::enqueue_album(&state, &album, true, false).await {
            tracing::warn!(album = %album, error = %e, "could not queue identification after splitting credits");
        }
    }
    Ok(state)
}

/// Detect ffmpeg / ffprobe / yt-dlp versions.
pub async fn refresh_tools(s: &AppState) {
    let (ffmpeg, ffprobe) = s.media.versions().await;
    let ytdlp = s.integrations.get(&s.settings).sources.ytdlp().version().await;
    if ffmpeg.is_none() || ffprobe.is_none() {
        tracing::warn!("ffmpeg/ffprobe not found — analysis, transcoding and imports will fail (set JAMMIE_FFMPEG / JAMMIE_FFPROBE)");
    }
    if ytdlp.is_none() {
        tracing::warn!("yt-dlp not found — YouTube/SoundCloud streaming and downloads are disabled (set JAMMIE_YTDLP)");
    }
    s.tools.store(std::sync::Arc::new(ToolInfo { ffmpeg, ffprobe, ytdlp }));
}

async fn bootstrap_owner(s: &AppState) -> anyhow::Result<()> {
    if crate::auth::owner_exists(s).await? {
        return Ok(());
    }
    if let (Some(u), Some(p)) = (s.cfg.owner_username.clone(), s.cfg.owner_password.clone()) {
        crate::auth::create_owner(s, &u, &p).await?;
        tracing::info!(username = %u, "owner account created from JAMMIE_OWNER_* environment");
    } else {
        tracing::info!("no owner account yet — open the web UI to complete setup");
    }
    Ok(())
}

pub async fn serve(cfg: Config) -> anyhow::Result<()> {
    let listen = cfg.listen.clone();
    let state = build_state(cfg).await?;
    bootstrap_owner(&state).await?;

    // Playlist items downloaded (or added) since they were imported as remote tracks, and
    // albums whose missing tracks arrived after identification.
    let tidy = state
        .db
        .write(|tx| Ok((crate::playlists::link_remote_items(tx)?, crate::enrich::album::drop_present_everywhere(tx)?)))
        .await;
    match tidy {
        Ok((items, albums)) if items + albums > 0 => tracing::info!(items, albums, "linked playlist items and updated missing tracks"),
        Ok(_) => {}
        Err(e) => tracing::warn!(error = %e, "could not link playlist items or update missing tracks"),
    }

    state.jobs.start(state.clone());
    crate::lastfm::spawn(state.clone());
    crate::search::spawn_indexer(state.clone());
    state.events.spawn_change_watcher(state.db.clone());
    state.cache.spawn_evictor();
    crate::maintenance::spawn_scheduler(state.clone());
    crate::relay::start().await;

    let app = crate::api::router(state.clone());
    let addr: SocketAddr = listen.parse().with_context(|| format!("invalid JAMMIE_LISTEN {listen}"))?;
    let listener = tokio::net::TcpListener::bind(addr).await.with_context(|| format!("binding {addr}"))?;
    tracing::info!(%addr, version = jammie_core::VERSION, storage = state.storage.kind, "Jammie is listening");
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    tracing::info!("shutting down");
    // Give in-flight DB writes a moment, then checkpoint.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let _ = state.db.maintenance().await;
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = term => {},
    }
}

pub async fn reset_password(cfg: Config, password: &str) -> anyhow::Result<()> {
    let state = build_state(cfg).await?;
    if !crate::auth::owner_exists(&state).await? {
        anyhow::bail!("no owner account exists yet — complete setup in the web UI first");
    }
    crate::auth::set_password(&state, password).await?;
    println!("Password updated.");
    Ok(())
}

pub async fn revoke_all(cfg: Config) -> anyhow::Result<()> {
    let state = build_state(cfg).await?;
    let n = state
        .db
        .write(|tx| Ok(tx.execute("UPDATE devices SET revoked_at = ?1 WHERE revoked_at IS NULL", [time::now_ms()])?))
        .await?;
    println!("Revoked {n} device(s).");
    Ok(())
}

pub async fn check(cfg: Config) -> anyhow::Result<()> {
    let state = build_state(cfg).await?;
    state.storage.ping().await.context("storage")?;
    let tools = state.tools.load();
    println!("database: ok ({})", state.cfg.db_path().display());
    println!("storage:  ok ({})", state.storage.kind);
    println!("ffmpeg:   {}", tools.ffmpeg.as_deref().unwrap_or("MISSING"));
    println!("ffprobe:  {}", tools.ffprobe.as_deref().unwrap_or("MISSING"));
    println!("yt-dlp:   {}", tools.ytdlp.as_deref().unwrap_or("MISSING"));
    Ok(())
}
