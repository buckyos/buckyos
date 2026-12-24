//! Launcher with two modes (same pattern as nfs_server):
//!
//! Standalone (independent testing):
//!
//!   aiworkspace --data-dir ./aiws-data --listen 127.0.0.1:4120 \
//!               --auth-file tokens.json [--fixture-sources] [--log-level info] [--zone-root dir] [--agent-gateway url] \
//!               [--nfs-server http://127.0.0.1:3290 --named-store-config store.json]
//!
//!   tokens.json: { "tokens": { "<token>": { "principal": "alice" } } }
//!
//! With `--nfs-server` objects go to that nfs-server's named store and buckets (started with
//! `--bucket-specs` declaring the `aiworkspace` buckets); without it the data folder holds a named
//! store and a bucket index of its own (no NDM uploads, no `/bucket/v1` downloads).
//!
//! BuckyOS service mode (no --data-dir; how node_daemon launches it): logs in
//! via buckyos-api (KernelService runtime), keeps Workspace folders under the
//! service data folder (user data, kept across soft reset), objects in the
//! zone's named store retained by the service's buckets, listens on
//! AIWORKSPACE_SERVICE_PORT and is reached through the generic
//! `/kapi/aiworkspace` gateway route. Every request is authenticated here.
//!
//! `AIWS_FAILPOINT=before_txn|in_txn|after_commit[:abort][:N]` injects a fault
//! into the N-th commit (crash tests).

use aiworkspace_server::auth::{Authenticator, RuntimeAuth, StaticTokens};
use aiworkspace_server::buckets::ZoneBuckets;
use aiworkspace_server::wish::WishConfig;
use aiworkspace_server::{AppState, Limits, Wake};
use aiworkspace_store::urlsource::GeneratedSource;
use aiworkspace_store::objects::ObjectStore;
use aiworkspace_store::workspace::FailPoint;
use aiworkspace_store::Service;
use buckyos_api::completed_install::pre_release_data;
use buckyos_api::{
    aiworkspace_bucket_decls, init_buckyos_api_runtime, set_buckyos_api_runtime, zone_document_hostname, AiWorkspaceSettings, BucketClient,
    BuckyOSRuntimeType, SystemConfigError, AIWORKSPACE_SERVICE_NAME, AIWORKSPACE_SERVICE_PORT, AIWORKSPACE_STORAGE_QUOTA_MIB,
    NFS_SERVER_SERVICE_NAME,
};
use buckyos_kit::init_logging;
use clap::{Arg, ArgAction, Command};
use std::path::PathBuf;
use std::sync::Arc;

