// Zone DID Resolver —— "伪装成 resolver 的 zone 内权威 cache"
// （buckyos-base doc/简单介绍resolve-did.md §2.2/§3/§5/§7，速查规则 8；
//   需求整理 notepads/done/zone-did-resolver需求.md）。
//
// 对外两个入口，语义不同（buckyos-base doc/http_did_resolver_api.md §1.1）：
//   GET /1.0/identifiers/{did}?type={doc_type}   resolver API，回答一律是
//       W3C DID Resolution Result 信封（JWT 文档也在信封里，didDocument 为
//       JWT 字符串），didDocumentMetadata.buckyos.documentStatus 是语义来源；
//   GET /.well-known/{doc_type}[.json|.jwt]      静态发布面，返回裸文档 body
//       （JSON/JSON-LD 或 JWT 原文），不返回信封。did.json 是 W3C did:web
//       兼容入口。需要状态语义（missing/revoked/...）时走 resolver API。
//       注：部署中的 name-client 对 JWT 文档也按 {doc_type}.json 请求并对
//       body 自动识别，所以 .json 与无后缀同为自动识别入口，.jwt 才是强类型。
//
// resolver API 的状态码纪律（客户端按它区分"回答"与"可回退"，是本文件最重要的约束）：
//   200 + documentStatus=active    zone 持有该 (did, doc_type)，独占本次解析；
//   200 + expired/migrated         zone 控制面（resolver/cache）登记的明确回答；
//   404 + documentStatus=missing   zone 对该名字有权威，明确回答"从未发布"——
//                                  是回答不是查不到，客户端会当强负证据；
//   410 + revoked/tombstoned       zone 控制面登记的强负状态，deactivated=true；
//   503                            zone 对该名字没有意见（zone 外名字 / zone 身份
//                                  尚不可用），客户端据此回退本机 cache 与 provider 链；
//   400                            非法入参（key 类 DID 等，规则 10）；
//   501 + historicalQuerySupported=false   带 versionId / versionTime 的版本查询：本 resolver 无历史
//                                  索引，按协议 §7 声明能力缺失，绝不能把当前
//                                  状态伪装成历史快照；
//   500                            zone 内条目损坏。注意：当前 ZoneResolverClient
//                                  把 500 当 zone L1 unknown 回退本机解析（对 zone
//                                  内名字外查通常也解不出来，不会投毒，但也堵不住）。
//                                  若要把"zone 内损坏"升级为独占坏回答，必须服务端、
//                                  客户端、协议文档三方同步改，不能只改一侧。
// 绝不能把"zone 外名字"落进 404/500：404 会被缓存成强负状态。
//
// zone 级 cache / override（需求 §5.4）：SystemConfig 下的控制面登记，
// 优先于结构化查询（devices/* 等），对 zone 外名字构成独占回答：
//   resolver/cache/{escaped_did}/{doc_type}/state   状态 JSON（见 ResolverCacheState 注释）
//   resolver/cache/{escaped_did}/{doc_type}/doc     EncodedDocument 字符串（JWT 或 JSON）
//   resolver/cache/{escaped_did}/{doc_type}/metadata  管理侧自由字段，resolver 不消费
// did.json（默认 doc_type）登记在 `did` 槽位，发布方优先登记它：只有一种文档的
// DID（群等 zone 子名字）只写 `did` 槽位，state.doc_type 声明文档的实际类型，按该
// 类型的显式查询在本类型槽位缺失时也由它回答；有多种类型时各类型分槽登记，`did`
// 槽位只写 state（doc_type 指向默认类型，不带 doc），did.json 跟随该类型槽位。
// zone 自身不读 `did` 槽位（§6.3）。
// escaped_did/doc_type 段的转义规则：'%' -> "%25"，'/' -> "%2F"（合法 DID 本身
// 不含 '/'，did:web 的端口写法含 '%'，如 did:web:example.com%3A3000）。
// zone 内短名的 cache 键用规范 DID：did:web:{short}.{zone_host}。
// 写入权限由 sys_config RBAC 承担（policy 是 allow-list：kernel/system 角色与
// root/su_admin 可写，普通 app/users 默认无权限）；写入在 main.rs 记审计日志。
// §6.3：zone 自身的 zone/boot 文档不经过 cache——不能绕过 Boot 状态机
// （LKGS / smooth upgrade）替换 boot/config.zone_document。
//
// Root Trust 保护（需求 §6.1/§6.2）：对"当前 zone owner"的 OwnerDocument 回答，
// key material 永远锚定本地 Root Trust（boot 已接受的 zone_document 默认 key，
// 不直接读 node_identity 文件），权威源只能贡献非密钥的 profile 字段；
// owner key 变更必须走维护/recovery 流程，不能经普通 resolve/写库完成。
//
// 尚未实现（有真实需求时再补）：Cache-Control 负状态缓存策略、按请求来源的
// doc_type 可见性分级（需求 §7，需 gateway 注入来源信息后一起设计）。


use log::*;
use name_lib::*;

use async_trait::async_trait;
use buckyos_api::{AgentId, AgentSpec, ZoneConfig, ZONE_OWNER_USER_ID_KEY};
use buckyos_http_server::{
    server_err, HttpServer, ServerError, ServerErrorCode, ServerResult, StreamInfo,
};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::{combinators::BoxBody, BodyExt, Full};
use jsonwebtoken::jwk::Jwk;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::Instant;
use url::form_urlencoded;

use crate::foreign_profile::{fetch_home_profile, home_zone_host, FOREIGN_PROFILES, PROXIED_HEADER};
use crate::SYS_STORE;

const AGENT_DOC_TYPE: &str = "agent";
const CONTENT_TYPE_RESOLUTION: &str = "application/did-resolution+json";
const CONTENT_TYPE_JSON: &str = "application/json";
const CONTENT_TYPE_DID_JWT: &str = "application/did+jwt";
const CONTENT_TYPE_DID_JSON: &str = "application/did+ld+json";
const RESOLVER_CACHE_PREFIX: &str = "resolver/cache";
const DEFAULT_CACHE_SLOT: &str = "did";

#[derive(Clone)]
pub struct ZoneDidResolver {}

// zone 身份快照：boot/config（ZoneConfig）里 zone_document 解出的权威事实。
struct ZoneIdentity {
    zone_doc: ZoneDocument,
    // 原始 zone_document。能整体解码为 ZoneDocument 时优先原样返回（保留签名）；
    // 只存了 ZoneBootDocument jwt 时返回重建的 ZoneDocument JSON。
    raw: EncodedDocument,
    raw_is_zone_doc: bool,
}

impl ZoneIdentity {
    fn hostname(&self) -> String {
        if !self.zone_doc.hostname.is_empty() {
            return self.zone_doc.hostname.clone();
        }
        self.zone_doc.id.to_host_name()
    }

    // 本地 Root Trust 的 key material：boot 状态机已接受并写入 boot/config 的
    // zone_document 默认 key（激活时由 node_identity.owner_public_key 建立）。
    // sys_config 不直接读 node_identity 文件——避免把 Root Trust 文件路径
    // 当普通运行时依赖暴露（需求 §11）。
    fn local_root_trust_key(&self) -> Option<Jwk> {
        self.zone_doc.get_default_key()
    }

    fn is_zone_owner(&self, did: &DID) -> bool {
        self.zone_doc.owner.is_valid() && *did == self.zone_doc.owner
    }

    // zone owner 在 zone 内的约定短名（users/{owner.id}/doc）。
    fn is_zone_owner_short(&self, short: &str) -> bool {
        self.zone_doc.owner.is_valid() && short == self.zone_doc.owner.id
    }

    fn self_owned_owner_query(&self, doc_type: &DidDocType) -> bool {
        matches!(doc_type, DidDocType::Owner | DidDocType::User)
            && self.is_zone_owner(&self.zone_doc.id)
    }
}

// 解析目标三分。Foreign 不代表拒答：cache override 或 store 里恰好持有该主体的
// 文档且文档自述 id 与查询一致时仍可回答，否则 503。
enum Target {
    ZoneItself,
    InZone(String),
    Foreign(DID),
}

// 已发布状态（missing 单独用 ZoneAnswer::Missing 表达）。
// HTTP 映射与 deactivated 语义见协议 §4。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PublishedStatus {
    Active,
    Expired,
    Revoked,
    Tombstoned,
    Migrated,
}

