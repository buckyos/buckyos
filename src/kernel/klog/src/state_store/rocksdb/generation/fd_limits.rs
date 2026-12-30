use super::*;
use crate::test::common::unique_test_path;

fn descriptors() -> usize {
    fs::read_dir("/proc/self/fd").unwrap().count()
}

async fn verify(store: &RocksDbStateStore, expected: &[KLogEntry]) -> anyhow::Result<()> {
    let rows = store
        .query(
            KLogQuery {
                limit: 256,
                ..Default::default()
            },
            &mut KLogQueryBudget::unlimited(),
        )
        .await?;
    assert_eq!(rows, expected);
    assert_eq!(
        store
            .load_state_machine_meta()
            .await?
            .unwrap()
            .meta_revision,
        expected.len() as u64
    );
    validate_generation(&store.current.read().await.db)?;
    Ok(())
}

#[tokio::test]
async fn many_sst_snapshots_fit_default_service_descriptor_limit() -> anyhow::Result<()> {
    let Ok(root) = std::env::var("KLOG_FD_CHILD") else {
        for mode in ["backup", "checkpoint"] {
            let root = unique_test_path("snapshot_fd_limit");
            fs::create_dir_all(&root)?;
            let status = std::process::Command::new("sh")
                .args(["-c", "ulimit -n 1024 && exec \"$@\"", "klog-fd-regression"])
                .arg(std::env::current_exe()?)
                .args(["--exact", "state_store::rocksdb::generation::fd_limits::many_sst_snapshots_fit_default_service_descriptor_limit", "--nocapture"])
                .env("KLOG_FD_CHILD", &root).env("KLOG_FD_MODE", mode).status()?;
            anyhow::ensure!(
                status.success(),
                "descriptor regression failed for {mode}: {status}; retained {}",
                root.display()
            );
            fs::remove_dir_all(root)?;
        }
        return Ok(());
    };
    let root = PathBuf::from(root);
    let mode = if std::env::var("KLOG_FD_MODE")? == "backup" {
        RocksDbSnapshotMode::BackupEngine
    } else {
        RocksDbSnapshotMode::Checkpoint
    };
    let limits = fs::read_to_string("/proc/self/limits")?;
    assert_eq!(
        limits
            .lines()
            .find(|line| line.starts_with("Max open files"))
            .unwrap()
            .split_whitespace()
            .nth(3),
        Some("1024")
    );
    let before = descriptors();
    let resources = SnapshotResources::new(SnapshotLimits::default()).unwrap();
    {
        let raft =
            crate::logs::RocksDbLogStorage::open(root.join("raft")).map_err(anyhow::Error::msg)?;
        let source = RocksDbStateStore::open_with_resources(
            root.join("source"),
            mode,
            true,
            resources.clone(),
        )
        .map_err(anyhow::Error::msg)?;
        {
            let generation = source.current.read().await;
            for name in [CF_LOGS, CF_META, CF_INDEX_LEVEL, CF_INDEX_SOURCE] {
                generation.db.set_options_cf(
                    &generation.db.cf_handle(name).unwrap(),
                    &[
                        ("disable_auto_compactions", "true"),
                        ("level0_slowdown_writes_trigger", "10000"),
                        ("level0_stop_writes_trigger", "10000"),
                    ],
                )?;
            }
        }
        let expected: Vec<_> = (1..=200)
            .map(|id| KLogEntry {
                id,
                timestamp: id,
                node_id: 1,
                request_id: None,
                level: Default::default(),
                source: Some("fd-regression".into()),
                attrs: Default::default(),
                message: format!("entry-{id}-{}", "x".repeat(512)),
            })
            .collect();
        for item in &expected {
            source.append(vec![item.clone()]).await?;
            source
                .save_state_machine_meta(KLogStateMachineMeta {
                    meta_revision: item.id,
                    ..Default::default()
                })
                .await?;
            let generation = source.current.read().await;
            for name in [CF_LOGS, CF_META, CF_INDEX_LEVEL, CF_INDEX_SOURCE] {
                generation
                    .db
                    .flush_cf(&generation.db.cf_handle(name).unwrap())?;
            }
        }
        let files = fs::read_dir(
            source
                .current
                .read()
                .await
                .lifetime
                .as_ref()
                .unwrap()
                .path(),
        )?
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "sst"))
        .count();
        assert!(files >= 600, "fixture compacted away SST pressure: {files}");
        println!(
            "FD_LIMIT mode={mode:?} sst_files={files} before={before} seeded={}",
            descriptors()
        );
        let target = RocksDbStateStore::open_with_mode(root.join("target"), mode)
            .map_err(anyhow::Error::msg)?;
        for round in 0..3 {
            let snapshot = source.build_snapshot().await?;
            target.install_snapshot(snapshot, None).await?;
            verify(&target, &expected).await?;
            verify(&source, &expected).await?;
            println!(
                "FD_LIMIT mode={mode:?} round={round} open_fds={}",
                descriptors()
            );
        }
        drop(target);
        let reopened = RocksDbStateStore::open_with_mode(root.join("target"), mode)
            .map_err(anyhow::Error::msg)?;
        verify(&reopened, &expected).await?;
        drop(raft);
    }
    assert_eq!(resources.used(), 0);
    assert!(
        descriptors() <= before + 4,
        "descriptors leaked after all stores closed"
    );
    println!("FD_LIMIT mode={mode:?} closed={}", descriptors());
    Ok(())
}
