use super::*;
use buckyos_api::*;
use serde::de::DeserializeOwned;
use serde_json::Value;
use system_config::kv_provider::KVStoreProvider;
use system_config::sled_provider::SledStore;

#[path = "../../../../frame/smb_service/src/samba.rs"]
mod samba;

const STAGED: &str = "system-config";

pub(super) fn open(ctx: &mut Context) -> Result<(), Failure> {
    let path = ctx.root.join("local/system_config");
    if !ctx.exists(&path)? {
        return Ok(());
    }
    let copy = ctx.work.join(STAGED);
    copy_tree(&path, &copy).map_err(|e| ctx.error(path.display(), e))?;
    let db = SledStore::open_existing(&copy).map_err(|e| match e {
        sled::Error::Unsupported(_) => ctx.unsupported(path.display(), e),
        _ => ctx.error(path.display(), e),
    })?;
    ctx.snapshot = db.snapshot().map_err(|e| ctx.error(path.display(), e))?;
    for (k, v) in &ctx.snapshot {
        if k.starts_with(b"__meta/revision/") {
            std::str::from_utf8(v)
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .ok_or_else(|| {
                    ctx.unsupported(String::from_utf8_lossy(k), "invalid revision counter")
                })?;
        }
    }
    Ok(())
}

pub(super) fn decode<T: DeserializeOwned>(ctx: &Context, key: &str, bytes: &[u8]) -> Result<T, Failure> {
    serde_json::from_slice(bytes).map_err(|e| ctx.unsupported(key, e))
}

pub(super) fn text<'a>(ctx: &Context, key: &str, bytes: &'a [u8]) -> Result<&'a str, Failure> {
    std::str::from_utf8(bytes).map_err(|e| ctx.unsupported(key, e))
}

pub(super) fn kernel(ctx: &mut Context) -> Result<(), Failure> {
    // Every activated ver0 Zone has this record; a pre-release build may not.
    if ctx.snapshot.keys().any(|k| !k.starts_with(b"__meta/"))
        && !ctx.snapshot.contains_key(BUCKYOS_INFO_KEY.as_bytes())
    {
        return Err(ctx.unsupported(
            BUCKYOS_INFO_KEY,
            "missing: the Zone was installed by a pre-release build",
        ));
    }
    for key in [
        BUCKYOS_INFO_KEY,
        BUCKYOS_DEV_CONFIG_KEY,
        ZONE_PRESENTATION_KEY,
        DOMAIN_HOSTING_KEY,
    ] {
        if let Some(v) = ctx.snapshot.get(key.as_bytes()) {
            match key {
                BUCKYOS_INFO_KEY => decode::<BuckyOSInfo>(ctx, key, v)?.validate(),
                BUCKYOS_DEV_CONFIG_KEY => decode::<BuckyOSDevConfig>(ctx, key, v)?.validate(),
                ZONE_PRESENTATION_KEY => decode::<ZonePresentationConfig>(ctx, key, v)?.validate(),
                _ => decode::<DomainHosting>(ctx, key, v)?.validate(),
            }
            .map_err(|e| ctx.unsupported(key, e))?;
        }
    }
    if let Some(v) = ctx.snapshot.get(b"boot/config".as_slice()) {
        decode::<ZoneConfig>(ctx, "boot/config", v)?
            .zone_document()
            .map_err(|e| ctx.unsupported("boot/config", e))?;
    }
    if let Some(v) = ctx.snapshot.get(ZONE_OWNER_USER_ID_KEY.as_bytes()) {
        validate_zone_owner_user_id(text(ctx, ZONE_OWNER_USER_ID_KEY, v)?)
            .map_err(|e| ctx.unsupported(ZONE_OWNER_USER_ID_KEY, e))?;
    }
    if let Some(v) = ctx.snapshot.get(DEFAULT_DEVICE_KEY.as_bytes()) {
        if decode::<String>(ctx, DEFAULT_DEVICE_KEY, v)?.is_empty() {
            return Err(ctx.unsupported(DEFAULT_DEVICE_KEY, "empty device name"));
        }
    }
    Ok(())
}