impl PublishedStatus {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Expired => "expired",
            Self::Revoked => "revoked",
            Self::Tombstoned => "tombstoned",
            Self::Migrated => "migrated",
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "active" => Some(Self::Active),
            "expired" => Some(Self::Expired),
            "revoked" => Some(Self::Revoked),
            "tombstoned" => Some(Self::Tombstoned),
            "migrated" => Some(Self::Migrated),
            _ => None,
        }
    }

    fn http_status(&self) -> StatusCode {
        match self {
            Self::Active | Self::Expired | Self::Migrated => StatusCode::OK,
            Self::Revoked | Self::Tombstoned => StatusCode::GONE,
        }
    }

    fn deactivated(&self) -> bool {
        matches!(self, Self::Revoked | Self::Tombstoned)
    }
}

// 一次"已发布"回答的全部信封素材。
struct PublishedAnswer {
    status: PublishedStatus,
    // Active 必须内联文档（zone 内 ZoneResolverClient 不支持 anchor-only 回答），
    // 其余状态可以只有状态没有 body。
    document: Option<EncodedDocument>,
    doc_type: DidDocType,
    version: Option<u64>,
    effective_owner: Option<DID>,
    authority_seq: Option<u64>,
    // Some = 已钉死的锚点（cache state 提供）；None 且 with_hash 时对返回 body 现算。
    doc_hash: Option<String>,
    // Info 这类实时数据没有"已发布 body"语义，不带 docHash 锚点
    with_hash: bool,
    migration_target: Option<DID>,
}

// `did` 槽位对一次查询的裁决。
enum DefaultSlot {
    Answer(ZoneAnswer),
    // 多类型 DID：did.json 跟随该类型槽位
    Follow(DidDocType),
    // 与本次查询无关，继续结构化查询
    Pass,
}

// 一次解析的回答，与文件头的状态码纪律一一对应。
enum ZoneAnswer {
    Published(PublishedAnswer),
    // 别名 `self` 专用：裸 ZoneDocument JSON（websdk 浏览器端在任意 zone 子域名上
    // 读顶层 hostname 发现 zone host），resolve_did 客户端不会用非 DID 入参查询
    Bare(Value),
    Missing(DidDocType),
    NoOpinion(String),
    BadRequest(String),
    // 带 versionId / versionTime 的版本查询：本 resolver 无历史索引（协议 §7.4 的 501 分支）
    HistoricalNotSupported(String),
    Internal(String),
}

/// Version query of the resolver API (buckyos-base doc/http_did_resolver_api.md §2、§7): `versionId`
/// asks for the version with exactly that iat, `versionTime` for the closest one before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VersionQuery {
    Exact(u64),
    Closest(u64),
}

/// `type` and the version query of `/1.0/identifiers/{did}`; `versionId` and `versionTime` are
/// mutually exclusive iat values.
fn parse_identifiers_query(
    query: Option<&str>,
) -> Result<(Option<String>, Option<VersionQuery>), String> {
    let mut typ = None;
    let mut version = None;
    for (key, value) in form_urlencoded::parse(query.unwrap_or("").as_bytes()) {
        let make: fn(u64) -> VersionQuery = match key.as_ref() {
            "type" => {
                typ = Some(value.into_owned());
                continue;
            }
            "versionId" => VersionQuery::Exact,
            "versionTime" => VersionQuery::Closest,
            _ => continue,
        };
        let iat = value
            .trim()
            .parse::<u64>()
            .map_err(|_| format!("{} must be an iat", key))?;
        if version.replace(make(iat)).is_some() {
            return Err("versionId and versionTime are mutually exclusive".to_string());
        }
    }
    Ok((typ, version))
}

fn is_key_class_method(method: &str) -> bool {
    method == "dev" || method == "key"
}

impl ZoneDidResolver {

    async fn store_get(&self, key: &str) -> Result<Option<String>, String> {
        let store = SYS_STORE.lock().await;
        store
            .get(key.to_string())
            .await
            .map_err(|e| format!("sys_store get {} failed: {}", key, e))
    }

    pub(crate) async fn resolve_oauth_subject(
        &self,
        source_zone: &str,
        did: &str,
    ) -> Result<Value, String> {
        let zone = self
            .load_zone_identity()
            .await?
            .ok_or("Zone has no identity")?;
        if zone.zone_doc.id.to_string() != source_zone {
            return Err("external identity belongs to another Zone".into());
        }
        let Some((label, host)) = did.strip_prefix("did:web:").and_then(|s| s.split_once('.'))
        else {
            return Err("invalid OAuth DID".into());
        };
        let settings = self
            .store_get(buckyos_api::SSO_SETTINGS_KEY)
            .await?
            .map(|raw| serde_json::from_str::<buckyos_api::SsoSettings>(&raw))
            .transpose()
            .map_err(|_| "invalid SSO settings")?
            .unwrap_or_default();
        if !settings.oauth_sources.iter().any(|s| {
            s.webhost == host
                && buckyos_api::valid_oauth_label(
                    s.kind == buckyos_api::OAuthSourceKind::Google,
                    label,
                )
        }) {
            return Ok(Value::Null);
        }
        let Some(key) = self.store_get(&buckyos_api::oauth_label_key(did)).await? else {
            return Ok(Value::Null);
        };
        let Some(raw) = self
            .store_get(&format!("services/control_panel/oauth/subjects/{key}"))
            .await?
        else {
            return Err("missing external subject record".into());
        };
        let record: Value =
            serde_json::from_str(&raw).map_err(|_| "invalid external subject record")?;
        if record["did"].as_str() != Some(did) {
            return Err("invalid external subject index".into());
        }
        Ok(json!({"@context":["https://www.w3.org/ns/did/v1"],"id":did}))
    }

    async fn load_zone_identity(&self) -> Result<Option<ZoneIdentity>, String> {
        let Some(cfg_str) = self.store_get("boot/config").await? else {
            return Ok(None);
        };
        let zone_config: ZoneConfig = serde_json::from_str(&cfg_str)
            .map_err(|e| format!("parse boot/config as ZoneConfig failed: {}", e))?;
        let raw = EncodedDocument::from_str(zone_config.zone_document.clone())
            .map_err(|e| format!("parse boot/config zone_document failed: {}", e))?;
        let raw_is_zone_doc = ZoneDocument::decode(&raw, None).is_ok();
        let zone_doc = zone_config
            .zone_document()
            .map_err(|e| format!("decode boot/config zone_document failed: {}", e))?;
        Ok(Some(ZoneIdentity {
            zone_doc,
            raw,
            raw_is_zone_doc,
        }))
    }

    // 名字类 DID 的直接 child / did:web:<short>.<zone_host> / 裸短名 → zone
    // 命名空间内；zone 自身两种写法（zone did / zone hostname）→ ZoneItself；
    // 其余是 zone 外名字。
    fn classify(&self, zone: &ZoneIdentity, input: &str) -> Result<Target, String> {
        if !DID::is_did(input) {
            return Ok(Target::InZone(input.to_string()));
        }
        let did = DID::from_str(input).map_err(|e| format!("invalid did {}: {}", input, e))?;
        // 规则 10：key 类 DID 不是 resolve_did 的合法入参。设备/身份一律走逻辑名，
        // key 只出现在文档内容里。
        if is_key_class_method(did.method.as_str()) {
            return Err(format!(
                "key-class DID {} is not a legal resolve input; query the logical name instead",
                input
            ));
        }
        if did == zone.zone_doc.id {
            return Ok(Target::ZoneItself);
        }
        if did.upper_did().as_ref() == Some(&zone.zone_doc.id) {
            let short = did.id.split('.').next().unwrap_or_default();
            if !short.is_empty() {
                return Ok(Target::InZone(short.to_string()));
            }
        }
        if did.method == "web" {
            let zone_host = zone.hostname();
            if did.id == zone_host {
                return Ok(Target::ZoneItself);
            }
            let suffix = format!(".{}", zone_host);
            if let Some(short) = did.id.strip_suffix(suffix.as_str()) {
                if !short.is_empty() {
                    return Ok(Target::InZone(short.to_string()));
                }
            }
            // 无点的 did:web 简写按 zone 内短名处理（历史行为）
            if !did.id.contains('.') {
                return Ok(Target::InZone(did.id.clone()));
            }
        }
        Ok(Target::Foreign(did))
    }

    fn doc_version(encoded: &EncodedDocument) -> Option<u64> {
        let value = encoded.clone().to_json_value().ok()?;
        value.get("iat").and_then(Value::as_u64).or_else(|| {
            value
                .get("exp")
                .and_then(Value::as_u64)
                .map(|exp| exp.saturating_sub(DEFAULT_EXPIRE_TIME))
        })
    }

