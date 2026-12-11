//! A BuckyOS host's tool layers as a diagnostic (`runtime check --commands`) and an Agent's commands see them, through
//! a real executor running as the current user: `tools/bin` first, `bin/agent-tools` next, the profile's PATH last
//! (ext-tools TODO §3.6, P1-5). Nothing of a diagnostic is kept in the runtime's record.

#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;

use agent_tool::runtime::node::{NodeExecutorConnector, NodeIo};
use async_trait::async_trait;
use buckyos_api::*;
use libopendan::protocol::*;
use libopendan::state::AgentStateClient;
use node_executor::{ExecutorAdmission, ExecutorHost, ExecutorIdentityMode, ExecutorOptions, NodeExecutor, RbacChecker, TokenVerifier, VerifiedSession, WorkerLauncher};

const APP: &str = "jarvis.test.buckyos.io";
const NODE_DID: &str = "did:web:ood1.test.buckyos.io";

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

struct InProcess {
    exec: NodeExecutor,
}

#[async_trait]
impl NodeExecutorConnector for InProcess {
    async fn connect(&self, _: &str) -> std::io::Result<Box<dyn NodeIo>> {
        let (a, b) = tokio::io::duplex(1 << 20);
        let exec = self.exec.clone();
        tokio::spawn(async move { exec.serve(b).await });
        Ok(Box::new(a))
    }
    async fn session_token(&self) -> Result<String, String> {
        Ok(format!("{APP}@devtest"))
    }
}

fn script(dir: &Path, name: &str, body: &str) {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn checks_and_commands_see_the_same_layers_of_a_host() {
    let dir = tempfile::Builder::new().prefix("nx-ext").tempdir_in("/tmp").unwrap();
    let host = dir.path();
    let root = host.join("buckyos");
    let tools_bin = root.join("tools/bin");
    let agent_tools = root.join("bin/agent-tools");
    let system = host.join("system-bin");
    let work = host.join("work");
    std::fs::create_dir_all(&work).unwrap();

    for tool in libopendan::baseline::STANDARD_TOOLS {
        script(&agent_tools, tool.name, "exit 0");
    }
    // Extension tools come first: this ffmpeg shadows the machine's.
    script(&tools_bin, "ffmpeg", "echo 'ffmpeg version 7.1'");
    script(&system, "ffmpeg", "echo 'ffmpeg version 1.0'");
    script(&tools_bin, "pandoc", "echo 'not bundled' >&2; exit 127");
    script(&system, "magick", "echo 1.0");

    let worker = host.join("node_executor_worker");
    std::fs::copy(env!("CARGO_BIN_EXE_node_executor_worker"), &worker).unwrap();
    let exec = NodeExecutor::open_with_options(
        ExecutorHost {
            node_id: "ood1".into(),
            node_did: NODE_DID.into(),
            store_dir: host.join("ledger"),
            worker: WorkerLauncher { program: worker, args: vec![] },
            shell: node_executor::default_shell(),
            verifier: Arc::new(Verifier),
            rbac: Arc::new(AllowAll),
        },
        ExecutorOptions {
            identity_mode: ExecutorIdentityMode::CurrentUser,
            admission: ExecutorAdmission::Node,
            path_prefix: vec![tools_bin.clone(), agent_tools.clone()],
            buckyos_root: Some(root.clone()),
        },
    )
    .unwrap();
    let agent_did = AppId::parse(APP).unwrap().app_did().to_string();
    let snapshot = ExecutorConfig {
        enabled: true,
        revision: "sha256:r1".into(),
        generation: 1,
        auth_valid_until_ms: node_executor::now_ms() + 30_000,
        allowed_devices: vec!["did:dev:peer".into()],
        principal_bindings: BTreeMap::from([(
            agent_did.clone(),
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
                baseline: None,
                run_as: None,
                workdir_roots: vec![work.to_string_lossy().to_string()],
                env: BTreeMap::from([("PATH".into(), format!("{}:/usr/bin:/bin", system.display()))]),
                principals: vec![agent_did.clone()],
                ops: ExecutorOp::ALL.to_vec(),
            },
        )]),
        limits: ExecutorLimits::default(),
    };
    exec.apply_config(Some(snapshot)).await;
    libopendan::runtime::set_node_connector(Arc::new(InProcess { exec: exec.clone() }));

    let agent_root = host.join("agent root");
    let agent = libopendan::FsAgentStateClient::open(&agent_root, &agent_did, None, None).unwrap();
    let register = |runtime_id: &str| RuntimeRegister {
        runtime_id: runtime_id.into(),
        connector: RuntimeConnector::NodeExecutor { node_did: Some(NODE_DID.into()), executor_id: None, profile_id: "dev".into() },
        name: "Host".into(),
        desc: String::new(),
        enabled: true,
        default: false,
        grant: RuntimeGrant { roots: vec![work.clone()], ..Default::default() },
    };
    agent.runtimes().register(&register("box"), "owner").await.unwrap();

    // A check learns what the machine is, nothing of what it has installed.
    let checked = agent.runtimes().check("box").await.unwrap();
    assert_eq!(checked.availability, RuntimeAvailability::Available, "{:?}", checked.last_error);
    assert_eq!(checked.caps.buckyos_root.as_deref(), Some(root.to_str().unwrap()), "describe reports the root");
    let kept = serde_json::to_value(&checked).unwrap();
    assert!(kept["caps"].get("tools_check").is_none() && kept["caps"].get("baseline_check").is_none(), "{kept}");

    // A diagnostic only looks at paths: the layers in their order.
    let names = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let paths = agent.runtimes().check_commands("box", &names(&["ffmpeg", "xagent", "magick", "no-such-tool-xyz"]), false).await.unwrap();
    assert!(paths.error.is_none(), "{paths:?}");
    let ffmpeg = paths.resolved["ffmpeg"].clone();
    assert_eq!((ffmpeg.path.as_str(), ffmpeg.provided_by), (tools_bin.join("ffmpeg").to_str().unwrap(), ProvidedBy::Exttools));
    assert_eq!(ffmpeg.version, None, "a path check runs nothing");
    assert_eq!(paths.resolved["xagent"].provided_by, ProvidedBy::BuckyosRoot);
    assert_eq!(paths.resolved["magick"].provided_by, ProvidedBy::System);
    assert_eq!(paths.missing, names(&["no-such-tool-xyz"]));

    // The session's shell finds the very same ffmpeg (P1-5).
    let op = libopendan::runtime::runtime_exec(&agent, "box", "command -v ffmpeg; ffmpeg", Some(work.to_str().unwrap()), 10_000, None).await.unwrap();
    assert_eq!(op.exit_code, 0, "{op:?}");
    assert_eq!(op.stdout.trim(), format!("{}\nffmpeg version 7.1", ffmpeg.path), "{op:?}");

    // A full diagnostic runs them: versions are reported, the stub is found out.
    let full = agent.runtimes().check_commands("box", &names(&["pandoc", "ffmpeg", "no-such-tool-xyz"]), true).await.unwrap();
    assert_eq!(full.present, names(&["ffmpeg"]));
    assert_eq!(full.missing, names(&["pandoc", "no-such-tool-xyz"]));
    assert_eq!(full.resolved["ffmpeg"].version.as_deref(), Some("ffmpeg version 7.1"));
    assert!(full.resolved["pandoc"].stub, "{full:?}");

    // None of it is kept: the record is what the check left.
    let record = agent.runtimes().lookup("box").await.unwrap().unwrap();
    assert_eq!(record.caps, checked.caps);
}
