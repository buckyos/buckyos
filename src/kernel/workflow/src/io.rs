//! [`NativeIo`] implementations: an in-memory one for unit tests and the zone
//! one backed by the local Named Store and the workflow artifacts bucket.

use crate::native::{
    ArtifactRef, NativeIo, ToolInput, ToolInputLease, ToolInputRequest, FILE_PROTOCOL_WHITELIST, NDN_PROTOCOL_WHITELIST,
};
use crate::object_store::{InMemoryObjectStore, WorkflowObjectStore};
use async_trait::async_trait;
use buckyos_api::{error_codes, ThunkExecutionError};
use ndn_lib::{probe_media_meta, ChunkHasher, ChunkId, ChunkList, FileObject, MediaByteSource, MemoryByteSource, NamedObject, ObjId};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Bytes -> content id (chunk or chunklist) + chunk pieces, using the same
/// chunking as `BucketClient::put_reader`, so identical bytes get identical
/// content ids no matter who stored them.
pub fn chunk_bytes(bytes: &[u8]) -> Result<(String, Vec<(ChunkId, Vec<u8>)>, Option<(ObjId, String)>), ThunkExecutionError> {
    let chunk_size = ndn_lib::CHUNK_DEFAULT_SIZE as usize;
    let mut pieces = Vec::new();
    let mut offset = 0usize;
    loop {
        let end = (offset + chunk_size).min(bytes.len());
        let piece = &bytes[offset..end];
        pieces.push((chunk_id_of(piece)?, piece.to_vec()));
        offset = end;
        if offset >= bytes.len() {
            break;
        }
    }
    let (content_id, list) = content_of(pieces.iter().map(|(id, _)| id.clone()).collect())?;
    Ok((content_id, pieces, list))
}

fn chunk_id_of(piece: &[u8]) -> Result<ChunkId, ThunkExecutionError> {
    let hasher = ChunkHasher::new(None).map_err(|e| internal(format!("chunk hasher: {e}")))?;
    let method = hasher.hash_method;
    let hash = hasher.calc_from_bytes(piece);
    ChunkId::from_mix_hash_result_by_hash_method(piece.len() as u64, &hash, method).map_err(|e| internal(format!("chunk id: {e}")))
}

/// The content id of these chunks in order: the one chunk itself, else their chunk list, which has to be stored too.
fn content_of(chunks: Vec<ChunkId>) -> Result<(String, Option<(ObjId, String)>), ThunkExecutionError> {
    if let [only] = chunks.as_slice() {
        return Ok((only.to_string(), None));
    }
    let list = ChunkList::from_chunk_list(chunks).map_err(|e| internal(format!("chunk list: {e}")))?;
    let (list_id, list_str) = list.gen_obj_id();
    Ok((list_id.to_string(), Some((list_id, list_str))))
}

/// Deterministic artifact FileObject: zero time fields, stable name, no owner.
/// The common meta depends only on the bytes, so it stays deterministic too.
pub async fn artifact_file_object(
    name: &str,
    size: u64,
    content_id: &str,
    content_type: Option<&str>,
    content: &dyn MediaByteSource,
) -> FileObject {
    let mut file = FileObject::default();
    file.content_obj.name = name.to_string();
    file.content_obj.create_time = 0;
    file.content_obj.last_update_time = 0;
    file.size = size;
    file.content = content_id.to_string();
    file.apply_media_meta(&probe_media_meta(content, name, content_type).await);
    file
}

fn internal(message: String) -> ThunkExecutionError {
    ThunkExecutionError::new(error_codes::INTERNAL, message)
}

fn input_unavailable(content_id: &str, why: impl std::fmt::Display) -> ThunkExecutionError {
    ThunkExecutionError::new(
        error_codes::INPUT_UNAVAILABLE,
        format!("content `{content_id}` is not readable: {why}"),
    )
    .with_details(json!({"content_id": content_id}))
}

fn too_large(content_id: &str, size: u64, max: u64) -> ThunkExecutionError {
    ThunkExecutionError::new(
        error_codes::RESOURCE_LIMIT,
        format!("content `{content_id}` is {size} bytes, limit {max}"),
    )
    .with_details(json!({"content_id": content_id, "size": size, "max_input_bytes": max}))
}

