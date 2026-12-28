//! `read` of an `obj://` object through a real DID Object Provider (buckyos-api `KrpcObjectProvider`) served over
//! HTTP, as an Agent reaches it through its node gateway.

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_did_object_lib::adapters::{AdapterRegistry, CyfsAdapter, DidObjectProtocolAdapter};
use agent_did_object_lib::zone::ZoneAccess;
use agent_did_object_lib::{AgentDIDObjectRuntime, ObjectRouteConfig, ObjectUrlReader};
use agent_tool::read_tool::UrlReader;
use agent_tool::SessionRuntimeContext;
use async_trait::async_trait;
use axum::body::Body;
use axum::extract::{ConnectInfo, Request};
use buckyos_api::{ActionRisk, KrpcObjectProvider, ObjectKind, ProviderRpc, RpcBinding};
use buckyos_http_server::{DIDObjectHttpServer, HttpServer, StreamInfo};
use kRPC::RPCErrors;
use name_lib::DID;
use serde_json::{json, Value};

#[derive(Default)]
struct Sessions {
    tokens: Mutex<Vec<Option<String>>>,
    peers: Mutex<Vec<SocketAddr>>,
    version: AtomicUsize,
    revoked: AtomicBool,
}

impl Sessions {
    fn assert_one_connection_with_fresh_tokens(&self, first: usize) {
        let peers = std::mem::take(&mut *self.peers.lock().unwrap());
        assert_eq!(peers.len(), 3, "{peers:?}");
        assert!(peers.iter().all(|peer| peer == &peers[0]), "{peers:?}");
        let tokens = std::mem::take(&mut *self.tokens.lock().unwrap());
        assert_eq!(tokens, [first, first + 1, first + 2].map(|n| Some(format!("token-{n}"))));
    }
}

#[async_trait]
impl ProviderRpc for Sessions {
    async fn call(&self, method: &str, params: Value, token: Option<String>, _ip: Option<IpAddr>) -> Result<Value, RPCErrors> {
        self.tokens.lock().unwrap().push(token);
        if self.revoked.load(Ordering::Relaxed) {
            return Err(RPCErrors::NoPermission("revoked".into()));
        }
        match method {
            "sessions.list" => Ok(json!({
                "owner": params["owner"], "version": self.version.load(Ordering::Relaxed),
                "items": [{ "session_id": "s-1", "title": "hello" }]
            })),
            "sessions.touch" => {
                self.version.fetch_add(1, Ordering::Relaxed);
                Ok(json!({}))
            }
            other => Err(RPCErrors::ReasonError(format!("unknown {other}"))),
        }
    }
}

struct Zone {
    origin: String,
    sequence: Option<AtomicUsize>,
}

#[async_trait]
impl ZoneAccess for Zone {
    fn gateway_origin(&self) -> Option<String> {
        Some(self.origin.clone())
    }
    fn zone_host(&self) -> Option<String> {
        Some("test.buckyos.io".into())
    }
    fn data_root(&self) -> PathBuf {
        PathBuf::from("/nonexistent/data")
    }
    async fn session_token(&self) -> Option<String> {
        let n = self.sequence.as_ref().map_or(1, |next| next.fetch_add(1, Ordering::Relaxed) + 1);
        Some(format!("token-{n}"))
    }
}

async fn serve(server: Arc<DIDObjectHttpServer<KrpcObjectProvider>>, req: Request) -> axum::response::Response {
    let lose_receipt = req.uri().path().ends_with("/methods/touch");
    let (parts, body) = req.into_parts();
    let bytes = axum::body::to_bytes(body, 1 << 20).await.unwrap();
    let response = server.serve_request(buckyos_api::buffered_request(parts, bytes), StreamInfo::default()).await.unwrap();
    if lose_receipt && response.status().is_success() {
        return axum::response::Response::new(Body::empty());
    }
    response.map(Body::new)
}

async fn spawn_provider(backend: Arc<Sessions>) -> String {
    let kind = ObjectKind::new("owners/{owner}/sessions", "msg-center.sessions", "Sessions", "Every session of one mailbox owner.")
        .private_profile()
        .summary_property(
            "recent",
            "The newest sessions",
            json!({ "type": "object" }),
            RpcBinding::new("sessions.list", |c, _| Ok(json!({ "owner": c.get("owner").cloned().unwrap_or_default() }))),
        )
        .action(
            "touch", "Update sessions", json!({ "type": "object" }), ActionRisk::Write, "write",
            RpcBinding::new("sessions.touch", |_, _| Ok(json!({}))),
        )
        .index(
            "List the owner's sessions",
            json!({ "title": "string" }),
            RpcBinding::new("sessions.list", |c, _| Ok(json!({ "owner": c.get("owner").cloned().unwrap_or_default() }))),
        );
    let server = Arc::new(
        KrpcObjectProvider::new("msg-center", DID::new("web", "test.buckyos.io"), vec![kind], backend.clone()).into_http_server(),
    );
    let endpoint = axum::routing::any(move |ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request| {
        backend.peers.lock().unwrap().push(peer);
        serve(server.clone(), req)
    });
    let app = axum::Router::new()
        .route("/kapi/msg-center/obj", endpoint.clone())
        .route("/kapi/msg-center/obj/{*rest}", endpoint)
        .into_make_service_with_connect_info::<SocketAddr>();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    origin
}

