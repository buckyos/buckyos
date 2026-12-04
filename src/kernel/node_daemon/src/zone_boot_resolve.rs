// Boot 阶段 Zone Document 的 resolve 与 accept。
//
// 设计依据 design/arch/BuckyOS Booting阶段 resolve-did-document的特殊处理说明.md：
//  - Resolve 是发现，Accept 是 Boot 状态机决策（§5 / §17.1）；
//  - First Boot：resolve 失败或结果不可接受 => Boot Failed（§8.1）；
//  - Warm Restart：失败 / 不可平滑演进 => 忽略新结果，
//    用 Last Known Good State 继续启动（§8.2 / §9 / §10）；
//  - 唯一 OOD 的 Warm Restart 不等 resolve，直接用 Last Known Good State 启动，
//    启动后在后台 resolve，接受的结果用于下一次启动（§8.3）；
//  - Boot 永不在线 resolve Owner Document，Root Trust 只来自
//    node_identity（§12 / §13），更新 Owner Document 必须走维护流程（§15）。
//
// name-client 重构后的配套（buckyos-base doc/已有did-resolver介绍.md）：
//  - dns_resolver 已降级为补充源，普通 resolve 默认跳过；
//  - Boot 直接查询 DNS TXT，并用 node_identity 里的 owner key 在本地闭环验签。
//
// 信任纪律：来自网络的 candidate 只接受 Jwt 形态且必须用本地 owner key 验签通过；
// JsonLd 形态结构上不携带签名，在 Boot 阶段一律拒绝（Boot 的信任锚是激活时建立
// 的 Root Trust，不是 HTTPS/CA）。本地文件（debug override / LKGS）与
// node_identity 同级信任，允许 JsonLd，但同样要通过 key material 锚定检查。

use std::path::{Path, PathBuf};
use std::time::Duration;

use jsonwebtoken::jwk::Jwk;
use jsonwebtoken::DecodingKey;
use log::*;
use serde::{Deserialize, Serialize};

use buckyos_api::LocalNodeIdentityConfig;
use buckyos_kit::{buckyos_get_unix_timestamp, get_buckyos_system_etc_dir};
use name_client::{
    resolve_did_ex, select_or_error, DnsProvider, LockOptions, ResolveOpts, Revision, Source,
    SourceRef, GLOBAL_NAME_CLIENT,
};
use name_lib::{
    DIDDocumentTrait, DidDocType, EncodedDocument, OwnerDocument, ZoneBootDocument, ZoneDocument,
    DID,
};

use crate::boot::NodeRole;

const ZONE_LKGS_SCHEMA: &str = "buckyos.zone_lkgs.v1";
// 单步发现超时：web well-known 在 zone 未启动时是 TCP 层黑洞，必须有上限，
// 否则 First Boot 会卡在权威源探测上。
const DISCOVER_STEP_TIMEOUT_SECS: u64 = 10;
// 后台刷新：运行时间越长，下一次启动用的 Last Known Good State 越不能是启动时的旧文档。
const ZONE_REFRESH_INTERVAL: Duration = Duration::from_secs(60 * 60);
const ZONE_REFRESH_RETRY_BASE: Duration = Duration::from_secs(30);
const ZONE_REFRESH_RETRY_MAX: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootMode {
    FirstBoot,
    WarmRestart,
}

impl BootMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            BootMode::FirstBoot => "first_boot",
            BootMode::WarmRestart => "warm_restart",
        }
    }
}

// Smooth Upgrade 检查结果（Boot 文档 §17.2）。Incompatible 不是错误，
// 而是"resolve 到了当前启动状态机不能接受的结果"（§11）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SmoothUpgradeResult {
    Compatible,
    // candidate 的 iat 比当前状态旧（回滚保护）
    IncompatibleVersionRollback,
    // 相同 iat 对应不同文档内容，revision 冲突
    IncompatibleRevisionConflict,
    // 单 OOD <-> 多 OOD 共识集群是运行模型质变，不能通过 Boot 自动完成（§7）
    IncompatibleConsensusModelChanged,
    // candidate 里 zone 不再有任何 OOD，系统无法运行
    IncompatibleMembershipChange,
    // 本节点在 zone 中的角色发生变化（OOD/Gateway/Node 互转），
    // 必须走受控流程，Boot 不自动接受（§11 "可能导致系统失去管理入口"）
    IncompatibleRoleChange,
}

impl SmoothUpgradeResult {
    pub fn as_str(&self) -> &'static str {
        match self {
            SmoothUpgradeResult::Compatible => "compatible",
            SmoothUpgradeResult::IncompatibleVersionRollback => "version_rollback",
            SmoothUpgradeResult::IncompatibleRevisionConflict => "revision_conflict",
            SmoothUpgradeResult::IncompatibleConsensusModelChanged => "consensus_model_changed",
            SmoothUpgradeResult::IncompatibleMembershipChange => "membership_change",
            SmoothUpgradeResult::IncompatibleRoleChange => "self_role_changed",
        }
    }
}

// Last Known Good State：上一次被 Boot 状态机 Accept 的 Zone Document（§9）。
// 与 name-client 的 did cache 不同，LKGS 是显式 Accept 决策的产物，只增不淘汰，
// 是 Warm Restart 场景的安全堡垒；did cache 只是解析加速。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LastKnownZoneState {
    pub schema: String,
    pub accepted_at: u64,
    pub zone_document: ZoneDocument,
}

fn zone_lkgs_file_path(etc_dir: &Path, zone_did: &DID) -> PathBuf {
    etc_dir.join(format!("{}.zone_lkgs.json", zone_did.to_raw_host_name()))
}