/// Test / in-process IO: contents and artifacts live in memory, objects in an
/// [`InMemoryObjectStore`].
pub struct MemoryNativeIo {
    objects: Arc<InMemoryObjectStore>,
    contents: Mutex<HashMap<String, Vec<u8>>>,
    artifacts: Mutex<HashMap<String, ArtifactRef>>,
    deleted: Mutex<Vec<String>>,
    holdings: Mutex<Vec<(String, String)>>,
}

impl MemoryNativeIo {
    pub fn new(objects: Arc<InMemoryObjectStore>) -> Self {
        Self {
            objects,
            contents: Mutex::new(HashMap::new()),
            artifacts: Mutex::new(HashMap::new()),
            deleted: Mutex::new(Vec::new()),
            holdings: Mutex::new(Vec::new()),
        }
    }

    /// Stores bytes as content; returns `(file_obj_id, content_id)` so tests
    /// can feed a FileObject id as run input.
    pub async fn add_file(&self, name: &str, bytes: &[u8]) -> (String, String) {
        let (content_id, _, _) = chunk_bytes(bytes).unwrap();
        self.contents
            .lock()
            .unwrap()
            .insert(content_id.clone(), bytes.to_vec());
        let mut file = artifact_file_object(name, bytes.len() as u64, &content_id, None, &MemoryByteSource::new(bytes)).await;
        file.content_obj.create_time = 1;
        let (obj_id, obj_str) = file.gen_obj_id();
        let value: Value = serde_json::from_str(&obj_str).unwrap();
        self.objects
            .put_json_with_id(&obj_id.to_string(), &value)
            .await
            .unwrap();
        (obj_id.to_string(), content_id)
    }

    pub fn artifact_bytes(&self, obj_id: &str) -> Option<Vec<u8>> {
        let artifacts = self.artifacts.lock().unwrap();
        let content_id = artifacts.get(obj_id)?.content_id.clone();
        drop(artifacts);
        self.contents.lock().unwrap().get(&content_id).cloned()
    }

    pub fn artifacts(&self) -> Vec<ArtifactRef> {
        self.artifacts.lock().unwrap().values().cloned().collect()
    }

    /// Simulates an artifact expiring from the bucket.
    pub fn delete_artifact(&self, obj_id: &str) {
        self.deleted.lock().unwrap().push(obj_id.to_string());
    }

    /// The objects granted to `user_id/app_id`.
    pub fn holdings_of(&self, principal: &str) -> Vec<String> {
        self.holdings
            .lock()
            .unwrap()
            .iter()
            .filter(|(holder, _)| holder == principal)
            .map(|(_, obj_id)| obj_id.clone())
            .collect()
    }

    pub fn objects(&self) -> Arc<InMemoryObjectStore> {
        self.objects.clone()
    }

    async fn store_bytes(
        &self,
        key: &str,
        name: &str,
        content_type: &str,
        bytes: Vec<u8>,
    ) -> Result<ArtifactRef, ThunkExecutionError> {
        let (content_id, _, _) = chunk_bytes(&bytes)?;
        let size = bytes.len() as u64;
        let file = artifact_file_object(name, size, &content_id, Some(content_type), &MemoryByteSource::new(&bytes)).await;
        self.contents
            .lock()
            .unwrap()
            .insert(content_id.clone(), bytes);
        let (obj_id, obj_str) = file.gen_obj_id();
        let value: Value = serde_json::from_str(&obj_str).map_err(|e| internal(e.to_string()))?;
        self.objects
            .put_json_with_id(&obj_id.to_string(), &value)
            .await
            .map_err(|e| internal(e.to_string()))?;
        let artifact = ArtifactRef {
            obj_id: obj_id.to_string(),
            content_id,
            key: key.to_string(),
            size,
        };
        self.artifacts
            .lock()
            .unwrap()
            .insert(artifact.obj_id.clone(), artifact.clone());
        Ok(artifact)
    }
}

#[async_trait]
impl NativeIo for MemoryNativeIo {
    async fn content_size(&self, content_id: &str) -> Result<Option<u64>, ThunkExecutionError> {
        Ok(self
            .contents
            .lock()
            .unwrap()
            .get(content_id)
            .map(|b| b.len() as u64))
    }

