use super::*;
use buckyos_api::TransportKind;
use tempfile::tempdir;

async fn setup_test_mgr() -> (MsgBoxDbMgr, tempfile::TempDir) {
    let temp_dir = tempdir().unwrap();
    let db_path = temp_dir.path().join("msg-box.db");
    let db_path = db_path.to_string_lossy().replace('\\', "/");
    let conn = format!("sqlite:///{}?mode=rwc", db_path);
    let mgr = MsgBoxDbMgr::open_default_sqlite(&conn).await.unwrap();
    (mgr, temp_dir)
}

fn sample_owner() -> DID {
    DID::from_str("did:bns:alice").unwrap()
}

fn sample_msg_id(seed: char) -> ObjId {
    serde_json::from_value(Value::String(format!(
        "mobjchat:{}",
        seed.to_string().repeat(40)
    )))
    .unwrap()
}

fn sample_record(owner: &DID, box_kind: MailboxKind, suffix: &str) -> MailboxRecord {
    let record_id = format!(
        "{}|{}|{}",
        owner.to_string(),
        mailbox_kind_name(&box_kind),
        suffix
    );
    MailboxRecord {
        mailbox: buckyos_api::MailboxAddress::new(owner.clone(), Some("topic-1".into()))
            .unwrap(),
        record_id,
        owner: owner.clone(),
        box_kind,
        msg_id: sample_msg_id('a'),
        msg_kind: ndn_lib::MsgObjKind::Chat,
        state: RecipientState::Unread,
        from: owner.clone(),
        from_name: None,
        to: owner.clone(),
        session_id: Some("topic-1".to_string()),
        sort_key: 1_700_000_000_000,
        tags: vec!["tag".to_string()],
        ingress: None,
        created_at_ms: 1_700_000_000_000,
        updated_at_ms: 1_700_000_000_000,
    }
}

fn sample_delivery(transport: &DID, target: &DID, seed: char) -> DeliveryRecord {
    let msg_id = sample_msg_id(seed);
    DeliveryRecord {
        delivery_id: format!("dlv-{}-{}", seed, target.to_string()),
        envelope: DeliveryEnvelope {
            msg_id,
            target_did: target.clone(),
            transport_did: transport.clone(),
            transport: TransportKind::Tunnel {
                platform: "telegram".to_string(),
                tunnel_instance_id: "tg-main-tunnel".to_string(),
            },
            address: None,
        },
        state: DeliveryState::Wait,
        attempts: 0,
        next_retry_at_ms: None,
        external_msg_id: None,
        delivered_at_ms: None,
        last_error: None,
        created_at_ms: 1_700_000_000_000,
        updated_at_ms: 1_700_000_000_000,
    }
}

#[tokio::test(flavor = "current_thread")]
async fn open_and_upsert_record_roundtrip() {
    let (mgr, _tmp) = setup_test_mgr().await;
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(mgr.pool())
        .await
        .unwrap();
    assert_eq!(version, buckyos_api::MSG_CENTER_RDB_SCHEMA_VERSION as i64);
    let owner = sample_owner();
    let record = sample_record(&owner, MailboxKind::Inbox, "one");
    mgr.upsert_record(&record).await.unwrap();
    let got = mgr.get_record(&owner, &record.record_id).await.unwrap();
    assert!(got.is_some());
    let got = got.unwrap();
    assert_eq!(got.record_id, record.record_id);
    assert_eq!(got.box_kind, MailboxKind::Inbox);
    assert_eq!(got.state, RecipientState::Unread);
    assert_eq!(got.session_id.as_deref(), Some("topic-1"));
}

#[tokio::test(flavor = "current_thread")]
async fn opening_an_unversioned_or_unsupported_mailbox_preserves_it() {
    let (mgr, tmp) = setup_test_mgr().await;
    let conn = format!("sqlite://{}?mode=rwc", tmp.path().join("msg-box.db").display());
    mgr.pool().execute("DROP TABLE friend_requests").await.unwrap();
    let current = buckyos_api::MSG_CENTER_RDB_SCHEMA_VERSION as i64;
    for version in [0, current - 1, current + 1] {
        mgr.pool()
            .execute(format!("PRAGMA user_version = {version}").as_str())
            .await
            .unwrap();
        assert!(MsgBoxDbMgr::open_default_sqlite(&conn).await.is_err());
        let (actual, exists): (i64, i64) = sqlx::query_as(
            "SELECT user_version, EXISTS(SELECT 1 FROM sqlite_schema WHERE name = 'friend_requests')
                 FROM pragma_user_version",
        )
        .fetch_one(mgr.pool())
        .await
        .unwrap();
        assert_eq!((actual, exists), (version, 0));
    }
}