    async fn load_device_doc(&self, key: &str) -> Result<Option<EncodedDocument>, String> {
        let path = format!("devices/{}/doc", key);
        let Some(doc_str) = self.store_get(path.as_str()).await? else {
            return Ok(None);
        };
        let encoded = EncodedDocument::from_str(doc_str)
            .map_err(|e| format!("parse {} failed: {}", path, e))?;
        DeviceDocument::decode(&encoded, None).map_err(|e| format!("{} corrupt: {}", path, e))?;
        Ok(Some(encoded))
    }

    async fn load_owner_doc(
        &self,
        key: &str,
    ) -> Result<Option<(OwnerDocument, EncodedDocument)>, String> {
        let path = format!("users/{}/doc", key);
        let Some(doc_str) = self.store_get(path.as_str()).await? else {
            return Ok(None);
        };
        let encoded = EncodedDocument::from_str(doc_str)
            .map_err(|e| format!("parse {} failed: {}", path, e))?;
        let owner_doc = OwnerDocument::decode(&encoded, None)
            .map_err(|e| format!("{} corrupt: {}", path, e))?;
        Ok(Some((owner_doc, encoded)))
    }

    async fn load_public_profile(
        &self,
        user_id: &str,
        subject: Option<&DID>,
    ) -> Result<Option<(DID, Value)>, String> {
        let path = format!("users/{}/profile", user_id);
        let Some(raw) = self.store_get(path.as_str()).await? else {
            return Ok(None);
        };
        let profile: UserPrivateProfile =
            serde_json::from_str(&raw).map_err(|e| format!("{} corrupt: {}", path, e))?;
        let mut public = profile.to_public_profile();
        if let Some(subject) = subject {
            public.did = subject.clone();
        }
        let value = serde_json::to_value(&public)
            .map_err(|e| format!("serialize public profile of {} failed: {}", user_id, e))?;
        Ok(Some((public.did, value)))
    }

    fn profile_active(mut profile: Value, did: DID) -> ZoneAnswer {
        profile["iat"] = json!(buckyos_kit::buckyos_get_unix_timestamp());
        Self::active(EncodedDocument::JsonLd(profile), &DidDocType::User, Some(did), true)
    }

    async fn profile_answer(&self, user_id: &str, subject: Option<&DID>) -> Option<ZoneAnswer> {
        match self.load_public_profile(user_id, subject).await {
            Ok(Some((did, profile))) => Some(Self::profile_active(profile, did)),
            Ok(None) => None,
            Err(e) => {
                warn!("ZoneDidResolver public profile of {} unusable: {}", user_id, e);
                None
            }
        }
    }

    async fn load_agent_doc(
        &self,
        did: &DID,
    ) -> Result<Option<(AgentDocument, EncodedDocument)>, String> {
        let agent_id = AgentId::from_agent_did(did)?;
        let rows = {
            let store = SYS_STORE.lock().await;
            let owners = store.list_direct_children("users".to_string()).await
                .map_err(|e| format!("list users failed: {e}"))?;
            let mut rows = Vec::new();
            for owner in owners {
                let path = buckyos_api::agent_spec_key(&owner, &agent_id);
                let Some(spec) = store.get(path.clone()).await
                    .map_err(|e| format!("read {path} failed: {e}"))? else { continue };
                let owner_doc = store.get(format!("users/{owner}/doc")).await
                    .map_err(|e| format!("read agent owner {owner} failed: {e}"))?;
                rows.push((owner, spec, owner_doc));
            }
            rows
        };
        Self::canonical_agent_doc(did, rows)
    }

    fn canonical_agent_doc(
        did: &DID,
        rows: Vec<(String, String, Option<String>)>,
    ) -> Result<Option<(AgentDocument, EncodedDocument)>, String> {
        let agent_id = AgentId::from_agent_did(did)?;
        if rows.len() > 1 {
            return Err(format!("Agent {agent_id} has multiple canonical owners"));
        }
        let Some((owner, raw_spec, raw_owner)) = rows.into_iter().next() else {
            return Ok(None);
        };
        let path = buckyos_api::agent_spec_key(&owner, &agent_id);
        let spec: AgentSpec = serde_json::from_str(&raw_spec)
            .map_err(|e| format!("invalid AgentSpec at {path}: {e}"))?;
        spec.validate().map_err(|e| format!("invalid AgentSpec at {path}: {e}"))?;
        let raw_owner = raw_owner.ok_or_else(|| format!("Agent owner {owner} has no document"))?;
        let encoded_owner = EncodedDocument::from_str(raw_owner)
            .map_err(|e| format!("invalid Agent owner {owner}: {e}"))?;
        let owner_doc = OwnerDocument::decode(&encoded_owner, None)
            .map_err(|e| format!("invalid Agent owner {owner}: {e}"))?;
        if spec.agent_id != agent_id || spec.agent_did != *did
            || spec.agent_doc.owner != owner_doc.id
            || spec.binding.target_app_instance_id.owner_user_id() != owner
        {
            return Err(format!("AgentSpec at {path} does not match its identity or owner"));
        }
        let encoded = EncodedDocument::JsonLd(serde_json::to_value(&spec.agent_doc)
            .map_err(|e| format!("serialize AgentDocument at {path}: {e}"))?);
        Ok(Some((spec.agent_doc, encoded)))
    }

    async fn load_in_zone_agent_doc(
        &self,
        zone: &ZoneIdentity,
        short: &str,
    ) -> Result<Option<(AgentDocument, EncodedDocument)>, String> {
        let did = zone_child_did(&zone.zone_doc.id, short).map_err(|e| e.to_string())?;
        self.load_agent_doc(&did).await
    }

    async fn load_device_info(&self, key: &str) -> Result<Option<Value>, String> {
        let path = format!("devices/{}/info", key);
        let Some(info_str) = self.store_get(path.as_str()).await? else {
            return Ok(None);
        };
        let mut device_info: DeviceInfo = serde_json::from_str(info_str.as_str())
            .map_err(|e| format!("{} corrupt: {}", path, e))?;
        device_info
            .device_doc
            .extra_info
            .remove(buckyos_api::STORAGE_VOLUMES_KEY);
        serde_json::to_value(&device_info)
            .map(Some)
            .map_err(|e| format!("serialize device info {} failed: {}", path, e))
    }

    fn active(
        document: EncodedDocument,
        doc_type: &DidDocType,
        effective_owner: Option<DID>,
        with_hash: bool,
    ) -> ZoneAnswer {
        let version = Self::doc_version(&document);
        ZoneAnswer::Published(PublishedAnswer {
            status: PublishedStatus::Active,
            document: Some(document),
            doc_type: doc_type.clone(),
            version,
            effective_owner,
            authority_seq: None,
            doc_hash: None,
            with_hash,
            migration_target: None,
        })
    }

    // ---------------- zone 级 cache / override ----------------

    // store 键段转义：合法 DID 不含 '/'，did:web 端口写法含 '%'；转义保证
    // 键段无歧义且通常保持人类可读（did:bns:alice 原样）。写入方必须用同一规则。
    fn escape_cache_segment(raw: &str) -> String {
        raw.replace('%', "%25").replace('/', "%2F")
    }

    fn cache_slot(doc_type: &DidDocType) -> &str {
        if *doc_type == DEFAULT_DID_DOC_TYPE {
            DEFAULT_CACHE_SLOT
        } else {
            doc_type.as_str()
        }
    }

    fn cache_key_base(did: &DID, doc_type: &DidDocType) -> String {
        format!(
            "{}/{}/{}",
            RESOLVER_CACHE_PREFIX,
            Self::escape_cache_segment(did.to_string().as_str()),
            Self::escape_cache_segment(Self::cache_slot(doc_type))
        )
    }

    // 把一条 cache 登记（state + 可选 doc）翻译成回答。纯函数便于单测。
    // state JSON 字段（需求 §5.4）：
    //   document_status: active|missing|revoked|tombstoned|migrated|expired（必填）
    //   document_version（当前发布文档的 iat）/ effective_owner / authority_seq /
    //   doc_hash / migration_target（可选）
    //   updated_at / updated_by：审计字段，resolver 不消费
    fn cache_answer(
        state_str: &str,
        doc_str: Option<String>,
        doc_type: &DidDocType,
    ) -> Result<ZoneAnswer, String> {
        let state: Value = serde_json::from_str(state_str)
            .map_err(|e| format!("state is not valid json: {}", e))?;
        let status_str = state
            .get("document_status")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "state missing document_status".to_string())?;
        if status_str == "missing" {
            return Ok(ZoneAnswer::Missing(doc_type.clone()));
        }
        let status = PublishedStatus::parse(status_str)
            .ok_or_else(|| format!("unknown document_status {}", status_str))?;

