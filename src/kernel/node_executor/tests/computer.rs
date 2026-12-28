use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use buckyos_api::*;
use node_executor::*;
use buckyos_api::node_executor_ipc::{ExecutorIo, LocalExecutorListener, connect_local_executor};

const APP: &str = "computer.test.buckyos.io";
const OWNER: &str = "owner";
const LARGE_PNG_BYTES: usize = 3 * 1024 * 1024;

struct Verifier;
#[async_trait]
impl TokenVerifier for Verifier {
    async fn verify(&self, token: &str) -> Result<VerifiedSession, String> {
        let app = if token == "other" {
            "other.test.buckyos.io"
        } else {
            APP
        };
        Ok(VerifiedSession {
            subject: OWNER.into(),
            principal_kind: TokenPrincipalKind::App,
            token_use: TokenUse::Session,
            app_instance_id: Some(format!("{app}@{OWNER}").parse().unwrap()),
            authorization_key: format!("app:{app}"),
            expires_at_ms: now_ms() + 60_000,
        })
    }
}
struct AllowAll;
#[async_trait]
impl RbacChecker for AllowAll {
    async fn allowed(&self, _: &str, _: &str, _: &str, _: &str) -> bool {
        true
    }
}

#[derive(Clone, Copy)]
enum Behavior {
    Complete,
    FeedbackFailure,
    Cancel,
    Unknown,
    Image,
    LargeImage,
    Semantic,
    OversizedSemantic,
    PersistFailure,
    Timeout,
}
struct FakeDriver {
    calls: AtomicUsize,
    paused: AtomicBool,
    behavior: Behavior,
    storage: std::sync::Mutex<Option<std::path::PathBuf>>,
}
impl FakeDriver {
    fn new(behavior: Behavior) -> Arc<Self> {
        Arc::new(Self {
            calls: AtomicUsize::new(0),
            paused: AtomicBool::new(false),
            behavior,
            storage: std::sync::Mutex::new(None),
        })
    }
}
#[async_trait]
impl ComputerDriver for FakeDriver {
    async fn execute(&self, context: ComputerContext, request: ComputerRequest) -> ComputerOutput {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let mut result = ComputerResult::new(
            &context.op_id,
            request.binding_id(),
            ComputerExecutionState::Completed,
        );
        let mut png = None;
        match self.behavior {
            Behavior::Complete => {}
            Behavior::PersistFailure => {
                let root = self.storage.lock().unwrap().clone().unwrap();
                for entry in std::fs::read_dir(root.join("operations")).unwrap() {
                    let path = entry.unwrap().path();
                    let record: serde_json::Value =
                        serde_json::from_slice(&std::fs::read(path.join("request.json")).unwrap())
                            .unwrap();
                    if record["identity"]["op_id"] == context.op_id {
                        std::fs::create_dir(path.join("result.json")).unwrap();
                    }
                }
            }
            Behavior::Timeout => {
                result.execution.state = ComputerExecutionState::NotStarted;
                result.error = Some(ComputerError {
                    code: "desktop_busy_timeout".into(),
                    message: "desktop resource remained busy".into(),
                });
            }
            Behavior::FeedbackFailure => {
                result.feedback.state = ComputerFeedbackState::Failed;
                result.error = Some(ComputerError {
                    code: "capture_failed".into(),
                    message: "input completed; capture failed".into(),
                });
            }
            Behavior::Cancel => {
                while !context.cancellation.is_cancelled() {
                    tokio::time::sleep(Duration::from_millis(2)).await;
                }
                result.execution.state = ComputerExecutionState::Partial;
                result.error = Some(ComputerError {
                    code: "cancelled".into(),
                    message: "input already delivered before cancellation".into(),
                });
            }
            Behavior::Unknown => {
                result.execution.state = ComputerExecutionState::Unknown;
                result.error = Some(ComputerError {
                    code: "helper_lost".into(),
                    message: "no dispatch confirmation".into(),
                });
            }
            Behavior::Image | Behavior::LargeImage => {
                use base64::Engine;
                let mut image = base64::engine::general_purpose::STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aZ1sAAAAASUVORK5CYII=").unwrap();
                if matches!(self.behavior, Behavior::LargeImage) {
                    image.resize(LARGE_PNG_BYTES, 0);
                }
                if image.len() > context.max_image_bytes {
                    result.feedback.state = ComputerFeedbackState::Failed;
                    result.error = Some(ComputerError {
                        code: "capture_size_limit".into(),
                        message: "screenshot exceeds the image budget".into(),
                    });
                } else {
                    png = Some(image);
                    result.feedback.state = ComputerFeedbackState::Included;
                    result.observation = Some(observation(&request, true, None));
                }
            }
            Behavior::Semantic | Behavior::OversizedSemantic => {
                let text = match self.behavior {
                    Behavior::Semantic => "[e1] window \"Notepad\" @0,0 800x600\n  [e2] button \"Save\" (invoke) @10,10 40x20\n".to_string(),
                    _ => "x".repeat(COMPUTER_SEMANTIC_MAX_TEXT_BYTES + 1),
                };
                result.feedback.state = ComputerFeedbackState::Included;
                result.observation = Some(observation(&request, false, Some(text)));
            }
        }
        ComputerOutput { result, png }
    }
    fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::SeqCst);
    }
}

