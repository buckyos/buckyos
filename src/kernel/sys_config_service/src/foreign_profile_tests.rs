use super::*;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn bob() -> DID {
    DID::new("bns", "bob")
}

fn envelope(doc: Value) -> Value {
    json!({
        "didResolutionMetadata": {"contentType": "application/did+ld+json"},
        "didDocument": doc,
        "didDocumentMetadata": {"deactivated": false, "buckyos": {"docType": "user", "documentStatus": "active"}},
    })
}

async fn fake_home_zone(status: u16, body: Option<Value>) -> (String, tokio::sync::mpsc::UnboundedReceiver<String>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let (seen, requests) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 4096];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = socket.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..n]);
            }
            let _ = seen.send(String::from_utf8_lossy(&request).to_string());
            let Some(body) = body.clone() else {
                tokio::time::sleep(Duration::from_secs(30)).await;
                continue;
            };
            let body = body.to_string();
            let response = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        }
    });
    (origin, requests)
}

#[test]
fn a_home_answer_is_the_profile_of_the_queried_did_with_known_fields_only() {
    let answer = home_answer(
        &bob(),
        200,
        &envelope(json!({"did": "did:bns:bob", "display_name": "Bob", "avatar": "data:image/png;base64,AA==", "secret": "x"})),
    )
    .unwrap();
    let HomeAnswer::Profile(profile) = answer else { panic!("{answer:?}") };
    assert_eq!(profile["did"], "did:bns:bob");
    assert_eq!(profile["avatar"], "data:image/png;base64,AA==");
    assert!(profile.get("secret").is_none());

    assert!(home_answer(&bob(), 200, &envelope(json!({"did": "did:bns:mallory", "avatar": "x"}))).is_err());
    let missing = json!({"didDocument": null, "didDocumentMetadata": {"buckyos": {"documentStatus": "missing"}}});
    assert_eq!(home_answer(&bob(), 404, &missing).unwrap(), HomeAnswer::Missing);
    assert!(home_answer(&bob(), 503, &json!({"error": "no answer"})).is_err());
    assert!(home_answer(&bob(), 404, &json!({"error": "unknown path"})).is_err());
    let expired = json!({"didDocument": {"did": "did:bns:bob"}, "didDocumentMetadata": {"buckyos": {"documentStatus": "expired"}}});
    assert!(home_answer(&bob(), 200, &expired).is_err());
}

#[tokio::test]
async fn the_home_zone_is_asked_for_the_user_document_as_a_proxied_request() {
    let (origin, mut requests) =
        fake_home_zone(200, Some(envelope(json!({"did": "did:bns:bob", "display_name": "Bob"})))).await;
    let answer = fetch_home_profile(&origin, &bob()).await.unwrap();
    assert!(matches!(answer, HomeAnswer::Profile(ref p) if p["display_name"] == "Bob"));
    let request = requests.recv().await.unwrap().to_ascii_lowercase();
    assert!(request.starts_with("get /1.0/identifiers/did:bns:bob?type=user "), "{request}");
    assert!(request.contains(&format!("{}: 1", PROXIED_HEADER.to_ascii_lowercase())), "{request}");

    let (origin, _) =
        fake_home_zone(200, Some(envelope(json!({"did": "did:bns:mallory", "display_name": "M"})))).await;
    assert!(fetch_home_profile(&origin, &bob()).await.is_err());
}

#[tokio::test]
async fn a_silent_home_zone_times_out_into_no_answer() {
    let (origin, _) = fake_home_zone(200, None).await;
    let profiles = ForeignProfiles::default();
    let started = Instant::now();
    let did = bob();
    let answer = profiles
        .get(&did, Instant::now, || fetch_home_profile(&origin, &did))
        .await;
    assert_eq!(answer, None);
    assert!(started.elapsed() < FETCH_TIMEOUT + Duration::from_secs(2));
}

struct Clock(Mutex<Instant>);

