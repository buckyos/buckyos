use crate::msg_contact::*;
use crate::msg_notify::*;
use crate::rdb_mgr::{RdbBackend, RdbInstanceConfig, RdbPartition};
use crate::{get_buckyos_api_runtime, AppDoc, AppType, SelectorType};
use ::kRPC::*;
use async_trait::async_trait;
use name_lib::DID;
use ndn_lib::{MsgObjKind, MsgObject, ObjId};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::IpAddr;

pub const MSG_CENTER_SERVICE_UNIQUE_ID: &str = "msg-center";
pub const MSG_CENTER_SERVICE_NAME: &str = "msg-center";
pub const MSG_CENTER_SERVICE_PORT: u16 = 4050;

pub const MSG_CENTER_SETTINGS_KEY: &str = "services/msg-center/settings";
pub const MSG_CENTER_SETTINGS_SCHEMA: &str = "buckyos.msg_center.settings.v1";
pub const MSG_CENTER_DEFAULT_TG_TUNNEL_DID: &str = "did:bns:msg-center-default-tunnel";
pub const MSG_CENTER_DEFAULT_TG_TUNNEL_INSTANCE_ID: &str = "tg-main-tunnel";

/// `services/msg-center/settings`, seeded by the scheduler boot builder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MsgCenterSettings {
    pub schema: String,
    #[serde(default)]
    pub telegram_tunnel: TelegramTunnelSettings,
    /// Native dispatch routes, written by hand; msg-center checks them when it loads them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cyfs_dispatch: Option<Value>,
}

impl Default for MsgCenterSettings {
    fn default() -> Self {
        Self {
            schema: MSG_CENTER_SETTINGS_SCHEMA.to_string(),
            telegram_tunnel: TelegramTunnelSettings::default(),
            cyfs_dispatch: None,
        }
    }
}

