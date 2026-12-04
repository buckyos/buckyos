use crate::error::{StorageError, StorageResult};
use crate::execution::{
    ExecutionOutput, ExecutionRecord, ExecutionState, ExecutionStore, IdempotencyClaim,
    IdempotencyScope, PinnedProviderTask, RecoverableExecutions, RetiredExecution,
    UsageCompletion, UsageCompletionPort,
};
use async_trait::async_trait;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use buckyos_api::{
    ai_methods, get_rdb_instance, AiUsage, AiccError, AiccErrorCode, AiccRouteTraceEvent,
    AiccUsageEvent, Money, QueryRouteTraceRequest, QueryRouteTraceResponse, QueryUsageRequest,
    QueryUsageResponse, RdbBackend, UsageAggregate, UsageBucketedRow, UsageGroupedRow,
    UsageQueryFilters, UsageQueryGroup, UsageQueryOutputMode, UsageQueryTimeRange, UsageSortOrder,
    AICC_USAGE_LOG_RDB_INSTANCE_ID,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::any::{install_default_drivers, AnyPoolOptions, AnyRow};
use sqlx::{Any, AnyConnection, AnyPool, Connection, Executor, QueryBuilder, Row};
use std::collections::{BTreeMap, HashMap};
use std::sync::Once;
use std::time::Duration;

mod api_token;
mod policy;
mod routing;
mod voice;
pub(crate) use api_token::ApiTokenRecord;
pub(crate) use voice::{VoiceCustody, VoiceRecord, VoiceSample, VoiceState};
pub(crate) use policy::{
    new_policy_id, ChargeOutcome, CounterState, CreditEntryDraft, PolicyWriteError,
};

const SERVICE_NAME: &str = "aicc";
const STORAGE_SCHEMA_VERSION: i64 = 10;
const INVENTORY_SCHEMA_VERSION: i64 = 1;
const DEFAULT_LIMIT: usize = 100;
const MAX_LIMIT: usize = 1_000;
static INSTALL_DRIVERS: Once = Once::new();

/// The complete current table set, applied together with `policy::POLICY_SCHEMA`
/// only when the database holds no AICC table yet.
const SCHEMA: &str = include_str!("schema.sql");

/// A metered `AiUsage` field stored in its own `aicc_usage_event` column.
#[derive(Debug, Clone, Copy)]
enum UsageDimension {
    Count(Option<u64>),
    Amount(Option<f64>),
}

impl UsageDimension {
    fn sql_type(self) -> &'static str {
        match self {
            Self::Count(_) => "BIGINT",
            Self::Amount(_) => "DOUBLE PRECISION",
        }
    }
}

