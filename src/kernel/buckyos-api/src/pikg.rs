//! pikg（Personal AI Package）读取、索引、校验与打包。
//!
//! 真相源：design/App 安装协议.md §4 与 §14.0 D1/D2。本模块只负责包格式与
//! 内容一致性（Document Syntax Validity / Package Integrity），不做 DID
//! 信任判断，不自动写 RepoService/NamedStore，不掺部署逻辑：
//! - 包内 App Document 永远是 candidate，Reader 不赋予任何发布状态；
//! - `load` 与 `import` 分离：读取只在事务内使用，落 NamedStore 由
//!   Prepare 的 materialize 策略显式决定；
//! - Reader 打开的是不可变来源：named store 中的 FileObject（staging 与
//!   已安装模板，`open_named`），或服务自己生成/随系统分发的本地文件，
//!   防止校验后被替换（TOCTOU）。
//!
//! Packer（`PikgBuilder`）与 Verifier（`PikgReader`）共用同一套常量与
//! 命名规则，发布侧写完必须用同一个 Reader 自校验，禁止两套规则漂移。

mod dir_form;

pub use dir_form::{PikgDirContent, PikgDirFile};

use crate::{AppDoc, AppType, OBJ_TYPE_APP_DOC};
use named_store::NamedDataMgr;
use ndn_lib::{
    build_named_object_by_json, load_named_obj_and_verify, ChunkId, ChunkReader, ChunkType,
    FileObject, ObjId,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

// ---------------------------------------------------------------------------
// 常量（v0.5 D1 冻结）
// ---------------------------------------------------------------------------

pub const PIKG_PACKAGE_META_SCHEMA: &str = "buckyos.pikg.package-meta.v1";

pub const APPDOC_JWT_ENTRY: &str = "APPDOC.jwt";
pub const APPDOC_JSON_ENTRY: &str = "APPDOC.json";
pub const PACKAGE_META_ENTRY: &str = "PACKAGE_META.json";
pub const OBJECTS_PREFIX: &str = "objects/";
pub const CHUNKS_PREFIX: &str = "chunks/";

/// `content_index.format` of a sub package carried as one `.tar.gz` entry.
pub const PIKG_CONTENT_FORMAT_TAR_GZ: &str = "tar.gz";
/// `content_index.format` of a sub package carried as a DirObject closure (`objects/`, `chunks/`); only `aiws`.
pub const PIKG_CONTENT_FORMAT_DIR: &str = "dir";

pub const PIKG_MAX_ENTRIES: usize = 4096;
/// The entry limit of a package with at least one `dir` sub package.
pub const PIKG_MAX_ENTRIES_DIR: usize = 100_000;
pub const PIKG_MAX_APPDOC_BYTES: u64 = 1024 * 1024; // 1 MiB
pub const PIKG_MAX_METADATA_ENTRY_BYTES: u64 = 8 * 1024 * 1024; // 8 MiB
pub const PIKG_MAX_METADATA_TOTAL_BYTES: u64 = 64 * 1024 * 1024; // 64 MiB

const ZIP_LOCAL_MAGIC: [u8; 4] = [0x50, 0x4B, 0x03, 0x04];
const HASH_BUF_SIZE: usize = 256 * 1024;
const LEGACY_APPDOC_WT_ENTRY: &str = "APPDOC.wt";

// ---------------------------------------------------------------------------
// 错误
// ---------------------------------------------------------------------------

/// pikg 层错误。`InvalidPackage` 对应协议错误码 `INVALID_PACKAGE`；
/// Installer 负责把它映射进结构化 `InstallError`。
#[derive(Debug, thiserror::Error)]
pub enum PikgError {
    #[error("invalid package: {0}")]
    InvalidPackage(String),
    #[error("pikg io error: {0}")]
    Io(String),
    #[error("content missing in pikg: {0}")]
    ContentMissing(String),
}

pub type PikgResult<T> = std::result::Result<T, PikgError>;

fn invalid(msg: impl Into<String>) -> PikgError {
    PikgError::InvalidPackage(msg.into())
}

fn io_err(context: &str, err: impl std::fmt::Display) -> PikgError {
    PikgError::Io(format!("{context}: {err}"))
}

// ---------------------------------------------------------------------------
// APPDOC.jwt
// ---------------------------------------------------------------------------

const JWS_ALG_EDDSA: &str = "EdDSA";

/// Object id and canonical text of a named object; a chunk list's id carries its total size.
fn canonical_object(obj_type: &str, value: &Value) -> PikgResult<(ObjId, String)> {
    if obj_type == ndn_lib::OBJ_TYPE_CHUNK_LIST {
        let list = ndn_lib::ChunkList::from_json_value(value.clone())
            .map_err(|err| invalid(format!("chunk list object is invalid: {err}")))?;
        return Ok(list.gen_obj_id());
    }
    ndn_lib::try_build_named_object_by_json(obj_type, value)
        .map_err(|err| invalid(format!("`{obj_type}` object is not canonicalizable: {err}")))
}

fn signature_err(msg: impl std::fmt::Display) -> PikgError {
    invalid(format!("APPDOC.jwt signature: {msg}"))
}

fn base64url_decode(text: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(text)
        .ok()
}

fn base64url_encode(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// Signs an AppDoc as the `APPDOC.jwt` entry: header `{"alg":"EdDSA","jwk":{…},"kid":"<signer DID>"}` and payload,
/// both canonical JSON (JCS), so one key and one AppDoc always give the same bytes.
pub fn sign_app_doc_jwt(
    app_doc_value: &Value,
    signer_did: &str,
    private_key_pem: &str,
) -> PikgResult<String> {
    use ed25519_dalek::pkcs8::DecodePrivateKey;
    use ed25519_dalek::Signer;
    if !name_lib::is_did(signer_did) {
        return Err(invalid(format!("signer `{signer_did}` is not a DID")));
    }
    if !app_doc_value.is_object() {
        return Err(invalid("app document must be a JSON object"));
    }
    let key = ed25519_dalek::SigningKey::from_pkcs8_pem(private_key_pem)
        .map_err(|err| invalid(format!("signing key is not an Ed25519 PKCS#8 PEM: {err}")))?;
    let x = base64url_encode(key.verifying_key().as_bytes());
    let kid = serde_json::to_string(signer_did)
        .map_err(|err| invalid(format!("encode signer DID: {err}")))?;
    let header = format!(
        r#"{{"alg":"{JWS_ALG_EDDSA}","jwk":{{"crv":"Ed25519","kty":"OKP","x":"{x}"}},"kid":{kid}}}"#
    );
    let (_, payload) = ndn_lib::try_build_named_object_by_json(OBJ_TYPE_APP_DOC, app_doc_value)
        .map_err(|err| invalid(format!("app document is not canonicalizable: {err}")))?;
    let signing_input = format!(
        "{}.{}",
        base64url_encode(header.as_bytes()),
        base64url_encode(payload.as_bytes())
    );
    let signature = key.sign(signing_input.as_bytes());
    Ok(format!(
        "{signing_input}.{}",
        base64url_encode(&signature.to_bytes())
    ))
}

/// Verifies an `APPDOC.jwt` against the key it carries: `alg` EdDSA, `kid` a DID, `jwk` an Ed25519 OKP key, signature
/// valid. Returns the claims (the AppDoc) and the verified signer. Who the signer is to this Zone is not decided here.
pub fn verify_app_doc_jwt(jwt: &str) -> PikgResult<(Value, crate::pikg_trust::PikgSignature)> {
    let parts: Vec<&str> = jwt.split('.').collect();
    if parts.len() != 3 {
        return Err(signature_err("not a compact JWS"));
    }
    let header: Value = base64url_decode(parts[0])
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .ok_or_else(|| signature_err("header is not base64url JSON"))?;
    if header.get("alg").and_then(Value::as_str) != Some(JWS_ALG_EDDSA) {
        return Err(signature_err("alg must be EdDSA"));
    }
    if header.get("crit").is_some() {
        return Err(signature_err("crit header parameters are not supported"));
    }
    let signer_did = header
        .get("kid")
        .and_then(Value::as_str)
        .filter(|kid| name_lib::is_did(kid))
        .ok_or_else(|| signature_err("kid must be the signer DID"))?
        .to_string();
    let jwk = header
        .get("jwk")
        .ok_or_else(|| signature_err("jwk is missing"))?;
    if jwk.get("kty").and_then(Value::as_str) != Some("OKP")
        || jwk.get("crv").and_then(Value::as_str) != Some("Ed25519")
    {
        return Err(signature_err("jwk must be an Ed25519 OKP key"));
    }
    let public_key = jwk
        .get("x")
        .and_then(Value::as_str)
        .ok_or_else(|| signature_err("jwk has no x"))?
        .to_string();
    let key_bytes: [u8; 32] = base64url_decode(&public_key)
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| signature_err("jwk x is not a 32-byte base64url key"))?;
    let verifying_key = ed25519_dalek::VerifyingKey::from_bytes(&key_bytes)
        .map_err(|err| signature_err(format!("jwk x is not an Ed25519 key: {err}")))?;
    let signature_bytes: [u8; 64] = base64url_decode(parts[2])
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| signature_err("signature is not a 64-byte base64url value"))?;
    let signature = ed25519_dalek::Signature::from_bytes(&signature_bytes);
    let signing_input = format!("{}.{}", parts[0], parts[1]);
    verifying_key
        .verify_strict(signing_input.as_bytes(), &signature)
        .map_err(|_| signature_err("signature does not verify"))?;
    let claims: Value = base64url_decode(parts[1])
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .ok_or_else(|| signature_err("payload is not base64url JSON"))?;
    if !claims.is_object() {
        return Err(signature_err("payload is not a JSON object"));
    }
    Ok((
        claims,
        crate::pikg_trust::PikgSignature {
            signer_did,
            public_key,
        },
    ))
}

// ---------------------------------------------------------------------------
// PACKAGE_META.json 结构
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PikgContentIndexEntry {
    pub sub_pkg_name: String,
    pub path: String,
    pub format: String,
    pub size: u64,
    /// `sha256:<hex>`，针对 entry 解压后的最终字节（即 `.tar.gz` 文件本身）。
    pub digest: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PikgPackageMetaFile {
    #[serde(rename = "@schema")]
    pub schema: String,
    /// 必须等于包内 App Document 的 Object ID（`appdoc:<hex>`）。
    pub app_doc_id: String,
    /// key = Package Meta Object ID；value 按规范化规则重算必须得到同一 key。
    #[serde(default)]
    pub package_objects: BTreeMap<String, Value>,
    /// key = 内容 digest（`sha256:<hex>`），只允许指向包内真实 entry。
    #[serde(default)]
    pub content_index: BTreeMap<String, PikgContentIndexEntry>,
}

// ---------------------------------------------------------------------------
// 检查结果视图
// ---------------------------------------------------------------------------

/// 打开并通过结构校验后的 pikg 视图。
/// 注意：`app_doc` 只是 candidate body；发布状态与 owner 信任由 Resolve 决定。
#[derive(Debug, Clone)]
pub struct PikgInspection {
    /// 整个 `.pikg` 文件字节的 sha256 hex。
    pub pikg_digest: String,
    pub app_doc: AppDoc,
    pub app_doc_object_id: ObjId,
    /// 验签通过的 `APPDOC.jwt` 的签名人；没有 `APPDOC.jwt` 时为 None（验不过的包打不开）。
    pub signature: Option<crate::pikg_trust::PikgSignature>,
    /// The verified `APPDOC.jwt` itself, for landing sides that keep the signed document.
    pub signed_app_doc_jwt: Option<String>,
    pub package_meta: PikgPackageMetaFile,
}

impl PikgInspection {
    pub fn content_entry(&self, content_id: &str) -> Option<&PikgContentIndexEntry> {
        self.package_meta.content_index.get(content_id).or_else(|| {
            self.package_meta.content_index.values().find(|entry| {
                let Some(desc) = self.app_doc.pkg_list.get(&entry.sub_pkg_name) else {
                    return false;
                };
                let Some(pkg_objid) = desc.pkg_objid.as_ref() else {
                    return false;
                };
                self.package_meta
                    .package_objects
                    .get(&pkg_objid.to_string())
                    .and_then(|value| value.get("content"))
                    .and_then(Value::as_str)
                    == Some(content_id)
            })
        })
    }

    /// 当前 pikg 内实际携带的内容 digest 集合。
    #[cfg(test)]
    pub fn bundled_content_digests(&self) -> impl Iterator<Item = &str> {
        self.package_meta.content_index.keys().map(|s| s.as_str())
    }
}

// ---------------------------------------------------------------------------
// entry 名与结构校验
// ---------------------------------------------------------------------------

fn validate_entry_name(raw: &[u8]) -> PikgResult<String> {
    let name = std::str::from_utf8(raw)
        .map_err(|_| invalid("entry name is not valid utf-8"))?
        .to_string();
    if name.is_empty() {
        return Err(invalid("entry name is empty"));
    }
    if name.contains('\0') {
        return Err(invalid(format!("entry name contains NUL: {name:?}")));
    }
    if name.contains('\\') {
        return Err(invalid(format!(
            "entry name must use `/` separators only: {name:?}"
        )));
    }
    if name.starts_with('/') {
        return Err(invalid(format!("entry name is absolute: {name:?}")));
    }
    let bytes = name.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return Err(invalid(format!(
            "entry name looks like a drive path: {name:?}"
        )));
    }
    let is_dir = name.ends_with('/');
    let segments: Vec<&str> = name.split('/').collect();
    for (index, segment) in segments.iter().enumerate() {
        if *segment == ".." || *segment == "." {
            return Err(invalid(format!(
                "entry name contains traversal segment: {name:?}"
            )));
        }
        let is_trailing_dir_marker = is_dir && index == segments.len() - 1;
        if segment.is_empty() && !is_trailing_dir_marker {
            return Err(invalid(format!(
                "entry name contains empty segment: {name:?}"
            )));
        }
    }
    Ok(name)
}

pub fn validate_sub_pkg_name(name: &str) -> PikgResult<()> {
    if name.is_empty() {
        return Err(invalid("sub_pkg_name is empty"));
    }
    if name == ".." || name == "." {
        return Err(invalid(format!(
            "sub_pkg_name is a traversal name: {name:?}"
        )));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
    {
        return Err(invalid(format!(
            "sub_pkg_name must match [A-Za-z0-9._-]+: {name:?}"
        )));
    }
    Ok(())
}

pub fn preferred_archive_name(sub_pkg_name: &str) -> String {
    format!("{sub_pkg_name}.tar.gz")
}

fn parse_sha256_digest(digest: &str) -> PikgResult<String> {
    let hex = digest
        .strip_prefix("sha256:")
        .ok_or_else(|| invalid(format!("digest must be `sha256:<hex>`: {digest:?}")))?;
    if hex.len() != 64 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(invalid(format!("digest hex is invalid: {digest:?}")));
    }
    Ok(hex.to_ascii_lowercase())
}

/// The `PackageMeta.content` of a payload: the chunk id of the whole file. The named store keeps a payload above the
/// chunk size as a chunk list, but a package's identity is one digest.
pub fn payload_chunk_id(path: &Path, size: u64) -> PikgResult<String> {
    let digest = sha256_file_hex(path)?;
    let bytes = (0..digest.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&digest[i..i + 2], 16))
        .collect::<Result<Vec<u8>, _>>()
        .map_err(|err| invalid(format!("sha256 of a payload is not hex: {err}")))?;
    Ok(ChunkId::from_mix_hash_result(size, &bytes, ChunkType::Mix256).to_string())
}

/// 校验 PackageMeta.content（chunk id）与实测 (size, sha256) 一致。
/// 支持 sha256 与 mix256（varint(len) || sha256）两种 chunk 类型；
/// 其它类型显式判为不支持（而不是静默跳过）。
fn chunk_id_matches_content(
    chunk_id_str: &str,
    size: u64,
    sha256_bytes: &[u8],
) -> PikgResult<bool> {
    let chunk_id = ChunkId::new(chunk_id_str)
        .map_err(|err| invalid(format!("package meta content is not a chunk id: {err}")))?;
    match chunk_id.chunk_type {
        ChunkType::Sha256 => Ok(chunk_id.hash_result == sha256_bytes),
        ChunkType::Mix256 => {
            let expected = ChunkId::from_mix_hash_result(size, sha256_bytes, ChunkType::Mix256);
            Ok(chunk_id.hash_result == expected.hash_result)
        }
        other => Err(invalid(format!(
            "unsupported chunk type `{}` for pikg content cross-check",
            other.to_string()
        ))),
    }
}

fn is_metadata_entry(name: &str) -> bool {
    name == APPDOC_JWT_ENTRY
        || name == APPDOC_JSON_ENTRY
        || name == PACKAGE_META_ENTRY
        || (name.starts_with(OBJECTS_PREFIX) && name.ends_with(".json"))
}

fn metadata_entry_limit(name: &str) -> u64 {
    if name == APPDOC_JWT_ENTRY || name == APPDOC_JSON_ENTRY {
        PIKG_MAX_APPDOC_BYTES
    } else {
        PIKG_MAX_METADATA_ENTRY_BYTES
    }
}

// ---------------------------------------------------------------------------
// PikgReader
// ---------------------------------------------------------------------------

/// 只读 pikg 访问器。构造即完成结构校验（Inspect 级）；
/// payload hash 校验是显式操作（Verify 级），不在打开时全量执行。
pub struct PikgReader {
    source: PikgSource,
    inspection: PikgInspection,
    entry_index: HashMap<String, usize>,
    dir: Arc<dir_form::DirIndex>,
}

/// pikg 字节所在：本地文件，或 named store 中的 FileObject。
#[derive(Clone)]
enum PikgSource {
    File(PathBuf),
    Named(NamedPikg),
}

#[derive(Clone)]
struct NamedPikg {
    store: NamedDataMgr,
    content: ObjId,
    size: u64,
    runtime: tokio::runtime::Handle,
}