impl MsgCenterSettings {
    pub fn parse(raw: &str) -> std::result::Result<Self, String> {
        crate::completed_install::decode_marked_json(MSG_CENTER_SETTINGS_KEY, raw, MSG_CENTER_SETTINGS_SCHEMA)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TelegramGatewayMode {
    #[default]
    DryRun,
    Grammers,
    BotApi,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TelegramGatewaySettings {
    #[serde(default)]
    pub mode: TelegramGatewayMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_id: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_dir: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TelegramBindingSettings {
    pub owner_did: String,
    pub bot_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub extra: HashMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TelegramTunnelSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// The tunnel instance's own DID: DELIVERY_QUEUE owner / delivery executor.
    #[serde(default = "default_tg_transport_did")]
    pub transport_did: String,
    /// Stable tunnel instance id embedded in shadow endpoint DIDs
    /// (e.g. `tg-main-tunnel`). Locally unique, never reused.
    #[serde(default = "default_tg_tunnel_instance_id")]
    pub tunnel_instance_id: String,
    #[serde(default = "default_true")]
    pub supports_ingress: bool,
    #[serde(default = "default_true")]
    pub supports_egress: bool,
    #[serde(default)]
    pub gateway: TelegramGatewaySettings,
    #[serde(default)]
    pub bindings: Vec<TelegramBindingSettings>,
}

impl Default for TelegramTunnelSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            transport_did: default_tg_transport_did(),
            tunnel_instance_id: default_tg_tunnel_instance_id(),
            supports_ingress: true,
            supports_egress: true,
            gateway: TelegramGatewaySettings::default(),
            bindings: vec![],
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_tg_transport_did() -> String {
    MSG_CENTER_DEFAULT_TG_TUNNEL_DID.to_string()
}

fn default_tg_tunnel_instance_id() -> String {
    MSG_CENTER_DEFAULT_TG_TUNNEL_INSTANCE_ID.to_string()
}

/// Logical name of the msg-center rdb instance. The scheduler writes this into
/// `services/msg-center/spec` and the msg-center service resolves it at start
/// via `get_rdb_instance`.
pub const MSG_CENTER_RDB_INSTANCE_ID: &str = "msg-center-main";
/// Version of the msg-center schema. Bump whenever the DDL below changes in a
/// way that is not trivially re-idempotent.
pub const MSG_CENTER_RDB_SCHEMA_VERSION: u64 = 14;
pub const UI_SESSION_STATE_TYPING_KEY: &str = "typing";
pub const UI_SESSION_PLATFORM_TELEGRAM: &str = "tg";

pub fn build_msg_tunnel_ui_session_id(
    platform: &str,
    account_id: &str,
    tunnel_session_key: &str,
) -> String {
    format!(
        "{}:{}:{}",
        normalize_ui_session_id_part(platform),
        normalize_ui_session_id_part(account_id),
        normalize_ui_session_id_part(tunnel_session_key)
    )
}

pub fn build_telegram_ui_session_id(bot_account_id: &str, chat_id: impl ToString) -> String {
    build_msg_tunnel_ui_session_id(
        UI_SESSION_PLATFORM_TELEGRAM,
        bot_account_id,
        &chat_id.to_string(),
    )
}

fn normalize_ui_session_id_part(raw: &str) -> String {
    let normalized = raw.trim().replace(':', "_");
    if normalized.is_empty() {
        "unknown".to_string()
    } else {
        normalized
    }
}

/// Sqlite DDL for the msg-center database. Covers mailbox records, the
/// delivery queue, the per-owner message-id index, and contact-manager tables.
/// All mailbox rows carry an `owner` column so a single db file can serve
/// every zone user.
pub const MSG_CENTER_RDB_SCHEMA_SQLITE: &str = r#"
CREATE TABLE IF NOT EXISTS mailbox_records (
    owner            TEXT NOT NULL,
    record_id        TEXT NOT NULL,
    box_kind         TEXT NOT NULL,
    msg_id           TEXT NOT NULL,
    msg_from         TEXT,
    msg_to           TEXT,
    msg_kind         TEXT,
    state            TEXT NOT NULL,
    session_id       TEXT,
    sort_key         INTEGER NOT NULL,
    tags_json        TEXT NOT NULL,
    ingress_json     TEXT,
    created_at_ms    INTEGER NOT NULL,
    updated_at_ms    INTEGER NOT NULL,
    PRIMARY KEY (owner, record_id)
);
CREATE INDEX IF NOT EXISTS idx_mailbox_msg_id
    ON mailbox_records(msg_id);
CREATE INDEX IF NOT EXISTS idx_mailbox_address_box_state_sort
    ON mailbox_records(owner, session_id, box_kind, state, sort_key, record_id);
CREATE INDEX IF NOT EXISTS idx_mailbox_owner_box_sort
    ON mailbox_records(owner, box_kind, sort_key DESC, record_id DESC);
CREATE INDEX IF NOT EXISTS idx_mailbox_owner_box_state_sort
    ON mailbox_records(owner, box_kind, state, sort_key DESC, record_id DESC);
CREATE INDEX IF NOT EXISTS idx_mailbox_owner_session_sort
    ON mailbox_records(owner, session_id, sort_key DESC, record_id DESC);
CREATE INDEX IF NOT EXISTS idx_mailbox_owner_updated
    ON mailbox_records(owner, updated_at_ms DESC);

CREATE TABLE IF NOT EXISTS delivery_records (
    delivery_id      TEXT NOT NULL PRIMARY KEY,
    transport_did    TEXT NOT NULL,
    msg_id           TEXT NOT NULL,
    target_did       TEXT NOT NULL,
    envelope_json    TEXT NOT NULL,
    state            TEXT NOT NULL,
    attempts         INTEGER NOT NULL DEFAULT 0,
    next_retry_at_ms INTEGER,
    external_msg_id  TEXT,
    delivered_at_ms  INTEGER,
    last_error_json  TEXT,
    created_at_ms    INTEGER NOT NULL,
    updated_at_ms    INTEGER NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_delivery_idempotency
    ON delivery_records(msg_id, target_did, transport_did);
CREATE INDEX IF NOT EXISTS idx_delivery_executor_state_retry
    ON delivery_records(transport_did, state, next_retry_at_ms);
CREATE INDEX IF NOT EXISTS idx_delivery_msg_target
    ON delivery_records(msg_id, target_did);

CREATE TABLE IF NOT EXISTS ui_session_states (
    session_id    TEXT NOT NULL,
    state_key     TEXT NOT NULL,
    value_json    TEXT NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    PRIMARY KEY (session_id, state_key)
);
CREATE INDEX IF NOT EXISTS idx_ui_session_states_session
    ON ui_session_states(session_id, state_key);

CREATE TABLE IF NOT EXISTS msg_refs (
    owner         TEXT NOT NULL,
    msg_id        TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    PRIMARY KEY (owner, msg_id)
);

CREATE TABLE IF NOT EXISTS msg_idempotency (
    scope           TEXT NOT NULL,
    owner_scope     TEXT NOT NULL,
    idempotency_key TEXT NOT NULL,
    msg_id          TEXT,
    retention_key   TEXT,
    state           TEXT NOT NULL,
    result_json     TEXT,
    created_at_ms   INTEGER NOT NULL,
    updated_at_ms   INTEGER NOT NULL,
    expires_at_ms   INTEGER,
    PRIMARY KEY (scope, owner_scope, idempotency_key)
);
CREATE INDEX IF NOT EXISTS idx_msg_idempotency_expire
    ON msg_idempotency(expires_at_ms);
CREATE INDEX IF NOT EXISTS idx_msg_idempotency_retention_expire
    ON msg_idempotency(retention_key, expires_at_ms);

CREATE TABLE IF NOT EXISTS msg_tunnel_cursors (
    tunnel_key    TEXT NOT NULL,
    cursor_key    TEXT NOT NULL,
    value_json    TEXT NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    PRIMARY KEY (tunnel_key, cursor_key)
);

CREATE TABLE IF NOT EXISTS msg_jwt_originals (
    msg_id        TEXT PRIMARY KEY,
    jwt           TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS contact_metadata (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS contacts (
    owner_key TEXT NOT NULL,
    did       TEXT NOT NULL,
    payload   TEXT NOT NULL,
    PRIMARY KEY (owner_key, did)
);

CREATE TABLE IF NOT EXISTS group_subscribers (
    owner_key        TEXT NOT NULL,
    group_did        TEXT NOT NULL,
    subscribers_json TEXT NOT NULL,
    PRIMARY KEY (owner_key, group_did)
);

CREATE INDEX IF NOT EXISTS idx_contacts_owner ON contacts(owner_key);
CREATE INDEX IF NOT EXISTS idx_group_subscribers_owner ON group_subscribers(owner_key);

CREATE TABLE IF NOT EXISTS owner_sessions (
    owner                       TEXT NOT NULL,
    session_id                  TEXT NOT NULL,
    lifecycle                   TEXT NOT NULL,
    registered                  INTEGER NOT NULL DEFAULT 0,
    origin                      TEXT,
    peer_did                    TEXT,
    binding_json                TEXT,
    title                       TEXT,
    archived_at_ms              INTEGER,
    delete_watermark_sort_key   INTEGER,
    delete_watermark_record_id  TEXT,
    deleted_at_ms               INTEGER,
    created_at_ms               INTEGER NOT NULL,
    updated_at_ms               INTEGER NOT NULL,
    PRIMARY KEY (owner, session_id)
);
CREATE INDEX IF NOT EXISTS idx_owner_sessions_owner
    ON owner_sessions(owner, lifecycle, registered);

CREATE TABLE IF NOT EXISTS owner_ui_session_states (
    owner         TEXT NOT NULL,
    session_id    TEXT NOT NULL,
    state_key     TEXT NOT NULL,
    value_json    TEXT NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    PRIMARY KEY (owner, session_id, state_key)
);

CREATE TABLE IF NOT EXISTS friend_requests (
    owner_key     TEXT NOT NULL,
    request_id    TEXT NOT NULL,
    peer_did      TEXT NOT NULL,
    direction     TEXT NOT NULL,
    state         TEXT NOT NULL,
    message       TEXT,
    msg_id        TEXT,
    peer_name     TEXT,
    peer_avatar   TEXT,
    delivery_json TEXT,
    created_at_ms INTEGER NOT NULL,
    expires_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    PRIMARY KEY (owner_key, peer_did, request_id)
);
CREATE INDEX IF NOT EXISTS idx_friend_requests_owner
    ON friend_requests(owner_key, state, updated_at_ms);
CREATE INDEX IF NOT EXISTS idx_friend_requests_expire
    ON friend_requests(state, expires_at_ms);
"#;

/// Postgres DDL mirroring the sqlite schema above.
pub const MSG_CENTER_RDB_SCHEMA_POSTGRES: &str = r#"
CREATE TABLE IF NOT EXISTS mailbox_records (
    owner            TEXT NOT NULL,
    record_id        TEXT NOT NULL,
    box_kind         TEXT NOT NULL,
    msg_id           TEXT NOT NULL,
    msg_from         TEXT,
    msg_to           TEXT,
    msg_kind         TEXT,
    state            TEXT NOT NULL,
    session_id       TEXT,
    sort_key         BIGINT NOT NULL,
    tags_json        TEXT NOT NULL,
    ingress_json     TEXT,
    created_at_ms    BIGINT NOT NULL,
    updated_at_ms    BIGINT NOT NULL,
    PRIMARY KEY (owner, record_id)
);
CREATE INDEX IF NOT EXISTS idx_mailbox_msg_id
    ON mailbox_records(msg_id);
CREATE INDEX IF NOT EXISTS idx_mailbox_address_box_state_sort
    ON mailbox_records(owner, session_id, box_kind, state, sort_key, record_id);
CREATE INDEX IF NOT EXISTS idx_mailbox_owner_box_sort
    ON mailbox_records(owner, box_kind, sort_key DESC, record_id DESC);
CREATE INDEX IF NOT EXISTS idx_mailbox_owner_box_state_sort
    ON mailbox_records(owner, box_kind, state, sort_key DESC, record_id DESC);
CREATE INDEX IF NOT EXISTS idx_mailbox_owner_session_sort
    ON mailbox_records(owner, session_id, sort_key DESC, record_id DESC);
CREATE INDEX IF NOT EXISTS idx_mailbox_owner_updated
    ON mailbox_records(owner, updated_at_ms DESC);

CREATE TABLE IF NOT EXISTS delivery_records (
    delivery_id      TEXT NOT NULL PRIMARY KEY,
    transport_did    TEXT NOT NULL,
    msg_id           TEXT NOT NULL,
    target_did       TEXT NOT NULL,
    envelope_json    TEXT NOT NULL,
    state            TEXT NOT NULL,
    attempts         INTEGER NOT NULL DEFAULT 0,
    next_retry_at_ms BIGINT,
    external_msg_id  TEXT,
    delivered_at_ms  BIGINT,
    last_error_json  TEXT,
    created_at_ms    BIGINT NOT NULL,
    updated_at_ms    BIGINT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_delivery_idempotency
    ON delivery_records(msg_id, target_did, transport_did);
CREATE INDEX IF NOT EXISTS idx_delivery_executor_state_retry
    ON delivery_records(transport_did, state, next_retry_at_ms);
CREATE INDEX IF NOT EXISTS idx_delivery_msg_target
    ON delivery_records(msg_id, target_did);

CREATE TABLE IF NOT EXISTS ui_session_states (
    session_id    TEXT NOT NULL,
    state_key     TEXT NOT NULL,
    value_json    TEXT NOT NULL,
    updated_at_ms BIGINT NOT NULL,
    PRIMARY KEY (session_id, state_key)
);
CREATE INDEX IF NOT EXISTS idx_ui_session_states_session
    ON ui_session_states(session_id, state_key);

CREATE TABLE IF NOT EXISTS msg_refs (
    owner         TEXT NOT NULL,
    msg_id        TEXT NOT NULL,
    created_at_ms BIGINT NOT NULL,
    PRIMARY KEY (owner, msg_id)
);

CREATE TABLE IF NOT EXISTS msg_idempotency (
    scope           TEXT NOT NULL,
    owner_scope     TEXT NOT NULL,
    idempotency_key TEXT NOT NULL,
    msg_id          TEXT,
    retention_key   TEXT,
    state           TEXT NOT NULL,
    result_json     TEXT,
    created_at_ms   BIGINT NOT NULL,
    updated_at_ms   BIGINT NOT NULL,
    expires_at_ms   BIGINT,
    PRIMARY KEY (scope, owner_scope, idempotency_key)
);
CREATE INDEX IF NOT EXISTS idx_msg_idempotency_expire
    ON msg_idempotency(expires_at_ms);
CREATE INDEX IF NOT EXISTS idx_msg_idempotency_retention_expire
    ON msg_idempotency(retention_key, expires_at_ms);

CREATE TABLE IF NOT EXISTS msg_tunnel_cursors (
    tunnel_key    TEXT NOT NULL,
    cursor_key    TEXT NOT NULL,
    value_json    TEXT NOT NULL,
    updated_at_ms BIGINT NOT NULL,
    PRIMARY KEY (tunnel_key, cursor_key)
);

CREATE TABLE IF NOT EXISTS msg_jwt_originals (
    msg_id        TEXT PRIMARY KEY,
    jwt           TEXT NOT NULL,
    created_at_ms BIGINT NOT NULL
);

CREATE TABLE IF NOT EXISTS contact_metadata (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS contacts (
    owner_key TEXT NOT NULL,
    did       TEXT NOT NULL,
    payload   TEXT NOT NULL,
    PRIMARY KEY (owner_key, did)
);

CREATE TABLE IF NOT EXISTS group_subscribers (
    owner_key        TEXT NOT NULL,
    group_did        TEXT NOT NULL,
    subscribers_json TEXT NOT NULL,
    PRIMARY KEY (owner_key, group_did)
);

CREATE INDEX IF NOT EXISTS idx_contacts_owner ON contacts(owner_key);
CREATE INDEX IF NOT EXISTS idx_group_subscribers_owner ON group_subscribers(owner_key);

CREATE TABLE IF NOT EXISTS owner_sessions (
    owner                       TEXT NOT NULL,
    session_id                  TEXT NOT NULL,
    lifecycle                   TEXT NOT NULL,
    registered                  BIGINT NOT NULL DEFAULT 0,
    origin                      TEXT,
    peer_did                    TEXT,
    binding_json                TEXT,
    title                       TEXT,
    archived_at_ms              BIGINT,
    delete_watermark_sort_key   BIGINT,
    delete_watermark_record_id  TEXT,
    deleted_at_ms               BIGINT,
    created_at_ms               BIGINT NOT NULL,
    updated_at_ms               BIGINT NOT NULL,
    PRIMARY KEY (owner, session_id)
);
CREATE INDEX IF NOT EXISTS idx_owner_sessions_owner
    ON owner_sessions(owner, lifecycle, registered);

CREATE TABLE IF NOT EXISTS owner_ui_session_states (
    owner         TEXT NOT NULL,
    session_id    TEXT NOT NULL,
    state_key     TEXT NOT NULL,
    value_json    TEXT NOT NULL,
    updated_at_ms BIGINT NOT NULL,
    PRIMARY KEY (owner, session_id, state_key)
);

CREATE TABLE IF NOT EXISTS friend_requests (
    owner_key     TEXT NOT NULL,
    request_id    TEXT NOT NULL,
    peer_did      TEXT NOT NULL,
    direction     TEXT NOT NULL,
    state         TEXT NOT NULL,
    message       TEXT,
    msg_id        TEXT,
    peer_name     TEXT,
    peer_avatar   TEXT,
    delivery_json TEXT,
    created_at_ms BIGINT NOT NULL,
    expires_at_ms BIGINT NOT NULL,
    updated_at_ms BIGINT NOT NULL,
    PRIMARY KEY (owner_key, peer_did, request_id)
);
CREATE INDEX IF NOT EXISTS idx_friend_requests_owner
    ON friend_requests(owner_key, state, updated_at_ms);
CREATE INDEX IF NOT EXISTS idx_friend_requests_expire
    ON friend_requests(state, expires_at_ms);
"#;

/// Zone bucket of the messages msg-center stores (`object`, key `<msg_id>`).
pub const MSG_CENTER_MESSAGES_BUCKET: &str = "messages";
/// Zone bucket of their attachments (`data`, key `<session>/<msg_id>/<n>`).
pub const MSG_CENTER_ATTACHMENTS_BUCKET: &str = "attachments";
/// Per-user bucket of the attachments a user collected (`msg.collect_attachment`).
pub const MSG_CENTER_COLLECTED_BUCKET: &str = "collected";
/// App pool of `messages` + `attachments`: every user's chat attachments.
pub const MSG_CENTER_STORAGE_QUOTA_MIB: u64 = 100 * 1024;
/// A chat zone outgrows the per-bucket default of one million keys.
const MSG_CENTER_BUCKET_MAX_OBJECTS: u64 = 100_000_000;
pub const METHOD_MSG_COLLECT_ATTACHMENT: &str = "msg.collect_attachment";
/// Makes an attachment the caller reads readable to the caller's own session, which then
/// commits it into the caller's files (nfs-server `commit_object`).
pub const METHOD_MSG_PREPARE_SAVE_ATTACHMENT: &str = "msg.prepare_save_attachment";
/// Asked of the sender's Zone for a recipient: a short read token for one attachment key.
pub const METHOD_MSG_ATTACHMENT_TICKET: &str = "msg.attachment_ticket";

/// Buckets the scheduler declares in `services/msg-center/spec`
/// (`design/message_hub/Message Center Durable Data Schema.md`, Storage Strategy).
pub fn msg_center_bucket_decls() -> HashMap<String, crate::bucket_client::BucketDecl> {
    use crate::bucket_client::{BucketDecl, BucketKind, BucketScope, DataPolicy};
    let decl = |kind, data_policy, scope, max_objects| BucketDecl {
        kind,
        data_policy,
        scope,
        versioning: None,
        quota_mib: None,
        max_objects,
        default_ttl_days: None,
        lifecycle: Vec::new(),
    };
    let zone_max = Some(MSG_CENTER_BUCKET_MAX_OBJECTS);
    HashMap::from([
        (
            MSG_CENTER_MESSAGES_BUCKET.to_string(),
            decl(BucketKind::Object, DataPolicy::AppData, BucketScope::Zone, zone_max),
        ),
        (
            MSG_CENTER_ATTACHMENTS_BUCKET.to_string(),
            decl(BucketKind::Data, DataPolicy::AppData, BucketScope::Zone, zone_max),
        ),
        (
            MSG_CENTER_COLLECTED_BUCKET.to_string(),
            decl(BucketKind::Data, DataPolicy::Collected, BucketScope::User, None),
        ),
    ])
}

/// Default rdb-instance config for the msg-center service. The scheduler drops
/// this into `spec_config.rdb_instances` when bootstrapping the service.
pub fn msg_center_default_rdb_instance_config() -> RdbInstanceConfig {
    let mut schema = HashMap::new();
    schema.insert(RdbBackend::Sqlite, MSG_CENTER_RDB_SCHEMA_SQLITE.to_string());
    schema.insert(
        RdbBackend::Postgres,
        MSG_CENTER_RDB_SCHEMA_POSTGRES.to_string(),
    );
    RdbInstanceConfig {
        backend: RdbBackend::Sqlite,
        version: MSG_CENTER_RDB_SCHEMA_VERSION,
        schema,
        connection: String::new(),
        partitions: vec![RdbPartition::UserData],
    }
}

const METHOD_MSG_DISPATCH: &str = "msg.dispatch";
const METHOD_MSG_POST_SEND: &str = "msg.post_send";
const METHOD_MSG_GET_EDIT_CAPABILITY: &str = "msg.get_edit_capability";
const METHOD_MSG_GET_NEXT: &str = "msg.get_next";
const METHOD_MSG_GET_NEXT_DELIVERY: &str = "msg.get_next_delivery";
const METHOD_MSG_PEEK_BOX: &str = "msg.peek_box";
const METHOD_MSG_LIST_BOX_BY_TIME: &str = "msg.list_box_by_time";
const METHOD_MSG_LIST_SESSIONS: &str = "msg.list_sessions";
const METHOD_MSG_LIST_SESSION: &str = "msg.list_session";
const METHOD_MSG_LIST_MAILBOXES: &str = "msg.list_mailboxes";
const METHOD_MSG_MOVE_RECORD: &str = "msg.move_record";
const METHOD_MSG_UPDATE_RECORD_SESSION: &str = "msg.update_record_session";
const METHOD_MSG_UPDATE_RECORD_STATE: &str = "msg.update_record_state";
const METHOD_MSG_REPORT_DELIVERY: &str = "msg.report_delivery";
const METHOD_MSG_SET_READ_STATE: &str = "msg.set_read_state";
const METHOD_MSG_LIST_READ_RECEIPTS: &str = "msg.list_read_receipts";
const METHOD_MSG_GET_RECORD: &str = "msg.get_record";
const METHOD_MSG_GET_MESSAGE: &str = "msg.get_message";
const METHOD_UI_SESSION_UPDATE_STATE: &str = "ui_session.update_state";
const METHOD_UI_SESSION_GET_STATE: &str = "ui_session.get_state";
const METHOD_UI_SESSION_LIST_STATE: &str = "ui_session.list_state";
const METHOD_MSG_OPEN_APP_SESSION: &str = "msg.open_app_session";
const METHOD_MSG_SEND_APP_REQUEST: &str = "msg.send_app_request";
const METHOD_MSG_GET_APP_REQUEST: &str = "msg.get_app_request";
const METHOD_MSG_CREATE_SESSION: &str = "msg.create_session";
const METHOD_MSG_ARCHIVE_SESSION: &str = "msg.archive_session";
const METHOD_MSG_RESTORE_SESSION: &str = "msg.restore_session";
const METHOD_MSG_DELETE_SESSION: &str = "msg.delete_session";
const METHOD_MSG_CLEAR_SESSION: &str = "msg.clear_session";
const METHOD_MSG_GET_SESSION_STATE: &str = "msg.get_session_state";
const METHOD_MSG_LIST_CONVERSATIONS: &str = "msg.list_conversations";
const METHOD_MSG_SET_DEFAULT_SESSION: &str = "msg.set_default_session";
const METHOD_MSG_GET_DEFAULT_SESSION: &str = "msg.get_default_session";

const METHOD_CONTACT_RESOLVE_DID: &str = "contact.resolve_did";
const METHOD_CONTACT_RESOLVE_ENDPOINT_DID: &str = "contact.resolve_endpoint_did";
const METHOD_CONTACT_RESOLVE_TARGET: &str = "contact.resolve_target";
const METHOD_CONTACT_RESOLVE_CONTACT_FOR_ENDPOINT: &str = "contact.resolve_contact_for_endpoint";
const METHOD_CONTACT_RESOLVE_CANONICAL_DID: &str = "contact.resolve_canonical_did";
const METHOD_CONTACT_LIST_ALIAS_DIDS: &str = "contact.list_alias_dids";
const METHOD_CONTACT_GET_PREFERRED_BINDING: &str = "contact.get_preferred_binding";
const METHOD_CONTACT_CHECK_ACCESS_PERMISSION: &str = "contact.check_access_permission";
const METHOD_CONTACT_GRANT_TEMPORARY_ACCESS: &str = "contact.grant_temporary_access";
const METHOD_CONTACT_BLOCK_CONTACT: &str = "contact.block_contact";
const METHOD_CONTACT_IMPORT_CONTACTS: &str = "contact.import_contacts";
const METHOD_CONTACT_MERGE_CONTACTS: &str = "contact.merge_contacts";
const METHOD_CONTACT_UPDATE_CONTACT: &str = "contact.update_contact";
const METHOD_CONTACT_GET_CONTACT: &str = "contact.get_contact";
const METHOD_CONTACT_LIST_CONTACTS: &str = "contact.list_contacts";
const METHOD_CONTACT_GET_GROUP_SUBSCRIBERS: &str = "contact.get_group_subscribers";
const METHOD_CONTACT_SET_GROUP_SUBSCRIBERS: &str = "contact.set_group_subscribers";

fn parse_from_json<T: DeserializeOwned>(
    value: Value,
    type_name: &str,
) -> std::result::Result<T, RPCErrors> {
    serde_json::from_value(value).map_err(|error| {
        RPCErrors::ParseRequestError(format!("Failed to parse {}: {}", type_name, error))
    })
}

fn serialize_to_json<T: Serialize>(
    value: &T,
    type_name: &str,
) -> std::result::Result<Value, RPCErrors> {
    serde_json::to_value(value).map_err(|error| {
        RPCErrors::ReasonError(format!("Failed to serialize {}: {}", type_name, error))
    })
}

fn parse_rpc_response<T: DeserializeOwned>(
    value: Value,
    type_name: &str,
) -> std::result::Result<T, RPCErrors> {
    serde_json::from_value(value).map_err(|error| {
        RPCErrors::ParserResponseError(format!("Failed to parse {} response: {}", type_name, error))
    })
}

fn parse_optional_rpc_response<T: DeserializeOwned>(
    value: Value,
    type_name: &str,
) -> std::result::Result<Option<T>, RPCErrors> {
    if value.is_null() {
        return Ok(None);
    }

    let parsed: T = serde_json::from_value(value).map_err(|error| {
        RPCErrors::ParserResponseError(format!(
            "Failed to parse optional {} response: {}",
            type_name, error
        ))
    })?;
    Ok(Some(parsed))
}

/// Mailbox kinds. `DELIVERY_QUEUE` is *not* a mailbox: delivery tasks live in
/// their own `DeliveryRecord` table and are only visible to delivery executors.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MailboxKind {
    Inbox,
    /// Send history of the owner. A `SENT` record means "this message left my
    /// mailbox", never "the delivery succeeded" — delivery progress lives in
    /// `DeliveryRecord` and is surfaced through the session projection.
    Sent,
    GroupInbox,
    RequestBox,
}

impl MailboxKind {
    /// Object event name of this box (`/obj/msg-center/.../<box>`).
    pub fn event_name(&self) -> &'static str {
        match self {
            MailboxKind::Inbox => "inbox",
            MailboxKind::Sent => "sent",
            MailboxKind::GroupInbox => "group_inbox",
            MailboxKind::RequestBox => "request_box",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct MailboxAddress {
    owner: DID,
    session_id: Option<String>,
}

impl MailboxAddress {
    pub fn new(owner: DID, session_id: Option<String>) -> std::result::Result<Self, String> {
        let owner_text = owner.to_string();
        if owner_text.contains(['/', '?', '#', '*', '|', '\\'])
            || owner.method.is_empty()
            || owner.id.is_empty()
            || owner_text
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
        {
            return Err("mailbox owner must be a bare DID".into());
        }
        if let Some(session) = session_id.as_deref() {
            Self::validate_session_id(session)?;
        }
        Ok(Self { owner, session_id })
    }

    pub fn validate_session_id(session: &str) -> std::result::Result<(), String> {
        if session.is_empty()
            || session.chars().count() > 200
            || session == "."
            || session == ".."
            || session.trim() != session
            || session.chars().any(char::is_control)
        {
            return Err("invalid mailbox session_id".into());
        }
        Ok(())
    }

    pub fn owner(&self) -> &DID {
        &self.owner
    }

    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    pub fn resource(&self, box_kind: MailboxKind) -> String {
        let kind = match box_kind {
            MailboxKind::Inbox => "inbox",
            MailboxKind::Sent => "sent",
            MailboxKind::GroupInbox => "group_inbox",
            MailboxKind::RequestBox => "request_box",
        };
        format!(
            "obj://msg-center/{kind}/{}",
            Self::encode_resource_address(&self.to_string())
        )
    }

    pub fn owner_resource(&self) -> String {
        format!(
            "obj://msg-center/owners/{}",
            Self::encode_resource_address(&self.owner.to_string())
        )
    }

    /// The owner's address book: Limited accounts reach this, not the rest of
    /// the owner scope.
    pub fn contacts_resource(&self) -> String {
        format!("{}/contacts", self.owner_resource())
    }

    /// Object events of a change in this mailbox's `box_kind` box (design/key url.md §7): the session's
    /// `/obj/msg-center/owners/<owner>/sessions/<session_id>/<box>` (when it fits a kevent id) and the
    /// owner's session collection `/obj/msg-center/owners/<owner>/sessions/<box>` — both objects declare it.
    pub fn box_event_ids(&self, box_kind: MailboxKind) -> Vec<String> {
        let owner = self.owner.to_string();
        let event = box_kind.event_name();
        let mut ids = Vec::new();
        if let Some(session) = self.session_id.as_deref() {
            let key = crate::obj_event_key("msg-center", &["owners", &owner, "sessions", session], event);
            if crate::validate_eventid(&key).is_ok() {
                ids.push(key);
            }
        }
        ids.push(crate::obj_event_key("msg-center", &["owners", owner.as_str(), "sessions"], event));
        ids
    }

    /// Every mailbox and contact event of the owner.
    pub fn owner_event_pattern(&self) -> String {
        crate::obj_event_pattern("msg-center", &["owners", &self.owner.to_string()])
    }

    /// `obj://msg-center/owners/<owner_did>/sessions[/<session_id>]`: the object
    /// URL and RBAC key of the owner's session collection or one session (D12).
    pub fn sessions_resource(&self) -> String {
        let mut resource = format!("{}/sessions", self.owner_resource());
        if let Some(session) = self.session_id.as_deref() {
            resource.push('/');
            resource.push_str(&crate::encode_obj_segment(session));
        }
        resource
    }

    fn encode_resource_address(value: &str) -> String {
        let mut result = String::new();
        for byte in value.as_bytes() {
            match byte {
                b'A'..=b'Z'
                | b'a'..=b'z'
                | b'0'..=b'9'
                | b'-'
                | b'_'
                | b'.'
                | b'~'
                | b':'
                | b'@'
                | b'/' => result.push(*byte as char),
                _ => result.push_str(&format!("%{byte:02X}")),
            }
        }
        result
    }
}

impl std::fmt::Display for MailboxAddress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.owner.to_string())?;
        if let Some(session) = self.session_id.as_deref() {
            write!(f, "/")?;
            for byte in session.as_bytes() {
                match byte {
                    b'A'..=b'Z'
                    | b'a'..=b'z'
                    | b'0'..=b'9'
                    | b'-'
                    | b'_'
                    | b'.'
                    | b'~'
                    | b':'
                    | b'@' => write!(f, "{}", *byte as char)?,
                    _ => write!(f, "%{byte:02X}")?,
                }
            }
        }
        Ok(())
    }
}

impl TryFrom<String> for MailboxAddress {
    type Error = String;

    fn try_from(value: String) -> std::result::Result<Self, Self::Error> {
        let (owner, encoded_session) = match value.split_once('/') {
            Some((owner, session)) => (owner, Some(session)),
            None => (value.as_str(), None),
        };
        if !owner.starts_with("did:") || owner.split(':').count() < 3 {
            return Err("mailbox owner must be a bare DID".into());
        }
        let owner = DID::from_str(owner).map_err(|error| error.to_string())?;
        let session_id = encoded_session
            .map(|encoded| {
                let bytes = encoded.as_bytes();
                let mut decoded = Vec::with_capacity(bytes.len());
                let mut i = 0;
                while i < bytes.len() {
                    if bytes[i] == b'%' {
                        let hi = bytes.get(i + 1).and_then(|b| (*b as char).to_digit(16));
                        let lo = bytes.get(i + 2).and_then(|b| (*b as char).to_digit(16));
                        match (hi, lo) {
                            (Some(hi), Some(lo)) => decoded.push((hi * 16 + lo) as u8),
                            _ => return Err("invalid mailbox session encoding".to_string()),
                        }
                        i += 3;
                    } else {
                        decoded.push(bytes[i]);
                        i += 1;
                    }
                }
                String::from_utf8(decoded).map_err(|_| "invalid mailbox session UTF-8".to_string())
            })
            .transpose()?;
        let address = Self::new(owner, session_id)?;
        if address.to_string() != value {
            return Err("mailbox address must use canonical encoding".into());
        }
        Ok(address)
    }
}

impl From<MailboxAddress> for String {
    fn from(value: MailboxAddress) -> Self {
        value.to_string()
    }
}

/// Owner-managed read state of a `MailboxRecord`.
/// `SENT` records have no reading semantics and only use ARCHIVED / DELETED.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RecipientState {
    Unread,
    Reading,
    Read,
    Archived,
    Deleted,
}

/// Executor-driven state of a `DeliveryRecord`:
/// `WAIT → SENDING → SENT`, `SENDING → FAILED → WAIT | DEAD`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DeliveryState {
    Wait,
    Sending,
    Sent,
    Failed,
    Dead,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct IngressContext {
    /// DID of the transport (tunnel instance / hub) that produced this ingress message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transport_did: Option<DID>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_account_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_id: Option<String>,
    // Owner scope used for contact-manager lookups while dispatching this ingress message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_mgr_owner: Option<DID>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extra: Option<Value>,
}

/// Which delivery executor family carries a `DeliveryEnvelope`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TransportKind {
    /// MessageHub: native zone↔zone delivery of a shareable DID target.
    Native,
    /// MessageTunnel: external platform adapter addressed by a local shadow
    /// endpoint DID (`did:msgtunnel:*`).
    Tunnel {
        platform: String,
        tunnel_instance_id: String,
    },
}

/// Resolved platform address snapshot for one delivery. Filled by `post_send`
/// from the target DID + tunnel registry; executors must not guess missing
/// fields (a tunnel delivery without its address is a hard failure).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct DeliverySnapshot {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub ext_ids: HashMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extra: Option<Value>,
}

/// The envelope of one determined delivery: the result snapshot of `post_send`
/// resolving one `msg.to` target. Immutable after creation — it is never an
/// input to route selection.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeliveryEnvelope {
    pub msg_id: ObjId,
    pub target_did: DID,
    /// Delivery executor: MessageHub service DID or a tunnel instance DID.
    /// Owner key of the `DELIVERY_QUEUE`.
    pub transport_did: DID,
    pub transport: TransportKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<DeliverySnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeliveryError {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    pub message: String,
    #[serde(default)]
    pub retryable: bool,
    /// Set when the transport outcome is unknown (timeout / crash re-take):
    /// a retry may double-deliver.
    #[serde(default)]
    pub duplicate_risk: bool,
}

/// One entry of the `DELIVERY_QUEUE`: the delivery task, retries and result for
/// a single (msg, target, executor) tuple. Never readable as chat history.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DeliveryRecord {
    /// Idempotency-derived id: hash(msg_id + target_did + transport_did).
    pub delivery_id: String,
    pub envelope: DeliveryEnvelope,
    pub state: DeliveryState,
    #[serde(default)]
    pub attempts: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_retry_at_ms: Option<u64>,
    /// External/remote message id once the transport accepted the message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_msg_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivered_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<DeliveryError>,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

/// A mailbox owner's reference to one immutable `MsgObject`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MailboxRecord {
    pub mailbox: MailboxAddress,
    pub record_id: String,
    pub owner: DID,
    pub box_kind: MailboxKind,
    pub msg_id: ObjId,
    #[serde(default)]
    pub msg_kind: MsgObjKind,
    pub state: RecipientState,
    pub from: DID,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_name: Option<String>,
    pub to: DID,
    /// Inbox partition and local session projection key (per owner).
    /// Reclassification moves the record and requires both mailbox grants.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub sort_key: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Ingress delivery facts (audit/reply aid) for messages produced by a
    /// transport. Not a routing input.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ingress: Option<IngressContext>,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MailboxRecordWithObject {
    pub record: MailboxRecord,
    pub msg: Option<MsgObject>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DeliveryRecordWithObject {
    pub record: DeliveryRecord,
    pub msg: Option<MsgObject>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UiSessionStateEntry {
    pub session_id: String,
    pub key: String,
    pub value: Value,
    pub updated_at_ms: u64,
}

/// Owner-local lifecycle of one session projection (`Message Center.md` §5.8).
/// Independent of `RecipientState`: archiving never rewrites per-record read
/// state and deleting only moves the owner's visibility watermark.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SessionLifecycle {
    #[default]
    Active,
    Archived,
}

/// What a conversation of an Agent takes from and leaves in the Agent's
/// long-term memory. Chosen when the session is created; the work it starts
/// inherits it.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SessionMemoryMode {
    #[default]
    Normal,
    /// Reads memory, leaves nothing in it.
    NoWrite,
    /// Neither reads memory nor leaves anything in it.
    NoReadWrite,
}

impl SessionMemoryMode {
    pub fn is_normal(&self) -> bool {
        *self == Self::Normal
    }

    pub fn writes(&self) -> bool {
        *self == Self::Normal
    }

    pub fn reads(&self) -> bool {
        *self != Self::NoReadWrite
    }
}

/// Persisted owner-scoped session metadata: lifecycle, delete watermark and
/// (for manually created sessions) the registration that makes an empty
/// session visible before its first message.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OwnerSessionState {
    pub owner: DID,
    pub session_id: String,
    pub lifecycle: SessionLifecycle,
    /// `true` when the session was explicitly registered (manual create) and
    /// stays listed even with zero visible records.
    #[serde(default)]
    pub registered: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_did: Option<DID>,
    /// Opaque binding description supplied at registration (UI contract).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at_ms: Option<u64>,
    /// Records at or before this `(sort_key, record_id)` are hidden for this
    /// owner (set by delete). Newer records rebuild a visible history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delete_watermark_sort_key: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delete_watermark_record_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at_ms: Option<u64>,
    /// Owner-scoped UI state `memory_mode` of the session.
    #[serde(default, skip_serializing_if = "SessionMemoryMode::is_normal")]
    pub memory_mode: SessionMemoryMode,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

/// A one-to-one conversation of `owner` with a peer, named by the endpoint
/// the peer replies to: a native session of the owner (`to` is the owner) or
/// a tunnel conversation (`to` is the tunnel endpoint).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PeerConversation {
    /// The session in the peer's mailbox.
    pub session_id: String,
    /// `native`, or the tunnel platform.
    pub platform: String,
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_session: Option<String>,
    pub last_active_at_ms: u64,
}

/// The owner's default conversation with a peer.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DefaultSession {
    /// `native`: the owner's own session. A tunnel: the session in the
    /// peer's mailbox.
    pub session_id: String,
    pub platform: String,
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_session: Option<String>,
    pub set_at_ms: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PeerConversations {
    /// The default as it is now; `msg.get_default_session` makes sure there
    /// is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<DefaultSession>,
    /// Where the owner has spoken, most recent first.
    #[serde(default)]
    pub conversations: Vec<PeerConversation>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SessionListLifecycleFilter {
    #[default]
    Active,
    Archived,
    All,
}

/// Sort key of `list_sessions`. `Updated` is the legacy `MAX(updated_at_ms)`
/// (bumped by read-state changes); `Activity` orders by the last effective
/// message activity (`chat` / `group_msg` / `deliver` records only).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SessionListOrder {
    #[default]
    Updated,
    Activity,
}

async fn load_msg_from_named_store(msg_id: &ObjId) -> std::result::Result<MsgObject, RPCErrors> {
    let runtime = get_buckyos_api_runtime()?;
    let named_store = runtime.get_named_store().await?;
    let msg_json = named_store.get_object(msg_id).await.map_err(|error| {
        RPCErrors::ReasonError(format!(
            "Failed to load message {} from named_store: {}",
            msg_id.to_string(),
            error
        ))
    })?;
    serde_json::from_str::<MsgObject>(&msg_json).map_err(|error| {
        RPCErrors::ReasonError(format!(
            "Failed to parse message {} from named_store: {}",
            msg_id.to_string(),
            error
        ))
    })
}

impl MailboxRecordWithObject {
    pub async fn get_msg(&self) -> std::result::Result<MsgObject, RPCErrors> {
        //如果msg已经包含了完整的消息对象，则直接返回，否则从named_store中加载消息对象
        if let Some(msg) = self.msg.as_ref() {
            return Ok(msg.clone());
        }
        load_msg_from_named_store(&self.record.msg_id).await
    }

    /// The DID a reply should target: group messages reply to the group `to`,
    /// everything else replies to the source endpoint `from`.
    pub fn get_target_did(&self) -> DID {
        match self.record.msg_kind {
            MsgObjKind::GroupMsg => self.record.to.clone(),
            _ => self.record.from.clone(),
        }
    }
}

impl DeliveryRecordWithObject {
    pub async fn get_msg(&self) -> std::result::Result<MsgObject, RPCErrors> {
        if let Some(msg) = self.msg.as_ref() {
            return Ok(msg.clone());
        }
        load_msg_from_named_store(&self.record.envelope.msg_id).await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct MailboxRecordPage {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<MailboxRecordWithObject>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor_sort_key: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor_record_id: Option<String>,
}

// ---------------------------------------------------------------------------
// Session projection — the only read surface for UI/Agent conversation views.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionSummary {
    pub session_id: String,
    /// Latest mailbox record of the session (message object attached when the
    /// caller asked for it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_record: Option<MailboxRecordWithObject>,
    #[serde(default)]
    pub unread_count: u64,
    pub updated_at_ms: u64,
    /// Last effective message activity (`chat` / `group_msg` / `deliver`
    /// records); 0 for sessions without any such record. For registered
    /// empty sessions this is the registration time.
    #[serde(default)]
    pub last_activity_ms: u64,
    /// Number of visible `REQUEST_BOX` records in the session.
    #[serde(default)]
    pub request_count: u64,
    #[serde(default)]
    pub lifecycle: SessionLifecycle,
    /// Owner-scoped session metadata when a row exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<OwnerSessionState>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct SessionSummaryPage {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<SessionSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor_updated_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor_session_id: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SessionMessageDirection {
    In,
    Out,
}

/// Aggregated delivery progress of one outbound message:
/// all targets SENT → delivered; any WAIT/SENDING → sending;
/// some DEAD/FAILED → partial_failed; all DEAD → failed.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SessionDeliveryOverall {
    Sending,
    Delivered,
    PartialFailed,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionDeliveryTarget {
    pub target_did: DID,
    pub state: DeliveryState,
    #[serde(default)]
    pub attempts: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_msg_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<DeliveryError>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionDeliveryView {
    pub overall: SessionDeliveryOverall,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub per_target: Vec<SessionDeliveryTarget>,
}

/// One timeline entry of `list_session`. Inbound entries carry the owner's
/// `recipient_state`; outbound entries carry the aggregated delivery view. The
/// UI never reads the delivery queue directly.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionMessageItem {
    pub record_id: String,
    pub msg_id: ObjId,
    pub direction: SessionMessageDirection,
    pub box_kind: MailboxKind,
    pub sort_key: u64,
    pub from: DID,
    pub to: DID,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recipient_state: Option<RecipientState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivery: Option<SessionDeliveryView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub msg: Option<MsgObject>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct SessionMessagePage {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<SessionMessageItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor_sort_key: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor_record_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReadReceiptState {
    Unread,
    Reading,
    Readed,
    Accepted,
    Rejected,
    Quarantined,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MsgReceiptObj {
    pub msg_id: ObjId,
    pub iss: DID,
    pub reader: DID,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_id: Option<DID>,
    pub at_ms: u64,
    pub status: ReadReceiptState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DispatchResult {
    pub ok: bool,
    pub msg_id: ObjId,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub delivered_recipients: Vec<DID>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dropped_recipients: Vec<DID>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivered_group: Option<DID>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub delivered_agents: Vec<DID>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PostSendDelivery {
    pub delivery_id: String,
    pub transport_did: DID,
    pub target_did: DID,
    pub transport: TransportKind,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PostSendResult {
    pub ok: bool,
    pub msg_id: ObjId,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deliveries: Vec<PostSendDelivery>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Whether a message sent with this envelope can later be replaced in place
/// by its sender (`relates_to = edit`) at every target it is delivered to.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct MsgEditCapability {
    pub editable: bool,
    /// Why not, e.g. `tunnel:telegram unsupported`, `group edit window`, `unknown`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Platform / group edit window, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit_window_ms: Option<u64>,
    /// Attachments cannot be replaced in place.
    #[serde(default)]
    pub text_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct DeliveryReportResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_msg_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivered_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_after_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retryable: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AccountBinding {
    pub platform: String,
    pub account_id: String,
    pub display_id: String,
    /// Stable short tunnel instance id (e.g. `tg-main-tunnel`). This is NOT the
    /// transport DID; it is the registry key embedded in shadow endpoint DIDs.
    pub tunnel_instance_id: String,
    /// Platform entity kind for the bound endpoint: `user`/`group`/`channel`/`addr`.
    /// Empty for legacy/zone-user bindings that are not message-tunnel endpoints.
    #[serde(default)]
    pub account_type: String,
    /// Local shadow endpoint DID
    /// (`did:msgtunnel:<encoded_account_id>.<account_type>.<tunnel_instance_id>`).
    /// `None` for bindings that do not project a tunnel endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint_did: Option<DID>,
    pub last_active_at: u64,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub meta: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ContactSource {
    ManualImport,
    ManualCreate,
    AutoInferred,
    Shared,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AccessGroupLevel {
    Block,
    Stranger,
    Temporary,
    /// Messages go straight to the INBOX. Delivery policy only; friendship is
    /// `Contact.friend_state`.
    Allow,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TemporaryGrant {
    pub context_id: String,
    pub granted_at: u64,
    pub expires_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Contact {
    pub did: DID,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub source: ContactSource,
    pub is_verified: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bindings: Vec<AccountBinding>,
    pub access_level: AccessGroupLevel,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub temp_grants: Vec<TemporaryGrant>,
    #[serde(default)]
    pub friend_state: FriendState,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Source groups (`type:<user type>` / `group:<id>`) that project this Zone
    /// user into the owner's address book. Non-empty means the entry is read
    /// only: the owner can add a note or block it, not edit or remove it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub projected_from: Vec<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AccessDecision {
    pub level: AccessGroupLevel,
    pub allow_delivery: bool,
    pub target_box: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temporary_expires_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImportContactEntry {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bindings: Vec<AccountBinding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ImportReport {
    pub imported: u64,
    pub upgraded_shadow: u64,
    pub merged: u64,
    pub created: u64,
    pub skipped: u64,
    pub failed: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub affected_dids: Vec<DID>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ContactPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access_level: Option<AccessGroupLevel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<ContactSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_verified: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TemporaryGrantOutcome {
    pub did: DID,
    pub granted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct GrantTemporaryAccessResult {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub updated: Vec<TemporaryGrantOutcome>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ContactQuery {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<ContactSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access_level: Option<AccessGroupLevel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub friend_state: Option<FriendState>,
    /// Exact tag the contact must carry.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keyword: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SetGroupSubscribersResult {
    pub group_id: DID,
    pub subscriber_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterDispatchReq {
    pub msg: MsgObject,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ingress_ctx: Option<IngressContext>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

impl MsgCenterDispatchReq {
    pub fn new(
        msg: MsgObject,
        ingress_ctx: Option<IngressContext>,
        idempotency_key: Option<String>,
    ) -> Self {
        Self {
            msg,
            ingress_ctx,
            idempotency_key,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterDispatchReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterPostSendReq {
    pub msg: MsgObject,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

impl MsgCenterPostSendReq {
    pub fn new(msg: MsgObject, idempotency_key: Option<String>) -> Self {
        Self {
            msg,
            idempotency_key,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterPostSendReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterGetEditCapabilityReq {
    pub msg: MsgObject,
}

impl MsgCenterGetEditCapabilityReq {
    pub fn new(msg: MsgObject) -> Self {
        Self { msg }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterGetEditCapabilityReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterListMailboxesReq {
    pub owner: DID,
    pub box_kind: MailboxKind,
}

impl MsgCenterListMailboxesReq {
    pub fn new(owner: DID, box_kind: MailboxKind) -> Self {
        Self { owner, box_kind }
    }
    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterListMailboxesReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterGetNextReq {
    pub mailbox: MailboxAddress,
    pub box_kind: MailboxKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state_filter: Option<Vec<RecipientState>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock_on_take: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub with_object: Option<bool>,
}

impl MsgCenterGetNextReq {
    pub fn new(
        mailbox: MailboxAddress,
        box_kind: MailboxKind,
        state_filter: Option<Vec<RecipientState>>,
        lock_on_take: Option<bool>,
        with_object: Option<bool>,
    ) -> Self {
        Self {
            mailbox,
            box_kind,
            state_filter,
            lock_on_take,
            with_object,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterGetNextReq")
    }
}

/// Executor-only: take the next due delivery task from a transport's
/// DELIVERY_QUEUE (`WAIT` whose retry time has come, CAS to `SENDING`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterGetNextDeliveryReq {
    pub transport_did: DID,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock_on_take: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub with_object: Option<bool>,
}

impl MsgCenterGetNextDeliveryReq {
    pub fn new(transport_did: DID, lock_on_take: Option<bool>, with_object: Option<bool>) -> Self {
        Self {
            transport_did,
            lock_on_take,
            with_object,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterGetNextDeliveryReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterPeekBoxReq {
    pub mailbox: MailboxAddress,
    pub box_kind: MailboxKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state_filter: Option<Vec<RecipientState>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub with_object: Option<bool>,
}

impl MsgCenterPeekBoxReq {
    pub fn new(
        mailbox: MailboxAddress,
        box_kind: MailboxKind,
        state_filter: Option<Vec<RecipientState>>,
        limit: Option<usize>,
        with_object: Option<bool>,
    ) -> Self {
        Self {
            mailbox,
            box_kind,
            state_filter,
            limit,
            with_object,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterPeekBoxReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterListBoxByTimeReq {
    pub mailbox: MailboxAddress,
    pub box_kind: MailboxKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state_filter: Option<Vec<RecipientState>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor_sort_key: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor_record_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub descending: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub with_object: Option<bool>,
}

impl MsgCenterListBoxByTimeReq {
    pub fn new(
        mailbox: MailboxAddress,
        box_kind: MailboxKind,
        state_filter: Option<Vec<RecipientState>>,
        limit: Option<usize>,
        cursor_sort_key: Option<u64>,
        cursor_record_id: Option<String>,
        descending: Option<bool>,
        with_object: Option<bool>,
    ) -> Self {
        Self {
            mailbox,
            box_kind,
            state_filter,
            limit,
            cursor_sort_key,
            cursor_record_id,
            descending,
            with_object,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterListBoxByTimeReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterListSessionsReq {
    pub owner: DID,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
    /// Cursor value of the selected `order_by` key (`updated_at_ms` or
    /// `last_activity_ms` of the last item of the previous page).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor_updated_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor_session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub with_object: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifecycle: Option<SessionListLifecycleFilter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order_by: Option<SessionListOrder>,
}

impl MsgCenterListSessionsReq {
    pub fn new(
        owner: DID,
        limit: Option<usize>,
        cursor_updated_at_ms: Option<u64>,
        cursor_session_id: Option<String>,
        with_object: Option<bool>,
    ) -> Self {
        Self {
            owner,
            limit,
            cursor_updated_at_ms,
            cursor_session_id,
            with_object,
            lifecycle: None,
            order_by: None,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterListSessionsReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterListSessionReq {
    pub owner: DID,
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor_sort_key: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor_record_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub descending: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub with_object: Option<bool>,
}

impl MsgCenterListSessionReq {
    pub fn new(
        owner: DID,
        session_id: String,
        limit: Option<usize>,
        cursor_sort_key: Option<u64>,
        cursor_record_id: Option<String>,
        descending: Option<bool>,
        with_object: Option<bool>,
    ) -> Self {
        Self {
            owner,
            session_id,
            limit,
            cursor_sort_key,
            cursor_record_id,
            descending,
            with_object,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterListSessionReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterUpdateRecordSessionReq {
    pub record_id: String,
    pub session_id: String,
}

impl MsgCenterUpdateRecordSessionReq {
    pub fn new(record_id: String, session_id: String) -> Self {
        Self {
            record_id,
            session_id,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterUpdateRecordSessionReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterMoveRecordReq {
    pub record_id: String,
    pub mailbox: MailboxAddress,
}

impl MsgCenterMoveRecordReq {
    pub fn new(record_id: String, mailbox: MailboxAddress) -> Self {
        Self { record_id, mailbox }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterMoveRecordReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterUpdateUiSessionStateReq {
    pub session_id: String,
    pub key: String,
    pub value: Value,
    /// When set, the state is stored in the owner-scoped table
    /// `(owner, session_id, key)` and the caller must be that owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<DID>,
}

impl MsgCenterUpdateUiSessionStateReq {
    pub fn new(session_id: String, key: String, value: Value) -> Self {
        Self {
            session_id,
            key,
            value,
            owner: None,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterUpdateUiSessionStateReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterGetUiSessionStateReq {
    pub session_id: String,
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<DID>,
}

impl MsgCenterGetUiSessionStateReq {
    pub fn new(session_id: String, key: String) -> Self {
        Self {
            session_id,
            key,
            owner: None,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterGetUiSessionStateReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterListUiSessionStateReq {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<DID>,
}

impl MsgCenterListUiSessionStateReq {
    pub fn new(session_id: String) -> Self {
        Self {
            session_id,
            owner: None,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterListUiSessionStateReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MsgCenterOpenAppSessionReq {
    pub owner: DID,
    pub app_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_did: Option<DID>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_mode: Option<SessionMemoryMode>,
}

impl MsgCenterOpenAppSessionReq {
    pub fn new(owner: DID, app_id: String, peer_did: DID) -> Self {
        Self {
            owner,
            app_id,
            peer_did: Some(peer_did),
            session_id: None,
            conversation_key: None,
            title: None,
            memory_mode: None,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterOpenAppSessionReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MsgCenterGetAppRequestReq {
    pub owner: DID,
    pub app_id: String,
    pub session_id: String,
    pub request_id: String,
}

impl MsgCenterGetAppRequestReq {
    pub fn new(owner: DID, app_id: String, session_id: String, request_id: String) -> Self {
        Self { owner, app_id, session_id, request_id }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterGetAppRequestReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterSendAppRequestReq {
    #[serde(flatten)]
    pub request: MsgCenterGetAppRequestReq,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<String>,
}

impl MsgCenterSendAppRequestReq {
    pub fn new(request: MsgCenterGetAppRequestReq, text: String, attachments: Vec<String>) -> Self {
        Self { request, text, attachments }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterSendAppRequestReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AppConversationError {
    InvalidParams,
    NotFound,
    Denied,
    Archived,
    Deleted,
    MemoryModeConflict,
    Conflict,
    Unavailable,
    Busy,
    DeliveryFailed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum AppConversationReply<T> {
    Ok(T),
    Error { error: AppConversationError, retryable: bool },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OpenedAppSession {
    pub session: OwnerSessionState,
    pub created: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AppRequestStatus {
    NotFound,
    Accepted,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AppRequestReceipt {
    pub request_id: String,
    pub status: AppRequestStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_id: Option<ObjId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<AppConversationError>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retryable: Option<bool>,
}

/// `msg.create_session`: register an empty owner-local session before its
/// first message. `session_id` may be supplied by the caller for idempotent
/// retries; otherwise the service allocates a random UUID.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterCreateSessionReq {
    pub owner: DID,
    pub peer_did: DID,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// Also make it the owner's default conversation with the peer.
    #[serde(default)]
    pub set_default: bool,
    #[serde(default, skip_serializing_if = "SessionMemoryMode::is_normal")]
    pub memory_mode: SessionMemoryMode,
}

impl MsgCenterCreateSessionReq {
    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterCreateSessionReq")
    }
}

/// `msg.list_conversations`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterListConversationsReq {
    pub owner: DID,
    pub peer_did: DID,
}

impl MsgCenterListConversationsReq {
    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterListConversationsReq")
    }
}

/// `msg.get_default_session`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterGetDefaultSessionReq {
    pub owner: DID,
    pub peer_did: DID,
    /// A native session the owner can write in, also while the default one
    /// is a tunnel conversation (the default stays).
    #[serde(default)]
    pub native: bool,
}

impl MsgCenterGetDefaultSessionReq {
    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterGetDefaultSessionReq")
    }
}

/// `msg.set_default_session`: `to` and `to_session` name one of the owner's
/// conversations with the peer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterSetDefaultSessionReq {
    pub owner: DID,
    pub peer_did: DID,
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_session: Option<String>,
}

impl MsgCenterSetDefaultSessionReq {
    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterSetDefaultSessionReq")
    }
}

/// Owner-scoped session reference used by archive / restore / delete /
/// get_session_state.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterSessionRefReq {
    pub owner: DID,
    pub session_id: String,
}

impl MsgCenterSessionRefReq {
    pub fn new(owner: DID, session_id: String) -> Self {
        Self { owner, session_id }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterSessionRefReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterUpdateRecordStateReq {
    pub record_id: String,
    pub new_state: RecipientState,
}

impl MsgCenterUpdateRecordStateReq {
    pub fn new(record_id: String, new_state: RecipientState) -> Self {
        Self {
            record_id,
            new_state,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterUpdateRecordStateReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterReportDeliveryReq {
    pub delivery_id: String,
    pub result: DeliveryReportResult,
}

impl MsgCenterReportDeliveryReq {
    pub fn new(delivery_id: String, result: DeliveryReportResult) -> Self {
        Self {
            delivery_id,
            result,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterReportDeliveryReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterSetReadStateReq {
    pub group_id: DID,
    pub msg_id: ObjId,
    pub reader_did: DID,
    pub status: ReadReceiptState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<u64>,
}

impl MsgCenterSetReadStateReq {
    pub fn new(
        group_id: DID,
        msg_id: ObjId,
        reader_did: DID,
        status: ReadReceiptState,
        reason: Option<String>,
        at_ms: Option<u64>,
    ) -> Self {
        Self {
            group_id,
            msg_id,
            reader_did,
            status,
            reason,
            at_ms,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterSetReadStateReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterListReadReceiptsReq {
    pub msg_id: ObjId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_id: Option<DID>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reader: Option<DID>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
}

impl MsgCenterListReadReceiptsReq {
    pub fn new(
        msg_id: ObjId,
        group_id: Option<DID>,
        reader: Option<DID>,
        limit: Option<usize>,
        offset: Option<u64>,
    ) -> Self {
        Self {
            msg_id,
            group_id,
            reader,
            limit,
            offset,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterListReadReceiptsReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterGetRecordReq {
    pub record_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub with_object: Option<bool>,
}

impl MsgCenterGetRecordReq {
    pub fn new(record_id: String, with_object: Option<bool>) -> Self {
        Self {
            record_id,
            with_object,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterGetRecordReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterGetMessageReq {
    pub msg_id: ObjId,
}

impl MsgCenterGetMessageReq {
    pub fn new(msg_id: ObjId) -> Self {
        Self { msg_id }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterGetMessageReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterResolveDidReq {
    pub platform: String,
    pub account_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_hint: Option<Value>,
    // None means using system-wide contact-manager view.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_mgr_owner: Option<DID>,
}

impl MsgCenterResolveDidReq {
    pub fn new(
        platform: String,
        account_id: String,
        profile_hint: Option<Value>,
        contact_mgr_owner: Option<DID>,
    ) -> Self {
        Self {
            platform,
            account_id,
            profile_hint,
            contact_mgr_owner,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterResolveDidReq")
    }
}

/// Construct (or look up) the local shadow endpoint DID for a platform account.
/// Deterministic: same `(platform, account_id, account_type, tunnel_instance_id)`
/// always yields the same `did:msgtunnel:*`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterResolveEndpointDidReq {
    pub platform: String,
    pub account_id: String,
    pub account_type: String,
    pub tunnel_instance_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_mgr_owner: Option<DID>,
}

impl MsgCenterResolveEndpointDidReq {
    pub fn new(
        platform: String,
        account_id: String,
        account_type: String,
        tunnel_instance_id: String,
        contact_mgr_owner: Option<DID>,
    ) -> Self {
        Self {
            platform,
            account_id,
            account_type,
            tunnel_instance_id,
            contact_mgr_owner,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterResolveEndpointDidReq")
    }
}

/// UI/contact-view helper: pick the endpoint DID for a canonical contact DID +
/// selector (tunnel_instance_id, then platform). Fails when the selector does
/// not match exactly one binding — no fallback. This is a construction-time
/// aid for explicit user selection; it is never part of the send path
/// (`post_send` only accepts already-determined DIDs).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterResolveTargetReq {
    pub contact_did: DID,
    pub selector: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_mgr_owner: Option<DID>,
}

impl MsgCenterResolveTargetReq {
    pub fn new(contact_did: DID, selector: String, contact_mgr_owner: Option<DID>) -> Self {
        Self {
            contact_did,
            selector,
            contact_mgr_owner,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterResolveTargetReq")
    }
}

/// Reverse lookup: which canonical/contact DID owns this endpoint DID?
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterResolveContactForEndpointReq {
    pub endpoint_did: DID,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_mgr_owner: Option<DID>,
}

impl MsgCenterResolveContactForEndpointReq {
    pub fn new(endpoint_did: DID, contact_mgr_owner: Option<DID>) -> Self {
        Self {
            endpoint_did,
            contact_mgr_owner,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterResolveContactForEndpointReq")
    }
}

/// Resolve a (possibly merged-away/alias) DID to its current canonical DID.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterResolveCanonicalDidReq {
    pub did: DID,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_mgr_owner: Option<DID>,
}

impl MsgCenterResolveCanonicalDidReq {
    pub fn new(did: DID, contact_mgr_owner: Option<DID>) -> Self {
        Self {
            did,
            contact_mgr_owner,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterResolveCanonicalDidReq")
    }
}

/// List all alias DIDs (merged-away sources) that now resolve to a canonical DID.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterListAliasDidsReq {
    pub canonical_did: DID,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_mgr_owner: Option<DID>,
}

impl MsgCenterListAliasDidsReq {
    pub fn new(canonical_did: DID, contact_mgr_owner: Option<DID>) -> Self {
        Self {
            canonical_did,
            contact_mgr_owner,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterListAliasDidsReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterGetPreferredBindingReq {
    pub did: DID,
    // None means using system-wide contact-manager view.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_mgr_owner: Option<DID>,
}

impl MsgCenterGetPreferredBindingReq {
    pub fn new(did: DID, contact_mgr_owner: Option<DID>) -> Self {
        Self {
            did,
            contact_mgr_owner,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterGetPreferredBindingReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterCheckAccessPermissionReq {
    pub did: DID,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_id: Option<String>,
    // None means using system-wide contact-manager view.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_mgr_owner: Option<DID>,
}

impl MsgCenterCheckAccessPermissionReq {
    pub fn new(did: DID, context_id: Option<String>, contact_mgr_owner: Option<DID>) -> Self {
        Self {
            did,
            context_id,
            contact_mgr_owner,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterCheckAccessPermissionReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterGrantTemporaryAccessReq {
    pub dids: Vec<DID>,
    pub context_id: String,
    pub duration_secs: u64,
    // None means using system-wide contact-manager view.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_mgr_owner: Option<DID>,
}

impl MsgCenterGrantTemporaryAccessReq {
    pub fn new(
        dids: Vec<DID>,
        context_id: String,
        duration_secs: u64,
        contact_mgr_owner: Option<DID>,
    ) -> Self {
        Self {
            dids,
            context_id,
            duration_secs,
            contact_mgr_owner,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterGrantTemporaryAccessReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterBlockContactReq {
    pub did: DID,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    // None means using system-wide contact-manager view.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_mgr_owner: Option<DID>,
}

impl MsgCenterBlockContactReq {
    pub fn new(did: DID, reason: Option<String>, contact_mgr_owner: Option<DID>) -> Self {
        Self {
            did,
            reason,
            contact_mgr_owner,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterBlockContactReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterImportContactsReq {
    pub contacts: Vec<ImportContactEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upgrade_to_friend: Option<bool>,
    // None means using system-wide contact-manager view.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_mgr_owner: Option<DID>,
}

impl MsgCenterImportContactsReq {
    pub fn new(
        contacts: Vec<ImportContactEntry>,
        upgrade_to_friend: Option<bool>,
        contact_mgr_owner: Option<DID>,
    ) -> Self {
        Self {
            contacts,
            upgrade_to_friend,
            contact_mgr_owner,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterImportContactsReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterMergeContactsReq {
    pub target_did: DID,
    pub source_did: DID,
    // None means using system-wide contact-manager view.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_mgr_owner: Option<DID>,
}

impl MsgCenterMergeContactsReq {
    pub fn new(target_did: DID, source_did: DID, contact_mgr_owner: Option<DID>) -> Self {
        Self {
            target_did,
            source_did,
            contact_mgr_owner,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterMergeContactsReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterUpdateContactReq {
    pub did: DID,
    pub patch: ContactPatch,
    // None means using system-wide contact-manager view.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_mgr_owner: Option<DID>,
}

impl MsgCenterUpdateContactReq {
    pub fn new(did: DID, patch: ContactPatch, contact_mgr_owner: Option<DID>) -> Self {
        Self {
            did,
            patch,
            contact_mgr_owner,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterUpdateContactReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterGetContactReq {
    pub did: DID,
    // None means using system-wide contact-manager view.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_mgr_owner: Option<DID>,
}

impl MsgCenterGetContactReq {
    pub fn new(did: DID, contact_mgr_owner: Option<DID>) -> Self {
        Self {
            did,
            contact_mgr_owner,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterGetContactReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterListContactsReq {
    pub query: ContactQuery,
    // None means using system-wide contact-manager view.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_mgr_owner: Option<DID>,
}

impl MsgCenterListContactsReq {
    pub fn new(query: ContactQuery, contact_mgr_owner: Option<DID>) -> Self {
        Self {
            query,
            contact_mgr_owner,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterListContactsReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterGetGroupSubscribersReq {
    pub group_id: DID,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
    // None means using system-wide contact-manager view.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_mgr_owner: Option<DID>,
}

impl MsgCenterGetGroupSubscribersReq {
    pub fn new(
        group_id: DID,
        limit: Option<usize>,
        offset: Option<u64>,
        contact_mgr_owner: Option<DID>,
    ) -> Self {
        Self {
            group_id,
            limit,
            offset,
            contact_mgr_owner,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterGetGroupSubscribersReq")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCenterSetGroupSubscribersReq {
    pub group_id: DID,
    pub subscribers: Vec<DID>,
    // None means using system-wide contact-manager view.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_mgr_owner: Option<DID>,
}

impl MsgCenterSetGroupSubscribersReq {
    pub fn new(group_id: DID, subscribers: Vec<DID>, contact_mgr_owner: Option<DID>) -> Self {
        Self {
            group_id,
            subscribers,
            contact_mgr_owner,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        parse_from_json(value, "MsgCenterSetGroupSubscribersReq")
    }
}

pub enum MsgCenterClient {
    InProcess(Box<dyn MsgCenterHandler>),
    KRPC(Box<kRPC>),
}

impl MsgCenterClient {
    pub fn new(krpc_client: kRPC) -> Self {
        Self::new_krpc(Box::new(krpc_client))
    }

    pub fn new_in_process(handler: Box<dyn MsgCenterHandler>) -> Self {
        Self::InProcess(handler)
    }

    pub fn new_krpc(krpc_client: Box<kRPC>) -> Self {
        Self::KRPC(krpc_client)
    }

    pub async fn set_context(&self, context: RPCContext) {
        match self {
            Self::InProcess(_) => {}
            Self::KRPC(client) => {
                client.set_context(context).await;
            }
        }
    }

    pub async fn dispatch(
        &self,
        msg: MsgObject,
        ingress_ctx: Option<IngressContext>,
        idempotency_key: Option<String>,
    ) -> std::result::Result<DispatchResult, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_dispatch(msg, ingress_ctx, idempotency_key, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterDispatchReq::new(msg, ingress_ctx, idempotency_key);
                let req_json = serialize_to_json(&req, "MsgCenterDispatchReq")?;
                let result = client.call(METHOD_MSG_DISPATCH, req_json).await?;
                parse_rpc_response(result, "DispatchResult")
            }
        }
    }

    pub async fn post_send(
        &self,
        msg: MsgObject,
        idempotency_key: Option<String>,
    ) -> std::result::Result<PostSendResult, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler.handle_post_send(msg, idempotency_key, ctx).await
            }
            Self::KRPC(client) => {
                let req = MsgCenterPostSendReq::new(msg, idempotency_key);
                let req_json = serialize_to_json(&req, "MsgCenterPostSendReq")?;
                let result = client.call(METHOD_MSG_POST_SEND, req_json).await?;
                parse_rpc_response(result, "PostSendResult")
            }
        }
    }

    pub async fn get_edit_capability(
        &self,
        msg: MsgObject,
    ) -> std::result::Result<MsgEditCapability, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler.handle_get_edit_capability(msg, ctx).await
            }
            Self::KRPC(client) => {
                let req = MsgCenterGetEditCapabilityReq::new(msg);
                let req_json = serialize_to_json(&req, "MsgCenterGetEditCapabilityReq")?;
                let result = client
                    .call(METHOD_MSG_GET_EDIT_CAPABILITY, req_json)
                    .await?;
                parse_rpc_response(result, "MsgEditCapability")
            }
        }
    }

    pub async fn list_mailboxes(
        &self,
        owner: DID,
        box_kind: MailboxKind,
    ) -> std::result::Result<Vec<MailboxAddress>, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                handler
                    .handle_list_mailboxes(owner, box_kind, RPCContext::default())
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterListMailboxesReq::new(owner, box_kind);
                let value = client
                    .call(
                        METHOD_MSG_LIST_MAILBOXES,
                        serialize_to_json(&req, "MsgCenterListMailboxesReq")?,
                    )
                    .await?;
                parse_rpc_response(value, "Vec<MailboxAddress>")
            }
        }
    }

    pub async fn get_next(
        &self,
        mailbox: MailboxAddress,
        box_kind: MailboxKind,
        state_filter: Option<Vec<RecipientState>>,
        lock_on_take: Option<bool>,
        with_object: Option<bool>,
    ) -> std::result::Result<Option<MailboxRecordWithObject>, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_get_next(
                        mailbox,
                        box_kind,
                        state_filter,
                        lock_on_take,
                        with_object,
                        ctx,
                    )
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterGetNextReq::new(
                    mailbox,
                    box_kind,
                    state_filter,
                    lock_on_take,
                    with_object,
                );
                let req_json = serialize_to_json(&req, "MsgCenterGetNextReq")?;
                let result = client.call(METHOD_MSG_GET_NEXT, req_json).await?;
                parse_optional_rpc_response(result, "MailboxRecordWithObject")
            }
        }
    }

    /// Executor-only: take the next due delivery task from `transport_did`'s
    /// DELIVERY_QUEUE. `lock_on_take` (default true) CAS-moves WAIT → SENDING.
    pub async fn get_next_delivery(
        &self,
        transport_did: DID,
        lock_on_take: Option<bool>,
        with_object: Option<bool>,
    ) -> std::result::Result<Option<DeliveryRecordWithObject>, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_get_next_delivery(transport_did, lock_on_take, with_object, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req =
                    MsgCenterGetNextDeliveryReq::new(transport_did, lock_on_take, with_object);
                let req_json = serialize_to_json(&req, "MsgCenterGetNextDeliveryReq")?;
                let result = client.call(METHOD_MSG_GET_NEXT_DELIVERY, req_json).await?;
                parse_optional_rpc_response(result, "DeliveryRecordWithObject")
            }
        }
    }

    pub async fn peek_box(
        &self,
        mailbox: MailboxAddress,
        box_kind: MailboxKind,
        state_filter: Option<Vec<RecipientState>>,
        limit: Option<usize>,
        with_object: Option<bool>,
    ) -> std::result::Result<Vec<MailboxRecordWithObject>, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_peek_box(mailbox, box_kind, state_filter, limit, with_object, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req =
                    MsgCenterPeekBoxReq::new(mailbox, box_kind, state_filter, limit, with_object);
                let req_json = serialize_to_json(&req, "MsgCenterPeekBoxReq")?;
                let result = client.call(METHOD_MSG_PEEK_BOX, req_json).await?;
                parse_rpc_response(result, "Vec<MailboxRecordWithObject>")
            }
        }
    }

    pub async fn list_box_by_time(
        &self,
        mailbox: MailboxAddress,
        box_kind: MailboxKind,
        state_filter: Option<Vec<RecipientState>>,
        limit: Option<usize>,
        cursor_sort_key: Option<u64>,
        cursor_record_id: Option<String>,
        descending: Option<bool>,
        with_object: Option<bool>,
    ) -> std::result::Result<MailboxRecordPage, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_list_box_by_time(
                        mailbox,
                        box_kind,
                        state_filter,
                        limit,
                        cursor_sort_key,
                        cursor_record_id,
                        descending,
                        with_object,
                        ctx,
                    )
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterListBoxByTimeReq::new(
                    mailbox,
                    box_kind,
                    state_filter,
                    limit,
                    cursor_sort_key,
                    cursor_record_id,
                    descending,
                    with_object,
                );
                let req_json = serialize_to_json(&req, "MsgCenterListBoxByTimeReq")?;
                let result = client.call(METHOD_MSG_LIST_BOX_BY_TIME, req_json).await?;
                parse_rpc_response(result, "MailboxRecordPage")
            }
        }
    }

    /// Session projection: list the owner's sessions ordered by last activity.
    pub async fn list_sessions(
        &self,
        owner: DID,
        limit: Option<usize>,
        cursor_updated_at_ms: Option<u64>,
        cursor_session_id: Option<String>,
        with_object: Option<bool>,
    ) -> std::result::Result<SessionSummaryPage, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_list_sessions(
                        owner,
                        limit,
                        cursor_updated_at_ms,
                        cursor_session_id,
                        with_object,
                        None,
                        None,
                        ctx,
                    )
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterListSessionsReq::new(
                    owner,
                    limit,
                    cursor_updated_at_ms,
                    cursor_session_id,
                    with_object,
                );
                let req_json = serialize_to_json(&req, "MsgCenterListSessionsReq")?;
                let result = client.call(METHOD_MSG_LIST_SESSIONS, req_json).await?;
                parse_rpc_response(result, "SessionSummaryPage")
            }
        }
    }

    /// `list_sessions` with lifecycle filter and ordering (UI session list).
    pub async fn list_sessions_with_options(
        &self,
        req: MsgCenterListSessionsReq,
    ) -> std::result::Result<SessionSummaryPage, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_list_sessions(
                        req.owner,
                        req.limit,
                        req.cursor_updated_at_ms,
                        req.cursor_session_id,
                        req.with_object,
                        req.lifecycle,
                        req.order_by,
                        ctx,
                    )
                    .await
            }
            Self::KRPC(client) => {
                let req_json = serialize_to_json(&req, "MsgCenterListSessionsReq")?;
                let result = client.call(METHOD_MSG_LIST_SESSIONS, req_json).await?;
                parse_rpc_response(result, "SessionSummaryPage")
            }
        }
    }

    pub async fn open_app_session(
        &self,
        req: MsgCenterOpenAppSessionReq,
    ) -> std::result::Result<AppConversationReply<OpenedAppSession>, RPCErrors> {
        match self {
            Self::InProcess(handler) => handler.handle_open_app_session(req, RPCContext::default()).await,
            Self::KRPC(client) => {
                let req_json = serialize_to_json(&req, "MsgCenterOpenAppSessionReq")?;
                let result = client.call(METHOD_MSG_OPEN_APP_SESSION, req_json).await?;
                parse_rpc_response(result, "AppConversationReply<OpenedAppSession>")
            }
        }
    }

    pub async fn send_app_request(
        &self,
        req: MsgCenterSendAppRequestReq,
    ) -> std::result::Result<AppConversationReply<AppRequestReceipt>, RPCErrors> {
        match self {
            Self::InProcess(handler) => handler.handle_send_app_request(req, RPCContext::default()).await,
            Self::KRPC(client) => {
                let req_json = serialize_to_json(&req, "MsgCenterSendAppRequestReq")?;
                let result = client.call(METHOD_MSG_SEND_APP_REQUEST, req_json).await?;
                parse_rpc_response(result, "AppConversationReply<AppRequestReceipt>")
            }
        }
    }

    pub async fn get_app_request(
        &self,
        req: MsgCenterGetAppRequestReq,
    ) -> std::result::Result<AppConversationReply<AppRequestReceipt>, RPCErrors> {
        match self {
            Self::InProcess(handler) => handler.handle_get_app_request(req, RPCContext::default()).await,
            Self::KRPC(client) => {
                let req_json = serialize_to_json(&req, "MsgCenterGetAppRequestReq")?;
                let result = client.call(METHOD_MSG_GET_APP_REQUEST, req_json).await?;
                parse_rpc_response(result, "AppConversationReply<AppRequestReceipt>")
            }
        }
    }

    pub async fn create_session(
        &self,
        req: MsgCenterCreateSessionReq,
    ) -> std::result::Result<OwnerSessionState, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                handler
                    .handle_create_session(req, RPCContext::default())
                    .await
            }
            Self::KRPC(client) => {
                let req_json = serialize_to_json(&req, "MsgCenterCreateSessionReq")?;
                let result = client.call(METHOD_MSG_CREATE_SESSION, req_json).await?;
                parse_rpc_response(result, "OwnerSessionState")
            }
        }
    }

    pub async fn archive_session(
        &self,
        owner: DID,
        session_id: String,
    ) -> std::result::Result<OwnerSessionState, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                handler
                    .handle_archive_session(owner, session_id, RPCContext::default())
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterSessionRefReq::new(owner, session_id);
                let req_json = serialize_to_json(&req, "MsgCenterSessionRefReq")?;
                let result = client.call(METHOD_MSG_ARCHIVE_SESSION, req_json).await?;
                parse_rpc_response(result, "OwnerSessionState")
            }
        }
    }

    pub async fn restore_session(
        &self,
        owner: DID,
        session_id: String,
    ) -> std::result::Result<OwnerSessionState, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                handler
                    .handle_restore_session(owner, session_id, RPCContext::default())
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterSessionRefReq::new(owner, session_id);
                let req_json = serialize_to_json(&req, "MsgCenterSessionRefReq")?;
                let result = client.call(METHOD_MSG_RESTORE_SESSION, req_json).await?;
                parse_rpc_response(result, "OwnerSessionState")
            }
        }
    }

    pub async fn delete_session(
        &self,
        owner: DID,
        session_id: String,
    ) -> std::result::Result<OwnerSessionState, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                handler
                    .handle_delete_session(owner, session_id, RPCContext::default())
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterSessionRefReq::new(owner, session_id);
                let req_json = serialize_to_json(&req, "MsgCenterSessionRefReq")?;
                let result = client.call(METHOD_MSG_DELETE_SESSION, req_json).await?;
                parse_rpc_response(result, "OwnerSessionState")
            }
        }
    }

    pub async fn clear_session(
        &self,
        owner: DID,
        session_id: String,
    ) -> std::result::Result<OwnerSessionState, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                handler
                    .handle_clear_session(owner, session_id, RPCContext::default())
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterSessionRefReq::new(owner, session_id);
                let req_json = serialize_to_json(&req, "MsgCenterSessionRefReq")?;
                let result = client.call(METHOD_MSG_CLEAR_SESSION, req_json).await?;
                parse_rpc_response(result, "OwnerSessionState")
            }
        }
    }

    pub async fn get_session_state(
        &self,
        owner: DID,
        session_id: String,
    ) -> std::result::Result<Option<OwnerSessionState>, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                handler
                    .handle_get_session_state(owner, session_id, RPCContext::default())
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterSessionRefReq::new(owner, session_id);
                let req_json = serialize_to_json(&req, "MsgCenterSessionRefReq")?;
                let result = client.call(METHOD_MSG_GET_SESSION_STATE, req_json).await?;
                parse_rpc_response(result, "Option<OwnerSessionState>")
            }
        }
    }

    pub async fn list_conversations(
        &self,
        req: MsgCenterListConversationsReq,
    ) -> std::result::Result<PeerConversations, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                handler
                    .handle_list_conversations(req, RPCContext::default())
                    .await
            }
            Self::KRPC(client) => {
                let req_json = serialize_to_json(&req, "MsgCenterListConversationsReq")?;
                let result = client.call(METHOD_MSG_LIST_CONVERSATIONS, req_json).await?;
                parse_rpc_response(result, "PeerConversations")
            }
        }
    }

    /// There always is one: without a default the service picks the owner's
    /// earliest chat with the peer, else (or after the default was deleted)
    /// creates one.
    pub async fn get_default_session(
        &self,
        req: MsgCenterGetDefaultSessionReq,
    ) -> std::result::Result<DefaultSession, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                handler
                    .handle_get_default_session(req, RPCContext::default())
                    .await
            }
            Self::KRPC(client) => {
                let req_json = serialize_to_json(&req, "MsgCenterGetDefaultSessionReq")?;
                let result = client.call(METHOD_MSG_GET_DEFAULT_SESSION, req_json).await?;
                parse_rpc_response(result, "DefaultSession")
            }
        }
    }

    pub async fn set_default_session(
        &self,
        req: MsgCenterSetDefaultSessionReq,
    ) -> std::result::Result<DefaultSession, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                handler
                    .handle_set_default_session(req, RPCContext::default())
                    .await
            }
            Self::KRPC(client) => {
                let req_json = serialize_to_json(&req, "MsgCenterSetDefaultSessionReq")?;
                let result = client.call(METHOD_MSG_SET_DEFAULT_SESSION, req_json).await?;
                parse_rpc_response(result, "DefaultSession")
            }
        }
    }

    /// Session projection: one merged timeline (inbound + outbound + aggregated
    /// delivery state) for a single session. The only conversation read a UI
    /// needs.
    pub async fn list_session(
        &self,
        owner: DID,
        session_id: String,
        limit: Option<usize>,
        cursor_sort_key: Option<u64>,
        cursor_record_id: Option<String>,
        descending: Option<bool>,
        with_object: Option<bool>,
    ) -> std::result::Result<SessionMessagePage, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_list_session(
                        owner,
                        session_id,
                        limit,
                        cursor_sort_key,
                        cursor_record_id,
                        descending,
                        with_object,
                        ctx,
                    )
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterListSessionReq::new(
                    owner,
                    session_id,
                    limit,
                    cursor_sort_key,
                    cursor_record_id,
                    descending,
                    with_object,
                );
                let req_json = serialize_to_json(&req, "MsgCenterListSessionReq")?;
                let result = client.call(METHOD_MSG_LIST_SESSION, req_json).await?;
                parse_rpc_response(result, "SessionMessagePage")
            }
        }
    }

    pub async fn update_record_state(
        &self,
        record_id: String,
        new_state: RecipientState,
    ) -> std::result::Result<MailboxRecord, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_update_record_state(record_id, new_state, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterUpdateRecordStateReq::new(record_id, new_state);
                let req_json = serialize_to_json(&req, "MsgCenterUpdateRecordStateReq")?;
                let result = client
                    .call(METHOD_MSG_UPDATE_RECORD_STATE, req_json)
                    .await?;
                parse_rpc_response(result, "MailboxRecord")
            }
        }
    }

    pub async fn update_record_session(
        &self,
        record_id: String,
        session_id: String,
    ) -> std::result::Result<MailboxRecord, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_update_record_session(record_id, session_id, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterUpdateRecordSessionReq::new(record_id, session_id);
                let req_json = serialize_to_json(&req, "MsgCenterUpdateRecordSessionReq")?;
                let result = client
                    .call(METHOD_MSG_UPDATE_RECORD_SESSION, req_json)
                    .await?;
                parse_rpc_response(result, "MailboxRecord")
            }
        }
    }

    pub async fn move_record(
        &self,
        record_id: String,
        mailbox: MailboxAddress,
    ) -> std::result::Result<MailboxRecord, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler.handle_move_record(record_id, mailbox, ctx).await
            }
            Self::KRPC(client) => {
                let req = MsgCenterMoveRecordReq::new(record_id, mailbox);
                let req_json = serialize_to_json(&req, "MsgCenterMoveRecordReq")?;
                let result = client.call(METHOD_MSG_MOVE_RECORD, req_json).await?;
                parse_rpc_response(result, "MailboxRecord")
            }
        }
    }

    pub async fn report_delivery(
        &self,
        delivery_id: String,
        result_payload: DeliveryReportResult,
    ) -> std::result::Result<DeliveryRecord, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_report_delivery(delivery_id, result_payload, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterReportDeliveryReq::new(delivery_id, result_payload);
                let req_json = serialize_to_json(&req, "MsgCenterReportDeliveryReq")?;
                let result = client.call(METHOD_MSG_REPORT_DELIVERY, req_json).await?;
                parse_rpc_response(result, "DeliveryRecord")
            }
        }
    }

    pub async fn set_read_state(
        &self,
        group_id: DID,
        msg_id: ObjId,
        reader_did: DID,
        status: ReadReceiptState,
        reason: Option<String>,
        at_ms: Option<u64>,
    ) -> std::result::Result<MsgReceiptObj, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_set_read_state(group_id, msg_id, reader_did, status, reason, at_ms, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterSetReadStateReq::new(
                    group_id, msg_id, reader_did, status, reason, at_ms,
                );
                let req_json = serialize_to_json(&req, "MsgCenterSetReadStateReq")?;
                let result = client.call(METHOD_MSG_SET_READ_STATE, req_json).await?;
                parse_rpc_response(result, "MsgReceiptObj")
            }
        }
    }

    pub async fn list_read_receipts(
        &self,
        msg_id: ObjId,
        group_id: Option<DID>,
        reader: Option<DID>,
        limit: Option<usize>,
        offset: Option<u64>,
    ) -> std::result::Result<Vec<MsgReceiptObj>, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_list_read_receipts(msg_id, group_id, reader, limit, offset, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req =
                    MsgCenterListReadReceiptsReq::new(msg_id, group_id, reader, limit, offset);
                let req_json = serialize_to_json(&req, "MsgCenterListReadReceiptsReq")?;
                let result = client.call(METHOD_MSG_LIST_READ_RECEIPTS, req_json).await?;
                parse_rpc_response(result, "Vec<MsgReceiptObj>")
            }
        }
    }

    pub async fn get_record(
        &self,
        record_id: String,
        with_object: Option<bool>,
    ) -> std::result::Result<Option<MailboxRecordWithObject>, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler.handle_get_record(record_id, with_object, ctx).await
            }
            Self::KRPC(client) => {
                let req = MsgCenterGetRecordReq::new(record_id, with_object);
                let req_json = serialize_to_json(&req, "MsgCenterGetRecordReq")?;
                let result = client.call(METHOD_MSG_GET_RECORD, req_json).await?;
                parse_optional_rpc_response(result, "MailboxRecordWithObject")
            }
        }
    }

    pub async fn get_message(
        &self,
        msg_id: ObjId,
    ) -> std::result::Result<Option<MsgObject>, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler.handle_get_message(msg_id, ctx).await
            }
            Self::KRPC(client) => {
                let req = MsgCenterGetMessageReq::new(msg_id);
                let req_json = serialize_to_json(&req, "MsgCenterGetMessageReq")?;
                let result = client.call(METHOD_MSG_GET_MESSAGE, req_json).await?;
                parse_optional_rpc_response(result, "MsgObject")
            }
        }
    }

    pub async fn update_ui_session_state(
        &self,
        session_id: String,
        key: String,
        value: Value,
    ) -> std::result::Result<UiSessionStateEntry, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_update_ui_session_state(session_id, key, value, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterUpdateUiSessionStateReq::new(session_id, key, value);
                let req_json = serialize_to_json(&req, "MsgCenterUpdateUiSessionStateReq")?;
                let result = client
                    .call(METHOD_UI_SESSION_UPDATE_STATE, req_json)
                    .await?;
                parse_rpc_response(result, "UiSessionStateEntry")
            }
        }
    }

    /// Owner-scoped variant of `update_ui_session_state`: the entry is stored
    /// as `(owner, session_id, key)` and the caller must be allowed to write
    /// as `owner` (an agent publishes its runtime state under its own DID).
    pub async fn update_owner_ui_session_state(
        &self,
        owner: DID,
        session_id: String,
        key: String,
        value: Value,
    ) -> std::result::Result<UiSessionStateEntry, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_update_owner_ui_session_state(owner, session_id, key, value, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let mut req = MsgCenterUpdateUiSessionStateReq::new(session_id, key, value);
                req.owner = Some(owner);
                let req_json = serialize_to_json(&req, "MsgCenterUpdateUiSessionStateReq")?;
                let result = client
                    .call(METHOD_UI_SESSION_UPDATE_STATE, req_json)
                    .await?;
                parse_rpc_response(result, "UiSessionStateEntry")
            }
        }
    }

    pub async fn get_ui_session_state(
        &self,
        session_id: String,
        key: String,
    ) -> std::result::Result<Option<UiSessionStateEntry>, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_get_ui_session_state(session_id, key, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterGetUiSessionStateReq::new(session_id, key);
                let req_json = serialize_to_json(&req, "MsgCenterGetUiSessionStateReq")?;
                let result = client.call(METHOD_UI_SESSION_GET_STATE, req_json).await?;
                parse_optional_rpc_response(result, "UiSessionStateEntry")
            }
        }
    }

    pub async fn list_ui_session_state(
        &self,
        session_id: String,
    ) -> std::result::Result<Vec<UiSessionStateEntry>, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler.handle_list_ui_session_state(session_id, ctx).await
            }
            Self::KRPC(client) => {
                let req = MsgCenterListUiSessionStateReq::new(session_id);
                let req_json = serialize_to_json(&req, "MsgCenterListUiSessionStateReq")?;
                let result = client.call(METHOD_UI_SESSION_LIST_STATE, req_json).await?;
                parse_rpc_response(result, "Vec<UiSessionStateEntry>")
            }
        }
    }

    pub async fn resolve_did(
        &self,
        platform: String,
        account_id: String,
        profile_hint: Option<Value>,
        contact_mgr_owner: Option<DID>,
    ) -> std::result::Result<DID, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_resolve_did(platform, account_id, profile_hint, contact_mgr_owner, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterResolveDidReq::new(
                    platform,
                    account_id,
                    profile_hint,
                    contact_mgr_owner,
                );
                let req_json = serialize_to_json(&req, "MsgCenterResolveDidReq")?;
                let result = client.call(METHOD_CONTACT_RESOLVE_DID, req_json).await?;
                parse_rpc_response(result, "DID")
            }
        }
    }

    /// Construct/look up the local shadow endpoint DID for a platform account.
    pub async fn resolve_endpoint_did(
        &self,
        platform: String,
        account_id: String,
        account_type: String,
        tunnel_instance_id: String,
        contact_mgr_owner: Option<DID>,
    ) -> std::result::Result<DID, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_resolve_endpoint_did(
                        platform,
                        account_id,
                        account_type,
                        tunnel_instance_id,
                        contact_mgr_owner,
                        ctx,
                    )
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterResolveEndpointDidReq::new(
                    platform,
                    account_id,
                    account_type,
                    tunnel_instance_id,
                    contact_mgr_owner,
                );
                let req_json = serialize_to_json(&req, "MsgCenterResolveEndpointDidReq")?;
                let result = client
                    .call(METHOD_CONTACT_RESOLVE_ENDPOINT_DID, req_json)
                    .await?;
                parse_rpc_response(result, "DID")
            }
        }
    }

    /// Construction-time resolver: canonical contact DID + selector -> endpoint DID.
    pub async fn resolve_target(
        &self,
        contact_did: DID,
        selector: String,
        contact_mgr_owner: Option<DID>,
    ) -> std::result::Result<DID, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_resolve_target(contact_did, selector, contact_mgr_owner, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterResolveTargetReq::new(contact_did, selector, contact_mgr_owner);
                let req_json = serialize_to_json(&req, "MsgCenterResolveTargetReq")?;
                let result = client.call(METHOD_CONTACT_RESOLVE_TARGET, req_json).await?;
                parse_rpc_response(result, "DID")
            }
        }
    }

    /// Reverse lookup: endpoint DID -> owning canonical/contact DID (if any).
    pub async fn resolve_contact_for_endpoint(
        &self,
        endpoint_did: DID,
        contact_mgr_owner: Option<DID>,
    ) -> std::result::Result<Option<DID>, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_resolve_contact_for_endpoint(endpoint_did, contact_mgr_owner, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req =
                    MsgCenterResolveContactForEndpointReq::new(endpoint_did, contact_mgr_owner);
                let req_json = serialize_to_json(&req, "MsgCenterResolveContactForEndpointReq")?;
                let result = client
                    .call(METHOD_CONTACT_RESOLVE_CONTACT_FOR_ENDPOINT, req_json)
                    .await?;
                parse_optional_rpc_response(result, "DID")
            }
        }
    }

    /// Resolve a (possibly merged-away alias) DID to its current canonical DID.
    pub async fn resolve_canonical_did(
        &self,
        did: DID,
        contact_mgr_owner: Option<DID>,
    ) -> std::result::Result<DID, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_resolve_canonical_did(did, contact_mgr_owner, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterResolveCanonicalDidReq::new(did, contact_mgr_owner);
                let req_json = serialize_to_json(&req, "MsgCenterResolveCanonicalDidReq")?;
                let result = client
                    .call(METHOD_CONTACT_RESOLVE_CANONICAL_DID, req_json)
                    .await?;
                parse_rpc_response(result, "DID")
            }
        }
    }

    /// List all alias DIDs (merged-away sources) resolving to a canonical DID.
    pub async fn list_alias_dids(
        &self,
        canonical_did: DID,
        contact_mgr_owner: Option<DID>,
    ) -> std::result::Result<Vec<DID>, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_list_alias_dids(canonical_did, contact_mgr_owner, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterListAliasDidsReq::new(canonical_did, contact_mgr_owner);
                let req_json = serialize_to_json(&req, "MsgCenterListAliasDidsReq")?;
                let result = client
                    .call(METHOD_CONTACT_LIST_ALIAS_DIDS, req_json)
                    .await?;
                parse_rpc_response(result, "Vec<DID>")
            }
        }
    }

    pub async fn get_preferred_binding(
        &self,
        did: DID,
        contact_mgr_owner: Option<DID>,
    ) -> std::result::Result<AccountBinding, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_get_preferred_binding(did, contact_mgr_owner, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterGetPreferredBindingReq::new(did, contact_mgr_owner);
                let req_json = serialize_to_json(&req, "MsgCenterGetPreferredBindingReq")?;
                let result = client
                    .call(METHOD_CONTACT_GET_PREFERRED_BINDING, req_json)
                    .await?;
                parse_rpc_response(result, "AccountBinding")
            }
        }
    }

    pub async fn check_access_permission(
        &self,
        did: DID,
        context_id: Option<String>,
        contact_mgr_owner: Option<DID>,
    ) -> std::result::Result<AccessDecision, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_check_access_permission(did, context_id, contact_mgr_owner, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req =
                    MsgCenterCheckAccessPermissionReq::new(did, context_id, contact_mgr_owner);
                let req_json = serialize_to_json(&req, "MsgCenterCheckAccessPermissionReq")?;
                let result = client
                    .call(METHOD_CONTACT_CHECK_ACCESS_PERMISSION, req_json)
                    .await?;
                parse_rpc_response(result, "AccessDecision")
            }
        }
    }

    pub async fn grant_temporary_access(
        &self,
        dids: Vec<DID>,
        context_id: String,
        duration_secs: u64,
        contact_mgr_owner: Option<DID>,
    ) -> std::result::Result<GrantTemporaryAccessResult, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_grant_temporary_access(
                        dids,
                        context_id,
                        duration_secs,
                        contact_mgr_owner,
                        ctx,
                    )
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterGrantTemporaryAccessReq::new(
                    dids,
                    context_id,
                    duration_secs,
                    contact_mgr_owner,
                );
                let req_json = serialize_to_json(&req, "MsgCenterGrantTemporaryAccessReq")?;
                let result = client
                    .call(METHOD_CONTACT_GRANT_TEMPORARY_ACCESS, req_json)
                    .await?;
                parse_rpc_response(result, "GrantTemporaryAccessResult")
            }
        }
    }

    pub async fn block_contact(
        &self,
        did: DID,
        reason: Option<String>,
        contact_mgr_owner: Option<DID>,
    ) -> std::result::Result<(), RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_block_contact(did, reason, contact_mgr_owner, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterBlockContactReq::new(did, reason, contact_mgr_owner);
                let req_json = serialize_to_json(&req, "MsgCenterBlockContactReq")?;
                client.call(METHOD_CONTACT_BLOCK_CONTACT, req_json).await?;
                Ok(())
            }
        }
    }

    pub async fn import_contacts(
        &self,
        contacts: Vec<ImportContactEntry>,
        upgrade_to_friend: Option<bool>,
        contact_mgr_owner: Option<DID>,
    ) -> std::result::Result<ImportReport, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_import_contacts(contacts, upgrade_to_friend, contact_mgr_owner, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req =
                    MsgCenterImportContactsReq::new(contacts, upgrade_to_friend, contact_mgr_owner);
                let req_json = serialize_to_json(&req, "MsgCenterImportContactsReq")?;
                let result = client
                    .call(METHOD_CONTACT_IMPORT_CONTACTS, req_json)
                    .await?;
                parse_rpc_response(result, "ImportReport")
            }
        }
    }

    pub async fn merge_contacts(
        &self,
        target_did: DID,
        source_did: DID,
        contact_mgr_owner: Option<DID>,
    ) -> std::result::Result<Contact, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_merge_contacts(target_did, source_did, contact_mgr_owner, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterMergeContactsReq::new(target_did, source_did, contact_mgr_owner);
                let req_json = serialize_to_json(&req, "MsgCenterMergeContactsReq")?;
                let result = client.call(METHOD_CONTACT_MERGE_CONTACTS, req_json).await?;
                parse_rpc_response(result, "Contact")
            }
        }
    }

    pub async fn update_contact(
        &self,
        did: DID,
        patch: ContactPatch,
        contact_mgr_owner: Option<DID>,
    ) -> std::result::Result<Contact, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_update_contact(did, patch, contact_mgr_owner, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterUpdateContactReq::new(did, patch, contact_mgr_owner);
                let req_json = serialize_to_json(&req, "MsgCenterUpdateContactReq")?;
                let result = client.call(METHOD_CONTACT_UPDATE_CONTACT, req_json).await?;
                parse_rpc_response(result, "Contact")
            }
        }
    }

    pub async fn get_contact(
        &self,
        did: DID,
        contact_mgr_owner: Option<DID>,
    ) -> std::result::Result<Option<Contact>, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_get_contact(did, contact_mgr_owner, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterGetContactReq::new(did, contact_mgr_owner);
                let req_json = serialize_to_json(&req, "MsgCenterGetContactReq")?;
                let result = client.call(METHOD_CONTACT_GET_CONTACT, req_json).await?;
                parse_optional_rpc_response(result, "Contact")
            }
        }
    }

