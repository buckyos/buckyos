use crate::error::ResourceError;
use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use buckyos_api::bucket_client::{Action, BucketClient, BucketId, Grant, GranteeKind, PutRequest};
use buckyos_api::{
    bucket_obj_url, get_buckyos_api_runtime, AiArtifact, AiccError, AiccErrorCode, ResourceRef,
    AICC_BUCKET_INPUTS, AICC_BUCKET_OUTPUTS, AICC_SERVICE_SERVICE_NAME,
};
use futures_util::StreamExt;
use named_store::{NamedDataMgr, PinScope};
use ndn_lib::{load_named_obj_and_verify, ChunkHasher, FileObject, NamedObject, ObjId};
use reqwest::header::CONTENT_TYPE;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::io::{Cursor, Read};
use std::net::IpAddr;
use std::path::Component;
use std::sync::Arc;
use tokio::io::AsyncReadExt;

/// Label used when a URL form carries no MIME hint. The bytes are not present,
/// so there is nothing to sniff; the codec needs *some* label to emit.
pub(crate) const DEFAULT_RESOURCE_MIME: &str = "application/octet-stream";

const ZIP_MIME_TYPES: [&str; 2] = ["application/zip", "application/x-zip-compressed"];
const REJECTED_ARCHIVE_MIME_TYPES: [&str; 5] = [
    "application/gzip",
    "application/x-gzip",
    "application/x-tar",
    "application/x-7z-compressed",
    "application/vnd.rar",
];
const RESERVED_ARTIFACT_META_KEYS: [&str; 7] = [
    "mime",
    "file_name",
    "digest",
    "rows",
    "dimensions",
    "space",
    "bucket_ref",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ResourceAccessContext {
    pub tenant_id: String,
    pub caller_id: String,
    pub request_id: String,
    /// The App the call's artifacts are filed under (`AuthorizedCaller::artifact_app`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_id: Option<String>,
    /// The account whose buckets keep the artifacts when the tenant cannot
    /// own one (a group API Token: its issuer).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bucket_owner: Option<String>,
}

impl ResourceAccessContext {
    pub fn new(
        tenant_id: impl Into<String>,
        caller_id: impl Into<String>,
        request_id: impl Into<String>,
    ) -> Result<Self, ResourceError> {
        let context = Self {
            tenant_id: tenant_id.into(),
            caller_id: caller_id.into(),
            request_id: request_id.into(),
            app_id: None,
            bucket_owner: None,
        };
        if context.tenant_id.trim().is_empty()
            || context.caller_id.trim().is_empty()
            || context.request_id.trim().is_empty()
        {
            return Err(ResourceError::new(
                ResourceFailure::Unauthorized,
                "resource access context is incomplete",
            ));
        }
        Ok(context)
    }

    pub fn with_app(mut self, app_id: Option<String>) -> Self {
        self.app_id = app_id;
        self
    }

    pub fn with_bucket_owner(mut self, bucket_owner: Option<String>) -> Self {
        self.bucket_owner = bucket_owner;
        self
    }
}

/// Where a written artifact is retained: one of AICC's buckets of the call's
/// user (`user/aicc/<tenant>/<outputs|inputs>`), keyed `<app>/<hash>/<name>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ArtifactTarget {
    pub bucket: BucketId,
    pub app_id: Option<String>,
}

impl ArtifactTarget {
    pub fn new(context: &ResourceAccessContext, bucket: &str) -> Result<Self, ResourceError> {
        let owner = context.bucket_owner.as_deref().unwrap_or(&context.tenant_id);
        let bucket = BucketId::user(AICC_SERVICE_SERVICE_NAME, owner, bucket)
            .map_err(|_| {
                ResourceError::new(
                    ResourceFailure::Unauthorized,
                    "the AICC user cannot own a bucket",
                )
            })?;
        Ok(Self {
            bucket,
            app_id: context.app_id.clone(),
        })
    }

    pub fn key(&self, obj_id: &ObjId, name: &str) -> String {
        let id = obj_id.to_string();
        let hash = id.split_once(':').map(|(_, h)| h).unwrap_or(&id);
        format!(
            "{}/{}/{name}",
            self.app_id.as_deref().unwrap_or("_"),
            &hash[..hash.len().min(16)]
        )
    }