    async fn read_content(&self, content_id: &str, max_bytes: u64) -> Result<Vec<u8>, ThunkExecutionError> {
        let bytes = self
            .contents
            .lock()
            .unwrap()
            .get(content_id)
            .cloned()
            .ok_or_else(|| input_unavailable(content_id, "not found"))?;
        if bytes.len() as u64 > max_bytes {
            return Err(too_large(content_id, bytes.len() as u64, max_bytes));
        }
        Ok(bytes)
    }

    async fn read_head(&self, content_id: &str, max_bytes: u64) -> Result<Vec<u8>, ThunkExecutionError> {
        let bytes = self
            .contents
            .lock()
            .unwrap()
            .get(content_id)
            .cloned()
            .ok_or_else(|| input_unavailable(content_id, "not found"))?;
        Ok(bytes[..bytes.len().min(max_bytes as usize)].to_vec())
    }

    async fn materialize(&self, content_id: &str, path: &Path, max_bytes: u64) -> Result<u64, ThunkExecutionError> {
        let bytes = self.read_content(content_id, max_bytes).await?;
        tokio::fs::write(path, &bytes)
            .await
            .map_err(|e| internal(format!("write {}: {e}", path.display())))?;
        Ok(bytes.len() as u64)
    }

    async fn open_tool_input(&self, request: &ToolInputRequest<'_>) -> Result<ToolInput, ThunkExecutionError> {
        let size = self.materialize(request.content_id, request.temp_path, request.max_bytes).await?;
        Ok(ToolInput {
            location: request.temp_path.to_string_lossy().into_owned(),
            size,
            protocols: FILE_PROTOCOL_WHITELIST,
            secrets: Vec::new(),
            lease: None,
        })
    }

    async fn release_tool_input(&self, _lease: &ToolInputLease) {}

    async fn put_artifact(&self, key: &str, name: &str, content_type: &str, bytes: Vec<u8>) -> Result<ArtifactRef, ThunkExecutionError> {
        self.store_bytes(key, name, content_type, bytes).await
    }

    async fn put_artifact_file(&self, key: &str, name: &str, content_type: &str, path: &Path) -> Result<ArtifactRef, ThunkExecutionError> {
        let bytes = tokio::fs::read(path)
            .await
            .map_err(|e| internal(format!("read {}: {e}", path.display())))?;
        self.put_artifact(key, name, content_type, bytes).await
    }

    async fn put_object(&self, obj_type: &str, value: &Value) -> Result<String, ThunkExecutionError> {
        self.objects
            .put_json(obj_type, value)
            .await
            .map_err(|e| internal(e.to_string()))
    }

    async fn get_object(&self, obj_id: &str) -> Result<Option<Value>, ThunkExecutionError> {
        self.objects
            .get_json(obj_id)
            .await
            .map_err(|e| internal(e.to_string()))
    }

    async fn artifact_available(&self, obj_id: &str) -> bool {
        if self.deleted.lock().unwrap().iter().any(|d| d == obj_id) {
            return false;
        }
        if self.artifacts.lock().unwrap().contains_key(obj_id) {
            return true;
        }
        self.objects.exists(obj_id).await.unwrap_or(false)
    }

    async fn grant_holdings(&self, user_id: &str, app_id: &str, obj_ids: &[String]) -> Result<(), String> {
        let principal = format!("{user_id}/{app_id}");
        let mut holdings = self.holdings.lock().unwrap();
        holdings.extend(obj_ids.iter().map(|id| (principal.clone(), id.clone())));
        Ok(())
    }
}

/// Zone IO: inputs and artifacts in the local Named Store, artifact bindings
/// in the workflow artifacts bucket.
pub struct ZoneNativeIo {
    store: named_store::NamedDataMgr,
    objects: Arc<dyn WorkflowObjectStore>,
    bucket: bucket_store::types::BucketId,
    artifact_ttl_days: u32,
}

impl ZoneNativeIo {
    pub fn new(
        store: named_store::NamedDataMgr,
        objects: Arc<dyn WorkflowObjectStore>,
        bucket: bucket_store::types::BucketId,
        artifact_ttl_days: u32,
    ) -> Self {
        Self {
            store,
            objects,
            bucket,
            artifact_ttl_days,
        }
    }