    pub async fn list_contacts(
        &self,
        query: ContactQuery,
        contact_mgr_owner: Option<DID>,
    ) -> std::result::Result<Vec<Contact>, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_list_contacts(query, contact_mgr_owner, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterListContactsReq::new(query, contact_mgr_owner);
                let req_json = serialize_to_json(&req, "MsgCenterListContactsReq")?;
                let result = client.call(METHOD_CONTACT_LIST_CONTACTS, req_json).await?;
                parse_rpc_response(result, "Vec<Contact>")
            }
        }
    }

    pub async fn get_group_subscribers(
        &self,
        group_id: DID,
        limit: Option<usize>,
        offset: Option<u64>,
        contact_mgr_owner: Option<DID>,
    ) -> std::result::Result<Vec<DID>, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_get_group_subscribers(group_id, limit, offset, contact_mgr_owner, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req = MsgCenterGetGroupSubscribersReq::new(
                    group_id,
                    limit,
                    offset,
                    contact_mgr_owner,
                );
                let req_json = serialize_to_json(&req, "MsgCenterGetGroupSubscribersReq")?;
                let result = client
                    .call(METHOD_CONTACT_GET_GROUP_SUBSCRIBERS, req_json)
                    .await?;
                parse_rpc_response(result, "Vec<DID>")
            }
        }
    }

    pub async fn set_group_subscribers(
        &self,
        group_id: DID,
        subscribers: Vec<DID>,
        contact_mgr_owner: Option<DID>,
    ) -> std::result::Result<SetGroupSubscribersResult, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler
                    .handle_set_group_subscribers(group_id, subscribers, contact_mgr_owner, ctx)
                    .await
            }
            Self::KRPC(client) => {
                let req =
                    MsgCenterSetGroupSubscribersReq::new(group_id, subscribers, contact_mgr_owner);
                let req_json = serialize_to_json(&req, "MsgCenterSetGroupSubscribersReq")?;
                let result = client
                    .call(METHOD_CONTACT_SET_GROUP_SUBSCRIBERS, req_json)
                    .await?;
                parse_rpc_response(result, "SetGroupSubscribersResult")
            }
        }
    }
    async fn contact_ext_call<Req: Serialize, Resp: DeserializeOwned>(
        &self,
        method: &str,
        req: &Req,
        type_name: &str,
    ) -> std::result::Result<Resp, RPCErrors> {
        let params = serialize_to_json(req, type_name)?;
        let result = match self {
            Self::InProcess(handler) => {
                handler
                    .handle_contact_ext(method, params, RPCContext::default())
                    .await?
            }
            Self::KRPC(client) => client.call(method, params).await?,
        };
        parse_rpc_response(result, type_name)
    }

    /// Find people and groups for an input (`msg_contact`, lookup).
    pub async fn contact_lookup(
        &self,
        req: ContactLookupReq,
    ) -> std::result::Result<LookupResult, RPCErrors> {
        self.contact_ext_call(METHOD_CONTACT_LOOKUP, &req, "LookupResult")
            .await
    }

    /// Add / remove tags; the caller may only touch the tags it owns.
    pub async fn contact_update_tags(
        &self,
        req: ContactUpdateTagsReq,
    ) -> std::result::Result<Contact, RPCErrors> {
        self.contact_ext_call(METHOD_CONTACT_UPDATE_TAGS, &req, "Contact")
            .await
    }

    pub async fn contact_remove_contact(
        &self,
        did: DID,
        contact_mgr_owner: Option<DID>,
    ) -> std::result::Result<Value, RPCErrors> {
        let req = ContactDidReq {
            did,
            contact_mgr_owner,
        };
        self.contact_ext_call(METHOD_CONTACT_REMOVE_CONTACT, &req, "Value")
            .await
    }

    pub async fn contact_unblock_contact(
        &self,
        did: DID,
        contact_mgr_owner: Option<DID>,
    ) -> std::result::Result<Contact, RPCErrors> {
        let req = ContactDidReq {
            did,
            contact_mgr_owner,
        };
        self.contact_ext_call(METHOD_CONTACT_UNBLOCK_CONTACT, &req, "Contact")
            .await
    }

    pub async fn contact_send_friend_request(
        &self,
        req: ContactSendFriendRequestReq,
    ) -> std::result::Result<FriendRequestResult, RPCErrors> {
        self.contact_ext_call(
            METHOD_CONTACT_SEND_FRIEND_REQUEST,
            &req,
            "FriendRequestResult",
        )
        .await
    }

    pub async fn contact_respond_friend_request(
        &self,
        req: ContactRespondFriendRequestReq,
    ) -> std::result::Result<FriendRequestResult, RPCErrors> {
        self.contact_ext_call(
            METHOD_CONTACT_RESPOND_FRIEND_REQUEST,
            &req,
            "FriendRequestResult",
        )
        .await
    }

    pub async fn contact_cancel_friend_request(
        &self,
        req: ContactCancelFriendRequestReq,
    ) -> std::result::Result<FriendRequestResult, RPCErrors> {
        self.contact_ext_call(
            METHOD_CONTACT_CANCEL_FRIEND_REQUEST,
            &req,
            "FriendRequestResult",
        )
        .await
    }

    pub async fn contact_remove_friend(
        &self,
        req: ContactRemoveFriendReq,
    ) -> std::result::Result<FriendRequestResult, RPCErrors> {
        self.contact_ext_call(METHOD_CONTACT_REMOVE_FRIEND, &req, "FriendRequestResult")
            .await
    }

    pub async fn contact_list_friend_requests(
        &self,
        req: ContactListFriendRequestsReq,
    ) -> std::result::Result<FriendRequestPage, RPCErrors> {
        self.contact_ext_call(
            METHOD_CONTACT_LIST_FRIEND_REQUESTS,
            &req,
            "FriendRequestPage",
        )
        .await
    }

    /// Service-only (needs `read` on [`CONTACT_MEMBERSHIP_RBAC_RESOURCE`]).
    pub async fn contact_check_membership(
        &self,
        req: ContactCheckMembershipReq,
    ) -> std::result::Result<ContactCheckMembershipResult, RPCErrors> {
        self.contact_ext_call(
            METHOD_CONTACT_CHECK_MEMBERSHIP,
            &req,
            "ContactCheckMembershipResult",
        )
        .await
    }

    async fn notify_call<Req: Serialize, Resp: DeserializeOwned>(
        &self,
        method: &str,
        req: &Req,
        type_name: &str,
    ) -> std::result::Result<Resp, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let params = serialize_to_json(req, type_name)?;
                let result = handler
                    .handle_notify(method, params, RPCContext::default())
                    .await?;
                parse_rpc_response(result, type_name)
            }
            Self::KRPC(client) => {
                let params = serialize_to_json(req, type_name)?;
                let result = client.call(method, params).await?;
                parse_rpc_response(result, type_name)
            }
        }
    }

    /// Notify a zone user (System Notify, see `msg_notify`).
    pub async fn notify_send(
        &self,
        req: NotifySendReq,
    ) -> std::result::Result<NotifyView, RPCErrors> {
        self.notify_call(METHOD_NOTIFY_SEND, &req, "NotifyView")
            .await
    }

    pub async fn notify_get(&self, notify_id: &str) -> std::result::Result<NotifyView, RPCErrors> {
        let req = NotifyGetReq {
            notify_id: notify_id.to_string(),
        };
        self.notify_call(METHOD_NOTIFY_GET, &req, "NotifyView")
            .await
    }

    pub async fn notify_list(
        &self,
        req: NotifyListReq,
    ) -> std::result::Result<NotifyListResult, RPCErrors> {
        self.notify_call(METHOD_NOTIFY_LIST, &req, "NotifyListResult")
            .await
    }

    /// Open notifications and unread messages of the caller's user.
    pub async fn notify_summary(
        &self,
        req: NotifySummaryReq,
    ) -> std::result::Result<NotifySummary, RPCErrors> {
        self.notify_call(METHOD_NOTIFY_SUMMARY, &req, "NotifySummary")
            .await
    }

    /// The Apps that may notify the user or did, with the user's switches.
    pub async fn notify_list_apps(
        &self,
        req: NotifyListAppsReq,
    ) -> std::result::Result<NotifyListAppsResult, RPCErrors> {
        self.notify_call(METHOD_NOTIFY_LIST_APPS, &req, "NotifyListAppsResult")
            .await
    }

    pub async fn notify_set_app(
        &self,
        req: NotifySetAppReq,
    ) -> std::result::Result<NotifyApp, RPCErrors> {
        self.notify_call(METHOD_NOTIFY_SET_APP, &req, "NotifyApp")
            .await
    }

    /// Mark a `notice` read; `on_behalf` names who acknowledges for the user.
    pub async fn notify_ack(
        &self,
        notify_id: &str,
        on_behalf: Option<String>,
    ) -> std::result::Result<NotifyView, RPCErrors> {
        let req = NotifyAckReq {
            notify_id: notify_id.to_string(),
            on_behalf,
        };
        self.notify_call(METHOD_NOTIFY_ACK, &req, "NotifyView")
            .await
    }

    pub async fn notify_dismiss(
        &self,
        notify_id: &str,
    ) -> std::result::Result<NotifyView, RPCErrors> {
        let req = NotifyDismissReq {
            notify_id: notify_id.to_string(),
        };
        self.notify_call(METHOD_NOTIFY_DISMISS, &req, "NotifyView")
            .await
    }

    pub async fn notify_cancel(
        &self,
        notify_id: &str,
        reason: Option<String>,
    ) -> std::result::Result<NotifyView, RPCErrors> {
        let req = NotifyCancelReq {
            notify_id: notify_id.to_string(),
            reason,
        };
        self.notify_call(METHOD_NOTIFY_CANCEL, &req, "NotifyView")
            .await
    }
}