        let document = doc_str
            .map(EncodedDocument::from_str)
            .transpose()
            .map_err(|e| format!("doc is not a valid encoded document: {}", e))?;
        if status == PublishedStatus::Active && document.is_none() {
            // zone 内 ZoneResolverClient 把"200 active 但没有文档"当坏回答，
            // anchor-only 的 active 登记在 zone L1 上不成立。
            return Err("active entry requires an inline doc".to_string());
        }

        let parse_did = |field: &str| -> Result<Option<DID>, String> {
            state
                .get(field)
                .and_then(|v| v.as_str())
                .map(|s| {
                    DID::from_str(s).map_err(|e| format!("{} is not a valid did: {}", field, e))
                })
                .transpose()
        };
        let effective_owner = parse_did("effective_owner")?;
        let migration_target = parse_did("migration_target")?;
        if status == PublishedStatus::Migrated && migration_target.is_none() {
            return Err("migrated entry requires migration_target".to_string());
        }

        let declared_version = state.get("document_version").and_then(|v| v.as_u64());
        let document_version = document.as_ref().and_then(Self::doc_version);
        if status == PublishedStatus::Active && *doc_type != DidDocType::Info {
            let document_version = document_version.ok_or_else(|| {
                "active document must carry iat or exp so document_version can be derived"
                    .to_string()
            })?;
            if let Some(declared_version) = declared_version {
                if declared_version != document_version {
                    return Err(format!(
                        "document_version {} does not match document iat {}",
                        declared_version, document_version
                    ));
                }
            }
        }
        let version = document_version.or(declared_version);
        let authority_seq = state.get("authority_seq").and_then(|v| v.as_u64());
        let doc_hash = state
            .get("doc_hash")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        Ok(ZoneAnswer::Published(PublishedAnswer {
            status,
            document,
            doc_type: doc_type.clone(),
            version,
            effective_owner,
            authority_seq,
            doc_hash,
            with_hash: true,
            migration_target,
        }))
    }

    // `did` 槽位（state + 可选 doc）对一次查询的裁决。纯函数便于单测。
    // state.doc_type 是 did.json 文档的实际类型，缺省为默认类型；active 且不带
    // doc 时是多类型 DID 的指针。显式类型查询只认声明了同一类型且自带文档的登记。
    fn default_slot_answer(
        state_str: &str,
        doc_str: Option<String>,
        requested: &DidDocType,
    ) -> Result<DefaultSlot, String> {
        let state: Value = serde_json::from_str(state_str)
            .map_err(|e| format!("state is not valid json: {}", e))?;
        let declared = match state.get("doc_type") {
            None | Some(Value::Null) => DEFAULT_DID_DOC_TYPE,
            Some(Value::String(t)) => parse_doc_type(Some(t.clone())),
            Some(_) => return Err("doc_type must be a string".to_string()),
        };
        let is_default = *requested == DEFAULT_DID_DOC_TYPE;
        let active = state.get("document_status").and_then(Value::as_str) == Some("active");
        if active && doc_str.is_none() && declared != DEFAULT_DID_DOC_TYPE {
            return Ok(if is_default {
                DefaultSlot::Follow(declared)
            } else {
                DefaultSlot::Pass
            });
        }
        if !is_default && declared != *requested {
            return Ok(DefaultSlot::Pass);
        }
        Self::cache_answer(state_str, doc_str, &declared).map(DefaultSlot::Answer)
    }

    async fn cache_entry(
        &self,
        did: &DID,
        doc_type: &DidDocType,
    ) -> Result<Option<(String, Option<String>)>, String> {
        let base = Self::cache_key_base(did, doc_type);
        let Some(state_str) = self.store_get(format!("{}/state", base).as_str()).await? else {
            return Ok(None);
        };
        let doc_str = self.store_get(format!("{}/doc", base).as_str()).await?;
        Ok(Some((state_str, doc_str)))
    }

    // 只查该类型自己的槽位。Ok(None) = 没有登记，继续结构化查询；Err = 登记存在
    // 但坏了（显式 override 损坏必须大声失败成 500，而不是静默绕过——那可能是一条吊销）。
    async fn typed_cache_lookup(
        &self,
        did: &DID,
        doc_type: &DidDocType,
    ) -> Result<Option<ZoneAnswer>, String> {
        let Some((state_str, doc_str)) = self.cache_entry(did, doc_type).await? else {
            return Ok(None);
        };
        Self::cache_answer(state_str.as_str(), doc_str, doc_type)
            .map(Some)
            .map_err(|e| {
                format!(
                    "resolver cache {} corrupt: {}",
                    Self::cache_key_base(did, doc_type),
                    e
                )
            })
    }

    // did.json 优先：显式类型先查本类型槽位，缺失时由声明同一类型的 did.json
    // 回答；默认查询读 `did` 槽位或它指向的类型槽位。
    async fn cache_lookup(
        &self,
        did: &DID,
        doc_type: &DidDocType,
    ) -> Result<Option<ZoneAnswer>, String> {
        if *doc_type != DEFAULT_DID_DOC_TYPE {
            if let Some(answer) = self.typed_cache_lookup(did, doc_type).await? {
                return Ok(Some(answer));
            }
        }
        let Some((state_str, doc_str)) = self.cache_entry(did, &DEFAULT_DID_DOC_TYPE).await?
        else {
            return Ok(None);
        };
        let base = Self::cache_key_base(did, &DEFAULT_DID_DOC_TYPE);
        match Self::default_slot_answer(state_str.as_str(), doc_str, doc_type)
            .map_err(|e| format!("resolver cache {} corrupt: {}", base, e))?
        {
            DefaultSlot::Answer(answer) => Ok(Some(answer)),
            DefaultSlot::Pass => Ok(None),
            DefaultSlot::Follow(target) => match self.typed_cache_lookup(did, &target).await? {
                Some(answer) => Ok(Some(answer)),
                None => Err(format!(
                    "resolver cache {} points at unpublished doc_type {}",
                    base, target
                )),
            },
        }
    }

    // ---------------- zone owner 的 Root Trust 保护（需求 §6.2） ----------------

    // 解析结果 = 权威源 OwnerDocument 的非公钥部分 + 本地 Root Trust 的公钥部分。
    // key material 字段（verificationMethod / authentication / assertionMethod /
    // capabilityInvocation）整体取自以本地 key 构造的最小文档；keyScope 属于
    // key material 相关扩展，回落到本地基线（空）——扩展 key scope 必须走维护
    // 流程或受控系统配置。合并产物是未签名 JSON（sys_config 不持有 owner 私钥，
    // 也绝不该持有）；zone 内消费者信任控制面传输通道。
    fn merge_owner_profile_with_local_key(
        stored: &OwnerDocument,
        local_key: &Jwk,
    ) -> Result<Value, String> {
        let mut merged = serde_json::to_value(stored)
            .map_err(|e| format!("serialize stored owner doc failed: {}", e))?;
        let minimal = OwnerDocument::new(
            stored.id.clone(),
            stored.name.clone(),
            stored.display_name.clone(),
            local_key.clone(),
        );
        let minimal = serde_json::to_value(&minimal)
            .map_err(|e| format!("serialize minimal owner doc failed: {}", e))?;
        for field in [
            "verificationMethod",
            "authentication",
            "assertionMethod",
            "capabilityInvocation",
        ] {
            merged[field] = minimal.get(field).cloned().unwrap_or(Value::Null);
        }
        if let Some(obj) = merged.as_object_mut() {
            obj.remove("keyScope");
            obj.remove("buckyos:scopes");
        }
        Ok(merged)
    }

    // 激活建立的信任在 runtime 的最小投影：权威源 owner doc 丢失/损坏时，
    // profile 展示退化到它，而不是让 zone 对自己的 owner 回答 missing 或
    // 放任外查（Boot 侧的对应物是 node_daemon 的 install_local_owner_trust）。
    fn minimal_zone_owner_doc(zone: &ZoneIdentity) -> Option<Value> {
        if !zone.zone_doc.owner.is_valid() {
            return None;
        }
        let local_key = zone.local_root_trust_key()?;
        let owner = zone.zone_doc.owner.clone();
        let mut doc =
            OwnerDocument::new(owner.clone(), owner.id.clone(), owner.id.clone(), local_key);
        doc.set_default_zone_did(zone.zone_doc.id.clone());
        serde_json::to_value(&doc).ok()
    }

    // 对"当前 zone owner"的 owner doc 回答做 Root Trust 锚定：
    // 权威源 key 与本地一致 → 原样返回（保留签名）；不一致 → 合并（本地 key 优先）。
    // 非 zone owner 的 owner doc 不经过本函数。
    fn guarded_owner_active(
        zone: &ZoneIdentity,
        owner_doc: OwnerDocument,
        encoded: EncodedDocument,
        doc_type: &DidDocType,
    ) -> ZoneAnswer {
        let owner_did = owner_doc.id.clone();
        let Some(local_key) = zone.local_root_trust_key() else {
            // boot/config 里 zone_document 没有默认 key：无从校验，只能原样返回。
            error!(
                "zone document has no default key; cannot anchor owner doc {} to local root trust",
                owner_did.to_string()
            );
            return Self::active(encoded, doc_type, Some(owner_did), true);
        };
        match owner_doc.get_default_key() {
            Some(stored_key) if stored_key == local_key => {
                Self::active(encoded, doc_type, Some(owner_did), true)
            }
            _ => {
                warn!(
                    "authoritative owner doc {} key material differs from local root trust; \
                     serving merged doc with local key (owner key rotation must go through \
                     maintenance/recovery flow)",
                    owner_did.to_string()
                );
                match Self::merge_owner_profile_with_local_key(&owner_doc, &local_key) {
                    Ok(merged) => Self::active(
                        EncodedDocument::JsonLd(merged),
                        doc_type,
                        Some(owner_did),
                        true,
                    ),
                    Err(e) => ZoneAnswer::Internal(e),
                }
            }
        }
    }

    // cache 命中同样不能成为替换 Root Trust 的通道：owner/user 类 active 命中若
    // 载荷是当前 zone owner 的 OwnerDocument，key material 一致才原样放行，
    // 否则换成合并文档（state 钉的 doc_hash 随 body 一起失效，改为现算）。
    // 按回答的实际类型判断：did.json 登记也可能承载 owner 文档。
    fn guard_cache_hit(zone: &ZoneIdentity, answer: ZoneAnswer) -> ZoneAnswer {
        let ZoneAnswer::Published(mut published) = answer else {
            return answer;
        };
        if !matches!(published.doc_type, DidDocType::Owner | DidDocType::User)
            || published.status != PublishedStatus::Active
        {
            return ZoneAnswer::Published(published);
        }
        let Some(document) = published.document.as_ref() else {
            return ZoneAnswer::Published(published);
        };
        let owner_doc = match OwnerDocument::decode(document, None) {
            Ok(owner_doc) => owner_doc,
            Err(e) => {
                // owner/user 类 active 登记必须能被审视，否则无法执行 Root Trust 锚定
                return ZoneAnswer::Internal(format!(
                    "resolver cache active owner doc is not a valid OwnerDocument: {}",
                    e
                ));
            }
        };
        if !zone.is_zone_owner(&owner_doc.id) {
            return ZoneAnswer::Published(published);
        }
        let Some(local_key) = zone.local_root_trust_key() else {
            error!(
                "zone document has no default key; cannot anchor cached owner doc {}",
                owner_doc.id.to_string()
            );
            return ZoneAnswer::Published(published);
        };
        if owner_doc.get_default_key() == Some(local_key.clone()) {
            return ZoneAnswer::Published(published);
        }
        warn!(
            "resolver cache owner doc {} key material differs from local root trust; \
             serving merged doc with local key",
            owner_doc.id.to_string()
        );
        match Self::merge_owner_profile_with_local_key(&owner_doc, &local_key) {
            Ok(merged) => {
                published.document = Some(EncodedDocument::JsonLd(merged));
                published.doc_hash = None;
                published.with_hash = true;
                ZoneAnswer::Published(published)
            }
            Err(e) => ZoneAnswer::Internal(e),
        }
    }

    // ---------------- 解析主流程 ----------------

    async fn resolve(&self, name: &str, doc_type: &DidDocType, fetch_foreign: bool) -> ZoneAnswer {
        // zone 身份不可用（未初始化 / store 故障 / 配置损坏）时这个 cache 语义上
        // 就是不可用：503 让客户端回退自己的解析管线，而不是 500 堵死一切。
        let zone = match self.load_zone_identity().await {
            Ok(Some(zone)) => zone,
            Ok(None) => {
                return ZoneAnswer::NoOpinion(
                    "zone is not initialized (boot/config not set)".to_string(),
                )
            }
            Err(e) => {
                warn!("ZoneDidResolver load zone identity failed: {}", e);
                return ZoneAnswer::NoOpinion(e);
            }
        };

        if name == "self" {
            return match serde_json::to_value(&zone.zone_doc) {
                Ok(v) => ZoneAnswer::Bare(v),
                Err(e) => ZoneAnswer::Internal(format!("serialize zone document failed: {}", e)),
            };
        }

        match self.classify(&zone, name) {
            Err(reason) => ZoneAnswer::BadRequest(reason),
            Ok(Target::ZoneItself) => match doc_type {
                // §6.3：zone/boot 只来自 boot 状态机已接受的 boot/config，
                // cache override 不得绕过 LKGS / smooth upgrade。
                DidDocType::Zone | DidDocType::Boot => self.resolve_zone_itself(&zone, doc_type),
                _ => match self.typed_cache_lookup(&zone.zone_doc.id, doc_type).await {
                    Ok(Some(answer)) => Self::guard_cache_hit(&zone, answer),
                    // owner DID 即 zone DID 时，zone 的 owner doc 就是这个 DID 的 owner doc
                    Ok(None) if zone.self_owned_owner_query(doc_type) => {
                        self.resolve_zone_owner(&zone, &zone.zone_doc.id, doc_type)
                            .await
                    }
                    // zone 对自己的命名空间是权威的，没有登记就是 Missing
                    Ok(None) => ZoneAnswer::Missing(doc_type.clone()),
                    Err(e) => {
                        error!("ZoneDidResolver cache lookup for zone itself failed: {}", e);
                        ZoneAnswer::Internal(e)
                    }
                },
            },
            Ok(Target::InZone(short)) => {
                let canonical = match zone_child_did(&zone.zone_doc.id, short.as_str()) {
                    Ok(did) => did,
                    Err(error) => {
                        return ZoneAnswer::BadRequest(format!(
                            "invalid zone child {} for {}: {}",
                            short,
                            zone.zone_doc.id.to_string(),
                            error
                        ))
                    }
                };
                let subject = DID::is_did(name).then(|| DID::from_str(name).ok()).flatten();
                match self.cache_lookup(&canonical, doc_type).await {
                    Ok(Some(answer)) => Self::guard_cache_hit(&zone, answer),
                    Ok(None) => {
                        self.resolve_in_zone(&zone, short.as_str(), subject.as_ref(), doc_type)
                            .await
                    }
                    Err(e) => {
                        error!("ZoneDidResolver cache lookup for {} failed: {}", short, e);
                        ZoneAnswer::Internal(e)
                    }
                }
            }
            Ok(Target::Foreign(did)) => match self.cache_lookup(&did, doc_type).await {
                Ok(Some(answer)) => Self::guard_cache_hit(&zone, answer),
                Ok(None) => self.resolve_foreign(&zone, &did, doc_type, fetch_foreign).await,
                Err(e) => {
                    error!(
                        "ZoneDidResolver cache lookup for {} failed: {}",
                        did.to_string(),
                        e
                    );
                    ZoneAnswer::Internal(e)
                }
            },
        }
    }

    fn resolve_zone_itself(&self, zone: &ZoneIdentity, doc_type: &DidDocType) -> ZoneAnswer {
        let owner = zone
            .zone_doc
            .owner
            .is_valid()
            .then(|| zone.zone_doc.owner.clone());
        match doc_type {
            DidDocType::Zone => {
                let document = if zone.raw_is_zone_doc {
                    zone.raw.clone()
                } else {
                    match serde_json::to_value(&zone.zone_doc) {
                        Ok(v) => EncodedDocument::JsonLd(v),
                        Err(e) => {
                            return ZoneAnswer::Internal(format!(
                                "serialize zone document failed: {}",
                                e
                            ))
                        }
                    }
                };
                Self::active(document, doc_type, owner, true)
            }
            DidDocType::Boot => {
                if zone.zone_doc.boot_jwt.is_empty() {
                    ZoneAnswer::Missing(doc_type.clone())
                } else {
                    Self::active(
                        EncodedDocument::Jwt(zone.zone_doc.boot_jwt.clone()),
                        doc_type,
                        owner,
                        true,
                    )
                }
            }
            _ => ZoneAnswer::Missing(doc_type.clone()),
        }
    }

    async fn resolve_in_zone(
        &self,
        zone: &ZoneIdentity,
        short: &str,
        subject: Option<&DID>,
        doc_type: &DidDocType,
    ) -> ZoneAnswer {
        // zone 命名空间内（*.zone_host / 裸短名）的绑定是结构性的：miss 是权威 Missing；
        // store 读失败/条目损坏是 Internal。例外是 zone owner 自己的 owner doc：
        // owner 由 boot/config 锚定、永远存在，miss/corrupt 都退化为本地最小文档（§6.2）。
        let result: Result<Option<ZoneAnswer>, String> = match doc_type {
            DidDocType::Info => self.load_device_info(short).await.map(|info| {
                info.map(|v| Self::active(EncodedDocument::JsonLd(v), doc_type, None, false))
            }),
            DidDocType::Device => self
                .load_device_doc(short)
                .await
                .map(|doc| doc.map(|encoded| Self::active(encoded, doc_type, None, true))),
            DidDocType::User => {
                if let Some(answer) = self.profile_answer(short, subject).await {
                    return answer;
                }
                return self.resolve_in_zone_owner(zone, short, doc_type).await;
            }
            DidDocType::Owner => return self.resolve_in_zone_owner(zone, short, doc_type).await,
            DidDocType::Custom(ref t) if t == AGENT_DOC_TYPE => self
                .load_in_zone_agent_doc(zone, short)
                .await
                .map(|doc| doc.map(|(_, encoded)| Self::active(encoded, doc_type, None, true))),
            // 默认 doc_type（zone）：typeless 老客户端把设备逻辑名当默认类型查
            //（如 resolve_did(device_did, None) 取 device doc 提 ips），保留
            // device → agent → owner 的 any-doc 兜底。
            DidDocType::Zone => self.load_any_doc(zone, short).await,
            _ => Ok(None),
        };
        match result {
            Ok(Some(answer)) => answer,
            Ok(None) => ZoneAnswer::Missing(doc_type.clone()),
            Err(e) => {
                warn!("ZoneDidResolver in-zone lookup {} failed: {}", short, e);
                ZoneAnswer::Internal(e)
            }
        }
    }

    async fn resolve_in_zone_owner(
        &self,
        zone: &ZoneIdentity,
        short: &str,
        doc_type: &DidDocType,
    ) -> ZoneAnswer {
        match self.load_owner_doc(short).await {
            Ok(Some((owner_doc, encoded))) => {
                if zone.is_zone_owner(&owner_doc.id) {
                    Self::guarded_owner_active(zone, owner_doc, encoded, doc_type)
                } else {
                    let owner_did = owner_doc.id.clone();
                    Self::active(encoded, doc_type, Some(owner_did), true)
                }
            }
            Ok(None) => {
                if zone.is_zone_owner_short(short) {
                    if let Some(minimal) = Self::minimal_zone_owner_doc(zone) {
                        info!(
                            "users/{}/doc not set; serving minimal owner doc from local root trust",
                            short
                        );
                        let owner_did = zone.zone_doc.owner.clone();
                        return Self::active(
                            EncodedDocument::JsonLd(minimal),
                            doc_type,
                            Some(owner_did),
                            true,
                        );
                    }
                }
                ZoneAnswer::Missing(doc_type.clone())
            }
            Err(e) => {
                if zone.is_zone_owner_short(short) {
                    if let Some(minimal) = Self::minimal_zone_owner_doc(zone) {
                        error!(
                            "users/{}/doc corrupt ({}); degrading to minimal owner doc from local root trust",
                            short, e
                        );
                        let owner_did = zone.zone_doc.owner.clone();
                        return Self::active(
                            EncodedDocument::JsonLd(minimal),
                            doc_type,
                            Some(owner_did),
                            true,
                        );
                    }
                }
                warn!("ZoneDidResolver in-zone lookup {} failed: {}", short, e);
                ZoneAnswer::Internal(e)
            }
        }
    }

    async fn load_any_doc(
        &self,
        zone: &ZoneIdentity,
        short: &str,
    ) -> Result<Option<ZoneAnswer>, String> {
        if let Some(encoded) = self.load_device_doc(short).await? {
            return Ok(Some(Self::active(encoded, &DidDocType::Device, None, true)));
        }
        if let Some((_, encoded)) = self.load_in_zone_agent_doc(zone, short).await? {
            return Ok(Some(Self::active(
                encoded,
                &DidDocType::Custom(AGENT_DOC_TYPE.to_string()),
                None,
                true,
            )));
        }
        if let Some((owner_doc, encoded)) = self.load_owner_doc(short).await? {
            if zone.is_zone_owner(&owner_doc.id) {
                return Ok(Some(Self::guarded_owner_active(
                    zone,
                    owner_doc,
                    encoded,
                    &DidDocType::Owner,
                )));
            }
            let owner_did = owner_doc.id.clone();
            return Ok(Some(Self::active(
                encoded,
                &DidDocType::Owner,
                Some(owner_did),
                true,
            )));
        }
        Ok(None)
    }

    async fn resolve_foreign(
        &self,
        zone: &ZoneIdentity,
        did: &DID,
        doc_type: &DidDocType,
        fetch_foreign: bool,
    ) -> ZoneAnswer {
        // zone 对 zone 外名字唯一能做的贡献：cache override（在 resolve 里已查过）
        // 或 store 里恰好持有该主体的文档（zone 成员的 owner doc、按真实 DID 注册
        // 的 agent doc）。store 键是 zone 内短名，与全局名同名不同主体时
        //（users/alice vs did:bns:alice）绝不能张冠李戴——回答前必须核对文档自述
        // id 与查询 DID 一致，不一致按没有意见处理。这里的 store/解码失败也降级
        // 为没有意见：zone 外名字永远有外部解析可走。
        // 例外：当前 zone owner 的 owner doc 查询（§6.2）——zone 对"谁是我的
        // owner"有权威（boot/config 锚定），一律给出锚定本地 Root Trust 的回答，
        // 不放任外查替换信任根。
        let hit: Option<ZoneAnswer> = match doc_type {
            DidDocType::Owner | DidDocType::User => {
                if zone.is_zone_owner(did) {
                    return self.resolve_zone_owner(zone, did, doc_type).await;
                }
                let member = self
                    .load_owner_doc(did.id.as_str())
                    .await
                    .ok()
                    .flatten()
                    .filter(|(owner_doc, _)| owner_doc.id == *did);
                match member {
                    Some(_) if *doc_type == DidDocType::User => {
                        match self.profile_answer(did.id.as_str(), Some(did)).await {
                            Some(answer) => Some(answer),
                            None => member.map(|(owner_doc, encoded)| {
                                Self::active(encoded, doc_type, Some(owner_doc.id), true)
                            }),
                        }
                    }
                    Some((owner_doc, encoded)) => {
                        Some(Self::active(encoded, doc_type, Some(owner_doc.id), true))
                    }
                    None if *doc_type == DidDocType::User && fetch_foreign => {
                        let own_zone = zone.zone_doc.id.clone();
                        FOREIGN_PROFILES
                            .get(did, Instant::now, || async move {
                                let host = home_zone_host(did, &own_zone).await?;
                                fetch_home_profile(&format!("https://{}", host), did).await
                            })
                            .await
                            .map(|profile| Self::profile_active(profile, did.clone()))
                    }
                    None => None,
                }
            }
            DidDocType::Custom(ref t) if t == AGENT_DOC_TYPE => self
                .load_agent_doc(did)
                .await
                .ok()
                .flatten()
                .map(|(_, encoded)| Self::active(encoded, doc_type, None, true)),
            DidDocType::Zone => self
                .load_agent_doc(did)
                .await
                .ok()
                .flatten()
                .map(|(_, encoded)| Self::active(
                    encoded,
                    &DidDocType::Custom(AGENT_DOC_TYPE.to_string()),
                    None,
                    true,
                )),
            _ => None,
        };
        match hit {
            Some(answer) => answer,
            None => ZoneAnswer::NoOpinion(format!(
                "zone resolver has no answer for {}#{}",
                did.to_string(),
                doc_type
            )),
        }
    }

    // 当前 zone owner 的 owner doc（按真实 DID 查询，如 did:bns:alice?type=owner）：
    // 存在 users/{system/zone_owner_user_id}/doc。store 有且 id 一致 → 锚定后的回答；
    // miss / corrupt / id 不一致（含 zone_owner_user_id 缺失或读不懂）→ 本地最小文档。
    async fn resolve_zone_owner(
        &self,
        zone: &ZoneIdentity,
        did: &DID,
        doc_type: &DidDocType,
    ) -> ZoneAnswer {
        let user_id = match self.store_get(ZONE_OWNER_USER_ID_KEY).await {
            Ok(Some(raw)) => buckyos_api::validate_zone_owner_user_id(&raw),
            Ok(None) => Err(format!("{ZONE_OWNER_USER_ID_KEY} is not set")),
            Err(e) => Err(e),
        };
        if *doc_type == DidDocType::User {
            if let Ok(user_id) = &user_id {
                if let Some(answer) = self.profile_answer(user_id.as_str(), Some(did)).await {
                    return answer;
                }
            }
        }
        let loaded = match user_id {
            Ok(user_id) => self.load_owner_doc(user_id.as_str()).await,
            Err(e) => Err(e),
        };
        match loaded {
            Ok(Some((owner_doc, encoded))) if owner_doc.id == *did => {
                Self::guarded_owner_active(zone, owner_doc, encoded, doc_type)
            }
            other => {
                if let Err(e) = &other {
                    error!("zone owner doc unusable ({}); degrading to minimal owner doc", e);
                }
                match Self::minimal_zone_owner_doc(zone) {
                    Some(minimal) => {
                        info!(
                            "serving minimal owner doc for zone owner {} from local root trust",
                            did.to_string()
                        );
                        Self::active(
                            EncodedDocument::JsonLd(minimal),
                            doc_type,
                            Some(did.clone()),
                            true,
                        )
                    }
                    None => ZoneAnswer::NoOpinion(format!(
                        "zone resolver has no answer for {}#{}",
                        did.to_string(),
                        doc_type
                    )),
                }
            }
        }
    }

    // ---------------- 响应信封 ----------------

    fn sha256_hex(data: &str) -> String {
        let digest = Sha256::digest(data.as_bytes());
        digest.iter().map(|b| format!("{:02x}", b)).collect()
    }

    fn published_envelope(answer: &PublishedAnswer) -> Value {
        let mut resolution_metadata = json!({});
        let (did_document, doc_string) = match &answer.document {
            Some(EncodedDocument::Jwt(jwt)) => {
                resolution_metadata["contentType"] = json!(CONTENT_TYPE_DID_JWT);
                (Value::String(jwt.clone()), Some(jwt.clone()))
            }
            Some(EncodedDocument::JsonLd(v)) => {
                resolution_metadata["contentType"] = json!(CONTENT_TYPE_DID_JSON);
                (
                    v.clone(),
                    Some(serde_json::to_string(v).unwrap_or_default()),
                )
            }
            None => (Value::Null, None),
        };
        let mut buckyos = json!({
            "docType": answer.doc_type.as_str(),
            "documentStatus": answer.status.as_str(),
        });
        if let Some(version) = answer.version {
            buckyos["documentVersion"] = json!(version);
        }
        if let Some(owner) = &answer.effective_owner {
            buckyos["effectiveOwner"] = json!(owner.to_string());
        }
        if let Some(seq) = answer.authority_seq {
            buckyos["authoritySeq"] = json!(seq);
        }
        if let Some(target) = &answer.migration_target {
            buckyos["migrationTarget"] = json!(target.to_string());
        }
        let doc_hash = answer.doc_hash.clone().or_else(|| {
            if answer.with_hash {
                doc_string
                    .as_ref()
                    .map(|s| format!("sha256:{}", Self::sha256_hex(s.as_str())))
            } else {
                None
            }
        });
        if let Some(hash) = doc_hash {
            buckyos["docHash"] = json!(hash);
        }
        let mut document_metadata = json!({
            "deactivated": answer.status.deactivated(),
            "buckyos": buckyos,
        });
        if let Some(version) = answer.version {
            document_metadata["versionId"] = json!(version.to_string());
        }
        json!({
            "didResolutionMetadata": resolution_metadata,
            "didDocument": did_document,
            "didDocumentMetadata": document_metadata,
        })
    }

    fn missing_envelope(doc_type: &DidDocType) -> Value {
        json!({
            "didResolutionMetadata": {"error": "notFound"},
            "didDocument": Value::Null,
            "didDocumentMetadata": {
                "deactivated": false,
                "buckyos": {
                    "docType": doc_type.as_str(),
                    "documentStatus": "missing",
                }
            }
        })
    }

    // resolver API（/1.0/identifiers）的渲染：一律信封。
    fn answer_to_response(name: &str, answer: ZoneAnswer) -> (StatusCode, &'static str, String) {
        match answer {
            ZoneAnswer::Published(published) => {
                debug!(
                    "ZoneDidResolver resolve {}#{} => {}",
                    name,
                    published.doc_type.as_str(),
                    published.status.as_str()
                );
                let body = Self::published_envelope(&published);
                (
                    published.status.http_status(),
                    CONTENT_TYPE_RESOLUTION,
                    body.to_string(),
                )
            }
            ZoneAnswer::Bare(value) => (StatusCode::OK, CONTENT_TYPE_JSON, value.to_string()),
            ZoneAnswer::Missing(doc_type) => {
                info!(
                    "ZoneDidResolver resolve {}#{} => missing",
                    name,
                    doc_type.as_str()
                );
                (
                    StatusCode::NOT_FOUND,
                    CONTENT_TYPE_RESOLUTION,
                    Self::missing_envelope(&doc_type).to_string(),
                )
            }
            ZoneAnswer::NoOpinion(reason) => {
                debug!("ZoneDidResolver no opinion for {}: {}", name, reason);
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    CONTENT_TYPE_JSON,
                    json!({"error": reason}).to_string(),
                )
            }
            ZoneAnswer::BadRequest(reason) => {
                warn!("ZoneDidResolver bad request {}: {}", name, reason);
                (
                    StatusCode::BAD_REQUEST,
                    CONTENT_TYPE_JSON,
                    json!({"error": reason}).to_string(),
                )
            }
            ZoneAnswer::HistoricalNotSupported(reason) => {
                info!(
                    "ZoneDidResolver historical query rejected for {}: {}",
                    name, reason
                );
                (
                    StatusCode::NOT_IMPLEMENTED,
                    CONTENT_TYPE_JSON,
                    json!({
                        "didResolutionMetadata": {"error": "historicalQueryNotSupported"},
                        "didDocument": null,
                        "didDocumentMetadata": {"buckyos": {"historicalQuerySupported": false}},
                    })
                    .to_string(),
                )
            }
            ZoneAnswer::Internal(reason) => {
                error!("ZoneDidResolver internal error for {}: {}", name, reason);
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    CONTENT_TYPE_JSON,
                    json!({"error": reason}).to_string(),
                )
            }
        }
    }

    // 静态发布面（/.well-known/*）的渲染：Active 返回裸文档 body，绝不带信封；
    // 状态语义不属于静态面——miss 是裸 404（客户端语义 unknown，安全），
    // 吊销登记映射为裸 410（旧客户端也按 Disabled 解释）。
    fn answer_to_static_response(
        name: &str,
        answer: ZoneAnswer,
        jwt_only: bool,
    ) -> (StatusCode, &'static str, String) {
        match answer {
            ZoneAnswer::Published(published) => {
                debug!(
                    "ZoneDidResolver well-known {}#{} => {}",
                    name,
                    published.doc_type.as_str(),
                    published.status.as_str()
                );
                match (published.status, published.document) {
                    (PublishedStatus::Active, Some(EncodedDocument::Jwt(jwt))) => {
                        (StatusCode::OK, CONTENT_TYPE_DID_JWT, jwt)
                    }
                    (PublishedStatus::Active, Some(EncodedDocument::JsonLd(v))) => {
                        if jwt_only {
                            (
                                StatusCode::NOT_FOUND,
                                CONTENT_TYPE_JSON,
                                json!({"error": "no jwt representation published"}).to_string(),
                            )
                        } else {
                            (StatusCode::OK, CONTENT_TYPE_DID_JSON, v.to_string())
                        }
                    }
                    (PublishedStatus::Revoked | PublishedStatus::Tombstoned, _) => (
                        StatusCode::GONE,
                        CONTENT_TYPE_JSON,
                        json!({"error": "document revoked"}).to_string(),
                    ),
                    // active 无文档不可达；expired/migrated 在静态面没有可发布内容
                    _ => (
                        StatusCode::NOT_FOUND,
                        CONTENT_TYPE_JSON,
                        json!({"error": "not published"}).to_string(),
                    ),
                }
            }
            ZoneAnswer::Bare(value) => (StatusCode::OK, CONTENT_TYPE_JSON, value.to_string()),
            ZoneAnswer::Missing(doc_type) => {
                info!(
                    "ZoneDidResolver well-known {}#{} => not published",
                    name,
                    doc_type.as_str()
                );
                (
                    StatusCode::NOT_FOUND,
                    CONTENT_TYPE_JSON,
                    json!({"error": "not published"}).to_string(),
                )
            }
            ZoneAnswer::NoOpinion(reason) => (
                StatusCode::SERVICE_UNAVAILABLE,
                CONTENT_TYPE_JSON,
                json!({"error": reason}).to_string(),
            ),
            ZoneAnswer::BadRequest(reason) => (
                StatusCode::BAD_REQUEST,
                CONTENT_TYPE_JSON,
                json!({"error": reason}).to_string(),
            ),
            ZoneAnswer::HistoricalNotSupported(reason) => (
                StatusCode::NOT_IMPLEMENTED,
                CONTENT_TYPE_JSON,
                json!({"error": reason}).to_string(),
            ),
            ZoneAnswer::Internal(reason) => {
                error!("ZoneDidResolver internal error for {}: {}", name, reason);
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    CONTENT_TYPE_JSON,
                    json!({"error": reason}).to_string(),
                )
            }
        }
    }
}

