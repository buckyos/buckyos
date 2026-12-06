use super::*;
use crate::execution::{
    NativeTaskResumeDescriptor, PinnedPricingBasis, PinnedPricingSnapshot, ResumeCredential,
    ResumeCredentialKind,
};
use buckyos_api::{AiCost, ApiType, UsageQueryBucket, UsageQueryFilters};
use serde_json::json;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{ConnectOptions, Connection};
use std::str::FromStr;

async fn db() -> AiccStorage {
    AiccStorage::open("sqlite::memory:", RdbBackend::Sqlite)
        .await
        .unwrap()
}

#[tokio::test]
async fn storage_records_its_global_schema_version() {
    let storage = db().await;
    let version: i64 = sqlx::query_scalar(
        "SELECT schema_version FROM aicc_schema_meta WHERE schema_key='aicc'",
    )
    .fetch_one(&storage.pool)
    .await
    .unwrap();
    assert_eq!(version, STORAGE_SCHEMA_VERSION);
}

async fn route_trace_ids(storage: &AiccStorage) -> Vec<String> {
    sqlx::query_scalar("SELECT trace_id FROM aicc_route_trace_event ORDER BY trace_id")
        .fetch_all(&storage.pool)
        .await
        .unwrap()
}

async fn insert_route_trace(storage: &AiccStorage, trace_id: &str) {
    sqlx::query(
        "INSERT INTO aicc_route_trace_event
             (trace_id,tenant_id,task_id,request_model,api_type,route_trace_json,created_at_ms)
             VALUES (?,'tenant-a','task-a','model-a','llm.chat','{}',1)",
    )
    .bind(trace_id)
    .execute(&storage.pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn storage_rejects_other_schema_versions_without_touching_rows() {
    let storage = db().await;
    insert_route_trace(&storage, "trace-kept").await;
    for version in [2, STORAGE_SCHEMA_VERSION + 1] {
        sqlx::query("UPDATE aicc_schema_meta SET schema_version=? WHERE schema_key='aicc'")
            .bind(version)
            .execute(&storage.pool)
            .await
            .unwrap();
        let error = storage.init_schema().await.unwrap_err();
        assert!(
            matches!(error, StorageError::UnsupportedSchema(_)),
            "{error}"
        );
        assert_eq!(
            route_trace_ids(&storage).await,
            vec!["trace-kept".to_string()]
        );
    }
}

#[tokio::test]
async fn schema_3_is_upgraded_once_keeping_usage_history() {
    // C24: the token quota and visibility tables go, usage stays, the
    // new catalog starts empty.
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("aicc.db").display());
    {
        let storage = AiccStorage::open(&url, RdbBackend::Sqlite).await.unwrap();
        storage
            .write_provider_completion(completion("usage-old", "task-old", "idem-old", 5))
            .await
            .unwrap();
        for statement in [
            "DROP TABLE aicc_policy_assignment",
            "DROP TABLE aicc_policy_definition",
            "DROP TABLE aicc_price_entry",
            "DROP TABLE aicc_price_rate",
            "DROP TABLE aicc_credit_account",
            "DROP TABLE aicc_credit_entry",
            "DROP TABLE aicc_credit_charge",
            "DROP TABLE aicc_quota_counter",
            "DROP TABLE aicc_usage_event_subject",
            "ALTER TABLE aicc_usage_event DROP COLUMN credit_micro",
            "ALTER TABLE aicc_usage_event DROP COLUMN credit_status",
            "ALTER TABLE aicc_usage_event DROP COLUMN fallback_from",
            "DELETE FROM aicc_state",
            "INSERT INTO aicc_state (state_key,int_value,updated_at_ms) VALUES ('visibility_seeded',1,0)",
            "CREATE TABLE aicc_visibility_policy (subject TEXT PRIMARY KEY, entries_json TEXT NOT NULL)",
            "CREATE TABLE aicc_quota_rule (rule_id TEXT PRIMARY KEY)",
            "CREATE TABLE aicc_quota_counter (counter_key TEXT PRIMARY KEY, settled_tokens BIGINT)",
            "CREATE TABLE aicc_quota_account (account_id TEXT PRIMARY KEY)",
            "CREATE TABLE aicc_quota_grant (grant_id TEXT PRIMARY KEY)",
            "CREATE TABLE aicc_quota_attempt (attempt_id TEXT PRIMARY KEY)",
            "UPDATE aicc_schema_meta SET schema_version=3 WHERE schema_key='aicc'",
        ]
        .into_iter()
        .map(str::to_owned)
        .chain(drop_usage_dimension_columns())
        .chain(["ALTER TABLE aicc_usage_event DROP COLUMN origin_zone".to_string()])
        {
            sqlx::query(&statement).execute(&storage.pool).await.unwrap();
        }
        storage.pool.close().await;
    }
    let storage = AiccStorage::open(&url, RdbBackend::Sqlite).await.unwrap();
    let version: i64 =
        sqlx::query_scalar("SELECT schema_version FROM aicc_schema_meta WHERE schema_key='aicc'")
            .fetch_one(&storage.pool)
            .await
            .unwrap();
    assert_eq!(version, STORAGE_SCHEMA_VERSION);
    let tables: Vec<String> = sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type='table'")
        .fetch_all(&storage.pool)
        .await
        .unwrap();
    for gone in ["aicc_visibility_policy", "aicc_quota_rule", "aicc_quota_account", "aicc_quota_attempt"] {
        assert!(!tables.iter().any(|table| table == gone), "{gone}");
    }
    let usage = storage
        .query_usage(
            &QueryUsageRequest {
                output_mode: UsageQueryOutputMode::Events,
                ..QueryUsageRequest::new(UsageQueryTimeRange::Explicit {
                    start_time_ms: 0,
                    end_time_ms: 100,
                })
            },
            100,
        )
        .await
        .unwrap();
    assert_eq!(usage.events.len(), 1);
    assert_eq!(usage.events[0].credit, None);
    assert!(storage.policies().await.unwrap().is_empty());
    // The upgraded layout is the layout of a new database (node_updater
    // compares them), whitespace aside.
    let layout = |pool: &AnyPool| {
        let pool = pool.clone();
        async move {
            let rows: Vec<(String, String)> = sqlx::query_as(
                "SELECT name, sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT GLOB 'sqlite_*' ORDER BY name",
            )
            .fetch_all(&pool)
            .await
            .unwrap();
            rows.into_iter()
                .map(|(name, sql)| (name, sql.split_whitespace().collect::<String>()))
                .collect::<Vec<_>>()
        }
    };
    let fresh = db().await;
    assert_eq!(layout(&storage.pool).await, layout(&fresh.pool).await);
    storage.pool.close().await;
    let reopened = AiccStorage::open(&url, RdbBackend::Sqlite).await.unwrap();
    assert!(reopened.policies().await.unwrap().is_empty());
}

#[tokio::test]
async fn c23_usage_groups_by_the_subjects_recorded_at_call_time() {
    let storage = db().await;
    let mut first = completion("usage-1", "task-1", "idem-1", 10);
    first.subjects = vec!["type:user".into(), "group:students".into()];
    first.credit = Some((1_500_000, buckyos_api::CreditChargeStatus::Charged));
    let mut second = completion("usage-2", "task-2", "idem-2", 20);
    second.subjects = vec!["type:user".into()];
    second.credit = Some((0, buckyos_api::CreditChargeStatus::Unpriced));
    storage.write_provider_completion(first).await.unwrap();
    storage.write_provider_completion(second).await.unwrap();
    let mut request = QueryUsageRequest::new(UsageQueryTimeRange::Explicit {
        start_time_ms: 0,
        end_time_ms: 100,
    });
    request.group_by = vec![UsageQueryGroup::UserGroup];
    let response = storage.query_usage(&request, 100).await.unwrap();
    assert_eq!(response.total.as_ref().unwrap().total_requests, 2);
    assert_eq!(response.total.as_ref().unwrap().credit_total, "1.5");
    assert!(!response.total.as_ref().unwrap().credit_complete);
    let by_group = response
        .grouped
        .iter()
        .map(|row| (row.group["user_group"].clone(), row.aggregate.total_requests, row.aggregate.credit_total.clone()))
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        by_group,
        [
            ("group:students".to_string(), 1, "1.5".to_string()),
            ("type:user".to_string(), 2, "1.5".to_string()),
        ]
        .into_iter()
        .collect()
    );
    request.group_by.clear();
    request.filters.user_groups = vec!["group:students".into()];
    request.output_mode = UsageQueryOutputMode::SummaryAndEvents;
    let response = storage.query_usage(&request, 100).await.unwrap();
    assert_eq!(response.total.as_ref().unwrap().total_requests, 1);
    assert!(response.total.as_ref().unwrap().credit_complete);
    assert_eq!(response.events[0].subjects, ["group:students", "type:user"]);
    assert_eq!(response.events[0].credit.as_deref(), Some("1.5"));
}

#[tokio::test]
async fn owner_schema_rejects_unrecognized_database_without_changing_its_journal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("aicc.db");
    let url = format!("sqlite://{}?mode=rwc", path.display());
    let mut conn = SqliteConnectOptions::from_str(&url)
        .unwrap()
        .connect()
        .await
        .unwrap();
    sqlx::query("CREATE TABLE previous_format (n INTEGER)")
        .execute(&mut conn)
        .await
        .unwrap();
    conn.close().await.unwrap();
    let old = std::fs::read(&path).unwrap();
    let result = AiccStorage::open(&url, RdbBackend::Sqlite).await;
    assert!(matches!(result, Err(StorageError::UnsupportedSchema(_))));
    assert_eq!(std::fs::read(path).unwrap(), old);
}