// 比较 Jwk 的关键材料（kty/crv/x），忽略 kid/alg/use 等元数据字段：
// 两份指向同一把 ed25519 公钥的 Jwk 可能携带不同的元数据。
fn jwk_key_material(jwk: &Jwk) -> Option<(String, String, String)> {
    let value = serde_json::to_value(jwk).ok()?;
    let get = |k: &str| value.get(k).and_then(|v| v.as_str()).map(|s| s.to_string());
    Some((get("kty")?, get("crv").unwrap_or_default(), get("x")?))
}

// Boot 阶段对 candidate 的核心校验（Resolve 复用能力里的 Verify 部分，§5）：
//  - id 必须是本节点所在 zone；
//  - owner 与 node_identity 一致（缺省则填充）；
//  - 文档声明的 zone 签名 key 必须等于激活时写入 node_identity 的 owner key
//    （Root Trust 锚定；对 Jwt 形态这与验签互为印证，对本地 JsonLd 形态这是唯一锚）。
fn normalize_zone_document_with_local_trust(
    mut zone_document: ZoneDocument,
    node_identity: &LocalNodeIdentityConfig,
) -> Result<ZoneDocument, String> {
    if zone_document.id != node_identity.zone_did {
        return Err(format!(
            "zone document id {} does not match node_identity zone_did {}",
            zone_document.id.to_string(),
            node_identity.zone_did.to_string()
        ));
    }
    if zone_document.owner.is_valid() {
        if zone_document.owner != node_identity.owner_did {
            return Err(format!(
                "zone document owner {} does not match node_identity owner_did {}",
                zone_document.owner.to_string(),
                node_identity.owner_did.to_string()
            ));
        }
    } else {
        zone_document.owner = node_identity.owner_did.clone();
    }

    let default_key = zone_document
        .get_default_key()
        .ok_or_else(|| "zone document's owner key is missing".to_string())?;
    let candidate_material = jwk_key_material(&default_key)
        .ok_or_else(|| "zone document's owner key is not a valid jwk".to_string())?;
    let local_material = jwk_key_material(&node_identity.owner_public_key)
        .ok_or_else(|| "node_identity owner_public_key is not a valid jwk".to_string())?;
    if candidate_material != local_material {
        return Err(
            "zone document's key does not match local root trust (node_identity owner key)"
                .to_string(),
        );
    }
    Ok(zone_document)
}

// 网络来源的 Zone Document candidate：只接受 Jwt + 本地 owner key 验签。
fn decode_signed_zone_document(
    doc: &EncodedDocument,
    node_identity: &LocalNodeIdentityConfig,
    owner_public_key: &DecodingKey,
) -> Result<ZoneDocument, String> {
    match doc {
        EncodedDocument::Jwt(_) => {
            let zone_document = ZoneDocument::decode(doc, Some(owner_public_key))
                .map_err(|err| format!("verify zone document jwt failed: {}", err))?;
            normalize_zone_document_with_local_trust(zone_document, node_identity)
        }
        EncodedDocument::JsonLd(_) => {
            Err("boot resolve only accepts owner-signed jwt zone document from network".to_string())
        }
    }
}

// 网络来源的 Zone Boot Document candidate：只接受 Jwt + 本地 owner key 验签，
// 然后无损转换为 ZoneDocument。
fn decode_signed_zone_boot_document(
    doc: &EncodedDocument,
    node_identity: &LocalNodeIdentityConfig,
    owner_public_key: &DecodingKey,
) -> Result<ZoneDocument, String> {
    if !matches!(doc, EncodedDocument::Jwt(_)) {
        return Err(
            "boot resolve only accepts owner-signed jwt zone boot document from network"
                .to_string(),
        );
    }
    let boot_document = ZoneBootDocument::decode(doc, Some(owner_public_key))
        .map_err(|err| format!("verify zone boot document jwt failed: {}", err))?;
    zone_boot_document_to_zone_document(boot_document, &doc.to_string(), node_identity)
}

fn zone_boot_document_to_zone_document(
    mut boot_document: ZoneBootDocument,
    boot_jwt: &str,
    node_identity: &LocalNodeIdentityConfig,
) -> Result<ZoneDocument, String> {
    boot_document.id = Some(node_identity.zone_did.clone());
    if let Some(owner) = boot_document.owner.as_ref() {
        if owner != &node_identity.owner_did {
            return Err(format!(
                "zone boot document owner {} does not match node_identity owner_did {}",
                owner.to_string(),
                node_identity.owner_did.to_string()
            ));
        }
    } else {
        boot_document.owner = Some(node_identity.owner_did.clone());
    }
    boot_document.owner_key = Some(node_identity.owner_public_key.clone());
    let zone_document = boot_document.to_zone_document(&boot_jwt.to_string());
    normalize_zone_document_with_local_trust(zone_document, node_identity)
}

// -------------------- Last Known Good State --------------------

