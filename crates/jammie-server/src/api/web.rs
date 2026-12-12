//! Serves the single-page web client: embedded at build time (`web/dist`), or from
//! `JAMMIE_WEB_DIR` when set (development / custom builds).

use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderValue, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;

use crate::state::AppState;

#[derive(RustEmbed)]
#[folder = "../../web/dist/"]
#[allow_missing = true]
struct Assets;

fn cache_control(path: &str) -> &'static str {
    if path.starts_with("assets/") {
        // Vite fingerprints everything under assets/.
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    }
}

fn respond(path: &str, bytes: Vec<u8>) -> Response {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let mut res = Response::new(Body::from(bytes));
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_str(mime.as_ref()).unwrap_or(HeaderValue::from_static("application/octet-stream")));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache_control(path)));
    if path == "index.html" {
        // 'wasm-unsafe-eval' lets the MilkDrop visualizer compile preset equations to WebAssembly
        // (eel-wasm in Butterchurn). It permits WebAssembly compilation only, not JS eval.
        h.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(
                "default-src 'self'; img-src 'self' data: blob: https:; media-src 'self' blob: https:; style-src 'self' 'unsafe-inline'; connect-src 'self' ws: wss:; script-src 'self' https://www.youtube.com 'wasm-unsafe-eval'; frame-src https://www.youtube-nocookie.com https://www.youtube.com; worker-src 'self' blob:; frame-ancestors 'none'",
            ),
        );
    }
    res
}

async fn load(s: &AppState, path: &str) -> Option<Vec<u8>> {
    if let Some(dir) = &s.cfg.web_dir {
        let p = dir.join(path);
        // Reject traversal outside the web dir.
        let canon_dir = tokio::fs::canonicalize(dir).await.ok()?;
        let canon = tokio::fs::canonicalize(&p).await.ok()?;
        if !canon.starts_with(&canon_dir) {
            return None;
        }
        return tokio::fs::read(canon).await.ok();
    }
    Assets::get(path).map(|f| f.data.into_owned())
}

pub async fn serve(State(s): State<AppState>, method: Method, uri: Uri) -> Response {
    if method != Method::GET && method != Method::HEAD {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let path = uri.path().trim_start_matches('/');
    if path.starts_with("api/") {
        return crate::error::not_found("no such endpoint").into_response();
    }
    if !path.is_empty() && !path.ends_with('/') {
        if let Some(bytes) = load(&s, path).await {
            return respond(path, bytes);
        }
        // Missing static asset (has an extension) → 404 rather than the SPA shell.
        if path.rsplit('/').next().is_some_and(|f| f.contains('.')) && !path.ends_with(".html") {
            return StatusCode::NOT_FOUND.into_response();
        }
    }
    match load(&s, "index.html").await {
        Some(bytes) => respond("index.html", bytes),
        None => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            "<!doctype html><title>Jammie</title><p>The web client is not built. Run <code>npm run build</code> in <code>web/</code> or set <code>JAMMIE_WEB_DIR</code>. The API is available under <a href=\"/api/docs\">/api/docs</a>.</p>",
        )
            .into_response(),
    }
}