fn main() {
    let matches = Command::new("aiworkspace")
        .about("BuckyOS AI Workspace artifact management service")
        .arg(Arg::new("data-dir").long("data-dir").help("Data directory (standalone mode)"))
        .arg(Arg::new("listen").long("listen").help("Address to listen on (standalone; default 127.0.0.1:4120)"))
        .arg(Arg::new("auth-file").long("auth-file").help("Static test identities JSON (standalone mode)"))
        .arg(Arg::new("nfs-server").long("nfs-server").requires("named-store-config").requires("data-dir").help("Standalone: the nfs-server origin holding the buckets and the NDM gateway"))
        .arg(Arg::new("named-store-config").long("named-store-config").requires("nfs-server").help("Standalone: NamedDataMgr configuration of that nfs-server's named store"))
        .arg(Arg::new("fixture-sources").long("fixture-sources").action(ArgAction::SetTrue).help("Register the generated fixture:// data source (dev/test)"))
        .arg(Arg::new("wish-config").long("wish-config").help("Wish runs (standalone): JSON { analyze_model, execute_model, map_model, complete_model, program_timeout_secs, default_execution, … } (the stage budget executors get)"))
        .arg(Arg::new("public-base").long("public-base").help("Standalone: the origin publications are linked at, with {workspace_id} substituted, e.g. http://aiws-{workspace_id}.localhost:4120"))
        .arg(Arg::new("web").long("web").help("Standalone: the Desktop build directory (holds aiws.html) the AI Workspace page is served from on a Workspace's own host"))
        .arg(Arg::new("zone-root").long("zone-root").help("Standalone: the folder holding home/<user>/… that Zone sources (source.kind zone) read, as $BUCKYOS_ROOT/data on a node"))
        .arg(Arg::new("preinstalled").long("preinstalled").help("Standalone: a folder of .pikg files preinstalled into every user's library, as libexec/buckyos-agent/aiws-packages on a node"))
        .arg(Arg::new("agent-gateway").long("agent-gateway").help("Standalone: where Agents serve kRPC (<url>/<agent_id>), as the node gateway's /kapi on a node: a synced source's refresh runs its sync task there"))
        .arg(Arg::new("log-level").long("log-level").default_value("info"))
        .get_matches();
    // deep futures need more than the default stack
    let rt = tokio::runtime::Builder::new_multi_thread().thread_stack_size(8 * 1024 * 1024).enable_all().build().expect("tokio runtime");
    if let Some(data_dir) = matches.get_one::<String>("data-dir") {
        let level = matches.get_one::<String>("log-level").unwrap().clone();
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(level)).init();
        let auth_file = matches.get_one::<String>("auth-file").unwrap_or_else(|| {
            eprintln!("error: --auth-file is required in standalone mode");
            std::process::exit(2);
        });
        let mut tokens: StaticTokens = std::fs::read(auth_file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_else(|| {
                eprintln!("error: cannot read --auth-file {auth_file}");
                std::process::exit(2);
            });
        tokens.source = Some(std::path::PathBuf::from(auth_file));
        let listen = matches.get_one::<String>("listen").cloned().unwrap_or_else(|| "127.0.0.1:4120".to_string());
        let fixtures = matches.get_flag("fixture-sources");
        let mut wish = WishConfig::default();
        if let Some(f) = matches.get_one::<String>("wish-config") {
            match std::fs::read(f).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) {
                Some(v) => wish.apply_json(&v),
                None => {
                    eprintln!("error: cannot read --wish-config {f}");
                    std::process::exit(2);
                }
            }
        }
        let nfs = matches.get_one::<String>("nfs-server").map(|origin| (origin.trim_end_matches('/').to_string(), PathBuf::from(matches.get_one::<String>("named-store-config").unwrap())));
        let limits = Limits { public_base: matches.get_one::<String>("public-base").cloned(), web_dir: aiworkspace_server::pages::locate_web_dir(matches.get_one::<String>("web").map(String::as_str)),
                              zone_root: matches.get_one::<String>("zone-root").map(PathBuf::from), agent_gateway: matches.get_one::<String>("agent-gateway").map(|u| u.trim_end_matches('/').to_string()),
                              preinstalled_dir: matches.get_one::<String>("preinstalled").map(PathBuf::from),
                              ..Limits::default() };
        rt.block_on(run(PathBuf::from(data_dir), listen, Arc::new(tokens), limits, fixtures, None, wish, Objects::Standalone(nfs)));
    } else {
        init_logging("aiworkspace", true);
        rt.block_on(buckyos_service_main(matches.get_flag("fixture-sources")));
    }
}

