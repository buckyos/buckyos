//! agent_tool's `remote_node` runtime against a real executor (in-process
//! streams, real workers as uid 65534). Needs root.

#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_tool::llm_bash::{BashRunRequest, BashTarget, RunBinding};
use agent_tool::runtime::executor::{ExecutorCallTool, ExecutorTarget};
use agent_tool::runtime::node::{NodeExecutorConnector, NodeIo};
use agent_tool::runtime::{RemoteNodeConfig, RuntimeConfig, RuntimeOpenCtx, RuntimeRegistry, Sandbox, CURRENT_TOOL_CALL};
use agent_tool::xllm::{LoopModel, ToolsConfig, XllmDeps};
use agent_tool::{AgentToolError, SessionRuntimeContext, ToolCtx, TypedTool};
use async_trait::async_trait;
use buckyos_api::*;
use llm_context::deps::{ToolCallCtx, ToolManager};
use node_executor::{ExecutorHost, ExecutorIdentityMode, ExecutorOptions, NodeExecutor, RbacChecker, TokenVerifier, VerifiedSession, WorkerLauncher};
use serde_json::{json, Value};

const NOBODY: u32 = 65534;
const APP: &str = "jarvis.test.buckyos.io";
const NODE_DID: &str = "did:web:ood1.test.buckyos.io";

extern "C" {
    fn geteuid() -> u32;
}