impl NamedPikg {
    async fn open(store: NamedDataMgr, obj_id: &ObjId) -> PikgResult<Self> {
        if !obj_id.is_file_object() {
            return Err(invalid(format!(
                "pikg source `{obj_id}` is not a FileObject"
            )));
        }
        let body = store
            .get_object(obj_id)
            .await
            .map_err(|err| io_err("read pikg FileObject", err))?;
        let file: FileObject = load_named_obj_and_verify(obj_id, &body)
            .map_err(|err| invalid(format!("pikg FileObject `{obj_id}` is invalid: {err}")))?;
        let content = ObjId::new(&file.content)
            .map_err(|err| invalid(format!("pikg FileObject content is invalid: {err}")))?;
        Ok(Self {
            store,
            content,
            size: file.size,
            runtime: tokio::runtime::Handle::current(),
        })
    }
}

trait ReadSeek: Read + Seek + Send {}
impl<T: Read + Seek + Send> ReadSeek for T {}

impl PikgSource {
    /// 阻塞线程内调用：named store 经 runtime handle 读取。
    fn open(&self) -> PikgResult<Box<dyn ReadSeek>> {
        match self {
            Self::File(path) => Ok(Box::new(
                std::fs::File::open(path).map_err(|err| io_err("open pikg file", err))?,
            )),
            Self::Named(named) => Ok(Box::new(NamedPikgReader {
                named: named.clone(),
                pos: 0,
                reader: None,
                reader_pos: 0,
                block: Vec::new(),
                block_start: 0,
            })),
        }
    }
}

const NAMED_BLOCK_SIZE: usize = 256 * 1024;
const NAMED_SKIP_LIMIT: u64 = 4 * 1024 * 1024;

/// 同步 `Read + Seek` 视图。读按块缓存；向前不远的 seek 复用已打开的 chunk reader（读掉中间的字节），
/// 否则从新偏移重开，所以逐个 entry 读本地头不会每次都重开。
struct NamedPikgReader {
    named: NamedPikg,
    pos: u64,
    reader: Option<ChunkReader>,
    reader_pos: u64,
    block: Vec<u8>,
    block_start: u64,
}

impl NamedPikgReader {
    fn fill(&mut self) -> std::io::Result<()> {
        let named = &self.named;
        let reusable = self.reader.is_some()
            && self.reader_pos <= self.pos
            && self.pos - self.reader_pos <= NAMED_SKIP_LIMIT;
        if !reusable {
            let offset = self.pos;
            let (reader, _) = named
                .runtime
                .block_on(async {
                    if named.content.is_chunk_list() {
                        named
                            .store
                            .open_chunklist_reader(&named.content, offset)
                            .await
                    } else {
                        named
                            .store
                            .open_chunk_reader(&ChunkId::from_obj_id(&named.content), offset)
                            .await
                    }
                })
                .map_err(std::io::Error::other)?;
            self.reader = Some(reader);
            self.reader_pos = offset;
        }
        let reader = self.reader.as_mut().expect("reader opened above");
        let want = (named.size - self.pos).min(NAMED_BLOCK_SIZE as u64) as usize;
        let mut block = std::mem::take(&mut self.block);
        block.resize(NAMED_BLOCK_SIZE, 0);
        while self.reader_pos < self.pos {
            let skip = (self.pos - self.reader_pos).min(NAMED_BLOCK_SIZE as u64) as usize;
            let read = named
                .runtime
                .block_on(tokio::io::AsyncReadExt::read(reader, &mut block[..skip]))?;
            if read == 0 {
                block.clear();
                self.block = block;
                return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof));
            }
            self.reader_pos += read as u64;
        }
        let read = named
            .runtime
            .block_on(tokio::io::AsyncReadExt::read(reader, &mut block[..want]))?;
        block.truncate(read);
        self.reader_pos += read as u64;
        self.block = block;
        self.block_start = self.pos;
        Ok(())
    }
}

impl Read for NamedPikgReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() || self.pos >= self.named.size {
            return Ok(0);
        }
        let in_block = self.pos >= self.block_start
            && self.pos < self.block_start + self.block.len() as u64;
        if !in_block {
            self.fill()?;
            if self.block.is_empty() {
                return Ok(0);
            }
        }
        let offset = (self.pos - self.block_start) as usize;
        let read = buf.len().min(self.block.len() - offset);
        buf[..read].copy_from_slice(&self.block[offset..offset + read]);
        self.pos += read as u64;
        Ok(read)
    }
}

impl Seek for NamedPikgReader {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        let next = match pos {
            SeekFrom::Start(offset) => Some(offset),
            SeekFrom::End(delta) => self.named.size.checked_add_signed(delta),
            SeekFrom::Current(delta) => self.pos.checked_add_signed(delta),
        }
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "seek before the pikg start",
            )
        })?;
        self.pos = next;
        Ok(next)
    }
}

impl PikgReader {
    /// 打开本地 immutable 文件（随系统分发的模板、服务刚生成的包）并完成结构校验。
    /// `expected_digest` 提供时校验整个文件字节的 sha256。
    pub async fn open(path: &Path, expected_digest: Option<&str>) -> PikgResult<Self> {
        Self::open_source(PikgSource::File(path.to_path_buf()), expected_digest).await
    }

    /// 打开 named store 中的 pikg FileObject（不落本地文件）。
    pub async fn open_named(
        store: NamedDataMgr,
        obj_id: &ObjId,
        expected_digest: Option<&str>,
    ) -> PikgResult<Self> {
        let source = PikgSource::Named(NamedPikg::open(store, obj_id).await?);
        Self::open_source(source, expected_digest).await
    }

    async fn open_source(source: PikgSource, expected_digest: Option<&str>) -> PikgResult<Self> {
        let expected = expected_digest.map(|value| value.to_string());
        tokio::task::spawn_blocking(move || Self::open_blocking(source, expected.as_deref()))
            .await
            .map_err(|err| io_err("join pikg open", err))?
    }

    pub fn inspection(&self) -> &PikgInspection {
        &self.inspection
    }

    pub fn pikg_digest(&self) -> &str {
        &self.inspection.pikg_digest
    }

    pub fn has_content(&self, digest: &str) -> bool {
        self.inspection.content_entry(digest).is_some()
    }

    /// Verify 级校验：流式解压 entry，重算 sha256 与字节数，
    /// 与 content_index 及（可用时）Package Meta 交叉核对。
    pub async fn verify_content(&self, digest: &str) -> PikgResult<()> {
        let entry = self
            .inspection
            .content_entry(digest)
            .cloned()
            .ok_or_else(|| PikgError::ContentMissing(digest.to_string()))?;
        let source = self.source.clone();
        if entry.format == PIKG_CONTENT_FORMAT_DIR {
            let dir = self.dir.clone();
            return tokio::task::spawn_blocking(move || {
                dir_form::verify_closure_blocking(&source, &dir, &entry.sub_pkg_name)
            })
            .await
            .map_err(|err| io_err("join verify_content", err))?;
        }
        let index = self.entry_index_of(&entry.path)?;
        let package_meta_content = self.package_meta_content_for(&entry);
        tokio::task::spawn_blocking(move || {
            verify_content_blocking(&source, index, &entry, package_meta_content.as_deref())
        })
        .await
        .map_err(|err| io_err("join verify_content", err))?
    }

    /// 校验 content_index 中的全部内容（完整包自校验/发布自检用）。
    pub async fn verify_all_contents(&self) -> PikgResult<()> {
        let digests: Vec<String> = self
            .inspection
            .package_meta
            .content_index
            .keys()
            .cloned()
            .collect();
        for digest in digests {
            self.verify_content(&digest).await?;
        }
        Ok(())
    }

    /// 事务内 Object Provider：按 ObjId 取包内结构化对象（canonical body 字符串）。
    /// 命中顺序：PACKAGE_META.json 的 package_objects -> objects/ 目录。
    /// 返回内容已经过 ObjId 重算验证；不自动写任何存储。
    pub async fn read_object(&self, obj_id: &ObjId) -> PikgResult<Option<String>> {
        let key = obj_id.to_string();
        if let Some(value) = self.inspection.package_meta.package_objects.get(&key) {
            let (computed, canonical) = build_named_object_by_json(&obj_id.obj_type, value);
            if computed != *obj_id {
                return Err(invalid(format!(
                    "package object `{key}` failed obj id recheck"
                )));
            }
            return Ok(Some(canonical));
        }

        let entry_name = format!("{OBJECTS_PREFIX}{key}.json");
        let Some(index) = self.entry_index.get(&entry_name).copied() else {
            return Ok(None);
        };
        let source = self.source.clone();
        let obj_id = obj_id.clone();
        tokio::task::spawn_blocking(move || {
            let mut archive = open_archive(&source)?;
            let mut entry = archive
                .by_index(index)
                .map_err(|err| io_err("open object entry", err))?;
            let bytes = read_entry_limited(&mut entry, PIKG_MAX_METADATA_ENTRY_BYTES, &entry_name)?;
            let value: Value = serde_json::from_slice(&bytes).map_err(|err| {
                invalid(format!("object entry `{entry_name}` is not json: {err}"))
            })?;
            let (computed, canonical) = build_named_object_by_json(&obj_id.obj_type, &value);
            if computed != obj_id {
                return Err(invalid(format!(
                    "object entry `{entry_name}` failed obj id recheck"
                )));
            }
            Ok(Some(canonical))
        })
        .await
        .map_err(|err| io_err("join read_object", err))?
    }

    /// 把某个内容 entry 验证后流式复制到 dest（部署 materialize 用）。
    /// 边复制边计算 hash，最后不一致则删除 dest 并报错。
    pub async fn copy_content_to_file(&self, digest: &str, dest: &Path) -> PikgResult<()> {
        let entry = self
            .inspection
            .content_entry(digest)
            .cloned()
            .ok_or_else(|| PikgError::ContentMissing(digest.to_string()))?;
        if entry.format == PIKG_CONTENT_FORMAT_DIR {
            return Err(invalid(format!(
                "sub package `{}` is a dir, not one file",
                entry.sub_pkg_name
            )));
        }
        let index = self.entry_index_of(&entry.path)?;
        let source = self.source.clone();
        let dest = dest.to_path_buf();
        tokio::task::spawn_blocking(move || copy_content_blocking(&source, index, &entry, &dest))
            .await
            .map_err(|err| io_err("join copy_content_to_file", err))?
    }

    /// One file from inside a sub package (either form), without unpacking the payload anywhere.
    pub async fn read_payload_file(&self, sub_pkg: &str, name: &str) -> PikgResult<Option<Vec<u8>>> {
        let entry = self
            .inspection
            .package_meta
            .content_index
            .values()
            .find(|entry| entry.sub_pkg_name == sub_pkg)
            .cloned()
            .ok_or_else(|| PikgError::ContentMissing(sub_pkg.to_string()))?;
        let source = self.source.clone();
        let name = name.to_string();
        if entry.format == PIKG_CONTENT_FORMAT_DIR {
            let dir = self.dir.clone();
            let sub_pkg = sub_pkg.to_string();
            return tokio::task::spawn_blocking(move || {
                dir_form::read_file_blocking(&source, &dir, &sub_pkg, &name)
            })
            .await
            .map_err(|err| io_err("join read_payload_file", err))?;
        }
        let index = self.entry_index_of(&entry.path)?;
        tokio::task::spawn_blocking(move || {
            let mut archive = open_archive(&source)?;
            let zentry = archive.by_index(index).map_err(|err| io_err("open payload", err))?;
            let mut payload = tar::Archive::new(flate2::read::GzDecoder::new(zentry));
            let entries = payload.entries().map_err(|err| io_err("read payload", err))?;
            for entry in entries {
                let mut entry = entry.map_err(|err| io_err("read payload", err))?;
                let path = entry.path().map_err(|err| io_err("read payload", err))?.into_owned();
                if path.components().filter(|c| !matches!(c, Component::CurDir)).collect::<PathBuf>() == Path::new(&name) {
                    let mut bytes = Vec::new();
                    entry.read_to_end(&mut bytes).map_err(|err| io_err("read payload", err))?;
                    return Ok(Some(bytes));
                }
            }
            Ok(None)
        })
        .await
        .map_err(|err| io_err("join read_payload_file", err))?
    }

    /// The attached objects (proofs, receipts, share actions; L3): `objects/<objid>.json` entries that are neither in
    /// a `dir` closure nor a PackageMeta the AppDoc references. Their ids were checked at open; read them with
    /// `read_object`.
    pub fn attached_object_ids(&self) -> Vec<ObjId> {
        let package_metas: HashSet<String> = self
            .inspection
            .app_doc
            .pkg_list
            .iter()
            .into_iter()
            .filter_map(|(_, desc)| desc.pkg_objid.as_ref().map(ObjId::to_string))
            .chain(self.inspection.package_meta.package_objects.keys().cloned())
            .collect();
        self.dir
            .objects_outside_closures()
            .into_iter()
            .filter(|id| !package_metas.contains(&id.to_string()))
            .collect()
    }

    /// Whether the sub package is carried in the `dir` form.
    pub fn is_dir_content(&self, sub_pkg: &str) -> bool {
        self.dir.closures.contains_key(sub_pkg)
    }

    /// The files of a `dir` sub package, sorted by path.
    pub fn dir_files(&self, sub_pkg: &str) -> PikgResult<Vec<PikgDirFile>> {
        self.dir.files(sub_pkg)
    }

    /// Writes the closure of a `dir` sub package into a named store, skipping what is already there (P5), and
    /// returns its DirObject id. Every chunk of the package is read and checked against its id, also those the store
    /// already holds, so a package is refused the same way whatever the store has; objects go in children first.
    pub async fn import_dir_content(&self, sub_pkg: &str, store: &NamedDataMgr) -> PikgResult<ObjId> {
        let closure = self.dir.closure(sub_pkg)?;
        let root = closure.root.clone();
        let mut chunks = HashSet::new();
        for chunk in &closure.chunks {
            if !store.have_chunk(chunk).await {
                chunks.insert(chunk.to_string());
            }
        }
        let mut objects = Vec::new();
        for id in &closure.objects {
            if !store.is_object_exist(id).await.unwrap_or(false) {
                objects.push(id.clone());
            }
        }
        let (sender, mut receiver) = tokio::sync::mpsc::channel(2);
        let source = self.source.clone();
        let dir = self.dir.clone();
        let sub_pkg = sub_pkg.to_string();
        let reading = tokio::task::spawn_blocking(move || {
            dir_form::read_import_items_blocking(&source, &dir, &sub_pkg, &chunks, &objects, |item| {
                sender.blocking_send(item).is_ok()
            })
        });
        let mut written: PikgResult<()> = Ok(());
        while let Some(item) = receiver.recv().await {
            let result = match item {
                dir_form::ImportItem::Chunk(chunk, bytes) => store
                    .put_chunk(&chunk, &bytes)
                    .await
                    .map_err(|err| io_err("put chunk", err)),
                dir_form::ImportItem::Object(id, text) => store
                    .put_object(&id, &text)
                    .await
                    .map_err(|err| io_err("put object", err)),
            };
            if let Err(err) = result {
                written = Err(err);
                break;
            }
        }
        drop(receiver);
        reading
            .await
            .map_err(|err| io_err("join import_dir_content", err))??;
        written?;
        Ok(root)
    }

    pub async fn verify_package_archive(&self, digest: &str) -> PikgResult<()> {
        let entry = self
            .inspection
            .content_entry(digest)
            .cloned()
            .ok_or_else(|| PikgError::ContentMissing(digest.to_string()))?;
        if entry.format == PIKG_CONTENT_FORMAT_DIR {
            return Ok(());
        }
        let index = self.entry_index_of(&entry.path)?;
        let source = self.source.clone();
        tokio::task::spawn_blocking(move || {
            let mut archive = open_archive(&source)?;
            let zentry = archive
                .by_index(index)
                .map_err(|err| io_err("open package archive content", err))?;
            validate_package_archive(zentry)
        })
        .await
        .map_err(|err| io_err("join verify_package_archive", err))?
    }

    fn entry_index_of(&self, entry_path: &str) -> PikgResult<usize> {
        self.entry_index
            .get(entry_path)
            .copied()
            .ok_or_else(|| invalid(format!("content entry `{entry_path}` not found in pikg")))
    }

    /// 找到 content entry 对应的 Package Meta content（chunk id），供交叉校验。
    fn package_meta_content_for(&self, entry: &PikgContentIndexEntry) -> Option<String> {
        let desc = self.inspection.app_doc.pkg_list.get(&entry.sub_pkg_name)?;
        let pkg_objid = desc.pkg_objid.as_ref()?;
        let meta_value = self
            .inspection
            .package_meta
            .package_objects
            .get(&pkg_objid.to_string())?;
        meta_value
            .get("content")
            .and_then(|value| value.as_str())
            .filter(|value| !value.is_empty())
            .map(|value| value.to_string())
    }