    /// The App granted `read` on its own prefix so it can copy its results
    /// out; system UIs and services read through their own rights.
    fn reader(&self) -> Option<&str> {
        self.app_id
            .as_deref()
            .filter(|app| !app.starts_with("system:"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResourceAccessOperation {
    Inspect,
    ReadContent,
    FetchUrl,
    WriteArtifact,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ResourceTarget {
    Url { scheme: String, host: String },
    Inline,
    NamedObject { obj_id: ObjId },
    Artifact,
}

#[async_trait]
pub(crate) trait ResourceAuthorizer: Send + Sync {
    async fn authorize(
        &self,
        context: &ResourceAccessContext,
        target: &ResourceTarget,
        operation: ResourceAccessOperation,
    ) -> Result<(), ResourceError>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResourceLimits {
    pub max_resources: usize,
    pub max_single_bytes: u64,
    pub max_total_bytes: u64,
    pub max_inline_bytes: u64,
    pub max_archive_depth: usize,
    pub max_archive_files: usize,
    pub max_archive_expanded_bytes: u64,
    pub max_archive_expansion_ratio: u64,
    pub allowed_mime_types: Vec<String>,
    /// Bytes of one resource by input kind (`image`, `audio`, `video`,
    /// `document` for PDF), as the selected model states them
    /// (`<kind>.max_input_bytes`); a kind not listed has only
    /// `max_single_bytes`.
    pub max_kind_bytes: BTreeMap<String, u64>,
}

impl Default for ResourceLimits {
    fn default() -> Self {
        Self {
            max_resources: 16,
            max_single_bytes: 32 * 1024 * 1024,
            max_total_bytes: 64 * 1024 * 1024,
            max_inline_bytes: 4 * 1024 * 1024,
            max_archive_depth: 3,
            max_archive_files: 1_000,
            max_archive_expanded_bytes: 128 * 1024 * 1024,
            max_archive_expansion_ratio: 100,
            allowed_mime_types: Vec::new(),
            max_kind_bytes: BTreeMap::new(),
        }
    }
}

/// The input kind whose `<kind>.max_input_bytes` bounds a resource of this
/// MIME: `image`, `audio`, `video`, or `document` for a PDF.
pub(crate) fn input_kind_of_mime(mime: &str) -> Option<&'static str> {
    let essence = mime.split(';').next().unwrap_or_default().trim();
    if essence.eq_ignore_ascii_case("application/pdf") {
        return Some("document");
    }
    match essence.split_once('/')?.0.to_ascii_lowercase().as_str() {
        "image" => Some("image"),
        "audio" => Some("audio"),
        "video" => Some("video"),
        _ => None,
    }
}

impl ResourceLimits {
    fn validate(&self) -> Result<(), ResourceError> {
        if self.max_resources == 0
            || self.max_single_bytes == 0
            || self.max_total_bytes == 0
            || self.max_inline_bytes == 0
            || self.max_archive_depth == 0
            || self.max_archive_files == 0
            || self.max_archive_expanded_bytes == 0
            || self.max_archive_expansion_ratio == 0
        {
            return Err(ResourceError::new(
                ResourceFailure::LimitExceeded,
                "resource limits must be greater than zero",
            ));
        }
        if self.max_single_bytes > self.max_total_bytes {
            return Err(ResourceError::new(
                ResourceFailure::LimitExceeded,
                "single resource limit exceeds batch limit",
            ));
        }
        if self.max_kind_bytes.values().any(|limit| *limit == 0) {
            return Err(ResourceError::new(
                ResourceFailure::LimitExceeded,
                "resource limits must be greater than zero",
            ));
        }
        for mime in &self.allowed_mime_types {
            if let Some(kind) = mime.strip_suffix("/*") {
                if kind.is_empty() || !kind.bytes().all(mime_token_byte) {
                    return Err(ResourceError::new(
                        ResourceFailure::MimeInvalid,
                        "resource MIME policy is invalid",
                    ));
                }
            } else {
                normalize_mime(mime)?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ResourceKind {
    Url,
    Base64,
    NamedObject,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ResourceKey(String);

impl ResourceKey {
    pub fn from_ref(resource: &ResourceRef) -> Self {
        match resource {
            ResourceRef::Url { url, mime_hint } => {
                Self::hashed("url", [Some(url.as_str()), mime_hint.as_deref()])
            }
            ResourceRef::Base64 { mime, data_base64 } => {
                Self::hashed("base64", [Some(mime.as_str()), Some(data_base64.as_str())])
            }
            ResourceRef::NamedObject { obj_id } => {
                let value = obj_id.to_string();
                Self::hashed("named_object", [Some(value.as_str())])
            }
        }
    }

    fn hashed<'a>(kind: &str, fields: impl IntoIterator<Item = Option<&'a str>>) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"aicc-resource-key-v1\0");
        update_key_part(&mut hasher, Some(kind));
        for field in fields {
            update_key_part(&mut hasher, field);
        }
        Self(format!(
            "aicc-resource-v1:{kind}:{}",
            hex_digest(hasher.finalize())
        ))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

impl fmt::Debug for ResourceKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_tuple("ResourceKey").field(&self.0).finish()
    }
}

impl fmt::Display for ResourceKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct ResourceMetadata {
    pub kind: ResourceKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub obj_id: Option<ObjId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub attributes: Map<String, Value>,
}

impl fmt::Debug for ResourceMetadata {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ResourceMetadata")
            .field("kind", &self.kind)
            .field("obj_id", &self.obj_id)
            .field("mime", &self.mime)
            .field("size_bytes", &self.size_bytes)
            .field("has_digest", &self.digest.is_some())
            .field("file_name", &self.file_name)
            .field(
                "attribute_keys",
                &self.attributes.keys().collect::<Vec<_>>(),
            )
            .finish()
    }
}

/// What a Provider protocol accepts as the *form* of a resource input.
///
/// The wire grammar decides how far a `ResourceRef` may travel unchanged:
///
/// - `UrlOrBytes`: the field takes either an absolute URL or an inlined
///   payload, so the reference keeps its native shape. A `Url` stays a URL
///   (nothing is downloaded), a `Base64` stays bytes, and a `NamedObject` is
///   handed over as the zone's NDN object URL whenever the zone serves named
///   objects over HTTP — which avoids inlining a possibly large payload.
/// - `UrlOnly`: the field is an absolute public URL. Inline payloads are
///   published as named objects when the zone provides object URLs.
/// - `BytesOnly`: the field carries the payload itself (multipart upload,
///   `bytesBase64Encoded`, ...). A `Url` is downloaded and a `NamedObject` is
///   read before encoding.
///
/// The default is `BytesOnly`: a codec that has not been audited keeps the
/// historical behaviour of materializing every byte up front.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum ResourceInputForm {
    UrlOrBytes,
    UrlOnly,
    #[default]
    BytesOnly,
}

impl ResourceInputForm {
    /// `UrlOrBytes` / `UrlOnly` protocols can be handed a URL string.
    pub(crate) fn accepts_url(self) -> bool {
        !matches!(self, Self::BytesOnly)
    }

    /// `UrlOnly` protocols cannot be handed raw bytes at all.
    pub(crate) fn requires_url(self) -> bool {
        matches!(self, Self::UrlOnly)
    }
}

/// Turns a locally stored object into a URL a third-party Provider can fetch.
///
/// A configured public endpoint serves named objects at `{base_url}/{obj_id}`.
/// That URL is the only form in which an object can leave the zone without
/// being inlined into the request body, so it is what a URL-accepting codec is
/// given.
///
/// Returning `None` means this zone does not expose named objects over HTTP;
/// the object then has to be inlined as bytes.
#[async_trait]
pub(crate) trait NamedObjectUrlProvider: Send + Sync {
    fn object_url(&self, obj_id: &ObjId) -> Option<String>;

    /// Whether a Provider could read `url` without this zone's credentials.
    async fn is_public(&self, url: &str) -> bool;
}

/// This zone does not serve named objects over HTTP.
pub(crate) struct DisabledNamedObjectUrlProvider;

#[async_trait]
impl NamedObjectUrlProvider for DisabledNamedObjectUrlProvider {
    fn object_url(&self, _obj_id: &ObjId) -> Option<String> {
        None
    }

    async fn is_public(&self, _url: &str) -> bool {
        false
    }
}

/// Serves objects through an explicitly configured public endpoint.
pub(crate) struct ZoneNamedObjectUrlProvider {
    base_url: String,
}

impl ZoneNamedObjectUrlProvider {
    pub(crate) fn new(base_url: impl Into<String>) -> Self {
        let mut base_url = base_url.into();
        if !base_url.ends_with('/') {
            base_url.push('/');
        }
        Self { base_url }
    }
}

#[async_trait]
impl NamedObjectUrlProvider for ZoneNamedObjectUrlProvider {
    fn object_url(&self, obj_id: &ObjId) -> Option<String> {
        let base = self.base_url.trim_end_matches('/');
        if base.is_empty() {
            return None;
        }
        // Use `ObjId`'s inherent `to_string`, which renders the canonical
        // `{obj_type}:{hex}` spelling that the `/ndn/{obj_id}` data-plane route
        // expects (the same form `Serialize` emits and `ObjId::new` round-trips).
        // Its `Display` impl would instead emit base32, a different spelling.
        Some(format!("{base}/{}", obj_id.to_string()))
    }

    /// `/ndn/` answers an anonymous request only for what the zone published.
    async fn is_public(&self, url: &str) -> bool {
        let Ok(client) = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .build()
        else {
            return false;
        };
        client
            .get(url)
            .header(reqwest::header::RANGE, "bytes=0-0")
            .send()
            .await
            .map(|response| response.status().is_success())
            .unwrap_or(false)
    }
}

struct InspectedResource {
    source: ResourceRef,
    metadata: ResourceMetadata,
}

pub(crate) struct InspectedResourceBatch {
    resources: Vec<InspectedResource>,
}

impl InspectedResourceBatch {
    pub fn metadata(&self) -> Vec<ResourceMetadata> {
        self.resources
            .iter()
            .map(|resource| resource.metadata.clone())
            .collect()
    }
}

impl fmt::Debug for InspectedResourceBatch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("InspectedResourceBatch")
            .field("metadata", &self.metadata())
            .finish()
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct MaterializedResource {
    key: ResourceKey,
    metadata: ResourceMetadata,
    bytes: Vec<u8>,
    /// Set when the protocol consumes this resource as a URL. `bytes` is then
    /// empty — the payload never entered this process.
    url: Option<String>,
}

impl MaterializedResource {
    #[cfg(test)]
    pub fn key(&self) -> &ResourceKey {
        &self.key
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The URL form of this resource, when the protocol takes one.
    #[cfg(test)]
    pub fn url(&self) -> Option<&str> {
        self.url.as_deref()
    }

    pub fn into_codec_parts(self) -> Result<CodecResourceParts, ResourceError> {
        let mime = match self.metadata.mime {
            Some(mime) => Some(mime),
            // A URL form does not need a MIME type to be handed over; byte
            // forms do, because the codec has to label the inline payload.
            None if self.url.is_some() => None,
            None => {
                return Err(ResourceError::new(
                    ResourceFailure::MimeInvalid,
                    "materialized resource MIME is required by protocol codecs",
                ))
            }
        };
        if self.url.is_none() {
            validate_resource_file_name(self.metadata.file_name.as_deref())?;
        }
        let audio_format = |name: &str| {
            self.metadata
                .attributes
                .get(name)
                .and_then(Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                .filter(|value| *value > 0)
        };
        let audio_sample_rate = audio_format(AUDIO_SAMPLE_RATE_ATTRIBUTE);
        let audio_channels = audio_format(AUDIO_CHANNELS_ATTRIBUTE);
        Ok(CodecResourceParts {
            key: self.key,
            bytes: self.bytes,
            mime,
            file_name: self.metadata.file_name,
            url: self.url,
            audio_sample_rate,
            audio_channels,
        })
    }

}

impl fmt::Debug for MaterializedResource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MaterializedResource")
            .field("key", &self.key)
            .field("metadata", &self.metadata)
            .field("content", &"<redacted>")
            .field("has_url", &self.url.is_some())
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct CodecResourceParts {
    pub key: ResourceKey,
    pub bytes: Vec<u8>,
    /// `None` only for URL forms, where the codec supplies its own default.
    pub mime: Option<String>,
    pub file_name: Option<String>,
    pub url: Option<String>,
    /// Stated sampling format of a stored raw-audio object.
    pub audio_sample_rate: Option<u32>,
    pub audio_channels: Option<u32>,
}

impl fmt::Debug for CodecResourceParts {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CodecResourceParts")
            .field("key", &self.key)
            .field("byte_len", &self.bytes.len())
            .field("mime", &self.mime)
            .field("file_name", &self.file_name)
            .field("has_url", &self.url.is_some())
            .field("audio_sample_rate", &self.audio_sample_rate)
            .field("audio_channels", &self.audio_channels)
            .finish()
    }
}

/// Object attributes that keep the sampling format a Provider stated for raw
/// audio it returned, so the object can be sent back as input. Named after
/// the Gemini `AudioContent` fields; nothing infers them.
pub(crate) const AUDIO_SAMPLE_RATE_ATTRIBUTE: &str = "sample_rate";
pub(crate) const AUDIO_CHANNELS_ATTRIBUTE: &str = "channels";

/// The stated sampling format in an artifact's metadata, as object attributes.
pub(crate) fn audio_format_attributes(metadata: Option<&Value>) -> Map<String, Value> {
    let Some(metadata) = metadata.and_then(Value::as_object) else {
        return Map::new();
    };
    [AUDIO_SAMPLE_RATE_ATTRIBUTE, AUDIO_CHANNELS_ATTRIBUTE]
        .into_iter()
        .filter_map(|name| {
            let value = metadata.get(name)?;
            value
                .as_u64()
                .filter(|value| *value > 0 && u32::try_from(*value).is_ok())
                .map(|_| (name.to_string(), value.clone()))
        })
        .collect()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct EmbeddingArtifactMetadata {
    pub rows: u64,
    pub dimensions: u64,
    pub space: String,
}

impl EmbeddingArtifactMetadata {
    fn validate(&self) -> Result<(), ResourceError> {
        if self.rows == 0 || self.dimensions == 0 || self.space.trim().is_empty() {
            return Err(ResourceError::new(
                ResourceFailure::ArtifactInvalid,
                "embedding artifact metadata is incomplete",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct ArtifactSpec {
    pub name: String,
    pub mime: String,
    pub attributes: Map<String, Value>,
    pub embedding: Option<EmbeddingArtifactMetadata>,
}

impl fmt::Debug for ArtifactSpec {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactSpec")
            .field("name", &self.name)
            .field("mime", &self.mime)
            .field(
                "attribute_keys",
                &self.attributes.keys().collect::<Vec<_>>(),
            )
            .field("embedding", &self.embedding)
            .finish()
    }
}

#[derive(Clone)]
pub(crate) struct StoredFile {
    obj_id: ObjId,
    file_name: Option<String>,
    mime: Option<String>,
    size_bytes: u64,
    digest: Option<String>,
    attributes: Map<String, Value>,
    /// `obj://bucket/...` of the binding that retains a written artifact.
    bucket_ref: Option<String>,
}

impl StoredFile {
    pub(crate) fn mime(&self) -> Option<&str> {
        self.mime.as_deref()
    }
}

/// Request-owned lease. Clones share renewal; dropping the last guard releases
/// only this request's pin. A process crash leaves a bounded 24-hour lease.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ResourceLeaseSpec {
    pub obj_id: String,
    pub owner: String,
}

#[derive(Clone)]
pub(crate) struct ResourceLease {
    pub spec: ResourceLeaseSpec,
    _release: Arc<tokio::sync::oneshot::Sender<()>>,
    keep_until_expiry: Arc<std::sync::atomic::AtomicBool>,
}

impl ResourceLease {
    pub fn keep_until_expiry(&self) {
        self.keep_until_expiry
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }
    async fn acquire(store: NamedDataMgr, spec: ResourceLeaseSpec) -> Result<Self, ResourceError> {
        let obj_id = ObjId::new(&spec.obj_id).map_err(store_error)?;
        let ttl = std::time::Duration::from_secs(24 * 60 * 60);
        store
            .pin(&obj_id, &spec.owner, PinScope::Recursive, Some(ttl))
            .await
            .map_err(store_error)?;
        let (release, mut released) = tokio::sync::oneshot::channel();
        let owner = spec.owner.clone();
        let keep_until_expiry = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let keep = keep_until_expiry.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut released => break,
                    _ = tokio::time::sleep(std::time::Duration::from_secs(5 * 60)) => {
                        if let Err(error) = store.pin(&obj_id, &owner, PinScope::Recursive, Some(ttl)).await {
                            log::warn!("AICC input lease renewal failed for {}: {}", obj_id, error);
                        }
                    }
                }
            }
            if keep.load(std::sync::atomic::Ordering::Relaxed) {
                return;
            }
            if let Err(error) = store.unpin(&obj_id, &owner).await {
                log::warn!("AICC input lease release failed for {}: {}", obj_id, error);
            }
        });
        Ok(Self {
            spec,
            _release: Arc::new(release),
            keep_until_expiry,
        })
    }
}

#[async_trait]
pub(crate) trait ResourceStore: Send + Sync {
    async fn retain(
        &self,
        _obj_id: &ObjId,
        _resume: Option<&ResourceLeaseSpec>,
    ) -> Result<Option<ResourceLease>, ResourceError> {
        Ok(None)
    }
    async fn inspect(&self, obj_id: &ObjId) -> Result<StoredFile, ResourceError>;
    async fn read(&self, obj_id: &ObjId, max_bytes: u64) -> Result<Vec<u8>, ResourceError>;
    /// Store `bytes` as a FileObject and bind it under `target`; success
    /// means the bucket retains it.
    async fn write_artifact(
        &self,
        bytes: &[u8],
        spec: &ArtifactSpec,
        target: &ArtifactTarget,
    ) -> Result<StoredFile, ResourceError>;
}

#[derive(Clone)]
pub(crate) struct NamedDataMgrResourceStore {
    store: NamedDataMgr,
    /// `None`: a fresh client of the runtime per write.
    buckets: Option<Arc<BucketClient>>,
    /// `<bucket>|<app>` whose reader grant exists.
    granted: Arc<std::sync::Mutex<HashSet<String>>>,
}

impl NamedDataMgrResourceStore {
    pub fn new(store: NamedDataMgr) -> Self {
        Self {
            store,
            buckets: None,
            granted: Arc::default(),
        }
    }

    #[cfg(test)]
    pub fn with_bucket_client(mut self, client: BucketClient) -> Self {
        self.buckets = Some(Arc::new(client));
        self
    }

    async fn bucket_client(&self) -> Result<Arc<BucketClient>, ResourceError> {
        if let Some(client) = &self.buckets {
            return Ok(client.clone());
        }
        let runtime = get_buckyos_api_runtime().map_err(|e| retain_error("bucket client", e))?;
        runtime
            .get_bucket_client()
            .await
            .map(Arc::new)
            .map_err(|e| retain_error("bucket client", e))
    }

    async fn grant_reader(
        &self,
        client: &BucketClient,
        bucket: &BucketId,
        app: &str,
    ) -> Result<(), ResourceError> {
        let marker = format!("{bucket}|{app}");
        if self
            .granted
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains(&marker)
        {
            return Ok(());
        }
        let prefix = format!("{app}/");
        let grants: Vec<Grant> = client
            .call("bucket.list_grants", json!({"bucket_id": bucket}))
            .await
            .and_then(|v| {
                serde_json::from_value(v)
                    .map_err(|e| kRPC::RPCErrors::ParserResponseError(e.to_string()))
            })
            .map_err(|e| retain_error(&marker, e))?;
        let granted = grants.iter().any(|g| {
            g.grantee.kind == GranteeKind::App
                && g.grantee.id == app
                && g.prefix == prefix
                && g.actions.contains(Action::Read)
                && g.expires_at.is_none()
        });
        if !granted {
            client
                .call(
                    "bucket.grant",
                    json!({"bucket_id": bucket, "grantee": {"kind": "app", "id": app}, "prefix": prefix, "actions": ["read"]}),
                )
                .await
                .map_err(|e| retain_error(&marker, e))?;
            log::info!("aicc granted {app} read on {bucket}/{prefix}");
        }
        self.granted
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(marker);
        Ok(())
    }
}

fn retain_error(what: &str, error: impl fmt::Display) -> ResourceError {
    log::warn!("AICC artifact retention failed ({what}): {error}");
    ResourceError::new(
        ResourceFailure::Unavailable,
        "artifact could not be retained",
    )
}

#[async_trait]
impl ResourceStore for NamedDataMgrResourceStore {
    async fn retain(
        &self,
        obj_id: &ObjId,
        resume: Option<&ResourceLeaseSpec>,
    ) -> Result<Option<ResourceLease>, ResourceError> {
        static NEXT_LEASE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let spec = resume.cloned().unwrap_or_else(|| ResourceLeaseSpec {
            obj_id: obj_id.to_string(),
            owner: format!(
                "aicc:input:{}:{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos(),
                NEXT_LEASE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ),
        });
        if spec.obj_id != obj_id.to_string() || !spec.owner.starts_with("aicc:input:") {
            return Err(ResourceError::new(
                ResourceFailure::InvalidReference,
                "invalid input lease descriptor",
            ));
        }
        ResourceLease::acquire(self.store.clone(), spec)
            .await
            .map(Some)
    }
    async fn inspect(&self, obj_id: &ObjId) -> Result<StoredFile, ResourceError> {
        if !obj_id.is_file_object() {
            return Err(ResourceError::new(
                ResourceFailure::InvalidReference,
                "named resource must reference a FileObject",
            ));
        }
        let encoded = self.store.get_object(obj_id).await.map_err(store_error)?;
        let file: FileObject = load_named_obj_and_verify(obj_id, &encoded).map_err(|_| {
            ResourceError::new(
                ResourceFailure::NamedObjectInvalid,
                "FileObject verification failed",
            )
        })?;
        let mut stored = stored_file_from_object(obj_id.clone(), file)?;
        if stored.mime.is_none() {
            let (reader, _) = self
                .store
                .open_reader(obj_id, None)
                .await
                .map_err(store_error)?;
            let mut header = Vec::new();
            reader
                .take(4096)
                .read_to_end(&mut header)
                .await
                .map_err(|_| {
                    ResourceError::new(ResourceFailure::Unavailable, "resource header read failed")
                })?;
            stored.mime = sniff_mime(&header).map(str::to_string).or_else(|| {
                (stored
                    .file_name
                    .as_deref()
                    .is_some_and(|name| name.to_ascii_lowercase().ends_with(".txt"))
                    && std::str::from_utf8(&header).is_ok()
                    && !header.contains(&0))
                .then(|| "text/plain".to_string())
            });
        }
        Ok(stored)
    }

    async fn read(&self, obj_id: &ObjId, max_bytes: u64) -> Result<Vec<u8>, ResourceError> {
        let (reader, declared_size) = self
            .store
            .open_reader(obj_id, None)
            .await
            .map_err(store_error)?;
        if declared_size > max_bytes {
            return Err(ResourceError::new(
                ResourceFailure::LimitExceeded,
                "named resource exceeds byte limit",
            ));
        }
        let mut limited = reader.take(max_bytes.saturating_add(1));
        let mut bytes = Vec::with_capacity(declared_size.min(max_bytes) as usize);
        limited.read_to_end(&mut bytes).await.map_err(|_| {
            ResourceError::new(ResourceFailure::Unavailable, "resource read failed")
        })?;
        if bytes.len() as u64 > max_bytes {
            return Err(ResourceError::new(
                ResourceFailure::LimitExceeded,
                "named resource exceeds byte limit",
            ));
        }
        Ok(bytes)
    }

    async fn write_artifact(
        &self,
        bytes: &[u8],
        spec: &ArtifactSpec,
        target: &ArtifactTarget,
    ) -> Result<StoredFile, ResourceError> {
        let chunk_id = ChunkHasher::new(None)
            .map_err(|_| ResourceError::new(ResourceFailure::Unavailable, "hasher unavailable"))?
            .calc_chunk_id_from_bytes(bytes);
        self.store
            .put_chunk(&chunk_id, bytes)
            .await
            .map_err(store_error)?;

        let mut file = FileObject::new(spec.name.clone(), bytes.len() as u64, chunk_id.to_string());
        file.apply_media_meta(
            &ndn_lib::probe_media_meta(&ndn_lib::MemoryByteSource::new(bytes), &spec.name, Some(&spec.mime)).await,
        );
        file.meta.insert("file_name".to_string(), json!(spec.name));
        file.meta.insert(
            "digest".to_string(),
            json!(format!("sha256:{}", sha256_hex(bytes))),
        );
        for (key, value) in &spec.attributes {
            file.meta.insert(key.clone(), value.clone());
        }
        if let Some(embedding) = &spec.embedding {
            file.meta.insert("rows".to_string(), json!(embedding.rows));
            file.meta
                .insert("dimensions".to_string(), json!(embedding.dimensions));
            file.meta
                .insert("space".to_string(), json!(embedding.space));
        }
        let (obj_id, encoded) = file.gen_obj_id();
        self.store
            .put_object(&obj_id, &encoded)
            .await
            .map_err(store_error)?;
        let key = target.key(&obj_id, &spec.name);
        let client = self.bucket_client().await?;
        let request = PutRequest {
            key: key.clone(),
            obj_id: obj_id.to_string(),
            content_type: Some(spec.mime.clone()),
            ..Default::default()
        };
        client
            .put(&target.bucket, &request)
            .await
            .map_err(|e| retain_error(&format!("{}/{key}", target.bucket), e))?;
        if let Some(app) = target.reader() {
            self.grant_reader(&client, &target.bucket, app).await?;
        }
        let mut stored = stored_file_from_object(obj_id, file)?;
        stored.bucket_ref = Some(bucket_obj_url(&target.bucket, &key));
        Ok(stored)
    }
}

#[derive(Clone)]
pub(crate) struct FetchedResource {
    pub bytes: Vec<u8>,
    pub mime: Option<String>,
    pub file_name: Option<String>,
}

#[async_trait]
pub(crate) trait UrlResourceFetcher: Send + Sync {
    async fn fetch(
        &self,
        url: &reqwest::Url,
        max_bytes: u64,
    ) -> Result<FetchedResource, ResourceError>;
}

#[derive(Clone)]
pub(crate) struct ReqwestUrlResourceFetcher {
    client: reqwest::Client,
}

impl ReqwestUrlResourceFetcher {
    pub fn new() -> Result<Self, ResourceError> {
        Self::from_builder(reqwest::Client::builder())
    }

    pub fn from_builder(builder: reqwest::ClientBuilder) -> Result<Self, ResourceError> {
        let client = builder
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| {
                ResourceError::new(ResourceFailure::Unavailable, "URL client setup failed")
            })?;
        Ok(Self { client })
    }
}

#[async_trait]
impl UrlResourceFetcher for ReqwestUrlResourceFetcher {
    async fn fetch(
        &self,
        url: &reqwest::Url,
        max_bytes: u64,
    ) -> Result<FetchedResource, ResourceError> {
        validate_url(url)?;
        let response =
            self.client.get(url.clone()).send().await.map_err(|_| {
                ResourceError::new(ResourceFailure::Unavailable, "URL fetch failed")
            })?;
        if !response.status().is_success() {
            return Err(ResourceError::new(
                ResourceFailure::Unavailable,
                "URL resource is unavailable",
            ));
        }
        validate_url(response.url())?;
        if response
            .content_length()
            .is_some_and(|size| size > max_bytes)
        {
            return Err(ResourceError::new(
                ResourceFailure::LimitExceeded,
                "URL resource exceeds byte limit",
            ));
        }
        let mime = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(normalize_mime)
            .transpose()?;
        let file_name = response
            .url()
            .path_segments()
            .and_then(|mut segments| segments.next_back())
            .filter(|name| !name.is_empty())
            .map(str::to_string);
        let mut bytes = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|_| {
                ResourceError::new(ResourceFailure::Unavailable, "URL resource read failed")
            })?;
            if bytes.len() as u64 + chunk.len() as u64 > max_bytes {
                return Err(ResourceError::new(
                    ResourceFailure::LimitExceeded,
                    "URL resource exceeds byte limit",
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(FetchedResource {
            bytes,
            mime,
            file_name,
        })
    }
}

pub(crate) struct ResourceManager {
    authorizer: Arc<dyn ResourceAuthorizer>,
    store: Arc<dyn ResourceStore>,
    url_fetcher: Arc<dyn UrlResourceFetcher>,
    object_urls: Arc<dyn NamedObjectUrlProvider>,
    limits: ResourceLimits,
    input_form: ResourceInputForm,
}

impl ResourceManager {
    pub fn new(
        authorizer: Arc<dyn ResourceAuthorizer>,
        store: Arc<dyn ResourceStore>,
        url_fetcher: Arc<dyn UrlResourceFetcher>,
        limits: ResourceLimits,
    ) -> Result<Self, ResourceError> {
        limits.validate()?;
        Ok(Self {
            authorizer,
            store,
            url_fetcher,
            object_urls: Arc::new(DisabledNamedObjectUrlProvider),
            limits,
            input_form: ResourceInputForm::BytesOnly,
        })
    }

    /// Declares what the selected Provider protocol accepts as a resource
    /// input form. The default `BytesOnly` materializes every payload before
    /// encoding, which is what a codec that writes payload bytes needs.
    pub fn with_input_form(mut self, input_form: ResourceInputForm) -> Self {
        self.input_form = input_form;
        self
    }

    /// Declares how a locally stored object is exposed to the Provider. Without
    /// a provider the object can only be handed over as inlined bytes.
    pub fn with_object_url_provider(
        mut self,
        object_urls: Arc<dyn NamedObjectUrlProvider>,
    ) -> Self {
        self.object_urls = object_urls;
        self
    }

    pub async fn inspect(
        &self,
        context: &ResourceAccessContext,
        resources: &[ResourceRef],
    ) -> Result<InspectedResourceBatch, ResourceError> {
        if resources.len() > self.limits.max_resources {
            return Err(ResourceError::new(
                ResourceFailure::CountExceeded,
                "resource count exceeds limit",
            ));
        }
        let mut inspected = Vec::with_capacity(resources.len());
        let mut known_total = 0u64;
        for resource in resources {
            let (target, metadata) = match resource {
                ResourceRef::Url { url, mime_hint } => {
                    let parsed = reqwest::Url::parse(url).map_err(|_| {
                        ResourceError::new(
                            ResourceFailure::InvalidReference,
                            "invalid resource URL",
                        )
                    })?;
                    validate_url(&parsed)?;
                    let host = parsed.host_str().unwrap_or_default().to_string();
                    let mime = mime_hint.as_deref().map(normalize_mime).transpose()?;
                    self.ensure_mime_allowed(mime.as_deref())?;
                    (
                        ResourceTarget::Url {
                            scheme: parsed.scheme().to_string(),
                            host,
                        },
                        ResourceMetadata {
                            kind: ResourceKind::Url,
                            obj_id: None,
                            mime,
                            size_bytes: None,
                            digest: None,
                            file_name: parsed
                                .path_segments()
                                .and_then(|mut segments| segments.next_back())
                                .filter(|name| !name.is_empty())
                                .map(str::to_string),
                            attributes: Map::new(),
                        },
                    )
                }
                ResourceRef::Base64 { mime, data_base64 } => {
                    let mime = normalize_mime(mime)?;
                    self.ensure_mime_allowed(Some(&mime))?;
                    let estimated = decoded_base64_size(data_base64)?;
                    if estimated > self.limits.max_inline_bytes
                        || estimated > self.limits.max_single_bytes
                    {
                        return Err(ResourceError::new(
                            ResourceFailure::LimitExceeded,
                            "inline resource exceeds byte limit",
                        ));
                    }
                    self.ensure_within_kind_limit(Some(&mime), estimated)?;
                    (
                        ResourceTarget::Inline,
                        ResourceMetadata {
                            kind: ResourceKind::Base64,
                            obj_id: None,
                            mime: Some(mime),
                            size_bytes: Some(estimated),
                            digest: None,
                            file_name: None,
                            attributes: Map::new(),
                        },
                    )
                }
                ResourceRef::NamedObject { obj_id } => {
                    let target = ResourceTarget::NamedObject {
                        obj_id: obj_id.clone(),
                    };
                    self.authorizer
                        .authorize(context, &target, ResourceAccessOperation::Inspect)
                        .await?;
                    let file = self.store.inspect(obj_id).await?;
                    self.ensure_mime_allowed(file.mime.as_deref())?;
                    if file.size_bytes > self.limits.max_single_bytes {
                        return Err(ResourceError::new(
                            ResourceFailure::LimitExceeded,
                            "named resource exceeds byte limit",
                        ));
                    }
                    self.ensure_within_kind_limit(file.mime.as_deref(), file.size_bytes)?;
                    let metadata = ResourceMetadata {
                        kind: ResourceKind::NamedObject,
                        obj_id: Some(file.obj_id),
                        mime: file.mime,
                        size_bytes: Some(file.size_bytes),
                        digest: file.digest,
                        file_name: file.file_name,
                        attributes: file.attributes,
                    };
                    known_total = known_total.checked_add(file.size_bytes).ok_or_else(|| {
                        ResourceError::new(ResourceFailure::LimitExceeded, "resource size overflow")
                    })?;
                    inspected.push(InspectedResource {
                        source: resource.clone(),
                        metadata,
                    });
                    continue;
                }
            };
            self.authorizer
                .authorize(context, &target, ResourceAccessOperation::Inspect)
                .await?;
            if let Some(size) = metadata.size_bytes {
                known_total = known_total.checked_add(size).ok_or_else(|| {
                    ResourceError::new(ResourceFailure::LimitExceeded, "resource size overflow")
                })?;
            }
            inspected.push(InspectedResource {
                source: resource.clone(),
                metadata,
            });
        }
        if known_total > self.limits.max_total_bytes {
            return Err(ResourceError::new(
                ResourceFailure::LimitExceeded,
                "resource batch exceeds byte limit",
            ));
        }
        Ok(InspectedResourceBatch {
            resources: inspected,
        })
    }

    pub async fn materialize_after_provider_selected(
        &self,
        context: &ResourceAccessContext,
        provider_call_id: &str,
        inspected: InspectedResourceBatch,
    ) -> Result<Vec<MaterializedResource>, ResourceError> {
        if provider_call_id.trim().is_empty() {
            return Err(ResourceError::new(
                ResourceFailure::PhaseViolation,
                "provider must be selected before resource materialization",
            ));
        }
        let mut materialized = Vec::with_capacity(inspected.resources.len());
        let mut total = 0u64;
        for inspected_resource in inspected.resources {
            let key = ResourceKey::from_ref(&inspected_resource.source);
            let mut metadata = inspected_resource.metadata;
            // Set when the codec is handed a URL instead of a payload.
            let mut resource_url: Option<String> = None;
            let bytes = match inspected_resource.source {
                ResourceRef::Url { url, .. } => {
                    let parsed = reqwest::Url::parse(&url).map_err(|_| {
                        ResourceError::new(
                            ResourceFailure::InvalidReference,
                            "invalid resource URL",
                        )
                    })?;
                    let target = ResourceTarget::Url {
                        scheme: parsed.scheme().to_string(),
                        host: parsed.host_str().unwrap_or_default().to_string(),
                    };
                    self.authorizer
                        .authorize(context, &target, ResourceAccessOperation::FetchUrl)
                        .await?;
                    if self.input_form.accepts_url() {
                        // The codec writes this URL into the Provider request
                        // verbatim, so the payload is never needed on this
                        // side: the Provider resolves the URL itself. The
                        // static URL checks already ran in `inspect` — HTTPS
                        // only, no credentials, no localhost, public literal
                        // IPs — and the `FetchUrl` authorization above still
                        // runs, so an operator policy that refuses URL
                        // resources also refuses pass-through.
                        //
                        // No entry is published in `context.resources`: a codec
                        // that declares a URL form and then still asks for
                        // bytes fails loudly instead of uploading an empty
                        // payload. The codec already holds this URL in the
                        // `ResourceRef` itself, so it does not need the entry.
                        //
                        // The marker below is deliberate: this branch performs
                        // no I/O, so a binary built from this tree is otherwise
                        // indistinguishable from one that always downloads.
                        log::debug!(
                            "resource_url_passthrough: host={} resource_key={} form={:?}",
                            parsed.host_str().unwrap_or_default(),
                            key.as_str(),
                            self.input_form
                        );
                        continue;
                    }
                    let fetched = self
                        .url_fetcher
                        .fetch(&parsed, self.limits.max_single_bytes)
                        .await?;
                    if let (Some(expected), Some(actual)) = (&metadata.mime, &fetched.mime) {
                        if expected != actual
                            && !(actual.starts_with("image/") && mime_matches(expected, actual))
                        {
                            return Err(ResourceError::new(
                                ResourceFailure::MimeMismatch,
                                "URL MIME does not match its hint",
                            ));
                        }
                    }
                    metadata.mime = fetched.mime.or(metadata.mime);
                    metadata.file_name = fetched.file_name.or(metadata.file_name);
                    fetched.bytes
                }
                ResourceRef::Base64 { data_base64, mime } => {
                    self.authorizer
                        .authorize(
                            context,
                            &ResourceTarget::Inline,
                            ResourceAccessOperation::ReadContent,
                        )
                        .await?;
                    let decoded = BASE64_STANDARD.decode(data_base64).map_err(|_| {
                        ResourceError::new(
                            ResourceFailure::Base64Invalid,
                            "inline resource is not valid base64",
                        )
                    })?;
                    if self.input_form.requires_url() {
                        // A URL-only protocol cannot take these bytes, so give
                        // the payload an object identity of its own: publish it
                        // into the local NDN store and hand over that object's
                        // URL. `WriteArtifact` authorization covers the new
                        // object, so the publication is accountable.
                        self.authorizer
                            .authorize(
                                context,
                                &ResourceTarget::Artifact,
                                ResourceAccessOperation::WriteArtifact,
                            )
                            .await?;
                        let spec = ArtifactSpec {
                            name: inline_resource_name(&key, &mime),
                            mime: mime.clone(),
                            attributes: Map::new(),
                            embedding: None,
                        };
                        validate_artifact_spec(&spec)?;
                        let target = ArtifactTarget::new(context, AICC_BUCKET_INPUTS)?;
                        let stored = self.store.write_artifact(&decoded, &spec, &target).await?;
                        let stored_url = self.object_urls.object_url(&stored.obj_id);
                        let Some(stored_url) = stored_url else {
                            return Err(ResourceError::new(
                                ResourceFailure::Unavailable,
                                "Provider protocol requires a URL but this zone does not serve named objects over HTTP",
                            ));
                        };
                        log::debug!(
                            "resource_inline_published: resource_key={} obj_id={}",
                            key.as_str(),
                            stored.obj_id
                        );
                        metadata.obj_id = Some(stored.obj_id);
                        metadata.file_name = stored.file_name.or(metadata.file_name);
                        resource_url = Some(stored_url);
                        Vec::new()
                    } else {
                        decoded
                    }
                }
                ResourceRef::NamedObject { obj_id } => {
                    let target = ResourceTarget::NamedObject {
                        obj_id: obj_id.clone(),
                    };
                    self.authorizer
                        .authorize(context, &target, ResourceAccessOperation::ReadContent)
                        .await?;
                    let object_url = self
                        .input_form
                        .accepts_url()
                        .then(|| self.object_urls.object_url(&obj_id))
                        .flatten();
                    let object_url = match object_url {
                        Some(url)
                            if self.input_form.requires_url()
                                || self.object_urls.is_public(&url).await =>
                        {
                            Some(url)
                        }
                        _ => None,
                    };
                    match object_url {
                        // A URL-accepting protocol prefers the object's own URL
                        // over inlining its payload: the Provider fetches the
                        // object from this zone, and the bytes never have to be
                        // read, base64-encoded, and echoed back out.
                        Some(object_url) => {
                            log::debug!(
                                "resource_named_object_url: obj_id={} resource_key={}",
                                obj_id,
                                key.as_str()
                            );
                            resource_url = Some(object_url);
                            Vec::new()
                        }
                        None if self.input_form.requires_url() => {
                            return Err(ResourceError::new(
                                ResourceFailure::Unavailable,
                                "Provider protocol requires a URL but this zone does not serve named objects over HTTP",
                            ));
                        }
                        None => {
                            self.store
                                .read(&obj_id, self.limits.max_single_bytes)
                                .await?
                        }
                    }
                }
            };
            if resource_url.is_none() {
                self.validate_materialized(&mut metadata, &bytes)?;
                total = total.checked_add(bytes.len() as u64).ok_or_else(|| {
                    ResourceError::new(ResourceFailure::LimitExceeded, "resource size overflow")
                })?;
                if total > self.limits.max_total_bytes {
                    return Err(ResourceError::new(
                        ResourceFailure::LimitExceeded,
                        "resource batch exceeds byte limit",
                    ));
                }
            }
            materialized.push(MaterializedResource {
                key,
                metadata,
                bytes,
                url: resource_url,
            });
        }
        Ok(materialized)
    }

    /// A result of the call, retained in the user's `outputs` bucket.
    pub async fn write_artifact(
        &self,
        context: &ResourceAccessContext,
        bytes: &[u8],
        spec: ArtifactSpec,
    ) -> Result<AiArtifact, ResourceError> {
        self.write(context, bytes, spec, AICC_BUCKET_OUTPUTS).await
    }

    /// A file derived from the call's inputs, retained in the user's `inputs` bucket.
    pub async fn write_input(
        &self,
        context: &ResourceAccessContext,
        bytes: &[u8],
        spec: ArtifactSpec,
    ) -> Result<AiArtifact, ResourceError> {
        self.write(context, bytes, spec, AICC_BUCKET_INPUTS).await
    }

    async fn write(
        &self,
        context: &ResourceAccessContext,
        bytes: &[u8],
        spec: ArtifactSpec,
        bucket: &str,
    ) -> Result<AiArtifact, ResourceError> {
        validate_artifact_spec(&spec)?;
        if bytes.len() as u64 > self.limits.max_single_bytes {
            return Err(ResourceError::new(
                ResourceFailure::LimitExceeded,
                "artifact exceeds byte limit",
            ));
        }
        let mime = normalize_mime(&spec.mime)?;
        if sniff_mime(bytes).is_some_and(|detected| !mime_matches(&mime, detected)) {
            return Err(ResourceError::new(
                ResourceFailure::MimeMismatch,
                "artifact content does not match its MIME",
            ));
        }
        self.ensure_mime_allowed(Some(&mime))?;
        if let Some(embedding) = &spec.embedding {
            embedding.validate()?;
        }
        self.authorizer
            .authorize(
                context,
                &ResourceTarget::Artifact,
                ResourceAccessOperation::WriteArtifact,
            )
            .await?;
        let target = ArtifactTarget::new(context, bucket)?;
        let stored = self.store.write_artifact(bytes, &spec, &target).await?;
        let mut metadata = stored.attributes;
        metadata.insert("size_bytes".to_string(), json!(stored.size_bytes));
        if let Some(bucket_ref) = stored.bucket_ref {
            metadata.insert("bucket_ref".to_string(), json!(bucket_ref));
        }
        if let Some(digest) = stored.digest {
            metadata.insert("digest".to_string(), json!(digest));
        }
        if let Some(embedding) = spec.embedding {
            metadata.insert("rows".to_string(), json!(embedding.rows));
            metadata.insert("dimensions".to_string(), json!(embedding.dimensions));
            metadata.insert("space".to_string(), json!(embedding.space));
        }
        Ok(AiArtifact {
            name: spec.name,
            resource: ResourceRef::NamedObject {
                obj_id: stored.obj_id,
            },
            mime: stored.mime,
            metadata: Some(Value::Object(metadata)),
        })
    }

    fn validate_materialized(
        &self,
        metadata: &mut ResourceMetadata,
        bytes: &[u8],
    ) -> Result<(), ResourceError> {
        if bytes.len() as u64 > self.limits.max_single_bytes {
            return Err(ResourceError::new(
                ResourceFailure::LimitExceeded,
                "resource exceeds byte limit",
            ));
        }
        if metadata
            .size_bytes
            .is_some_and(|expected| expected != bytes.len() as u64)
        {
            return Err(ResourceError::new(
                ResourceFailure::SizeMismatch,
                "resource size does not match metadata",
            ));
        }
        let detected_mime = sniff_mime(bytes);
        if let (Some(declared), Some(detected)) = (metadata.mime.as_deref(), detected_mime) {
            if !mime_matches(declared, detected) {
                return Err(ResourceError::new(
                    ResourceFailure::MimeMismatch,
                    "resource content does not match its MIME",
                ));
            }
        }
        if metadata.mime.is_none()
            || (metadata.mime.as_deref() == Some(DEFAULT_RESOURCE_MIME)
                && detected_mime.is_some_and(|mime| mime.starts_with("image/")))
        {
            metadata.mime = detected_mime.map(str::to_string);
        }
        self.ensure_mime_allowed(metadata.mime.as_deref())?;
        self.ensure_within_kind_limit(metadata.mime.as_deref(), bytes.len() as u64)?;
        validate_resource_file_name(metadata.file_name.as_deref())?;
        metadata.size_bytes = Some(bytes.len() as u64);
        metadata.digest = Some(format!("sha256:{}", sha256_hex(bytes)));
        inspect_archive(bytes, metadata, &self.limits)?;
        Ok(())
    }

    /// The selected model's own ceiling for this kind of input
    /// (`<kind>.max_input_bytes`), when it states one.
    fn ensure_within_kind_limit(&self, mime: Option<&str>, size: u64) -> Result<(), ResourceError> {
        let Some(kind) = mime.and_then(input_kind_of_mime) else {
            return Ok(());
        };
        match self.limits.max_kind_bytes.get(kind) {
            Some(limit) if size > *limit => Err(ResourceError::new(
                ResourceFailure::LimitExceeded,
                format!("{kind} resource of {size} bytes exceeds the model's {kind}.max_input_bytes of {limit}"),
            )),
            _ => Ok(()),
        }
    }

    fn ensure_mime_allowed(&self, mime: Option<&str>) -> Result<(), ResourceError> {
        let Some(mime) = mime else {
            if self.limits.allowed_mime_types.is_empty() {
                return Ok(());
            }
            return Err(ResourceError::new(
                ResourceFailure::MimeInvalid,
                "resource MIME is required by policy",
            ));
        };
        let mime = normalize_mime(mime)?;
        if self.limits.allowed_mime_types.is_empty()
            || self.limits.allowed_mime_types.iter().any(|allowed| {
                allowed == &mime
                    || allowed
                        .strip_suffix("/*")
                        .is_some_and(|prefix| mime.starts_with(&format!("{prefix}/")))
            })
        {
            Ok(())
        } else {
            Err(ResourceError::new(
                ResourceFailure::MimeNotAllowed,
                "resource MIME is not allowed",
            ))
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ResourceFailure {
    Unauthorized,
    InvalidReference,
    Unavailable,
    NamedObjectInvalid,
    Base64Invalid,
    MimeInvalid,
    MimeMismatch,
    MimeNotAllowed,
    CountExceeded,
    LimitExceeded,
    SizeMismatch,
    ArchiveUnsupported,
    ArchiveEncrypted,
    ArchivePathTraversal,
    ArchiveDepthExceeded,
    ArchiveFileCountExceeded,
    ArchiveExpansionExceeded,
    ArtifactInvalid,
    PhaseViolation,
}

impl ResourceError {
    pub fn new(failure: ResourceFailure, message: impl Into<String>) -> Self {
        Self {
            failure,
            message: message.into(),
        }
    }

    pub fn to_aicc_error(&self) -> AiccError {
        AiccError {
            code: AiccErrorCode::ResourceInvalid,
            message: self.message.clone(),
            provider_code: None,
            retriable: false,
            details: Some(json!({"failure": self.failure})),
        }
    }
}

impl fmt::Debug for ResourceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ResourceError")
            .field("failure", &self.failure)
            .field("message", &self.message)
            .finish()
    }
}

fn stored_file_from_object(obj_id: ObjId, file: FileObject) -> Result<StoredFile, ResourceError> {
    let mut attributes: Map<String, Value> = file.meta.into_iter().collect();
    let mime = take_string(&mut attributes, &["mime"])
        .map(|mime| normalize_mime(&mime))
        .transpose()?;
    let file_name = take_string(&mut attributes, &["file_name", "filename"])
        .or_else(|| (!file.content_obj.name.is_empty()).then_some(file.content_obj.name));
    let digest = take_string(&mut attributes, &["digest"])
        .or_else(|| (!file.content.is_empty()).then_some(file.content));
    Ok(StoredFile {
        obj_id,
        file_name,
        mime,
        size_bytes: file.size,
        digest,
        attributes,
        bucket_ref: None,
    })
}

fn take_string(attributes: &mut Map<String, Value>, names: &[&str]) -> Option<String> {
    for name in names {
        if let Some(Value::String(value)) = attributes.remove(*name) {
            return Some(value);
        }
    }
    None
}

fn validate_url(url: &reqwest::Url) -> Result<(), ResourceError> {
    if url.scheme() != "https" || url.host_str().is_none() || !url.username().is_empty() {
        return Err(ResourceError::new(
            ResourceFailure::InvalidReference,
            "resource URL must be an HTTPS URL without credentials",
        ));
    }
    if url.password().is_some() || url.fragment().is_some() {
        return Err(ResourceError::new(
            ResourceFailure::InvalidReference,
            "resource URL contains forbidden components",
        ));
    }
    if let Some(host) = url.host_str() {
        if host.eq_ignore_ascii_case("localhost") || host.ends_with(".localhost") {
            return Err(ResourceError::new(
                ResourceFailure::InvalidReference,
                "local resource URLs are forbidden",
            ));
        }
        if let Ok(ip) = host.parse::<IpAddr>() {
            if !ip_is_public(ip) {
                return Err(ResourceError::new(
                    ResourceFailure::InvalidReference,
                    "non-public resource URL is forbidden",
                ));
            }
        }
    }
    Ok(())
}

fn ip_is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_broadcast()
                || ip.is_documentation()
                || ip.is_unspecified()
                || ip.is_multicast())
        }
        IpAddr::V6(ip) => {
            !(ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                || ip.is_unique_local()
                || ip.is_unicast_link_local())
        }
    }
}

fn normalize_mime(value: &str) -> Result<String, ResourceError> {
    let value = value
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let Some((kind, subtype)) = value.split_once('/') else {
        return Err(ResourceError::new(
            ResourceFailure::MimeInvalid,
            "resource MIME is invalid",
        ));
    };
    if kind.is_empty()
        || subtype.is_empty()
        || !kind.bytes().all(mime_token_byte)
        || !subtype.bytes().all(mime_token_byte)
    {
        return Err(ResourceError::new(
            ResourceFailure::MimeInvalid,
            "resource MIME is invalid",
        ));
    }
    Ok(value)
}

fn mime_token_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'!' | b'#' | b'$' | b'&' | b'^' | b'_' | b'.' | b'+' | b'-'
        )
}

fn sniff_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(b"%PDF-") {
        Some("application/pdf")
    } else if bytes.starts_with(b"PK\x03\x04")
        || bytes.starts_with(b"PK\x05\x06")
        || bytes.starts_with(b"PK\x07\x08")
    {
        Some("application/zip")
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WAVE" {
        Some("audio/wav")
    } else if bytes.starts_with(b"fLaC") {
        Some("audio/flac")
    } else if bytes.starts_with(b"OggS") {
        Some("audio/ogg")
    } else if bytes.starts_with(b"ID3")
        || (bytes.len() >= 2 && bytes[0] == 0xff && bytes[1] & 0xe0 == 0xe0)
    {
        Some("audio/mpeg")
    } else if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        Some("video/mp4")
    } else if bytes.starts_with(b"\x1a\x45\xdf\xa3") {
        Some("video/webm")
    } else {
        None
    }
}

