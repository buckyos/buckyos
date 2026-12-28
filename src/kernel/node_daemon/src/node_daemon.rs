use std::net::IpAddr;
use std::path::Path;
use std::process::exit;
use std::sync::{Arc, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use std::collections::{BTreeSet, HashMap};
use tokio::sync::RwLock;

use clap::ArgMatches;
use futures::prelude::*;
use log::*;
use named_store::NamedDataMgr;
use serde::Serialize;
use serde_json::{json, Value};

use buckyos_api::*;
use buckyos_kit::*;
use cyfs_dns_provider::SystemDnsLookup;
use cyfs_gateway_api::{SnClient, SnZoneInfoResp};
use jsonwebtoken::{DecodingKey, EncodingKey};
use name_client::*;
use name_lib::*;
use ndn_lib::*;
use package_lib::*;

use crate::active_server::*;
use crate::app_mgr::*;
use crate::app_sessions::AppSessions;
use crate::background_call::BackgroundCall;
use crate::boot::{
    build_boot_node_gateway_info, build_keep_tunnel_targets, dedup_keep_tunnel_targets,
    dev_boot_lan_tcp_direct_enabled,
    discover_oods_in_lan, ensure_cluster_route_map, extract_keep_tunnel_targets_from_gateway_info,
    merge_keep_tunnel_into_gateway_config, read_local_gateway_keep_tunnel_targets,
    merge_zone_locker_bypass_into_gateway_config, write_boot_node_gateway_config,
    write_boot_node_gateway_info, zone_locker_bypass_hosts, NodeRole,
};
use crate::domain::plan::SnNames;
use crate::domain::remote::LocalOwnerKey;
use crate::domain::runtime::{DomainRuntime, NodeFacts, RuntimeZone};
use crate::domain::service::{DnsServices, DomainService, IdentityCertificates};
use crate::finder::{add_discovered_device_cache, DiscoveredNode, NodeFinder};
use crate::gateway_name_provider::register_node_gateway_name_provider;
use crate::gateway_tunnel_probe::probe_key_tunnels_via_gateway;
use crate::kernel_mgr::*;
use crate::kevent_server::*;
use crate::local_app_mgr::LocalAppRunItem;
use crate::run_item::*;
use crate::run_plist::{begin_run_plist_batch, last_run_plist_update};
use crate::service_pkg::*;
use crate::sn_zone_info::{load_sn_zone_info, relay_node_for_keep_tunnel, save_sn_zone_info};
use crate::zone_boot_resolve::{
    boot_resolve_zone_document, install_local_owner_trust, register_zone_resolver_cache,
};
use thiserror::Error;

#[path = "static_web.rs"]
mod static_web;
use static_web::{StaticRoots, StaticWebRoutes};

#[derive(Error, Debug)]
enum NodeDaemonErrors {
    #[error("Failed due to reason: {0}")]
    ReasonError(String),
    #[error("Config file read error: {0}")]
    ReadConfigError(String),
    #[error("Config parser error: {0}")]
    ParserConfigError(String),
    #[error("SystemConfig Error: {0}")]
    SystemConfigError(String), //key
}

type Result<T> = std::result::Result<T, NodeDaemonErrors>;

const ENV_SYSTEM_CONFIG_STORE: &str = "BUCKYOS_SYSTEM_CONFIG_STORE";
const SYSTEM_CONFIG_STORE_KLOG: &str = "klog";
const KLOG_SERVICE_SETTINGS_KEY: &str = "services/klog-service/settings";
const KLOG_CLUSTER_ROUTE_PREFIX: &str = "/.cluster/klog";
const KLOG_CLUSTER_GATEWAY_ADDR: &str = "127.0.0.1:3180";
const KLOG_RAFT_ELECTION_TIMEOUT_MIN_MS: &str = "KLOG_RAFT_ELECTION_TIMEOUT_MIN_MS";
const KLOG_RAFT_ELECTION_TIMEOUT_MAX_MS: &str = "KLOG_RAFT_ELECTION_TIMEOUT_MAX_MS";
const KLOG_RAFT_HEARTBEAT_INTERVAL_MS: &str = "KLOG_RAFT_HEARTBEAT_INTERVAL_MS";
const KLOG_RAFT_INSTALL_SNAPSHOT_TIMEOUT_MS: &str = "KLOG_RAFT_INSTALL_SNAPSHOT_TIMEOUT_MS";
const KLOG_WRITE_QUORUM_ACK_MAX_AGE_MS: &str = "KLOG_WRITE_QUORUM_ACK_MAX_AGE_MS";
const KLOG_WRITE_QUORUM_ACK_WAIT_MS: &str = "KLOG_WRITE_QUORUM_ACK_WAIT_MS";
const KLOG_WRITE_QUORUM_ACK_POLL_MS: &str = "KLOG_WRITE_QUORUM_ACK_POLL_MS";
const ENV_DEV_KLOG_ADVERTISE_ADDR: &str = "BUCKYOS_DEV_KLOG_ADVERTISE_ADDR";
/// Opening the raft log and the state store comes before klog's RPC port; until the port is
/// up `ServicePkg` reports the process as stopped and would replace it.
const KLOG_START_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);
/// klog answers only with a quorum of OODs, which may start minutes apart. Shorter than the
/// 15 minutes the boot token lives.
const KLOG_SYSTEM_CONFIG_BOOT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10 * 60);

const PUBLISH_README: &str = include_str!("../../../rootfs/data/srv/publish/readme");
const SN_ZONE_INFO_REFRESH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(60 * 60);
const SN_ZONE_INFO_RETRY_BASE: std::time::Duration = std::time::Duration::from_secs(15);
const SN_ZONE_INFO_RETRY_MAX: std::time::Duration = std::time::Duration::from_secs(5 * 60);
/// A successful report is repeated with every device info update.
const SN_REPORT_RETRY_BASE: std::time::Duration = std::time::Duration::from_secs(30);
const SN_REPORT_RETRY_MAX: std::time::Duration = std::time::Duration::from_secs(2 * 60);

// Zone Document 的 Boot 阶段解析（resolve + accept 状态机、Last Known Good
// State、smooth upgrade 检查）在 zone_boot_resolve.rs，设计依据
// design/arch/BuckyOS Booting阶段 resolve-did-document的特殊处理说明.md。

async fn load_node_gateway_config(
    node_host_name: &str,
    buckyos_api_client: &SystemConfigClient,
) -> Result<Value> {
    let json_config_path = format!("{}_node_gateway.json", node_host_name);
    let json_config = std::fs::read_to_string(json_config_path);
    if json_config.is_ok() {
        let json_config = json_config.unwrap();
        let gateway_config = serde_json::from_str(json_config.as_str()).map_err(|err| {
            error!("parse DEBUG node gateway_config  failed! {}", err);
            return NodeDaemonErrors::SystemConfigError(
                "parse DEBUG node gateway_config failed!".to_string(),
            );
        })?;

        warn!(
            "Debug load node gateway_config from ./{}_node_gateway.json success!",
            node_host_name
        );
        return Ok(gateway_config);
    }

    let node_key = format!("nodes/{}/gateway_config", node_host_name);
    let get_result = buckyos_api_client
        .get(node_key.as_str())
        .await
        .map_err(|error| {
            error!(
                "get node gateway_config failed from system_config_service! {}",
                error
            );
            return NodeDaemonErrors::SystemConfigError(
                "get node gateway_config failed from system_config_service!".to_string(),
            );
        })?;

    let gateway_config = serde_json::from_str(&get_result.value).map_err(|err| {
        error!("parse node gateway_config failed! {}", err);
        return NodeDaemonErrors::SystemConfigError("parse gateway_config failed!".to_string());
    })?;

    Ok(gateway_config)
}

fn read_json_file(path: &Path) -> Option<Value> {
    serde_json::from_str(std::fs::read_to_string(path).ok()?.as_str()).ok()
}

async fn load_node_gateway_info(
    node_host_name: &str,
    buckyos_api_client: &SystemConfigClient,
) -> Result<Value> {
    let json_config_path = format!("{}_node_gateway_info.json", node_host_name);
    let json_config = std::fs::read_to_string(json_config_path);
    if json_config.is_ok() {
        let json_config = json_config.unwrap();
        let gateway_info = serde_json::from_str(json_config.as_str()).map_err(|err| {
            error!("parse DEBUG node gateway_info failed! {}", err);
            NodeDaemonErrors::SystemConfigError("parse DEBUG node gateway_info failed!".to_string())
        })?;

        warn!(
            "Debug load node gateway_info from ./{}_node_gateway_info.json success!",
            node_host_name
        );
        return Ok(gateway_info);
    }

    let node_key = format!("nodes/{}/gateway_info", node_host_name);
    let get_result = buckyos_api_client
        .get(node_key.as_str())
        .await
        .map_err(|error| {
            error!(
                "get node gateway_info failed from system_config_service! {}",
                error
            );
            NodeDaemonErrors::SystemConfigError(
                "get node gateway_info failed from system_config_service!".to_string(),
            )
        })?;

    let gateway_info = serde_json::from_str(&get_result.value).map_err(|err| {
        error!("parse node gateway_info failed! {}", err);
        NodeDaemonErrors::SystemConfigError("parse gateway_info failed!".to_string())
    })?;

    Ok(gateway_info)
}

fn resolve_static_dir_pkg_id(app_info: &serde_json::Map<String, Value>) -> Result<Option<String>> {
    let Some(dir_pkg_id) = app_info.get("dir_pkg_id").and_then(Value::as_str) else {
        return Ok(None);
    };

    let resolved_pkg_id = match app_info.get("dir_pkg_objid").and_then(Value::as_str) {
        Some(dir_pkg_objid) => {
            let obj_id = ObjId::new(dir_pkg_objid).map_err(|err| {
                NodeDaemonErrors::ReasonError(format!(
                    "invalid dir_pkg_objid {} for dir pkg {}: {}",
                    dir_pkg_objid, dir_pkg_id, err
                ))
            })?;
            PackageId::get_pkgid_with_objid(dir_pkg_id, Some(obj_id)).map_err(|err| {
                NodeDaemonErrors::ReasonError(format!(
                    "build exact pkg id for {} with objid {} failed: {}",
                    dir_pkg_id, dir_pkg_objid, err
                ))
            })?
        }
        None => {
            return Err(NodeDaemonErrors::ReasonError(format!(
                "static web app dir package {} is missing its Package Meta ObjectId",
                dir_pkg_id
            )))
        }
    };

    Ok(Some(resolved_pkg_id))
}

async fn index_static_dir_pkg_meta_from_named_store(
    pkg_env_path: &Path,
    resolved_pkg_id: &str,
    store_mgr: &NamedDataMgr,
) -> Result<bool> {
    let package_id = PackageId::parse(resolved_pkg_id).map_err(|err| {
        NodeDaemonErrors::ReasonError(format!(
            "parse static dir pkg id {} failed: {}",
            resolved_pkg_id, err
        ))
    })?;
    let Some(meta_obj_id_str) = package_id.objid.as_deref() else {
        return Ok(false);
    };

    let meta_obj_id = ObjId::new(meta_obj_id_str).map_err(|err| {
        NodeDaemonErrors::ReasonError(format!(
            "parse static dir pkg objid {} failed: {}",
            meta_obj_id_str, err
        ))
    })?;
    let pkg_meta_str = store_mgr.get_object(&meta_obj_id).await.map_err(|err| {
        NodeDaemonErrors::ReasonError(format!(
            "load static dir pkg meta {} from named store failed: {}",
            meta_obj_id, err
        ))
    })?;
    let pkg_meta = PackageMeta::from_str(pkg_meta_str.as_str()).or_else(|_| {
        let pkg_meta_json = serde_json::from_str::<Value>(pkg_meta_str.as_str())
            .or_else(|_| load_named_object_from_obj_str(pkg_meta_str.as_str()))
            .map_err(|err| {
                NodeDaemonErrors::ReasonError(format!(
                    "parse static dir pkg meta {} from named store failed: {}",
                    meta_obj_id, err
                ))
            })?;
        serde_json::from_value::<PackageMeta>(pkg_meta_json).map_err(|err| {
            NodeDaemonErrors::ReasonError(format!(
                "decode static dir pkg meta {} failed: {}",
                meta_obj_id, err
            ))
        })
    })?;

    if pkg_meta.name != package_id.name {
        return Err(NodeDaemonErrors::ReasonError(format!(
            "static dir PackageMeta name {} does not match exact PackageId name {}",
            pkg_meta.name, package_id.name
        )));
    }
    let meta_obj_id_string = meta_obj_id.to_string();
    let indexed_pkg_meta_str = serde_json::to_string(&pkg_meta).map_err(|err| {
        NodeDaemonErrors::ReasonError(format!(
            "serialize indexed static dir pkg meta {} failed: {}",
            meta_obj_id, err
        ))
    })?;

    std::fs::create_dir_all(pkg_env_path.join("pkgs")).map_err(|err| {
        NodeDaemonErrors::ReasonError(format!(
            "create pkg env meta db dir {} failed: {}",
            pkg_env_path.join("pkgs").display(),
            err
        ))
    })?;

    let meta_db =
        MetaIndexDb::create_or_open(pkg_env_path.join("pkgs/meta_index.db")).map_err(|err| {
            NodeDaemonErrors::ReasonError(format!(
                "open pkg env meta db for {} failed: {}",
                resolved_pkg_id, err
            ))
        })?;
    meta_db
        .add_pkg_meta(
            meta_obj_id_string.as_str(),
            indexed_pkg_meta_str.as_str(),
            pkg_meta.author.as_str(),
            None,
        )
        .map_err(|err| {
            NodeDaemonErrors::ReasonError(format!(
                "insert static dir pkg meta {} into env db failed: {}",
                meta_obj_id, err
            ))
        })?;
    meta_db
        .set_pkg_version(
            pkg_meta.name.as_str(),
            pkg_meta.author.as_str(),
            pkg_meta.version.as_str(),
            meta_obj_id_string.as_str(),
            pkg_meta.version_tag.as_deref(),
        )
        .map_err(|err| {
            NodeDaemonErrors::ReasonError(format!(
                "set static dir pkg version for {} in env db failed: {}",
                resolved_pkg_id, err
            ))
        })?;

    Ok(true)
}

