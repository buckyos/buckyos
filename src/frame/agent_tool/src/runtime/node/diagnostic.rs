use super::*;
use crate::runtime::executor::{ExecutorDirectory, ExecutorTarget};
use buckyos_api::terminal_diagnostic::{
    DiagnosticAction, DiagnosticReply, DiagnosticResult, DiagnosticState, DiagnosticTask,
};
use buckyos_api::{ExecutorOp, ExecutorOpKind};

pub async fn run(task: DiagnosticTask) -> DiagnosticReply {
    let target = ExecutorTarget {
        executor_id: task.executor_id,
        generation: task.generation,
        profile_id: task.profile_id,
        store_id: task.store_id,
    };
    let connector = ExecutorDirectory::from_buckyos_runtime()
        .connector(target)
        .map_err(|_| ExecutorErrorCode::Unavailable)?;
    on_executor(connector, &task.revision, task.action).await
}

pub async fn on_executor(
    connector: Arc<dyn NodeExecutorConnector>,
    revision: &str,
    action: DiagnosticAction,
) -> DiagnosticReply {
    let target = connector
        .executor_target()
        .ok_or(ExecutorErrorCode::Forbidden)?;
    let client = NodeClient::new(
        connector,
        &target.executor_id,
        &target.profile_id,
        "terminal",
        crate::llm_bash::new_run_binding_slot(),
        "diagnostic",
        Some(target.store_id),
    )
    .without_resend();
    dispatch(&client, revision, action).await
}

async fn dispatch(
    client: &NodeClient,
    revision: &str,
    action: DiagnosticAction,
) -> DiagnosticReply {
    let login = client.login_info().await.map_err(|e| e.code)?;
    if login.revision != revision {
        return Err(ExecutorErrorCode::Unavailable);
    }
    if !login.caps.contains(&ExecutorOp::Exec) || !login.caps.contains(&ExecutorOp::Query) {
        return Err(ExecutorErrorCode::Forbidden);
    }
    match action {
        DiagnosticAction::Exec { id, command, cwd } => {
            let reply = client
                .request(
                    |rid, store, run| {
                        ExecutorClientMessage::Exec(ExecutorExecRequest {
                            request_id: rid.into(),
                            store_id: store.into(),
                            op_id: id.clone(),
                            run_id: run.into(),
                            call_id: id.clone(),
                            cmd: command.as_str().into(),
                            cwd: cwd.clone(),
                            env_overrides: BTreeMap::new(),
                            execution_timeout_ms: None,
                        })
                    },
                    None,
                    Duration::ZERO,
                )
                .await
                .map_err(|e| e.code)?;
            let accepted = NodeClient::accepted(reply).map_err(|e| e.code)?;
            if accepted.op_id != id || accepted.kind != ExecutorOpKind::Exec {
                return Err(ExecutorErrorCode::Conflict);
            }
            Ok(Vec::new())
        }
        DiagnosticAction::Query { ids } => {
            let mut rows = Vec::with_capacity(ids.len());
            for id in ids {
                let max = login.limits.max_output_bytes_per_stream as usize;
                let row = match read_result(client, &id, max).await {
                    Ok(row) => row,
                    Err(error) => {
                        let state = match error.code {
                            ExecutorErrorCode::ResultExpired => DiagnosticState::Expired,
                            ExecutorErrorCode::NotFound => DiagnosticState::Unknown,
                            code => return Err(code),
                        };
                        empty_result(&id, state)
                    }
                };
                rows.push(row);
            }
            Ok(rows)
        }
    }
}

fn empty_result(id: &str, state: DiagnosticState) -> DiagnosticResult {
    DiagnosticResult {
        id: id.into(),
        state,
        stdout: String::new(),
        stderr: String::new(),
        exit_code: None,
        truncated: false,
    }
}

