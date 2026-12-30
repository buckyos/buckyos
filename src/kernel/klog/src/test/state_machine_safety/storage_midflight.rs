use super::*;
use crate::snapshot_io::{SnapshotFile, SnapshotLimits, SnapshotResources};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

fn resources() -> Arc<SnapshotResources> {
    SnapshotResources::new(SnapshotLimits {
        max_snapshot_bytes: 16 * 1024 * 1024,
        max_temporary_bytes: 128 * 1024 * 1024,
    })
    .unwrap()
}

async fn open(
    root: &Path,
    mode: RocksDbSnapshotMode,
    quota: Arc<SnapshotResources>,
) -> anyhow::Result<(KLogStateMachine, Arc<KLogStateStoreManager>)> {
    let store = RocksDbStateStore::open_with_resources(root.join("db"), mode, true, quota.clone())
        .map_err(anyhow::Error::msg)?;
    let manager = Arc::new(KLogStateStoreManager::new(Arc::new(Box::new(store))).await?);
    let sm = KLogStateMachine::new(
        manager.clone(),
        Arc::new(SnapshotManager::with_resources(root.to_path_buf(), quota)),
    )
    .await?;
    Ok((sm, manager))
}

pub(super) async fn seed(sm: &mut KLogStateMachine, newer: bool) -> anyhow::Result<()> {
    sm.apply([
        entry(1, EntryPayload::Membership(sample_membership(1))),
        append(2, 1, "first", 100),
        put(3, "before", None),
    ])
    .await?;
    if newer {
        sm.apply([append(4, 2, "second", 101), put(5, "after", Some(1))])
            .await?;
    }
    Ok(())
}

pub(super) async fn verify(
    sm: &mut KLogStateMachine,
    manager: &KLogStateStoreManager,
    newer: bool,
) -> anyhow::Result<()> {
    let (applied, membership) = sm.applied_state().await?;
    assert_eq!(applied.unwrap().index, if newer { 5 } else { 3 });
    assert_eq!(membership.membership(), &sample_membership(1));
    let item = manager.get_meta_entry("key").await?.unwrap();
    assert_eq!(
        (item.value.as_str(), item.revision),
        if newer { ("after", 2) } else { ("before", 1) }
    );
    let rows = manager.query_entries(KLogQuery::default()).await?;
    let requests = if newer {
        vec!["first", "second"]
    } else {
        vec!["first"]
    };
    let expected: Vec<_> = requests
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
    assert_eq!(rows, expected);
    Ok(())
}

fn check_hit(quota: &SnapshotResources, stage: &str, errno: i32) {
    let fault = quota.io_fault();
    assert!(fault.hit, "unreached {stage}/{errno}");
    assert!(fault.reserved > 0);
    assert!(
        fault.completed >= if stage.ends_with("write") { 64 } else { 1 },
        "no partial IO before {stage}"
    );
    println!("MIDFLIGHT {}", serde_json::to_string(&fault).unwrap());
}

async fn receive(
    target: &mut KLogStateMachine,
    source: &mut SnapshotFile,
) -> anyhow::Result<Box<SnapshotFile>> {
    source.rewind().await?;
    let mut input = target.begin_receiving_snapshot().await?;
    tokio::io::copy(source, &mut input).await?;
    input.flush().await?;
    input.rewind().await?;
    Ok(input)
}