pub(super) fn applications(ctx: &mut Context) -> Result<(), Failure> {
    let mut install_settings = None;
    let mut rewrites = Vec::new();
    for (k, v) in &ctx.snapshot {
        let Ok(key) = std::str::from_utf8(k) else {
            continue;
        };
        let parts: Vec<_> = key.split('/').collect();
        match parts.as_slice() {
            ["system", "app_registry"] => decode::<AppRegistry>(ctx, key, v)?
                .validate(&Default::default())
                .map_err(|e| ctx.unsupported(key, e))?,
            ["users", owner, "agents", agent, "spec"] => {
                let spec: AgentSpec = decode(ctx, key, v)?;
                spec.validate().map_err(|e| ctx.unsupported(key, e))?;
                if spec.agent_id.as_str() != *agent
                    || !files::component(owner)
                    || !files::component(agent)
                {
                    return Err(ctx.unsupported(key, "invalid agent identity in registered path"));
                }
                ctx.agents.push(
                    ctx.root
                        .join("data/home")
                        .join(owner)
                        .join("agents")
                        .join(agent),
                );
            }
            ["users", _, "apps", _, "install_record"] => {
                let record: InstallRecord = decode(ctx, key, v)?;
                require(ctx, key, record.schema_version, APP_INSTALL_SCHEMA_VERSION)?;
            }
            ["users", _, "agents", _, "install_record"] => {
                let record: AgentInstallRecord = decode(ctx, key, v)?;
                require(ctx, key, record.schema_version, AGENT_SPEC_SCHEMA_VERSION)?;
            }
            ["system", "scheduler", "install_plan_executions", _] => {
                let record: InstallPlanExecutionRecord = decode(ctx, key, v)?;
                require(ctx, key, record.schema_version, INSTALL_PLAN_EXECUTION_SCHEMA_VERSION)?;
                require(ctx, key, record.plan.schema_version, APP_INSTALL_SCHEMA_VERSION)?;
                if record.key.storage_key() != key {
                    return Err(ctx.unsupported(key, "record of another install plan"));
                }
            }
            ["system", "scheduler", "shortcut_mutations", _, _] => {
                let record: SchedulerShortcutMutationRecord = decode(ctx, key, v)?;
                require(ctx, key, record.schema_version, INSTALL_PLAN_EXECUTION_SCHEMA_VERSION)?;
                require(ctx, key, record.plan.schema_version, INSTALL_PLAN_EXECUTION_SCHEMA_VERSION)?;
                if !record.plan.fingerprint_is_valid() || record.plan.storage_key() != key {
                    return Err(ctx.unsupported(key, "record of another shortcut mutation"));
                }
            }
            ["system", "install_settings"] => {
                let settings: SystemInstallSettings = decode(ctx, key, v)?;
                settings
                    .pre_install_apps
                    .values()
                    .map(PreInstallAppConfig::validate)
                    .chain(settings.agent_templates.values().map(AgentTemplateConfig::validate))
                    .collect::<Result<(), _>>()
                    .map_err(|e| ctx.unsupported(key, e))?;
                install_settings = fixed_pikg_paths(decode(ctx, key, v)?);
            }
            ["services", "control_panel", "app_availability", "policies", id] => {
                let policy: AppAvailabilityPolicy = decode(ctx, key, v)?;
                require(ctx, key, policy.schema_version, APP_AVAILABILITY_SCHEMA_VERSION)?;
                validate_availability_rules(&policy.group_rules, &policy.user_rules)
                    .map_err(|e| ctx.unsupported(key, e))?;
                if policy.app_instance_id.to_string() != *id {
                    return Err(ctx.unsupported(key, "policy of another App instance"));
                }
            }
            ["services", "control_panel", "app_availability", "audit", id, revision] => {
                let entry: Value = decode(ctx, key, v)?;
                if entry["schema_version"] != APP_AVAILABILITY_SCHEMA_VERSION
                    || entry["app_instance_id"] != *id
                    || entry["new_revision"].as_u64().is_none_or(|r| r.to_string() != *revision)
                {
                    return Err(ctx.unsupported(key, "unrecognized availability audit entry"));
                }
            }
            ["users", _, "apps", _, "removal"] => {
                decode::<AppRemovalRequest>(ctx, key, v)?;
            }
            ["services", id, "removal", node] => {
                let report: AppNodeRemovalReport = decode(ctx, key, v)?;
                if report.app_instance_id.to_string() != *id || report.node_id != *node {
                    return Err(ctx.unsupported(key, "report of another App instance or node"));
                }
            }
            ["services", "gateway", "settings"] => {
                ZoneGatewaySettings::parse(text(ctx, key, v)?).map_err(|e| ctx.unsupported(key, e))?;
            }
            ["system", "ext_tools", "desired", id] => {
                ExtToolsDesired::parse(id, text(ctx, key, v)?).map_err(|e| ctx.unsupported(key, e))?;
            }
            ["nodes", node, "config"] => {
                let (config, rewritten) =
                    without_baseline::<NodeConfig>(ctx, key, v, &["/executor/profiles/*"])?;
                if config.node_id != *node {
                    return Err(ctx.unsupported(key, "config of another node"));
                }
                rewrites.extend(rewritten.map(|value| (key.to_owned(), value)));
            }
            ["nodes", _, "settings"] => {
                let (_, rewritten) = without_baseline::<NodeSettings>(
                    ctx,
                    key,
                    v,
                    &["/executor/profiles/*", "/executor/owner_agents"],
                )?;
                rewrites.extend(rewritten.map(|value| (key.to_owned(), value)));
            }
            ["nodes", node, "model_runtime", "settings"] => {
                ModelRuntimeSettings::parse(node, text(ctx, key, v)?)
                    .map_err(|e| ctx.unsupported(key, e))?;
            }
            _ => continue,
        }
    }
    rewrites.extend(install_settings.map(|settings| ("system/install_settings".to_owned(), settings)));
    for (key, value) in rewrites {
        rewrite(ctx, &key, value)?;
    }
    Ok(())
}

