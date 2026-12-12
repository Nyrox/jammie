//! MilkDrop presets for the web visualizer (see `crate::visualizer`).

use axum::Json;
use axum::extract::{Query, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::auth::AuthDevice;
use crate::error::{ApiResult, Res};
use crate::state::AppState;
use crate::visualizer::PresetIndex;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(index)).routes(routes!(preset)).routes(routes!(license))
}

/// Presets don't change for a given pack commit.
const CACHE: &str = "private, max-age=604800";

#[utoipa::path(get, path = "/visualizer/presets", tag = "visualizer",
    responses((status = 200, body = PresetIndex), (status = 502, description = "the preset source is unreachable")))]
async fn index(State(s): State<AppState>, _d: AuthDevice) -> ApiResult<PresetIndex> {
    Ok(Json(s.visualizer.index(&s.http, &s.cache).await?.as_ref().clone()))
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PresetQuery {
    /// A path from the preset index, e.g. `Fractal/Nested Circle/Foo - Bar.milk`.
    pub path: String,
}

#[utoipa::path(get, path = "/visualizer/preset", tag = "visualizer", params(PresetQuery),
    responses((status = 200, description = "the .milk file (Windows-1252 text)"), (status = 404, description = "not in the index"),
        (status = 502, description = "the preset source is unreachable")))]
async fn preset(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<PresetQuery>) -> Res<Response> {
    let bytes = s.visualizer.preset(&s.http, &s.cache, &q.path).await?;
    Ok(text(bytes, "text/plain; charset=windows-1252"))
}

#[utoipa::path(get, path = "/visualizer/license", tag = "visualizer",
    responses((status = 200, description = "the preset pack's license note (Markdown source, served as text/plain)")))]
async fn license(State(s): State<AppState>, _d: AuthDevice) -> Res<Response> {
    let bytes = s.visualizer.license(&s.http, &s.cache).await?;
    // text/plain so browsers display it rather than download it.
    Ok(text(bytes, "text/plain; charset=utf-8"))
}

fn text(bytes: Vec<u8>, content_type: &'static str) -> Response {
    let mut res = bytes.into_response();
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(CACHE));
    res
}

#[cfg(test)]
mod tests {
    //! Against a mock GitHub (tree API + raw files) on loopback. No real service is contacted.

    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use axum::body::Body;
    use axum::extract::Path;
    use axum::http::{Request, StatusCode};
    use axum::routing::get;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use crate::visualizer::{PACK_COMMIT, PACK_REPO, Source};

    use super::*;

    #[derive(Default)]
    struct Mock {
        /// Requests seen, by path.
        hits: HashMap<String, usize>,
        /// Answer everything with this status instead.
        fail: Option<StatusCode>,
    }
    type Shared = Arc<Mutex<Mock>>;

    const FILES: &[(&str, &str)] = &[
        ("Dancer/Aurora/a.milk", "[preset00]\nzoom=1.0\n"),
        ("Fractal/Rings/x & y #2.milk", "[preset00]\nzoom=0.9\n"),
        ("LICENSE.md", "Presets are public domain-ish."),
    ];

    fn tree() -> Value {
        json!({
            "sha": PACK_COMMIT,
            "truncated": false,
            "tree": [
                { "path": "Dancer", "type": "tree" },
                { "path": "Dancer/Aurora", "type": "tree" },
                { "path": "Dancer/Aurora/a.milk", "type": "blob" },
                { "path": "Fractal/Rings/x & y #2.milk", "type": "blob" },
                { "path": "! Transition/fade.milk", "type": "blob" },
                { "path": "README.md", "type": "blob" },
                { "path": "LICENSE.md", "type": "blob" },
                { "path": "Dancer/notes.txt", "type": "blob" },
            ]
        })
    }

    fn hit(m: &Shared, path: &str) -> Option<StatusCode> {
        let mut m = m.lock().unwrap();
        *m.hits.entry(path.to_string()).or_default() += 1;
        m.fail
    }

    async fn serve_mock(m: Shared) -> String {
        let trees = format!("/repos/{PACK_REPO}/git/trees/{{sha}}");
        let app = axum::Router::new()
            .route(
                &trees,
                get(|State(m): State<Shared>, Path(sha): Path<String>| async move {
                    if let Some(st) = hit(&m, "tree") {
                        return st.into_response();
                    }
                    if sha != PACK_COMMIT {
                        return StatusCode::NOT_FOUND.into_response();
                    }
                    Json(tree()).into_response()
                }),
            )
            .fallback(|State(m): State<Shared>, req: Request<Body>| async move {
                let path = urlencoding_decode(req.uri().path());
                if let Some(st) = hit(&m, &path) {
                    return st.into_response();
                }
                let prefix = format!("/raw/{PACK_REPO}/{PACK_COMMIT}/");
                match path.strip_prefix(&prefix).and_then(|p| FILES.iter().find(|(f, _)| *f == p)) {
                    Some((_, body)) => body.to_string().into_response(),
                    None => StatusCode::NOT_FOUND.into_response(),
                }
            })
            .with_state(m);
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        format!("http://{addr}")
    }

