use super::*;
use crate::providers::*;
use async_trait::async_trait;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;
use tokio::time::Instant;

struct Fixture {
    auth: Arc<KLogAuth>,
    trust: Arc<InMemoryTrustProvider>,
    signer: KLogSigner,
    entries: Vec<KLogPrincipal>,
    cluster: String,
}

impl Fixture {
    fn new(cluster: &str) -> Self {
        let (pem, jwk) = name_lib::generate_ed25519_key_pair();
        let node_did = name_lib::get_device_did_from_ed25519_jwk(&jwk).unwrap();
        let node = KLogSigner::from_pem(node_did.clone(), pem.as_bytes(), cluster, 1).unwrap();
        let (pem, jwk) = name_lib::generate_ed25519_key_pair();
        let did = name_lib::get_device_did_from_ed25519_jwk(&jwk).unwrap();
        let signer = KLogSigner::from_pem(did.clone(), pem.as_bytes(), cluster, 1).unwrap();
        let entries = vec![
            KLogPrincipal {
                did: node_did,
                node_id: Some(1),
                roles: BTreeSet::from([KLogRole::Node, KLogRole::Admin]),
            },
            KLogPrincipal {
                did,
                node_id: None,
                roles: BTreeSet::from([KLogRole::Write]),
            },
        ];
        let trust = Arc::new(InMemoryTrustProvider::new(
            TrustSnapshot::from_static_principals(cluster, 1, 0, None, &entries).unwrap(),
        ));
        let auth = KLogAuth::from_providers(
            cluster,
            1,
            1,
            &KLogReplayConfig::default(),
            KLogRequestClient::default().with_signer(node),
            trust.clone(),
        )
        .unwrap();
        Self {
            auth,
            trust,
            signer,
            entries,
            cluster: cluster.into(),
        }
    }

    fn snapshot(&self, revision: u64, role: KLogRole, expiry: Option<u64>) -> TrustSnapshot {
        let mut entries = self.entries.clone();
        entries[1].roles = BTreeSet::from([role]);
        TrustSnapshot::from_static_principals(&self.cluster, 1, revision, expiry, &entries).unwrap()
    }
}

fn request_headers(signer: &KLogSigner) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::AUTHORIZATION,
        format!(
            "Bearer {}",
            signer
                .token("POST", "/klog/data/append", b"body", Some(1))
                .unwrap()
        )
        .parse()
        .unwrap(),
    );
    headers
}

#[test]
fn provider_instances_isolate_trust_replay_and_cluster_scope() {
    let a = Fixture::new("cluster-a");
    let other_trust = Arc::new(InMemoryTrustProvider::new(a.snapshot(
        0,
        KLogRole::Write,
        None,
    )));
    let b = KLogAuth::from_providers(
        "cluster-a",
        1,
        1,
        &KLogReplayConfig::default(),
        a.auth.request_client(),
        other_trust,
    )
    .unwrap();
    let headers = request_headers(&a.signer);
    let uri: Uri = "/klog/data/append".parse().unwrap();
    let (principal, claims, old) = a
        .auth
        .verify_snapshot(&headers, &Method::POST, &uri, b"body")
        .unwrap();
    a.auth
        .admit_snapshot(KLogAccess::Client, &principal, &claims, &old)
        .unwrap();
    let (p, c, snap) = b
        .verify_snapshot(&headers, &Method::POST, &uri, b"body")
        .unwrap();
    b.admit_snapshot(KLogAccess::Client, &p, &c, &snap).unwrap();
    a.trust
        .publish(a.snapshot(1, KLogRole::Read, None))
        .unwrap();
    assert!(!a.auth.may_write(a.signer.did()));
    assert!(b.may_write(a.signer.did()));
    assert!(
        a.auth
            .admit_snapshot(KLogAccess::Client, &principal, &claims, &old)
            .is_err()
    );
    let (p, c, current) = a
        .auth
        .verify_snapshot(&headers, &Method::POST, &uri, b"body")
        .unwrap();
    assert!(!may_access(
        &p,
        KLogAccess::Client,
        &Method::POST,
        &uri,
        b"body"
    ));
    assert!(
        a.auth
            .admit_snapshot(KLogAccess::Client, &p, &c, &current)
            .is_err()
    );
    assert_eq!(a.auth.replay_stats().unwrap()[&KLogAccess::Client].used, 1);
    let mut cross_cluster = a.signer.clone();
    cross_cluster.audience = audience("cluster-b", 1);
    assert!(
        a.auth
            .verify(
                &request_headers(&cross_cluster),
                &Method::POST,
                &uri,
                b"body"
            )
            .is_err()
    );
    let b_cluster = Arc::new(InMemoryTrustProvider::new(
        TrustSnapshot::from_static_principals("cluster-b", 1, 2, None, &a.entries).unwrap(),
    ));
    assert!(
        KLogAuth::from_providers(
            "cluster-a",
            1,
            1,
            &KLogReplayConfig::default(),
            a.auth.request_client(),
            b_cluster
        )
        .is_err()
    );
}

