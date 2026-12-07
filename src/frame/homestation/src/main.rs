use buckyos_api::{
    get_buckyos_api_runtime, get_rdb_instance, init_buckyos_api_runtime, set_buckyos_api_runtime, zone_document_hostname, BuckyOSRuntimeType,
    HomeStationSettings, RdbBackend, SystemConfigError, ZonePresentationConfig, ZonePresentationFields, HOMESTATION_RDB_INSTANCE_ID,
    HOMESTATION_SERVICE_NAME, HOMESTATION_SERVICE_PORT, ZONE_PRESENTATION_KEY,
};
use clap::{Arg, ArgAction, Command};
use homestation::auth::{RuntimeAccounts, RuntimeAuth};
use homestation::contacts::{CachedContacts, MsgCenterContacts};
use homestation::db::{sqlite_path, Db};
use homestation::directory::NameDirectory;
use homestation::error::HsResult;
use homestation::evaluation::{AiccModel, ModelClient};
use homestation::host::{Host, HostConfig, ZoneBrand};
use homestation::http::{serve, AppState};
use homestation::objects::Storage;
use homestation::sign::Signer;
use homestation::users::{SystemConfigUsers, UserRegistry, ZoneUser};
use homestation::zone::ZoneFeed;
use homestation::{Station, StationConfig};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

fn main() {
    let matches = Command::new("homestation")
        .arg(Arg::new("data-dir").long("data-dir").help("Data directory (standalone mode)"))
        .arg(Arg::new("config").long("config").help("Standalone config JSON"))
        .arg(Arg::new("listen").long("listen").help("Listen address (standalone mode)"))
        .arg(Arg::new("keygen").long("keygen").action(ArgAction::SetTrue).help("Print a new ed25519 key (pem, x) and exit"))
        .arg(
            Arg::new("bucket-specs")
                .long("bucket-specs")
                .action(ArgAction::SetTrue)
                .help("Print the buckets HomeStation declares, as `nfs_server --bucket-specs` reads them, and exit"),
        )
        .arg(Arg::new("log-level").long("log-level").default_value("info"))
        .get_matches();
    if matches.get_flag("keygen") {
        let (pem, x) = homestation::sign::generate_key();
        println!("{}", serde_json::json!({ "private_key_pem": pem, "public_key_x": x, "did_dev": format!("did:dev:{x}") }));
        return;
    }
    if matches.get_flag("bucket-specs") {
        let specs = serde_json::json!({ HOMESTATION_SERVICE_NAME: {
            "buckets": buckyos_api::homestation_bucket_decls(),
            "storage_quota_mib": buckyos_api::HOMESTATION_STORAGE_QUOTA_MIB,
        } });
        println!("{specs}");
        return;
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .thread_stack_size(8 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("tokio runtime");
    if let Some(data_dir) = matches.get_one::<String>("data-dir").cloned() {
        let level = matches.get_one::<String>("log-level").cloned().unwrap_or_else(|| "info".into());
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(level)).init();
        let Some(config) = matches.get_one::<String>("config") else {
            eprintln!("standalone mode needs --config");
            std::process::exit(2);
        };
        let config_path = PathBuf::from(config);
        let cfg: homestation::standalone::StandaloneConfig = match std::fs::read(&config_path).ok().and_then(|b| serde_json::from_slice(&b).ok()) {
            Some(c) => c,
            None => {
                eprintln!("cannot read config {}", config_path.display());
                std::process::exit(2);
            }
        };
        let mut cfg = cfg;
        if let Some(listen) = matches.get_one::<String>("listen") {
            cfg.listen = Some(listen.clone());
        }
        rt.block_on(async move {
            let standalone = match homestation::standalone::build(cfg, &PathBuf::from(data_dir), config_path.parent(), None) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("startup failed: {e}");
                    std::process::exit(1);
                }
            };
            let listen = standalone.listen.clone();
            if let Err(e) = serve(standalone.state, &listen).await {
                eprintln!("serve failed: {e}");
                std::process::exit(1);
            }
        });
    } else {
        buckyos_kit::init_logging("homestation", true);
        rt.block_on(service_main());
    }
}