async fn index_static_dir_pkg_meta_from_current_named_store(
    pkg_env_path: &Path,
    resolved_pkg_id: &str,
) -> Result<bool> {
    let package_id = PackageId::parse(resolved_pkg_id).map_err(|err| {
        NodeDaemonErrors::ReasonError(format!(
            "parse static dir pkg id {} failed: {}",
            resolved_pkg_id, err
        ))
    })?;
    if package_id.objid.is_none() {
        return Ok(false);
    }

    let runtime = get_buckyos_api_runtime().map_err(|err| {
        NodeDaemonErrors::ReasonError(format!(
            "buckyos runtime is not initialized when indexing {}: {}",
            resolved_pkg_id, err
        ))
    })?;
    let store_mgr = runtime.get_local_named_store().await.map_err(|err| {
        NodeDaemonErrors::ReasonError(format!(
            "get named store for static dir pkg {} failed: {}",
            resolved_pkg_id, err
        ))
    })?;

    index_static_dir_pkg_meta_from_named_store(pkg_env_path, resolved_pkg_id, &store_mgr).await
}

#[derive(Default)]
struct StaticDirPkgs {
    roots: StaticRoots,
    failures: HashMap<String, String>,
    // cyfs-gateway skips a dir server whose root is missing, so an installed or repaired pkg is
    // only served after a reload.
    installed_any: bool,
}

async fn ensure_node_gateway_dir_pkgs_installed_in_env(
    pkg_env_path: &Path,
    node_gateway_info: &Value,
) -> StaticDirPkgs {
    let mut pkgs = StaticDirPkgs::default();
    let Some(app_info_map) = node_gateway_info.get("app_info").and_then(Value::as_object) else {
        return pkgs;
    };

    let mut pkg_env = new_package_env(pkg_env_path.to_path_buf());
    let mut checked_pkg_ids = std::collections::HashSet::new();

    for (host, app_entry) in app_info_map {
        let Some(app_info) = app_entry.as_object() else {
            continue;
        };
        let app_id = app_info
            .get("app_id")
            .and_then(Value::as_str)
            .unwrap_or(host.as_str());
        let resolved_pkg_id = match resolve_static_dir_pkg_id(app_info) {
            Ok(Some(pkg_id)) => pkg_id,
            Ok(None) => continue,
            Err(err) => {
                error!(
                    "resolve static web dir pkg for app {} failed: {}",
                    app_id, err
                );
                continue;
            }
        };

        if !checked_pkg_ids.insert(resolved_pkg_id.clone()) {
            continue;
        };

        let friendly_path =
            pkg_env_path.join(PackageId::get_pkg_id_unique_name(resolved_pkg_id.as_str()));
        match pkg_env.load(resolved_pkg_id.as_str()).await {
            Ok(media_info) if friendly_path.is_dir() => {
                info!(
                    "static web dir pkg {} for app {} already installed at {}",
                    resolved_pkg_id,
                    app_id,
                    media_info.full_path.display()
                );
                pkgs.roots.insert(resolved_pkg_id, media_info.full_path);
                continue;
            }
            Ok(_) => {
                info!(
                    "static web dir pkg {} for app {} friendly path {} is missing, will repair",
                    resolved_pkg_id,
                    app_id,
                    friendly_path.display()
                );
            }
            Err(err) => {
                info!(
                    "static web dir pkg {} for app {} is missing or stale, will install: {}",
                    resolved_pkg_id, app_id, err
                );
            }
        }

        match index_static_dir_pkg_meta_from_current_named_store(
            pkg_env_path,
            resolved_pkg_id.as_str(),
        )
        .await
        {
            Ok(true) => {
                info!(
                    "indexed static web dir pkg meta {} for app {} from named store",
                    resolved_pkg_id, app_id
                );
            }
            Ok(false) => {}
            Err(err) => {
                warn!(
                    "index static web dir pkg meta {} for app {} from named store failed, will continue install: {}",
                    resolved_pkg_id, app_id, err
                );
            }
        }

        match pkg_env
            .install_pkg(resolved_pkg_id.as_str(), true, false)
            .await
        {
            Ok(meta_obj_id) => {
                info!(
                    "installed static web dir pkg {} for app {} with meta obj id {}",
                    resolved_pkg_id, app_id, meta_obj_id
                );
            }
            Err(PkgError::PackageAlreadyInstalled(_)) => {
                info!(
                    "static web dir pkg {} for app {} is already installed",
                    resolved_pkg_id, app_id
                );
            }
            Err(err) => {
                let failure = format!(
                    "install static web dir pkg {} for app {} failed: {}",
                    resolved_pkg_id, app_id, err
                );
                error!("{failure}");
                pkgs.failures.insert(resolved_pkg_id, failure);
                continue;
            }
        }

        let media_info = match pkg_env.load(resolved_pkg_id.as_str()).await {
            Ok(media_info) => media_info,
            Err(err) => {
                let failure = format!(
                    "load static web dir pkg {} for app {} after install failed: {}",
                    resolved_pkg_id, app_id, err
                );
                error!("{failure}");
                pkgs.failures.insert(resolved_pkg_id, failure);
                continue;
            }
        };

        if !friendly_path.is_dir() {
            let failure = format!(
                "static web dir pkg {} for app {} friendly path {} is missing after install",
                resolved_pkg_id,
                app_id,
                friendly_path.display()
            );
            error!("{failure}");
            pkgs.failures.insert(resolved_pkg_id, failure);
            continue;
        }
        pkgs.roots.insert(resolved_pkg_id, media_info.full_path);
        pkgs.installed_any = true;
    }

    pkgs
}

// What this round did for each static web App: a package failure is only its own, and a gateway
// that could not be reloaded still serves what it was serving. `None`: nothing new to report.
fn static_web_outcome(
    host: &str,
    app: &serde_json::Map<String, Value>,
    failures: &HashMap<String, String>,
    gateway: std::result::Result<(), &str>,
    served: &StaticWebRoutes,
) -> Option<std::result::Result<(), String>> {
    let failure = match resolve_static_dir_pkg_id(app) {
        Ok(Some(pkg_id)) => failures.get(&pkg_id).cloned(),
        Ok(None) => return None,
        Err(err) => Some(err.to_string()),
    };
    match (failure, gateway) {
        (Some(failure), _) => Some(Err(failure)),
        (None, Ok(())) => Some(Ok(())),
        (None, Err(_)) if served.serves(host, app) => None,
        (None, Err(message)) => Some(Err(message.to_string())),
    }
}

async fn publish_static_web_deployment_evidence(
    node_gateway_info: &Value,
    client: &SystemConfigClient,
    node_id: &str,
    failures: &HashMap<String, String>,
    gateway: std::result::Result<&str, &str>,
    served: &StaticWebRoutes,
) {
    let Some(app_info) = node_gateway_info.get("app_info").and_then(Value::as_object) else {
        return;
    };
    let now = buckyos_get_unix_timestamp();
    for (host, entry) in app_info {
        let Some(entry) = entry.as_object() else {
            continue;
        };
        let Some(dir_pkg_id) = entry.get("dir_pkg_id").and_then(Value::as_str) else {
            continue;
        };
        let Some(outcome) =
            static_web_outcome(host, entry, failures, gateway.map(|_| ()), served)
        else {
            continue;
        };
        let ready_at = if outcome.is_ok() { now } else { 0 };
        let Some(app_instance_id) = entry.get("app_instance_id").and_then(Value::as_str) else {
            continue;
        };
        let Some(deployment_value) = entry.get("deployment") else {
            continue;
        };
        let Ok(deployment) = serde_json::from_value::<DeploymentIdentity>(deployment_value.clone())
        else {
            continue;
        };
        let content_id = entry
            .get("dir_pkg_objid")
            .and_then(Value::as_str)
            .unwrap_or(dir_pkg_id)
            .to_string();
        let evidence = StaticWebDeploymentEvidence {
            deployment,
            node_id: node_id.to_string(),
            content_id,
            gateway_config_generation: gateway.unwrap_or_default().to_string(),
            materialized_at: ready_at,
            gateway_ready_at: ready_at,
            observed_at: now,
            expires_at: now.saturating_add(90),
            deployment_error: outcome.err().map(|message| DeploymentError {
                code: "static_web_materialization_failed".to_string(),
                message,
                detail: None,
            }),
        };
        if let Ok(raw) = serde_json::to_string(&evidence) {
            let key = format!("services/{app_instance_id}/static_evidence/{node_id}");
            if let Err(error) = client.set(&key, &raw).await {
                warn!("publish static web deployment evidence `{key}` failed: {error}");
            }
        }
    }
}

async fn ensure_node_gateway_dir_pkgs_installed(
    node_gateway_info: &Value,
) -> StaticDirPkgs {
    ensure_node_gateway_dir_pkgs_installed_in_env(
        get_buckyos_system_bin_dir().as_path(),
        node_gateway_info,
    )
    .await
}

async fn load_node_config(
    node_host_name: &str,
    buckyos_api_client: &SystemConfigClient,
) -> Result<NodeConfig> {
    let json_config_path = format!("{}_node_config.json", node_host_name);
    let json_config = std::fs::read_to_string(json_config_path);
    if json_config.is_ok() {
        let json_config = json_config.unwrap();
        let node_config = serde_json::from_str(json_config.as_str()).map_err(|err| {
            error!("parse DEBUG node config failed! {}", err);
            return NodeDaemonErrors::SystemConfigError(
                "parse DEBUG node config failed!".to_string(),
            );
        })?;

        warn!(
            "Debug load node config from ./{}_node_config.json success!",
            node_host_name
        );
        return Ok(node_config);
    }

    let node_key = format!("nodes/{}/config", node_host_name);
    let get_result = buckyos_api_client
        .get(node_key.as_str())
        .await
        .map_err(|error| {
            error!("get node config failed from etcd! {}", error);
            return NodeDaemonErrors::SystemConfigError(
                "get node config failed from system_config_service!".to_string(),
            );
        })?;

    let node_config = serde_json::from_str(&get_result.value).map_err(|err| {
        error!("parse node config failed! {}", err);
        return NodeDaemonErrors::SystemConfigError("parse node config failed!".to_string());
    })?;

    Ok(node_config)
}

//node_daemon的系统升级流程有2种 （所有的升级都是非强制的）
//1. 在首次使用时，尝试升级到最新版本，比较适合一些硬件用户，在恢复出厂设置后，依旧可以在使用前将系统升级到最新版本，减少后续版本迁移的负担
//2. 常规升级，repo-server先从源获得新版本的index-db和已安装Pkg的chunk,然后任意node上的node_daemon都会触发升级
//    注意升级是zone级别的，这意味着用户对升级和系统的版本控制只会通过repo-server的settings来控制
//    在非开发模式下，各个node上的软件版本需无条件保持与repo-server的设置一致。
async fn do_boot_upgreade() -> std::result::Result<(), String> {
    //TODO:
    Ok(())
}

async fn load_zone_peer_devices(
    self_node_id: &str,
    system_config_client: &SystemConfigClient,
) -> HashMap<String, DeviceInfo> {
    let mut peers: HashMap<String, DeviceInfo> = HashMap::new();
    let names = match system_config_client.list("devices").await {
        Ok(names) => names,
        Err(err) => {
            warn!("list zone devices for network observation failed: {}", err);
            return peers;
        }
    };
    for name in names {
        if name == self_node_id {
            continue;
        }
        let key = format!("devices/{}/info", name);
        match system_config_client.get(key.as_str()).await {
            Ok(value) => match serde_json::from_str::<DeviceInfo>(value.value.as_str()) {
                Ok(info) => {
                    peers.insert(name, info);
                }
                Err(err) => {
                    warn!("parse peer device_info {} failed: {}", key, err);
                }
            },
            Err(err) => {
                warn!("read peer device_info {} failed: {}", key, err);
            }
        }
    }
    peers
}

async fn populate_network_observation(
    observer: &mut NetworkObserver,
    device_info: &mut DeviceInfo,
    system_config_client: &SystemConfigClient,
) {
    let peers =
        load_zone_peer_devices(device_info.device_doc.name.as_str(), system_config_client).await;
    let mut observation = observer
        .observe(&device_info.device_doc, &device_info.all_ip, &peers)
        .await;

    // Augment the TCP-level direct probes with cyfs-gateway tunnel_mgr's
    // view of the same peers, so consumers can see end-to-end RTCP tunnel
    // health (keep_tunnel/business_connect/fresh_probe) instead of only a
    // raw TCP connect result. Best-effort; silently skipped when the
    // gateway control endpoint is not yet reachable (e.g. boot phase).
    let zone_host = device_info
        .device_doc
        .zone_did
        .as_ref()
        .map(|did| did.to_host_name());
    let gateway_probes = probe_key_tunnels_via_gateway(
        device_info.device_doc.name.as_str(),
        zone_host.as_deref(),
        &peers,
    )
    .await;
    if !gateway_probes.is_empty() {
        observation.direct_probe.extend(gateway_probes);
        observation.direct_probe.sort_by(|a, b| {
            (a.target_node.as_deref(), a.kind.as_deref())
                .cmp(&(b.target_node.as_deref(), b.kind.as_deref()))
        });
    }

    match serde_json::to_value(&observation) {
        Ok(value) => {
            device_info
                .device_doc
                .extra_info
                .insert(NETWORK_OBSERVATION_KEY.to_string(), value);
        }
        Err(err) => {
            warn!("serialize network_observation failed: {}", err);
        }
    }
}