#[test]
fn trust_publication_is_atomic_and_rejects_stale_or_invalid_updates() {
    let f = Fixture::new("atomic");
    let original = f.trust.snapshot().unwrap();
    assert!(
        f.trust
            .publish(f.snapshot(0, KLogRole::Read, None))
            .is_err()
    );
    assert!(
        f.trust
            .publish(
                TrustSnapshot::from_static_principals("other", 1, 1, None, &f.entries).unwrap()
            )
            .is_err()
    );
    let mut duplicate = f.entries.clone();
    duplicate.push(duplicate[0].clone());
    assert!(TrustSnapshot::from_static_principals("atomic", 1, 1, None, &duplicate).is_err());
    assert!(
        f.trust
            .publish(f.snapshot(1, KLogRole::Read, Some(0)))
            .is_err()
    );
    assert!(Arc::ptr_eq(&original, &f.trust.snapshot().unwrap()));
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..2000 {
                    let snapshot = f.trust.snapshot().unwrap();
                    let expected = if snapshot.revision() % 2 == 0 {
                        KLogRole::Write
                    } else {
                        KLogRole::Read
                    };
                    assert_eq!(
                        snapshot.principal(f.signer.did()).unwrap().roles,
                        BTreeSet::from([expected])
                    );
                }
            });
        }
        for revision in 1..40 {
            f.trust
                .publish(f.snapshot(
                    revision,
                    if revision % 2 == 0 {
                        KLogRole::Write
                    } else {
                        KLogRole::Read
                    },
                    None,
                ))
                .unwrap();
        }
    });
    assert_eq!(original.revision(), 0);
    assert!(
        original
            .principal(f.signer.did())
            .unwrap()
            .roles
            .contains(&KLogRole::Write)
    );
    assert!(f.trust.snapshot().unwrap().principal("unknown").is_none());
}

struct FallibleTrust {
    inner: Arc<InMemoryTrustProvider>,
    failed: AtomicBool,
}

impl TrustProvider for FallibleTrust {
    fn snapshot(&self) -> Result<Arc<TrustSnapshot>, String> {
        if self.failed.load(Ordering::SeqCst) {
            Err("identity source unavailable".into())
        } else {
            self.inner.snapshot()
        }
    }
}

#[tokio::test]
async fn expired_or_unavailable_trust_fails_closed_without_clearing_replay() {
    let f = Fixture::new("expiry");
    let provider = Arc::new(FallibleTrust {
        inner: f.trust.clone(),
        failed: AtomicBool::new(false),
    });
    let auth = KLogAuth::from_providers(
        "expiry",
        1,
        1,
        &KLogReplayConfig::default(),
        f.auth.request_client(),
        provider.clone(),
    )
    .unwrap();
    let headers = request_headers(&f.signer);
    let uri = "/klog/data/append".parse().unwrap();
    let (p, c, s) = auth
        .verify_snapshot(&headers, &Method::POST, &uri, b"body")
        .unwrap();
    auth.admit_snapshot(KLogAccess::Client, &p, &c, &s).unwrap();
    provider.failed.store(true, Ordering::SeqCst);
    assert!(auth.verify(&headers, &Method::POST, &uri, b"body").is_err());
    assert!(!auth.has_node(1));
    assert!(!auth.may_write(f.signer.did()));
    let unavailable = auth
        .verify_snapshot(&headers, &Method::POST, &uri, b"body")
        .err()
        .unwrap();
    assert_eq!(unavailable.status, StatusCode::SERVICE_UNAVAILABLE);
    provider.failed.store(false, Ordering::SeqCst);
    let invalid = auth
        .verify_snapshot(&headers, &Method::GET, &uri, b"body")
        .err()
        .unwrap();
    assert_eq!(invalid.status, StatusCode::UNAUTHORIZED);
    f.trust
        .publish(f.snapshot(
            1,
            KLogRole::Write,
            Some(jsonwebtoken::get_current_timestamp() + 1),
        ))
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert!(auth.verify(&headers, &Method::POST, &uri, b"body").is_err());
    assert_eq!(auth.replay_stats().unwrap()[&KLogAccess::Client].used, 1);
}

