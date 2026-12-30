mod common;
#[path = "common/history.rs"]
mod history;
#[path = "common/reference.rs"]
mod reference;
use common::*;
use history::{Observation, Operation, Recorder};
use klog::error::KLogErrorCode;
use klog::network::*;
use klog::rpc::{KLogClient, KLogClientError};
use rand::{RngCore, SeedableRng, seq::SliceRandom};
use reference::{Action, Log, Meta, Reply};
use std::{sync::Arc, time::Duration};

struct Client {
    rpc: KLogClient,
    principal: String,
    endpoint: String,
}
fn client(cluster: &str, node: &TestNode, port: u16, key: usize) -> Client {
    let signer = security::signer(cluster, 1, key);
    let principal = signer.did().to_owned();
    let endpoint = format!("127.0.0.1:{port}");
    let rpc = KLogClient::from_daemon_addr(&endpoint, 9001)
        .with_signer(signer, node.node_id)
        .with_timeout(Duration::from_secs(5));
    Client {
        rpc,
        principal,
        endpoint,
    }
}
fn append(client: &Client, message: &str) -> Operation {
    Operation::Write(Action::Append {
        scope: client.principal.clone(),
        request: "lost-request".into(),
        message: message.into(),
        proposed: 0,
        at: 1,
    })
}
fn classify(error: KLogClientError) -> Observation {
    match error.error_code {
        KLogErrorCode::VersionConflict => Observation::VersionConflict,
        KLogErrorCode::IdempotencyConflict => Observation::Applied(Reply::IdempotencyConflict),
        KLogErrorCode::Unavailable | KLogErrorCode::Timeout | KLogErrorCode::LeaderUnavailable => {
            Observation::Unknown
        }
        _ => panic!("unexpected business error: {error}"),
    }
}
async fn execute(client: &Client, recorder: &Recorder, operation: Operation) -> Observation {
    let (method, params) = match &operation {
        Operation::Write(Action::Append {
            request, message, ..
        }) => (
            "klog.log.append",
            serde_json::to_value(KLogAppendRequest {
                message: message.clone(),
                request_id: Some(request.clone()),
                timestamp: Some(7),
                node_id: Some(9),
                level: None,
                source: None,
                attrs: None,
            })
            .unwrap(),
        ),
        Operation::Write(Action::Put {
            key,
            value,
            expected,
        }) => (
            "klog.meta.put",
            serde_json::to_value(KLogMetaPutRequest {
                key: key.clone(),
                value: value.clone(),
                expected_revision: *expected,
            })
            .unwrap(),
        ),
        Operation::Write(Action::Delete { key, expected }) => (
            "klog.meta.delete",
            serde_json::to_value(KLogMetaDeleteRequest {
                key: key.clone(),
                expected_revision: *expected,
            })
            .unwrap(),
        ),
        Operation::ReadMeta => (
            "klog.meta.query",
            serde_json::to_value(KLogMetaQueryRequest {
                limit: Some(100),
                strong_read: Some(true),
                ..Default::default()
            })
            .unwrap(),
        ),
        Operation::ReadLogs => (
            "klog.log.query",
            serde_json::to_value(KLogQueryRequest {
                limit: Some(100),
                strong_read: Some(true),
                ..Default::default()
            })
            .unwrap(),
        ),
        _ => panic!("unsupported history action"),
    };
    let wire = serde_json::json!({"method":method, "params":params});
    let operation =
        Operation::from_wire(&wire, &client.principal).expect("supported request facts");
    let id = recorder.begin(operation, wire, &client.principal, &client.endpoint);
    let result = match method {
        "klog.log.append" => client
            .rpc
            .append_log(serde_json::from_value(params).unwrap())
            .await
            .map(|r| {
                (
                    Observation::Applied(Reply::Append(r.id)),
                    serde_json::to_value(r).unwrap(),
                )
            }),
        "klog.meta.put" => client
            .rpc
            .put_meta(serde_json::from_value(params).unwrap())
            .await
            .map(|r| {
                (
                    Observation::Applied(Reply::Put(r.revision)),
                    serde_json::to_value(r).unwrap(),
                )
            }),
        "klog.meta.delete" => client
            .rpc
            .delete_meta(serde_json::from_value(params).unwrap())
            .await
            .map(|r| {
                let evidence = serde_json::to_value(&r).unwrap();
                assert_eq!(r.existed, r.prev_meta.is_some());
                (
                    Observation::Applied(Reply::Delete(r.prev_meta.map(|m| Meta {
                        value: m.value,
                        revision: m.revision,
                    }))),
                    evidence,
                )
            }),
        "klog.meta.query" => client
            .rpc
            .query_meta(serde_json::from_value(params).unwrap())
            .await
            .map(|r| {
                let evidence = serde_json::to_value(&r).unwrap();
                assert!(r.next_cursor.is_none());
                (
                    Observation::Meta {
                        items: r
                            .items
                            .into_iter()
                            .map(|m| {
                                (
                                    m.key,
                                    Meta {
                                        value: m.value,
                                        revision: m.revision,
                                    },
                                )
                            })
                            .collect(),
                        revision: r.revision,
                    },
                    evidence,
                )
            }),
        "klog.log.query" => client
            .rpc
            .query_log(serde_json::from_value(params).unwrap())
            .await
            .map(|r| {
                let evidence = serde_json::to_value(&r).unwrap();
                assert_eq!(r.retained_through, 0);
                (
                    Observation::Logs(
                        r.items
                            .into_iter()
                            .map(|l| {
                                assert_eq!((l.timestamp, l.node_id), (7, 9));
                                Log {
                                    id: l.id,
                                    request: l.request_id.unwrap(),
                                    message: l.message,
                                }
                            })
                            .collect(),
                    ),
                    evidence,
                )
            }),
        _ => unreachable!(),
    };
    if let Err(error) = &result {
        eprintln!("call {id} {method}: {error}");
    }
    let (observation, evidence) = result.unwrap_or_else(|error| {
        let evidence = serde_json::json!({"error_code":error.error_code, "message":error.message, "http_status":error.http_status, "retryable":error.retryable});
        (classify(error), evidence)
    });
    recorder.finish(id, observation.clone(), evidence);
    observation
}
fn artifacts(tag: &str) -> std::path::PathBuf {
    let path = unique_tmp_path(tag);
    std::fs::create_dir_all(&path).unwrap();
    path
}
async fn lost_response(follower: bool, failover: bool) -> Result<(), String> {
    require_localhost()?;
    let ports = choose_unique_ports(3)?;
    let cluster = format!("history_lost_{}", ports[0]);
    let mut nodes = spawn_three_voter_cluster(&cluster, ports[0], ports[1], ports[2]).await?;
    let root = artifacts("lost_response");
    let recorder = Recorder::new(&root.join("events.jsonl"));
    let result = async {
        let leader = wait_consistent_leader_on_ports(&ports, Duration::from_secs(40)).await?;
        let target = nodes
            .iter()
            .find(|n| (n.node_id != leader) == follower)
            .unwrap();
        let proxy = fault_proxy::LostResponseProxy::start(target.rpc_port).await?;
        let broken = client(&cluster, target, proxy.port, 0);
        assert_eq!(
            execute(&broken, &recorder, append(&broken, "original")).await,
            Observation::Unknown
        );
        assert_eq!(proxy.posts.load(std::sync::atomic::Ordering::SeqCst), 1);
        let replies = proxy.replies.lock().unwrap().clone();
        assert_eq!(
            replies.len(),
            1,
            "must observe upstream response before dropping it"
        );
        assert_eq!(replies[0].0, 200);
        let body: serde_json::Value = serde_json::from_slice(&replies[0].1).unwrap();
        std::fs::write(
            root.join("upstream.json"),
            serde_json::to_vec_pretty(&body).unwrap(),
        )
        .unwrap();
        let committed = body["result"]["id"]
            .as_u64()
            .expect("upstream must ACK append");
        if failover {
            nodes
                .iter_mut()
                .find(|n| n.node_id == leader)
                .unwrap()
                .stop()
                .await;
            let ports: Vec<_> = nodes
                .iter()
                .filter(|n| n.node_id != leader)
                .map(|n| n.port)
                .collect();
            wait_new_leader_on_ports(&ports, leader, Duration::from_secs(40)).await?;
        }
        let survivor = nodes
            .iter()
            .find(|n| !failover || n.node_id != leader)
            .unwrap();
        let live = client(&cluster, survivor, survivor.rpc_port, 0);
        let observed = execute(&live, &recorder, Operation::ReadLogs).await;
        assert_eq!(
            observed,
            Observation::Logs(vec![Log {
                id: committed,
                request: "lost-request".into(),
                message: "original".into()
            }])
        );
        assert_eq!(
            execute(&live, &recorder, append(&live, "original")).await,
            Observation::Applied(Reply::Append(committed))
        );
        assert_eq!(
            execute(&live, &recorder, append(&live, "changed")).await,
            Observation::Applied(Reply::IdempotencyConflict)
        );
        let other = client(&cluster, survivor, survivor.rpc_port, 34);
        let Observation::Applied(Reply::Append(other_id)) =
            execute(&other, &recorder, append(&other, "original")).await
        else {
            panic!("second principal failed")
        };
        assert_ne!(other_id, committed);
        for node in nodes.iter().filter(|n| !failover || n.node_id != leader) {
            let rpc = client(&cluster, node, node.rpc_port, 0);
            assert!(matches!(
                execute(&rpc, &recorder, Operation::ReadLogs).await,
                Observation::Logs(_)
            ));
        }
        recorder.verify(&root.join("history.json"));
        Ok(())
    }
    .await;
    for node in &mut nodes {
        node.stop().await;
    }
    result
}