async fn update_device_info_checked(
    device_info: &DeviceInfo,
    syste_config_client: &SystemConfigClient,
) -> SytemConfigResult<()> {
    let device_key = format!("devices/{}/info", device_info.name.as_str());
    #[cfg(windows)]
    let device_info = {
        let mut report = device_info.clone();
        let sampling = tokio::task::spawn_blocking(crate::windows_storage::collect);
        if let Ok(Ok(volumes)) =
            tokio::time::timeout(std::time::Duration::from_secs(1), sampling).await
        {
            report
                .device_doc
                .extra_info
                .insert(STORAGE_VOLUMES_KEY.into(), json!(volumes));
        }
        report
    };
    let device_info_str = serde_json::to_string(&device_info).unwrap();
    syste_config_client
        .set(device_key.as_str(), device_info_str.as_str())
        .await?;
    info!(
        "update {} info to system_config success!",
        device_info.name.as_str()
    );
    Ok(())
}

async fn update_device_info(device_info: &DeviceInfo, syste_config_client: &SystemConfigClient) {
    if let Err(err) = update_device_info_checked(device_info, syste_config_client).await {
        error!("update device info to system_config failed! {}", err);
    }
}

async fn register_boot_device(
    device_doc_jwt: &str,
    device_doc: &DeviceDocument,
    system_config_client: &SystemConfigClient,
) -> std::result::Result<(), String> {
    let device_doc_key = format!("devices/{}/doc", device_doc.name.as_str());
    retry_system_config_boot(
        "register device document",
        SYSTEM_CONFIG_BOOT_TIMEOUT,
        SYSTEM_CONFIG_REQUEST_TIMEOUT,
        || system_config_client.set(device_doc_key.as_str(), device_doc_jwt),
    )
    .await?;
    info!(
        "register {} device doc to system_config success!",
        device_doc.name.as_str()
    );

    let mut device_info = DeviceInfo::from_device_doc(device_doc);
    device_info
        .auto_fill_by_system_info()
        .await
        .map_err(|err| format!("auto fill device info failed! {}", err))?;
    let mut boot_observer = NetworkObserver::new(NetworkObserverConfig::default());
    populate_network_observation(&mut boot_observer, &mut device_info, system_config_client).await;
    retry_system_config_boot(
        "register device info",
        SYSTEM_CONFIG_BOOT_TIMEOUT,
        SYSTEM_CONFIG_REQUEST_TIMEOUT,
        || update_device_info_checked(&device_info, system_config_client),
    )
    .await
}

static KEVENT_SERVICE: OnceLock<Arc<kevent::KEventService>> = OnceLock::new();

fn get_kevent_service(source_node: &str) -> Arc<kevent::KEventService> {
    KEVENT_SERVICE
        .get_or_init(|| Arc::new(kevent::KEventService::new(source_node.to_string())))
        .clone()
}

/// Body of the `/devices/{name}/info` event.
///
/// The full `DeviceInfo` is written to system_config immediately before this is
/// published, and every consumer reads the record from there, so the event only
/// has to say which device changed. Carrying the whole record instead overflows
/// the kevent slot (`SLOT_DATA_SIZE`), and the flattened DID document would put
/// key material on a bus any local process can drain.
#[derive(Serialize)]
struct DeviceInfoChangedEvent<'a> {
    name: &'a str,
    id: &'a DID,
    device_type: &'a str,
    owner: &'a DID,
    #[serde(skip_serializing_if = "Option::is_none")]
    zone_did: Option<&'a DID>,
    #[serde(skip_serializing_if = "Option::is_none")]
    net_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    version_seq: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    state: Option<&'a str>,
    update_time: u64,
}

impl<'a> DeviceInfoChangedEvent<'a> {
    fn from_device_info(device_info: &'a DeviceInfo) -> Self {
        let doc = &device_info.device_doc;
        Self {
            name: doc.name.as_str(),
            id: &doc.id,
            device_type: doc.device_type.as_str(),
            owner: &doc.owner,
            zone_did: doc.zone_did.as_ref(),
            net_id: doc.net_id.as_deref(),
            version_seq: doc.version_seq,
            state: device_info.state.as_deref(),
            update_time: device_info.update_time,
        }
    }
}

async fn publish_device_info_kevent(device_info: &DeviceInfo) {
    let Some(service) = KEVENT_SERVICE.get() else {
        warn!(
            "kevent service not initialized, skip publishing device info for {}",
            device_info.name.as_str()
        );
        return;
    };
    let eventid = format!("/devices/{}/info", device_info.name.as_str());
    let event_data =
        serde_json::to_value(DeviceInfoChangedEvent::from_device_info(device_info)).unwrap();

    if let Err(err) = service
        .publish_local_global(eventid.as_str(), event_data)
        .await
    {
        warn!(
            "publish device info kevent failed for {}: {}",
            device_info.name.as_str(),
            err
        );
    } else {
        info!(
            "published device info kevent: device={}, eventid={}",
            device_info.name.as_str(),
            eventid
        );
    }
}

fn device_info_report_ip(device_info: &DeviceInfo) -> String {
    if let Some(ip) = device_info.all_ip.first() {
        return ip.to_string();
    }
    if let Some(ip) = device_info.ips.first() {
        return ip.to_string();
    }
    "127.0.0.1".to_string()
}

//if register OK then return sn's real URL for this user
async fn report_ood_info_to_sn(
    device_info: &DeviceInfo,
    device_private_key: &EncodingKey,
    zone_config: &ZoneDocument,
) -> std::result::Result<(), String> {
    let device_doc = &device_info.device_doc;
    let Some(sn_url) = sn_api_url_for_device(device_doc, zone_config) else {
        return Ok(());
    };

    if zone_config
        .oods
        .iter()
        .find(|ood| ood.name == device_info.name)
        .is_none()
    {
        error!("this device is not in zone's ood list!");
        return Err(String::from("this device is not in zone's ood list!"));
    }

    let owner_did = zone_config.owner.clone();
    if !owner_did.is_valid() {
        error!("zone config owner_did is not set!");
        return Err(String::from("zone config owner_did is not set!"));
    }

    let (device_key_did, device_token_jwt) =
        generate_sn_device_credentials(device_doc, device_private_key, zone_config)?;

    let device_info_value = serde_json::to_value(device_info)
        .map_err(|err| format!("serialize device info failed: {}", err))?;
    let req = SnDeviceOnlineReportReq {
        device_name: device_info.name.clone(),
        device_did: Some(device_key_did),
        device_ip: device_info_report_ip(device_info),
        device_info: device_info_value,
        endpoints: Vec::new(),
        report_seq: None,
        ttl: None,
    };
    sn_update_device_online(sn_url.as_str(), device_token_jwt, req)
        .await
        .map_err(|err| format!("update device online info to sn failed: {}", err))?;

    info!(
        "update {}'s info to sn {} success!",
        device_info.name.as_str(),
        sn_url.as_str()
    );
    Ok(())
}

fn ood_device_names(zone_document: &ZoneDocument) -> Vec<String> {
    zone_document
        .oods
        .iter()
        .filter(|ood| ood.node_type.is_ood())
        .map(|ood| ood.name.clone())
        .collect()
}

fn first_ood_name(zone_document: &ZoneDocument) -> Option<&str> {
    zone_document
        .oods
        .iter()
        .find(|ood| ood.node_type.is_ood())
        .map(|ood| ood.name.as_str())
}

fn is_first_ood(zone_document: &ZoneDocument, device_name: &str) -> bool {
    first_ood_name(zone_document)
        .map(|first_ood| first_ood == device_name)
        .unwrap_or(false)
}

async fn missing_ood_device_infos(
    zone_document: &ZoneDocument,
    system_config_client: &SystemConfigClient,
) -> Vec<String> {
    let mut missing = Vec::new();
    for ood_name in ood_device_names(zone_document) {
        let info_key = format!("devices/{}/info", ood_name);
        match system_config_client.get(info_key.as_str()).await {
            Ok(value) => match serde_json::from_str::<DeviceInfo>(value.value.as_str()) {
                Ok(device_info) => {
                    if device_info.name != ood_name && device_info.device_doc.name != ood_name {
                        warn!(
                            "OOD device_info {} has mismatched name: info.name={}, doc.name={}",
                            info_key,
                            device_info.name.as_str(),
                            device_info.device_doc.name.as_str()
                        );
                        missing.push(ood_name);
                    }
                }
                Err(err) => {
                    warn!("parse OOD device_info {} failed: {}", info_key, err);
                    missing.push(ood_name);
                }
            },
            Err(SystemConfigError::KeyNotFound(_)) => {
                missing.push(ood_name);
            }
            Err(err) => {
                warn!("read OOD device_info {} failed: {}", info_key, err);
                missing.push(ood_name);
            }
        }
    }
    missing
}

async fn wait_ood_device_infos_before_boot_schedule(
    zone_document: &ZoneDocument,
    system_config_client: &SystemConfigClient,
) {
    let ood_names = ood_device_names(zone_document);
    if ood_names.len() <= 1 {
        return;
    }

    loop {
        let missing = missing_ood_device_infos(zone_document, system_config_client).await;
        if missing.is_empty() {
            info!(
                "all OOD device_info updated before boot schedule: {:?}",
                ood_names
            );
            return;
        }
        warn!(
            "wait OOD device_info before boot schedule, missing={:?}, expected={:?}",
            missing, ood_names
        );
        tokio::time::sleep(tokio::time::Duration::from_secs(5)).await;
    }
}

async fn do_boot_schedule() -> std::result::Result<(), String> {
    let scheduler_pkg = ServicePkg::new("scheduler".to_string(), get_buckyos_system_bin_dir());
    if !scheduler_pkg.try_load().await {
        error!("load scheduler pkg failed!");
        return Err(String::from("load scheduler pkg failed!"));
    }

    let params = vec!["--boot".to_string()];
    let start_result = scheduler_pkg.start(Some(&params)).await.map_err(|err| {
        error!("start scheduler pkg failed! {}", err);
        return String::from("start scheduler pkg failed!");
    })?;

    if start_result == 0 {
        info!("boot run scheduler pkg success!");
        Ok(())
    } else {
        error!("boot run run scheduler pkg failed!");
        Err(String::from("run scheduler pkg failed!"))
    }
}

const SYSTEM_CONFIG_BOOT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);
const SYSTEM_CONFIG_REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

async fn retry_system_config_boot<T, F, Fut>(
    operation: &str,
    timeout: std::time::Duration,
    request_timeout: std::time::Duration,
    mut request: F,
) -> std::result::Result<T, String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = SytemConfigResult<T>>,
{
    let deadline = tokio::time::Instant::now() + timeout;
    let mut delay = std::time::Duration::from_millis(200);
    let mut attempts = 0;
    let mut last_error = "no RPC attempt completed".to_string();
    while tokio::time::Instant::now() < deadline {
        attempts += 1;
        let request_deadline = deadline.min(tokio::time::Instant::now() + request_timeout);
        match tokio::time::timeout_at(request_deadline, request()).await {
            Ok(Ok(value)) => return Ok(value),
            Ok(Err(
                error @ (SystemConfigError::Timeout(_) | SystemConfigError::TransportError(_)),
            )) => {
                last_error = error.to_string();
            }
            Ok(Err(error)) => return Err(format!("system-config {operation} failed: {error}")),
            Err(_) => last_error = "RPC request timed out".to_string(),
        }
        if tokio::time::Instant::now() >= deadline {
            break;
        }
        warn!("system-config {operation} attempt {attempts} failed: {last_error}; retrying");
        tokio::time::sleep_until(deadline.min(tokio::time::Instant::now() + delay)).await;
        delay = (delay * 2).min(std::time::Duration::from_secs(2));
    }
    Err(format!(
        "system-config {operation} timed out after {timeout:?} ({attempts} attempts): {last_error}"
    ))
}

async fn wait_system_config_ready(
    client: &SystemConfigClient,
    timeout: std::time::Duration,
    request_timeout: std::time::Duration,
) -> std::result::Result<(), String> {
    retry_system_config_boot("RPC readiness", timeout, request_timeout, || async {
        match client.get("boot/config").await {
            Ok(_) | Err(SystemConfigError::KeyNotFound(_)) => Ok(()),
            Err(error) => Err(error),
        }
    })
    .await
}

/// Without a klog quorum system-config answers, but with errors of any kind; all of them are
/// "not ready yet" until `timeout`. `keep_services` restarts what exited while waiting.
async fn wait_klog_system_config_ready<F, Fut>(
    client: &SystemConfigClient,
    timeout: std::time::Duration,
    request_timeout: std::time::Duration,
    mut keep_services: F,
) -> std::result::Result<(), String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = std::result::Result<(), String>>,
{
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let attempt = SYSTEM_CONFIG_BOOT_TIMEOUT
            .min(deadline.saturating_duration_since(tokio::time::Instant::now()));
        let error = match wait_system_config_ready(client, attempt, request_timeout).await {
            Ok(()) => return Ok(()),
            Err(error) => error,
        };
        if tokio::time::Instant::now() >= deadline {
            return Err(format!("klog-backed {error}"));
        }
        warn!("klog-backed system-config is not ready, wait for a quorum of OODs: {error}");
        if let Err(error) = keep_services().await {
            warn!("keep klog-backed system-config running failed: {error}");
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
}

fn system_config_store_is_klog() -> bool {
    std::env::var(ENV_SYSTEM_CONFIG_STORE)
        .map(|value| value.trim().eq_ignore_ascii_case(SYSTEM_CONFIG_STORE_KLOG))
        .unwrap_or(false)
}

fn build_klog_gateway_admin_target(ood_name: &str) -> String {
    format!(
        "http://{}{}/{}/admin",
        KLOG_CLUSTER_GATEWAY_ADDR, KLOG_CLUSTER_ROUTE_PREFIX, ood_name
    )
}

fn build_klog_join_targets(this_node_name: &str, ood_names: &[String]) -> Vec<String> {
    let mut targets = Vec::new();
    let mut seen = Vec::new();
    for ood_name in ood_names {
        if ood_name == this_node_name || seen.iter().any(|name| name == ood_name) {
            continue;
        }
        seen.push(ood_name.clone());
        targets.push(build_klog_gateway_admin_target(ood_name));
    }
    targets
}

fn detect_lan_advertise_addr() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    let ip_addr = socket.local_addr().ok()?.ip();

    if ip_addr.is_loopback() || ip_addr.is_unspecified() {
        None
    } else {
        Some(ip_addr.to_string())
    }
}