fn mime_matches(declared: &str, detected: &str) -> bool {
    declared == detected
        || declared == "application/octet-stream"
        || matches!(
            (declared, detected),
            ("application/x-zip-compressed", "application/zip") | ("image/jpg", "image/jpeg")
        )
        || same_container(declared, detected)
}

/// `sniff_mime` reads the container of an ISO media, Matroska or Ogg file,
/// not what it holds: a voice recording (`audio/mp4`, `audio/webm`), a
/// QuickTime movie or a HEIF picture sniffs as `video/mp4` / `video/webm`,
/// an Ogg video as `audio/ogg`. The declared type says more and is kept.
fn same_container(declared: &str, detected: &str) -> bool {
    match detected {
        "video/mp4" => matches!(
            declared,
            "audio/mp4"
                | "audio/x-m4a"
                | "audio/m4a"
                | "audio/aac"
                | "video/quicktime"
                | "image/heic"
                | "image/heif"
                | "image/avif"
        ),
        "video/webm" => matches!(
            declared,
            "audio/webm" | "video/x-matroska" | "audio/x-matroska"
        ),
        "audio/ogg" => matches!(declared, "video/ogg" | "audio/opus"),
        _ => false,
    }
}

fn validate_resource_file_name(file_name: Option<&str>) -> Result<(), ResourceError> {
    if file_name.is_some_and(|name| {
        name.trim().is_empty()
            || name.len() > 255
            || name == "."
            || name == ".."
            || name
                .chars()
                .any(|character| character.is_control() || matches!(character, '/' | '\\'))
    }) {
        return Err(ResourceError::new(
            ResourceFailure::InvalidReference,
            "resource file name is invalid",
        ));
    }
    Ok(())
}

