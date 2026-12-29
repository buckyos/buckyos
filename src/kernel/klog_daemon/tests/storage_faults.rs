mod common;

#[cfg(target_os = "linux")]
mod linux {
    use super::common::*;
    use klog::health::{KLogHealthReport, READY_PATH};
    use klog::network::{KLogAppendRequest, KLogQueryRequest};
    use serde_json::Value;
    use std::collections::BTreeMap;
    use std::fs;
    use std::io::Write;
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    fn string(error: impl std::fmt::Display) -> String {
        error.to_string()
    }

    fn volume() -> Result<PathBuf, String> {
        let Some(proof) = std::env::var_os("KLOG_FAULT_PROOF") else {
            return Err("KLOG_TEST_NOT_RUN: use tools/run_storage_faults.py --run for an isolated ext4 volume".into());
        };
        let proof: Value =
            serde_json::from_slice(&fs::read(proof).map_err(string)?).map_err(string)?;
        let volume = PathBuf::from(proof["volume"].as_str().ok_or("missing volume")?);
        let info = fs::symlink_metadata(&volume).map_err(string)?;
        if info.file_type().is_symlink()
            || info.dev() != proof["device_id"].as_u64().ok_or("missing device")?
            || info.dev()
                == fs::metadata(volume.parent().ok_or("missing parent")?)
                    .map_err(string)?
                    .dev()
            || proof["image_bytes"] != 128 * 1024 * 1024
        {
            return Err("refusing storage fault on an unverified device".into());
        }
        for name in ["mnt", "net", "pid"] {
            if fs::read_link(format!("/proc/self/ns/{name}"))
                .map_err(string)?
                .to_string_lossy()
                != proof["namespaces"][name]
                    .as_str()
                    .ok_or("missing namespace")?
            {
                return Err("namespace proof mismatch".into());
            }
        }
        let status = fs::read_to_string("/proc/self/status").map_err(string)?;
        let uid = status
            .lines()
            .find(|line| line.starts_with("Uid:"))
            .ok_or("missing uid")?
            .split_whitespace()
            .nth(2)
            .ok_or("missing effective uid")?;
        if uid == "0" {
            return Err("daemon tests must run without root privileges".into());
        }
        Ok(volume)
    }

    fn copy_tree(source: &Path, target: &Path) -> Result<(), String> {
        fs::create_dir(target).map_err(string)?;
        for entry in fs::read_dir(source).map_err(string)? {
            let entry = entry.map_err(string)?;
            let kind = entry.file_type().map_err(string)?;
            if kind.is_dir() {
                copy_tree(&entry.path(), &target.join(entry.file_name()))?;
            } else if kind.is_file() {
                fs::copy(entry.path(), target.join(entry.file_name())).map_err(string)?;
            } else {
                return Err("unexpected non-regular state file".into());
            }
        }
        Ok(())
    }

    fn fill(path: &Path) -> Result<(u64, String), String> {
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(path)
            .map_err(string)?;
        let chunk = [0x5au8; 64 * 1024];
        let mut written = 0;
        while written < 128 * 1024 * 1024 {
            let outcome = file.write_all(&chunk).and_then(|()| file.sync_data());
            if let Err(error) = outcome {
                if error.raw_os_error() == Some(28) {
                    return Ok((written, error.to_string()));
                }
                return Err(format!("fill failed without ENOSPC: {error}"));
            }
            written += chunk.len() as u64;
        }
        Err("bounded filler reached 128 MiB without ENOSPC; refusing more writes".into())
    }

    fn request(index: u64) -> KLogAppendRequest {
        KLogAppendRequest {
            message: format!("enospc-{index}:{}", "x".repeat(8192)),
            request_id: Some(format!("enospc-{index}")),
            timestamp: None,
            node_id: None,
            level: None,
            source: Some("storage-fault".into()),
            attrs: None,
        }
    }

    async fn read_all(node: &TestNode) -> Result<BTreeMap<u64, String>, String> {
        let client = security::rpc_client(&format!("127.0.0.1:{}", node.rpc_port), 9010);
        let mut start = 0;
        let mut rows = BTreeMap::new();
        loop {
            let page = client
                .query_log(KLogQueryRequest {
                    start_id: Some(start),
                    limit: Some(64),
                    ..Default::default()
                })
                .await
                .map_err(string)?;
            if page.items.is_empty() {
                return Ok(rows);
            }
            for row in page.items {
                if row.id < start || rows.insert(row.id, row.message).is_some() {
                    return Err("duplicate/out-of-order recovery row".into());
                }
                start = row.id + 1;
            }
        }
    }

