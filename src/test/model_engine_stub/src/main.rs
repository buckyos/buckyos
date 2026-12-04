//! The test engine of local models (notepads/local-model-runtime-todo.md L2-4). node_daemon offers it as the engine
//! `test-engine` only where `BUCKYOS_MODEL_TEST_ENGINE` names this program; it is never packaged.
//!
//! It takes llama-server's command line and ignores what it does not know. `GET /health` answers 503 while it "loads",
//! then 200. `/chat/completions` and `/test/echo` want `Authorization: Bearer <key>` when a key is given.
//!
//! Knobs, by alias (or `*`), in `$BUCKYOS_ROOT/local/model_runtime/test-engine.json`, read again on every request:
//! `startup_ms`, `claimed_mb` (allocated and touched once loaded), `request_mb` (allocated by the first request and kept,
//! as an engine makes its buffers on first use), `request_ms`, `crash_on_start`, `crash_in_request`.

use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Default)]
struct Args {
    host: String,
    port: u16,
    alias: String,
    key: Option<String>,
    list_devices: bool,
}

fn parse_args(raw: &[String]) -> Result<Args, String> {
    let mut args = Args { host: "127.0.0.1".to_string(), port: 8080, alias: "test-model".to_string(), ..Args::default() };
    let mut it = raw.iter();
    while let Some(flag) = it.next() {
        let mut value = || it.next().cloned().ok_or_else(|| format!("{flag} wants a value"));
        match flag.as_str() {
            "--host" => args.host = value()?,
            "--port" => args.port = value()?.parse().map_err(|e| format!("--port: {e}"))?,
            "-a" | "--alias" => args.alias = value()?,
            "--api-key" => args.key = Some(value()?),
            "--api-key-file" => {
                let path = value()?;
                let key = std::fs::read_to_string(&path).map_err(|e| format!("--api-key-file {path}: {e}"))?;
                args.key = Some(key.trim().to_string());
            }
            "--list-devices" => args.list_devices = true,
            _ => {}
        }
    }
    Ok(args)
}

fn knobs_path() -> PathBuf {
    let root = std::env::var_os("BUCKYOS_ROOT").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/opt/buckyos"));
    root.join("local").join("model_runtime").join("test-engine.json")
}

#[derive(Default, Clone, Copy)]
struct Knobs {
    startup_ms: u64,
    claimed_mb: u64,
    request_mb: u64,
    request_ms: u64,
    crash_on_start: bool,
    crash_in_request: bool,
}

fn knobs(alias: &str) -> Knobs {
    let all: Value = std::fs::read_to_string(knobs_path()).ok().and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or(Value::Null);
    let Some(mine) = all.get(alias).or_else(|| all.get("*")) else {
        return Knobs::default();
    };
    let num = |name: &str| mine.get(name).and_then(Value::as_u64).unwrap_or(0);
    let flag = |name: &str| mine.get(name).and_then(Value::as_bool).unwrap_or(false);
    Knobs {
        startup_ms: num("startup_ms"),
        claimed_mb: num("claimed_mb"),
        request_mb: num("request_mb"),
        request_ms: num("request_ms"),
        crash_on_start: flag("crash_on_start"),
        crash_in_request: flag("crash_in_request"),
    }
}

struct Engine {
    alias: String,
    key: Option<String>,
    loaded: AtomicBool,
    grown: AtomicBool,
}

fn error(status: StatusCode, message: &str, kind: &str) -> Response {
    (status, Json(json!({"error": {"code": status.as_u16(), "message": message, "type": kind}}))).into_response()
}

/// Allocates `mb` MiB, touches every page so it is resident, and keeps it.
fn claim(mb: u64) {
    let mut memory = vec![0u8; (mb as usize) << 20];
    for page in memory.iter_mut().step_by(4096) {
        *page = 1;
    }
    Box::leak(memory.into_boxed_slice());
}