fn update_key_part(hasher: &mut Sha256, value: Option<&str>) {
    match value {
        Some(value) => {
            hasher.update([1]);
            hasher.update((value.len() as u64).to_be_bytes());
            hasher.update(value.as_bytes());
        }
        None => hasher.update([0]),
    }
}

fn decoded_base64_size(value: &str) -> Result<u64, ResourceError> {
    if value.is_empty() {
        return Ok(0);
    }
    if value.bytes().any(|byte| byte.is_ascii_whitespace()) || value.len() % 4 != 0 {
        return Err(ResourceError::new(
            ResourceFailure::Base64Invalid,
            "inline resource is not canonical base64",
        ));
    }
    let padding = value.bytes().rev().take_while(|byte| *byte == b'=').count();
    if padding > 2 || value[..value.len().saturating_sub(padding)].contains('=') {
        return Err(ResourceError::new(
            ResourceFailure::Base64Invalid,
            "inline resource is not canonical base64",
        ));
    }
    let groups = u64::try_from(value.len() / 4).map_err(|_| {
        ResourceError::new(
            ResourceFailure::LimitExceeded,
            "inline resource is too large",
        )
    })?;
    groups
        .checked_mul(3)
        .and_then(|size| size.checked_sub(padding as u64))
        .ok_or_else(|| ResourceError::new(ResourceFailure::Base64Invalid, "invalid base64 size"))
}