#[tokio::test]
async fn committed_business_response_lost_on_leader() -> Result<(), String> {
    lost_response(false, false).await
}
#[tokio::test]
async fn committed_business_response_lost_through_follower() -> Result<(), String> {
    lost_response(true, false).await
}
#[tokio::test]
async fn committed_business_response_lost_then_leader_changes() -> Result<(), String> {
    lost_response(true, true).await
}

#[tokio::test]
async fn concurrent_cas_delete_aba_and_strong_reads_have_a_global_history() -> Result<(), String> {
    require_localhost()?;
    let ports = choose_unique_ports(3)?;
    let cluster = format!("history_cas_{}", ports[0]);
    let mut nodes = spawn_three_voter_cluster(&cluster, ports[0], ports[1], ports[2]).await?;
    let root = artifacts("concurrent_history");
    let result = async {
        wait_consistent_leader_on_ports(&ports, Duration::from_secs(40)).await?;
        let recorder = Arc::new(Recorder::new(&root.join("events.jsonl")));
        let first = client(&cluster, &nodes[0], nodes[0].rpc_port, 0);
        let put = |key: &str, value: &str, expected| {
            Operation::Write(Action::Put {
                key: key.into(),
                value: value.into(),
                expected,
            })
        };
        assert_eq!(
            execute(&first, &recorder, put("a", "initial", Some(0))).await,
            Observation::Applied(Reply::Put(1))
        );
        let barrier = Arc::new(tokio::sync::Barrier::new(5));
        let mut tasks = tokio::task::JoinSet::new();
        let seed = regression_seed()?.unwrap_or(42);
        let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
        let mut operations = vec![
            put("a", "left", Some(1)),
            put("a", "right", Some(1)),
            put("b", "cross-key", Some(0)),
            Operation::ReadMeta,
            Operation::ReadLogs,
        ];
        operations.shuffle(&mut rng);
        let mut schedule = Vec::new();
        for operation in operations {
            let node = rng.next_u64() as usize % 3;
            let delay_ms = rng.next_u64() % 8;
            schedule
                .push(serde_json::json!({"node":node+1,"delay_ms":delay_ms,"operation":operation}));
            let client = client(&cluster, &nodes[node], nodes[node].rpc_port, 0);
            let barrier = barrier.clone();
            let recorder = recorder.clone();
            tasks.spawn(async move {
                barrier.wait().await;
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                execute(&client, &recorder, operation).await
            });
        }
        let mut conflicts = 0;
        while let Some(result) = tasks.join_next().await {
            let observation = result.map_err(|e| e.to_string())?;
            assert_ne!(observation, Observation::Unknown);
            if observation == Observation::VersionConflict {
                conflicts += 1;
            }
        }
        assert_eq!(conflicts, 1);
        let Observation::Meta { items, .. } = execute(&first, &recorder, Operation::ReadMeta).await
        else {
            panic!("meta read failed")
        };
        let old = items["a"].clone();
        assert_eq!(
            execute(
                &first,
                &recorder,
                Operation::Write(Action::Delete {
                    key: "a".into(),
                    expected: Some(old.revision)
                })
            )
            .await,
            Observation::Applied(Reply::Delete(Some(old)))
        );
        assert!(matches!(
            execute(&first, &recorder, put("a", "recreated", Some(0))).await,
            Observation::Applied(Reply::Put(_))
        ));
        assert_eq!(
            execute(&first, &recorder, put("a", "stale", Some(1))).await,
            Observation::VersionConflict
        );
        for node in &nodes {
            let reader = client(&cluster, node, node.rpc_port, 0);
            assert!(matches!(
                execute(&reader, &recorder, Operation::ReadMeta).await,
                Observation::Meta { .. }
            ));
        }
        recorder.verify(&root.join("history.json"));
        std::fs::write(
            root.join("seed-receipt.json"),
            serde_json::to_vec(&serde_json::json!({
                "kind":"history", "seed":seed, "schedule":schedule, "status":"passed"
            }))
            .unwrap(),
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }
    .await;
    for node in &mut nodes {
        node.stop().await;
    }
    result
}

async fn wait_partition_ready(nodes: &[TestNode]) -> Result<(), String> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let http = reqwest::Client::new();
    for node in nodes {
        loop {
            let response = tokio::time::timeout_at(
                deadline,
                http.get(format!(
                    "http://127.0.0.1:{}{}",
                    node.admin_port,
                    klog::health::READY_PATH
                ))
                .send_signed(),
            )
            .await
            .map_err(|_| "partition fixture readiness deadline exceeded")?
            .map_err(|e| e.to_string())?;
            let status = response.status();
            let report: klog::health::KLogHealthReport =
                tokio::time::timeout_at(deadline, response.json())
                    .await
                    .map_err(|_| "partition fixture readiness body deadline exceeded")?
                    .map_err(|e| e.to_string())?;
            if status.is_success() && report.ready == Some(true) && report.write_ready {
                break;
            }
            if status != reqwest::StatusCode::SERVICE_UNAVAILABLE
                || !report.live
                || tokio::time::Instant::now() >= deadline
            {
                return Err(format!(
                    "partition fixture unavailable: {status} {report:?}"
                ));
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }
    Ok(())
}

async fn recovered_logs<F, Fut>(
    budget: Duration,
    delay: Duration,
    mut read: F,
) -> Result<(), String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Observation>,
{
    let deadline = tokio::time::Instant::now() + budget;
    for attempt in 0..5 {
        let observation = tokio::time::timeout_at(deadline, read())
            .await
            .map_err(|_| "partition recovery read deadline exceeded")?;
        match observation {
            Observation::Logs(_) => return Ok(()),
            Observation::Unknown if attempt < 4 => {
                tokio::time::sleep_until((tokio::time::Instant::now() + delay).min(deadline)).await;
            }
            other => {
                return Err(format!(
                    "partition recovery read did not converge: {other:?}"
                ));
            }
        }
    }
    unreachable!()
}

#[tokio::test]
async fn partition_recovery_reads_bound_attempts_and_reject_wrong_observations() {
    let mut calls = 0;
    recovered_logs(Duration::from_secs(1), Duration::ZERO, || {
        calls += 1;
        std::future::ready(if calls == 3 {
            Observation::Logs(vec![])
        } else {
            Observation::Unknown
        })
    })
    .await
    .unwrap();
    assert_eq!(calls, 3);
    calls = 0;
    assert!(
        recovered_logs(Duration::from_secs(1), Duration::ZERO, || {
            calls += 1;
            std::future::ready(Observation::Unknown)
        })
        .await
        .is_err()
    );
    assert_eq!(calls, 5);
    calls = 0;
    assert!(
        recovered_logs(Duration::from_secs(1), Duration::ZERO, || {
            calls += 1;
            std::future::ready(Observation::VersionConflict)
        })
        .await
        .is_err()
    );
    assert_eq!(calls, 1);
    assert!(
        recovered_logs(
            Duration::from_millis(5),
            Duration::ZERO,
            std::future::pending
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn isolated_leader_refuses_strong_reads_and_recovers_without_restart() -> Result<(), String> {
    require_localhost()?;
    let ports = choose_unique_ports(6)?;
    let cluster = format!("history_partition_{}", ports[0]);
    let mut proxies = Vec::new();
    for i in 0..3 {
        proxies.push(fault_proxy::RaftProxy::start(ports[i + 3], ports[i]).await?);
    }
    let mut nodes =
        vec![spawn_node_with_raft_proxy(1, ports[0], &cluster, true, &[], ports[3]).await?];
    wait_single_node_leader(ports[0], 1, Duration::from_secs(20)).await?;
    for i in 1..3 {
        nodes.push(
            spawn_node_with_raft_proxy(
                i as u64 + 1,
                ports[i],
                &cluster,
                false,
                &[format!("127.0.0.1:{}", ports[0])],
                ports[i + 3],
            )
            .await?,
        );
    }
    let root = artifacts("partition_history");
    let recorder = Recorder::new(&root.join("events.jsonl"));
    let result = async {
        wait_cluster_voters(&ports[..3], &[1, 2, 3], Duration::from_secs(30)).await?;
        let leader = wait_consistent_leader_on_ports(&ports[..3], Duration::from_secs(30)).await?;
        wait_partition_ready(&nodes).await?;
        let node = nodes.iter().find(|n| n.node_id == leader).unwrap();
        let rpc = client(&cluster, node, node.rpc_port, 0);
        assert!(matches!(
            execute(&rpc, &recorder, append(&rpc, "original")).await,
            Observation::Applied(Reply::Append(_))
        ));
        assert!(matches!(
            execute(&rpc, &recorder, Operation::ReadLogs).await,
            Observation::Logs(_)
        ));
        for proxy in &proxies {
            proxy.set_enabled(false);
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(
            execute(&rpc, &recorder, Operation::ReadLogs).await,
            Observation::Unknown
        );
        assert_eq!(
            execute(&rpc, &recorder, Operation::ReadMeta).await,
            Observation::Unknown
        );
        for proxy in &proxies {
            proxy.set_enabled(true);
        }
        wait_consistent_leader_on_ports(&ports[..3], Duration::from_secs(30)).await?;
        wait_partition_ready(&nodes).await?;
        for node in &nodes {
            let rpc = client(&cluster, node, node.rpc_port, 0);
            recovered_logs(Duration::from_secs(15), Duration::from_secs(1), || {
                execute(&rpc, &recorder, Operation::ReadLogs)
            })
            .await?;
        }
        recorder.verify(&root.join("history.json"));
        Ok(())
    }
    .await;
    for proxy in &proxies {
        proxy.set_enabled(true);
    }
    for node in &mut nodes {
        node.stop().await;
    }
    result
}

#[tokio::test]
async fn handwritten_rest_and_json_rpc_fixtures_match_client_reads_and_retries()
-> Result<(), String> {
    require_localhost()?;
    let ports = choose_unique_ports(3)?;
    let cluster = format!("history_wire_{}", ports[0]);
    let mut nodes = spawn_three_voter_cluster(&cluster, ports[0], ports[1], ports[2]).await?;
    let root = artifacts("wire_fixtures");
    let result = async {
        let leader = wait_consistent_leader_on_ports(&ports, Duration::from_secs(40)).await?;
        let follower = nodes.iter().find(|n| n.node_id != leader).unwrap();
        let http = reqwest::Client::new();
        let rpc = client(&cluster, follower, follower.rpc_port, 0);
        let raw = r#"{"message":"wire 中文", "request_id":"wire-fixture", "timestamp":7, "node_id":9, "level":"WARN", "source":"fixture", "attrs":{"kind":"literal","区域":"测试"}}"#;
        std::fs::write(root.join("request.json"), raw).unwrap();
        let body: serde_json::Value = serde_json::from_str(raw).unwrap();
        let response = http.post(format!("http://127.0.0.1:{}/klog/data/append", follower.rpc_port)).header("content-type", "application/json").body(raw).send_signed().await.map_err(|e| e.to_string())?;
        assert_eq!(response.status().as_u16(), 200);
        let rest: serde_json::Value = response.json().await.map_err(|e| e.to_string())?;
        let envelope = serde_json::json!({"jsonrpc":"2.0", "method":"klog.log.append", "params":body, "id":11});
        let response = http.post(format!("http://127.0.0.1:{}/klog/rpc", follower.rpc_port)).json(&envelope).send_signed().await.map_err(|e| e.to_string())?;
        let repeated: serde_json::Value = response.json().await.map_err(|e| e.to_string())?;
        assert_eq!(repeated["result"]["id"], rest["id"]);
        let typed = rpc.rpc.append_log(serde_json::from_value(body.clone()).unwrap()).await.map_err(|e| e.to_string())?;
        assert_eq!(typed.id, rest["id"].as_u64().unwrap());
        let typed_page = rpc.rpc.query_log(KLogQueryRequest { strong_read: Some(true), ..Default::default() }).await.map_err(|e| e.to_string())?;
        assert_eq!(typed_page.items.len(), 1);
        let response = http.get(format!("http://127.0.0.1:{}/klog/data/query?strong_read=true", follower.rpc_port)).send_signed().await.map_err(|e| e.to_string())?;
        let page: serde_json::Value = response.json().await.map_err(|e| e.to_string())?;
        assert_eq!(page["items"].as_array().unwrap().len(), 1);
        for field in ["message", "request_id", "timestamp", "node_id", "level", "source", "attrs"] {
            assert_eq!(page["items"][0][field], body[field], "REST field {field}");
            assert_eq!(serde_json::to_value(&typed_page.items[0]).unwrap()[field], body[field], "client field {field}");
        }
        std::fs::write(root.join("responses.json"), serde_json::to_vec_pretty(&serde_json::json!({"rest_append":rest, "json_rpc_retry":repeated, "rest_query":page, "client_query":typed_page})).unwrap()).unwrap();
        Ok(())
    }.await;
    for node in &mut nodes {
        node.stop().await;
    }
    result
}