struct Verifier;
#[async_trait]
impl TokenVerifier for Verifier {
    async fn verify(&self, token: &str) -> Result<VerifiedSession, String> {
        let inst: AppInstanceId = token.parse().map_err(|_| "bad")?;
        Ok(VerifiedSession {
            subject: inst.owner_user_id().into(),
            principal_kind: TokenPrincipalKind::App,
            token_use: TokenUse::Session,
            authorization_key: format!("app:{}", inst.app_id()),
            app_instance_id: Some(inst),
            expires_at_ms: node_executor::now_ms() + 600_000,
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

/// Serves each connection with whichever executor is current.
struct InProcess {
    exec: Mutex<NodeExecutor>,
}

#[async_trait]
impl NodeExecutorConnector for InProcess {
    async fn connect(&self, node_did: &str) -> std::io::Result<Box<dyn NodeIo>> {
        assert_eq!(node_did, NODE_DID);
        let (a, b) = tokio::io::duplex(1 << 20);
        let exec = self.exec.lock().unwrap().clone();
        tokio::spawn(async move { exec.serve(b).await });
        Ok(Box::new(a))
    }
    async fn session_token(&self) -> Result<String, String> {
        Ok(format!("{APP}@devtest"))
    }
}

fn snapshot(work: &Path) -> ExecutorConfig {
    let agent = AppId::parse(APP).unwrap().app_did().to_string();
    ExecutorConfig {
        enabled: true,
        revision: "sha256:r1".into(),
        generation: 1,
        auth_valid_until_ms: node_executor::now_ms() + 30_000,
        allowed_devices: vec!["did:dev:peer".into()],
        principal_bindings: BTreeMap::from([(
            agent.clone(),
            ExecutorPrincipalBinding {
                app_instance_id: format!("{APP}@devtest").parse().unwrap(),
                agent_generation: 1,
                binding_generation: 1,
                enabled: true,
                app_installed: true,
                permission_mode: AgentPermissionMode::ReadWrite,
            },
        )]),
        profiles: BTreeMap::from([(
            "dev".into(),
            ExecutorProfile {
                run_as: Some(ExecutorRunAs { uid: NOBODY, gid: NOBODY }),
                workdir_roots: vec![work.to_string_lossy().to_string()],
                env: BTreeMap::from([("PATH".into(), "/usr/bin:/bin".into())]),
                principals: vec![agent],
                ops: ExecutorOp::ALL.to_vec(),
            },
        )]),
        limits: ExecutorLimits::default(),
    }
}

async fn executor(root: &Path, ledger: &str, work: &Path) -> NodeExecutor {
    let exec = open_executor(root, ledger, ExecutorIdentityMode::SwitchUser);
    exec.apply_config(Some(snapshot(work))).await;
    exec
}

fn open_executor(root: &Path, ledger: &str, identity_mode: ExecutorIdentityMode) -> NodeExecutor {
    let worker = if identity_mode == ExecutorIdentityMode::CurrentUser {
        PathBuf::from(env!("CARGO_BIN_EXE_node_executor_worker"))
    } else {
        root.join("node_executor_worker")
    };
    if identity_mode == ExecutorIdentityMode::SwitchUser && !worker.exists() {
        std::fs::copy(env!("CARGO_BIN_EXE_node_executor_worker"), &worker).unwrap();
        std::fs::set_permissions(&worker, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    NodeExecutor::open_with_options(ExecutorHost {
        node_id: "ood1".into(),
        node_did: NODE_DID.into(),
        store_dir: root.join(ledger),
        worker: WorkerLauncher { program: worker, args: vec![] },
        shell: node_executor::default_shell(),
        verifier: Arc::new(Verifier),
        rbac: Arc::new(AllowAll),
    }, ExecutorOptions { identity_mode, ..Default::default() })
    .unwrap()
}

fn call(id: &str, name: &str, args: Value) -> AiToolCall {
    AiToolCall {
        call_id: id.into(),
        name: name.into(),
        args: args.as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
    }
}

fn ctx() -> SessionRuntimeContext {
    SessionRuntimeContext {
        trace_id: "run1".into(),
        agent_name: "test".into(),
        behavior: "test".into(),
        tool_call_index: 0,
        wakeup_id: String::new(),
        session_id: "run1".into(),
        read_token_limit: 100_000,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remote_node_tools_run_on_the_node_and_recover_by_query() {
    if unsafe { geteuid() } != 0 {
        eprintln!("skipping: needs root");
        return;
    }
    let dir = tempfile::Builder::new().prefix("nx-rt").tempdir_in("/tmp").unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    let root = dir.path().to_path_buf();
    let work = root.join("work");
    std::fs::create_dir(&work).unwrap();
    std::os::unix::fs::chown(&work, Some(NOBODY), Some(NOBODY)).unwrap();
    let local = root.join("local");
    std::fs::create_dir(&local).unwrap();
    let run_dir: PathBuf = local.join("runs").join("run1");

    let connector = Arc::new(InProcess {
        exec: Mutex::new(executor(&root, "ledger-a", &work).await),
    });
    let deps = XllmDeps::default().with_node_executor(connector.clone());
    let config = RuntimeConfig {
        kind: Some("remote_node".into()),
        workdir: Some(work.to_string_lossy().to_string()),
        remote_node: Some(RemoteNodeConfig {
            node_did: Some(NODE_DID.into()),
            executor_id: None,
            profile_id: Some("dev".into()),
        }),
        ..Default::default()
    };
    assert!(RuntimeRegistry::from_config(&config).is_err(), "no connector, no runtime");
    let rt = RuntimeRegistry::from_config_with(&config, &deps).unwrap();
    let open = RuntimeOpenCtx::new(&local, "run1", LoopModel::FunctionCall);
    let (_, mut manager) = rt
        .open(&open, &ToolsConfig { enabled: Some(true), ..Default::default() }, &deps)
        .await
        .unwrap();
    manager.bind_run_dir("run1", Some(run_dir.clone()));
    let descriptor = rt.descriptor().clone();
    assert_eq!(descriptor.kind, "remote_node");
    assert_eq!(descriptor.target["uid"], json!(NOBODY));
    assert_eq!(descriptor.target["node_did"], json!(NODE_DID));

    let obs = manager
        .call_tool(call("c-shell", "shell", json!({"command": "id -u; echo hello > out.txt; cat out.txt"})), ToolCallCtx::noop())
        .await
        .unwrap();
    let text = format!("{obs:?}");
    assert!(text.contains("65534") && text.contains("hello"), "{text}");
    assert!(run_dir.join("runtime_operations").join("c-shell.json").exists());

    let obs = manager
        .call_tool(call("c-write", "write_file", json!({"path": "a.txt", "content": "one\ntwo\n"})), ToolCallCtx::noop())
        .await
        .unwrap();
    assert!(!matches!(obs, llm_context::observation::Observation::Error { .. }), "{obs:?}");
    use std::os::unix::fs::MetadataExt;
    assert_eq!(std::fs::metadata(work.join("a.txt")).unwrap().uid(), NOBODY);

    let obs = manager
        .call_tool(call("c-edit", "edit_file", json!({"path": "a.txt", "old_string": "two", "new_string": "TWO"})), ToolCallCtx::noop())
        .await
        .unwrap();
    assert!(format!("{obs:?}").contains("TWO"), "{obs:?}");
    let obs = manager
        .call_tool(call("c-edit2", "edit_file", json!({"path": "a.txt", "old_string": "missing", "new_string": "x"})), ToolCallCtx::noop())
        .await
        .unwrap();
    assert!(format!("{obs:?}").contains("not found"), "{obs:?}");

    let obs = manager
        .call_tool(call("c-read", "read_file", json!({"path": "a.txt"})), ToolCallCtx::noop())
        .await
        .unwrap();
    assert!(format!("{obs:?}").contains("one\\nTWO"), "{obs:?}");
    assert_eq!(std::fs::read_to_string(work.join("a.txt")).unwrap(), "one\nTWO\n");

    // Template __EXEC__ has no call id: refused before anything runs.
    let err = manager
        .exec(
            BashRunRequest {
                command: "touch should-not-exist".into(),
                cwd: work.clone(),
                timeout_ms: 5_000,
                max_output_bytes: 4096,
                env: Vec::new(),
                target: BashTarget::Local,
                call_id: None,
            },
            &ctx(),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("Capability"), "{err}");
    assert!(!work.join("should-not-exist").exists());

    // A crashed runner only queries what its locator names.
    let run = agent_tool::llm_bash::RunBinding {
        run_id: "run1".into(),
        run_dir: Some(run_dir.clone()),
    };
    let inflight = |id: &str| call(id, "shell", json!({"command": "x"}));
    let text = rt.describe_interrupted(&run, &inflight("c-shell")).await;
    assert!(text.contains("Succeeded") && text.contains("hello"), "{text}");
    let text = rt.describe_interrupted(&run, &inflight("never-sent")).await;
    assert!(text.contains("did not run"), "{text}");

    // A command outliving wait_ms becomes a task; a fresh runner (new
    // process) learns its state from the locator and the node.
    let obs = manager
        .call_tool(call("c-long", "shell", json!({"command": "sleep 2; echo late", "wait_ms": 300})), ToolCallCtx::noop())
        .await
        .unwrap();
    assert!(format!("{obs:?}").contains("local:shell:c-long"), "{obs:?}");
    let rt2 = RuntimeRegistry::from_config_with(&config, &deps).unwrap();
    let open2 = RuntimeOpenCtx::new(&local, "run1", LoopModel::FunctionCall);
    let (_, mut manager2) = rt2
        .open(&open2, &ToolsConfig { enabled: Some(true), ..Default::default() }, &deps)
        .await
        .unwrap();
    manager2.bind_run_dir("run1", Some(run_dir.clone()));
    let resolver = manager2.resolver();
    let mut finished = None;
    for _ in 0..40 {
        match resolver.state("local:shell:c-long").await {
            agent_tool::TaskState::Finished(r) => {
                finished = Some(r);
                break;
            }
            agent_tool::TaskState::Running { .. } => {}
            other => panic!("unexpected {other:?}"),
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    let finished = finished.expect("task finished");
    assert!(finished.success && finished.output.contains("late"), "{finished:?}");

    // The ledger is replaced: old calls are not resumed under the new store.
    let old = connector.exec.lock().unwrap().clone();
    old.apply_config(None).await;
    *connector.exec.lock().unwrap() = executor(&root, "ledger-b", &work).await;
    let text = rt.describe_interrupted(&run, &inflight("c-shell")).await;
    assert!(text.contains("reset"), "{text}");
    let obs = manager
        .call_tool(call("c-after", "shell", json!({"command": "echo after"})), ToolCallCtx::noop())
        .await
        .unwrap();
    assert!(format!("{obs:?}").contains("StoreMismatch") || format!("{obs:?}").contains("ledger changed"), "{obs:?}");
}

/// A node with every execution slot taken answers `Busy` without recording
/// anything: the next operation waits for a slot instead of failing (three
/// sessions binding at once on a two-slot node used to fail in lockstep).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_operation_waits_for_a_free_execution_slot() {
    if unsafe { geteuid() } != 0 {
        eprintln!("skipping: needs root");
        return;
    }
    let dir = tempfile::Builder::new().prefix("nx-busy").tempdir_in("/tmp").unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    let root = dir.path().to_path_buf();
    let work = root.join("work");
    std::fs::create_dir(&work).unwrap();
    std::os::unix::fs::chown(&work, Some(NOBODY), Some(NOBODY)).unwrap();
    let local = root.join("local");
    std::fs::create_dir(&local).unwrap();

    let exec = executor(&root, "ledger", &work).await;
    exec.apply_config(Some(ExecutorConfig {
        revision: "sha256:r2".into(),
        generation: 2,
        limits: ExecutorLimits { max_concurrency: 1, ..Default::default() },
        ..snapshot(&work)
    }))
    .await;
    let deps = XllmDeps::default().with_node_executor(Arc::new(InProcess { exec: Mutex::new(exec) }));
    let config = RuntimeConfig {
        kind: Some("remote_node".into()),
        workdir: Some(work.to_string_lossy().to_string()),
        remote_node: Some(RemoteNodeConfig { node_did: Some(NODE_DID.into()), executor_id: None, profile_id: Some("dev".into()) }),
        ..Default::default()
    };
    let rt = RuntimeRegistry::from_config_with(&config, &deps).unwrap();
    let open = RuntimeOpenCtx::new(&local, "run1", LoopModel::FunctionCall);
    let (_, mut manager) = rt.open(&open, &ToolsConfig { enabled: Some(true), ..Default::default() }, &deps).await.unwrap();
    manager.bind_run_dir("run1", Some(local.join("runs").join("run1")));

    let (slow, write) = tokio::join!(
        manager.call_tool(call("c-sleep", "shell", json!({"command": "sleep 2; echo slept"})), ToolCallCtx::noop()),
        async {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            manager.call_tool(call("c-write", "write_file", json!({"path": "b.txt", "content": "after"})), ToolCallCtx::noop()).await
        },
    );
    assert!(format!("{:?}", slow.unwrap()).contains("slept"));
    let write = write.unwrap();
    assert!(!matches!(write, llm_context::observation::Observation::Error { .. }), "{write:?}");
    assert_eq!(std::fs::read_to_string(work.join("b.txt")).unwrap(), "after");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remote_artifacts_download_in_ranges_without_truncation_or_workspace_escape() {
    if unsafe { geteuid() } != 0 {
        eprintln!("skipping: needs root");
        return;
    }
    let dir = tempfile::Builder::new().prefix("nx-artifacts").tempdir_in("/tmp").unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    let root = dir.path();
    let work = root.join("work");
    let session = work.join("session");
    std::fs::create_dir_all(&session).unwrap();
    let source = session.join("video.mp4");
    let payload: Vec<u8> = (0..3 * 1024 * 1024 + 123).map(|i| (i % 251) as u8).collect();
    std::fs::write(&source, &payload).unwrap();
    std::fs::write(session.join("empty"), []).unwrap();
    std::fs::write(work.join("outside.mp4"), b"outside this session").unwrap();
    std::os::unix::fs::symlink(work.join("outside.mp4"), session.join("escape.mp4")).unwrap();
    let connector = Arc::new(InProcess { exec: Mutex::new(executor(root, "ledger", &work).await) });
    let target = agent_tool::runtime::node::RemoteNodeTarget::open(
        connector, NODE_DID, "dev", "host", root.join("ops"),
    ).await.unwrap();
    let output = root.join("download.mp4");
    let file = target.download_file(
        session.to_str().unwrap(), source.to_str().unwrap(), &output,
    ).await.unwrap();
    assert_eq!(file.size, payload.len() as u64);
    assert_eq!(file.hash, executor_content_hash(&payload));
    assert_eq!(std::fs::read(output).unwrap(), payload);
    let empty = root.join("empty");
    let file = target.download_file(
        session.to_str().unwrap(), session.join("empty").to_str().unwrap(), &empty,
    ).await.unwrap();
    assert_eq!(file.size, 0);
    assert_eq!(file.hash, executor_content_hash(&[]));
    assert_eq!(std::fs::metadata(empty).unwrap().len(), 0);
    for name in ["escape.mp4", "missing.mp4", "."] {
        let output = root.join("rejected");
        assert!(target.download_file(
            session.to_str().unwrap(), session.join(name).to_str().unwrap(), &output,
        ).await.is_err(), "{name}");
        assert!(!output.exists(), "{name}");
    }
}

/// What a copy between runtimes does with the primitives (TODO §4): stream
/// ranges into a temporary file guarded by its size, verify the whole hash,
/// commit by rename.
async fn copy_between(
    src: &dyn agent_tool::runtime::files::RuntimeFiles,
    from: &str,
    dst: &dyn agent_tool::runtime::files::RuntimeFiles,
    to: &str,
) -> String {
    use agent_tool::runtime::files::{WholeWriteMode, WriteChunk};
    let chunk = src.limits().max_chunk_bytes.min(dst.limits().max_chunk_bytes);
    let source = src.stat(from, true).await.unwrap();
    let part = format!("{to}.part");
    let mut offset = 0;
    loop {
        let range = src.read_range(from, offset, chunk).await.unwrap();
        assert_eq!(range.file_size, source.size);
        let mode = if offset == 0 { WholeWriteMode::CreateNew } else { WholeWriteMode::Append };
        let written = dst
            .write_chunk(&part, WriteChunk { mode, expected_size: (offset > 0).then_some(offset), expected_hash: None, data: &range.data })
            .await
            .unwrap();
        offset += range.data.len() as u64;
        assert_eq!(written.size, offset);
        if offset >= source.size {
            break;
        }
    }
    let landed = dst.stat(&part, true).await.unwrap();
    assert_eq!(landed.hash, source.hash);
    dst.rename(&part, to, false).await.unwrap();
    landed.hash.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn runtime_files_copy_both_ways_between_native_and_remote_node() {
    use agent_tool::runtime::files::{LocalFileBackend, PathType, RuntimeFiles, WholeWriteMode, WriteChunk};
    let dir = tempfile::Builder::new().prefix("nx-copy").tempdir().unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    let root = dir.path();
    let work = root.join("work");
    std::fs::create_dir(&work).unwrap();
    let switching = unsafe { geteuid() } == 0;
    let mut granted = snapshot(&work);
    let mode = if switching {
        std::os::unix::fs::chown(&work, Some(NOBODY), Some(NOBODY)).unwrap();
        ExecutorIdentityMode::SwitchUser
    } else {
        granted.profiles.get_mut("dev").unwrap().run_as = None;
        ExecutorIdentityMode::CurrentUser
    };
    let source_node = open_executor(root, "ledger", mode);
    source_node.apply_config(Some(granted.clone())).await;
    keep_authorized(&source_node, granted);
    let local = root.join("local 本地");
    std::fs::create_dir(&local).unwrap();
    let connector = Arc::new(InProcess { exec: Mutex::new(source_node) });
    let node = agent_tool::runtime::node::RemoteNodeTarget::open(connector, NODE_DID, "dev", "host", root.join("ops"))
        .await
        .unwrap();
    let native = LocalFileBackend;
    assert_eq!(node.limits().max_chunk_bytes, ExecutorLimits::default().max_file_bytes);
    assert!(node.limits().max_chunk_bytes < native.limits().max_chunk_bytes);

    let payload: Vec<u8> = (0..2 * 1024 * 1024 + 4321).map(|i| (i % 251) as u8).collect();
    let source = local.join("素材 a.bin");
    std::fs::write(&source, &payload).unwrap();
    let remote = work.join("in").join("素材 a.bin");
    let s = |p: &Path| p.to_string_lossy().to_string();
    let hash = copy_between(&native, &s(&source), &node, &s(&remote)).await;
    assert_eq!(hash, executor_content_hash(&payload));
    assert_eq!(std::fs::read(&remote).unwrap(), payload);
    assert_eq!(node.stat(&format!("{}.part", s(&remote)), false).await.unwrap().path_type, PathType::Missing);

    let (dst_dir, dst_work, receiver, granted) = own_executor(ExecutorLimits {
        max_file_bytes: 256 * 1024,
        ..Default::default()
    }).await;
    keep_authorized(&receiver, granted);
    let dst_connector = Arc::new(InProcess { exec: Mutex::new(receiver) });
    let dst = agent_tool::runtime::node::RemoteNodeTarget::open(
        dst_connector, NODE_DID, "dev", "receiver", dst_dir.path().join("ops"),
    ).await.unwrap();
    assert_ne!(node.store_id(), dst.store_id());
    assert!(dst.limits().max_chunk_bytes < node.limits().max_chunk_bytes);
    let received = dst_work.join("received.bin");
    assert_eq!(copy_between(&node, &s(&remote), &dst, &s(&received)).await, hash);
    assert_eq!(dst.stat(&s(&received), true).await.unwrap().hash, Some(hash.clone()));
    assert_eq!(std::fs::read(&received).unwrap(), payload);

    let back = local.join("back.bin");
    assert_eq!(copy_between(&node, &s(&remote), &native, &s(&back)).await, hash);
    assert_eq!(std::fs::read(&back).unwrap(), payload);
    let empty = local.join("empty");
    std::fs::write(&empty, []).unwrap();
    copy_between(&native, &s(&empty), &node, &s(&work.join("empty"))).await;
    assert_eq!(std::fs::metadata(work.join("empty")).unwrap().len(), 0);

    for (files, base) in [(&native as &dyn RuntimeFiles, &local), (&node, &work)] {
        let (a, b) = (base.join("x"), base.join("y"));
        let write = |path: String, mode, expected_size| async move {
            files.write_chunk(&path, WriteChunk { mode, expected_size, expected_hash: None, data: b"data" }).await
        };
        write(s(&a), WholeWriteMode::CreateNew, None).await.unwrap();
        write(s(&b), WholeWriteMode::Replace, None).await.unwrap();
        assert_eq!(write(s(&a), WholeWriteMode::CreateNew, None).await.unwrap_err().code, ExecutorErrorCode::Conflict);
        assert_eq!(write(s(&a), WholeWriteMode::Append, Some(3)).await.unwrap_err().code, ExecutorErrorCode::Conflict);
        assert_eq!(files.rename(&s(&a), &s(&b), false).await.unwrap_err().code, ExecutorErrorCode::Conflict);
        files.rename(&s(&a), &s(&b), true).await.unwrap();
        assert_eq!(files.rename(&s(&a), &s(&b), true).await.unwrap_err().code, ExecutorErrorCode::NotFound);
        assert!(files.remove(&s(&b)).await.unwrap());
        assert!(!files.remove(&s(&b)).await.unwrap());
        let too_big = files.limits().max_chunk_bytes + 1;
        assert_eq!(files.read_range(&s(&back), 0, too_big).await.unwrap_err().code, ExecutorErrorCode::InvalidArgument);
    }
    assert_eq!(node.remove(&s(&back)).await.unwrap_err().code, ExecutorErrorCode::Forbidden);
    assert!(back.exists());
}

/// A node as a session-runtime of an agent (primary-runtime TODO §4–§6):
/// its check learns the platform and finds the standard tools missing, a
/// session copies files to it and back through libopendan's transfer, and
/// the session's context lands in its working directory there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_node_session_runtime_is_checked_copied_to_and_given_its_context() {
    use libopendan::protocol::*;
    use libopendan::state::AgentStateClient;
    use libopendan::transfer::{copy, CopyRequest, TransferState};
    if unsafe { geteuid() } != 0 {
        eprintln!("skipping: needs root");
        return;
    }
    let dir = tempfile::Builder::new().prefix("nx-sr").tempdir_in("/tmp").unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    let root = dir.path();
    let work = root.join("work");
    std::fs::create_dir(&work).unwrap();
    std::os::unix::fs::chown(&work, Some(NOBODY), Some(NOBODY)).unwrap();
    let connector = Arc::new(InProcess { exec: Mutex::new(executor(root, "ledger", &work).await) });
    libopendan::runtime::set_node_connector(connector);
    let agent_did = AppId::parse(APP).unwrap().app_did().to_string();
    let agent_root = root.join("agent root");
    let agent = libopendan::FsAgentStateClient::open(&agent_root, &agent_did, None, None).unwrap();
    agent
        .runtimes()
        .register(
            &RuntimeRegister {
                runtime_id: "lab".into(),
                connector: RuntimeConnector::NodeExecutor { node_did: Some(NODE_DID.into()), executor_id: None, profile_id: "dev".into() },
                name: "Lab".into(),
                desc: String::new(),
                enabled: true,
                default: false,
                grant: RuntimeGrant { roots: vec![work.clone()], ..Default::default() },
            },
            "owner",
        )
        .await
        .unwrap();
    let lab = agent.runtimes().check("lab").await.unwrap();
    assert_eq!(lab.availability, RuntimeAvailability::Available);
    assert_eq!(lab.grant.roots, vec![work.clone()]);
    assert!(lab.grant.ops.contains(&ExecutorOp::Exec) && !lab.grant.read_only());
    assert_eq!(lab.caps.platform.os, std::env::consts::OS.replace("darwin", "macos"));
    // A diagnostic of commands answers and keeps nothing.
    let tools = agent.runtimes().check_commands("lab", &["sh".into(), "no-such-command-xyz".into()], false).await.unwrap();
    assert!(tools.error.is_none(), "{tools:?}");
    assert_eq!((tools.present, tools.missing), (vec!["sh".to_string()], vec!["no-such-command-xyz".to_string()]));
    assert_eq!(agent.runtimes().lookup("lab").await.unwrap().unwrap().caps, lab.caps);
    // Agent-level execution on the runtime, outside any session (R-U3).
    let op = libopendan::runtime::runtime_exec(&agent, "lab", "printf lab-%s ok", Some(&work.to_string_lossy()), 10_000, Some("test")).await.unwrap();
    assert_eq!((op.exit_code, op.stdout.trim()), (0, "lab-ok"), "{op:?}");
    assert!(libopendan::runtime::runtime_op(&agent, &op.op_id).unwrap().is_some());
    let outside = libopendan::runtime::runtime_exec(&agent, "lab", "true", Some("/"), 10_000, None).await.unwrap_err();
    assert!(outside.to_string().contains("outside the roots"), "{outside}");

    let channels = libopendan::channel::KmsgChannels::dir(root.join("kmsg")).unwrap();
    let mut spec = libopendan::SessionTemplate::load("work", None).unwrap().spec("move material");
    spec.input_channel = Some(libopendan::InputChannel::None);
    let app_dir = root.join("sessions");
    std::fs::create_dir_all(&app_dir).unwrap();
    let sd = libopendan::create_session(&app_dir, spec, &agent, "app:test@devtest", &channels).await.unwrap();
    let payload: Vec<u8> = (0..3 * 1024 * 1024 + 17).map(|i| (i % 249) as u8).collect();
    std::fs::write(sd.path().join("素材 a.bin"), &payload).unwrap();
    let remote = work.join("in").join("素材 a.bin");
    let s = |p: &Path| p.to_string_lossy().to_string();
    let req = |from: String, to: String, replace: bool| CopyRequest {
        from: from.parse().unwrap(),
        to: to.parse().unwrap(),
        replace,
        call_id: None,
    };
    let there = copy(&agent, &sd, &req("session:素材 a.bin".into(), format!("lab:{}", s(&remote)), false)).await.unwrap();
    assert_eq!(there.state, TransferState::Committed, "{there:?}");
    assert_eq!(there.hash.as_deref(), Some(executor_content_hash(&payload).as_str()));
    assert_eq!(std::fs::read(&remote).unwrap(), payload);
    let back = copy(&agent, &sd, &req(format!("lab:{}", s(&remote)), "session:back/".into(), false)).await.unwrap();
    assert_eq!(back.state, TransferState::Committed, "{back:?}");
    assert_eq!(std::fs::read(sd.path().join("back").join("素材 a.bin")).unwrap(), payload);
    std::fs::write(sd.path().join("small.txt"), "v2").unwrap();
    let refused = copy(&agent, &sd, &req("session:small.txt".into(), format!("lab:{}", s(&remote)), false)).await.unwrap();
    assert_eq!((refused.state, refused.step.as_deref()), (TransferState::Failed, Some("commit")));
    assert_eq!(std::fs::read(&remote).unwrap(), payload, "the target is unchanged");
    assert!(!std::fs::read_dir(work.join("in")).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().ends_with(".part")));
    let replaced = copy(&agent, &sd, &req("session:small.txt".into(), format!("lab:{}", s(&remote)), true)).await.unwrap();
    assert_eq!(replaced.state, TransferState::Committed);
    assert_eq!(std::fs::read_to_string(&remote).unwrap(), "v2");
    let outside = copy(&agent, &sd, &req("session:small.txt".into(), "lab:/etc/x".into(), false)).await.unwrap();
    assert_eq!(outside.state, TransferState::Failed);
    assert!(outside.error.as_deref().unwrap().contains("Forbidden"), "{outside:?}");

    // The context a helper there finds.
    let key = libopendan::session_context::TokenKey::load_or_create(&agent_root).unwrap();
    let workdir = s(&work.join(".opendan").join(&agent.agent_id()).join("sessions").join(sd.sid()));
    let cfg = sd.config().unwrap();
    let (ctx, token) = libopendan::session_context::new_context(&key, agent.agent_id(), &cfg, &workdir, "http://gw/kapi/x".into());
    let target = libopendan::runtime::open_node_target(&lab, &root.join("ops")).await.unwrap();
    libopendan::session_context::write_context(&*target, &ctx, &token).await.unwrap();
    let (path, found) = libopendan::session_context::discover(None, Path::new(&workdir)).unwrap();
    assert_eq!(found, ctx);
    let on_disk = std::fs::read_to_string(libopendan::session_context::token_path(&path, &found)).unwrap();
    assert_eq!(key.verify(agent.agent_id(), &on_disk, libopendan::now_ms()).unwrap().session_id, sd.sid());
}

/// The executor behind a network that can be cut, and that can lose the
/// answer to a submission.
#[derive(Clone)]
struct WeakNetwork {
    exec: NodeExecutor,
    down: Arc<tokio::sync::watch::Sender<bool>>,
    lose_next_accepted: Arc<AtomicBool>,
    accepted: Arc<AtomicUsize>,
    /// The operations that wrote to a file.
    writes: Arc<Mutex<BTreeSet<String>>>,
    /// Cut once this many of them were accepted, losing the last answer.
    cut_at_write: Arc<AtomicUsize>,
    target: Option<ExecutorTarget>,
}

impl WeakNetwork {
    fn new(exec: &NodeExecutor) -> Self {
        Self {
            exec: exec.clone(),
            down: Arc::new(tokio::sync::watch::channel(false).0),
            lose_next_accepted: Default::default(),
            accepted: Default::default(),
            writes: Default::default(),
            cut_at_write: Arc::new(AtomicUsize::new(usize::MAX)),
            target: None,
        }
    }

    fn loses(&self, message: &Value) -> bool {
        if message["type"] != "accepted" {
            return false;
        }
        self.accepted.fetch_add(1, Ordering::SeqCst);
        if message["op"]["kind"] == "write" {
            let mut writes = self.writes.lock().unwrap();
            writes.insert(message["op"]["op_id"].as_str().unwrap().to_string());
            if writes.len() >= self.cut_at_write.load(Ordering::SeqCst) {
                self.cut_at_write.store(usize::MAX, Ordering::SeqCst);
                self.down.send_replace(true);
                return true;
            }
        }
        self.lose_next_accepted.swap(false, Ordering::SeqCst)
    }
}

#[async_trait]
impl NodeExecutorConnector for WeakNetwork {
    async fn connect(&self, _: &str) -> std::io::Result<Box<dyn NodeIo>> {
        let mut down = self.down.subscribe();
        if *down.borrow() {
            return Err(std::io::Error::other("network is down"));
        }
        let (near, far) = tokio::io::duplex(1 << 20);
        let (server, served) = tokio::io::duplex(1 << 20);
        let network = self.clone();
        tokio::spawn(async move { network.exec.clone().serve(served).await });
        let network = self.clone();
        tokio::spawn(async move {
            let (mut far_read, mut far_write) = tokio::io::split(far);
            let (mut server_read, mut server_write) = tokio::io::split(server);
            let answers = async {
                while let Ok(Some(frame)) = read_executor_frame(&mut server_read).await {
                    let bytes = match frame {
                        ExecutorFrame::Control(bytes) => {
                            let message: Value = serde_json::from_slice(&bytes).unwrap();
                            if network.loses(&message) {
                                return;
                            }
                            encode_executor_control(&message).unwrap()
                        }
                        ExecutorFrame::Data(frame) => encode_executor_data(&frame).unwrap(),
                    };
                    if tokio::io::AsyncWriteExt::write_all(&mut far_write, &bytes).await.is_err() {
                        return;
                    }
                }
            };
            tokio::select! {
                _ = answers => {}
                _ = tokio::io::copy(&mut far_read, &mut server_write) => {}
                _ = down.wait_for(|down| *down) => {}
            }
        });
        Ok(Box::new(near))
    }
    async fn session_token(&self) -> Result<String, String> {
        Ok(format!("{APP}@devtest"))
    }
    fn executor_target(&self) -> Option<ExecutorTarget> {
        self.target.clone()
    }
}

/// An executor that runs as the current user, and its work directory.
async fn own_executor(limits: ExecutorLimits) -> (tempfile::TempDir, PathBuf, NodeExecutor, ExecutorConfig) {
    let dir = tempfile::Builder::new().prefix("nx-weak").tempdir().unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    let work = dir.path().join("work");
    std::fs::create_dir(&work).unwrap();
    let mut granted = ExecutorConfig { limits, ..snapshot(&work) };
    granted.profiles.get_mut("dev").unwrap().run_as = None;
    let exec = open_executor(dir.path(), "ledger", ExecutorIdentityMode::CurrentUser);
    exec.apply_config(Some(granted.clone())).await;
    (dir, work, exec, granted)
}

/// What the scheduler does for as long as an authorization stands.
fn keep_authorized(exec: &NodeExecutor, granted: ExecutorConfig) {
    let exec = exec.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
            exec.apply_config(Some(ExecutorConfig { auth_valid_until_ms: node_executor::now_ms() + 30_000, ..granted.clone() })).await;
        }
    });
}

/// `executor_call` of one run of a Session that keeps its records in `records`.
struct Turn {
    tool: ExecutorCallTool,
    target: ExecutorTarget,
}

impl Turn {
    fn new(network: &WeakNetwork, run: &str, run_dir: &Path, records: &Path) -> Self {
        let target = ExecutorTarget {
            executor_id: "laptop".into(),
            generation: 0,
            profile_id: "dev".into(),
            store_id: network.exec.store_id(),
        };
        let network = network.clone();
        Self {
            tool: ExecutorCallTool {
                connect: Arc::new(move |target| Ok(Arc::new(WeakNetwork { target: Some(target), ..network.clone() }))),
                run: Arc::new(Mutex::new(Some(RunBinding { run_id: run.into(), run_dir: Some(run_dir.to_path_buf()) }))),
                records: Some(records.to_path_buf()),
            },
            target,
        }
    }

    async fn call(&self, call_id: &str, action: Value) -> Result<Value, AgentToolError> {
        let args = serde_json::from_value(json!({"target": self.target, "action": action})).unwrap();
        CURRENT_TOOL_CALL.scope(call_id.into(), self.tool.execute(&ToolCtx::new(&ctx()), args)).await
    }
}

/// A group of commands is handed over once and looked up in a later turn,
/// whatever the network did in between.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_group_of_commands_is_handed_over_and_looked_up_in_a_later_turn() {
    let (dir, work, exec, _) = own_executor(ExecutorLimits::default()).await;
    let network = WeakNetwork::new(&exec);
    let records = dir.path().join("session");
    let first = Turn::new(&network, "run1", &dir.path().join("run1"), &records);
    let exec_of = |cmd: Value| json!({"operation": "exec", "cmd": cmd, "cwd": work, "timeout_ms": 60_000});
    let commands: Vec<String> = (0..5).map(|i| format!("sleep 2; echo ran >> {i}.txt; echo out {i}; exit {i}")).collect();
    let sent = first.call("call_1", exec_of(json!(commands))).await.unwrap();
    assert_eq!((sent["operations"].as_array().unwrap().len(), &sent["all_ended"]), (5, &json!(false)), "{sent}");
    let id = sent["operation_call_id"].as_str().unwrap().to_string();

    network.down.send_replace(true);
    let error = first.call("call_2", json!({"operation": "query", "operation_call_id": id})).await.unwrap_err();
    assert!(error.to_string().contains("keeps running"), "{error}");
    tokio::time::sleep(std::time::Duration::from_millis(2_500)).await;
    network.down.send_replace(false);

    let later = Turn::new(&network, "run2", &dir.path().join("run2"), &records);
    let all = later.call("call_1", json!({"operation": "query", "operation_call_id": id, "wait_ms": 10_000})).await.unwrap();
    assert_eq!(all["all_ended"], true, "{all}");
    for (i, op) in all["operations"].as_array().unwrap().iter().enumerate() {
        assert_eq!((&op["index"], &op["status"]["result"]["exit_code"]), (&json!(i + 1), &json!(i)), "{op}");
        assert_eq!(std::fs::read_to_string(work.join(format!("{i}.txt"))).unwrap(), "ran\n");
    }
    let one = later.call("call_2", json!({"operation": "query", "operation_call_id": id, "index": 4, "channel": "stdout"})).await.unwrap();
    assert_eq!(one["operations"][0]["content"]["text"], "out 3\n", "{one}");
    let error = later.call("call_3", json!({"operation": "query", "operation_call_id": id, "channel": "stdout"})).await.unwrap_err();
    assert!(error.to_string().contains("index"), "{error}");

    let single = later.call("call_1", exec_of(json!("sleep 60"))).await.unwrap();
    let other = single["operation_call_id"].as_str().unwrap();
    assert_ne!(other, id);
    assert_eq!(later.call("call_1", exec_of(json!("sleep 60"))).await.unwrap()["operations"].as_array().unwrap().len(), 1);
    later.call("call_4", json!({"operation": "cancel", "operation_call_id": other})).await.unwrap();
    let stopped = later.call("call_5", json!({"operation": "query", "operation_call_id": other, "wait_ms": 10_000})).await.unwrap();
    assert_eq!((&stopped["all_ended"], &stopped["operations"][0]["status"]["state"]), (&json!(true), &json!("cancelled")), "{stopped}");
    let error = later.call("call_6", exec_of(json!(vec!["true"; 9]))).await.unwrap_err();
    assert!(error.to_string().contains("1 to 8"), "{error}");
}

/// Past the executor's concurrency the rest of a group is not delivered,
/// and says so; what was delivered goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "offers what is refused for a minute, twice"]
async fn a_group_past_the_concurrency_limit_says_what_was_not_delivered() {
    let (dir, work, exec, granted) = own_executor(ExecutorLimits { max_concurrency: 1, ..Default::default() }).await;
    keep_authorized(&exec, granted);
    let network = WeakNetwork::new(&exec);
    let turn = Turn::new(&network, "run1", dir.path(), dir.path());
    let sent = turn
        .call("call_1", json!({"operation": "exec", "cmd": ["sleep 90", "echo ran > second.txt"], "cwd": work, "timeout_ms": 100_000}))
        .await
        .unwrap();
    assert!(sent["operations"][0]["status"]["accepted_at_ms"].is_u64(), "{sent}");
    assert_eq!(sent["operations"][1]["delivery"], "not_delivered", "{sent}");
    let id = sent["operation_call_id"].clone();
    let all = turn.call("call_2", json!({"operation": "query", "operation_call_id": id})).await.unwrap();
    assert_eq!((&all["operations"][1]["delivery"], &all["all_ended"]), (&json!("not_delivered"), &json!(false)), "{all}");
    turn.call("call_3", json!({"operation": "cancel", "operation_call_id": id, "index": 1})).await.unwrap();

    network.down.send_replace(true);
    let error = turn.call("call_4", json!({"operation": "exec", "cmd": "echo ran > second.txt", "cwd": work, "timeout_ms": 1_000})).await.unwrap_err();
    assert!(error.to_string().contains("nothing was delivered"), "{error}");
    assert!(!work.join("second.txt").exists());
}

/// A Session whose agent reaches the executor as runtime `lab`.
async fn lab_session(root: &Path, work: &Path, network: WeakNetwork) -> (libopendan::FsAgentStateClient, libopendan::SessionDir) {
    use libopendan::protocol::*;
    use libopendan::state::AgentStateClient;
    libopendan::runtime::set_node_connector(Arc::new(network));
    let agent_did = AppId::parse(APP).unwrap().app_did().to_string();
    let agent = libopendan::FsAgentStateClient::open(&root.join("agent"), &agent_did, None, None).unwrap();
    let lab = RuntimeRegister {
        runtime_id: "lab".into(),
        connector: RuntimeConnector::NodeExecutor { node_did: Some(NODE_DID.into()), executor_id: None, profile_id: "dev".into() },
        name: "Lab".into(),
        desc: String::new(),
        enabled: true,
        default: false,
        grant: RuntimeGrant { roots: vec![work.to_path_buf()], ..Default::default() },
    };
    agent.runtimes().register(&lab, "owner").await.unwrap();
    assert_eq!(agent.runtimes().check("lab").await.unwrap().availability, RuntimeAvailability::Available);
    let channels = libopendan::channel::KmsgChannels::dir(root.join("kmsg")).unwrap();
    let mut spec = libopendan::SessionTemplate::load("work", None).unwrap().spec("move material");
    spec.input_channel = Some(libopendan::InputChannel::None);
    let sessions = root.join("sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    let sd = libopendan::create_session(&sessions, spec, &agent, "app:test@devtest", &channels).await.unwrap();
    (agent, sd)
}

fn parts_in(dir: &Path) -> usize {
    std::fs::read_dir(dir).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().ends_with(".part")).count()
}

/// A copy that stopped halfway is taken up where the target's temporary
/// file ends, and never puts two versions of the source together.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stopped_copy_goes_on_from_what_already_arrived() {
    use libopendan::transfer::{copy, list, request_cancel, CopyRequest, TransferState};
    const MIB: usize = 1024 * 1024;
    let (dir, work, exec, granted) = own_executor(ExecutorLimits::default()).await;
    keep_authorized(&exec, granted);
    let network = WeakNetwork::new(&exec);
    let (agent, sd) = lab_session(dir.path(), &work, network.clone()).await;
    let (source, target) = (sd.path().join("a.bin"), work.join("a.bin"));
    let payload = |seed: usize| -> Vec<u8> { (0..8 * MIB).map(|i| ((i / 7 + seed) % 251) as u8).collect() };
    let req = |call: &str| CopyRequest {
        from: "session:a.bin".parse().unwrap(),
        to: format!("lab:{}", target.display()).parse().unwrap(),
        replace: true,
        call_id: Some(call.into()),
    };
    // The process of the copy ends right after its fourth piece was written.
    let stopped_at_four = |call: &'static str| {
        let (network, agent, sd, req) = (&network, &agent, &sd, req(call));
        async move {
            let before = network.writes.lock().unwrap().len();
            network.cut_at_write.store(before + 4, Ordering::SeqCst);
            let mut down = network.down.subscribe();
            tokio::select! {
                done = copy(agent, sd, &req) => panic!("{done:?}"),
                _ = down.wait_for(|down| *down) => {}
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            network.down.send_replace(false);
            before
        }
    };

    std::fs::write(&source, payload(0)).unwrap();
    let before = stopped_at_four("c1").await;
    assert_eq!((list(&sd).unwrap()[0].state, parts_in(&work)), (TransferState::Transferring, 1));
    let done = copy(&agent, &sd, &req("c2")).await.unwrap();
    assert_eq!((done.state, network.writes.lock().unwrap().len() - before), (TransferState::Committed, 8), "{done:?}");
    assert_eq!(std::fs::read(&target).unwrap(), payload(0));
    assert_eq!((list(&sd).unwrap().len(), parts_in(&work)), (1, 0));
    assert_eq!(copy(&agent, &sd, &req("c2")).await.unwrap(), done, "the same call again is checked, not redone");

    // The source changes in between, keeping its size.
    let before = stopped_at_four("c3").await;
    std::fs::write(&source, payload(1)).unwrap();
    let done = copy(&agent, &sd, &req("c4")).await.unwrap();
    assert_eq!((done.state, network.writes.lock().unwrap().len() - before), (TransferState::Committed, 16), "{done:?}");
    assert_eq!(std::fs::read(&target).unwrap(), payload(1));

    // It changes its size.
    let before = stopped_at_four("c5").await;
    std::fs::write(&source, &payload(2)[..6 * MIB]).unwrap();
    let done = copy(&agent, &sd, &req("c6")).await.unwrap();
    assert_eq!((done.state, network.writes.lock().unwrap().len() - before), (TransferState::Committed, 10), "{done:?}");
    assert_eq!(std::fs::read(&target).unwrap(), &payload(2)[..6 * MIB]);

    stopped_at_four("c7").await;
    assert_eq!(parts_in(&work), 1);
    let left = list(&sd).unwrap().into_iter().find(|r| r.state != TransferState::Committed).unwrap();
    let dropped = request_cancel(&agent, &sd, &left.transfer_id).await.unwrap();
    assert_eq!((dropped.state, parts_in(&work)), (TransferState::Cancelled, 0));
}

/// 200 MB through two outages: each ends a copy with how much is kept, and
/// the same copy again goes on from there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "each outage takes the minute a write is offered again"]
async fn a_large_copy_gets_through_two_outages() {
    use libopendan::transfer::{copy, CopyRequest, TransferState};
    const MIB: usize = 1024 * 1024;
    let (dir, work, exec, granted) = own_executor(ExecutorLimits::default()).await;
    keep_authorized(&exec, granted);
    let network = WeakNetwork::new(&exec);
    let (agent, sd) = lab_session(dir.path(), &work, network.clone()).await;
    let payload: Vec<u8> = (0..200 * MIB).map(|i| (i / 13 % 251) as u8).collect();
    std::fs::write(sd.path().join("big.bin"), &payload).unwrap();
    let req = CopyRequest {
        from: "session:big.bin".parse().unwrap(),
        to: format!("lab:{}", work.join("big.bin").display()).parse().unwrap(),
        replace: false,
        call_id: None,
    };
    for cut_at in [70, 140] {
        network.cut_at_write.store(cut_at, Ordering::SeqCst);
        let failed = copy(&agent, &sd, &req).await.unwrap();
        let error = failed.error.clone().unwrap_or_default();
        assert_eq!(failed.state, TransferState::Failed, "{failed:?}");
        assert!(error.contains("are kept: run the same copy again"), "{error}");
        network.down.send_replace(false);
    }
    let started = std::time::Instant::now();
    let done = copy(&agent, &sd, &req).await.unwrap();
    eprintln!("the last {} pieces took {:?}", 200 - 140, started.elapsed());
    assert_eq!(done.state, TransferState::Committed, "{done:?}");
    assert_eq!(done.hash.as_deref(), Some(executor_content_hash(&payload).as_str()));
    assert!(std::fs::read(work.join("big.bin")).unwrap() == payload);
    assert_eq!(network.writes.lock().unwrap().len(), 200);
}

/// What the Agent side makes of an executor it loses sight of: nothing is
/// run twice, nothing running is given up, and every end is the real one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn commands_are_followed_through_an_outage() {
    use agent_tool::TaskState;
    use std::time::Duration;

    let (dir, work, exec, mut granted) = own_executor(ExecutorLimits::default()).await;
    let root = dir.path().to_path_buf();
    let (local, run_dir) = (root.join("local"), root.join("local/runs/run1"));
    std::fs::create_dir(&local).unwrap();
    let network = Arc::new(WeakNetwork::new(&exec));
    let deps = XllmDeps::default().with_node_executor(network.clone());
    let config = RuntimeConfig {
        kind: Some("remote_node".into()),
        workdir: Some(work.to_string_lossy().to_string()),
        remote_node: Some(RemoteNodeConfig { node_did: Some(NODE_DID.into()), executor_id: None, profile_id: Some("dev".into()) }),
        ..Default::default()
    };
    let rt = RuntimeRegistry::from_config_with(&config, &deps).unwrap();
    let open = |rt: Arc<dyn agent_tool::runtime::AgentRuntime>| {
        let (local, run_dir, deps) = (local.clone(), run_dir.clone(), deps.clone());
        async move {
            let ctx = RuntimeOpenCtx::new(&local, "run1", LoopModel::FunctionCall);
            let (_, mut manager) = rt.open(&ctx, &ToolsConfig { enabled: Some(true), ..Default::default() }, &deps).await.unwrap();
            manager.bind_run_dir("run1", Some(run_dir));
            manager
        }
    };
    let manager = open(rt.clone()).await;
    let shell = |id: &str, command: &str, wait_ms: u64| {
        manager.call_tool(call(id, "shell", json!({"command": command, "wait_ms": wait_ms})), ToolCallCtx::noop())
    };
    let resolver = manager.resolver();
    let end_of = |task: &'static str| {
        let resolver = resolver.clone();
        async move {
            for _ in 0..60 {
                match resolver.state(task).await {
                    TaskState::Running { .. } => tokio::time::sleep(Duration::from_millis(250)).await,
                    state => return state,
                }
            }
            panic!("{task} never ended");
        }
    };

    network.lose_next_accepted.store(true, Ordering::SeqCst);
    let obs = format!("{:?}", shell("c-once", "echo ran >> once.txt; echo answered", 5_000).await.unwrap());
    assert!(obs.contains("answered") && !network.lose_next_accepted.load(Ordering::SeqCst), "{obs}");
    assert_eq!(std::fs::read_to_string(work.join("once.txt")).unwrap(), "ran\n");

    let obs = format!("{:?}", shell("c-build", "sleep 2; echo built; exit 7", 200).await.unwrap());
    assert!(obs.contains("local:shell:c-build"), "{obs}");
    let obs = format!("{:?}", shell("c-ok", "sleep 2; echo ok", 200).await.unwrap());
    assert!(obs.contains("local:shell:c-ok"), "{obs}");
    let obs = format!("{:?}", shell("c-stop", "sleep 60", 200).await.unwrap());
    assert!(obs.contains("local:shell:c-stop"), "{obs}");
    let restarted = open(RuntimeRegistry::from_config_with(&config, &deps).unwrap()).await;

    network.down.send_replace(true);
    for resolver in [resolver.clone(), restarted.resolver()] {
        let TaskState::Running { output_tail, .. } = resolver.state("local:shell:c-build").await else { panic!("given up") };
        assert!(output_tail.contains("no contact with the executor") && output_tail.contains("last contact 20"), "{output_tail}");
    }
    let state = resolver.cancel("local:shell:c-stop").await.unwrap();
    let TaskState::Running { output_tail, .. } = state else { panic!("{state:?}") };
    assert!(output_tail.contains("the cancel is not confirmed"), "{output_tail}");
    tokio::time::sleep(Duration::from_secs(3)).await;
    network.down.send_replace(false);

    let TaskState::Finished(result) = end_of("local:shell:c-build").await else { panic!("lost") };
    assert!(!result.success && result.output.contains("built") && result.tool_result.unwrap().return_code == Some(7));
    let state = resolver.cancel("local:shell:c-ok").await.unwrap();
    let TaskState::Finished(result) = state else { panic!("{state:?}") };
    assert!(result.success && result.output.contains("The cancel had no effect") && result.output.contains("ok"), "{result:?}");
    let state = resolver.cancel("local:shell:c-stop").await.unwrap();
    let TaskState::Finished(result) = state else { panic!("{state:?}") };
    assert!(!result.success && !result.output.contains("no effect"), "{result:?}");

    let obs = shell("c-long", "echo first line; head -c 200000 /dev/zero | tr '\\0' 'x'; echo; echo error: last line", 10_000).await.unwrap();
    let text = format!("{obs:?}");
    assert!(text.contains("first line") && text.contains("error: last line") && text.contains("bytes omitted"), "{}", text.len());

    let obs = format!("{:?}", shell("c-revoked", "sleep 30", 200).await.unwrap());
    assert!(obs.contains("local:shell:c-revoked"), "{obs}");
    granted.generation += 1;
    granted.revision = "sha256:revoked".into();
    granted.principal_bindings.values_mut().for_each(|binding| binding.enabled = false);
    exec.apply_config(Some(granted)).await;
    let state = end_of("local:shell:c-revoked").await;
    assert!(matches!(&state, TaskState::Unknown { reason } if reason.contains("disabled")), "{state:?}");
}

async fn wait_for_exec(
    target: &agent_tool::runtime::node::RemoteNodeTarget,
    mut status: ExecutorOpStatus,
) -> ExecutorOpStatus {
    let wait = std::time::Duration::from_secs(2);
    assert_eq!(status.kind, ExecutorOpKind::Exec);
    while !status.state.is_terminal() {
        status = target.operation(&status.op_id, wait).await.unwrap();
    }
    status
}

#[path = "support/command_comparison.rs"]
mod comparison;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn direct_program_receipts_preserve_arguments_streams_and_execution_facts() {
    use agent_tool::runtime::node::RemoteNodeTarget;
    use std::time::Duration;
    let limits = ExecutorLimits {
        max_output_bytes_per_stream: 4096,
        max_store_bytes: 1024 * 1024,
        max_transfer_bytes: 1,
        ..Default::default()
    };
    let (dir, work, exec, granted) = own_executor(limits).await;
    keep_authorized(&exec, granted);
    let network = WeakNetwork::new(&exec);
    let target = RemoteNodeTarget::open(Arc::new(network.clone()), NODE_DID, "dev", "dev", dir.path().join("ops"))
        .await
        .unwrap()
        .in_run("exec-comparison");
    let wait = Duration::from_secs(3);
    let cwd = work.to_str().unwrap();
    comparison::report_script(&work);
    let env = BTreeMap::from([("MESSAGE".into(), "环境".into())]);
    let args = vec!["$(touch injected); *".into()];
    let shell =
        target.submit_command("shell", "./report '$(touch injected); *'", cwd, &env, 10_000, wait).await.unwrap();
    network.lose_next_accepted.store(true, Ordering::SeqCst);
    let direct = target.submit_program("direct", "./report", &args, cwd, &env, 10_000, 4096, wait).await.unwrap();
    for status in [shell, direct] {
        let status = wait_for_exec(&target, status).await;
        assert_eq!(status.state, ExecutorOpState::Failed);
        assert!(status.started_at_ms.is_some());
        let result = status.result.unwrap();
        assert_eq!(result.exit_code, Some(23));
        assert!(result.error.is_none());
        assert!(!result.stdout.unwrap().truncated);
        assert!(!result.stderr.unwrap().truncated);
        for (channel, expected) in
            [(ExecutorChannel::Stdout, "out $(touch injected); *\n"), (ExecutorChannel::Stderr, "err 环境\n")]
        {
            assert_eq!(target.operation_output(&status.op_id, channel, 4096).await.unwrap(), expected.as_bytes());
        }
        comparison::operation_measurement(dir.path(), &status.op_id);
    }
    assert_eq!(std::fs::read_dir(dir.path().join("ledger/operations")).unwrap().count(), 2);
    assert!(!work.join("injected").exists());
    assert_eq!(network.accepted.load(Ordering::SeqCst), 2);
    let duplicate = target.submit_program("direct", "./report", &args, cwd, &env, 10_000, 4096, wait).await.unwrap();
    assert_eq!(duplicate.result.unwrap().exit_code, Some(23));
    for (args, cap) in [(vec!["changed".into()], 4096), (args.clone(), 1024)] {
        let error = target.submit_program("direct", "./report", &args, cwd, &env, 10_000, cap, wait).await.unwrap_err();
        assert_eq!(error.code, ExecutorErrorCode::Conflict);
    }
    let empty_path = BTreeMap::from([("PATH".into(), cwd.into())]);
    for (op, program, where_, environment) in [
        ("no-git", "git", cwd, &empty_path),
        ("missing-dir", "./report", work.join("absent").to_str().unwrap(), &env),
        ("outside", "./report", dir.path().to_str().unwrap(), &env),
    ] {
        let status = target.submit_program(op, program, &[], where_, environment, 5_000, 128, wait).await.unwrap();
        let status = wait_for_exec(&target, status).await;
        assert_eq!(status.state, ExecutorOpState::Failed);
        assert!(status.started_at_ms.is_none());
        let result = status.result.unwrap();
        assert!(result.exit_code.is_none() && result.error.is_some());
    }
    assert_eq!(std::fs::read_to_string(work.join("starts")).unwrap(), "started\nstarted\n");
    let status = target.submit_program("short", "./report", &args, cwd, &env, 10_000, 4, wait).await.unwrap();
    let result = wait_for_exec(&target, status).await.result.unwrap();
    for summary in [result.stdout.unwrap(), result.stderr.unwrap()] {
        assert!(summary.truncated && summary.total_bytes > 4);
        assert_eq!(summary.retained_bytes, 4);
    }
    for (id, timeout, expected) in
        [("timeout", 50, ExecutorOpState::TimedOut), ("cancel", 30_000, ExecutorOpState::Cancelled)]
    {
        let mut status = target.submit_program(id, "sleep", &["20".into()], cwd, &env, timeout, 4, wait).await.unwrap();
        if expected == ExecutorOpState::Cancelled {
            while status.state == ExecutorOpState::Starting {
                status = target.operation(id, wait).await.unwrap();
            }
            target.cancel_operation(id).await.unwrap();
        }
        let status = wait_for_exec(&target, status).await;
        assert_eq!(status.state, expected, "{status:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn git_repository_access_failure_is_a_process_exit() {
    use agent_tool::runtime::node::RemoteNodeTarget;
    use std::time::Duration;
    if unsafe { geteuid() } == 0 {
        eprintln!("skipping: repository permissions require an unprivileged account");
        return;
    }
    let (dir, work, exec, granted) = own_executor(ExecutorLimits::default()).await;
    keep_authorized(&exec, granted);
    let target = RemoteNodeTarget::open(
        Arc::new(InProcess { exec: Mutex::new(exec) }), NODE_DID, "dev", "dev", dir.path().join("ops"),
    ).await.unwrap().in_run("exec-comparison");
    let url = comparison::git_source(&work, "private", 4096);
    let source = work.join("private");
    std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0)).unwrap();
    let trace = dir.path().join("trace");
    let args = ["clone", "--quiet", "--", &url, "checkout"].map(String::from);
    let status = target.submit_program(
        "no-access", "git", &args, work.to_str().unwrap(), &comparison::git_env(&trace),
        30_000, 4096, Duration::from_secs(3),
    ).await.unwrap();
    let status = wait_for_exec(&target, status).await;
    std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(status.state, ExecutorOpState::Failed);
    assert!(status.started_at_ms.is_some());
    let result = status.result.unwrap();
    assert!(result.exit_code.is_some_and(|code| code != 0));
    assert!(result.error.is_none());
    let stderr = target.operation_output("no-access", ExecutorChannel::Stderr, 4096).await.unwrap();
    assert!(!stderr.is_empty());
    eprintln!("no-access exit={:?} stderr={}", result.exit_code, String::from_utf8_lossy(&stderr));
    comparison::verify_git_starts(&trace, 1);
    comparison::operation_measurement(dir.path(), "no-access");
    assert_eq!(std::fs::read_dir(dir.path().join("ledger/operations")).unwrap().count(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn full_transfer_budget_allows_exec_and_full_command_budget_starts_nothing() {
    use agent_tool::runtime::node::RemoteNodeTarget;
    use std::time::Duration;
    for (id, budget) in [("allow", 1024 * 1024), ("deny", 96 * 1024)] {
        let limits = ExecutorLimits { max_store_bytes: budget, max_transfer_bytes: 3, ..Default::default() };
        let (dir, work, exec, _) = own_executor(limits).await;
        let target = RemoteNodeTarget::open(
            Arc::new(InProcess { exec: Mutex::new(exec) }),
            NODE_DID,
            "dev",
            "dev",
            dir.path().join("ops"),
        )
        .await
        .unwrap();
        let file = work.join("data");
        let file = file.to_str().unwrap();
        target.write(file, b"abc").await.unwrap();
        let err = target.write(file, b"abcd").await.unwrap_err();
        assert!(err.to_string().contains("max_transfer_bytes"), "{err}");
        let op = target
            .submit_program(
                id,
                "touch",
                &["started".into()],
                work.to_str().unwrap(),
                &BTreeMap::new(),
                5_000,
                16 * 1024,
                Duration::from_secs(2),
            )
            .await;
        if id == "allow" {
            assert_eq!(wait_for_exec(&target, op.unwrap()).await.state, ExecutorOpState::Succeeded);
            assert!(work.join("started").exists());
        } else {
            let err = op.unwrap_err();
            assert_eq!(err.code, ExecutorErrorCode::CapacityExceeded);
            assert!(err.message.contains("max_store_bytes"));
            assert!(!work.join("started").exists());
            assert_eq!(std::fs::read_dir(dir.path().join("ledger/operations")).unwrap().count(), 1);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "creates and clones a 200 MiB temporary Git repository"]
async fn git_clone_budgets_are_independent_of_checkout_size() {
    use agent_tool::runtime::node::RemoteNodeTarget;
    use std::time::Duration;
    let limits = ExecutorLimits {
        max_output_bytes_per_stream: 4096,
        max_store_bytes: 1024 * 1024,
        max_transfer_bytes: 1,
        ..Default::default()
    };
    let (dir, work, exec, mut granted) = own_executor(limits).await;
    granted.profiles.get_mut("dev").unwrap().ops =
        vec![ExecutorOp::OpenStream, ExecutorOp::Describe, ExecutorOp::Exec, ExecutorOp::Query, ExecutorOp::Cancel];
    granted.revision = "sha256:exec-only".into();
    granted.generation += 1;
    exec.apply_config(Some(granted.clone())).await;
    keep_authorized(&exec, granted);
    let network = WeakNetwork::new(&exec);
    let target = RemoteNodeTarget::open(Arc::new(network.clone()), NODE_DID, "dev", "dev", dir.path().join("ops"))
        .await
        .unwrap()
        .in_run("git-comparison");
    assert!(target.caps().contains(&ExecutorOp::Exec));
    assert!(!target.caps().contains(&ExecutorOp::Read) && !target.caps().contains(&ExecutorOp::AiwsJob));
    let wait = Duration::from_secs(4);
    let cwd = work.to_str().unwrap();
    let trace = dir.path().join("trace");
    let env = comparison::git_env(&trace);
    let mut reservations = BTreeMap::new();
    for (repo, bytes) in [("small", 4096_u64), ("large", 200 * 1024 * 1024)] {
        let url = comparison::git_source(&work, repo, bytes);
        let args = ["clone", "--quiet", "--", &url, "checkout"].map(String::from);
        for mode in ["shell", "direct"] {
            let id = format!("{mode}-{repo}");
            let status = if mode == "shell" {
                target
                    .submit_command(&id, &format!("git clone --quiet -- '{url}' checkout"), cwd, &env, 120_000, wait)
                    .await
            } else {
                target.submit_program(&id, "git", &args, cwd, &env, 120_000, 4096, wait).await
            }
            .unwrap();
            let status = wait_for_exec(&target, status).await;
            assert_eq!(status.state, ExecutorOpState::Succeeded, "{status:?}");
            assert_eq!(status.result.unwrap().exit_code, Some(0));
            comparison::verify_checkout(&work, &id, bytes);
            let (reserved, _) = comparison::operation_measurement(dir.path(), &id);
            if let Some(previous) = reservations.insert(mode, reserved) {
                assert_eq!(previous, reserved);
            }
        }
    }
    assert_eq!(std::fs::read_dir(dir.path().join("ledger/operations")).unwrap().count(), 4);
    assert_eq!(network.accepted.load(Ordering::SeqCst), 4);
    comparison::verify_git_starts(&trace, 4);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn aiws_job_needs_its_own_grant_and_runs_once_without_a_shell() {
    use agent_tool::runtime::node::RemoteNodeTarget;
    use std::time::Duration;

    if unsafe { geteuid() } == 0 {
        eprintln!("skipping: AIWS jobs require a non-root account");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let work = root.join("work");
    let tool = root.join("libexec/buckyos-tool");
    let Some(deno) = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|d| d.join("deno"))
        .chain(std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".deno/bin/deno")))
        .find(|p| p.is_file())
    else {
        eprintln!("skipping: Deno is not installed");
        return;
    };
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(tool.join("runtime")).unwrap();
    std::fs::create_dir_all(tool.join("cli/runtime")).unwrap();
    std::fs::copy(deno, tool.join("runtime/deno")).unwrap();
    std::fs::write(tool.join("cli/runtime/aiws_device.ts"), "").unwrap();
    std::fs::write(tool.join("cli/runtime/aiws_project.ts"), "").unwrap();
    std::fs::write(tool.join("cli/runtime/aiws_sandbox.ts"), "").unwrap();
    std::fs::write(tool.join("cli/deno.json"), "{}").unwrap();
    std::fs::write(
        tool.join("cli/runtime/aiws_job.ts"),
        r#"
        const job = await new Response(Deno.stdin.readable).json()
        if (Deno.args.length || Deno.env.get("SECRET")) throw Error("unexpected authority")
        if (job.binding.isolated !== (Deno.env.get("AIWS_ISOLATED") === "1")) throw Error("wrong isolation policy")
        await Deno.writeTextFile("operations", job.operation_id + "\n", { append: true })
        if (job.operation_id === "op-cancel") await new Promise(resolve => setTimeout(resolve, 30000))
        console.log(JSON.stringify({ ok: true, result: { id: job.id } }))
    "#,
    )
    .unwrap();
    let digest = |file: &str| executor_content_hash(&std::fs::read(tool.join(file)).unwrap())[7..].to_owned();
    let files = [
        "cli/deno.json",
        "cli/runtime/aiws_job.ts",
        "cli/runtime/aiws_device.ts",
        "cli/runtime/aiws_project.ts",
        "cli/runtime/aiws_sandbox.ts",
    ]
    .map(|file| json!({"path":file, "size":tool.join(file).metadata().unwrap().len(), "sha256":digest(file)}));
    let release = json!({"schema_version":1,"npm_files":files,"deno_sha256":digest("runtime/deno")});
    std::fs::write(tool.join("distribution.json"), release.to_string()).unwrap();
    let open = || {
        NodeExecutor::open_with_options(
            ExecutorHost {
                node_id: "ood1".into(),
                node_did: NODE_DID.into(),
                store_dir: root.join("ledger"),
                worker: WorkerLauncher {
                    program: env!("CARGO_BIN_EXE_node_executor_worker").into(),
                    args: vec![],
                },
                shell: root.join("no-shell-on-this-device"),
                verifier: Arc::new(Verifier),
                rbac: Arc::new(AllowAll),
            },
            ExecutorOptions {
                identity_mode: ExecutorIdentityMode::CurrentUser,
                buckyos_root: Some(root.to_path_buf()),
                ..Default::default()
            },
        )
    };
    let executor = open().unwrap();
    let mut cfg = snapshot(&work);
    cfg.limits.max_store_bytes = 2 * 1024 * 1024;
    let profile = cfg.profiles.get_mut("dev").unwrap();
    profile.run_as = None;
    profile.ops = vec![
        ExecutorOp::OpenStream,
        ExecutorOp::Describe,
        ExecutorOp::AiwsJob,
        ExecutorOp::Mkdir,
        ExecutorOp::Query,
        ExecutorOp::Cancel,
    ];
    profile.env.insert("AIWS_WORKSPACES".into(), "bench".into());
    profile.env.insert("AIWS_REPOS".into(), "acme/app".into());
    profile.env.insert("SECRET".into(), "must stay out".into());
    executor.apply_config(Some(cfg.clone())).await;
    let connector = Arc::new(InProcess {
        exec: Mutex::new(executor.clone()),
    });
    let target = RemoteNodeTarget::open(connector.clone(), NODE_DID, "dev", "ood", root.join("ops"))
        .await
        .unwrap()
        .in_run("run-1");
    assert!(!target.caps().contains(&ExecutorOp::Exec));
    let unauthorized = target.submit_program("legacy", "touch", &["unexpected".into()], work.to_str().unwrap(),
        &BTreeMap::new(), 5000, 4096, Duration::from_secs(2)).await.unwrap_err();
    assert_eq!(unauthorized.code, ExecutorErrorCode::Forbidden);
    assert!(!work.join("unexpected").exists());
    let job = json!({
        "id":"github.status","version":1,"args":{"repo":"acme/app","base":"main"},
        "binding":{"node_did":NODE_DID,"profile_id":"dev","runtime_id":"ood",
            "account":String::from_utf8(std::process::Command::new("id").arg("-un").output().unwrap().stdout).unwrap().trim(),
            "repos":["acme/app"],"isolated":false},
        "workspace_id":"bench","identity":AppId::parse(APP).unwrap().app_did().to_string(),
        "run_id":"run-1","operation_id":"op-1","trigger":"manual"
    });
    let wait = Duration::from_secs(2);
    for (path, value) in [
        ("/id", json!("executor.exec")),
        ("/version", json!(2)),
        ("/workspace_id", json!("foreign")),
        ("/binding/account", json!("root")),
        ("/identity", json!("did:other")),
        ("/operation_id", json!("op-2")),
        ("/binding/node_did", json!("did:web:other")),
        ("/binding/repos", json!(["acme/other"])),
        ("/id", json!("coding.test")),
        ("/id", json!("coding.worktree")),
        ("/id", json!("coding.project")),
        ("/args", json!({"argv":["untrusted"]})),
        ("/args/repo", json!("acme/other")),
        ("/args", json!({"repos":[{"repo":"acme/other"}]})),
        ("/args", json!({"command":"untrusted"})),
        ("/binding/isolated", json!(true)),
    ] {
        let mut forged = job.clone();
        *forged.pointer_mut(path).unwrap() = value;
        let denied = target.submit_aiws_job("op-1", &forged, 10_000, wait).await.unwrap_err();
        assert_eq!(denied.code, ExecutorErrorCode::Forbidden, "{path}: {denied:?}");
        assert!(!work.join(".buckyos-aiws").exists());
    }
    let mut scheduled = job.clone();
    scheduled["trigger"] = json!("schedule");
    for id in ["github.push", "github.pull"] {
        scheduled["id"] = json!(id);
        scheduled["args"]["detail"] = json!(true);
        assert_eq!(
            target
                .submit_aiws_job("op-1", &scheduled, 10_000, wait)
                .await
                .unwrap_err()
                .code,
            ExecutorErrorCode::Forbidden
        );
        assert!(!work.join(".buckyos-aiws").exists());
    }
    let artifacts = work.join(".buckyos-aiws/artifacts");
    target.mkdir(artifacts.to_str().unwrap()).await.unwrap();
    for dir in [artifacts.as_path(), artifacts.parent().unwrap()] {
        assert_eq!(dir.metadata().unwrap().permissions().mode() & 0o077, 0);
    }
    let mut status = target.submit_aiws_job("op-1", &job, 10_000, wait).await.unwrap();
    assert_eq!(status.kind, ExecutorOpKind::AiwsJob);
    while !status.state.is_terminal() {
        status = target.operation("op-1", wait).await.unwrap();
    }
    assert_eq!(status.state, ExecutorOpState::Succeeded, "{status:?}");
    let data = target
        .operation_output("op-1", ExecutorChannel::Stdout, 4096)
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&data).unwrap(),
        json!({"ok":true,"result":{"id":"github.status"}})
    );
    let duplicate = target.submit_aiws_job("op-1", &job, 10_000, wait).await.unwrap();
    assert_eq!(duplicate.state, ExecutorOpState::Succeeded);
    let mut changed = job.clone();
    changed["args"]["base"] = json!("next");
    assert_eq!(
        target
            .submit_aiws_job("op-1", &changed, 10_000, wait)
            .await
            .unwrap_err()
            .code,
        ExecutorErrorCode::Conflict
    );
    let store = target.store_id().to_string();
    let records = std::fs::read_dir(root.join("ledger/operations"))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(records.len(), 2);
    for operation in records {
        for record in ["request", "state", "result"] {
            let bytes = std::fs::read(operation.path().join(format!("{record}.json"))).unwrap();
            node_executor::validate_offline_record(record, &bytes).unwrap();
        }
    }
    drop(target);
    drop(connector);
    drop(executor);
    let executor = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            match open() {
                Ok(executor) => break executor,
                Err(node_executor::StoreOpenError::Locked(_)) => tokio::time::sleep(Duration::from_millis(10)).await,
                Err(error) => panic!("ledger could not be reopened: {error:?}"),
            }
        }
    })
    .await
    .unwrap();
    executor.apply_config(Some(cfg.clone())).await;
    let connector = Arc::new(InProcess {
        exec: Mutex::new(executor.clone()),
    });
    let target = RemoteNodeTarget::open(connector.clone(), NODE_DID, "dev", "ood", root.join("ops"))
        .await
        .unwrap()
        .in_run("run-1");
    assert_eq!(target.store_id(), store);
    assert_eq!(
        target.operation("op-1", wait).await.unwrap().state,
        ExecutorOpState::Succeeded
    );
    assert_eq!(
        target.submit_aiws_job("op-1", &job, 10_000, wait).await.unwrap().state,
        ExecutorOpState::Succeeded
    );
    assert_eq!(
        target
            .operation_output("op-1", ExecutorChannel::Stdout, 4096)
            .await
            .unwrap(),
        data
    );
    let operations = work.join(".buckyos-aiws/operations");
    assert_eq!(std::fs::read_to_string(&operations).unwrap(), "op-1\n");
    let mut cancel = job.clone();
    cancel["operation_id"] = json!("op-cancel");
    target
        .submit_aiws_job("op-cancel", &cancel, 10_000, wait)
        .await
        .unwrap();
    tokio::time::timeout(wait, async {
        while !std::fs::read_to_string(&operations).unwrap().contains("op-cancel") {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let mut status = target.cancel_operation("op-cancel").await.unwrap();
    while !status.state.is_terminal() {
        status = target.operation("op-cancel", wait).await.unwrap();
    }
    assert_eq!(status.state, ExecutorOpState::Cancelled);
    let mut coding = job.clone();
    coding["id"] = json!("coding.analyze");
    coding["args"] = json!({"tool":"codex","prompt":"Analyze the project"});
    coding["binding"]["isolated"] = json!(true);
    coding["operation_id"] = json!("op-test");
    assert_eq!(
        target.submit_aiws_job("op-test", &coding, 10_000, wait).await.unwrap_err().code,
        ExecutorErrorCode::Forbidden
    );
    cfg.generation += 1;
    cfg.revision = "sha256:r2".into();
    cfg.profiles
        .get_mut("dev")
        .unwrap()
        .env
        .insert("AIWS_ISOLATED".into(), "1".into());
    executor.apply_config(Some(cfg.clone())).await;
    let target = RemoteNodeTarget::open(connector.clone(), NODE_DID, "dev", "ood", root.join("ood"))
        .await
        .unwrap()
        .in_run("run-1");
    for (path, value) in [
        ("/trigger", json!("schedule")),
        ("/id", json!("github.status")),
        ("/binding/isolated", json!(false)),
        ("/binding/node_did", json!("did:web:other")),
        ("/binding/account", json!("root")),
        ("/binding/repos", json!(["acme/other"])),
        ("/workspace_id", json!("foreign")),
    ] {
        let mut forged = coding.clone();
        *forged.pointer_mut(path).unwrap() = value;
        let denied = target.submit_aiws_job("op-test", &forged, 10_000, wait).await.unwrap_err();
        assert_eq!(denied.code, ExecutorErrorCode::Forbidden, "{path}: {denied:?}");
    }
    let mut status = target.submit_aiws_job("op-test", &coding, 10_000, wait).await.unwrap();
    while !status.state.is_terminal() {
        status = target.operation("op-test", wait).await.unwrap();
    }
    assert_eq!(status.state, ExecutorOpState::Succeeded, "{status:?}");
    let mut worktree = coding.clone();
    worktree["id"] = json!("coding.worktree");
    worktree["operation_id"] = json!("op-worktree");
    worktree["args"] = json!({
        "mode":"plan","task":"export-logs","tool":"codex","prompt":"Plan export","primary":"app",
        "repos":[{"name":"app","repo":"acme/app","base":"main","sha":"a".repeat(40),
            "artifact":{"id":"b".repeat(64),"sha256":"b".repeat(64)}}]
    });
    let mut project = worktree.clone();
    project["id"] = json!("coding.project");
    project["operation_id"] = json!("op-project");
    project["args"] = json!({"mode":"preview", "version":"v1", "primary":"app", "repos":worktree["args"]["repos"]});
    for request in [worktree, project] {
        let id = request["operation_id"].as_str().unwrap();
        for (path, value) in [
            ("/trigger", json!("schedule")),
            ("/args/repos/0/repo", json!("acme/other")),
            ("/args/repos/0", json!({"repo":"acme/app","script":"untrusted"})),
        ] {
            let mut forged = request.clone();
            *forged.pointer_mut(path).unwrap() = value;
            let denied = target.submit_aiws_job(id, &forged, 10_000, wait).await.unwrap_err();
            assert_eq!(denied.code, ExecutorErrorCode::Forbidden, "{id} {path}: {denied:?}");
        }
        let mut status = target.submit_aiws_job(id, &request, 10_000, wait).await.unwrap();
        while !status.state.is_terminal() {
            status = target.operation(id, wait).await.unwrap();
        }
        assert_eq!(status.state, ExecutorOpState::Succeeded, "{status:?}");
    }
    std::fs::write(tool.join("cli/runtime/aiws_project.ts"), "changed").unwrap();
    let mut altered = coding.clone();
    altered["operation_id"] = json!("op-changed");
    let mut status = target
        .submit_aiws_job("op-changed", &altered, 10_000, wait)
        .await
        .unwrap();
    while !status.state.is_terminal() {
        status = target.operation("op-changed", wait).await.unwrap();
    }
    assert_eq!(status.state, ExecutorOpState::Failed);
    assert_eq!(
        status.result.unwrap().error.unwrap().code,
        ExecutorErrorCode::Capability
    );
    cfg.generation += 1;
    cfg.revision = "sha256:r3".into();
    let profile = cfg.profiles.get_mut("dev").unwrap();
    profile.ops.retain(|op| *op != ExecutorOp::AiwsJob);
    profile.ops.push(ExecutorOp::Exec);
    executor.apply_config(Some(cfg)).await;
    let target = RemoteNodeTarget::open(connector, NODE_DID, "dev", "ood", root.join("next"))
        .await
        .unwrap()
        .in_run("run-1");
    assert!(target.caps().contains(&ExecutorOp::Exec));
    assert_eq!(
        target
            .submit_aiws_job("op-1", &job, 10_000, wait)
            .await
            .unwrap_err()
            .code,
        ExecutorErrorCode::Forbidden
    );
    assert_eq!(std::fs::read_to_string(&operations).unwrap(), "op-1\nop-cancel\nop-test\nop-worktree\nop-project\n");
}
