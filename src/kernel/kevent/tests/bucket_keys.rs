use async_trait::async_trait;
use buckyos_api::bucket_client::KeyChange;
use buckyos_api::{BucketKey, BucketKeyChange};
use buckyos_http_server::ServerError;
use bytes::Bytes;
use http_body_util::{combinators::BoxBody, BodyExt};
use kevent::{
    BucketKeyGate, BucketKeyHub, BucketKeyTiming, KEventHttpServer, KEventService, Refusal,
};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::timeout;

const SUBSCRIBE: &str = "/kapi/kevent/bucket_keys";
const PUBLISH: &str = "/kapi/kevent/bucket_keys/publish";
const BUCKET: &str = "user/binder/alice/notes";

/// `alice` may follow every key of her bucket until `answer` says otherwise.
struct Gate {
    answer: Mutex<Result<u64, Refusal>>,
    checks: AtomicUsize,
}

#[async_trait]
impl BucketKeyGate for Gate {
    async fn check_subscriber(&self, token: &str, keys: &[BucketKey]) -> Result<u64, Refusal> {
        self.checks.fetch_add(1, Ordering::SeqCst);
        match token {
            "alice" if keys.iter().all(|k| k.bucket_id.to_string() == BUCKET) => {
                self.answer.lock().unwrap().clone()
            }
            "alice" | "bob" => Err(Refusal::Forbidden),
            _ => Err(Refusal::Unauthenticated),
        }
    }

    async fn check_publisher(&self, token: &str) -> Result<(), Refusal> {
        match token {
            "nfs-server" => Ok(()),
            "alice" => Err(Refusal::Forbidden),
            _ => Err(Refusal::Unauthenticated),
        }
    }
}

struct Fixture {
    gate: Arc<Gate>,
    hub: BucketKeyHub,
    server: KEventHttpServer,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn fixture(recheck_ms: u64, fresh_ms: u64) -> Fixture {
    let gate = Arc::new(Gate {
        answer: Mutex::new(Ok(unix_now() + 3600)),
        checks: AtomicUsize::new(0),
    });
    let timing = BucketKeyTiming {
        recheck: Duration::from_millis(recheck_ms),
        fresh: Duration::from_millis(fresh_ms),
        retry: Duration::from_millis(30),
        check_timeout: Duration::from_secs(1),
    };
    let hub = BucketKeyHub::with_timing(gate.clone(), timing);
    let server =
        KEventHttpServer::new(Arc::new(KEventService::new("node_a"))).with_bucket_keys(hub.clone());
    Fixture { gate, hub, server }
}

type Body = BoxBody<Bytes, ServerError>;

impl Fixture {
    async fn post(&self, path: &str, token: Option<&str>, body: Value) -> (u16, Body) {
        let response = self
            .server
            .handle_authorized_request(path, token, body.to_string().as_bytes())
            .await
            .unwrap();
        (response.status().as_u16(), response.into_body())
    }

    async fn open(&self, keys: &[&str]) -> Body {
        let keys: Vec<_> = keys
            .iter()
            .map(|k| json!({"bucket_id": BUCKET, "key": k}))
            .collect();
        let (status, mut body) = self
            .post(
                SUBSCRIBE,
                Some("alice"),
                json!({"keys": keys, "keepalive_ms": 10_000}),
            )
            .await;
        assert_eq!(status, 200);
        assert_eq!(line(&mut body).await["type"], "ack");
        body
    }

