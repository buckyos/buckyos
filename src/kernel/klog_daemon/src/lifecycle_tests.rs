use super::*;
use klog::auth::{KLogAuth, KLogPrincipal, KLogRole, KLogSecurityConfig};
use klog::logs::MemoryLogStorage;
use klog::network::KNetworkFactory;
use klog::state_machine::{KLogStateMachine, SnapshotManager};
use klog::state_store::{KLogStateStore, KLogStateStoreManager, MemoryStateStore};
use klog::{KLogId, KLogMetaEntry, KLogRequest, KLogResponse, KNode, KTypeConfig, StorageResult};
use openraft::storage::RaftStateMachine;
use openraft::{Entry, Snapshot, SnapshotMeta, StoredMembership};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

struct FailingMachine {
    inner: KLogStateMachine,
    fail: Arc<AtomicBool>,
    apply_delay_ms: Arc<std::sync::atomic::AtomicU64>,
}

impl RaftStateMachine<KTypeConfig> for FailingMachine {
    type SnapshotBuilder = KLogStateMachine;
    async fn applied_state(
        &mut self,
    ) -> StorageResult<(Option<KLogId>, StoredMembership<u64, KNode>)> {
        self.inner.applied_state().await
    }
    async fn apply<I>(&mut self, entries: I) -> StorageResult<Vec<KLogResponse>>
    where
        I: IntoIterator<Item = Entry<KTypeConfig>> + Send,
        I::IntoIter: Send,
    {
        let delay = self.apply_delay_ms.load(Ordering::Acquire);
        if delay > 0 {
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        if self.fail.load(Ordering::Acquire) {
            return Err(openraft::StorageError::IO {
                source: openraft::StorageIOError::write(&std::io::Error::other(
                    "injected state machine storage failure",
                )),
            });
        }
        self.inner.apply(entries).await
    }
    async fn get_snapshot_builder(&mut self) -> Self::SnapshotBuilder {
        self.inner.get_snapshot_builder().await
    }
    async fn begin_receiving_snapshot(
        &mut self,
    ) -> StorageResult<Box<klog::snapshot_io::SnapshotFile>> {
        self.inner.begin_receiving_snapshot().await
    }
    async fn install_snapshot(
        &mut self,
        meta: &SnapshotMeta<u64, KNode>,
        snapshot: Box<klog::snapshot_io::SnapshotFile>,
    ) -> StorageResult<()> {
        self.inner.install_snapshot(meta, snapshot).await
    }
    async fn get_current_snapshot(&mut self) -> StorageResult<Option<Snapshot<KTypeConfig>>> {
        self.inner.get_current_snapshot().await
    }
}

struct Fixture {
    root: PathBuf,
    raft: KRaftRef,
    auth: Arc<KLogAuth>,
    health: Arc<KLogHealth>,
    manager: Arc<KLogStateStoreManager>,
    fail: Arc<AtomicBool>,
    apply_delay_ms: Arc<std::sync::atomic::AtomicU64>,
}

impl Fixture {
    async fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "klog_health_{}_{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let manager = Arc::new(
            KLogStateStoreManager::new(Arc::new(
                Box::new(MemoryStateStore::new()) as Box<dyn KLogStateStore>
            ))
            .await
            .unwrap(),
        );
        let fail = Arc::new(AtomicBool::new(false));
        let apply_delay_ms = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let machine = FailingMachine {
            inner: KLogStateMachine::new(
                manager.clone(),
                Arc::new(SnapshotManager::new(root.join("snapshots"))),
            )
            .await
            .unwrap(),
            fail: fail.clone(),
            apply_delay_ms: apply_delay_ms.clone(),
        };
        let raft = Arc::new(
            openraft::Raft::new(
                1,
                Arc::new(openraft::Config::default().validate().unwrap()),
                KNetworkFactory::new(1),
                MemoryLogStorage::new(),
                machine,
            )
            .await
            .unwrap(),
        );
        let (pem, jwk) = name_lib::generate_ed25519_key_pair();
        let did = name_lib::get_device_did_from_ed25519_jwk(&jwk).unwrap();
        let key_file = root.join("key.pem");
        std::fs::write(&key_file, pem).unwrap();
        let auth = KLogAuth::from_config(
            &KLogSecurityConfig {
                local_did: did.clone(),
                private_key_file: key_file,
                principals: vec![KLogPrincipal {
                    did,
                    node_id: Some(1),
                    roles: BTreeSet::from([
                        KLogRole::Node,
                        KLogRole::Admin,
                        KLogRole::Read,
                        KLogRole::Write,
                    ]),
                }],
                replay: Default::default(),
            },
            "lifecycle-test",
            1,
            1,
        )
        .unwrap();
        let health = KLogHealth::new(raft.clone(), auth.clone());
        assert!(!health.report().local_ready);
        raft.initialize(BTreeMap::from([(
            1,
            KNode {
                id: 1,
                ..Default::default()
            },
        )]))
        .await
        .unwrap();
        raft.wait(Some(Duration::from_secs(5)))
            .state(openraft::ServerState::Leader, "test leader")
            .await
            .unwrap();
        raft.ensure_linearizable().await.unwrap();
        assert_eq!(health.readiness(false).await.ready, Some(true));
        Self {
            root,
            raft,
            auth,
            health,
            manager,
            fail,
            apply_delay_ms,
        }
    }

    fn servers(&self) -> (KNetworkServer, KRpcServer, Vec<u16>) {
        let listeners: Vec<_> = (0..4)
            .map(|_| std::net::TcpListener::bind("127.0.0.1:0").unwrap())
            .collect();
        let ports: Vec<_> = listeners
            .iter()
            .map(|l| l.local_addr().unwrap().port())
            .collect();
        let network = KNetworkServer::new(format!("127.0.0.1:{}", ports[0]), self.raft.clone())
            .with_inter_node_addr(format!("127.0.0.1:{}", ports[1]))
            .with_admin_addr(format!("127.0.0.1:{}", ports[2]))
            .with_auth(self.auth.clone())
            .with_health(self.health.clone())
            .with_state_store_manager(self.manager.clone());
        let rpc = KRpcServer::new(
            format!("127.0.0.1:{}", ports[3]),
            self.raft.clone(),
            self.manager.clone(),
        )
        .with_auth(self.auth.clone())
        .with_health(self.health.clone());
        (network, rpc, ports)
    }

    async fn request(&self, port: u16, path: &str) -> reqwest::Response {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            if let Ok(response) = self
                .auth
                .request_client()
                .send(
                    reqwest::Client::new().get(format!("http://127.0.0.1:{port}{path}")),
                    Some(1),
                    klog::auth::KLogAccess::Admin,
                )
                .await
            {
                return response;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "HTTP server did not start"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct Cancelled(Arc<AtomicBool>);
impl Drop for Cancelled {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

#[tokio::test]
async fn storage_fatal_stops_all_listeners_and_cancels_join() {
    let fixture = Fixture::new().await;
    let (network, rpc, ports) = fixture.servers();
    let cancelled = Arc::new(AtomicBool::new(false));
    let guard = Cancelled(cancelled.clone());
    let join = tokio::spawn(async move {
        let _guard = guard;
        std::future::pending::<()>().await;
    });
    let lifecycle = tokio::spawn(run_server_lifecycle(
        network,
        Some(rpc),
        Some(join),
        fixture.raft.clone(),
        fixture.health.clone(),
        std::future::pending(),
    ));
    assert_eq!(
        fixture
            .request(ports[2], klog::health::READY_PATH)
            .await
            .status(),
        reqwest::StatusCode::OK
    );
    assert_eq!(
        fixture.request(ports[3], "/klog/data/query").await.status(),
        reqwest::StatusCode::OK
    );
    fixture.fail.store(true, Ordering::Release);
    let write = fixture
        .raft
        .client_write(KLogRequest::PutMeta {
            item: KLogMetaEntry {
                key: "fail".into(),
                value: "uncommitted".into(),
                updated_at: 0,
                updated_by: 1,
                revision: 0,
            },
            expected_revision: None,
        })
        .await;
    assert!(write.is_err());
    let error = tokio::time::timeout(Duration::from_secs(5), lifecycle)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert!(
        error.contains("injected state machine storage failure"),
        "{error}"
    );
    assert!(cancelled.load(Ordering::Acquire));
    let report = fixture.health.readiness(false).await;
    assert!(!report.live && report.draining && !report.local_ready);
    assert_eq!(report.ready, Some(false));
    assert!(
        fixture
            .manager
            .get_meta_entry("fail")
            .await
            .unwrap()
            .is_none()
    );
    for port in ports {
        assert!(
            tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn draining_refuses_business_reads_and_readiness() {
    let fixture = Fixture::new().await;
    let (network, rpc, ports) = fixture.servers();
    let lifecycle = tokio::spawn(run_server_lifecycle(
        network,
        Some(rpc),
        None,
        fixture.raft.clone(),
        fixture.health.clone(),
        std::future::pending(),
    ));
    assert_eq!(
        fixture
            .request(ports[2], klog::health::READY_PATH)
            .await
            .status(),
        reqwest::StatusCode::OK
    );
    let http = reqwest::Client::new();
    let mut request = http
        .get(format!("http://127.0.0.1:{}/klog/data/query", ports[3]))
        .build()
        .unwrap();
    fixture
        .auth
        .request_client()
        .sign_request(
            &mut request,
            Some(1),
            tokio::time::Instant::now() + Duration::from_secs(1),
        )
        .await
        .unwrap();
    let mut replay = request.try_clone().unwrap();
    replay.url_mut().set_port(Some(ports[1])).unwrap();
    assert_eq!(
        http.execute(request).await.unwrap().status(),
        reqwest::StatusCode::OK
    );
    assert_eq!(
        http.execute(replay).await.unwrap().status(),
        reqwest::StatusCode::UNAUTHORIZED
    );
    fixture.health.start_draining();
    for (port, path) in [
        (ports[1], "/klog/data/query"),
        (ports[3], "/klog/data/query"),
        (ports[2], klog::health::READY_PATH),
    ] {
        assert_eq!(
            fixture.request(port, path).await.status(),
            reqwest::StatusCode::SERVICE_UNAVAILABLE
        );
    }
    fixture.raft.shutdown().await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(5), lifecycle)
            .await
            .unwrap()
            .unwrap()
            .is_err()
    );
}

#[tokio::test]
async fn unexpected_listener_exit_and_stalled_drain_are_errors() {
    for stalled in [false, true] {
        let fixture = Fixture::new().await;
        let mut servers = JoinSet::new();
        servers.spawn(async move {
            if stalled {
                std::future::pending::<()>().await;
            }
            Ok(())
        });
        let signal = async move {
            if !stalled {
                std::future::pending::<()>().await;
            }
        };
        let error = tokio::time::timeout(
            Duration::from_secs(5),
            supervise(
                servers,
                vec![],
                None,
                fixture.raft.clone(),
                fixture.health.clone(),
                signal,
            ),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert!(
            error.contains(if stalled {
                "drain timed out"
            } else {
                "exited unexpectedly"
            }),
            "{error}"
        );
        assert!(fixture.health.report().draining);
    }
}

#[tokio::test]
async fn maintenance_task_failure_stops_the_daemon() {
    let fixture = Fixture::new().await;
    let (network, rpc, _) = fixture.servers();
    let result = tokio::time::timeout(
        Duration::from_secs(8),
        run_server_lifecycle(
            network,
            Some(rpc),
            None,
            fixture.raft.clone(),
            fixture.health.clone(),
            async { Err("injected maintenance failure".into()) },
        ),
    )
    .await
    .unwrap()
    .unwrap_err();
    assert!(result.contains("injected maintenance failure"), "{result}");
    assert!(fixture.health.report().draining);
    assert!(!fixture.health.report().live);
}

#[tokio::test]
async fn capacity_round_limits_slow_apply_idle_and_storage_failure() {
    let fixture = Fixture::new().await;
    let append = |id| KLogRequest::AppendLog {
        item: klog::KLogEntry {
            id,
            timestamp: 1,
            node_id: 1,
            message: format!("budget-{id}"),
            request_id: None,
            level: Default::default(),
            source: None,
            attrs: Default::default(),
        },
        idempotency: None,
        accepted_at_ms: 1,
    };
    for id in 1..=800 {
        fixture.raft.client_write(append(id)).await.unwrap();
    }
    fixture
        .raft
        .client_write(KLogRequest::AdvanceRetention {
            through: 800,
            expected_target: 0,
        })
        .await
        .unwrap();
    let monitor = fixture.health.maintenance();
    crate::maintenance::run_round(
        &fixture.raft,
        &fixture.manager,
        &monitor,
        2,
        Duration::from_secs(2),
    )
    .await
    .unwrap();
    assert_eq!(monitor.report().last_round_batches, 2);
    assert_eq!(
        monitor.report().last_round_stop.as_deref(),
        Some("batch_limit")
    );
    assert_eq!(
        fixture
            .manager
            .capacity_state(1)
            .await
            .unwrap()
            .retention
            .logs_removed,
        256
    );

    fixture.apply_delay_ms.store(100, Ordering::Release);
    crate::maintenance::run_round(
        &fixture.raft,
        &fixture.manager,
        &monitor,
        8,
        Duration::from_millis(50),
    )
    .await
    .unwrap();
    assert_eq!(monitor.report().last_round_batches, 1);
    assert_eq!(
        monitor.report().last_round_stop.as_deref(),
        Some("time_budget")
    );
    assert!(monitor.report().last_round_elapsed_ms.unwrap() >= 100);
    fixture.apply_delay_ms.store(0, Ordering::Release);
    crate::maintenance::run_round(
        &fixture.raft,
        &fixture.manager,
        &monitor,
        8,
        Duration::from_secs(2),
    )
    .await
    .unwrap();
    assert_eq!(monitor.report().last_round_batches, 4);
    assert_eq!(monitor.report().last_round_stop.as_deref(), Some("idle"));
    assert_eq!(monitor.report().batches_committed, 7);
    let state = fixture.manager.capacity_state(1).await.unwrap();
    assert!(!state.retention_pending);
    assert_eq!(state.retention.logs_removed, 800);
    let last_applied = state.last_applied;
    crate::maintenance::run_round(
        &fixture.raft,
        &fixture.manager,
        &monitor,
        8,
        Duration::from_secs(2),
    )
    .await
    .unwrap();
    assert_eq!(
        fixture
            .manager
            .capacity_state(1)
            .await
            .unwrap()
            .last_applied,
        last_applied
    );
    assert_eq!(monitor.report().last_round_batches, 0);

    fixture.raft.client_write(append(801)).await.unwrap();
    fixture
        .raft
        .client_write(KLogRequest::AdvanceRetention {
            through: 801,
            expected_target: 800,
        })
        .await
        .unwrap();
    fixture.fail.store(true, Ordering::Release);
    crate::maintenance::run_round(
        &fixture.raft,
        &fixture.manager,
        &monitor,
        8,
        Duration::from_secs(2),
    )
    .await
    .unwrap();
    assert_eq!(
        monitor.report().last_round_stop.as_deref(),
        Some("write_error")
    );
    assert_eq!(monitor.report().write_failures, 1);
    assert_eq!(monitor.report().batches_committed, 7);
    assert!(monitor.report().last_error.is_some());
    assert!(monitor.report().in_flight_ms.is_none());
    fixture.raft.shutdown().await.unwrap();
}