/// BuckyOS service mode: kernel-service login; every user of the zone gets a HomeStation (own
/// rows in the `homestation-main` RDB instance, own buckets, own Message Center contacts), all
/// signed with the OOD device key (zone custody); the zone named store; gateway route
/// `/kapi/homestation` plus the zone-level `/home/` protocol paths.
async fn service_main() {
    let mut runtime = match init_buckyos_api_runtime(HOMESTATION_SERVICE_NAME, None, BuckyOSRuntimeType::KernelService).await {
        Ok(r) => r,
        Err(e) => {
            log::error!("init runtime failed: {e}");
            std::process::exit(1);
        }
    };
    if let Err(e) = runtime.login().await {
        log::error!("login failed: {e}");
        std::process::exit(1);
    }
    if let Err(e) = runtime.renew_token_from_verify_hub().await {
        log::error!("token exchange failed: {e}");
        std::process::exit(1);
    }
    runtime.set_main_service_port(HOMESTATION_SERVICE_PORT).await;
    if let Err(e) = runtime.load_device_private_key() {
        log::error!("device key unavailable: {e}");
        std::process::exit(1);
    }
    let stored = match runtime.get_system_config_client().await {
        Ok(client) => client.get(&format!("services/{HOMESTATION_SERVICE_NAME}/settings")).await,
        Err(e) => {
            log::error!("system config unavailable: {e}");
            std::process::exit(1);
        }
    };
    let settings = match stored.map(|v| HomeStationSettings::parse(&v.value)) {
        Ok(Ok(settings)) => settings,
        Ok(Err(e)) => {
            log::error!("{e}");
            std::process::exit(1);
        }
        Err(SystemConfigError::KeyNotFound(_)) => HomeStationSettings::default(),
        Err(e) => {
            log::error!("settings unavailable: {e}");
            std::process::exit(1);
        }
    };
    let zone_doc = match runtime.get_zone_config().map(|z| z.zone_document()) {
        Some(Ok(doc)) => doc,
        _ => {
            log::error!("zone document unavailable");
            std::process::exit(1);
        }
    };
    let zone = zone_document_hostname(&zone_doc).trim_end_matches('.').to_ascii_lowercase();
    let owner = zone_doc.owner.to_string();
    let device_did = runtime.device_config.as_ref().map(|d| d.id.to_string()).unwrap_or_default();
    let signer = Signer::new(runtime.device_private_key.clone().expect("device key loaded"), format!("{device_did}#main_key"));
    let ndm = match runtime.get_local_named_store().await {
        Ok(n) => n,
        Err(e) => {
            log::error!("named store unavailable: {e}");
            std::process::exit(1);
        }
    };
    // Reads and deliveries into other zones (and this one, through the node gateway, which
    // also serves verify-hub) sign in as the station owner (跨Zone登录断言契约).
    let cross_zone = match buckyos_api::CrossZoneClient::from_runtime(&runtime) {
        Ok(client) => Arc::new(client.with_origins(settings.peers.clone())),
        Err(e) => {
            log::error!("cross-zone client unavailable: {e}");
            std::process::exit(1);
        }
    };
    if let Err(e) = set_buckyos_api_runtime(runtime) {
        log::error!("set runtime failed: {e}");
        std::process::exit(1);
    }
    let db_path = match get_rdb_instance(HOMESTATION_SERVICE_NAME, None, HOMESTATION_RDB_INSTANCE_ID).await {
        Ok(instance) if instance.backend == RdbBackend::Sqlite => sqlite_path(&instance.connection),
        Ok(instance) => {
            log::error!("rdb instance {HOMESTATION_RDB_INSTANCE_ID} uses an unsupported backend {:?}", instance.backend);
            std::process::exit(1);
        }
        Err(e) => {
            log::error!("rdb instance {HOMESTATION_RDB_INSTANCE_ID} unavailable: {e}");
            std::process::exit(1);
        }
    };
    let db = match db_path.as_deref().map(Db::open) {
        Some(Ok(db)) => db,
        Some(Err(e)) => {
            log::error!("homestation database: {e}");
            std::process::exit(1);
        }
        None => {
            log::error!("rdb instance {HOMESTATION_RDB_INSTANCE_ID} is not a sqlite file");
            std::process::exit(1);
        }
    };
    let users = Arc::new(UserRegistry::new(Box::new(SystemConfigUsers), Duration::from_secs(60)));
    let owner_user = users.by_did(&owner).await.map(|u| u.user);
    if owner_user.is_none() {
        log::warn!("the zone owner {owner} is not among the zone users");
    }
    // In-zone homes are served right here: never loop through the public gateway.
    let mut origins = settings.peers.clone();
    origins.entry(zone.clone()).or_insert_with(|| format!("http://127.0.0.1:{HOMESTATION_SERVICE_PORT}"));
    let directory = Arc::new(NameDirectory::new(&zone, vec![device_did], users.clone(), origins));
    let model: Option<Arc<dyn ModelClient>> = settings.evaluation_model.clone().map(|m| Arc::new(AiccModel { logical_model: m }) as Arc<dyn ModelClient>);
    // The AI Thread wizard drafts with a model even when the `model` evaluation profile is off.
    let wizard: Arc<dyn ModelClient> = Arc::new(AiccModel { logical_model: settings.evaluation_model.clone().unwrap_or_else(|| "llm.chat".into()) });
    let store = Arc::new(Storage::zone(ndm));
    let mut template = StationConfig::new(&owner, "", &zone, "");
    template.disclose_admission = settings.disclose_admission;
    template.spider_enabled = settings.spider;
    template.reading_window = settings.reading_window;
    let builder = {
        let directory = directory.clone();
        let cross_zone = cross_zone.clone();
        let owner = owner.clone();
        let collector = settings.collector;
        let db = db.clone();
        Box::new(move |user: &ZoneUser| -> HsResult<Arc<Station>> {
            let db = db.for_owner(&user.user);
            let mut cfg = template.clone();
            cfg.owner = user.did.clone();
            cfg.owner_name = user.name.clone();
            cfg.user = user.user.clone();
            // The collector role (§14) is the zone owner's.
            cfg.collector = collector && user.did == owner;
            cfg.agent = user.agent.clone();
            let contacts = CachedContacts::new(Box::new(MsgCenterContacts { owner: user.did.clone() }), Duration::from_secs(30));
            let station = Station::new(cfg, db, signer.clone(), directory.clone(), cross_zone.clone(), contacts, store.clone(), model.clone());
            station.set_notifier(Arc::new(homestation::notify::SystemNotify));
            station.set_wizard_model(wizard.clone());
            Ok(station)
        })
    };
    let mut host_cfg = HostConfig::new(&zone);
    host_cfg.zone_did = Some(zone_doc.id.to_string());
    host_cfg.zone_name = settings.zone_name.clone();
    host_cfg.owner_user = owner_user;
    host_cfg.default_feed = settings.default_feed.clone();
    host_cfg.zone_feed_writers = settings.zone_feed_writers.clone();
    let zone_feed = ZoneFeed::new(&db);
    let host = Host::new(host_cfg, directory, Arc::new(RuntimeAuth::new(Box::new(RuntimeAccounts), users.clone())), users, zone_feed, builder);
    host.set_garden_apps(Arc::new(homestation::garden::RuntimeGardenApps));
    {
        let host = host.clone();
        tokio::spawn(async move {
            loop {
                match load_zone_brand().await {
                    Ok(brand) => host.set_zone_brand(brand),
                    Err(e) => log::warn!("zone display settings unavailable: {e}"),
                }
                tokio::time::sleep(ZONE_BRAND_REFRESH).await;
            }
        });
    }
    match host.open_all().await {
        Ok(n) => log::info!("serving the HomeStations of {n} users of {zone}"),
        Err(e) => log::error!("opening user HomeStations: {e}"),
    }
    tokio::spawn(watch_contact_changes(host.clone()));
    tokio::spawn(host.clone().refresh_loop(USERS_REFRESH));
    if let Err(e) = serve(AppState { host, hub: None }, &format!("0.0.0.0:{HOMESTATION_SERVICE_PORT}")).await {
        log::error!("serve failed: {e}");
        std::process::exit(1);
    }
}

