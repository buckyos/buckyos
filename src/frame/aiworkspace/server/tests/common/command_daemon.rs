use agent_tool::runtime::executor::ExecutorTarget;
use agent_tool::runtime::node::{NodeExecutorConnector, NodeIo};
use async_trait::async_trait;
use buckyos_api::*;
use futures_util::{SinkExt, StreamExt};
use libopendan::runtime::{set_executor_resolver, ExecutorResolver, ExecutorRoute};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

#[derive(Clone)]
struct Route {
    target: ExecutorTarget,
    requests: mpsc::Sender<tokio::sync::oneshot::Sender<tokio::io::DuplexStream>>,
}

#[async_trait]
impl ExecutorResolver for Route {
    async fn resolve(&self, executor_id: &str, profile: &str) -> libopendan::Result<ExecutorRoute> {
        assert_eq!(executor_id, self.target.executor_id);
        assert_eq!(profile, self.target.profile_id);
        Ok(ExecutorRoute {
            connector: Arc::new(self.clone()),
            profile_id: profile.into(),
            name: None,
            expires_at_ms: None,
        })
    }
}

const TOKEN: &str = "temporary-test-session";

#[async_trait]
impl NodeExecutorConnector for Route {
    async fn connect(&self, _: &str) -> std::io::Result<Box<dyn NodeIo>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.requests.send(tx).await.map_err(|_| std::io::Error::other("daemon offline"))?;
        Ok(Box::new(rx.await.map_err(std::io::Error::other)?))
    }

    async fn session_token(&self) -> Result<String, String> {
        Ok(TOKEN.into())
    }

    fn executor_target(&self) -> Option<ExecutorTarget> {
        Some(self.target.clone())
    }
}

pub async fn start(binary: &Path, dir: &Path, config: ExecutorConfig) -> Child {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "ws://{}{AGENT_DAEMON_MANAGE_PATH}?executor_id=dev#testsecret012345678901234567890123456",
        listener.local_addr().unwrap()
    );
    let mut child = Command::new(binary)
        .arg("--data-dir")
        .arg(dir)
        .args(["run", "--url-stdin", "--allow-loopback-ws"])
        .stdin(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(url.as_bytes()).await.unwrap();
    let accept = async || {
        let (stream, _) = tokio::time::timeout(Duration::from_secs(15), listener.accept()).await.unwrap().unwrap();
        tokio_tungstenite::accept_async(stream).await.unwrap()
    };
    let mut socket = accept().await;
    let encode = |m: AgentDaemonServerMessage| Message::text(serde_json::to_string(&m).unwrap());
    let decode = |m: Message| serde_json::from_str::<AgentDaemonClientMessage>(m.to_text().unwrap()).unwrap();
    let AgentDaemonClientMessage::Hello {
        executor_id, protocol_version, ..
    } = decode(socket.next().await.unwrap().unwrap())
    else {
        panic!()
    };
    let generation = config.generation;
    socket
        .send(encode(AgentDaemonServerMessage::Welcome {
            protocol_version,
            executor_id: executor_id.clone(),
            generation,
            resume_token: "test-resume".into(),
            server_time_ms: node_executor::now_ms(),
            expires_at_ms: None,
            heartbeat_interval_ms: AGENT_DAEMON_HEARTBEAT_MS,
            lease_timeout_ms: AGENT_DAEMON_LEASE_MS,
            config: config.clone(),
        }))
        .await
        .unwrap();
    let AgentDaemonClientMessage::Ready { store_id, .. } = decode(socket.next().await.unwrap().unwrap()) else {
        panic!()
    };
    let (requests, mut rx) = mpsc::channel::<tokio::sync::oneshot::Sender<tokio::io::DuplexStream>>(16);
    set_executor_resolver(Arc::new(Route {
        target: ExecutorTarget {
            executor_id,
            profile_id: "dev".into(),
            generation,
            store_id,
        },
        requests,
    }));
    tokio::spawn(async move {
        let mut counter = 0;
        loop {
            tokio::select! {
                message = socket.next() => {
                    let Some(Ok(message)) = message else { return };
                    if matches!(decode(message), AgentDaemonClientMessage::Heartbeat { .. }) {
                        socket.send(encode(AgentDaemonServerMessage::Snapshot {
                            generation,server_time_ms:node_executor::now_ms(),expires_at_ms:None,config:config.clone(),
                        })).await.unwrap();
                    }
                }
                Some(stream) = rx.recv() => {
                    counter += 1;
                    let app_instance_id: AppInstanceId = "bot.example@alice".parse().unwrap();
                    socket.send(encode(AgentDaemonServerMessage::OpenStream {
                        generation,stream_id:format!("stream-{counter}"),ticket:"test-ticket".into(),profile_id:"dev".into(),
                        expires_at_ms:node_executor::now_ms()+10_000,
                        session:AgentDaemonSession {
                            subject:"alice".into(),principal_kind:TokenPrincipalKind::App,token_use:TokenUse::Session,
                            authorization_key:AuthTarget::App{ app_instance_id:app_instance_id.clone() }.authorization_key(),
                            app_instance_id:Some(app_instance_id),expires_at_ms:node_executor::now_ms()+300_000,
                        },
                        session_token_sha256:aiworkspace_core::canonical::sha256_hex(TOKEN.as_bytes()),
                    })).await.unwrap();
                    let (connection,_) = tokio::time::timeout(Duration::from_secs(10),listener.accept()).await.unwrap().unwrap();
                    let data = tokio_tungstenite::accept_async(connection).await.unwrap();
                    let _ = stream.send(agent_daemon_byte_stream(data));
                }
            }
        }
    });
    child
}
