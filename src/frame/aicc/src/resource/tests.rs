use super::*;
use std::collections::BTreeMap;
use std::io::Write;
use std::sync::Mutex;
use zip::write::SimpleFileOptions;

/// Evicts everything nothing holds, however recently it was written.
async fn collect_all(store: &NamedDataMgr) {
    store.maintenance_round(false).await.unwrap();
    store
        .evict_unprotected(std::time::Duration::ZERO, 0)
        .await
        .unwrap();
}

#[tokio::test]
async fn imported_file_sniffs_mime_and_request_retention_protects_content_until_last_guard() {
    let root = tempfile::tempdir().unwrap();
    let layout = root.path().join("layout.json");
    std::fs::write(
        &layout,
        r#"{"stores":[{"path":"store","store_id":"test"}]}"#,
    )
    .unwrap();
    let store = NamedDataMgr::get_store_mgr(&layout, &std::collections::HashMap::new())
        .await
        .unwrap();
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.resize(16384, 0x5a);
    let chunk = ChunkHasher::new(None)
        .unwrap()
        .calc_chunk_id_from_bytes(&bytes);
    store.put_chunk(&chunk, &bytes).await.unwrap();
    let file = FileObject::new(
        "picture.png".to_string(),
        bytes.len() as u64,
        chunk.to_string(),
    );
    let (obj_id, encoded) = file.gen_obj_id();
    store.put_object(&obj_id, &encoded).await.unwrap();
    let resource = NamedDataMgrResourceStore::new(store.clone());
    let guard = resource.retain(&obj_id, None).await.unwrap().unwrap();
    let last_guard = guard.clone();
    let inspected = resource.inspect(&obj_id).await.unwrap();
    assert_eq!(inspected.mime.as_deref(), Some("image/png"));
    collect_all(&store).await;
    assert_eq!(resource.read(&obj_id, 32768).await.unwrap(), bytes);
    drop(guard);
    collect_all(&store).await;
    assert_eq!(resource.read(&obj_id, 32768).await.unwrap(), bytes);
    drop(last_guard);
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            collect_all(&store).await;
            if resource.read(&obj_id, 32768).await.is_err() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("request pin must be released after the last guard drops");
}

#[tokio::test]
async fn uncertain_provider_acceptance_retains_only_its_bounded_owner_pin() {
    let root = tempfile::tempdir().unwrap();
    let layout = root.path().join("layout.json");
    std::fs::write(
        &layout,
        r#"{"stores":[{"path":"store","store_id":"test"}]}"#,
    )
    .unwrap();
    let store = NamedDataMgr::get_store_mgr(&layout, &std::collections::HashMap::new())
        .await
        .unwrap();
    let obj_id = FileObject::new("pending.txt".into(), 0, "mix256:00".into())
        .gen_obj_id()
        .0;
    let resource = NamedDataMgrResourceStore::new(store.clone());
    let guard = resource.retain(&obj_id, None).await.unwrap().unwrap();
    let spec = guard.spec.clone();
    guard.keep_until_expiry();
    drop(guard);
    tokio::task::yield_now().await;
    assert_eq!(store.unpin_owner(&spec.owner).await.unwrap(), 1);
    let bad = ResourceLeaseSpec {
        obj_id: obj_id.to_string(),
        owner: "another-service".into(),
    };
    assert!(resource.retain(&obj_id, Some(&bad)).await.is_err());
}

#[derive(Default)]
struct RecordingAuthorizer {
    operations: Mutex<Vec<ResourceAccessOperation>>,
    denied: Option<ResourceAccessOperation>,
}

#[async_trait]
impl ResourceAuthorizer for RecordingAuthorizer {
    async fn authorize(
        &self,
        _context: &ResourceAccessContext,
        _target: &ResourceTarget,
        operation: ResourceAccessOperation,
    ) -> Result<(), ResourceError> {
        self.operations.lock().unwrap().push(operation);
        if self.denied == Some(operation) {
            Err(ResourceError::new(
                ResourceFailure::Unauthorized,
                "resource access denied",
            ))
        } else {
            Ok(())
        }
    }
}

#[derive(Default)]
struct FakeStore {
    files: Mutex<BTreeMap<String, (StoredFile, Vec<u8>)>>,
    targets: Mutex<Vec<ArtifactTarget>>,
}

impl FakeStore {
    fn insert(&self, file: StoredFile, bytes: Vec<u8>) {
        self.files
            .lock()
            .unwrap()
            .insert(file.obj_id.to_string(), (file, bytes));
    }
}

#[async_trait]
impl ResourceStore for FakeStore {
    async fn inspect(&self, obj_id: &ObjId) -> Result<StoredFile, ResourceError> {
        self.files
            .lock()
            .unwrap()
            .get(&obj_id.to_string())
            .map(|entry| entry.0.clone())
            .ok_or_else(|| ResourceError::new(ResourceFailure::Unavailable, "not found"))
    }