    fn open_blocking(source: PikgSource, expected_digest: Option<&str>) -> PikgResult<Self> {
        // 1. magic 检查（扩展名只用于 UX，不作为格式判断）。
        let mut file = source.open()?;
        let mut magic = [0u8; 4];
        file.read_exact(&mut magic)
            .map_err(|err| invalid(format!("pikg file too small: {err}")))?;
        if magic != ZIP_LOCAL_MAGIC {
            return Err(invalid("pikg magic mismatch: not a zip container"));
        }

        // 2. 整文件 sha256（pikg_digest）。
        let pikg_digest = sha256_hex(source.open()?)?;
        if let Some(expected) = expected_digest {
            let expected = expected.trim().to_ascii_lowercase();
            let expected = expected.strip_prefix("sha256:").unwrap_or(&expected);
            if expected != pikg_digest {
                return Err(invalid(format!(
                    "pikg digest mismatch: expected {expected}, got {pikg_digest}"
                )));
            }
        }

        // 3. 自扫中央目录：entry 数上限 + 重复 entry（zip crate 会静默按名
        //    去重 last-wins，重复检测必须在库之外做）+ 全部原始名安全校验。
        let raw_names = scan_central_directory_names(&source)?;
        {
            let mut seen: HashSet<String> = HashSet::new();
            for raw in &raw_names {
                let name = validate_entry_name(raw)?;
                if !seen.insert(name.clone()) {
                    return Err(invalid(format!("duplicate entry: {name:?}")));
                }
            }
        }

        let mut archive = open_archive(&source)?;
        if archive.len() > PIKG_MAX_ENTRIES_DIR {
            return Err(invalid(format!(
                "too many entries: {} > {}",
                archive.len(),
                PIKG_MAX_ENTRIES_DIR
            )));
        }

        // 4. entry 名安全 + symlink + 目录/文件冲突 + metadata 总量。
        let mut entry_index: HashMap<String, usize> = HashMap::new();
        let mut file_paths: HashSet<String> = HashSet::new();
        let mut dir_paths: HashSet<String> = HashSet::new();
        let mut metadata_total: u64 = 0;

        for index in 0..archive.len() {
            let entry = archive
                .by_index(index)
                .map_err(|err| invalid(format!("read entry #{index} failed: {err}")))?;
            let name = validate_entry_name(entry.name_raw())?;

            if let Some(mode) = entry.unix_mode() {
                if mode & 0o170000 == 0o120000 {
                    return Err(invalid(format!("symlink entry is not allowed: {name:?}")));
                }
            }

            let is_dir = name.ends_with('/');
            let normalized = name.trim_end_matches('/').to_string();
            if is_dir {
                if !dir_paths.insert(normalized.clone()) {
                    return Err(invalid(format!("duplicate directory entry: {name:?}")));
                }
            } else {
                if !file_paths.insert(name.clone()) {
                    return Err(invalid(format!("duplicate entry: {name:?}")));
                }
                entry_index.insert(name.clone(), index);
                // 隐式目录前缀。
                let mut prefix = String::new();
                let segments: Vec<&str> = name.split('/').collect();
                for segment in &segments[..segments.len().saturating_sub(1)] {
                    if !prefix.is_empty() {
                        prefix.push('/');
                    }
                    prefix.push_str(segment);
                    dir_paths.insert(prefix.clone());
                }
                if is_metadata_entry(&name) {
                    let limit = metadata_entry_limit(&name);
                    if entry.size() > limit {
                        return Err(invalid(format!(
                            "metadata entry `{name}` declared size {} exceeds limit {limit}",
                            entry.size()
                        )));
                    }
                    metadata_total = metadata_total.saturating_add(entry.size());
                }
            }
        }

        if entry_index.contains_key(LEGACY_APPDOC_WT_ENTRY) {
            return Err(invalid(
                "legacy APPDOC.wt entry is not supported; use APPDOC.jwt",
            ));
        }
        if metadata_total > PIKG_MAX_METADATA_TOTAL_BYTES {
            return Err(invalid(format!(
                "metadata total size {metadata_total} exceeds limit {PIKG_MAX_METADATA_TOTAL_BYTES}"
            )));
        }
        if let Some(conflict) = file_paths.intersection(&dir_paths).next() {
            return Err(invalid(format!(
                "path is both file and directory: {conflict:?}"
            )));
        }

        // 5. APPDOC：至少一个；两者都在时 canonical 一致（等价于 ObjId 相等）。
        let json_doc = match entry_index.get(APPDOC_JSON_ENTRY).copied() {
            Some(index) => {
                let mut entry = archive
                    .by_index(index)
                    .map_err(|err| io_err("open APPDOC.json", err))?;
                let bytes =
                    read_entry_limited(&mut entry, PIKG_MAX_APPDOC_BYTES, APPDOC_JSON_ENTRY)?;
                let value: Value = serde_json::from_slice(&bytes)
                    .map_err(|err| invalid(format!("APPDOC.json is not valid json: {err}")))?;
                Some(value)
            }
            None => None,
        };
        let jwt_doc = match entry_index.get(APPDOC_JWT_ENTRY).copied() {
            Some(index) => {
                let mut entry = archive
                    .by_index(index)
                    .map_err(|err| io_err("open APPDOC.jwt", err))?;
                let bytes =
                    read_entry_limited(&mut entry, PIKG_MAX_APPDOC_BYTES, APPDOC_JWT_ENTRY)?;
                let jwt = String::from_utf8(bytes)
                    .map_err(|_| signature_err("not utf-8"))?
                    .trim()
                    .to_string();
                let (claims, signature) = verify_app_doc_jwt(&jwt)?;
                Some((jwt, claims, signature))
            }
            None => None,
        };

        let app_doc_value = match (&json_doc, &jwt_doc) {
            (None, None) => {
                return Err(invalid(
                    "pikg must contain APPDOC.jwt or APPDOC.json (none found)",
                ))
            }
            (Some(json_value), Some((_jwt, claims, _))) => {
                let (json_id, _) = canonical_object(OBJ_TYPE_APP_DOC, json_value)?;
                let (jwt_id, _) = canonical_object(OBJ_TYPE_APP_DOC, claims)?;
                if json_id != jwt_id {
                    return Err(signature_err(
                        "APPDOC.jwt and APPDOC.json express different canonical documents",
                    ));
                }
                claims.clone()
            }
            (Some(json_value), None) => json_value.clone(),
            (None, Some((_jwt, claims, _))) => claims.clone(),
        };

        let app_doc: AppDoc = serde_json::from_value(app_doc_value.clone())
            .map_err(|err| invalid(format!("app document schema invalid: {err}")))?;
        if app_doc.get_app_type() == AppType::Model {
            return Err(invalid(
                "a `model` App has no .pikg file: it is installed by its identifier (AppDoc from the `local-models` feed)",
            ));
        }
        let (app_doc_object_id, _) = canonical_object(OBJ_TYPE_APP_DOC, &app_doc_value)?;

        // 6. PACKAGE_META.json（必需，@schema 承载格式版本）。
        let package_meta_index = entry_index
            .get(PACKAGE_META_ENTRY)
            .copied()
            .ok_or_else(|| invalid("PACKAGE_META.json is required"))?;
        let package_meta: PikgPackageMetaFile = {
            let mut entry = archive
                .by_index(package_meta_index)
                .map_err(|err| io_err("open PACKAGE_META.json", err))?;
            let bytes = read_entry_limited(
                &mut entry,
                PIKG_MAX_METADATA_ENTRY_BYTES,
                PACKAGE_META_ENTRY,
            )?;
            serde_json::from_slice(&bytes)
                .map_err(|err| invalid(format!("PACKAGE_META.json invalid: {err}")))?
        };

        if package_meta.schema != PIKG_PACKAGE_META_SCHEMA {
            return Err(invalid(format!(
                "unsupported PACKAGE_META.json @schema `{}` (expect `{}`)",
                package_meta.schema, PIKG_PACKAGE_META_SCHEMA
            )));
        }
        if package_meta.app_doc_id != app_doc_object_id.to_string() {
            return Err(invalid(format!(
                "PACKAGE_META.json app_doc_id `{}` != actual app doc object id `{}`",
                package_meta.app_doc_id, app_doc_object_id
            )));
        }

        // 7. package_objects：key 与重算 ObjId 一致，且必须被 AppDoc 引用。
        let referenced_meta_ids: HashSet<String> = app_doc
            .pkg_list
            .iter()
            .into_iter()
            .filter_map(|(_, desc)| desc.pkg_objid.as_ref().map(|id| id.to_string()))
            .collect();
        for (key, value) in package_meta.package_objects.iter() {
            let key_obj_id = ObjId::new(key)
                .map_err(|err| invalid(format!("package_objects key `{key}` invalid: {err}")))?;
            let (computed, _) = build_named_object_by_json(&key_obj_id.obj_type, value);
            if computed.to_string() != *key {
                return Err(invalid(format!(
                    "package_objects `{key}` does not match recomputed obj id `{computed}`"
                )));
            }
            if !referenced_meta_ids.contains(key) {
                return Err(invalid(format!(
                    "package_objects `{key}` is not referenced by the app document"
                )));
            }
        }

        // 8. content_index：只指向真实 entry；命名、大小、digest、subpkg 关联一致。
        let mut dir_roots: Vec<(String, ObjId, u64)> = Vec::new();
        let mut content_sub_pkgs: HashSet<&str> = HashSet::new();
        for (key, entry) in package_meta.content_index.iter() {
            if entry.digest != *key {
                return Err(invalid(format!(
                    "content_index key `{key}` != entry digest `{}`",
                    entry.digest
                )));
            }
            validate_sub_pkg_name(&entry.sub_pkg_name)?;
            if !content_sub_pkgs.insert(entry.sub_pkg_name.as_str()) {
                return Err(invalid(format!(
                    "sub package `{}` has more than one content entry",
                    entry.sub_pkg_name
                )));
            }
            // 关联 subpackage 必须在 AppDoc 中存在。
            let Some(desc) = app_doc.pkg_list.get(&entry.sub_pkg_name) else {
                return Err(invalid(format!(
                    "content sub package `{}` is not declared by the app document",
                    entry.sub_pkg_name
                )));
            };
            if desc.source_url.is_some() {
                return Err(invalid(format!(
                    "bundled sub package `{}` must not name a source_url",
                    entry.sub_pkg_name
                )));
            }
            let meta_value = desc
                .pkg_objid
                .as_ref()
                .and_then(|pkg_objid| package_meta.package_objects.get(&pkg_objid.to_string()));
            if let Some(meta) = meta_value {
                if meta
                    .get("content")
                    .and_then(Value::as_str)
                    .map_or(true, str::is_empty)
                {
                    return Err(invalid(format!(
                        "package meta of bundled sub package `{}` names no content",
                        entry.sub_pkg_name
                    )));
                }
                if meta
                    .get("deps")
                    .and_then(Value::as_object)
                    .is_some_and(|deps| !deps.is_empty())
                {
                    return Err(invalid(format!(
                        "package meta of bundled sub package `{}` has dependencies",
                        entry.sub_pkg_name
                    )));
                }
            }
            let meta_size = meta_value.map(|meta| meta.get("size").and_then(Value::as_u64).unwrap_or(0));
            match entry.format.as_str() {
                PIKG_CONTENT_FORMAT_TAR_GZ => {
                    parse_sha256_digest(key)?;
                    let expected = preferred_archive_name(&entry.sub_pkg_name);
                    if entry.path != expected {
                        return Err(invalid(format!(
                            "content path `{}` must be `{expected}` for tar.gz sub package `{}`",
                            entry.path, entry.sub_pkg_name
                        )));
                    }
                    let zip_index = entry_index.get(&entry.path).copied().ok_or_else(|| {
                        invalid(format!(
                            "content_index path `{}` does not exist in pikg",
                            entry.path
                        ))
                    })?;
                    let declared = {
                        let zentry = archive
                            .by_index_raw(zip_index)
                            .map_err(|err| io_err("open content entry", err))?;
                        zentry.size()
                    };
                    if declared != entry.size {
                        return Err(invalid(format!(
                            "content `{}` size mismatch: zip declares {declared}, index says {}",
                            entry.path, entry.size
                        )));
                    }
                }
                PIKG_CONTENT_FORMAT_DIR => {
                    if app_doc.get_app_type() != AppType::Aiws {
                        return Err(invalid(format!(
                            "sub package `{}` uses the dir form, which only aiws packages may use",
                            entry.sub_pkg_name
                        )));
                    }
                    let root = ObjId::new(key)
                        .ok()
                        .filter(|root| root.is_dir_object() && root.to_string() == *key)
                        .ok_or_else(|| {
                            invalid(format!(
                                "dir content key `{key}` must be a DirObject id"
                            ))
                        })?;
                    let expected = format!("{OBJECTS_PREFIX}{key}.json");
                    if entry.path != expected {
                        return Err(invalid(format!(
                            "content path `{}` must be `{expected}` for dir sub package `{}`",
                            entry.path, entry.sub_pkg_name
                        )));
                    }
                    if let Some(meta) = meta_value {
                        if meta.get("content").and_then(Value::as_str) != Some(key.as_str()) {
                            return Err(invalid(format!(
                                "package meta content of dir sub package `{}` must be `{key}`",
                                entry.sub_pkg_name
                            )));
                        }
                    }
                    dir_roots.push((entry.sub_pkg_name.clone(), root, entry.size));
                }
                other => {
                    return Err(invalid(format!(
                        "sub package `{}` has unknown content format `{other}`",
                        entry.sub_pkg_name
                    )));
                }
            }
            // 有 Package Meta 时核对 size（tar.gz 的 hash 交叉在 Verify 做）。
            if let Some(meta_size) = meta_size {
                if meta_size != entry.size {
                    return Err(invalid(format!(
                        "content `{}` size {} != package meta size {meta_size}",
                        entry.path, entry.size
                    )));
                }
            }
        }
        if dir_roots.is_empty() && archive.len() > PIKG_MAX_ENTRIES {
            return Err(invalid(format!(
                "too many entries: {} > {PIKG_MAX_ENTRIES}",
                archive.len()
            )));
        }

        // 9. objects/ 与 chunks/：每个对象重算 ID，每个 chunk 名、大小、存储方式；dir 子包闭包完整。
        let mut dir = dir_form::scan_named_entries(&mut archive, &entry_index)?;
        for (sub_pkg, root, size) in dir_roots {
            let closure = dir.walk_closure(&sub_pkg, &root)?;
            if closure.total_size != size {
                return Err(invalid(format!(
                    "dir sub package `{sub_pkg}` holds {} bytes, content_index says {size}",
                    closure.total_size
                )));
            }
            dir.closures.insert(sub_pkg, closure);
        }
        dir.check_no_stray_chunks()?;

        let inspection = PikgInspection {
            pikg_digest,
            app_doc,
            app_doc_object_id,
            signature: jwt_doc.as_ref().map(|(_, _, signature)| signature.clone()),
            signed_app_doc_jwt: jwt_doc.map(|(jwt, _, _)| jwt),
            package_meta,
        };

        Ok(Self {
            source,
            inspection,
            entry_index,
            dir: Arc::new(dir),
        })
    }
}

// ---------------------------------------------------------------------------
// blocking 工具
// ---------------------------------------------------------------------------

fn open_archive(source: &PikgSource) -> PikgResult<zip::ZipArchive<Box<dyn ReadSeek>>> {
    zip::ZipArchive::new(source.open()?)
        .map_err(|err| invalid(format!("not a readable zip: {err}")))
}

const EOCD_SIG: [u8; 4] = [0x50, 0x4B, 0x05, 0x06];
const EOCD64_LOCATOR_SIG: [u8; 4] = [0x50, 0x4B, 0x06, 0x07];
const EOCD64_SIG: [u8; 4] = [0x50, 0x4B, 0x06, 0x06];
const CENTRAL_DIR_SIG: [u8; 4] = [0x50, 0x4B, 0x01, 0x02];
const MAX_CENTRAL_DIR_BYTES: u64 = 64 * 1024 * 1024;

fn read_u16(bytes: &[u8], offset: usize) -> u64 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]]) as u64
}

fn read_u32(bytes: &[u8], offset: usize) -> u64 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ]) as u64
}