fn observation(request: &ComputerRequest, screenshot: bool, outline: Option<String>) -> ComputerObservation {
    let mode = if outline.is_some() { ComputerObservationMode::Semantic } else { ComputerObservationMode::Visual };
    ComputerObservation {
        observation_id: "observation".into(),
        binding_id: request.binding_id().into(),
        surface_id: "display:1".into(),
        surface_epoch: 1,
        interaction_revision: 1,
        requested_mode: mode,
        effective_mode: mode,
        selection_reason: "explicit".into(),
        capture_started_at_ms: now_ms(),
        capture_completed_at_ms: now_ms(),
        consistency: "best_effort".into(),
        screenshot: screenshot.then(|| ComputerScreenshot {
            artifact_ref: String::new(),
            mime_type: "image/png".into(),
            width: 1,
            height: 1,
            space: ComputerCoordinateSpace::Screenshot,
            interactive: true,
            captured_at_ms: now_ms(),
        }),
        semantic: outline.map(|text| ComputerSemantic {
            format: COMPUTER_SEMANTIC_FORMAT.into(),
            text,
            windows: vec![],
            coverage: ComputerSemanticCoverage { visited: 2, returned: 2, truncated: false, reason: None },
            captured_at_ms: now_ms(),
        }),
        focus_guard: "surface".into(),
        expires_at_ms: now_ms() + 30_000,
        warnings: vec![],
    }
}

