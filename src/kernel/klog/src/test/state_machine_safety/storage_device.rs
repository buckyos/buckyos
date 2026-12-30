use super::*;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;

fn proof(fault: &str, location: &str) -> anyhow::Result<(PathBuf, PathBuf)> {
    let file = std::env::var_os("KLOG_FAULT_PROOF").ok_or_else(|| {
        anyhow::anyhow!("KLOG_TEST_NOT_RUN: use tools/run_storage_faults.py --fault {fault} --location {location} --run")
    })?;
    let proof: serde_json::Value = serde_json::from_slice(&std::fs::read(file)?)?;
    anyhow::ensure!(
        proof["fault"] == fault
            && proof["location"] == location
            && proof["image_bytes"] == 128 * 1024 * 1024
    );
    let volume = PathBuf::from(
        proof["volume"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("missing volume"))?,
    );
    let control = PathBuf::from(
        proof["control"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("missing controller"))?,
    );
    anyhow::ensure!(volume.parent() == Some(control.as_path()));
    let metadata = std::fs::symlink_metadata(&volume)?;
    anyhow::ensure!(!metadata.file_type().is_symlink() && metadata.uid() != 0);
    anyhow::ensure!(Some(metadata.dev()) == proof["device_id"].as_u64());
    anyhow::ensure!(metadata.dev() != std::fs::metadata(&control)?.dev());
    for name in ["mnt", "net", "pid"] {
        anyhow::ensure!(
            std::fs::read_link(format!("/proc/self/ns/{name}"))?.to_string_lossy()
                == proof["namespaces"][name].as_str().unwrap()
        );
    }
    Ok((volume, control))
}