fn runtime(origin: &str, rotate_tokens: bool) -> AgentDIDObjectRuntime {
    let zone: Arc<dyn ZoneAccess> = Arc::new(Zone {
        origin: origin.to_string(),
        sequence: rotate_tokens.then(AtomicUsize::default),
    });
    let mut registry = AdapterRegistry::new();
    registry.register(Arc::new(DidObjectProtocolAdapter::with_zone("did-object".into(), zone.clone())));
    registry.register(Arc::new(CyfsAdapter::with_zone("cyfs".into(), zone)));
    AgentDIDObjectRuntime::with_registry(ObjectRouteConfig::builtin(), registry).unwrap()
}

fn ctx() -> SessionRuntimeContext {
    SessionRuntimeContext {
        trace_id: "t".into(),
        agent_name: "a".into(),
        behavior: "b".into(),
        tool_call_index: 0,
        wakeup_id: "w".into(),
        session_id: "s".into(),
        read_token_limit: agent_tool::DEFAULT_READ_TOKEN_LIMIT,
    }
}

#[tokio::test]
async fn an_obj_url_reads_as_its_object_document_with_the_callers_session() {
    let backend = Arc::new(Sessions::default());
    let origin = spawn_provider(backend.clone()).await;
    let reader = ObjectUrlReader::new(runtime(&origin, true));
    let url = "obj://msg-center/owners/did:bns:alice/sessions";

    let doc = reader.read_url(&ctx(), url, None).await.unwrap();
    for expected in [
        "Object: obj://msg-center/owners/did:bns:alice/sessions",
        "Description: Every session of one mailbox owner.",
        "- recent: The newest sessions",
        "- query: List the owner's sessions (effect: read)",
        "Summary:",
        "hello",
    ] {
        assert!(doc.text.contains(expected), "missing `{expected}` in\n{}", doc.text);
    }
    assert_eq!(doc.details["object"], url);
    assert!(doc.details["source"].as_str().unwrap().starts_with(&origin));
    backend.assert_one_connection_with_fresh_tokens(1);

    let property = reader.read_url(&ctx(), url, Some("recent")).await.unwrap();
    assert!(property.text.contains("did:bns:alice") && !property.text.contains("Object:"), "{}", property.text);
    backend.assert_one_connection_with_fresh_tokens(4);

    let err = reader.read_url(&ctx(), url, Some("nope")).await.unwrap_err();
    assert!(err.to_string().contains("not declared"), "{err}");

    let err = reader.read_url(&ctx(), "obj://msg-center/unknown/kind", None).await.unwrap_err();
    assert!(err.to_string().contains("msg-center/unknown/kind"), "{err}");
}

#[tokio::test]
async fn repeated_reads_observe_updates_and_revocation() {
    let backend = Arc::new(Sessions::default());
    let origin = spawn_provider(backend.clone()).await;
    let reader = ObjectUrlReader::new(runtime(&origin, false));
    let url = "obj://msg-center/owners/did:bns:alice/sessions";

    for version in [1, 2] {
        backend.version.store(version, Ordering::Relaxed);
        let property = reader.read_url(&ctx(), url, Some("recent")).await.unwrap();
        assert_eq!(serde_json::from_str::<Value>(&property.text).unwrap()["version"], version);
    }
    backend.revoked.store(true, Ordering::Relaxed);
    let denied = reader.read_url(&ctx(), url, Some("recent")).await.unwrap_err();
    assert!(denied.to_string().contains("PERMISSION_DENIED"), "{denied}");
}

fn action(name: &str) -> agent_did_object_lib::XCallInput {
    agent_did_object_lib::XCallInput {
        object: "obj://msg-center/owners/did:bns:alice/sessions".into(),
        action: name.into(),
        params: json!({}),
        session_id: None,
        idempotency_key: None,
        confirm_token: None,
        trace_id: None,
    }
}

#[tokio::test]
async fn an_xcall_reports_the_declared_effect() {
    let backend = Arc::new(Sessions::default());
    let runtime = runtime(&spawn_provider(backend.clone()).await, true);
    let result = runtime.x_call(action("query")).await.unwrap();
    backend.assert_one_connection_with_fresh_tokens(1);
    assert_eq!(result.details["effect"], "read", "{:?}", result.details);
    assert_eq!(result.details["object"], "obj://msg-center/owners/did:bns:alice/sessions");
    let observed: Value = serde_json::from_str(&result.observation_text()).unwrap();
    assert_eq!(observed, result.details["result"]);
}

#[tokio::test]
async fn a_write_with_a_missing_receipt_is_not_replayed() {
    let backend = Arc::new(Sessions::default());
    let runtime = runtime(&spawn_provider(backend.clone()).await, true);
    let err = runtime.x_call(action("touch")).await.unwrap_err();
    assert_eq!(err.detail()["code"], "WRITE_OUTCOME_UNKNOWN");
    assert_eq!(backend.version.load(Ordering::Relaxed), 1);
    backend.assert_one_connection_with_fresh_tokens(1);
}