struct Fixture {
    executor: NodeExecutor,
    client: Box<dyn ExecutorIo>,
    _dir: tempfile::TempDir,
    driver: Arc<FakeDriver>,
    store: String,
    config: ExecutorConfig,
}
impl Fixture {
    async fn use_ipc(&mut self) {
        let endpoint = if cfg!(windows) {
            node_executor_ipc::local_executor_endpoint(self._dir.path())
        } else {
            self._dir.path().join("ipc.sock").display().to_string()
        };
        let mut listener = LocalExecutorListener::bind(&endpoint).await.unwrap();
        let executor = self.executor.clone();
        tokio::spawn(async move {
            executor.serve(listener.accept().await.unwrap()).await;
        });
        self.client = login(connect_local_executor(&endpoint).await.unwrap(), "test").await;
    }
    async fn new(behavior: Behavior, ops: Vec<ExecutorOp>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let driver = FakeDriver::new(behavior);
        *driver.storage.lock().unwrap() = Some(dir.path().join("ledger"));
        let executor = NodeExecutor::open_with_computer(
            ExecutorHost {
                node_id: "computer-test".into(),
                node_did: "computer-test".into(),
                store_dir: dir.path().join("ledger"),
                worker: WorkerLauncher {
                    program: std::env::current_exe().unwrap(),
                    args: vec![],
                },
                shell: std::env::current_exe().unwrap(),
                verifier: Arc::new(Verifier),
                rbac: Arc::new(AllowAll),
            },
            ExecutorOptions {
                identity_mode: ExecutorIdentityMode::CurrentUser,
                admission: ExecutorAdmission::Wss,
                path_prefix: Vec::new(),
                buckyos_root: None,
            },
            driver.clone(),
        )
        .unwrap();
        let mut bindings = BTreeMap::new();
        let mut principals = Vec::new();
        for app in [APP, "other.test.buckyos.io"] {
            let agent = AppId::parse(app).unwrap().app_did().to_string();
            principals.push(agent.clone());
            bindings.insert(
                agent,
                ExecutorPrincipalBinding {
                    app_instance_id: format!("{app}@{OWNER}").parse().unwrap(),
                    agent_generation: 1,
                    binding_generation: 1,
                    enabled: true,
                    app_installed: true,
                    permission_mode: AgentPermissionMode::ReadWrite,
                },
            );
        }
        let config = ExecutorConfig {
            enabled: true,
            revision: "sha256:test".into(),
            generation: 1,
            auth_valid_until_ms: now_ms() + 30_000,
            allowed_devices: vec![],
            principal_bindings: bindings,
            profiles: BTreeMap::from([(
                "desktop".into(),
                ExecutorProfile {
                    run_as: None,
                    workdir_roots: vec![dir.path().display().to_string()],
                    env: BTreeMap::new(),
                    principals,
                    ops,
                },
            )]),
            limits: ExecutorLimits::default(),
        };
        assert_eq!(
            executor.apply_config(Some(config.clone())).await,
            ApplyResult::Replaced
        );
        let mut client = connect(&executor, "test").await;
        let store = executor.store_id();
        let _ = &mut client;
        Self {
            executor,
            client,
            _dir: dir,
            driver,
            store,
            config,
        }
    }
    async fn submit(&mut self, id: &str, request: ComputerRequest) -> ExecutorServerMessage {
        exchange(
            &mut self.client,
            ExecutorClientMessage::Computer(ExecutorComputerRequest {
                request_id: format!("submit-{id}"),
                store_id: self.store.clone(),
                op_id: id.into(),
                run_id: "run".into(),
                call_id: id.into(),
                request,
            }),
        )
        .await
    }
    async fn result(&mut self, id: &str) -> ExecutorOpStatus {
        loop {
            let reply = exchange(
                &mut self.client,
                ExecutorClientMessage::Query(ExecutorQueryRequest {
                    request_id: "query".into(),
                    store_id: self.store.clone(),
                    op_id: id.into(),
                    channel: None,
                    offset: 0,
                    max_bytes: None,
                    wait_ms: Some(100),
                }),
            )
            .await;
            let ExecutorServerMessage::QueryOk(reply) = reply else {
                panic!("{reply:?}")
            };
            if reply.op.state.is_terminal() {
                return reply.op;
            }
        }
    }
}
async fn connect(executor: &NodeExecutor, token: &str) -> Box<dyn ExecutorIo> {
    let (client, server) = tokio::io::duplex(64 * 1024);
    let client: Box<dyn ExecutorIo> = Box::new(client);
    let executor = executor.clone();
    tokio::spawn(async move { executor.serve(server).await });
    login(client, token).await
}