fn read_u64(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

fn read_exact_at(file: &mut dyn ReadSeek, offset: u64, len: usize, what: &str) -> PikgResult<Vec<u8>> {
    file.seek(SeekFrom::Start(offset))
        .map_err(|err| io_err(what, err))?;
    let mut bytes = vec![0u8; len];
    file.read_exact(&mut bytes)
        .map_err(|err| invalid(format!("{what}: {err}")))?;
    Ok(bytes)
}

/// The ZIP64 extended-information values (extra field 0x0001) of a central record.
fn zip64_extra_values(extra: &[u8]) -> PikgResult<Vec<u64>> {
    let mut pos = 0usize;
    while pos + 4 <= extra.len() {
        let id = read_u16(extra, pos);
        let len = read_u16(extra, pos + 2) as usize;
        let end = pos + 4 + len;
        if end > extra.len() {
            return Err(invalid("zip extra field is truncated"));
        }
        if id == 0x0001 {
            if len % 8 != 0 {
                return Err(invalid("zip64 extra field is malformed"));
            }
            return Ok((pos + 4..end).step_by(8).map(|at| read_u64(extra, at)).collect());
        }
        pos = end;
    }
    Err(invalid("zip64 extra field is missing"))
}

/// 自行扫描 ZIP 结构，返回按记录顺序的原始 entry 名。
/// zip crate 解析时会按名字去重（last-wins），从它的视角看不到重复 entry；
/// 而"重复 entry 必须拒绝"是 D1 的安全规则（防同名后写覆盖先校验内容），
/// 所以重复检测必须在这里做。同样在这里拒绝：多卷、结尾多余字节、计数不一致、
/// 中央目录有剩余字节、加密或 stored / deflate 以外的压缩、本地头与中央目录不一致、
/// entry 数据越界或互相重叠。支持 ZIP64。
fn scan_central_directory_names(source: &PikgSource) -> PikgResult<Vec<Vec<u8>>> {
    let mut file = source.open()?;
    let file_len = file
        .seek(SeekFrom::End(0))
        .map_err(|err| io_err("stat for scan", err))?;
    if file_len < 22 {
        return Err(invalid("pikg is not a zip file"));
    }

    // 定位 EOCD（末尾最多 22 + 65535 字节内）。
    let tail_len = file_len.min(22 + 65535);
    let tail = read_exact_at(file.as_mut(), file_len - tail_len, tail_len as usize, "read eocd")?;
    let eocd_pos_in_tail = tail
        .windows(4)
        .rposition(|window| window == EOCD_SIG)
        .ok_or_else(|| invalid("zip end-of-central-directory not found"))?;
    let eocd = &tail[eocd_pos_in_tail..];
    if eocd.len() < 22 {
        return Err(invalid("truncated end-of-central-directory record"));
    }
    if eocd_pos_in_tail + 22 + read_u16(eocd, 20) as usize != tail.len() {
        return Err(invalid("zip has trailing data or a truncated comment"));
    }
    if read_u16(eocd, 4) != 0 || read_u16(eocd, 6) != 0 {
        return Err(invalid("multi-disk zip files are not supported"));
    }
    let mut total_entries = read_u16(eocd, 10);
    if read_u16(eocd, 8) != total_entries {
        return Err(invalid("zip entry counts disagree"));
    }
    let mut central_size = read_u32(eocd, 12);
    let mut central_offset = read_u32(eocd, 16);

    // ZIP64：EOCD 字段打满时读 ZIP64 EOCD。
    if total_entries == 0xFFFF || central_size == 0xFFFF_FFFF || central_offset == 0xFFFF_FFFF {
        let eocd_abs = file_len - tail_len + eocd_pos_in_tail as u64;
        if eocd_abs < 20 {
            return Err(invalid("zip64 locator missing"));
        }
        let locator = read_exact_at(file.as_mut(), eocd_abs - 20, 20, "read zip64 locator")?;
        if locator[0..4] != EOCD64_LOCATOR_SIG {
            return Err(invalid("zip64 locator signature mismatch"));
        }
        if read_u32(&locator, 4) != 0 || read_u32(&locator, 16) != 1 {
            return Err(invalid("multi-disk zip64 files are not supported"));
        }
        let eocd64_offset = read_u64(&locator, 8);
        if eocd64_offset.saturating_add(56) > file_len {
            return Err(invalid("zip64 end record is out of bounds"));
        }
        let eocd64 = read_exact_at(file.as_mut(), eocd64_offset, 56, "read zip64 eocd")?;
        if eocd64[0..4] != EOCD64_SIG {
            return Err(invalid("zip64 eocd signature mismatch"));
        }
        if read_u32(&eocd64, 16) != 0 || read_u32(&eocd64, 20) != 0 {
            return Err(invalid("multi-disk zip64 files are not supported"));
        }
        if read_u64(&eocd64, 24) != read_u64(&eocd64, 32) {
            return Err(invalid("zip64 entry counts disagree"));
        }
        total_entries = read_u64(&eocd64, 32);
        central_size = read_u64(&eocd64, 40);
        central_offset = read_u64(&eocd64, 48);
    }

    if total_entries > PIKG_MAX_ENTRIES_DIR as u64 {
        return Err(invalid(format!(
            "too many entries: {total_entries} > {PIKG_MAX_ENTRIES_DIR}"
        )));
    }
    if central_size > MAX_CENTRAL_DIR_BYTES {
        return Err(invalid(format!(
            "central directory too large: {central_size} bytes"
        )));
    }
    if central_offset.saturating_add(central_size) > file_len {
        return Err(invalid("zip central directory is out of bounds"));
    }
    let central = read_exact_at(
        file.as_mut(),
        central_offset,
        central_size as usize,
        "read central directory",
    )?;

    struct Record {
        name_start: usize,
        name_end: usize,
        flags: u64,
        compression: u64,
        compressed_size: u64,
        local_offset: u64,
    }
    let mut records = Vec::with_capacity(total_entries as usize);
    let mut pos = 0usize;
    while (records.len() as u64) < total_entries {
        if pos + 46 > central.len() || central[pos..pos + 4] != CENTRAL_DIR_SIG {
            return Err(invalid(format!(
                "central directory entry #{} is truncated",
                records.len()
            )));
        }
        let flags = read_u16(&central, pos + 8);
        let compression = read_u16(&central, pos + 10);
        let mut compressed_size = read_u32(&central, pos + 20);
        let size = read_u32(&central, pos + 24);
        let name_len = read_u16(&central, pos + 28) as usize;
        let extra_len = read_u16(&central, pos + 30) as usize;
        let comment_len = read_u16(&central, pos + 32) as usize;
        let mut local_offset = read_u32(&central, pos + 42);
        let name_start = pos + 46;
        let name_end = name_start + name_len;
        let end = name_end + extra_len + comment_len;
        if end > central.len() {
            return Err(invalid("central directory name out of bounds"));
        }
        let name = String::from_utf8_lossy(&central[name_start..name_end]).to_string();
        if flags & 0x0001 != 0 {
            return Err(invalid(format!("encrypted entry is not allowed: {name:?}")));
        }
        if compression != 0 && compression != 8 {
            return Err(invalid(format!(
                "unsupported compression method {compression} for {name:?}"
            )));
        }
        if size == 0xFFFF_FFFF || compressed_size == 0xFFFF_FFFF || local_offset == 0xFFFF_FFFF {
            let values = zip64_extra_values(&central[name_end..name_end + extra_len])?;
            let mut values = values.into_iter();
            let mut next = || {
                values
                    .next()
                    .ok_or_else(|| invalid(format!("zip64 values are missing for {name:?}")))
            };
            if size == 0xFFFF_FFFF {
                next()?;
            }
            if compressed_size == 0xFFFF_FFFF {
                compressed_size = next()?;
            }
            if local_offset == 0xFFFF_FFFF {
                local_offset = next()?;
            }
        }
        records.push(Record {
            name_start,
            name_end,
            flags,
            compression,
            compressed_size,
            local_offset,
        });
        pos = end;
    }
    if pos != central.len() {
        return Err(invalid("central directory size mismatch"));
    }

    // 本地头：签名、flags、压缩方式、名字与中央目录一致；数据不越过中央目录，entry 之间不重叠。
    let mut ordered: Vec<&Record> = records.iter().collect();
    ordered.sort_unstable_by_key(|record| record.local_offset);
    let mut previous_end: Option<u64> = None;
    for record in ordered {
        let name = &central[record.name_start..record.name_end];
        let label = String::from_utf8_lossy(name).to_string();
        let header_len = 30 + name.len() as u64;
        if record.local_offset.saturating_add(header_len) > central_offset {
            return Err(invalid(format!("local header is missing for {label:?}")));
        }
        let local = read_exact_at(
            file.as_mut(),
            record.local_offset,
            header_len as usize,
            "read local header",
        )?;
        if local[0..4] != ZIP_LOCAL_MAGIC {
            return Err(invalid(format!("local header is missing for {label:?}")));
        }
        if read_u16(&local, 6) != record.flags || read_u16(&local, 8) != record.compression {
            return Err(invalid(format!("local header disagrees for {label:?}")));
        }
        if read_u16(&local, 26) as usize != name.len() || &local[30..] != name {
            return Err(invalid(format!("local entry name disagrees for {label:?}")));
        }
        let data_offset = record.local_offset + header_len + read_u16(&local, 28);
        let end = data_offset.saturating_add(record.compressed_size);
        if end > central_offset {
            return Err(invalid(format!("entry data is out of bounds: {label:?}")));
        }
        if previous_end.is_some_and(|previous_end| record.local_offset < previous_end) {
            return Err(invalid(format!("overlapping zip entries: {label:?}")));
        }
        previous_end = Some(end);
    }

    Ok(records
        .iter()
        .map(|record| central[record.name_start..record.name_end].to_vec())
        .collect())
}

fn sha256_file_hex(path: &Path) -> PikgResult<String> {
    sha256_hex(std::fs::File::open(path).map_err(|err| io_err("open for digest", err))?)
}

fn sha256_hex(mut file: impl Read) -> PikgResult<String> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; HASH_BUF_SIZE];
    loop {
        let read = file
            .read(&mut buf)
            .map_err(|err| io_err("read for digest", err))?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// 读取 metadata entry：declared size 与实际读取都不得超过 limit。
fn read_entry_limited<R: Read>(entry: &mut R, limit: u64, label: &str) -> PikgResult<Vec<u8>> {
    let mut buf = Vec::new();
    let read = entry
        .take(limit + 1)
        .read_to_end(&mut buf)
        .map_err(|err| invalid(format!("read `{label}` failed: {err}")))?;
    if read as u64 > limit {
        return Err(invalid(format!(
            "`{label}` exceeds size limit {limit} bytes"
        )));
    }
    Ok(buf)
}

fn verify_content_blocking(
    source: &PikgSource,
    index: usize,
    entry: &PikgContentIndexEntry,
    package_meta_content: Option<&str>,
) -> PikgResult<()> {
    let mut archive = open_archive(source)?;
    let mut zentry = archive
        .by_index(index)
        .map_err(|err| io_err("open content entry", err))?;

    let mut hasher = Sha256::new();
    let mut total: u64 = 0;
    let mut buf = vec![0u8; HASH_BUF_SIZE];
    loop {
        let read = zentry
            .read(&mut buf)
            .map_err(|err| invalid(format!("read content `{}` failed: {err}", entry.path)))?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
        total += read as u64;
        if total > entry.size {
            return Err(invalid(format!(
                "content `{}` larger than declared size {}",
                entry.path, entry.size
            )));
        }
    }
    if total != entry.size {
        return Err(invalid(format!(
            "content `{}` size mismatch: declared {}, actual {total}",
            entry.path, entry.size
        )));
    }
    let sha256_bytes = hasher.finalize().to_vec();
    let actual_hex = hex::encode(&sha256_bytes);
    let expected_hex = parse_sha256_digest(&entry.digest)?;
    if actual_hex != expected_hex {
        return Err(invalid(format!(
            "content `{}` digest mismatch: declared sha256:{expected_hex}, actual sha256:{actual_hex}",
            entry.path
        )));
    }

    // Package Meta 交叉校验（sha256 / mix256 chunk id）。
    if let Some(chunk_id_str) = package_meta_content {
        if !chunk_id_matches_content(chunk_id_str, entry.size, &sha256_bytes)? {
            return Err(invalid(format!(
                "content `{}` does not match package meta chunk id `{chunk_id_str}`",
                entry.path
            )));
        }
    }
    Ok(())
}

fn copy_content_blocking(
    source: &PikgSource,
    index: usize,
    entry: &PikgContentIndexEntry,
    dest: &Path,
) -> PikgResult<()> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|err| io_err("create dest dir", err))?;
    }
    let mut archive = open_archive(source)?;
    let mut zentry = archive
        .by_index(index)
        .map_err(|err| io_err("open content entry", err))?;
    let mut out = std::fs::File::create(dest).map_err(|err| io_err("create dest file", err))?;

    let mut hasher = Sha256::new();
    let mut total: u64 = 0;
    let mut buf = vec![0u8; HASH_BUF_SIZE];
    let result: PikgResult<()> = (|| {
        loop {
            let read = zentry
                .read(&mut buf)
                .map_err(|err| invalid(format!("read content `{}` failed: {err}", entry.path)))?;
            if read == 0 {
                break;
            }
            hasher.update(&buf[..read]);
            out.write_all(&buf[..read])
                .map_err(|err| io_err("write dest file", err))?;
            total += read as u64;
            if total > entry.size {
                return Err(invalid(format!(
                    "content `{}` larger than declared size {}",
                    entry.path, entry.size
                )));
            }
        }
        if total != entry.size {
            return Err(invalid(format!(
                "content `{}` size mismatch on copy: declared {}, actual {total}",
                entry.path, entry.size
            )));
        }
        let actual_hex = hex::encode(hasher.finalize_reset());
        let expected_hex = parse_sha256_digest(&entry.digest)?;
        if actual_hex != expected_hex {
            return Err(invalid(format!(
                "content `{}` digest mismatch on copy",
                entry.path
            )));
        }
        Ok(())
    })();

    if result.is_err() {
        let _ = std::fs::remove_file(dest);
    }
    result
}