const ZONE_BRAND_REFRESH: Duration = Duration::from_secs(60);
const USERS_REFRESH: Duration = Duration::from_secs(60);

/// Message Center announces contact changes per owner; a burst is coalesced
/// and each affected HomeStation re-reads its relations once.
async fn watch_contact_changes(host: Arc<Host>) {
    let pattern = buckyos_api::CONTACT_CHANGED_EVENT_PATTERN.to_string();
    loop {
        let reader = match get_buckyos_api_runtime() {
            Ok(runtime) => match runtime.get_kevent_client().await {
                Ok(client) => client.create_event_reader(vec![pattern.clone()]).await.map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            },
            Err(e) => Err(e.to_string()),
        };
        let reader = match reader {
            Ok(reader) => reader,
            Err(e) => {
                log::warn!("contact change events unavailable: {e}");
                tokio::time::sleep(Duration::from_secs(30)).await;
                continue;
            }
        };
        loop {
            let event = match reader.pull_event(Some(60_000)).await {
                Ok(Some(event)) => event,
                Ok(None) => continue,
                Err(e) => {
                    log::warn!("contact change events interrupted: {e}");
                    break;
                }
            };
            let mut owners = std::collections::BTreeSet::new();
            owners.extend(event.data.get("owner").and_then(|v| v.as_str()).map(str::to_string));
            while let Ok(Some(more)) = reader.pull_event(Some(1_000)).await {
                owners.extend(more.data.get("owner").and_then(|v| v.as_str()).map(str::to_string));
            }
            for owner in owners {
                if let Ok(Some(station)) = host.station_for_did(&owner).await {
                    station.contacts_changed().await;
                }
            }
        }
        let _ = reader.close().await;
    }
}

/// The Zone's display name and icon: the administrator's settings over the ZoneDocument's candidates.
async fn load_zone_brand() -> Result<ZoneBrand, String> {
    let runtime = get_buckyos_api_runtime().map_err(|e| e.to_string())?;
    let client = runtime.get_system_config_client().await.map_err(|e| e.to_string())?;
    let settings = match client.get(ZONE_PRESENTATION_KEY).await {
        Ok(value) => serde_json::from_str::<ZonePresentationConfig>(&value.value).map_err(|e| e.to_string())?.fields(),
        Err(buckyos_api::SystemConfigError::KeyNotFound(_)) => ZonePresentationFields::default(),
        Err(e) => return Err(e.to_string()),
    };
    let document = runtime
        .get_zone_config()
        .and_then(|config| config.zone_document().ok())
        .map(|document| ZonePresentationFields::from_zone_document(&document))
        .unwrap_or_default();
    Ok(ZoneBrand { name: settings.display_name.or(document.display_name), icon: settings.icon.or(document.icon) })
}