fn parse_doc_type(raw: Option<String>) -> DidDocType {
    match raw {
        None => DEFAULT_DID_DOC_TYPE,
        // well-known 的 did.json 与显式 type=did 都表示默认 doc_type
        Some(t) if t.is_empty() || t == "did" => DEFAULT_DID_DOC_TYPE,
        Some(t) => DidDocType::from(t),
    }
}

// /.well-known/{doc_type}[.json|.jwt] 的文件名解析：返回 (doc_type_token, jwt_only)。
// doc_type token 只允许 [A-Za-z0-9_-]（协议 §1.1：不能含 '.' 或 '/'，后缀解析
// 才没有歧义）。.json 与无后缀是自动识别入口（body 按存储编码返回），.jwt 是
// 强类型 JWT 入口。
fn parse_well_known_file(file: &str) -> Result<(String, bool), String> {
    let (token, jwt_only) = match file.rsplit_once('.') {
        Some((token, "json")) => (token, false),
        Some((token, "jwt")) => (token, true),
        Some((_, suffix)) => return Err(format!("unsupported representation suffix .{}", suffix)),
        None => (file, false),
    };
    if token.is_empty()
        || !token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(format!("invalid doc_type token: {}", token));
    }
    Ok((token.to_string(), jwt_only))
}