async fn buckyos_service_main(fixtures: bool) {
    let mut runtime = match init_buckyos_api_runtime(AIWORKSPACE_SERVICE_NAME, None, BuckyOSRuntimeType::KernelService).await {
        Ok(r) => r,
        Err(e) => {
            log::error!("aiworkspace init buckyos runtime failed: {:?}", e);
            std::process::exit(1);
        }
    };
    if let Err(e) = runtime.login().await {
        log::error!("aiworkspace login to system failed: {:?}", e);
        std::process::exit(1);
    }
    // the startup assertion is not accepted by other services (AICC): exchange it before serving
    if let Err(e) = runtime.renew_token_from_verify_hub().await {
        log::error!("aiworkspace exchange login assertion failed: {:?}", e);
        std::process::exit(1);
    }
    runtime.set_main_service_port(AIWORKSPACE_SERVICE_PORT).await;
    if let Err(e) = runtime.load_device_private_key() {
        log::warn!("device key unavailable, cannot list workspaces in other Zones: {e}");
    }
    // each Workspace has its own origin on the Zone's host (内核架构改进 D21): `aiws-<id>.<zonehost>`
    let public_base = runtime
        .get_zone_config()
        .and_then(|z| z.zone_document().ok())
        .map(|doc| format!("https://aiws-{{workspace_id}}.{}", zone_document_hostname(&doc).trim_end_matches('.').to_ascii_lowercase()));
    if public_base.is_none() {
        log::warn!("zone host unknown: publication links are paths only");
    }
    // the AI Workspace page served on `aiws-<id>.<zonehost>` is the Desktop build (T4-8)
    let web_dir = aiworkspace_server::pages::locate_web_dir(None);
    match &web_dir {
        Some(dir) => log::info!("AI Workspace page files: {}", dir.display()),
        None => log::warn!("no Desktop build found beside this service: Workspace pages are unavailable on their own hosts"),
    }
    let settings_key = format!("services/{AIWORKSPACE_SERVICE_NAME}/settings");
    let stored = match runtime.get_system_config_client().await {
        Ok(client) => client.get(&settings_key).await,
        Err(e) => {
            log::error!("aiworkspace system config unavailable: {:?}", e);
            std::process::exit(1);
        }
    };
    let settings = match stored.map(|v| AiWorkspaceSettings::parse(&v.value)) {
        Ok(Ok(settings)) => settings,
        Ok(Err(e)) => {
            log::error!("{e}");
            std::process::exit(1);
        }
        Err(SystemConfigError::KeyNotFound(_)) => {
            log::error!("{}", pre_release_data(&settings_key, "no settings", "the settings the scheduler writes at boot"));
            std::process::exit(1);
        }
        Err(e) => {
            log::error!("load aiworkspace settings failed: {:?}", e);
            std::process::exit(1);
        }
    };
    // Workspace documents are user data: the service data folder survives a soft reset
    let data_dir = match runtime.get_data_folder() {
        Ok(d) => d,
        Err(e) => {
            log::error!("aiworkspace data folder unavailable: {:?}", e);
            std::process::exit(1);
        }
    };
    // Agents serve their kRPC behind this node's gateway (`/kapi/<agent_id>`, routed by the scheduler)
    let agent_gateway = format!("http://127.0.0.1:{}/kapi", runtime.node_gateway_port);
    if let Err(e) = set_buckyos_api_runtime(runtime) {
        log::error!("register aiworkspace runtime failed: {:?}", e);
        std::process::exit(1);
    }
    let limits = Limits {
        max_commit_bytes: settings.max_commit_bytes as usize,
        max_wait_ms: settings.max_wait_ms,
        max_asset_bytes: settings.max_asset_bytes,
        max_media_bytes: settings.max_media_bytes,
        workspace_quota_bytes: settings.quota_bytes,
        history_retention_ms: settings.history_retention_days as i64 * 24 * 3_600_000,
        traffic_quota_bytes: settings.traffic_quota_bytes,
        public_base,
        web_dir,
        zone_root: Some(buckyos_kit::get_buckyos_root_dir().join("data")),
        agent_gateway: Some(agent_gateway),
        preinstalled_dir: Some(buckyos_kit::get_buckyos_root_dir().join("libexec/buckyos-agent/aiws-packages")),
        ..Limits::default()
    };
    // wake-up hints over kevent: only "there is a new head", never content or entity ids
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Wake>();
    tokio::spawn(async move {
        while let Some(wake) = rx.recv().await {
            let Ok(runtime) = buckyos_api::get_buckyos_api_runtime() else { continue };
            let Ok(client) = runtime.get_kevent_client().await else { continue };
            let (path, data) = match wake {
                Wake::Head { workspace_id, epoch, head_seq } => (
                    buckyos_api::obj_event_key("aiworkspace", &[workspace_id.as_str()], "head"),
                    serde_json::json!({ "epoch": epoch, "head_seq": head_seq }),
                ),
                Wake::Locks { workspace_id, counter } => (
                    buckyos_api::obj_event_key("aiworkspace", &[workspace_id.as_str()], "locks"),
                    serde_json::json!({ "counter": counter }),
                ),
                // permissions changed (权限需求 R4): clients read their capabilities again
                Wake::Acl { workspace_id, acl_rev } => (
                    buckyos_api::obj_event_key("aiworkspace", &[workspace_id.as_str()], "acl"),
                    serde_json::json!({ "acl_rev": acl_rev }),
                ),
            };
            if let Err(e) = client.pub_event(&path, data).await {
                log::debug!("kevent publish {path} failed: {:?}", e); // clients fall back to wait_changes
            }
        }
    });
    let listen = format!("127.0.0.1:{}", AIWORKSPACE_SERVICE_PORT);
    log::info!("aiworkspace buckyos mode: data in {}", data_dir.display());
    // models are reached through AICC with this service's session, on behalf of the user each run is charged to
    let wish = WishConfig::from_settings(&settings.wish);
    run(data_dir, listen, Arc::new(RuntimeAuth), limits, fixtures, Some(tx), wish, Objects::Zone).await;
}

