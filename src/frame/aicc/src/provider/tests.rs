use super::*;
use crate::catalog::{
    CatalogBuildOptions, CatalogDocuments, ModelDriverCatalog, ProviderRulesCatalog,
};
use crate::model::{LogicalModelDefinition, ModelRegistry, MountMode, RegistryLayers};
use crate::protocol::{
    AdapterDescriptor, AdapterStatus, CodecCall, ExecutionMode, HttpRequest, HttpResponse,
    OperationBinding, OperationCodec, OperationDescriptor, ProtocolError, ProtocolExecution,
    ProtocolResultValue,
};
use std::collections::{BTreeSet, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Notify;

struct FakeCodec {
    descriptor: OperationDescriptor,
}


fn openai_family_clients() -> Vec<ProtocolClientProfile> {
    [
        "openai-chat-completions",
        "openai-embeddings",
        "openai-images",
        "openai-audio",
        "openai-videos",
    ]
    .into_iter()
    .map(|id| ProtocolClientProfile {
        protocol_adapter_id: id.into(),
        credential: None,
        base_url: None,
    })
    .collect()
}

fn resolve_operation(
    adapter: &crate::protocol::AdapterDescriptor,
    overrides: &BTreeMap<String, String>,
    remote_methods: Option<&BTreeSet<String>>,
    api_type: ApiType,
    _api_type_name: &str,
    default_operation: Option<&str>,
) -> ProviderResult<Option<String>> {
    let codecs = crate::provider::builtin_provider_codecs().unwrap();
    crate::protocol::resolve_binding(
        &codecs,
        &crate::protocol::BindingQuery {
            clients: &crate::protocol::ProtocolClientSet::single(
                adapter.protocol_adapter_id.clone(),
            ),
            rule_adapter_id: None,
            overrides,
            remote_methods,
            api_type,
            default_operation,
            model_protocol_family: None,
        },
    )
    .map(|binding| binding.map(|binding| binding.operation_id))
    .map_err(|error| ProviderError::Inventory(error.to_string()))
}

#[test]
fn provider_auth_modes_are_structurally_exclusive() {
    let api_key: ProviderAuthConfig = serde_json::from_value(serde_json::json!({
        "mode": "api_key",
        "credential_ref": "system-config://secrets/aicc/sn-main"
    }))
    .unwrap();
    assert_eq!(api_key.mode(), ProviderAuthMode::ApiKey);
    assert_eq!(
        api_key.credential_reference().unwrap().reference,
        "system-config://secrets/aicc/sn-main"
    );
    assert!(api_key.validate().is_ok());

    let glm_jwt: ProviderAuthConfig = serde_json::from_value(serde_json::json!({
        "mode": "api_key",
        "credential_ref": "system-config://secrets/aicc/glm-main",
        "credential_kind": "glm_jwt"
    }))
    .unwrap();
    assert_eq!(glm_jwt.credential_kind(), Some(CredentialKind::GlmJwt));

    let dynamic: ProviderAuthConfig = serde_json::from_value(serde_json::json!({
        "mode": "dynamic_login",
        "login_profile": "device_jwt",
        "login_endpoint": "https://sn.example/api/user/login_by_device_token"
    }))
    .unwrap();
    assert_eq!(dynamic.mode(), ProviderAuthMode::DynamicLogin);
    assert!(dynamic.credential_reference().is_none());
    let context = dynamic.dynamic_login_context("sn-main", "alice").unwrap();
    assert_eq!(context.cache_key(), "sn-main");
    assert_eq!(context.user_name, "alice");

    assert!(
        serde_json::from_value::<ProviderAuthConfig>(serde_json::json!({
            "mode": "api_key",
            "credential_ref": "secret-ref",
            "login_profile": "device_jwt",
            "login_endpoint": "https://sn.example/login"
        }))
        .is_err()
    );
    assert!(
        serde_json::from_value::<ProviderAuthConfig>(serde_json::json!({
            "mode": "dynamic_login",
            "credential_ref": "secret-ref",
            "login_profile": "device_jwt",
            "login_endpoint": "https://sn.example/login"
        }))
        .is_err()
    );
}

#[test]
fn provider_connection_resolves_workspace_and_default_base_url() {
    let contract = ProviderConnectionContract {
        default_base_url: "https://{workspace}.{region}.maas.example/compatible-mode/v1".into(),
        region: ProviderFieldSchema::optional_with_default("cn-beijing")
            .with_allowed_values(["cn-beijing", "cn-shanghai"]),
        workspace: ProviderFieldSchema::required(),
        account: ProviderFieldSchema::optional(),
        policy_region: None,
        region_base_urls: BTreeMap::new(),
        operation_base_urls: BTreeMap::new(),
    };
    let resolved = contract
        .resolve(ProviderConnectionInput {
            workspace: Some("workspace-1"),
            account: Some("account_1"),
            ..ProviderConnectionInput::default()
        })
        .unwrap();
    assert_eq!(
        resolved.base_url,
        "https://workspace-1.cn-beijing.maas.example/compatible-mode/v1"
    );
    assert_eq!(resolved.region.as_deref(), Some("cn-beijing"));
    assert_eq!(resolved.workspace.as_deref(), Some("workspace-1"));
    assert_eq!(resolved.account.as_deref(), Some("account_1"));

    let overridden = contract
        .resolve(ProviderConnectionInput {
            base_url: Some("https://gateway.example/v1"),
            region: Some("cn-shanghai"),
            workspace: Some("workspace-1"),
            ..ProviderConnectionInput::default()
        })
        .unwrap();
    assert_eq!(overridden.base_url, "https://gateway.example/v1");
    assert_eq!(overridden.region.as_deref(), Some("cn-shanghai"));
}

#[test]
fn provider_connection_rejects_missing_or_unsupported_fields() {
    let contract = ProviderConnectionContract {
        default_base_url: "https://{workspace}.example/v1".into(),
        region: ProviderFieldSchema::unsupported(),
        workspace: ProviderFieldSchema::required(),
        account: ProviderFieldSchema::unsupported(),
        policy_region: None,
        region_base_urls: BTreeMap::new(),
        operation_base_urls: BTreeMap::new(),
    };
    assert!(matches!(
        contract.resolve(ProviderConnectionInput::default()),
        Err(ProviderError::InvalidConfiguration(_))
    ));
    assert!(matches!(
        contract.resolve(ProviderConnectionInput {
            region: Some("global"),
            workspace: Some("workspace-1"),
            ..ProviderConnectionInput::default()
        }),
        Err(ProviderError::InvalidConfiguration(_))
    ));
    assert!(matches!(
        contract.resolve(ProviderConnectionInput {
            workspace: Some("unsafe/workspace"),
            ..ProviderConnectionInput::default()
        }),
        Err(ProviderError::InvalidConfiguration(_))
    ));
}

#[async_trait]
impl OperationCodec for FakeCodec {
    fn descriptor(&self) -> &OperationDescriptor {
        &self.descriptor
    }

    fn api_type(&self) -> ApiType {
        ApiType::Llm
    }

    fn execution_modes(&self) -> BTreeSet<ExecutionMode> {
        BTreeSet::from([ExecutionMode::Immediate])
    }

    fn encode(&self, _call: &CodecCall<'_>) -> ProtocolResultValue<HttpRequest> {
        Err(ProtocolError::invalid_request("not used by provider tests"))
    }

    async fn decode(&self, _response: HttpResponse) -> ProtocolResultValue<ProtocolExecution> {
        Err(ProtocolError::invalid_response(
            "not used by provider tests",
        ))
    }
}

#[derive(Default)]
struct MemoryStore {
    records: Mutex<BTreeMap<String, InventoryLkgsRecord>>,
    commits: AtomicUsize,
}

#[async_trait]
impl ProviderInventoryStore for MemoryStore {
    async fn load(
        &self,
        provider_instance_name: &str,
    ) -> ProviderResult<Option<InventoryLkgsRecord>> {
        Ok(self
            .records
            .lock()
            .await
            .get(provider_instance_name)
            .cloned())
    }

    async fn commit(&self, record: &InventoryLkgsRecord) -> ProviderResult<()> {
        self.commits.fetch_add(1, Ordering::SeqCst);
        self.records
            .lock()
            .await
            .insert(record.provider_instance_name.clone(), record.clone());
        Ok(())
    }
}

struct ScriptedDiscovery {
    results: Mutex<VecDeque<Result<ProviderDiscoverySnapshot, String>>>,
    fallback: ProviderDiscoverySnapshot,
    calls: AtomicUsize,
}

struct CredentialFailingDiscovery;

#[async_trait]
impl ProviderDiscovery for CredentialFailingDiscovery {
    async fn discover(
        &self,
        _context: &DiscoveryContext<'_>,
    ) -> ProviderResult<ProviderDiscoverySnapshot> {
        Err(ProviderError::Credential("invalid provider API key".into()))
    }
}

impl ScriptedDiscovery {
    fn new(
        results: impl IntoIterator<Item = Result<ProviderDiscoverySnapshot, String>>,
        fallback: ProviderDiscoverySnapshot,
    ) -> Self {
        Self {
            results: Mutex::new(results.into_iter().collect()),
            fallback,
            calls: AtomicUsize::new(0),
        }
    }
}

#[async_trait]
impl ProviderDiscovery for ScriptedDiscovery {
    async fn discover(
        &self,
        _context: &DiscoveryContext<'_>,
    ) -> ProviderResult<ProviderDiscoverySnapshot> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        match self.results.lock().await.pop_front() {
            Some(Ok(snapshot)) => Ok(snapshot),
            Some(Err(error)) => Err(ProviderError::Discovery(error)),
            None => Ok(self.fallback.clone()),
        }
    }
}

struct WorkspaceRecordingDiscovery {
    snapshot: ProviderDiscoverySnapshot,
    workspaces: Mutex<Vec<Option<String>>>,
}

#[async_trait]
impl ProviderDiscovery for WorkspaceRecordingDiscovery {
    async fn discover(
        &self,
        context: &DiscoveryContext<'_>,
    ) -> ProviderResult<ProviderDiscoverySnapshot> {
        self.workspaces
            .lock()
            .await
            .push(context.instance.workspace.clone());
        Ok(self.snapshot.clone())
    }
}

struct BlockingDiscovery {
    snapshot: ProviderDiscoverySnapshot,
    calls: AtomicUsize,
    started: Notify,
    release: Notify,
}

#[async_trait]
impl ProviderDiscovery for BlockingDiscovery {
    async fn discover(
        &self,
        _context: &DiscoveryContext<'_>,
    ) -> ProviderResult<ProviderDiscoverySnapshot> {
        if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            return Ok(self.snapshot.clone());
        }
        self.started.notify_one();
        self.release.notified().await;
        Ok(self.snapshot.clone())
    }
}

fn profile() -> ProviderProfile {
    ProviderProfile {
        provider_profile_id: "openai".into(),
        display_name: "OpenAI".into(),
        default_protocol_adapter_id: "openai-responses".into(),
        credential: CredentialDescriptor {
            kind: CredentialKind::Bearer,
            header_name: None,
        },
        credential_variants: vec![CredentialDescriptor {
            kind: CredentialKind::GlmJwt,
            header_name: None,
        }],
        discovery_mode: DiscoveryMode::MachineApi,
        refresh: RefreshPolicy {
            interval: Duration::from_secs(3_600),
            initial_backoff: Duration::from_millis(10),
            max_backoff: Duration::from_millis(40),
        },
        default_inventory: None,
        accepts_any_adapter: false,
        default_protocol_adapter_base_url: None,
        extra_protocol_adapters: Vec::new(),
        state_namespace: None,
        credential_required: true,
    }
}

fn custom_clients(protocol_adapter_id: &str) -> Vec<ProtocolClientProfile> {
    vec![ProtocolClientProfile {
        protocol_adapter_id: protocol_adapter_id.into(),
        credential: None,
        base_url: None,
    }]
}

fn instance(name: &str) -> ProviderInstanceConfig {
    ProviderInstanceConfig {
        provider_instance_name: name.into(),
        provider_profile_id: "openai".into(),
        protocol_adapter_id: "openai-responses".into(),
        protocol_clients: Vec::new(),
        base_url: "https://api.example.test/v1/".into(),
        operation_base_urls: BTreeMap::new(),
        credential: CredentialReference {
            reference: "system-config://secrets/aicc/openai".into(),
        },
        credential_kind: None,
        provider_rules_id: None,
        region: None,
        workspace: None,
        account: None,
        request_timeout: Duration::from_secs(120),
        auto_sync_models: true,
        instance_rules: None,
    }
}