/// The metered fields of `usage` that `UsageAggregate::dimensions` sums, in
/// column order. The token totals and `request_units` have columns of their
/// own; the reported cost is finance, not a quantity. Adding an `AiUsage`
/// field fails to compile here until it is placed: a new dimension needs a
/// column at the end of `schema.sql` and a schema version.
fn usage_dimensions(usage: &AiUsage) -> [(&'static str, UsageDimension); 17] {
    let AiUsage {
        audio_input_tokens,
        image_input_tokens,
        video_input_tokens,
        audio_output_tokens,
        image_output_tokens,
        video_output_tokens,
        reported_cost: _,
        input_tokens: _,
        output_tokens: _,
        total_tokens: _,
        cache_read_input_tokens,
        cache_write_input_tokens,
        cache_write_1h_input_tokens,
        reasoning_tokens,
        image_units,
        audio_seconds,
        video_seconds,
        reference_images,
        request_units: _,
        characters,
        compute_seconds,
        megapixels,
        cost: _,
    } = usage;
    use UsageDimension::{Amount, Count};
    [
        ("cache_read_input_tokens", Count(*cache_read_input_tokens)),
        ("cache_write_input_tokens", Count(*cache_write_input_tokens)),
        ("cache_write_1h_input_tokens", Count(*cache_write_1h_input_tokens)),
        ("reasoning_tokens", Count(*reasoning_tokens)),
        ("audio_input_tokens", Count(*audio_input_tokens)),
        ("audio_output_tokens", Count(*audio_output_tokens)),
        ("image_input_tokens", Count(*image_input_tokens)),
        ("image_output_tokens", Count(*image_output_tokens)),
        ("video_input_tokens", Count(*video_input_tokens)),
        ("video_output_tokens", Count(*video_output_tokens)),
        ("image_units", Count(*image_units)),
        ("reference_images", Count(*reference_images)),
        ("characters", Count(*characters)),
        ("audio_seconds", Amount(*audio_seconds)),
        ("video_seconds", Amount(*video_seconds)),
        ("compute_seconds", Amount(*compute_seconds)),
        ("megapixels", Amount(*megapixels)),
    ]
}

/// Turns the usage and Credit tables back into their version 9 layout.
#[cfg(test)]
fn drop_origin_zone_columns() -> Vec<String> {
    ["aicc_usage_event", "aicc_credit_entry", "aicc_credit_charge"]
        .into_iter()
        .map(|table| format!("ALTER TABLE {table} DROP COLUMN origin_zone"))
        .collect()
}

/// Turns the current usage table back into its version 6 layout.
#[cfg(test)]
fn drop_usage_dimension_columns() -> Vec<String> {
    usage_dimensions(&AiUsage::default())
        .into_iter()
        .map(|(name, _)| format!("ALTER TABLE aicc_usage_event DROP COLUMN {name}"))
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct InventoryLkgsRecord {
    pub provider_instance_name: String,
    pub schema_version: i64,
    pub provider_profile_id: String,
    pub protocol_adapter_id: String,
    pub provider_model_list_fingerprint: String,
    pub metadata_applied_seq: u64,
    pub inventory_revision: Option<String>,
    pub discovered_at_ms: i64,
    pub snapshot: Value,
    pub snapshot_sha256: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

impl InventoryLkgsRecord {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        provider_instance_name: impl Into<String>,
        provider_profile_id: impl Into<String>,
        protocol_adapter_id: impl Into<String>,
        fingerprint: impl Into<String>,
        metadata_applied_seq: u64,
        inventory_revision: Option<String>,
        discovered_at_ms: i64,
        snapshot: Value,
        now_ms: i64,
    ) -> StorageResult<Self> {
        let snapshot_json = serde_json::to_string(&snapshot)?;
        let record = Self {
            provider_instance_name: provider_instance_name.into(),
            schema_version: 1,
            provider_profile_id: provider_profile_id.into(),
            protocol_adapter_id: protocol_adapter_id.into(),
            provider_model_list_fingerprint: fingerprint.into(),
            metadata_applied_seq,
            inventory_revision,
            discovered_at_ms,
            snapshot,
            snapshot_sha256: sha256_hex(snapshot_json.as_bytes()),
            created_at_ms: now_ms,
            updated_at_ms: now_ms,
        };
        record.validate()?;
        Ok(record)
    }

    fn validate(&self) -> StorageResult<()> {
        if self.provider_instance_name.trim().is_empty()
            || self.provider_profile_id.trim().is_empty()
            || self.protocol_adapter_id.trim().is_empty()
            || self.provider_model_list_fingerprint.trim().is_empty()
        {
            return Err(StorageError::InvalidRecord(
                "inventory identity is empty".into(),
            ));
        }
        if self.schema_version != INVENTORY_SCHEMA_VERSION
            || self.discovered_at_ms < 0
            || self.created_at_ms < 0
            || self.updated_at_ms < 0
        {
            return Err(StorageError::InvalidRecord(
                "invalid inventory schema or timestamp".into(),
            ));
        }
        let json = serde_json::to_string(&self.snapshot)?;
        if sha256_hex(json.as_bytes()) != self.snapshot_sha256 {
            return Err(StorageError::InvalidRecord(
                "inventory digest mismatch".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ArtifactUrlSourceRecord {
    pub url: String,
    pub provider_instance_name: String,
    pub protocol_adapter_id: String,
    pub origin_provider: String,
    pub artifact_id: Option<String>,
    pub content_digest: Option<String>,
    pub expires_at_ms: Option<i64>,
    pub tenant_id: String,
    pub user_id: String,
    pub caller_app_id: Option<String>,
    pub request_id: String,
    pub created_at_ms: i64,
}

/// Which of the two mutually exclusive key columns a Provider artifact cache
/// row is filed under.
///
/// The two kinds are not interchangeable:
///
/// - [`Self::ContentDigest`] identifies the payload, so it survives the same
///   bytes being stored under a different object name — but computing it
///   requires reading those bytes.
/// - [`Self::ObjectId`] is the object's own identity. It arrives with a
///   `ResourceRef::NamedObject` for free and can be looked up without reading
///   the payload, but it *includes* the object's name and attributes, so the
///   same bytes under a different name hash to a different object id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProviderArtifactKey {
    ContentDigest(String),
    ObjectId(String),
}

impl ProviderArtifactKey {
    /// The two key columns, exactly one of which is non-empty.
    fn columns(&self) -> (String, String) {
        match self {
            Self::ContentDigest(digest) => (digest.clone(), String::new()),
            Self::ObjectId(obj_id) => (String::new(), obj_id.clone()),
        }
    }

    fn validate(&self) -> bool {
        match self {
            Self::ContentDigest(digest) => valid_content_digest(digest),
            Self::ObjectId(obj_id) => valid_obj_id(obj_id),
        }
    }
}

/// A Provider's handle for a payload it has already accepted from this zone.
///
/// This is a cache, not a source of truth: dropping a row only costs an extra
/// payload transfer on the next call. Rows are scoped by instance, origin
/// *and* tenant, because the handle belongs to the Provider account that
/// accepted it and must not be reusable by another tenant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProviderArtifactRecord {
    pub key: ProviderArtifactKey,
    pub provider_instance_name: String,
    pub origin_provider: String,
    pub tenant_id: String,
    pub artifact_id: String,
    pub expires_at_ms: Option<i64>,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct ProviderCompletion {
    pub event_id: String,
    pub tenant_id: String,
    pub user_id: String,
    pub caller_app_id: Option<String>,
    pub task_id: String,
    pub trace_id: Option<String>,
    pub idempotency_key: Option<String>,
    pub method: String,
    pub capability: String,
    pub request_model: String,
    pub provider_instance_name: String,
    pub provider_model: String,
    pub usage: Option<AiUsage>,
    pub finance_snapshot: Option<Value>,
    pub operator_id: Option<String>,
    pub attribution: Option<buckyos_api::AiccAttribution>,
    pub credit: Option<(i64, buckyos_api::CreditChargeStatus)>,
    pub subjects: Vec<String>,
    pub created_at_ms: i64,
    pub fallback_from: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UsageWriteOutcome {
    Inserted,
    Duplicate,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct RouteTraceRecord {
    pub trace: AiccRouteTraceEvent,
    pub request_id: Option<String>,
    pub route_id: Option<String>,
    pub provider_trace_id: Option<String>,
    pub scheduler_profile: Option<String>,
    pub outcome: Option<String>,
}

pub(crate) struct AiccStorage {
    pool: AnyPool,
    backend: RdbBackend,
}

impl AiccStorage {
    pub(crate) async fn open(connection: &str, backend: RdbBackend) -> StorageResult<Self> {
        INSTALL_DRIVERS.call_once(install_default_drivers);
        let connections = if backend == RdbBackend::Sqlite && connection.contains(":memory:") {
            1
        } else {
            8
        };
        let sqlite = backend == RdbBackend::Sqlite;
        let mut options = AnyPoolOptions::new().max_connections(connections);
        if sqlite {
            options = options.max_lifetime(None).idle_timeout(None);
        }
        let pool = options.connect(connection).await?;
        let storage = Self { pool, backend };
        if sqlite && connections > 1 {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
            let mut delay = Duration::from_millis(100);
            loop {
                match storage.init_sqlite_file().await {
                    Ok(()) => break,
                    Err(error) if error.is_retryable() && tokio::time::Instant::now() < deadline => {
                        tokio::time::sleep(delay).await;
                        delay = (delay * 2).min(Duration::from_secs(1));
                    }
                    Err(error) => return Err(error),
                }
            }
        } else {
            storage.init_schema().await?;
        }
        Ok(storage)
    }

    async fn init_sqlite_file(&self) -> StorageResult<()> {
        // Changing the journal mode would also modify an unsupported database.
        let mut connection = self.pool.acquire().await?;
        self.init_schema_on(&mut connection).await?;
        let mode: String = sqlx::query_scalar("PRAGMA journal_mode=WAL")
            .fetch_one(&mut *connection)
            .await?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(StorageError::InvalidRecord(format!(
                "SQLite WAL mode is required, got {mode}"
            )));
        }
        Ok(())
    }

    /// Creates the full current schema in an empty database; an existing one
    /// must already record `STORAGE_SCHEMA_VERSION`, or versions 3 through 9, which
    /// are upgraded once (version 3 loses its token quota and visibility
    /// tables, the usage history is kept; versions 4 and 5 retain policies and their bindings;
    /// earlier usage events keep their metered fields in `usage_json` only;
    /// version 7 gains the personal voice table; version 8 the custody of a
    /// voice and the recordings AICC keeps; version 9 the origin Zone of
    /// imported usage, entries and charges).
    async fn init_schema(&self) -> StorageResult<()> {
        let mut connection = self.pool.acquire().await?;
        self.init_schema_on(&mut connection).await
    }

    async fn init_schema_on(&self, connection: &mut AnyConnection) -> StorageResult<()> {
        let tables_sql = match self.backend {
            RdbBackend::Sqlite => "SELECT name FROM main.sqlite_schema",
            RdbBackend::Postgres => {
                "SELECT table_name::text FROM information_schema.tables
                 WHERE table_schema=current_schema() AND table_name LIKE 'aicc\\_%' ESCAPE '\\'"
            }
        };
        let mut transaction = match self.backend {
            RdbBackend::Sqlite => connection.begin_with("BEGIN IMMEDIATE").await?,
            RdbBackend::Postgres => connection.begin().await?,
        };
        let tables: Vec<String> = sqlx::query_scalar(tables_sql)
            .fetch_all(&mut *transaction)
            .await?;
        if tables.is_empty() {
            for statement in [SCHEMA, policy::POLICY_SCHEMA, voice::VOICE_SCHEMA]
                .into_iter()
                .flat_map(|script| script.split(';'))
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                transaction.execute(statement).await?;
            }
            let insert = self.sql(
                "INSERT INTO aicc_schema_meta (schema_key,schema_version,updated_at_ms) VALUES ('aicc',?,0)",
            );
            sqlx::query(&insert)
                .bind(STORAGE_SCHEMA_VERSION)
                .execute(&mut *transaction)
                .await?;
        } else {
            let version: Option<i64> = if tables.iter().any(|name| name == "aicc_schema_meta") {
                sqlx::query_scalar(
                    "SELECT schema_version FROM aicc_schema_meta WHERE schema_key='aicc'",
                )
                .fetch_optional(&mut *transaction)
                .await?
            } else {
                None
            };
            match version {
                Some(STORAGE_SCHEMA_VERSION) => {}
                Some(version @ 3..=9) => self.upgrade(&mut transaction, version).await?,
                Some(version) => {
                    return Err(StorageError::UnsupportedSchema(format!(
                        "schema version {version}; this build reads {STORAGE_SCHEMA_VERSION}"
                    )))
                }
                None => {
                    return Err(StorageError::UnsupportedSchema(format!(
                        "tables {tables:?} exist without a schema version"
                    )))
                }
            }
        }
        transaction.commit().await?;
        Ok(())
    }

    async fn upgrade(
        &self,
        transaction: &mut sqlx::Transaction<'_, Any>,
        version: i64,
    ) -> StorageResult<()> {
        match version {
            3 => self.upgrade_from_v3(transaction).await?,
            4 | 5 => self.upgrade_policy_catalog(transaction, version).await?,
            _ => {}
        }
        // Version 7 stores the metered usage fields in columns of their own.
        if version < 7 {
            for (name, dimension) in usage_dimensions(&AiUsage::default()) {
                transaction
                    .execute(
                        format!(
                            "ALTER TABLE aicc_usage_event ADD COLUMN {name} {}",
                            dimension.sql_type()
                        )
                        .as_str(),
                    )
                    .await?;
            }
        }
        // Version 9 records who keeps a voice; version 8 voices live on their device.
        if version == 8 {
            transaction
                .execute("ALTER TABLE aicc_voice ADD COLUMN custody TEXT NOT NULL DEFAULT 'device'")
                .await?;
        }
        // Version 10 records the Zone an imported record came from. Version 3
        // has no Credit tables yet: the policy schema above created them.
        transaction
            .execute("ALTER TABLE aicc_usage_event ADD COLUMN origin_zone TEXT")
            .await?;
        if version >= 4 {
            for table in ["aicc_credit_entry", "aicc_credit_charge"] {
                transaction
                    .execute(format!("ALTER TABLE {table} ADD COLUMN origin_zone TEXT").as_str())
                    .await?;
            }
        }
        // Version 8 adds the personal voices, version 9 the kept recordings.
        for statement in voice::VOICE_SCHEMA
            .split(';')
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            transaction.execute(statement).await?;
        }
        let update = self.sql(
            "UPDATE aicc_schema_meta SET schema_version=?, updated_at_ms=? WHERE schema_key='aicc'",
        );
        sqlx::query(&update)
            .bind(STORAGE_SCHEMA_VERSION)
            .bind(now_ms_i64())
            .execute(&mut **transaction)
            .await?;
        log::info!("AICC storage upgraded from schema version {version} to {STORAGE_SCHEMA_VERSION}");
        Ok(())
    }

    /// Version 6 separates reusable definitions from entity assignments.
    async fn upgrade_policy_catalog(
        &self,
        transaction: &mut sqlx::Transaction<'_, Any>,
        version: i64,
    ) -> StorageResult<()> {
        for statement in policy::POLICY_SCHEMA
            .split(';')
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            transaction.execute(statement).await?;
        }
        if version == 5 {
            transaction.execute("ALTER TABLE aicc_api_token ADD COLUMN policy_required INTEGER NOT NULL DEFAULT 0").await?;
        }
        transaction.execute("INSERT INTO aicc_policy_definition
            (policy_id,name,source,body_json,enabled,version,implicit,created_by)
            SELECT policy_id,subject,source,body_json,enabled,version,0,created_by FROM aicc_policy").await?;
        transaction.execute("INSERT INTO aicc_policy_assignment
            (assignment_id,policy_id,source,subject,version,created_by,created_at_ms,updated_by,updated_at_ms)
            SELECT policy_id,policy_id,source,subject,version,created_by,created_at_ms,updated_by,updated_at_ms
            FROM aicc_policy").await?;
        transaction.execute("DROP TABLE aicc_policy").await?;
        Ok(())
    }

    async fn upgrade_from_v3(&self, transaction: &mut sqlx::Transaction<'_, Any>) -> StorageResult<()> {
        for table in policy::V3_TABLES {
            transaction
                .execute(format!("DROP TABLE IF EXISTS {table}").as_str())
                .await?;
        }
        transaction
            .execute("DELETE FROM aicc_state WHERE state_key IN ('visibility_revision','visibility_seeded')")
            .await?;
        transaction
            .execute("ALTER TABLE aicc_usage_event ADD COLUMN credit_micro BIGINT")
            .await?;
        transaction
            .execute("ALTER TABLE aicc_usage_event ADD COLUMN credit_status TEXT")
            .await?;
        transaction
            .execute("ALTER TABLE aicc_usage_event ADD COLUMN fallback_from TEXT")
            .await?;
        for statement in policy::POLICY_SCHEMA
            .split(';')
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            transaction.execute(statement).await?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn pool_for_tests(&self) -> &AnyPool {
        &self.pool
    }

    pub(crate) async fn open_from_service_spec() -> StorageResult<Self> {
        let instance = get_rdb_instance(SERVICE_NAME, None, AICC_USAGE_LOG_RDB_INSTANCE_ID)
            .await
            .map_err(|e| StorageError::InvalidRecord(e.to_string()))?;
        Self::open(&instance.connection, instance.backend).await
    }

    pub(crate) async fn remember_artifact_scope(
        &self,
        obj_id: &str,
        tenant_id: &str,
        user_id: &str,
        caller_app_id: Option<&str>,
        created_at_ms: i64,
    ) -> StorageResult<()> {
        if [obj_id, tenant_id, user_id]
            .iter()
            .any(|value| value.trim().is_empty())
            || created_at_ms < 0
        {
            return Err(StorageError::InvalidRecord(
                "artifact scope fields are invalid".into(),
            ));
        }
        let sql = self.sql(
            "INSERT INTO aicc_artifact_scope
             (obj_id,tenant_id,user_id,caller_app_id,created_at_ms) VALUES (?,?,?,?,?)
             ON CONFLICT(obj_id) DO NOTHING",
        );
        let mut delay = Duration::from_millis(100);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        loop {
            match sqlx::query(&sql)
                .bind(obj_id)
                .bind(tenant_id)
                .bind(user_id)
                .bind(caller_app_id.unwrap_or_default())
                .bind(created_at_ms)
                .execute(&self.pool)
                .await
            {
                Ok(_) => return Ok(()),
                Err(error) => {
                    let error = StorageError::from(error);
                    if !error.is_retryable() || tokio::time::Instant::now() >= deadline {
                        return Err(error);
                    }
                    tokio::time::sleep(delay).await;
                    delay = (delay * 2).min(Duration::from_secs(1));
                }
            }
        }
    }

    pub(crate) async fn artifact_owner(
        &self,
        obj_id: &str,
    ) -> StorageResult<Option<(String, String)>> {
        let sql = self.sql("SELECT tenant_id,user_id FROM aicc_artifact_scope WHERE obj_id=?");
        Ok(sqlx::query(&sql)
            .bind(obj_id)
            .fetch_optional(&self.pool)
            .await?
            .map(|row| (row.get("tenant_id"), row.get("user_id"))))
    }

    pub(crate) async fn remember_artifact_url_source(
        &self,
        record: &ArtifactUrlSourceRecord,
    ) -> StorageResult<()> {
        if [
            record.url.as_str(),
            record.provider_instance_name.as_str(),
            record.protocol_adapter_id.as_str(),
            record.origin_provider.as_str(),
            record.tenant_id.as_str(),
            record.user_id.as_str(),
            record.request_id.as_str(),
        ]
        .iter()
        .any(|value| value.trim().is_empty())
            || record
                .content_digest
                .as_deref()
                .is_some_and(|digest| !valid_content_digest(digest))
            || record
                .expires_at_ms
                .is_some_and(|expires_at_ms| expires_at_ms < 0)
            || record.created_at_ms < 0
        {
            return Err(StorageError::InvalidRecord(
                "artifact URL source fields are invalid".into(),
            ));
        }
        let url_hash = sha256_hex(record.url.as_bytes());
        let sql = self.sql(
            "INSERT INTO aicc_artifact_url_source
             (url_hash,url,provider_instance_name,protocol_adapter_id,origin_provider,artifact_id,
              content_digest,expires_at_ms,tenant_id,user_id,caller_app_id,request_id,created_at_ms)
             VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)
             ON CONFLICT(url_hash) DO UPDATE SET
              provider_instance_name=excluded.provider_instance_name,
              protocol_adapter_id=excluded.protocol_adapter_id,
              origin_provider=excluded.origin_provider,
              artifact_id=excluded.artifact_id,
              content_digest=excluded.content_digest,
              expires_at_ms=excluded.expires_at_ms,
              user_id=excluded.user_id,
              caller_app_id=excluded.caller_app_id,
              request_id=excluded.request_id,
              created_at_ms=excluded.created_at_ms
             WHERE aicc_artifact_url_source.url=excluded.url
               AND aicc_artifact_url_source.tenant_id=excluded.tenant_id",
        );
        sqlx::query(&sql)
            .bind(url_hash)
            .bind(&record.url)
            .bind(&record.provider_instance_name)
            .bind(&record.protocol_adapter_id)
            .bind(&record.origin_provider)
            .bind(&record.artifact_id)
            .bind(&record.content_digest)
            .bind(record.expires_at_ms)
            .bind(&record.tenant_id)
            .bind(&record.user_id)
            .bind(record.caller_app_id.as_deref().unwrap_or_default())
            .bind(&record.request_id)
            .bind(record.created_at_ms)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub(crate) async fn artifact_url_source(
        &self,
        url: &str,
        now_ms: i64,
    ) -> StorageResult<Option<ArtifactUrlSourceRecord>> {
        if url.trim().is_empty() || now_ms < 0 {
            return Err(StorageError::InvalidRecord(
                "artifact URL must not be empty".into(),
            ));
        }
        let sql = self.sql(
            "SELECT url,provider_instance_name,protocol_adapter_id,origin_provider,artifact_id,
                    content_digest,expires_at_ms,tenant_id,user_id,caller_app_id,request_id,created_at_ms
             FROM aicc_artifact_url_source WHERE url_hash=?",
        );
        let row = sqlx::query(&sql)
            .bind(sha256_hex(url.as_bytes()))
            .fetch_optional(&self.pool)
            .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let stored_url: String = row.get("url");
        if stored_url != url {
            return Ok(None);
        }
        let expires_at_ms: Option<i64> = row.get("expires_at_ms");
        if expires_at_ms.is_some_and(|expires_at_ms| expires_at_ms <= now_ms) {
            let delete =
                self.sql("DELETE FROM aicc_artifact_url_source WHERE url_hash=? AND url=?");
            sqlx::query(&delete)
                .bind(sha256_hex(url.as_bytes()))
                .bind(url)
                .execute(&self.pool)
                .await?;
            return Ok(None);
        }
        let caller_app_id: String = row.get("caller_app_id");
        Ok(Some(ArtifactUrlSourceRecord {
            url: stored_url,
            provider_instance_name: row.get("provider_instance_name"),
            protocol_adapter_id: row.get("protocol_adapter_id"),
            origin_provider: row.get("origin_provider"),
            artifact_id: row.get("artifact_id"),
            content_digest: row.get("content_digest"),
            expires_at_ms,
            tenant_id: row.get("tenant_id"),
            user_id: row.get("user_id"),
            caller_app_id: (!caller_app_id.is_empty()).then_some(caller_app_id),
            request_id: row.get("request_id"),
            created_at_ms: row.get("created_at_ms"),
        }))
    }

    /// Record that `artifact_id` is this Provider's handle for the payload the
    /// key identifies, so a later call carrying the same payload can be answered
    /// with the handle instead of the payload itself.
    pub(crate) async fn remember_provider_artifact(
        &self,
        record: &ProviderArtifactRecord,
    ) -> StorageResult<()> {
        let (content_digest, obj_id) = record.key.columns();
        if [
            record.provider_instance_name.as_str(),
            record.origin_provider.as_str(),
            record.tenant_id.as_str(),
            record.artifact_id.as_str(),
        ]
        .iter()
        .any(|value| value.trim().is_empty())
            || !record.key.validate()
            || record
                .expires_at_ms
                .is_some_and(|expires_at_ms| expires_at_ms < 0)
            || record.created_at_ms < 0
        {
            return Err(StorageError::InvalidRecord(
                "Provider artifact fields are invalid".into(),
            ));
        }
        if record
            .expires_at_ms
            .is_some_and(|expires_at_ms| expires_at_ms <= record.created_at_ms)
        {
            return self
                .forget_provider_artifact(
                    &record.key,
                    &record.provider_instance_name,
                    &record.origin_provider,
                    &record.tenant_id,
                    &record.artifact_id,
                )
                .await;
        }
        let sql = self.sql(
            "INSERT INTO aicc_provider_artifact
             (content_digest,obj_id,provider_instance_name,origin_provider,tenant_id,
              artifact_id,expires_at_ms,created_at_ms)
             VALUES (?,?,?,?,?,?,?,?)
             ON CONFLICT(content_digest,obj_id,provider_instance_name,origin_provider,tenant_id)
             DO UPDATE SET
              artifact_id=excluded.artifact_id,expires_at_ms=excluded.expires_at_ms,
              created_at_ms=excluded.created_at_ms",
        );
        sqlx::query(&sql)
            .bind(&content_digest)
            .bind(&obj_id)
            .bind(&record.provider_instance_name)
            .bind(&record.origin_provider)
            .bind(&record.tenant_id)
            .bind(&record.artifact_id)
            .bind(record.expires_at_ms)
            .bind(record.created_at_ms)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Look up the Provider handle previously recorded for this key.
    ///
    /// A miss is not an error: the caller transfers the payload instead. Expired
    /// rows are reaped first so a handle the Provider has already dropped never
    /// comes back.
    pub(crate) async fn provider_artifact(
        &self,
        key: &ProviderArtifactKey,
        provider_instance_name: &str,
        origin_provider: &str,
        tenant_id: &str,
        now_ms: i64,
    ) -> StorageResult<Option<String>> {
        let (content_digest, obj_id) = key.columns();
        if [provider_instance_name, origin_provider, tenant_id]
            .iter()
            .any(|value| value.trim().is_empty())
            || !key.validate()
            || now_ms < 0
        {
            return Err(StorageError::InvalidRecord(
                "Provider artifact lookup fields are invalid".into(),
            ));
        }
        let mut tx = self.pool.begin().await?;
        let delete = self.sql(
            "DELETE FROM aicc_provider_artifact
             WHERE content_digest=? AND obj_id=? AND provider_instance_name=? AND origin_provider=?
               AND tenant_id=? AND expires_at_ms IS NOT NULL AND expires_at_ms<=?",
        );
        sqlx::query(&delete)
            .bind(&content_digest)
            .bind(&obj_id)
            .bind(provider_instance_name)
            .bind(origin_provider)
            .bind(tenant_id)
            .bind(now_ms)
            .execute(&mut *tx)
            .await?;
        let select = self.sql(
            "SELECT artifact_id FROM aicc_provider_artifact
             WHERE content_digest=? AND obj_id=? AND provider_instance_name=? AND origin_provider=?
               AND tenant_id=?",
        );
        let artifact_id = sqlx::query_scalar(&select)
            .bind(&content_digest)
            .bind(&obj_id)
            .bind(provider_instance_name)
            .bind(origin_provider)
            .bind(tenant_id)
            .fetch_optional(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(artifact_id)
    }

    /// Drop the handle only if it is still the one that was read.
    ///
    /// The `artifact_id` guard keeps a slow expiry from deleting a handle that a
    /// concurrent call already refreshed.
    pub(crate) async fn forget_provider_artifact(
        &self,
        key: &ProviderArtifactKey,
        provider_instance_name: &str,
        origin_provider: &str,
        tenant_id: &str,
        artifact_id: &str,
    ) -> StorageResult<()> {
        let (content_digest, obj_id) = key.columns();
        if [
            provider_instance_name,
            origin_provider,
            tenant_id,
            artifact_id,
        ]
        .iter()
        .any(|value| value.trim().is_empty())
            || !key.validate()
        {
            return Err(StorageError::InvalidRecord(
                "Provider artifact invalidation fields are invalid".into(),
            ));
        }
        let sql = self.sql(
            "DELETE FROM aicc_provider_artifact
             WHERE content_digest=? AND obj_id=? AND provider_instance_name=? AND origin_provider=?
               AND tenant_id=? AND artifact_id=?",
        );
        sqlx::query(&sql)
            .bind(&content_digest)
            .bind(&obj_id)
            .bind(provider_instance_name)
            .bind(origin_provider)
            .bind(tenant_id)
            .bind(artifact_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub(crate) async fn complete_artifact_url_digest(
        &self,
        source: &ArtifactUrlSourceRecord,
        content_digest: &str,
        completed_at_ms: i64,
    ) -> StorageResult<()> {
        if !valid_content_digest(content_digest) || completed_at_ms < 0 {
            return Err(StorageError::InvalidRecord(
                "artifact URL content digest is invalid".into(),
            ));
        }
        let mut tx = self.pool.begin().await?;
        let update = self.sql(
            "UPDATE aicc_artifact_url_source SET content_digest=?
             WHERE url_hash=? AND url=?",
        );
        sqlx::query(&update)
            .bind(content_digest)
            .bind(sha256_hex(source.url.as_bytes()))
            .bind(&source.url)
            .execute(&mut *tx)
            .await?;
        if let Some(artifact_id) = source.artifact_id.as_deref().filter(|_| {
            !source
                .expires_at_ms
                .is_some_and(|expires_at_ms| expires_at_ms <= completed_at_ms)
        }) {
            // Reading the artifact back is what produced this digest, so the
            // handle can now also be filed under the digest key. A later call
            // carrying the same payload — including as a *different* object —
            // can then be answered with the handle instead of a transfer.
            let insert = self.sql(
                "INSERT INTO aicc_provider_artifact
                 (content_digest,obj_id,provider_instance_name,origin_provider,tenant_id,
                  artifact_id,expires_at_ms,created_at_ms)
                 VALUES (?,?,?,?,?,?,?,?)
                 ON CONFLICT(content_digest,obj_id,provider_instance_name,origin_provider,tenant_id)
                 DO UPDATE SET
                  artifact_id=excluded.artifact_id,expires_at_ms=excluded.expires_at_ms,
                  created_at_ms=excluded.created_at_ms",
            );
            sqlx::query(&insert)
                .bind(content_digest)
                .bind("")
                .bind(&source.provider_instance_name)
                .bind(&source.origin_provider)
                .bind(&source.tenant_id)
                .bind(artifact_id)
                .bind(source.expires_at_ms)
                .bind(source.created_at_ms)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn upsert_inventory(&self, record: &InventoryLkgsRecord) -> StorageResult<()> {
        record.validate()?;
        let sql = self.sql("INSERT INTO aicc_provider_inventory_lkgs
          (provider_instance_name,schema_version,provider_profile_id,protocol_adapter_id,
           provider_model_list_fingerprint,metadata_applied_seq,inventory_revision,discovered_at_ms,
           snapshot_json,snapshot_sha256,created_at_ms,updated_at_ms)
          VALUES (?,?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(provider_instance_name) DO UPDATE SET
           schema_version=excluded.schema_version,provider_profile_id=excluded.provider_profile_id,
           protocol_adapter_id=excluded.protocol_adapter_id,
           provider_model_list_fingerprint=excluded.provider_model_list_fingerprint,
           metadata_applied_seq=excluded.metadata_applied_seq,inventory_revision=excluded.inventory_revision,
           discovered_at_ms=excluded.discovered_at_ms,snapshot_json=excluded.snapshot_json,
           snapshot_sha256=excluded.snapshot_sha256,updated_at_ms=excluded.updated_at_ms");
        let mut tx = self.pool.begin().await?;
        sqlx::query(&sql)
            .bind(&record.provider_instance_name)
            .bind(record.schema_version)
            .bind(&record.provider_profile_id)
            .bind(&record.protocol_adapter_id)
            .bind(&record.provider_model_list_fingerprint)
            .bind(to_i64(record.metadata_applied_seq)?)
            .bind(&record.inventory_revision)
            .bind(record.discovered_at_ms)
            .bind(serde_json::to_string(&record.snapshot)?)
            .bind(&record.snapshot_sha256)
            .bind(record.created_at_ms)
            .bind(record.updated_at_ms)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The highest metadata generation any stored inventory was built for.
    pub(crate) async fn max_metadata_applied_seq(&self) -> StorageResult<u64> {
        let sql = self.sql(
            "SELECT COALESCE(MAX(metadata_applied_seq), 0) AS seq FROM aicc_provider_inventory_lkgs",
        );
        let row = sqlx::query(&sql).fetch_one(&self.pool).await?;
        from_i64(row.try_get("seq")?)
    }

    pub(crate) async fn load_inventory(
        &self,
        name: &str,
    ) -> StorageResult<Option<InventoryLkgsRecord>> {
        let sql =
            self.sql("SELECT * FROM aicc_provider_inventory_lkgs WHERE provider_instance_name=?");
        let Some(row) = sqlx::query(&sql)
            .bind(name)
            .fetch_optional(&self.pool)
            .await?
        else {
            return Ok(None);
        };
        match inventory_from_row(row).and_then(|r| {
            r.validate()?;
            Ok(r)
        }) {
            Ok(record) => Ok(Some(record)),
            Err(_) => {
                let sql = self
                    .sql("DELETE FROM aicc_provider_inventory_lkgs WHERE provider_instance_name=?");
                sqlx::query(&sql).bind(name).execute(&self.pool).await?;
                Ok(None)
            }
        }
    }

    pub(crate) async fn write_provider_completion(
        &self,
        completion: ProviderCompletion,
    ) -> StorageResult<UsageWriteOutcome> {
        let usage = completion.usage.unwrap_or_default();
        let event = AiccUsageEvent {
            event_id: completion.event_id,
            tenant_id: completion.tenant_id,
            user_id: completion.user_id,
            caller_app_id: completion.caller_app_id,
            task_id: completion.task_id,
            trace_id: completion.trace_id,
            idempotency_key: completion.idempotency_key,
            method: completion.method,
            capability: completion.capability,
            request_model: completion.request_model,
            provider_instance_name: completion.provider_instance_name,
            provider_model: completion.provider_model,
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            total_tokens: usage.total_tokens,
            request_units: usage.request_units,
            usage_json: usage,
            finance_snapshot_json: completion.finance_snapshot,
            operator_id: completion.operator_id,
            attribution: completion.attribution,
            credit: completion
                .credit
                .map(|(micro, _)| buckyos_api::format_credit_micro(micro)),
            credit_status: completion.credit.map(|(_, status)| status),
            subjects: completion.subjects,
            created_at_ms: completion.created_at_ms,
            fallback_from: completion.fallback_from,
            origin_zone: None,
        };
        self.write_usage(&event).await
    }

    async fn write_usage(&self, e: &AiccUsageEvent) -> StorageResult<UsageWriteOutcome> {
        let mut tx = self.pool.begin().await?;
        let inserted = self.insert_usage(&mut tx, e).await?;
        if inserted {
            let subject_sql = self.sql(
                "INSERT INTO aicc_usage_event_subject (event_id,subject,created_at_ms) VALUES (?,?,?)
                 ON CONFLICT DO NOTHING",
            );
            for subject in &e.subjects {
                sqlx::query(&subject_sql)
                    .bind(&e.event_id)
                    .bind(subject)
                    .bind(e.created_at_ms)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        tx.commit().await?;
        Ok(if inserted {
            UsageWriteOutcome::Inserted
        } else {
            UsageWriteOutcome::Duplicate
        })
    }

    /// Insert one usage event unless a row with its id, its task or its
    /// idempotency key exists; `true` when inserted. The subjects are the
    /// caller's to write.
    pub(super) async fn insert_usage(
        &self,
        tx: &mut sqlx::Transaction<'_, Any>,
        e: &AiccUsageEvent,
    ) -> StorageResult<bool> {
        if [
            &e.event_id,
            &e.tenant_id,
            &e.user_id,
            &e.task_id,
            &e.method,
            &e.capability,
            &e.request_model,
            &e.provider_instance_name,
            &e.provider_model,
        ]
        .iter()
        .any(|v| v.trim().is_empty())
            || e.trace_id.as_ref().is_some_and(|v| v.trim().is_empty())
            || e.created_at_ms < 0
        {
            return Err(StorageError::InvalidRecord(
                "usage attribution is incomplete".into(),
            ));
        }
        if !ai_methods::is_ai_method(&e.method) {
            return Err(StorageError::InvalidRecord(
                "usage method is not canonical".into(),
            ));
        }
        let finance = e.finance_snapshot_json.as_ref().and_then(valid_finance);
        let credit_micro = e
            .credit
            .as_deref()
            .map(|credit| {
                buckyos_api::parse_credit_micro(credit)
                    .ok_or_else(|| StorageError::InvalidRecord("usage credit is invalid".into()))
            })
            .transpose()?;
        let dimensions = usage_dimensions(&e.usage_json);
        let mut columns = String::from(
            "event_id,tenant_id,user_id,caller_app_id,task_id,trace_id,idempotency_key,method,capability,
           request_model,provider_instance_name,provider_model,input_tokens,output_tokens,total_tokens,
           request_units,usage_json,finance_snapshot_json,finance_amount,finance_currency,finance_valid,
           operator_id,attribution_json,credit_micro,credit_status,created_at_ms,fallback_from,origin_zone",
        );
        for (name, _) in &dimensions {
            columns.push(',');
            columns.push_str(name);
        }
        let values = vec!["?"; 28 + dimensions.len()].join(",");
        let sql = self.sql(&format!(
            "INSERT INTO aicc_usage_event ({columns}) VALUES ({values}) ON CONFLICT DO NOTHING"
        ));
        let mut insert = sqlx::query(&sql)
            .bind(&e.event_id)
            .bind(&e.tenant_id)
            .bind(&e.user_id)
            .bind(&e.caller_app_id)
            .bind(&e.task_id)
            .bind(&e.trace_id)
            .bind(&e.idempotency_key)
            .bind(&e.method)
            .bind(&e.capability)
            .bind(&e.request_model)
            .bind(&e.provider_instance_name)
            .bind(&e.provider_model)
            .bind(opt_i64(e.input_tokens)?)
            .bind(opt_i64(e.output_tokens)?)
            .bind(opt_i64(e.total_tokens)?)
            .bind(opt_i64(e.request_units)?)
            .bind(serde_json::to_string(&e.usage_json)?)
            .bind(
                e.finance_snapshot_json
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()?,
            )
            .bind(finance.as_ref().map(|(amount, _)| *amount))
            .bind(finance.as_ref().map(|(_, currency)| currency.as_str()))
            .bind(i64::from(finance.is_some()))
            .bind(&e.operator_id)
            .bind(e.attribution.as_ref().map(serde_json::to_string).transpose()?)
            .bind(credit_micro)
            .bind(e.credit_status.map(|status| status.as_str()))
            .bind(e.created_at_ms)
            .bind(&e.fallback_from)
            .bind(&e.origin_zone);
        for (_, dimension) in dimensions {
            insert = match dimension {
                UsageDimension::Count(value) => insert.bind(opt_i64(value)?),
                // A quantity that cannot be summed is not stored; usage_json keeps it.
                UsageDimension::Amount(value) => {
                    insert.bind(value.filter(|amount| amount.is_finite() && *amount >= 0.0))
                }
            };
        }
        let result = insert.execute(&mut **tx).await?;
        Ok(result.rows_affected() == 1)
    }

    async fn claim_execution(&self, initial: &ExecutionRecord) -> StorageResult<IdempotencyClaim> {
        validate_initial_execution(initial)?;
        let record_json = serde_json::to_string(initial)?;
        let sql = self.sql(
            "INSERT INTO aicc_execution_record
             (tenant_id,method,idempotency_key,task_id,body_fingerprint,state,record_json,
              created_at_ms,expires_at_ms) VALUES (?,?,?,?,?,?,?,?,?) ON CONFLICT DO NOTHING",
        );
        let inserted = sqlx::query(&sql)
            .bind(&initial.scope.tenant_id)
            .bind(&initial.scope.method)
            .bind(&initial.scope.key)
            .bind(&initial.task_id)
            .bind(&initial.body_fingerprint)
            .bind(state_name(initial.state))
            .bind(record_json)
            .bind(to_i64(initial.created_at_ms)?)
            .bind(to_i64(initial.expires_at_ms)?)
            .execute(&self.pool)
            .await?
            .rows_affected()
            == 1;
        if inserted {
            return Ok(IdempotencyClaim::Created(initial.clone()));
        }
        let Some(existing) = self
            .execution_by_scope(
                &initial.scope.tenant_id,
                &initial.scope.method,
                &initial.scope.key,
            )
            .await?
        else {
            return Err(StorageError::InvalidRecord(
                "execution task ID is already bound to another idempotency scope".into(),
            ));
        };
        Ok(if existing.body_fingerprint == initial.body_fingerprint {
            IdempotencyClaim::Existing(existing)
        } else {
            IdempotencyClaim::Conflict
        })
    }

    async fn execution_by_scope(
        &self,
        tenant_id: &str,
        method: &str,
        key: &str,
    ) -> StorageResult<Option<ExecutionRecord>> {
        let sql = self.sql(
            "SELECT state,record_json FROM aicc_execution_record
             WHERE tenant_id=? AND method=? AND idempotency_key=?",
        );
        sqlx::query(&sql)
            .bind(tenant_id)
            .bind(method)
            .bind(key)
            .fetch_optional(&self.pool)
            .await?
            .map(execution_from_row)
            .transpose()
    }

    async fn execution_by_task(&self, task_id: &str) -> StorageResult<Option<ExecutionRecord>> {
        let sql = self.sql("SELECT state,record_json FROM aicc_execution_record WHERE task_id=?");
        sqlx::query(&sql)
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await?
            .map(execution_from_row)
            .transpose()
    }

    async fn mutate_execution(
        &self,
        task_id: &str,
        mutation: impl FnOnce(&mut ExecutionRecord),
    ) -> StorageResult<bool> {
        let Some(mut record) = self.execution_by_task(task_id).await? else {
            return Err(StorageError::InvalidRecord(
                "execution task does not exist".into(),
            ));
        };
        if execution_is_terminal(record.state) {
            return Ok(false);
        }
        mutation(&mut record);
        let sql = self.sql(
            "UPDATE aicc_execution_record SET state=?,record_json=? WHERE task_id=?
             AND state IN ('submitted','queued','running')",
        );
        Ok(sqlx::query(&sql)
            .bind(state_name(record.state))
            .bind(serde_json::to_string(&record)?)
            .bind(task_id)
            .execute(&self.pool)
            .await?
            .rows_affected()
            == 1)
    }

    async fn recoverable_executions(&self) -> StorageResult<RecoverableExecutions> {
        let rows = sqlx::query(
            "SELECT task_id,state,record_json FROM aicc_execution_record
             WHERE state IN ('submitted','queued','running') ORDER BY created_at_ms,task_id",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut recoverable = RecoverableExecutions::default();
        for row in rows {
            let task_id: String = row.try_get("task_id")?;
            let record_json: String = row.try_get("record_json")?;
            match serde_json::from_str::<ExecutionRecord>(&record_json) {
                Ok(record) => recoverable.records.push(record),
                Err(error) => {
                    log::warn!(
                        "AICC task recovery: retiring unreadable execution {task_id}: {error}"
                    );
                    recoverable
                        .retired
                        .push(self.retire_execution(task_id, &record_json).await?);
                }
            }
        }
        Ok(recoverable)
    }

    /// Stores an unreadable execution as failed. The record keeps what this
    /// build can still read; its provider binding and staged output, which
    /// name removed methods or API types, are dropped.
    async fn retire_execution(
        &self,
        task_id: String,
        record_json: &str,
    ) -> StorageResult<RetiredExecution> {
        let error = AiccError::new(
            AiccErrorCode::UnsupportedOperation,
            "the task was started with a request this AICC version no longer supports",
        );
        let mut value = serde_json::from_str::<Value>(record_json).unwrap_or(Value::Null);
        let charge = value
            .pointer("/binding/charge")
            .cloned()
            .and_then(|plan| serde_json::from_value(plan).ok());
        let retired = match value.as_object_mut() {
            Some(object) => {
                object.remove("binding");
                object.remove("output");
                object.insert("state".into(), serde_json::to_value(ExecutionState::Failed)?);
                object.insert("error".into(), serde_json::to_value(&error)?);
                serde_json::from_value::<ExecutionRecord>(value).ok()
            }
            None => None,
        };
        match retired {
            Some(record) => {
                let sql = self.sql(
                    "UPDATE aicc_execution_record SET state='failed',record_json=? WHERE task_id=?",
                );
                sqlx::query(&sql)
                    .bind(serde_json::to_string(&record)?)
                    .bind(&task_id)
                    .execute(&self.pool)
                    .await?;
            }
            None => {
                let sql =
                    self.sql("UPDATE aicc_execution_record SET state='failed' WHERE task_id=?");
                sqlx::query(&sql).bind(&task_id).execute(&self.pool).await?;
            }
        }
        Ok(RetiredExecution {
            task_id,
            error,
            charge,
        })
    }

    pub(crate) async fn query_usage(
        &self,
        req: &QueryUsageRequest,
        now_ms: i64,
    ) -> StorageResult<QueryUsageResponse> {
        let (start, end) = time_range(&req.time_range, now_ms)?;
        let mode = req.output_mode;
        let single = matches!(mode, UsageQueryOutputMode::Page | UsageQueryOutputMode::Groups);
        if single && req.time_bucket.is_some() {
            return Err(StorageError::InvalidRecord(
                "page and groups outputs take no time_bucket".into(),
            ));
        }
        if mode == UsageQueryOutputMode::Page && !req.group_by.is_empty() {
            return Err(StorageError::InvalidRecord("page output takes no group_by".into()));
        }
        if mode == UsageQueryOutputMode::Groups && req.group_by.is_empty() {
            return Err(StorageError::InvalidRecord("groups output requires group_by".into()));
        }
        let total = if single {
            None
        } else {
            Some(
                self.usage_aggregates(start, end, &req.filters, &[], None)
                    .await?
                    .into_iter()
                    .next()
                    .map(|row| row.aggregate)
                    .unwrap_or_default(),
            )
        };
        let (grouped, next_group_offset) =
            if req.group_by.is_empty() || mode == UsageQueryOutputMode::Page {
                (Vec::new(), None)
            } else {
                let rows = self
                    .usage_aggregates(start, end, &req.filters, &req.group_by, None)
                    .await?;
                group_page(rows, req.group_limit, req.group_offset)
            };
        let buckets = match req.time_bucket {
            Some(bucket) if !single => self
                .usage_aggregates(
                    start,
                    end,
                    &req.filters,
                    &req.group_by,
                    Some(bucket.span_ms()),
                )
                .await?
                .into_iter()
                .map(|row| UsageBucketedRow {
                    bucket_start_ms: row.bucket_start_ms.unwrap_or_default(),
                    group: row.group,
                    aggregate: row.aggregate,
                })
                .collect(),
            _ => Vec::new(),
        };
        let mut raw = Vec::new();
        let mut execution_states = HashMap::new();
        let mut next_cursor = None;
        let mut total_count = None;
        if mode.returns_events() {
            total_count = Some(match &total {
                Some(total) => total.total_requests,
                None => {
                    let mut query = usage_query(
                        "SELECT COUNT(*) AS event_count FROM aicc_usage_event WHERE created_at_ms>="
                            .to_owned(),
                        start,
                        end,
                        &req.filters,
                        None,
                    );
                    let count: i64 = query
                        .build()
                        .fetch_one(&self.pool)
                        .await?
                        .try_get("event_count")?;
                    from_i64(count)?
                }
            });
            let order = req.sort_order.unwrap_or_default();
            let cursor = req
                .cursor
                .as_deref()
                .map(|cursor| decode_usage_cursor(cursor, order))
                .transpose()?;
            let page_limit = limit(req.limit);
            let mut query = usage_query(
                "SELECT u.*, (SELECT e.state FROM aicc_execution_record e
                   WHERE e.task_id=u.task_id AND e.tenant_id=u.tenant_id) AS execution_state
                 FROM aicc_usage_event u WHERE created_at_ms>=".to_owned(),
                start,
                end,
                &req.filters,
                cursor.as_ref().map(|cursor| (cursor, order)),
            );
            query
                .push(match order {
                    UsageSortOrder::Asc => " ORDER BY created_at_ms ASC,event_id ASC LIMIT ",
                    UsageSortOrder::Desc => " ORDER BY created_at_ms DESC,event_id DESC LIMIT ",
                })
                .push_bind((page_limit + 1) as i64);
            let rows = query.build().fetch_all(&self.pool).await?;
            let has_more = rows.len() > page_limit;
            for row in rows.into_iter().take(page_limit) {
                let state: Option<String> = row.try_get("execution_state")?;
                let event = usage_from_row(row)?;
                if let Some(state) = state {
                    execution_states.insert(event.event_id.clone(), state);
                }
                raw.push(event);
            }
            if has_more {
                next_cursor = Some(encode_usage_cursor(
                    raw[page_limit - 1].created_at_ms,
                    &raw[page_limit - 1].event_id,
                    order,
                ));
            }
            self.load_usage_subjects(&mut raw).await?;
        }
        Ok(QueryUsageResponse {
            total,
            grouped,
            next_group_offset,
            total_count,
            buckets,
            events: raw,
            execution_states,
            next_cursor,
        })
    }

    async fn load_usage_subjects(&self, events: &mut [AiccUsageEvent]) -> StorageResult<()> {
        if events.is_empty() {
            return Ok(());
        }
        let mut query = QueryBuilder::<Any>::new(
            "SELECT event_id,subject FROM aicc_usage_event_subject WHERE event_id IN (",
        );
        let mut separated = query.separated(",");
        for event in events.iter() {
            separated.push_bind(event.event_id.clone());
        }
        separated.push_unseparated(") ORDER BY subject");
        let mut subjects = HashMap::<String, Vec<String>>::new();
        for row in query.build().fetch_all(&self.pool).await? {
            subjects
                .entry(row.try_get("event_id")?)
                .or_default()
                .push(row.try_get("subject")?);
        }
        for event in events.iter_mut() {
            event.subjects = subjects.remove(&event.event_id).unwrap_or_default();
        }
        Ok(())
    }

    async fn usage_aggregates(
        &self,
        start: i64,
        end: i64,
        filters: &UsageQueryFilters,
        groups: &[UsageQueryGroup],
        bucket_span_ms: Option<i64>,
    ) -> StorageResult<Vec<SqlUsageAggregateRow>> {
        let mut select = String::from("SELECT ");
        if let Some(span) = bucket_span_ms {
            select.push_str(&format!(
                "(created_at_ms / {span}) * {span} AS bucket_start_ms,"
            ));
        }
        for group in groups {
            select.push_str(&format!("{} AS g_{},", group_expr(*group), group.as_key()));
        }
        select.push_str(
            "finance_currency,COUNT(*) AS total_requests,\
             COALESCE(SUM(COALESCE(input_tokens,0)),0) AS input_tokens,\
             COALESCE(SUM(COALESCE(output_tokens,0)),0) AS output_tokens,\
             COALESCE(SUM(COALESCE(total_tokens,COALESCE(input_tokens,0)+COALESCE(output_tokens,0))),0) AS total_tokens,\
             COALESCE(SUM(CASE WHEN request_units IS NULL OR request_units<1 THEN 1 ELSE request_units END),0) AS request_units,\
             COALESCE(SUM(CASE WHEN finance_valid=1 THEN finance_amount ELSE 0 END),0.0) AS finance_amount,\
             COALESCE(SUM(finance_valid),0) AS valid_finance_count,\
             COALESCE(SUM(COALESCE(credit_micro,0)),0) AS credit_micro,\
             COALESCE(SUM(CASE WHEN credit_status IN ('unpriced','unknown_usage') THEN 1 ELSE 0 END),0) AS credit_incomplete_count",
        );
        for (name, _) in usage_dimensions(&AiUsage::default()) {
            select.push_str(&format!(
                ",COALESCE(SUM(CAST({name} AS DOUBLE PRECISION)),0.0) AS sum_{name},COUNT({name}) AS count_{name}"
            ));
        }
        select.push_str(" FROM aicc_usage_event");
        if groups.contains(&UsageQueryGroup::UserGroup) {
            select.push_str(
                " JOIN (SELECT event_id AS subject_event_id, subject AS user_group FROM aicc_usage_event_subject) subjects \
                 ON subjects.subject_event_id=aicc_usage_event.event_id",
            );
        }
        select.push_str(" WHERE created_at_ms>=");
        let mut query = usage_query(select, start, end, filters, None);
        query.push(" GROUP BY ");
        if let Some(span) = bucket_span_ms {
            query.push(format!("(created_at_ms / {span}) * {span},"));
        }
        for group in groups {
            query.push(group_expr(*group)).push(',');
        }
        query.push("finance_currency");
        let rows = query.build().fetch_all(&self.pool).await?;
        merge_usage_aggregate_rows(rows, groups, bucket_span_ms.is_some())
    }

    pub(crate) async fn write_route_trace(&self, r: &RouteTraceRecord) -> StorageResult<()> {
        if r.trace.trace_id.trim().is_empty()
            || r.trace.tenant_id.trim().is_empty()
            || r.trace.task_id.trim().is_empty()
            || r.trace.created_at_ms < 0
        {
            return Err(StorageError::InvalidRecord(
                "trace identity is incomplete".into(),
            ));
        }
        // Served by the fallback LLM or by a usecase's unavailable policy.
        let fallback_applied = r
            .trace
            .route_trace_json
            .get("fallback")
            .is_some_and(|fallback| !fallback.is_null());
        let warning_count = r
            .trace
            .route_trace_json
            .get("warnings")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        let sql = self.sql(
            "INSERT INTO aicc_route_trace_event
          (trace_id,tenant_id,caller_app_id,task_id,request_id,route_id,provider_trace_id,
           request_model,selected_exact_model,provider_instance_name,api_type,scheduler_profile,
           outcome,route_trace_json,created_at_ms,fallback_applied,warning_count)
           VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(trace_id) DO NOTHING",
        );
        sqlx::query(&sql)
            .bind(&r.trace.trace_id)
            .bind(&r.trace.tenant_id)
            .bind(&r.trace.caller_app_id)
            .bind(&r.trace.task_id)
            .bind(&r.request_id)
            .bind(&r.route_id)
            .bind(&r.provider_trace_id)
            .bind(&r.trace.request_model)
            .bind(&r.trace.selected_exact_model)
            .bind(&r.trace.provider_instance_name)
            .bind(&r.trace.api_type)
            .bind(&r.scheduler_profile)
            .bind(&r.outcome)
            .bind(serde_json::to_string(&r.trace.route_trace_json)?)
            .bind(r.trace.created_at_ms)
            .bind(i64::from(fallback_applied))
            .bind(i64::try_from(warning_count).unwrap_or(i64::MAX))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub(crate) async fn query_route_traces(
        &self,
        tenant: &str,
        req: &QueryRouteTraceRequest,
    ) -> StorageResult<QueryRouteTraceResponse> {
        let cursor = req.cursor.as_deref().map(decode_cursor).transpose()?;
        let total_count: i64 = route_trace_query(
            "SELECT COUNT(*) AS total_count FROM aicc_route_trace_event WHERE tenant_id=",
            tenant,
            req,
            None,
        )
        .build()
        .fetch_one(&self.pool)
        .await?
        .try_get("total_count")?;
        let page_limit = limit(req.limit);
        let mut query = route_trace_query(
            "SELECT * FROM aicc_route_trace_event WHERE tenant_id=",
            tenant,
            req,
            cursor.as_ref(),
        );
        query
            .push(" ORDER BY created_at_ms DESC,trace_id DESC LIMIT ")
            .push_bind((page_limit + 1) as i64);
        let rows = query.build().fetch_all(&self.pool).await?;
        let mut records = rows
            .into_iter()
            .map(trace_from_row)
            .collect::<StorageResult<Vec<_>>>()?;
        let next_cursor = (records.len() > page_limit).then(|| {
            encode_cursor(
                records[page_limit - 1].trace.created_at_ms,
                &records[page_limit - 1].trace.trace_id,
            )
        });
        records.truncate(page_limit);
        Ok(QueryRouteTraceResponse {
            traces: records
                .into_iter()
                .map(route_trace_record_to_value)
                .collect::<Result<Vec<_>, _>>()?,
            next_cursor,
            total_count: Some(from_i64(total_count)?),
        })
    }

    fn sql(&self, sql: &str) -> String {
        if self.backend == RdbBackend::Postgres {
            placeholders(sql)
        } else {
            sql.to_string()
        }
    }
}

#[async_trait]
impl ExecutionStore for AiccStorage {
    async fn claim(&self, initial: ExecutionRecord) -> Result<IdempotencyClaim, AiccError> {
        self.claim_execution(&initial).await.map_err(storage_error)
    }

    async fn get_task(&self, task_id: &str) -> Result<Option<ExecutionRecord>, AiccError> {
        self.execution_by_task(task_id).await.map_err(storage_error)
    }

    async fn set_running(
        &self,
        task_id: &str,
        state: ExecutionState,
        binding: PinnedProviderTask,
    ) -> Result<bool, AiccError> {
        if execution_is_terminal(state) {
            return Err(AiccError::new(
                AiccErrorCode::InternalError,
                "set_running cannot persist a terminal execution state",
            ));
        }
        self.mutate_execution(task_id, |record| {
            record.state = state;
            record.binding = Some(binding);
        })
        .await
        .map_err(storage_error)
    }

    async fn stage_output(
        &self,
        task_id: &str,
        output: ExecutionOutput,
    ) -> Result<bool, AiccError> {
        self.mutate_execution(task_id, |record| {
            record.output = Some(output);
        })
        .await
        .map_err(storage_error)
    }

    async fn try_complete(
        &self,
        task_id: &str,
        output: ExecutionOutput,
    ) -> Result<bool, AiccError> {
        self.mutate_execution(task_id, |record| {
            record.state = ExecutionState::Succeeded;
            record.output = Some(output);
        })
        .await
        .map_err(storage_error)
    }

    async fn try_fail(&self, task_id: &str, error: AiccError) -> Result<bool, AiccError> {
        self.mutate_execution(task_id, |record| {
            record.state = if error.code == AiccErrorCode::Cancelled {
                ExecutionState::Cancelled
            } else {
                ExecutionState::Failed
            };
            record.error = Some(error);
        })
        .await
        .map_err(storage_error)
    }

    async fn try_cancel(&self, task_id: &str) -> Result<bool, AiccError> {
        self.mutate_execution(task_id, |record| {
            record.state = ExecutionState::Cancelled;
            record.error = Some(AiccError::new(
                AiccErrorCode::Cancelled,
                "task was cancelled",
            ));
        })
        .await
        .map_err(storage_error)
    }

    async fn recoverable(&self) -> Result<RecoverableExecutions, AiccError> {
        self.recoverable_executions().await.map_err(storage_error)
    }

    async fn find(&self, scope: &IdempotencyScope) -> Result<Option<ExecutionRecord>, AiccError> {
        self.execution_by_scope(&scope.tenant_id, &scope.method, &scope.key)
            .await
            .map_err(storage_error)
    }
}

#[async_trait]
impl UsageCompletionPort for AiccStorage {
    async fn write_once(&self, completion: UsageCompletion) -> Result<(), AiccError> {
        self.write_provider_completion(ProviderCompletion {
            event_id: completion.event_id,
            tenant_id: completion.tenant_id,
            user_id: completion.user_id,
            caller_app_id: completion.caller_app_id,
            task_id: completion.task_id,
            trace_id: completion.trace_id,
            idempotency_key: Some(completion.idempotency_key),
            method: completion.method,
            capability: completion.capability,
            request_model: completion.request_model,
            provider_instance_name: completion.provider_instance_name,
            provider_model: completion.provider_model,
            usage: Some(completion.usage),
            finance_snapshot: completion
                .finance_snapshot
                .map(|cost| {
                    let mut value = serde_json::to_value(cost)?;
                    if let (Some(origin), Some(object)) =
                        (&completion.pricing_origin, value.as_object_mut())
                    {
                        object.insert(
                            "pricing_source".into(),
                            serde_json::to_value(origin.source)?,
                        );
                        if let Some(basis) = &origin.basis {
                            object.insert("pricing_basis".into(), serde_json::to_value(basis)?);
                        }
                    }
                    Ok::<_, serde_json::Error>(value)
                })
                .transpose()
                .map_err(|_| {
                    AiccError::new(
                        AiccErrorCode::InternalError,
                        "usage finance snapshot could not be serialized",
                    )
                })?,
            operator_id: completion.operator_id,
            attribution: completion.attribution,
            credit: completion.credit,
            subjects: completion.subjects,
            created_at_ms: completion.completed_at_ms,
            fallback_from: completion.fallback_from,
        })
        .await
        .map(|_| ())
        .map_err(storage_error)
    }
}

fn validate_initial_execution(record: &ExecutionRecord) -> StorageResult<()> {
    if record.usage_event_id.trim().is_empty()
        || record.user_id.trim().is_empty()
        || record.request_model.trim().is_empty()
        || record.body_fingerprint.trim().is_empty()
        || record.task_id.trim().is_empty()
        || record.event_ref.trim().is_empty()
        || record.scope.tenant_id.trim().is_empty()
        || record.scope.method.trim().is_empty()
        || record.scope.key.trim().is_empty()
        || record.expires_at_ms < record.created_at_ms
        || record.state != ExecutionState::Submitted
        || record.binding.is_some()
        || record.output.is_some()
        || record.error.is_some()
    {
        return Err(StorageError::InvalidRecord(
            "initial execution record is invalid".into(),
        ));
    }
    Ok(())
}

fn execution_from_row(row: AnyRow) -> StorageResult<ExecutionRecord> {
    let record_json: String = row.try_get("record_json")?;
    Ok(serde_json::from_str(&record_json)?)
}

fn state_name(state: ExecutionState) -> &'static str {
    match state {
        ExecutionState::Submitted => "submitted",
        ExecutionState::Queued => "queued",
        ExecutionState::Running => "running",
        ExecutionState::Succeeded => "succeeded",
        ExecutionState::Failed => "failed",
        ExecutionState::Cancelled => "cancelled",
    }
}

fn execution_is_terminal(state: ExecutionState) -> bool {
    matches!(
        state,
        ExecutionState::Succeeded | ExecutionState::Failed | ExecutionState::Cancelled
    )
}

fn storage_error(error: StorageError) -> AiccError {
    let mut result = AiccError::new(
        AiccErrorCode::InternalError,
        "persistent AICC storage operation failed",
    );
    result.retriable = error.is_retryable();
    result
}

fn inventory_from_row(row: AnyRow) -> StorageResult<InventoryLkgsRecord> {
    let snapshot: String = row.try_get("snapshot_json")?;
    Ok(InventoryLkgsRecord {
        provider_instance_name: row.try_get("provider_instance_name")?,
        schema_version: row.try_get("schema_version")?,
        provider_profile_id: row.try_get("provider_profile_id")?,
        protocol_adapter_id: row.try_get("protocol_adapter_id")?,
        provider_model_list_fingerprint: row.try_get("provider_model_list_fingerprint")?,
        metadata_applied_seq: from_i64(row.try_get("metadata_applied_seq")?)?,
        inventory_revision: row.try_get("inventory_revision")?,
        discovered_at_ms: row.try_get("discovered_at_ms")?,
        snapshot: serde_json::from_str(&snapshot)?,
        snapshot_sha256: row.try_get("snapshot_sha256")?,
        created_at_ms: row.try_get("created_at_ms")?,
        updated_at_ms: row.try_get("updated_at_ms")?,
    })
}

fn usage_from_row(row: AnyRow) -> StorageResult<AiccUsageEvent> {
    let usage: String = row.try_get("usage_json")?;
    let finance: Option<String> = row.try_get("finance_snapshot_json")?;
    Ok(AiccUsageEvent {
        event_id: row.try_get("event_id")?,
        tenant_id: row.try_get("tenant_id")?,
        user_id: row.try_get("user_id")?,
        caller_app_id: row.try_get("caller_app_id")?,
        task_id: row.try_get("task_id")?,
        trace_id: row.try_get("trace_id")?,
        idempotency_key: row.try_get("idempotency_key")?,
        method: row.try_get("method")?,
        capability: row.try_get("capability")?,
        request_model: row.try_get("request_model")?,
        provider_instance_name: row.try_get("provider_instance_name")?,
        provider_model: row.try_get("provider_model")?,
        input_tokens: opt_from_i64(row.try_get("input_tokens")?)?,
        output_tokens: opt_from_i64(row.try_get("output_tokens")?)?,
        total_tokens: opt_from_i64(row.try_get("total_tokens")?)?,
        request_units: opt_from_i64(row.try_get("request_units")?)?,
        usage_json: serde_json::from_str(&usage)?,
        finance_snapshot_json: finance.map(|v| serde_json::from_str(&v)).transpose()?,
        operator_id: row.try_get("operator_id")?,
        attribution: row
            .try_get::<Option<String>, _>("attribution_json")?
            .map(|value| serde_json::from_str(&value))
            .transpose()?,
        credit: row
            .try_get::<Option<i64>, _>("credit_micro")?
            .map(buckyos_api::format_credit_micro),
        credit_status: row
            .try_get::<Option<String>, _>("credit_status")?
            .and_then(|status| buckyos_api::CreditChargeStatus::parse(&status)),
        subjects: Vec::new(),
        created_at_ms: row.try_get("created_at_ms")?,
        fallback_from: row.try_get("fallback_from")?,
        origin_zone: row.try_get("origin_zone")?,
    })
}

fn trace_from_row(row: AnyRow) -> StorageResult<RouteTraceRecord> {
    let trace: String = row.try_get("route_trace_json")?;
    Ok(RouteTraceRecord {
        trace: AiccRouteTraceEvent {
            trace_id: row.try_get("trace_id")?,
            tenant_id: row.try_get("tenant_id")?,
            caller_app_id: row.try_get("caller_app_id")?,
            task_id: row.try_get("task_id")?,
            request_model: row.try_get("request_model")?,
            selected_exact_model: row.try_get("selected_exact_model")?,
            provider_instance_name: row.try_get("provider_instance_name")?,
            api_type: row.try_get("api_type")?,
            route_trace_json: serde_json::from_str(&trace)?,
            created_at_ms: row.try_get("created_at_ms")?,
        },
        request_id: row.try_get("request_id")?,
        route_id: row.try_get("route_id")?,
        provider_trace_id: row.try_get("provider_trace_id")?,
        scheduler_profile: row.try_get("scheduler_profile")?,
        outcome: row.try_get("outcome")?,
    })
}

fn route_trace_record_to_value(record: RouteTraceRecord) -> StorageResult<Value> {
    let mut value = serde_json::to_value(record.trace.route_trace_json)?;
    if let Some(object) = value.as_object_mut() {
        object.insert("trace_id".to_string(), Value::String(record.trace.trace_id));
        object.insert(
            "tenant_id".to_string(),
            Value::String(record.trace.tenant_id),
        );
        if let Some(caller_app_id) = record.trace.caller_app_id {
            object.insert("caller_app_id".to_string(), Value::String(caller_app_id));
        }
        object.insert("task_id".to_string(), Value::String(record.trace.task_id));
        object.insert(
            "request_model".to_string(),
            Value::String(record.trace.request_model),
        );
        if let Some(selected_exact_model) = record.trace.selected_exact_model {
            object.insert(
                "selected_exact_model".to_string(),
                Value::String(selected_exact_model),
            );
        }
        if let Some(provider_instance_name) = record.trace.provider_instance_name {
            object.insert(
                "provider_instance_name".to_string(),
                Value::String(provider_instance_name),
            );
        }
        object.insert("api_type".to_string(), Value::String(record.trace.api_type));
        object.insert(
            "created_at_ms".to_string(),
            Value::Number(record.trace.created_at_ms.into()),
        );
        if let Some(request_id) = record.request_id {
            object.insert("request_id".to_string(), Value::String(request_id));
        }
        if let Some(route_id) = record.route_id {
            object.insert("route_id".to_string(), Value::String(route_id));
        }
        if let Some(provider_trace_id) = record.provider_trace_id {
            object.insert(
                "provider_trace_id".to_string(),
                Value::String(provider_trace_id),
            );
        }
        if let Some(scheduler_profile) = record.scheduler_profile {
            object.insert(
                "scheduler_profile".to_string(),
                Value::String(scheduler_profile),
            );
        }
        if let Some(outcome) = record.outcome {
            object.insert("outcome".to_string(), Value::String(outcome));
        }
    }
    Ok(value)
}

fn time_range(range: &UsageQueryTimeRange, now: i64) -> StorageResult<(i64, i64)> {
    let day = 86_400_000i64;
    let value = match range {
        UsageQueryTimeRange::Last1d => (now.saturating_sub(day), now),
        UsageQueryTimeRange::Last7d => (now.saturating_sub(7 * day), now),
        UsageQueryTimeRange::Last30d => (now.saturating_sub(30 * day), now),
        UsageQueryTimeRange::Explicit {
            start_time_ms,
            end_time_ms,
        } => (*start_time_ms, *end_time_ms),
    };
    if value.0 < 0 || value.1 <= value.0 {
        Err(StorageError::InvalidRecord("invalid time range".into()))
    } else {
        Ok(value)
    }
}

fn push_in_clause(query: &mut QueryBuilder<'_, Any>, column: &str, values: &[String]) {
    if values.is_empty() {
        return;
    }
    query.push(" AND ").push(column).push(" IN (");
    let mut separated = query.separated(",");
    for value in values {
        separated.push_bind(value.clone());
    }
    separated.push_unseparated(")");
}

fn push_like_clause(query: &mut QueryBuilder<'_, Any>, column: &str, value: Option<&str>) {
    if let Some(value) = value {
        query
            .push(" AND LOWER(")
            .push(column)
            .push(") LIKE ")
            .push_bind(format!("%{}%", value.to_lowercase()));
    }
}

fn usage_query(
    select: String,
    start: i64,
    end: i64,
    filters: &UsageQueryFilters,
    cursor: Option<(&(i64, String), UsageSortOrder)>,
) -> QueryBuilder<'static, Any> {
    let mut query = QueryBuilder::<Any>::new(select);
    query
        .push_bind(start)
        .push(" AND created_at_ms<")
        .push_bind(end);
    push_in_clause(&mut query, "tenant_id", &filters.tenant_ids);
    push_in_clause(&mut query, "user_id", &filters.user_ids);
    push_caller_app_filter(&mut query, &filters.caller_app_ids);
    if let Some(value) = filters.caller_app_query.as_deref() {
        query
            .push(" AND LOWER(COALESCE(NULLIF(caller_app_id,''),'system')) LIKE ")
            .push_bind(format!("%{}%", value.to_lowercase()));
    }
    push_in_clause(&mut query, "request_model", &filters.request_models);
    push_in_clause(&mut query, "provider_model", &filters.provider_models);
    push_like_clause(
        &mut query,
        "provider_model",
        filters.provider_model_query.as_deref(),
    );
    push_in_clause(
        &mut query,
        "provider_instance_name",
        &filters.provider_instance_names,
    );
    push_like_clause(
        &mut query,
        "provider_instance_name",
        filters.provider_instance_query.as_deref(),
    );
    push_in_clause(&mut query, "capability", &filters.capabilities);
    push_in_clause(&mut query, "task_id", &filters.task_ids);
    push_in_clause(&mut query, "idempotency_key", &filters.idempotency_keys);
    push_in_clause(&mut query, "method", &filters.methods);
    if filters.fallback_only {
        query.push(" AND fallback_from IS NOT NULL");
    }
    if !filters.user_groups.is_empty() {
        query.push(" AND event_id IN (SELECT event_id FROM aicc_usage_event_subject WHERE subject IN (");
        let mut separated = query.separated(",");
        for value in &filters.user_groups {
            separated.push_bind(value.clone());
        }
        separated.push_unseparated("))");
    }
    if let Some(((timestamp, id), order)) = cursor {
        let after = match order {
            UsageSortOrder::Asc => ">",
            UsageSortOrder::Desc => "<",
        };
        query
            .push(format!(" AND (created_at_ms{after}"))
            .push_bind(*timestamp)
            .push(" OR (created_at_ms=")
            .push_bind(*timestamp)
            .push(format!(" AND event_id{after}"))
            .push_bind(id.clone())
            .push("))");
    }
    query
}

fn route_trace_query(
    select: &'static str,
    tenant: &str,
    req: &QueryRouteTraceRequest,
    cursor: Option<&(i64, String)>,
) -> QueryBuilder<'static, Any> {
    let mut query = QueryBuilder::<Any>::new(select);
    query.push_bind(tenant.to_owned());
    if let Some(start) = req.start_time_ms {
        query.push(" AND created_at_ms>=").push_bind(start);
    }
    if let Some(end) = req.end_time_ms {
        query.push(" AND created_at_ms<").push_bind(end);
    }
    push_in_clause(&mut query, "task_id", &req.task_ids);
    push_in_clause(&mut query, "request_id", &req.request_ids);
    push_in_clause(&mut query, "api_type", &req.api_types);
    push_in_clause(
        &mut query,
        "provider_instance_name",
        &req.provider_instance_names,
    );
    push_in_clause(
        &mut query,
        "selected_exact_model",
        &req.selected_exact_models,
    );
    push_in_clause(&mut query, "scheduler_profile", &req.scheduler_profiles);
    if let Some(outcome) = req.outcome.as_deref() {
        match outcome {
            "fallback" => {
                query.push(" AND fallback_applied=1");
            }
            "warning" => {
                query.push(" AND warning_count>0");
            }
            "failed" => {
                query.push(" AND outcome IN ('failed','cancelled')");
            }
            value => {
                query.push(" AND outcome=").push_bind(value.to_owned());
            }
        }
    }
    if let Some(search) = req.query.as_deref() {
        let search = format!("%{}%", search.to_lowercase());
        query
            .push(" AND (LOWER(trace_id) LIKE ")
            .push_bind(search.clone());
        for column in [
            "task_id",
            "request_id",
            "route_id",
            "provider_trace_id",
            "request_model",
            "selected_exact_model",
            "provider_instance_name",
            "api_type",
            "scheduler_profile",
            "outcome",
        ] {
            query
                .push(" OR LOWER(COALESCE(")
                .push(column)
                .push(",'')) LIKE ")
                .push_bind(search.clone());
        }
        query.push(")");
    }
    if let Some((timestamp, id)) = cursor {
        query
            .push(" AND (created_at_ms<")
            .push_bind(*timestamp)
            .push(" OR (created_at_ms=")
            .push_bind(*timestamp)
            .push(" AND trace_id<")
            .push_bind(id.clone())
            .push("))");
    }
    query
}

fn push_caller_app_filter(query: &mut QueryBuilder<'_, Any>, values: &[String]) {
    if values.is_empty() {
        return;
    }
    let includes_system = values.iter().any(|value| value == "system");
    let explicit = values
        .iter()
        .filter(|value| value.as_str() != "system")
        .cloned()
        .collect::<Vec<_>>();
    query.push(" AND (");
    if includes_system {
        query.push("caller_app_id IS NULL OR caller_app_id='' OR caller_app_id='system' ");
        if !explicit.is_empty() {
            query.push("OR ");
        }
    }
    if !explicit.is_empty() {
        query.push("caller_app_id IN (");
        let mut separated = query.separated(",");
        for value in explicit {
            separated.push_bind(value);
        }
        separated.push_unseparated(")");
    }
    query.push(")");
}

#[derive(Default)]
struct SqlUsageAggregateAccumulator {
    aggregate: UsageAggregate,
    valid_finance_count: u64,
    finance: BTreeMap<String, Option<f64>>,
    credit_micro: i64,
    credit_incomplete_count: u64,
    dimensions: BTreeMap<&'static str, f64>,
}

struct SqlUsageAggregateRow {
    bucket_start_ms: Option<i64>,
    group: HashMap<String, String>,
    aggregate: UsageAggregate,
}

fn merge_usage_aggregate_rows(
    rows: Vec<AnyRow>,
    groups: &[UsageQueryGroup],
    bucketed: bool,
) -> StorageResult<Vec<SqlUsageAggregateRow>> {
    let mut merged = BTreeMap::<(Option<i64>, Vec<String>), SqlUsageAggregateAccumulator>::new();
    for row in rows {
        let bucket_start_ms = if bucketed {
            Some(row.try_get("bucket_start_ms")?)
        } else {
            None
        };
        let values = groups
            .iter()
            .map(|group| {
                row.try_get::<Option<String>, _>(format!("g_{}", group.as_key()).as_str())
                    .map(|value| value.unwrap_or_default())
            })
            .collect::<Result<Vec<_>, _>>()?;
        let total_requests = from_i64(row.try_get("total_requests")?)?;
        let valid_finance_count = from_i64(row.try_get("valid_finance_count")?)?;
        let accumulator = merged.entry((bucket_start_ms, values)).or_default();
        accumulator.aggregate.total_requests += total_requests;
        accumulator.aggregate.input_tokens += from_i64(row.try_get("input_tokens")?)?;
        accumulator.aggregate.output_tokens += from_i64(row.try_get("output_tokens")?)?;
        accumulator.aggregate.total_tokens += from_i64(row.try_get("total_tokens")?)?;
        accumulator.aggregate.consumed_request_units += from_i64(row.try_get("request_units")?)?;
        accumulator.valid_finance_count += valid_finance_count;
        accumulator.credit_micro = accumulator
            .credit_micro
            .saturating_add(row.try_get::<i64, _>("credit_micro")?);
        accumulator.credit_incomplete_count += from_i64(row.try_get("credit_incomplete_count")?)?;
        for (name, _) in usage_dimensions(&AiUsage::default()) {
            if row.try_get::<i64, _>(format!("count_{name}").as_str())? > 0 {
                *accumulator.dimensions.entry(name).or_default() +=
                    row.try_get::<f64, _>(format!("sum_{name}").as_str())?;
            }
        }
        if valid_finance_count > 0 {
            let currency: Option<String> = row.try_get("finance_currency")?;
            let amount: f64 = row.try_get("finance_amount")?;
            if let Some(currency) = currency.filter(|value| !value.is_empty()) {
                let total = accumulator.finance.entry(currency).or_insert(Some(0.0));
                if let Some(current) = total {
                    let next = *current + amount;
                    if next.is_finite() {
                        *current = next;
                    } else {
                        *total = None;
                    }
                }
            }
        }
    }
    Ok(merged
        .into_iter()
        .map(|((bucket_start_ms, values), mut accumulator)| {
            accumulator.aggregate.finance_complete = accumulator.valid_finance_count
                == accumulator.aggregate.total_requests
                && accumulator.finance.values().all(Option::is_some);
            accumulator.aggregate.finance_totals = accumulator
                .finance
                .into_iter()
                .filter_map(|(currency, amount)| amount.map(|amount| Money::new(amount, currency)))
                .collect();
            accumulator.aggregate.credit_total =
                buckyos_api::format_credit_micro(accumulator.credit_micro);
            accumulator.aggregate.credit_complete = accumulator.credit_incomplete_count == 0;
            accumulator.aggregate.dimensions = accumulator
                .dimensions
                .into_iter()
                .filter(|(_, amount)| amount.is_finite())
                .map(|(name, amount)| (name.to_owned(), amount))
                .collect();
            SqlUsageAggregateRow {
                bucket_start_ms,
                group: groups
                    .iter()
                    .zip(values)
                    .map(|(group, value)| (group.as_key().to_owned(), value))
                    .collect(),
                aggregate: accumulator.aggregate,
            }
        })
        .collect())
}

/// The SQL value of a group dimension. Calls without an App, with an empty
/// one or from `system` form one `system` group, as the filter treats them.
fn group_expr(group: UsageQueryGroup) -> &'static str {
    match group {
        UsageQueryGroup::CallerAppId => "COALESCE(NULLIF(caller_app_id,''),'system')",
        other => other.as_key(),
    }
}

/// One page of the groups, largest first: total tokens, then requests, then
/// the group values (the order `merge_usage_aggregate_rows` returns them in).
fn group_page(
    mut rows: Vec<SqlUsageAggregateRow>,
    group_limit: Option<u32>,
    group_offset: Option<u32>,
) -> (Vec<UsageGroupedRow>, Option<u32>) {
    rows.sort_by(|left, right| {
        (right.aggregate.total_tokens, right.aggregate.total_requests)
            .cmp(&(left.aggregate.total_tokens, left.aggregate.total_requests))
    });
    let offset = group_offset.unwrap_or(0) as usize;
    let end = offset.saturating_add(limit(Some(group_limit.unwrap_or(MAX_LIMIT as u32))));
    let next = (end < rows.len()).then(|| u32::try_from(end).unwrap_or(u32::MAX));
    let page = rows
        .into_iter()
        .skip(offset)
        .take(end - offset)
        .map(|row| UsageGroupedRow {
            group: row.group,
            aggregate: row.aggregate,
        })
        .collect();
    (page, next)
}

#[cfg(test)]
fn aggregate<'a>(events: impl IntoIterator<Item = &'a AiccUsageEvent>) -> UsageAggregate {
    let mut a = UsageAggregate::default();
    let mut finance = BTreeMap::<String, Option<f64>>::new();
    for e in events {
        a.total_requests += 1;
        a.input_tokens += e.input_tokens.unwrap_or(0);
        a.output_tokens += e.output_tokens.unwrap_or(0);
        a.total_tokens += e
            .total_tokens
            .unwrap_or_else(|| e.input_tokens.unwrap_or(0) + e.output_tokens.unwrap_or(0));
        a.consumed_request_units += e.request_units.unwrap_or(1).max(1);
        for (name, dimension) in usage_dimensions(&e.usage_json) {
            let amount = match dimension {
                UsageDimension::Count(value) => value.map(|count| count as f64),
                UsageDimension::Amount(value) => value.filter(|v| v.is_finite() && *v >= 0.0),
            };
            if let Some(amount) = amount {
                *a.dimensions.entry(name.to_owned()).or_default() += amount;
            }
        }
        match e.finance_snapshot_json.as_ref().and_then(valid_finance) {
            Some((amount, currency)) => {
                let total = finance.entry(currency).or_insert(Some(0.0));
                if let Some(current) = total {
                    let next = *current + amount;
                    if next.is_finite() {
                        *current = next;
                    } else {
                        *total = None;
                        a.finance_complete = false;
                    }
                }
            }
            None => a.finance_complete = false,
        }
    }
    a.finance_totals = finance
        .into_iter()
        .filter_map(|(currency, amount)| amount.map(|amount| Money::new(amount, currency)))
        .collect();
    a
}

fn valid_finance(value: &Value) -> Option<(f64, String)> {
    let amount = value.get("amount")?.as_f64()?;
    let currency = value.get("currency")?.as_str()?.trim();
    if !amount.is_finite() || amount < 0.0 || currency.is_empty() {
        return None;
    }
    Some((amount, currency.to_ascii_uppercase()))
}

fn limit(value: Option<u32>) -> usize {
    value
        .map(|v| v as usize)
        .unwrap_or(DEFAULT_LIMIT)
        .clamp(1, MAX_LIMIT)
}
fn encode_cursor(timestamp: i64, id: &str) -> String {
    URL_SAFE_NO_PAD.encode(format!("{timestamp}\0{id}"))
}
/// A cursor of the event page; an ascending one is marked so that it is
/// refused by a query in the other order instead of skipping events.
fn encode_usage_cursor(timestamp: i64, id: &str, order: UsageSortOrder) -> String {
    match order {
        UsageSortOrder::Desc => encode_cursor(timestamp, id),
        UsageSortOrder::Asc => URL_SAFE_NO_PAD.encode(format!("{ASC_CURSOR_MARK}{timestamp}\0{id}")),
    }
}
fn decode_usage_cursor(value: &str, order: UsageSortOrder) -> StorageResult<(i64, String)> {
    match order {
        UsageSortOrder::Desc => decode_cursor(value),
        UsageSortOrder::Asc => {
            let bytes = URL_SAFE_NO_PAD
                .decode(value)
                .map_err(|_| StorageError::InvalidCursor)?;
            let text = String::from_utf8(bytes).map_err(|_| StorageError::InvalidCursor)?;
            let rest = text
                .strip_prefix(ASC_CURSOR_MARK)
                .ok_or(StorageError::InvalidCursor)?;
            decode_cursor(&URL_SAFE_NO_PAD.encode(rest))
        }
    }
}
const ASC_CURSOR_MARK: &str = "asc\0";
fn decode_cursor(value: &str) -> StorageResult<(i64, String)> {
    let bytes = URL_SAFE_NO_PAD
        .decode(value)
        .map_err(|_| StorageError::InvalidCursor)?;
    let text = String::from_utf8(bytes).map_err(|_| StorageError::InvalidCursor)?;
    let (timestamp, id) = text.split_once('\0').ok_or(StorageError::InvalidCursor)?;
    if id.is_empty() {
        return Err(StorageError::InvalidCursor);
    }
    Ok((
        timestamp.parse().map_err(|_| StorageError::InvalidCursor)?,
        id.into(),
    ))
}
fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut output, byte| {
            let _ = write!(output, "{byte:02x}");
            output
        })
}

fn valid_content_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|digest| {
        digest.len() == 64
            && digest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    })
}
/// The `ObjId` rendered form (`{type}:{body}`, e.g. `cyfile:87bd36e2…`).
///
/// Kept deliberately loose — the object type prefix is open-ended upstream, so
/// this only rejects values that could not be an object id at all rather than
/// enumerating the prefixes that currently exist.
fn valid_obj_id(value: &str) -> bool {
    let Some((kind, body)) = value.split_once(':') else {
        return false;
    };
    !kind.is_empty()
        && !body.is_empty()
        && value.len() <= 256
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b':' | b'_' | b'-' | b'.'))
}
fn now_ms_i64() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or_default()
}
fn to_i64(value: u64) -> StorageResult<i64> {
    i64::try_from(value).map_err(|_| StorageError::InvalidRecord("integer overflow".into()))
}
fn opt_i64(value: Option<u64>) -> StorageResult<Option<i64>> {
    value.map(to_i64).transpose()
}
fn from_i64(value: i64) -> StorageResult<u64> {
    u64::try_from(value).map_err(|_| StorageError::InvalidRecord("negative integer".into()))
}
fn opt_from_i64(value: Option<i64>) -> StorageResult<Option<u64>> {
    value.map(from_i64).transpose()
}
fn placeholders(sql: &str) -> String {
    let mut index = 0;
    sql.chars()
        .fold(String::with_capacity(sql.len()), |mut out, c| {
            if c == '?' {
                index += 1;
                out.push('$');
                out.push_str(&index.to_string())
            } else {
                out.push(c)
            }
            out
        })
}

#[cfg(test)]
mod tests {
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
}