#[async_trait]
impl HttpServer for ZoneDidResolver {
    async fn serve_request(
        &self,
        req: http::Request<BoxBody<Bytes, ServerError>>,
        _info: StreamInfo,
    ) -> ServerResult<http::Response<BoxBody<Bytes, ServerError>>> {
        let build_resp = |status: StatusCode,
                          content_type: &str,
                          body: String|
         -> ServerResult<http::Response<BoxBody<Bytes, ServerError>>> {
            Ok(http::Response::builder()
                .status(status)
                .header(http::header::CONTENT_TYPE, content_type)
                .header(http::header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .header(http::header::ACCESS_CONTROL_ALLOW_METHODS, "GET, OPTIONS")
                .header(http::header::ACCESS_CONTROL_ALLOW_HEADERS, "*")
                .body(BoxBody::new(
                    Full::new(Bytes::from(body))
                        .map_err(|never: std::convert::Infallible| -> ServerError {
                            match never {}
                        })
                        .boxed(),
                ))
                .map_err(|e| {
                    server_err!(
                        ServerErrorCode::InvalidData,
                        "Failed to build response: {}",
                        e
                    )
                })?)
        };

        // CORS 预检
        if *req.method() == Method::OPTIONS {
            return Ok(http::Response::builder()
                .status(StatusCode::NO_CONTENT)
                .header(http::header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .header(http::header::ACCESS_CONTROL_ALLOW_METHODS, "GET, OPTIONS")
                .header(http::header::ACCESS_CONTROL_ALLOW_HEADERS, "*")
                .body(BoxBody::new(
                    Full::new(Bytes::from_static(b""))
                        .map_err(|never: std::convert::Infallible| -> ServerError {
                            match never {}
                        })
                        .boxed(),
                ))
                .map_err(|e| {
                    server_err!(
                        ServerErrorCode::InvalidData,
                        "Failed to build response: {}",
                        e
                    )
                })?);
        }

        if *req.method() != Method::GET {
            return build_resp(
                StatusCode::METHOD_NOT_ALLOWED,
                CONTENT_TYPE_JSON,
                json!({"error": "method not allowed"}).to_string(),
            );
        }

        let fetch_foreign = req.headers().get(PROXIED_HEADER).is_none();
        // GET /1.0/identifiers/{did}?type={doc_type}[&versionId={iat}|&versionTime={iat}]
        let path = req.uri().path().to_string();
        if path.starts_with("/1.0/identifiers/") {
            let did_str = path.trim_start_matches("/1.0/identifiers/").to_string();
            if did_str.is_empty() {
                return build_resp(
                    StatusCode::BAD_REQUEST,
                    CONTENT_TYPE_JSON,
                    json!({"error": "invalid did in path"}).to_string(),
                );
            }

            // 协议 §7.4：无历史索引时必须区分"能力缺失"（501）与"历史 missing"
            //（404）。本 resolver 只有当前状态，任何版本查询都不能用当前结果冒充
            // 历史快照。
            let answer = match parse_identifiers_query(req.uri().query()) {
                Err(reason) => ZoneAnswer::BadRequest(reason),
                Ok((_, Some(version))) => ZoneAnswer::HistoricalNotSupported(format!(
                    "zone resolver keeps no historical index ({:?})",
                    version
                )),
                Ok((typ, None)) => {
                    self.resolve(did_str.as_str(), &parse_doc_type(typ), fetch_foreign)
                        .await
                }
            };
            let (status, content_type, body) = Self::answer_to_response(did_str.as_str(), answer);
            return build_resp(status, content_type, body);
        }

        // GET http://{did_host_name}/.well-known/{doc_type}[.json|.jwt]
        // 静态发布面：返回裸文档 body（协议 §1.1），did.json 是 W3C did:web 兼容入口。
        if path.starts_with("/.well-known/") {
            let host = req.uri().host().map(|v| v.to_string()).or_else(|| {
                req.headers()
                    .get(http::header::HOST)
                    .and_then(|v| v.to_str().ok())
                    .map(|v| v.split(':').next().unwrap_or(v).to_string())
            });

            let Some(host) = host else {
                return build_resp(
                    StatusCode::BAD_REQUEST,
                    CONTENT_TYPE_JSON,
                    json!({"error": "host not found"}).to_string(),
                );
            };

            let file = path.trim_start_matches("/.well-known/").to_string();
            let (doc_type_token, jwt_only) = match parse_well_known_file(file.as_str()) {
                Ok(parsed) => parsed,
                Err(reason) => {
                    return build_resp(
                        StatusCode::BAD_REQUEST,
                        CONTENT_TYPE_JSON,
                        json!({"error": reason}).to_string(),
                    );
                }
            };
            let doc_type = parse_doc_type(Some(doc_type_token));

            let did_str = if DID::is_did(host.as_str()) {
                host.clone()
            } else {
                format!("did:web:{}", host)
            };

            let answer = self.resolve(did_str.as_str(), &doc_type, fetch_foreign).await;
            let (status, content_type, body) =
                Self::answer_to_static_response(did_str.as_str(), answer, jwt_only);
            return build_resp(status, content_type, body);
        }

        build_resp(
            StatusCode::NOT_FOUND,
            CONTENT_TYPE_JSON,
            json!({"error": "unknown path"}).to_string(),
        )
    }

    fn id(&self) -> String {
        "zone-did-resolver".to_string()
    }

    fn http_version(&self) -> http::Version {
        http::Version::HTTP_11
    }

    fn http3_port(&self) -> Option<u16> {
        None
    }
}

#[cfg(test)]
#[path = "zone_did_resolver_tests.rs"]
mod tests;