fn inspect_archive(
    bytes: &[u8],
    metadata: &ResourceMetadata,
    limits: &ResourceLimits,
) -> Result<(), ResourceError> {
    let mime = metadata.mime.as_deref();
    let is_zip = bytes.starts_with(b"PK\x03\x04")
        || mime.is_some_and(|mime| ZIP_MIME_TYPES.contains(&mime))
        || metadata
            .file_name
            .as_deref()
            .is_some_and(|name| name.to_ascii_lowercase().ends_with(".zip"));
    if !is_zip {
        if mime.is_some_and(|mime| REJECTED_ARCHIVE_MIME_TYPES.contains(&mime)) {
            return Err(ResourceError::new(
                ResourceFailure::ArchiveUnsupported,
                "archive format is not supported for safe inspection",
            ));
        }
        return Ok(());
    }
    let mut counters = ArchiveCounters::default();
    inspect_zip(bytes, 1, &mut counters, limits)
}

#[derive(Default)]
struct ArchiveCounters {
    files: usize,
    expanded_bytes: u64,
    compressed_bytes: u64,
}

fn inspect_zip(
    bytes: &[u8],
    depth: usize,
    counters: &mut ArchiveCounters,
    limits: &ResourceLimits,
) -> Result<(), ResourceError> {
    if depth > limits.max_archive_depth {
        return Err(ResourceError::new(
            ResourceFailure::ArchiveDepthExceeded,
            "archive nesting depth exceeds limit",
        ));
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| {
        ResourceError::new(ResourceFailure::ArchiveUnsupported, "invalid ZIP archive")
    })?;
    for index in 0..archive.len() {
        {
            let raw = archive.by_index_raw(index).map_err(|_| {
                ResourceError::new(ResourceFailure::ArchiveUnsupported, "invalid ZIP entry")
            })?;
            if raw.encrypted() {
                return Err(ResourceError::new(
                    ResourceFailure::ArchiveEncrypted,
                    "encrypted archives are forbidden",
                ));
            }
        }
        let mut file = archive.by_index(index).map_err(|_| {
            ResourceError::new(ResourceFailure::ArchiveUnsupported, "invalid ZIP entry")
        })?;
        let enclosed = file.enclosed_name().ok_or_else(|| {
            ResourceError::new(
                ResourceFailure::ArchivePathTraversal,
                "archive entry escapes its root",
            )
        })?;
        if enclosed.is_absolute()
            || enclosed.components().any(|component| {
                matches!(
                    component,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return Err(ResourceError::new(
                ResourceFailure::ArchivePathTraversal,
                "archive entry escapes its root",
            ));
        }
        if file
            .unix_mode()
            .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            return Err(ResourceError::new(
                ResourceFailure::ArchivePathTraversal,
                "archive links are forbidden",
            ));
        }
        if file.is_dir() {
            continue;
        }
        counters.files += 1;
        if counters.files > limits.max_archive_files {
            return Err(ResourceError::new(
                ResourceFailure::ArchiveFileCountExceeded,
                "archive file count exceeds limit",
            ));
        }
        let expanded = file.size();
        let compressed = file.compressed_size();
        if expanded
            > compressed
                .max(1)
                .saturating_mul(limits.max_archive_expansion_ratio)
        {
            return Err(ResourceError::new(
                ResourceFailure::ArchiveExpansionExceeded,
                "archive entry expansion ratio exceeds limit",
            ));
        }
        counters.expanded_bytes =
            counters
                .expanded_bytes
                .checked_add(expanded)
                .ok_or_else(|| {
                    ResourceError::new(
                        ResourceFailure::ArchiveExpansionExceeded,
                        "archive expanded size overflow",
                    )
                })?;
        counters.compressed_bytes = counters
            .compressed_bytes
            .checked_add(compressed)
            .ok_or_else(|| {
                ResourceError::new(
                    ResourceFailure::ArchiveExpansionExceeded,
                    "archive compressed size overflow",
                )
            })?;
        if counters.expanded_bytes > limits.max_archive_expanded_bytes
            || counters.expanded_bytes
                > counters
                    .compressed_bytes
                    .max(1)
                    .saturating_mul(limits.max_archive_expansion_ratio)
        {
            return Err(ResourceError::new(
                ResourceFailure::ArchiveExpansionExceeded,
                "archive expansion exceeds limit",
            ));
        }
        if enclosed
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
        {
            if depth == limits.max_archive_depth {
                return Err(ResourceError::new(
                    ResourceFailure::ArchiveDepthExceeded,
                    "archive nesting depth exceeds limit",
                ));
            }
            if expanded > limits.max_archive_expanded_bytes {
                return Err(ResourceError::new(
                    ResourceFailure::ArchiveExpansionExceeded,
                    "nested archive exceeds expanded byte limit",
                ));
            }
            let capacity = usize::try_from(expanded).map_err(|_| {
                ResourceError::new(
                    ResourceFailure::ArchiveExpansionExceeded,
                    "nested archive is too large",
                )
            })?;
            let mut nested = Vec::with_capacity(capacity);
            file.read_to_end(&mut nested).map_err(|_| {
                ResourceError::new(
                    ResourceFailure::ArchiveUnsupported,
                    "nested archive cannot be read",
                )
            })?;
            inspect_zip(&nested, depth + 1, counters, limits)?;
        }
    }
    Ok(())
}

fn inline_resource_name(key: &ResourceKey, mime: &str) -> String {
    let extension = mime
        .split_once('/')
        .map(|(_, subtype)| subtype.split(';').next().unwrap_or_default())
        .map(|subtype| subtype.trim().replace(['+', '.'], "-"))
        .filter(|subtype| {
            !subtype.is_empty()
                && subtype.len() <= 16
                && subtype
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        });
    let digest = key.as_str().rsplit(':').next().unwrap_or("resource");
    match extension {
        Some(extension) => format!("resource-{digest}.{extension}"),
        None => format!("resource-{digest}.bin"),
    }
}

fn validate_artifact_spec(spec: &ArtifactSpec) -> Result<(), ResourceError> {
    if spec.name.trim().is_empty()
        || spec.name.len() > 255
        || spec.name.contains(['/', '\\', '\0', '\r', '\n'])
        || spec.name == "."
        || spec.name == ".."
    {
        return Err(ResourceError::new(
            ResourceFailure::ArtifactInvalid,
            "artifact name is invalid",
        ));
    }
    if spec
        .attributes
        .keys()
        .any(|key| key.trim().is_empty() || RESERVED_ARTIFACT_META_KEYS.contains(&key.as_str()))
    {
        return Err(ResourceError::new(
            ResourceFailure::ArtifactInvalid,
            "artifact attributes contain a reserved metadata key",
        ));
    }
    normalize_mime(&spec.mime)?;
    Ok(())
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex_digest(Sha256::digest(bytes))
}

fn hex_digest(bytes: impl IntoIterator<Item = u8>) -> String {
    let bytes = bytes.into_iter();
    let mut encoded = String::with_capacity(bytes.size_hint().0 * 2);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(&mut encoded, "{byte:02x}");
    }
    encoded
}

fn store_error(error: ndn_lib::NdnError) -> ResourceError {
    let failure = match error {
        ndn_lib::NdnError::PermissionDenied(_) => ResourceFailure::Unauthorized,
        ndn_lib::NdnError::NotFound(_) => ResourceFailure::Unavailable,
        ndn_lib::NdnError::InvalidId(_)
        | ndn_lib::NdnError::InvalidObjType(_)
        | ndn_lib::NdnError::DecodeError(_)
        | ndn_lib::NdnError::VerifyError(_) => ResourceFailure::NamedObjectInvalid,
        _ => ResourceFailure::Unavailable,
    };
    ResourceError::new(failure, "named resource operation failed")
}

#[cfg(test)]
mod bucket_tests;

#[cfg(test)]
mod tests;
