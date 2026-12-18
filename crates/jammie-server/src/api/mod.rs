//! HTTP API (`/api/v1`), OpenAPI document, health endpoints and the embedded web client.

pub mod acquire;
pub mod admin;
pub mod auth;
pub mod browse;
pub mod imports;
pub mod jobs;
pub mod library;
pub mod media;
pub mod metadata;
pub mod oauth;
pub mod playlists;
pub mod lyrics;
pub mod radio;
pub mod remote;
pub mod search;
pub mod settings;
pub mod sync;
pub mod web;

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use jammie_core::Result;
use rusqlite::{Connection, Transaction};
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{NotForContentType, Predicate, SizeAbove};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;
use utoipa::OpenApi;
use utoipa_axum::router::OpenApiRouter;
use utoipa_scalar::{Scalar, Servable};

use crate::error::Res;
use crate::state::AppState;

#[derive(OpenApi)]
#[openapi(
    info(title = "Jammie", description = "Self-hosted music server. See docs/API.md and docs/PROTOCOL.md."),
    modifiers(&SecurityAddon),
    security(("bearer" = []), ("cookie" = [])),
    tags(
        (name = "auth"), (name = "library"), (name = "genres"), (name = "tags"), (name = "browse"),
        (name = "search"), (name = "remote"), (name = "imports"), (name = "jobs"), (name = "metadata"),
        (name = "playlists"), (name = "radio"), (name = "media"), (name = "sync"), (name = "settings"), (name = "admin")
    )
)]
pub struct ApiDoc;

struct SecurityAddon;
impl utoipa::Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::security::{ApiKey, ApiKeyValue, HttpAuthScheme, HttpBuilder, SecurityScheme};
        let c = openapi.components.get_or_insert_with(Default::default);
        c.add_security_scheme("bearer", SecurityScheme::Http(HttpBuilder::new().scheme(HttpAuthScheme::Bearer).build()));
        c.add_security_scheme("cookie", SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::new(crate::auth::COOKIE_NAME))));
    }
}

/// Run a read-only closure on a pooled connection.
pub(crate) async fn rd<T, F>(s: &AppState, f: F) -> Res<T>
where
    T: Send + 'static,
    F: FnOnce(&Connection) -> Result<T> + Send + 'static,
{
    Ok(s.db.read(f).await?)
}

/// Run a closure in a write transaction.
pub(crate) async fn wr<T, F>(s: &AppState, f: F) -> Res<T>
where
    T: Send + 'static,
    F: FnOnce(&Transaction) -> Result<T> + Send + 'static,
{
    Ok(s.db.write(f).await?)
}

pub(crate) fn no_content() -> StatusCode {
    StatusCode::NO_CONTENT
}

/// The OpenAPI document and the `/api/v1` router.
pub fn api_parts() -> (Router<AppState>, utoipa::openapi::OpenApi) {
    let (router, doc) = OpenApiRouter::with_openapi(ApiDoc::openapi())
        .merge(auth::routes())
        .merge(library::routes())
        .merge(browse::routes())
        .merge(search::routes())
        .merge(remote::routes())
        .merge(imports::routes())
        .merge(jobs::routes())
        .merge(metadata::routes())
        .merge(playlists::routes())
        .merge(radio::routes())
        .merge(lyrics::routes())
        .merge(media::routes())
        .merge(sync::routes())
        .merge(settings::routes())
        .merge(oauth::routes())
        .merge(admin::routes())
        .merge(acquire::routes())
        .split_for_parts();
    (router, doc)
}

pub fn openapi_json() -> String {
    let (_, mut doc) = api_parts();
    doc.servers = Some(vec![utoipa::openapi::Server::new("/api/v1")]);
    doc.to_pretty_json().unwrap_or_default()
}

async fn healthz() -> &'static str {
    "ok"
}

async fn readyz(State(s): State<AppState>) -> Response {
    let db = s.db.read(|c| Ok(c.query_row("SELECT 1", [], |r| r.get::<_, i64>(0))?)).await;
    let storage = tokio::time::timeout(Duration::from_secs(5), s.storage.ping()).await;
    match (db, storage) {
        (Ok(_), Ok(Ok(()))) => (StatusCode::OK, "ready").into_response(),
        (Err(e), _) => (StatusCode::SERVICE_UNAVAILABLE, format!("database: {e}")).into_response(),
        (_, Ok(Err(e))) => (StatusCode::SERVICE_UNAVAILABLE, format!("storage: {e}")).into_response(),
        (_, Err(_)) => (StatusCode::SERVICE_UNAVAILABLE, "storage: timeout").into_response(),
    }
}

async fn api_not_found() -> Response {
    crate::error::not_found("no such endpoint").into_response()
}

pub fn router(state: AppState) -> Router {
    let (api, mut doc) = api_parts();
    doc.servers = Some(vec![utoipa::openapi::Server::new("/api/v1")]);
    let doc = Arc::new(doc);
    let doc_json = doc.clone();
    let api = api
        .route("/openapi.json", get(move || async move { axum::Json(doc_json.as_ref().clone()) }))
        .route("/ws", get(crate::sync::ws::handler))
        .route("/relay", get(crate::relay::handler))
        .fallback(api_not_found);

    let compression = CompressionLayer::new().compress_when(
        SizeAbove::new(1024)
            .and(NotForContentType::new("audio/"))
            .and(NotForContentType::new("image/"))
            .and(NotForContentType::new("application/zip"))
            .and(NotForContentType::const_new("application/octet-stream")),
    );

    Router::new()
        .nest("/api/v1", api)
        .merge(Scalar::with_url("/api/docs", doc.as_ref().clone()))
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .fallback(web::serve)
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
        .layer(compression)
        .layer(SetResponseHeaderLayer::if_not_present(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::REFERRER_POLICY,
            HeaderValue::from_static("same-origin"),
        ))
        .layer(app_cors())
        .layer(TraceLayer::new_for_http().make_span_with(|req: &axum::http::Request<_>| {
            tracing::debug_span!("http", method = %req.method(), path = %req.uri().path())
        }))
        .layer(CatchPanicLayer::new())
        .with_state(state)
}

/// The Android app's pages come from `http://localhost` (no port) and call this server with a
/// bearer token: allow that origin (no cookies are involved, so no credentials).
fn app_cors() -> tower_http::cors::CorsLayer {
    use tower_http::cors::{AllowOrigin, Any, CorsLayer};
    CorsLayer::new()
        .allow_origin(AllowOrigin::list([
            HeaderValue::from_static("http://localhost"),
            HeaderValue::from_static("https://localhost"),
            HeaderValue::from_static("capacitor://localhost"),
        ]))
        .allow_methods(Any)
        .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE, header::ACCEPT, header::RANGE])
        .expose_headers([header::CONTENT_RANGE, header::ACCEPT_RANGES, header::CONTENT_LENGTH, header::CONTENT_TYPE])
        .max_age(std::time::Duration::from_secs(3600))
}
