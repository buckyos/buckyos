//! Launcher with two modes:
//!
//! Standalone (kept for independent testing — see test/test_nfs_server/):
//!
//!   nfs_server --listen 127.0.0.1:3260 --data-dir ./nfs-data \
//!              --export home=/srv/home --export media=/srv/media \
//!              [--scan-interval-secs 30] [--debug-api] [--log-level info] \
//!              [--named-store ./store] [--share-base-url http://127.0.0.1:3260] \
//!              [--public-base-url http://127.0.0.1:8080]
//!
//! BuckyOS service mode (no --data-dir/--export; how node_daemon launches it):
//! logs in via buckyos-api (KernelService runtime, heartbeat included), serves
//! `cyfs:///` from $BUCKYOS_ROOT/data (every visible first-level directory is
//! an export root), keeps filedb + staging in $BUCKYOS_ROOT/data/.fsdb, and
//! listens on NFS_SERVER_SERVICE_PORT. The zone gateway routes the NFSP
//! zone-level protocol path `/nfs/v1/*` here verbatim (boot_gateway.yaml) —
//! NFSP is a cross-zone protocol at the URL root, not a /kapi/<service> API.
//! Every request is authenticated with the caller's verify-hub session token
//! and authorized against path ACLs (the zone owner keeps full access).

use buckyos_api::{
    init_buckyos_api_runtime, set_buckyos_api_runtime, zone_document_hostname, BuckyOSRuntimeType,
    NfsServerSettings, SystemConfigError, NFS_SERVER_SERVICE_NAME, NFS_SERVER_SERVICE_PORT,
};
use buckyos_kit::{get_buckyos_root_dir, init_logging};
use clap::{Arg, ArgAction, Command};
use nfs_server::config::{
    config_from_data_root, host_label, parse_export_spec, AuthMode, AuthTestConfig, HostRealm, NamedStoreSource,
    ServerConfig,
};
use nfs_server::state::AppState;

fn main() {
    let matches = Command::new("nfs_server")
        .about("BuckyOS NFSP v0 file service")
        .arg(
            Arg::new("listen")
                .long("listen")
                .help("Address to listen on (standalone; default 127.0.0.1:3260)"),
        )
        .arg(
            Arg::new("data-dir")
                .long("data-dir")
                .help("Directory for filedb.sqlite and upload staging (standalone mode)"),
        )
        .arg(
            Arg::new("export")
                .long("export")
                .action(ArgAction::Append)
                .help("Export root mapping name=/abs/path (repeatable; standalone mode)"),
        )
        .arg(
            Arg::new("scan-interval-secs")
                .long("scan-interval-secs")
                .help("Reconciler scan interval in seconds (0 = disabled)"),
        )
        .arg(
            Arg::new("debug-api")
                .long("debug-api")
                .action(ArgAction::SetTrue)
                .help("Enable POST /nfs/v1/debug/* (dev/test only)"),
        )
        .arg(
            Arg::new("copy-test-config")
                .long("copy-test-config")
                .help("Signed test identity and TaskMgr endpoint JSON; standalone loopback + --debug-api only"),
        )
        .arg(
            Arg::new("auth-test-config")
                .long("auth-test-config")
                .help("Test auth JSON with public_key, zone_owner and optional installed_apps (App IDs). Requires standalone loopback and --debug-api"),
        )
        .arg(
            Arg::new("host-root")
                .long("host-root")
                .help("Directory served as this computer's file tree (realm host); standalone loopback + --debug-api only"),
        )
        .arg(
            Arg::new("host-label")
                .long("host-label")
                .help("Name shown for --host-root (default: the computer's host name)"),
        )
        .arg(
            Arg::new("named-store")
                .long("named-store")
                .help("Directory of a local named store for share snapshots (standalone mode)"),
        )
        .arg(
            Arg::new("share-base-url")
                .long("share-base-url")
                .help("Origin of share links (standalone; default http://<listen>)"),
        )
        .arg(
            Arg::new("public-base-url")
                .long("public-base-url")
                .help("Origin serving the srv/publish export anonymously (standalone mode)"),
        )
        .arg(
            Arg::new("bucket-specs")
                .long("bucket-specs")
                .help("JSON {appid: {buckets, storage_quota_mib}} of declared buckets (standalone mode)"),
        )
        .arg(
            Arg::new("log-level")
                .long("log-level")
                .default_value("info")
                .help("Log level: error|warn|info|debug|trace (standalone mode)"),
        )
        .get_matches();

    let standalone =
        matches.get_one::<String>("data-dir").is_some() || matches.contains_id("export");

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    if standalone {
        let level = matches.get_one::<String>("log-level").unwrap().clone();
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(level)).init();
        rt.block_on(standalone_main(&matches));
    } else {
        init_logging("nfs_server", true);
        rt.block_on(buckyos_service_main(&matches));
    }
}