    #[tokio::test]
    #[ignore = "requires the isolated storage fault entrypoint"]
    async fn enospc_follower_fatal_preserves_quorum_and_recovers_all_acknowledged_data()
    -> Result<(), String> {
        let volume = volume()?;
        require_localhost()?;
        let ports = choose_unique_ports(3)?;
        let cluster = format!("enospc_{}", ports[0]);
        let mut nodes = spawn_three_voter_cluster(&cluster, ports[0], ports[1], ports[2]).await?;
        let leader = wait_consistent_leader_on_ports(&ports, Duration::from_secs(30)).await?;
        let leader_index = nodes.iter().position(|n| n.node_id == leader).unwrap();
        let victim = nodes.iter().position(|n| n.node_id != leader).unwrap();
        nodes[victim].stop().await;
        let target = volume.join("victim-data");
        copy_tree(&nodes[victim].data_dir, &target)?;
        let mut config: toml::Value =
            toml::from_str(&fs::read_to_string(&nodes[victim].config_path).map_err(string)?)
                .map_err(string)?;
        let storage = config["storage"].as_table_mut().unwrap();
        storage.insert(
            "data_dir".into(),
            target.to_string_lossy().to_string().into(),
        );
        storage.insert(
            "disk".into(),
            toml::Value::Table(toml::map::Map::from_iter([
                ("min_free_bytes".into(), 1048576.into()),
                ("resume_free_bytes".into(), 2097152.into()),
            ])),
        );
        storage.insert(
            "snapshots".into(),
            toml::Value::Table(toml::map::Map::from_iter([
                ("max_snapshot_bytes".into(), 16777216.into()),
                ("max_temporary_bytes".into(), 67108864.into()),
            ])),
        );
        config
            .as_table_mut()
            .unwrap()
            .entry("raft")
            .or_insert_with(|| toml::Value::Table(Default::default()))
            .as_table_mut()
            .unwrap()
            .insert("snapshot_policy".into(), "since_last:1000000".into());
        fs::write(
            &nodes[victim].config_path,
            toml::to_string(&config).map_err(string)?,
        )
        .map_err(string)?;
        nodes[victim].data_dir = target;
        restart_node(&mut nodes[victim]).await?;
        wait_consistent_leader_on_ports(&ports, Duration::from_secs(30)).await?;
        let client =
            security::rpc_client(&format!("127.0.0.1:{}", nodes[leader_index].rpc_port), 9001);
        let mut expected = BTreeMap::new();
        let first = client.append_log(request(1)).await.map_err(string)?.id;
        expected.insert(first, request(1).message);
        let until = Instant::now() + Duration::from_secs(20);
        while read_all(&nodes[victim]).await? != expected {
            if Instant::now() > until {
                return Err("victim failed to catch up before fault".into());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let identity = fs::read(nodes[victim].data_dir.join("identity.json")).map_err(string)?;
        let filler = volume.join("filler.bin");
        let fill_path = filler.clone();
        let (filled_bytes, os_error) = tokio::task::spawn_blocking(move || fill(&fill_path))
            .await
            .map_err(string)??;
        let mut next = 2;
        let deadline = Instant::now() + Duration::from_secs(40);
        let exit = loop {
            let id = client.append_log(request(next)).await.map_err(string)?.id;
            expected.insert(id, request(next).message);
            next += 1;
            if let Some(exit) = nodes[victim].child.try_wait().map_err(string)? {
                break exit;
            }
            if next > 512 || Instant::now() > deadline {
                return Err("ENOSPC follower did not enter Fatal and exit".into());
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        };
        if exit.success() {
            return Err("storage failure incorrectly exited successfully".into());
        }
        let log = fs::read_to_string(nodes[victim].config_path.with_extension("daemon.log"))
            .map_err(string)?;
        if !log.contains("No space left on device") || !log.to_lowercase().contains("fatal") {
            return Err("daemon log did not confirm real ENOSPC and Raft Fatal".into());
        }
        for index in next..next + 8 {
            let id = client.append_log(request(index)).await.map_err(string)?.id;
            expected.insert(id, request(index).message);
        }
        fs::remove_file(&filler).map_err(string)?;
        restart_node(&mut nodes[victim]).await?;
        let deadline = Instant::now() + Duration::from_secs(40);
        loop {
            if read_all(&nodes[victim])
                .await
                .is_ok_and(|actual| actual == expected)
            {
                break;
            }
            if Instant::now() > deadline {
                return Err("restarted follower did not recover all acknowledged contents".into());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if fs::read(nodes[victim].data_dir.join("identity.json")).map_err(string)? != identity {
            return Err("identity changed during recovery".into());
        }
        let health: KLogHealthReport = reqwest::Client::new()
            .get(format!(
                "http://127.0.0.1:{}{READY_PATH}",
                nodes[victim].admin_port
            ))
            .send_signed()
            .await
            .map_err(string)?
            .json()
            .await
            .map_err(string)?;
        if health.ready != Some(true) {
            return Err(format!("recovered follower is not ready: {health:?}"));
        }
        if client.append_log(request(1)).await.map_err(string)?.id != first {
            return Err("dedup result changed after recovery".into());
        }
        for (index, node) in nodes.iter().enumerate() {
            if read_all(node).await? != expected {
                return Err(format!("history mismatch on node {index}"));
            }
        }
        let evidence = serde_json::json!({"status":"passed", "fault":"ENOSPC", "filled_bytes":filled_bytes, "os_error":os_error, "victim_node_id":nodes[victim].node_id, "victim_exit_code":exit.code(), "acknowledged_entries_verified":expected.len(), "identity_preserved":true, "dedup_preserved":true, "quorum_writes_during_fault":8});
        println!("KLOG_STORAGE_FAULT_RESULT: {evidence}");
        for node in &mut nodes {
            node.stop().await;
        }
        Ok(())
    }
}

#[cfg(not(target_os = "linux"))]
#[test]
#[ignore = "requires Linux storage fault isolation"]
fn enospc_requires_linux_isolation() {
    panic!("KLOG_TEST_NOT_RUN: isolated storage fault drill requires Linux");
}