fn load_last_known_zone_state_in(
    etc_dir: &Path,
    node_identity: &LocalNodeIdentityConfig,
) -> Option<LastKnownZoneState> {
    let path = zone_lkgs_file_path(etc_dir, &node_identity.zone_did);
    if !path.exists() {
        return None;
    }
    let content = match std::fs::read_to_string(&path) {
        Ok(content) => content,
        Err(err) => {
            warn!(
                "read last known zone state {} failed, treat as first boot: {}",
                path.display(),
                err
            );
            return None;
        }
    };
    let state: LastKnownZoneState = match serde_json::from_str(&content) {
        Ok(state) => state,
        Err(err) => {
            warn!(
                "parse last known zone state {} failed, treat as first boot: {}",
                path.display(),
                err
            );
            return None;
        }
    };
    if state.schema != ZONE_LKGS_SCHEMA {
        warn!(
            "last known zone state {} has unsupported schema '{}', treat as first boot",
            path.display(),
            state.schema
        );
        return None;
    }
    // LKGS 与 node_identity 同级信任，但仍做锚定检查，防 zone 切换 / 重新激活后
    // 读到旧 zone 的残留状态。
    match normalize_zone_document_with_local_trust(state.zone_document.clone(), node_identity) {
        Ok(zone_document) => Some(LastKnownZoneState {
            schema: state.schema,
            accepted_at: state.accepted_at,
            zone_document,
        }),
        Err(err) => {
            warn!(
                "last known zone state {} does not match current node_identity, treat as first boot: {}",
                path.display(),
                err
            );
            None
        }
    }
}

fn persist_last_known_zone_state_in(
    etc_dir: &Path,
    zone_document: &ZoneDocument,
) -> std::io::Result<()> {
    let path = zone_lkgs_file_path(etc_dir, &zone_document.id);
    let state = LastKnownZoneState {
        schema: ZONE_LKGS_SCHEMA.to_string(),
        accepted_at: buckyos_get_unix_timestamp(),
        zone_document: zone_document.clone(),
    };
    let body = serde_json::to_string_pretty(&state)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    // 写 tmp 再 rename，避免写一半掉电产生损坏的 LKGS。
    let tmp_path = path.with_extension("json.tmp");
    std::fs::write(&tmp_path, body.as_bytes())?;
    std::fs::rename(&tmp_path, &path)?;
    info!("persist last known zone state -> {}", path.display());
    Ok(())
}

// 激活把自己签出的 Zone Document 写成 Last Known Good State：首次启动即按
// Warm Restart 走，不依赖自己的域名可达。写不成时旧状态不再适用，一并删除，
// 启动退回 First Boot。
pub(crate) fn replace_last_known_zone_state_in(etc_dir: &Path, zone_document: &ZoneDocument) {
    if let Err(err) = persist_last_known_zone_state_in(etc_dir, zone_document) {
        warn!("persist activated zone state failed: {}", err);
        let _ = std::fs::remove_file(zone_lkgs_file_path(etc_dir, &zone_document.id));
    }
}

// -------------------- Smooth Upgrade 检查（§7 / §17.2） --------------------

pub fn check_zone_smooth_upgrade(
    current: &ZoneDocument,
    candidate: &ZoneDocument,
    device_name: &str,
) -> SmoothUpgradeResult {
    // revision 只以 iat 排序；同 iat 的不同内容是冲突。
    if candidate.iat < current.iat {
        return SmoothUpgradeResult::IncompatibleVersionRollback;
    }
    if candidate.iat == current.iat && candidate != current {
        return SmoothUpgradeResult::IncompatibleRevisionConflict;
    }

    let current_ood_count = current.oods.iter().filter(|o| o.node_type.is_ood()).count();
    let candidate_ood_count = candidate
        .oods
        .iter()
        .filter(|o| o.node_type.is_ood())
        .count();

    if candidate_ood_count == 0 {
        return SmoothUpgradeResult::IncompatibleMembershipChange;
    }
    // 1 OOD <-> N OOD（N>1）：单机模式与共识集群互转是运行模型质变（§7），
    // 不能通过普通 Boot Resolve 自动完成；多 OOD 之间的数量变化（如 3->5）
    // 可基于 membership change 平滑过渡，放行。
    if (current_ood_count == 1) != (candidate_ood_count == 1) {
        return SmoothUpgradeResult::IncompatibleConsensusModelChanged;
    }

    let current_role = NodeRole::from_zone_document(current, device_name);
    let candidate_role = NodeRole::from_zone_document(candidate, device_name);
    if current_role != candidate_role {
        return SmoothUpgradeResult::IncompatibleRoleChange;
    }

    SmoothUpgradeResult::Compatible
}

// -------------------- 发现层（Resolve，不做接受决策） --------------------

// debug override：`{zone_host}.zone.json` 存在时人工短路网络发现，
// 用于离线环境绕开 DNS（保留原有语义）。文件损坏视为配置错误，直接失败。
fn load_debug_zone_document_override(
    node_identity: &LocalNodeIdentityConfig,
    owner_public_key: &DecodingKey,
) -> Result<Option<ZoneDocument>, String> {
    let path = get_buckyos_system_etc_dir().join(format!(
        "{}.zone.json",
        node_identity.zone_did.to_raw_host_name()
    ));
    if !path.exists() {
        return Ok(None);
    }
    warn!(
        "debug zone document override {} exists, skip network discovery",
        path.display()
    );
    let content = std::fs::read_to_string(&path).map_err(|err| {
        format!(
            "read debug zone document {} failed: {}",
            path.display(),
            err
        )
    })?;
    let encoded_doc = EncodedDocument::from_str(content.trim().to_string()).map_err(|err| {
        format!(
            "parse debug zone document {} failed: {}",
            path.display(),
            err
        )
    })?;

    // debug 文件与 node_identity 同级信任：JsonLd 也放行，但同样过锚定检查。
    if let Ok(zone_document) = ZoneDocument::decode(&encoded_doc, Some(owner_public_key)) {
        return normalize_zone_document_with_local_trust(zone_document, node_identity).map(Some);
    }
    let boot_document =
        ZoneBootDocument::decode(&encoded_doc, Some(owner_public_key)).map_err(|err| {
            format!(
                "parse debug zone document {} as zone/boot document failed: {}",
                path.display(),
                err
            )
        })?;
    zone_boot_document_to_zone_document(boot_document, &encoded_doc.to_string(), node_identity)
        .map(Some)
}