async fn standalone_main(matches: &clap::ArgMatches) {
    let data_dir = matches.get_one::<String>("data-dir").unwrap_or_else(|| {
        eprintln!("error: --data-dir is required in standalone mode (given --export)");
        std::process::exit(2);
    });
    let mut exports = Vec::new();
    let specs = matches.get_many::<String>("export").unwrap_or_else(|| {
        eprintln!("error: at least one --export is required in standalone mode");
        std::process::exit(2);
    });
    for spec in specs {
        match parse_export_spec(spec) {
            Ok(root) => exports.push(root),
            Err(e) => {
                eprintln!("error: {}", e);
                std::process::exit(2);
            }
        }
    }
    let mut config = ServerConfig::new(data_dir.into(), exports);
    if let Some(listen) = matches.get_one::<String>("listen") {
        config.listen = listen.clone();
    }
    config.scan_interval_secs = parse_scan_interval(matches).unwrap_or(0);
    config.debug_api = matches.get_flag("debug-api");
    if let Some(dir) = matches.get_one::<String>("named-store") {
        config.named_store = NamedStoreSource::Dir(dir.into());
    }
    config.share.base_url = Some(
        matches.get_one::<String>("share-base-url").cloned().unwrap_or_else(|| format!("http://{}", config.listen)),
    );
    config.share.public_base_url = matches.get_one::<String>("public-base-url").cloned();
    if let Some(path) = matches.get_one::<String>("bucket-specs") {
        config.bucket_specs = serde_json::from_slice(&std::fs::read(path).expect("bucket specs")).expect("bucket specs JSON");
    }
    let loopback = config.listen.parse::<std::net::SocketAddr>().is_ok_and(|a| a.ip().is_loopback());
    if let Some(path) = matches.get_one::<String>("copy-test-config") {
        assert!(config.debug_api && loopback, "copy test config requires standalone loopback and --debug-api");
        config.copy_test = Some(serde_json::from_slice(&std::fs::read(path).expect("copy test config")).expect("copy test config JSON"));
    }
    if let Some(path) = matches.get_one::<String>("auth-test-config") {
        if !config.debug_api || !loopback {
            eprintln!("error: --auth-test-config requires standalone loopback and --debug-api");
            std::process::exit(2);
        }
        let test: AuthTestConfig = std::fs::read(path)
            .and_then(|bytes| serde_json::from_slice(&bytes).map_err(Into::into))
            .unwrap_or_else(|e| {
                eprintln!("error: invalid --auth-test-config {path}: {e}");
                std::process::exit(2);
            });
        if test.zone_owner.contains([',', '\r', '\n']) {
            eprintln!("error: --auth-test-config zone_owner must be a single user ID");
            std::process::exit(2);
        }
        let mut groups = format!("g, {}, admin\ng, system:control-panel, system\n", test.zone_owner);
        for app_id in test.installed_apps {
            groups.push_str(&format!("g, app:{app_id}, app\n"));
        }
        let rbac_config = buckyos_api::build_current_rbac_config(Some(&groups));
        rbac::create_enforcer(&rbac_config.model, &rbac_config.policy).await.expect("test RBAC");
        config.auth = AuthMode::TestKey { public_key: test.public_key, zone_owner: test.zone_owner };
    } else if !loopback {
        eprintln!("warning: standalone mode without --auth-test-config does not authenticate; every client on {} gets full access", config.listen);
    }
    if let Some(root) = matches.get_one::<String>("host-root") {
        assert!(config.debug_api && loopback, "host root requires standalone loopback and --debug-api");
        let root = std::path::PathBuf::from(root);
        assert!(root.is_absolute() && root.is_dir(), "--host-root must be an absolute directory");
        let label = matches.get_one::<String>("host-label").cloned().unwrap_or_else(host_label);
        config.host = Some(HostRealm::new(root, label));
    }
    serve(config).await;
}

fn parse_scan_interval(matches: &clap::ArgMatches) -> Option<u64> {
    matches.get_one::<String>("scan-interval-secs").map(|s| {
        s.parse().unwrap_or_else(|_| {
            eprintln!("error: bad --scan-interval-secs");
            std::process::exit(2);
        })
    })
}