fn dev_klog_advertise_addr_override_from_env(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
}

fn resolve_klog_advertise_addr() -> String {
    resolve_klog_advertise_addr_inner(
        dev_boot_lan_tcp_direct_enabled(),
        std::env::var(ENV_DEV_KLOG_ADVERTISE_ADDR).ok().as_deref(),
        detect_lan_advertise_addr(),
    )
}

fn resolve_klog_advertise_addr_inner(
    prefer_tcp_direct: bool,
    dev_override: Option<&str>,
    detected_lan_addr: Option<String>,
) -> String {
    if prefer_tcp_direct {
        // DEV tcp_direct 模式绕过 gateway proxy 的 RTCP 链路，raft 成员必须看到彼此
        // 在 VM/LAN 中可达的地址。显式 override 用于无默认外网路由、自动探测失效的环境。
        if let Some(addr) = dev_klog_advertise_addr_override_from_env(dev_override) {
            info!(
                "dev tcp_direct klog advertise addr resolved from {} to {}",
                ENV_DEV_KLOG_ADVERTISE_ADDR, addr
            );
            return addr;
        }

        // 默认模式仍发布 loopback，避免改变单机 devtest 和正式网关代理路径。
        if let Some(lan_addr) = detected_lan_addr {
            info!(
                "dev tcp_direct klog advertise addr resolved to {}",
                lan_addr
            );
            return lan_addr;
        }

        warn!(
            "dev tcp_direct klog advertise addr fallback to 127.0.0.1; set {} to force a LAN address",
            ENV_DEV_KLOG_ADVERTISE_ADDR
        );
    }

    "127.0.0.1".to_string()
}

fn insert_klog_raft_settings_env(
    env_vars: &mut HashMap<String, String>,
    settings: Option<&KLogBuckyosSettings>,
) {
    // The canonical runtime knob lives in services/klog-service/settings.raft.
    // node-daemon still launches klog via env, so bridge those fields to the
    // KLOG_RAFT_* keys that klog-daemon already validates and applies.
    let Some(raft) = settings.and_then(|settings| settings.raft.as_ref()) else {
        return;
    };

    if let Some(value) = raft.election_timeout_min_ms {
        env_vars.insert(
            KLOG_RAFT_ELECTION_TIMEOUT_MIN_MS.to_string(),
            value.to_string(),
        );
    }
    if let Some(value) = raft.election_timeout_max_ms {
        env_vars.insert(
            KLOG_RAFT_ELECTION_TIMEOUT_MAX_MS.to_string(),
            value.to_string(),
        );
    }
    if let Some(value) = raft.heartbeat_interval_ms {
        env_vars.insert(
            KLOG_RAFT_HEARTBEAT_INTERVAL_MS.to_string(),
            value.to_string(),
        );
    }
    if let Some(value) = raft.install_snapshot_timeout_ms {
        env_vars.insert(
            KLOG_RAFT_INSTALL_SNAPSHOT_TIMEOUT_MS.to_string(),
            value.to_string(),
        );
    }
}

fn insert_klog_write_settings_env(
    env_vars: &mut HashMap<String, String>,
    settings: Option<&KLogBuckyosSettings>,
) {
    let Some(write) = settings.and_then(|settings| settings.write.as_ref()) else {
        return;
    };

    if let Some(value) = write.quorum_ack_max_age_ms {
        env_vars.insert(
            KLOG_WRITE_QUORUM_ACK_MAX_AGE_MS.to_string(),
            value.to_string(),
        );
    }
    if let Some(value) = write.quorum_ack_wait_ms {
        env_vars.insert(KLOG_WRITE_QUORUM_ACK_WAIT_MS.to_string(), value.to_string());
    }
    if let Some(value) = write.quorum_ack_poll_ms {
        env_vars.insert(KLOG_WRITE_QUORUM_ACK_POLL_MS.to_string(), value.to_string());
    }
}

async fn load_klog_buckyos_settings(
    system_config_client: &SystemConfigClient,
) -> KLogBuckyosSettings {
    match system_config_client.get(KLOG_SERVICE_SETTINGS_KEY).await {
        Ok(value) => parse_klog_buckyos_settings(&value.value, KLOG_SERVICE_SETTINGS_KEY)
            .unwrap_or_else(|| fallback_klog_buckyos_settings_from_boot_template("parse failed")),
        Err(SystemConfigError::KeyNotFound(_)) => {
            fallback_klog_buckyos_settings_from_boot_template("settings key not found")
        }
        Err(err) => {
            warn!(
                "load {} failed while preparing klog env: {}",
                KLOG_SERVICE_SETTINGS_KEY, err
            );
            fallback_klog_buckyos_settings_from_boot_template("system-config unavailable")
        }
    }
}

fn fallback_klog_buckyos_settings_from_boot_template(reason: &str) -> KLogBuckyosSettings {
    let settings = load_klog_buckyos_settings_from_boot_template();
    info!(
        "use boot template klog settings while preparing klog env: reason={}",
        reason
    );
    settings
}

fn parse_klog_buckyos_settings(raw: &str, source: &str) -> Option<KLogBuckyosSettings> {
    match serde_json::from_str::<KLogBuckyosSettings>(raw) {
        Ok(settings) => Some(settings),
        Err(err) => {
            warn!("parse {} failed while preparing klog env: {}", source, err);
            None
        }
    }
}

fn load_klog_buckyos_settings_from_boot_template() -> KLogBuckyosSettings {
    let template_file_path = get_buckyos_system_etc_dir()
        .join("scheduler")
        .join("boot.template.toml");
    let template_str = match std::fs::read_to_string(&template_file_path) {
        Ok(content) => content,
        Err(err) => {
            debug!(
                "read boot template for klog settings skipped: path={}, err={}",
                template_file_path.to_string_lossy(),
                err
            );
            return KLogBuckyosSettings::default();
        }
    };
    let boot_config: HashMap<String, String> = match toml::from_str(&template_str) {
        Ok(config) => config,
        Err(err) => {
            warn!(
                "parse boot template for klog settings failed: path={}, err={}",
                template_file_path.to_string_lossy(),
                err
            );
            return KLogBuckyosSettings::default();
        }
    };
    let Some(raw_settings) = boot_config.get(KLOG_SERVICE_SETTINGS_KEY) else {
        return KLogBuckyosSettings::default();
    };

    parse_klog_buckyos_settings(raw_settings, KLOG_SERVICE_SETTINGS_KEY).unwrap_or_default()
}

fn build_klog_service_env(
    this_device_doc: &DeviceDocument,
    zone_host: &str,
    ood_names: Vec<String>,
    klog_settings: Option<&KLogBuckyosSettings>,
) -> std::result::Result<HashMap<String, String>, String> {
    if ood_names.is_empty() {
        return Err("cannot start klog-service: zone has no OOD voter".to_string());
    }

    let this_node_name = this_device_doc.name.as_str();
    if !ood_names.iter().any(|name| name == this_node_name) {
        return Err(format!(
            "cannot start klog-service on non-OOD node {}, voters={:?}",
            this_node_name, ood_names
        ));
    }

    let node_id = derive_klog_node_id_from_device(this_device_doc);
    let seed_ood = ood_names.first().unwrap();
    let auto_bootstrap = seed_ood == this_node_name;
    let mut env_vars = HashMap::new();
    env_vars.insert("KLOG_NODE_ID".to_string(), node_id.to_string());
    env_vars.insert("KLOG_CLUSTER_NAME".to_string(), zone_host.to_string());
    env_vars.insert("KLOG_CLUSTER_ID".to_string(), zone_host.to_string());
    env_vars.insert(
        "KLOG_LISTEN_ADDR".to_string(),
        format!("0.0.0.0:{}", KLOG_CLUSTER_RAFT_PORT),
    );
    env_vars.insert(
        "KLOG_INTER_NODE_LISTEN_ADDR".to_string(),
        format!("0.0.0.0:{}", KLOG_CLUSTER_INTER_PORT),
    );
    env_vars.insert(
        "KLOG_ADMIN_LISTEN_ADDR".to_string(),
        format!("127.0.0.1:{}", KLOG_CLUSTER_ADMIN_PORT),
    );
    env_vars.insert(
        "KLOG_RPC_LISTEN_ADDR".to_string(),
        format!("127.0.0.1:{}", KLOG_SERVICE_PORT),
    );
    env_vars.insert(
        "KLOG_ADVERTISE_ADDR".to_string(),
        resolve_klog_advertise_addr(),
    );
    env_vars.insert(
        "KLOG_ADVERTISE_NODE_NAME".to_string(),
        this_node_name.to_string(),
    );
    env_vars.insert(
        "KLOG_ADVERTISE_DEVICE_ID".to_string(),
        this_device_doc.id.to_string(),
    );
    env_vars.insert(
        "KLOG_ADVERTISE_PORT".to_string(),
        KLOG_CLUSTER_RAFT_PORT.to_string(),
    );
    env_vars.insert(
        "KLOG_ADVERTISE_INTER_PORT".to_string(),
        KLOG_CLUSTER_INTER_PORT.to_string(),
    );
    env_vars.insert(
        "KLOG_ADMIN_ADVERTISE_PORT".to_string(),
        KLOG_CLUSTER_ADMIN_PORT.to_string(),
    );
    env_vars.insert(
        "KLOG_RPC_ADVERTISE_PORT".to_string(),
        KLOG_SERVICE_PORT.to_string(),
    );
    env_vars.insert("KLOG_ENABLE_RPC_SERVER".to_string(), "true".to_string());
    env_vars.insert(
        "KLOG_CLUSTER_NETWORK_MODE".to_string(),
        "gateway_proxy".to_string(),
    );
    env_vars.insert(
        "KLOG_CLUSTER_GATEWAY_ADDR".to_string(),
        KLOG_CLUSTER_GATEWAY_ADDR.to_string(),
    );
    env_vars.insert(
        "KLOG_CLUSTER_GATEWAY_ROUTE_PREFIX".to_string(),
        KLOG_CLUSTER_ROUTE_PREFIX.to_string(),
    );
    env_vars.insert(
        "KLOG_AUTO_BOOTSTRAP".to_string(),
        auto_bootstrap.to_string(),
    );
    env_vars.insert("KLOG_JOIN_BLOCKING".to_string(), "true".to_string());
    env_vars.insert("KLOG_JOIN_TARGET_ROLE".to_string(), "voter".to_string());
    if !auto_bootstrap {
        let join_targets = build_klog_join_targets(this_node_name, &ood_names);
        env_vars.insert("KLOG_JOIN_TARGETS".to_string(), join_targets.join(","));
    }
    insert_klog_raft_settings_env(&mut env_vars, klog_settings);
    insert_klog_write_settings_env(&mut env_vars, klog_settings);

    Ok(env_vars)
}

fn insert_klog_service_session_token(
    env_vars: &mut HashMap<String, String>,
    device_doc: &DeviceDocument,
    device_private_key: &EncodingKey,
) -> std::result::Result<(), String> {
    // klog is started by the boot/system-config bring-up path, not by
    // KernelServiceRunItem::start(). Pass the same login assertion explicitly so
    // klog can attach the BuckyOS runtime and report its instance info.
    let (_, mut login_assertion) = generate_service_login_assertion(
        device_doc.name.as_str(),
        KLOG_SERVICE_UNIQUE_ID,
        device_doc.name.as_str(),
        device_private_key,
    )
    .map_err(|err| format!("generate klog-service login assertion failed: {err}"))?;
    login_assertion.aud = Some(SYSTEM_CONFIG_BOOTSTRAP_AUDIENCE.to_string());
    login_assertion.token = None;
    let login_assertion_jwt = login_assertion
        .generate_jwt(Some(device_doc.name.clone()), device_private_key)
        .map_err(|err| format!("sign klog-service login assertion failed: {err}"))?;
    env_vars.insert(
        get_service_session_token_env_key(KLOG_SERVICE_UNIQUE_ID),
        login_assertion_jwt,
    );
    Ok(())
}

/// Starts klog-service when system-config stores its data there. klog has to run first:
/// system-config cannot serve anything without it.
async fn keep_klog_service_for_system_config(
    device_doc: &DeviceDocument,
    device_private_key: &EncodingKey,
    zone_host: &str,
    zone_document: &ZoneDocument,
    klog_settings: &KLogBuckyosSettings,
) -> std::result::Result<(), String> {
    let mut klog_env = build_klog_service_env(
        device_doc,
        zone_host,
        ood_device_names(zone_document),
        Some(klog_settings),
    )?;
    insert_klog_service_session_token(&mut klog_env, device_doc, device_private_key)?;
    keep_klog_service(klog_env).await
}