/// ver0 executor profiles and the owner Agents policy could declare a runtime `baseline`; it was dropped
/// (ba8842760) and the records no longer accept it. Each `/…/*` pointer names a map whose values held one;
/// the value without it, and the record to write when one was there.
pub(super) fn without_baseline<T: DeserializeOwned>(
    ctx: &Context,
    key: &str,
    bytes: &[u8],
    holders: &[&str],
) -> Result<(T, Option<String>), Failure> {
    let mut value: Value = decode(ctx, key, bytes)?;
    let mut changed = false;
    for holder in holders {
        let (pointer, each) = match holder.strip_suffix("/*") {
            Some(map) => (map, true),
            None => (*holder, false),
        };
        let Some(target) = value.pointer_mut(pointer) else {
            continue;
        };
        let objects: Vec<&mut Value> = match (each, target) {
            (true, Value::Object(map)) => map.values_mut().collect(),
            (false, target) => vec![target],
            _ => Vec::new(),
        };
        for object in objects.into_iter().filter_map(Value::as_object_mut) {
            changed |= object.remove("baseline").is_some();
        }
    }
    let record = serde_json::from_value(value.clone()).map_err(|e| ctx.unsupported(key, e))?;
    Ok((record, changed.then(|| value.to_string())))
}

/// The bundled packages as ver0 named them, with their version in the file name.
const VER0_PIKGS: [(&str, &str, &str); 3] = [
    ("pre_install_apps", "text-editor.buckyos.bns.did", "0.1.0"),
    ("pre_install_apps", "buckyos-systest.buckyos.bns.did", "0.5.2"),
    ("agent_templates", "jarvis.buckyos.bns.did", "0.7.0"),
];

/// `system/install_settings` with ver0's package paths moved to the fixed file names; None when it has none.
fn fixed_pikg_paths(mut settings: Value) -> Option<String> {
    let mut changed = false;
    for (section, app_id, version) in VER0_PIKGS {
        if let Some(path) = settings.pointer_mut(&format!("/{section}/{app_id}/pikg_path")) {
            if *path == format!("data/cache/{app_id}-{version}.pikg") {
                *path = format!("data/cache/{app_id}.pikg").into();
                changed = true;
            }
        }
    }
    changed.then(|| settings.to_string())
}