#[async_trait]
pub trait MsgCenterHandler: Send + Sync {
    async fn handle_dispatch(
        &self,
        msg: MsgObject,
        ingress_ctx: Option<IngressContext>,
        idempotency_key: Option<String>,
        ctx: RPCContext,
    ) -> std::result::Result<DispatchResult, RPCErrors>;

    async fn handle_post_send(
        &self,
        msg: MsgObject,
        idempotency_key: Option<String>,
        ctx: RPCContext,
    ) -> std::result::Result<PostSendResult, RPCErrors>;

    /// Answer from the same route planning `post_send` would use for `msg`,
    /// without sending or persisting anything.
    async fn handle_get_edit_capability(
        &self,
        msg: MsgObject,
        ctx: RPCContext,
    ) -> std::result::Result<MsgEditCapability, RPCErrors>;

    async fn handle_list_mailboxes(
        &self,
        owner: DID,
        box_kind: MailboxKind,
        ctx: RPCContext,
    ) -> std::result::Result<Vec<MailboxAddress>, RPCErrors>;

    async fn handle_get_next(
        &self,
        mailbox: MailboxAddress,
        box_kind: MailboxKind,
        state_filter: Option<Vec<RecipientState>>,
        lock_on_take: Option<bool>,
        with_object: Option<bool>,
        ctx: RPCContext,
    ) -> std::result::Result<Option<MailboxRecordWithObject>, RPCErrors>;

