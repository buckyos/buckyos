//! Signed configuration subscription: items are Named Objects, publishers
//! sign snapshots with keys pinned in a trust table, sources are plain HTTP
//! addresses, and the merged result is kept locally. See
//! `design/arch/config_feed.md`.

mod consumer;
mod error;
mod feed;
mod fetch;
mod item;
mod merge;
pub mod publish;
mod settings;
mod snapshot;
mod store;
mod trust;

pub use consumer::{FeedConsumer, LocalLayer};
pub use error::{FeedError, Result};
pub use feed::{
    system_clock, AcceptedSnapshotStatus, CheckReport, Clock, ComposeFailure, ConfigFeed,
    FeedOptions, FeedStatus, PublisherStatus, SourceCheck, SourceOutcome, SourceStatus,
    StartupMode, TimedError, UnselectedStatus, BACKOFF_START_SECS, SETTINGS_POLL_SECS,
};
pub use fetch::{
    FetchResponse, Fetcher, HttpFetcher, DEFAULT_CONNECT_TIMEOUT, DEFAULT_FETCH_TIMEOUT,
    DEFAULT_MAX_BODY_BYTES,
};
pub use item::{
    build_item, content_obj_id, parse_item, FeedItem, ItemHeader, ItemKey, OBJ_TYPE_CONTENT,
    OBJ_TYPE_ITEM, OBJ_TYPE_SNAPSHOT,
};
pub use merge::{
    compose, items_digest, selection_digest, ComposeInput, Composition, ConflictCandidate,
    ItemOrigin, ItemSummary, LocalInput, MergeConflict, MergedSet, RemoteEntry, RemoteInput,
    SelectedItem, ShadowReason, ShadowedCandidate, PREINSTALLED_TRUST,
};
pub use publish::{
    build_folder, build_preinstalled, check_lock, layout_compat_version, sign_folder, update_lock,
    verify_folder, FolderReport, Layout, LayoutKind, LockEntry, LockFile, LAYOUT_FILE, LOCK_FILE,
};
pub use settings::{
    default_local_test_file, default_sources, normalize_source_url, parse_local_test_document,
    parse_sources_document, parse_trust_document, read_settings, EffectivePublisher,
    EffectiveSettings, EffectiveSource, LocalTestDocument, SettingOrigin, SourceConfig,
    SourcesDocument, SystemSettingsSource, TrustDocument, DEFAULT_CHANNEL, DEFAULT_INTERVAL_SECS,
    LOCAL_TEST_RELATIVE_PATH, MAX_INTERVAL_SECS, MIN_INTERVAL_SECS, PUBLISHER_TRUST_KEY,
    SOURCES_KEY,
};
pub use snapshot::{
    build_snapshot, compat_dir_version, decode_snapshot_unverified, item_file_name, item_path,
    sign_snapshot, stream_path, verify_snapshot, SnapshotClaims, SnapshotEntry, SnapshotRejection,
    UnsignedSnapshot, VerifiedSnapshot, BASE_COMPAT_VERSION, ITEMS_DIR, MAX_FUTURE_SKEW_SECS,
    SNAPSHOT_FILE, UNSIGNED_SNAPSHOT_FILE,
};
pub use store::{check_store, did_file_name, store_dir_compat_version, store_dir_name, Rejection};
pub use trust::{
    default_publishers, PublisherKey, PublisherTrust, TrustStore, TrustTable, ANY_DOMAIN,
    MAX_PUBLISHER_TRUST, OFFICIAL_PUBLISHERS, OFFICIAL_PUBLISHER_TRUST, UNKNOWN_PUBLISHER_TRUST,
};