/// Where objects and bindings are.
enum Objects {
    /// The zone's named store (this node's) and nfs-server's buckets, as the service itself.
    Zone,
    /// `--nfs-server` + `--named-store-config`, or a store of the data folder's own.
    Standalone(Option<(String, PathBuf)>),
}

async fn open_objects(objects: Objects, data_dir: &std::path::Path) -> Result<(Arc<ObjectStore>, Option<String>), String> {
    match objects {
        Objects::Zone => {
            let runtime = buckyos_api::get_buckyos_api_runtime().map_err(|e| e.to_string())?;
            let ndm = runtime.get_local_named_store().await.map_err(|e| e.to_string())?;
            let gateway = runtime.get_zone_service_url(NFS_SERVER_SERVICE_NAME, false).await.map_err(|e| e.to_string())?;
            Ok((ObjectStore::new(ndm, Arc::new(ZoneBuckets::Runtime)), Some(gateway)))
        }
        Objects::Standalone(Some((origin, config))) => {
            let ndm = named_store::NamedDataMgr::get_store_mgr(&config, &Default::default()).await.map_err(|e| e.to_string())?;
            let client = BucketClient::new(kRPC::kRPC::new(&format!("{origin}/kapi/nfs-server"), None));
            Ok((ObjectStore::new(ndm, Arc::new(ZoneBuckets::Fixed(client))), Some(origin)))
        }
        Objects::Standalone(None) => {
            let store = ObjectStore::embedded(&data_dir.join("store"), aiworkspace_bucket_decls(), Some(AIWORKSPACE_STORAGE_QUOTA_MIB)).map_err(|e| e.to_string())?;
            Ok((store, None))
        }
    }
}

/// Every Workspace that was read stays open with 6–7 files, and a service starts with a soft limit of 1024 (systemd) or
/// 256 (launchd) open files: take what the hard limit allows.
#[cfg(unix)]
fn raise_open_files_limit() {
    let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } != 0 {
        log::warn!("open files limit unknown: {}", std::io::Error::last_os_error());
        return;
    }
    let before = limit.rlim_cur;
    limit.rlim_cur = limit.rlim_max;
    // macOS refuses a soft limit above what one process may open, also when the hard limit is "unlimited"
    #[cfg(target_os = "macos")]
    {
        let mut most: libc::c_int = 0;
        let mut size = std::mem::size_of_val(&most);
        let asked = unsafe { libc::sysctlbyname(c"kern.maxfilesperproc".as_ptr(), (&mut most as *mut libc::c_int).cast(), &mut size, std::ptr::null_mut(), 0) };
        let most = if asked == 0 && most > 0 { most as libc::rlim_t } else { 10240 };
        limit.rlim_cur = limit.rlim_max.min(most);
    }
    if limit.rlim_cur <= before {
        return;
    }
    if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) } == 0 {
        log::info!("open files limit raised from {before} to {}", limit.rlim_cur);
    } else {
        log::warn!("open files limit stays at {before}: {}", std::io::Error::last_os_error());
    }
}

async fn run(data_dir: PathBuf, listen: String, auth: Arc<dyn Authenticator>, limits: Limits, fixtures: bool,
             wake: Option<tokio::sync::mpsc::UnboundedSender<Wake>>, wish: WishConfig, objects: Objects) {
    #[cfg(unix)]
    raise_open_files_limit();
    let (objects, gateway) = match open_objects(objects, &data_dir).await {
        Ok(o) => o,
        Err(e) => {
            log::error!("object store startup failed: {e}");
            eprintln!("object store startup failed: {e}");
            std::process::exit(1);
        }
    };
    let mut svc = match Service::open(&data_dir, objects) {
        Ok(s) => s,
        Err(e) => {
            log::error!("startup failed: {e}");
            eprintln!("startup failed: {e}");
            std::process::exit(1);
        }
    };
    if fixtures {
        svc.sources.register("fixture", Arc::new(GeneratedSource::default()));
    }
    if let Ok(spec) = std::env::var("AIWS_FAILPOINT") {
        svc.failpoint = FailPoint::parse(&spec);
        log::warn!("failpoint armed: {spec}");
    }
    let state = AppState::new(svc, auth, limits, wake, wish);
    if let Some(gateway) = gateway {
        let _ = state.ndm_gateway.set(gateway);
    }
    aiworkspace_server::ext::load_preinstalled(&state).await;
    if let Err(e) = aiworkspace_server::serve(state, &listen).await {
        log::error!("server error on {listen}: {e}");
        eprintln!("server error on {listen}: {e}");
        std::process::exit(1);
    }
}