    async fn read(&self, obj_id: &ObjId, max_bytes: u64) -> Result<Vec<u8>, ResourceError> {
        let bytes = self
            .files
            .lock()
            .unwrap()
            .get(&obj_id.to_string())
            .map(|entry| entry.1.clone())
            .ok_or_else(|| ResourceError::new(ResourceFailure::Unavailable, "not found"))?;
        if bytes.len() as u64 > max_bytes {
            return Err(ResourceError::new(
                ResourceFailure::LimitExceeded,
                "too large",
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
        let mut file = FileObject::new(
            spec.name.clone(),
            bytes.len() as u64,
            "sha256:artifact-content".to_string(),
        );
        file.apply_media_meta(
            &ndn_lib::probe_media_meta(&ndn_lib::MemoryByteSource::new(bytes), &spec.name, Some(&spec.mime)).await,
        );
        file.meta.insert(
            "digest".to_string(),
            json!(format!("sha256:{}", sha256_hex(bytes))),
        );
        for (key, value) in &spec.attributes {
            file.meta.insert(key.clone(), value.clone());
        }
        let (obj_id, _) = file.gen_obj_id();
        let key = target.key(&obj_id, &spec.name);
        let mut stored = stored_file_from_object(obj_id, file)?;
        stored.bucket_ref = Some(bucket_obj_url(&target.bucket, &key));
        self.targets.lock().unwrap().push(target.clone());
        self.insert(stored.clone(), bytes.to_vec());
        Ok(stored)
    }
}

struct FakeFetcher {
    response: FetchedResource,
}

#[async_trait]
impl UrlResourceFetcher for FakeFetcher {
    async fn fetch(
        &self,
        _url: &reqwest::Url,
        max_bytes: u64,
    ) -> Result<FetchedResource, ResourceError> {
        if self.response.bytes.len() as u64 > max_bytes {
            return Err(ResourceError::new(
                ResourceFailure::LimitExceeded,
                "too large",
            ));
        }
        Ok(self.response.clone())
    }
}

fn context() -> ResourceAccessContext {
    ResourceAccessContext::new("tenant", "caller", "request").unwrap()
}

#[test]
fn a_group_token_files_its_artifacts_in_its_issuers_bucket() {
    let token = ResourceAccessContext::new("token:0123456789abcdef", "token:0123456789abcdef", "r")
        .unwrap()
        .with_app(Some("token-0123456789abcdef".into()));
    assert!(ArtifactTarget::new(&token, AICC_BUCKET_OUTPUTS).is_err());
    let target = ArtifactTarget::new(
        &token.with_bucket_owner(Some("alice".into())),
        AICC_BUCKET_OUTPUTS,
    )
    .unwrap();
    assert_eq!(target.bucket.owner, "alice");
    assert_eq!(target.app_id.as_deref(), Some("token-0123456789abcdef"));
}

fn obj_id_for(file: &FileObject) -> ObjId {
    file.gen_obj_id().0
}

fn stored_named(bytes: &[u8], mime: &str) -> StoredFile {
    let mut file = FileObject::new(
        "input.bin".to_string(),
        bytes.len() as u64,
        "sha256:content".to_string(),
    );
    file.meta.insert("mime".to_string(), json!(mime));
    file.meta.insert("width".to_string(), json!(640));
    stored_file_from_object(obj_id_for(&file), file).unwrap()
}

fn manager(
    authorizer: Arc<RecordingAuthorizer>,
    store: Arc<FakeStore>,
    limits: ResourceLimits,
) -> ResourceManager {
    ResourceManager::new(
        authorizer,
        store,
        Arc::new(FakeFetcher {
            response: FetchedResource {
                bytes: b"url-data".to_vec(),
                mime: Some("image/png".to_string()),
                file_name: Some("image.png".to_string()),
            },
        }),
        limits,
    )
    .unwrap()
}

/// The zone gateway serves named objects, so objects have a public URL.
const ZONE_BASE_URL: &str = "https://zone.example.test/ndn/";

fn serving_manager(
    authorizer: Arc<RecordingAuthorizer>,
    store: Arc<FakeStore>,
) -> ResourceManager {
    manager(authorizer, store, ResourceLimits::default())
        .with_object_url_provider(Arc::new(StubObjectUrls { public: true }))
}

struct StubObjectUrls {
    public: bool,
}

#[async_trait]
impl NamedObjectUrlProvider for StubObjectUrls {
    fn object_url(&self, obj_id: &ObjId) -> Option<String> {
        ZoneNamedObjectUrlProvider::new(ZONE_BASE_URL).object_url(obj_id)
    }

    async fn is_public(&self, _url: &str) -> bool {
        self.public
    }
}

#[tokio::test]
async fn url_or_bytes_form_inlines_an_object_a_provider_could_not_fetch() {
    let store = Arc::new(FakeStore::default());
    let bytes = b"private-artifact".to_vec();
    let stored = stored_named(&bytes, "image/png");
    let obj_id = stored.obj_id.clone();
    store.insert(stored, bytes.clone());
    let manager = manager(Arc::new(RecordingAuthorizer::default()), store, ResourceLimits::default())
        .with_object_url_provider(Arc::new(StubObjectUrls { public: false }))
        .with_input_form(ResourceInputForm::UrlOrBytes);
    let source = ResourceRef::NamedObject { obj_id };
    let inspected = manager
        .inspect(&context(), std::slice::from_ref(&source))
        .await
        .unwrap();
    let materialized = manager
        .materialize_after_provider_selected(&context(), "provider-call", inspected)
        .await
        .unwrap();
    assert_eq!(materialized[0].url(), None);
    assert_eq!(materialized[0].bytes(), bytes.as_slice());
}

#[tokio::test]
async fn url_or_bytes_form_passes_the_url_through_without_downloading() {
    let authorizer = Arc::new(RecordingAuthorizer::default());
    let store = Arc::new(FakeStore::default());
    let manager = manager(authorizer.clone(), store, ResourceLimits::default())
        .with_input_form(ResourceInputForm::UrlOrBytes);

    let source = ResourceRef::url(
        "https://cdn.example.test/image.png".to_string(),
        Some("image/png".to_string()),
    );
    let inspected = manager
        .inspect(&context(), std::slice::from_ref(&source))
        .await
        .unwrap();
    assert_eq!(inspected.metadata()[0].kind, ResourceKind::Url);
    assert_eq!(
        inspected.metadata()[0].file_name.as_deref(),
        Some("image.png")
    );

    let materialized = manager
        .materialize_after_provider_selected(&context(), "provider-call", inspected)
        .await
        .unwrap();
    assert!(materialized.is_empty());
    // `FetchUrl` is still authorized: the URL does leave AICC, it is the
    // Provider that resolves it. Only the network fetch is skipped.
    assert_eq!(
        authorizer.operations.lock().unwrap().as_slice(),
        &[
            ResourceAccessOperation::Inspect,
            ResourceAccessOperation::FetchUrl
        ]
    );
}

#[tokio::test]
async fn url_only_form_also_passes_the_url_through_without_downloading() {
    let authorizer = Arc::new(RecordingAuthorizer::default());
    let store = Arc::new(FakeStore::default());
    let manager = manager(authorizer.clone(), store, ResourceLimits::default())
        .with_input_form(ResourceInputForm::UrlOnly);

    let source = ResourceRef::url(
        "https://cdn.example.test/image.png".to_string(),
        Some("image/png".to_string()),
    );
    let inspected = manager
        .inspect(&context(), std::slice::from_ref(&source))
        .await
        .unwrap();
    let materialized = manager
        .materialize_after_provider_selected(&context(), "provider-call", inspected)
        .await
        .unwrap();
    assert!(materialized.is_empty());
    assert_eq!(
        authorizer.operations.lock().unwrap().as_slice(),
        &[
            ResourceAccessOperation::Inspect,
            ResourceAccessOperation::FetchUrl
        ]
    );
}

#[tokio::test]
async fn bytes_only_form_still_downloads_before_encoding() {
    let authorizer = Arc::new(RecordingAuthorizer::default());
    let store = Arc::new(FakeStore::default());
    // `BytesOnly` is the default: an unauthorized codec must not change
    // behaviour.
    let manager = manager(authorizer.clone(), store, ResourceLimits::default());

    let source = ResourceRef::url(
        "https://cdn.example.test/image.png".to_string(),
        Some("image/png".to_string()),
    );
    let inspected = manager
        .inspect(&context(), std::slice::from_ref(&source))
        .await
        .unwrap();
    let materialized = manager
        .materialize_after_provider_selected(&context(), "provider-call", inspected)
        .await
        .unwrap();
    assert_eq!(materialized[0].bytes(), b"url-data");
    assert_eq!(materialized[0].url(), None);
    assert_eq!(
        authorizer.operations.lock().unwrap().as_slice(),
        &[
            ResourceAccessOperation::Inspect,
            ResourceAccessOperation::FetchUrl
        ]
    );
}

#[tokio::test]
async fn named_object_prefers_the_zone_url_over_inlining_its_bytes() {
    let authorizer = Arc::new(RecordingAuthorizer::default());
    let store = Arc::new(FakeStore::default());
    let bytes = b"named-content".to_vec();
    let stored = stored_named(&bytes, "image/png");
    let obj_id = stored.obj_id.clone();
    store.insert(stored, bytes.clone());
    let manager = serving_manager(authorizer.clone(), store)
        .with_input_form(ResourceInputForm::UrlOrBytes);

    let source = ResourceRef::NamedObject {
        obj_id: obj_id.clone(),
    };
    let inspected = manager
        .inspect(&context(), std::slice::from_ref(&source))
        .await
        .unwrap();
    let materialized = manager
        .materialize_after_provider_selected(&context(), "provider-call", inspected)
        .await
        .unwrap();
    assert_eq!(materialized.len(), 1);
    // The payload never entered this process.
    assert_eq!(materialized[0].bytes(), b"");
    assert_eq!(
        materialized[0].url(),
        Some(format!("{ZONE_BASE_URL}{}", obj_id.to_string()).as_str())
    );
    assert_eq!(
        authorizer.operations.lock().unwrap().as_slice(),
        &[
            ResourceAccessOperation::Inspect,
            ResourceAccessOperation::ReadContent
        ]
    );
}

#[tokio::test]
async fn named_object_falls_back_to_bytes_when_the_zone_serves_no_objects() {
    let authorizer = Arc::new(RecordingAuthorizer::default());
    let store = Arc::new(FakeStore::default());
    let bytes = b"named-content".to_vec();
    let stored = stored_named(&bytes, "image/png");
    let obj_id = stored.obj_id.clone();
    store.insert(stored, bytes.clone());
    // No object URL provider: this zone does not expose NDN objects.
    let manager = manager(authorizer.clone(), store, ResourceLimits::default())
        .with_input_form(ResourceInputForm::UrlOrBytes);

    let source = ResourceRef::NamedObject { obj_id };
    let inspected = manager
        .inspect(&context(), std::slice::from_ref(&source))
        .await
        .unwrap();
    let materialized = manager
        .materialize_after_provider_selected(&context(), "provider-call", inspected)
        .await
        .unwrap();
    assert_eq!(materialized[0].bytes(), bytes.as_slice());
    assert_eq!(materialized[0].url(), None);
}

#[tokio::test]
async fn url_only_form_rejects_a_named_object_when_the_zone_serves_no_objects() {
    let authorizer = Arc::new(RecordingAuthorizer::default());
    let store = Arc::new(FakeStore::default());
    let stored = stored_named(b"named-content", "image/png");
    let obj_id = stored.obj_id.clone();
    store.insert(stored, b"named-content".to_vec());
    let manager = manager(authorizer, store, ResourceLimits::default())
        .with_input_form(ResourceInputForm::UrlOnly);

    let source = ResourceRef::NamedObject { obj_id };
    let inspected = manager
        .inspect(&context(), std::slice::from_ref(&source))
        .await
        .unwrap();
    let error = manager
        .materialize_after_provider_selected(&context(), "provider-call", inspected)
        .await
        .unwrap_err();
    assert_eq!(error.failure, ResourceFailure::Unavailable);
}

#[tokio::test]
async fn url_only_form_publishes_base64_payloads_so_they_gain_an_object_url() {
    let authorizer = Arc::new(RecordingAuthorizer::default());
    let store = Arc::new(FakeStore::default());
    let manager = serving_manager(authorizer.clone(), store.clone())
        .with_input_form(ResourceInputForm::UrlOnly);

    let payload = b"inline-payload";
    let source = ResourceRef::Base64 {
        mime: "image/png".to_string(),
        data_base64: BASE64_STANDARD.encode(payload),
    };
    let inspected = manager
        .inspect(&context(), std::slice::from_ref(&source))
        .await
        .unwrap();
    let materialized = manager
        .materialize_after_provider_selected(&context(), "provider-call", inspected)
        .await
        .unwrap();
    assert_eq!(materialized[0].bytes(), b"");
    let url = materialized[0].url().unwrap();
    assert!(
        url.starts_with(ZONE_BASE_URL),
        "unexpected object URL: {url}"
    );
    assert_eq!(
        authorizer.operations.lock().unwrap().as_slice(),
        &[
            ResourceAccessOperation::Inspect,
            ResourceAccessOperation::ReadContent,
            ResourceAccessOperation::WriteArtifact
        ]
    );
    let advertised = url.strip_prefix(ZONE_BASE_URL).unwrap();
    assert!(
        advertised.contains(':'),
        "object URL must use the `{{obj_type}}:{{hex}}` form, got {advertised}"
    );
    let stored = store.files.lock().unwrap().get(advertised).cloned();
    assert_eq!(stored.map(|entry| entry.1), Some(payload.to_vec()));
}


#[tokio::test]
async fn url_or_bytes_and_bytes_only_forms_keep_base64_inline() {
    for form in [ResourceInputForm::UrlOrBytes, ResourceInputForm::BytesOnly] {
        let authorizer = Arc::new(RecordingAuthorizer::default());
        let store = Arc::new(FakeStore::default());
        let manager = serving_manager(authorizer.clone(), store).with_input_form(form);

        let payload = b"inline-payload";
        let source = ResourceRef::Base64 {
            mime: "image/png".to_string(),
            data_base64: BASE64_STANDARD.encode(payload),
        };
        let inspected = manager
            .inspect(&context(), std::slice::from_ref(&source))
            .await
            .unwrap();
        let materialized = manager
            .materialize_after_provider_selected(&context(), "provider-call", inspected)
            .await
            .unwrap();
        assert_eq!(materialized[0].bytes(), payload.as_slice(), "{form:?}");
        assert_eq!(materialized[0].url(), None, "{form:?}");
    }
}

#[tokio::test]
async fn bytes_only_form_reads_named_object_bytes_even_when_the_zone_serves_objects() {
    let authorizer = Arc::new(RecordingAuthorizer::default());
    let store = Arc::new(FakeStore::default());
    let bytes = b"named-content".to_vec();
    let stored = stored_named(&bytes, "image/png");
    let obj_id = stored.obj_id.clone();
    store.insert(stored, bytes.clone());
    let manager = serving_manager(authorizer, store);

    let source = ResourceRef::NamedObject { obj_id };
    let inspected = manager
        .inspect(&context(), std::slice::from_ref(&source))
        .await
        .unwrap();
    let materialized = manager
        .materialize_after_provider_selected(&context(), "provider-call", inspected)
        .await
        .unwrap();
    assert_eq!(materialized[0].bytes(), bytes.as_slice());
    assert_eq!(materialized[0].url(), None);
}

#[tokio::test]
async fn inspect_named_object_reads_metadata_only_then_materializes_after_selection() {
    let authorizer = Arc::new(RecordingAuthorizer::default());
    let store = Arc::new(FakeStore::default());
    let bytes = b"named-content".to_vec();
    let stored = stored_named(&bytes, "image/png");
    let obj_id = stored.obj_id.clone();
    store.insert(stored, bytes.clone());
    let manager = manager(authorizer.clone(), store, ResourceLimits::default());

    let source = ResourceRef::NamedObject {
        obj_id: obj_id.clone(),
    };
    let inspected = manager
        .inspect(&context(), std::slice::from_ref(&source))
        .await
        .unwrap();
    assert_eq!(inspected.metadata()[0].size_bytes, Some(bytes.len() as u64));
    assert_eq!(
        authorizer.operations.lock().unwrap().as_slice(),
        &[ResourceAccessOperation::Inspect]
    );

    let materialized = manager
        .materialize_after_provider_selected(&context(), "provider-call", inspected)
        .await
        .unwrap();
    assert_eq!(materialized[0].bytes(), bytes);
    assert_eq!(materialized[0].key(), &ResourceKey::from_ref(&source));
    let parts = materialized[0].clone().into_codec_parts().unwrap();
    assert_eq!(parts.key, ResourceKey::from_ref(&source));
    assert_eq!(parts.bytes, bytes);
    assert_eq!(parts.mime.as_deref(), Some("image/png"));
    assert_eq!(parts.file_name.as_deref(), Some("input.bin"));
    assert_eq!(
        authorizer.operations.lock().unwrap().as_slice(),
        &[
            ResourceAccessOperation::Inspect,
            ResourceAccessOperation::ReadContent
        ]
    );
    assert!(format!("{:?}", materialized[0]).contains("<redacted>"));
    assert!(!format!("{:?}", materialized[0]).contains("named-content"));
}

#[tokio::test]
async fn untyped_image_objects_use_the_detected_mime_after_authorized_read() {
    let store = Arc::new(FakeStore::default());
    let bytes = b"GIF89a\x01\0\x01\0".to_vec();
    let stored = stored_named(&bytes, DEFAULT_RESOURCE_MIME);
    let source = ResourceRef::named_object(stored.obj_id.clone());
    store.insert(stored, bytes);
    let manager = manager(
        Arc::new(RecordingAuthorizer::default()),
        store,
        ResourceLimits::default(),
    );
    let inspected = manager.inspect(&context(), &[source]).await.unwrap();
    let resources = manager
        .materialize_after_provider_selected(&context(), "provider-call", inspected)
        .await
        .unwrap();
    assert_eq!(
        resources[0]
            .clone()
            .into_codec_parts()
            .unwrap()
            .mime
            .as_deref(),
        Some("image/gif")
    );
}

#[tokio::test]
async fn all_resource_kinds_require_authorization_and_mime_validation() {
    let authorizer = Arc::new(RecordingAuthorizer::default());
    let manager = manager(
        authorizer.clone(),
        Arc::new(FakeStore::default()),
        ResourceLimits {
            allowed_mime_types: vec!["image/*".to_string()],
            ..ResourceLimits::default()
        },
    );
    let inspected = manager
        .inspect(
            &context(),
            &[
                ResourceRef::url(
                    "https://assets.example/image.png".to_string(),
                    Some("image/png".to_string()),
                ),
                ResourceRef::base64("image/png".to_string(), "aW1hZ2U=".to_string()),
            ],
        )
        .await
        .unwrap();
    let materialized = manager
        .materialize_after_provider_selected(&context(), "selected", inspected)
        .await
        .unwrap();
    assert_eq!(materialized.len(), 2);
    assert_eq!(
        authorizer.operations.lock().unwrap().as_slice(),
        &[
            ResourceAccessOperation::Inspect,
            ResourceAccessOperation::Inspect,
            ResourceAccessOperation::FetchUrl,
            ResourceAccessOperation::ReadContent,
        ]
    );

    let error = manager
        .inspect(
            &context(),
            &[ResourceRef::base64(
                "text/plain".to_string(),
                "dGV4dA==".to_string(),
            )],
        )
        .await
        .unwrap_err();
    assert_eq!(error.failure, ResourceFailure::MimeNotAllowed);
}

#[tokio::test]
async fn url_materialization_produces_safe_codec_handoff() {
    let manager = manager(
        Arc::new(RecordingAuthorizer::default()),
        Arc::new(FakeStore::default()),
        ResourceLimits {
            allowed_mime_types: vec!["image/*".to_string()],
            ..ResourceLimits::default()
        },
    );
    let source = ResourceRef::url(
        "https://assets.example/image.png".to_string(),
        Some("image/png".to_string()),
    );
    let inspected = manager
        .inspect(&context(), std::slice::from_ref(&source))
        .await
        .unwrap();
    let materialized = manager
        .materialize_after_provider_selected(&context(), "selected", inspected)
        .await
        .unwrap();
    let parts = materialized
        .into_iter()
        .next()
        .unwrap()
        .into_codec_parts()
        .unwrap();
    assert_eq!(parts.key, ResourceKey::from_ref(&source));
    assert_eq!(parts.bytes, b"url-data");
    assert_eq!(parts.mime.as_deref(), Some("image/png"));
    assert_eq!(parts.file_name.as_deref(), Some("image.png"));
    assert!(!format!("{parts:?}").contains("url-data"));
}

#[test]
fn stable_keys_cover_all_refs_without_secrets() {
    let base64_content = "YmFzZTY0LXN1cGVyLXNlY3JldA==";
    let refs = [
        ResourceRef::url(
            "https://assets.example/private-name.png".to_string(),
            Some("image/png".to_string()),
        ),
        ResourceRef::base64("image/png".to_string(), base64_content.to_string()),
        ResourceRef::NamedObject {
            obj_id: obj_id_for(&FileObject::new(
                "secret-name".to_string(),
                1,
                "sha256:content".to_string(),
            )),
        },
    ];
    assert_eq!(
        ResourceKey::from_ref(&refs[0]).as_str(),
        "aicc-resource-v1:url:6e4aeb88c12e7bdc80c938d118eab0de4980479b0bff852221cc250a9295c2ab"
    );
    assert_eq!(
        ResourceKey::from_ref(&refs[1]).as_str(),
        "aicc-resource-v1:base64:9b3239901c49146e7642a71a4d3f6686d969f98a563d57386686ad65844caf65"
    );
    for resource in &refs {
        let key = ResourceKey::from_ref(resource);
        assert_eq!(key, ResourceKey::from_ref(resource));
        assert!(!key.as_str().contains(base64_content));
        assert!(!key.as_str().contains("private-name"));
    }
    assert_ne!(
        ResourceKey::from_ref(&refs[0]),
        ResourceKey::from_ref(&refs[1])
    );
    assert_ne!(
        ResourceKey::from_ref(&refs[1]),
        ResourceKey::from_ref(&refs[2])
    );
}

#[tokio::test]
async fn rejects_invalid_urls_base64_counts_sizes_and_phase_violation() {
    let limits = ResourceLimits {
        max_resources: 1,
        max_single_bytes: 8,
        max_total_bytes: 8,
        max_inline_bytes: 4,
        ..ResourceLimits::default()
    };
    let manager = manager(
        Arc::new(RecordingAuthorizer::default()),
        Arc::new(FakeStore::default()),
        limits,
    );
    let local = manager
        .inspect(
            &context(),
            &[ResourceRef::url("https://127.0.0.1/a".to_string(), None)],
        )
        .await
        .unwrap_err();
    assert_eq!(local.failure, ResourceFailure::InvalidReference);

    let base64 = manager
        .inspect(
            &context(),
            &[ResourceRef::base64(
                "image/png".to_string(),
                "not-base64".to_string(),
            )],
        )
        .await
        .unwrap_err();
    assert_eq!(base64.failure, ResourceFailure::Base64Invalid);

    let count = manager
        .inspect(
            &context(),
            &[
                ResourceRef::base64("image/png".to_string(), "YQ==".to_string()),
                ResourceRef::base64("image/png".to_string(), "Yg==".to_string()),
            ],
        )
        .await
        .unwrap_err();
    assert_eq!(count.failure, ResourceFailure::CountExceeded);

    let inspected = manager
        .inspect(
            &context(),
            &[ResourceRef::base64(
                "image/png".to_string(),
                "YQ==".to_string(),
            )],
        )
        .await
        .unwrap();
    let phase = manager
        .materialize_after_provider_selected(&context(), "", inspected)
        .await
        .unwrap_err();
    assert_eq!(phase.failure, ResourceFailure::PhaseViolation);
}

#[tokio::test]
async fn each_input_kind_is_held_to_the_model_ceiling_for_that_kind() {
    let store = Arc::new(FakeStore::default());
    let audio = b"twelve bytes".to_vec();
    let stored = stored_named(&audio, "audio/wav");
    let audio_id = stored.obj_id.clone();
    store.insert(stored, audio);
    let pdf = b"a document of more than eight".to_vec();
    let stored = stored_named(&pdf, "application/pdf");
    let pdf_id = stored.obj_id.clone();
    store.insert(stored, pdf);
    let manager = manager(
        Arc::new(RecordingAuthorizer::default()),
        store,
        ResourceLimits {
            max_kind_bytes: BTreeMap::from([
                ("audio".to_string(), 8),
                ("image".to_string(), 2),
            ]),
            ..ResourceLimits::default()
        },
    );
    let named = manager
        .inspect(&context(), &[ResourceRef::NamedObject { obj_id: audio_id }])
        .await
        .unwrap_err();
    assert_eq!(named.failure, ResourceFailure::LimitExceeded);
    assert!(named.message.contains("audio.max_input_bytes"));
    let inline = manager
        .inspect(
            &context(),
            &[ResourceRef::base64("image/png".to_string(), "YWJj".to_string())],
        )
        .await
        .unwrap_err();
    assert_eq!(inline.failure, ResourceFailure::LimitExceeded);
    // A kind the model states no ceiling for has only the single limit.
    manager
        .inspect(&context(), &[ResourceRef::NamedObject { obj_id: pdf_id }])
        .await
        .unwrap();
    assert_eq!(input_kind_of_mime("application/pdf"), Some("document"));
    assert_eq!(input_kind_of_mime("video/webm; codecs=vp9"), Some("video"));
    assert_eq!(input_kind_of_mime("text/plain"), None);
}

#[tokio::test]
async fn authorization_failure_is_stable_resource_invalid() {
    let authorizer = Arc::new(RecordingAuthorizer {
        operations: Mutex::new(Vec::new()),
        denied: Some(ResourceAccessOperation::ReadContent),
    });
    let manager = manager(
        authorizer,
        Arc::new(FakeStore::default()),
        ResourceLimits::default(),
    );
    let inspected = manager
        .inspect(
            &context(),
            &[ResourceRef::base64(
                "image/png".to_string(),
                "YQ==".to_string(),
            )],
        )
        .await
        .unwrap();
    let error = manager
        .materialize_after_provider_selected(&context(), "selected", inspected)
        .await
        .unwrap_err();
    assert_eq!(error.to_aicc_error().code, AiccErrorCode::ResourceInvalid);
    assert!(!error.to_aicc_error().retriable);
}

#[tokio::test]
async fn rejects_content_that_conflicts_with_declared_mime() {
    let manager = manager(
        Arc::new(RecordingAuthorizer::default()),
        Arc::new(FakeStore::default()),
        ResourceLimits::default(),
    );
    let png = BASE64_STANDARD.encode(b"\x89PNG\r\n\x1a\ncontent");
    let inspected = manager
        .inspect(
            &context(),
            &[ResourceRef::base64("image/jpeg".to_string(), png)],
        )
        .await
        .unwrap();
    let error = manager
        .materialize_after_provider_selected(&context(), "selected", inspected)
        .await
        .unwrap_err();
    assert_eq!(error.failure, ResourceFailure::MimeMismatch);
}

#[tokio::test]
async fn a_recording_keeps_its_audio_type_in_a_container_that_sniffs_as_video() {
    let manager = manager(
        Arc::new(RecordingAuthorizer::default()),
        Arc::new(FakeStore::default()),
        ResourceLimits::default(),
    );
    for (mime, header) in [
        ("audio/mp4", &b"\x00\x00\x00\x1cftypM4A \x00\x00\x02\x00"[..]),
        ("audio/webm", &b"\x1a\x45\xdf\xa3\x9fB\x86\x81\x01B\xf7\x81\x01"[..]),
    ] {
        let inspected = manager
            .inspect(
                &context(),
                &[ResourceRef::base64(mime.to_string(), BASE64_STANDARD.encode(header))],
            )
            .await
            .unwrap();
        let materialized = manager
            .materialize_after_provider_selected(&context(), "selected", inspected)
            .await
            .unwrap();
        assert_eq!(materialized[0].metadata.mime.as_deref(), Some(mime));
    }
    assert!(!mime_matches("audio/mp4", "image/png"));
    assert!(!mime_matches("audio/webm", "video/mp4"));
}

#[test]
fn zip_archive_limits_path_traversal_file_count_ratio_and_depth() {
    let safe = zip_bytes(&[("safe/file.txt", b"hello")]);
    let metadata = ResourceMetadata {
        kind: ResourceKind::Base64,
        obj_id: None,
        mime: Some("application/zip".to_string()),
        size_bytes: Some(safe.len() as u64),
        digest: None,
        file_name: Some("safe.zip".to_string()),
        attributes: Map::new(),
    };
    inspect_archive(&safe, &metadata, &ResourceLimits::default()).unwrap();

    let traversal = zip_bytes(&[("../escape.txt", b"bad")]);
    assert_eq!(
        inspect_archive(&traversal, &metadata, &ResourceLimits::default())
            .unwrap_err()
            .failure,
        ResourceFailure::ArchivePathTraversal
    );

    let two_files = zip_bytes(&[("one", b"1"), ("two", b"2")]);
    assert_eq!(
        inspect_archive(
            &two_files,
            &metadata,
            &ResourceLimits {
                max_archive_files: 1,
                ..ResourceLimits::default()
            }
        )
        .unwrap_err()
        .failure,
        ResourceFailure::ArchiveFileCountExceeded
    );

    let bomb = zip_bytes(&[("bomb", &[0u8; 4096])]);
    assert_eq!(
        inspect_archive(
            &bomb,
            &metadata,
            &ResourceLimits {
                max_archive_expansion_ratio: 2,
                ..ResourceLimits::default()
            }
        )
        .unwrap_err()
        .failure,
        ResourceFailure::ArchiveExpansionExceeded
    );

    let nested = zip_bytes(&[("inner.zip", &safe)]);
    assert_eq!(
        inspect_archive(
            &nested,
            &metadata,
            &ResourceLimits {
                max_archive_depth: 1,
                ..ResourceLimits::default()
            }
        )
        .unwrap_err()
        .failure,
        ResourceFailure::ArchiveDepthExceeded
    );

    let encrypted = mark_zip_encrypted(zip_bytes(&[("secret.txt", b"secret")]));
    assert_eq!(
        inspect_archive(&encrypted, &metadata, &ResourceLimits::default())
            .unwrap_err()
            .failure,
        ResourceFailure::ArchiveEncrypted
    );
}

#[tokio::test]
async fn writes_named_artifact_with_embedding_metadata() {
    let authorizer = Arc::new(RecordingAuthorizer::default());
    let store = Arc::new(FakeStore::default());
    let manager = manager(authorizer.clone(), store.clone(), ResourceLimits::default());
    let artifact = manager
        .write_artifact(
            &context(),
            b"embedding-data",
            ArtifactSpec {
                name: "embedding.bin".to_string(),
                mime: "application/octet-stream".to_string(),
                attributes: Map::new(),
                embedding: Some(EmbeddingArtifactMetadata {
                    rows: 2,
                    dimensions: 1536,
                    space: "cosine".to_string(),
                }),
            },
        )
        .await
        .unwrap();
    let ResourceRef::NamedObject { obj_id } = &artifact.resource else {
        panic!("artifact must be a named object");
    };
    let metadata = artifact.metadata.unwrap();
    let target = store.targets.lock().unwrap()[0].clone();
    assert_eq!(target.bucket.to_string(), "user/aicc/tenant/outputs");
    assert_eq!(
        metadata["bucket_ref"],
        json!(bucket_obj_url(
            &target.bucket,
            &target.key(obj_id, "embedding.bin")
        ))
    );
    assert!(target.key(obj_id, "embedding.bin").starts_with("_/"));
    assert_eq!(metadata["rows"], json!(2));
    assert_eq!(metadata["dimensions"], json!(1536));
    assert_eq!(metadata["space"], json!("cosine"));
    assert_eq!(
        authorizer.operations.lock().unwrap().as_slice(),
        &[ResourceAccessOperation::WriteArtifact]
    );

    let reserved = manager
        .write_artifact(
            &context(),
            b"data",
            ArtifactSpec {
                name: "bad.bin".to_string(),
                mime: "application/octet-stream".to_string(),
                attributes: Map::from_iter([("digest".to_string(), json!("forged"))]),
                embedding: None,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(reserved.failure, ResourceFailure::ArtifactInvalid);
    let forged = manager
        .write_artifact(
            &context(),
            b"data",
            ArtifactSpec {
                name: "bad.bin".to_string(),
                mime: "application/octet-stream".to_string(),
                attributes: Map::from_iter([(
                    "bucket_ref".to_string(),
                    json!("obj://bucket/x"),
                )]),
                embedding: None,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(forged.failure, ResourceFailure::ArtifactInvalid);
}

#[tokio::test]
async fn derived_inputs_are_filed_under_the_calling_app() {
    let store = Arc::new(FakeStore::default());
    let manager = manager(Arc::default(), store.clone(), ResourceLimits::default());
    let context = context().with_app(Some("agent.example.com".to_string()));
    manager
        .write_input(
            &context,
            b"frame",
            ArtifactSpec {
                name: "video-condition-first.png".to_string(),
                mime: "application/octet-stream".to_string(),
                attributes: Map::new(),
                embedding: None,
            },
        )
        .await
        .unwrap();
    let target = store.targets.lock().unwrap()[0].clone();
    assert_eq!(target.bucket.to_string(), "user/aicc/tenant/inputs");
    assert_eq!(target.reader(), Some("agent.example.com"));
    let id = ObjId::new("cyfile:0123456789abcdef0123456789").unwrap();
    assert_eq!(
        target.key(&id, "a.png"),
        "agent.example.com/0123456789abcdef/a.png"
    );
    let system = ArtifactTarget::new(
        &context
            .clone()
            .with_app(Some("system:control-panel".to_string())),
        AICC_BUCKET_OUTPUTS,
    )
    .unwrap();
    assert_eq!(system.reader(), None);
}

#[tokio::test]
async fn stated_audio_format_of_a_stored_object_reaches_the_codec() {
    for (attributes, expected) in [
        (
            vec![("sample_rate", json!(24000)), ("channels", json!(1))],
            (Some(24000), Some(1)),
        ),
        (vec![], (None, None)),
        (
            vec![("sample_rate", json!(0)), ("channels", json!("2"))],
            (None, None),
        ),
    ] {
        let store = Arc::new(FakeStore::default());
        let mut stored = stored_named(&[0u8; 4], "audio/l16");
        for (name, value) in attributes {
            stored.attributes.insert(name.to_string(), value);
        }
        let source = ResourceRef::NamedObject {
            obj_id: stored.obj_id.clone(),
        };
        store.insert(stored, vec![0; 4]);
        let manager = manager(
            Arc::new(RecordingAuthorizer::default()),
            store,
            ResourceLimits::default(),
        );
        let inspected = manager
            .inspect(&context(), std::slice::from_ref(&source))
            .await
            .unwrap();
        let parts = manager
            .materialize_after_provider_selected(&context(), "provider-call", inspected)
            .await
            .unwrap()
            .remove(0)
            .into_codec_parts()
            .unwrap();
        assert_eq!((parts.audio_sample_rate, parts.audio_channels), expected);
    }
    let store = Arc::new(FakeStore::default());
    let writer = manager(
        Arc::new(RecordingAuthorizer::default()),
        store,
        ResourceLimits::default(),
    );
    let artifact = writer
        .write_artifact(
            &context(),
            &[0u8; 4],
            ArtifactSpec {
                name: "audio-0".to_string(),
                mime: "audio/l16".to_string(),
                attributes: audio_format_attributes(Some(
                    &json!({"sample_rate": 16000, "channels": 2}),
                )),
                embedding: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(artifact.metadata.as_ref().unwrap()["sample_rate"], 16000);
    let inspected = writer
        .inspect(&context(), std::slice::from_ref(&artifact.resource))
        .await
        .unwrap();
    let parts = writer
        .materialize_after_provider_selected(&context(), "provider-call", inspected)
        .await
        .unwrap()
        .remove(0)
        .into_codec_parts()
        .unwrap();
    assert_eq!(
        (parts.audio_sample_rate, parts.audio_channels),
        (Some(16000), Some(2))
    );
    assert_eq!(
        audio_format_attributes(Some(
            &json!({"sample_rate": 24000, "channels": 0, "aicc_provider_artifact_id": "x"})
        )),
        Map::from_iter([("sample_rate".to_string(), json!(24000))])
    );
    assert!(audio_format_attributes(None).is_empty());
}

#[test]
fn debug_never_exposes_content() {
    let source = ResourceRef::base64("text/plain".to_string(), "c3VwZXItc2VjcmV0".to_string());
    let resource = MaterializedResource {
        key: ResourceKey::from_ref(&source),
        metadata: ResourceMetadata {
            kind: ResourceKind::Base64,
            obj_id: None,
            mime: Some("text/plain".to_string()),
            size_bytes: Some(12),
            digest: Some("secret-digest".to_string()),
            file_name: Some("input.txt".to_string()),
            attributes: Map::new(),
        },
        bytes: b"super-secret".to_vec(),
        url: None,
    };
    let debug = format!("{resource:?}");
    assert!(!debug.contains("super-secret"));
    assert!(!debug.contains("secret-digest"));
}

fn zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let cursor = Cursor::new(Vec::new());
    let mut writer = zip::ZipWriter::new(cursor);
    for (name, bytes) in entries {
        writer
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn mark_zip_encrypted(mut bytes: Vec<u8>) -> Vec<u8> {
    let mut offset = 0;
    while offset + 10 <= bytes.len() {
        let flag_offset = if bytes[offset..].starts_with(b"PK\x03\x04") {
            Some(offset + 6)
        } else if bytes[offset..].starts_with(b"PK\x01\x02") {
            Some(offset + 8)
        } else {
            None
        };
        if let Some(flag_offset) = flag_offset {
            let flags = u16::from_le_bytes([bytes[flag_offset], bytes[flag_offset + 1]]) | 1;
            bytes[flag_offset..flag_offset + 2].copy_from_slice(&flags.to_le_bytes());
        }
        offset += 1;
    }
    bytes
}