async fn control(root: &Path, sequence: u64, action: &str) -> anyhow::Result<serde_json::Value> {
    let temporary = root.join("control-request.pending");
    std::fs::write(
        &temporary,
        serde_json::to_vec(&serde_json::json!({"sequence":sequence, "action":action}))?,
    )?;
    std::fs::rename(temporary, root.join("control-request.json"))?;
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            if let Ok(bytes) = std::fs::read(root.join("control-response.json")) {
                let reply: serde_json::Value = serde_json::from_slice(&bytes)?;
                if reply["sequence"] == sequence {
                    anyhow::ensure!(reply["status"] == "passed" && reply["action"] == action);
                    println!("DEVICE_FAULT {reply}");
                    return Ok(reply);
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await?
}

#[tokio::test]
#[ignore = "requires an isolated owned ext4 device and privileged controller"]
async fn isolated_state_sst_eio_and_recovery() -> anyhow::Result<()> {
    let (volume, controller) = proof("eio", "state")?;
    let root = unique_test_path("state_sst_eio");
    std::fs::create_dir_all(&root)?;
    anyhow::ensure!(std::fs::metadata(&root)?.dev() != std::fs::metadata(&volume)?.dev());
    let path = volume.join("db");
    {
        let (mut target, manager) = machine(
            Box::new(rocks(&path, RocksDbSnapshotMode::Checkpoint)?),
            &root,
        )
        .await?;
        target
            .apply([
                entry(1, EntryPayload::Membership(sample_membership(1))),
                append(2, 1, "acknowledged", 100),
                put(3, "before", None),
            ])
            .await?;
        target.build_snapshot().await?;
        let mut logs = RocksDbLogStorage::open(root.join("raft"))
            .map_err(anyhow::Error::msg)?
            .with_state_machine(target.clone());
        logs.append_entries_for_test([
            entry(3, EntryPayload::Blank),
            append(4, 2, "pending", 101),
            put(5, "after", Some(1)),
        ])
        .await?;
        logs.purge(entry(3, EntryPayload::Blank).log_id).await?;
        let mut purger = logs.clone();
        let mut pending =
            tokio::spawn(async move { purger.purge(entry(5, EntryPayload::Blank).log_id).await });
        assert!(
            tokio::time::timeout(Duration::from_millis(30), &mut pending)
                .await
                .is_err()
        );
        let injected = control(&controller, 1, "inject").await?;
        assert_eq!(injected["errno"], 5);
        assert!(injected["probe_file"].as_str().unwrap().ends_with(".sst"));
        let failure =
            target.build_snapshot().await.err().ok_or_else(|| {
                anyhow::anyhow!("state snapshot unexpectedly succeeded under EIO")
            })?;
        println!("STATE_SNAPSHOT_ERROR {failure}");
        assert!(
            tokio::time::timeout(Duration::from_secs(2), pending)
                .await??
                .is_err()
        );
        assert_eq!(
            logs.get_log_state()
                .await?
                .last_purged_log_id
                .unwrap()
                .index,
            3
        );
        assert_eq!(logs.try_get_log_entries(4..6).await?.len(), 2);
        assert_eq!(manager.get_meta_entry("key").await?.unwrap().revision, 1);
    }
    control(&controller, 2, "repair").await?;
    {
        let (mut target, manager) = machine(
            Box::new(rocks(&path, RocksDbSnapshotMode::Checkpoint)?),
            &root,
        )
        .await?;
        assert_eq!(target.applied_state().await?.0.unwrap().index, 3);
        assert_eq!(
            manager.get_meta_entry("key").await?.unwrap().value,
            "before"
        );
        let expected: Vec<_> = ["acknowledged"]
            .into_iter()
            .enumerate()
            .map(|(index, request)| KLogEntry {
                id: index as u64 + 1,
                timestamp: u64::MAX,
                node_id: 1,
                request_id: Some(request.into()),
                level: Default::default(),
                source: None,
                attrs: Default::default(),
                message: "message".into(),
            })
            .collect();
        assert_eq!(manager.query_entries(KLogQuery::default()).await?, expected);
        let mut logs = RocksDbLogStorage::open(root.join("raft"))
            .map_err(anyhow::Error::msg)?
            .with_state_machine(target.clone());
        let entries = logs.try_get_log_entries(4..6).await?;
        assert_eq!(entries.len(), 2);
        target.apply(entries).await?;
        let replies = target
            .apply([
                append(6, 3, "acknowledged", 100),
                append(7, 3, "pending", 101),
                put(8, "stale", Some(1)),
            ])
            .await?;
        assert!(matches!(replies[0], KLogResponse::AppendOk { id: 1 }));
        assert!(matches!(replies[1], KLogResponse::AppendOk { id: 2 }));
        assert!(matches!(replies[2], KLogResponse::MetaConflict { .. }));
        let expected: Vec<_> = ["acknowledged", "pending"]
            .into_iter()
            .enumerate()
            .map(|(index, request)| KLogEntry {
                id: index as u64 + 1,
                timestamp: u64::MAX,
                node_id: 1,
                request_id: Some(request.into()),
                level: Default::default(),
                source: None,
                attrs: Default::default(),
                message: "message".into(),
            })
            .collect();
        assert_eq!(manager.query_entries(KLogQuery::default()).await?, expected);
        assert_eq!(manager.get_meta_entry("key").await?.unwrap().revision, 2);
        logs.purge(entry(5, EntryPayload::Blank).log_id).await?;
        assert!(logs.try_get_log_entries(0..6).await?.is_empty());
        assert_eq!(
            target
                .build_snapshot()
                .await?
                .meta
                .last_log_id
                .unwrap()
                .index,
            8
        );
    }
    {
        let (mut target, manager) = machine(
            Box::new(rocks(&path, RocksDbSnapshotMode::Checkpoint)?),
            &root,
        )
        .await?;
        assert_eq!(target.applied_state().await?.0.unwrap().index, 8);
        assert_eq!(manager.query_entries(KLogQuery::default()).await?.len(), 2);
        assert_eq!(manager.get_meta_entry("key").await?.unwrap().revision, 2);
    }
    std::fs::remove_dir_all(root)?;
    Ok(())
}

fn synchronous_control(
    root: &Path,
    sequence: u64,
    action: &str,
) -> std::io::Result<serde_json::Value> {
    let pending = root.join("control-request.pending");
    std::fs::write(
        &pending,
        serde_json::to_vec(&serde_json::json!({"sequence":sequence,"action":action}))?,
    )?;
    std::fs::rename(pending, root.join("control-request.json"))?;
    let deadline = std::time::Instant::now() + Duration::from_secs(45);
    while std::time::Instant::now() < deadline {
        if let Ok(bytes) = std::fs::read(root.join("control-response.json")) {
            let reply: serde_json::Value = serde_json::from_slice(&bytes)?;
            if reply["sequence"] == sequence {
                if reply["status"] != "passed" || reply["action"] != action {
                    return Err(std::io::Error::other("device controller rejected request"));
                }
                return Ok(reply);
            }
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Err(std::io::Error::other("device controller deadline expired"))
}

async fn device_phase(location: &str, fault: &str) -> anyhow::Result<()> {
    use crate::snapshot_io::{SnapshotLimits, SnapshotResources};
    use tokio::io::{AsyncSeekExt, AsyncWriteExt};
    let (volume, controller) = proof(fault, location)?;
    let root = unique_test_path("device_phase");
    std::fs::create_dir_all(&root)?;
    let mode = RocksDbSnapshotMode::Checkpoint;
    let (mut source, _) = machine(
        Box::new(rocks(&root.join("source-db"), mode)?),
        &root.join("source"),
    )
    .await?;
    storage_midflight::seed(&mut source, true).await?;
    let mut snapshot = source.build_snapshot().await?;
    let target_db = if matches!(location, "receive" | "stage" | "publish") {
        root.join("target-db")
    } else {
        volume.join("db")
    };
    let snapshots = if matches!(location, "receive" | "stage" | "publish") {
        volume.join("snapshots")
    } else {
        root.join("snapshots")
    };
    let limits = SnapshotLimits {
        max_snapshot_bytes: 16 * 1024 * 1024,
        max_temporary_bytes: 128 * 1024 * 1024,
    };
    let stage = match (fault, location) {
        ("eio", "archive") => "archive-sync",
        ("eio", "receive") => "receive-sync",
        ("eio", "extract") => "extract-sync",
        ("eio", "generation") => "generation-sync",
        ("enospc-race", "archive") => "archive-write",
        ("enospc-race", "receive") => "receive-write",
        ("enospc-race", "extract") => "extract-write",
        ("enospc-race", "generation") => "pointer-create",
        ("eio", "publish") => "publish-sync",
        ("eio", "stage") => "stage-sync",
        ("enospc-race", "publish") => "publish-write",
        ("enospc-race", "stage") => "stage-write",
        _ => anyhow::bail!("unsupported device phase"),
    };
    let newer = matches!(location, "archive" | "publish");
    let original_pointer;
    {
        let quota = SnapshotResources::new(limits).map_err(anyhow::Error::msg)?;
        let store = RocksDbStateStore::open_with_resources(&target_db, mode, true, quota.clone())
            .map_err(anyhow::Error::msg)?;
        let manager = Arc::new(KLogStateStoreManager::new(Arc::new(Box::new(store))).await?);
        let mut target = KLogStateMachine::new(
            manager.clone(),
            Arc::new(SnapshotManager::with_resources(
                snapshots.clone(),
                quota.clone(),
            )),
        )
        .await?;
        storage_midflight::seed(&mut target, false).await?;
        let previous = target.build_snapshot().await?;
        original_pointer = std::fs::read(target_db.join("CURRENT_STATE"))?;
        let mut logs = RocksDbLogStorage::open(root.join("raft"))
            .map_err(anyhow::Error::msg)?
            .with_state_machine(target.clone());
        logs.append_entries_for_test([
            entry(3, EntryPayload::Blank),
            append(4, 2, "second", 101),
            put(5, "after", Some(1)),
        ])
        .await?;
        logs.purge(entry(3, EntryPayload::Blank).log_id).await?;
        if newer {
            target
                .apply([append(4, 2, "second", 101), put(5, "after", Some(1))])
                .await?;
        }
        let controller_path = controller.clone();
        quota.gate_after_io(
            stage,
            if stage.ends_with("write") { 64 } else { 1 },
            move |gate| {
                let mut evidence = serde_json::to_value(gate)?;
                evidence["pid"] = std::process::id().into();
                std::fs::write(
                    controller_path.join("io-gate.json"),
                    serde_json::to_vec(&evidence)?,
                )?;
                synchronous_control(&controller_path, 1, "inject")?;
                Ok(())
            },
        );
        let error = if newer {
            target.build_snapshot().await.err().map(|e| e.to_string())
        } else {
            snapshot.snapshot.rewind().await?;
            let mut input = target.begin_receiving_snapshot().await?;
            let copied = async {
                tokio::io::copy(&mut snapshot.snapshot, &mut input).await?;
                input.flush().await?;
                input.rewind().await?;
                Ok::<_, std::io::Error>(())
            }
            .await;
            match copied {
                Err(error) => {
                    drop(input);
                    Some(error.to_string())
                }
                Ok(_) => target
                    .install_snapshot(&snapshot.meta, input)
                    .await
                    .err()
                    .map(|e| e.to_string()),
            }
        }
        .ok_or_else(|| {
            anyhow::anyhow!("device failure unexpectedly succeeded: {location}/{fault}")
        })?;
        assert!(quota.io_gate().hit);
        println!("DEVICE_PHASE_ERROR location={location} fault={fault} gate={stage}: {error}");
        assert!(
            if fault == "eio" {
                error.contains("Input/output error") || error.contains("os error 5")
            } else {
                error.contains("No space left") || error.contains("os error 28")
            },
            "wrong storage error: {error}"
        );
        assert_eq!(
            logs.get_log_state()
                .await?
                .last_purged_log_id
                .unwrap()
                .index,
            3
        );
        assert_eq!(logs.try_get_log_entries(4..6).await?.len(), 2);
        assert!(!matches!(
            tokio::time::timeout(
                Duration::from_millis(100),
                logs.purge(entry(5, EntryPayload::Blank).log_id)
            )
            .await,
            Ok(Ok(()))
        ));
        assert_eq!(
            logs.get_log_state()
                .await?
                .last_purged_log_id
                .unwrap()
                .index,
            3
        );
        drop(previous);
    }
    control(&controller, 2, "repair").await?;
    assert_eq!(
        std::fs::read(target_db.join("CURRENT_STATE"))?,
        original_pointer
    );
    {
        let quota = SnapshotResources::new(limits).map_err(anyhow::Error::msg)?;
        let store = RocksDbStateStore::open_with_resources(&target_db, mode, true, quota.clone())
            .map_err(anyhow::Error::msg)?;
        let manager = Arc::new(KLogStateStoreManager::new(Arc::new(Box::new(store))).await?);
        let mut target = KLogStateMachine::new(
            manager.clone(),
            Arc::new(SnapshotManager::with_resources(snapshots, quota.clone())),
        )
        .await?;
        storage_midflight::verify(&mut target, &manager, newer).await?;
        if !newer {
            snapshot.snapshot.rewind().await?;
            let mut input = target.begin_receiving_snapshot().await?;
            tokio::io::copy(&mut snapshot.snapshot, &mut input).await?;
            input.flush().await?;
            input.rewind().await?;
            target.install_snapshot(&snapshot.meta, input).await?;
        }
        storage_midflight::verify(&mut target, &manager, true).await?;
        let replies = target
            .apply([append(6, 3, "second", 101), put(7, "stale", Some(1))])
            .await?;
        assert!(matches!(replies[0], KLogResponse::AppendOk { id: 2 }));
        assert!(matches!(replies[1], KLogResponse::MetaConflict { .. }));
        let mut logs = RocksDbLogStorage::open(root.join("raft"))
            .map_err(anyhow::Error::msg)?
            .with_state_machine(target.clone());
        logs.purge(entry(5, EntryPayload::Blank).log_id).await?;
        assert!(logs.try_get_log_entries(0..6).await?.is_empty());
        assert_eq!(std::fs::read_dir(target_db.join("generations"))?.count(), 1);
        assert_eq!(
            std::fs::read_dir(target_db.join(".snapshot-work"))?.count(),
            0
        );
    }
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires an isolated owned ext4 device and privileged controller"]
async fn isolated_archive_eio() -> anyhow::Result<()> {
    device_phase("archive", "eio").await
}

#[tokio::test]
#[ignore = "requires an isolated owned ext4 device and privileged controller"]
async fn isolated_receive_eio() -> anyhow::Result<()> {
    device_phase("receive", "eio").await
}

#[tokio::test]
#[ignore = "requires an isolated owned ext4 device and privileged controller"]
async fn isolated_extract_eio() -> anyhow::Result<()> {
    device_phase("extract", "eio").await
}

#[tokio::test]
#[ignore = "requires an isolated owned ext4 device and privileged controller"]
async fn isolated_generation_eio() -> anyhow::Result<()> {
    device_phase("generation", "eio").await
}

#[tokio::test]
#[ignore = "requires an isolated owned ext4 device and privileged controller"]
async fn isolated_archive_enospc_race() -> anyhow::Result<()> {
    device_phase("archive", "enospc-race").await
}

#[tokio::test]
#[ignore = "requires an isolated owned ext4 device and privileged controller"]
async fn isolated_receive_enospc_race() -> anyhow::Result<()> {
    device_phase("receive", "enospc-race").await
}

#[tokio::test]
#[ignore = "requires an isolated owned ext4 device and privileged controller"]
async fn isolated_extract_enospc_race() -> anyhow::Result<()> {
    device_phase("extract", "enospc-race").await
}

#[tokio::test]
#[ignore = "requires an isolated owned ext4 device and privileged controller"]
async fn isolated_generation_enospc_race() -> anyhow::Result<()> {
    device_phase("generation", "enospc-race").await
}

#[tokio::test]
#[ignore = "requires an isolated owned ext4 device and privileged controller"]
async fn isolated_publish_eio() -> anyhow::Result<()> {
    device_phase("publish", "eio").await
}

#[tokio::test]
#[ignore = "requires an isolated owned ext4 device and privileged controller"]
async fn isolated_stage_eio() -> anyhow::Result<()> {
    device_phase("stage", "eio").await
}

#[tokio::test]
#[ignore = "requires an isolated owned ext4 device and privileged controller"]
async fn isolated_publish_enospc_race() -> anyhow::Result<()> {
    device_phase("publish", "enospc-race").await
}

#[tokio::test]
#[ignore = "requires an isolated owned ext4 device and privileged controller"]
async fn isolated_stage_enospc_race() -> anyhow::Result<()> {
    device_phase("stage", "enospc-race").await
}