#[tokio::test]
async fn archive_and_publication_errors_preserve_previous_snapshot() -> anyhow::Result<()> {
    for mode in [
        RocksDbSnapshotMode::Checkpoint,
        RocksDbSnapshotMode::BackupEngine,
    ] {
        for stage in [
            "archive-write",
            "archive-sync",
            "publish-write",
            "publish-sync",
        ] {
            for errno in [28, 5] {
                let root = unique_test_path("build_midflight");
                let quota = resources();
                {
                    let (mut sm, manager) = open(&root, mode, quota.clone()).await?;
                    seed(&mut sm, false).await?;
                    let mut previous = sm.build_snapshot().await?;
                    let mut before = Vec::new();
                    previous.snapshot.read_to_end(&mut before).await?;
                    let baseline = quota.used();
                    sm.apply([append(4, 2, "second", 101), put(5, "after", Some(1))])
                        .await?;
                    quota.fail_io(stage, if stage.ends_with("write") { 64 } else { 1 }, errno);
                    assert!(sm.build_snapshot().await.is_err(), "{stage}");
                    check_hit(&quota, stage, errno);
                    verify(&mut sm, &manager, true).await?;
                    let mut current = sm.get_current_snapshot().await?.unwrap();
                    assert_eq!(current.meta, previous.meta);
                    let mut after = Vec::new();
                    current.snapshot.read_to_end(&mut after).await?;
                    assert_eq!(before, after);
                    assert_eq!(quota.used(), baseline, "leaked {stage}");
                }
                assert_eq!(quota.used(), 0);
                {
                    let (mut sm, manager) = open(&root, mode, resources()).await?;
                    verify(&mut sm, &manager, true).await?;
                    assert_eq!(
                        sm.get_current_snapshot()
                            .await?
                            .unwrap()
                            .meta
                            .last_log_id
                            .unwrap()
                            .index,
                        5
                    );
                }
                std::fs::remove_dir_all(root)?;
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn receive_errors_release_reservations_and_allow_retry() -> anyhow::Result<()> {
    for stage in ["receive-write", "receive-sync"] {
        for errno in [28, 5] {
            let root = unique_test_path("receive_midflight");
            let quota = resources();
            {
                let (mut source, _) = open(
                    &root.join("source"),
                    RocksDbSnapshotMode::Checkpoint,
                    resources(),
                )
                .await?;
                seed(&mut source, true).await?;
                let mut snapshot = source.build_snapshot().await?;
                let (mut target, manager) = open(
                    &root.join("target"),
                    RocksDbSnapshotMode::Checkpoint,
                    quota.clone(),
                )
                .await?;
                seed(&mut target, false).await?;
                quota.fail_io(stage, if stage.ends_with("write") { 64 } else { 1 }, errno);
                if stage == "receive-write" {
                    assert!(receive(&mut target, &mut snapshot.snapshot).await.is_err());
                } else {
                    let input = receive(&mut target, &mut snapshot.snapshot).await?;
                    assert!(input.sync_all().await.is_err());
                }
                check_hit(&quota, stage, errno);
                verify(&mut target, &manager, false).await?;
                tokio::time::timeout(Duration::from_secs(2), async {
                    while quota.used() != 0 {
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                })
                .await?;
                let input = receive(&mut target, &mut snapshot.snapshot).await?;
                target.install_snapshot(&snapshot.meta, input).await?;
                verify(&mut target, &manager, true).await?;
            }
            assert_eq!(quota.used(), 0);
            std::fs::remove_dir_all(root)?;
        }
    }
    Ok(())
}

#[tokio::test]
async fn restore_errors_preserve_old_generation_and_purge_barrier() -> anyhow::Result<()> {
    for mode in [
        RocksDbSnapshotMode::Checkpoint,
        RocksDbSnapshotMode::BackupEngine,
    ] {
        for stage in [
            "stage-write",
            "stage-sync",
            "extract-write",
            "extract-sync",
            "generation-sync",
            "pointer-sync",
        ] {
            for errno in [28, 5] {
                let root = unique_test_path("restore_midflight");
                let quota = resources();
                let (mut source, _) = open(&root.join("source"), mode, resources()).await?;
                seed(&mut source, true).await?;
                let mut snapshot = source.build_snapshot().await?;
                let target_root = root.join("target");
                {
                    let (mut target, manager) = open(&target_root, mode, quota.clone()).await?;
                    seed(&mut target, false).await?;
                    let old = target.build_snapshot().await?;
                    let baseline = quota.used();
                    let pointer = std::fs::read(target_root.join("db/CURRENT_STATE"))?;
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
                    let mut purger = logs.clone();
                    let mut pending = tokio::spawn(async move {
                        purger.purge(entry(5, EntryPayload::Blank).log_id).await
                    });
                    assert!(
                        tokio::time::timeout(Duration::from_millis(20), &mut pending)
                            .await
                            .is_err()
                    );
                    let input = receive(&mut target, &mut snapshot.snapshot).await?;
                    quota.fail_io(stage, if stage.ends_with("write") { 64 } else { 1 }, errno);
                    assert!(
                        target
                            .install_snapshot(&snapshot.meta, input)
                            .await
                            .is_err(),
                        "{stage}"
                    );
                    check_hit(&quota, stage, errno);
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
                    assert_eq!(
                        std::fs::read(target_root.join("db/CURRENT_STATE"))?,
                        pointer
                    );
                    verify(&mut target, &manager, false).await?;
                    assert_eq!(target.get_current_snapshot().await?.unwrap().meta, old.meta);
                    assert_eq!(quota.used(), baseline, "leaked {stage}");
                }
                assert_eq!(quota.used(), 0);
                {
                    let (mut target, manager) = open(&target_root, mode, resources()).await?;
                    verify(&mut target, &manager, false).await?;
                    let input = receive(&mut target, &mut snapshot.snapshot).await?;
                    target.install_snapshot(&snapshot.meta, input).await?;
                    verify(&mut target, &manager, true).await?;
                    let reply = target
                        .apply([append(6, 3, "second", 101), put(7, "wrong", Some(1))])
                        .await?;
                    assert!(matches!(reply[0], KLogResponse::AppendOk { id: 2 }));
                    assert!(matches!(reply[1], KLogResponse::MetaConflict { .. }));
                    assert_eq!(manager.query_entries(KLogQuery::default()).await?.len(), 2);
                    let mut logs = RocksDbLogStorage::open(root.join("raft"))
                        .map_err(anyhow::Error::msg)?
                        .with_state_machine(target.clone());
                    logs.purge(entry(5, EntryPayload::Blank).log_id).await?;
                    assert!(logs.try_get_log_entries(0..6).await?.is_empty());
                }
                drop(snapshot);
                drop(source);
                std::fs::remove_dir_all(root)?;
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn directory_sync_error_requires_restart_before_purge() -> anyhow::Result<()> {
    if let Ok(root) = std::env::var("KLOG_MIDFLIGHT_CHILD") {
        let root = Path::new(&root);
        let stage = std::env::var("KLOG_MIDFLIGHT_STAGE")?;
        let errno = std::env::var("KLOG_MIDFLIGHT_ERRNO")?.parse()?;
        let quota = resources();
        let (mut source, _) = open(
            &root.join("source"),
            RocksDbSnapshotMode::Checkpoint,
            resources(),
        )
        .await?;
        seed(&mut source, true).await?;
        let mut snapshot = source.build_snapshot().await?;
        let (mut target, _) = open(
            &root.join("target"),
            RocksDbSnapshotMode::Checkpoint,
            quota.clone(),
        )
        .await?;
        seed(&mut target, false).await?;
        target.build_snapshot().await?;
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
        let input = receive(&mut target, &mut snapshot.snapshot).await?;
        quota.fail_io(&stage, 1, errno);
        assert!(
            target
                .install_snapshot(&snapshot.meta, input)
                .await
                .is_err()
        );
        check_hit(&quota, &stage, errno);
        assert!(
            logs.purge(entry(5, EntryPayload::Blank).log_id)
                .await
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
        std::fs::write(
            root.join("fault.json"),
            serde_json::to_vec(&quota.io_fault())?,
        )?;
        std::process::exit(74);
    }
    for stage in ["pointer-dir-sync", "publish-dir-sync"] {
        for errno in [28, 5] {
            let root = unique_test_path("directory_sync_failure");
            std::fs::create_dir_all(&root)?;
            let status = std::process::Command::new(std::env::current_exe()?)
                .args(["--exact", "test::state_machine_safety::storage_midflight::directory_sync_error_requires_restart_before_purge", "--nocapture"])
                .env("KLOG_MIDFLIGHT_CHILD", &root).env("KLOG_MIDFLIGHT_STAGE", stage).env("KLOG_MIDFLIGHT_ERRNO", errno.to_string()).status()?;
            assert_eq!(status.code(), Some(74), "{stage}/{errno}");
            let evidence: serde_json::Value =
                serde_json::from_slice(&std::fs::read(root.join("fault.json"))?)?;
            assert_eq!(evidence["hit"], true);
            {
                let (mut target, manager) = open(
                    &root.join("target"),
                    RocksDbSnapshotMode::Checkpoint,
                    resources(),
                )
                .await?;
                verify(&mut target, &manager, true).await?;
                assert_eq!(
                    target
                        .get_current_snapshot()
                        .await?
                        .unwrap()
                        .meta
                        .last_log_id
                        .unwrap()
                        .index,
                    5
                );
                let mut logs = RocksDbLogStorage::open(root.join("raft"))
                    .map_err(anyhow::Error::msg)?
                    .with_state_machine(target.clone());
                assert_eq!(
                    logs.get_log_state()
                        .await?
                        .last_purged_log_id
                        .unwrap()
                        .index,
                    3
                );
                logs.purge(entry(5, EntryPayload::Blank).log_id).await?;
                assert!(logs.try_get_log_entries(0..6).await?.is_empty());
                assert_eq!(
                    std::fs::read_dir(root.join("target/db/generations"))?.count(),
                    1
                );
            }
            std::fs::remove_dir_all(root)?;
        }
    }
    Ok(())
}