#[tokio::test]
async fn storage_rejects_non_empty_database_without_schema_version() {
    let storage = db().await;
    insert_route_trace(&storage, "trace-kept").await;
    sqlx::query("DELETE FROM aicc_schema_meta")
        .execute(&storage.pool)
        .await
        .unwrap();
    let error = storage.init_schema().await.unwrap_err();
    assert!(
        matches!(error, StorageError::UnsupportedSchema(_)),
        "{error}"
    );

    sqlx::query("DROP TABLE aicc_schema_meta")
        .execute(&storage.pool)
        .await
        .unwrap();
    let error = storage.init_schema().await.unwrap_err();
    assert!(
        matches!(error, StorageError::UnsupportedSchema(_)),
        "{error}"
    );
    assert_eq!(
        route_trace_ids(&storage).await,
        vec!["trace-kept".to_string()]
    );
    let meta: Option<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type='table' AND name='aicc_schema_meta'",
    )
    .fetch_optional(&storage.pool)
    .await
    .unwrap();
    assert_eq!(meta, None);
}

#[tokio::test]
async fn artifact_scope_write_does_not_wait_for_a_read_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let connection = format!("sqlite://{}?mode=rwc", dir.path().join("aicc.db").display());
    let storage = AiccStorage::open(&connection, RdbBackend::Sqlite).await.unwrap();
    storage.remember_artifact_scope("cyfile:existing", "tenant", "user", None, 0).await.unwrap();
    let mut reader = storage.pool.begin().await.unwrap();
    let _: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM aicc_artifact_scope")
        .fetch_one(&mut *reader).await.unwrap();
    let result = storage.remember_artifact_scope("cyfile:new", "tenant", "user", None, 1).await;
    reader.rollback().await.unwrap();
    result.unwrap();
    assert_eq!(
        storage.artifact_owner("cyfile:new").await.unwrap(),
        Some(("tenant".to_string(), "user".to_string()))
    );
}

#[tokio::test]
async fn artifact_scope_write_retries_writer_contention() {
    let dir = tempfile::tempdir().unwrap();
    let connection = format!("sqlite://{}?mode=rwc", dir.path().join("aicc.db").display());
    let storage = std::sync::Arc::new(
        AiccStorage::open(&connection, RdbBackend::Sqlite)
            .await
            .unwrap(),
    );
    let mut connections = Vec::new();
    for _ in 0..8 {
        let mut connection = storage.pool.acquire().await.unwrap();
        sqlx::query("PRAGMA busy_timeout=1")
            .execute(&mut *connection)
            .await
            .unwrap();
        connections.push(connection);
    }
    drop(connections);
    let mut writer = storage.pool.begin().await.unwrap();
    sqlx::query("INSERT INTO aicc_artifact_scope VALUES ('held','tenant','user','',0)")
        .execute(&mut *writer)
        .await
        .unwrap();
    let pending = storage.clone();
    let write = tokio::spawn(async move {
        pending
            .remember_artifact_scope("cyfile:retry", "tenant", "user", None, 1)
            .await
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!write.is_finished());
    writer.rollback().await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), write)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(
        storage.artifact_owner("cyfile:retry").await.unwrap(),
        Some(("tenant".into(), "user".into()))
    );
}

#[tokio::test]
async fn sqlite_wal_initialization_retries_an_existing_read_transaction() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("aicc.db").display());
    let mut connection = SqliteConnectOptions::from_str(&url)
        .unwrap()
        .connect()
        .await
        .unwrap();
    sqlx::query("PRAGMA user_version=0")
        .execute(&mut connection)
        .await
        .unwrap();
    let mut reader = connection.begin().await.unwrap();
    sqlx::query("SELECT COUNT(*) FROM sqlite_schema")
        .fetch_all(&mut *reader)
        .await
        .unwrap();
    let opening =
        tokio::spawn(async move { AiccStorage::open(&url, RdbBackend::Sqlite).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!opening.is_finished());
    reader.rollback().await.unwrap();
    let storage = tokio::time::timeout(Duration::from_secs(10), opening)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let mode: String = sqlx::query_scalar("PRAGMA journal_mode")
        .fetch_one(&storage.pool)
        .await
        .unwrap();
    assert_eq!(mode, "wal");
}

#[tokio::test]
async fn storage_reopens_current_database_file() {
    let dir = tempfile::tempdir().unwrap();
    let connection = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("aicc.db").to_str().unwrap()
    );
    let storage = AiccStorage::open(&connection, RdbBackend::Sqlite)
        .await
        .unwrap();
    insert_route_trace(&storage, "trace-kept").await;
    storage.pool.close().await;
    let storage = AiccStorage::open(&connection, RdbBackend::Sqlite)
        .await
        .unwrap();
    assert_eq!(
        route_trace_ids(&storage).await,
        vec!["trace-kept".to_string()]
    );
}

#[tokio::test]
async fn artifact_url_source_round_trips_exact_url_and_scope() {
    let db = db().await;
    let record = ArtifactUrlSourceRecord {
        url: "https://provider.example/files/one?token=secret".into(),
        provider_instance_name: "provider-main".into(),
        protocol_adapter_id: "provider-adapter".into(),
        origin_provider: "openai".into(),
        artifact_id: Some("video.mp4".into()),
        content_digest: None,
        expires_at_ms: None,
        tenant_id: "tenant-a".into(),
        user_id: "user-a".into(),
        caller_app_id: Some("app-a".into()),
        request_id: "request-a".into(),
        created_at_ms: 10,
    };
    db.remember_artifact_url_source(&record).await.unwrap();
    assert_eq!(
        db.artifact_url_source(&record.url, 10).await.unwrap(),
        Some(record.clone())
    );
    assert_eq!(
        db.artifact_url_source("https://provider.example/files/two", 10)
            .await
            .unwrap(),
        None
    );

    let expiring = ArtifactUrlSourceRecord {
        url: "https://provider.example/files/expiring".into(),
        expires_at_ms: Some(20),
        ..record
    };
    db.remember_artifact_url_source(&expiring).await.unwrap();
    assert!(db
        .artifact_url_source(&expiring.url, 19)
        .await
        .unwrap()
        .is_some());
    assert_eq!(
        db.artifact_url_source(&expiring.url, 20).await.unwrap(),
        None
    );
}

#[tokio::test]
async fn artifact_url_source_refreshes_within_tenant_without_cross_tenant_takeover() {
    let db = db().await;
    let original = ArtifactUrlSourceRecord {
        url: "https://provider.example/files/reused".into(),
        provider_instance_name: "provider-old".into(),
        protocol_adapter_id: "adapter-old".into(),
        origin_provider: "openai".into(),
        artifact_id: Some("artifact-old".into()),
        content_digest: None,
        expires_at_ms: Some(100),
        tenant_id: "tenant-a".into(),
        user_id: "user-a".into(),
        caller_app_id: Some("app-a".into()),
        request_id: "request-old".into(),
        created_at_ms: 10,
    };
    db.remember_artifact_url_source(&original).await.unwrap();

    let refreshed = ArtifactUrlSourceRecord {
        provider_instance_name: "provider-current".into(),
        protocol_adapter_id: "adapter-current".into(),
        artifact_id: Some("artifact-current".into()),
        request_id: "request-current".into(),
        created_at_ms: 20,
        ..original.clone()
    };
    db.remember_artifact_url_source(&refreshed).await.unwrap();
    assert_eq!(
        db.artifact_url_source(&original.url, 20).await.unwrap(),
        Some(refreshed.clone())
    );

    let other_tenant = ArtifactUrlSourceRecord {
        tenant_id: "tenant-b".into(),
        user_id: "user-b".into(),
        provider_instance_name: "provider-attacker".into(),
        request_id: "request-attacker".into(),
        created_at_ms: 30,
        ..original.clone()
    };
    db.remember_artifact_url_source(&other_tenant)
        .await
        .unwrap();
    assert_eq!(
        db.artifact_url_source(&original.url, 30).await.unwrap(),
        Some(refreshed)
    );
}

#[tokio::test]
async fn provider_artifacts_are_shared_and_scoped_by_instance_origin_and_tenant() {
    let db = db().await;
    let key = ProviderArtifactKey::ContentDigest(format!("sha256:{}", "ab".repeat(32)));
    let record = ProviderArtifactRecord {
        key: key.clone(),
        provider_instance_name: "aggregator-primary".into(),
        origin_provider: "openai".into(),
        tenant_id: "tenant-a".into(),
        artifact_id: "video_123".into(),
        expires_at_ms: None,
        created_at_ms: 10,
    };
    db.remember_provider_artifact(&record).await.unwrap();
    assert_eq!(
        db.provider_artifact(&key, "aggregator-primary", "openai", "tenant-a", 10)
            .await
            .unwrap()
            .as_deref(),
        Some("video_123")
    );
    // The handle belongs to one Provider account, so it is scoped by origin,
    // by Provider instance and by tenant.
    assert_eq!(
        db.provider_artifact(&key, "aggregator-primary", "gemini", "tenant-a", 10)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        db.provider_artifact(&key, "another-aggregator", "openai", "tenant-a", 10)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        db.provider_artifact(&key, "aggregator-primary", "openai", "tenant-b", 10)
            .await
            .unwrap(),
        None
    );

    // A record that is already expired on arrival deletes the entry instead
    // of writing it.
    let stale = ProviderArtifactRecord {
        artifact_id: "stale-video".into(),
        expires_at_ms: Some(9),
        ..record.clone()
    };
    db.remember_provider_artifact(&stale).await.unwrap();
    assert_eq!(
        db.provider_artifact(&key, "aggregator-primary", "openai", "tenant-a", 10)
            .await
            .unwrap()
            .as_deref(),
        Some("video_123")
    );

    // Forgetting is guarded by the handle that was read, so a stale expiry
    // cannot drop a handle a concurrent call already refreshed.
    db.forget_provider_artifact(
        &key,
        "aggregator-primary",
        "openai",
        "tenant-a",
        "different-id",
    )
    .await
    .unwrap();
    assert!(db
        .provider_artifact(&key, "aggregator-primary", "openai", "tenant-a", 10)
        .await
        .unwrap()
        .is_some());
    db.forget_provider_artifact(
        &key,
        "aggregator-primary",
        "openai",
        "tenant-a",
        "video_123",
    )
    .await
    .unwrap();
    assert_eq!(
        db.provider_artifact(&key, "aggregator-primary", "openai", "tenant-a", 10)
            .await
            .unwrap(),
        None
    );

    let expiring_key =
        ProviderArtifactKey::ContentDigest(format!("sha256:{}", "ef".repeat(32)));
    let expiring = ProviderArtifactRecord {
        key: expiring_key.clone(),
        artifact_id: "video_expiring".into(),
        expires_at_ms: Some(20),
        ..record.clone()
    };
    db.remember_provider_artifact(&expiring).await.unwrap();
    assert_eq!(
        db.provider_artifact(
            &expiring_key,
            "aggregator-primary",
            "openai",
            "tenant-a",
            19
        )
        .await
        .unwrap()
        .as_deref(),
        Some("video_expiring")
    );
    assert_eq!(
        db.provider_artifact(
            &expiring_key,
            "aggregator-primary",
            "openai",
            "tenant-a",
            20
        )
        .await
        .unwrap(),
        None
    );

    // A key that is not a content digest is rejected rather than silently
    // stored under an unusable key.
    assert!(db
        .remember_provider_artifact(&ProviderArtifactRecord {
            key: ProviderArtifactKey::ContentDigest("not-a-digest".into()),
            ..record.clone()
        })
        .await
        .is_err());
}