    /// Percent-decode a URL path.
    fn urlencoding_decode(p: &str) -> String {
        let b = p.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'%' && i + 2 < b.len() {
                if let Ok(v) = u8::from_str_radix(&p[i + 1..i + 3], 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
            }
            out.push(b[i]);
            i += 1;
        }
        String::from_utf8(out).unwrap()
    }

    struct Harness {
        app: axum::Router,
        s: AppState,
        token: String,
        mock: Shared,
        base: String,
        _dir: tempfile::TempDir,
    }

    async fn harness() -> Harness {
        let dir = tempfile::tempdir().unwrap();
        let s = crate::app::build_state(crate::api::metadata::tests::config(dir.path())).await.expect("state");
        let mock = Shared::default();
        let base = serve_mock(mock.clone()).await;
        s.visualizer.set_source(Source::GitHub { api: base.clone(), raw: format!("{base}/raw") }).await;
        let (token, _) = crate::auth::create_device(&s, Some("browser".into()), None, None, None).await.unwrap();
        Harness { app: crate::api::router(s.clone()), s, token, mock, base, _dir: dir }
    }

    impl Harness {
        async fn get(&self, uri: &str) -> (StatusCode, Option<String>, Vec<u8>) {
            let req = Request::builder().uri(format!("/api/v1{uri}")).header(header::AUTHORIZATION, format!("Bearer {}", self.token));
            let res = self.app.clone().oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
            let status = res.status();
            let ct = res.headers().get(header::CONTENT_TYPE).map(|v| v.to_str().unwrap().to_string());
            let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
            (status, ct, bytes.to_vec())
        }

        async fn json(&self, uri: &str) -> (StatusCode, Value) {
            let (st, _, b) = self.get(uri).await;
            (st, serde_json::from_slice(&b).unwrap_or(Value::Null))
        }

        fn hits(&self, path: &str) -> usize {
            self.mock.lock().unwrap().hits.get(path).copied().unwrap_or(0)
        }
    }

    fn q(path: &str) -> String {
        url::form_urlencoded::Serializer::new(String::new()).append_pair("path", path).finish()
    }

    #[tokio::test]
    async fn index_lists_presets_once_and_is_cached_on_disk() {
        let h = harness().await;
        let (st, v) = h.json("/visualizer/presets").await;
        assert_eq!(st, StatusCode::OK, "{v}");
        assert_eq!(v["presets"], json!(["Dancer/Aurora/a.milk", "Fractal/Rings/x & y #2.milk"]));
        assert_eq!(v["commit"], PACK_COMMIT);
        assert!(v["source_url"].as_str().unwrap().contains(PACK_REPO));
        h.json("/visualizer/presets").await;
        assert_eq!(h.hits("tree"), 1, "kept in memory");

        // A fresh process (empty memory) reads the disk cache instead of asking upstream.
        h.s.visualizer.set_source(Source::GitHub { api: h.base.clone(), raw: format!("{}/raw", h.base) }).await;
        let (st, _) = h.json("/visualizer/presets").await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(h.hits("tree"), 1, "served from the disk cache");
    }

    #[tokio::test]
    async fn serves_listed_presets_and_caches_them() {
        let h = harness().await;
        let path = "Fractal/Rings/x & y #2.milk";
        let (st, ct, body) = h.get(&format!("/visualizer/preset?{}", q(path))).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(ct.as_deref(), Some("text/plain; charset=windows-1252"));
        assert_eq!(body, b"[preset00]\nzoom=0.9\n");
        let raw = format!("/raw/{PACK_REPO}/{PACK_COMMIT}/{path}");
        assert_eq!(h.hits(&raw), 1, "special characters reach upstream intact");
        h.get(&format!("/visualizer/preset?{}", q(path))).await;
        assert_eq!(h.hits(&raw), 1, "second request served from the disk cache");

        let (st, ct, body) = h.get("/visualizer/license").await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(ct.as_deref(), Some("text/plain; charset=utf-8"));
        assert_eq!(body, b"Presets are public domain-ish.");
    }

