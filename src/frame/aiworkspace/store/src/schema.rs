//! Storage DDL (design doc §4.2, §2.11, §7). Version 3 added share entries and `grants.via_entry` (hybrid SSO);
//! version 4 is FORMAT 1.0 (内核架构改进 §13.6): reference `mode` / `integrity`, the pure-application commit delta,
//! the retention roots and the usage ledger, `user_state.revision`; version 5 keeps objects in the named
//! store, retained by bucket bindings (`bucket_key` / `bucket_version`, design/workspace `BuckyOS AiWorkspace
//! Durable Data Schema.md`); version 6 gives every entity but the root a name (核心 API 调整 R14, R19); version 7
//! records who created each entity and how each Commit was attributed (权限需求 R6, R16, R31). Only the current document and local formats are accepted.

pub const STORAGE_SCHEMA_VERSION: u32 = 7;
pub const LOCAL_SCHEMA_VERSION: u32 = 1;

pub const RECORD_ORDER_INDEX: &str = "CREATE INDEX IF NOT EXISTS table_records_created ON table_records(source_id, created_seq, record_id) WHERE deleted_seq IS NULL";

/// The document database: the working form of one portable Workspace.
pub const DOC_DDL: &str = r#"
CREATE TABLE workspace_meta (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE entities (
  entity_id      TEXT PRIMARY KEY,
  type_id        TEXT NOT NULL,
  schema_version INTEGER NOT NULL,
  schema_id      TEXT,
  scope          TEXT NOT NULL DEFAULT 'shared',
  name           TEXT,
  write_policy   TEXT NOT NULL DEFAULT 'open',
  payload_json   TEXT NOT NULL DEFAULT '{}',
  key_revs_json  TEXT NOT NULL DEFAULT '{}',
  derived_json   TEXT,
  created_seq    INTEGER NOT NULL,
  meta_rev       INTEGER NOT NULL,
  content_rev    INTEGER NOT NULL,
  life_rev       INTEGER NOT NULL,
  deleted_seq    INTEGER,
  created_by     TEXT
) WITHOUT ROWID;

CREATE TABLE tree_edges (
  child_id       TEXT PRIMARY KEY REFERENCES entities(entity_id),
  parent_id      TEXT NOT NULL REFERENCES entities(entity_id),
  order_key      TEXT NOT NULL,
  placement_json TEXT,
  struct_rev     INTEGER NOT NULL
) WITHOUT ROWID;
CREATE INDEX tree_edges_parent ON tree_edges(parent_id, order_key, child_id);

CREATE TABLE refs (
  src_entity_id    TEXT NOT NULL REFERENCES entities(entity_id),
  src_selector     TEXT NOT NULL DEFAULT '',
  kind             TEXT NOT NULL,
  dst_workspace_id TEXT NOT NULL DEFAULT '',
  dst_entity_id    TEXT NOT NULL DEFAULT '',
  dst_object_id    TEXT NOT NULL DEFAULT '',
  dst_query_json   TEXT NOT NULL DEFAULT '',
  mode             TEXT NOT NULL DEFAULT 'live',
  integrity        TEXT NOT NULL DEFAULT 'strong',
  PRIMARY KEY (src_entity_id, src_selector, kind, dst_workspace_id, dst_entity_id, dst_object_id, dst_query_json)
) WITHOUT ROWID;
CREATE INDEX refs_dst_entity ON refs(dst_workspace_id, dst_entity_id);
CREATE INDEX refs_dst_object ON refs(dst_object_id);

CREATE TABLE table_fields (
  source_id   TEXT NOT NULL REFERENCES entities(entity_id),
  field_id    TEXT NOT NULL,
  def_json    TEXT NOT NULL,
  order_key   TEXT NOT NULL,
  def_rev     INTEGER NOT NULL,
  type_rev    INTEGER NOT NULL,
  values_rev  INTEGER NOT NULL DEFAULT 0,
  deleted_seq INTEGER,
  PRIMARY KEY (source_id, field_id)
) WITHOUT ROWID;

CREATE TABLE table_records (
  source_id   TEXT NOT NULL REFERENCES entities(entity_id),
  record_id   TEXT NOT NULL,
  values_json TEXT NOT NULL DEFAULT '{}',
  revs_json   TEXT NOT NULL DEFAULT '{}',
  meta_json   TEXT NOT NULL DEFAULT '{}',
  body_entity_id TEXT REFERENCES entities(entity_id),
  created_seq INTEGER NOT NULL,
  rev         INTEGER NOT NULL,
  deleted_seq INTEGER,
  PRIMARY KEY (source_id, record_id)
) WITHOUT ROWID;

CREATE TABLE richtext_states (
  entity_id      TEXT PRIMARY KEY REFERENCES entities(entity_id),
  lineage_id     TEXT NOT NULL,
  engine         TEXT NOT NULL,
  engine_version TEXT NOT NULL,
  encoding       TEXT NOT NULL,
  snapshot       BLOB NOT NULL,
  snapshot_seq   INTEGER NOT NULL,
  ast_json       TEXT NOT NULL,
  block_index_json TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE richtext_updates (
  entity_id TEXT NOT NULL REFERENCES entities(entity_id),
  seq       INTEGER NOT NULL,
  idx       INTEGER NOT NULL,
  update_bytes BLOB NOT NULL,
  PRIMARY KEY (entity_id, seq, idx)
) WITHOUT ROWID;

CREATE TABLE commits (
  seq            INTEGER PRIMARY KEY,
  commit_id      TEXT NOT NULL UNIQUE,
  principal      TEXT NOT NULL,
  app_id         TEXT,
  session_id     TEXT,
  origin         TEXT NOT NULL,
  run_id         TEXT,
  undo_group     TEXT,
  undoes         TEXT,
  idem_key       TEXT NOT NULL,
  request_digest TEXT NOT NULL,
  message        TEXT,
  accepted_at    TEXT NOT NULL,
  result_json    TEXT NOT NULL,
  attribution_json TEXT,
  UNIQUE (principal, idem_key)
);

CREATE TABLE commit_ops (
  seq          INTEGER NOT NULL REFERENCES commits(seq),
  op_index     INTEGER NOT NULL,
  op_json      TEXT NOT NULL,
  inverse_json TEXT,
  touched_json TEXT NOT NULL,
  PRIMARY KEY (seq, op_index)
) WITHOUT ROWID;

CREATE TABLE commit_deltas (
  seq       INTEGER PRIMARY KEY REFERENCES commits(seq),
  rows_json TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE assets (
  object_id   TEXT PRIMARY KEY,
  media_type  TEXT NOT NULL,
  size        INTEGER NOT NULL,
  first_seq   INTEGER NOT NULL,
  ended_seq   INTEGER,
  bucket_key  TEXT,
  bucket_version INTEGER
) WITHOUT ROWID;

CREATE TABLE entity_versions (
  entity_id    TEXT NOT NULL,
  content_rev  INTEGER NOT NULL,
  object_id    TEXT NOT NULL,
  derived_json TEXT,
  kind         TEXT NOT NULL DEFAULT 'checkpoint',
  created_at   TEXT NOT NULL DEFAULT '',
  bucket_key   TEXT,
  bucket_version INTEGER,
  PRIMARY KEY (entity_id, content_rev)
) WITHOUT ROWID;
CREATE INDEX entity_versions_object ON entity_versions(object_id);

CREATE TABLE snapshots (
  snapshot_id  TEXT PRIMARY KEY,
  content_root TEXT NOT NULL,
  seq          INTEGER NOT NULL,
  kind         TEXT NOT NULL,
  created_at   TEXT NOT NULL,
  created_by   TEXT NOT NULL,
  bucket_key   TEXT,
  bucket_version INTEGER
) WITHOUT ROWID;

CREATE TABLE usage (
  category TEXT PRIMARY KEY,
  bytes    INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;
"#;

/// Tables of the document database that a replica may receive, in creation
/// order. The replica is built from an empty database by copying allowed rows —
/// never by copying the file and deleting from it.
pub const REPLICA_TABLES: &[&str] = &[
    "workspace_meta",
    "entities",
    "tree_edges",
    "refs",
    "table_fields",
    "table_records",
    "richtext_states",
    "richtext_updates",
    "assets",
];

/// Deployment-local state: permissions, locks, runs, staged uploads. Never exported.
pub const LOCAL_DDL: &str = r#"
CREATE TABLE local_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;

CREATE TABLE publications (
  name        TEXT PRIMARY KEY,
  entity_id   TEXT NOT NULL,
  created_at  TEXT NOT NULL,
  created_by  TEXT NOT NULL,
  current     INTEGER NOT NULL DEFAULT 1
) WITHOUT ROWID;
CREATE INDEX publications_entity ON publications(entity_id);

CREATE TABLE referrers (
  entity_id     TEXT NOT NULL,
  referrer_key  TEXT NOT NULL,
  referrer_json TEXT NOT NULL,
  registered_at TEXT NOT NULL,
  PRIMARY KEY (entity_id, referrer_key)
) WITHOUT ROWID;

CREATE TABLE locks (
  entity_id   TEXT PRIMARY KEY,
  lock_id     TEXT NOT NULL UNIQUE,
  principal   TEXT NOT NULL,
  session_id  TEXT NOT NULL,
  acquired_at TEXT NOT NULL,
  expires_at  TEXT NOT NULL,
  last_write_at TEXT
) WITHOUT ROWID;
CREATE TABLE lock_events (
  id INTEGER PRIMARY KEY AUTOINCREMENT, entity_id TEXT NOT NULL, event TEXT NOT NULL,
  principal TEXT NOT NULL, session_id TEXT, by_principal TEXT, at TEXT NOT NULL
);

CREATE TABLE runs (
  run_id         TEXT PRIMARY KEY,
  program        TEXT NOT NULL,
  principal      TEXT NOT NULL,
  idem_key       TEXT NOT NULL,
  state          TEXT NOT NULL,
  params_json    TEXT NOT NULL,
  inputs_json    TEXT NOT NULL DEFAULT '[]',
  candidate_json TEXT,
  warnings_json  TEXT NOT NULL DEFAULT '[]',
  result_json    TEXT,
  created_at     TEXT NOT NULL,
  updated_at     TEXT NOT NULL,
  UNIQUE (principal, idem_key)
) WITHOUT ROWID;

CREATE TABLE user_state (
  subject    TEXT NOT NULL,
  key        TEXT NOT NULL,
  value_json TEXT NOT NULL,
  revision   INTEGER NOT NULL DEFAULT 1,
  updated_at TEXT NOT NULL,
  PRIMARY KEY (subject, key)
) WITHOUT ROWID;

CREATE TABLE staged_assets (
  object_id  TEXT PRIMARY KEY,
  media_type TEXT NOT NULL,
  size       INTEGER NOT NULL,
  principal  TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  bucket_key TEXT NOT NULL,
  bucket_version INTEGER NOT NULL
) WITHOUT ROWID;
"#;

/// Tables of `local.sqlite` that came after the first format: made on every open. The permission tables (权限需求 §4.3,
/// R2–R8, R19, R28) replaced `grants`; an old `grants` table and an entry table of the template form are dropped when
/// opened, not migrated.
pub const LOCAL_ADDED_DDL: &str = r#"
CREATE TABLE IF NOT EXISTS acl_entries (
  subject         TEXT NOT NULL,
  scope_entity_id TEXT NOT NULL DEFAULT '',
  allow           INTEGER NOT NULL DEFAULT 0,
  deny            INTEGER NOT NULL DEFAULT 0,
  updated_by      TEXT NOT NULL,
  updated_at      TEXT NOT NULL,
  PRIMARY KEY (subject, scope_entity_id)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS acl_entries_scope ON acl_entries(scope_entity_id);

CREATE TABLE IF NOT EXISTS acl_groups (
  group_id    TEXT PRIMARY KEY,
  title       TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  created_by  TEXT NOT NULL,
  created_at  TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS acl_members (
  group_id  TEXT NOT NULL,
  member    TEXT NOT NULL,
  via_entry TEXT,
  added_by  TEXT NOT NULL,
  added_at  TEXT NOT NULL,
  PRIMARY KEY (group_id, member)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS acl_macro_bindings (
  wish_id  TEXT PRIMARY KEY,
  group_id TEXT NOT NULL,
  mode     TEXT NOT NULL,
  set_by   TEXT NOT NULL,
  set_at   TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS acl_audit (
  seq         INTEGER PRIMARY KEY AUTOINCREMENT,
  at          TEXT NOT NULL,
  actor       TEXT NOT NULL,
  judged_as   TEXT,
  action      TEXT NOT NULL,
  target_json TEXT NOT NULL,
  before_json TEXT,
  after_json  TEXT
);

CREATE TABLE IF NOT EXISTS publication_reads (
  entity_id    TEXT PRIMARY KEY,
  reads        INTEGER NOT NULL DEFAULT 0,
  last_read_at TEXT
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS publication_versions (
  content_root TEXT PRIMARY KEY,
  entity_id    TEXT NOT NULL,
  created_at   TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS share_entries (
  entry_id   TEXT PRIMARY KEY,
  group_id   TEXT NOT NULL,
  methods    INTEGER NOT NULL,
  state      TEXT NOT NULL,
  expires_at INTEGER,
  max_joins  INTEGER,
  created_by TEXT NOT NULL,
  created_at INTEGER NOT NULL
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS staged_commits (
  principal  TEXT NOT NULL,
  idem_key   TEXT NOT NULL,
  part       INTEGER NOT NULL,
  ops_json   TEXT NOT NULL,
  bytes      INTEGER NOT NULL,
  digest     TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  PRIMARY KEY (principal, idem_key, part)
) WITHOUT ROWID;
"#;