fn validate_package_archive(reader: impl Read) -> PikgResult<()> {
    let decoder = flate2::read::GzDecoder::new(reader);
    let mut archive = tar::Archive::new(decoder);
    let mut files: HashSet<String> = HashSet::new();
    for entry in archive
        .entries()
        .map_err(|error| invalid(format!("invalid package archive: {error}")))?
    {
        let entry = entry.map_err(|error| invalid(format!("invalid package archive: {error}")))?;
        let path = entry
            .path()
            .map_err(|error| invalid(format!("invalid package archive path: {error}")))?;
        let path_text = path.to_string_lossy();
        let windows_absolute = path_text.as_bytes().get(1) == Some(&b':');
        if path.is_absolute()
            || path_text.starts_with(['/', '\\'])
            || path_text.contains('\\')
            || windows_absolute
            || path.components().any(|part| {
                matches!(
                    part,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return Err(invalid(format!(
                "package archive entry `{path_text}` escapes its install root"
            )));
        }
        let entry_type = entry.header().entry_type();
        if entry_type.is_symlink() || entry_type.is_hard_link() {
            return Err(invalid(format!(
                "package archive entry `{path_text}` uses a link"
            )));
        }
        if !entry_type.is_file() && !entry_type.is_dir() {
            return Err(invalid(format!(
                "package archive entry `{path_text}` has an unsupported type"
            )));
        }
        let raw = path_text.strip_suffix('/').unwrap_or(&path_text);
        if raw.split('/').any(|segment| segment.is_empty() || segment == ".") {
            return Err(invalid(format!(
                "package archive entry `{path_text}` has an empty or `.` segment"
            )));
        }
        if entry_type.is_file() && !files.insert(raw.to_string()) {
            return Err(invalid(format!(
                "package archive lists `{path_text}` twice"
            )));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// PikgBuilder（发布与测试共用的 packer）
// ---------------------------------------------------------------------------

struct BuilderPayload {
    sub_pkg_name: String,
    file_path: PathBuf,
}

/// pikg 打包器。生成的包必须能通过同一模块的 `PikgReader` 校验；
/// 发布侧写完文件后应立即用 Reader 自校验。
pub struct PikgBuilder {
    app_doc_value: Option<Value>,
    app_doc_jwt: Option<String>,
    package_metas: BTreeMap<String, Value>,
    payloads: Vec<BuilderPayload>,
    dirs: Vec<(String, PikgDirContent)>,
    attached_objects: BTreeMap<String, String>,
}

impl PikgBuilder {
    pub fn new() -> Self {
        Self {
            app_doc_value: None,
            app_doc_jwt: None,
            package_metas: BTreeMap::new(),
            payloads: Vec::new(),
            dirs: Vec::new(),
            attached_objects: BTreeMap::new(),
        }
    }

    /// Adds a sub package in the `dir` form (only `aiws` packages may use it). Its PackageMeta's `content` must be
    /// `content.root` and its `size` `content.total_size`.
    pub fn add_dir_content(
        mut self,
        sub_pkg_name: impl Into<String>,
        content: PikgDirContent,
    ) -> PikgResult<Self> {
        let sub_pkg_name = sub_pkg_name.into();
        validate_sub_pkg_name(&sub_pkg_name)?;
        self.dirs.push((sub_pkg_name, content));
        Ok(self)
    }

    /// Carries an object outside the package body (a proof, a receipt) as `objects/<objid>.json`.
    pub fn add_attached_object(mut self, obj_type: &str, value: &Value) -> PikgResult<(Self, ObjId)> {
        let (id, canonical) = canonical_object(obj_type, value)?;
        self.attached_objects.insert(id.to_string(), canonical);
        Ok((self, id))
    }

    pub fn app_doc(mut self, app_doc: &AppDoc) -> PikgResult<Self> {
        let value = serde_json::to_value(app_doc)
            .map_err(|err| invalid(format!("serialize app doc failed: {err}")))?;
        self.app_doc_value = Some(value);
        Ok(self)
    }

    /// A signed App Document (`APPDOC.jwt`). Its claims must equal the app document when both are given; the reader
    /// verifies it on open.
    pub fn app_doc_jwt(mut self, jwt: impl Into<String>) -> Self {
        self.app_doc_jwt = Some(jwt.into());
        self
    }

    /// Signs the app document given with `app_doc` (call that first) and keeps `APPDOC.json` next to the JWT.
    pub fn sign(mut self, signer_did: &str, private_key_pem: &str) -> PikgResult<Self> {
        let value = self
            .app_doc_value
            .as_ref()
            .ok_or_else(|| invalid("PikgBuilder::sign needs the app document first"))?;
        self.app_doc_jwt = Some(sign_app_doc_jwt(value, signer_did, private_key_pem)?);
        Ok(self)
    }

    /// 注册一个 Package Meta 对象（obj id 由 canonical 重算得出）。
    pub fn add_package_meta_value(mut self, value: Value) -> PikgResult<(Self, ObjId)> {
        let (obj_id, _) = build_named_object_by_json(ndn_lib::OBJ_TYPE_PKG, &value);
        self.package_metas.insert(obj_id.to_string(), value);
        Ok((self, obj_id))
    }

    /// 添加一个 subpackage 的实体归档（应为最终 `.tar.gz` 文件）。
    /// 包内 entry 名固定为 `{sub_pkg_name}.tar.gz`。
    pub fn add_payload_file(
        mut self,
        sub_pkg_name: impl Into<String>,
        file_path: impl Into<PathBuf>,
    ) -> PikgResult<Self> {
        let sub_pkg_name = sub_pkg_name.into();
        validate_sub_pkg_name(&sub_pkg_name)?;
        self.payloads.push(BuilderPayload {
            sub_pkg_name,
            file_path: file_path.into(),
        });
        Ok(self)
    }

    pub async fn write_to(self, dest: &Path) -> PikgResult<()> {
        let dest = dest.to_path_buf();
        tokio::task::spawn_blocking(move || self.write_blocking(&dest))
            .await
            .map_err(|err| io_err("join pikg write", err))?
    }

    fn write_blocking(self, dest: &Path) -> PikgResult<()> {
        use zip::write::SimpleFileOptions;

        let app_doc_value = self
            .app_doc_value
            .clone()
            .or_else(|| {
                self.app_doc_jwt
                    .as_ref()
                    .and_then(|jwt| name_lib::decode_jwt_claim_without_verify(jwt.as_str()).ok())
            })
            .ok_or_else(|| invalid("PikgBuilder requires an app document"))?;
        let (app_doc_object_id, _) = build_named_object_by_json(OBJ_TYPE_APP_DOC, &app_doc_value);

        // 计算 payload digest / size，构造 content_index。
        let mut content_index: BTreeMap<String, PikgContentIndexEntry> = BTreeMap::new();
        for payload in &self.payloads {
            let size = std::fs::metadata(&payload.file_path)
                .map_err(|err| io_err("stat payload", err))?
                .len();
            let digest_hex = sha256_file_hex(&payload.file_path)?;
            let digest = format!("sha256:{digest_hex}");
            content_index.insert(
                digest.clone(),
                PikgContentIndexEntry {
                    sub_pkg_name: payload.sub_pkg_name.clone(),
                    path: preferred_archive_name(&payload.sub_pkg_name),
                    format: "tar.gz".to_string(),
                    size,
                    digest,
                },
            );
        }

        let mut objects = self.attached_objects.clone();
        let mut chunks: BTreeMap<String, (PathBuf, u64, u64)> = BTreeMap::new();
        for (sub_pkg_name, content) in &self.dirs {
            let key = content.root.to_string();
            content_index.insert(
                key.clone(),
                PikgContentIndexEntry {
                    sub_pkg_name: sub_pkg_name.clone(),
                    path: format!("{OBJECTS_PREFIX}{key}.json"),
                    format: PIKG_CONTENT_FORMAT_DIR.to_string(),
                    size: content.total_size,
                    digest: key,
                },
            );
            objects.extend(content.objects.clone());
            chunks.extend(content.chunks.clone());
        }

        let package_meta = PikgPackageMetaFile {
            schema: PIKG_PACKAGE_META_SCHEMA.to_string(),
            app_doc_id: app_doc_object_id.to_string(),
            package_objects: self.package_metas.clone(),
            content_index,
        };

        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|err| io_err("create dest dir", err))?;
        }
        let file = std::fs::File::create(dest).map_err(|err| io_err("create pikg file", err))?;
        let mut writer = zip::ZipWriter::new(file);
        // 固定 entry 时间戳，使同一输入总是得到同一 pikg digest。
        let meta_options = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .last_modified_time(zip::DateTime::default());
        // payload 已是压缩产物，用 stored 避免二次压缩（D1 推荐）。
        let payload_options = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .last_modified_time(zip::DateTime::default())
            .large_file(true);

        if let Some(jwt) = self.app_doc_jwt.as_ref() {
            writer
                .start_file(APPDOC_JWT_ENTRY, meta_options)
                .map_err(|err| io_err("start APPDOC.jwt", err))?;
            writer
                .write_all(jwt.as_bytes())
                .map_err(|err| io_err("write APPDOC.jwt", err))?;
        }
        if self.app_doc_value.is_some() {
            let body = serde_json::to_string_pretty(&app_doc_value)
                .map_err(|err| invalid(format!("serialize app doc: {err}")))?;
            writer
                .start_file(APPDOC_JSON_ENTRY, meta_options)
                .map_err(|err| io_err("start APPDOC.json", err))?;
            writer
                .write_all(body.as_bytes())
                .map_err(|err| io_err("write APPDOC.json", err))?;
        }

        let meta_body = serde_json::to_string_pretty(&package_meta)
            .map_err(|err| invalid(format!("serialize PACKAGE_META.json: {err}")))?;
        writer
            .start_file(PACKAGE_META_ENTRY, meta_options)
            .map_err(|err| io_err("start PACKAGE_META.json", err))?;
        writer
            .write_all(meta_body.as_bytes())
            .map_err(|err| io_err("write PACKAGE_META.json", err))?;

        for payload in &self.payloads {
            let entry_name = preferred_archive_name(&payload.sub_pkg_name);
            writer
                .start_file(entry_name.as_str(), payload_options)
                .map_err(|err| io_err("start payload entry", err))?;
            let mut src = std::fs::File::open(&payload.file_path)
                .map_err(|err| io_err("open payload", err))?;
            std::io::copy(&mut src, &mut writer).map_err(|err| io_err("write payload", err))?;
        }

        for (id, canonical) in &objects {
            writer
                .start_file(format!("{OBJECTS_PREFIX}{id}.json"), meta_options)
                .map_err(|err| io_err("start object entry", err))?;
            writer
                .write_all(canonical.as_bytes())
                .map_err(|err| io_err("write object entry", err))?;
        }
        for (id, (path, offset, length)) in &chunks {
            writer
                .start_file(format!("{CHUNKS_PREFIX}{id}"), payload_options)
                .map_err(|err| io_err("start chunk entry", err))?;
            let mut src = std::fs::File::open(path).map_err(|err| io_err("open chunk source", err))?;
            src.seek(SeekFrom::Start(*offset))
                .map_err(|err| io_err("seek chunk source", err))?;
            let copied = std::io::copy(&mut src.take(*length), &mut writer)
                .map_err(|err| io_err("write chunk entry", err))?;
            if copied != *length {
                return Err(io_err("write chunk entry", format!("{} changed while packing", path.display())));
            }
        }

        writer
            .finish()
            .map_err(|err| io_err("finalize pikg", err))?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// 单元测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AppType, SubPkgDesc};
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use name_lib::DID;
    use package_lib::PackageMeta;
    use std::io::Cursor;
    use uuid::Uuid;

    fn temp_dir(prefix: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pikg-test-{prefix}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn make_tar_gz(dir: &Path, name: &str, inner: &[(&str, &[u8])]) -> PathBuf {
        let path = dir.join(name);
        let file = std::fs::File::create(&path).expect("create tar.gz");
        let encoder = GzEncoder::new(file, Compression::default());
        let mut tar = tar::Builder::new(encoder);
        for (entry_name, bytes) in inner {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, entry_name, Cursor::new(bytes.to_vec()))
                .expect("append tar entry");
        }
        tar.finish().expect("finish tar");
        path
    }

    /// 构造一个结构合法的 (AppDoc, PackageMeta, payload)。
    struct Fixture {
        dir: PathBuf,
        app_doc: AppDoc,
        payload_path: PathBuf,
        meta_value: Value,
    }

    fn build_fixture() -> Fixture {
        let dir = temp_dir("fixture");
        let payload_path = make_tar_gz(&dir, "web-src.tar.gz", &[("index.html", b"hello")]);
        let size = std::fs::metadata(&payload_path).unwrap().len();
        let digest_hex = sha256_file_hex(&payload_path).unwrap();

        let owner = DID::from_str("did:bns:tester").unwrap();
        let mut meta = PackageMeta::new(
            "all.web.demo-web.tester.bns.did",
            "0.1.0",
            "tester",
            &owner,
            None,
        );
        meta.size = size;
        // content = sha256 chunk id，与 payload 一致，供 Verify 交叉校验。
        meta.content = format!("sha256:{digest_hex}");
        let meta_value = serde_json::to_value(&meta).unwrap();
        let (meta_obj_id, _) = build_named_object_by_json(ndn_lib::OBJ_TYPE_PKG, &meta_value);

        let mut web_desc = SubPkgDesc::new("all.web.demo-web.tester.bns.did#0.1.0");
        web_desc.pkg_objid = Some(meta_obj_id);
        let app_doc = AppDoc::builder(AppType::Web, "demo-web", "0.1.0", "tester", &owner)
            .web_pkg(web_desc)
            .build()
            .unwrap();

        Fixture {
            dir,
            app_doc,
            payload_path,
            meta_value,
        }
    }

    async fn build_valid_pikg(fixture: &Fixture) -> PathBuf {
        let dest = fixture.dir.join("demo.pikg");
        let builder = PikgBuilder::new().app_doc(&fixture.app_doc).unwrap();
        let (builder, _meta_id) = builder
            .add_package_meta_value(fixture.meta_value.clone())
            .unwrap();
        let builder = builder
            .add_payload_file("web", fixture.payload_path.clone())
            .unwrap();
        builder.write_to(&dest).await.unwrap();
        dest
    }

    /// 低层 zip 重写：对合法包做定点破坏。
    /// mutate: (entry_name, bytes) -> None 表示删除该 entry，Some 表示替换内容。
    /// extra: 追加 entry（可与已有重名，用于重复 entry 用例）。
    fn rewrite_zip(
        src: &Path,
        dest: &Path,
        mutate: impl FnMut(&str, Vec<u8>) -> Option<Vec<u8>>,
        extra: Vec<(String, Vec<u8>)>,
    ) {
        rewrite_zip_with(src, dest, mutate, extra, false)
    }

    fn rewrite_zip_with(
        src: &Path,
        dest: &Path,
        mut mutate: impl FnMut(&str, Vec<u8>) -> Option<Vec<u8>>,
        extra: Vec<(String, Vec<u8>)>,
        deflate_chunks: bool,
    ) {
        use zip::write::SimpleFileOptions;
        let mut archive = open_archive(&PikgSource::File(src.to_path_buf())).unwrap();
        let out = std::fs::File::create(dest).unwrap();
        let mut writer = zip::ZipWriter::new(out);
        let options_for = |name: &str| {
            let method = if name.starts_with(CHUNKS_PREFIX) && !deflate_chunks {
                zip::CompressionMethod::Stored
            } else {
                zip::CompressionMethod::Deflated
            };
            SimpleFileOptions::default().compression_method(method)
        };
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).unwrap();
            let name = String::from_utf8(entry.name_raw().to_vec()).unwrap();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            match mutate(&name, bytes) {
                Some(new_bytes) => {
                    writer.start_file(name.as_str(), options_for(&name)).unwrap();
                    writer.write_all(&new_bytes).unwrap();
                }
                None => continue,
            }
        }
        for (name, bytes) in extra {
            writer.start_file(name.as_str(), options_for(&name)).unwrap();
            writer.write_all(&bytes).unwrap();
        }
        writer.finish().unwrap();
    }

    fn expect_invalid(result: PikgResult<PikgReader>, needle: &str) {
        match result {
            Ok(_) => panic!("expected InvalidPackage containing `{needle}`"),
            Err(PikgError::InvalidPackage(msg)) => {
                assert!(
                    msg.contains(needle),
                    "expected error containing `{needle}`, got: {msg}"
                );
            }
            Err(other) => panic!("expected InvalidPackage, got: {other}"),
        }
    }

    /// A payload of any size has one chunk id, and the reader accepts it.
    #[test]
    fn a_payload_chunk_id_names_the_whole_file() {
        let dir = temp_dir("payload-chunk-id");
        let path = dir.join("payload.tar.gz");
        std::fs::write(&path, vec![7u8; 1024]).unwrap();
        let digest = sha256_file_hex(&path).unwrap();
        let id = payload_chunk_id(&path, 1024).unwrap();
        assert!(id.starts_with("mix256:"), "{id}");
        let bytes: Vec<u8> = (0..digest.len()).step_by(2).map(|i| u8::from_str_radix(&digest[i..i + 2], 16).unwrap()).collect();
        assert!(chunk_id_matches_content(&id, 1024, &bytes).unwrap());
    }

    /// An `ext_tools` package: one sub-package per platform; the reader verifies it like any other, and the product
    /// refuses to run it, whoever asks.
    #[tokio::test]
    async fn ext_tools_package_reads_and_is_never_admitted() {
        let dir = temp_dir("ext-tools");
        let payload_path = make_tar_gz(&dir, "ext_tools_linux_x86_64.tar.gz", &[("ext-manifest.json", b"{}"), ("bin/demo", b"#!/bin/sh\n")]);
        let owner = DID::from_str("did:bns:tester").unwrap();
        let mut meta = PackageMeta::new("nightly-linux-amd64.ext_tools_linux_x86_64.ext-demo.tester.bns.did", "1.0.0", "tester", &owner, None);
        meta.size = std::fs::metadata(&payload_path).unwrap().len();
        meta.content = format!("sha256:{}", sha256_file_hex(&payload_path).unwrap());
        let meta_value = serde_json::to_value(&meta).unwrap();
        let (meta_obj_id, _) = build_named_object_by_json(ndn_lib::OBJ_TYPE_PKG, &meta_value);
        let mut desc = SubPkgDesc::new("nightly-linux-amd64.ext_tools_linux_x86_64.ext-demo.tester.bns.did#1.0.0");
        desc.pkg_objid = Some(meta_obj_id);
        let platform = crate::ext_tools_platform("linux-x86_64").unwrap();
        let app_doc = AppDoc::builder(AppType::ExtTools, "ext-demo", "1.0.0", "tester", &owner).ext_tools_pkg(platform, desc).build().unwrap();

        let dest = dir.join("ext-demo.pikg");
        let builder = PikgBuilder::new().app_doc(&app_doc).unwrap();
        let (builder, _) = builder.add_package_meta_value(meta_value).unwrap();
        builder.add_payload_file(platform.key, payload_path).unwrap().write_to(&dest).await.unwrap();
        let reader = PikgReader::open(&dest, None).await.unwrap();
        let read = reader.inspection().app_doc.clone();
        assert_eq!(read.get_app_type(), AppType::ExtTools);
        reader.verify_all_contents().await.unwrap();
        for origin in [crate::AdmissionOrigin::User, crate::AdmissionOrigin::Preinstall, crate::AdmissionOrigin::AgentRuntime, crate::AdmissionOrigin::Deployed] {
            assert_eq!(crate::ProductProfile::full().admit_app(&read, origin), Err(crate::AdmissionDenied::ExtToolsPackage));
        }
    }

    /// An `aiws` package (AI Workspace controls): one `aiws` sub-package carrying the bundle; the reader verifies it
    /// like any other and a changed bundle no longer matches its digest.
    #[tokio::test]
    async fn aiws_package_reads_and_tampering_fails() {
        let dir = temp_dir("aiws");
        let payload_path = make_tar_gz(&dir, "aiws.tar.gz", &[("aiws-manifest.json", br#"{"manifest_version":1,"purpose":"aiws","controls":[],"workspace_templates":[]}"#), ("controls/kpi/component.json", b"{}")]);
        let size = std::fs::metadata(&payload_path).unwrap().len();
        let digest_hex = sha256_file_hex(&payload_path).unwrap();
        let owner = DID::from_str("did:bns:tester").unwrap();
        let mut meta = PackageMeta::new("all.aiws.kpi-pack.tester.bns.did", "0.1.0", "tester", &owner, None);
        meta.size = size;
        meta.content = format!("sha256:{digest_hex}");
        let meta_value = serde_json::to_value(&meta).unwrap();
        let (meta_obj_id, _) = build_named_object_by_json(ndn_lib::OBJ_TYPE_PKG, &meta_value);
        let mut desc = SubPkgDesc::new("all.aiws.kpi-pack.tester.bns.did#0.1.0");
        desc.pkg_objid = Some(meta_obj_id);
        let app_doc = AppDoc::builder(AppType::Aiws, "kpi-pack", "0.1.0", "tester", &owner).aiws_pkg(desc.clone()).build().unwrap();
        assert_eq!(app_doc.get_app_type(), AppType::Aiws);
        // an aiws package carries nothing else
        assert!(AppDoc::builder(AppType::Aiws, "kpi-pack", "0.1.0", "tester", &owner).aiws_pkg(desc.clone()).web_pkg(desc.clone()).build().is_err());
        assert!(AppDoc::builder(AppType::Web, "kpi-pack", "0.1.0", "tester", &owner).web_pkg(desc.clone()).aiws_pkg(desc).build().is_err());

        let dest = dir.join("kpi.pikg");
        let builder = PikgBuilder::new().app_doc(&app_doc).unwrap();
        let (builder, _) = builder.add_package_meta_value(meta_value).unwrap();
        builder.add_payload_file("aiws", payload_path).unwrap().write_to(&dest).await.unwrap();
        let reader = PikgReader::open(&dest, None).await.unwrap();
        assert_eq!(reader.inspection().app_doc.get_app_type(), AppType::Aiws);
        reader.verify_all_contents().await.unwrap();

        let tampered = dir.join("tampered.pikg");
        rewrite_zip(&dest, &tampered, |name, bytes| {
            if name.ends_with(".tar.gz") {
                let mut changed = bytes;
                let last = changed.len() - 1;
                changed[last] ^= 0xff;
                Some(changed)
            } else {
                Some(bytes)
            }
        }, vec![]);
        let failed = match PikgReader::open(&tampered, None).await {
            Err(_) => true,
            Ok(reader) => reader.verify_all_contents().await.is_err(),
        };
        assert!(failed, "a tampered aiws payload must not verify");
    }

    #[tokio::test]
    async fn valid_partial_pikg_roundtrip() {
        let fixture = build_fixture();
        let pikg_path = build_valid_pikg(&fixture).await;

        let reader = PikgReader::open(&pikg_path, None).await.unwrap();
        let inspection = reader.inspection();
        assert_eq!(
            inspection.app_doc.app_did().to_string(),
            "did:bns:demo-web.tester"
        );
        assert_eq!(inspection.app_doc_object_id.obj_type, OBJ_TYPE_APP_DOC);
        assert!(inspection.signature.is_none());
        assert!(inspection.signed_app_doc_jwt.is_none());
        assert_eq!(inspection.package_meta.content_index.len(), 1);

        // Verify 级全量校验通过（含 PackageMeta chunk 交叉核对）。
        reader.verify_all_contents().await.unwrap();

        // Object provider：按 ObjId 取回 Package Meta。
        let meta_id = inspection
            .app_doc
            .pkg_list
            .web
            .as_ref()
            .unwrap()
            .pkg_objid
            .clone()
            .unwrap();
        let body = reader.read_object(&meta_id).await.unwrap().unwrap();
        let parsed: PackageMeta = serde_json::from_str(&body).unwrap();
        assert_eq!(parsed.version, "0.1.0");
        reader.verify_content(&parsed.content).await.unwrap();
        reader
            .verify_package_archive(&parsed.content)
            .await
            .unwrap();

        // 未知对象返回 None（不报错）。
        let missing = ObjId::new_by_raw("pkg".to_string(), vec![9u8; 32]);
        assert!(reader.read_object(&missing).await.unwrap().is_none());

        let _ = std::fs::remove_dir_all(&fixture.dir);
    }

    fn test_signer() -> (String, String, String) {
        let (pem, jwk) = name_lib::generate_ed25519_key_pair();
        let x = jwk["x"].as_str().unwrap().to_string();
        ("did:web:publisher.example".to_string(), pem, x)
    }

    async fn write_with(fixture: &Fixture, name: &str, jwt: Option<String>, json: bool) -> PathBuf {
        let path = fixture.dir.join(name);
        let mut builder = PikgBuilder::new();
        if json {
            builder = builder.app_doc(&fixture.app_doc).unwrap();
        }
        if let Some(jwt) = jwt {
            builder = builder.app_doc_jwt(jwt);
        }
        let (builder, _) = builder
            .add_package_meta_value(fixture.meta_value.clone())
            .unwrap();
        builder
            .add_payload_file("web", fixture.payload_path.clone())
            .unwrap()
            .write_to(&path)
            .await
            .unwrap();
        path
    }

    /// A JWS over `claims` with a hand-made header, signed by `pem`.
    fn raw_jws(header: &str, claims: &Value, pem: &str) -> String {
        use ed25519_dalek::pkcs8::DecodePrivateKey;
        use ed25519_dalek::Signer;
        let key = ed25519_dalek::SigningKey::from_pkcs8_pem(pem).unwrap();
        let input = format!(
            "{}.{}",
            base64_url_encode(header.as_bytes()),
            base64_url_encode(serde_json::to_string(claims).unwrap().as_bytes())
        );
        let signature = key.sign(input.as_bytes());
        format!("{input}.{}", base64_url_encode(&signature.to_bytes()))
    }

    #[tokio::test]
    async fn signed_appdoc_verifies_and_keeps_the_object_id() {
        let fixture = build_fixture();
        let (did, pem, x) = test_signer();
        let unsigned = PikgReader::open(&build_valid_pikg(&fixture).await, None)
            .await
            .unwrap();

        let signed_path = fixture.dir.join("signed.pikg");
        let (builder, _) = PikgBuilder::new()
            .app_doc(&fixture.app_doc)
            .unwrap()
            .sign(&did, &pem)
            .unwrap()
            .add_package_meta_value(fixture.meta_value.clone())
            .unwrap();
        builder
            .add_payload_file("web", fixture.payload_path.clone())
            .unwrap()
            .write_to(&signed_path)
            .await
            .unwrap();

        let mut archive = open_archive(&PikgSource::File(signed_path.clone())).unwrap();
        let entry_names = (0..archive.len())
            .map(|index| archive.by_index(index).unwrap().name().to_string())
            .collect::<Vec<_>>();
        assert!(entry_names.iter().any(|name| name == APPDOC_JWT_ENTRY));
        assert!(entry_names.iter().any(|name| name == APPDOC_JSON_ENTRY));

        let reader = PikgReader::open(&signed_path, None).await.unwrap();
        let inspection = reader.inspection();
        let signature = inspection.signature.clone().unwrap();
        assert_eq!(signature.signer_did, did);
        assert_eq!(signature.public_key, x);
        assert_eq!(
            inspection.app_doc_object_id,
            unsigned.inspection().app_doc_object_id
        );
        assert_ne!(inspection.pikg_digest, unsigned.inspection().pikg_digest);
        let jwt = inspection.signed_app_doc_jwt.clone().unwrap();
        let value = serde_json::to_value(&fixture.app_doc).unwrap();
        assert_eq!(jwt, sign_app_doc_jwt(&value, &did, &pem).unwrap());

        // the JWT alone is enough
        let jwt_only = write_with(&fixture, "jwt-only.pikg", Some(jwt.clone()), false).await;
        let reader = PikgReader::open(&jwt_only, None).await.unwrap();
        assert_eq!(reader.inspection().signature.as_ref().unwrap().signer_did, did);
        assert_eq!(
            reader.inspection().app_doc_object_id,
            unsigned.inspection().app_doc_object_id
        );

        // 旧 entry 名不再兼容，也不能在 APPDOC.json 存在时静默降级。
        let legacy_path = fixture.dir.join("legacy-wt.pikg");
        rewrite_zip(
            &signed_path,
            &legacy_path,
            |name, bytes| {
                if name == APPDOC_JWT_ENTRY {
                    None
                } else {
                    Some(bytes)
                }
            },
            vec![(LEGACY_APPDOC_WT_ENTRY.to_string(), jwt.into_bytes())],
        );
        expect_invalid(
            PikgReader::open(&legacy_path, None).await,
            "legacy APPDOC.wt entry is not supported",
        );

        let _ = std::fs::remove_dir_all(&fixture.dir);
    }

    #[tokio::test]
    async fn bad_signatures_are_rejected() {
        let fixture = build_fixture();
        let (did, pem, x) = test_signer();
        let value = serde_json::to_value(&fixture.app_doc).unwrap();
        let jwt = sign_app_doc_jwt(&value, &did, &pem).unwrap();

        // a flipped signature byte
        let mut parts: Vec<String> = jwt.split('.').map(str::to_string).collect();
        let mut signature = base64url_decode(&parts[2]).unwrap();
        signature[0] ^= 0x01;
        parts[2] = base64_url_encode(&signature);
        let path = write_with(&fixture, "bad-sig.pikg", Some(parts.join(".")), true).await;
        expect_invalid(PikgReader::open(&path, None).await, "signature does not verify");

        // the claims changed after signing
        let mut parts: Vec<String> = jwt.split('.').map(str::to_string).collect();
        let mut claims = value.clone();
        claims["show_name"] = Value::String("Changed".to_string());
        parts[1] = base64_url_encode(serde_json::to_string(&claims).unwrap().as_bytes());
        let path = write_with(&fixture, "changed-claims.pikg", Some(parts.join(".")), false).await;
        expect_invalid(PikgReader::open(&path, None).await, "signature does not verify");

        // signed with another key than the one in the header
        let (_, other_pem, _) = test_signer();
        let header = format!(
            r#"{{"alg":"EdDSA","jwk":{{"crv":"Ed25519","kty":"OKP","x":"{x}"}},"kid":"{did}"}}"#
        );
        let path = write_with(&fixture, "other-key.pikg", Some(raw_jws(&header, &value, &other_pem)), true).await;
        expect_invalid(PikgReader::open(&path, None).await, "signature does not verify");

        // no jwk, a kid that is no DID, another alg, a key of another curve
        for (header, needle) in [
            (format!(r#"{{"alg":"EdDSA","kid":"{did}"}}"#), "jwk is missing"),
            (
                format!(r#"{{"alg":"EdDSA","jwk":{{"crv":"Ed25519","kty":"OKP","x":"{x}"}},"kid":"publisher"}}"#),
                "kid must be the signer DID",
            ),
            (
                format!(r#"{{"alg":"ES256","jwk":{{"crv":"Ed25519","kty":"OKP","x":"{x}"}},"kid":"{did}"}}"#),
                "alg must be EdDSA",
            ),
            (
                format!(r#"{{"alg":"EdDSA","jwk":{{"crv":"X25519","kty":"OKP","x":"{x}"}},"kid":"{did}"}}"#),
                "Ed25519 OKP",
            ),
        ] {
            let path = write_with(&fixture, "bad-header.pikg", Some(raw_jws(&header, &value, &pem)), true).await;
            expect_invalid(PikgReader::open(&path, None).await, needle);
        }

        // not a JWS at all
        let path = write_with(&fixture, "garbage.pikg", Some("not-a-jwt".to_string()), true).await;
        expect_invalid(PikgReader::open(&path, None).await, "APPDOC.jwt signature");

        let _ = std::fs::remove_dir_all(&fixture.dir);
    }

    #[tokio::test]
    async fn named_store_source_reads_and_checks_the_digest() {

        let fixture = build_fixture();
        let pikg_path = build_valid_pikg(&fixture).await;
        let store = test_store(&fixture.dir.join("store")).await;
        let obj_id = store_pikg(&store, &pikg_path).await;
        let local = PikgReader::open(&pikg_path, None).await.unwrap();
        let digest = local.pikg_digest().to_string();

        // 原文件被替换不影响已入库的不可变对象（TOCTOU 防护）。
        std::fs::write(&pikg_path, b"tampered").unwrap();
        let reader = PikgReader::open_named(store.clone(), &obj_id, Some(&digest))
            .await
            .unwrap();
        assert_eq!(
            reader.inspection().app_doc_object_id,
            local.inspection().app_doc_object_id
        );
        reader.verify_all_contents().await.unwrap();
        let content = reader
            .inspection()
            .bundled_content_digests()
            .next()
            .unwrap()
            .to_string();
        reader.verify_package_archive(&content).await.unwrap();

        let result = PikgReader::open_named(store.clone(), &obj_id, Some(&"0".repeat(64))).await;
        assert!(matches!(result, Err(PikgError::InvalidPackage(_))));
        let chunk = ObjId::new(&{
            let body = store.get_object(&obj_id).await.unwrap();
            ndn_lib::load_named_obj::<FileObject>(&body)
                .unwrap()
                .content
        })
        .unwrap();
        assert!(PikgReader::open_named(store, &chunk, None).await.is_err());

        let _ = std::fs::remove_dir_all(&fixture.dir);
    }

    #[tokio::test]
    async fn rejects_non_zip_and_missing_appdoc() {
        let dir = temp_dir("bad-magic");
        let not_zip = dir.join("fake.pikg");
        std::fs::write(&not_zip, b"this is not a zip file").unwrap();
        expect_invalid(PikgReader::open(&not_zip, None).await, "magic");

        // 有效 zip 但没有 APPDOC。
        let empty_zip = dir.join("empty.pikg");
        {
            use zip::write::SimpleFileOptions;
            let file = std::fs::File::create(&empty_zip).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            writer
                .start_file("assets/readme.txt", SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"hi").unwrap();
            writer.finish().unwrap();
        }
        expect_invalid(PikgReader::open(&empty_zip, None).await, "APPDOC");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn rejects_path_traversal_and_symlink_entries() {
        let fixture = build_fixture();
        let pikg_path = build_valid_pikg(&fixture).await;

        // `..` 穿越。
        let bad = fixture.dir.join("traversal.pikg");
        rewrite_zip(
            &pikg_path,
            &bad,
            |_, bytes| Some(bytes),
            vec![("../escape.txt".to_string(), b"boom".to_vec())],
        );
        expect_invalid(PikgReader::open(&bad, None).await, "traversal");

        // 绝对路径。
        let bad = fixture.dir.join("absolute.pikg");
        rewrite_zip(
            &pikg_path,
            &bad,
            |_, bytes| Some(bytes),
            vec![("/etc/passwd".to_string(), b"boom".to_vec())],
        );
        expect_invalid(PikgReader::open(&bad, None).await, "absolute");

        // 反斜杠。
        let bad = fixture.dir.join("backslash.pikg");
        rewrite_zip(
            &pikg_path,
            &bad,
            |_, bytes| Some(bytes),
            vec![("a\\b.txt".to_string(), b"boom".to_vec())],
        );
        expect_invalid(PikgReader::open(&bad, None).await, "separators");

        // symlink entry。
        let bad = fixture.dir.join("symlink.pikg");
        {
            use zip::write::SimpleFileOptions;
            let mut archive = open_archive(&PikgSource::File(pikg_path.clone())).unwrap();
            let out = std::fs::File::create(&bad).unwrap();
            let mut writer = zip::ZipWriter::new(out);
            let options = SimpleFileOptions::default();
            for index in 0..archive.len() {
                let mut entry = archive.by_index(index).unwrap();
                let name = String::from_utf8(entry.name_raw().to_vec()).unwrap();
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).unwrap();
                writer.start_file(name.as_str(), options).unwrap();
                writer.write_all(&bytes).unwrap();
            }
            writer
                .add_symlink("evil-link", "/etc/passwd", options)
                .unwrap();
            writer.finish().unwrap();
        }
        expect_invalid(PikgReader::open(&bad, None).await, "symlink");

        let _ = std::fs::remove_dir_all(&fixture.dir);
    }

    #[tokio::test]
    async fn rejects_duplicate_entries() {
        let fixture = build_fixture();
        let pikg_path = build_valid_pikg(&fixture).await;

        // zip writer 自身拒绝重名，改为字节级补丁：先加一个同长度的占位
        // entry `APPDOC.jsoX`，再把它的名字（local header + central dir 两处）
        // 改写成 `APPDOC.json`，构造真正的重复 entry。
        let bad = fixture.dir.join("dup.pikg");
        rewrite_zip(
            &pikg_path,
            &bad,
            |_, bytes| Some(bytes),
            vec![("APPDOC.jsoX".to_string(), b"{}".to_vec())],
        );
        let mut bytes = std::fs::read(&bad).unwrap();
        let needle = b"APPDOC.jsoX";
        let replacement = b"APPDOC.json";
        let mut start = 0usize;
        let mut patched = 0;
        while let Some(pos) = bytes[start..]
            .windows(needle.len())
            .position(|window| window == needle)
        {
            let at = start + pos;
            bytes[at..at + needle.len()].copy_from_slice(replacement);
            start = at + needle.len();
            patched += 1;
        }
        assert!(patched >= 2, "expected name in local header + central dir");
        std::fs::write(&bad, &bytes).unwrap();

        expect_invalid(PikgReader::open(&bad, None).await, "duplicate");

        let _ = std::fs::remove_dir_all(&fixture.dir);
    }

    #[tokio::test]
    async fn rejects_appdoc_pair_mismatch_and_schema_violations() {
        let fixture = build_fixture();
        let pikg_path = build_valid_pikg(&fixture).await;

        // 双 APPDOC 不一致：.jwt claims 是另一个文档。
        let other_owner = DID::from_str("did:bns:other").unwrap();
        let other_doc = AppDoc::builder(AppType::Web, "other-app", "9.9.9", "other", &other_owner)
            .web_pkg(
                SubPkgDesc::new("all.web.other-app.other.bns.did#9.9.9")
                    .package_meta_object_id(ObjId::new_by_raw("pkg".to_string(), vec![9; 32])),
            )
            .build()
            .unwrap();
        let other_value = serde_json::to_value(&other_doc).unwrap();
        let (did, pem, _) = test_signer();
        let fake_jwt = sign_app_doc_jwt(&other_value, &did, &pem).unwrap();

        let bad = fixture.dir.join("pair-mismatch.pikg");
        rewrite_zip(
            &pikg_path,
            &bad,
            |_, bytes| Some(bytes),
            vec![(APPDOC_JWT_ENTRY.to_string(), fake_jwt.into_bytes())],
        );
        expect_invalid(
            PikgReader::open(&bad, None).await,
            "different canonical documents",
        );

        // @schema 错误。
        let bad = fixture.dir.join("bad-schema.pikg");
        rewrite_zip(
            &pikg_path,
            &bad,
            |name, bytes| {
                if name == PACKAGE_META_ENTRY {
                    let mut value: Value = serde_json::from_slice(&bytes).unwrap();
                    value["@schema"] = Value::String("buckyos.pikg.package-meta.v999".to_string());
                    Some(serde_json::to_vec(&value).unwrap())
                } else {
                    Some(bytes)
                }
            },
            vec![],
        );
        expect_invalid(PikgReader::open(&bad, None).await, "@schema");

        // app_doc_id 不一致。
        let bad = fixture.dir.join("bad-appdoc-id.pikg");
        rewrite_zip(
            &pikg_path,
            &bad,
            |name, bytes| {
                if name == PACKAGE_META_ENTRY {
                    let mut value: Value = serde_json::from_slice(&bytes).unwrap();
                    value["app_doc_id"] = Value::String(format!("appdoc:{}", "00".repeat(32)));
                    Some(serde_json::to_vec(&value).unwrap())
                } else {
                    Some(bytes)
                }
            },
            vec![],
        );
        expect_invalid(PikgReader::open(&bad, None).await, "app_doc_id");

        let _ = std::fs::remove_dir_all(&fixture.dir);
    }

    #[tokio::test]
    async fn rejects_package_meta_objid_size_and_digest_corruption() {
        let fixture = build_fixture();
        let pikg_path = build_valid_pikg(&fixture).await;

        // Package Meta 内容被改（key 不再匹配重算 ObjId）。
        let bad = fixture.dir.join("bad-meta-objid.pikg");
        rewrite_zip(
            &pikg_path,
            &bad,
            |name, bytes| {
                if name == PACKAGE_META_ENTRY {
                    let mut value: Value = serde_json::from_slice(&bytes).unwrap();
                    let objects = value["package_objects"].as_object_mut().unwrap();
                    for (_, meta) in objects.iter_mut() {
                        meta["version"] = Value::String("6.6.6".to_string());
                    }
                    Some(serde_json::to_vec(&value).unwrap())
                } else {
                    Some(bytes)
                }
            },
            vec![],
        );
        expect_invalid(PikgReader::open(&bad, None).await, "recomputed obj id");

        // content_index size 撒谎（结构校验就应抓到，zip declared 不一致）。
        let bad = fixture.dir.join("bad-size.pikg");
        rewrite_zip(
            &pikg_path,
            &bad,
            |name, bytes| {
                if name == PACKAGE_META_ENTRY {
                    let mut value: Value = serde_json::from_slice(&bytes).unwrap();
                    let index = value["content_index"].as_object_mut().unwrap();
                    for (_, entry) in index.iter_mut() {
                        entry["size"] = Value::from(123456u64);
                    }
                    Some(serde_json::to_vec(&value).unwrap())
                } else {
                    Some(bytes)
                }
            },
            vec![],
        );
        expect_invalid(PikgReader::open(&bad, None).await, "size mismatch");

        // payload 内容被换：结构校验过（size 相同），Verify 必须抓 digest。
        let bad = fixture.dir.join("bad-digest.pikg");
        {
            let payload_size = std::fs::metadata(&fixture.payload_path).unwrap().len();
            let mut replaced = vec![0u8; payload_size as usize];
            replaced[0] = 0xAA;
            rewrite_zip(
                &pikg_path,
                &bad,
                move |name, bytes| {
                    if name == "web.tar.gz" {
                        Some(replaced.clone())
                    } else {
                        Some(bytes)
                    }
                },
                vec![],
            );
        }
        let reader = PikgReader::open(&bad, None).await.unwrap();
        let digest = reader
            .inspection()
            .bundled_content_digests()
            .next()
            .unwrap()
            .to_string();
        let err = reader.verify_content(&digest).await.unwrap_err();
        assert!(err.to_string().contains("digest mismatch"), "{err}");

        // 缺 entry：content_index 指向不存在的路径。
        let bad = fixture.dir.join("missing-entry.pikg");
        rewrite_zip(
            &pikg_path,
            &bad,
            |name, bytes| {
                if name == "web.tar.gz" {
                    None // 删除 payload
                } else {
                    Some(bytes)
                }
            },
            vec![],
        );
        expect_invalid(PikgReader::open(&bad, None).await, "does not exist");

        let _ = std::fs::remove_dir_all(&fixture.dir);
    }

    /// The ZIP itself (T0-10): trailing bytes, other disks, other compression methods, a local header that says
    /// something else than the central directory.
    #[tokio::test]
    async fn rejects_zip_structure_tricks() {
        let fixture = build_fixture();
        let pikg_path = build_valid_pikg(&fixture).await;
        let bytes = std::fs::read(&pikg_path).unwrap();
        let eocd = bytes.windows(4).rposition(|window| window == EOCD_SIG).unwrap();
        let write = |name: &str, bytes: &[u8]| {
            let path = fixture.dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };

        let mut trailing = bytes.clone();
        trailing.extend_from_slice(b"junk");
        expect_invalid(PikgReader::open(&write("trailing.pikg", &trailing), None).await, "trailing data");

        let mut disks = bytes.clone();
        disks[eocd + 4] = 1;
        expect_invalid(PikgReader::open(&write("disks.pikg", &disks), None).await, "multi-disk");

        let mut counts = bytes.clone();
        counts[eocd + 8] = counts[eocd + 8].wrapping_add(1);
        expect_invalid(PikgReader::open(&write("counts.pikg", &counts), None).await, "counts disagree");

        // PACKAGE_META.json is deflated: say method 12 in both headers
        let mut method = bytes.clone();
        let name = PACKAGE_META_ENTRY.as_bytes();
        let mut patched = 0;
        for at in 0..method.len() - 4 {
            if method[at..at + 4] == ZIP_LOCAL_MAGIC && method.get(at + 30..at + 30 + name.len()) == Some(name) {
                method[at + 8] = 12;
                patched += 1;
            }
            if method[at..at + 4] == CENTRAL_DIR_SIG && method.get(at + 46..at + 46 + name.len()) == Some(name) {
                method[at + 10] = 12;
                patched += 1;
            }
        }
        assert_eq!(patched, 2);
        expect_invalid(PikgReader::open(&write("method.pikg", &method), None).await, "compression method");

        let mut local_name = bytes.clone();
        let at = local_name.windows(name.len()).position(|window| window == name).unwrap();
        local_name[at] = b'Q';
        expect_invalid(PikgReader::open(&write("local-name.pikg", &local_name), None).await, "disagrees");

        let _ = std::fs::remove_dir_all(&fixture.dir);
    }

    #[tokio::test]
    async fn rejects_metadata_bomb() {
        let fixture = build_fixture();
        let pikg_path = build_valid_pikg(&fixture).await;

        // APPDOC.json 超过 1MiB。
        let bad = fixture.dir.join("appdoc-bomb.pikg");
        let mut huge =
            serde_json::to_vec(&serde_json::to_value(&fixture.app_doc).unwrap()).unwrap();
        huge.extend(std::iter::repeat(b' ').take((PIKG_MAX_APPDOC_BYTES + 10) as usize));
        rewrite_zip(
            &pikg_path,
            &bad,
            move |name, bytes| {
                if name == APPDOC_JSON_ENTRY {
                    Some(huge.clone())
                } else {
                    Some(bytes)
                }
            },
            vec![],
        );
        expect_invalid(PikgReader::open(&bad, None).await, "exceeds");

        let _ = std::fs::remove_dir_all(&fixture.dir);
    }

    #[tokio::test]
    async fn copy_content_streams_and_validates() {
        let fixture = build_fixture();
        let pikg_path = build_valid_pikg(&fixture).await;
        let reader = PikgReader::open(&pikg_path, None).await.unwrap();
        let digest = reader
            .inspection()
            .bundled_content_digests()
            .next()
            .unwrap()
            .to_string();

        let dest = fixture.dir.join("materialized/web.tar.gz");
        reader.copy_content_to_file(&digest, &dest).await.unwrap();
        let copied_digest = sha256_file_hex(&dest).unwrap();
        assert_eq!(format!("sha256:{copied_digest}"), digest);

        let _ = std::fs::remove_dir_all(&fixture.dir);
    }

    #[test]
    fn package_archive_rejects_absolute_parent_and_link_entries() {
        fn archive_with_raw_entry(name: &str) -> Vec<u8> {
            let encoder = GzEncoder::new(Vec::new(), Compression::default());
            let mut builder = tar::Builder::new(encoder);
            let mut header = tar::Header::new_gnu();
            header.set_size(1);
            header.set_mode(0o644);
            header.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
            header.set_cksum();
            builder.append(&header, Cursor::new([1u8])).unwrap();
            let encoder = builder.into_inner().unwrap();
            encoder.finish().unwrap()
        }

        for name in ["/escape", "../escape", "C:/escape", "dir\\escape", "./index.html", "a//b", "a/./b"] {
            let archive = archive_with_raw_entry(name);
            assert!(validate_package_archive(Cursor::new(archive)).is_err(), "{name}");
        }
        assert!(validate_package_archive(Cursor::new(archive_with_raw_entry("a/b"))).is_ok());

        let encoder = GzEncoder::new(Vec::new(), Compression::default());
        let mut builder = tar::Builder::new(encoder);
        for _ in 0..2 {
            let mut header = tar::Header::new_gnu();
            header.set_size(1);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, "twice.txt", Cursor::new([1u8])).unwrap();
        }
        let archive = builder.into_inner().unwrap().finish().unwrap();
        let err = validate_package_archive(Cursor::new(archive)).unwrap_err();
        assert!(err.to_string().contains("twice"), "{err}");

        let encoder = GzEncoder::new(Vec::new(), Compression::default());
        let mut builder = tar::Builder::new(encoder);
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        header.set_mode(0o777);
        header.set_cksum();
        builder
            .append_link(&mut header, "escape", "../../outside")
            .unwrap();
        let encoder = builder.into_inner().unwrap();
        let archive = encoder.finish().unwrap();
        assert!(validate_package_archive(Cursor::new(archive)).is_err());
    }

    #[test]
    fn sub_pkg_name_rules() {
        assert!(validate_sub_pkg_name("amd64_docker_image").is_ok());
        assert!(validate_sub_pkg_name("web").is_ok());
        assert!(validate_sub_pkg_name("model.v1-x").is_ok());
        assert!(validate_sub_pkg_name("..").is_err());
        assert!(validate_sub_pkg_name("a/b").is_err());
        assert!(validate_sub_pkg_name("a\\b").is_err());
        assert!(validate_sub_pkg_name("").is_err());
        assert!(validate_sub_pkg_name("中文名").is_err());
    }

    async fn test_store(path: &Path) -> NamedDataMgr {
        use named_store::{NamedLocalStore, StoreLayout, StoreTarget};
        let local = NamedLocalStore::get_named_store_by_path(path.to_path_buf())
            .await
            .unwrap();
        let store_id = local.store_id().to_string();
        let store = NamedDataMgr::new();
        store
            .register_store(std::sync::Arc::new(tokio::sync::Mutex::new(local)))
            .await;
        store
            .add_layout(StoreLayout::new(
                1,
                vec![StoreTarget {
                    store_id,
                    device_did: String::new(),
                    capacity: None,
                    used: None,
                    readonly: false,
                    enabled: true,
                    weight: 1,
                }],
                0,
                0,
            ))
            .await;
        store
    }

    async fn store_pikg(store: &NamedDataMgr, path: &Path) -> ObjId {
        use ndn_lib::StoreMode;
        use ndn_toolkit::{cacl_file_object, CheckMode};
        let (_, obj_id, _) = cacl_file_object(
            Some(store),
            path,
            &FileObject::default(),
            true,
            &CheckMode::ByFullHash,
            StoreMode::StoreInNamedMgr,
            None,
        )
        .await
        .unwrap();
        obj_id
    }

    fn mix_chunk(bytes: &[u8]) -> ChunkId {
        ChunkId::from_mix_hash_result(bytes.len() as u64, &Sha256::digest(bytes), ChunkType::Mix256)
    }

    /// An aiws bundle tree, plus `big.bin` ("hello world") stored as a chunk list of two chunks.
    fn aiws_dir_content(dir: &Path, html: bool) -> PikgDirContent {
        let root = dir.join("tree");
        std::fs::create_dir_all(root.join("controls/kpi")).unwrap();
        let kind = if html { "html" } else { "declarative" };
        std::fs::write(
            root.join("aiws-manifest.json"),
            format!(r#"{{"manifest_version":5,"purpose":"aiws","controls":[{{"dir":"controls/kpi/","kind":"{kind}"}}],"workspace_templates":[]}}"#),
        )
        .unwrap();
        std::fs::write(root.join("controls/kpi/component.json"), b"{}").unwrap();
        std::fs::write(root.join("controls/kpi/index.html"), b"<p>kpi</p>").unwrap();
        std::fs::write(root.join("empty.txt"), b"").unwrap();
        let mut content = PikgDirContent::from_local_dir(&root, "aiws").unwrap();

        let mut list = Vec::new();
        for (index, part) in [&b"hello "[..], &b"world"[..]].iter().enumerate() {
            let path = dir.join(format!("part{index}"));
            std::fs::write(&path, part).unwrap();
            let chunk = mix_chunk(part);
            content
                .chunks
                .insert(chunk.to_string(), (path, 0, part.len() as u64));
            list.push(Value::String(chunk.to_string()));
        }
        let (list_id, list_text) = canonical_object(ndn_lib::OBJ_TYPE_CHUNK_LIST, &Value::Array(list)).unwrap();
        content.objects.insert(list_id.to_string(), list_text);
        let file = FileObject::new("big.bin".to_string(), 11, list_id.to_string());
        let (file_id, file_text) =
            canonical_object(ndn_lib::OBJ_TYPE_FILE, &serde_json::to_value(&file).unwrap()).unwrap();
        content.objects.insert(file_id.to_string(), file_text);

        let old_root = content.root.to_string();
        let mut root_value: Value = serde_json::from_str(&content.objects.remove(&old_root).unwrap()).unwrap();
        root_value["body"]["big.bin"] = Value::String(file_id.to_string());
        for field in ["total_size", "file_size"] {
            root_value[field] = Value::from(root_value[field].as_u64().unwrap() + 11);
        }
        root_value["file_count"] = Value::from(root_value["file_count"].as_u64().unwrap() + 1);
        let (root_id, root_text) = canonical_object(ndn_lib::OBJ_TYPE_DIR, &root_value).unwrap();
        content.objects.insert(root_id.to_string(), root_text);
        content.root = root_id;
        content.total_size += 11;
        content
    }

    async fn build_dir_pikg(dir: &Path, name: &str, app_type: AppType, content: &PikgDirContent) -> PathBuf {
        let owner = DID::from_str("did:bns:tester").unwrap();
        let sub = if app_type == AppType::Aiws { "aiws" } else { "web" };
        let mut meta = PackageMeta::new(&format!("all.{sub}.dir-pack.tester.bns.did"), "0.1.0", "tester", &owner, None);
        meta.size = content.total_size;
        meta.content = content.root.to_string();
        let meta_value = serde_json::to_value(&meta).unwrap();
        let (meta_obj_id, _) = build_named_object_by_json(ndn_lib::OBJ_TYPE_PKG, &meta_value);
        let mut desc = SubPkgDesc::new(&format!("all.{sub}.dir-pack.tester.bns.did#0.1.0"));
        desc.pkg_objid = Some(meta_obj_id);
        let builder = AppDoc::builder(app_type, "dir-pack", "0.1.0", "tester", &owner);
        let app_doc = if app_type == AppType::Aiws { builder.aiws_pkg(desc) } else { builder.web_pkg(desc) }
            .build()
            .unwrap();
        let path = dir.join(name);
        let (builder, _) = PikgBuilder::new()
            .app_doc(&app_doc)
            .unwrap()
            .add_package_meta_value(meta_value)
            .unwrap();
        builder
            .add_dir_content(sub, content.clone())
            .unwrap()
            .write_to(&path)
            .await
            .unwrap();
        path
    }

    /// A `model` App is installed by its identifier only: a `.pikg` carrying a model AppDoc is refused.
    #[tokio::test]
    async fn a_model_app_doc_in_a_pikg_is_rejected() {
        let dir = temp_dir("model-pikg");
        let tree = dir.join("weights");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join("tiny.gguf"), b"GGUF tiny weights").unwrap();
        let content = PikgDirContent::from_local_dir(&tree, crate::MODEL_SUB_PKG_KEY).unwrap();
        let owner = DID::from_str("did:bns:buckyos").unwrap();
        let mut meta = PackageMeta::new("all.model.tiny-q8-0.buckyos.bns.did", "1.0.0", "buckyos", &owner, None);
        meta.size = content.total_size;
        meta.content = content.root.to_string();
        let meta_value = serde_json::to_value(&meta).unwrap();
        let (meta_obj_id, _) = build_named_object_by_json(ndn_lib::OBJ_TYPE_PKG, &meta_value);
        let mut desc = SubPkgDesc::new("all.model.tiny-q8-0.buckyos.bns.did#1.0.0");
        desc.pkg_objid = Some(meta_obj_id);
        let app_doc = AppDoc::builder(AppType::Model, "tiny-q8-0", "1.0.0", "buckyos", &owner)
            .other_pkg(crate::MODEL_SUB_PKG_KEY, desc)
            .build()
            .unwrap();
        let path = dir.join("model.pikg");
        let (builder, _) = PikgBuilder::new().app_doc(&app_doc).unwrap().add_package_meta_value(meta_value).unwrap();
        builder.add_dir_content(crate::MODEL_SUB_PKG_KEY, content).unwrap().write_to(&path).await.unwrap();
        expect_invalid(PikgReader::open(&path, None).await, "has no .pikg file");
    }

    #[tokio::test]
    async fn dir_sub_package_roundtrip() {
        let dir = temp_dir("dir-form");
        let content = aiws_dir_content(&dir, true);
        let path = build_dir_pikg(&dir, "dir.pikg", AppType::Aiws, &content).await;

        let reader = PikgReader::open(&path, None).await.unwrap();
        let root = content.root.to_string();
        let entry = reader.inspection().content_entry(&root).unwrap().clone();
        assert_eq!(entry.format, PIKG_CONTENT_FORMAT_DIR);
        assert_eq!(entry.path, format!("objects/{root}.json"));
        assert_eq!(entry.size, content.total_size);
        assert!(reader.is_dir_content("aiws"));
        assert!(reader.attached_object_ids().is_empty());
        reader.verify_all_contents().await.unwrap();
        reader.verify_package_archive(&root).await.unwrap();
        assert!(reader.copy_content_to_file(&root, &dir.join("out")).await.is_err());

        let files: Vec<String> = reader.dir_files("aiws").unwrap().into_iter().map(|file| file.path).collect();
        assert_eq!(
            files,
            ["aiws-manifest.json", "big.bin", "controls/kpi/component.json", "controls/kpi/index.html", "empty.txt"]
        );
        let read = |name: &'static str| reader.read_payload_file("aiws", name);
        assert_eq!(read("big.bin").await.unwrap().unwrap(), b"hello world");
        assert_eq!(read("./controls/kpi/index.html").await.unwrap().unwrap(), b"<p>kpi</p>");
        assert_eq!(read("empty.txt").await.unwrap().unwrap(), b"");
        assert!(read("controls").await.unwrap().is_none());
        assert!(read("missing.txt").await.unwrap().is_none());

        assert!(crate::pikg_trust::aiws_has_html_controls(&reader).await);
        let trust = crate::pikg_trust::assess_reader(&reader, crate::pikg_trust::PikgSourceKind::ZoneFile, "devtest", crate::PikgActorKind::Admin)
            .await
            .unwrap();
        assert_eq!(trust.security_level, crate::pikg_trust::PikgSecurityLevel::Unsigned);
        assert_eq!(trust.content_class, crate::pikg_trust::PikgContentClass::SandboxedCode);
        assert_eq!(trust.risk_level, crate::pikg_trust::PikgRiskLevel::Medium);
        let by_agent = crate::pikg_trust::assess_reader(&reader, crate::pikg_trust::PikgSourceKind::ZoneFile, "devtest", crate::PikgActorKind::Agent)
            .await
            .unwrap();
        assert_eq!((by_agent.risk_level, by_agent.counted_as_outside), (crate::pikg_trust::PikgRiskLevel::High, true));
        let no_html = build_dir_pikg(&dir, "no-html.pikg", AppType::Aiws, &aiws_dir_content(&dir.join("plain"), false)).await;
        let no_html = PikgReader::open(&no_html, None).await.unwrap();
        assert!(!crate::pikg_trust::aiws_has_html_controls(&no_html).await);

        // into a named store, twice; and the package itself read back from the store
        let store = test_store(&dir.join("store")).await;
        assert_eq!(reader.import_dir_content("aiws", &store).await.unwrap(), content.root);
        assert!(store.is_object_stored(&content.root, None).await.unwrap());
        assert_eq!(reader.import_dir_content("aiws", &store).await.unwrap(), content.root);
        let big = store.get_dir_child(&content.root, "big.bin").await.unwrap();
        let big: FileObject = ndn_lib::load_named_obj(&store.get_object(&big).await.unwrap()).unwrap();
        assert_eq!(big.size, 11);

        let obj_id = store_pikg(&store, &path).await;
        let named = PikgReader::open_named(store.clone(), &obj_id, Some(reader.pikg_digest()))
            .await
            .unwrap();
        named.verify_all_contents().await.unwrap();
        assert_eq!(named.read_payload_file("aiws", "big.bin").await.unwrap().unwrap(), b"hello world");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn dir_sub_package_rejections() {
        let dir = temp_dir("dir-reject");
        let content = aiws_dir_content(&dir, false);
        let path = build_dir_pikg(&dir, "dir.pikg", AppType::Aiws, &content).await;
        let last_chunk = mix_chunk(b"world").to_string();
        let html_file = {
            let reader = PikgReader::open(&path, None).await.unwrap();
            reader
                .dir_files("aiws")
                .unwrap()
                .into_iter()
                .find(|file| file.path == "controls/kpi/index.html")
                .unwrap()
                .file_obj_id
                .to_string()
        };
        let sub_dir = {
            let root: Value = serde_json::from_str(&content.objects[&content.root.to_string()]).unwrap();
            root["body"]["controls"].as_str().unwrap().to_string()
        };

        let bad = dir.join("missing-chunk.pikg");
        let chunk_entry = format!("{CHUNKS_PREFIX}{last_chunk}");
        rewrite_zip(&path, &bad, |name, bytes| (name != chunk_entry).then_some(bytes), vec![]);
        expect_invalid(PikgReader::open(&bad, None).await, "misses chunk");

        let bad = dir.join("extra-chunk.pikg");
        let stray = mix_chunk(b"stray").to_string();
        rewrite_zip(&path, &bad, |_, bytes| Some(bytes), vec![(format!("{CHUNKS_PREFIX}{stray}"), b"stray".to_vec())]);
        expect_invalid(PikgReader::open(&bad, None).await, "belongs to no dir sub package");

        let bad = dir.join("wrong-object.pikg");
        let object_entry = format!("{OBJECTS_PREFIX}{html_file}.json");
        rewrite_zip(&path, &bad, |name, bytes| {
            if name == object_entry {
                let mut value: Value = serde_json::from_slice(&bytes).unwrap();
                value["name"] = Value::String("other.html".to_string());
                Some(serde_json::to_vec(&value).unwrap())
            } else {
                Some(bytes)
            }
        }, vec![]);
        expect_invalid(PikgReader::open(&bad, None).await, "failed obj id recheck");

        let bad = dir.join("missing-object.pikg");
        let object_entry = format!("{OBJECTS_PREFIX}{sub_dir}.json");
        rewrite_zip(&path, &bad, |name, bytes| (name != object_entry).then_some(bytes), vec![]);
        expect_invalid(PikgReader::open(&bad, None).await, "misses object");

        let bad = dir.join("deflated-chunk.pikg");
        rewrite_zip_with(&path, &bad, |_, bytes| Some(bytes), vec![], true);
        expect_invalid(PikgReader::open(&bad, None).await, "must be stored");

        let bad = dir.join("unknown-format.pikg");
        rewrite_zip(&path, &bad, |name, bytes| {
            if name == PACKAGE_META_ENTRY {
                let mut value: Value = serde_json::from_slice(&bytes).unwrap();
                for (_, entry) in value["content_index"].as_object_mut().unwrap().iter_mut() {
                    entry["format"] = Value::String("zip".to_string());
                }
                Some(serde_json::to_vec(&value).unwrap())
            } else {
                Some(bytes)
            }
        }, vec![]);
        expect_invalid(PikgReader::open(&bad, None).await, "unknown content format");

        // same length, other bytes: the structure holds, the content does not
        let bad = dir.join("tampered-chunk.pikg");
        rewrite_zip(&path, &bad, |name, bytes| {
            if name == chunk_entry {
                Some(b"WORLD".to_vec())
            } else {
                Some(bytes)
            }
        }, vec![]);
        let reader = PikgReader::open(&bad, None).await.unwrap();
        let err = reader.verify_all_contents().await.unwrap_err();
        assert!(err.to_string().contains("does not match its id"), "{err}");
        assert!(reader.read_payload_file("aiws", "big.bin").await.is_err());
        let store = test_store(&dir.join("store")).await;
        assert!(reader.import_dir_content("aiws", &store).await.is_err());
        assert!(!store.is_object_stored(&content.root, None).await.unwrap_or(false));
        // the store already holding the good chunk, or the whole dir, does not make the bad copy acceptable
        let seeded = test_store(&dir.join("seeded")).await;
        seeded.put_chunk(&mix_chunk(b"world"), b"world").await.unwrap();
        let err = reader.import_dir_content("aiws", &seeded).await.unwrap_err();
        assert!(err.to_string().contains("does not match its id"), "{err}");
        let good = PikgReader::open(&path, None).await.unwrap();
        good.import_dir_content("aiws", &seeded).await.unwrap();
        assert!(seeded.is_object_stored(&content.root, None).await.unwrap());
        assert!(reader.import_dir_content("aiws", &seeded).await.is_err());

        let web = build_dir_pikg(&dir, "web-dir.pikg", AppType::Web, &content).await;
        expect_invalid(PikgReader::open(&web, None).await, "only aiws packages");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn entry_limits_and_unknown_entries() {
        let fixture = build_fixture();
        let pikg_path = build_valid_pikg(&fixture).await;

        let ok = fixture.dir.join("unknown-entry.pikg");
        rewrite_zip(&pikg_path, &ok, |_, bytes| Some(bytes), vec![("assets/readme.txt".to_string(), b"hi".to_vec())]);
        PikgReader::open(&ok, None).await.unwrap();

        let bad = fixture.dir.join("too-many.pikg");
        let extra = (0..PIKG_MAX_ENTRIES).map(|i| (format!("assets/{i}"), Vec::new())).collect();
        rewrite_zip(&pikg_path, &bad, |_, bytes| Some(bytes), extra);
        expect_invalid(PikgReader::open(&bad, None).await, "too many entries");

        // a dir package may go past 4096
        let tree = fixture.dir.join("many");
        std::fs::create_dir_all(&tree).unwrap();
        for i in 0..2100 {
            std::fs::write(tree.join(format!("f{i}.txt")), format!("file {i}")).unwrap();
        }
        let content = PikgDirContent::from_local_dir(&tree, "aiws").unwrap();
        let path = build_dir_pikg(&fixture.dir, "many.pikg", AppType::Aiws, &content).await;
        let reader = PikgReader::open(&path, None).await.unwrap();
        assert!(open_archive(&PikgSource::File(path.clone())).unwrap().len() > PIKG_MAX_ENTRIES);
        reader.verify_all_contents().await.unwrap();
        assert_eq!(reader.dir_files("aiws").unwrap().len(), 2100);

        let _ = std::fs::remove_dir_all(&fixture.dir);
    }

    #[tokio::test]
    async fn attached_objects_are_checked_and_kept() {
        let fixture = build_fixture();
        let path = fixture.dir.join("attached.pikg");
        let proof = serde_json::json!({"content_id": "pkg:01", "curator": "did:bns:curator"});
        let (builder, proof_id) = PikgBuilder::new()
            .app_doc(&fixture.app_doc)
            .unwrap()
            .add_attached_object(ndn_lib::OBJ_TYPE_INCLUSION_PROOF, &proof)
            .unwrap();
        let (builder, _) = builder.add_package_meta_value(fixture.meta_value.clone()).unwrap();
        builder
            .add_payload_file("web", fixture.payload_path.clone())
            .unwrap()
            .write_to(&path)
            .await
            .unwrap();
        let reader = PikgReader::open(&path, None).await.unwrap();
        assert_eq!(reader.attached_object_ids(), vec![proof_id.clone()]);
        let body = reader.read_object(&proof_id).await.unwrap().unwrap();
        assert_eq!(serde_json::from_str::<Value>(&body).unwrap(), proof);
        let plain = PikgReader::open(&build_valid_pikg(&fixture).await, None).await.unwrap();
        assert!(plain.attached_object_ids().is_empty());

        let bad = fixture.dir.join("tampered-attached.pikg");
        let entry = format!("{OBJECTS_PREFIX}{}.json", proof_id.to_string());
        rewrite_zip(&path, &bad, |name, bytes| {
            if name == entry { Some(br#"{"content_id":"pkg:02"}"#.to_vec()) } else { Some(bytes) }
        }, vec![]);
        expect_invalid(PikgReader::open(&bad, None).await, "failed obj id recheck");

        let bad = fixture.dir.join("misnamed-object.pikg");
        rewrite_zip(&path, &bad, |_, bytes| Some(bytes), vec![("objects/proof.json".to_string(), b"{}".to_vec())]);
        expect_invalid(PikgReader::open(&bad, None).await, "not named by an object id");

        let _ = std::fs::remove_dir_all(&fixture.dir);
    }

    #[tokio::test]
    async fn html_controls_in_a_tar_gz_aiws_package() {
        let dir = temp_dir("aiws-html");
        let owner = DID::from_str("did:bns:tester").unwrap();
        for (html, expect) in [(true, crate::pikg_trust::PikgContentClass::SandboxedCode), (false, crate::pikg_trust::PikgContentClass::NoCode)] {
            let kind = if html { "html" } else { "composite" };
            let manifest = format!(r#"{{"manifest_version":5,"purpose":"aiws","controls":[{{"kind":"{kind}"}}],"workspace_templates":[]}}"#);
            let payload = make_tar_gz(&dir, &format!("aiws-{kind}.tar.gz"), &[("aiws-manifest.json", manifest.as_bytes())]);
            let mut meta = PackageMeta::new("all.aiws.kpi.tester.bns.did", "0.1.0", "tester", &owner, None);
            meta.size = std::fs::metadata(&payload).unwrap().len();
            meta.content = format!("sha256:{}", sha256_file_hex(&payload).unwrap());
            let meta_value = serde_json::to_value(&meta).unwrap();
            let (meta_obj_id, _) = build_named_object_by_json(ndn_lib::OBJ_TYPE_PKG, &meta_value);
            let mut desc = SubPkgDesc::new("all.aiws.kpi.tester.bns.did#0.1.0");
            desc.pkg_objid = Some(meta_obj_id);
            let app_doc = AppDoc::builder(AppType::Aiws, "kpi", "0.1.0", "tester", &owner).aiws_pkg(desc).build().unwrap();
            let path = dir.join(format!("{kind}.pikg"));
            let (builder, _) = PikgBuilder::new().app_doc(&app_doc).unwrap().add_package_meta_value(meta_value).unwrap();
            builder.add_payload_file("aiws", payload).unwrap().write_to(&path).await.unwrap();
            let reader = PikgReader::open(&path, None).await.unwrap();
            let trust = crate::pikg_trust::assess_reader(&reader, crate::pikg_trust::PikgSourceKind::Message, "devtest", crate::PikgActorKind::Admin).await.unwrap();
            assert_eq!(trust.content_class, expect);
            let risk = if html { crate::pikg_trust::PikgRiskLevel::High } else { crate::pikg_trust::PikgRiskLevel::Low };
            assert_eq!(trust.risk_level, risk);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The packages the build puts into rootfs (preinstalled Apps, Jarvis, aiws packages) and the samples the tests
    /// ship open and verify; build outputs not built yet are skipped.
    #[tokio::test]
    async fn repository_packages_open_and_verify() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut checked = Vec::new();
        for dir in [
            "rootfs/data/cache",
            "rootfs/libexec/buckyos-agent/aiws-packages",
            "apps/jarvis_agent/dapp_dist",
            "apps/sys_test/dapp_dist",
            "apps/text_editor/dapp_dist",
            "../test/skills_pikg_sample/dapp_dist",
        ] {
            let Ok(entries) = std::fs::read_dir(root.join(dir)) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|ext| ext.to_str()) != Some("pikg") {
                    continue;
                }
                let reader = PikgReader::open(&path, None)
                    .await
                    .unwrap_or_else(|err| panic!("{}: {err}", path.display()));
                reader
                    .verify_all_contents()
                    .await
                    .unwrap_or_else(|err| panic!("{}: {err}", path.display()));
                let digests: Vec<String> = reader.inspection().package_meta.content_index.keys().cloned().collect();
                for digest in digests {
                    reader
                        .verify_package_archive(&digest)
                        .await
                        .unwrap_or_else(|err| panic!("{}: {err}", path.display()));
                }
                checked.push(path.display().to_string());
            }
        }
        eprintln!("checked {} packages: {checked:?}", checked.len());
    }

    /// The shared vectors (F6): every package `vectors.json` lists opens and verifies, or is rejected, as it says.
    #[tokio::test]
    async fn shared_vectors() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../test/app_installer_test/pikg_samples/vectors");
        let listing = base.join("vectors.json");
        let Ok(text) = std::fs::read_to_string(&listing) else {
            eprintln!("skipped: {} does not exist yet", listing.display());
            return;
        };
        let doc: Value = serde_json::from_str(&text).unwrap();
        let vectors = doc.get("vectors").unwrap_or(&doc).as_array().expect("vectors.json lists vectors").clone();
        assert!(!vectors.is_empty());
        let missing: Vec<&str> = vectors
            .iter()
            .filter_map(|vector| vector["file"].as_str())
            .filter(|file| !base.join(file).exists())
            .collect();
        if !missing.is_empty() {
            eprintln!("skipped: vectors not generated yet ({} missing, e.g. {})", missing.len(), missing[0]);
            return;
        }
        let mut failures = Vec::new();
        for vector in vectors {
            let file = vector["file"].as_str().unwrap();
            let expect = vector["expect"].as_str().unwrap();
            let result = match PikgReader::open(&base.join(file), None).await {
                Ok(reader) => reader.verify_all_contents().await.map(|_| reader),
                Err(err) => Err(err),
            };
            match (expect, result) {
                ("accept", Ok(reader)) => {
                    let inspection = reader.inspection();
                    if let Some(app_type) = vector["app_type"].as_str() {
                        let actual = serde_json::to_value(inspection.app_doc.get_app_type()).unwrap();
                        if actual != app_type {
                            failures.push(format!("{file}: app_type {actual}, expected {app_type}"));
                        }
                    }
                    if let Some(signed) = vector["signed"].as_bool() {
                        if inspection.signature.is_some() != signed {
                            failures.push(format!("{file}: signed is {}", inspection.signature.is_some()));
                        }
                    }
                    if let Some(did) = vector["signer_did"].as_str() {
                        if inspection.signature.as_ref().map(|s| s.signer_did.as_str()) != Some(did) {
                            failures.push(format!("{file}: signer is not {did}"));
                        }
                    }
                    if let Some(key) = vector["public_key"].as_str() {
                        if inspection.signature.as_ref().map(|s| s.public_key.as_str()) != Some(key) {
                            failures.push(format!("{file}: signing key is not {key}"));
                        }
                    }
                    if let Some(id) = vector["app_doc_object_id"].as_str() {
                        if inspection.app_doc_object_id.to_string() != id {
                            failures.push(format!("{file}: app_doc_object_id {}", inspection.app_doc_object_id.to_string()));
                        }
                    }
                    if let Some(digest) = vector["pikg_digest"].as_str() {
                        if digest.strip_prefix("sha256:").unwrap_or(digest) != inspection.pikg_digest {
                            failures.push(format!("{file}: pikg_digest {}", inspection.pikg_digest));
                        }
                    }
                    let attached: Vec<String> = reader.attached_object_ids().iter().map(ObjId::to_string).collect();
                    let expected_attached: Option<Vec<String>> = match vector.get("attached_objects") {
                        Some(list) => Some(serde_json::from_value(list.clone()).unwrap()),
                        None if file == "attached-object.pikg" => Some({
                            let mut archive = open_archive(&PikgSource::File(base.join(file))).unwrap();
                            let mut ids: Vec<String> = (0..archive.len())
                                .filter_map(|index| {
                                    let name = archive.by_index_raw(index).unwrap().name().to_string();
                                    name.strip_prefix(OBJECTS_PREFIX)?.strip_suffix(".json").map(str::to_string)
                                })
                                .collect();
                            ids.sort();
                            ids
                        }),
                        None => None,
                    };
                    if let Some(expected) = expected_attached {
                        if attached != expected {
                            failures.push(format!("{file}: attached objects {attached:?}, expected {expected:?}"));
                        }
                    }
                    if file == "attached-object.pikg" && attached.is_empty() {
                        failures.push(format!("{file}: no attached object found"));
                    }
                    // a dir sub package rebuilt here from its files has the id `buckyos pikg build` gave it
                    for entry in inspection.package_meta.content_index.values() {
                        if entry.format != PIKG_CONTENT_FORMAT_DIR {
                            continue;
                        }
                        let tree = temp_dir("vector-tree");
                        for dir_file in reader.dir_files(&entry.sub_pkg_name).unwrap() {
                            let bytes = reader.read_payload_file(&entry.sub_pkg_name, &dir_file.path).await.unwrap().unwrap();
                            let path = tree.join(&dir_file.path);
                            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                            std::fs::write(path, bytes).unwrap();
                        }
                        let rebuilt = PikgDirContent::from_local_dir(&tree, &entry.sub_pkg_name).unwrap();
                        if rebuilt.root.to_string() != entry.digest {
                            failures.push(format!("{file}: rebuilt dir is {}, the package says {}", rebuilt.root.to_string(), entry.digest));
                        }
                        let _ = std::fs::remove_dir_all(&tree);
                    }
                }
                ("reject", Err(_)) => {}
                ("accept", Err(err)) => failures.push(format!("{file}: rejected: {err}")),
                ("reject", Ok(_)) => failures.push(format!("{file}: accepted, expected a rejection ({})", vector["stage"])),
                (other, _) => failures.push(format!("{file}: unknown expectation {other}")),
            }
        }
        assert!(failures.is_empty(), "vector mismatches:\n{}", failures.join("\n"));
    }

    fn base64_url_encode(data: &[u8]) -> String {
        use base64::Engine;
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(data)
    }
}