#[derive(Default)]
struct CaptureTransport {
    calls: AtomicUsize,
    requests: Mutex<Vec<(Option<KNodeId>, KLogAccess, HeaderMap)>>,
    fail: bool,
}

#[async_trait]
impl PeerTransport for CaptureTransport {
    async fn send(
        &self,
        request: reqwest::Request,
        context: RequestContext,
    ) -> Result<reqwest::Response, KLogHttpError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.requests.lock().unwrap().push((
            context.recipient,
            context.access,
            request.headers().clone(),
        ));
        if self.fail {
            return Err(KLogHttpError::Unavailable("simulated response loss".into()));
        }
        Ok(reqwest::Response::from(axum::http::Response::new("ok")))
    }
}

#[tokio::test]
async fn request_clients_keep_credentials_transport_and_deadlines_instance_scoped() {
    let a = Fixture::new("outbound-a");
    let b = Fixture::new("outbound-b");
    let ta = Arc::new(CaptureTransport::default());
    let tb = Arc::new(CaptureTransport::default());
    let ca = KLogRequestClient::default()
        .with_signer(a.signer.clone())
        .with_transport(ta.clone());
    let cb = KLogRequestClient::default()
        .with_signer(b.signer.clone())
        .with_transport(tb.clone());
    let request = || {
        reqwest::Client::new()
            .post("http://127.0.0.1/klog/data/append")
            .body("body")
    };
    let (ra, rb) = tokio::join!(
        ca.send(request(), Some(1), KLogAccess::Client),
        cb.send(request(), Some(1), KLogAccess::Forward)
    );
    ra.unwrap();
    rb.unwrap();
    assert_eq!(ta.calls.load(Ordering::SeqCst), 1);
    assert_eq!(tb.calls.load(Ordering::SeqCst), 1);
    let a_records = ta.requests.lock().unwrap();
    let b_records = tb.requests.lock().unwrap();
    assert_eq!(a_records[0].1, KLogAccess::Client);
    assert_eq!(b_records[0].1, KLogAccess::Forward);
    let uri = "/klog/data/append".parse().unwrap();
    a.auth
        .verify(&a_records[0].2, &Method::POST, &uri, b"body")
        .unwrap();
    b.auth
        .verify(&b_records[0].2, &Method::POST, &uri, b"body")
        .unwrap();
    assert!(
        a.auth
            .verify(&b_records[0].2, &Method::POST, &uri, b"body")
            .is_err()
    );
}