async fn keep_klog_service(
    env_vars: HashMap<String, String>,
) -> std::result::Result<(), String> {
    let mut klog_service_pkg = ServicePkg::new(
        KLOG_SERVICE_UNIQUE_ID.to_string(),
        get_buckyos_system_bin_dir(),
    );
    klog_service_pkg.env_vars = env_vars;

    if !klog_service_pkg.try_load().await {
        let mut env = new_system_package_env();
        env.install_pkg(KLOG_SERVICE_UNIQUE_ID, false, false)
            .await
            .map_err(|err| format!("install klog-service pkg failed: {err}"))?;
        info!("install klog-service pkg success");
    }

    let klog_status = || async {
        klog_service_pkg
            .status(None)
            .await
            .map_err(|err| format!("check klog-service running failed: {err}"))
    };
    if klog_status().await? != ServiceInstanceState::Stopped {
        return Ok(());
    }

    warn!("klog-service is stopped, try to start it");
    let start_result = klog_service_pkg
        .start(None)
        .await
        .map_err(|err| format!("start klog-service failed: {err}"))?;
    info!("start klog-service OK, result:{}", start_result);
    let deadline = Instant::now() + KLOG_START_TIMEOUT;
    while klog_status().await? != ServiceInstanceState::Started {
        if Instant::now() >= deadline {
            return Err(format!(
                "klog-service is not listening after {KLOG_START_TIMEOUT:?}"
            ));
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    Ok(())
}

async fn keep_system_config_service(is_restart: bool) -> std::result::Result<(), String> {
    let system_config_service_pkg =
        ServicePkg::new("system-config".to_string(), get_buckyos_system_bin_dir());

    if !system_config_service_pkg.try_load().await {
        error!("load system_config_service pkg failed!");
        let mut env = new_system_package_env();
        let result = env.install_pkg("system-config", false, false).await;
        if result.is_err() {
            error!(
                "install system_config_service pkg failed! {}",
                result.err().unwrap()
            );
            return Err(String::from("install system_config_service pkg failed!"));
        } else {
            info!("install system_config_service pkg success");
        }
    }

    let mut running_state = system_config_service_pkg
        .status(None)
        .await
        .map_err(|err| {
            error!("check system_config_service running failed! {}", err);
            return String::from("check system_config_service running failed!");
        })?;

    if is_restart {
        system_config_service_pkg.stop(None).await.map_err(|err| {
            error!("stop system_config_service failed! {}", err);
            return String::from("stop system_config_service failed!");
        })?;
        tokio::time::sleep(tokio::time::Duration::from_secs(1)).await;
        running_state = ServiceInstanceState::Stopped;
    }

    if running_state == ServiceInstanceState::Stopped {
        warn!("check system_config_service is stopped,try to start system_config_service");
        let start_result = system_config_service_pkg.start(None).await.map_err(|err| {
            error!("start system_config_service failed! {}", err);
            return String::from("start system_config_service failed!");
        })?;
        info!("start system_config_service OK!,result:{}", start_result);
    }
    Ok(())
}

async fn keep_cyfs_gateway_service(
    is_reload: bool,
    is_restart: bool,
) -> std::result::Result<(), String> {
    let cyfs_gateway_service_pkg =
        ServicePkg::new("cyfs-gateway".to_string(), get_buckyos_system_bin_dir());

    let mut running_state = cyfs_gateway_service_pkg.status(None).await.map_err(|err| {
        error!("check cyfs_gateway running failed! {}", err);
        return String::from("check cyfs_gateway running failed!");
    })?;
    debug!("cyfs_gateway service pkg status: {:?}", running_state);

    if running_state == ServiceInstanceState::NotExist {
        //当版本更新后,上述检查会返回NotExist, 并触发更新操作
        warn!("cyfs_gateway service pkg not exist, try install it...");
        let mut env = new_system_package_env();
        let result = env.install_pkg("cyfs-gateway", false, false).await;
        if result.is_err() {
            error!(
                "install cyfs_gateway service pkg failed! {}",
                result.err().unwrap()
            );
            return Err(String::from("install cyfs_gateway service pkg failed!"));
        } else {
            info!("install cyfs_gateway service pkg success");
            running_state = ServiceInstanceState::Stopped;
        }
    }

    if is_restart && running_state == ServiceInstanceState::Started {
        info!("cyfs_gateway keep_tunnel changed, will restart service ...");
        cyfs_gateway_service_pkg.stop(None).await.map_err(|err| {
            error!("stop cyfs_gateway service failed! {}", err);
            return String::from("stop cyfs_gateway service failed!");
        })?;
        tokio::time::sleep(tokio::time::Duration::from_secs(1)).await;
        running_state = ServiceInstanceState::Stopped;
    } else if is_reload && running_state == ServiceInstanceState::Started {
        info!("cyfs_gateway service pkg loaded, will do reload ...");
        let params = vec!["reload".to_string()];
        cyfs_gateway_service_pkg
            .start(Some(&params))
            .await
            .map_err(|err| {
                error!("start cyfs_gateway service failed! {}", err);
                return String::from("start cyfs_gateway service failed!");
            })?;
        info!("call cyfs_gateway reload success!");
        tokio::time::sleep(tokio::time::Duration::from_secs(1)).await;
        running_state = ServiceInstanceState::Started;
    }

    if running_state == ServiceInstanceState::Stopped {
        warn!("check cyfs_gateway is stopped,try to start cyfs_gateway");

        let start_result = cyfs_gateway_service_pkg.start(None).await.map_err(|err| {
            error!("start cyfs_gateway failed! {}", err);
            return String::from("start cyfs_gateway failed!");
        })?;

        info!(
            "start cyfs_gateway OK!,result:{}. wait 2 seconds...",
            start_result
        );
        //wait 5 seconds
        tokio::time::sleep(tokio::time::Duration::from_secs(2)).await;
    }

    Ok(())
}

fn sn_api_url_for_device(
    device_doc: &DeviceDocument,
    zone_document: &ZoneDocument,
) -> Option<String> {
    zone_document
        .get_sn_api_url()
        .or_else(|| device_doc.ddns_sn_url.clone())
}

/// `public.<zone>/readme` tells that the Zone is up; it may have been removed
/// from the kept data.
fn restore_publish_readme(publish_dir: &Path) -> std::io::Result<bool> {
    let path = publish_dir.join("readme");
    if path.exists() {
        return Ok(false);
    }
    std::fs::create_dir_all(publish_dir)?;
    std::fs::write(&path, PUBLISH_README)?;
    Ok(true)
}

fn build_domain_runtime(
    node_identity: &LocalNodeIdentityConfig,
    device_doc: &DeviceDocument,
    device_private_key: &EncodingKey,
    zone_document: &ZoneDocument,
) -> std::result::Result<Arc<DomainRuntime>, String> {
    let roots = buckyos_api::identity_roots()?;
    let owner_name = node_identity.owner_did.id.clone();
    let facts = NodeFacts {
        hostname: zone_document_hostname(zone_document),
        net_id: device_doc.net_id.clone().unwrap_or_default(),
        public_ips: device_doc.ips.clone(),
        owner_name: owner_name.clone(),
        start_config: roots.security_root.join(START_CONFIG_FILE),
        security_root: roots.security_root.clone(),
        state_file: buckyos_kit::get_buckyos_service_local_data_dir("node_daemon")
            .join("domain_state.json"),
    };
    let service = zone_document
        .sn
        .as_deref()
        .and_then(SnNames::from_sn_host)
        .map(|names| {
            DomainService::new(
                names,
                SystemDnsLookup::new(),
                Arc::new(DnsServices),
                Arc::new(LocalOwnerKey {
                    owner_name: owner_name.clone(),
                    key: node_identity.owner_public_key.clone(),
                }),
                Arc::new(IdentityCertificates {
                    roots: roots.clone(),
                }),
            )
            .with_stored(roots.security_root)
        });
    let device_doc = device_doc.clone();
    let device_private_key = device_private_key.clone();
    let zone_document = zone_document.clone();
    let sn_url = sn_api_url_for_device(&device_doc, &zone_document);
    let zone = RuntimeZone {
        owner_name,
        sn_url,
        sn_device: Arc::new(move || {
            generate_sn_device_credentials(&device_doc, &device_private_key, &zone_document)
        }),
    };
    Ok(Arc::new(DomainRuntime::new(facts, service, Arc::new(zone))))
}

pub(crate) fn generate_sn_device_credentials(
    device_doc: &DeviceDocument,
    device_private_key: &EncodingKey,
    zone_document: &ZoneDocument,
) -> std::result::Result<(String, String), String> {
    let default_key = device_doc
        .get_default_key()
        .ok_or_else(|| String::from("device doc has no default verification key"))?;
    let device_key_x = get_x_from_jwk(&default_key)
        .map_err(|err| format!("extract device key x failed: {}", err))?;
    let device_key_did = format!("did:dev:{}", device_key_x);
    let device_scoped_did = if device_doc.id.method != "dev" {
        device_doc.id.to_string()
    } else {
        format!(
            "did:{}:{}.{}",
            zone_document.id.method, device_doc.name, zone_document.id.id
        )
    };
    let device_token = generate_sn_device_token(
        device_key_did.as_str(),
        device_scoped_did.as_str(),
        None,
        device_private_key,
    )
    .map_err(|err| format!("generate sn device token failed: {}", err))?;
    Ok((device_key_did, device_token))
}

async fn refresh_sn_zone_info(
    device_doc: &DeviceDocument,
    device_private_key: &EncodingKey,
    zone_document: &ZoneDocument,
) -> std::result::Result<Option<SnZoneInfoResp>, String> {
    let Some(sn_url) = sn_api_url_for_device(device_doc, zone_document) else {
        return Ok(None);
    };
    let (_, device_token) =
        generate_sn_device_credentials(device_doc, device_private_key, zone_document)?;
    let zone_info = SnClient::new_krpc(sn_url.as_str(), Some(device_token))
        .get_zone_info()
        .await
        .map_err(|err| format!("get zone info from SN {} failed: {}", sn_url, err))?;
    save_sn_zone_info(&zone_info)?;
    Ok(Some(zone_info))
}

async fn desktop_daemon_main(skip_app_ids: &Vec<String>) -> Result<()> {
    info!("desktop_daemon_main skip_app_ids: {:?}", skip_app_ids);
    let app_list_path = get_buckyos_system_bin_dir().join("applist.json");
    let app_list_str = std::fs::read_to_string(app_list_path.clone());
    if app_list_str.is_err() {
        error!("read app list failed! {}", app_list_str.err().unwrap());
        return Err(NodeDaemonErrors::ReadConfigError(String::from(
            "read local app list failed!",
        )));
    }
    let app_list_str = app_list_str.unwrap();
    let app_list = serde_json::from_str(app_list_str.as_str());
    if app_list.is_err() {
        error!("parse app list failed! {}", app_list.err().unwrap());
        return Err(NodeDaemonErrors::ParserConfigError(String::from(
            "parse local app list failed!",
        )));
    }
    let app_list: HashMap<String, LocalAppInstanceConfig> = app_list.unwrap();

    let app_stream = stream::iter(app_list);
    #[expect(
        unused_variables,
        reason = "the stream is never awaited, so applist.json apps are never ensured; awaiting it is a behavior change pending a decision"
    )]
    let app_task = app_stream.for_each_concurrent(2, |(app_id_with_name, app_cfg)| async move {
        if skip_app_ids.contains(&app_id_with_name) {
            info!(
                "skip app {} because it is in skip_app_ids",
                app_id_with_name.clone()
            );
            return;
        }
        let local_app_run_item = LocalAppRunItem::new(&app_id_with_name, app_cfg.clone());

        let target_state = RunItemTargetState::from_instance_state(&app_cfg.target_state);
        let _ = ensure_run_item_state(&local_app_run_item, target_state)
            .await
            .map_err(|err| {
                error!(
                    "ensure app {} to target state failed: {}",
                    app_id_with_name.clone(),
                    err
                );
            });
    });
    return Ok(());
}

async fn desktop_daemon() -> Result<()> {
    //为了防止desktop_daemon和node_daemon用不同的参数启动同一个app,使用node_daemon优先原则:
    //即使优先执行node_daemon的检查，让node_daemon有机会先启动app
    //read local app config frorm bin/app_list.json
    let app_list_path = get_buckyos_system_bin_dir().join("applist.json");
    let mut loop_step = 0;
    loop {
        tokio::time::sleep(tokio::time::Duration::from_secs(5)).await;
        loop_step += 1;
        info!(
            "desktop_daemon step:{},app_list_path:{}",
            loop_step,
            app_list_path.display()
        );
        let _ = desktop_daemon_main(&Vec::new()).await.map_err(|err| {
            warn!("desktop_daemon failed! {}", err);
            return NodeDaemonErrors::SystemConfigError("desktop_daemon failed!".to_string());
        });
    }
}