fn discovery(model_id: &str) -> ProviderDiscoverySnapshot {
    ProviderDiscoverySnapshot {
        revision: Some("remote-1".into()),
        discovered_at_ms: 100,
        health: ProviderHealthState::Healthy,
        models: vec![DiscoveredModel {
            match_id: None,
            provider_model_id: model_id.into(),
            api_types: Some(vec![ApiType::Llm, ApiType::EmbeddingText]),
            unsupported_features: BTreeSet::new(),
            identity: None,
            variants: None,
            supported_features: Some(BTreeSet::from([
                buckyos_api::features::TOOL_CALL.into(),
                buckyos_api::features::JSON_SCHEMA.into(),
            ])),
            remote_methods: Some(BTreeSet::from(["responses.create".into()])),
            availability: ModelAvailability::Available,
            deprecated: false,
            pricing: Some(Pricing {
                source_url: None,
                verified_at: None,
                ratio_exception: None,
                cache_write_input_token: None,
                cache_write_1h_input_token: None,
                audio_input_token: None,
                image_input_token: None,
                audio_output_token: None,
                image_output_token: None,
                currency: "USD".into(),
                input_token: Some(0.5),
                output_token: None,
                cache_input_token: None,
                estimated_cost: None,
                unit: None,
                amount: None,
                rules: vec![],
                tiers: None,

                time_windows: Vec::new(),
                addons: Vec::new(),
                video_input_token: None,
                video_output_token: None,
            }),
            video: None,
            max_context_tokens: None,
        }],
    }
}

fn catalog() -> Arc<CatalogSnapshot> {
    catalog_with_revision(7, 8192)
}

fn catalog_with_revision(revision_seq: u64, context_tokens: u64) -> Arc<CatalogSnapshot> {
    let model_driver: ModelDriverCatalog = serde_json::from_value(serde_json::json!({
        "format": "buckyos.aicc.model-driver-catalog",
        "schema_version": 2,
        "schema_revision": 0,
        "model_driver_id": "openai",
        "models": [{
            "id": "gpt-test",
            "api_types": ["llm", "embedding.text"],
            "llm": {"spec":"openai-spec","effort":"native","default_effort":"native","supported_efforts":["native"],"stability":"stable","weight":1.0},
            "capabilities": {
                "tool_call": true,
                "json_schema": true,
                "context_tokens": context_tokens
            }
        }],
        "patterns": [],
        "defaults": {},
        "specs": [{"id":"openai-spec","direct_only":true}]
    }))
    .unwrap();
    let provider_rules: ProviderRulesCatalog = serde_json::from_value(serde_json::json!({
        "format": "buckyos.aicc.provider-rules-catalog",
        "schema_version": 1,
        "schema_revision": 0,
        "provider_profile_id": "openai",
        "model_driver_overrides": {"ark-gpt-test-260101": "openai/gpt-test"},
        "models": [{
            "id": "gpt-test",
            "operations": {"llm": "responses.create"}
        }],
        "patterns": [],
        "variants": []
    }))
    .unwrap();
    Arc::new(
        CatalogSnapshot::build(
            revision_seq,
            CatalogDocuments {
                model_drivers: vec![model_driver],
                provider_rules: vec![provider_rules],
                known_providers: vec![],
                ..Default::default()
            },
            &CatalogBuildOptions::default(),
        )
        .unwrap(),
    )
}

fn catalog_with_model_ids(revision_seq: u64, model_ids: &[&str]) -> Arc<CatalogSnapshot> {
    let models = model_ids
        .iter()
        .map(|id| serde_json::json!({"id": id, "api_types": ["llm"], "llm": {"spec":"vendor-spec","effort":"native","default_effort":"native","supported_efforts":["native"],"stability":"stable","weight":1.0}}))
        .collect::<Vec<_>>();
    let provider_models = model_ids
        .iter()
        .map(|id| {
            serde_json::json!({
                "id": id,
                "operations": {"llm": "responses.create"}
            })
        })
        .collect::<Vec<_>>();
    let model_driver: ModelDriverCatalog = serde_json::from_value(serde_json::json!({
        "format": "buckyos.aicc.model-driver-catalog",
        "schema_version": 2,
        "schema_revision": 0,
        "model_driver_id": "vendor",
        "models": models,
        "patterns": [],
        "defaults": {},
        "specs": [{"id":"vendor-spec","direct_only":true}]
    }))
    .unwrap();
    let provider_rules: ProviderRulesCatalog = serde_json::from_value(serde_json::json!({
        "format": "buckyos.aicc.provider-rules-catalog",
        "schema_version": 1,
        "schema_revision": 1,
        "provider_profile_id": "vendor",
        "static_inventory_models": model_ids,
        "models": provider_models,
        "patterns": [],
        "variants": []
    }))
    .unwrap();
    Arc::new(
        CatalogSnapshot::build(
            revision_seq,
            CatalogDocuments {
                model_drivers: vec![model_driver],
                provider_rules: vec![provider_rules],
                known_providers: vec![],
                ..Default::default()
            },
            &CatalogBuildOptions::default(),
        )
        .unwrap(),
    )
}

#[tokio::test]
async fn catalog_managed_discovery_refreshes_model_ids_from_new_snapshot() {
    let first = catalog_with_model_ids(1, &["vendor-model-a"]);
    let discovery =
        CatalogOnlyDiscovery::catalog_managed(catalog_only_inventory(&first, "vendor").unwrap());
    let second = catalog_with_model_ids(2, &["vendor-model-a", "vendor-model-b"]);

    discovery.refresh_catalog(&second, "vendor").await.unwrap();

    assert_eq!(
        discovery
            .snapshot
            .read()
            .await
            .models
            .iter()
            .map(|model| model.provider_model_id.as_str())
            .collect::<Vec<_>>(),
        vec!["vendor-model-a", "vendor-model-b"]
    );
}

#[tokio::test]
async fn machine_discovery_failure_uses_static_fallback_as_degraded() {
    let primary = Arc::new(ScriptedDiscovery::new(
        [Err("models API unavailable".to_owned())],
        discovery("remote-model"),
    ));
    let fallback = Arc::new(CatalogOnlyDiscovery::new(discovery("configured-model")));
    let combined = FallbackDiscovery::new(primary.clone(), fallback);
    let credential = ResolvedCredential::bearer("secret://provider", "secret").unwrap();
    let snapshot = combined
        .discover(&DiscoveryContext {
            profile: &profile(),
            instance: &instance("primary"),
            credential: &credential,
        })
        .await
        .unwrap();

    assert_eq!(primary.calls.load(Ordering::SeqCst), 1);
    assert_eq!(snapshot.health, ProviderHealthState::Degraded);
    assert_eq!(snapshot.models[0].provider_model_id, "configured-model");
}

fn codecs() -> Arc<CodecRegistry> {
    let descriptor = OperationDescriptor {
        operation_id: "responses.create".into(),
        bindings: vec![OperationBinding {
            api_type: ApiType::Llm,
            capability: ApiType::Llm.capability(),
            supported_features: BTreeSet::from([
                buckyos_api::features::TOOL_CALL.into(),
                buckyos_api::features::JSON_SCHEMA.into(),
            ]),
            execution_modes: BTreeSet::from([ExecutionMode::Immediate]),
            default_max_output_tokens: None,
            default_priority: 0,
        }],
        supports_cancel: false,
        supports_webhook: false,
        max_request_bytes: 1024,
        max_response_bytes: 1024,
    };
    let adapter = AdapterDescriptor {
        protocol_family_id: "openai".into(),
        protocol_adapter_id: "openai-responses".into(),
        interface_generation: "responses-v1".into(),
        base_adapter_id: None,
        status: AdapterStatus::Stable,
        custom_provider_selectable: true,
        default_base_url: crate::protocol::DEFAULT_CLIENT_BASE_URL.to_owned(),
        probe: None,
        credential: crate::protocol::AdapterCredentialContract::bearer(),
        operations: BTreeMap::from([("responses.create".into(), descriptor.clone())]),
    };
    let mut registry = CodecRegistry::default();
    registry
        .register(adapter, vec![Arc::new(FakeCodec { descriptor })])
        .unwrap();
    Arc::new(registry)
}

fn resolver(secret: &str) -> Arc<StaticCredentialResolver> {
    Arc::new(StaticCredentialResolver::new(BTreeMap::from([(
        "system-config://secrets/aicc/openai".into(),
        secret.into(),
    )])))
}

fn manager(
    store: Arc<MemoryStore>,
    discovery: Arc<dyn ProviderDiscovery>,
) -> (Arc<ProviderRuntimeManager>, Arc<dyn ProviderDiscovery>) {
    let manager = Arc::new(
        ProviderRuntimeManager::new(
            [profile()],
            resolver("test-secret"),
            catalog(),
            codecs(),
            store,
        )
        .unwrap(),
    );
    (manager, discovery)
}

fn connection_contract() -> ProviderConnectionContract {
    ProviderConnectionContract {
        default_base_url: "https://{workspace}.example.test/v1/".into(),
        region: ProviderFieldSchema::unsupported(),
        workspace: ProviderFieldSchema::required(),
        account: ProviderFieldSchema::optional(),
        policy_region: None,
        region_base_urls: BTreeMap::new(),
        operation_base_urls: BTreeMap::new(),
    }
}

fn draft(auth: ProviderAuthConfig) -> ProviderDraftConfig {
    ProviderDraftConfig {
        instance_rules: None,
        provider_instance_name: "draft-provider".into(),
        provider_profile_id: "openai".into(),
        protocol_clients: Vec::new(),
        provider_rules_id: None,
        base_url: None,
        operation_base_urls: BTreeMap::new(),
        region: None,
        workspace: Some("workspace-1".into()),
        account: None,
        auth,
        dynamic_login_user_name: None,
    }
}

#[derive(Default)]
struct FakeDynamicCredentialResolver {
    calls: AtomicUsize,
    contexts: Mutex<Vec<DynamicLoginContext>>,
}

#[async_trait]
impl DynamicLoginCredentialResolver for FakeDynamicCredentialResolver {
    async fn resolve_dynamic(
        &self,
        context: &DynamicLoginContext,
    ) -> ProviderResult<ResolvedCredential> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.contexts.lock().await.push(context.clone());
        ResolvedCredential::bearer("dynamic-login", "draft-secret")
            .map_err(|error| ProviderError::Credential(error.to_string()))
    }
}

#[test]
fn web_search_inventory_requires_model_adapter_and_discovery_support() {
    let catalog = crate::settings::MetadataSources {
        builtin: crate::settings::load_builtin_metadata().unwrap(),
        ..Default::default()
    }
    .build_snapshot(
        crate::settings::BUILTIN_CATALOG_REVISION_SEQ,
        &Default::default(),
    )
    .unwrap();
    let codecs = crate::protocol::builtin_codecs_for_test();

    for (provider, adapter, model, supported) in [
        ("openai", "openai-responses", "gpt-5.4", true),
        ("sn", "openai-responses", "gpt-5.4", true),
        ("openrouter", "openrouter-responses", "openai/gpt-5.4", true),
        ("gemini", "gemini-interactions", "gemini-3.6-flash", true),
        ("claude", "claude-messages", "claude-sonnet-5", true),
        ("deepseek", "openai-responses", "deepseek-v4-pro", false),
        ("openai", "openai-chat-completions", "gpt-5.4", false),
    ] {
        for discovery_disables in [false, true] {
            let mut profile = profile();
            profile.provider_profile_id = provider.into();
            profile.default_protocol_adapter_id = adapter.into();
            let mut config = instance("primary");
            config.provider_profile_id = provider.into();
            config.protocol_adapter_id = adapter.into();
            if provider == "deepseek" {
                config.provider_rules_id = Some(provider.into());
            }
            let mut discovered = discovery(model);
            discovered.models[0].supported_features = None;
            discovered.models[0].remote_methods = None;
            if provider == "openrouter" {
                discovered.models[0].remote_methods =
                    Some(BTreeSet::from(["responses.create".to_owned()]));
            } else if provider == "gemini" {
                discovered.models[0].remote_methods =
                    Some(BTreeSet::from(["interactions.create".to_owned()]));
            }
            if discovery_disables {
                discovered.models[0]
                    .unsupported_features
                    .insert("web_search".into());
            }
            let inventory =
                InventoryBuilder::build(&profile, &config, discovered, &catalog, &codecs).unwrap();
            assert_eq!(inventory.models.len(), 1, "{adapter}");
            assert_eq!(
                inventory.models[0]
                    .capabilities
                    .get("web_search")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                supported && !discovery_disables,
                "{adapter}"
            );
        }
    }
}