async fn discover_step<F>(step_name: &str, fut: F) -> Result<EncodedDocument, String>
where
    F: std::future::Future<Output = name_lib::NSResult<EncodedDocument>>,
{
    match tokio::time::timeout(Duration::from_secs(DISCOVER_STEP_TIMEOUT_SECS), fut).await {
        Ok(Ok(doc)) => Ok(doc),
        Ok(Err(err)) => Err(format!("{}: {}", step_name, err)),
        Err(_) => Err(format!(
            "{}: timeout after {}s",
            step_name, DISCOVER_STEP_TIMEOUT_SECS
        )),
    }
}

async fn discover_zone_boot_from_dns(
    dns_provider: &dyn Source,
    zone_did: &DID,
    node_identity: &LocalNodeIdentityConfig,
    owner_public_key: &DecodingKey,
) -> Result<ZoneDocument, String> {
    // 直查 DNS 来源(不经 resolver 管线):本地 owner key 验签,不依赖发布状态。
    let opts = ResolveOpts::default()
        .strictly_offline()
        .normalize(Duration::from_secs(DISCOVER_STEP_TIMEOUT_SECS));
    discover_step("dns_direct(boot)", async {
        let answer = dns_provider
            .get_document(zone_did, &DidDocType::Boot, &Revision::current(), &opts)
            .await;
        answer.body.ok_or_else(|| {
            name_lib::NSError::NotFound(format!(
                "boot document for {}: {}",
                zone_did.to_string(),
                answer.reason.unwrap_or_else(|| "no answer".to_string())
            ))
        })
    })
    .await
    .and_then(|doc| decode_signed_zone_boot_document(&doc, node_identity, owner_public_key))
}

// 发现一个可验证的 Zone Document candidate。两条路径按顺序，first-win：
//  1. resolve_did 管线取 Zone Document（did:bns 合约、Warm Restart 时仍在线的
//     权威发布面、did cache 都可能给出回答）；
//  2. 直查 dns_resolver 取 TXT 引导文档，用本地 owner key 验签，不依赖
//     尚未启动的 Zone HTTPS authority。
// 所有路径的产物都必须通过"Jwt + 本地 owner key 验签 + Root Trust 锚定"。
async fn discover_zone_document(
    node_identity: &LocalNodeIdentityConfig,
    owner_public_key: &DecodingKey,
    opts: ResolveOpts,
) -> Result<ZoneDocument, String> {
    let zone_did = &node_identity.zone_did;
    let mut failures: Vec<String> = Vec::new();

    let current = Revision::current();
    match discover_step("resolve_did(zone)", async {
        let result =
            resolve_did_ex(zone_did, Some(DidDocType::Zone), current.clone(), opts).await?;
        select_or_error(&result, &current)
    })
    .await
    .and_then(|doc| decode_signed_zone_document(&doc, node_identity, owner_public_key))
    {
        Ok(zone_document) => {
            info!("boot discover: got zone document via resolve_did pipeline");
            return Ok(zone_document);
        }
        Err(err) => {
            info!("boot discover: {}", err);
            failures.push(err);
        }
    }

    let dns_provider = DnsProvider::new(None);
    match discover_zone_boot_from_dns(&dns_provider, zone_did, node_identity, owner_public_key)
        .await
    {
        Ok(zone_document) => {
            info!("boot discover: got zone boot document via direct dns query (local-verified)");
            return Ok(zone_document);
        }
        Err(err) => {
            info!("boot discover: {}", err);
            failures.push(err);
        }
    }

    Err(failures.join("; "))
}

// -------------------- Accept 状态机（§16） --------------------

// Boot 阶段解析 Zone Document 的入口。返回 Ok 即"当前节点接受、可用于继续启动
// 的 Zone Document"；返回 Err 即 Boot Failed（只在 First Boot 或 debug 配置
// 损坏时发生）。
pub async fn boot_resolve_zone_document(
    node_identity: &LocalNodeIdentityConfig,
) -> Result<ZoneDocument, String> {
    let owner_public_key = DecodingKey::from_jwk(&node_identity.owner_public_key)
        .map_err(|err| format!("parse owner public key from node_identity failed: {}", err))?;

    // debug override：显式人工短路，不参与 LKGS 演进。
    if let Some(zone_document) =
        load_debug_zone_document_override(node_identity, &owner_public_key)?
    {
        update_zone_document_cache(&zone_document).await;
        return Ok(zone_document);
    }

    let etc_dir = get_buckyos_system_etc_dir();
    let last_known = load_last_known_zone_state_in(etc_dir.as_path(), node_identity);
    let boot_mode = if last_known.is_some() {
        BootMode::WarmRestart
    } else {
        BootMode::FirstBoot
    };
    info!(
        "boot resolve zone document: mode={}, zone={}",
        boot_mode.as_str(),
        node_identity.zone_did.to_string()
    );

    let accepted = match last_known {
        Some(state) if is_only_ood(&state.zone_document, &node_identity.device_name) => {
            info!(
                "warm restart: boot with last known good state (accepted_at={}, iat={}), refresh it in the background",
                state.accepted_at,
                state.zone_document.iat
            );
            spawn_zone_document_refresh(
                node_identity.clone(),
                owner_public_key,
                state.zone_document.clone(),
            );
            state.zone_document
        }
        last_known => {
            let candidate =
                discover_zone_document(node_identity, &owner_public_key, default_resolve_opts())
                    .await;
            accept_zone_document(etc_dir.as_path(), node_identity, last_known, candidate)?
        }
    };

    // Accept 之后写入 did cache：让本进程（及 runtime 各组件）后续 resolve
    // 当前 zone 的 did 时有确定回答。cache 只是投影，Accept 决策不依赖它。
    update_zone_document_cache(&accepted).await;
    Ok(accepted)
}