async fn node_main(
    node_host_name: &str,
    is_ood: bool,
    is_desktop: bool,
    buckyos_api_client: &SystemConfigClient,
    app_sessions: &mut AppSessions,
) -> Result<bool> {
    //control replica instance to target state
    let node_config = load_node_config(node_host_name, buckyos_api_client)
        .await
        .map_err(|err| {
            error!("load node config failed! {}", err);
            return NodeDaemonErrors::SystemConfigError("cann't load node config!".to_string());
        })?;

    if !node_config.is_running() {
        warn!("node_config.is_running is set to false manually, will restart node_daemon...");
        return Ok(false);
    }

    app_sessions.zone_reached(
        buckyos_get_unix_timestamp(),
        node_config
            .apps
            .iter()
            .filter(|(_, app)| app.target_state == ServiceInstanceState::Started)
            .map(|(app_instance_id, _)| app_instance_id.clone()),
    );
    let app_sessions = &*app_sessions;

    let _run_plist_batch = begin_run_plist_batch();
    stop_orphan_native_apps(&node_config).await;
    let mut managed_service_names = node_config
        .kernel
        .keys()
        .cloned()
        .collect::<std::collections::HashSet<_>>();
    managed_service_names.insert("cyfs-gateway".to_string());
    if is_ood {
        managed_service_names.insert("system-config".to_string());
    }
    begin_service_process_round(&managed_service_names).await;
    let kernel_stream = stream::iter(node_config.kernel);
    let kernel_task =
        kernel_stream.for_each_concurrent(4, |(kernel_service_name, kernel_cfg)| async move {
            let kernel_run_item =
                KernelServiceRunItem::new(kernel_service_name.as_str(), &kernel_cfg);

            let target_state = RunItemTargetState::from_instance_state(&kernel_cfg.target_state);

            let _ = ensure_run_item_state(&kernel_run_item, target_state)
                .await
                .map_err(|err| {
                    error!(
                        "ensure {} to target state failed: {}",
                        kernel_service_name.clone(),
                        err
                    );
                    return NodeDaemonErrors::SystemConfigError(kernel_service_name.clone());
                });
        });

    // TODO: frame_services is "services run in docker container",not support now
    // let service_stream = stream::iter(node_config.frame_services);
    // service_stream.for_each_concurrent(1, |(service_name, service_cfg)| async move {
    //         let target_state = service_cfg.target_state.clone();
    //         let _ = control_run_item_to_target_state(&service_cfg, target_state, device_private_key)
    //             .await
    //             .map_err(|_err| {
    //                 error!("control service item to target state failed!");
    //                 return NodeDaemonErrors::SystemConfigError(service_name.clone());
    //             });
    //     })
    //     .await;

    //app services is "userA-appB-service", run in docker container
    let app_ids = node_config
        .apps
        .keys()
        .map(ToString::to_string)
        .collect::<Vec<String>>();

    let node_apps: Vec<AppServiceInstanceConfig> = node_config.apps.values().cloned().collect();
    let node_apps = &node_apps;
    crate::model_runtime::sweep(
        &crate::model_runtime::ModelEnv::production(),
        node_host_name,
        node_apps,
    )
    .await;
    let run_app = |(app_id_with_name, app_cfg): (AppInstanceId, AppServiceInstanceConfig)| async move {
        let app_run_item = AppRunItem::new(&app_id_with_name, app_cfg.clone());

        if app_sessions.is_lost(&app_id_with_name) {
            match app_run_item.stop(None).await {
                Ok(()) => app_sessions.stopped(&app_id_with_name),
                Err(err) => {
                    error!(
                        "stop app {} whose session ended failed: {}",
                        app_id_with_name, err
                    );
                    return;
                }
            }
        }

        let target_state = RunItemTargetState::from_instance_state(&app_cfg.target_state);
        let _ = ensure_run_item_state(&app_run_item, target_state)
            .await
            .map_err(|err| {
                error!(
                    "ensure app {} to target state failed: {}",
                    app_id_with_name.clone(),
                    err
                );
                return NodeDaemonErrors::SystemConfigError(app_id_with_name.to_string());
            });
        app_run_item.carry_out_removal(node_apps).await;
    };
    let (model_apps, other_apps): (Vec<_>, Vec<_>) = node_config
        .apps
        .into_iter()
        .partition(|(_, app)| app.node_execution_spec.app_type == AppType::Model);
    let app_task = stream::iter(other_apps).for_each_concurrent(4, &run_app);
    // Model engines hold memory pools: what stops this round is stopped before anything starts.
    let model_task = crate::model_runtime::stops_then_starts(
        model_apps,
        |(_, app)| app.target_state != ServiceInstanceState::Started,
        &run_app,
    );

    if is_desktop {
        let mut skip_app_ids = app_ids;
        skip_app_ids.push("cyfs-gateway".to_string());
        let _ = desktop_daemon_main(&skip_app_ids).await.map_err(|err| {
            warn!("desktop_daemon failed! {}", err);
        });
    }

    tokio::join!(kernel_task, app_task, model_task);
    Ok(true)
}

/// Native app processes (`local/app_native`) whose instance this node no
/// longer runs, e.g. an app uninstalled while node_daemon was down: stopped,
/// so an old process never runs beside a new one.
async fn stop_orphan_native_apps(node_config: &NodeConfig) {
    let dir = get_buckyos_root_dir()
        .join("local")
        .join(crate::native_app::NATIVE_APP_STATE_DIR);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    let wanted: std::collections::HashSet<String> = node_config
        .apps
        .values()
        .filter(|app| app.target_state == ServiceInstanceState::Started)
        .map(|app| app.node_execution_spec.app_instance_id.runtime_key())
        .collect();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(key) = name.strip_suffix(".json") else {
            continue;
        };
        if key.ends_with(".failure") || wanted.contains(key) {
            continue;
        }
        let process = crate::native_app::NativeProcess::new(dir.clone(), key);
        if process.running().is_some() {
            warn!("native app {key} is no longer scheduled on this node, stopping it");
        }
        if let Err(error) = process.stop().await {
            warn!("stop orphan native app {key} failed: {error}");
        }
        process.clear_failure();
    }
}

async fn node_daemon_main_loop(
    node_host_name: &str,
    is_ood: bool,
    is_desktop: bool,
) -> Result<()> {
    crate::ext_tools::spawn_reconciler(node_host_name.to_string());
    crate::model_runtime::spawn_detector(node_host_name.to_string());
    let mut loop_step = 0;
    let mut last_register_time = 0;
    let mut node_gateway_config_id: Option<ObjId> = None;
    let mut node_gateway_info_id: Option<ObjId> = None;
    let mut static_routes = StaticWebRoutes::default();
    let gateway_info_path = get_buckyos_system_etc_dir().join("node_gateway_info.json");
    let mut keep_tunnel_config_id: Option<ObjId> = None;
    let mut network_observer = NetworkObserver::new(NetworkObserverConfig::default());
    let mut device_sampler = DeviceSystemInfoSampler::new();
    let mut app_sessions = AppSessions::new(last_run_plist_update());
    let mut zone_info_refresh = BackgroundCall::new(
        SN_ZONE_INFO_REFRESH_INTERVAL,
        SN_ZONE_INFO_RETRY_BASE,
        SN_ZONE_INFO_RETRY_MAX,
    );
    let mut sn_report = BackgroundCall::new(
        std::time::Duration::ZERO,
        SN_REPORT_RETRY_BASE,
        SN_REPORT_RETRY_MAX,
    );
    let mut device_ips: Option<BTreeSet<IpAddr>> = None;
    let mut sn_zone_info = match load_sn_zone_info() {
        Ok(zone_info) => zone_info,
        Err(err) => {
            warn!("load cached SN zone info failed: {}", err);
            None
        }
    };

    // 进入正常工作状态后，把本机 cyfs-gateway 的 system_config 转发口
    // (http://127.0.0.1:3180/) 注册为 gateway 自己的 name provider；这样
    // gateway 内部 resolve 时能拿到 device 上报到 system_config 的 IP。
    // 失败时下一轮继续重试；gateway 重启后需要重新注册（providers 仅在
    // 进程内存中保留），因此在 need_restart=true 时清掉这个标记。
    let mut name_provider_registered = false;

    loop {
        let reaped = crate::service_pkg::reap_detached_children();
        if reaped > 0 {
            info!("node daemon reaped {} exited child process(es)", reaped);
        }
        tokio::time::sleep(tokio::time::Duration::from_secs(5)).await;
        loop_step += 1;
        info!("node daemon main loop step:{}", loop_step);
        let loop_started = Instant::now();
        match static_routes.expire(&gateway_info_path, loop_started) {
            Ok(Some(id)) => node_gateway_info_id = Some(id),
            Ok(None) => {}
            Err(err) => warn!("expire previous static web assets failed: {err}"),
        }
        let (scans_before, pid_checks_before, fast_hits_before) = service_process_check_counts();

        let buckyos_runtime = get_buckyos_api_runtime();
        if buckyos_runtime.is_err() {
            error!("buckyos_runtime is none, will restart node_daemon...");
            return Err(NodeDaemonErrors::SystemConfigError(
                "buckyos_runtime is none, will restart node_daemon!".to_string(),
            ));
        }
        let buckyos_runtime = buckyos_runtime.unwrap();
        let system_config_client = buckyos_runtime.get_system_config_client().await;
        if system_config_client.is_err() {
            error!(
                "get system_config_client failed! {}",
                system_config_client.err().unwrap()
            );
            continue;
        }
        let system_config_client = system_config_client.unwrap();
        let device_doc = buckyos_runtime.device_config.as_ref().unwrap();
        let zone_config = buckyos_runtime.zone_config.as_ref().unwrap();
        let zone_document = zone_config.zone_document().map_err(|err| {
            error!("decode zone document from zone config failed! {}", err);
            NodeDaemonErrors::SystemConfigError(
                "decode zone document from zone config failed!".to_string(),
            )
        })?;
        let device_private_key = buckyos_runtime.device_private_key.as_ref().unwrap();
        match zone_info_refresh.take_result().await {
            Some(Ok(new_zone_info)) => {
                let relay_node = |zone_info: &Option<SnZoneInfoResp>| {
                    relay_node_for_keep_tunnel(
                        device_doc,
                        zone_document.sn.as_deref(),
                        zone_info.as_ref(),
                    )
                };
                let previous_relay_node = relay_node(&sn_zone_info);
                let new_relay_node = relay_node(&new_zone_info);
                if previous_relay_node != new_relay_node {
                    info!(
                        "SN relay node changed: {:?} -> {:?}",
                        previous_relay_node, new_relay_node
                    );
                }
                sn_zone_info = new_zone_info;
            }
            Some(Err(err)) => warn!("refresh SN zone info failed: {}", err),
            None => {}
        }
        if let Some(Err(err)) = sn_report.take_result().await {
            warn!("report ood info to sn failed: {}", err);
        }
        let now = buckyos_get_unix_timestamp();
        if now - last_register_time > 30 {
            let mut device_info = DeviceInfo::from_device_doc(device_doc);
            let fill_result = device_info
                .auto_fill_by_system_info_with_sampler(&mut device_sampler)
                .await;
            if fill_result.is_err() {
                error!(
                    "auto fill device info failed! {}",
                    fill_result.err().unwrap()
                );
                break;
            }
            populate_network_observation(
                &mut network_observer,
                &mut device_info,
                &system_config_client,
            )
            .await;
            debug!("update device info: {:?}", device_info);
            update_device_info(&device_info, &system_config_client).await;
            publish_device_info_kevent(&device_info).await;
            let ips: BTreeSet<IpAddr> = device_info.all_ip.iter().copied().collect();
            if device_ips.as_ref().is_some_and(|known| *known != ips) {
                sn_report.network_changed();
                zone_info_refresh.network_changed();
            }
            device_ips = Some(ips);
            //TODO：SN的上报频率不用那么快
            if sn_report.is_due() {
                let zone_document = zone_document.clone();
                sn_report.start(async move {
                    report_ood_info_to_sn(&device_info, device_private_key, &zone_document).await
                });
            }
            last_register_time = now;
        }
        if zone_info_refresh.is_due() {
            let zone_document = zone_document.clone();
            zone_info_refresh.start(async move {
                refresh_sn_zone_info(device_doc, device_private_key, &zone_document).await
            });
        }

        if is_ood {
            if system_config_store_is_klog() {
                let klog_settings = load_klog_buckyos_settings(&system_config_client).await;
                keep_klog_service_for_system_config(
                    device_doc,
                    device_private_key,
                    zone_document_hostname(&zone_document).as_str(),
                    &zone_document,
                    &klog_settings,
                )
                .await
                .map_err(|err| {
                    error!("keep klog-service failed! {}", err);
                    NodeDaemonErrors::SystemConfigError("keep klog-service failed!".to_string())
                })?;
            }
            keep_system_config_service(false)
                .await
                .map_err(|err| {
                    error!("start system_config_service failed! {}", err);
                    return NodeDaemonErrors::SystemConfigError(
                        "start system_config_service failed!".to_string(),
                    );
                })?;
        }

        let main_result = node_main(
            node_host_name,
            is_ood,
            is_desktop,
            &system_config_client,
            &mut app_sessions,
        )
        .await;

        if main_result.is_err() {
            error!("node_main failed! {}", main_result.err().unwrap());
            if let Err(err) =
                keep_cyfs_gateway_service(false, false).await
            {
                warn!(
                    "keep cyfs_gateway service after node_main failure failed! {}",
                    err
                );
            }
            tokio::time::sleep(tokio::time::Duration::from_secs(2)).await;
        } else {
            let is_running = main_result.unwrap();
            if !is_running {
                break;
            }
            let mut gateway_info_keep_tunnels: Vec<String> = Vec::new();
            // 网关 Zone locker 例外名单的来源：与 keep-tunnel 同一份路由。
            let mut gateway_info_routes: Option<Value> = None;
            let mut pending_static_gateway_info = None;
            let new_node_gateway_info =
                load_node_gateway_info(node_host_name, &system_config_client).await;
            if let Ok(mut new_node_gateway_info) = new_node_gateway_info {
                ensure_cluster_route_map(
                    &mut new_node_gateway_info,
                    read_json_file(&gateway_info_path).as_ref(),
                );
                gateway_info_keep_tunnels =
                    extract_keep_tunnel_targets_from_gateway_info(&new_node_gateway_info);
                gateway_info_routes = Some(new_node_gateway_info.clone());
                let static_pkgs =
                    ensure_node_gateway_dir_pkgs_installed(&new_node_gateway_info).await;
                if static_pkgs.installed_any {
                    // Force a gateway reload below even if the gateway config is unchanged.
                    node_gateway_config_id = None;
                }
                let next = static_routes.prepare(
                    &mut new_node_gateway_info,
                    &static_pkgs.roots,
                    Instant::now(),
                );
                let (info_id, content) =
                    build_named_object_by_json("node_gateway_info", &new_node_gateway_info);
                if node_gateway_info_id.as_ref() != Some(&info_id) {
                    info!("node gateway_info changed, will write to node_gateway_info.json");
                    atomic_write(&gateway_info_path, content.as_bytes())
                        .map_err(NodeDaemonErrors::ReasonError)?;
                    node_gateway_info_id = Some(info_id.clone());
                }
                pending_static_gateway_info = Some((
                    new_node_gateway_info,
                    info_id.to_string(),
                    next,
                    static_pkgs.failures,
                ));
            } else {
                error!("load node gateway_info from system_config failed!");
                if let Some(local_gateway_info) = read_json_file(&gateway_info_path) {
                    gateway_info_keep_tunnels =
                        extract_keep_tunnel_targets_from_gateway_info(&local_gateway_info);
                    gateway_info_routes = Some(local_gateway_info);
                }
            }

            info!("node_main OK, load node gateway config ...");
            let new_node_gateway_config =
                load_node_gateway_config(node_host_name, &system_config_client).await;

            if new_node_gateway_config.is_ok() {
                let need_reload;
                let mut need_restart = false;
                let new_node_gateway_config = new_node_gateway_config.unwrap();
                let sn = zone_document.sn.clone();
                let relay_node = relay_node_for_keep_tunnel(
                    device_doc,
                    sn.as_deref(),
                    sn_zone_info.as_ref(),
                );
                info!(
                    "*** keep cyfs-gateway service with sn: {:?}, relay_node: {:?}",
                    sn, relay_node
                );
                let mut keep_tunnels = gateway_info_keep_tunnels;
                if let Some(relay_node) = relay_node {
                    keep_tunnels.push(relay_node);
                }
                dedup_keep_tunnel_targets(&mut keep_tunnels);

                let keep_tunnels_value = serde_json::to_value(&keep_tunnels).unwrap_or(json!([]));
                let (new_keep_tunnel_config_id, _) =
                    build_named_object_by_json("gateway_keep_tunnel", &keep_tunnels_value);
                if let Some(old_id) = keep_tunnel_config_id.as_ref() {
                    if old_id != &new_keep_tunnel_config_id {
                        need_restart = true;
                    }
                } else {
                    let old_keep_tunnels = read_local_gateway_keep_tunnel_targets();
                    let old_keep_tunnels_value =
                        serde_json::to_value(&old_keep_tunnels).unwrap_or(json!([]));
                    let (old_keep_tunnel_config_id, _) =
                        build_named_object_by_json("gateway_keep_tunnel", &old_keep_tunnels_value);
                    if old_keep_tunnel_config_id != new_keep_tunnel_config_id {
                        need_restart = true;
                    }
                }
                keep_tunnel_config_id = Some(new_keep_tunnel_config_id);

                let zone_locker_bypass =
                    zone_locker_bypass_hosts(gateway_info_routes.as_ref(), &keep_tunnels);
                let new_node_gateway_config =
                    merge_keep_tunnel_into_gateway_config(new_node_gateway_config, &keep_tunnels);
                let mut new_node_gateway_config = merge_zone_locker_bypass_into_gateway_config(
                    new_node_gateway_config,
                    &zone_locker_bypass,
                );
                pending_static_gateway_info
                    .as_ref()
                    .map(|(_, _, routes, _)| routes)
                    .unwrap_or(&static_routes)
                    .configure(&mut new_node_gateway_config);
                let (new_node_gateway_config_id, new_node_gateway_config_str) =
                    build_named_object_by_json("nodeconfig", &new_node_gateway_config);
                if node_gateway_config_id.is_none() {
                    need_reload = true;
                    node_gateway_config_id = Some(new_node_gateway_config_id);
                } else {
                    if node_gateway_config_id.as_ref().unwrap() == &new_node_gateway_config_id {
                        need_reload = false;
                    } else {
                        need_reload = true;
                        node_gateway_config_id = Some(new_node_gateway_config_id);
                    }
                }

                if need_reload {
                    info!(
                        "node gateway_config changed, will write to node_gateway.json and reload"
                    );

                    let gateway_config_path =
                        buckyos_kit::get_buckyos_system_etc_dir().join("node_gateway.json");
                    atomic_write(&gateway_config_path, new_node_gateway_config_str.as_bytes())
                        .map_err(NodeDaemonErrors::ReasonError)?;
                }

                let keep_result = keep_cyfs_gateway_service(need_reload, need_restart).await;
                if keep_result.is_err() {
                    node_gateway_config_id = None;
                }

                if let Some((gateway_info, generation, next, failures)) =
                    pending_static_gateway_info
                {
                    let reload_error = keep_result
                        .as_ref()
                        .err()
                        .map(|err| format!("cyfs-gateway reload failed: {err}"));
                    if reload_error.is_none() {
                        static_routes = next;
                    }
                    publish_static_web_deployment_evidence(
                        &gateway_info,
                        &system_config_client,
                        node_host_name,
                        &failures,
                        reload_error.as_deref().map_or(Ok(generation.as_str()), Err),
                        &static_routes,
                    )
                    .await;
                }
                if let Err(err) = keep_result.as_ref() {
                    error!("keep cyfs_gateway service failed! {}", err);
                }

                if need_restart {
                    name_provider_registered = false;
                }
                if keep_result.is_ok() && !name_provider_registered {
                    if register_node_gateway_name_provider().await {
                        name_provider_registered = true;
                    }
                }
            } else {
                error!("load node gateway_cconfig from system_config failed!");
                if let Some((gateway_info, _, _, failures)) = pending_static_gateway_info.as_ref()
                {
                    publish_static_web_deployment_evidence(
                        gateway_info,
                        &system_config_client,
                        node_host_name,
                        failures,
                        Err("load node gateway config failed"),
                        &static_routes,
                    )
                    .await;
                }
            }
        }
        let (scans, pid_checks, fast_hits) = service_process_check_counts();
        info!(
            "node daemon main loop work: step={} elapsed_ms={} process_scans={} pid_checks={} fast_hits={}",
            loop_step,
            loop_started.elapsed().as_millis(),
            scans - scans_before,
            pid_checks - pid_checks_before,
            fast_hits - fast_hits_before
        );
    }
    Ok(())
}

