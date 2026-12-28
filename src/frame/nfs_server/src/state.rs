//! Process-wide state wiring: config + filedb + all volatile managers.

use crate::acl::AclTable;
use crate::config::ServerConfig;
use crate::error::NfsResult;
use crate::filedb::FileDb;
use crate::handle::HandleCodec;
use crate::revision::RevisionMgr;
use crate::session::{LeaseMgr, SessionMgr};
use crate::uploads::UploadMgr;
use std::sync::Arc;
use std::time::Duration;

pub struct AppState {
    pub config: ServerConfig,
    pub db: FileDb,
    pub acls: AclTable,
    pub mounts: crate::mount::MountMgr,
    /// Cached `system/zone_owner_user_id` (buckyos mode).
    pub zone_owner: std::sync::RwLock<Option<String>>,
    pub handles: HandleCodec,
    pub sessions: SessionMgr,
    pub leases: LeaseMgr,
    pub revisions: RevisionMgr,
    pub uploads: UploadMgr,
    pub copies: crate::copy::CopyJournal,
    /// Reconciler's per-dir fingerprints from the previous scan (see reconciler.rs).
    pub scan_state: std::sync::Mutex<crate::reconciler::ScanState>,
    pub share: crate::share::ShareMgr,
    pub ndm: crate::ndm::NdmMgr,
    pub buckets: crate::bucket::BucketHost,
    pub preview: crate::preview::PreviewMgr,
    pub archive: crate::archive::cache::ArchiveMgr,
    pub zips: crate::zip_download::ZipMgr,
    pub ndn_egress: Arc<crate::ndn::EgressLimit>,
    pub ambient: crate::ndn::ambient::AmbientFetches,
    pub instance_checks: crate::app_grant::InstanceChecks,
}

pub type SharedState = Arc<AppState>;

impl AppState {
    pub fn new(mut config: ServerConfig) -> NfsResult<SharedState> {
        if !matches!(config.auth, crate::config::AuthMode::Runtime) {
            crate::share::declare_bucket(&mut config);
        }
        std::fs::create_dir_all(&config.data_dir)?;
        for root in &config.exports {
            if !root.path.is_dir() {
                return Err(crate::error::invalid(format!(
                    "export root '{}' does not exist or is not a directory: {}",
                    root.id,
                    root.path.display()
                )));
            }
        }
        if let Some(host) = &config.host {
            if !host.export.path.as_os_str().is_empty() && !host.export.path.is_dir() {
                return Err(crate::error::invalid(format!("host root {} is not a directory", host.export.path.display())));
            }
        }
        let db = FileDb::open(&config.db_path())?;
        let handle_key = db.handle_key()?;
        let uploads = UploadMgr::new(config.staging_dir())?;
        let copies = crate::copy::CopyJournal::open(&config.data_dir)?;
        let acls = AclTable::load(&db)?;
        let mounts = crate::mount::MountMgr::load(&db, config.mount_dir.clone())?;
        crate::recent::ensure_builtin_views(&db)?;
        let share = crate::share::ShareMgr::new(&db)?;
        let ndm = crate::ndm::NdmMgr::new(config.ndm_staging_dir())?;
        if matches!(config.auth, crate::config::AuthMode::Runtime) {
            seed_default_acls(&config, &db, &acls)?;
        }
        let archive = crate::archive::cache::ArchiveMgr::new(&config.data_dir, config.archive.clone())?;
        let zips = crate::zip_download::ZipMgr::new(config.zip_dir(), config.zip.clone())?;
        let preview = config.preview_tool_dirs.clone().map(crate::preview::PreviewMgr::with_dirs).unwrap_or_default();
        if crate::share::ShareMgr::store_configured(&config) {
            preview.refresh();
        }
        Ok(Arc::new(AppState {
            handles: HandleCodec::new(handle_key),
            sessions: SessionMgr::new(config.replay_window),
            leases: LeaseMgr::new(Duration::from_secs(config.lease_ttl_secs)),
            revisions: RevisionMgr::new(),
            uploads,
            copies,
            scan_state: std::sync::Mutex::new(Default::default()),
            acls,
            mounts,
            zone_owner: std::sync::RwLock::new(None),
            share,
            ndm,
            buckets: Default::default(),
            preview,
            archive,
            zips,
            ndn_egress: crate::ndn::EgressLimit::new(config.ndn_anonymous_bytes_per_sec),
            ambient: Default::default(),
            instance_checks: Default::default(),
            db,
            config,
        }))
    }
}

/// Once per filedb, the zone-shared areas of design/path_usage.md: the library is
/// shared by all zone users, publish is what `public.<zone>` already serves.
/// They are ordinary records afterwards, so the owner may change them.
fn seed_default_acls(config: &ServerConfig, db: &FileDb, acls: &AclTable) -> NfsResult<()> {
    use crate::acl::{AclEntry, AclRecord, Level, PUBLIC, ZONE_USERS};
    use buckyos_api::nfs_filedb::NFS_KV_ACL_DEFAULTS_SEEDED;
    if let Some(seeded) = db.kv_get(NFS_KV_ACL_DEFAULTS_SEEDED)? {
        return buckyos_api::nfs_filedb::check_nfs_kv_acl_defaults_seeded(&seeded).map_err(crate::error::internal);
    }
    for (path, principal, level) in [("library", ZONE_USERS, Level::Write), ("publish", PUBLIC, Level::Read)] {
        if config.root("srv").is_some_and(|r| r.path.join(path).is_dir()) && acls.get("srv", path).is_none() {
            acls.set(
                db,
                AclRecord {
                    root: "srv".into(),
                    path: path.into(),
                    inherit: true,
                    entries: vec![AclEntry { principal: principal.into(), level }],
                    updated_by: "system".into(),
                    updated_at: crate::fsutil::unix_now(),
                },
            )?;
        }
    }
    db.kv_set(NFS_KV_ACL_DEFAULTS_SEEDED, "1")
}