    /// Holds the artifact FileObject and its content (chunk / chunklist +
    /// chunks) for the artifact TTL; the bucket binding is the second holder.
    async fn pin_artifact(&self, obj_id: &ObjId) -> Result<(), ThunkExecutionError> {
        let ttl = std::time::Duration::from_secs(u64::from(self.artifact_ttl_days) * 86_400);
        self.store
            .pin(obj_id, crate::object_store::WORKFLOW_PIN_OWNER, named_store::PinScope::Recursive, Some(ttl))
            .await
            .map_err(|e| internal(format!("pin artifact {obj_id}: {e}")))
    }

    async fn bucket_client(&self) -> Result<buckyos_api::BucketClient, ThunkExecutionError> {
        let runtime = buckyos_api::get_buckyos_api_runtime()
            .map_err(|e| internal(format!("runtime: {e}")))?;
        runtime
            .get_bucket_client()
            .await
            .map_err(|e| internal(format!("bucket client: {e}")))
    }

    /// The FileObject a tool reads `content_id` through: the run's input when that is
    /// what this step works on, else a plain one over the content (a derived input).
    async fn tool_input_file(&self, source_obj_id: Option<&str>, content_id: &str, size: u64) -> Result<ObjId, ThunkExecutionError> {
        if let Some(id) = source_obj_id.and_then(|s| ObjId::new(s).ok()) {
            let file = self.store.get_object(&id).await.ok().and_then(|body| ndn_lib::load_named_obj::<FileObject>(&body).ok());
            if file.is_some_and(|f| f.content == content_id) {
                return Ok(id);
            }
        }
        let content = ObjId::new(content_id).map_err(|e| input_unavailable(content_id, e))?;
        let source = named_store::NamedContentByteSource::new(&self.store, content, size);
        let (id, body) = artifact_file_object("input", size, content_id, None, &source).await.gen_obj_id();
        self.store.put_object(&id, &body).await.map_err(|e| internal(format!("put input object: {e}")))?;
        Ok(id)
    }

    async fn open(&self, content_id: &str) -> Result<(ndn_lib::ChunkReader, u64), ThunkExecutionError> {
        let obj_id = ObjId::new(content_id).map_err(|e| input_unavailable(content_id, e))?;
        if !obj_id.is_chunk() && !obj_id.is_chunk_list() {
            return Err(input_unavailable(content_id, "not a chunk or chunk list"));
        }
        self.store
            .open_reader(&obj_id, None)
            .await
            .map_err(|e| input_unavailable(content_id, e))
    }

    /// Stores what `reader` gives, a chunk of it in memory at a time, cut as [`chunk_bytes`] cuts, and binds it: a
    /// film of gigabytes is not held whole.
    async fn bind(
        &self,
        key: &str,
        name: &str,
        content_type: &str,
        mut reader: impl tokio::io::AsyncRead + Unpin + Send,
    ) -> Result<ArtifactRef, ThunkExecutionError> {
        let mut chunks: Vec<ChunkId> = Vec::new();
        let mut size = 0u64;
        loop {
            let mut piece = Vec::new();
            (&mut reader)
                .take(ndn_lib::CHUNK_DEFAULT_SIZE as u64)
                .read_to_end(&mut piece)
                .await
                .map_err(|e| internal(format!("read {name}: {e}")))?;
            if piece.is_empty() && !chunks.is_empty() {
                break;
            }
            let chunk_id = chunk_id_of(&piece)?;
            size += piece.len() as u64;
            if !self.store.have_chunk(&chunk_id).await {
                self.store
                    .put_chunk(&chunk_id, &piece)
                    .await
                    .map_err(|e| internal(format!("put chunk: {e}")))?;
            }
            chunks.push(chunk_id);
            if (piece.len() as u64) < ndn_lib::CHUNK_DEFAULT_SIZE as u64 {
                break;
            }
        }
        let (content_id, list) = content_of(chunks)?;
        if let Some((list_id, list_str)) = list {
            self.store
                .put_object(&list_id, &list_str)
                .await
                .map_err(|e| internal(format!("put chunk list: {e}")))?;
        }
        let content = ObjId::new(&content_id).map_err(|e| internal(format!("content id: {e}")))?;
        let source = named_store::NamedContentByteSource::new(&self.store, content, size);
        let file = artifact_file_object(name, size, &content_id, Some(content_type), &source).await;
        let (obj_id, obj_str) = file.gen_obj_id();
        self.store
            .put_object(&obj_id, &obj_str)
            .await
            .map_err(|e| internal(format!("put file object: {e}")))?;
        self.pin_artifact(&obj_id).await?;
        let client = self.bucket_client().await?;
        let expires_at = chrono::Utc::now().timestamp_millis() + i64::from(self.artifact_ttl_days) * 86_400_000;
        let req = bucket_store::types::PutRequest {
            key: key.to_string(),
            obj_id: obj_id.to_string(),
            content_type: Some(content_type.to_string()),
            expires_at: Some(expires_at),
            ..Default::default()
        };
        client
            .put(&self.bucket, &req)
            .await
            .map_err(|e| internal(format!("bind artifact {key}: {e}")))?;
        Ok(ArtifactRef {
            obj_id: obj_id.to_string(),
            content_id,
            key: key.to_string(),
            size,
        })
    }
}