/// Writes `key` into the staged system-config. All readers share one change of the store.
pub(super) fn rewrite(ctx: &mut Context, key: &str, value: String) -> Result<(), Failure> {
    let staged = ctx.work.join(STAGED);
    let db = SledStore::open_existing(&staged).map_err(|e| ctx.error(key, e))?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .map_err(|e| ctx.error(key, e))?;
    runtime.block_on(db.set(key.to_owned(), value)).map_err(|e| ctx.error(key, e))?;
    let target = ctx.root.join("local/system_config");
    if !ctx.changes.iter().any(|change| change.target == target) {
        ctx.changes.push(Change { target, staged: Some(staged), permissions_from: None });
    }
    Ok(())
}

fn require(ctx: &Context, key: &str, actual: u32, target: u32) -> Result<(), Failure> {
    if actual == target {
        Ok(())
    } else {
        Err(ctx.unsupported(key, format!("actual schema {actual}, target {target}")))
    }
}

/// The configuration subscription's trust table, source list, node-local
/// test file and the feed state of each service that subscribes
/// (design/arch/config_feed.md).
pub(super) fn config_feed(ctx: &mut Context) -> Result<(), Failure> {
    for (k, v) in &ctx.snapshot {
        let Ok(key) = std::str::from_utf8(k) else {
            continue;
        };
        if key == config_feed::PUBLISHER_TRUST_KEY || key == config_feed::SOURCES_KEY {
            let raw = std::str::from_utf8(v).map_err(|e| ctx.unsupported(key, e))?;
            let parsed = if key == config_feed::PUBLISHER_TRUST_KEY {
                config_feed::parse_trust_document(raw).map(drop)
            } else {
                config_feed::parse_sources_document(raw).map(drop)
            };
            parsed.map_err(|e| ctx.unsupported(key, e))?;
        }
    }
    let local = config_feed::default_local_test_file(&ctx.root);
    if ctx.exists(&local)? {
        let raw = std::fs::read_to_string(&local).map_err(|e| ctx.error(local.display(), e))?;
        config_feed::parse_local_test_document(&raw).map_err(|e| ctx.unsupported(local.display(), e))?;
    }
    for (dir, namespace) in [
        ("data/aicc/config_feed", "aicc"),
        ("data/var/local-models/config_feed", "local-models"),
        ("data/var/control-panel/config_feed", "local-models"),
    ] {
        for store in ctx.entries(&ctx.root.join(dir))? {
            let versioned = store
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| config_feed::store_dir_compat_version(name, namespace).is_some());
            if versioned && ctx.exists(&store)? {
                config_feed::check_store(&store).map_err(|e| ctx.unsupported(store.display(), e))?;
            }
        }
    }
    Ok(())
}

pub(super) fn settings(ctx: &mut Context) -> Result<(), Failure> {
    for (k, v) in &ctx.snapshot {
        let Ok(key) = std::str::from_utf8(k) else {
            continue;
        };
        let parts: Vec<_> = key.split('/').collect();
        match parts.as_slice() {
            ["services", "aicc", "driver_metadata" | "settings"] => {
                let raw = std::str::from_utf8(v).map_err(|e| ctx.unsupported(key, e))?;
                aicc::validate_persisted_settings(key, raw).map_err(|e| ctx.unsupported(key, e))?;
            }
            ["services", "smb-service", "latest_users"] => {
                let _: Vec<samba::SmbUserItem> = decode(ctx, key, v)?;
            }
            ["services", "smb-service", "latest_smb_items"] => {
                let _: Vec<samba::SmbItem> = decode(ctx, key, v)?;
            }
            ["users", _, "samba", "settings"] => {
                let _: samba::UserSambaInfo = decode(ctx, key, v)?;
            }
            ["users", _, "apps", "text-editor.buckyos.bns.did", "settings"] => {
                let d: Value = decode(ctx, key, v)?;
                if d["schema_version"] != 1 {
                    return Err(ctx.unsupported(key, "Text Editor requires schema_version 1"));
                }
            }
            [
                "services",
                service @ ("nfs-server" | "homestation" | "msg-center" | "local-models"),
                "settings",
            ] => {
                let raw = text(ctx, key, v)?;
                match *service {
                    "nfs-server" => NfsServerSettings::parse(raw).map(drop),
                    "homestation" => HomeStationSettings::parse(raw).map(drop),
                    "msg-center" => MsgCenterSettings::parse(raw).map(drop),
                    _ => LocalModelsSettings::parse(raw).map(drop),
                }
                .map_err(|e| ctx.unsupported(key, e))?;
            }
            ["services", "control_panel", "settings", "pikg_staging"] => {
                StagingQuota::parse(text(ctx, key, v)?).map_err(|e| ctx.unsupported(key, e))?;
            }
            _ => (),
        }
    }
    let local = ctx.root.join("etc/aicc/driver_metadata/local");
    if ctx.exists(&local)? {
        aicc::validate_local_metadata_dir(&local).map_err(|e| ctx.unsupported(local.display(), e))?;
    }
    aiworkspace_settings(ctx)
}