#[tokio::test]
async fn completing_a_downloaded_artifact_digest_files_the_handle_under_the_digest_key() {
    let db = db().await;
    let mut pending = ArtifactUrlSourceRecord {
        url: "https://provider.example/files/generated".into(),
        provider_instance_name: "aggregator-primary".into(),
        protocol_adapter_id: "aggregator-adapter".into(),
        origin_provider: "openai".into(),
        artifact_id: Some("video_456".into()),
        content_digest: None,
        expires_at_ms: Some(100),
        tenant_id: "tenant-b".into(),
        user_id: "user-b".into(),
        caller_app_id: None,
        request_id: "request-b".into(),
        created_at_ms: 11,
    };
    db.remember_artifact_url_source(&pending).await.unwrap();
    let downloaded_digest = format!("sha256:{}", "cd".repeat(32));
    db.complete_artifact_url_digest(&pending, &downloaded_digest, 12)
        .await
        .unwrap();
    pending.content_digest = Some(downloaded_digest.clone());
    assert_eq!(
        db.artifact_url_source(&pending.url, 12).await.unwrap(),
        Some(pending)
    );
    // Reading the artifact back is what produced the digest, so the handle
    // becomes reachable by digest too — for the owning tenant only.
    let key = ProviderArtifactKey::ContentDigest(downloaded_digest);
    assert_eq!(
        db.provider_artifact(&key, "aggregator-primary", "openai", "tenant-b", 12)
            .await
            .unwrap()
            .as_deref(),
        Some("video_456")
    );
    assert_eq!(
        db.provider_artifact(&key, "aggregator-primary", "openai", "tenant-a", 12)
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn provider_artifacts_are_keyed_by_object_id_without_a_digest() {
    let db = db().await;
    let key = ProviderArtifactKey::ObjectId(format!("cyfile:{}", "ab".repeat(32)));
    let record = ProviderArtifactRecord {
        key: key.clone(),
        provider_instance_name: "aggregator-primary".into(),
        origin_provider: "gemini".into(),
        tenant_id: "tenant-a".into(),
        artifact_id: "files/abc123".into(),
        expires_at_ms: None,
        created_at_ms: 10,
    };
    // No content digest is available anywhere in this record: the whole
    // point of the object key is that the entry is usable without ever
    // having read the payload.
    db.remember_provider_artifact(&record).await.unwrap();
    assert_eq!(
        db.provider_artifact(&key, "aggregator-primary", "gemini", "tenant-a", 10)
            .await
            .unwrap()
            .as_deref(),
        Some("files/abc123")
    );
    // Scoped by Provider instance, origin and tenant, exactly like the
    // digest key — both key kinds share one table.
    assert_eq!(
        db.provider_artifact(&key, "aggregator-primary", "openai", "tenant-a", 10)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        db.provider_artifact(&key, "another-aggregator", "gemini", "tenant-a", 10)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        db.provider_artifact(&key, "aggregator-primary", "gemini", "tenant-b", 10)
            .await
            .unwrap(),
        None
    );

    // The two key columns never collide: the same text filed under the other
    // kind stays a separate row.
    let digest_key = ProviderArtifactKey::ContentDigest(format!("sha256:{}", "cd".repeat(32)));
    db.remember_provider_artifact(&ProviderArtifactRecord {
        key: digest_key.clone(),
        artifact_id: "video_456".into(),
        origin_provider: "gemini".into(),
        ..record.clone()
    })
    .await
    .unwrap();
    assert_eq!(
        db.provider_artifact(&digest_key, "aggregator-primary", "gemini", "tenant-a", 10)
            .await
            .unwrap()
            .as_deref(),
        Some("video_456")
    );
    assert_eq!(
        db.provider_artifact(&key, "aggregator-primary", "gemini", "tenant-a", 10)
            .await
            .unwrap()
            .as_deref(),
        Some("files/abc123")
    );
    db.forget_provider_artifact(
        &digest_key,
        "aggregator-primary",
        "gemini",
        "tenant-a",
        "video_456",
    )
    .await
    .unwrap();
    assert_eq!(
        db.provider_artifact(&digest_key, "aggregator-primary", "gemini", "tenant-a", 10)
            .await
            .unwrap(),
        None
    );
    // Dropping the digest row left the object row alone.
    assert_eq!(
        db.provider_artifact(&key, "aggregator-primary", "gemini", "tenant-a", 10)
            .await
            .unwrap()
            .as_deref(),
        Some("files/abc123")
    );

    // A record that is already expired on arrival deletes the entry instead
    // of writing it.
    let stale = ProviderArtifactRecord {
        artifact_id: "files/stale".into(),
        expires_at_ms: Some(9),
        ..record.clone()
    };
    db.remember_provider_artifact(&stale).await.unwrap();
    assert_eq!(
        db.provider_artifact(&key, "aggregator-primary", "gemini", "tenant-a", 10)
            .await
            .unwrap()
            .as_deref(),
        Some("files/abc123")
    );

    let expiring = ProviderArtifactRecord {
        key: ProviderArtifactKey::ObjectId(format!("cyfile:{}", "ef".repeat(32))),
        artifact_id: "files/expiring".into(),
        expires_at_ms: Some(20),
        ..record.clone()
    };
    db.remember_provider_artifact(&expiring).await.unwrap();
    assert_eq!(
        db.provider_artifact(
            &expiring.key,
            "aggregator-primary",
            "gemini",
            "tenant-a",
            19
        )
        .await
        .unwrap()
        .as_deref(),
        Some("files/expiring")
    );
    assert_eq!(
        db.provider_artifact(
            &expiring.key,
            "aggregator-primary",
            "gemini",
            "tenant-a",
            20
        )
        .await
        .unwrap(),
        None
    );

    // A key that is not an object id is rejected rather than silently stored
    // under an unusable key.
    assert!(db
        .remember_provider_artifact(&ProviderArtifactRecord {
            key: ProviderArtifactKey::ObjectId("not-an-object-id".into()),
            ..record.clone()
        })
        .await
        .is_err());
}

#[tokio::test]
async fn artifact_scope_records_the_creating_tenant_once() {
    let db = db().await;
    db.remember_artifact_scope("cyfile:artifact", "tenant-a", "user-a", Some("app-a"), 1)
        .await
        .unwrap();
    db.remember_artifact_scope("cyfile:artifact", "tenant-b", "user-b", Some("app-b"), 2)
        .await
        .unwrap();
    assert_eq!(
        db.artifact_owner("cyfile:artifact").await.unwrap(),
        Some(("tenant-a".to_owned(), "user-a".to_owned()))
    );
    assert_eq!(db.artifact_owner("cyfile:missing").await.unwrap(), None);
}

fn completion(id: &str, task: &str, idem: &str, at: i64) -> ProviderCompletion {
    ProviderCompletion {
        event_id: id.into(),
        tenant_id: "tenant-a".into(),
        user_id: "user-a".into(),
        caller_app_id: Some("app-a".into()),
        task_id: task.into(),
        trace_id: Some(format!("trace-{id}")),
        idempotency_key: Some(idem.into()),
        method: ai_methods::CHAT_COMPLETIONS_CREATE.into(),
        capability: "llm".into(),
        request_model: "llm.chat".into(),
        provider_instance_name: "openai-primary".into(),
        provider_model: "gpt-5:reasoning@openai-primary".into(),
        usage: Some(AiUsage {
            input_tokens: Some(10),
            output_tokens: Some(5),
            total_tokens: Some(15),
            request_units: None,
            ..AiUsage::default()
        }),
        finance_snapshot: Some(json!({"amount": 0.25, "currency": "USD"})),
        operator_id: None,
        attribution: None,
        credit: None,
        subjects: Vec::new(),
        created_at_ms: at,
        fallback_from: None,
    }
}

fn usage_event(id: &str, finance: Option<Value>, request_units: Option<u64>) -> AiccUsageEvent {
    let usage = AiUsage {
        input_tokens: None,
        output_tokens: None,
        total_tokens: None,
        request_units,
        ..AiUsage::default()
    };
    AiccUsageEvent {
        event_id: id.into(),
        tenant_id: "tenant-a".into(),
        user_id: "user-a".into(),
        caller_app_id: Some("app-a".into()),
        task_id: format!("task-{id}"),
        trace_id: Some(format!("trace-{id}")),
        idempotency_key: Some(format!("idem-{id}")),
        method: ai_methods::CHAT_COMPLETIONS_CREATE.into(),
        capability: "llm".into(),
        request_model: "llm.chat".into(),
        provider_instance_name: "openai-primary".into(),
        provider_model: "gpt-5:reasoning@openai-primary".into(),
        input_tokens: None,
        output_tokens: None,
        total_tokens: None,
        request_units,
        usage_json: usage,
        finance_snapshot_json: finance,
        operator_id: None,
        attribution: None,
        credit: None,
        credit_status: None,
        subjects: Vec::new(),
        created_at_ms: 10_000,
        fallback_from: None,
        origin_zone: None,
    }
}

fn execution_record(task_id: &str, key: &str) -> ExecutionRecord {
    ExecutionRecord {
        scope: crate::execution::IdempotencyScope::new(
            "tenant-a",
            ai_methods::CHAT_COMPLETIONS_CREATE,
            key,
        )
        .unwrap(),
        usage_event_id: format!("usage-{task_id}"),
        trace_id: Some(format!("trace-{task_id}")),
        user_id: "user-a".into(),
        caller_app_id: Some("app-a".into()),
        attribution: None,
        principal: None,
        request_model: "llm.chat".into(),
        body_fingerprint: format!("fingerprint-{task_id}"),
        task_id: task_id.into(),
        event_ref: format!("event-{task_id}"),
        state: ExecutionState::Submitted,
        binding: None,
        output: None,
        error: None,
        created_at_ms: 10_000,
        expires_at_ms: 100_000_000,
    }
}

fn provider_binding() -> PinnedProviderTask {
    let reference = "system-config://secrets/aicc/openai-primary/api-key".to_string();
    let fingerprint = sha256_hex(reference.as_bytes())[..16].to_string();
    PinnedProviderTask {
        reported_cost_currency: None,
        pricing_origin: None,
        input_audio_seconds: None,
        charge: None,
        runtime_generation: 7,
        origin_provider: "openai".into(),
        exact_model: "gpt-5:reasoning@openai-primary".into(),
        provider_model_id: "gpt-5".into(),
        provider_instance_name: "openai-primary".into(),
        protocol_adapter_id: "openai-responses".into(),
        operation: "responses.create".into(),
        api_type: ApiType::Llm,
        remote_task_id: Some("remote-1".into()),
        result_artifacts: BTreeMap::new(),
        cancel_supported: true,
        resume: Some(NativeTaskResumeDescriptor {
            base_url: "https://openai-primary.invalid/v1".into(),
            credential: Some(ResumeCredential {
                reference,
                kind: ResumeCredentialKind::NamedHeader,
                header_name: Some("X-Api-Key".into()),
                fingerprint,
            }),
            resolved_parameters: BTreeMap::from([
                ("provider_model_id".into(), json!("gpt-5")),
                ("status_path".into(), json!("/tasks/{task_id}")),
                ("result_path".into(), json!("/tasks/{task_id}/result")),
                ("cancel_path".into(), json!("/tasks/{task_id}/cancel")),
            ]),
            input_leases: Vec::new(),
            resource_access_context: crate::resource::ResourceAccessContext::new(
                "tenant-a",
                "alice",
                "request-a",
            )
            .unwrap(),
            output_video_seconds: None,
            request_timeout_ms: 30_000,
            max_poll_duration_ms: 30 * 60 * 1_000,
            active_poll_elapsed_ms: 0,
            max_request_bytes: 1_048_576,
            max_response_bytes: 8_388_608,
            url_fallback: None,
        }),
        pricing: Some(PinnedPricingSnapshot {
            currency: "USD".into(),
            basis: PinnedPricingBasis::Tokens {
                cache_write_input_token: None,
                cache_write_1h_input_token: None,
                audio_input_token: None,
                image_input_token: None,
                audio_output_token: None,
                image_output_token: None,
                input_token: Some(0.000_001_25),
                cache_input_token: Some(0.000_000_125),
                output_token: Some(0.000_01),
                tiers: None,
                addons: Vec::new(),
                video_input_token: None,
                video_output_token: None,
            },
        }),
        fallback_from: None,
    }
}

fn execution_output() -> ExecutionOutput {
    ExecutionOutput {
        value: json!({"answer": 42}),
        usage: AiUsage::request_units(1),
        cost: None,
        artifacts: vec![],
    }
}

#[tokio::test]
async fn inventory_round_trip_and_corrupt_row_rebuild() {
    let db = db().await;
    assert_eq!(db.max_metadata_applied_seq().await.unwrap(), 0);
    let mut record = InventoryLkgsRecord::new(
        "openai-primary",
        "openai",
        "openai-responses",
        "f1",
        4,
        None,
        10,
        json!({"models":["gpt-5"]}),
        10,
    )
    .unwrap();
    db.upsert_inventory(&record).await.unwrap();
    record.metadata_applied_seq = 5;
    record.updated_at_ms = 20;
    db.upsert_inventory(&record).await.unwrap();
    assert_eq!(db.max_metadata_applied_seq().await.unwrap(), 5);
    assert_eq!(
        db.load_inventory("openai-primary")
            .await
            .unwrap()
            .unwrap()
            .metadata_applied_seq,
        5
    );
    sqlx::query("UPDATE aicc_provider_inventory_lkgs SET snapshot_sha256='bad'")
        .execute(&db.pool)
        .await
        .unwrap();
    assert!(db.load_inventory("openai-primary").await.unwrap().is_none());
}

#[tokio::test]
async fn execution_store_persists_claim_binding_and_terminal_cas() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("aicc.db");
    let connection = format!("sqlite://{}?mode=rwc", path.display());
    let db = AiccStorage::open(&connection, RdbBackend::Sqlite)
        .await
        .unwrap();

    let running = execution_record("task-running", "key-running");
    assert!(matches!(
        db.claim(running.clone()).await.unwrap(),
        IdempotencyClaim::Created(_)
    ));
    assert!(matches!(
        db.claim(running.clone()).await.unwrap(),
        IdempotencyClaim::Existing(existing) if existing == running
    ));
    let mut conflicting = running.clone();
    conflicting.body_fingerprint = "different".into();
    assert!(matches!(
        db.claim(conflicting).await.unwrap(),
        IdempotencyClaim::Conflict
    ));
    assert!(db
        .set_running(
            &running.task_id,
            ExecutionState::Running,
            provider_binding(),
        )
        .await
        .unwrap());
    drop(db);

    let db = AiccStorage::open(&connection, RdbBackend::Sqlite)
        .await
        .unwrap();
    let restored = db.get_task(&running.task_id).await.unwrap().unwrap();
    assert_eq!(restored.state, ExecutionState::Running);
    assert_eq!(restored.binding, Some(provider_binding()));
    let restored_binding = restored.binding.as_ref().unwrap();
    assert_eq!(
        restored_binding.resume.as_ref(),
        provider_binding().resume.as_ref()
    );
    assert_eq!(
        restored_binding.pricing.as_ref(),
        provider_binding().pricing.as_ref()
    );
    let encoded_binding = serde_json::to_string(restored_binding).unwrap();
    assert!(encoded_binding.contains("system-config://secrets/aicc/openai-primary/api-key"));
    assert!(!encoded_binding.contains("plaintext-secret"));
    assert_eq!(db.recoverable().await.unwrap().records, vec![restored]);
    assert!(db.try_cancel(&running.task_id).await.unwrap());
    assert!(!db
        .try_complete(&running.task_id, execution_output())
        .await
        .unwrap());

    let completed = execution_record("task-complete", "key-complete");
    db.claim(completed.clone()).await.unwrap();
    assert!(db
        .try_complete(&completed.task_id, execution_output())
        .await
        .unwrap());
    assert_eq!(
        db.get_task(&completed.task_id)
            .await
            .unwrap()
            .unwrap()
            .state,
        ExecutionState::Succeeded
    );

    let failed = execution_record("task-failed", "key-failed");
    db.claim(failed.clone()).await.unwrap();
    assert!(db
        .try_fail(
            &failed.task_id,
            AiccError::new(AiccErrorCode::ProviderError, "provider failed"),
        )
        .await
        .unwrap());
    assert_eq!(
        db.get_task(&failed.task_id).await.unwrap().unwrap().state,
        ExecutionState::Failed
    );

    let raced = execution_record("task-raced", "key-raced");
    db.claim(raced.clone()).await.unwrap();
    let (complete, cancel) = tokio::join!(
        db.try_complete(&raced.task_id, execution_output()),
        db.try_cancel(&raced.task_id)
    );
    assert_ne!(complete.unwrap(), cancel.unwrap());
    assert!(db.recoverable().await.unwrap().records.is_empty());
}

#[tokio::test]
async fn an_execution_of_a_removed_api_type_is_retired_without_blocking_recovery() {
    let db = db().await;
    let current = execution_record("task-current", "key-current");
    db.claim(current.clone()).await.unwrap();
    let old = execution_record("task-old-video", "key-old-video");
    db.claim(old.clone()).await.unwrap();
    let mut binding = serde_json::to_value(provider_binding()).unwrap();
    binding["api_type"] = json!("video.txt2video");
    binding["charge"] = json!({
        "attempt_id": "attempt-old", "task_id": old.task_id, "usage_event_id": "usage-old",
        "user_id": "user-a", "provider_instance_name": "p", "exact_model": "m@p",
        "admitted_at_ms": 1, "subjects": ["type:user"], "token_metered": true,
        "price": {"kind": "free", "provider_coefficient": 0.0, "model_coefficient": 1.0}
    });
    let mut old_json = serde_json::to_value(&old).unwrap();
    old_json["state"] = json!("running");
    old_json["binding"] = binding;
    sqlx::query("UPDATE aicc_execution_record SET state='running',record_json=? WHERE task_id=?")
        .bind(old_json.to_string())
        .bind(&old.task_id)
        .execute(&db.pool)
        .await
        .unwrap();

    let recoverable = db.recoverable().await.unwrap();
    assert_eq!(recoverable.records, vec![current]);
    assert_eq!(recoverable.retired.len(), 1);
    assert_eq!(recoverable.retired[0].task_id, old.task_id);
    assert_eq!(
        recoverable.retired[0]
            .charge
            .as_ref()
            .map(|charge| charge.attempt_id.as_str()),
        Some("attempt-old")
    );
    let retired = db.get_task(&old.task_id).await.unwrap().unwrap();
    assert_eq!(retired.state, ExecutionState::Failed);
    assert!(retired.binding.is_none());
    assert_eq!(
        retired.error.unwrap().code,
        AiccErrorCode::UnsupportedOperation
    );
    assert!(db.recoverable().await.unwrap().retired.is_empty());
}

#[tokio::test]
async fn usage_completion_writer_is_durable_and_idempotent() {
    let db = db().await;
    let completion = UsageCompletion {
        event_id: "usage-production".into(),
        tenant_id: "tenant-a".into(),
        user_id: "user-a".into(),
        caller_app_id: Some("app-a".into()),
        task_id: "task-production".into(),
        trace_id: Some("trace-production".into()),
        idempotency_key: "idem-production".into(),
        method: ai_methods::CHAT_COMPLETIONS_CREATE.into(),
        capability: "llm".into(),
        request_model: "llm.chat".into(),
        provider_instance_name: "openai-primary".into(),
        provider_model: "gpt-5:reasoning@openai-primary".into(),
        usage: AiUsage {
            input_tokens: Some(10),
            output_tokens: Some(5),
            total_tokens: Some(15),
            request_units: None,
            ..AiUsage::default()
        },
        finance_snapshot: Some(AiCost {
            amount: 0.25,
            currency: "EUR".into(),
        }),
        pricing_origin: None,
        operator_id: None,
        attribution: None,
        credit: Some((250_000, buckyos_api::CreditChargeStatus::Charged)),
        subjects: vec!["type:user".into(), "group:students".into()],
        completed_at_ms: 10_000,
        fallback_from: None,
    };
    db.write_once(completion.clone()).await.unwrap();
    db.write_once(completion).await.unwrap();

    let result = db
        .query_usage(
            &QueryUsageRequest::new(UsageQueryTimeRange::Explicit {
                start_time_ms: 10_000,
                end_time_ms: 10_001,
            }),
            10_001,
        )
        .await
        .unwrap();
    assert_eq!(result.total.as_ref().unwrap().total_requests, 1);
    assert_eq!(result.total.as_ref().unwrap().consumed_request_units, 1);
    assert_eq!(result.total.as_ref().unwrap().finance_totals, vec![Money::new(0.25, "EUR")]);
    assert!(result.total.as_ref().unwrap().finance_complete);
}

#[tokio::test]
async fn usage_is_optional_deduplicated_and_queryable() {
    let db = db().await;
    let mut missing = completion("e0", "t0", "i0", 9_000);
    missing.usage = None;
    assert_eq!(
        db.write_provider_completion(missing).await.unwrap(),
        UsageWriteOutcome::Inserted
    );
    assert_eq!(
        db.write_provider_completion(completion("e1", "t1", "i1", 9_000))
            .await
            .unwrap(),
        UsageWriteOutcome::Inserted
    );
    assert_eq!(
        db.write_provider_completion(completion("e2", "t1", "i2", 10_000))
            .await
            .unwrap(),
        UsageWriteOutcome::Duplicate
    );
    assert_eq!(
        db.write_provider_completion(completion("e3", "t3", "i1", 10_000))
            .await
            .unwrap(),
        UsageWriteOutcome::Duplicate
    );
    db.write_provider_completion(completion("e4", "t4", "i4", 10_000))
        .await
        .unwrap();
    db.claim(execution_record("t4", "i4")).await.unwrap();
    db.try_complete("t4", execution_output()).await.unwrap();
    db.claim(execution_record("t1", "i1")).await.unwrap();
    db.try_fail("t1", AiccError::new(AiccErrorCode::ProviderError, "failed"))
        .await
        .unwrap();
    let request = QueryUsageRequest {
        time_range: UsageQueryTimeRange::Explicit {
            start_time_ms: 1,
            end_time_ms: 20_000,
        },
        filters: UsageQueryFilters::default(),
        group_by: vec![
            UsageQueryGroup::ProviderInstanceName,
            UsageQueryGroup::Method,
            UsageQueryGroup::UserId,
        ],
        group_limit: None,
        group_offset: None,
        time_bucket: Some(UsageQueryBucket::Hour),
        output_mode: UsageQueryOutputMode::SummaryAndEvents,
        limit: Some(1),
        cursor: None,
        sort_order: None,
        zone_wide: false,
    };
    let first = db.query_usage(&request, 20_000).await.unwrap();
    assert_eq!(first.total.as_ref().unwrap().total_requests, 3);
    assert_eq!(first.total.as_ref().unwrap().total_tokens, 30);
    assert_eq!(first.total.as_ref().unwrap().consumed_request_units, 3);
    assert_eq!(first.total.as_ref().unwrap().finance_totals, vec![Money::new(0.75, "USD")]);
    assert!(first.total.as_ref().unwrap().finance_complete);
    assert_eq!(first.grouped.len(), 1);
    assert_eq!(first.grouped[0].group["user_id"], "user-a");
    assert_eq!(
        first.grouped[0].group["method"],
        ai_methods::CHAT_COMPLETIONS_CREATE
    );
    assert_eq!(
        first.grouped[0].group["provider_instance_name"],
        "openai-primary"
    );
    assert_eq!(first.grouped[0].aggregate, first.total.clone().unwrap());
    assert_eq!(first.buckets.len(), 1);
    assert_eq!(first.buckets[0].aggregate, first.total.clone().unwrap());
    assert_eq!(first.events.len(), 1);
    assert_eq!(
        first.execution_states,
        HashMap::from([("e4".into(), "succeeded".into())])
    );
    assert!(first.next_cursor.is_some());
    let mut next = request;
    next.cursor = first.next_cursor;
    let second = db.query_usage(&next, 20_000).await.unwrap();
    assert_eq!(second.events.len(), 1);
    assert_eq!(
        second.execution_states,
        HashMap::from([("e1".into(), "failed".into())])
    );
    next.cursor = second.next_cursor;
    let last = db.query_usage(&next, 20_000).await.unwrap();
    assert_eq!(last.events[0].event_id, "e0");
    assert!(last.execution_states.is_empty());
}

#[tokio::test]
async fn five_minute_usage_buckets_preserve_boundaries_and_token_totals() {
    let db = db().await;
    for (id, at, tenant, input, output, total) in [
        ("before", 300_000, "tenant-a", Some(100), Some(50), Some(150)),
        ("start", 300_001, "tenant-a", Some(10), Some(5), Some(15)),
        ("last", 599_999, "tenant-a", Some(20), Some(7), None),
        ("next", 600_000, "tenant-a", Some(30), Some(9), None),
        ("input-only", 600_001, "tenant-a", Some(40), None, None),
        ("output-only", 600_002, "tenant-a", None, Some(11), None),
        ("explicit-zero", 600_003, "tenant-a", Some(2), Some(3), Some(0)),
        ("missing", 600_004, "tenant-a", None, None, None),
        ("total-only", 600_005, "tenant-a", None, None, Some(12)),
        ("other", 900_000, "tenant-b", Some(100), Some(50), None),
        ("end", 1_200_000, "tenant-a", Some(100), Some(50), None),
    ] {
        let mut event = completion(id, id, id, at);
        event.tenant_id = tenant.into();
        event.usage = Some(AiUsage {
            input_tokens: input,
            output_tokens: output,
            total_tokens: total,
            ..AiUsage::default()
        });
        db.write_provider_completion(event).await.unwrap();
    }
    let request: QueryUsageRequest = serde_json::from_value(json!({
        "time_range": {
            "kind": "explicit",
            "start_time_ms": 300_001,
            "end_time_ms": 1_200_000
        },
        "filters": { "tenant_ids": ["tenant-a"] },
        "group_by": ["provider_instance_name"],
        "time_bucket": "five_minutes",
        "output_mode": "summary_and_events"
    }))
    .unwrap();
    let result = db.query_usage(&request, 1_200_000).await.unwrap();
    assert_eq!(result.total.as_ref().unwrap().total_requests, 8);
    assert_eq!(result.total.as_ref().unwrap().input_tokens, 102);
    assert_eq!(result.total.as_ref().unwrap().output_tokens, 35);
    assert_eq!(result.total.as_ref().unwrap().total_tokens, 144);
    assert_eq!(result.grouped.len(), 1);
    assert_eq!(result.grouped[0].aggregate, result.total.clone().unwrap());
    assert_eq!(aggregate(&result.events), result.total.clone().unwrap());
    assert_eq!(
        result
            .buckets
            .iter()
            .map(|bucket| (
                bucket.bucket_start_ms,
                bucket.aggregate.input_tokens,
                bucket.aggregate.output_tokens,
                bucket.aggregate.total_tokens,
            ))
            .collect::<Vec<_>>(),
        vec![(300_000, 30, 12, 42), (600_000, 72, 23, 102)]
    );
}

#[test]
fn finance_aggregation_is_currency_explicit_and_fail_closed() {
    let empty = aggregate(std::iter::empty());
    assert_eq!(empty, UsageAggregate::default());

    let complete = [
        usage_event(
            "one",
            Some(json!({"amount": 0.25, "currency": " usd "})),
            None,
        ),
        usage_event(
            "two",
            Some(json!({"amount": 0.25, "currency": "USD"})),
            Some(0),
        ),
        usage_event(
            "three",
            Some(json!({"amount": 0.25, "currency": "usd"})),
            Some(3),
        ),
    ];
    let complete = aggregate(&complete);
    assert_eq!(complete.consumed_request_units, 5);
    assert_eq!(complete.finance_totals, vec![Money::new(0.75, "USD")]);
    assert!(complete.finance_complete);

    let partial = [
        usage_event(
            "priced",
            Some(json!({"amount": 0.25, "currency": "USD"})),
            None,
        ),
        usage_event("missing", None, None),
    ];
    let partial = aggregate(&partial);
    assert_eq!(partial.finance_totals, vec![Money::new(0.25, "USD")]);
    assert!(!partial.finance_complete);

    for (id, finance) in [
        ("negative", json!({"amount": -0.1, "currency": "USD"})),
        ("not-number", json!({"amount": "0.1", "currency": "USD"})),
        ("no-amount", json!({"currency": "USD"})),
        ("no-currency", json!({"amount": 0.1})),
        ("empty-currency", json!({"amount": 0.1, "currency": " "})),
    ] {
        let event = usage_event(id, Some(finance), None);
        let invalid = aggregate([&event]);
        assert!(invalid.finance_totals.is_empty(), "{id}");
        assert!(!invalid.finance_complete, "{id}");
    }

    let mixed = [
        usage_event(
            "dollars",
            Some(json!({"amount": 0.25, "currency": "USD"})),
            None,
        ),
        usage_event(
            "euros",
            Some(json!({"amount": 0.25, "currency": "EUR"})),
            None,
        ),
    ];
    let mixed = aggregate(&mixed);
    assert_eq!(
        mixed.finance_totals,
        vec![Money::new(0.25, "EUR"), Money::new(0.25, "USD")]
    );
    assert!(mixed.finance_complete);

    let overflow = [
        usage_event(
            "huge-one",
            Some(json!({"amount": 1.0e308, "currency": "JPY"})),
            None,
        ),
        usage_event(
            "huge-two",
            Some(json!({"amount": 1.0e308, "currency": "JPY"})),
            None,
        ),
        usage_event(
            "valid-dollars",
            Some(json!({"amount": 0.5, "currency": "USD"})),
            None,
        ),
    ];
    let overflow = aggregate(&overflow);
    assert_eq!(overflow.finance_totals, vec![Money::new(0.5, "USD")]);
    assert!(!overflow.finance_complete);
}

#[tokio::test]
async fn usage_identity_filters_use_half_open_time_range() {
    let db = db().await;
    db.write_provider_completion(completion("start", "task-start", "idem-start", 10_000))
        .await
        .unwrap();
    db.write_provider_completion(completion("end", "task-end", "idem-end", 11_000))
        .await
        .unwrap();
    let request = QueryUsageRequest {
        time_range: UsageQueryTimeRange::Explicit {
            start_time_ms: 10_000,
            end_time_ms: 11_000,
        },
        filters: UsageQueryFilters {
            user_ids: vec!["user-a".into()],
            methods: vec![ai_methods::CHAT_COMPLETIONS_CREATE.into()],
            provider_instance_names: vec!["openai-primary".into()],
            ..UsageQueryFilters::default()
        },
        group_by: vec![],
        group_limit: None,
        group_offset: None,
        time_bucket: None,
        output_mode: UsageQueryOutputMode::Events,
        limit: None,
        cursor: None,
        sort_order: None,
        zone_wide: false,
    };
    let response = db.query_usage(&request, 12_000).await.unwrap();
    assert_eq!(response.total.as_ref().unwrap().total_requests, 1);
    assert_eq!(response.events[0].event_id, "start");

    let mut invalid = completion("bad", "task-bad", "idem-bad", 12_000);
    invalid.method = "provider.list".into();
    assert!(matches!(
        db.write_provider_completion(invalid).await,
        Err(StorageError::InvalidRecord(_))
    ));
}

#[tokio::test]
async fn usage_system_app_filters_match_missing_empty_and_literal_system_ids() {
    let db = db().await;
    let mut system = completion("system", "task-system", "idem-system", 10_000);
    system.caller_app_id = None;
    db.write_provider_completion(system).await.unwrap();
    db.write_provider_completion(completion("app", "task-app", "idem-app", 10_001))
        .await
        .unwrap();

    for (id, caller) in [("literal-system", "system"), ("empty-system", "")] {
        let mut event = completion(id, &format!("task-{id}"), &format!("idem-{id}"), 10_002);
        event.caller_app_id = Some(caller.into());
        db.write_provider_completion(event).await.unwrap();
    }
    for filters in [
        UsageQueryFilters {
            caller_app_ids: vec!["system".into()],
            ..UsageQueryFilters::default()
        },
        UsageQueryFilters {
            caller_app_query: Some("SYSTEM".into()),
            ..UsageQueryFilters::default()
        },
    ] {
        let response = db
            .query_usage(
                &QueryUsageRequest {
                    time_range: UsageQueryTimeRange::Explicit {
                        start_time_ms: 1,
                        end_time_ms: 20_000,
                    },
                    filters,
                    group_by: vec![],
                    group_limit: None,
                    group_offset: None,
                    time_bucket: None,
                    output_mode: UsageQueryOutputMode::Events,
                    limit: None,
                    cursor: None,
                    sort_order: None,
                    zone_wide: false,
                },
                20_000,
            )
            .await
            .unwrap();
        assert_eq!(response.total.as_ref().unwrap().total_requests, 3);
        assert!(response
            .events
            .iter()
            .all(|event| event.event_id.ends_with("system")));
    }
    let mut request = QueryUsageRequest::new(UsageQueryTimeRange::Explicit {
        start_time_ms: 1,
        end_time_ms: 20_000,
    });
    request.group_by = vec![UsageQueryGroup::CallerAppId];
    request.output_mode = UsageQueryOutputMode::Groups;
    let groups = db.query_usage(&request, 20_000).await.unwrap();
    let groups = groups
        .grouped
        .iter()
        .map(|row| (row.group["caller_app_id"].as_str(), row.aggregate.total_requests))
        .collect::<Vec<_>>();
    assert_eq!(groups, [("system", 3), ("app-a", 1)]);
}

fn usage_request(output_mode: UsageQueryOutputMode) -> QueryUsageRequest {
    QueryUsageRequest {
        output_mode,
        ..QueryUsageRequest::new(UsageQueryTimeRange::Explicit {
            start_time_ms: 1,
            end_time_ms: 20_000,
        })
    }
}

#[tokio::test]
async fn an_event_page_counts_matches_without_aggregating() {
    let db = db().await;
    for index in 0..5 {
        db.write_provider_completion(completion(
            &format!("e{index}"),
            &format!("t{index}"),
            &format!("i{index}"),
            10_000 + index,
        ))
        .await
        .unwrap();
    }
    let mut request = usage_request(UsageQueryOutputMode::Page);
    request.limit = Some(2);
    let first = db.query_usage(&request, 20_000).await.unwrap();
    assert_eq!(first.total, None);
    assert_eq!(first.total_count, Some(5));
    assert!(first.grouped.is_empty() && first.buckets.is_empty());
    assert_eq!(
        first.events.iter().map(|event| event.event_id.as_str()).collect::<Vec<_>>(),
        ["e4", "e3"]
    );
    request.cursor = first.next_cursor;
    request.filters.task_ids = vec!["t1".into(), "t2".into(), "t3".into()];
    let second = db.query_usage(&request, 20_000).await.unwrap();
    assert_eq!(second.total_count, Some(3));
    assert_eq!(
        second.events.iter().map(|event| event.event_id.as_str()).collect::<Vec<_>>(),
        ["e2", "e1"]
    );

    // The summary modes keep their total; event modes also say how many matched.
    let events = db
        .query_usage(&usage_request(UsageQueryOutputMode::Events), 20_000)
        .await
        .unwrap();
    assert_eq!(events.total.as_ref().unwrap().total_requests, 5);
    assert_eq!(events.total_count, Some(5));
    let summary = db
        .query_usage(&usage_request(UsageQueryOutputMode::Summary), 20_000)
        .await
        .unwrap();
    assert_eq!(summary.total_count, None);
    assert!(summary.events.is_empty());
}

#[tokio::test]
async fn group_pages_are_largest_first_and_keep_every_currency() {
    let db = db().await;
    // model-b: 2 calls, 30 tokens in two currencies; model-a and model-c tie on
    // tokens and are ordered by requests, then name.
    let calls = [
        ("b1", "model-b", 15, "USD"),
        ("b2", "model-b", 15, "EUR"),
        ("c1", "model-c", 10, "USD"),
        ("a1", "model-a", 5, "USD"),
        ("a2", "model-a", 5, "USD"),
        ("d1", "model-d", 1, "USD"),
    ];
    for (index, (id, model, tokens, currency)) in calls.into_iter().enumerate() {
        let mut call = completion(id, &format!("t-{id}"), &format!("i-{id}"), 10_000 + index as i64);
        call.provider_model = model.into();
        call.usage = Some(AiUsage {
            total_tokens: Some(tokens),
            ..AiUsage::default()
        });
        call.finance_snapshot = Some(json!({"amount": 1.0, "currency": currency}));
        db.write_provider_completion(call).await.unwrap();
    }
    let mut request = usage_request(UsageQueryOutputMode::Groups);
    request.group_by = vec![UsageQueryGroup::ProviderModel];
    request.group_limit = Some(2);
    let first = db.query_usage(&request, 20_000).await.unwrap();
    assert_eq!(first.total, None);
    let models = |response: &QueryUsageResponse| {
        response
            .grouped
            .iter()
            .map(|row| row.group["provider_model"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(models(&first), ["model-b", "model-a"]);
    assert_eq!(
        first.grouped[0].aggregate.finance_totals,
        vec![Money::new(1.0, "EUR"), Money::new(1.0, "USD")]
    );
    assert_eq!(first.next_group_offset, Some(2));
    request.group_offset = first.next_group_offset;
    let second = db.query_usage(&request, 20_000).await.unwrap();
    assert_eq!(models(&second), ["model-c", "model-d"]);
    assert_eq!(second.next_group_offset, None);
    request.group_offset = Some(10);
    assert!(db.query_usage(&request, 20_000).await.unwrap().grouped.is_empty());

    // A summary pages its groups the same way and still has its total.
    request.output_mode = UsageQueryOutputMode::Summary;
    request.group_offset = None;
    let summary = db.query_usage(&request, 20_000).await.unwrap();
    assert_eq!(models(&summary), ["model-b", "model-a"]);
    assert_eq!(summary.total.as_ref().unwrap().total_requests, 6);
}

#[tokio::test]
async fn single_part_outputs_reject_parts_they_do_not_compute() {
    let db = db().await;
    let mut page = usage_request(UsageQueryOutputMode::Page);
    page.group_by = vec![UsageQueryGroup::ProviderModel];
    let mut bucketed_page = usage_request(UsageQueryOutputMode::Page);
    bucketed_page.time_bucket = Some(UsageQueryBucket::Day);
    let ungrouped = usage_request(UsageQueryOutputMode::Groups);
    let mut bucketed_groups = usage_request(UsageQueryOutputMode::Groups);
    bucketed_groups.group_by = vec![UsageQueryGroup::ProviderModel];
    bucketed_groups.time_bucket = Some(UsageQueryBucket::Day);
    for request in [page, bucketed_page, ungrouped, bucketed_groups] {
        assert!(matches!(
            db.query_usage(&request, 20_000).await,
            Err(StorageError::InvalidRecord(_))
        ));
    }
}

#[tokio::test]
async fn metered_usage_fields_are_columns_summed_by_name() {
    let db = db().await;
    let mut speech = completion("speech", "t-speech", "i-speech", 10_000);
    speech.usage = Some(AiUsage {
        audio_seconds: Some(1.5),
        characters: Some(40),
        reported_cost: Some(9.0),
        ..AiUsage::default()
    });
    let mut image = completion("image", "t-image", "i-image", 10_001);
    image.provider_model = "image-model".into();
    image.usage = Some(AiUsage {
        image_units: Some(2),
        megapixels: Some(2.25),
        compute_seconds: Some(-1.0),
        video_input_tokens: Some(7),
        ..AiUsage::default()
    });
    let mut more_speech = completion("speech-2", "t-speech-2", "i-speech-2", 10_002);
    more_speech.usage = Some(AiUsage {
        audio_seconds: Some(2.0),
        ..AiUsage::default()
    });
    for call in [speech, image, more_speech] {
        db.write_provider_completion(call).await.unwrap();
    }
    let (seconds, images): (Option<f64>, Option<i64>) = sqlx::query_as(
        "SELECT audio_seconds, image_units FROM aicc_usage_event WHERE event_id='speech'",
    )
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!((seconds, images), (Some(1.5), None));

    let mut request = usage_request(UsageQueryOutputMode::SummaryAndEvents);
    request.group_by = vec![UsageQueryGroup::ProviderModel];
    let response = db.query_usage(&request, 20_000).await.unwrap();
    let total = response.total.clone().unwrap();
    assert_eq!(
        total.dimensions,
        BTreeMap::from([
            ("audio_seconds".to_string(), 3.5),
            ("characters".to_string(), 40.0),
            ("image_units".to_string(), 2.0),
            ("megapixels".to_string(), 2.25),
            ("video_input_tokens".to_string(), 7.0),
        ])
    );
    assert_eq!(aggregate(&response.events), total);
    let image_group = response
        .grouped
        .iter()
        .find(|row| row.group["provider_model"] == "image-model")
        .unwrap();
    assert_eq!(
        image_group.aggregate.dimensions.keys().collect::<Vec<_>>(),
        ["image_units", "megapixels", "video_input_tokens"]
    );
    // An event keeps its full usage, including what has no column.
    let speech = response.events.iter().find(|event| event.event_id == "speech").unwrap();
    assert_eq!(speech.usage_json.reported_cost, Some(9.0));
}

#[tokio::test]
async fn schema_6_gains_the_usage_dimension_columns_keeping_its_rows() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("aicc.db").display());
    {
        let storage = AiccStorage::open(&url, RdbBackend::Sqlite).await.unwrap();
        storage
            .write_provider_completion(completion("usage-old", "task-old", "idem-old", 5))
            .await
            .unwrap();
        for statement in drop_usage_dimension_columns().into_iter().chain(drop_origin_zone_columns()) {
            sqlx::query(&statement).execute(&storage.pool).await.unwrap();
        }
        sqlx::query("UPDATE aicc_schema_meta SET schema_version=6 WHERE schema_key='aicc'")
            .execute(&storage.pool)
            .await
            .unwrap();
        storage.pool.close().await;
    }
    let storage = AiccStorage::open(&url, RdbBackend::Sqlite).await.unwrap();
    let version: i64 =
        sqlx::query_scalar("SELECT schema_version FROM aicc_schema_meta WHERE schema_key='aicc'")
            .fetch_one(&storage.pool)
            .await
            .unwrap();
    assert_eq!(version, STORAGE_SCHEMA_VERSION);
    let layout = |pool: &AnyPool| {
        let pool = pool.clone();
        async move {
            sqlx::query_as::<_, (String, String)>(
                "SELECT name, sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT GLOB 'sqlite_*' ORDER BY name",
            )
            .fetch_all(&pool)
            .await
            .unwrap()
            .into_iter()
            .map(|(name, sql)| (name, sql.split_whitespace().collect::<String>()))
            .collect::<Vec<_>>()
        }
    };
    assert_eq!(layout(&storage.pool).await, layout(&db().await.pool).await);
    let mut call = completion("usage-new", "task-new", "idem-new", 6);
    call.usage = Some(AiUsage {
        image_units: Some(3),
        ..AiUsage::default()
    });
    storage.write_provider_completion(call).await.unwrap();
    let response = storage
        .query_usage(&usage_request(UsageQueryOutputMode::Summary), 100)
        .await
        .unwrap();
    let total = response.total.unwrap();
    assert_eq!(total.total_requests, 2);
    assert_eq!(total.dimensions, BTreeMap::from([("image_units".to_string(), 3.0)]));
}

#[tokio::test]
async fn schema_7_gains_the_voice_table_keeping_its_rows() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("aicc.db").display());
    {
        let storage = AiccStorage::open(&url, RdbBackend::Sqlite).await.unwrap();
        storage
            .write_provider_completion(completion("usage-old", "task-old", "idem-old", 5))
            .await
            .unwrap();
        sqlx::query("DROP TABLE aicc_voice")
            .execute(&storage.pool)
            .await
            .unwrap();
        for statement in drop_origin_zone_columns() {
            sqlx::query(&statement).execute(&storage.pool).await.unwrap();
        }
        sqlx::query("UPDATE aicc_schema_meta SET schema_version=7 WHERE schema_key='aicc'")
            .execute(&storage.pool)
            .await
            .unwrap();
        storage.pool.close().await;
    }
    let storage = AiccStorage::open(&url, RdbBackend::Sqlite).await.unwrap();
    let layout = |pool: &AnyPool| {
        let pool = pool.clone();
        async move {
            sqlx::query_as::<_, (String, String)>(
                "SELECT name, sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT GLOB 'sqlite_*' ORDER BY name",
            )
            .fetch_all(&pool)
            .await
            .unwrap()
            .into_iter()
            .map(|(name, sql)| (name, sql.split_whitespace().collect::<String>()))
            .collect::<Vec<_>>()
        }
    };
    assert_eq!(layout(&storage.pool).await, layout(&db().await.pool).await);
    let response = storage
        .query_usage(&usage_request(UsageQueryOutputMode::Summary), 100)
        .await
        .unwrap();
    assert_eq!(response.total.unwrap().total_requests, 1);
}