#[test]
fn inventory_intersects_capabilities_and_uses_dynamic_pricing() {
    let inventory = InventoryBuilder::build(
        &profile(),
        &instance("primary"),
        discovery("gpt-test"),
        &catalog(),
        &codecs(),
    )
    .unwrap();
    assert_eq!(inventory.metadata_applied_seq, 7);
    assert_eq!(inventory.models.len(), 1);
    let model = &inventory.models[0];
    assert_eq!(model.api_types, vec![ApiType::Llm]);
    assert_eq!(model.operation_ids()["llm"], "responses.create");
    assert_eq!(model.capabilities["tool_call"], Value::Bool(true));
    assert_eq!(model.capabilities["json_schema"], Value::Bool(true));
    assert_eq!(model.capabilities["context_tokens"], Value::from(8192));
    assert_eq!(
        model.pricing.as_ref().unwrap().source,
        PricingSource::Discovery
    );
    assert_eq!(model.provider_rules_revision, None);
    assert!(!inventory.provider_model_list_fingerprint.is_empty());
}

#[tokio::test]
async fn draft_validation_negotiates_without_runtime_or_storage_side_effects() {
    let store = Arc::new(MemoryStore::default());
    let discovery = Arc::new(WorkspaceRecordingDiscovery {
        snapshot: discovery("endpoint-alias"),
        workspaces: Mutex::new(Vec::new()),
    });
    let (manager, _) = manager(store.clone(), discovery.clone());
    let mut draft = draft(ProviderAuthConfig::ApiKey {
        credential_ref: "system-config://secrets/aicc/openai".into(),
        credential_kind: None,
    });

    let mut rules = buckyos_api::ProviderInstanceRules::default();
    rules
        .model_driver_overrides
        .insert("endpoint-alias".into(), "openai/gpt-test".into());
    rules
        .server_default_routes
        .insert("endpoint-alias".into(), BTreeSet::from(["llm.chat".into()]));
    draft.instance_rules = Some(rules);
    let negotiated = manager
        .validate_draft(&draft, &connection_contract(), discovery.as_ref(), None)
        .await
        .unwrap();

    assert_eq!(negotiated.protocol_adapter_id, "openai-responses");
    assert_eq!(negotiated.inventory.models.len(), 1);
    assert_eq!(negotiated.inventory.models[0].origin_model_id, "gpt-test");
    assert_eq!(
        negotiated.inventory.models[0].server_default_routes,
        BTreeSet::from(["llm.chat".into()])
    );
    assert_eq!(store.commits.load(Ordering::SeqCst), 0);
    assert!(store.records.lock().await.is_empty());
    assert!(manager.runtimes.lock().await.is_empty());
    assert!(manager.registry().await.list().is_empty());
    tokio::task::yield_now().await;
    assert_eq!(
        discovery.workspaces.lock().await.as_slice(),
        &[Some("workspace-1".into())]
    );
}

#[tokio::test]
async fn runtime_uses_explicit_credential_variant() {
    let discovery = Arc::new(ScriptedDiscovery::new([], discovery("gpt-test")));
    let manager = ProviderRuntimeManager::new(
        [profile()],
        resolver("key-id.secret"),
        catalog(),
        codecs(),
        Arc::new(MemoryStore::default()),
    )
    .unwrap();
    let mut config = instance("glm-jwt");
    config.credential_kind = Some(CredentialKind::GlmJwt);

    let executable = manager.start(config, discovery).await.unwrap();
    assert_eq!(
        executable.resolve_credential().await.unwrap().audit().kind,
        CredentialKind::GlmJwt
    );
    manager.shutdown().await;
}

#[tokio::test]
async fn workspace_survives_inventory_build() {
    let store = Arc::new(MemoryStore::default());
    let initial_discovery = Arc::new(WorkspaceRecordingDiscovery {
        snapshot: discovery("gpt-test"),
        workspaces: Mutex::new(Vec::new()),
    });
    let (manager, _) = manager(store, initial_discovery.clone());
    let mut initial = instance("primary");
    initial.workspace = Some("workspace-initial".into());
    manager
        .start(initial, initial_discovery.clone())
        .await
        .unwrap();
    assert_eq!(
        manager
            .registry()
            .await
            .get("primary")
            .unwrap()
            .config
            .workspace
            .as_deref(),
        Some("workspace-initial")
    );

    manager.build_inventory_candidate("primary").await.unwrap();

    assert_eq!(
        initial_discovery.workspaces.lock().await.as_slice(),
        &[
            Some("workspace-initial".into()),
            Some("workspace-initial".into())
        ]
    );
    manager.shutdown().await;
}

#[tokio::test]
async fn quota_view_ignores_untrusted_discovery_and_reports_provider_quota_unsupported() {
    let store = Arc::new(MemoryStore::default());
    let mut untrusted_discovery = discovery("gpt-test");
    untrusted_discovery.models[0]
        .supported_features
        .get_or_insert_default()
        .insert("remaining_request_units=999999".into());
    let untrusted_discovery_source = Arc::new(ScriptedDiscovery::new([], untrusted_discovery));
    let (unsupported_manager, unsupported_discovery) = manager(store, untrusted_discovery_source);
    unsupported_manager
        .start(instance("primary"), unsupported_discovery)
        .await
        .unwrap();
    let unsupported = unsupported_manager
        .registry()
        .await
        .get("primary")
        .unwrap()
        .quota_observation()
        .await;
    assert_eq!(
        unsupported.state,
        ProviderQuotaObservationState::Unsupported
    );
    assert_eq!(unsupported.remaining_request_units, None);
    assert_eq!(unsupported.remaining_cost, None);
    assert_eq!(unsupported.source, "unsupported");
    unsupported_manager.shutdown().await;
}

#[tokio::test]
async fn draft_validation_resolves_dynamic_login_without_exposing_token() {
    let store = Arc::new(MemoryStore::default());
    let discovery = Arc::new(ScriptedDiscovery::new([], discovery("gpt-test")));
    let (manager, _) = manager(store.clone(), discovery.clone());
    let resolver = FakeDynamicCredentialResolver::default();
    let mut draft = draft(ProviderAuthConfig::DynamicLogin {
        login_profile: "device_jwt".into(),
        login_endpoint: "https://sn.example.test/login".into(),
    });
    draft.dynamic_login_user_name = Some("alice".into());

    let negotiated = manager
        .validate_draft(
            &draft,
            &connection_contract(),
            discovery.as_ref(),
            Some(&resolver),
        )
        .await
        .unwrap();

    assert_eq!(resolver.calls.load(Ordering::SeqCst), 1);
    assert_eq!(resolver.contexts.lock().await[0].user_name, "alice");
    assert!(!format!("{negotiated:?}").contains("draft-secret"));
    assert!(!serde_json::to_string(negotiated.inventory.as_ref())
        .unwrap()
        .contains("draft-secret"));
    assert_eq!(store.commits.load(Ordering::SeqCst), 0);
    assert!(manager.runtimes.lock().await.is_empty());
}

struct HeaderRecordingDiscovery {
    snapshot: ProviderDiscoverySnapshot,
    headers: Mutex<Vec<reqwest::header::HeaderMap>>,
}

#[async_trait]
impl ProviderDiscovery for HeaderRecordingDiscovery {
    async fn discover(
        &self,
        context: &DiscoveryContext<'_>,
    ) -> ProviderResult<ProviderDiscoverySnapshot> {
        let mut headers = reqwest::header::HeaderMap::new();
        context.credential.apply(&mut headers).unwrap();
        self.headers.lock().await.push(headers);
        Ok(self.snapshot.clone())
    }
}

#[tokio::test]
async fn an_instance_without_a_credential_needs_a_provider_that_allows_it() {
    let anonymous = || ProviderAuthConfig::ApiKey {
        credential_ref: CredentialReference::anonymous("draft-provider").reference,
        credential_kind: None,
    };
    let discovery_impl = HeaderRecordingDiscovery {
        snapshot: discovery("gpt-test"),
        headers: Mutex::new(Vec::new()),
    };
    let (manager, _) = manager(
        Arc::new(MemoryStore::default()),
        Arc::new(ScriptedDiscovery::new([], discovery("gpt-test"))),
    );
    let error = manager
        .validate_draft(&draft(anonymous()), &connection_contract(), &discovery_impl, None)
        .await
        .unwrap_err();
    assert_eq!(error.stage, ProviderDraftValidationStage::Authentication);
    assert!(error.message.contains("requires a credential"));
    assert!(discovery_impl.headers.lock().await.is_empty());

    let mut optional = profile();
    optional.credential_required = false;
    let manager = ProviderRuntimeManager::new(
        [optional],
        resolver("test-secret"),
        catalog(),
        codecs(),
        Arc::new(MemoryStore::default()),
    )
    .unwrap();
    manager
        .validate_draft(&draft(anonymous()), &connection_contract(), &discovery_impl, None)
        .await
        .unwrap();
    let headers = discovery_impl.headers.lock().await;
    assert_eq!(headers.len(), 1);
    assert!(headers[0].is_empty());
}