    #[tokio::test]
    async fn only_indexed_presets_can_be_fetched() {
        let h = harness().await;
        for bad in ["README.md", "LICENSE.md", "! Transition/fade.milk", "Dancer/../LICENSE.md", "../../etc/passwd", "/Dancer/Aurora/a.milk", "Dancer/Aurora/missing.milk", ""] {
            let (st, _, _) = h.get(&format!("/visualizer/preset?{}", q(bad))).await;
            assert_eq!(st, StatusCode::NOT_FOUND, "{bad:?}");
        }
        let fetched: usize = h.mock.lock().unwrap().hits.keys().filter(|k| k.starts_with("/raw/")).count();
        assert_eq!(fetched, 0, "nothing outside the index is requested upstream");
    }

    #[tokio::test]
    async fn upstream_failures_are_reported_and_not_cached() {
        let h = harness().await;
        h.mock.lock().unwrap().fail = Some(StatusCode::FORBIDDEN);
        let (st, v) = h.json("/visualizer/presets").await;
        assert_eq!(st, StatusCode::BAD_GATEWAY);
        assert_eq!(v["error"]["code"], "upstream");
        let msg = v["error"]["message"].as_str().unwrap();
        assert!(msg.contains("preset pack") && msg.contains("403") && msg.contains("JAMMIE_MILKDROP_URL"), "{msg}");

        h.mock.lock().unwrap().fail = None;
        assert_eq!(h.json("/visualizer/presets").await.0, StatusCode::OK, "retried after the failure");

        h.mock.lock().unwrap().fail = Some(StatusCode::INTERNAL_SERVER_ERROR);
        let (st, v) = h.json(&format!("/visualizer/preset?{}", q("Dancer/Aurora/a.milk"))).await;
        assert_eq!(st, StatusCode::BAD_GATEWAY, "{v}");
        h.mock.lock().unwrap().fail = None;
        let (st, _, body) = h.get(&format!("/visualizer/preset?{}", q("Dancer/Aurora/a.milk"))).await;
        assert_eq!((st, body.as_slice()), (StatusCode::OK, b"[preset00]\nzoom=1.0\n".as_slice()));
    }

    #[tokio::test]
    async fn unreachable_source_is_a_clear_error() {
        let h = harness().await;
        h.s.visualizer.set_source(Source::GitHub { api: "http://127.0.0.1:9".into(), raw: "http://127.0.0.1:9".into() }).await;
        let (st, v) = h.json("/visualizer/presets").await;
        assert_eq!(st, StatusCode::BAD_GATEWAY);
        assert!(v["error"]["message"].as_str().unwrap().contains("preset pack"), "{v}");
    }

    #[tokio::test]
    async fn mirror_and_local_directory_sources() {
        let h = harness().await;
        // A mirror: the tree listing saved as tree.json next to the files.
        let mirror = format!("{}/raw/{PACK_REPO}/{PACK_COMMIT}", h.base);
        h.s.visualizer.set_source(Source::Mirror(mirror)).await;
        let (st, _) = h.json("/visualizer/presets").await;
        assert_eq!(st, StatusCode::NOT_FOUND, "the mock mirror has no tree.json");

        // A local checkout.
        let dir = tempfile::tempdir().unwrap();
        for (p, body) in FILES.iter().chain([("! Transition/t.milk", "x"), ("Geometric/.git/x.milk", "x")].iter()) {
            let f = dir.path().join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, body).unwrap();
        }
        std::fs::create_dir_all(dir.path().join(".git")).unwrap();
        std::fs::write(dir.path().join(".git/HEAD.milk"), "x").unwrap();
        h.s.visualizer.set_source(Source::Dir(dir.path().to_path_buf())).await;
        let (st, v) = h.json("/visualizer/presets").await;
        assert_eq!(st, StatusCode::OK, "{v}");
        assert_eq!(v["presets"], json!(["Dancer/Aurora/a.milk", "Fractal/Rings/x & y #2.milk"]));
        let (st, _, body) = h.get(&format!("/visualizer/preset?{}", q("Dancer/Aurora/a.milk"))).await;
        assert_eq!((st, body.as_slice()), (StatusCode::OK, b"[preset00]\nzoom=1.0\n".as_slice()));
        assert_eq!(h.get("/visualizer/license").await.0, StatusCode::OK);
    }

    #[tokio::test]
    async fn requires_authentication() {
        let h = harness().await;
        let res = h.app.clone().oneshot(Request::builder().uri("/api/v1/visualizer/presets").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(h.hits("tree"), 0);
    }
}