async fn generate_boot_session_token(
    device_doc: &DeviceDocument,
    device_private_key: &EncodingKey,
) -> std::result::Result<String, String> {
    let now = SystemTime::now();
    let since_the_epoch = now.duration_since(UNIX_EPOCH).expect("Time went backwards");
    let timestamp = since_the_epoch.as_secs();
    let login_jti = timestamp.to_string();
    let device_session_token = kRPC::RPCSessionToken {
        token_type: kRPC::RPCSessionTokenType::Normal,
        appid: Some("node-daemon".to_string()),
        jti: Some(login_jti),
        sub: Some("kernel".to_string()),
        // This assertion exists only to break the System Config/Verify Hub
        // bootstrap cycle. System Config validates this exact audience and
        // restricts it to boot-time operations; it is never a session token.
        aud: Some(SYSTEM_CONFIG_BOOTSTRAP_AUDIENCE.to_string()),
        exp: Some(timestamp + 60 * 15),
        iss: Some(device_doc.name.clone()),
        token: None,
        sudo: false,
        extra: HashMap::new(),
    };

    let device_session_token_jwt = device_session_token
        .generate_jwt(Some(device_doc.name.clone()), &device_private_key)
        .map_err(|err| {
            error!("generate device session token failed! {}", err);
            return String::from("generate device session token failed!");
        })?;

    return Ok(device_session_token_jwt);
}

/// `None` only when the file is absent: a node that cannot read its identity must not activate again.
fn local_node_identity(path: &Path) -> std::result::Result<Option<LocalNodeIdentityConfig>, String> {
    match path.try_exists() {
        Ok(false) => Ok(None),
        Ok(true) => load_local_node_identity_config(path).map(Some),
        Err(err) => Err(format!("check {} failed: {}", path.display(), err)),
    }
}