async fn layout(pool: &AnyPool) -> Vec<(String, String, String)> {
    sqlx::query_as("SELECT type, name, sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY type, name")
        .fetch_all(pool)
        .await
        .unwrap()
}

#[tokio::test(flavor = "current_thread")]
async fn a_new_mailbox_has_every_table_and_index() {
    let (mgr, _tmp) = setup_test_mgr().await;
    ensure_any_drivers_installed();
    let reference = sqlx::any::AnyPoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    for ddl in [
        MSG_CENTER_RDB_SCHEMA_SQLITE,
        include_str!("groups.sql"),
        include_str!("notify.sql"),
    ] {
        sqlx::raw_sql(ddl).execute(&reference).await.unwrap();
    }
    let created = layout(mgr.pool()).await;
    assert_eq!(created, layout(&reference).await);
    let names: Vec<&str> = created.iter().map(|(_, name, _)| name.as_str()).collect();
    for name in [
        "mailbox_records",
        "friend_requests",
        "idx_friend_requests_owner",
        "idx_friend_requests_expire",
        "group_received_invitations",
    ] {
        assert!(names.contains(&name), "{name}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_stale_service_schema_does_not_change_an_existing_mailbox() {
    let (mgr, tmp) = setup_test_mgr().await;
    let owner = sample_owner();
    let record = sample_record(&owner, MailboxKind::Inbox, "before-upgrade");
    mgr.upsert_record(&record).await.unwrap();
    mgr.pool().execute("DROP TABLE friend_requests").await.unwrap();
    let before = layout(mgr.pool()).await;
    mgr.pool().close().await;

    let stale_ddl = MSG_CENTER_RDB_SCHEMA_SQLITE
        .split_once("CREATE TABLE IF NOT EXISTS friend_requests")
        .unwrap()
        .0;
    let stale_ddl = format!(
        "{stale_ddl}\nCREATE TABLE IF NOT EXISTS deployment_metadata (name TEXT PRIMARY KEY);"
    );
    let conn = format!("sqlite://{}?mode=rwc", tmp.path().join("msg-box.db").display());
    let mgr = MsgBoxDbMgr::open(&conn, RdbBackend::Sqlite, Some(&stale_ddl))
        .await
        .unwrap();
    assert_eq!(layout(mgr.pool()).await, before);
    let restored = mgr
        .get_record(&owner, &record.record_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::to_value(restored).unwrap(),
        serde_json::to_value(&record).unwrap()
    );
}

#[tokio::test(flavor = "current_thread")]
async fn list_records_and_state_filter() {
    let (mgr, _tmp) = setup_test_mgr().await;
    let owner = sample_owner();
    let r1 = sample_record(&owner, MailboxKind::Inbox, "one");
    let mut r2 = sample_record(&owner, MailboxKind::Inbox, "two");
    r2.state = RecipientState::Read;
    mgr.upsert_record(&r1).await.unwrap();
    mgr.upsert_record(&r2).await.unwrap();
    let all = mgr
        .list_records(
            &buckyos_api::MailboxAddress::new(owner.clone(), Some("topic-1".into())).unwrap(),
            &MailboxKind::Inbox,
            None,
            true,
        )
        .await
        .unwrap();
    assert_eq!(all.len(), 2);
    let unread = mgr
        .list_records(
            &buckyos_api::MailboxAddress::new(owner.clone(), Some("topic-1".into())).unwrap(),
            &MailboxKind::Inbox,
            Some(&[RecipientState::Unread]),
            true,
        )
        .await
        .unwrap();
    assert_eq!(unread.len(), 1);
    assert_eq!(unread[0].state, RecipientState::Unread);
}

#[tokio::test(flavor = "current_thread")]
async fn delivery_take_and_reclaim() {
    let (mgr, _tmp) = setup_test_mgr().await;
    let transport = DID::from_str("did:bns:tg-tunnel").unwrap();
    let target = DID::from_str("did:msgtunnel:1.user.tg-main-tunnel").unwrap();
    let record = sample_delivery(&transport, &target, 'c');
    mgr.create_delivery_if_absent(&record).await.unwrap();
    // Idempotent re-create keeps the row.
    mgr.create_delivery_if_absent(&record).await.unwrap();

    let taken = mgr
        .take_next_delivery(&transport, 1_700_000_000_100, true)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(taken.state, DeliveryState::Sending);

    // Nothing else to take.
    assert!(mgr
        .take_next_delivery(&transport, 1_700_000_000_100, true)
        .await
        .unwrap()
        .is_none());

    // Lease expiry reclaims the SENDING row back to WAIT.
    let reclaimed = mgr
        .reclaim_stale_sending(&transport, 1_700_000_000_200, 1_700_000_000_200)
        .await
        .unwrap();
    assert_eq!(reclaimed, 1);
    let again = mgr
        .take_next_delivery(&transport, 1_700_000_000_300, true)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(again.attempts, 1);
    assert!(again.last_error.is_none() || again.last_error.unwrap().duplicate_risk);
}

#[tokio::test(flavor = "current_thread")]
async fn idempotency_result_hits_until_capacity_sweep_deletes_expired_rows() {
    let (mgr, _tmp) = setup_test_mgr().await;
    let stored = serde_json::json!({
        "ok": true,
        "msg_id": "mobjchat:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    });
    mgr.upsert_idempotency_result(
        "dispatch",
        "owner-a",
        "idem-expiring",
        None,
        Some("bucket-a"),
        &stored,
        100,
        Some(200),
    )
    .await
    .unwrap();

    let hit: Option<IdempotencyStoredResult<Value>> = mgr
        .get_idempotency_result("dispatch", "owner-a", "idem-expiring", 150)
        .await
        .unwrap();
    assert!(hit.is_some());
    let expired: Option<IdempotencyStoredResult<Value>> = mgr
        .get_idempotency_result("dispatch", "owner-a", "idem-expiring", 201)
        .await
        .unwrap();
    assert!(expired.is_some());

    let below_capacity = mgr
        .sweep_expired_idempotency_bucket_by_capacity(201, "bucket-a", 10, 5)
        .await
        .unwrap();
    assert_eq!(below_capacity, 0);

    mgr.upsert_idempotency_result(
        "dispatch",
        "owner-a",
        "idem-fresh",
        None,
        Some("bucket-a"),
        &stored,
        100,
        Some(300),
    )
    .await
    .unwrap();
    mgr.upsert_idempotency_result(
        "dispatch",
        "owner-a",
        "idem-other-bucket-expiring",
        None,
        Some("bucket-b"),
        &stored,
        100,
        Some(200),
    )
    .await
    .unwrap();
    let deleted = mgr
        .sweep_expired_idempotency_bucket_by_capacity(201, "bucket-a", 1, 0)
        .await
        .unwrap();
    assert_eq!(deleted, 1);
    let fresh: Option<IdempotencyStoredResult<Value>> = mgr
        .get_idempotency_result("dispatch", "owner-a", "idem-fresh", 201)
        .await
        .unwrap();
    assert!(fresh.is_some());
    let other_bucket: Option<IdempotencyStoredResult<Value>> = mgr
        .get_idempotency_result("dispatch", "owner-a", "idem-other-bucket-expiring", 201)
        .await
        .unwrap();
    assert!(other_bucket.is_some());
}

#[tokio::test(flavor = "current_thread")]
async fn idempotency_global_sweep_cleans_every_over_capacity_bucket() {
    let (mgr, _tmp) = setup_test_mgr().await;
    let stored = serde_json::json!({"ok": true});
    for bucket in ["bucket-a", "bucket-b"] {
        for suffix in 0..2 {
            mgr.upsert_idempotency_result(
                "dispatch",
                "owner-a",
                &format!("{bucket}-{suffix}"),
                None,
                Some(bucket),
                &stored,
                100,
                Some(200),
            )
            .await
            .unwrap();
        }
    }
    mgr.upsert_idempotency_result(
        "dispatch",
        "owner-a",
        "bucket-c-0",
        None,
        Some("bucket-c"),
        &stored,
        100,
        Some(200),
    )
    .await
    .unwrap();

    let deleted = mgr
        .sweep_expired_idempotency_buckets_by_capacity(201, 1, 0)
        .await
        .unwrap();
    assert_eq!(deleted, 4);

    for bucket in ["bucket-a", "bucket-b"] {
        for suffix in 0..2 {
            let result: Option<IdempotencyStoredResult<Value>> = mgr
                .get_idempotency_result(
                    "dispatch",
                    "owner-a",
                    &format!("{bucket}-{suffix}"),
                    201,
                )
                .await
                .unwrap();
            assert!(result.is_none());
        }
    }
    let under_capacity: Option<IdempotencyStoredResult<Value>> = mgr
        .get_idempotency_result("dispatch", "owner-a", "bucket-c-0", 201)
        .await
        .unwrap();
    assert!(under_capacity.is_some());
}

#[tokio::test(flavor = "current_thread")]
async fn idempotency_global_capacity_sweep_handles_high_cardinality_buckets_in_batches() {
    let (mgr, _tmp) = setup_test_mgr().await;
    let stored = serde_json::json!({"ok": true});
    for suffix in 0..4 {
        mgr.upsert_idempotency_result(
            "dispatch",
            "owner-a",
            &format!("expired-{suffix}"),
            None,
            Some(&format!("bucket-{suffix}")),
            &stored,
            100,
            Some(200),
        )
        .await
        .unwrap();
    }
    for suffix in 0..2 {
        mgr.upsert_idempotency_result(
            "dispatch",
            "owner-a",
            &format!("fresh-{suffix}"),
            None,
            Some(&format!("fresh-bucket-{suffix}")),
            &stored,
            100,
            Some(300),
        )
        .await
        .unwrap();
    }

    let mut continue_to_target = false;
    for expected_remaining in [5, 4, 3, 2] {
        let (deleted, remaining) = mgr
            .sweep_expired_idempotency_global_by_capacity(201, 4, 2, 1, continue_to_target)
            .await
            .unwrap();
        assert_eq!(deleted, 1);
        assert_eq!(remaining, expected_remaining);
        continue_to_target = remaining > 2;
    }

    let (deleted, remaining) = mgr
        .sweep_expired_idempotency_global_by_capacity(201, 4, 2, 1, continue_to_target)
        .await
        .unwrap();
    assert_eq!((deleted, remaining), (0, 2));
    for suffix in 0..4 {
        let result: Option<IdempotencyStoredResult<Value>> = mgr
            .get_idempotency_result("dispatch", "owner-a", &format!("expired-{suffix}"), 201)
            .await
            .unwrap();
        assert!(result.is_none());
    }
    for suffix in 0..2 {
        let result: Option<IdempotencyStoredResult<Value>> = mgr
            .get_idempotency_result("dispatch", "owner-a", &format!("fresh-{suffix}"), 201)
            .await
            .unwrap();
        assert!(result.is_some());
    }
}

#[tokio::test(flavor = "current_thread")]
async fn touch_message_and_has_message() {
    let (mgr, _tmp) = setup_test_mgr().await;
    let owner = sample_owner();
    let msg_id = sample_msg_id('b');
    assert!(!mgr.has_message(&owner, &msg_id).await.unwrap());
    mgr.touch_message(&owner, &msg_id, 1_700_000_000_000)
        .await
        .unwrap();
    assert!(mgr.has_message(&owner, &msg_id).await.unwrap());
    // Idempotent.
    mgr.touch_message(&owner, &msg_id, 1_700_000_000_001)
        .await
        .unwrap();
}

#[test]
fn rewrite_placeholders_handles_quotes() {
    assert_eq!(
        rewrite_placeholders_to_dollar("SELECT ? FROM t WHERE s = '?' AND x = ?"),
        "SELECT $1 FROM t WHERE s = '?' AND x = $2"
    );
}

#[test]
fn split_sql_statements_basic() {
    let ddl = "CREATE TABLE a(x INT); CREATE TABLE b(y TEXT);";
    let stmts = split_sql_statements(ddl);
    assert_eq!(stmts.len(), 2);
}