fn default_resolve_opts() -> ResolveOpts {
    GLOBAL_NAME_CLIENT
        .get()
        .map(|client| client.default_resolve_opts())
        .unwrap_or_default()
}

// 唯一的 OOD 启动时不依赖任何别的设备；其它角色和多 OOD 要靠 Zone Document 里
// 当前的 OOD 列表才能进入 Zone，仍然先 resolve。
fn is_only_ood(zone_document: &ZoneDocument, device_name: &str) -> bool {
    let mut oods = zone_document
        .oods
        .iter()
        .filter(|ood| ood.node_type.is_ood());
    oods.next().is_some_and(|ood| ood.name == device_name) && oods.next().is_none()
}

// 本节点已经在应答自己的 Zone（zone locker），did cache 里是启动时投影的文档，
// 都不能当作新结果，所以绕开它们。
fn spawn_zone_document_refresh(
    node_identity: LocalNodeIdentityConfig,
    owner_public_key: DecodingKey,
    booted: ZoneDocument,
) {
    tokio::spawn(async move {
        let mut failures = 0u32;
        loop {
            let opts = default_resolve_opts()
                .without_zone_lock()
                .without_local_cache();
            let wait =
                match discover_zone_document(&node_identity, &owner_public_key, opts).await {
                    Ok(candidate) => {
                        failures = 0;
                        refresh_last_known_zone_state(
                            get_buckyos_system_etc_dir().as_path(),
                            &node_identity,
                            &booted,
                            candidate,
                        );
                        ZONE_REFRESH_INTERVAL
                    }
                    Err(err) => {
                        let wait = ZONE_REFRESH_RETRY_BASE
                            .saturating_mul(1 << failures.min(16))
                            .min(ZONE_REFRESH_RETRY_MAX);
                        failures += 1;
                        info!(
                            "refresh zone document failed ({}), keep last known good state, retry in {}s",
                            err,
                            wait.as_secs()
                        );
                        wait
                    }
                };
            tokio::time::sleep(wait).await;
        }
    });
}

// 与启动时同一套 Accept 决策；只改 LKGS，运行中的系统继续用启动时的文档。
fn refresh_last_known_zone_state(
    etc_dir: &Path,
    node_identity: &LocalNodeIdentityConfig,
    booted: &ZoneDocument,
    candidate: ZoneDocument,
) {
    let last_known = load_last_known_zone_state_in(etc_dir, node_identity);
    match accept_zone_document(etc_dir, node_identity, last_known, Ok(candidate)) {
        Ok(accepted) if accepted != *booted => warn!(
            "zone document changed while running: iat {} -> {}, oods {:?} -> {:?}, sn {:?} -> {:?}. This node keeps running with the one it booted with; the new one is used from the next start",
            booted.iat,
            accepted.iat,
            ood_names(booted),
            ood_names(&accepted),
            booted.sn,
            accepted.sn
        ),
        Ok(_) => {}
        Err(err) => warn!("refresh zone document: {}", err),
    }
}

fn ood_names(zone_document: &ZoneDocument) -> Vec<&str> {
    zone_document
        .oods
        .iter()
        .map(|ood| ood.name.as_str())
        .collect()
}

fn accept_zone_document(
    etc_dir: &Path,
    node_identity: &LocalNodeIdentityConfig,
    last_known: Option<LastKnownZoneState>,
    candidate: Result<ZoneDocument, String>,
) -> Result<ZoneDocument, String> {
    let accepted = match (last_known, candidate) {
        (None, Ok(candidate)) => {
            // First Boot：Success + Acceptable => Persist As Known Good State（§16.1）
            info!(
                "first boot: accept zone document (iat={}, oods={})",
                candidate.iat,
                candidate.oods.len()
            );
            if let Err(err) = persist_last_known_zone_state_in(etc_dir, &candidate) {
                warn!("persist last known zone state failed: {}", err);
            }
            candidate
        }
        (None, Err(err)) => {
            // First Boot 失败是合理结果：系统尚未建立任何 Last Known Good State（§8.1）。
            return Err(format!(
                "first boot: resolve zone document failed, boot failed: {}",
                err
            ));
        }
        (Some(state), Ok(candidate)) => {
            if candidate == state.zone_document {
                info!(
                    "warm restart: resolved zone document is identical to last known good state (iat={})",
                    candidate.iat
                );
                candidate
            } else {
                match check_zone_smooth_upgrade(
                    &state.zone_document,
                    &candidate,
                    &node_identity.device_name,
                ) {
                    SmoothUpgradeResult::Compatible => {
                        info!(
                            "warm restart: accept new zone document (current iat={} -> candidate iat={})",
                            state.zone_document.iat,
                            candidate.iat
                        );
                        if let Err(err) = persist_last_known_zone_state_in(etc_dir, &candidate) {
                            warn!("persist last known zone state failed: {}", err);
                        }
                        candidate
                    }
                    incompatible => {
                        // §17.3：忽略时保留明确日志（当前版本 / candidate 版本 /
                        // 忽略原因 / boot 模式 / 继续使用 LKGS）。
                        warn!(
                            "warm restart: resolved zone document (iat={}) is NOT smoothly evolvable from last known good state (iat={}), reason={}. Ignore it and continue booting with last known good state.",
                            candidate.iat,
                            state.zone_document.iat,
                            incompatible.as_str()
                        );
                        state.zone_document
                    }
                }
            }
        }
        (Some(state), Err(err)) => {
            // Warm Restart：resolve 失败不应导致系统不可用（§8.2 / §10）。
            warn!(
                "warm restart: resolve zone document failed ({}). Continue booting with last known good state (accepted_at={}, iat={}).",
                err,
                state.accepted_at,
                state.zone_document.iat
            );
            state.zone_document
        }
    };
    Ok(accepted)
}