#[tokio::test]
async fn schema_8_voices_stay_on_their_device_and_gain_the_kept_recordings() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("aicc.db").display());
    {
        let storage = AiccStorage::open(&url, RdbBackend::Sqlite).await.unwrap();
        for statement in [
            "DROP TABLE aicc_voice",
            "DROP TABLE aicc_voice_sample",
            "CREATE TABLE aicc_voice (
                 voice_ref TEXT PRIMARY KEY, tenant_id TEXT NOT NULL, user_id TEXT NOT NULL, name TEXT,
                 exact_model TEXT NOT NULL, provider_instance_name TEXT NOT NULL, provider_model_id TEXT NOT NULL,
                 model_driver_id TEXT NOT NULL, origin_model_id TEXT NOT NULL, device_origin TEXT NOT NULL,
                 backend_voice TEXT NOT NULL UNIQUE, state TEXT NOT NULL,
                 created_at_ms BIGINT NOT NULL, revoked_at_ms BIGINT)",
            "CREATE INDEX idx_aicc_voice_owner ON aicc_voice(tenant_id, user_id, created_at_ms)",
            "CREATE INDEX idx_aicc_voice_state ON aicc_voice(state, created_at_ms)",
            "INSERT INTO aicc_voice VALUES ('vref_old','alice','alice',NULL,'tts@vllm','vllm','tts','qwen',
                 'qwen3-tts-12hz-1.7b-base','http://127.0.0.1:8091','aicc_old','active',1,NULL)",
            "UPDATE aicc_schema_meta SET schema_version=8 WHERE schema_key='aicc'",
        ]
        .into_iter()
        .map(str::to_owned)
        .chain(drop_origin_zone_columns())
        {
            sqlx::query(&statement).execute(&storage.pool).await.unwrap();
        }
        storage.pool.close().await;
    }
    let storage = AiccStorage::open(&url, RdbBackend::Sqlite).await.unwrap();
    let version: i64 =
        sqlx::query_scalar("SELECT schema_version FROM aicc_schema_meta WHERE schema_key='aicc'")
            .fetch_one(&storage.pool)
            .await
            .unwrap();
    assert_eq!(version, STORAGE_SCHEMA_VERSION);
    let old = storage.voice("vref_old").await.unwrap().unwrap();
    assert_eq!((old.custody, old.state), (VoiceCustody::Device, VoiceState::Active));
    assert_eq!(storage.voice_sample("vref_old").await.unwrap(), None);
}