struct Active(Arc<AtomicUsize>);
impl Drop for Active {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

struct SlowCredentials {
    signer: KLogSigner,
    active: Arc<AtomicUsize>,
    signing: bool,
}

#[async_trait]
impl CredentialProvider for SlowCredentials {
    fn principal(&self) -> &str {
        self.signer.did()
    }
    async fn acquire(&self, _deadline: Instant) -> Result<Arc<dyn CredentialLease>, KLogHttpError> {
        if !self.signing {
            self.active.fetch_add(1, Ordering::SeqCst);
            let _active = Active(self.active.clone());
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
        Ok(Arc::new(SlowLease {
            signer: self.signer.clone(),
            active: self.active.clone(),
        }))
    }
}

struct SlowLease {
    signer: KLogSigner,
    active: Arc<AtomicUsize>,
}
#[async_trait]
impl CredentialLease for SlowLease {
    fn principal(&self) -> &str {
        self.signer.did()
    }
    fn expires_at(&self) -> Option<u64> {
        None
    }
    async fn sign_request(
        &self,
        request: &mut reqwest::Request,
        recipient: Option<KNodeId>,
    ) -> Result<(), KLogHttpError> {
        self.active.fetch_add(1, Ordering::SeqCst);
        let _active = Active(self.active.clone());
        tokio::time::sleep(Duration::from_secs(60)).await;
        self.signer
            .sign_request(request, recipient)
            .map_err(KLogHttpError::Auth)
    }
}

#[tokio::test]
async fn request_deadline_covers_credential_acquisition_and_signing() {
    let f = Fixture::new("deadline");
    for signing in [false, true] {
        let active = Arc::new(AtomicUsize::new(0));
        let transport = Arc::new(CaptureTransport::default());
        let client = KLogRequestClient::default()
            .with_credentials(Arc::new(SlowCredentials {
                signer: f.signer.clone(),
                active: active.clone(),
                signing,
            }))
            .with_transport(transport.clone())
            .with_timeout(Duration::from_millis(25));
        assert!(
            client
                .send(client.get("http://127.0.0.1/"), Some(1), KLogAccess::Admin)
                .await
                .unwrap_err()
                .is_timeout()
        );
        assert_eq!(transport.calls.load(Ordering::SeqCst), 0);
        assert_eq!(active.load(Ordering::SeqCst), 0);
    }
}

#[tokio::test]
async fn cancellation_releases_provider_future_without_sending() {
    let f = Fixture::new("cancel");
    let active = Arc::new(AtomicUsize::new(0));
    let transport = Arc::new(CaptureTransport::default());
    let client = KLogRequestClient::default()
        .with_credentials(Arc::new(SlowCredentials {
            signer: f.signer,
            active: active.clone(),
            signing: false,
        }))
        .with_transport(transport.clone());
    let task = tokio::spawn(async move {
        client
            .send(client.get("http://127.0.0.1/"), Some(1), KLogAccess::Raft)
            .await
    });
    tokio::time::timeout(Duration::from_secs(1), async {
        while active.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert_eq!(active.load(Ordering::SeqCst), 0);
    assert_eq!(transport.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn transport_failure_does_not_retry_membership_write() {
    let f = Fixture::new("loss");
    let transport = Arc::new(CaptureTransport {
        fail: true,
        ..Default::default()
    });
    let client = KLogRequestClient::default()
        .with_signer(f.signer)
        .with_transport(transport.clone());
    assert!(
        client
            .send(
                client.post("http://127.0.0.1/klog/admin/remove-learner?node_id=2"),
                Some(1),
                KLogAccess::Admin
            )
            .await
            .is_err()
    );
    assert_eq!(transport.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn business_forwarding_and_raft_clients_use_injected_transport() {
    use crate::network::{KDataClient, KLogForwardAppendRequest, KNetworkFactory, RaftRequest};
    use openraft::network::{RPCOption, RaftNetworkFactory};
    let f = Fixture::new("clients");
    let transport = Arc::new(CaptureTransport {
        fail: true,
        ..Default::default()
    });
    let requests = KLogRequestClient::default()
        .with_signer(f.signer)
        .with_transport(transport.clone());
    let business = crate::rpc::KLogClient::new("http://127.0.0.1:1/klog/rpc", 1)
        .with_request_client(requests.clone(), 1);
    assert!(business.append_log_message("provider").await.is_err());
    let node = crate::KNode {
        id: 2,
        addr: "127.0.0.1".into(),
        port: 1,
        inter_port: 1,
        admin_port: 1,
        rpc_port: 1,
    };
    let data = KDataClient::new().with_request_client(requests.clone());
    let append: KLogForwardAppendRequest = serde_json::from_value(
        serde_json::json!({"message":"provider","origin_did":f.entries[1].did}),
    )
    .unwrap();
    assert!(
        data.append_to_node(&node, &append, 1, 1, "provider-test")
            .await
            .is_err()
    );
    let mut factory = KNetworkFactory::new(1).with_request_client(requests);
    let raft = factory.new_client(2, &node).await;
    assert!(
        raft.request::<crate::KLogError>(
            RaftRequest::Vote(openraft::raft::VoteRequest::new(
                openraft::Vote::new(1, 1),
                None
            )),
            RPCOption::new(Duration::from_secs(1))
        )
        .await
        .is_err()
    );
    assert_eq!(transport.calls.load(Ordering::SeqCst), 3);
    let records = transport.requests.lock().unwrap();
    assert_eq!(
        records.iter().map(|r| (r.0, r.1)).collect::<Vec<_>>(),
        vec![
            (Some(1), KLogAccess::Client),
            (Some(2), KLogAccess::Forward),
            (Some(2), KLogAccess::Raft)
        ]
    );
}

struct FixedLeaseProvider {
    principal: String,
    lease: Arc<dyn CredentialLease>,
}

#[async_trait]
impl CredentialProvider for FixedLeaseProvider {
    fn principal(&self) -> &str {
        &self.principal
    }
    async fn acquire(&self, _deadline: Instant) -> Result<Arc<dyn CredentialLease>, KLogHttpError> {
        Ok(self.lease.clone())
    }
}

struct ExpiredLease(String);

#[async_trait]
impl CredentialLease for ExpiredLease {
    fn principal(&self) -> &str {
        &self.0
    }
    fn expires_at(&self) -> Option<u64> {
        Some(0)
    }
    async fn sign_request(
        &self,
        _request: &mut reqwest::Request,
        _recipient: Option<KNodeId>,
    ) -> Result<(), KLogHttpError> {
        panic!("expired lease must not sign")
    }
}

#[tokio::test]
async fn wrong_identity_or_expired_credential_lease_never_reaches_transport() {
    let f = Fixture::new("lease");
    let other = Fixture::new("other-lease");
    let leases: Vec<Arc<dyn CredentialLease>> = vec![
        Arc::new(other.signer),
        Arc::new(ExpiredLease(f.signer.did().into())),
    ];
    for lease in leases {
        let transport = Arc::new(CaptureTransport::default());
        let requests = KLogRequestClient::default()
            .with_credentials(Arc::new(FixedLeaseProvider {
                principal: f.signer.did().into(),
                lease,
            }))
            .with_transport(transport.clone());
        assert!(matches!(
            requests
                .send(
                    requests.get("http://127.0.0.1/"),
                    Some(1),
                    KLogAccess::Admin
                )
                .await,
            Err(KLogHttpError::Auth(_))
        ));
        assert_eq!(transport.calls.load(Ordering::SeqCst), 0);
    }
}

struct UnavailableCredentials(String);

#[async_trait]
impl CredentialProvider for UnavailableCredentials {
    fn principal(&self) -> &str {
        &self.0
    }
    async fn acquire(&self, _deadline: Instant) -> Result<Arc<dyn CredentialLease>, KLogHttpError> {
        Err(KLogHttpError::Unavailable(
            "credential source unavailable".into(),
        ))
    }
}

#[tokio::test]
async fn provider_unavailable_preserves_retryable_error_without_http_fallback() {
    let f = Fixture::new("unavailable");
    let transport = Arc::new(CaptureTransport::default());
    let requests = KLogRequestClient::default()
        .with_credentials(Arc::new(UnavailableCredentials(f.signer.did().into())))
        .with_transport(transport.clone());
    let client = crate::rpc::KLogClient::new("http://127.0.0.1:1/klog/rpc", 1)
        .with_request_client(requests, 1);
    let error = client.append_log_message("provider").await.unwrap_err();
    assert_eq!(error.error_code, crate::error::KLogErrorCode::Unavailable);
    assert!(error.retryable);
    assert_eq!(transport.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn http_transport_retains_signed_bytes_and_does_not_follow_redirects() {
    use axum::routing::post;
    let f = Fixture::new("http");
    let auth = f.auth;
    let target_calls = Arc::new(AtomicUsize::new(0));
    let calls = target_calls.clone();
    let app = axum::Router::new()
        .route(
            "/klog/data/append",
            post(
                move |headers: HeaderMap, uri: Uri, body: axum::body::Bytes| async move {
                    auth.verify(&headers, &Method::POST, &uri, &body).unwrap();
                    (
                        StatusCode::TEMPORARY_REDIRECT,
                        [(header::LOCATION, "/target")],
                    )
                },
            ),
        )
        .route(
            "/target",
            post(move || async move {
                calls.fetch_add(1, Ordering::SeqCst);
                "unexpected"
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let client = KLogRequestClient::default().with_signer(f.signer);
    let response = client
        .send(
            client
                .post(format!("http://{addr}/klog/data/append?exact=%2F"))
                .body("body"),
            Some(1),
            KLogAccess::Client,
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(target_calls.load(Ordering::SeqCst), 0);
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
}

#[tokio::test]
async fn http_transport_static_helper_preserves_client_timeout() {
    use axum::routing::get;
    let app = axum::Router::new().route(
        "/slow",
        get(|| async {
            tokio::time::sleep(Duration::from_secs(5)).await;
            "late"
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(40))
        .build()
        .unwrap();
    let result = tokio::time::timeout(
        Duration::from_secs(1),
        send_request(client.get(format!("http://{addr}/slow")), None, None),
    )
    .await;
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert!(
        result
            .expect("caller client timeout must remain effective")
            .unwrap_err()
            .is_timeout()
    );
}