    async fn change(&self, key: &str) {
        let changes = json!({"changes": [{"bucket_id": BUCKET, "key": key, "change": "written"}]});
        assert_eq!(self.post(PUBLISH, Some("nfs-server"), changes).await.0, 200);
    }
}

async fn line(body: &mut Body) -> Value {
    let frame = timeout(Duration::from_secs(2), body.frame())
        .await
        .expect("a frame")
        .unwrap()
        .unwrap();
    serde_json::from_slice(&frame.into_data().unwrap()).unwrap()
}

async fn silent(body: &mut Body) -> bool {
    timeout(Duration::from_millis(120), body.frame())
        .await
        .is_err()
}

#[tokio::test]
async fn only_the_exact_keys_are_reported() {
    let f = fixture(60_000, 60_000);
    let mut head = f.open(&["heads/library"]).await;
    let mut star = f.open(&["heads/*"]).await;
    for neighbour in [
        "heads/library/part",
        "heads/library-old",
        "heads",
        "heads/library ",
    ] {
        f.change(neighbour).await;
    }
    assert!(silent(&mut head).await);
    f.change("heads/library").await;
    assert_eq!(
        line(&mut head).await,
        json!({"type": "key_changed", "bucket_id": BUCKET, "key": "heads/library", "change": "written"})
    );
    assert!(
        silent(&mut star).await,
        "`*` is a literal character of a key"
    );
    f.change("heads/*").await;
    assert_eq!(line(&mut star).await["key"], "heads/*");
}

#[tokio::test]
async fn reminders_of_one_key_are_merged() {
    let f = fixture(60_000, 60_000);
    let mut stream = f.hub.subscribe("alice", vec![key("save")]).await.unwrap();
    for change in [KeyChange::Written, KeyChange::Written, KeyChange::Removed] {
        f.hub
            .publish(
                "nfs-server",
                vec![BucketKeyChange {
                    key: key("save"),
                    change,
                }],
            )
            .await
            .unwrap();
    }
    assert_eq!(
        stream.next(Duration::from_secs(1)).await,
        kevent::StreamStep::Changes(vec![BucketKeyChange {
            key: key("save"),
            change: KeyChange::Removed
        }])
    );
    assert_eq!(
        stream.next(Duration::from_millis(20)).await,
        kevent::StreamStep::Idle
    );
}

fn key(key: &str) -> BucketKey {
    BucketKey {
        bucket_id: BUCKET.parse().unwrap(),
        key: key.to_string(),
    }
}

#[tokio::test]
async fn sessions_and_requests_are_checked_before_the_ack() {
    let f = fixture(60_000, 60_000);
    let keys = json!({"keys": [{"bucket_id": BUCKET, "key": "a"}]});
    assert_eq!(f.post(SUBSCRIBE, None, keys.clone()).await.0, 401);
    assert_eq!(f.post(SUBSCRIBE, Some("nobody"), keys.clone()).await.0, 401);
    assert_eq!(f.post(SUBSCRIBE, Some("bob"), keys.clone()).await.0, 403);
    let foreign = json!({"keys": [{"bucket_id": BUCKET, "key": "a"}, {"bucket_id": "user/photos/alice/library", "key": "a"}]});
    assert_eq!(f.post(SUBSCRIBE, Some("alice"), foreign).await.0, 403);
    // Whole buckets and patterns are not expressible, and an old-style request is no request.
    for bad in [
        json!({"keys": []}),
        json!({"keys": [{"bucket_id": BUCKET}]}),
        json!({"patterns": ["/bucket/**"]}),
    ] {
        assert_eq!(f.post(SUBSCRIBE, Some("alice"), bad).await.0, 400);
    }
    let many: Vec<_> = (0..101)
        .map(|i| json!({"bucket_id": BUCKET, "key": i.to_string()}))
        .collect();
    assert_eq!(
        f.post(SUBSCRIBE, Some("alice"), json!({"keys": many}))
            .await
            .0,
        400
    );
    *f.gate.answer.lock().unwrap() = Err(Refusal::Unavailable("verify-hub is down".into()));
    assert_eq!(f.post(SUBSCRIBE, Some("alice"), keys).await.0, 503);
    assert_eq!(f.hub.subscription_count(), 0);
}

#[tokio::test]
async fn only_nfs_server_reports_and_topics_carry_no_keys() {
    let f = fixture(60_000, 60_000);
    let mut body = f.open(&["save"]).await;
    let forged = json!({"changes": [{"bucket_id": BUCKET, "key": "save", "change": "written"}]});
    assert_eq!(f.post(PUBLISH, None, forged.clone()).await.0, 401);
    assert_eq!(f.post(PUBLISH, Some("alice"), forged).await.0, 403);
    let topic = format!("/bucket/{BUCKET}");
    assert_eq!(
        f.post(
            "/kapi/kevent/publish",
            None,
            json!({"eventid": topic, "data": {"key": "save"}})
        )
        .await
        .0,
        400
    );
    for pattern in [topic.as_str(), "/bucket/**"] {
        assert_eq!(
            f.post("/kapi/kevent/stream", None, json!({"patterns": [pattern]}))
                .await
                .0,
            400
        );
    }
    let service = f.server.service();
    service
        .register_reader("all", vec!["/**".to_string()])
        .await
        .unwrap();
    f.change("save").await;
    assert_eq!(line(&mut body).await["key"], "save");
    assert!(service.pull_event("all", Some(50)).await.unwrap().is_none());
    service
        .publish_local_global("/bucket-quota/user/alice", json!({}))
        .await
        .unwrap();
    assert!(service.pull_event("all", Some(50)).await.unwrap().is_some());
}

#[tokio::test]
async fn an_idle_stream_ends_when_the_login_or_the_right_does() {
    for (refusal, reason) in [
        (Refusal::Unauthenticated, "session_ended"),
        (Refusal::Forbidden, "access_denied"),
    ] {
        let f = fixture(50, 10);
        let mut body = f.open(&["save"]).await;
        *f.gate.answer.lock().unwrap() = Err(refusal);
        assert_eq!(
            line(&mut body).await,
            json!({"type": "end", "reason": reason})
        );
        assert!(body.frame().await.is_none());
        assert_eq!(f.hub.subscription_count(), 0);
    }
}

#[tokio::test]
async fn nothing_pending_outlives_a_withdrawn_right() {
    let f = fixture(60_000, 0);
    let mut body = f.open(&["save"]).await;
    *f.gate.answer.lock().unwrap() = Err(Refusal::Forbidden);
    f.change("save").await;
    assert_eq!(
        line(&mut body).await,
        json!({"type": "end", "reason": "access_denied"})
    );
}

#[tokio::test]
async fn the_stream_ends_with_the_token() {
    let f = fixture(60_000, 60_000);
    *f.gate.answer.lock().unwrap() = Ok(unix_now() + 1);
    let mut body = f.open(&["save"]).await;
    assert_eq!(
        line(&mut body).await,
        json!({"type": "end", "reason": "session_expired"})
    );
}

#[tokio::test]
async fn delivery_waits_while_nobody_can_check() {
    let f = fixture(60_000, 5);
    let mut body = f.open(&["save"]).await;
    *f.gate.answer.lock().unwrap() = Err(Refusal::Unavailable("down".into()));
    tokio::time::sleep(Duration::from_millis(10)).await;
    f.change("save").await;
    assert!(silent(&mut body).await);
    assert!(
        f.gate.checks.load(Ordering::SeqCst) < 10,
        "retries are spaced"
    );
    *f.gate.answer.lock().unwrap() = Ok(unix_now() + 3600);
    assert_eq!(line(&mut body).await["key"], "save");
}

#[tokio::test]
async fn a_closed_connection_drops_its_subscription() {
    let f = fixture(60_000, 60_000);
    let body = f.open(&["save"]).await;
    assert_eq!(f.hub.subscription_count(), 1);
    drop(body);
    timeout(Duration::from_secs(1), async {
        while f.hub.subscription_count() > 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}