async fn read_result(
    client: &NodeClient,
    id: &str,
    max: usize,
) -> Result<DiagnosticResult, ExecutorError> {
    let (status, _) = client.query(id, None, 0, 0).await?;
    if status.op_id != id || status.kind != ExecutorOpKind::Exec {
        return Err(ExecutorError::new(
            ExecutorErrorCode::Conflict,
            "operation mismatch",
        ));
    }
    if status.expired {
        return Ok(empty_result(id, DiagnosticState::Expired));
    }
    let mut row = empty_result(
        id,
        match status.state {
            ExecutorOpState::Running | ExecutorOpState::Starting => DiagnosticState::Running,
            ExecutorOpState::Succeeded => DiagnosticState::Completed,
            ExecutorOpState::Unknown => DiagnosticState::Unknown,
            ExecutorOpState::Failed | ExecutorOpState::TimedOut | ExecutorOpState::Cancelled => {
                DiagnosticState::Failed
            }
        },
    );
    if let Some(result) = status.result {
        row.exit_code = result.exit_code;
        row.truncated = [result.stdout, result.stderr]
            .into_iter()
            .flatten()
            .any(|summary| summary.truncated);
    }
    for (channel, output) in [
        (ExecutorChannel::Stdout, &mut row.stdout),
        (ExecutorChannel::Stderr, &mut row.stderr),
    ] {
        let bytes = client.read_channel(id, channel, max).await?;
        *output = String::from_utf8_lossy(&bytes).into_owned();
    }
    Ok(row)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::DuplexStream;

    struct Pipe(Mutex<Option<DuplexStream>>);

    #[async_trait]
    impl NodeExecutorConnector for Pipe {
        async fn connect(&self, _: &str) -> std::io::Result<Box<dyn NodeIo>> {
            Ok(Box::new(
                self.0.lock().unwrap().take().expect("one stream only"),
            ))
        }
        async fn session_token(&self) -> Result<String, String> {
            Ok("agent".into())
        }
        fn executor_target(&self) -> Option<ExecutorTarget> {
            Some(ExecutorTarget {
                executor_id: "device".into(),
                generation: 2,
                profile_id: "default".into(),
                store_id: "ledger".into(),
            })
        }
    }

    async fn receive(server: &mut DuplexStream) -> Value {
        let Some(ExecutorFrame::Control(bytes)) = read_executor_frame(server).await.unwrap() else {
            panic!("expected a control message")
        };
        serde_json::from_slice(&bytes).unwrap()
    }

    async fn send(server: &mut DuplexStream, reply: Value) {
        server
            .write_all(&encode_executor_control(&reply).unwrap())
            .await
            .unwrap();
    }

    fn client() -> (NodeClient, DuplexStream) {
        let (client, server) = tokio::io::duplex(8192);
        let connector = Arc::new(Pipe(Mutex::new(Some(client))));
        let node = NodeClient::new(
            connector,
            "device",
            "default",
            "terminal",
            crate::llm_bash::new_run_binding_slot(),
            "diagnostic",
            Some("ledger".into()),
        )
        .without_resend();
        (node, server)
    }

    async fn login(server: &mut DuplexStream) {
        let request = receive(server).await;
        assert_eq!(request["type"], "login");
        assert_eq!(request["token"], "agent");
        send(server, json!({"type": "login_ok", "request_id": "login", "posture": "normal",
            "principal": "did:ens:agent", "app_instance_id": "agent@owner", "caps": ["exec","query"],
            "limits": ExecutorLimits::default(), "revision": "one", "generation": 1,
            "auth_valid_until_ms": now_ms() + 60_000, "token_expires_at_ms": now_ms() + 60_000,
            "store_id": "ledger", "server_epoch": "epoch"})).await;
    }

    #[tokio::test]
    async fn lost_acknowledgement_does_not_replay_exec_or_change_the_command() {
        let (client, mut server) = client();
        let request = DiagnosticAction::Exec {
            id: "one".into(),
            command: "  hostname  ".into(),
            cwd: "/tmp".into(),
        };
        let agent = dispatch(&client, "one", request);
        let daemon = async move {
            login(&mut server).await;
            let req = receive(&mut server).await;
            assert_eq!(req["type"], "exec");
            assert_eq!(req["op_id"], "one");
            assert_eq!(req["cmd"], "  hostname  ");
            assert_eq!(req["cwd"], "/tmp");
            assert!(req["execution_timeout_ms"].is_null());
            drop(server);
        };
        let (result, ()) = tokio::join!(agent, daemon);
        assert!(matches!(result, Err(ExecutorErrorCode::Unavailable)));
    }

    #[tokio::test]
    async fn reconnect_queries_only_and_preserves_results_in_submission_order() {
        let (client, mut server) = client();
        let ids = vec!["gone".to_owned(), "missing".into(), "one".into()];
        let query = dispatch(&client, "one", DiagnosticAction::Query { ids: ids.clone() });
        let daemon = async move {
            login(&mut server).await;
            for (id, channel) in [
                ("gone", ""),
                ("missing", ""),
                ("one", ""),
                ("one", "stdout"),
                ("one", "stderr"),
            ] {
                let req = receive(&mut server).await;
                assert_eq!(req["type"], "query");
                assert_eq!(req["op_id"], id);
                assert_eq!(req["channel"].as_str().unwrap_or_default(), channel);
                let reply = if id == "missing" {
                    json!({"type":"error", "request_id":req["request_id"], "error":{"code":"not_found","message":"missing"}})
                } else {
                    let chunk = if channel.is_empty() {
                        Value::Null
                    } else {
                        json!({"channel":channel, "offset":0, "retained_from":0, "next_offset":3,
                            "data_b64":if channel == "stdout" { "b3V0" } else { "ZXJy" }, "truncated":false, "eof":true})
                    };
                    json!({"type":"query_ok","request_id":req["request_id"], "chunk":chunk, "op":{
                        "op_id":id,"kind":"exec","state":"failed","accepted_at_ms":1,"expired":id=="gone",
                        "result":{"state":"failed","exit_code":3,"finished_at_ms":2}}})
                };
                send(&mut server, reply).await;
            }
        };
        let (result, ()) = tokio::join!(query, daemon);
        let rows = result.unwrap();
        assert_eq!(
            rows.iter().map(|r| &r.id).collect::<Vec<_>>(),
            ids.iter().collect::<Vec<_>>()
        );
        assert!(rows[0].state == DiagnosticState::Expired);
        assert!(rows[1].state == DiagnosticState::Unknown);
        assert!(rows[2].state == DiagnosticState::Failed);
        assert_eq!(rows[2].exit_code, Some(3));
        assert_eq!(rows[2].stdout, "out");
        assert_eq!(rows[2].stderr, "err");
    }
}