#[tokio::test]
async fn draft_validation_classifies_connection_auth_discovery_and_adapter_failures() {
    let store = Arc::new(MemoryStore::default());
    let discovery_impl = Arc::new(ScriptedDiscovery::new([], discovery("gpt-test")));
    let (manager, _) = manager(store.clone(), discovery_impl.clone());

    let mut invalid_connection = draft(ProviderAuthConfig::ApiKey {
        credential_ref: "system-config://secrets/aicc/openai".into(),
        credential_kind: None,
    });
    invalid_connection.workspace = None;
    let error = manager
        .validate_draft(
            &invalid_connection,
            &connection_contract(),
            discovery_impl.as_ref(),
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(error.stage, ProviderDraftValidationStage::Connection);
    assert!(error.message.contains("workspace"));

    let invalid_auth = draft(ProviderAuthConfig::ApiKey {
        credential_ref: "missing-secret".into(),
        credential_kind: None,
    });
    let error = manager
        .validate_draft(
            &invalid_auth,
            &connection_contract(),
            discovery_impl.as_ref(),
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(error.stage, ProviderDraftValidationStage::Authentication);
    assert_eq!(error.kind, ProviderRefreshFailure::Credential);
    assert!(error
        .message
        .contains("credential reference was not resolved"));

    let mut invalid_adapter = draft(ProviderAuthConfig::ApiKey {
        credential_ref: "system-config://secrets/aicc/openai".into(),
        credential_kind: None,
    });
    invalid_adapter.protocol_clients = vec![ProtocolClientProfile {
        protocol_adapter_id: "openai-chat-completions".into(),
        credential: None,
        base_url: None,
    }];
    let error = manager
        .validate_draft(
            &invalid_adapter,
            &connection_contract(),
            discovery_impl.as_ref(),
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(error.stage, ProviderDraftValidationStage::Protocol);
    assert!(error.message.contains("takes its protocol clients from its catalog"));

    let failed_discovery = ScriptedDiscovery::new(
        [Err(
            "invalid discovery response; Authorization: Bearer draft-secret sk-provider-secret-1234"
                .into(),
        )],
        discovery("gpt-test"),
    );
    let valid = draft(ProviderAuthConfig::ApiKey {
        credential_ref: "system-config://secrets/aicc/openai".into(),
        credential_kind: None,
    });
    let error = manager
        .validate_draft(&valid, &connection_contract(), &failed_discovery, None)
        .await
        .unwrap_err();
    assert_eq!(error.stage, ProviderDraftValidationStage::Discovery);
    assert_eq!(error.kind, ProviderRefreshFailure::Discovery);
    assert!(error.message.contains("invalid discovery response"));
    assert!(error.message.contains("Bearer [REDACTED]"));
    assert!(!format!("{error:?}").contains("draft-secret"));
    assert!(!format!("{error:?}").contains("sk-provider-secret-1234"));

    let error = manager
        .validate_draft(
            &valid,
            &connection_contract(),
            &CredentialFailingDiscovery,
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(error.stage, ProviderDraftValidationStage::Authentication);
    assert_eq!(error.kind, ProviderRefreshFailure::Credential);

    assert_eq!(discovery_impl.calls.load(Ordering::SeqCst), 0);
    assert_eq!(store.commits.load(Ordering::SeqCst), 0);
    assert!(manager.runtimes.lock().await.is_empty());
    assert!(manager.registry().await.list().is_empty());
}

#[test]
fn openai_inventory_satisfies_canonical_tool_and_schema_requirements() {
    let original = catalog();
    let mut document = original.model_driver("openai").unwrap().clone();
    document.specs[0].direct_only = false;
    let catalog = Arc::new(
        CatalogSnapshot::build(
            original.target_revision_seq(),
            CatalogDocuments {
                model_drivers: vec![document],
                provider_rules: vec![original.provider_rules("openai").unwrap().clone()],
                known_providers: vec![],
                ..Default::default()
            },
            &CatalogBuildOptions::default(),
        )
        .unwrap(),
    );
    let inventory = InventoryBuilder::build(
        &profile(),
        &instance("primary"),
        discovery("gpt-test"),
        &catalog,
        &codecs(),
    )
    .unwrap()
    .as_model_inventory();
    let registry = ModelRegistry::build(
        &catalog,
        &[inventory],
        vec![LogicalModelDefinition {
            path: "llm.contract".into(),
            api_type: ApiType::Llm,
            min_line: buckyos_api::ModelRequirement {
                tool_call: true,
                json_schema: true,
                ..buckyos_api::ModelRequirement::default()
            },
            disable_line: buckyos_api::ModelDisable::default(),
            default_options: BTreeMap::new(),
            mount_mode: MountMode::Manual,
            scheduler_profile: buckyos_api::AiccSchedulerProfile::Balanced,
            route_policy: buckyos_api::AiccPolicyConfig::default(),
            user_visible_tier: None,
            usecase: false,
            fallback_llm: false,
            essential: false,
        }],
        RegistryLayers { factory: Some(&serde_json::from_value(serde_json::json!({
            "logical_tree":{"llm.contract":{"items":[{"name":"model","target":"llm.openai-spec","weight":1.0}]}}
        })).unwrap()), ..RegistryLayers::default() },
    )
    .unwrap();

    let candidates = registry
        .resolve_candidates("llm.contract", ApiType::Llm)
        .unwrap();
    assert_eq!(candidates.candidates.len(), 1);
    assert!(candidates.admissions.iter().all(|record| record.admitted));
}

#[test]
fn inventory_without_remote_revision_uses_model_fingerprint() {
    let catalog = catalog();
    let mut discovered = discovery("gpt-test");
    discovered.revision = None;
    let snapshot = InventoryBuilder::build(
        &profile(),
        &instance("primary"),
        discovered,
        &catalog,
        &codecs(),
    )
    .unwrap();
    let inventory = snapshot.as_model_inventory();
    assert_eq!(
        inventory.inventory_revision,
        snapshot.provider_model_list_fingerprint
    );
    ModelRegistry::build(
        &catalog,
        &[inventory],
        Vec::new(),
        RegistryLayers::default(),
    )
    .unwrap();
}

#[test]
fn llama_cpp_respects_an_explicit_window_even_without_a_discovered_limit() {
    let base = catalog();
    let mut rules = base.provider_rules("openai").unwrap().clone();
    rules.provider_profile_id = LLAMA_CPP_PROFILE_ID.into();
    rules.models[0]
        .capability_limits
        .insert("max_context_tokens".into(), 8192);
    let catalog = CatalogSnapshot::build(
        1,
        CatalogDocuments {
            model_drivers: vec![base.model_driver("openai").unwrap().clone()],
            provider_rules: vec![rules],
            ..Default::default()
        },
        &CatalogBuildOptions::default(),
    )
    .unwrap();
    let mut provider = profile();
    provider.provider_profile_id = LLAMA_CPP_PROFILE_ID.into();
    let mut config = instance("local");
    config.provider_profile_id = LLAMA_CPP_PROFILE_ID.into();
    config.provider_rules_id = Some(LLAMA_CPP_PROFILE_ID.into());
    for (window, limit) in [(None, 8192), (Some(4096), 4096), (Some(16384), 8192)] {
        let mut discovered = discovery("gpt-test");
        discovered.models[0].max_context_tokens = window;
        let inventory =
            InventoryBuilder::build(&provider, &config, discovered, &catalog, &codecs()).unwrap();
        assert_eq!(inventory.models[0].capabilities["max_context_tokens"], limit);
    }
}

#[test]
fn llama_cpp_inventory_revision_tracks_context_windows_independently_of_etag_and_order() {
    let catalog = catalog_with_model_ids(1, &["vendor-model-a", "vendor-model-b"]);
    let codecs = codecs();
    let build = |id: &str, discovered: &ProviderDiscoverySnapshot| {
        let mut provider = profile();
        provider.provider_profile_id = id.into();
        let mut config = instance("local");
        config.provider_profile_id = id.into();
        config.provider_rules_id = Some("vendor".into());
        InventoryBuilder::build(&provider, &config, discovered.clone(), &catalog, &codecs).unwrap()
    };
    for etag in [None, Some("fixed".to_owned())] {
        let mut discovered = catalog_only_inventory(&catalog, "vendor").unwrap();
        discovered.revision = etag;
        discovered.models[0].max_context_tokens = Some(32_768);
        let first = build(LLAMA_CPP_PROFILE_ID, &discovered);
        let other = build("openai", &discovered);
        let mut reversed = discovered.clone();
        reversed.models.reverse();
        assert_eq!(
            first.inventory_revision,
            build(LLAMA_CPP_PROFILE_ID, &reversed).inventory_revision
        );
        discovered.models[0].max_context_tokens = Some(16_384);
        let second = build(LLAMA_CPP_PROFILE_ID, &discovered);
        assert_eq!(
            first.provider_model_list_fingerprint,
            second.provider_model_list_fingerprint
        );
        assert_ne!(
            first.as_model_inventory().inventory_revision,
            second.as_model_inventory().inventory_revision
        );
        assert_eq!(
            other.as_model_inventory().inventory_revision,
            build("openai", &discovered)
                .as_model_inventory()
                .inventory_revision
        );
    }
}

#[tokio::test]
async fn resolved_credential_never_enters_inventory_or_debug_output() {
    let secret = "super-secret-value";
    let store = Arc::new(MemoryStore::default());
    let discovery = Arc::new(ScriptedDiscovery::new([], discovery("gpt-test")));
    let (manager, discovery) = manager(store, discovery);
    let executable = manager.start(instance("primary"), discovery).await.unwrap();
    let credential = executable.resolve_credential().await.unwrap();
    assert!(!format!("{credential:?}").contains(secret));
    let json = serde_json::to_string(executable.current_inventory().await.as_ref()).unwrap();
    assert!(!json.contains(secret));
    assert!(!json.contains("credential"));
    manager.shutdown().await;
}

#[tokio::test]
async fn discovery_failure_falls_back_to_valid_lkgs() {
    let store = Arc::new(MemoryStore::default());
    let good = Arc::new(ScriptedDiscovery::new([], discovery("gpt-test")));
    let (first_manager, good) = manager(store.clone(), good);
    first_manager
        .start(instance("primary"), good)
        .await
        .unwrap();
    first_manager.shutdown().await;

    let failed = Arc::new(ScriptedDiscovery::new(
        [Err("offline".into())],
        discovery("gpt-test"),
    ));
    let (second_manager, failed) = manager(store, failed);
    let executable = second_manager
        .start(instance("primary"), failed)
        .await
        .unwrap();
    assert_eq!(executable.current_inventory().await.models.len(), 1);
    assert_eq!(
        executable.health().await.state,
        ProviderHealthState::Degraded
    );
    second_manager.shutdown().await;
}

#[tokio::test]
async fn unchanged_probe_updates_health_without_rewriting_inventory() {
    let store = Arc::new(MemoryStore::default());
    let discovery = Arc::new(ScriptedDiscovery::new([], discovery("gpt-test")));
    let (manager, discovery) = manager(store.clone(), discovery);
    manager.start(instance("primary"), discovery).await.unwrap();
    assert_eq!(store.commits.load(Ordering::SeqCst), 1);
    let runtime = manager
        .runtimes
        .lock()
        .await
        .get("primary")
        .cloned()
        .unwrap();
    runtime
        .refresh_once(false, ProviderRefreshTrigger::Manual, true)
        .await
        .unwrap();
    assert_eq!(store.commits.load(Ordering::SeqCst), 1);
    assert_eq!(
        runtime.health.read().await.state,
        ProviderHealthState::Healthy
    );
    manager.shutdown().await;
}

#[tokio::test]
async fn reconciliation_uses_latest_catalog_and_atomically_publishes_registry() {
    let store = Arc::new(MemoryStore::default());
    let discovery = Arc::new(ScriptedDiscovery::new([], discovery("gpt-test")));
    let (manager, discovery) = manager(store, discovery);
    manager.start(instance("primary"), discovery).await.unwrap();
    let old_registry = manager.registry().await;
    assert_eq!(
        old_registry
            .get("primary")
            .unwrap()
            .current_inventory()
            .await
            .metadata_applied_seq,
        7
    );
    let mut events = manager.subscribe_refresh_events();

    let report = manager
        .reconcile_inventory(catalog_with_revision(8, 16_384), None)
        .await;

    assert_eq!(manager.current_catalog().await.target_revision_seq(), 8);
    assert_eq!(report.len(), 1);
    assert!(matches!(
        report[0].outcome,
        ProviderRefreshOutcome::Committed {
            metadata_applied_seq: 8,
            ..
        }
    ));
    let event = events.recv().await.unwrap();
    assert_eq!(event.trigger, ProviderRefreshTrigger::Reconciliation);
    assert!(matches!(
        event.outcome,
        ProviderRefreshOutcome::Committed {
            metadata_applied_seq: 8,
            ..
        }
    ));
    let new_registry = manager.registry().await;
    assert_eq!(
        new_registry
            .get("primary")
            .unwrap()
            .current_inventory()
            .await
            .models[0]
            .capabilities["context_tokens"],
        Value::from(16_384)
    );
    assert_eq!(
        old_registry
            .get("primary")
            .unwrap()
            .current_inventory()
            .await
            .metadata_applied_seq,
        7
    );
    manager.shutdown().await;
}

#[tokio::test]
async fn candidate_commit_rejects_catalog_or_build_order_staleness() {
    let store = Arc::new(MemoryStore::default());
    let discovery = Arc::new(ScriptedDiscovery::new([], discovery("gpt-test")));
    let (manager, discovery) = manager(store, discovery);
    manager.start(instance("primary"), discovery).await.unwrap();

    let stale_catalog = manager.build_inventory_candidate("primary").await.unwrap();
    manager
        .reconcile_inventory(catalog_with_revision(8, 16_384), None)
        .await;
    assert!(matches!(
        manager
            .commit_inventory_candidate(stale_catalog, ProviderRefreshTrigger::Reconciliation)
            .await,
        Err(ProviderError::StaleCandidate)
    ));

    let stale_order = manager.build_inventory_candidate("primary").await.unwrap();
    let newest = manager.build_inventory_candidate("primary").await.unwrap();
    assert!(matches!(
        manager
            .commit_inventory_candidate(stale_order, ProviderRefreshTrigger::Manual)
            .await,
        Err(ProviderError::StaleCandidate)
    ));
    assert_eq!(
        manager
            .commit_inventory_candidate(newest, ProviderRefreshTrigger::Manual)
            .await
            .unwrap()
            .metadata_applied_seq,
        8
    );
    manager.shutdown().await;
}

#[tokio::test]
async fn scheduled_refresh_publishes_success_and_error_without_credentials() {
    let store = Arc::new(MemoryStore::default());
    let secret = "event-must-not-contain-this-secret";
    let scripted = Arc::new(ScriptedDiscovery::new(
        [
            Ok(discovery("gpt-test")),
            Err("scheduled endpoint unavailable".into()),
        ],
        discovery("gpt-test"),
    ));
    let manager = Arc::new(
        ProviderRuntimeManager::new([profile()], resolver(secret), catalog(), codecs(), store)
            .unwrap(),
    );
    manager.start(instance("primary"), scripted).await.unwrap();
    let mut events = manager.subscribe_refresh_events();
    let runtime = manager.runtime("primary").await.unwrap();

    assert!(matches!(
        runtime
            .refresh_once(false, ProviderRefreshTrigger::Scheduled, true)
            .await,
        Err(ProviderError::Discovery(_))
    ));
    let event = events.recv().await.unwrap();
    assert_eq!(event.trigger, ProviderRefreshTrigger::Scheduled);
    assert!(matches!(
        event.outcome,
        ProviderRefreshOutcome::Failed { .. }
    ));
    assert!(!format!("{event:?}").contains(secret));
    manager.shutdown().await;
}

#[tokio::test]
async fn failed_refresh_preserves_lkgs_and_reports_degraded_health() {
    let store = Arc::new(MemoryStore::default());
    let scripted = Arc::new(ScriptedDiscovery::new(
        [Ok(discovery("gpt-test")), Err("temporary failure".into())],
        discovery("gpt-test"),
    ));
    let (manager, discovery) = manager(store.clone(), scripted);
    let executable = manager.start(instance("primary"), discovery).await.unwrap();
    let original = executable.current_inventory().await;
    assert!(matches!(
        manager.refresh("primary").await,
        Err(ProviderError::Discovery(_))
    ));
    assert_eq!(store.commits.load(Ordering::SeqCst), 1);
    assert_eq!(
        executable
            .current_inventory()
            .await
            .provider_model_list_fingerprint,
        original.provider_model_list_fingerprint
    );
    let health = executable.health().await;
    assert_eq!(health.state, ProviderHealthState::Degraded);
    assert_eq!(health.consecutive_failures, 1);
    assert!(health.last_error.unwrap().contains("temporary failure"));
    manager.shutdown().await;
}

#[tokio::test]
async fn registry_publication_is_copy_on_write() {
    let store = Arc::new(MemoryStore::default());
    let discovery = Arc::new(ScriptedDiscovery::new([], discovery("gpt-test")));
    let (manager, discovery) = manager(store, discovery);
    let before = manager.registry().await;
    manager.start(instance("primary"), discovery).await.unwrap();
    let after = manager.registry().await;
    assert!(before.get("primary").is_none());
    assert!(after.get("primary").is_some());
    assert_eq!(after.list().len(), 1);

    manager.shutdown().await;
    assert!(manager.registry().await.get("primary").is_none());
    assert!(after.get("primary").is_some());
}

#[tokio::test]
async fn disabled_auto_sync_keeps_initial_discovery_without_periodic_task() {
    let store = Arc::new(MemoryStore::default());
    let scripted = Arc::new(ScriptedDiscovery::new([], discovery("gpt-test")));
    let (manager, discovery) = manager(store, scripted.clone());
    let mut config = instance("manual-refresh");
    config.auto_sync_models = false;

    manager.start(config, discovery).await.unwrap();

    assert_eq!(scripted.calls.load(Ordering::SeqCst), 1);
    let runtime = manager
        .runtimes
        .lock()
        .await
        .get("manual-refresh")
        .cloned()
        .unwrap();
    assert!(runtime.task.lock().await.is_none());
    manager.shutdown().await;
}

#[tokio::test]
async fn a_provider_that_is_not_answering_yet_is_kept_and_retried_on_backoff() {
    let store = Arc::new(MemoryStore::default());
    let scripted = Arc::new(ScriptedDiscovery::new(
        [
            Err("HTTP connect failed: Connection refused".into()),
            Err("HTTP connect failed: Connection refused".into()),
        ],
        discovery("gpt-test"),
    ));
    let (manager, discovery) = manager(store, scripted.clone());
    let executable = manager.start(instance("late"), discovery).await.unwrap();
    assert!(executable.current_inventory().await.models.is_empty());
    assert_eq!(
        executable.current_inventory().await.health,
        ProviderHealthState::Unavailable
    );
    assert_eq!(executable.health().await.consecutive_failures, 1);
    assert!(manager.registry().await.get("late").is_some());

    // The profile refreshes hourly; the retries follow its 10 ms backoff.
    let published = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let published = manager.registry().await.get("late").unwrap();
            if !published.current_inventory().await.models.is_empty() {
                break published;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(scripted.calls.load(Ordering::SeqCst), 3);
    assert_eq!(
        published.current_inventory().await.health,
        ProviderHealthState::Healthy
    );
    assert_eq!(published.health().await.consecutive_failures, 0);
    manager.shutdown().await;
}

#[tokio::test]
async fn a_provider_without_inventory_or_periodic_refresh_fails_to_start() {
    let store = Arc::new(MemoryStore::default());
    let scripted = Arc::new(ScriptedDiscovery::new(
        [Err("offline".into())],
        discovery("gpt-test"),
    ));
    let (manager, discovery) = manager(store, scripted);
    let mut config = instance("manual");
    config.auto_sync_models = false;
    assert!(matches!(
        manager.start(config, discovery).await,
        Err(ProviderError::Discovery(_))
    ));
    assert!(manager.registry().await.get("manual").is_none());
}

#[test]
fn instance_rules_exclude_models_before_inventory_publication() {
    let mut config = instance("filtered");
    config.instance_rules = Some(buckyos_api::ProviderInstanceRules {
        catalog: None,
        server_default_routes: BTreeMap::new(),
        auto_server_defaults: None,
        policy_region: None,
        exclude_models: BTreeSet::from(["gpt-test".to_string()]),
        model_driver_overrides: BTreeMap::new(),
        enabled_inventory_models: None,
        settlement_currency: None,
    });
    let inventory = InventoryBuilder::build(
        &profile(),
        &config,
        discovery("gpt-test"),
        &catalog(),
        &codecs(),
    )
    .unwrap();
    assert!(inventory.models.is_empty());
}

#[test]
fn instance_driver_override_maps_endpoint_ids_without_global_provider_rules() {
    let mut config = instance("doubao-endpoint");
    config.instance_rules = Some(buckyos_api::ProviderInstanceRules {
        catalog: None,
        server_default_routes: BTreeMap::new(),
        auto_server_defaults: None,
        policy_region: None,
        exclude_models: BTreeSet::new(),
        model_driver_overrides: BTreeMap::from([(
            "ep-user-specific".into(),
            "openai/gpt-test".into(),
        )]),
        enabled_inventory_models: None,
        settlement_currency: None,
    });
    let inventory = InventoryBuilder::build(
        &profile(),
        &config,
        discovery("ep-user-specific"),
        &catalog(),
        &codecs(),
    )
    .unwrap();
    assert_eq!(inventory.models.len(), 1);
    assert_eq!(inventory.models[0].provider_model_id, "ep-user-specific");
    assert_eq!(inventory.models[0].origin_model_id, "gpt-test");
}

#[test]
fn provider_rules_map_channel_model_ids_before_generic_catalog_matching() {
    let inventory = InventoryBuilder::build(
        &profile(),
        &instance("ark"),
        discovery("ark-gpt-test-260101"),
        &catalog(),
        &codecs(),
    )
    .unwrap();
    assert_eq!(inventory.models.len(), 1);
    assert_eq!(inventory.models[0].provider_model_id, "ark-gpt-test-260101");
    assert_eq!(inventory.models[0].model_driver_id, "openai");
    assert_eq!(inventory.models[0].origin_model_id, "gpt-test");
}

#[test]
fn doubao_endpoint_ids_without_an_instance_origin_override_are_unmatched() {
    let mut doubao = profile();
    doubao.provider_profile_id = "doubao".into();
    let mut config = instance("doubao-endpoint");
    config.provider_profile_id = "doubao".into();
    let inventory = InventoryBuilder::build(
        &doubao,
        &config,
        discovery("ep-user-specific"),
        &catalog(),
        &codecs(),
    )
    .unwrap();
    assert!(inventory.models.is_empty());
    assert_eq!(inventory.unmatched_models.len(), 1);
    assert_eq!(
        inventory.unmatched_models[0].provider_model_id,
        "ep-user-specific"
    );
}

#[tokio::test]
async fn invalid_lkgs_is_not_used_as_fallback() {
    let store = Arc::new(MemoryStore::default());
    let snapshot = InventoryBuilder::build(
        &profile(),
        &instance("primary"),
        discovery("gpt-test"),
        &catalog(),
        &codecs(),
    )
    .unwrap();
    let mut record = InventoryLkgsRecord::new(
        "primary",
        "openai",
        "openai-responses",
        &snapshot.provider_model_list_fingerprint,
        snapshot.metadata_applied_seq,
        snapshot.inventory_revision.clone(),
        snapshot.discovered_at_ms,
        serde_json::to_value(&snapshot).unwrap(),
        100,
    )
    .unwrap();
    record.provider_model_list_fingerprint = "tampered".into();
    store.records.lock().await.insert("primary".into(), record);
    let failed = Arc::new(ScriptedDiscovery::new(
        [Err("offline".into())],
        discovery("gpt-test"),
    ));
    let (manager, failed) = manager(store, failed);
    assert!(matches!(
        manager.start(instance("primary"), failed).await,
        Err(ProviderError::Discovery(_))
    ));
}

#[test]
fn invalid_discovery_facts_are_rejected() {
    let mut duplicate = discovery("gpt-test");
    duplicate.models.push(duplicate.models[0].clone());
    assert!(matches!(
        InventoryBuilder::build(
            &profile(),
            &instance("primary"),
            duplicate,
            &catalog(),
            &codecs(),
        ),
        Err(ProviderError::DiscoveryResponse(_))
    ));

    let mut invalid_price = discovery("gpt-test");
    invalid_price.models[0]
        .pricing
        .as_mut()
        .unwrap()
        .input_token = Some(-1.0);
    assert!(matches!(
        InventoryBuilder::build(
            &profile(),
            &instance("primary"),
            invalid_price,
            &catalog(),
            &codecs(),
        ),
        Err(ProviderError::DiscoveryResponse(_))
    ));
}

#[tokio::test]
async fn invalid_instance_is_rejected_before_discovery() {
    let store = Arc::new(MemoryStore::default());
    let scripted = Arc::new(ScriptedDiscovery::new([], discovery("gpt-test")));
    let (manager, discovery) = manager(store, scripted.clone());
    let mut invalid = instance("primary");
    invalid.base_url = "file:///tmp/provider".into();
    assert!(matches!(
        manager.start(invalid, discovery).await,
        Err(ProviderError::InvalidConfiguration(_))
    ));
    assert_eq!(scripted.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn shutdown_is_idempotent_and_rejects_late_refresh_commit() {
    let store = Arc::new(MemoryStore::default());
    let discovery = Arc::new(BlockingDiscovery {
        snapshot: discovery("gpt-test"),
        calls: AtomicUsize::new(0),
        started: Notify::new(),
        release: Notify::new(),
    });
    let (manager, discovery_trait) = manager(store.clone(), discovery.clone());
    manager
        .start(instance("primary"), discovery_trait)
        .await
        .unwrap();
    assert_eq!(store.commits.load(Ordering::SeqCst), 1);

    let refresh_manager = manager.clone();
    let refresh = tokio::spawn(async move { refresh_manager.refresh("primary").await });
    discovery.started.notified().await;
    manager.shutdown().await;
    discovery.release.notify_waiters();
    assert!(matches!(
        refresh.await.unwrap(),
        Err(ProviderError::Stopped)
    ));
    assert_eq!(store.commits.load(Ordering::SeqCst), 1);

    manager.shutdown().await;
}

#[tokio::test]
async fn concurrent_refreshes_are_serialized_per_instance() {
    let store = Arc::new(MemoryStore::default());
    let discovery = Arc::new(BlockingDiscovery {
        snapshot: discovery("gpt-test"),
        calls: AtomicUsize::new(0),
        started: Notify::new(),
        release: Notify::new(),
    });
    let (manager, discovery_trait) = manager(store, discovery.clone());
    manager
        .start(instance("primary"), discovery_trait)
        .await
        .unwrap();

    let first_manager = manager.clone();
    let first = tokio::spawn(async move { first_manager.refresh("primary").await });
    discovery.started.notified().await;
    let second_manager = manager.clone();
    let second = tokio::spawn(async move { second_manager.refresh("primary").await });
    tokio::task::yield_now().await;
    assert_eq!(discovery.calls.load(Ordering::SeqCst), 2);

    discovery.release.notify_one();
    discovery.started.notified().await;
    assert!(first.await.unwrap().is_ok());
    assert_eq!(discovery.calls.load(Ordering::SeqCst), 3);
    discovery.release.notify_one();
    assert!(second.await.unwrap().is_ok());
    manager.shutdown().await;
}

#[test]
fn backoff_is_bounded_and_fingerprint_is_order_independent() {
    let policy = RefreshPolicy {
        interval: Duration::from_secs(1),
        initial_backoff: Duration::from_millis(10),
        max_backoff: Duration::from_millis(40),
    };
    assert_eq!(exponential_backoff(&policy, 1), Duration::from_millis(10));
    assert_eq!(exponential_backoff(&policy, 2), Duration::from_millis(20));
    assert_eq!(exponential_backoff(&policy, 9), Duration::from_millis(40));
    let mut discovered = discovery("gpt-test");
    let first = vec![
        discovered.models.remove(0),
        DiscoveredModel {
            match_id: None,
            provider_model_id: "gpt-other".into(),
            api_types: None,
            supported_features: None,
            unsupported_features: BTreeSet::new(),
            identity: None,
            variants: None,
            remote_methods: None,
            availability: ModelAvailability::Unknown,
            deprecated: false,
            pricing: None,
            video: None,
            max_context_tokens: None,
        },
    ];
    let mut second = first.clone();
    second.reverse();
    assert_eq!(
        model_list_fingerprint(&first),
        model_list_fingerprint(&second)
    );
}

/// A custom Gemini channel declares `provider_rules_id: None`, so the inventory
/// has no `operations` override to pick between the adapter's overlapping
/// bindings. The descriptor priority decides instead of failing the whole
/// inventory with `multiple default operations`.
#[test]
fn custom_channel_defaults_each_api_type_to_its_preferred_operation() {
    let (adapter, _) = crate::protocol::gemini_interactions_adapter();
    for (api_type, name, expected) in [
        (ApiType::Llm, "llm", "interactions.background"),
        (ApiType::VisionOcr, "vision.ocr", "interactions.background"),
        (
            ApiType::AudioSpeechRecognition,
            "audio.asr",
            "interactions.background",
        ),
        (
            ApiType::VideoGenerate,
            "video.generate",
            "interactions.create",
        ),
        (ApiType::VideoExtend, "video.extend", "interactions.create"),
        (ApiType::VideoEdit, "video.edit", "interactions.create"),
        (
            ApiType::ImageTextToImage,
            "image.txt2img",
            "interactions.create",
        ),
        (
            ApiType::ImageImageToImage,
            "image.img2img",
            "interactions.create",
        ),
        (
            ApiType::AudioTextToSpeech,
            "audio.tts",
            "interactions.create",
        ),
    ] {
        assert_eq!(
            resolve_operation(&adapter, &BTreeMap::new(), None, api_type, name, None).unwrap(),
            Some(expected.to_string()),
            "{name}"
        );
    }
    assert_eq!(
        resolve_operation(
            &adapter,
            &BTreeMap::new(),
            None,
            ApiType::Llm,
            "llm",
            Some("interactions.create"),
        )
        .unwrap(),
        Some("interactions.background".to_string())
    );
    // Discovery narrows the candidates before the priority applies, so an
    // instance that only exposes the synchronous interactions endpoint still
    // resolves `llm` onto it.
    let discovered = BTreeSet::from(["interactions.create".to_string()]);
    assert_eq!(
        resolve_operation(
            &adapter,
            &BTreeMap::new(),
            Some(&discovered),
            ApiType::Llm,
            "llm",
            None
        )
        .unwrap(),
        Some("interactions.create".to_string())
    );
    // An explicit override always wins.
    let overrides = BTreeMap::from([("llm".to_string(), "interactions.create".to_string())]);
    assert_eq!(
        resolve_operation(&adapter, &overrides, None, ApiType::Llm, "llm", None).unwrap(),
        Some("interactions.create".to_string())
    );
}

#[test]
fn custom_openai_inventory_uses_model_operations_and_discovery_limits() {
    let (adapter, _) = crate::protocol::openai_responses_adapter();
    assert!(matches!(
        resolve_operation(
            &adapter,
            &BTreeMap::new(),
            None,
            ApiType::ImageImageToImage,
            "image.img2img",
            Some("audio.speech"),
        ),
        Err(ProviderError::Inventory(_))
    ));
    let catalog = crate::settings::MetadataSources {
        builtin: crate::settings::load_builtin_metadata().unwrap(),
        ..crate::settings::MetadataSources::default()
    }
    .build_snapshot(
        crate::settings::BUILTIN_CATALOG_REVISION_SEQ,
        &CatalogBuildOptions::default(),
    )
    .unwrap();
    let registry = builtin_provider_registry(&catalog).unwrap();
    let mut config = instance("custom-provider");
    config.provider_profile_id = "custom".into();
    config.protocol_clients = custom_clients(&config.protocol_adapter_id);
    config.protocol_clients.extend(openai_family_clients());
    config.instance_rules = Some(buckyos_api::ProviderInstanceRules {
        model_driver_overrides: BTreeMap::from([(
            "ep-custom".into(),
            "openai/gpt-5.6-luna".into(),
        )]),
        ..Default::default()
    });
    assert!(config.provider_rules_id.is_none());
    let binding = registry
        .resolve_instance(&config, ProviderAuthMode::ApiKey, None)
        .unwrap();

    for (model_id, remote_methods, expected) in [
        (
            "gpt-5.6-luna",
            None,
            vec![
                ("llm", "responses.create"),
                ("vision.ocr", "responses.create"),
                ("vision.caption", "responses.create"),
                ("image.txt2img", "images.generate"),
                ("image.img2img", "images.edit"),
                ("agent.computer_use", "responses.create"),
            ],
        ),
        (
            "gpt-image-2",
            None,
            vec![
                ("image.txt2img", "images.generate"),
                ("image.img2img", "images.edit"),
                ("image.inpaint", "images.edit"),
            ],
        ),
        (
            "ep-custom",
            None,
            vec![
                ("llm", "responses.create"),
                ("vision.ocr", "responses.create"),
                ("vision.caption", "responses.create"),
                ("image.txt2img", "images.generate"),
                ("image.img2img", "images.edit"),
                ("agent.computer_use", "responses.create"),
            ],
        ),
        (
            "gpt-5.6-luna",
            Some(vec!["images.generate", "images.edit"]),
            vec![
                ("image.txt2img", "images.generate"),
                ("image.img2img", "images.edit"),
            ],
        ),
        (
            "gpt-image-2",
            Some(vec!["responses.create"]),
            vec![
                ("image.txt2img", "responses.create"),
                ("image.img2img", "responses.create"),
            ],
        ),
    ] {
        let mut discovered = discovery(model_id);
        discovered.models[0].api_types = None;
        discovered.models[0].supported_features = None;
        discovered.models[0].pricing = None;
        discovered.models[0].remote_methods =
            remote_methods.map(|methods| methods.into_iter().map(str::to_owned).collect());
        let inventory = InventoryBuilder::build(
            &binding.profile,
            &config,
            discovered,
            &catalog,
            &registry.codecs(),
        )
        .unwrap();
        assert_eq!(inventory.models.len(), 1, "{model_id}");
        let model = &inventory.models[0];
        assert_eq!(model.provider_model_id, model_id);
        assert_eq!(
            model.operation_ids(),
            expected
                .into_iter()
                .map(|(api_type, operation)| (api_type.to_owned(), operation.to_owned()))
                .collect::<BTreeMap<_, _>>(),
            "{model_id} {:?}",
            model.remote_methods
        );
        assert!(model.pricing.is_none(), "{model_id}");
        assert!(model.provider_rules_revision.is_none(), "{model_id}");
    }
}

#[test]
fn custom_provider_explicit_efforts_populate_logical_directories() {
    let catalog = crate::settings::MetadataSources {
        builtin: crate::settings::load_builtin_metadata().unwrap(),
        ..crate::settings::MetadataSources::default()
    }
    .build_snapshot(
        crate::settings::BUILTIN_CATALOG_REVISION_SEQ,
        &CatalogBuildOptions::default(),
    )
    .unwrap();
    let providers = builtin_provider_registry(&catalog).unwrap();
    let mut config = instance("custom-provider");
    config.provider_profile_id = "custom".into();
    config.protocol_clients = custom_clients(&config.protocol_adapter_id);
    config.provider_rules_id = Some("openai".into());
    let binding = providers
        .resolve_instance(&config, ProviderAuthMode::ApiKey, None)
        .unwrap();
    let mut discovered = discovery("gpt-6.1-sol");
    discovered.models = ["gpt-6.1-sol", "gpt-6-sol", "gpt-6-luna"]
        .into_iter()
        .map(|id| {
            let mut model = discovery(id).models.remove(0);
            model.api_types = Some(vec![ApiType::Llm]);
            model.supported_features = None;
            model.remote_methods = None;
            model.pricing = None;
            model
        })
        .collect();
    let inventory = InventoryBuilder::build(
        &binding.profile,
        &config,
        discovered,
        &catalog,
        &providers.codecs(),
    )
    .unwrap();
    assert_eq!(inventory.models.len(), 3);
    assert!(inventory.unavailable_presets.is_empty());
    for model in &inventory.models {
        assert!(
            model
                .variants
                .iter()
                .any(|variant| variant.name == "reasoning-medium"),
            "{}",
            model.provider_model_id
        );
    }
    let registry = crate::model::llm_tests::gpt_registry(&[inventory.as_model_inventory()]);
    for (path, exact) in [
        (
            "llm.gpt-standard",
            "gpt-6.1-sol:reasoning-medium@custom-provider",
        ),
        (
            "llm.gpt-6-1-sol",
            "gpt-6.1-sol:reasoning-medium@custom-provider",
        ),
        (
            "llm.gpt-6-1-sol:medium",
            "gpt-6.1-sol:reasoning-medium@custom-provider",
        ),
        (
            "llm.gpt-6-sol:medium",
            "gpt-6-sol:reasoning-medium@custom-provider",
        ),
        ("llm.gpt-pro", "gpt-6.1-sol:reasoning-high@custom-provider"),
        (
            "llm.gpt-codex",
            "gpt-6.1-sol:reasoning-xhigh@custom-provider",
        ),
        ("llm.gpt-nano", "gpt-6-luna:reasoning-none@custom-provider"),
        ("llm.gpt-mini", "gpt-6-luna:reasoning-low@custom-provider"),
    ] {
        let candidates = registry.resolve_candidates(path, ApiType::Llm).unwrap();
        assert_eq!(candidates.candidates.len(), 1, "{path}");
        assert_eq!(
            candidates.candidates[0].model.exact_model.as_str(),
            exact,
            "{path}"
        );
    }
}

#[test]
fn custom_provider_efforts_respect_adapter_rules_and_discovery() {
    let mut builtin = crate::settings::load_builtin_metadata().unwrap();
    let sn_rules = builtin
        .iter_mut()
        .find(|file| {
            file.kind == crate::catalog::CatalogKind::ProviderRules && file.catalog_id == "sn"
        })
        .unwrap();
    let mut rules: ProviderRulesCatalog = serde_json::from_slice(&sn_rules.contents).unwrap();
    rules.variants.clear();
    sn_rules.contents = serde_json::to_vec(&rules).unwrap();
    let catalog = crate::settings::MetadataSources {
        builtin,
        ..crate::settings::MetadataSources::default()
    }
    .build_snapshot(
        crate::settings::BUILTIN_CATALOG_REVISION_SEQ,
        &CatalogBuildOptions::default(),
    )
    .unwrap();
    let providers = builtin_provider_registry(&catalog).unwrap();
    for (adapter, rules, model_id, disable_reasoning, expected) in [
        (
            "openai-responses",
            None,
            "gpt-6-luna",
            true,
            Vec::<&str>::new(),
        ),
        (
            "openai-chat-completions",
            None,
            "gpt-6.1-sol",
            false,
            Vec::<&str>::new(),
        ),
        ("openai-responses", Some("sn"), "gpt-6-sol", false, Vec::<&str>::new()),
    ] {
        let mut config = instance("custom-provider");
        config.provider_profile_id = "custom".into();
        config.protocol_adapter_id = adapter.into();
        config.protocol_clients = custom_clients(&config.protocol_adapter_id);
        config.provider_rules_id = rules.map(str::to_owned);
        let binding = providers
            .resolve_instance(&config, ProviderAuthMode::ApiKey, None)
            .unwrap();
        let mut discovered = discovery(model_id);
        discovered.models[0].api_types = Some(vec![ApiType::Llm]);
        discovered.models[0].supported_features = None;
        discovered.models[0].remote_methods = None;
        if disable_reasoning {
            discovered.models[0]
                .unsupported_features
                .insert("reasoning".into());
        }
        let inventory = InventoryBuilder::build(
            &binding.profile,
            &config,
            discovered,
            &catalog,
            &providers.codecs(),
        )
        .unwrap();
        assert_eq!(inventory.models.len(), 1);
        assert_eq!(
            inventory.models[0]
                .variants
                .iter()
                .map(|variant| variant.name.as_str())
                .collect::<Vec<_>>(),
            expected,
            "{adapter} {rules:?}"
        );
        assert!(inventory.unavailable_presets.iter().any(|preset| {
            preset.effort == "medium" && preset.reason == "missing_channel_mapping"
        }));
    }
}

#[test]
fn server_default_model_ids_accept_upstream_paths_and_reject_patterns() {
    for model in [
        "qwen/qwen3.7-plus",
        "local-model",
        "*",
        "model?",
        "model@instance",
        "model:reasoning-low",
        "",
    ] {
        let mut config = instance("custom-defaults");
        let mut rules = buckyos_api::ProviderInstanceRules::default();
        rules
            .server_default_routes
            .insert(model.into(), BTreeSet::from(["llm.chat".into()]));
        config.instance_rules = Some(rules);
        assert_eq!(
            config.validate().is_ok(),
            ["qwen/qwen3.7-plus", "local-model"].contains(&model),
            "{model}"
        );
    }
}

#[test]
fn custom_provider_adapters_have_unique_defaults_for_every_api_type() {
    let catalog = crate::model::llm_tests::builtin_catalog();
    let registry = builtin_provider_registry(&catalog).unwrap();
    let codecs = registry.codecs();
    for adapter_id in &registry.custom_provider_adapter_ids() {
        let adapter = codecs.adapter(adapter_id).unwrap();
        for binding in adapter
            .operations
            .values()
            .flat_map(|operation| &operation.bindings)
        {
            let api_name = api_type_name(binding.api_type).unwrap();
            assert!(resolve_operation(
                adapter,
                &BTreeMap::new(),
                None,
                binding.api_type,
                &api_name,
                None
            )
            .unwrap_or_else(|error| panic!("{adapter_id}/{api_name}: {error}"))
            .is_some());
        }
    }
}

#[test]
fn an_ambiguous_binding_filters_only_that_api_type() {
    let catalog = crate::model::llm_tests::builtin_catalog();
    let registry = builtin_provider_registry(&catalog).unwrap();
    let mut config = instance("custom-images-first");
    config.provider_profile_id = "custom".into();
    config.protocol_adapter_id = "openai-images".into();
    config.protocol_clients = ["openai-images", "openai-chat-completions", "openai-responses"]
        .into_iter()
        .flat_map(custom_clients)
        .collect();
    let binding = registry
        .resolve_instance(&config, ProviderAuthMode::ApiKey, None)
        .unwrap();
    let mut discovered = discovery("gpt-image-2");
    discovered.models.extend(discovery("gpt-5.6-luna").models);
    for model in &mut discovered.models {
        model.api_types = None;
        model.supported_features = None;
        model.remote_methods = None;
    }
    let inventory = InventoryBuilder::build(
        &binding.profile,
        &config,
        discovered,
        &catalog,
        &registry.codecs(),
    )
    .unwrap();
    let image = inventory
        .models
        .iter()
        .find(|model| model.provider_model_id == "gpt-image-2")
        .unwrap();
    assert!(image.api_types.contains(&ApiType::ImageTextToImage));
    assert_eq!(
        image.operation_ids()["image.txt2img"],
        "images.generate"
    );
    let llm = inventory
        .models
        .iter()
        .find(|model| model.provider_model_id == "gpt-5.6-luna")
        .unwrap();
    assert!(!llm.api_types.contains(&ApiType::Llm));
    let filtered = inventory
        .filtered_capabilities
        .iter()
        .find(|item| item.provider_model_id == "gpt-5.6-luna" && item.api_type == "llm")
        .unwrap();
    assert_eq!(filtered.reason, "ambiguous_binding");
    assert_eq!(filtered.operation_id, None);
    assert_eq!(
        filtered.candidates,
        [
            "openai-chat-completions/chat.completions.create",
            "openai-responses/responses.create"
        ]
    );
    assert_eq!(inventory.health, ProviderHealthState::Healthy);
}

#[test]
fn custom_openai_image_inventory_respects_discovery_and_explicit_mappings() {
    let catalog = crate::model::llm_tests::builtin_catalog();
    let registry = builtin_provider_registry(&catalog).unwrap();
    let codecs = registry.codecs();
    let mut profile = profile();
    profile.provider_profile_id = "custom".into();
    profile.accepts_any_adapter = true;
    profile.extra_protocol_adapters = openai_family_clients();
    let mut config = instance("custom-provider");
    config.provider_profile_id = "custom".into();
    for remote_methods in [None, Some(BTreeSet::from(["responses.create".into()]))] {
        let mut discovered = discovery("google/gemini-2.5-flash-image");
        discovered.models[0].api_types = None;
        discovered.models[0].supported_features = None;
        discovered.models[0].remote_methods = remote_methods.clone();
        let inventory =
            InventoryBuilder::build(&profile, &config, discovered, &catalog, &codecs).unwrap();
        let model = inventory
            .models
            .iter()
            .find(|model| model.provider_model_id == "google/gemini-2.5-flash-image")
            .unwrap();
        for (api, default) in [
            ("image.txt2img", "images.generate"),
            ("image.img2img", "images.edit"),
        ] {
            assert_eq!(
                model.operation_ids()[api],
                if remote_methods.is_some() {
                    "responses.create"
                } else {
                    default
                }
            );
        }
    }
    let adapter = codecs.adapter("openai-responses").unwrap();
    for (api, name) in [
        (ApiType::ImageTextToImage, "image.txt2img"),
        (ApiType::ImageImageToImage, "image.img2img"),
    ] {
        let overrides = BTreeMap::from([(name.into(), "responses.create".into())]);
        assert_eq!(
            resolve_operation(adapter, &overrides, None, api, name, None)
                .unwrap()
                .as_deref(),
            Some("responses.create")
        );
        let unsupported = BTreeSet::from(["embeddings.create".into()]);
        assert_eq!(
            resolve_operation(
                adapter,
                &BTreeMap::new(),
                Some(&unsupported),
                api,
                name,
                None
            )
            .unwrap(),
            None
        );
    }
}

#[test]
fn custom_operation_priority_ties_are_rejected() {
    let codecs = builtin_provider_codecs().unwrap();
    let clients = crate::protocol::ProtocolClientSet {
        default: "openai-images".into(),
        extras: vec!["openai-chat-completions".into(), "openai-responses".into()],
    };
    assert!(matches!(
        crate::protocol::resolve_binding(
            &codecs,
            &crate::protocol::BindingQuery {
                clients: &clients,
                rule_adapter_id: None,
                overrides: &BTreeMap::new(),
                remote_methods: None,
                api_type: ApiType::Llm,
                default_operation: None,
                model_protocol_family: None,
            },
        ),
        Err(crate::protocol::BindingResolveError::Ambiguous { .. })
    ));
}

#[test]
fn missing_protocol_bindings_filter_cells_and_preserve_supported_capabilities() {
    let catalog = crate::settings::MetadataSources {
        builtin: crate::settings::load_builtin_metadata().unwrap(),
        ..Default::default()
    }
    .build_snapshot(
        crate::settings::BUILTIN_CATALOG_REVISION_SEQ,
        &Default::default(),
    )
    .unwrap();
    let registry = builtin_provider_registry(&catalog).unwrap();
    let codecs = registry.codecs();
    let mut profile = profile();
    profile.provider_profile_id = "custom".into();
    profile.accepts_any_adapter = true;
    profile.extra_protocol_adapters = openai_family_clients();
    let mut config = instance("filtered-cells");
    config.provider_profile_id = "custom".into();
    config.provider_rules_id = Some("openrouter".into());
    let mut discovered = discovery("google/gemini-2.5-flash-image");
    discovered.models[0].api_types = None;
    discovered.models[0].remote_methods = None;
    let inventory =
        InventoryBuilder::build(&profile, &config, discovered.clone(), &catalog, &codecs).unwrap();
    let model = &inventory.models[0];
    assert!(inventory
        .filtered_capabilities
        .iter()
        .any(|item| item.api_type == "image.txt2img" && item.reason == "unregistered_binding"));
    assert!(!model.api_types.contains(&ApiType::ImageTextToImage));
    assert!(!model.api_types.contains(&ApiType::ImageImageToImage));
    assert!(!model.operations.contains_key("image.img2img"));
    let filtered = inventory
        .filtered_capabilities
        .iter()
        .find(|item| item.api_type == "image.img2img")
        .unwrap();
    assert_eq!(filtered.provider_model_id, "google/gemini-2.5-flash-image");
    // The OpenRouter rules bind images to a client this custom instance lacks.
    assert_eq!(filtered.protocol_adapter_id, "openrouter-native");
    assert_eq!(filtered.operation_id.as_deref(), Some("images.generate"));
    assert_eq!(filtered.reason, "unregistered_binding");
    let wire = serde_json::to_value(&inventory).unwrap();
    let restored: ProviderInventorySnapshot = serde_json::from_value(wire).unwrap();
    assert_eq!(
        restored.filtered_capabilities,
        inventory.filtered_capabilities
    );

    config.protocol_adapter_id = "openai-chat-completions".into();
    let mut profile = profile;
    profile.default_protocol_adapter_id = "openai-chat-completions".into();
    let inventory =
        InventoryBuilder::build(&profile, &config, discovered, &catalog, &codecs).unwrap();
    assert!(inventory.models[0].api_types.is_empty());
    assert!(inventory.models[0].operations.is_empty());
    assert!(inventory.models[0].server_default_routes.is_empty());
    assert!(!inventory.filtered_capabilities.is_empty());
}

#[test]
fn unsupported_adapter_capabilities_are_reported_without_an_operation() {
    let catalog = crate::settings::MetadataSources {
        builtin: crate::settings::load_builtin_metadata().unwrap(),
        ..Default::default()
    }
    .build_snapshot(
        crate::settings::BUILTIN_CATALOG_REVISION_SEQ,
        &Default::default(),
    )
    .unwrap();
    let registry = builtin_provider_registry(&catalog).unwrap();
    let mut profile = profile();
    profile.provider_profile_id = "custom".into();
    let mut config = instance("unsupported-cells");
    config.provider_profile_id = "custom".into();
    config.protocol_adapter_id = "openai-chat-completions".into();
    profile.default_protocol_adapter_id = "openai-chat-completions".into();
    let mut discovered = discovery("google/gemini-2.5-flash-image");
    discovered.models[0].api_types = None;
    discovered.models[0].remote_methods = None;
    let inventory =
        InventoryBuilder::build(&profile, &config, discovered, &catalog, &registry.codecs())
            .unwrap();
    assert!(inventory.models[0].api_types.is_empty());
    let filtered = inventory
        .filtered_capabilities
        .iter()
        .find(|item| item.api_type == "image.img2img")
        .unwrap();
    assert_eq!(filtered.operation_id, None);
    assert_eq!(filtered.reason, "unsupported_api_type");
}

#[test]
fn filtering_llm_binding_removes_server_default_routes() {
    let catalog = catalog();
    let registry = builtin_provider_registry(&catalog).unwrap();
    let mut config = instance("filtered-llm");
    config.protocol_adapter_id = "openai-chat-completions".into();
    config.instance_rules = Some(buckyos_api::ProviderInstanceRules {
        catalog: None,
        server_default_routes: BTreeMap::from([(
            "gpt-test".into(),
            BTreeSet::from(["llm.chat".into()]),
        )]),
        ..Default::default()
    });
    let mut discovered = discovery("gpt-test");
    discovered.models[0].remote_methods = None;
    let mut profile = profile();
    profile.default_protocol_adapter_id = "openai-chat-completions".into();
    let inventory = InventoryBuilder::build(
        &profile,
        &config,
        discovered,
        &catalog,
        &registry.codecs(),
    )
    .unwrap();
    assert!(inventory.models[0].api_types.is_empty());
    assert!(inventory.models[0].server_default_routes.is_empty());
    assert!(inventory
        .filtered_capabilities
        .iter()
        .any(|item| { item.api_type == "llm" && item.reason == "unregistered_binding" }));
}

#[test]
fn custom_multi_operation_defaults_respect_every_discovered_subset() {
    let expected = BTreeMap::from([
        (("gemini-interactions", "llm"), "interactions.background"),
        (
            ("gemini-interactions", "vision.ocr"),
            "interactions.background",
        ),
        (
            ("gemini-interactions", "vision.caption"),
            "interactions.background",
        ),
        (
            ("gemini-interactions", "vision.detect"),
            "interactions.background",
        ),
        (
            ("gemini-interactions", "vision.segment"),
            "interactions.background",
        ),
        (
            ("gemini-interactions", "audio.asr"),
            "interactions.background",
        ),
        (("openai-responses", "image.txt2img"), "responses.create"),
        (("openai-responses", "image.img2img"), "responses.create"),
        (("openai-responses", "vision.ocr"), "responses.create"),
    ]);
    let catalog = crate::model::llm_tests::builtin_catalog();
    let registry = builtin_provider_registry(&catalog).unwrap();
    let codecs = registry.codecs();
    let mut reviewed = BTreeSet::new();
    for adapter_id in [
        "gemini-interactions",
        "claude-messages",
        "openai-chat-completions",
        "openai-responses",
        "typesafe-systemone",
    ] {
        let adapter = codecs.adapter(adapter_id).unwrap();
        let mut by_api = BTreeMap::new();
        for operation in adapter.operations.values() {
            for binding in &operation.bindings {
                by_api
                    .entry(api_type_name(binding.api_type).unwrap())
                    .or_insert_with(|| (binding.api_type, Vec::new()))
                    .1
                    .push(operation.operation_id.clone());
            }
        }
        for (api_name, (api_type, operations)) in by_api {
            let default = if operations.len() > 1 {
                reviewed.insert((adapter_id, api_name.clone()));
                expected[&(adapter_id, api_name.as_str())]
            } else {
                &operations[0]
            };
            assert_eq!(
                resolve_operation(adapter, &BTreeMap::new(), None, api_type, &api_name, None)
                    .unwrap()
                    .as_deref(),
                Some(default),
                "{adapter_id}/{api_name}"
            );
            for mask in 0..(1usize << operations.len()) {
                let methods = operations
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| mask & (1 << index) != 0)
                    .map(|(_, operation)| operation.clone())
                    .collect::<BTreeSet<_>>();
                let selected = resolve_operation(
                    adapter,
                    &BTreeMap::new(),
                    Some(&methods),
                    api_type,
                    &api_name,
                    None,
                )
                .unwrap();
                let expected_selection = if methods.contains(default) {
                    Some(default)
                } else {
                    methods.first().map(String::as_str)
                };
                assert_eq!(
                    selected.as_deref(),
                    expected_selection,
                    "{adapter_id}/{api_name}: {methods:?}"
                );
            }
            for operation in &operations {
                for key in [api_name.as_str(), api_type.typed_method()] {
                    let overrides = BTreeMap::from([(key.to_string(), operation.clone())]);
                    assert_eq!(
                        resolve_operation(adapter, &overrides, None, api_type, &api_name, None)
                            .unwrap()
                            .as_ref(),
                        Some(operation),
                        "{adapter_id}/{key}"
                    );
                }
                let methods = BTreeSet::from([operation.clone()]);
                assert_eq!(
                    resolve_operation(
                        adapter,
                        &BTreeMap::new(),
                        Some(&methods),
                        api_type,
                        &api_name,
                        None
                    )
                    .unwrap()
                    .as_ref(),
                    Some(operation)
                );
            }
        }
    }
    assert_eq!(
        reviewed,
        expected
            .keys()
            .map(|(adapter, api)| (*adapter, api.to_string()))
            .collect()
    );
}

#[test]
fn custom_instance_catalog_updates_inventory_and_retains_disabled_discovery() {
    let base = catalog();
    let mut value = serde_json::to_value(base.provider_rules("openai").unwrap()).unwrap();
    value["server_default_routes"] = serde_json::json!({"gpt-test":["llm.chat"]});
    let catalog = base.with_instance_catalog("rules-test", &value).unwrap();
    let mut config = instance("rules-test");
    config.provider_profile_id = "custom".into();
    config.provider_rules_id = Some(CatalogSnapshot::instance_rules_id("rules-test"));
    config.instance_rules = Some(buckyos_api::ProviderInstanceRules {
        catalog: Some(value),
        ..Default::default()
    });
    let mut discovered = discovery("gpt-test");
    discovered.models[0].pricing.as_mut().unwrap().input_token = Some(9.0);
    let inventory =
        InventoryBuilder::build(&profile(), &config, discovered.clone(), &catalog, &codecs())
            .unwrap();
    // Instance rules carry no price; the live price is the one that counts.
    let pricing = inventory.models[0].pricing.as_ref().unwrap();
    assert_eq!(pricing.source, PricingSource::Discovery);
    assert_eq!(pricing.value.input_token, Some(9.0));
    assert_eq!(inventory.models[0].operation_ids()["llm"], "responses.create");
    assert_eq!(inventory.models[0].server_default_routes, BTreeSet::from(["llm.chat".into()]));
    config
        .instance_rules
        .as_mut()
        .unwrap()
        .exclude_models
        .insert("gpt-test".into());
    let inventory =
        InventoryBuilder::build(&profile(), &config, discovered, &catalog, &codecs()).unwrap();
    assert!(inventory.models.is_empty());
    assert_eq!(
        inventory.discovered_model_ids,
        BTreeSet::from(["gpt-test".into()])
    );
}

#[tokio::test]
async fn changed_instance_rules_do_not_restore_stale_cached_models() {
    let store = Arc::new(MemoryStore::default());
    let good = Arc::new(ScriptedDiscovery::new([], discovery("gpt-test")));
    let (first, good) = manager(store.clone(), good);
    first.start(instance("primary"), good).await.unwrap();
    first.shutdown().await;
    let failed = Arc::new(ScriptedDiscovery::new([Err("offline".into())], discovery("gpt-test")));
    let (second, failed) = manager(store, failed);
    let mut config = instance("primary");
    config.instance_rules = Some(buckyos_api::ProviderInstanceRules {
        exclude_models: BTreeSet::from(["gpt-test".into()]),
        ..Default::default()
    });
    let executable = second.start(config, failed).await.unwrap();
    assert!(executable.current_inventory().await.models.is_empty());
    second.shutdown().await;
}

#[test]
fn custom_provider_unconfigured_efforts_are_not_published() {
    let catalog = crate::settings::MetadataSources {
        builtin: crate::settings::load_builtin_metadata().unwrap(),
        ..Default::default()
    }.build_snapshot(crate::settings::BUILTIN_CATALOG_REVISION_SEQ, &Default::default()).unwrap();
    let providers = builtin_provider_registry(&catalog).unwrap();
    for (adapter, id) in [("openai-responses", "gpt-6.1-sol"), ("gemini-generate-content", "gemini-4-argon")] {
        let mut config = instance("custom-explicit");
        config.provider_profile_id = "custom".into();
        config.protocol_adapter_id = adapter.into();
        config.protocol_clients = custom_clients(&config.protocol_adapter_id);
        let binding = providers.resolve_instance(&config, ProviderAuthMode::ApiKey, None).unwrap();
        let mut discovered = discovery(id);
        discovered.models[0].remote_methods = None;
        discovered.models[0].supported_features = None;
        let inventory = InventoryBuilder::build(&binding.profile, &config, discovered, &catalog, &providers.codecs()).unwrap();
        assert_eq!(inventory.models.len(), 1);
        assert!(inventory.models[0].variants.is_empty(), "{adapter}");
        assert!(inventory.models[0].variant_rules.is_empty(), "{adapter}");
        assert!(!inventory.unavailable_presets.is_empty(), "missing mappings must remain visible as unavailable");
    }
}

#[test]
fn provider_catalog_server_default_routes_reject_non_task_paths() {
    let base = catalog();
    for route in ["llm.chat", "llm", "image.generate", "llm.chat/other", "llm."] {
        let mut value = serde_json::to_value(base.provider_rules("openai").unwrap()).unwrap();
        value["server_default_routes"] = serde_json::json!({"gpt-test":[route]});
        assert_eq!(base.with_instance_catalog("route-validation", &value).is_ok(), route == "llm.chat", "{route}");
    }
}

#[tokio::test]
async fn metadata_reconciliation_rebuilds_from_the_last_discovery() {
    let store = Arc::new(MemoryStore::default());
    let scripted = Arc::new(ScriptedDiscovery::new([], discovery("gpt-test")));
    let (manager, discovery) = manager(store, scripted.clone());
    manager.start(instance("primary"), discovery).await.unwrap();
    assert_eq!(scripted.calls.load(Ordering::SeqCst), 1);

    let report = manager
        .reconcile_inventory(catalog_with_revision(8, 16_384), None)
        .await;

    assert!(matches!(
        report[0].outcome,
        ProviderRefreshOutcome::Committed {
            metadata_applied_seq: 8,
            ..
        }
    ));
    assert_eq!(scripted.calls.load(Ordering::SeqCst), 1);
    let inventory = manager
        .registry()
        .await
        .get("primary")
        .unwrap()
        .current_inventory()
        .await;
    assert_eq!(
        inventory.models[0].capabilities["context_tokens"],
        Value::from(16_384)
    );
    manager.refresh("primary").await.unwrap();
    assert_eq!(scripted.calls.load(Ordering::SeqCst), 2);
    manager.shutdown().await;
}

struct RecordingAssembler {
    inventories: Mutex<Vec<crate::model::ProviderInventory>>,
}

#[async_trait]
impl crate::runtime::ModelRegistryAssembler for RecordingAssembler {
    async fn build(
        &self,
        catalog: Arc<CatalogSnapshot>,
        inventories: Vec<crate::model::ProviderInventory>,
    ) -> Result<Arc<ModelRegistry>, crate::error::RuntimeError> {
        *self.inventories.lock().await = inventories;
        Ok(Arc::new(
            ModelRegistry::build(&catalog, &[], Vec::new(), RegistryLayers::default()).unwrap(),
        ))
    }
}

async fn lkgs_only_backend(
    next_catalog: Arc<CatalogSnapshot>,
) -> (
    crate::runtime::RuntimePreparedState,
    Arc<RecordingAssembler>,
    Arc<ScriptedDiscovery>,
) {
    use crate::runtime::RuntimeBackend;
    let store = Arc::new(MemoryStore::default());
    let first = Arc::new(ScriptedDiscovery::new([], discovery("gpt-test")));
    let (earlier, first) = manager(store.clone(), first);
    earlier.start(instance("primary"), first).await.unwrap();
    earlier.shutdown().await;

    let unreachable = Arc::new(ScriptedDiscovery::new(
        [
            Err("provider offline at startup".into()),
            Err("provider still offline".into()),
        ],
        discovery("gpt-test"),
    ));
    let (later, offline) = manager(store, unreachable.clone());
    later.start(instance("primary"), offline).await.unwrap();
    let manager = later;
    let assembler = Arc::new(RecordingAssembler {
        inventories: Mutex::new(Vec::new()),
    });
    let backend = crate::runtime::ProviderRuntimeBackend::new(
        manager,
        assembler.clone(),
        BTreeMap::new(),
    );
    let target = next_catalog.target_revision_seq();
    let state = backend
        .converge(
            next_catalog,
            target,
            crate::runtime::ConvergenceTrigger::MetadataRefresh,
        )
        .await
        .unwrap();
    backend.shutdown().await;
    (state, assembler, unreachable)
}

#[tokio::test]
async fn a_provider_that_cannot_converge_keeps_routing_on_its_last_inventory() {
    let (state, assembler, unreachable) = lkgs_only_backend(catalog_with_revision(8, 16_384)).await;

    assert_eq!(unreachable.calls.load(Ordering::SeqCst), 2);
    let primary = &state.provider_metadata["primary"];
    assert!(primary.routable);
    assert_eq!(primary.metadata_applied_seq, 7);
    assert!(primary.last_error.is_some());
    let inventories = assembler.inventories.lock().await;
    assert_eq!(inventories.len(), 1);
    assert_eq!(inventories[0].models[0].provider_model_id, "gpt-test");
}

#[tokio::test]
async fn a_lagging_inventory_loses_only_models_the_new_metadata_dropped() {
    let (state, assembler, _) = lkgs_only_backend(catalog_with_model_ids(8, &["vendor-model-a"])).await;

    assert!(state.provider_metadata["primary"].routable);
    let inventories = assembler.inventories.lock().await;
    assert_eq!(inventories.len(), 1);
    assert!(inventories[0].models.is_empty());
}

fn with_provenance(catalog: Arc<CatalogSnapshot>, tree_obj_id: &str) -> Arc<CatalogSnapshot> {
    let origin = config_feed::ItemOrigin::Preinstalled;
    let provenance = [
        (crate::catalog::CatalogKind::ModelDriver, "openai", "cfgitem:driver"),
        (crate::catalog::CatalogKind::ProviderRules, "openai", "cfgitem:rules"),
        (crate::catalog::CatalogKind::LogicalTree, "default", tree_obj_id),
    ]
    .into_iter()
    .map(|(kind, id, obj_id)| {
        (
            (kind, id.to_owned()),
            crate::catalog::CatalogItemProvenance {
                iat: 1,
                obj_id: obj_id.to_owned(),
                origin: origin.clone(),
            },
        )
    })
    .collect();
    Arc::new(catalog.as_ref().clone().with_provenance(provenance))
}

#[tokio::test]
async fn a_logical_tree_only_update_marks_inventories_applied_without_rebuilding() {
    let store = Arc::new(MemoryStore::default());
    let scripted = Arc::new(ScriptedDiscovery::new([], discovery("gpt-test")));
    let (manager, discovery) = manager(store, scripted.clone());
    manager.start(instance("primary"), discovery).await.unwrap();
    manager
        .reconcile_inventory(with_provenance(catalog_with_revision(8, 8192), "cfgitem:tree-1"), None)
        .await;

    let report = manager
        .reconcile_inventory(
            with_provenance(catalog_with_revision(9, 16_384), "cfgitem:tree-2"),
            None,
        )
        .await;

    assert!(matches!(
        report[0].outcome,
        ProviderRefreshOutcome::Committed {
            metadata_applied_seq: 9,
            ..
        }
    ));
    let inventory = manager
        .registry()
        .await
        .get("primary")
        .unwrap()
        .current_inventory()
        .await;
    assert_eq!(inventory.metadata_applied_seq, 9);
    assert_eq!(
        inventory.models[0].capabilities["context_tokens"],
        Value::from(8192)
    );
    assert_eq!(inventory.models[0].provider_rules_revision, Some(1));
    assert_eq!(inventory.models[0].model_catalog_revision, Some(1));
    assert_eq!(scripted.calls.load(Ordering::SeqCst), 1);
    manager.shutdown().await;
}