fn aiworkspace_settings(ctx: &mut Context) -> Result<(), Failure> {
    const KEY: &str = "services/aiworkspace/settings";
    let Some(bytes) = ctx.snapshot.get(KEY.as_bytes()) else {
        return Ok(());
    };
    let mut settings: Value = decode(ctx, KEY, bytes)?;
    if settings["schema"] != AIWORKSPACE_SETTINGS_V1 {
        return AiWorkspaceSettings::parse(text(ctx, KEY, bytes)?)
            .map(drop)
            .map_err(|e| ctx.unsupported(KEY, e));
    }
    settings["schema"] = AIWORKSPACE_SETTINGS_SCHEMA.into();
    if settings["max_asset_bytes"] == (32_u64 << 20) {
        settings["max_asset_bytes"] = AiWorkspaceSettings::default().max_asset_bytes.into();
    }
    let raw = settings.to_string();
    AiWorkspaceSettings::parse(&raw).map_err(|e| ctx.unsupported(KEY, e))?;

    rewrite(ctx, KEY, raw)
}

/// `users/<user>/desktop/<phone|pad|pc>/<layout|taskbar|appearance>`: how a user arranged the desktop on each
/// kind of device. The Desktop alone knows what is inside; `v` names its format (`SESSION_FORMAT`).
pub(super) fn desktop_sessions(ctx: &mut Context) -> Result<(), Failure> {
    for (k, v) in &ctx.snapshot {
        let Ok(key) = std::str::from_utf8(k) else {
            continue;
        };
        let parts: Vec<_> = key.split('/').collect();
        if let ["users", _, "desktop", "phone" | "pad" | "pc", "layout" | "taskbar" | "appearance"] = parts.as_slice() {
            if decode::<Value>(ctx, key, v)?["v"] != 1 {
                return Err(ctx.unsupported(key, "the Desktop reads format 1"));
            }
        }
    }
    Ok(())
}

/// `users/<user>/invoke/<action>` and `system/invoke/<action>`: the App page control-panel's `invoke.resolve`
/// opens for an intent. Only read so far; nothing in the system writes them yet.
pub(super) fn invoke_handlers(ctx: &mut Context) -> Result<(), Failure> {
    for (k, v) in &ctx.snapshot {
        let Ok(key) = std::str::from_utf8(k) else {
            continue;
        };
        let parts: Vec<_> = key.split('/').collect();
        let handler = match parts.as_slice() {
            ["users", user, "invoke", action] => files::component(user) && files::component(action),
            ["system", "invoke", action] => files::component(action),
            ["users", _, "invoke", ..] | ["system", "invoke", ..] => false,
            _ => continue,
        };
        if !handler {
            return Err(ctx.unsupported(key, "unrecognized intent handler key"));
        }
        InvokeHandler::parse(text(ctx, key, v)?).map_err(|e| ctx.unsupported(key, e))?;
    }
    Ok(())
}

pub(super) fn terminal_layouts(ctx: &mut Context) -> Result<(), Failure> {
    for (k, v) in &ctx.snapshot {
        let Ok(key) = std::str::from_utf8(k) else {
            continue;
        };
        if key.starts_with(terminal_layout::PREFIX) {
            terminal_layout::Layout::parse(key, text(ctx, key, v)?)
                .map_err(|e| ctx.unsupported(key, e))?;
        }
    }
    Ok(())
}