#[tokio::test]
async fn route_trace_filters_are_applied_before_cursor_pagination() {
    let db = db().await;
    for (id, at, fallback, warnings, outcome) in [
        ("fallback-new", 400, true, vec!["degraded"], "succeeded"),
        ("fallback-old", 300, true, vec![], "succeeded"),
        ("warning", 200, false, vec!["slow"], "succeeded"),
        ("failed", 100, false, vec![], "failed"),
    ] {
        db.write_route_trace(&RouteTraceRecord {
            trace: AiccRouteTraceEvent {
                trace_id: id.into(),
                tenant_id: "tenant-a".into(),
                caller_app_id: Some("app-a".into()),
                task_id: format!("task-{id}"),
                request_model: "llm.chat".into(),
                selected_exact_model: Some("gpt-5@openai-primary".into()),
                provider_instance_name: Some("openai-primary".into()),
                api_type: "llm".into(),
                route_trace_json: json!({
                    "requested_model": "llm.chat",
                    "fallback": fallback.then(|| json!({"kind": "unavailable", "from": "a@x", "to": "b@y"})),
                    "warnings": warnings,
                    "ranked_candidates": []
                }),
                created_at_ms: at,
            },
            request_id: Some(format!("request-{id}")),
            route_id: None,
            provider_trace_id: None,
            scheduler_profile: Some("balanced".into()),
            outcome: Some(outcome.into()),
        })
        .await
        .unwrap();
    }

    let mut fallback = QueryRouteTraceRequest {
        limit: Some(1),
        outcome: Some("fallback".into()),
        ..QueryRouteTraceRequest::default()
    };
    let first = db.query_route_traces("tenant-a", &fallback).await.unwrap();
    assert_eq!(first.total_count, Some(2));
    assert_eq!(first.traces[0]["trace_id"], "fallback-new");
    assert!(first.next_cursor.is_some());
    fallback.cursor = first.next_cursor;
    let second = db.query_route_traces("tenant-a", &fallback).await.unwrap();
    assert_eq!(second.traces[0]["trace_id"], "fallback-old");
    assert!(second.next_cursor.is_none());

    for (outcome, expected) in [("warning", 2), ("failed", 1)] {
        let response = db
            .query_route_traces(
                "tenant-a",
                &QueryRouteTraceRequest {
                    outcome: Some(outcome.into()),
                    ..QueryRouteTraceRequest::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(response.total_count, Some(expected));
        assert_eq!(response.traces.len(), expected as usize);
    }
}

#[tokio::test]
async fn trace_and_usage_are_correlated() {
    let db = db().await;
    let mut usage = completion("usage-1", "task-1", "idem-1", 100);
    usage.trace_id = Some("trace-1".into());
    db.write_provider_completion(usage).await.unwrap();
    db.write_route_trace(&RouteTraceRecord {
        trace: AiccRouteTraceEvent {
            trace_id: "trace-1".into(),
            tenant_id: "tenant-a".into(),
            caller_app_id: Some("app-a".into()),
            task_id: "task-1".into(),
            request_model: "llm.chat".into(),
            selected_exact_model: Some("gpt-5@openai-primary".into()),
            provider_instance_name: Some("openai-primary".into()),
            api_type: "llm".into(),
            route_trace_json: json!({
                "request_id": "request-1",
                "api_type": "llm",
                "requested_model": "llm.chat",
                "requested_model_type": "logical",
                "selected_exact_model": "gpt-5@openai-primary",
                "selected_provider_instance_name": "openai-primary",
                "ranked_candidates": []
            }),
            created_at_ms: 100,
        },
        request_id: Some("request-1".into()),
        route_id: Some("route-1".into()),
        provider_trace_id: Some("provider-1".into()),
        scheduler_profile: Some("balanced".into()),
        outcome: Some("succeeded".into()),
    })
    .await
    .unwrap();
    let mut usage_query = QueryUsageRequest::new(UsageQueryTimeRange::Explicit {
        start_time_ms: 100,
        end_time_ms: 101,
    });
    usage_query.output_mode = UsageQueryOutputMode::Events;
    let usages = db.query_usage(&usage_query, 101).await.unwrap();
    let traces = db
        .query_route_traces(
            "tenant-a",
            &QueryRouteTraceRequest {
                limit: None,
                cursor: None,
                start_time_ms: None,
                end_time_ms: None,
                task_ids: vec!["task-1".into()],
                request_ids: vec!["request-1".into()],
                api_types: vec![],
                provider_instance_names: vec![],
                selected_exact_models: vec![],
                scheduler_profiles: vec![],
                query: None,
                outcome: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(traces.total_count, Some(1));
    assert_eq!(usages.events[0].trace_id.as_deref(), Some("trace-1"));
    assert_eq!(
        traces.traces[0]
            .pointer("/trace_id")
            .and_then(Value::as_str),
        Some("trace-1")
    );
}

#[tokio::test]
async fn schema_9_gains_the_origin_zone_keeping_usage_and_credit() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("aicc.db").display());
    {
        let storage = AiccStorage::open(&url, RdbBackend::Sqlite).await.unwrap();
        storage
            .write_provider_completion(completion("usage-old", "task-old", "idem-old", 5))
            .await
            .unwrap();
        storage
            .apply_credit_entry(CreditEntryDraft {
                user_id: "alice",
                request_id: "pay-1",
                kind: buckyos_api::CreditEntryKind::Recharge,
                amount_micro: 2_000_000,
                note: None,
                external_ref: None,
                operator: "admin",
                now_ms: 7,
            })
            .await
            .unwrap();
        for statement in drop_origin_zone_columns() {
            sqlx::query(&statement).execute(&storage.pool).await.unwrap();
        }
        sqlx::query("UPDATE aicc_schema_meta SET schema_version=9 WHERE schema_key='aicc'")
            .execute(&storage.pool)
            .await
            .unwrap();
        storage.pool.close().await;
    }
    let storage = AiccStorage::open(&url, RdbBackend::Sqlite).await.unwrap();
    let version: i64 =
        sqlx::query_scalar("SELECT schema_version FROM aicc_schema_meta WHERE schema_key='aicc'")
            .fetch_one(&storage.pool)
            .await
            .unwrap();
    assert_eq!(version, STORAGE_SCHEMA_VERSION);
    let layout = |pool: &AnyPool| {
        let pool = pool.clone();
        async move {
            let rows: Vec<(String, String)> = sqlx::query_as(
                "SELECT name, sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT GLOB 'sqlite_*' ORDER BY name",
            )
            .fetch_all(&pool)
            .await
            .unwrap();
            rows.into_iter()
                .map(|(name, sql)| (name, sql.split_whitespace().collect::<String>()))
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(layout(&storage.pool).await, layout(&db().await.pool).await);
    let entry = storage.credit_entry("pay-1").await.unwrap().unwrap();
    assert_eq!((entry.amount.as_str(), entry.origin_zone), ("2", None));
    let usage = storage
        .query_usage(&usage_request(UsageQueryOutputMode::Events), 100)
        .await
        .unwrap();
    assert_eq!(usage.events.len(), 1);
    assert_eq!(usage.events[0].origin_zone, None);
}

/// #782: an ascending page starts at the oldest event; a timestamp
/// shared across a page boundary is neither repeated nor skipped; both
/// orders count the same events; a cursor only fits its own order.
#[tokio::test]
async fn usage_pages_in_either_order_across_equal_timestamps() {
    let db = db().await;
    // e1..e5: three share t=200 and straddle the 2-event pages.
    for (id, at) in [("e1", 100), ("e3", 200), ("e2", 200), ("e4", 200), ("e5", 300)] {
        db.write_provider_completion(completion(id, &format!("task-{id}"), &format!("idem-{id}"), at))
            .await
            .unwrap();
    }
    let mut request = QueryUsageRequest::new(UsageQueryTimeRange::Explicit {
        start_time_ms: 100,
        end_time_ms: 301,
    });
    request.output_mode = UsageQueryOutputMode::Page;
    request.limit = Some(2);
    let pages = |mut request: QueryUsageRequest| {
        let db = &db;
        async move {
            let mut ids = Vec::new();
            let mut counts = Vec::new();
            loop {
                let page = db.query_usage(&request, 1_000).await.unwrap();
                counts.push(page.total_count);
                ids.extend(page.events.into_iter().map(|event| event.event_id));
                match page.next_cursor {
                    Some(cursor) => request.cursor = Some(cursor),
                    None => return (ids, counts),
                }
            }
        }
    };
    let (newest, counts) = pages(request.clone()).await;
    assert_eq!(newest, ["e5", "e4", "e3", "e2", "e1"]);
    assert!(counts.iter().all(|count| *count == Some(5)));
    let mut explicit = request.clone();
    explicit.sort_order = Some(UsageSortOrder::Desc);
    assert_eq!(pages(explicit.clone()).await.0, newest);
    let mut ascending = request.clone();
    ascending.sort_order = Some(UsageSortOrder::Asc);
    let (oldest, counts) = pages(ascending.clone()).await;
    assert_eq!(oldest, ["e1", "e2", "e3", "e4", "e5"]);
    assert!(counts.iter().all(|count| *count == Some(5)));
    // The events modes page the same way.
    let mut events = ascending.clone();
    events.output_mode = UsageQueryOutputMode::Events;
    let first = db.query_usage(&events, 1_000).await.unwrap();
    assert_eq!(first.total.unwrap().total_requests, 5);
    assert_eq!(
        first.events.iter().map(|event| event.event_id.as_str()).collect::<Vec<_>>(),
        ["e1", "e2"]
    );
    // A cursor of one order is refused by the other.
    let asc_cursor = db.query_usage(&ascending, 1_000).await.unwrap().next_cursor;
    let desc_cursor = db.query_usage(&explicit, 1_000).await.unwrap().next_cursor;
    explicit.cursor = asc_cursor;
    assert!(matches!(
        db.query_usage(&explicit, 1_000).await,
        Err(StorageError::InvalidCursor)
    ));
    ascending.cursor = desc_cursor;
    assert!(matches!(
        db.query_usage(&ascending, 1_000).await,
        Err(StorageError::InvalidCursor)
    ));
    // The wire name of the parameter.
    let wire = serde_json::to_value(&events).unwrap();
    assert_eq!(wire["sort_order"], "asc");
    assert!(serde_json::to_value(&request).unwrap().get("sort_order").is_none());
}

#[test]
fn postgres_placeholders_are_numbered() {
    assert_eq!(placeholders("a=? AND b=?"), "a=$1 AND b=$2")
}