async fn update_zone_document_cache(zone_document: &ZoneDocument) {
    let doc_value = match serde_json::to_value(zone_document) {
        Ok(value) => value,
        Err(err) => {
            warn!(
                "serialize accepted zone document for did cache failed: {}",
                err
            );
            return;
        }
    };
    let Some(name_client) = GLOBAL_NAME_CLIENT.get() else {
        warn!("Name client not initialized; skip accepted zone document cache projection");
        return;
    };
    // 已被本节点 Accept 的 Zone Document 以本机配置 trust 候选投递(免 Owner 验签,
    // 参与 best,不改变 latest);更高 iat 的正式版本仍可替代它。
    if let Err(err) = name_client
        .commit_candidate_doc(
            &zone_document.id,
            Some(DidDocType::Zone),
            &EncodedDocument::JsonLd(doc_value),
            SourceRef::configured_trust("node-daemon-accepted-zone"),
            name_client.default_resolve_opts(),
        )
        .await
    {
        warn!(
            "update accepted zone document into did cache failed: {}",
            err
        );
    }
}

// -------------------- Root Trust 注入与 zone resolver 接线 --------------------

// 把激活时建立的 Owner（node_identity.owner_public_key）合成为最小 Owner
// Document，注入 name-client 的 local authority override（hosts 语义）。
// 效果：本进程内一切对 owner_did#owner 的解析（包括 need_proof 候选验证的
// owner 递归）都命中本地 Root Trust，Boot 与 Runtime 全程不在线 resolve
// Owner Document（Boot 文档 §12 / §13；Owner 变更须走维护流程，§15）。
pub fn install_local_owner_trust(node_identity: &LocalNodeIdentityConfig) -> Result<(), String> {
    let client = GLOBAL_NAME_CLIENT
        .get()
        .ok_or_else(|| "name lib is not initialized".to_string())?;
    let owner_did = node_identity.owner_did.clone();
    let owner_name = owner_did.id.clone();
    let mut owner_document = OwnerDocument::new(
        owner_did.clone(),
        owner_name.clone(),
        owner_name,
        node_identity.owner_public_key.clone(),
    );
    owner_document.set_default_zone_did(node_identity.zone_did.clone());
    let doc_value = serde_json::to_value(&owner_document)
        .map_err(|err| format!("serialize local owner document failed: {}", err))?;
    // 本机 locker(hosts 语义,模拟发布):owner_did#owner 的解析在本进程内闭环。
    client.lock_document(
        owner_did.clone(),
        DidDocType::Owner,
        EncodedDocument::JsonLd(doc_value),
        // simulate_history:Root Trust 代表"该 owner key 自始有效",锁定文档对任意
        // closest(iat) 都是签发时的 Owner 依据,Boot 期间不在线取 Owner 历史版本。
        LockOptions {
            scope: "node-daemon-boot-trust".to_string(),
            simulate_history: true,
            ..Default::default()
        },
    );
    info!(
        "installed local owner trust for {} (boot never resolves owner document online)",
        owner_did.to_string()
    );
    Ok(())
}

// zone_resolver 接线（buckyos-base 已有 did-resolver 介绍）：boot 完成后
// 确认本机 cyfs-gateway 的 3180 端口作为独立 zone resolver cache 快路径。
// 命中时 zone 内 did 的解析在本地闭环；unknown 时管线回落到 local cache +
// method provider 链，不产生误判。
pub async fn register_zone_resolver_cache(zone_did: &DID) {
    let Some(client) = GLOBAL_NAME_CLIENT.get() else {
        warn!("register zone resolver cache skipped: name lib is not initialized");
        return;
    };
    client.set_zone_locker_endpoint("http://127.0.0.1:3180");
    info!(
        "registered zone locker for {} -> http://127.0.0.1:3180",
        zone_did.to_string()
    );
}

