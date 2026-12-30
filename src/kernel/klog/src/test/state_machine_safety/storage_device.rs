use super::*;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;

fn proof() -> anyhow::Result<(PathBuf, PathBuf)> {
    let file = std::env::var_os("KLOG_FAULT_PROOF").ok_or_else(|| {
        anyhow::anyhow!("KLOG_TEST_NOT_RUN: use tools/run_storage_faults.py --fault eio --run")
    })?;
    let proof: serde_json::Value = serde_json::from_slice(&std::fs::read(file)?)?;
    anyhow::ensure!(proof["fault"] == "eio" && proof["image_bytes"] == 128 * 1024 * 1024);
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
    let (volume, controller) = proof()?;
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