/// BuckyOS mode: buckyos-api login + heartbeat, then the same server core.
async fn buckyos_service_main(matches: &clap::ArgMatches) {
    let mut runtime = match init_buckyos_api_runtime(
        NFS_SERVER_SERVICE_NAME,
        None,
        BuckyOSRuntimeType::KernelService,
    )
    .await
    {
        Ok(r) => r,
        Err(e) => {
            log::error!("nfs-server init buckyos runtime failed: {:?}", e);
            std::process::exit(1);
        }
    };
    if let Err(e) = runtime.login().await {
        log::error!("nfs-server login to system failed: {:?}", e);
        std::process::exit(1);
    }
    runtime.set_main_service_port(NFS_SERVER_SERVICE_PORT).await;
    let zone_host = runtime
        .get_zone_config()
        .and_then(|z| z.zone_document().ok())
        .map(|doc| zone_document_hostname(&doc).trim_end_matches('.').to_ascii_lowercase());

    let stored = match runtime.get_system_config_client().await {
        Ok(client) => client.get(&format!("services/{NFS_SERVER_SERVICE_NAME}/settings")).await,
        Err(e) => {
            log::error!("nfs-server system config unavailable: {:?}", e);
            std::process::exit(1);
        }
    };
    let settings = match stored.map(|v| NfsServerSettings::parse(&v.value)) {
        Ok(Ok(settings)) => settings,
        Ok(Err(e)) => {
            log::error!("{e}");
            std::process::exit(1);
        }
        Err(SystemConfigError::KeyNotFound(_)) => NfsServerSettings::default(),
        Err(e) => {
            log::error!("load nfs-server settings failed: {:?}", e);
            std::process::exit(1);
        }
    };
    if let Err(e) = set_buckyos_api_runtime(runtime) {
        log::error!("register nfs-server runtime failed: {:?}", e);
        std::process::exit(1);
    }

    let data_root = get_buckyos_root_dir().join("data");
    let mut config = match config_from_data_root(&data_root) {
        Ok(c) => c,
        Err(e) => {
            log::error!("prepare data root {} failed: {}", data_root.display(), e);
            std::process::exit(1);
        }
    };
    config.listen = format!("127.0.0.1:{}", NFS_SERVER_SERVICE_PORT);
    config.auth = AuthMode::Runtime;
    config.mount_dir = nfs_server::mount::service_mount_dir(&get_buckyos_root_dir());
    match buckyos_api::ProductProfile::load_installed(&get_buckyos_root_dir()) {
        Ok(product) if product.is_lite() => config.host = Some(HostRealm::computer()),
        Ok(_) => {}
        Err(e) => log::warn!("read product profile failed, this computer's files stay hidden: {}", e),
    }
    // Share links live on their own origin (`share.<zone>`, routed here by the
    // gateway's APP_INFO), Public is the gateway's `public.<zone>` dir server.
    config.named_store = NamedStoreSource::Runtime;
    match &zone_host {
        Some(zone) => {
            config.share.base_url = Some(format!("https://share.{}", zone));
            config.share.public_base_url = Some(format!("https://public.{}", zone));
            config.share.zone_host = Some(zone.clone());
        }
        None => log::warn!("zone host unknown: share links are disabled"),
    }
    config.scan_interval_secs = settings.scan_interval_secs;
    config.gc_evict = settings.named_store_gc_evict;
    config.preview_cache_mib = settings.preview_cache_mib;
    config.ndn_anonymous_bytes_per_sec = settings.ndn_anonymous_bytes_per_sec;
    config.public_cache_app_bytes = settings.public_cache_app_mib * 1024 * 1024;
    // CLI --debug-api / --scan-interval-secs still win over settings (dev use).
    config.debug_api = settings.debug_api || matches.get_flag("debug-api");
    if let Some(secs) = parse_scan_interval(matches) {
        config.scan_interval_secs = secs;
    }
    log::info!(
        "nfs-server buckyos mode: cyfs:/// -> {}, filedb in {}",
        data_root.display(),
        config.data_dir.display()
    );
    serve(config).await;
}

async fn serve(config: ServerConfig) {
    let listen = config.listen.clone();
    let scan_interval = config.scan_interval_secs;
    let state = match AppState::new(config) {
        Ok(s) => s,
        Err(e) => {
            log::error!("startup failed: {}", e);
            eprintln!("startup failed: {}", e);
            std::process::exit(1);
        }
    };
    for export in &state.config.exports {
        log::info!("export cyfs:///{} -> {}", export.id, export.path.display());
    }
    if let Some(host) = &state.config.host {
        log::info!("host realm '{}' -> {}", host.label, host.export.path.display());
    }
    if scan_interval > 0 {
        log::info!("reconciler scan every {}s", scan_interval);
        tokio::spawn(nfs_server::reconciler::reconcile_loop(state.clone(), scan_interval));
    } else {
        log::info!("reconciler scan loop disabled (scan interval 0)");
    }
    tokio::spawn(nfs_server::copy::recovery_loop(state.clone()));
    tokio::spawn(nfs_server::mount::maintenance_loop(state.clone()));
    nfs_server::share::rpc::recover_operations(&state);
    tokio::spawn(nfs_server::share::sweeper_loop(state.clone()));
    tokio::spawn(nfs_server::ndm::sweeper_loop(state.clone()));
    tokio::spawn(nfs_server::archive::maintenance_loop(state.clone()));
    tokio::spawn(nfs_server::zip_download::sweeper_loop(state.clone()));
    if nfs_server::share::ShareMgr::store_configured(&state.config) {
        tokio::spawn(nfs_server::bucket::tasks::maintenance_loop(state.clone()));
        nfs_server::preview::recover(&state);
        tokio::spawn(nfs_server::preview::maintenance_loop(state.clone()));
    }
    let app = nfs_server::server::build_router(state);
    let listener = match tokio::net::TcpListener::bind(&listen).await {
        Ok(l) => l,
        Err(e) => {
            log::error!("bind {} failed: {}", listen, e);
            eprintln!("bind {} failed: {}", listen, e);
            std::process::exit(1);
        }
    };
    log::info!("nfs_server listening on http://{}", listen);
    if let Err(e) = axum::serve(listener, app).await {
        log::error!("server error: {}", e);
        std::process::exit(1);
    }
}