async fn login(mut client: Box<dyn ExecutorIo>, token: &str) -> Box<dyn ExecutorIo> {
    let reply = exchange(
        &mut client,
        ExecutorClientMessage::Login(ExecutorLogin {
            v: NODE_EXECUTOR_PROTOCOL_VERSION,
            request_id: Some("login".into()),
            token: token.into(),
            profile: "desktop".into(),
            client: ExecutorClientInfo {
                runtime_id: "runtime".into(),
                run_id: "run".into(),
            },
        }),
    )
    .await;
    assert!(
        matches!(reply, ExecutorServerMessage::LoginOk(_)),
        "{reply:?}"
    );
    client
}
async fn exchange(
    client: &mut Box<dyn ExecutorIo>,
    message: ExecutorClientMessage,
) -> ExecutorServerMessage {
    let id = message.request_id().map(str::to_owned);
    write_executor_control(client, &message).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let frame = read_executor_frame(client).await.unwrap().unwrap();
            let ExecutorFrame::Control(bytes) = frame else {
                continue;
            };
            let reply: ExecutorServerMessage = serde_json::from_slice(&bytes).unwrap();
            let request_id = match &reply {
                ExecutorServerMessage::LoginOk(r) => r.request_id.clone(),
                ExecutorServerMessage::Accepted(r) | ExecutorServerMessage::Status(r) => {
                    Some(r.request_id.clone())
                }
                ExecutorServerMessage::QueryOk(r) => Some(r.request_id.clone()),
                ExecutorServerMessage::Error(r) => r.request_id.clone(),
                _ => continue,
            };
            if request_id == id {
                return reply;
            }
        }
    })
    .await
    .unwrap()
}
fn click(feedback: ComputerFeedback) -> ComputerRequest {
    ComputerRequest::Click {
        binding_id: "desktop:display:1".into(),
        target: ComputerTarget::Point {
            observation_id: "observation".into(),
            x: 0,
            y: 0,
            space: ComputerCoordinateSpace::Screenshot,
        },
        button: ComputerButton::Left,
        count: 1,
        modifiers: vec![],
        feedback,
        feedback_mode: None,
        execution_timeout_ms: 5_000,
    }
}

