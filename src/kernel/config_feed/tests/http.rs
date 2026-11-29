mod common;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Router;
use common::*;
use config_feed::publish::{build_folder, sign_folder, update_lock, LAYOUT_FILE};
use config_feed::*;
use serde_json::json;

#[derive(Clone)]
struct ServerState {
    root: PathBuf,
    prefix: String,
    seen: Arc<Mutex<Vec<HeaderMap>>>,
}

/// A static file server that records request headers and adds misleading
/// `cyfs-*` response headers, like `cyfs-dir` does for its own FileObjects.
async fn serve_file(State(state): State<ServerState>, uri: Uri, headers: HeaderMap) -> Response {
    state.seen.lock().unwrap().push(headers);
    let Some(rel) = uri.path().strip_prefix(&state.prefix) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if rel.split('/').any(|s| s == "..") {
        return StatusCode::BAD_REQUEST.into_response();
    }
    match std::fs::read(state.root.join(rel.trim_start_matches('/'))) {
        Ok(bytes) => (
            [
                ("cyfs-obj-id", "chunk:0000"),
                ("cyfs-path-obj", "not-a-valid-path-object"),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn start_server(root: PathBuf, prefix: &str) -> (String, Arc<Mutex<Vec<HeaderMap>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let state = ServerState {
        root,
        prefix: prefix.to_string(),
        seen: seen.clone(),
    };
    let app = Router::new().fallback(serve_file).with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}{prefix}"), seen)
}

fn assert_no_credentials(seen: &[HeaderMap]) {
    assert!(!seen.is_empty());
    for headers in seen {
        for name in headers.keys() {
            let name = name.as_str().to_ascii_lowercase();
            assert!(
                !matches!(
                    name.as_str(),
                    "authorization" | "cookie" | "proxy-authorization" | "referer"
                ) && !name.starts_with("cyfs-"),
                "request carried {name}"
            );
        }
    }
}

#[tokio::test]
async fn http_fetcher_sends_no_credentials_and_caps_the_body() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("small.txt"), b"hello").unwrap();
    std::fs::write(root.path().join("big.bin"), vec![7u8; 4096]).unwrap();
    let (base, seen) = start_server(root.path().to_path_buf(), "/cf").await;

    let fetcher = HttpFetcher::with_limits(Duration::from_secs(10), 1024).unwrap();
    let ok = fetcher.get(&format!("{base}/small.txt")).await.unwrap();
    assert_eq!((ok.status, ok.body.as_slice()), (200, b"hello".as_slice()));
    let missing = fetcher.get(&format!("{base}/nope")).await.unwrap();
    assert_eq!(missing.status, 404);
    let err = fetcher.get(&format!("{base}/big.bin")).await.unwrap_err();
    assert!(err.contains("exceeds"), "{err}");
    assert_no_credentials(&seen.lock().unwrap());
}

#[tokio::test]
async fn end_to_end_build_sign_serve_pull() {
    let source = tempfile::tempdir().unwrap();
    std::fs::write(
        source.path().join(LAYOUT_FILE),
        r#"{"namespace":"aicc","kinds":[{"kind":"model_driver","dir":"models","id_field":"model_driver_id","suffix":".model.json"}]}"#,
    )
    .unwrap();
    std::fs::create_dir_all(source.path().join("models")).unwrap();
    std::fs::write(
        source.path().join("models/openai.model.json"),
        serde_json::to_vec_pretty(
            &json!({"schema_version": 1, "model_driver_id": "openai", "models": ["gpt-cloud"]}),
        )
        .unwrap(),
    )
    .unwrap();
    update_lock(source.path(), T0 - 3600).unwrap();

    let feed_root = tempfile::tempdir().unwrap();
    build_folder(source.path(), "stable", feed_root.path()).unwrap();
    let key = TestKey::new("did:web:test.example");
    sign_folder(
        feed_root.path(),
        "aicc",
        "stable",
        &key.enc,
        &key.kid,
        &key.did,
        30,
        T0 - 60,
    )
    .unwrap();

    let (base, seen) = start_server(feed_root.path().to_path_buf(), "/config_feed").await;

    let mut env = Env::new(vec![item(
        "model_driver",
        "openai",
        1,
        json!({"v": "preinstalled"}),
    )]);
    let local = env.dir.path().join("etc/config_feed/local.json");
    std::fs::create_dir_all(local.parent().unwrap()).unwrap();
    std::fs::write(
        &local,
        json!({"publishers": [key.entry(50)], "sources": [{"url": base}]}).to_string(),
    )
    .unwrap();
    env.local_test_file = Some(local);
    let mut options = env.options();
    options.fetcher = Arc::new(HttpFetcher::new().unwrap());
    let feed = ConfigFeed::open(options).await.unwrap();

    let report = feed.check_now().await.unwrap();
    assert!(
        matches!(
            outcome(&report, 0),
            SourceOutcome::Accepted { new_items: 1, .. }
        ),
        "{report:?}"
    );
    let merged = feed.current();
    let selected = merged.get("model_driver", "openai").unwrap();
    assert_eq!(selected.item.content["models"], json!(["gpt-cloud"]));
    assert_eq!(selected.item.header.iat, T0 - 3600);
    assert_eq!(selected.trust, 50);
    assert_no_credentials(&seen.lock().unwrap());

    let report = feed.check_now().await.unwrap();
    assert!(matches!(
        outcome(&report, 0),
        SourceOutcome::Unchanged { .. }
    ));
}