#[async_trait]
impl NativeIo for ZoneNativeIo {
    async fn content_size(&self, content_id: &str) -> Result<Option<u64>, ThunkExecutionError> {
        let (_, size) = self.open(content_id).await?;
        Ok(Some(size))
    }

    async fn read_content(&self, content_id: &str, max_bytes: u64) -> Result<Vec<u8>, ThunkExecutionError> {
        let (mut reader, size) = self.open(content_id).await?;
        if size > max_bytes {
            return Err(too_large(content_id, size, max_bytes));
        }
        let mut bytes = Vec::with_capacity(size as usize);
        (&mut reader)
            .take(max_bytes + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|e| input_unavailable(content_id, e))?;
        if bytes.len() as u64 > max_bytes {
            return Err(too_large(content_id, bytes.len() as u64, max_bytes));
        }
        Ok(bytes)
    }

    async fn read_head(&self, content_id: &str, max_bytes: u64) -> Result<Vec<u8>, ThunkExecutionError> {
        let (mut reader, size) = self.open(content_id).await?;
        let mut bytes = Vec::with_capacity(size.min(max_bytes) as usize);
        (&mut reader)
            .take(max_bytes)
            .read_to_end(&mut bytes)
            .await
            .map_err(|e| input_unavailable(content_id, e))?;
        Ok(bytes)
    }

    async fn materialize(&self, content_id: &str, path: &Path, max_bytes: u64) -> Result<u64, ThunkExecutionError> {
        let (mut reader, size) = self.open(content_id).await?;
        if size > max_bytes {
            return Err(too_large(content_id, size, max_bytes));
        }
        let mut file = tokio::fs::File::create(path)
            .await
            .map_err(|e| internal(format!("create {}: {e}", path.display())))?;
        let copied = tokio::io::copy(&mut (&mut reader).take(max_bytes + 1), &mut file)
            .await
            .map_err(|e| input_unavailable(content_id, e))?;
        file.flush().await.map_err(|e| internal(e.to_string()))?;
        if copied > max_bytes {
            return Err(too_large(content_id, copied, max_bytes));
        }
        Ok(copied)
    }