    async fn handle_get_next_delivery(
        &self,
        transport_did: DID,
        lock_on_take: Option<bool>,
        with_object: Option<bool>,
        ctx: RPCContext,
    ) -> std::result::Result<Option<DeliveryRecordWithObject>, RPCErrors>;

    async fn handle_peek_box(
        &self,
        mailbox: MailboxAddress,
        box_kind: MailboxKind,
        state_filter: Option<Vec<RecipientState>>,
        limit: Option<usize>,
        with_object: Option<bool>,
        ctx: RPCContext,
    ) -> std::result::Result<Vec<MailboxRecordWithObject>, RPCErrors>;

    async fn handle_list_box_by_time(
        &self,
        mailbox: MailboxAddress,
        box_kind: MailboxKind,
        state_filter: Option<Vec<RecipientState>>,
        limit: Option<usize>,
        cursor_sort_key: Option<u64>,
        cursor_record_id: Option<String>,
        descending: Option<bool>,
        with_object: Option<bool>,
        ctx: RPCContext,
    ) -> std::result::Result<MailboxRecordPage, RPCErrors>;

    async fn handle_list_sessions(
        &self,
        owner: DID,
        limit: Option<usize>,
        cursor_updated_at_ms: Option<u64>,
        cursor_session_id: Option<String>,
        with_object: Option<bool>,
        lifecycle: Option<SessionListLifecycleFilter>,
        order_by: Option<SessionListOrder>,
        ctx: RPCContext,
    ) -> std::result::Result<SessionSummaryPage, RPCErrors>;