async fn async_main(matches: ArgMatches) -> std::result::Result<(), String> {
    let enable_active = matches.get_flag("enable_active");
    // BuckyOS Desktop Lite is a desktop product: its node runs as the
    // desktop user's node whatever the launcher passes (Node Executor in the
    // user's session, the owner's Agents opened on it).
    let is_desktop = matches.get_flag("desktop_daemon")
        || crate::product::installed().is_ok_and(|product| product.is_lite());

    info!("node_daemon start...");
    #[cfg(target_os = "macos")]
    if is_desktop && crate::node_executor_host::desktop_mode(true) {
        crate::desktop_runtime::spawn_desktop_status_writer();
    }
    let mut real_machine_config = BuckyOSMachineConfig::default();
    let machine_config = BuckyOSMachineConfig::load_machine_config();
    if machine_config.is_some() {
        real_machine_config = machine_config.unwrap();
    }
    info!("machine_config: {:?}", &real_machine_config);
    // The shipped product decides what this node may run; a broken profile
    // stops here instead of running as some other edition.
    let product = crate::product::installed().map_err(|error| {
        error!("product profile unusable: {error}");
        format!("product profile unusable: {error}")
    })?;
    info!(
        "product edition: {} (containers {})",
        product.edition,
        if product.container_enabled() { "enabled" } else { "disabled" }
    );
    crate::paios_images::spawn_preload();
    match restore_publish_readme(&get_buckyos_publish_dir()) {
        Ok(true) => info!("restored the missing readme of the public directory"),
        Ok(false) => {}
        Err(error) => warn!("restore the public readme failed: {error}"),
    }

    init_name_lib(&real_machine_config.web3_bridge)
        .await
        .map_err(|err| {
            error!("init default name client failed! {}", err);
            return String::from("init default name client failed!");
        })?;
    info!("init default name client OK!");

    //load node identity config
    let node_identity_file = get_buckyos_system_etc_dir().join("node_identity.json");
    let node_identity = local_node_identity(&node_identity_file).map_err(|err| {
        error!("load node identity config failed! {}", err);
        err
    })?;
    let Some(node_identity) = node_identity else {
        let desktop_task = if is_desktop {
            info!("start desktop daemon...");
            let task_handle = tokio::task::spawn(desktop_daemon());
            Some(task_handle)
        } else {
            None
        };

        if enable_active {
            //befor start node_active_service ,try check and upgrade self
            info!("node_identity.json not found, start node active service...");
            start_node_active_service().await;
            info!("node active service returned,restart node_daemon ...");
            exit(0);
        } else {
            error!("{} not found", node_identity_file.display());
            warn!("Would you like to enable activation mode? (Use `--enable_active` to proceed)");
        }

        if desktop_task.is_some() {
            if let Err(err) = desktop_task.unwrap().await.unwrap() {
                error!("desktop daemon failed: {}", err);
            }
            info!("desktop daemon returned,exit node_daemon...");
            exit(0);
        } else {
            return Err(String::from("node_identity.json not found"));
        }
    };
    info!(
        "node_identity.json load OK,  zone_did:{}, owner_did:{}.",
        node_identity.zone_did.to_string(),
        node_identity.owner_did.to_string()
    );

    // Boot 阶段的 Root Trust 只来自激活时写入的 node_identity，永不在线 resolve
    // Owner Document（Boot 文档 §12/§13）。把本地 Owner 注入 name-client 的
    // local authority override，让后续一切 owner 递归验签在本地闭环。
    if let Err(err) = install_local_owner_trust(&node_identity) {
        warn!("install local owner trust failed: {}", err);
    }

    let (device_doc_jwt, device_doc) =
        load_local_device_config(&node_identity, true).map_err(|err| {
            error!("load device doc from identity root failed! {}", err);
            return String::from("load device doc from identity root failed!");
        })?;
    info!("current node's device doc: {:?}", device_doc);

    let device_private_key =
        load_local_device_private_key(&node_identity.device_did).map_err(|error| {
            error!(
                "load device private key from identity root failed! {}",
                error
            );
            return String::from("load device private key failed!");
        })?;
    save_node_gateway_params(
        &get_buckyos_system_etc_dir(),
        &node_identity.device_did,
        device_doc.rtcp_port,
    )
    .map_err(|error| {
        error!("write node_gateway_params.json failed! {}", error);
        String::from("write node_gateway_params.json failed!")
    })?;

    //lookup zone config
    info!(
        "looking {} zone document...",
        node_identity.zone_did.to_host_name()
    );
    let zone_document = boot_resolve_zone_document(&node_identity)
        .await
        .map_err(|err| {
            error!("boot resolve zone document failed! {}", err);
            String::from("boot resolve zone document failed!")
        })?;
    let zone_config_json_str = serde_json::to_string_pretty(&zone_document).unwrap();
    info!("Load zone document OK, {}", zone_config_json_str);

    //verify node_name is this device's hostname
    let device_name = device_doc.name.clone();
    let role = NodeRole::from_zone_document(&zone_document, &device_name);
    let is_ood = matches!(role, NodeRole::Ood);
    let this_is_first_ood = is_first_ood(&zone_document, &device_name);
    info!("Booting {} as {} ...", device_name, role.as_str());

    let multi_ood = zone_document
        .oods
        .iter()
        .filter(|ood| ood.node_type.is_ood())
        .count()
        > 1;

    // OOD 在多 OOD 部署下作为 finder server 提供 LAN 发现应答；非 OOD 角色不提供应答。
    // OOD 启动 finder server 后会在 boot 完成时被显式停止（doc 角色启动流程要求）。
    let mut finder_server: Option<NodeFinder> = None;
    if is_ood && multi_ood {
        let owner_public_key =
            DecodingKey::from_jwk(&node_identity.owner_public_key).map_err(|err| {
                error!("parse owner public key for finder failed! {}", err);
                String::from("parse owner public key for finder failed!")
            })?;
        match NodeFinder::new_for_zone(
            device_doc_jwt.clone(),
            device_private_key.clone(),
            zone_document.clone(),
            owner_public_key,
        ) {
            Ok(finder) => {
                if let Err(err) = finder.run_udp_server().await {
                    warn!("start OOD finder udp server failed: {}", err);
                } else {
                    finder_server = Some(finder);
                }
            }
            Err(err) => {
                warn!("init OOD finder udp server failed: {}", err);
            }
        }
    }

    // 三类角色都可受益的"在局域网找 OOD"：
    //  - OOD 多机部署：发现兄弟 OOD 以便建立 keep_tunnel；
    //  - 非 OOD ZoneGateway / 普通 Node：发现 LAN OOD 以便 system-config 路由走 RTCP direct。
    // 单 OOD 部署不需要 LAN 发现（也没有兄弟 OOD 可找）。
    let want_discovery = match role {
        NodeRole::Ood => multi_ood,
        NodeRole::ZoneGateway | NodeRole::Node => true,
    };
    let discovered_oods: HashMap<String, DiscoveredNode> = if want_discovery {
        let owner_public_key_for_finder = DecodingKey::from_jwk(&node_identity.owner_public_key)
            .map_err(|err| {
                error!("parse owner public key for finder client failed! {}", err);
                String::from("parse owner public key for finder client failed!")
            })?;
        discover_oods_in_lan(
            device_doc_jwt.clone(),
            device_private_key.clone(),
            zone_document.clone(),
            owner_public_key_for_finder,
            role,
        )
        .await
    } else {
        HashMap::new()
    };

    add_discovered_device_cache(&discovered_oods);

    let sn_zone_info = match load_sn_zone_info() {
        Ok(zone_info) => zone_info,
        Err(err) => {
            warn!("load cached SN zone info for boot failed: {}", err);
            None
        }
    };
    let sn_host_name = relay_node_for_keep_tunnel(
        &device_doc,
        zone_document.sn.as_deref(),
        sn_zone_info.as_ref(),
    );

    // 在启动 cyfs-gateway 前，写入 boot 期 node_gateway_info.json：
    //  - service_info.system_config 让 boot_gateway.yaml 能把 /kapi/system_config 转发到 OOD；
    //  - node_route_map / routes 提供 OOD / ZoneGateway / SN-relay 的显式候选；
    // 这样 cyfs-gateway 起来时本机 3180 就已经能访问 system-config 了。
    let zone_host = zone_document_hostname(&zone_document);
    let boot_gateway_info = build_boot_node_gateway_info(
        &device_name,
        zone_host.as_str(),
        &zone_document,
        &discovered_oods,
        sn_host_name.as_deref(),
    );
    if let Err(err) = write_boot_node_gateway_info(&boot_gateway_info) {
        warn!("write boot node_gateway_info.json failed: {}", err);
    }

    // cyfs-gateway node_rtcp.keep_tunnel config targets.
    let mut keep_tunnels = build_keep_tunnel_targets(
        role,
        &device_doc,
        &zone_document,
        zone_host.as_str(),
        sn_host_name.as_deref(),
    );
    dedup_keep_tunnel_targets(&mut keep_tunnels);
    let zone_locker_bypass = zone_locker_bypass_hosts(Some(&boot_gateway_info), &keep_tunnels);
    if let Err(err) = write_boot_node_gateway_config(&keep_tunnels, &zone_locker_bypass) {
        warn!("write boot node_gateway.json failed: {}", err);
    }
    if let Err(err) = crate::node_executor_host::write_boot_executor_acl() {
        warn!("write boot node_executor_acl.json failed: {}", err);
    }
    crate::boot::write_cross_zone_socks_credentials(&get_buckyos_system_etc_dir()).map_err(
        |err| {
            error!("write cross_zone_socks.json failed! {}", err);
            String::from("write cross_zone_socks.json failed!")
        },
    )?;

    keep_cyfs_gateway_service(false, true)
    .await
    .map_err(|err| {
        error!("start cyfs_gateway for boot failed: {}", err);
        String::from("start cyfs_gateway for boot failed!")
    })?;

    let local_device_doc = device_doc.clone();
    let local_device_key = device_private_key.clone();
    unsafe {
        std::env::set_var(
            "BUCKYOS_ZONE_DOC",
            serde_json::to_string(&zone_document).unwrap(),
        );
        std::env::set_var(
            "BUCKYOS_THIS_DEVICE",
            serde_json::to_string(&device_doc).unwrap(),
        );
    }

    info!("set env var BUCKYOS_ZONE_DOC,BUCKYOS_THIS_DEVICE OK!");

    let device_session_token_jwt = generate_boot_session_token(&device_doc, &device_private_key)
        .await
        .map_err(|err| {
            error!("generate device session token failed! {}", err);
            return String::from("generate device session token failed!");
        })?;

    //init kernel_service:system_config service
    let syc_cfg_client: SystemConfigClient;
    let mut boot_config_result_str = "".to_string();
    if is_ood {
        let store_is_klog = system_config_store_is_klog();
        let klog_settings = load_klog_buckyos_settings_from_boot_template();
        let keep_system_config = || async {
            if store_is_klog {
                keep_klog_service_for_system_config(
                    &device_doc,
                    &device_private_key,
                    zone_host.as_str(),
                    &zone_document,
                    &klog_settings,
                )
                .await?;
            }
            keep_system_config_service(false).await
        };
        keep_system_config()
            .await
            .map_err(|err| {
                error!("start system_config_service failed! {}", err);
                return String::from("start system_config_service failed!");
            })?;
        //This is ood, so we MUST connect to localhost's system_config_service
        syc_cfg_client = SystemConfigClient::new(None, Some(device_session_token_jwt.as_str()));
        info!("wait for local system-config RPC readiness...");
        if store_is_klog {
            wait_klog_system_config_ready(
                &syc_cfg_client,
                KLOG_SYSTEM_CONFIG_BOOT_TIMEOUT,
                SYSTEM_CONFIG_REQUEST_TIMEOUT,
                keep_system_config,
            )
            .await?;
        } else {
            wait_system_config_ready(
                &syc_cfg_client,
                SYSTEM_CONFIG_BOOT_TIMEOUT,
                SYSTEM_CONFIG_REQUEST_TIMEOUT,
            )
            .await?;
        }
        info!("local system-config RPC ready");
        register_boot_device(device_doc_jwt.as_str(), &device_doc, &syc_cfg_client).await?;

        while boot_config_result_str.is_empty() {
            let get_result = syc_cfg_client.get("boot/config").await;
            match get_result {
                buckyos_api::SytemConfigResult::Err(SystemConfigError::KeyNotFound(_)) => {
                    if !this_is_first_ood {
                        warn!(
                            "boot/config is not ready and this OOD {} is not first OOD {:?}; wait first OOD boot scheduler.",
                            device_name.as_str(),
                            first_ood_name(&zone_document)
                        );
                        tokio::time::sleep(tokio::time::Duration::from_secs(5)).await;
                        continue;
                    }
                    warn!("BuckyOS is started for the first time, enter the BOOT_INIT process...");
                    warn!("Check and upgrade BuckyOS to latest version...");
                    //repo-server is not running, so we need to check and upgrade system by SN.
                    //Here is the only chance to upgrade system to latest version use SN.
                    do_boot_upgreade().await?;

                    wait_ood_device_infos_before_boot_schedule(&zone_document, &syc_cfg_client)
                        .await;

                    warn!("Do boot schedule to generate all system configs...");
                    unsafe {
                        std::env::set_var(
                            "SCHEDULER_SESSION_TOKEN",
                            device_session_token_jwt.clone(),
                        );
                    }
                    debug!(
                        "set var SCHEDULER_SESSION_TOKEN {}",
                        device_session_token_jwt
                    );
                    let boot_result = do_boot_schedule().await;
                    if boot_result.is_ok() {
                        warn!("BuckyOS BOOT_INIT OK, will enter system after 2 secs.");
                        tokio::time::sleep(tokio::time::Duration::from_secs(2)).await;
                    } else {
                        warn!(
                            "do boot schedule failed! {}, will retry after 5 secs...",
                            boot_result.err().unwrap()
                        );
                        tokio::time::sleep(tokio::time::Duration::from_secs(5)).await;
                    }
                }
                buckyos_api::SytemConfigResult::Ok(r) => {
                    boot_config_result_str = r.value.clone();
                    info!("Load boot config OK, {}", boot_config_result_str.as_str());
                }
                _ => {
                    error!(
                        "get boot config failed! {},wait 5 sec to retry...",
                        get_result.err().unwrap()
                    );
                    tokio::time::sleep(tokio::time::Duration::from_secs(5)).await;
                }
            }
        }

        if store_is_klog {
            // boot/config may have been written through another OOD's system-config. Load the
            // trust keys and RBAC policy here now instead of at this instance's next retry.
            if let Err(err) = syc_cfg_client.refresh_trust_keys().await {
                warn!("refresh local system-config trust keys failed: {}", err);
            }
        }

        let zone_config: ZoneConfig = serde_json::from_str(boot_config_result_str.as_str())
            .map_err(|err| {
                error!("parse zone config from boot/config failed! {}", err);
                return String::from("parse zone config from boot/config failed!");
            })?;
        unsafe {
            std::env::set_var("BUCKYOS_ZONE_CONFIG", boot_config_result_str);
        }
        info!("-------------BuckyOS Booted-----------------");

        let node_daemon_login_token_jwt =
            generate_node_daemon_login_token(&device_doc, &device_private_key).map_err(|err| {
                error!("generate node-daemon login token failed! {}", err);
                String::from("generate node-daemon login token failed!")
            })?;

        let mut runtime = BuckyOSRuntime::new("node-daemon", None, BuckyOSRuntimeType::Kernel);
        runtime.fill_policy_by_load_config().await.map_err(|err| {
            error!("fill policy by load config failed! {}", err);
            return String::from("fill policy by load config failed!");
        })?;

        runtime.device_config = Some(device_doc);
        runtime.device_private_key = Some(device_private_key);
        runtime.zone_id = node_identity.zone_did.clone();
        runtime.zone_config = Some(zone_config);
        runtime.session_token = Arc::new(RwLock::new(node_daemon_login_token_jwt));
        runtime.force_https = false;
        set_buckyos_api_runtime(runtime).map_err(|err| {
            error!("register global runtime failed: {}", err);
            String::from("register global runtime failed!")
        })?;
    } else {
        // 非 OOD（ZoneGateway 或普通 Node）：boot 阶段已经先把 cyfs-gateway 拉起来，
        // 这样 RPC 客户端默认指向的 `127.0.0.1:3180/kapi/system_config` 才能被
        // boot routes 转发到 OOD。
        info!(
            "non-ood role {} boot: cyfs-gateway is ready with {} keep_tunnel target(s) before login.",
            role.as_str(),
            keep_tunnels.len()
        );
        let node_daemon_login_token_jwt =
            generate_node_daemon_login_token(&device_doc, &device_private_key).map_err(|err| {
                error!("generate node-daemon login token failed! {}", err);
                String::from("generate node-daemon login token failed!")
            })?;
        let mut runtime = init_buckyos_api_runtime("node-daemon", None, BuckyOSRuntimeType::Kernel)
            .await
            .map_err(|e| {
                error!("init_buckyos_api_runtime failed: {:?}", e);
                return String::from("init_buckyos_api_runtime failed!");
            })?;
        // 让 runtime.get_system_config_url() 走"非 OOD Kernel -> 本机 3180"分支
        // （buckyos-api/runtime.rs 的 get_system_config_url 已识别该 case）。
        runtime.force_https = false;
        runtime.device_private_key = Some(device_private_key.clone());
        {
            let mut session_token = runtime.session_token.write().await;
            *session_token = node_daemon_login_token_jwt;
        }

        // 重试 login。两类失败都会进入 retry：
        //  1) cyfs-gateway 还没就绪：连 127.0.0.1:3180 拒连；
        //  2) 路由到 OOD 但 OOD 还没启动 system-config：RPC 错误。
        let mut attempt = 0u32;
        loop {
            attempt += 1;
            match runtime.login().await {
                Ok(_) => {
                    info!("non-ood boot login OK after {} attempt(s).", attempt);
                    break;
                }
                Err(e) => {
                    warn!(
                        "non-ood boot login failed (attempt {}): {:?}, retry in 5s",
                        attempt, e
                    );
                    tokio::time::sleep(tokio::time::Duration::from_secs(5)).await;
                }
            }
        }

        let zone_config = runtime.zone_config.as_ref().ok_or_else(|| {
            error!("non-ood boot login OK but zone_config is missing");
            String::from("non-ood boot login OK but zone_config is missing")
        })?;
        let zone_config_str = serde_json::to_string(zone_config).map_err(|err| {
            error!("serialize non-ood zone config failed! {}", err);
            String::from("serialize non-ood zone config failed!")
        })?;
        unsafe {
            std::env::set_var("BUCKYOS_ZONE_CONFIG", zone_config_str);
        }
        set_buckyos_api_runtime(runtime).map_err(|err| {
            error!("register global runtime failed: {}", err);
            String::from("register global runtime failed!")
        })?;
    }

    // doc 角色启动流程要求：boot 成功后立刻停掉 OOD 的 finder server。
    // LAN 内 OOD 已经互相建立 keep_tunnel，无需继续应答 finder 广播。
    if let Some(finder) = finder_server {
        finder.stop_udp_server().await;
        info!("OOD finder server stopped after boot.");
    }

    // boot 完成后确认本机 3180（cyfs-gateway）作为独立 zone resolver cache。
    // zone 内 did 命中时在本地闭环；unknown 时回落到 local cache + method provider 链。
    register_zone_resolver_cache(&node_identity.zone_did).await;

    info!(
        "{}@{} boot OK, enter node daemon main loop.",
        &device_name,
        node_identity.zone_did.to_host_name()
    );

    let domain_runtime = build_domain_runtime(
        &node_identity,
        &local_device_doc,
        &local_device_key,
        &zone_document,
    )?;
    // The gateway holds the certificate and the DNS credential.
    if zone_document.get_default_zone_gateway().as_deref() == Some(device_name.as_str()) {
        domain_runtime.spawn();
    }
    let kevent_service = get_kevent_service(&device_name);
    tokio::task::spawn(async move {
        start_node_kevent_service(kevent_service, domain_runtime).await;
        warn!("kevent service returned, node_daemon will continue without kevent http endpoint");
    });

    crate::node_executor_host::spawn_node_executor(
        device_name.clone(),
        node_identity.device_did.to_string(),
        is_desktop,
    );

    node_daemon_main_loop(&device_name, is_ood, is_desktop)
        .await
        .map_err(|err| {
            error!("node daemon main loop failed! {}", err);
            return String::from("node daemon main loop failed!");
        })?;

    Ok(())
}

pub(crate) fn run(matches: ArgMatches) -> std::result::Result<(), String> {
    let mut builder = tokio::runtime::Builder::new_multi_thread();
    if num_cpus::get() < 2 {
        builder.worker_threads(2);
    }
    let runtime = builder.enable_all().build().map_err(|err| {
        error!("create tokio runtime failed: {err}");
        String::from("create tokio runtime failed!")
    })?;

    runtime.block_on(async {
        tokio::select! {
            result = async_main(matches) => result,
            signal = crate::desktop_runtime::termination_signal() => {
                info!("node_daemon received {}, closing the node executor", signal);
                crate::node_executor_host::shutdown_node_executor().await;
                info!("node_daemon stopped; run items keep running");
                std::process::exit(0);
            }
        }
    })
}

#[cfg(test)]
#[path = "system_config_boot_tests.rs"]
mod system_config_boot_tests;

#[cfg(test)]
#[path = "node_daemon_tests.rs"]
mod tests;