/// Bearer key, loaded, then the request's memory, delay and crash knobs.
async fn admit(engine: &Engine, headers: &HeaderMap) -> Result<(), Response> {
    if let Some(key) = &engine.key {
        let given = headers.get("authorization").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer "));
        if given != Some(key.as_str()) {
            return Err(error(StatusCode::UNAUTHORIZED, "Invalid API Key", "authentication_error"));
        }
    }
    if !engine.loaded.load(Ordering::SeqCst) {
        return Err(error(StatusCode::SERVICE_UNAVAILABLE, "Loading model", "unavailable_error"));
    }
    let knobs = knobs(&engine.alias);
    if knobs.request_mb > 0 && !engine.grown.swap(true, Ordering::SeqCst) {
        claim(knobs.request_mb);
    }
    if knobs.request_ms > 0 {
        tokio::time::sleep(Duration::from_millis(knobs.request_ms)).await;
    }
    if knobs.crash_in_request {
        eprintln!("test engine {}: crashing in a request as asked", engine.alias);
        std::process::exit(4);
    }
    Ok(())
}

async fn health(State(engine): State<Arc<Engine>>) -> Response {
    if engine.loaded.load(Ordering::SeqCst) {
        Json(json!({"status": "ok"})).into_response()
    } else {
        error(StatusCode::SERVICE_UNAVAILABLE, "Loading model", "unavailable_error")
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

async fn chat(State(engine): State<Arc<Engine>>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if let Err(response) = admit(&engine, &headers).await {
        return response;
    }
    let content = format!("test-engine {}: ok", engine.alias);
    if body.get("stream").and_then(Value::as_bool) == Some(true) {
        let chunk = json!({"id": "chatcmpl-test", "object": "chat.completion.chunk", "created": now(), "model": engine.alias,
            "choices": [{"index": 0, "delta": {"role": "assistant", "content": content}, "finish_reason": "stop"}]});
        let text = format!("data: {chunk}\n\ndata: [DONE]\n\n");
        return Response::builder().header("content-type", "text/event-stream").body(Body::from(text)).unwrap();
    }
    Json(json!({
        "id": "chatcmpl-test", "object": "chat.completion", "created": now(), "model": engine.alias,
        "choices": [{"index": 0, "message": {"role": "assistant", "content": content}, "finish_reason": "stop"}],
        "usage": {"prompt_tokens": 1, "completion_tokens": 4, "total_tokens": 5}
    }))
    .into_response()
}

async fn echo(State(engine): State<Arc<Engine>>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if let Err(response) = admit(&engine, &headers).await {
        return response;
    }
    Json(json!({"model": engine.alias, "engine": "test-engine", "echo": body})).into_response()
}

async fn models(State(engine): State<Arc<Engine>>) -> Response {
    Json(json!({"object": "list", "data": [{"id": engine.alias, "object": "model", "owned_by": "test-engine"}]})).into_response()
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let args = match parse_args(&raw) {
        Ok(args) => args,
        Err(message) => {
            eprintln!("test engine: {message}");
            std::process::exit(2);
        }
    };
    if args.list_devices {
        println!("Available devices:\n  (none)");
        return;
    }
    let listener = match tokio::net::TcpListener::bind((args.host.as_str(), args.port)).await {
        Ok(listener) => listener,
        Err(e) => {
            eprintln!("test engine: listen on {}:{}: {e}", args.host, args.port);
            std::process::exit(2);
        }
    };
    println!("test engine {} listening on {}:{}", args.alias, args.host, args.port);
    let engine = Arc::new(Engine { alias: args.alias.clone(), key: args.key.clone(), loaded: AtomicBool::new(false), grown: AtomicBool::new(false) });
    let loading = engine.clone();
    tokio::spawn(async move {
        let knobs = knobs(&loading.alias);
        tokio::time::sleep(Duration::from_millis(knobs.startup_ms)).await;
        if knobs.crash_on_start {
            eprintln!("test engine {}: crashing on start as asked", loading.alias);
            std::process::exit(3);
        }
        if knobs.claimed_mb > 0 {
            claim(knobs.claimed_mb);
        }
        loading.loaded.store(true, Ordering::SeqCst);
        println!("test engine {} loaded", loading.alias);
    });
    let app = Router::new()
        .route("/health", get(health))
        .route("/chat/completions", post(chat))
        .route("/v1/chat/completions", post(chat))
        .route("/test/echo", post(echo))
        .route("/models", get(models))
        .route("/v1/models", get(models))
        .with_state(engine);
    if let Err(e) = axum::serve(listener, app).await {
        eprintln!("test engine: {e}");
        std::process::exit(1);
    }
}