/// The decision of a boot whose discovery finds nothing.
#[cfg(test)]
pub(crate) fn boot_without_network(
    etc_dir: &Path,
    node_identity: &LocalNodeIdentityConfig,
) -> Result<ZoneDocument, String> {
    accept_zone_document(
        etc_dir,
        node_identity,
        load_last_known_zone_state_in(etc_dir, node_identity),
        Err("no network".to_string()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use jsonwebtoken::EncodingKey;
    use name_lib::OODDescriptionString;

    const TEST_JWK: &str =
        r#"{"kty":"OKP","crv":"Ed25519","x":"qJdNEtscIYwTo-I0K7iPEt_UZdBDRd4r16jdBfNR0tM"}"#;

    fn test_jwk() -> Jwk {
        serde_json::from_str(TEST_JWK).unwrap()
    }

    struct StaticBootProvider {
        document: EncodedDocument,
    }

    #[async_trait::async_trait]
    impl Source for StaticBootProvider {
        fn id(&self) -> String {
            "static-boot-provider".to_string()
        }

        async fn get_document(
            &self,
            _did: &DID,
            _doc_type: &DidDocType,
            _revision: &Revision,
            _opts: &ResolveOpts,
        ) -> name_client::SourceAnswer {
            name_client::SourceAnswer::new(name_client::SourceRef::provider(
                self.id(),
                name_client::SourceTier::Authority,
            ))
            .with_body(self.document.clone(), name_client::Carrier::Body)
        }
    }

    #[tokio::test]
    async fn direct_dns_bootstrap_does_not_require_web_authority() {
        let private_key_pem = r#"-----BEGIN PRIVATE KEY-----
MC4CAQAwBQYDK2VwBCIEIBwApVoYjauZFuKMBRe02wKlKm2B6a1F0/WIPMqDaw5F
-----END PRIVATE KEY-----"#;
        let owner_jwk: Jwk = serde_json::from_str(
            r#"{"kty":"OKP","crv":"Ed25519","x":"qmtOLLWpZeBMzt97lpfj2MxZGWn3QfuDB7Q4uaP3Eok"}"#,
        )
        .unwrap();
        let node_identity = LocalNodeIdentityConfig::new(
            DID::new("web", "test.buckyos.io"),
            DID::new("bns", "testowner"),
            owner_jwk.clone(),
            "ood1".to_string(),
            DID::new("web", "ood1.test.buckyos.io"),
            0,
        );
        let boot_document = ZoneBootDocument {
            id: None,
            oods: vec!["ood1@wan".parse().unwrap()],
            sn: None,
            exp: buckyos_get_unix_timestamp() + 3600,
            owner: None,
            owner_key: None,
            extra_info: Default::default(),
        };
        let provider = StaticBootProvider {
            document: boot_document
                .encode(Some(
                    &EncodingKey::from_ed_pem(private_key_pem.as_bytes()).unwrap(),
                ))
                .unwrap(),
        };
        let resolved = discover_zone_boot_from_dns(
            &provider,
            &node_identity.zone_did,
            &node_identity,
            &DecodingKey::from_jwk(&owner_jwk).unwrap(),
        )
        .await
        .unwrap();

        assert_eq!(resolved.id, node_identity.zone_did);
        assert_eq!(resolved.owner, node_identity.owner_did);
        assert_eq!(resolved.oods.len(), 1);
    }

    fn make_zone_document(iat: u64, oods: &[&str]) -> ZoneDocument {
        let mut doc = ZoneDocument::new(
            DID::new("web", "test.buckyos.io"),
            DID::new("bns", "testowner"),
            test_jwk(),
        );
        doc.iat = iat;
        doc.oods = oods
            .iter()
            .map(|s| s.parse::<OODDescriptionString>().unwrap())
            .collect();
        doc
    }

    #[test]
    fn smooth_upgrade_accepts_raft_membership_growth() {
        let current = make_zone_document(100, &["ood1", "ood2", "ood3"]);
        let candidate = make_zone_document(200, &["ood1", "ood2", "ood3", "ood4", "ood5"]);
        assert_eq!(
            check_zone_smooth_upgrade(&current, &candidate, "node7"),
            SmoothUpgradeResult::Compatible
        );
    }

    #[test]
    fn smooth_upgrade_rejects_single_to_cluster() {
        let current = make_zone_document(100, &["ood1"]);
        let candidate = make_zone_document(200, &["ood1", "ood2", "ood3"]);
        assert_eq!(
            check_zone_smooth_upgrade(&current, &candidate, "node7"),
            SmoothUpgradeResult::IncompatibleConsensusModelChanged
        );
        // 反向（集群缩回单机，且 candidate 更新）同样是质变
        let cluster = make_zone_document(100, &["ood1", "ood2", "ood3"]);
        let shrink_to_single = make_zone_document(300, &["ood1"]);
        assert_eq!(
            check_zone_smooth_upgrade(&cluster, &shrink_to_single, "node7"),
            SmoothUpgradeResult::IncompatibleConsensusModelChanged
        );
    }

    #[test]
    fn smooth_upgrade_rejects_version_rollback() {
        let current = make_zone_document(200, &["ood1"]);
        let older_iat = make_zone_document(100, &["ood1"]);
        assert_eq!(
            check_zone_smooth_upgrade(&current, &older_iat, "node7"),
            SmoothUpgradeResult::IncompatibleVersionRollback
        );
        let conflicting_revision = make_zone_document(200, &["ood1", "ood2", "ood3"]);
        assert_eq!(
            check_zone_smooth_upgrade(&current, &conflicting_revision, "node7"),
            SmoothUpgradeResult::IncompatibleRevisionConflict
        );
    }

    #[test]
    fn smooth_upgrade_rejects_empty_oods_and_self_role_change() {
        let current = make_zone_document(100, &["ood1", "ood2", "ood3"]);
        let no_oods = make_zone_document(200, &[]);
        assert_eq!(
            check_zone_smooth_upgrade(&current, &no_oods, "ood1"),
            SmoothUpgradeResult::IncompatibleMembershipChange
        );
        // 本节点 ood1 在 candidate 里被移出 OOD 列表 => 角色变化，拒绝
        let self_removed = make_zone_document(200, &["ood2", "ood3", "ood4"]);
        assert_eq!(
            check_zone_smooth_upgrade(&current, &self_removed, "ood1"),
            SmoothUpgradeResult::IncompatibleRoleChange
        );
        // 与本节点无关的成员变化（同为普通 node 视角）=> 平滑
        assert_eq!(
            check_zone_smooth_upgrade(&current, &self_removed, "node9"),
            SmoothUpgradeResult::Compatible
        );
    }

    #[test]
    fn jwk_key_material_ignores_metadata() {
        let a: Jwk = serde_json::from_str(TEST_JWK).unwrap();
        let b: Jwk = serde_json::from_str(
            r##"{"kty":"OKP","crv":"Ed25519","x":"qJdNEtscIYwTo-I0K7iPEt_UZdBDRd4r16jdBfNR0tM","kid":"#main_key","alg":"EdDSA"}"##,
        )
        .unwrap();
        assert_eq!(jwk_key_material(&a), jwk_key_material(&b));
    }

    #[test]
    fn lkgs_roundtrip_and_mismatch_guard() {
        // 用显式 etc_dir 注入，不碰 BUCKYOS_ROOT 全局缓存（并行测试下不可靠，
        // 且会污染真机 etc 目录）。
        let tmp_dir = tempfile::tempdir().unwrap();
        let etc_dir = tmp_dir.path();

        let doc = make_zone_document(100, &["ood1"]);
        persist_last_known_zone_state_in(etc_dir, &doc).unwrap();

        let node_identity = LocalNodeIdentityConfig::new(
            DID::new("web", "test.buckyos.io"),
            DID::new("bns", "testowner"),
            test_jwk(),
            "ood1".to_string(),
            DID::new("web", "ood1.test.buckyos.io"),
            0,
        );
        let loaded = load_last_known_zone_state_in(etc_dir, &node_identity).unwrap();
        assert_eq!(loaded.zone_document, doc);

        // owner 不匹配的 LKGS 必须被拒绝（zone 重新激活后的残留防护）
        let other_identity = LocalNodeIdentityConfig::new(
            DID::new("web", "test.buckyos.io"),
            DID::new("bns", "another-owner"),
            test_jwk(),
            "ood1".to_string(),
            DID::new("web", "ood1.test.buckyos.io"),
            0,
        );
        assert!(load_last_known_zone_state_in(etc_dir, &other_identity).is_none());
    }

    #[test]
    fn a_failed_discovery_boots_from_the_activated_state_only() {
        let tmp_dir = tempfile::tempdir().unwrap();
        let etc_dir = tmp_dir.path();
        let node_identity = LocalNodeIdentityConfig::new(
            DID::new("web", "test.buckyos.io"),
            DID::new("bns", "testowner"),
            test_jwk(),
            "ood1".to_string(),
            DID::new("web", "ood1.test.buckyos.io"),
            0,
        );
        assert!(boot_without_network(etc_dir, &node_identity).is_err());

        replace_last_known_zone_state_in(etc_dir, &make_zone_document(200, &["ood1"]));
        replace_last_known_zone_state_in(etc_dir, &make_zone_document(100, &["ood1@wan_dyn"]));
        let booted = boot_without_network(etc_dir, &node_identity).unwrap();
        assert_eq!(booted, make_zone_document(100, &["ood1@wan_dyn"]));

        // A newer published document still replaces it, an older one does not.
        let accept = |candidate| {
            accept_zone_document(
                etc_dir,
                &node_identity,
                load_last_known_zone_state_in(etc_dir, &node_identity),
                Ok(candidate),
            )
            .unwrap()
        };
        assert_eq!(accept(make_zone_document(50, &["ood1"])).iat, 100);
        assert_eq!(accept(make_zone_document(300, &["ood1"])).iat, 300);
        assert_eq!(boot_without_network(etc_dir, &node_identity).unwrap().iat, 300);

        // When the state cannot be written, the one of the old Zone is gone too.
        let path = zone_lkgs_file_path(etc_dir, &node_identity.zone_did);
        std::fs::create_dir(path.with_extension("json.tmp")).unwrap();
        replace_last_known_zone_state_in(etc_dir, &make_zone_document(400, &["ood1"]));
        assert!(!path.exists());
    }

    #[test]
    fn a_document_found_while_running_is_for_the_next_start() {
        let tmp_dir = tempfile::tempdir().unwrap();
        let etc_dir = tmp_dir.path();
        let node_identity = LocalNodeIdentityConfig::new(
            DID::new("web", "test.buckyos.io"),
            DID::new("bns", "testowner"),
            test_jwk(),
            "ood1".to_string(),
            DID::new("web", "ood1.test.buckyos.io"),
            0,
        );
        let booted = make_zone_document(100, &["ood1"]);
        replace_last_known_zone_state_in(etc_dir, &booted);
        let refresh = |candidate| {
            refresh_last_known_zone_state(etc_dir, &node_identity, &booted, candidate);
            boot_without_network(etc_dir, &node_identity).unwrap()
        };
        assert_eq!(refresh(booted.clone()), booted);
        let moved = make_zone_document(200, &["ood1@wan_dyn"]);
        assert_eq!(refresh(moved.clone()), moved);
        for refused in [
            make_zone_document(150, &["ood1"]),
            make_zone_document(200, &["ood1"]),
            make_zone_document(300, &["ood1", "ood2", "ood3"]),
            make_zone_document(300, &["ood2"]),
            make_zone_document(300, &[]),
        ] {
            assert_eq!(refresh(refused), moved);
        }
    }

    #[test]
    fn only_the_single_ood_boots_before_it_resolves() {
        let single = make_zone_document(100, &["ood1", "#gateway"]);
        assert!(is_only_ood(&single, "ood1"));
        assert!(!is_only_ood(&single, "gateway"));
        assert!(!is_only_ood(&single, "laptop"));
        let cluster = make_zone_document(100, &["ood1", "ood2", "ood3"]);
        assert!(!is_only_ood(&cluster, "ood1"));
        assert!(!is_only_ood(&make_zone_document(100, &[]), "ood1"));
    }
}