impl Clock {
    fn now(&self) -> Instant {
        *self.0.lock().unwrap()
    }

    fn advance(&self, by: Duration) {
        *self.0.lock().unwrap() += by;
    }
}

#[tokio::test]
async fn profiles_are_cached_and_kept_while_the_home_zone_is_unreachable() {
    let profiles = ForeignProfiles::default();
    let clock = Clock(Mutex::new(Instant::now()));
    let fetches = AtomicUsize::new(0);
    let v1 = json!({"did": "did:bns:bob", "avatar": "v1"});
    let ok = |value: Value| {
        fetches.fetch_add(1, Ordering::SeqCst);
        async move { Ok::<_, String>(HomeAnswer::Profile(value)) }
    };
    let down = || {
        fetches.fetch_add(1, Ordering::SeqCst);
        async { Err::<HomeAnswer, _>("timeout".to_string()) }
    };

    assert_eq!(profiles.get(&bob(), || clock.now(), || ok(v1.clone())).await, Some(v1.clone()));
    clock.advance(Duration::from_secs(599));
    assert_eq!(profiles.get(&bob(), || clock.now(), down).await, Some(v1.clone()));
    assert_eq!(fetches.load(Ordering::SeqCst), 1);

    clock.advance(Duration::from_secs(2));
    assert_eq!(profiles.get(&bob(), || clock.now(), down).await, Some(v1.clone()));
    assert_eq!(fetches.load(Ordering::SeqCst), 2);
    assert_eq!(profiles.get(&bob(), || clock.now(), down).await, Some(v1.clone()));
    assert_eq!(fetches.load(Ordering::SeqCst), 2);

    clock.advance(RETRY_AFTER_FAILURE);
    let v2 = json!({"did": "did:bns:bob", "avatar": "v2"});
    assert_eq!(profiles.get(&bob(), || clock.now(), || ok(v2.clone())).await, Some(v2.clone()));

    clock.advance(STALE_LIMIT);
    assert_eq!(profiles.get(&bob(), || clock.now(), down).await, None);
}

#[tokio::test]
async fn an_explicit_missing_answer_is_kept_for_ten_minutes() {
    let profiles = ForeignProfiles::default();
    let clock = Clock(Mutex::new(Instant::now()));
    let fetches = AtomicUsize::new(0);
    let missing = || {
        fetches.fetch_add(1, Ordering::SeqCst);
        async { Ok::<_, String>(HomeAnswer::Missing) }
    };
    assert_eq!(profiles.get(&bob(), || clock.now(), missing).await, None);
    clock.advance(Duration::from_secs(599));
    assert_eq!(profiles.get(&bob(), || clock.now(), missing).await, None);
    assert_eq!(fetches.load(Ordering::SeqCst), 1);
    clock.advance(Duration::from_secs(2));
    assert_eq!(profiles.get(&bob(), || clock.now(), missing).await, None);
    assert_eq!(fetches.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn one_did_is_fetched_once_at_a_time() {
    let profiles = Arc::new(ForeignProfiles::default());
    let fetches = Arc::new(AtomicUsize::new(0));
    let (release, gate) = tokio::sync::watch::channel(false);
    let mut waiters = Vec::new();
    for _ in 0..5 {
        let profiles = profiles.clone();
        let fetches = fetches.clone();
        let mut gate = gate.clone();
        waiters.push(tokio::spawn(async move {
            profiles
                .get(&bob(), Instant::now, || async move {
                    fetches.fetch_add(1, Ordering::SeqCst);
                    let _ = gate.wait_for(|open| *open).await;
                    Ok::<_, String>(HomeAnswer::Profile(json!({"did": "did:bns:bob"})))
                })
                .await
        }));
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    release.send(true).unwrap();
    for waiter in waiters {
        assert!(waiter.await.unwrap().is_some());
    }
    assert_eq!(fetches.load(Ordering::SeqCst), 1);
}