#[tokio::test]
async fn duplicate_id_does_not_dispatch_twice_and_changed_request_conflicts() {
    let mut fixture = Fixture::new(Behavior::Complete, ExecutorOp::ALL.to_vec()).await;
    assert!(matches!(
        fixture.submit("click", click(ComputerFeedback::None)).await,
        ExecutorServerMessage::Accepted(_)
    ));
    assert_eq!(
        fixture.result("click").await.state,
        ExecutorOpState::Succeeded
    );
    let ExecutorServerMessage::Accepted(repeated) =
        fixture.submit("click", click(ComputerFeedback::None)).await
    else {
        panic!()
    };
    assert!(repeated.duplicate);
    assert_eq!(fixture.driver.calls.load(Ordering::SeqCst), 1);
    let mut changed = click(ComputerFeedback::None);
    if let ComputerRequest::Click { count, .. } = &mut changed {
        *count = 2;
    }
    let ExecutorServerMessage::Error(conflict) = fixture.submit("click", changed).await else {
        panic!()
    };
    assert_eq!(conflict.error.code, ExecutorErrorCode::Conflict);
    assert_eq!(fixture.driver.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn action_feedback_requires_capture_grant_before_dispatch() {
    let ops = ExecutorOp::ALL
        .into_iter()
        .filter(|op| *op != ExecutorOp::ComputerObserve)
        .collect();
    let mut fixture = Fixture::new(Behavior::Complete, ops).await;
    assert!(matches!(
        fixture
            .submit("denied", click(ComputerFeedback::After))
            .await,
        ExecutorServerMessage::Error(_)
    ));
    assert_eq!(fixture.driver.calls.load(Ordering::SeqCst), 0);
    fixture
        .submit("allowed", click(ComputerFeedback::None))
        .await;
    assert_eq!(
        fixture.result("allowed").await.state,
        ExecutorOpState::Succeeded
    );
}

#[tokio::test]
async fn completed_input_is_preserved_when_feedback_fails() {
    let mut fixture = Fixture::new(Behavior::FeedbackFailure, ExecutorOp::ALL.to_vec()).await;
    fixture
        .submit("click", click(ComputerFeedback::After))
        .await;
    let result = fixture.result("click").await.result.unwrap();
    assert_eq!(result.state, ExecutorOpState::Failed);
    let computer = result.computer.unwrap();
    assert_eq!(computer.execution.state, ComputerExecutionState::Completed);
    assert_eq!(computer.feedback.state, ComputerFeedbackState::Failed);
}

#[tokio::test]
async fn an_expired_lease_stops_desktop_input() {
    let mut fixture = Fixture::new(Behavior::Cancel, ExecutorOp::ALL.to_vec()).await;
    let mut lease = fixture.config.clone();
    lease.generation = 2;
    lease.auth_valid_until_ms = now_ms() + 1_000;
    assert_eq!(fixture.executor.apply_config(Some(lease)).await, ApplyResult::Replaced);
    fixture.submit("click", click(ComputerFeedback::None)).await;
    tokio::time::sleep(Duration::from_millis(1_800)).await;
    assert_eq!(fixture.executor.active_operations(), 0);
    let mut renewed = fixture.config.clone();
    renewed.generation = 3;
    renewed.auth_valid_until_ms = now_ms() + 30_000;
    fixture.executor.apply_config(Some(renewed)).await;
    fixture.client = connect(&fixture.executor, "test").await;
    assert_eq!(fixture.result("click").await.state, ExecutorOpState::Cancelled);
}

#[tokio::test]
async fn cancellation_does_not_erase_partial_input() {
    let mut fixture = Fixture::new(Behavior::Cancel, ExecutorOp::ALL.to_vec()).await;
    fixture.submit("click", click(ComputerFeedback::None)).await;
    while fixture.driver.calls.load(Ordering::SeqCst) == 0 {
        tokio::task::yield_now().await;
    }
    exchange(
        &mut fixture.client,
        ExecutorClientMessage::Cancel(ExecutorOpRef {
            request_id: "cancel".into(),
            store_id: fixture.store.clone(),
            op_id: "click".into(),
        }),
    )
    .await;
    let result = fixture.result("click").await.result.unwrap();
    assert_eq!(result.state, ExecutorOpState::Cancelled);
    assert_eq!(
        result.computer.unwrap().execution.state,
        ComputerExecutionState::Partial
    );
}

#[tokio::test]
async fn unknown_input_pauses_the_driver_and_is_never_replayed() {
    let mut fixture = Fixture::new(Behavior::Unknown, ExecutorOp::ALL.to_vec()).await;
    fixture.submit("click", click(ComputerFeedback::None)).await;
    let result = fixture.result("click").await.result.unwrap();
    assert_eq!(result.state, ExecutorOpState::Unknown);
    assert!(result.error.unwrap().effect_unknown);
    assert!(fixture.driver.paused.load(Ordering::SeqCst));
    fixture.submit("click", click(ComputerFeedback::None)).await;
    assert_eq!(fixture.driver.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn screenshots_use_ledger_content_and_original_actor_acl() {
    let mut fixture = Fixture::new(Behavior::Image, ExecutorOp::ALL.to_vec()).await;
    fixture.use_ipc().await;
    fixture
        .submit(
            "observe",
            ComputerRequest::Observe {
                binding_id: "desktop:display:1".into(),
                mode: ComputerObservationMode::Visual,
                scope: None,
            },
        )
        .await;
    let result = fixture.result("observe").await.result.unwrap();
    assert_eq!(result.state, ExecutorOpState::Succeeded);
    assert!(result
        .computer
        .unwrap()
        .observation
        .unwrap()
        .screenshot
        .unwrap()
        .artifact_ref
        .starts_with("executor-content:"));
    let query = ExecutorClientMessage::Query(ExecutorQueryRequest {
        request_id: "image".into(),
        store_id: fixture.store.clone(),
        op_id: "observe".into(),
        channel: Some(ExecutorChannel::Content),
        offset: 0,
        max_bytes: None,
        wait_ms: None,
    });
    let ExecutorServerMessage::QueryOk(image) = exchange(&mut fixture.client, query.clone()).await
    else {
        panic!()
    };
    assert!(image.chunk.unwrap().data_b64.starts_with("iVBOR"));
    let mut other = connect(&fixture.executor, "other").await;
    let ExecutorServerMessage::Error(denied) = exchange(&mut other, query).await else {
        panic!()
    };
    assert_eq!(denied.error.code, ExecutorErrorCode::NotFound);
}

#[tokio::test]
async fn screenshots_beyond_the_file_limit_fit_the_image_limit_and_still_reserve_store_space() {
    let mut fixture = Fixture::new(Behavior::LargeImage, ExecutorOp::ALL.to_vec()).await;
    let limits = fixture.config.limits.clone();
    assert!(LARGE_PNG_BYTES as u64 > limits.max_file_bytes);
    assert!(LARGE_PNG_BYTES as u64 <= limits.max_computer_image_bytes);
    let observe = ComputerRequest::Observe {
        binding_id: "desktop:display:1".into(),
        mode: ComputerObservationMode::Visual,
        scope: None,
    };
    fixture.submit("large", observe.clone()).await;
    let result = fixture.result("large").await.result.unwrap();
    assert_eq!(result.state, ExecutorOpState::Succeeded, "{:?}", result.computer);
    assert_eq!(result.content.unwrap().retained_bytes, LARGE_PNG_BYTES as u64);
    assert!(result.computer.unwrap().observation.unwrap().screenshot.unwrap()
        .artifact_ref.starts_with("executor-content:"));

    let mut config = fixture.config.clone();
    config.generation += 1;
    config.revision = "sha256:small-store".into();
    config.limits.max_store_bytes = limits.max_computer_image_bytes;
    assert_eq!(fixture.executor.apply_config(Some(config)).await, ApplyResult::Replaced);
    fixture.client = connect(&fixture.executor, "test").await;
    let ExecutorServerMessage::Error(full) = fixture.submit("no-room", observe).await else {
        panic!("the image reservation must not fit the remaining store budget")
    };
    assert_eq!(full.error.code, ExecutorErrorCode::CapacityExceeded);
    assert_eq!(fixture.driver.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn semantic_feedback_stays_in_the_control_frame_within_its_limit() {
    for (behavior, op_id) in [(Behavior::Semantic, "semantic"), (Behavior::OversizedSemantic, "oversized")] {
        let mut fixture = Fixture::new(behavior, ExecutorOp::ALL.to_vec()).await;
        fixture
            .submit(
                op_id,
                ComputerRequest::Observe {
                    binding_id: "desktop:display:1".into(),
                    mode: ComputerObservationMode::Semantic,
                    scope: None,
                },
            )
            .await;
        let result = fixture.result(op_id).await.result.unwrap();
        assert!(result.content.is_none(), "semantic observations never use the content channel");
        let computer = result.computer.unwrap();
        if matches!(behavior, Behavior::Semantic) {
            assert_eq!(result.state, ExecutorOpState::Succeeded);
            let observation = computer.observation.unwrap();
            assert!(observation.screenshot.is_none());
            assert!(observation.semantic.unwrap().text.contains("[e2] button \"Save\""));
        } else {
            assert_eq!(result.state, ExecutorOpState::Failed);
            assert_eq!(computer.feedback.state, ComputerFeedbackState::Failed);
            assert!(computer.observation.is_none());
            assert_eq!(computer.error.unwrap().code, "feedback_failed");
        }
    }
}

#[tokio::test]
async fn local_ipc_preserves_computer_grants_and_duplicate_operation_identity() {
    let mut fixture = Fixture::new(Behavior::Complete, vec![ExecutorOp::OpenStream, ExecutorOp::Describe,
        ExecutorOp::ComputerInspect, ExecutorOp::ComputerObserve, ExecutorOp::Query]).await;
    fixture.use_ipc().await;
    assert!(matches!(fixture.submit("no-control", click(ComputerFeedback::None)).await, ExecutorServerMessage::Error(_)));
    assert_eq!(fixture.driver.calls.load(Ordering::SeqCst), 0);
    let inspect = ComputerRequest::Inspect { binding_id: "desktop:display:1".into() };
    fixture.submit("inspect", inspect.clone()).await;
    assert_eq!(fixture.result("inspect").await.state, ExecutorOpState::Succeeded);
    let ExecutorServerMessage::Accepted(repeated) = fixture.submit("inspect", inspect).await else { panic!() };
    assert!(repeated.duplicate);
    assert_eq!(fixture.driver.calls.load(Ordering::SeqCst), 1);
}

#[cfg(unix)]
#[tokio::test]
async fn local_ipc_socket_is_private_and_only_reclaims_its_own_stale_socket() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("computer.sock");
    let endpoint = path.display().to_string();
    std::fs::write(&path, "do not replace").unwrap();
    assert!(LocalExecutorListener::bind(&endpoint).await.is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "do not replace");
    std::fs::remove_file(&path).unwrap();
    let listener = LocalExecutorListener::bind(&endpoint).await.unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(LocalExecutorListener::bind(&endpoint).await.is_err());
    drop(listener);
    let _listener = LocalExecutorListener::bind(&endpoint).await.unwrap();
}

#[tokio::test]
async fn failed_completion_persistence_is_queryable_as_unknown_without_restart() {
    let mut fixture = Fixture::new(Behavior::PersistFailure, ExecutorOp::ALL.to_vec()).await;
    fixture.submit("click", click(ComputerFeedback::None)).await;
    while fixture.executor.active_operations() > 0 {
        tokio::task::yield_now().await;
    }
    let result = fixture.result("click").await.result.unwrap();
    assert_eq!(result.state, ExecutorOpState::Unknown);
    assert_eq!(
        result.computer.unwrap().execution.state,
        ComputerExecutionState::Unknown
    );
    assert!(fixture.driver.paused.load(Ordering::SeqCst));
    for entry in std::fs::read_dir(fixture._dir.path().join("ledger/operations")).unwrap() {
        std::fs::remove_dir(entry.unwrap().path().join("result.json")).unwrap();
    }
    assert_eq!(
        fixture.result("click").await.state,
        ExecutorOpState::Unknown
    );
    fixture.submit("click", click(ComputerFeedback::None)).await;
    assert_eq!(fixture.driver.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn driver_timeout_codes_keep_timeout_lifecycle_and_not_started_fact() {
    let mut fixture = Fixture::new(Behavior::Timeout, ExecutorOp::ALL.to_vec()).await;
    fixture.submit("click", click(ComputerFeedback::None)).await;
    let result = fixture.result("click").await.result.unwrap();
    assert_eq!(result.state, ExecutorOpState::TimedOut);
    assert_eq!(
        result.computer.unwrap().execution.state,
        ComputerExecutionState::NotStarted
    );
}

#[tokio::test]
async fn revoking_capture_cancels_an_action_with_pending_feedback() {
    let mut fixture = Fixture::new(Behavior::Cancel, ExecutorOp::ALL.to_vec()).await;
    fixture
        .submit("click", click(ComputerFeedback::After))
        .await;
    while fixture.driver.calls.load(Ordering::SeqCst) == 0 {
        tokio::task::yield_now().await;
    }
    let mut config = fixture.config.clone();
    config.generation += 1;
    config.revision = "sha256:revoked".into();
    config
        .profiles
        .get_mut("desktop")
        .unwrap()
        .ops
        .retain(|op| *op != ExecutorOp::ComputerObserve);
    assert_eq!(
        fixture.executor.apply_config(Some(config)).await,
        ApplyResult::Replaced
    );
    fixture.client = connect(&fixture.executor, "test").await;
    let result = fixture.result("click").await.result.unwrap();
    assert_eq!(result.state, ExecutorOpState::Cancelled);
    assert_eq!(
        result.computer.unwrap().execution.state,
        ComputerExecutionState::Partial
    );
}