    /// `/ndn/<file_id>?hint={"token":...}` (bucket design §21 N17). The FileObject is
    /// bound at `inputs/<execution_id>/<n>`, a key per input, which also holds it while the
    /// step runs, and the token reads that one key until the deadline.
    async fn open_tool_input(&self, request: &ToolInputRequest<'_>) -> Result<ToolInput, ThunkExecutionError> {
        let (_, size) = self.open(request.content_id).await?;
        if size > request.max_bytes {
            return Err(too_large(request.content_id, size, request.max_bytes));
        }
        let file_id = self.tool_input_file(request.source_obj_id, request.content_id, size).await?;
        let client = self.bucket_client().await?;
        let scratch = buckyos_api::workflow_scratch_bucket();
        let key = format!("inputs/{}/{}", request.execution_id, request.number);
        let now = chrono::Utc::now().timestamp_millis();
        // Tokens live at most 7 days; a step's deadline is far shorter.
        let expires_at = request.expires_at_ms.clamp(now + 60_000, now + 7 * 86_400_000 - 60_000);
        let put = bucket_store::types::PutRequest {
            key: key.clone(),
            obj_id: file_id.to_string(),
            expires_at: Some(expires_at),
            ..Default::default()
        };
        client.put(&scratch, &put).await.map_err(|e| input_unavailable(request.content_id, format!("bind input: {e}")))?;
        let token = bucket_store::TokenRequest {
            prefix: None,
            key: Some(key.clone()),
            actions: [bucket_store::Action::Read].into_iter().collect(),
            expires_at,
            max_uses: None,
            bind_user_id: None,
            bind_app_id: None,
        };
        let issued = match client.create_access_token(&scratch, &token).await {
            Ok(issued) => issued,
            Err(e) => {
                let _ = client.delete(&scratch, &key, None).await;
                return Err(input_unavailable(request.content_id, format!("input token: {e}")));
            }
        };
        let runtime = buckyos_api::get_buckyos_api_runtime().map_err(|e| internal(format!("runtime: {e}")))?;
        let hint = ndn_lib::NdnHint { path: None, token: Some(issued.token.clone()) };
        let url = runtime.ndn_read_url(None, &file_id, Some(&hint));
        Ok(ToolInput {
            secrets: vec![url.clone(), issued.token],
            location: url,
            size,
            protocols: NDN_PROTOCOL_WHITELIST,
            lease: Some(ToolInputLease { key, token_id: issued.token_id }),
        })
    }

    async fn release_tool_input(&self, lease: &ToolInputLease) {
        let client = match self.bucket_client().await {
            Ok(client) => client,
            Err(e) => {
                log::warn!("release input {}: {}", lease.key, e.message);
                return;
            }
        };
        if let Err(e) = client.revoke_access_token(&lease.token_id).await {
            log::warn!("revoke input token of {}: {e}", lease.key);
        }
        if let Err(e) = client.delete(&buckyos_api::workflow_scratch_bucket(), &lease.key, None).await {
            log::warn!("unbind input {}: {e}", lease.key);
        }
    }

    async fn put_artifact(&self, key: &str, name: &str, content_type: &str, bytes: Vec<u8>) -> Result<ArtifactRef, ThunkExecutionError> {
        self.bind(key, name, content_type, bytes.as_slice()).await
    }

    async fn put_artifact_file(&self, key: &str, name: &str, content_type: &str, path: &Path) -> Result<ArtifactRef, ThunkExecutionError> {
        let file = tokio::fs::File::open(path)
            .await
            .map_err(|e| internal(format!("read {}: {e}", path.display())))?;
        self.bind(key, name, content_type, file).await
    }

    async fn put_object(&self, obj_type: &str, value: &Value) -> Result<String, ThunkExecutionError> {
        self.objects
            .put_json(obj_type, value)
            .await
            .map_err(|e| internal(e.to_string()))
    }

    async fn get_object(&self, obj_id: &str) -> Result<Option<Value>, ThunkExecutionError> {
        self.objects
            .get_json(obj_id)
            .await
            .map_err(|e| internal(e.to_string()))
    }

    async fn artifact_available(&self, obj_id: &str) -> bool {
        let Ok(id) = ObjId::new(obj_id) else {
            return false;
        };
        let Ok(body) = self.store.get_object(&id).await else {
            return false;
        };
        if !id.is_file_object() {
            return true;
        }
        let Ok(file) = ndn_lib::load_named_obj::<FileObject>(&body) else {
            return false;
        };
        let Ok(content) = ObjId::new(&file.content) else {
            return file.size == 0;
        };
        let available = self
            .store
            .is_object_stored(&content, None)
            .await
            .unwrap_or(false);
        if available {
            let _ = self.pin_artifact(&id).await;
        }
        available
    }

    async fn grant_holdings(&self, user_id: &str, app_id: &str, obj_ids: &[String]) -> Result<(), String> {
        let client = self.bucket_client().await.map_err(|e| e.message)?;
        client.grant_holdings(user_id, app_id, obj_ids).await.map_err(|e| e.to_string())
    }
}
