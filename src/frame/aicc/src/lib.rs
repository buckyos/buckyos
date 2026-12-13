pub(crate) mod api;
pub(crate) mod call;
pub(crate) mod canonical;
pub(crate) mod catalog;
pub(crate) mod error;
pub(crate) mod execution;
pub(crate) mod health;
pub(crate) mod matching;
pub(crate) mod media;
pub(crate) mod model;
pub(crate) mod observability;
pub(crate) mod protocol;
pub(crate) mod protocol_server;
pub(crate) mod policy;
pub(crate) mod provider;
pub(crate) mod resource;
pub(crate) mod routing;
pub(crate) mod runtime;
pub(crate) mod service;
pub(crate) mod settings;
pub(crate) mod storage;
pub(crate) mod video;

pub async fn run_service() -> anyhow::Result<()> {
    service::run_service().await
}

/// `aicc check-feed <snapshot> <namespace dir>`: whether this build accepts a
/// snapshot of its metadata namespace. Returns the process exit code.
pub fn check_feed_command(args: &[String]) -> i32 {
    settings::check_feed_command(args)
}

/// Validate just the owned System Config value, without booting AICC or making RPCs.
pub fn validate_persisted_settings(key: &str, contents: &str) -> Result<(), String> {
    settings::validate_persisted(key, contents).map_err(|e| e.to_string())
}

/// The `aicc_schema_meta` version of the AICC database this build creates and reads.
pub const STORAGE_SCHEMA_VERSION: i64 = storage::STORAGE_SCHEMA_VERSION;

/// Validate one value of a JSON column in the AICC database:`aicc_execution_record.record_json`,
/// `aicc_policy_definition.body_json`, `aicc_routing_layer.content_json`,
/// `aicc_routing_group.content_json` or `aicc_price_entry.pricing_json`.
pub fn validate_persisted_json(table: &str, column: &str, raw: &str) -> Result<(), String> {
    storage::validate_persisted_json(table, column, raw)
}

/// Validate `etc/aicc/driver_metadata/local` (the directory itself) the way AICC loads it.
/// A missing directory holds no metadata.
pub fn validate_local_metadata_dir(dir: &std::path::Path) -> Result<(), String> {
    settings::validate_local_metadata_dir(dir)
}