    /// Register an empty owner-local session (`Message Center.md` §5.5).
    async fn handle_open_app_session(
        &self,
        _req: MsgCenterOpenAppSessionReq,
        _ctx: RPCContext,
    ) -> std::result::Result<AppConversationReply<OpenedAppSession>, RPCErrors> {
        Err(RPCErrors::UnknownMethod(METHOD_MSG_OPEN_APP_SESSION.to_string()))
    }

    async fn handle_send_app_request(
        &self,
        _req: MsgCenterSendAppRequestReq,
        _ctx: RPCContext,
    ) -> std::result::Result<AppConversationReply<AppRequestReceipt>, RPCErrors> {
        Err(RPCErrors::UnknownMethod(METHOD_MSG_SEND_APP_REQUEST.to_string()))
    }

    async fn handle_get_app_request(
        &self,
        _req: MsgCenterGetAppRequestReq,
        _ctx: RPCContext,
    ) -> std::result::Result<AppConversationReply<AppRequestReceipt>, RPCErrors> {
        Err(RPCErrors::UnknownMethod(METHOD_MSG_GET_APP_REQUEST.to_string()))
    }

    async fn handle_create_session(
        &self,
        _req: MsgCenterCreateSessionReq,
        _ctx: RPCContext,
    ) -> std::result::Result<OwnerSessionState, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            METHOD_MSG_CREATE_SESSION.to_string(),
        ))
    }

    async fn handle_archive_session(
        &self,
        _owner: DID,
        _session_id: String,
        _ctx: RPCContext,
    ) -> std::result::Result<OwnerSessionState, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            METHOD_MSG_ARCHIVE_SESSION.to_string(),
        ))
    }

    async fn handle_restore_session(
        &self,
        _owner: DID,
        _session_id: String,
        _ctx: RPCContext,
    ) -> std::result::Result<OwnerSessionState, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            METHOD_MSG_RESTORE_SESSION.to_string(),
        ))
    }

    async fn handle_delete_session(
        &self,
        _owner: DID,
        _session_id: String,
        _ctx: RPCContext,
    ) -> std::result::Result<OwnerSessionState, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            METHOD_MSG_DELETE_SESSION.to_string(),
        ))
    }

    /// Hide every record the owner's session holds now and keep the session
    /// itself (`Message Center.md` §5.8).
    async fn handle_clear_session(
        &self,
        _owner: DID,
        _session_id: String,
        _ctx: RPCContext,
    ) -> std::result::Result<OwnerSessionState, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            METHOD_MSG_CLEAR_SESSION.to_string(),
        ))
    }

    async fn handle_get_session_state(
        &self,
        _owner: DID,
        _session_id: String,
        _ctx: RPCContext,
    ) -> std::result::Result<Option<OwnerSessionState>, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            METHOD_MSG_GET_SESSION_STATE.to_string(),
        ))
    }

    /// The owner's conversations with a peer and the default one among them.
    async fn handle_list_conversations(
        &self,
        _req: MsgCenterListConversationsReq,
        _ctx: RPCContext,
    ) -> std::result::Result<PeerConversations, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            METHOD_MSG_LIST_CONVERSATIONS.to_string(),
        ))
    }

    async fn handle_get_default_session(
        &self,
        _req: MsgCenterGetDefaultSessionReq,
        _ctx: RPCContext,
    ) -> std::result::Result<DefaultSession, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            METHOD_MSG_GET_DEFAULT_SESSION.to_string(),
        ))
    }

    async fn handle_set_default_session(
        &self,
        _req: MsgCenterSetDefaultSessionReq,
        _ctx: RPCContext,
    ) -> std::result::Result<DefaultSession, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            METHOD_MSG_SET_DEFAULT_SESSION.to_string(),
        ))
    }

    async fn handle_list_session(
        &self,
        owner: DID,
        session_id: String,
        limit: Option<usize>,
        cursor_sort_key: Option<u64>,
        cursor_record_id: Option<String>,
        descending: Option<bool>,
        with_object: Option<bool>,
        ctx: RPCContext,
    ) -> std::result::Result<SessionMessagePage, RPCErrors>;

    async fn handle_update_record_state(
        &self,
        record_id: String,
        new_state: RecipientState,
        ctx: RPCContext,
    ) -> std::result::Result<MailboxRecord, RPCErrors>;

    async fn handle_update_record_session(
        &self,
        record_id: String,
        session_id: String,
        ctx: RPCContext,
    ) -> std::result::Result<MailboxRecord, RPCErrors>;

    async fn handle_move_record(
        &self,
        record_id: String,
        mailbox: MailboxAddress,
        ctx: RPCContext,
    ) -> std::result::Result<MailboxRecord, RPCErrors>;

    async fn handle_report_delivery(
        &self,
        delivery_id: String,
        result_payload: DeliveryReportResult,
        ctx: RPCContext,
    ) -> std::result::Result<DeliveryRecord, RPCErrors>;

    async fn handle_set_read_state(
        &self,
        group_id: DID,
        msg_id: ObjId,
        reader_did: DID,
        status: ReadReceiptState,
        reason: Option<String>,
        at_ms: Option<u64>,
        ctx: RPCContext,
    ) -> std::result::Result<MsgReceiptObj, RPCErrors>;

    async fn handle_list_read_receipts(
        &self,
        msg_id: ObjId,
        group_id: Option<DID>,
        reader: Option<DID>,
        limit: Option<usize>,
        offset: Option<u64>,
        ctx: RPCContext,
    ) -> std::result::Result<Vec<MsgReceiptObj>, RPCErrors>;

    async fn handle_get_record(
        &self,
        record_id: String,
        with_object: Option<bool>,
        ctx: RPCContext,
    ) -> std::result::Result<Option<MailboxRecordWithObject>, RPCErrors>;

    async fn handle_get_message(
        &self,
        msg_id: ObjId,
        ctx: RPCContext,
    ) -> std::result::Result<Option<MsgObject>, RPCErrors>;

    async fn handle_update_ui_session_state(
        &self,
        session_id: String,
        key: String,
        value: Value,
        ctx: RPCContext,
    ) -> std::result::Result<UiSessionStateEntry, RPCErrors>;

    async fn handle_get_ui_session_state(
        &self,
        session_id: String,
        key: String,
        ctx: RPCContext,
    ) -> std::result::Result<Option<UiSessionStateEntry>, RPCErrors>;

    async fn handle_list_ui_session_state(
        &self,
        session_id: String,
        ctx: RPCContext,
    ) -> std::result::Result<Vec<UiSessionStateEntry>, RPCErrors>;

    /// Owner-scoped UI session state `(owner, session_id, key)`; the caller
    /// must be `owner`. Routed from `ui_session.*` when `owner` is present.
    async fn handle_update_owner_ui_session_state(
        &self,
        _owner: DID,
        _session_id: String,
        _key: String,
        _value: Value,
        _ctx: RPCContext,
    ) -> std::result::Result<UiSessionStateEntry, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            METHOD_UI_SESSION_UPDATE_STATE.to_string(),
        ))
    }

    async fn handle_get_owner_ui_session_state(
        &self,
        _owner: DID,
        _session_id: String,
        _key: String,
        _ctx: RPCContext,
    ) -> std::result::Result<Option<UiSessionStateEntry>, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            METHOD_UI_SESSION_GET_STATE.to_string(),
        ))
    }

    async fn handle_list_owner_ui_session_state(
        &self,
        _owner: DID,
        _session_id: String,
        _ctx: RPCContext,
    ) -> std::result::Result<Vec<UiSessionStateEntry>, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            METHOD_UI_SESSION_LIST_STATE.to_string(),
        ))
    }

    /// In-process only: tunnels read a delivery record to find the external
    /// message id of an already delivered message.
    async fn handle_get_delivery(
        &self,
        _delivery_id: String,
        _ctx: RPCContext,
    ) -> std::result::Result<Option<DeliveryRecord>, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            "msg_center.get_delivery".to_string(),
        ))
    }

    async fn handle_get_tunnel_cursor(
        &self,
        _tunnel_key: String,
        _cursor_key: String,
        _ctx: RPCContext,
    ) -> std::result::Result<Option<Value>, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            "msg_center.get_tunnel_cursor".to_string(),
        ))
    }

    async fn handle_update_tunnel_cursor(
        &self,
        _tunnel_key: String,
        _cursor_key: String,
        _value: Value,
        _ctx: RPCContext,
    ) -> std::result::Result<(), RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            "msg_center.update_tunnel_cursor".to_string(),
        ))
    }

    async fn handle_resolve_did(
        &self,
        platform: String,
        account_id: String,
        profile_hint: Option<Value>,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<DID, RPCErrors>;

    async fn handle_resolve_endpoint_did(
        &self,
        _platform: String,
        _account_id: String,
        _account_type: String,
        _tunnel_instance_id: String,
        _contact_mgr_owner: Option<DID>,
        _ctx: RPCContext,
    ) -> std::result::Result<DID, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            "contact.resolve_endpoint_did".to_string(),
        ))
    }

    async fn handle_resolve_target(
        &self,
        _contact_did: DID,
        _selector: String,
        _contact_mgr_owner: Option<DID>,
        _ctx: RPCContext,
    ) -> std::result::Result<DID, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            "contact.resolve_target".to_string(),
        ))
    }

    async fn handle_resolve_contact_for_endpoint(
        &self,
        _endpoint_did: DID,
        _contact_mgr_owner: Option<DID>,
        _ctx: RPCContext,
    ) -> std::result::Result<Option<DID>, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            "contact.resolve_contact_for_endpoint".to_string(),
        ))
    }

    async fn handle_resolve_canonical_did(
        &self,
        _did: DID,
        _contact_mgr_owner: Option<DID>,
        _ctx: RPCContext,
    ) -> std::result::Result<DID, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            "contact.resolve_canonical_did".to_string(),
        ))
    }

    async fn handle_list_alias_dids(
        &self,
        _canonical_did: DID,
        _contact_mgr_owner: Option<DID>,
        _ctx: RPCContext,
    ) -> std::result::Result<Vec<DID>, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            "contact.list_alias_dids".to_string(),
        ))
    }

    async fn handle_get_preferred_binding(
        &self,
        did: DID,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<AccountBinding, RPCErrors>;

    async fn handle_check_access_permission(
        &self,
        did: DID,
        context_id: Option<String>,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<AccessDecision, RPCErrors>;

    async fn handle_grant_temporary_access(
        &self,
        dids: Vec<DID>,
        context_id: String,
        duration_secs: u64,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<GrantTemporaryAccessResult, RPCErrors>;

    async fn handle_block_contact(
        &self,
        did: DID,
        reason: Option<String>,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<(), RPCErrors>;

    async fn handle_import_contacts(
        &self,
        contacts: Vec<ImportContactEntry>,
        upgrade_to_friend: Option<bool>,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<ImportReport, RPCErrors>;

    async fn handle_merge_contacts(
        &self,
        target_did: DID,
        source_did: DID,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<Contact, RPCErrors>;

    async fn handle_update_contact(
        &self,
        did: DID,
        patch: ContactPatch,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<Contact, RPCErrors>;

    async fn handle_get_contact(
        &self,
        did: DID,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<Option<Contact>, RPCErrors>;

    async fn handle_list_contacts(
        &self,
        query: ContactQuery,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<Vec<Contact>, RPCErrors>;

    async fn handle_get_group_subscribers(
        &self,
        group_id: DID,
        limit: Option<usize>,
        offset: Option<u64>,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<Vec<DID>, RPCErrors>;

    async fn handle_set_group_subscribers(
        &self,
        group_id: DID,
        subscribers: Vec<DID>,
        contact_mgr_owner: Option<DID>,
        ctx: RPCContext,
    ) -> std::result::Result<SetGroupSubscribersResult, RPCErrors>;

    /// Relationship methods of the Contact Mgr (`msg_contact`): lookup, tags,
    /// removal and friend requests. `params` is the request of `method`.
    async fn handle_contact_ext(
        &self,
        method: &str,
        params: Value,
        ctx: RPCContext,
    ) -> std::result::Result<Value, RPCErrors> {
        let _ = (params, ctx);
        Err(RPCErrors::UnknownMethod(method.to_string()))
    }

    /// `notify.*` (System Notify). `params` is the request of `method`;
    /// the result is the response JSON.
    async fn handle_notify(
        &self,
        method: &str,
        params: Value,
        ctx: RPCContext,
    ) -> std::result::Result<Value, RPCErrors> {
        let _ = (params, ctx);
        Err(RPCErrors::UnknownMethod(method.to_string()))
    }
}

pub struct MsgCenterServerHandler<T: MsgCenterHandler>(pub T);

impl<T: MsgCenterHandler> MsgCenterServerHandler<T> {
    pub fn new(handler: T) -> Self {
        Self(handler)
    }
}

#[async_trait]
impl<T: MsgCenterHandler> RPCHandler for MsgCenterServerHandler<T> {
    async fn handle_rpc_call(
        &self,
        req: RPCRequest,
        ip_from: IpAddr,
    ) -> std::result::Result<RPCResponse, RPCErrors> {
        let seq = req.seq;
        let trace_id = req.trace_id.clone();
        let ctx = RPCContext::from_request(&req, ip_from);

        let result = match req.method.as_str() {
            METHOD_MSG_DISPATCH => {
                let dispatch_req = MsgCenterDispatchReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_dispatch(
                        dispatch_req.msg,
                        dispatch_req.ingress_ctx,
                        dispatch_req.idempotency_key,
                        ctx,
                    )
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_POST_SEND => {
                let post_send_req = MsgCenterPostSendReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_post_send(post_send_req.msg, post_send_req.idempotency_key, ctx)
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_GET_EDIT_CAPABILITY => {
                let capability_req = MsgCenterGetEditCapabilityReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_get_edit_capability(capability_req.msg, ctx)
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_LIST_MAILBOXES => {
                let list_req = MsgCenterListMailboxesReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_list_mailboxes(list_req.owner, list_req.box_kind, ctx)
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_GET_NEXT => {
                let next_req = MsgCenterGetNextReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_get_next(
                        next_req.mailbox,
                        next_req.box_kind,
                        next_req.state_filter,
                        next_req.lock_on_take,
                        next_req.with_object,
                        ctx,
                    )
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_GET_NEXT_DELIVERY => {
                let next_req = MsgCenterGetNextDeliveryReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_get_next_delivery(
                        next_req.transport_did,
                        next_req.lock_on_take,
                        next_req.with_object,
                        ctx,
                    )
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_PEEK_BOX => {
                let peek_req = MsgCenterPeekBoxReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_peek_box(
                        peek_req.mailbox,
                        peek_req.box_kind,
                        peek_req.state_filter,
                        peek_req.limit,
                        peek_req.with_object,
                        ctx,
                    )
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_LIST_BOX_BY_TIME => {
                let list_req = MsgCenterListBoxByTimeReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_list_box_by_time(
                        list_req.mailbox,
                        list_req.box_kind,
                        list_req.state_filter,
                        list_req.limit,
                        list_req.cursor_sort_key,
                        list_req.cursor_record_id,
                        list_req.descending,
                        list_req.with_object,
                        ctx,
                    )
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_LIST_SESSIONS => {
                let list_req = MsgCenterListSessionsReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_list_sessions(
                        list_req.owner,
                        list_req.limit,
                        list_req.cursor_updated_at_ms,
                        list_req.cursor_session_id,
                        list_req.with_object,
                        list_req.lifecycle,
                        list_req.order_by,
                        ctx,
                    )
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_OPEN_APP_SESSION => {
                let input = MsgCenterOpenAppSessionReq::from_json(req.params)?;
                let result = self.0.handle_open_app_session(input, ctx).await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_SEND_APP_REQUEST => {
                let input = MsgCenterSendAppRequestReq::from_json(req.params)?;
                let result = self.0.handle_send_app_request(input, ctx).await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_GET_APP_REQUEST => {
                let input = MsgCenterGetAppRequestReq::from_json(req.params)?;
                let result = self.0.handle_get_app_request(input, ctx).await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_CREATE_SESSION => {
                let create_req = MsgCenterCreateSessionReq::from_json(req.params)?;
                let result = self.0.handle_create_session(create_req, ctx).await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_ARCHIVE_SESSION => {
                let ref_req = MsgCenterSessionRefReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_archive_session(ref_req.owner, ref_req.session_id, ctx)
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_RESTORE_SESSION => {
                let ref_req = MsgCenterSessionRefReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_restore_session(ref_req.owner, ref_req.session_id, ctx)
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_DELETE_SESSION => {
                let ref_req = MsgCenterSessionRefReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_delete_session(ref_req.owner, ref_req.session_id, ctx)
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_CLEAR_SESSION => {
                let ref_req = MsgCenterSessionRefReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_clear_session(ref_req.owner, ref_req.session_id, ctx)
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_GET_SESSION_STATE => {
                let ref_req = MsgCenterSessionRefReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_get_session_state(ref_req.owner, ref_req.session_id, ctx)
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_LIST_CONVERSATIONS => {
                let list_req = MsgCenterListConversationsReq::from_json(req.params)?;
                let result = self.0.handle_list_conversations(list_req, ctx).await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_GET_DEFAULT_SESSION => {
                let get_req = MsgCenterGetDefaultSessionReq::from_json(req.params)?;
                let result = self.0.handle_get_default_session(get_req, ctx).await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_SET_DEFAULT_SESSION => {
                let set_req = MsgCenterSetDefaultSessionReq::from_json(req.params)?;
                let result = self.0.handle_set_default_session(set_req, ctx).await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_LIST_SESSION => {
                let list_req = MsgCenterListSessionReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_list_session(
                        list_req.owner,
                        list_req.session_id,
                        list_req.limit,
                        list_req.cursor_sort_key,
                        list_req.cursor_record_id,
                        list_req.descending,
                        list_req.with_object,
                        ctx,
                    )
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_UPDATE_RECORD_SESSION => {
                let update_req = MsgCenterUpdateRecordSessionReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_update_record_session(update_req.record_id, update_req.session_id, ctx)
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_MOVE_RECORD => {
                let update_req = MsgCenterMoveRecordReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_move_record(update_req.record_id, update_req.mailbox, ctx)
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_UPDATE_RECORD_STATE => {
                let update_req = MsgCenterUpdateRecordStateReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_update_record_state(update_req.record_id, update_req.new_state, ctx)
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_REPORT_DELIVERY => {
                let report_req = MsgCenterReportDeliveryReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_report_delivery(report_req.delivery_id, report_req.result, ctx)
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_SET_READ_STATE => {
                let read_req = MsgCenterSetReadStateReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_set_read_state(
                        read_req.group_id,
                        read_req.msg_id,
                        read_req.reader_did,
                        read_req.status,
                        read_req.reason,
                        read_req.at_ms,
                        ctx,
                    )
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_LIST_READ_RECEIPTS => {
                let list_req = MsgCenterListReadReceiptsReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_list_read_receipts(
                        list_req.msg_id,
                        list_req.group_id,
                        list_req.reader,
                        list_req.limit,
                        list_req.offset,
                        ctx,
                    )
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_GET_RECORD => {
                let get_req = MsgCenterGetRecordReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_get_record(get_req.record_id, get_req.with_object, ctx)
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_MSG_GET_MESSAGE => {
                let get_req = MsgCenterGetMessageReq::from_json(req.params)?;
                let result = self.0.handle_get_message(get_req.msg_id, ctx).await?;
                RPCResult::Success(json!(result))
            }
            METHOD_UI_SESSION_UPDATE_STATE => {
                let update_req = MsgCenterUpdateUiSessionStateReq::from_json(req.params)?;
                let result = match update_req.owner {
                    Some(owner) => {
                        self.0
                            .handle_update_owner_ui_session_state(
                                owner,
                                update_req.session_id,
                                update_req.key,
                                update_req.value,
                                ctx,
                            )
                            .await?
                    }
                    None => {
                        self.0
                            .handle_update_ui_session_state(
                                update_req.session_id,
                                update_req.key,
                                update_req.value,
                                ctx,
                            )
                            .await?
                    }
                };
                RPCResult::Success(json!(result))
            }
            METHOD_UI_SESSION_GET_STATE => {
                let get_req = MsgCenterGetUiSessionStateReq::from_json(req.params)?;
                let result = match get_req.owner {
                    Some(owner) => {
                        self.0
                            .handle_get_owner_ui_session_state(
                                owner,
                                get_req.session_id,
                                get_req.key,
                                ctx,
                            )
                            .await?
                    }
                    None => {
                        self.0
                            .handle_get_ui_session_state(get_req.session_id, get_req.key, ctx)
                            .await?
                    }
                };
                RPCResult::Success(json!(result))
            }
            METHOD_UI_SESSION_LIST_STATE => {
                let list_req = MsgCenterListUiSessionStateReq::from_json(req.params)?;
                let result = match list_req.owner {
                    Some(owner) => {
                        self.0
                            .handle_list_owner_ui_session_state(owner, list_req.session_id, ctx)
                            .await?
                    }
                    None => {
                        self.0
                            .handle_list_ui_session_state(list_req.session_id, ctx)
                            .await?
                    }
                };
                RPCResult::Success(json!(result))
            }
            METHOD_CONTACT_RESOLVE_DID => {
                let resolve_req = MsgCenterResolveDidReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_resolve_did(
                        resolve_req.platform,
                        resolve_req.account_id,
                        resolve_req.profile_hint,
                        resolve_req.contact_mgr_owner,
                        ctx,
                    )
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_CONTACT_RESOLVE_ENDPOINT_DID => {
                let endpoint_req = MsgCenterResolveEndpointDidReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_resolve_endpoint_did(
                        endpoint_req.platform,
                        endpoint_req.account_id,
                        endpoint_req.account_type,
                        endpoint_req.tunnel_instance_id,
                        endpoint_req.contact_mgr_owner,
                        ctx,
                    )
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_CONTACT_RESOLVE_TARGET => {
                let target_req = MsgCenterResolveTargetReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_resolve_target(
                        target_req.contact_did,
                        target_req.selector,
                        target_req.contact_mgr_owner,
                        ctx,
                    )
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_CONTACT_RESOLVE_CONTACT_FOR_ENDPOINT => {
                let endpoint_req = MsgCenterResolveContactForEndpointReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_resolve_contact_for_endpoint(
                        endpoint_req.endpoint_did,
                        endpoint_req.contact_mgr_owner,
                        ctx,
                    )
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_CONTACT_RESOLVE_CANONICAL_DID => {
                let canonical_req = MsgCenterResolveCanonicalDidReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_resolve_canonical_did(
                        canonical_req.did,
                        canonical_req.contact_mgr_owner,
                        ctx,
                    )
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_CONTACT_LIST_ALIAS_DIDS => {
                let alias_req = MsgCenterListAliasDidsReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_list_alias_dids(
                        alias_req.canonical_did,
                        alias_req.contact_mgr_owner,
                        ctx,
                    )
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_CONTACT_GET_PREFERRED_BINDING => {
                let binding_req = MsgCenterGetPreferredBindingReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_get_preferred_binding(
                        binding_req.did,
                        binding_req.contact_mgr_owner,
                        ctx,
                    )
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_CONTACT_CHECK_ACCESS_PERMISSION => {
                let access_req = MsgCenterCheckAccessPermissionReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_check_access_permission(
                        access_req.did,
                        access_req.context_id,
                        access_req.contact_mgr_owner,
                        ctx,
                    )
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_CONTACT_GRANT_TEMPORARY_ACCESS => {
                let grant_req = MsgCenterGrantTemporaryAccessReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_grant_temporary_access(
                        grant_req.dids,
                        grant_req.context_id,
                        grant_req.duration_secs,
                        grant_req.contact_mgr_owner,
                        ctx,
                    )
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_CONTACT_BLOCK_CONTACT => {
                let block_req = MsgCenterBlockContactReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_block_contact(
                        block_req.did,
                        block_req.reason,
                        block_req.contact_mgr_owner,
                        ctx,
                    )
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_CONTACT_IMPORT_CONTACTS => {
                let import_req = MsgCenterImportContactsReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_import_contacts(
                        import_req.contacts,
                        import_req.upgrade_to_friend,
                        import_req.contact_mgr_owner,
                        ctx,
                    )
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_CONTACT_MERGE_CONTACTS => {
                let merge_req = MsgCenterMergeContactsReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_merge_contacts(
                        merge_req.target_did,
                        merge_req.source_did,
                        merge_req.contact_mgr_owner,
                        ctx,
                    )
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_CONTACT_UPDATE_CONTACT => {
                let update_req = MsgCenterUpdateContactReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_update_contact(
                        update_req.did,
                        update_req.patch,
                        update_req.contact_mgr_owner,
                        ctx,
                    )
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_CONTACT_GET_CONTACT => {
                let get_req = MsgCenterGetContactReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_get_contact(get_req.did, get_req.contact_mgr_owner, ctx)
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_CONTACT_LIST_CONTACTS => {
                let list_req = MsgCenterListContactsReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_list_contacts(list_req.query, list_req.contact_mgr_owner, ctx)
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_CONTACT_GET_GROUP_SUBSCRIBERS => {
                let req = MsgCenterGetGroupSubscribersReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_get_group_subscribers(
                        req.group_id,
                        req.limit,
                        req.offset,
                        req.contact_mgr_owner,
                        ctx,
                    )
                    .await?;
                RPCResult::Success(json!(result))
            }
            METHOD_CONTACT_SET_GROUP_SUBSCRIBERS => {
                let req = MsgCenterSetGroupSubscribersReq::from_json(req.params)?;
                let result = self
                    .0
                    .handle_set_group_subscribers(
                        req.group_id,
                        req.subscribers,
                        req.contact_mgr_owner,
                        ctx,
                    )
                    .await?;
                RPCResult::Success(json!(result))
            }
            method if CONTACT_EXT_METHODS.contains(&method) => {
                let result = self
                    .0
                    .handle_contact_ext(req.method.as_str(), req.params, ctx)
                    .await?;
                RPCResult::Success(result)
            }
            METHOD_NOTIFY_SEND
            | METHOD_NOTIFY_GET
            | METHOD_NOTIFY_LIST
            | METHOD_NOTIFY_ACK
            | METHOD_NOTIFY_DISMISS
            | METHOD_NOTIFY_CANCEL
            | METHOD_NOTIFY_SUMMARY
            | METHOD_NOTIFY_LIST_APPS
            | METHOD_NOTIFY_SET_APP => {
                let result = self
                    .0
                    .handle_notify(req.method.as_str(), req.params, ctx)
                    .await?;
                RPCResult::Success(result)
            }
            _ => return Err(RPCErrors::UnknownMethod(req.method.clone())),
        };

        Ok(RPCResponse {
            result,
            seq,
            trace_id,
        })
    }
}

pub fn generate_msg_center_service_doc() -> AppDoc {
    const VERSION: &str = env!("CARGO_PKG_VERSION");
    let owner_did = DID::from_str("did:bns:buckyos").unwrap();
    AppDoc::builder(
        AppType::Service,
        MSG_CENTER_SERVICE_UNIQUE_ID,
        VERSION,
        "did:bns:buckyos",
        &owner_did,
    )
    .show_name("Message Center")
    .selector_type(SelectorType::Single)
    .build()
    .unwrap()
}

#[cfg(test)]
#[path = "msg_center_client_tests.rs"]
mod tests;
