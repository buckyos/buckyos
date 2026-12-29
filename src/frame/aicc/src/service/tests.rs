use super::*;
use buckyos_api::{QuotaState, UsageQueryTimeRange};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

struct FakeAuthorizer {
    deny: bool,
    tenant: &'static str,
    user_type: buckyos_api::UserType,
    calls: Mutex<Vec<(&'static str, &'static str)>>,
}

#[async_trait]
impl ServiceAuthorizer for FakeAuthorizer {
    async fn authorize(
        &self,
        _context: &RPCContext,
        action: &'static str,
        resource: &'static str,
    ) -> Result<AuthorizedCaller, RPCErrors> {
        self.calls.lock().await.push((action, resource));
        if self.deny {
            return Err(RPCErrors::NoPermission("denied".to_string()));
        }
        Ok(AuthorizedCaller {
            tenant_id: self.tenant.to_string(),
            user_id: "alice".to_string(),
            app_id: Some("app:test@alice".to_string()),
            token: "caller-token".to_string(),
            principal: CallerPrincipal::Account {
                user_type: self.user_type,
                groups: Vec::new(),
                operator_id: Some("alice".to_string()),
                caller: "app:test@alice".to_string(),
                mode: buckyos_api::AiccAttributionMode::Direct,
                run_ref: None,
            },
            external: None,
        })
    }
}

struct FakeSettingsStore {
    value: Mutex<SettingsDocument>,
    writes: AtomicUsize,
    fail_cas: AtomicBool,
    tokens: Mutex<Vec<String>>,
}

impl FakeSettingsStore {
    fn new() -> Self {
        Self {
            value: Mutex::new(SettingsDocument::new(4, AiccSettings::default()).unwrap()),
            writes: AtomicUsize::new(0),
            fail_cas: AtomicBool::new(false),
            tokens: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl SettingsStore for FakeSettingsStore {
    async fn load(&self, token: &str) -> Result<StoredSettings, RPCErrors> {
        self.tokens.lock().await.push(token.to_string());
        Ok(StoredSettings {
            document: self.value.lock().await.clone(),
        })
    }

    async fn compare_and_swap(
        &self,
        token: &str,
        expected_revision: u64,
        settings: &AiccSettings,
    ) -> Result<u64, RPCErrors> {
        self.tokens.lock().await.push(token.to_string());
        if self.fail_cas.load(Ordering::SeqCst) {
            return Err(conflict_error(expected_revision, expected_revision + 1));
        }
        let mut current = self.value.lock().await;
        if current.revision != expected_revision {
            return Err(conflict_error(expected_revision, current.revision));
        }
        let next_revision = expected_revision + 1;
        *current = SettingsDocument::new(next_revision, settings.clone()).unwrap();
        self.writes.fetch_add(1, Ordering::SeqCst);
        Ok(next_revision)
    }
}

struct FakePreparedRuntime {
    runtime: Arc<FakeRuntime>,
    expected: u64,
    candidate: RuntimeAdminSnapshot,
}

#[async_trait]
impl PreparedSettingsRuntime for FakePreparedRuntime {
    fn expected_revision(&self) -> u64 {
        self.expected
    }

    fn settings_revision(&self) -> u64 {
        self.candidate.settings_revision
    }

    async fn publish(self: Box<Self>) -> Result<RuntimeAdminSnapshot, RPCErrors> {
        self.runtime.publishes.fetch_add(1, Ordering::SeqCst);
        *self.runtime.snapshot.lock().await = self.candidate.clone();
        Ok(self.candidate)
    }

    async fn discard(self: Box<Self>) {
        self.runtime.discards.fetch_add(1, Ordering::SeqCst);
    }
}

struct FakeRuntime {
    snapshot: Mutex<RuntimeAdminSnapshot>,
    publishes: AtomicUsize,
    discards: AtomicUsize,
}

impl FakeRuntime {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            snapshot: Mutex::new(RuntimeAdminSnapshot {
                settings_revision: 4,
                models: json!({"models": []}),
                ..RuntimeAdminSnapshot::default()
            }),
            publishes: AtomicUsize::new(0),
            discards: AtomicUsize::new(0),
        })
    }
}

#[async_trait]
impl ServiceRuntime for FakeRuntime {
    async fn capture(&self) -> Result<RuntimeAdminSnapshot, RPCErrors> {
        Ok(self.snapshot.lock().await.clone())
    }

    async fn preview_provider_rules(&self, _: ProviderRulesPreviewRequest) -> Result<ProviderRulesPreviewResponse, RPCErrors> {
        Ok(ProviderRulesPreviewResponse::default())
    }

    async fn prepare_settings(
        &self,
        settings: SettingsDocument,
    ) -> Result<Box<dyn PreparedSettingsRuntime>, RPCErrors> {
        let mut candidate = self.snapshot.lock().await.clone();
        candidate.settings_revision = settings.revision;
        candidate.providers = settings
            .settings
            .providers
            .iter()
            .map(provider_public_view)
            .collect();
        candidate.routing = settings.settings.routing.clone().unwrap_or_default();
        Ok(Box::new(FakePreparedRuntime {
            runtime: Arc::new(Self {
                snapshot: Mutex::new(self.snapshot.lock().await.clone()),
                publishes: AtomicUsize::new(self.publishes.load(Ordering::SeqCst)),
                discards: AtomicUsize::new(self.discards.load(Ordering::SeqCst)),
            }),
            expected: settings.revision.saturating_sub(1),
            candidate,
        }))
    }

    async fn refresh_provider(
        &self,
        _provider_instance_name: &str,
    ) -> Result<RuntimeAdminSnapshot, RPCErrors> {
        Ok(self.snapshot.lock().await.clone())
    }
}

struct SharedFakeRuntime(Arc<FakeRuntime>);

#[async_trait]
impl ServiceRuntime for SharedFakeRuntime {
    async fn capture(&self) -> Result<RuntimeAdminSnapshot, RPCErrors> {
        self.0.capture().await
    }

    async fn preview_provider_rules(&self, _: ProviderRulesPreviewRequest) -> Result<ProviderRulesPreviewResponse, RPCErrors> {
        Ok(ProviderRulesPreviewResponse::default())
    }

    async fn prepare_settings(
        &self,
        settings: SettingsDocument,
    ) -> Result<Box<dyn PreparedSettingsRuntime>, RPCErrors> {
        let mut candidate = self.0.snapshot.lock().await.clone();
        candidate.settings_revision = settings.revision;
        candidate.providers = settings
            .settings
            .providers
            .iter()
            .map(provider_public_view)
            .collect();
        candidate.routing = settings.settings.routing.clone().unwrap_or_default();
        Ok(Box::new(FakePreparedRuntime {
            runtime: self.0.clone(),
            expected: settings.revision.saturating_sub(1),
            candidate,
        }))
    }

    async fn refresh_provider(
        &self,
        provider_instance_name: &str,
    ) -> Result<RuntimeAdminSnapshot, RPCErrors> {
        self.0.refresh_provider(provider_instance_name).await
    }
}

struct FakeValidator {
    calls: AtomicUsize,
}

#[async_trait]
impl ProviderValidator for FakeValidator {
    async fn validate(
        &self,
        request: ProviderValidateRequest,
    ) -> Result<ProviderValidateResponse, RPCErrors> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(ProviderValidateResponse {
            base_url_reachable: true,
            auth_valid: true,
            models_discovered: vec!["model-a".to_string()],
            balance_available: true,
            errors: Vec::new(),
            error_details: Vec::new(),
            resolved_protocol_adapter_id: request
                .protocol_adapters
                .first()
                .map(|client| client.id.clone())
                .or(Some("openai-responses".to_string())),
            ..Default::default()
        })
    }
}

struct FakeUsage {
    tenant: Mutex<Option<String>>,
    usage_request: Mutex<Option<QueryUsageRequest>>,
}

#[async_trait]
impl UsageQueryPort for FakeUsage {
    async fn query_usage(
        &self,
        request: QueryUsageRequest,
    ) -> Result<QueryUsageResponse, RPCErrors> {
        *self.usage_request.lock().await = Some(request);
        Ok(QueryUsageResponse::default())
    }

    async fn query_trace(
        &self,
        tenant_id: &str,
        _request: QueryRouteTraceRequest,
    ) -> Result<QueryRouteTraceResponse, RPCErrors> {
        *self.tenant.lock().await = Some(tenant_id.to_string());
        Ok(QueryRouteTraceResponse::default())
    }
}

struct FakePolicy;

#[async_trait]
impl PolicyPort for FakePolicy {
    async fn access(
        &self,
        _caller: &AuthorizedCaller,
        _inventory: &crate::policy::Inventory,
    ) -> Result<crate::policy::Access, RPCErrors> {
        Ok(crate::policy::Access::Unrestricted)
    }

    async fn model_prices(
        &self,
        _caller: &AuthorizedCaller,
        _inventory: &crate::policy::Inventory,
    ) -> Result<BTreeMap<String, buckyos_api::ModelCreditPrice>, RPCErrors> {
        Ok(BTreeMap::new())
    }

    async fn handle(
        &self,
        caller: &AuthorizedCaller,
        method: &str,
        _params: Value,
        _inventory: &crate::policy::Inventory,
    ) -> Result<Value, RPCErrors> {
        Ok(json!({"method": method, "user_id": caller.user_id}))
    }
}

struct FakeMetadata;

#[async_trait]
impl DriverMetadataPort for FakeMetadata {
    async fn status(&self) -> Result<MetadataFeedStatus, RPCErrors> {
        Ok(MetadataFeedStatus {
            generation: 1,
            feed: json!({}),
            providers: Vec::new(),
        })
    }

    async fn check_now(&self) -> Result<MetadataFeedCheckNowResponse, RPCErrors> {
        Ok(MetadataFeedCheckNowResponse {
            report: json!({}),
            status: self.status().await?,
        })
    }

    async fn items(&self) -> Result<MetadataItemsListResponse, RPCErrors> {
        Ok(MetadataItemsListResponse {
            generation: 1,
            items: Vec::new(),
        })
    }
}

struct FakeInference {
    calls: Mutex<Vec<(String, Option<String>)>>,
    execution_modes: Mutex<Vec<buckyos_api::AiccExecutionMode>>,
}

#[async_trait]
impl InferencePort for FakeInference {
    async fn preview_routes(
        &self,
        _caller: &AuthorizedCaller,
        _request: RoutingPreviewRequest,
    ) -> Result<RoutingPreviewResponse, RPCErrors> {
        Ok(RoutingPreviewResponse {
            settings_revision: 0,
            entries: Vec::new(),
        })
    }

    async fn resolve_route(
        &self,
        _caller: &AuthorizedCaller,
        request: RouteResolveRequest,
    ) -> Result<RouteResolveResponse, RPCErrors> {
        self.calls
            .lock()
            .await
            .push(("route.resolve".to_string(), request.trace_id.clone()));
        Ok(RouteResolveResponse {
            selected_exact_model: "model-a@primary".to_string(),
            selected_model_uid: "model-uid-a".to_string(),
            provider_instance_name: "primary".to_string(),
            provider_profile_id: "openai".to_string(),
            protocol_adapter_id: "openai-responses".to_string(),
            model_driver_id: "model-a".to_string(),
            provider_driver: None,
            origin_model_id: "model-a".to_string(),
            provider_model_id: "model-a".to_string(),
            operation: request.api_type.typed_method().to_string(),
            enabled_capabilities: Vec::new(),
            disabled_capabilities: Vec::new(),
            input_limits: Default::default(),
            input_mime_types: Default::default(),
            supports_task_input_omission: true,
            route_trace: RouteTrace {
                final_model: Some("model-a@primary".to_string()),
                ..RouteTrace::default()
            },
            inventory_revision: "inventory-1".to_string(),
        })
    }

    async fn invoke(&self, _caller: &AuthorizedCaller, call: AiccCall) -> Result<Value, RPCErrors> {
        self.execution_modes
            .lock()
            .await
            .push(call.execution_mode());
        self.calls.lock().await.push((
            call.method().to_string(),
            call.trace_id().map(str::to_owned),
        ));
        Ok(json!({
            "task_id": "task-1",
            "status": "succeeded",
            "event_ref": "event-1"
        }))
    }
}

struct Fixture {
    service: AiccService,
    settings: Arc<FakeSettingsStore>,
    runtime: Arc<FakeRuntime>,
    validator: Arc<FakeValidator>,
    usage: Arc<FakeUsage>,
    authorizer: Arc<FakeAuthorizer>,
    inference: Arc<FakeInference>,
}

fn fixture(deny: bool) -> Fixture {
    let settings = Arc::new(FakeSettingsStore::new());
    let runtime = FakeRuntime::new();
    let validator = Arc::new(FakeValidator {
        calls: AtomicUsize::new(0),
    });
    let usage = Arc::new(FakeUsage {
        tenant: Mutex::new(None),
        usage_request: Mutex::new(None),
    });
    let authorizer = Arc::new(FakeAuthorizer {
        deny,
        tenant: "tenant-a",
        user_type: buckyos_api::UserType::User,
        calls: Mutex::new(Vec::new()),
    });
    let inference = Arc::new(FakeInference {
        calls: Mutex::new(Vec::new()),
        execution_modes: Mutex::new(Vec::new()),
    });
    let service = AiccService::new(
        authorizer.clone(),
        settings.clone(),
        Arc::new(SharedFakeRuntime(runtime.clone())),
        validator.clone(),
        usage.clone(),
        Arc::new(FakePolicy),
        Arc::new(FakeMetadata),
    )
    .with_inference(inference.clone());
    Fixture {
        service,
        settings,
        runtime,
        validator,
        usage,
        authorizer,
        inference,
    }
}

fn provider_add() -> ProviderAddRequest {
    let mut request = ProviderAddRequest::new(
        "primary",
        ProviderInstanceType::CloudApi,
        "openai",
        "https://api.example/v1",
        serde_json::from_value(json!({"api_token": {"inline_secret": "top-secret"}})).unwrap(),
    );
    request
}

fn sn_provider(name: &str, auth: Value) -> ProviderSettings {
    let non_deletable = auth.get("mode").and_then(Value::as_str) == Some("dynamic_login");
    let credentials = if non_deletable {
        json!({"device_token": {"runtime_ref": "runtime://device-jwt"}})
    } else {
        json!({"api_token": {"inline_secret": "top-secret"}})
    };
    ProviderSettings {
        provider_instance_name: name.to_string(),
        provider_type: ProviderInstanceType::CloudApi,
        provider_profile_id: "sn".to_string(),
        protocol_adapters: Vec::new(),
        base_url: "https://sn.buckyos.ai/api/v1/ai".to_string(),
        operation_base_urls: BTreeMap::new(),
        credentials: serde_json::from_value(credentials).unwrap(),
        enabled: true,
        region: None,
        workspace: None,
        account: None,
        provider_rules_id: None,
        auth: Some(serde_json::from_value(auth).unwrap()),
        discovery: None,
        instance_rules: None,
        timeout_ms: None,
        auto_sync_models: None,
        lifecycle: ProviderLifecyclePolicy { non_deletable },
        marked_faulty: false,
    }
}

fn provider_public_view(provider: &ProviderSettings) -> ProviderInstanceView {
    ProviderInstanceView {
        resolved_model_rules: BTreeMap::new(),
        discovered_model_ids: Default::default(),
        rules_catalog: None,
        provider_rules_id: None,
        instance_rules: None,
        provider_instance_name: provider.provider_instance_name.clone(),
        provider_type: provider.provider_type.clone(),
        provider_profile_id: provider.provider_profile_id.clone(),
        protocol_adapter_id: provider
            .protocol_adapters
            .first()
            .map(|client| client.id.clone())
            .unwrap_or_default(),
        protocol_adapters: provider.protocol_adapters.clone(),
        base_url: provider.base_url.clone(),
        operation_base_urls: provider.operation_base_urls.clone(),
        enabled: provider.enabled,
        marked_faulty: provider.marked_faulty,
        upstream: None,
        auth: ProviderInstanceAuthView {
            mode: Some(ProviderInstanceAuthMode::ApiKey),
            credential_kind: Some("bearer".to_string()),
            configured: true,
        },
        inventory: ProviderInstanceInventoryView {
            filtered_capabilities: Vec::new(),
            unmatched_models: Vec::new(),
            unavailable_presets: Vec::new(),
            unpriced_models: Vec::new(),
            state: if provider.enabled {
                ProviderInstanceInventoryState::Loaded
            } else {
                ProviderInstanceInventoryState::Disabled
            },
            revision: provider.enabled.then(|| "inventory-test".to_string()),
            model_count: u64::from(provider.enabled),
            updated_at_ms: provider.enabled.then_some(1),
        },
        health: ProviderInstanceHealthView {
            state: if provider.enabled {
                ProviderInstanceHealthState::Healthy
            } else {
                ProviderInstanceHealthState::Disabled
            },
            checked_at_ms: provider.enabled.then_some(1),
        },
    }
}

#[tokio::test]
async fn aicc_artifact_authorizer_is_owner_scoped() {
    let storage = Arc::new(
        AiccStorage::open("sqlite::memory:", buckyos_api::RdbBackend::Sqlite)
            .await
            .unwrap(),
    );
    let obj_id = ndn_lib::ObjId::new("cyfile:010203").unwrap();
    storage
        .remember_artifact_scope(&obj_id.to_string(), "tenant-a", "alice", Some("app-a"), 1)
        .await
        .unwrap();
    let target = ResourceTarget::NamedObject { obj_id };
    let own = AuthenticatedResourceAuthorizer {
        tenant_id: "tenant-a".into(),
        caller_id: "alice".into(),
        storage: storage.clone(),
        token: None,
    };
    assert!(own
        .authorize(
            &ResourceAccessContext::new("tenant-a", "alice", "request-a").unwrap(),
            &target,
            ResourceAccessOperation::ReadContent,
        )
        .await
        .is_ok());
    let same_tenant_other_user = AuthenticatedResourceAuthorizer {
        tenant_id: "tenant-a".into(),
        caller_id: "bob".into(),
        storage: storage.clone(),
        token: None,
    };
    assert!(same_tenant_other_user
        .authorize(
            &ResourceAccessContext::new("tenant-a", "bob", "request-b").unwrap(),
            &target,
            ResourceAccessOperation::ReadContent,
        )
        .await
        .is_err());
    let foreign = AuthenticatedResourceAuthorizer {
        tenant_id: "tenant-b".into(),
        caller_id: "bob".into(),
        storage,
        token: None,
    };
    assert!(foreign
        .authorize(
            &ResourceAccessContext::new("tenant-b", "bob", "request-b").unwrap(),
            &target,
            ResourceAccessOperation::Inspect,
        )
        .await
        .is_err());
}

#[tokio::test]
async fn imported_named_object_requires_original_caller_token() {
    let authorizer = AuthenticatedResourceAuthorizer {
        tenant_id: "tenant-a".into(),
        caller_id: "alice".into(),
        storage: Arc::new(
            AiccStorage::open("sqlite::memory:", buckyos_api::RdbBackend::Sqlite)
                .await
                .unwrap(),
        ),
        token: None,
    };
    let target = ResourceTarget::NamedObject {
        obj_id: ndn_lib::ObjId::new("cyfile:010203").unwrap(),
    };
    let context = ResourceAccessContext::new("tenant-a", "alice", "request-a").unwrap();
    assert!(authorizer
        .authorize(&context, &target, ResourceAccessOperation::Inspect)
        .await
        .is_err());
    assert!(authorizer
        .authorize(&context, &target, ResourceAccessOperation::ReadContent)
        .await
        .is_err());
}

#[tokio::test]
async fn route_helper_and_typed_handlers_use_inference_port() {
    let fixture = fixture(false);
    let mut route_request = RouteResolveRequest::new(buckyos_api::ApiType::Llm, "llm.chat");
    route_request.trace_id = Some("trace-route".to_string());
    let route = fixture
        .service
        .handle_route_resolve(route_request, RPCContext::default())
        .await
        .unwrap();
    assert_eq!(route.selected_exact_model, "model-a@primary");
    assert!(route.supports_task_input_omission);

    let mut chat_request = LlmChatInvokeRequest::new("model-a@primary", Vec::new());
    chat_request.trace_id = Some("trace-chat".to_string());
    chat_request.execution_mode = buckyos_api::AiccExecutionMode::Stream;
    let chat = fixture
        .service
        .handle_chat_completions_create(chat_request, RPCContext::default())
        .await
        .unwrap();
    assert_eq!(chat.task_id, "task-1");
    assert_eq!(chat.status, AiMethodStatus::Succeeded);

    let mut helper_request = LlmChatHelperRequest::new("llm.chat", Vec::new());
    helper_request.trace_id = Some("trace-helper".to_string());
    helper_request.execution_mode = buckyos_api::AiccExecutionMode::Stream;
    let helper = fixture
        .service
        .handle_helper_llm_chat(helper_request, RPCContext::default())
        .await
        .unwrap();
    assert_eq!(helper.task_id, "task-1");

    let embedding = fixture
        .service
        .handle_embedding_text(
            EmbeddingTextRequest::new("embed-a@primary", Vec::new()),
            RPCContext::default(),
        )
        .await
        .unwrap();
    assert_eq!(embedding.task_id, "task-1");
    assert_eq!(
        fixture.inference.calls.lock().await.as_slice(),
        [
            ("route.resolve".to_string(), Some("trace-route".to_string())),
            (
                buckyos_api::ai_methods::CHAT_COMPLETIONS_CREATE.to_string(),
                Some("trace-chat".to_string()),
            ),
            (
                buckyos_api::ai_methods::HELPER_LLM_CHAT.to_string(),
                Some("trace-helper".to_string()),
            ),
            (buckyos_api::ai_methods::EMBEDDING_TEXT.to_string(), None),
        ]
    );
    assert_eq!(
        fixture.inference.execution_modes.lock().await.as_slice(),
        [
            buckyos_api::AiccExecutionMode::Stream,
            buckyos_api::AiccExecutionMode::Stream,
            buckyos_api::AiccExecutionMode::Immediate,
        ]
    );
}

#[tokio::test]
async fn lookup_and_cancel_pending_chat_through_krpc() {
    let f = fixture(false);
    let caller = f
        .authorizer
        .authorize(&RPCContext::default(), "read", RESOURCE_INFO)
        .await
        .unwrap();
    let storage = Arc::new(
        AiccStorage::open("sqlite::memory:", buckyos_api::RdbBackend::Sqlite)
            .await
            .unwrap(),
    );
    let (engine, request) =
        crate::execution::tests::pending_chat(storage, &caller.tenant_id, caller.attribution());
    let engine = Arc::new(engine);
    let server = AiccHttpServer::new(f.service.with_execution(engine.clone()));
    let invoke = |method: &str, params| server.handle_rpc_call(
        RPCRequest {
            method: method.into(),
            params,
            seq: 852,
            token: Some("caller-token".into()),
            trace_id: None,
        },
        "127.0.0.1".parse().unwrap(),
    );
    let lookup = |method: &str| invoke("inference.lookup", json!({
        "method": method, "idempotency_key": "idem-1"
    }));
    let value = |response: RPCResponse| match response.result {
        kRPC::RPCResult::Success(value) => value,
        kRPC::RPCResult::Failed(reason) => panic!("{reason}"),
    };
    let missing = value(lookup("helper.llm_chat").await.unwrap());
    assert_eq!(
        missing,
        json!({
            "state": "not_found", "usage_status": "unknown", "upstream_cancel": "unknown"
        })
    );
    assert!(lookup("cancel").await.is_err());
    assert!(invoke(
        "inference.lookup",
        json!({
            "method":"helper.llm_chat", "idempotency_key":"idem-1", "caller_app_id":"other"
        })
    )
    .await
    .is_err());
    let execution = tokio::spawn(async move { engine.execute(request).await.unwrap() });
    let pending = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let result = value(lookup("helper.llm_chat").await.unwrap());
            if result["state"] == "submitted" && result["upstream_cancel"] == "unsupported" {
                break result;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        pending,
        value(lookup("chat.completions.create").await.unwrap())
    );
    let request: RPCRequest = serde_json::from_str(include_str!(
        "../protocol/testdata/aicc_contract/v2/requests/inference.lookup.json"
    ))
    .unwrap();
    let expected: Value = serde_json::from_str(include_str!(
        "../protocol/testdata/aicc_contract/v2/responses/inference.lookup.json"
    ))
    .unwrap();
    let response = server
        .handle_rpc_call(request, "127.0.0.1".parse().unwrap())
        .await
        .unwrap();
    assert_eq!(response.seq, expected["sys"][0].as_u64().unwrap());
    assert_eq!(value(response), expected["result"]);
    let cancel = || invoke("cancel", json!({"task_id": pending["task_id"]}));
    assert_eq!(value(cancel().await.unwrap())["accepted"], true);
    assert_eq!(value(cancel().await.unwrap())["accepted"], false);
    let receipt = execution.await.unwrap();
    assert_eq!(receipt.state, ExecutionState::Cancelled);
    assert_eq!(
        value(lookup("helper.llm_chat").await.unwrap()),
        json!({
            "task_id": receipt.task_id, "state": "cancelled",
            "usage_status": "unknown", "upstream_cancel": "unknown"
        })
    );
    assert!(f.inference.calls.lock().await.is_empty());
}

#[tokio::test]
async fn krpc_dispatch_preserves_stream_mode_for_typed_and_helper_calls() {
    let fixture = fixture(false);
    let inference = fixture.inference.clone();
    let server = AiccHttpServer::new(fixture.service);

    let mut typed = LlmChatInvokeRequest::new("model-a@primary", Vec::new());
    typed.execution_mode = buckyos_api::AiccExecutionMode::Stream;
    let typed_response = server
        .handle_rpc_call(
            RPCRequest {
                method: buckyos_api::ai_methods::CHAT_COMPLETIONS_CREATE.to_string(),
                params: serde_json::to_value(typed).unwrap(),
                seq: 18,
                token: Some("caller-token".to_string()),
                trace_id: Some("gateway-typed-stream".to_string()),
            },
            "127.0.0.1".parse().unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(typed_response.seq, 18);

    let mut helper = LlmChatHelperRequest::new("llm.chat", Vec::new());
    helper.execution_mode = buckyos_api::AiccExecutionMode::Stream;
    let helper_response = server
        .handle_rpc_call(
            RPCRequest {
                method: buckyos_api::ai_methods::HELPER_LLM_CHAT.to_string(),
                params: serde_json::to_value(helper).unwrap(),
                seq: 19,
                token: Some("caller-token".to_string()),
                trace_id: Some("gateway-helper-stream".to_string()),
            },
            "127.0.0.1".parse().unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(helper_response.seq, 19);
    assert_eq!(
        inference.execution_modes.lock().await.as_slice(),
        [
            buckyos_api::AiccExecutionMode::Stream,
            buckyos_api::AiccExecutionMode::Stream,
        ]
    );
}

#[test]
fn provider_execution_uses_the_resolved_mode_without_priority_guessing() {
    let supported = BTreeSet::from([ExecutionMode::Immediate, ExecutionMode::Stream]);

    assert_eq!(
        RuntimeProviderExecutionPort::execution_mode(ExecutionMode::Stream, &supported).unwrap(),
        ExecutionMode::Stream
    );
    assert!(
        RuntimeProviderExecutionPort::execution_mode(ExecutionMode::NativeTask, &supported)
            .is_err()
    );
}

#[tokio::test]
async fn inference_handlers_fail_closed_on_rbac_denial() {
    let fixture = fixture(true);
    let result = fixture
        .service
        .handle_images_generate(
            TextToImageInvokeRequest::new("image-a@primary", "cat"),
            RPCContext::default(),
        )
        .await;
    assert!(matches!(result, Err(RPCErrors::NoPermission(_))));
    assert!(fixture.inference.calls.lock().await.is_empty());
}

#[tokio::test]
async fn add_uses_caller_token_cas_and_publishes_after_write() {
    let fixture = fixture(false);
    let response = fixture
        .service
        .handle_add_provider(provider_add(), RPCContext::default())
        .await
        .unwrap();
    assert_eq!(response.settings_revision, 5);
    assert_eq!(fixture.settings.writes.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.runtime.publishes.load(Ordering::SeqCst), 1);
    assert_eq!(
        fixture.settings.tokens.lock().await.as_slice(),
        ["caller-token", "caller-token"]
    );
    let public = serde_json::to_string(&response).unwrap();
    assert!(!public.contains("top-secret"));
}

#[tokio::test]
async fn cas_failure_discards_candidate_without_runtime_publish() {
    let fixture = fixture(false);
    fixture.settings.fail_cas.store(true, Ordering::SeqCst);
    assert!(fixture
        .service
        .handle_add_provider(provider_add(), RPCContext::default())
        .await
        .is_err());
    assert_eq!(fixture.runtime.publishes.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.runtime.discards.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn validate_is_side_effect_free() {
    let fixture = fixture(false);
    let request = validate_request(&provider_add());
    fixture
        .service
        .handle_validate_provider(request, RPCContext::default())
        .await
        .unwrap();
    assert_eq!(fixture.validator.calls.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.settings.writes.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.runtime.publishes.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn metadata_feed_check_now_requires_settings_write() {
    let fixture = fixture(false);
    let response = fixture
        .service
        .handle_metadata_feed_check_now(RPCContext::default())
        .await
        .unwrap();
    assert_eq!(response.status.generation, 1);
    assert_eq!(fixture.runtime.publishes.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn usage_and_trace_are_forced_to_callers_tenant() {
    let fixture = fixture(false);
    let request = QueryUsageRequest::new(UsageQueryTimeRange::Last1d);
    fixture
        .service
        .handle_query_usage(request, RPCContext::default())
        .await
        .unwrap();
    assert_eq!(
        fixture
            .usage
            .usage_request
            .lock()
            .await
            .as_ref()
            .unwrap()
            .filters
            .tenant_ids,
        ["tenant-a"]
    );
    fixture
        .service
        .handle_query_trace(QueryRouteTraceRequest::new(), RPCContext::default())
        .await
        .unwrap();
    assert_eq!(
        fixture.usage.tenant.lock().await.as_deref(),
        Some("tenant-a")
    );
}

#[tokio::test]
async fn cross_tenant_usage_and_rbac_denial_fail_closed() {
    let scoped = fixture(false);
    let mut request = QueryUsageRequest::new(UsageQueryTimeRange::Last1d);
    request.filters.tenant_ids.push("tenant-b".to_string());
    assert!(matches!(
        scoped
            .service
            .handle_query_usage(request, RPCContext::default())
            .await,
        Err(RPCErrors::NoPermission(_))
    ));

    let denied = fixture(true);
    assert!(matches!(
        denied
            .service
            .handle_list_models(ListModelsRequest::new(), RPCContext::default())
            .await,
        Err(RPCErrors::NoPermission(_))
    ));
}

#[tokio::test]
async fn management_rbac_uses_platform_service_resources() {
    let fixture = fixture(false);
    fixture
        .service
        .handle_list_models(ListModelsRequest::new(), RPCContext::default())
        .await
        .unwrap();
    fixture
        .service
        .handle_add_provider(provider_add(), RPCContext::default())
        .await
        .unwrap();
    assert_eq!(
        fixture.authorizer.calls.lock().await.as_slice(),
        [
            ("read", "obj://config/services/aicc/info"),
            ("write", "obj://config/services/aicc/settings"),
        ]
    );
}

#[tokio::test]
async fn provider_list_returns_disabled_instances_revision_and_no_credentials() {
    let fixture = fixture(false);
    let disabled = ProviderSettings {
        provider_instance_name: "disabled-provider".to_string(),
        provider_type: ProviderInstanceType::CloudApi,
        provider_profile_id: "openai".to_string(),
        protocol_adapters: Vec::new(),
        base_url: "https://api.example/v1".to_string(),
        operation_base_urls: BTreeMap::new(),
        credentials: serde_json::from_value(
            json!({"api_token": {"inline_secret": "must-not-leak"}}),
        )
        .unwrap(),
        enabled: false,
        region: None,
        workspace: None,
        account: None,
        provider_rules_id: None,
        auth: Some(
            serde_json::from_value(json!({
                "mode": "api_key",
                "credential_ref": "inline-secret://disabled-provider/api_token",
                "credential_kind": "bearer"
            }))
            .unwrap(),
        ),
        discovery: None,
        instance_rules: None,
        timeout_ms: None,
        auto_sync_models: None,
        lifecycle: Default::default(),
        marked_faulty: false,
    };
    {
        let mut snapshot = fixture.runtime.snapshot.lock().await;
        snapshot.settings_revision = 12;
        snapshot.providers = vec![provider_public_view(&disabled)];
    }

    let response = fixture
        .service
        .handle_list_providers(
            ProviderListRequest::new(Some(
                buckyos_api::ai_methods::CHAT_COMPLETIONS_CREATE.to_string(),
            )),
            RPCContext::default(),
        )
        .await
        .unwrap();

    assert_eq!(response.settings_revision, 12);
    assert_eq!(response.providers.len(), 1);
    assert_eq!(
        response.providers[0].provider_instance_name,
        "disabled-provider"
    );
    assert_eq!(
        response.providers[0].inventory.state,
        ProviderInstanceInventoryState::Disabled
    );
    assert_eq!(
        response.providers[0].health.state,
        ProviderInstanceHealthState::Disabled
    );
    let wire = serde_json::to_string(&response).unwrap();
    assert!(!wire.contains("must-not-leak"));
    assert!(!wire.contains("credential_ref"));
    assert!(!wire.contains("inline-secret://"));
}

#[tokio::test]
async fn routing_update_validates_cas_weights_and_provider_references() {
    let fixture = fixture(false);
    fixture
        .service
        .handle_add_provider(provider_add(), RPCContext::default())
        .await
        .unwrap();
    {
        let current = fixture.settings.value.lock().await.clone();
        let mut settings = current.settings.as_ref().clone();
        settings.routing = Some(buckyos_api::AiccRouteOverlay {
            global_exact_model_weights: BTreeMap::from([("keep@me".to_string(), 2.0)]),
            ..Default::default()
        });
        *fixture.settings.value.lock().await =
            SettingsDocument::new(current.revision, settings).unwrap();
    }

    let response = fixture
        .service
        .handle_update_routing(
            RoutingUpdateRequest::new(5, BTreeMap::from([("primary".to_string(), 0.25)])),
            RPCContext::default(),
        )
        .await
        .unwrap();
    assert_eq!(response.settings_revision, 6);
    assert_eq!(response.routing.provider_weights["primary"], 0.25);
    assert_eq!(response.routing.global_exact_model_weights["keep@me"], 2.0);
    assert_eq!(fixture.settings.writes.load(Ordering::SeqCst), 2);
    assert_eq!(fixture.runtime.publishes.load(Ordering::SeqCst), 2);

    let read = fixture
        .service
        .handle_get_routing(RoutingGetRequest::new(), RPCContext::default())
        .await
        .unwrap();
    assert_eq!(read.settings_revision, 6);
    assert_eq!(read.routing, response.routing);

    let unknown = fixture
        .service
        .handle_update_routing(
            RoutingUpdateRequest::new(6, BTreeMap::from([("missing".to_string(), 1.0)])),
            RPCContext::default(),
        )
        .await
        .unwrap_err();
    assert_eq!(
        AiccError::from_krpc_error(&unknown).unwrap().code,
        buckyos_api::AiccErrorCode::InvalidRequest
    );

    for weight in [-0.1, f64::NAN] {
        let invalid = fixture
            .service
            .handle_update_routing(
                RoutingUpdateRequest::new(6, BTreeMap::from([("primary".to_string(), weight)])),
                RPCContext::default(),
            )
            .await
            .unwrap_err();
        assert_eq!(
            AiccError::from_krpc_error(&invalid).unwrap().code,
            buckyos_api::AiccErrorCode::InvalidRequest
        );
    }

    let conflict = fixture
        .service
        .handle_update_routing(
            RoutingUpdateRequest::new(5, BTreeMap::new()),
            RPCContext::default(),
        )
        .await
        .unwrap_err();
    let conflict = AiccError::from_krpc_error(&conflict).unwrap();
    assert_eq!(
        conflict.code,
        buckyos_api::AiccErrorCode::SettingsRevisionConflict
    );
    assert_eq!(
        conflict.details,
        Some(json!({
            "expected_revision": 5,
            "actual_revision": 6
        }))
    );
    assert_eq!(fixture.settings.writes.load(Ordering::SeqCst), 2);
    assert_eq!(fixture.runtime.publishes.load(Ordering::SeqCst), 2);

    fixture
        .service
        .handle_delete_provider(ProviderDeleteRequest::new("primary"), RPCContext::default())
        .await
        .unwrap();
    assert!(fixture
        .settings
        .value
        .lock()
        .await
        .settings
        .routing
        .as_ref()
        .unwrap()
        .provider_weights
        .is_empty());
}

fn builtin_tree(inventories: &[ModelProviderInventory]) -> ModelRegistry {
    assemble_registry(
        &crate::model::llm_tests::builtin_catalog(),
        inventories,
        None,
    )
    .unwrap()
}

#[test]
fn model_catalog_preserves_known_models_and_specs_without_providers() {
    let catalog = crate::model::llm_tests::builtin_catalog();
    let view = model_catalog_json(&catalog, &builtin_tree(&[]), &[]);
    let vendors = view["vendors"].as_array().unwrap();
    assert_eq!(vendors.len(), catalog.model_drivers().count());
    for vendor in vendors {
        let driver = catalog
            .model_driver(vendor["id"].as_str().unwrap())
            .unwrap();
        assert_eq!(
            vendor["specs"].as_array().unwrap().len(),
            driver.specs.len()
        );
        assert_eq!(
            vendor["models"].as_array().unwrap().len(),
            driver
                .models
                .iter()
                .filter(|model| catalog
                    .resolve_model(&driver.model_driver_id, &model.id)
                    .unwrap()
                    .semantics
                    .exclude
                    != Some(true))
                .count()
        );
        for model in vendor["models"].as_array().unwrap() {
            assert_eq!(model["providers"], json!([]));
            assert!(model["metadata"]["api_types"].is_array());
        }
        for member in vendor["specs"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|spec| spec["members"].as_array().unwrap())
        {
            assert_eq!(member["weight"], member["default_weight"]);
            assert_eq!(member["active"], false);
        }
    }
    let qwen = vendors
        .iter()
        .find(|vendor| vendor["id"] == "qwen")
        .unwrap();
    let model = qwen["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|model| model["id"] == "qwen3.5-27b")
        .unwrap();
    assert_eq!(model["metadata"]["local_deployable"], true);
    for model_id in ["qwen3.8-flash", "qwen3.7-plus"] {
        let model = qwen["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|model| model["id"] == model_id)
            .unwrap();
        assert_eq!(
            model["metadata"]["api_types"],
            json!(["llm", "vision.caption", "vision.ocr"])
        );
    }
    for model_id in ["qwen3.8-max", "qwen3.8-omni-flash"] {
        let model = qwen["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|model| model["id"] == model_id)
            .unwrap();
        assert_eq!(
            model["metadata"]["api_types"],
            json!(["llm", "vision.caption"])
        );
    }
}

#[test]
fn model_catalog_joins_canonical_identity_deduplicates_variants_and_tracks_local_providers() {
    let catalog = crate::model::llm_tests::builtin_catalog();
    let registry = builtin_tree(&[
        crate::model::llm_tests::inventory(
            "openai",
            "gpt-5.5",
            "aliased-cloud-model",
            "cloud",
            &["medium", "high"],
        ),
        crate::model::llm_tests::inventory(
            "openai",
            "gpt-5.5",
            "aliased-local-model",
            "local",
            &["medium"],
        ),
    ]);
    let mut cloud = provider_public_view(&sn_provider(
        "cloud",
        json!({"mode": "api_key", "credential_ref": "inline-secret://cloud/api_token", "credential_kind": "bearer"}),
    ));
    let mut local = provider_public_view(&sn_provider(
        "local",
        json!({"mode": "api_key", "credential_ref": "inline-secret://local/api_token", "credential_kind": "bearer"}),
    ));
    local.provider_type = ProviderInstanceType::LocalInference;
    let model_in = |view: &Value| {
        view["vendors"]
            .as_array()
            .unwrap()
            .iter()
            .find(|vendor| vendor["id"] == "openai")
            .unwrap()["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|model| model["id"] == "gpt-5.5")
            .unwrap()
            .clone()
    };
    let view = model_catalog_json(&catalog, &registry, &[cloud.clone(), local.clone()]);
    let model = model_in(&view);
    let providers = model["providers"].as_array().unwrap();
    assert_eq!(providers.len(), 2);
    assert_eq!(providers[0]["id"], "cloud");
    assert_eq!(providers[0]["local"], false);
    assert!(providers[0]["exact_models"].as_array().unwrap().len() > 1);
    assert_eq!(providers[1]["local"], true);
    cloud.enabled = false;
    let view = model_catalog_json(&catalog, &registry, &[cloud, local]);
    assert_eq!(model_in(&view)["providers"].as_array().unwrap().len(), 1);
    assert_eq!(model_in(&view)["providers"][0]["id"], "local");
    assert_eq!(
        model_in(&model_catalog_json(&catalog, &builtin_tree(&[]), &[]))["providers"],
        json!([])
    );
}

#[test]
fn builtin_logical_definitions_make_llm_chat_routable_without_routing_config() {
    let inventory = crate::model::llm_tests::inventory(
        "openai",
        "gpt-5.5",
        "channel-gpt",
        "primary",
        &["medium"],
    );
    let registry = builtin_tree(&[inventory]);
    let candidates = registry
        .resolve_candidates("llm.chat", buckyos_api::ApiType::Llm)
        .unwrap();
    assert_eq!(candidates.candidates.len(), 1);
    assert_eq!(
        candidates.candidates[0].model.exact_model.as_str(),
        "channel-gpt:reasoning-medium@primary"
    );
    assert_eq!(
        candidates.candidates[0].paths[0].logical_paths,
        vec!["llm.chat", "llm.gpt-standard", "llm.gpt-5-5:medium"]
    );
}

#[test]
fn builtin_logical_definitions_make_llm_chat_routable_with_glm_only() {
    let inventory =
        crate::model::llm_tests::inventory("glm", "glm-5.3", "glm-channel", "glm-main", &["max"]);
    let registry = builtin_tree(&[inventory]);
    let candidates = registry
        .resolve_candidates("llm.chat", buckyos_api::ApiType::Llm)
        .unwrap();
    assert_eq!(candidates.candidates.len(), 1);
    assert_eq!(
        candidates.candidates[0].model.exact_model.as_str(),
        "glm-channel:reasoning-max@glm-main"
    );
    let directory = model_directory_json(&registry);
    assert_eq!(
        dir_item(&directory, "llm.chat", "glm_standard")["target"],
        "llm.glm-standard"
    );
    assert!(directory.get("llm.deepseek-flash").is_some());
    assert!(directory.get("llm.doubao-lite").is_some());
}

#[tokio::test]
async fn sn_discovered_models_populate_catalog_and_builtin_llm_tasks() {
    use crate::provider::{DiscoveredModel, InventoryBuilder, ModelAvailability};
    use crate::runtime::ModelRegistryAssembler;

    let catalog = crate::settings::MetadataSources {
        builtin: crate::settings::load_builtin_metadata().unwrap(),
        ..Default::default()
    }
    .build_snapshot(
        crate::settings::BUILTIN_CATALOG_REVISION_SEQ,
        &Default::default(),
    )
    .unwrap();
    let providers = builtin_provider_registry(&catalog).unwrap();
    let profile = providers
        .profiles()
        .find(|profile| profile.provider_profile_id == "sn")
        .unwrap();
    let config = ProviderInstanceConfig {
        provider_instance_name: "sn-token".into(),
        provider_profile_id: "sn".into(),
        protocol_adapter_id: "sn-openai".into(),
        protocol_clients: Vec::new(),
        base_url: "https://sn.example/api/v1/ai".into(),
        operation_base_urls: BTreeMap::new(),
        credential: CredentialReference {
            reference: "secret://sn-token".into(),
        },
        credential_kind: Some(CredentialKind::Bearer),
        provider_rules_id: Some("sn".into()),
        region: None,
        workspace: None,
        account: None,
        request_timeout: Duration::from_secs(30),
        auto_sync_models: true,
        instance_rules: None,
    };
    let ids = [
        "glm-5",
        "glm-5.3",
        "kimi-k3",
        "qwen3.6-plus",
        "qwen3.7-plus",
        "qwen3.8-max-0902",
    ];
    let inventory = InventoryBuilder::build(
        profile,
        &config,
        ProviderDiscoverySnapshot {
            revision: None,
            discovered_at_ms: 1,
            health: ProviderHealthState::Healthy,
            models: ids
                .into_iter()
                .map(|id| DiscoveredModel {
                    match_id: None,
                    provider_model_id: id.into(),
                    api_types: None,
                    supported_features: None,
                    unsupported_features: BTreeSet::new(),
                    identity: None,
                    variants: None,
                    remote_methods: Some(BTreeSet::from(["responses.create".into()])),
                    availability: ModelAvailability::Available,
                    deprecated: false,
                    pricing: None,
                    video: None,
                    max_context_tokens: None,
                })
                .collect(),
        },
        &catalog,
        &providers.codecs(),
    )
    .unwrap();
    assert_eq!(inventory.models.len(), ids.len());
    assert!(inventory.unmatched_models.is_empty());
    assert_eq!(inventory.unavailable_presets.len(), 1);
    assert_eq!(
        inventory.unavailable_presets[0].provider_model_id,
        "qwen3.8-max-0902"
    );
    assert_eq!(inventory.unavailable_presets[0].effort, "none");
    let registry = ServiceModelAssembler {
        system: None,
        events: None,
    }
    .build(catalog.clone(), vec![inventory.as_model_inventory()])
    .await
    .unwrap();
    let directory = model_directory_json(&registry);
    let provider = provider_public_view(&sn_provider(
        "sn-token",
        json!({"mode": "api_key", "credential_ref": "secret://sn-token", "credential_kind": "bearer"}),
    ));
    let view = model_catalog_json(&catalog, &registry, &[provider]);
    for model in &inventory.models {
        let llm = catalog
            .llm_model(&model.model_driver_id, &model.origin_model_id)
            .unwrap();
        let exact = format!(
            "{}:{}@sn-token",
            model.provider_model_id,
            llm.semantics.default_effort.variant().unwrap()
        );
        assert!(registry.exact_model(&exact).is_some(), "{exact}");
        assert!(directory[&llm.family]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["target"] == exact));
        for (spec, effort, _) in llm.semantics.spec_bindings() {
            if !model
                .variants
                .iter()
                .any(|variant| effort.variant().as_ref() == Some(&variant.name))
            {
                continue;
            }
            let target = format!("{}:{}", llm.family, effort.as_str());
            assert!(directory[format!("llm.{spec}")]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["target"] == target));
        }
        let vendor = view["vendors"]
            .as_array()
            .unwrap()
            .iter()
            .find(|vendor| vendor["id"] == model.model_driver_id)
            .unwrap();
        let entry = vendor["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == model.origin_model_id)
            .unwrap();
        assert_eq!(entry["providers"][0]["id"], "sn-token");
        assert!(entry["providers"][0]["exact_models"]
            .as_array()
            .unwrap()
            .contains(&json!(exact)));
    }
    for (path, expected) in [
        ("llm.chat", &["qwen3.7-plus:reasoning-thinking@sn-token"][..]),
        // Kimi's flagship and Qwen Max share the global default of plan.
        (
            "llm.plan",
            &[
                "kimi-k3:reasoning-max@sn-token",
                "qwen3.8-max-0902:reasoning-xhigh@sn-token",
            ][..],
        ),
        ("llm.code", &["kimi-k3:reasoning-max@sn-token"][..]),
    ] {
        let mut candidates = registry
            .resolve_candidates(path, buckyos_api::ApiType::Llm)
            .unwrap()
            .candidates
            .into_iter()
            .map(|candidate| candidate.model.exact_model.to_string())
            .collect::<Vec<_>>();
        candidates.sort();
        assert_eq!(candidates, expected, "{path}");
    }
}

#[tokio::test]
async fn llama_cpp_refresh_updates_both_model_views_when_only_the_slot_window_changes() {
    use buckyos_api::{AiccListView, ApiType, RdbBackend};

    struct Inputs(Arc<CatalogSnapshot>);
    #[async_trait]
    impl crate::settings::RuntimeInputs for Inputs {
        async fn load_catalog(&self) -> Result<Arc<CatalogSnapshot>, crate::error::SettingsError> {
            Ok(self.0.clone())
        }

        async fn reload_local(&self) -> Result<(), crate::error::SettingsError> {
            Ok(())
        }
    }

    let window = Arc::new(AtomicU64::new(32_768));
    let reported_window = window.clone();
    let app = axum::Router::new().route(
        "/v1/models",
        axum::routing::get(move || {
            let n_ctx = reported_window.load(Ordering::SeqCst);
            async move {
                axum::Json(json!({"object":"list","data":[{
                    "id":"qwen3.5-4b","object":"model","owned_by":"llamacpp",
                    "meta":{"n_ctx":n_ctx,"n_ctx_train":262144}
                }]}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let settings = serde_json::from_value(json!({
        "providers": [{
            "provider_instance_name":"local", "provider_type":"local_inference",
            "provider_profile_id":"llama-cpp", "base_url":base_url, "credentials":{}
        }]
    }))
    .unwrap();
    let storage = Arc::new(
        AiccStorage::open("sqlite::memory:", RdbBackend::Sqlite)
            .await
            .unwrap(),
    );
    let runtime = RuntimeState::bootstrap(
        SettingsDocument::new(1, settings).unwrap(),
        Arc::new(Inputs(crate::catalog::preinstalled_catalog())),
        Arc::new(ServiceRuntimeFactory::new(
            storage.clone(),
            Default::default(),
        )),
    )
    .await
    .unwrap();
    let mut service = fixture(false).service;
    service.authorizer = Arc::new(FakeAuthorizer {
        deny: false,
        tenant: "tenant-a",
        user_type: buckyos_api::UserType::Admin,
        calls: Mutex::new(Vec::new()),
    });
    service.runtime = Arc::new(RuntimeServiceAdapter::new(
        runtime.clone(),
        builtin_provider_codecs().unwrap(),
        storage,
    ));
    let mut previous = None;
    let mut previous_generation = 0;
    for (reported, expected) in [
        (32768, Some(32768)),
        (16384, Some(16384)),
        (0, None),
        (524288, Some(262144)),
    ] {
        window.store(reported, Ordering::SeqCst);
        let snapshot = runtime.refresh_provider("local").await.unwrap();
        assert!(snapshot.generation > previous_generation);
        previous_generation = snapshot.generation;
        let vision = snapshot
            .models
            .resolve_candidates("llm.vision", ApiType::Llm);
        assert_eq!(
            vision.is_ok_and(|resolved| !resolved.candidates.is_empty()),
            expected.is_some_and(|limit| limit >= 32768)
        );
        let mut revision = None;
        for view in [AiccListView::Manage, AiccListView::Use] {
            let listed = service
                .handle_list_models(
                    ListModelsRequest { view: Some(view) },
                    RPCContext::default(),
                )
                .await
                .unwrap();
            let models = listed["models"].as_array().unwrap();
            assert!(!models.is_empty());
            for model in models {
                let caps = &model["capabilities"];
                assert_eq!(
                    caps.get("max_context_tokens"),
                    expected.map(Value::from).as_ref()
                );
                if let Some(limit) = expected {
                    assert_eq!(caps["max_output_tokens"], limit.min(65536));
                }
                let current = &model["inventory_revision"];
                assert!(current.is_string());
                assert_eq!(revision.get_or_insert_with(|| current.clone()), current);
            }
        }
        assert_ne!(revision, previous);
        previous = revision;
    }
    runtime.shutdown().await;
    server.abort();
}

#[test]
fn buckyos_local_qwen_keeps_its_served_window_and_both_reasoning_presets() {
    use crate::provider::{DiscoveredModel, InventoryBuilder, ModelAvailability};

    let catalog = crate::settings::MetadataSources {
        builtin: crate::settings::load_builtin_metadata().unwrap(),
        ..Default::default()
    }
    .build_snapshot(
        crate::settings::BUILTIN_CATALOG_REVISION_SEQ,
        &Default::default(),
    )
    .unwrap();
    let providers = builtin_provider_registry(&catalog).unwrap();
    let profile = providers
        .profiles()
        .find(|profile| profile.provider_profile_id == "buckyos-local")
        .unwrap();
    let config = ProviderInstanceConfig {
        provider_instance_name: "local".into(),
        provider_profile_id: "buckyos-local".into(),
        protocol_adapter_id: "openai-chat-completions".into(),
        protocol_clients: Vec::new(),
        base_url: "http://127.0.0.1:3180/kapi/local-models/v1".into(),
        operation_base_urls: BTreeMap::new(),
        credential: CredentialReference {
            reference: "secret://local".into(),
        },
        credential_kind: Some(CredentialKind::Bearer),
        provider_rules_id: Some("buckyos-local".into()),
        region: None,
        workspace: None,
        account: None,
        request_timeout: Duration::from_secs(900),
        auto_sync_models: true,
        instance_rules: None,
    };
    let registry = |window: u64| {
        let inventory = InventoryBuilder::build(
            profile,
            &config,
            ProviderDiscoverySnapshot {
                revision: None,
                discovered_at_ms: 1,
                health: ProviderHealthState::Healthy,
                models: vec![DiscoveredModel {
                    match_id: None,
                    provider_model_id: "qwen3.5-4b".into(),
                    api_types: None,
                    supported_features: None,
                    unsupported_features: BTreeSet::new(),
                    identity: None,
                    variants: None,
                    remote_methods: None,
                    availability: ModelAvailability::Available,
                    deprecated: false,
                    pricing: None,
                    video: None,
                    max_context_tokens: Some(window),
                }],
            },
            &catalog,
            &providers.codecs(),
        )
        .unwrap();
        assert!(inventory.unmatched_models.is_empty());
        assert!(inventory.unavailable_presets.is_empty());
        let model = &inventory.models[0];
        assert_eq!(model.capabilities["max_context_tokens"], window);
        assert_eq!(model.capabilities["max_output_tokens"], window);
        crate::service::builtin_registry_for_test(&catalog, &[inventory.as_model_inventory()])
    };
    let routes = |registry: &crate::model::ModelRegistry| {
        [
            ("llm.fallback", buckyos_api::ApiType::Llm),
            ("llm.find", buckyos_api::ApiType::Llm),
            ("llm.summarize", buckyos_api::ApiType::Llm),
            ("llm.swift", buckyos_api::ApiType::Llm),
            ("llm.translate", buckyos_api::ApiType::Llm),
            ("llm.vision", buckyos_api::ApiType::Llm),
            ("llm.media", buckyos_api::ApiType::Llm),
            ("vision.caption", buckyos_api::ApiType::VisionCaption),
        ]
        .into_iter()
        .filter_map(|(path, api_type)| {
            let candidates = registry.resolve_candidates(path, api_type).ok()?;
            let exact = candidates
                .candidates
                .into_iter()
                .map(|candidate| candidate.model.exact_model.to_string())
                .collect::<Vec<_>>();
            (!exact.is_empty()).then(|| format!("{path} -> {}", exact.join(",")))
        })
        .collect::<Vec<_>>()
    };

    let served = registry(16384);
    let mut exact = served
        .model_views()
        .into_iter()
        .map(|view| view.exact_model)
        .collect::<Vec<_>>();
    exact.sort();
    assert_eq!(
        exact,
        [
            "qwen3.5-4b:reasoning-none@local",
            "qwen3.5-4b:reasoning-thinking@local",
            "qwen3.5-4b@local",
        ]
    );
    // llm.vision and llm.media ask for a 32K window.
    assert_eq!(
        routes(&served),
        [
            "llm.fallback -> qwen3.5-4b:reasoning-thinking@local",
            "llm.find -> qwen3.5-4b:reasoning-thinking@local",
            "llm.summarize -> qwen3.5-4b:reasoning-thinking@local",
            "llm.swift -> qwen3.5-4b:reasoning-none@local",
            "llm.translate -> qwen3.5-4b:reasoning-thinking@local",
            "vision.caption -> qwen3.5-4b:reasoning-thinking@local",
        ]
    );
    let routes = routes(&registry(32768));
    assert!(routes.contains(&"llm.vision -> qwen3.5-4b:reasoning-thinking@local".to_owned()));
    assert!(routes.contains(&"llm.media -> qwen3.5-4b:reasoning-thinking@local".to_owned()));
}

#[test]
fn builtin_plan_and_code_prefer_openai_and_keep_other_vendors_available() {
    let registry = builtin_tree(&[
        crate::model::llm_tests::inventory("openai", "gpt-6-astra", "astra", "astra", &["xhigh"]),
        crate::model::llm_tests::inventory(
            "openai",
            "gpt-6.1-sol",
            "sol",
            "sol",
            &["medium", "high", "xhigh"],
        ),
        crate::model::llm_tests::inventory(
            "claude",
            "claude-fable-5-1",
            "fable",
            "fable",
            &["high"],
        ),
        crate::model::llm_tests::inventory("claude", "claude-opus-5-5", "opus", "opus", &["high"]),
    ]);
    for (path, expected) in [
        (
            "llm.plan",
            &[
                "astra:reasoning-xhigh@astra",
                "sol:reasoning-high@sol",
                "fable:reasoning-high@fable",
                "opus:reasoning-high@opus",
                "sol:reasoning-medium@sol",
            ][..],
        ),
        (
            "llm.code",
            &[
                "sol:reasoning-high@sol",
                "sol:reasoning-xhigh@sol",
                "opus:reasoning-high@opus",
                "sol:reasoning-medium@sol",
            ][..],
        ),
    ] {
        let mut unavailable = Vec::new();
        for next in expected {
            let candidates = registry
                .resolve_available_candidates(
                    path,
                    buckyos_api::ApiType::Llm,
                    &mut |_, candidate| {
                        !unavailable.contains(&candidate.model.exact_model.as_str())
                    },
                )
                .unwrap();
            assert_eq!(candidates.candidates.len(), 1, "{path}: {next}");
            assert_eq!(
                candidates.candidates[0].model.exact_model.as_str(),
                *next,
                "{path}"
            );
            unavailable.push(*next);
        }
        let exhausted = registry
            .resolve_available_candidates(path, buckyos_api::ApiType::Llm, &mut |_, candidate| {
                !unavailable.contains(&candidate.model.exact_model.as_str())
            })
            .unwrap();
        // The registry has no fallback chain: an exhausted usecase is empty.
        assert_eq!(exhausted.resolved_logical_path, path, "{path}");
        assert!(exhausted.candidates.is_empty(), "{path}");
        assert!(exhausted
            .candidates
            .iter()
            .all(|candidate| !unavailable.contains(&candidate.model.exact_model.as_str())));
        let all = registry
            .model_views()
            .into_iter()
            .map(|model| model.exact_model)
            .collect::<Vec<_>>();
        assert!(registry
            .resolve_available_candidates(path, buckyos_api::ApiType::Llm, &mut |_, candidate| {
                !all.contains(&candidate.model.exact_model.to_string())
            })
            .unwrap()
            .candidates
            .is_empty());
    }
}

#[test]
fn builtin_logical_tree_rejects_custom_provider_auto_admission() {
    let mut inventory =
        crate::model::llm_tests::inventory("openai", "gpt-5.6-sol", "custom", "primary", &["high"]);
    inventory.models[0].origin_model_id = "unknown-llm".into();
    let catalog = crate::model::llm_tests::builtin_catalog();
    assert!(ModelRegistry::build(
        &catalog,
        &[inventory],
        default_logical_tree(&catalog).unwrap().definitions,
        RegistryLayers::default()
    )
    .is_err());
}

#[test]
fn builtin_logical_definitions_gate_specs_with_min_line_and_reject_old_mounts() {
    let nano =
        crate::model::llm_tests::inventory("openai", "gpt-5.6-luna", "nano", "primary", &["none"]);
    let mut planner = crate::model::llm_tests::inventory(
        "openai",
        "gpt-5.6-sol",
        "planner",
        "secondary",
        &["high"],
    );
    planner.models[0].capabilities.remove("tool_call");
    let registry = builtin_tree(&[nano, planner]);
    let candidates = registry
        .resolve_candidates("llm.plan", buckyos_api::ApiType::Llm)
        .unwrap();
    assert!(candidates.admissions.iter().any(|record| record.exact_model
        == "planner:reasoning-high@secondary"
        && !record.admitted
        && record.missing_requirements.contains(&"tool_call".into())));
    // The small model only serves llm.plan through the fallback LLM, which
    // the usecase table applies (routing/usecase.rs), not the registry.
    assert!(candidates.candidates.is_empty());
    assert!(!candidates
        .admissions
        .iter()
        .any(|record| record.exact_model.starts_with("nano")));
    let fallback = registry
        .resolve_candidates("llm.fallback", buckyos_api::ApiType::Llm)
        .unwrap();
    assert_eq!(
        fallback.candidates[0].paths[0].logical_paths,
        vec!["llm.fallback", "llm.gpt-nano", "llm.gpt-5-6-luna:none"]
    );
}

#[test]
fn builtin_logical_tree_is_not_an_inventory_snapshot() {
    let registry = builtin_tree(&[]);
    assert!(registry.model_views().is_empty());
    let directory = model_directory_json(&registry);
    let definitions = logical_definitions_json(&registry);
    for path in [
        "decision",
        "llm",
        "llm.chat",
        "llm.gpt-standard",
        "llm.kimi-code",
        "image.txt2img",
        "audio.tts",
        "video.generate",
        "video.edit",
    ] {
        assert!(directory.get(path).is_some(), "{path}");
        assert!(
            definitions
                .as_array()
                .unwrap()
                .iter()
                .any(|definition| definition["path"] == path),
            "{path}"
        );
    }
    assert_eq!(directory["llm.gpt-standard"], json!([]));
    assert!(directory.get("llm.missing").is_none());
    assert!(directory.get("llm.gpt-5-6-sol").is_none());
    assert_eq!(
        dir_item(&directory, "llm.chat", "qwen_plus")["target"],
        "llm.qwen-plus"
    );
    assert_eq!(dir_item(&directory, "llm.plan", "gpt_pro")["weight"], 4.8);
    assert_eq!(
        dir_item(&directory, "llm.plan", "gpt_max")["target"],
        "llm.gpt-max:xhigh"
    );
    for path in ["llm", "llm.fallback", "llm.gpt-standard"] {
        let set = registry
            .resolve_candidates(path, buckyos_api::ApiType::Llm)
            .unwrap();
        assert!(set.candidates.is_empty());
    }
    for path in llm_usecases() {
        let set = registry
            .resolve_candidates(&path, buckyos_api::ApiType::Llm)
            .unwrap();
        assert!(set.candidates.is_empty(), "{path}");
        assert_eq!(set.resolved_logical_path, path, "{path}");
    }
    let catalog = crate::model::llm_tests::builtin_catalog();
    assert_eq!(
        catalog
            .model_drivers()
            .map(|driver| driver.specs.len())
            .sum::<usize>(),
        59
    );
    // The directory carries every LLM item of the default tree unchanged.
    let tree = crate::model::llm_tests::builtin_logical_tree();
    let mut count = 0;
    for path in llm_usecases().into_iter().chain(["llm.fallback".to_owned()]) {
        let (namespace, task) = path.split_once('.').unwrap();
        for item in tree.overlay.logical_tree[namespace].children[task]
            .items
            .as_ref()
            .unwrap()
        {
            assert_eq!(
                dir_item(&directory, &path, &item.name)["target"],
                item.target.as_str(),
                "{path}/{}",
                item.name
            );
            assert_eq!(
                dir_item(&directory, &path, &item.name)["weight"],
                json!(item.weight),
                "{path}/{}",
                item.name
            );
            count += 1;
        }
    }
    assert_eq!(
        count,
        llm_usecases()
            .into_iter()
            .chain(["llm.fallback".to_owned()])
            .map(|path| directory[&path].as_array().unwrap().len())
            .sum::<usize>()
    );
    assert_eq!(count, 225);
    for driver in catalog.model_drivers() {
        for spec in &driver.specs {
            let path = format!("llm.{}", spec.id);
            assert!(directory.get(&path).is_some());
            assert!(
                spec.direct_only
                    || registry
                        .logical_model_views()
                        .iter()
                        .any(|node| node.items.iter().any(|item| item.target == path))
            );
        }
    }
    let mut reversed = crate::model::llm_tests::documents();
    reversed.reverse();
    for document in &mut reversed {
        document.models.reverse();
        document.specs.reverse();
    }
    let catalog = crate::catalog::CatalogSnapshot::build(
        100,
        crate::catalog::CatalogDocuments {
            model_drivers: reversed,
            logical_trees: vec![crate::model::llm_tests::builtin_logical_tree()],
            ..Default::default()
        },
        &Default::default(),
    )
    .unwrap();
    let second = assemble_registry(&catalog, &[], None).unwrap();
    assert_eq!(
        model_directory_json(&registry),
        model_directory_json(&second)
    );
    assert_eq!(
        logical_definitions_json(&registry),
        logical_definitions_json(&second)
    );
}

/// The usecases any capable LLM serves.
fn llm_usecases() -> Vec<String> {
    crate::model::llm_tests::builtin_logical_tree()
        .tasks
        .into_iter()
        .filter(|task| task.fallback_llm)
        .map(|task| task.path)
        .collect()
}

fn executable_spec_efforts(
    catalog: &crate::catalog::CatalogSnapshot,
    driver: &str,
    origin: &str,
) -> Vec<&'static str> {
    let specs = &catalog.model_driver(driver).unwrap().specs;
    let mut efforts = catalog
        .llm_model(driver, origin)
        .unwrap()
        .semantics
        .spec_bindings()
        .filter(|(spec, _, _)| {
            !specs
                .iter()
                .any(|declared| declared.id == *spec && declared.direct_only)
        })
        .map(|(_, effort, _)| effort)
        .collect::<Vec<_>>();
    efforts.sort();
    efforts.dedup();
    efforts.into_iter().map(|effort| effort.as_str()).collect()
}

fn single_llm_inventory(driver: &str, origin: &str, efforts: &[&str]) -> ModelProviderInventory {
    let variants = efforts
        .iter()
        .copied()
        .filter(|effort| *effort != "native")
        .collect::<Vec<_>>();
    crate::model::llm_tests::inventory(driver, origin, "single", "single", &variants)
}

#[test]
fn builtin_single_llm_serves_every_usecase_it_is_capable_of() {
    let catalog = crate::model::llm_tests::builtin_catalog();
    let usecases = llm_usecases();
    assert_eq!(usecases.len(), 12);
    let mut gaps = Vec::new();
    let mut checked = 0;
    for (driver, origin, _) in catalog.llm_models() {
        let efforts = executable_spec_efforts(&catalog, driver, origin);
        let isolated = catalog
            .llm_model(driver, origin)
            .unwrap()
            .semantics
            .spec_bindings()
            .map(|(_, effort, _)| effort.as_str())
            .collect::<Vec<_>>();
        let registry = builtin_tree(&[single_llm_inventory(
            driver,
            origin,
            if efforts.is_empty() {
                &isolated
            } else {
                &efforts
            },
        )]);
        // With the fallback LLM on, a usecase without its own model is
        // served by llm.fallback.
        let fallback = registry
            .resolve_candidates("llm.fallback", buckyos_api::ApiType::Llm)
            .unwrap();
        for usecase in usecases.iter().chain([&"llm.fallback".to_owned()]) {
            let own = registry
                .resolve_candidates(usecase, buckyos_api::ApiType::Llm)
                .unwrap();
            let set = if own.candidates.is_empty() {
                fallback.clone()
            } else {
                own.clone()
            };
            if efforts.is_empty() {
                if !set.candidates.is_empty() || !set.admissions.is_empty() {
                    gaps.push(format!(
                        "{driver}/{origin} direct_only leaked into {usecase}"
                    ));
                }
                continue;
            }
            checked += 1;
            let rejected = own
                .admissions
                .iter()
                .any(|record| !record.admitted && !record.missing_requirements.is_empty());
            if set.candidates.is_empty() && !rejected {
                gaps.push(format!("{driver}/{origin} unreachable from {usecase}"));
            }
            if set
                .candidates
                .iter()
                .any(|candidate| candidate.model.identity.origin_model_id != origin)
            {
                gaps.push(format!("{driver}/{origin} {usecase} picked another model"));
            }
        }
    }
    assert!(checked > 700, "{checked}");
    assert!(gaps.is_empty(), "{gaps:#?}");
}

#[test]
fn builtin_section_2_1_models_reach_every_usecase_alone() {
    for (driver, origin, effort, direct, fallback) in [
        (
            "openai",
            "gpt-5.5",
            "medium",
            &["llm.chat", "llm.plan", "llm.code", "llm.write", "llm.vision"][..],
            &[
                "llm.find",
                "llm.research",
                "llm.explore",
                "llm.translate",
                "llm.summarize",
                "llm.swift",
                "llm.media",
            ][..],
        ),
        (
            "claude",
            "claude-sonnet-5",
            "high",
            &[
                "llm.chat",
                "llm.plan",
                "llm.code",
                "llm.write",
                "llm.explore",
                "llm.vision",
                "llm.media",
            ][..],
            &[
                "llm.find",
                "llm.research",
                "llm.translate",
                "llm.summarize",
                "llm.swift",
            ][..],
        ),
        (
            "gemini",
            "gemini-3.8-flash",
            "high",
            &[
                "llm.chat",
                "llm.write",
                "llm.explore",
                "llm.translate",
                "llm.vision",
            ][..],
            // media takes Gemini Flash at :low, which this inventory lacks.
            &[
                "llm.plan",
                "llm.code",
                "llm.find",
                "llm.research",
                "llm.summarize",
                "llm.swift",
                "llm.media",
            ][..],
        ),
    ] {
        let registry = builtin_tree(&[single_llm_inventory(driver, origin, &[effort])]);
        let exact = format!("single:reasoning-{effort}@single");
        for path in direct {
            let set = registry
                .resolve_candidates(path, buckyos_api::ApiType::Llm)
                .unwrap();
            assert_eq!(set.candidates.len(), 1, "{origin} {path}");
            assert_eq!(set.candidates[0].model.exact_model.as_str(), exact);
            assert_eq!(set.scheduler_profile, registry_profile(&registry, path));
        }
        // These need the fallback LLM: the usecase itself has no model.
        for path in fallback {
            let set = registry
                .resolve_candidates(path, buckyos_api::ApiType::Llm)
                .unwrap();
            assert!(set.candidates.is_empty(), "{origin} {path}");
        }
        let set = registry
            .resolve_candidates("llm.fallback", buckyos_api::ApiType::Llm)
            .unwrap();
        assert_eq!(set.candidates.len(), 1, "{origin}");
        assert_eq!(set.candidates[0].model.exact_model.as_str(), exact);
    }
}

fn registry_profile(registry: &ModelRegistry, path: &str) -> buckyos_api::AiccSchedulerProfile {
    registry
        .logical_model_views()
        .into_iter()
        .find(|view| view.path == path)
        .and_then(|view| view.scheduler_profile)
        .unwrap()
}

#[test]
fn builtin_fallback_prefers_the_cheap_tier_and_keeps_existing_tiers() {
    let nano = single_llm_inventory("openai", "gpt-5.4-nano", &["none"]);
    let mut standard = single_llm_inventory("openai", "gpt-5.5", &["medium"]);
    standard.provider_instance_name = "standard".into();
    let mut pro = single_llm_inventory("openai", "gpt-5.5-pro", &["high"]);
    pro.provider_instance_name = "pro".into();
    let select = |inventories: &[ModelProviderInventory], path: &str| {
        builtin_tree(inventories)
            .resolve_candidates(path, buckyos_api::ApiType::Llm)
            .unwrap()
            .candidates
            .into_iter()
            .map(|candidate| candidate.model.exact_model.to_string())
            .collect::<Vec<_>>()
    };
    let all = [nano.clone(), standard.clone(), pro.clone()];
    assert_eq!(
        select(&all, "llm.fallback"),
        ["single:reasoning-none@single"]
    );
    // Summaries may use the nano line (batch work).
    assert_eq!(
        select(&all, "llm.summarize"),
        ["single:reasoning-none@single"]
    );
    // Usecases without a model of their own get nothing from the registry;
    // with the fallback LLM on they are served by llm.fallback above.
    assert!(select(&all, "llm.translate").is_empty());
    assert_eq!(select(&all, "llm.plan"), ["single:reasoning-high@pro"]);
    let without_cheap = [standard.clone(), pro.clone()];
    assert_eq!(
        select(&without_cheap, "llm.fallback"),
        ["single:reasoning-medium@standard"]
    );
    assert!(select(&without_cheap, "llm.swift").is_empty());
    assert_eq!(
        select(&[pro.clone()], "llm.fallback"),
        ["single:reasoning-high@pro"]
    );
    assert!(select(&[pro.clone()], "llm.translate").is_empty());
    let registry = builtin_tree(&[]);
    let set = registry
        .resolve_candidates("llm.swift", buckyos_api::ApiType::Llm)
        .unwrap();
    assert!(set.candidates.is_empty());
    assert!(!set
        .expansions
        .iter()
        .any(|step| step.logical_path == "llm.fallback"));
}

#[test]
fn builtin_fallback_keeps_usecase_requirements_and_explicit_isolation() {
    let text_only = single_llm_inventory("deepseek", "deepseek-v4-pro", &["high"]);
    let registry = builtin_tree(&[text_only]);
    let vision = registry
        .resolve_candidates("llm.vision", buckyos_api::ApiType::Llm)
        .unwrap();
    assert!(vision.candidates.is_empty());
    assert!(vision.admissions.iter().all(
        |record| !record.admitted && record.missing_requirements.contains(&"vision".to_owned())
    ));
    assert!(registry
        .resolve_candidates("llm.chat", buckyos_api::ApiType::Llm)
        .unwrap()
        .candidates
        .is_empty());
    assert_eq!(
        registry
            .resolve_candidates("llm.fallback", buckyos_api::ApiType::Llm)
            .unwrap()
            .candidates
            .len(),
        1
    );

    let mut no_schema = single_llm_inventory("openai", "gpt-5.4-nano", &["none"]);
    no_schema.models[0].capabilities.remove("json_schema");
    let registry = builtin_tree(&[no_schema]);
    for path in ["llm.plan", "llm.code"] {
        let set = registry
            .resolve_candidates(path, buckyos_api::ApiType::Llm)
            .unwrap();
        assert!(set.candidates.is_empty(), "{path}");
    }
    // The fallback LLM carries only the request's own requirements: a
    // request that needs JSON Schema filters the model out there.
    assert_eq!(
        registry
            .resolve_candidates("llm.fallback", buckyos_api::ApiType::Llm)
            .unwrap()
            .candidates
            .len(),
        1
    );

    let registry = builtin_tree(&[single_llm_inventory("openai", "gpt-5.4-nano", &["none"])]);
    for overlay in [
        json!({"logical_tree": {"llm.plan": {"items": [{"name": "gpt_pro", "target": "llm.gpt-pro", "weight": 1.0}]}}}),
        json!({"logical_tree": {"llm.fallback": {"items": []}}}),
    ] {
        let overlay: buckyos_api::AiccRouteOverlay = serde_json::from_value(overlay).unwrap();
        assert!(registry
            .with_overlay(&overlay)
            .unwrap()
            .resolve_candidates("llm.plan", buckyos_api::ApiType::Llm)
            .unwrap()
            .candidates
            .is_empty());
    }
    let weight_only: buckyos_api::AiccRouteOverlay = serde_json::from_value(json!({
        "logical_tree": {"llm.plan": {"item_overrides": {"gpt_pro": {"weight": 5.0}}}}
    }))
    .unwrap();
    assert_eq!(
        registry
            .with_overlay(&weight_only)
            .unwrap()
            .resolve_candidates("llm.plan", buckyos_api::ApiType::Llm)
            .unwrap()
            .candidates
            .len(),
        0
    );
    for path in ["llm.gpt-mini", "llm.gpt-5-6-luna", "llm.gpt-5-4-nano:low"] {
        let set = registry
            .resolve_candidates(path, buckyos_api::ApiType::Llm)
            .unwrap();
        assert!(set.candidates.is_empty(), "{path}");
    }
    let direct_only: buckyos_api::AiccRouteOverlay = serde_json::from_value(json!({
        "logical_tree": {"llm.fallback": {"items": [{"name": "glm_x", "target": "llm.glm-x", "weight": 1.0}]}}
    }))
    .unwrap();
    assert!(registry.with_overlay(&direct_only).is_err());
    let catalog = crate::model::llm_tests::builtin_catalog();
    let directory = model_directory_json(&registry);
    for item in directory["llm.fallback"].as_array().unwrap() {
        let spec = item["target"]
            .as_str()
            .unwrap()
            .strip_prefix("llm.")
            .unwrap();
        assert!(catalog
            .model_drivers()
            .flat_map(|driver| &driver.specs)
            .any(|declared| declared.id == spec && !declared.direct_only));
    }
}

#[tokio::test]
async fn service_assembler_builds_with_only_builtin_model_metadata() {
    use crate::runtime::ModelRegistryAssembler;
    let assembler = ServiceModelAssembler {
        system: None,
        events: None,
    };
    let registry = assembler
        .build(Arc::new(crate::model::llm_tests::builtin_catalog()), vec![])
        .await
        .unwrap();
    assert_eq!(
        model_directory_json(&registry),
        model_directory_json(&builtin_tree(&[]))
    );
}

#[test]
fn provider_advanced_update_roundtrips_and_can_clear_channel_rules() {
    let mut provider = sn_provider(
        "primary",
        json!({"mode":"api_key", "credential_ref":"test"}),
    );
    let mut request = ProviderUpdateRequest::new("primary", 5);
    request.provider_rules_id = Some("sn".into());
    let mut rules = buckyos_api::ProviderInstanceRules::default();
    rules
        .model_driver_overrides
        .insert("alias".into(), "qwen/qwen3.7-plus".into());
    rules.server_default_routes.insert(
        "alias".into(),
        std::collections::BTreeSet::from(["llm.chat".into()]),
    );
    request.instance_rules = Some(rules.clone());
    let restored =
        ProviderUpdateRequest::from_json(serde_json::to_value(request).unwrap()).unwrap();
    apply_provider_update(&mut provider, restored);
    assert_eq!(provider.provider_rules_id.as_deref(), Some("sn"));
    assert_eq!(provider.instance_rules, Some(rules));
    let mut clear = ProviderUpdateRequest::new("primary", 5);
    clear.provider_rules_id = Some(String::new());
    apply_provider_update(&mut provider, clear);
    assert!(provider.provider_rules_id.is_none());
    assert!(provider.instance_rules.is_some());
}

#[tokio::test]
async fn update_and_delete_use_revision_cas_without_exposing_credentials() {
    let fixture = fixture(false);
    fixture
        .service
        .handle_add_provider(provider_add(), RPCContext::default())
        .await
        .unwrap();

    let mut update = ProviderUpdateRequest::new("primary", 5);
    update.base_url = Some("https://api.updated.example/v1".to_string());
    update.credential = Some(
        serde_json::from_value(json!({"api_token": {"inline_secret": "replacement-secret"}}))
            .unwrap(),
    );
    let response = fixture
        .service
        .handle_update_provider(update, RPCContext::default())
        .await
        .unwrap();
    assert_eq!(response.settings_revision, 6);
    assert!(!serde_json::to_string(&response)
        .unwrap()
        .contains("replacement-secret"));
    assert_eq!(fixture.settings.writes.load(Ordering::SeqCst), 2);

    let stale = ProviderUpdateRequest::new("primary", 5);
    let conflict = fixture
        .service
        .handle_update_provider(stale, RPCContext::default())
        .await
        .unwrap_err();
    let conflict = AiccError::from_krpc_error(&conflict).unwrap();
    assert_eq!(
        conflict.code,
        buckyos_api::AiccErrorCode::SettingsRevisionConflict
    );
    assert_eq!(
        conflict.details,
        Some(json!({
            "expected_revision": 5,
            "actual_revision": 6
        }))
    );
    assert_eq!(fixture.settings.writes.load(Ordering::SeqCst), 2);

    let deleted = fixture
        .service
        .handle_delete_provider(ProviderDeleteRequest::new("primary"), RPCContext::default())
        .await
        .unwrap();
    assert_eq!(deleted.settings_revision, Some(7));
    assert_eq!(fixture.settings.writes.load(Ordering::SeqCst), 3);
    assert!(fixture
        .settings
        .value
        .lock()
        .await
        .settings
        .providers
        .is_empty());
}

#[tokio::test]
async fn dynamic_login_sn_provider_cannot_be_deleted() {
    let fixture = fixture(false);
    {
        let current = fixture.settings.value.lock().await.clone();
        let mut settings = current.settings.as_ref().clone();
        settings.providers = vec![sn_provider(
            "sn-ai-provider-default",
            json!({
                "mode": "dynamic_login",
                "login_profile": "sn-router",
                "login_endpoint": "https://sn.buckyos.ai/kapi/sn"
            }),
        )];
        *fixture.settings.value.lock().await =
            SettingsDocument::new(current.revision, settings).unwrap();
    }

    let error = fixture
        .service
        .handle_delete_provider(
            ProviderDeleteRequest::new("sn-ai-provider-default"),
            RPCContext::default(),
        )
        .await
        .unwrap_err();
    assert_eq!(
        AiccError::from_krpc_error(&error).unwrap().code,
        buckyos_api::AiccErrorCode::InvalidRequest
    );
    assert_eq!(fixture.settings.writes.load(Ordering::SeqCst), 0);
    assert_eq!(
        fixture.settings.value.lock().await.settings.providers.len(),
        1
    );
}

#[tokio::test]
async fn api_key_sn_provider_can_be_deleted() {
    let fixture = fixture(false);
    {
        let current = fixture.settings.value.lock().await.clone();
        let mut settings = current.settings.as_ref().clone();
        settings.providers = vec![sn_provider(
            "sn-router-api-key",
            json!({
                "mode": "api_key",
                "credential_ref": "inline-secret://sn-router-api-key/api_token",
                "credential_kind": "bearer"
            }),
        )];
        *fixture.settings.value.lock().await =
            SettingsDocument::new(current.revision, settings).unwrap();
    }

    let deleted = fixture
        .service
        .handle_delete_provider(
            ProviderDeleteRequest::new("sn-router-api-key"),
            RPCContext::default(),
        )
        .await
        .unwrap();
    assert_eq!(deleted.settings_revision, Some(5));
    assert_eq!(fixture.settings.writes.load(Ordering::SeqCst), 1);
    assert!(fixture
        .settings
        .value
        .lock()
        .await
        .settings
        .providers
        .is_empty());
}

#[tokio::test]
async fn management_reads_and_krpc_dispatch_use_one_runtime_view() {
    let fixture = fixture(false);
    {
        let mut snapshot = fixture.runtime.snapshot.lock().await;
        snapshot.catalog_revision = 12;
        snapshot.inventory_revision = "generation-7".to_string();
        snapshot.models = json!({"models": [{"exact_model": "model-a@primary"}]});
        snapshot.providers = vec![provider_public_view(&ProviderSettings {
            provider_instance_name: "primary".to_string(),
            provider_type: ProviderInstanceType::CloudApi,
            provider_profile_id: "openai".to_string(),
            protocol_adapters: Vec::new(),
            base_url: "https://api.example/v1".to_string(),
            operation_base_urls: BTreeMap::new(),
            credentials: serde_json::from_value(
                json!({"api_token": {"inline_secret": "not-returned"}}),
            )
            .unwrap(),
            enabled: true,
            region: None,
            workspace: None,
            account: None,
            provider_rules_id: None,
            auth: None,
            discovery: None,
            instance_rules: None,
            timeout_ms: None,
            auto_sync_models: None,
            lifecycle: Default::default(),
            marked_faulty: false,
        })];
        snapshot
            .provider_health
            .insert("model-a@primary".to_string(), json!({"state": "available"}));
        snapshot.provider_catalog = ProviderCatalogResponse {
            generation: 12,
            providers: vec![buckyos_api::ProviderCatalogEntry {
                provider_profile_id: "openai".to_string(),
                display_name: "OpenAI".to_string(),
                base_url: "https://api.example/v1".to_string(),
                region_base_urls: BTreeMap::new(),
                operation_base_urls: BTreeMap::new(),
                protocol_adapter_id: "openai-responses".to_string(),
                extra_protocol_adapters: Vec::new(),
                state_namespace: None,
                discovery_behavior_id: "standard-models".to_string(),
                dynamic_login_behavior_id: None,
                connection_behavior_id: None,
                provider_rules_id: Some("openai".to_string()),
                rules_catalog: None,
                model_driver_overrides: BTreeMap::new(),
                ui_hints: BTreeMap::new(),
            }],
        };
    }

    let catalog = fixture
        .service
        .handle_provider_catalog(ProviderCatalogRequest::new(), RPCContext::default())
        .await
        .unwrap();
    assert_eq!(catalog.generation, 12);
    assert!(fixture
        .service
        .handle_list_protocol_adapters(ProtocolAdapterListRequest::new(), RPCContext::default(),)
        .await
        .unwrap()
        .adapters
        .is_empty());
    assert_eq!(
        fixture
            .service
            .handle_list_models(ListModelsRequest::new(), RPCContext::default())
            .await
            .unwrap()["models"][0]["exact_model"],
        "model-a@primary"
    );
    let providers = fixture
        .service
        .handle_list_providers(
            ProviderListRequest::new(Some(
                buckyos_api::ai_methods::CHAT_COMPLETIONS_CREATE.to_string(),
            )),
            RPCContext::default(),
        )
        .await
        .unwrap();
    assert_eq!(providers.providers.len(), 1);
    assert_eq!(providers.settings_revision, 4);
    assert_eq!(providers.inventory_revision, "generation-7");
    assert_eq!(
        fixture
            .service
            .handle_provider_health(
                ProviderHealthRequest::new("model-a@primary"),
                RPCContext::default(),
            )
            .await
            .unwrap()
            .health["state"],
        "available"
    );

    let server = AiccServerHandler::new(fixture.service);
    let response = server
        .handle_rpc_call(
            RPCRequest {
                method: buckyos_api::ai_methods::MODELS_LIST.to_string(),
                params: json!({}),
                seq: 17,
                token: Some("caller-token".to_string()),
                trace_id: Some("management-dispatch".to_string()),
            },
            "127.0.0.1".parse().unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.seq, 17);
}

#[tokio::test]
async fn reload_publishes_current_settings_without_persisting() {
    let fixture = fixture(false);
    let response = fixture
        .service
        .handle_reload_settings(ServiceReloadSettingsRequest::new(), RPCContext::default())
        .await
        .unwrap();
    assert!(response.ok);
    assert_eq!(response.settings_revision, 4);
    assert_eq!(fixture.settings.writes.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.runtime.publishes.load(Ordering::SeqCst), 1);
    assert_eq!(
        fixture.settings.tokens.lock().await.as_slice(),
        ["caller-token"]
    );
}

/// The scheduler writes the settings too (it keeps the managed SN Provider
/// current): the service finds that by asking, and loads them without a
/// restart.
#[tokio::test]
async fn settings_another_writer_changed_are_loaded_on_the_next_look() {
    let fixture = fixture(false);
    let look = || fixture.service.load_stored_settings("service-token", true);

    // Nothing changed: nothing is loaded.
    assert_eq!(look().await.unwrap(), None);
    assert_eq!(fixture.runtime.publishes.load(Ordering::SeqCst), 0);

    *fixture.settings.value.lock().await =
        SettingsDocument::new(9, AiccSettings::default()).unwrap();
    assert_eq!(look().await.unwrap(), Some(9));
    assert_eq!(fixture.runtime.snapshot.lock().await.settings_revision, 9);
    assert_eq!(fixture.runtime.publishes.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.settings.writes.load(Ordering::SeqCst), 0);

    // Loaded once.
    assert_eq!(look().await.unwrap(), None);
    assert_eq!(fixture.runtime.publishes.load(Ordering::SeqCst), 1);
    assert!(fixture
        .settings
        .tokens
        .lock()
        .await
        .iter()
        .all(|token| token == "service-token"));
}

#[test]
fn task_manager_errors_are_redacted() {
    let error = task_manager_error(
        "runner_complete task_id=t-secret",
        RPCErrors::ReasonError("upstream response contained top-secret".to_string()),
    );
    assert_eq!(error.message, "TaskMgr operation failed");
    assert!(!format!("{error:?}").contains("top-secret"));
}

#[test]
fn task_manager_payload_and_transport_errors_are_classified_without_leaking_details() {
    let oversized = task_manager_error(
        "runner_complete task_id=t-secret",
        RPCErrors::ReasonError("rpc call error: 413 Payload Too Large".to_string()),
    );
    assert_eq!(
        oversized.message,
        "TaskMgr rejected an oversized AICC result"
    );
    assert!(!oversized.retriable);

    let unavailable = task_manager_error(
        "runner_complete task_id=t-secret",
        RPCErrors::S2sTransientError("top-secret transport detail".to_string()),
    );
    assert_eq!(unavailable.message, "TaskMgr is temporarily unavailable");
    assert!(unavailable.retriable);
    assert!(!format!("{unavailable:?}").contains("top-secret"));
}

#[test]
fn inline_artifact_replacement_updates_nested_output_values() {
    let old = buckyos_api::ResourceRef::base64("image/png".to_string(), "cG5n".to_string());
    let new = buckyos_api::ResourceRef::url(
        "https://example.invalid/image.png".to_string(),
        Some("image/png".to_string()),
    );
    let mut value = json!({
        "images": [old],
        "nested": {
            "resource": old
        }
    });

    replace_resource_ref_value(&mut value, &old, &new).unwrap();

    assert_eq!(value["images"][0]["kind"], "url");
    assert_eq!(value["nested"]["resource"]["kind"], "url");
    assert!(!value.to_string().contains("cG5n"));
}

#[test]
fn inline_artifact_collection_finds_nested_base64_resources() {
    let mut found = Vec::new();
    collect_inline_base64_resource_refs(
        &json!({
            "image": {"kind":"base64","mime":"image/png","data_base64":"cG5n"},
            "text": "keep"
        }),
        &mut found,
    );
    assert_eq!(found.len(), 1);
    assert!(matches!(
        &found[0],
        buckyos_api::ResourceRef::Base64 { mime, .. } if mime == "image/png"
    ));
}

#[test]
fn materialized_output_rejects_known_payload_leaks_outside_resource_refs() {
    let named = buckyos_api::ResourceRef::NamedObject {
        obj_id: ndn_lib::ObjId::new("cyfile:010203").unwrap(),
    };
    let output = ProtocolOutput {
        value: json!({
            "image": named,
            "provider_states": [{"value": {"result": "cG5n"}}]
        }),
        usage: None,
        artifacts: Vec::new(),
    };
    let error = assert_materialized_output_has_no_inline_payloads(&output, &["cG5n".to_string()])
        .unwrap_err();
    assert!(error
        .message
        .contains("retained an inline artifact payload"));
}

#[test]
fn unavailable_provider_quota_is_unknown_and_exhausted_is_preserved() {
    let unsupported = ProviderQuotaObservation {
        state: ProviderQuotaObservationState::Unsupported,
        remaining_request_units: None,
        remaining_cost: None,
        reset_at_ms: None,
        observed_at_ms: 1,
        source: "unsupported".to_string(),
    };
    assert_eq!(
        provider_quota(Some(&unsupported)).state,
        Some(QuotaState::Unknown)
    );
    assert_eq!(provider_quota(None).state, Some(QuotaState::Unknown));

    let exhausted = ProviderQuotaObservation {
        state: ProviderQuotaObservationState::Exhausted,
        remaining_request_units: Some(0),
        remaining_cost: None,
        reset_at_ms: None,
        observed_at_ms: 1,
        source: "provider-api".to_string(),
    };
    assert_eq!(
        provider_quota(Some(&exhausted)).state,
        Some(QuotaState::Exhausted)
    );
}

#[tokio::test]
async fn model_metadata_sources_replace_whole_documents_and_publish_trees_atomically() {
    use crate::catalog::{CatalogBuildOptions, CatalogKind};
    use crate::error::{RuntimeError, SettingsError};
    use crate::runtime::{
        ConvergenceTrigger, ModelRegistryAssembler, PreparedRuntime, RuntimeBackend,
        RuntimeFactory, RuntimePreparedState, RuntimeProviderRegistry, RuntimeState,
    };
    use crate::settings::{
        AiccSettings, MetadataFile, MetadataSource, MetadataSources, RuntimeInputs,
        SettingsDocument,
    };

    struct Inputs {
        target: AtomicUsize,
        sources: Mutex<MetadataSources>,
    }
    #[async_trait]
    impl RuntimeInputs for Inputs {
        async fn load_catalog(&self) -> Result<Arc<CatalogSnapshot>, SettingsError> {
            let seq = self.target.load(Ordering::SeqCst) as u64;
            self.sources
                .lock()
                .await
                .clone()
                .build_snapshot(seq, &CatalogBuildOptions::default())
        }
        async fn reload_local(&self) -> Result<(), SettingsError> {
            Ok(())
        }
    }
    struct MetadataOnlyBackend;
    #[async_trait]
    impl RuntimeBackend for MetadataOnlyBackend {
        async fn refresh_provider(&self, _: &str) -> Result<bool, RuntimeError> {
            unreachable!()
        }
        async fn converge(
            &self,
            catalog: Arc<CatalogSnapshot>,
            _: u64,
            _: ConvergenceTrigger,
        ) -> Result<RuntimePreparedState, RuntimeError> {
            let models = ServiceModelAssembler {
                system: None,
                events: None,
            }
            .build(catalog.clone(), vec![])
            .await?;
            Ok(RuntimePreparedState {
                catalog,
                models,
                providers: Arc::new(RuntimeProviderRegistry::default()),
                provider_metadata: BTreeMap::new(),
                changed: true,
            })
        }
        async fn shutdown(&self) {}
    }
    #[async_trait]
    impl RuntimeFactory for MetadataOnlyBackend {
        async fn prepare(
            &self,
            _: Arc<AiccSettings>,
            catalog: Arc<CatalogSnapshot>,
            seq: u64,
        ) -> Result<PreparedRuntime, RuntimeError> {
            let state = self
                .converge(catalog, seq, ConvergenceTrigger::Inference)
                .await?;
            Ok(PreparedRuntime {
                backend: Arc::new(Self),
                state,
            })
        }
    }
    let file = |source, value: &Value| {
        MetadataFile::parse(
            source,
            CatalogKind::ModelDriver,
            serde_json::to_vec(value).unwrap(),
        )
        .unwrap()
    };
    let base_seq = crate::settings::BUILTIN_CATALOG_REVISION_SEQ as usize;
    let mut document = crate::model::llm_tests::openai_document_without_prices();
    let inputs = Arc::new(Inputs {
        target: AtomicUsize::new(base_seq),
        sources: Mutex::new(MetadataSources {
            builtin: crate::model::llm_tests::documents()
                .iter()
                .map(|document| {
                    file(
                        MetadataSource::Builtin,
                        &serde_json::to_value(document).unwrap(),
                    )
                })
                .chain([MetadataFile::parse(
                    MetadataSource::Builtin,
                    CatalogKind::LogicalTree,
                    serde_json::to_vec(&crate::model::llm_tests::builtin_logical_tree()).unwrap(),
                )
                .unwrap()])
                .collect(),
            ..Default::default()
        }),
    });
    let runtime = RuntimeState::bootstrap(
        SettingsDocument::new(1, AiccSettings::default()).unwrap(),
        inputs.clone(),
        Arc::new(MetadataOnlyBackend),
    )
    .await
    .unwrap();
    let initial = runtime.capture().await;
    assert!(initial.models.model_views().is_empty());
    for (seq, source, marker) in [
        (base_seq + 2, MetadataSource::Local, "local"),
        (base_seq + 3, MetadataSource::SystemConfig, "system"),
    ] {
        document["defaults"] = json!({"parameter_scale": marker});
        document["models"]
            .as_array_mut()
            .unwrap()
            .retain(|model| model["id"] != "gpt-5.6-sol");
        let mut sources = inputs.sources.lock().await;
        let target = match source {
            MetadataSource::Local => &mut sources.local,
            _ => &mut sources.system_config,
        };
        *target = vec![file(source, &document)];
        drop(sources);
        inputs.target.store(seq, Ordering::SeqCst);
        let snapshot = runtime.before_inference().await.unwrap();
        assert_eq!(
            snapshot
                .catalog
                .model_driver("openai")
                .unwrap()
                .defaults
                .parameter_scale
                .as_deref(),
            Some(marker)
        );
        assert!(snapshot
            .catalog
            .llm_model("openai", "gpt-5.6-sol")
            .is_none());
        assert!(snapshot.catalog.llm_model("glm", "glm-5.3").is_some());
        assert!(model_directory_json(&snapshot.models)
            .get("llm.gpt-pro")
            .is_some());
        assert_eq!(snapshot.metadata_target_seq, seq as u64);
    }
    let last_good = runtime.capture().await;
    for spec in document["specs"].as_array_mut().unwrap() {
        if spec["id"] == "gpt-pro" {
            spec["id"] = json!("gpt-renamed");
            spec["direct_only"] = json!(true);
        }
    }
    for model in document["models"].as_array_mut().unwrap() {
        if model["llm"]["spec"] == "gpt-pro" {
            model["llm"]["spec"] = json!("gpt-renamed");
        }
        if let Some(bindings) = model
            .pointer_mut("/llm/additional_specs")
            .and_then(Value::as_array_mut)
        {
            for binding in bindings {
                if binding["spec"] == "gpt-pro" {
                    binding["spec"] = json!("gpt-renamed");
                }
            }
        }
    }
    inputs.sources.lock().await.system_config = vec![file(MetadataSource::SystemConfig, &document)];
    inputs.target.store(base_seq + 4, Ordering::SeqCst);
    // The default tree still names llm.gpt-pro: those items are left out
    // (and reported), the tree does not stop the update.
    let renamed = runtime.before_inference().await.unwrap();
    assert!(!Arc::ptr_eq(&last_good, &renamed));
    let directory = model_directory_json(&renamed.models);
    assert!(directory.get("llm.gpt-renamed").is_some());
    assert!(directory.get("llm.gpt-pro").is_none());
    assert!(directory["llm.plan"]
        .as_array()
        .unwrap()
        .iter()
        .all(|item| item["target"] != "llm.gpt-pro"));
    assert!(model_directory_json(&initial.models)
        .get("llm.gpt-pro")
        .is_some());
    let last_good = renamed;
    document["models"][0]["llm"]["spec"] = json!("missing");
    inputs.sources.lock().await.system_config = vec![file(MetadataSource::SystemConfig, &document)];
    assert!(runtime.before_inference().await.is_err());
    assert!(Arc::ptr_eq(&last_good, &runtime.capture().await));
}

#[test]
fn non_llm_tasks_use_explicit_spec_links_and_require_the_requested_api() {
    let mut inventory =
        crate::model::llm_tests::inventory("openai", "gpt-5.6-sol", "sol", "a", &["high"]);
    inventory.models[0]
        .api_types
        .push(buckyos_api::ApiType::ImageTextToImage);
    let registry = builtin_tree(&[inventory]);
    assert_eq!(
        registry
            .resolve_candidates("image.txt2img", buckyos_api::ApiType::ImageTextToImage)
            .unwrap()
            .candidates
            .len(),
        0
    );
    assert!(registry
        .resolve_candidates("image.img2img", buckyos_api::ApiType::ImageImageToImage)
        .unwrap()
        .candidates
        .is_empty());
    assert!(registry
        .resolve_candidates("vision.detect", buckyos_api::ApiType::VisionDetect)
        .unwrap()
        .candidates
        .is_empty());
    let mut image = crate::model::llm_tests::inventory("openai", "gpt-image-2", "image", "b", &[]);
    image.models[0].api_types = vec![buckyos_api::ApiType::ImageTextToImage];
    image.models[0].logical_mounts = vec!["image.txt2img.gpt-image-2".into()];
    let registry = builtin_tree(&[image]);
    assert_eq!(
        registry
            .resolve_candidates(
                "image.txt2img.gpt-image-2",
                buckyos_api::ApiType::ImageTextToImage
            )
            .unwrap()
            .candidates
            .len(),
        1
    );
    assert!(registry
        .resolve_candidates("llm.chat", buckyos_api::ApiType::Llm)
        .unwrap()
        .candidates
        .is_empty());
}

#[test]
fn deepseek_flash_vision_apis_are_explicitly_routable() {
    let mut inventory = crate::model::llm_tests::inventory(
        "deepseek",
        "deepseek-v4.1-flash",
        "deepseek-flash",
        "deepseek-main",
        &["high"],
    );
    inventory.models[0].api_types.extend([
        buckyos_api::ApiType::VisionOcr,
        buckyos_api::ApiType::VisionCaption,
    ]);
    let registry = builtin_tree(&[inventory]);
    for (logical_model, api_type) in [
        ("vision.ocr", buckyos_api::ApiType::VisionOcr),
        ("vision.caption", buckyos_api::ApiType::VisionCaption),
    ] {
        let candidates = registry
            .resolve_candidates(logical_model, api_type)
            .unwrap();
        assert_eq!(candidates.candidates.len(), 1, "{logical_model}");
        assert_eq!(
            candidates.candidates[0].model.exact_model.as_str(),
            "deepseek-flash:reasoning-high@deepseek-main"
        );
        assert!(candidates.candidates[0].paths.iter().any(|path| {
            path.logical_paths
                .iter()
                .any(|logical_path| logical_path == "llm.deepseek-flash")
        }));
    }
}

#[test]
fn audio_caption_resolves_only_to_models_that_declare_it() {
    use buckyos_api::ApiType;
    // Only a speech recognizer: describing music has no candidate.
    let mut asr = crate::model::llm_tests::inventory(
        "deepseek",
        "deepseek-v4.1-flash",
        "deepseek-flash",
        "asr-main",
        &[],
    );
    asr.models[0].api_types = vec![ApiType::AudioSpeechRecognition];
    asr.models[0].logical_mounts = vec!["audio.asr".into()];
    let registry = builtin_tree(&[asr.clone()]);
    assert!(registry
        .resolve_candidates("audio.caption", ApiType::AudioCaption)
        .unwrap()
        .candidates
        .is_empty());
    assert_eq!(
        registry
            .resolve_candidates("audio.asr", ApiType::AudioSpeechRecognition)
            .unwrap()
            .candidates
            .len(),
        1
    );

    let mut caption = crate::model::llm_tests::inventory(
        "deepseek",
        "deepseek-v4.1-flash",
        "deepseek-flash",
        "caption-main",
        &[],
    );
    caption.models[0].api_types = vec![ApiType::AudioCaption];
    caption.models[0].logical_mounts = vec!["audio.caption".into()];
    let registry = builtin_tree(&[asr, caption]);
    let candidates = registry
        .resolve_candidates("audio.caption", ApiType::AudioCaption)
        .unwrap()
        .candidates;
    assert_eq!(candidates.len(), 1);
    assert_eq!(
        candidates[0].model.exact_model.as_str(),
        "deepseek-flash@caption-main"
    );
}

#[test]
fn media_family_preferences_remain_static_and_cannot_be_bypassed_by_auto_mounts() {
    let empty = builtin_tree(&[]);
    let directory = model_directory_json(&empty);
    let mut media_count = 0;
    for task in ["image.txt2img", "image.img2img", "video.generate"] {
        let entries = directory[task].as_array().unwrap();
        media_count += entries.len();
        assert!(entries.iter().all(|item| {
            item["target"]
                .as_str()
                .unwrap()
                .starts_with(&format!("{task}."))
        }));
    }
    assert_eq!(media_count, 43);
    let tree = crate::model::llm_tests::builtin_logical_tree();
    let mut contract_count = 0;
    for task in ["image.txt2img", "image.img2img", "video.generate"] {
        let (namespace, name) = task.split_once('.').unwrap();
        for item in tree.overlay.logical_tree[namespace].children[name]
            .items
            .as_ref()
            .unwrap()
        {
            assert_eq!(
                dir_item(&directory, task, &item.name)["target"],
                item.target.as_str(),
                "{task}/{}",
                item.name
            );
            assert_eq!(
                dir_item(&directory, task, &item.name)["weight"],
                json!(item.weight),
                "{task}/{}",
                item.name
            );
            contract_count += 1;
        }
    }
    assert_eq!(contract_count, 43);

    assert_eq!(
        dir_item(&directory, "image.txt2img", "gpt_image")["weight"],
        json!(3.0)
    );
    assert_eq!(
        dir_item(&directory, "image.txt2img", "minimax")["weight"],
        json!(1.0)
    );
    assert_eq!(
        dir_item(&directory, "image.img2img", "minimax")["weight"],
        json!(1.0)
    );
    let mut model =
        crate::model::llm_tests::inventory("openai", "gpt-image-2", "image", "provider", &[]);
    model.models[0].api_types = vec![buckyos_api::ApiType::ImageTextToImage];
    model.models[0].logical_mounts = vec!["image.txt2img.gpt_image".into(), "image.txt2img".into()];
    let loaded = builtin_tree(&[model]);
    let candidates = loaded
        .resolve_candidates("image.txt2img", buckyos_api::ApiType::ImageTextToImage)
        .unwrap();
    assert_eq!(candidates.candidates.len(), 1);
    let loaded_directory = model_directory_json(&loaded);
    assert_eq!(
        loaded_directory["image.txt2img"],
        directory["image.txt2img"]
    );

    let mut minimax = crate::model::llm_tests::inventory(
        "minimax",
        "image-01",
        "image-01",
        "minimax-provider",
        &[],
    );
    minimax.models[0].api_types = vec![
        buckyos_api::ApiType::ImageTextToImage,
        buckyos_api::ApiType::ImageImageToImage,
    ];
    minimax.models[0].logical_mounts = vec![
        "image.txt2img.minimax".into(),
        "image.img2img.minimax".into(),
    ];
    let loaded = builtin_tree(&[minimax]);
    for (path, api_type) in [
        ("image.txt2img", buckyos_api::ApiType::ImageTextToImage),
        ("image.img2img", buckyos_api::ApiType::ImageImageToImage),
    ] {
        let candidates = loaded.resolve_candidates(path, api_type).unwrap();
        assert_eq!(candidates.candidates.len(), 1, "{path}");
        assert_eq!(
            candidates.candidates[0].model.exact_model.as_str(),
            "image-01@minimax-provider"
        );
    }
}

fn dir_item<'a>(directory: &'a Value, path: &str, name: &str) -> &'a Value {
    directory[path]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["name"] == name))
        .unwrap_or(&Value::Null)
}

#[tokio::test]
async fn provider_list_hides_editable_rule_catalogs_from_non_managers() {
    let fixture = fixture(false);
    let settings = sn_provider("custom-private", json!({"mode":"api_key","credential_ref":"api_token"}));
    let mut provider = provider_public_view(&settings);
    provider.provider_profile_id = "custom".into();
    provider.rules_catalog = Some(json!({"models":[{"id":"private-model"}]}));
    provider.discovered_model_ids.insert("private-model".into());
    provider.resolved_model_rules.insert("private-model".into(), json!({"operations":{"llm":"responses.create"}}));
    provider.instance_rules = Some(buckyos_api::ProviderInstanceRules {
        catalog: provider.rules_catalog.clone(),
        ..Default::default()
    });
    fixture.runtime.snapshot.lock().await.providers = vec![provider];
    let response = fixture.service.handle_list_providers(
        ProviderListRequest::new(None), RPCContext::default()
    ).await.unwrap();
    let provider = &response.providers[0];
    assert!(provider.rules_catalog.is_none());
    assert!(provider.resolved_model_rules.is_empty());
    assert!(provider.discovered_model_ids.is_empty());
    assert!(provider.instance_rules.is_none());
}

#[test]
fn protocol_adapter_views_export_the_runtime_default_operations() {
    let catalog = crate::model::llm_tests::builtin_catalog();
    let codecs = builtin_provider_registry(&catalog).unwrap().codecs();
    let view = protocol_adapter_response(&codecs);
    let openai = view.adapters.iter().find(|adapter| adapter.protocol_adapter_id == "openai-responses").unwrap();
    assert_eq!(openai.default_operations["image.txt2img"], "responses.create");
    assert_eq!(openai.default_operations["llm"], "responses.create");
    let images = view.adapters.iter().find(|adapter| adapter.protocol_adapter_id == "openai-images").unwrap();
    assert_eq!(images.default_operations["image.txt2img"], "images.generate");
    for adapter in view.adapters {
        for (api_type, operation) in adapter.default_operations {
            assert!(adapter.operations.iter().any(|item| item.operation_id == operation
                && item.api_types.iter().any(|kind| serde_json::to_value(kind).unwrap() == api_type)));
        }
    }
}

#[tokio::test]
async fn rule_preview_requires_settings_write_permission() {
    for denied in [false, true] {
        let fixture = fixture(denied);
        let result = fixture.service.handle_preview_provider_rules(ProviderRulesPreviewRequest {
            provider_instance_name: "custom-test".into(), rules_catalog: json!({}), model_ids: BTreeSet::new(),
        }, RPCContext::default()).await;
        assert_eq!(result.is_err(), denied);
        assert_eq!(fixture.authorizer.calls.lock().await.as_slice(), &[("write", RESOURCE_SETTINGS)]);
    }
}

mod body_limit {
    use super::*;
    use crate::execution::{canonical_body_fingerprint, task_request_view};

    fn body(bytes: impl Into<Bytes>) -> BoxBody<Bytes, ServerError> {
        BoxBody::new(http_body_util::Full::new(bytes.into()).map_err(|never| match never {}))
    }

    fn rpc_body(padding: usize) -> Vec<u8> {
        let mut request = RPCRequest::new(
            buckyos_api::ai_methods::CHAT_COMPLETIONS_CREATE,
            serde_json::json!({"exact_model": "model-a@primary", "pad": "p".repeat(padding)}),
        );
        request.token = Some("caller-token".to_string());
        serde_json::to_vec(&request).unwrap()
    }

    async fn serve(server: &AiccHttpServer, request: http::Request<BoxBody<Bytes, ServerError>>) -> (StatusCode, Bytes) {
        let response = server
            .serve_request(request, StreamInfo::new("127.0.0.1:12345".to_string()))
            .await
            .unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, bytes)
    }

    #[tokio::test]
    async fn serve_request_accepts_a_body_over_the_shared_default() {
        let fixture = fixture(false);
        let server = AiccHttpServer::new(fixture.service);
        let body_bytes = rpc_body(2 * 1024 * 1024);
        assert!(body_bytes.len() > buckyos_http_server::DEFAULT_MAX_RPC_BODY_SIZE);
        let request = http::Request::builder()
            .method("POST")
            .uri("http://localhost/kapi/aicc")
            .header(http::header::CONTENT_LENGTH, body_bytes.len())
            .body(body(body_bytes))
            .unwrap();
        let (status, bytes) = serve(&server, request).await;
        assert_ne!(status, StatusCode::PAYLOAD_TOO_LARGE);
        // The whole body was read and parsed: a JSON kRPC response (result
        // or structured error) came back instead of a transport-level text.
        let response: Value = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| panic!("not a kRPC response: {:?}", String::from_utf8_lossy(&bytes)));
        assert!(response.is_object(), "{response}");
        assert_ne!(response["code"], "parse_request_error", "{response}");
    }

    #[tokio::test]
    async fn serve_request_rejects_a_body_over_the_aicc_limit() {
        let fixture = fixture(false);
        let server = AiccHttpServer::new(fixture.service);
        let request = http::Request::builder()
            .method("POST")
            .uri("http://localhost/kapi/aicc")
            .header(http::header::CONTENT_LENGTH, AICC_MAX_RPC_BODY_SIZE + 1)
            .body(body(rpc_body(16)))
            .unwrap();
        let (status, bytes) = serve(&server, request).await;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(bytes, Bytes::from("Payload Too Large"));
        assert!(fixture.inference.calls.lock().await.is_empty());
    }

    fn assert_sensitive_task_input(method: &str, params: Value) {
        let call = AiccCall::from_method_and_params(method, params).unwrap();
        let body = call.to_params().unwrap();
        let fingerprint = canonical_body_fingerprint(&body).unwrap();
        let view = task_request_view(body.clone(), &fingerprint);
        assert_eq!(view, task_request_view(body.clone(), &fingerprint));
        let input = ports::task_input_json("tenant-a", Some("trace-9"), view);
        assert_eq!(
            input,
            json!({"request": {
                "version": 1, "tenant_id": "tenant-a", "trace_id": "trace-9",
                "request_summary": {
                    "reason": "sensitive", "bytes": serde_json::to_vec(&body).unwrap().len(),
                    "fingerprint": fingerprint,
                }
            }})
        );
        let task: buckyos_api::AiccComputeTaskData = serde_json::from_value(input).unwrap();
        assert!(task.request.request.is_none());
        assert!(task.request.request_summary.is_some());
    }

    #[test]
    fn sensitive_task_input_omits_media_and_all_other_parameters_at_any_size() {
        use buckyos_api::ai_methods;
        for (mime, data) in [
            ("image/jpeg", "/9j/2Q==".to_owned()),
            ("image/png", "iVBORw0KGgo=".to_owned()),
            ("image/png", "QUJD".repeat(70 * 1024)),
        ] {
            let image = json!({"kind": "base64", "mime": mime, "data_base64": data});
            assert_sensitive_task_input(
                ai_methods::HELPER_LLM_CHAT,
                json!({
                    "logical_model": "llm.vision",
                    "task_options": {"omit_input": false},
                    "messages": [{"role": "user", "content": [
                        {"type": "text", "text": "private prompt"},
                        {"type": "image", "source": image}
                    ]}]
                }),
            );
            assert_sensitive_task_input(
                ai_methods::VISION_CAPTION,
                json!({
                    "exact_model": "model-a@primary", "image": image, "style": "private style"
                }),
            );
        }
        assert_sensitive_task_input(
            ai_methods::VISION_CAPTION,
            json!({
                "exact_model": "model-a@primary",
                "image": {"kind": "url", "url": "https://example.invalid/image?sig=private"}
            }),
        );
    }

    #[test]
    fn task_input_omission_is_explicit_for_text_and_strictly_typed() {
        let method = buckyos_api::ai_methods::HELPER_TEXT_TO_IMAGE;
        let mut params = json!({
            "logical_model": "image.generate", "prompt": "private prompt",
            "task_options": {"parent_id": "task-1", "omit_input": true}
        });
        assert_sensitive_task_input(method, params.clone());
        params["task_options"]["omit_input"] = json!("true");
        assert!(AiccCall::from_method_and_params(method, params).is_err());
    }

    #[test]
    fn task_input_of_a_large_request_stays_under_task_mgr_limit() {
        let mut messages = Vec::new();
        for i in 0..40 {
            messages.push(serde_json::json!({"role": if i % 2 == 0 { "user" } else { "assistant" }, "content": "t".repeat(32 * 1024)}));
        }
        let canonical = serde_json::json!({"exact_model": "model-a@primary", "messages": messages, "tools": [{"name": "read_file"}]});
        assert!(serde_json::to_vec(&canonical).unwrap().len() > buckyos_http_server::DEFAULT_MAX_RPC_BODY_SIZE);
        let fingerprint = canonical_body_fingerprint(&canonical).unwrap();
        let input = ports::task_input_json("tenant-a", Some("trace-9"), task_request_view(canonical, &fingerprint));
        let serialized = serde_json::to_vec(&input).unwrap();
        assert!(serialized.len() < 4 * 1024, "task input is {} bytes", serialized.len());
        assert_eq!(input["request"]["version"], 1);
        assert_eq!(input["request"]["tenant_id"], "tenant-a");
        assert_eq!(input["request"]["trace_id"], "trace-9");
        assert!(input["request"].get("request").is_none());
        assert_eq!(input["request"]["request_summary"]["fingerprint"], fingerprint);
        assert_eq!(input["request"]["request_summary"]["messages"]["count"], 40);
        assert_eq!(input["request"]["request_summary"]["tools"], serde_json::json!(["read_file"]));
        let typed: buckyos_api::AiccComputeTaskData = serde_json::from_value(input["request"].clone()).map(|request| buckyos_api::AiccComputeTaskData { request, progress: None, result: None, error: None }).unwrap();
        assert!(typed.request.request.is_none());
        assert!(typed.request.request_summary.is_some());

        let small = serde_json::json!({"exact_model": "model-a@primary", "messages": [{"role": "user", "content": "hi"}]});
        let fingerprint = canonical_body_fingerprint(&small).unwrap();
        let input = ports::task_input_json("tenant-a", None, task_request_view(small.clone(), &fingerprint));
        assert_eq!(input["request"]["request"], small);
        assert!(input["request"].get("request_summary").is_none());
    }
}

/// A sub-account API Token of alice (an external caller).
struct ExternalAuthorizer;

#[async_trait]
impl ServiceAuthorizer for ExternalAuthorizer {
    async fn authorize(
        &self,
        _context: &RPCContext,
        _action: &'static str,
        _resource: &'static str,
    ) -> Result<AuthorizedCaller, RPCErrors> {
        Err(RPCErrors::NoPermission("management needs a session".to_string()))
    }

    async fn authorize_opened(
        &self,
        _context: &RPCContext,
        _action: &'static str,
        _resource: &'static str,
    ) -> Result<AuthorizedCaller, RPCErrors> {
        Ok(AuthorizedCaller {
            tenant_id: "alice".to_string(),
            user_id: "alice".to_string(),
            app_id: Some(identity::EXTERNAL_CALLER_APP.to_string()),
            token: "bkai_0123456789abcdef_00".to_string(),
            principal: CallerPrincipal::Account {
                user_type: buckyos_api::UserType::User,
                groups: Vec::new(),
                operator_id: Some("token:0123456789abcdef".to_string()),
                caller: identity::EXTERNAL_CALLER_APP.to_string(),
                mode: buckyos_api::AiccAttributionMode::Direct,
                run_ref: None,
            },
            external: Some(ExternalVia::ApiToken {
                token_id: "0123456789abcdef".to_string(),
            }),
        })
    }
}

/// Every model is visible and free.
struct FreePolicy;

#[async_trait]
impl PolicyPort for FreePolicy {
    async fn access(
        &self,
        _caller: &AuthorizedCaller,
        _inventory: &crate::policy::Inventory,
    ) -> Result<crate::policy::Access, RPCErrors> {
        Ok(crate::policy::Access::Unrestricted)
    }

    async fn model_prices(
        &self,
        _caller: &AuthorizedCaller,
        inventory: &crate::policy::Inventory,
    ) -> Result<BTreeMap<String, buckyos_api::ModelCreditPrice>, RPCErrors> {
        Ok(inventory
            .models()
            .map(|model| {
                (
                    model.exact_model.clone(),
                    buckyos_api::ModelCreditPrice {
                        state: buckyos_api::CreditPriceState::Free,
                        source: None,
                        entry_key: None,
                        pricing: None,
                        provider_cost_currency: None,
                        credit_rate: None,
                        provider_coefficient: 0.0,
                        model_coefficient: 1.0,
                    },
                )
            })
            .collect())
    }

    async fn handle(
        &self,
        _caller: &AuthorizedCaller,
        method: &str,
        _params: Value,
        _inventory: &crate::policy::Inventory,
    ) -> Result<Value, RPCErrors> {
        Ok(json!({"method": method}))
    }
}

fn view_entry(exact_model: &str, profile: &str) -> ProviderViewEntry {
    let (pmid, instance) = exact_model.rsplit_once('@').unwrap();
    ProviderViewEntry {
        provider_profile_id: profile.to_string(),
        available: true,
        exact_model: exact_model.to_string(),
        provider_instance_name: instance.to_string(),
        provider_model_id: pmid.to_string(),
        variant: None,
        model_driver_id: "openai".to_string(),
        origin_model_id: "gpt-5.1".to_string(),
        api_types: vec![buckyos_api::ApiType::Llm],
        operations: vec![buckyos_api::AiccProviderViewOperation {
            api_type: buckyos_api::ApiType::Llm,
            execution_modes: vec![buckyos_api::ProtocolExecutionMode::Immediate],
        }],
        capabilities: BTreeMap::new(),
        canonical_fields: BTreeMap::new(),
    }
}

async fn external_fixture(authorizer: Arc<dyn ServiceAuthorizer>) -> (AiccService, Arc<FakeInference>) {
    let runtime = FakeRuntime::new();
    {
        let mut snapshot = runtime.snapshot.lock().await;
        for (name, profile) in [("openai-main", "openai"), ("zone-b", "zone-aicc")] {
            let mut provider = sn_provider(name, json!({"mode": "api_key", "credential_ref": "api_token"}));
            provider.provider_profile_id = profile.to_string();
            snapshot.providers.push(provider_public_view(&provider));
        }
        snapshot.models = json!({"models": [
            {"exact_model": "gpt-5.1@openai-main", "provider_instance_name": "openai-main", "provider_model_id": "gpt-5.1"},
            {"exact_model": "openai-main/gpt-5.1@zone-b", "provider_instance_name": "zone-b", "provider_model_id": "openai-main/gpt-5.1"},
        ]});
        snapshot.provider_view = vec![
            view_entry("gpt-5.1@openai-main", "openai"),
            view_entry("openai-main/gpt-5.1@zone-b", "zone-aicc"),
        ];
    }
    let inference = Arc::new(FakeInference {
        calls: Mutex::new(Vec::new()),
        execution_modes: Mutex::new(Vec::new()),
    });
    let service = AiccService::new(
        authorizer,
        Arc::new(FakeSettingsStore::new()),
        Arc::new(SharedFakeRuntime(runtime)),
        Arc::new(FakeValidator {
            calls: AtomicUsize::new(0),
        }),
        Arc::new(FakeUsage {
            tenant: Mutex::new(None),
            usage_request: Mutex::new(None),
        }),
        Arc::new(FreePolicy),
        Arc::new(FakeMetadata),
    )
    .with_inference(inference.clone());
    (service, inference)
}

fn aicc_code(error: RPCErrors) -> AiccErrorCode {
    AiccError::from_krpc_error(&error).expect("AICC error").code
}

#[tokio::test]
async fn z1_external_callers_call_exact_models_only_and_never_stream() {
    let (service, inference) = external_fixture(Arc::new(ExternalAuthorizer)).await;
    let ctx = RPCContext::default;
    let error = service
        .handle_route_resolve(RouteResolveRequest::new(buckyos_api::ApiType::Llm, "llm.chat"), ctx())
        .await
        .unwrap_err();
    assert_eq!(aicc_code(error), AiccErrorCode::PolicyDenied);
    let error = service
        .handle_helper_llm_chat(LlmChatHelperRequest::new("llm.chat", Vec::new()), ctx())
        .await
        .unwrap_err();
    assert_eq!(aicc_code(error), AiccErrorCode::PolicyDenied);
    let mut streaming = LlmChatInvokeRequest::new("gpt-5.1@openai-main", Vec::new());
    streaming.execution_mode = buckyos_api::AiccExecutionMode::Stream;
    let error = service
        .handle_chat_completions_create(streaming, ctx())
        .await
        .unwrap_err();
    assert_eq!(aicc_code(error), AiccErrorCode::UnsupportedExecutionMode);
    service
        .handle_chat_completions_create(LlmChatInvokeRequest::new("gpt-5.1@openai-main", Vec::new()), ctx())
        .await
        .unwrap();
    assert_eq!(inference.calls.lock().await.len(), 1);

    for method in [
        buckyos_api::policy_methods::POLICY_EFFECTIVE,
        buckyos_api::policy_methods::PRICE_GET,
        buckyos_api::policy_methods::CREDIT_LEDGER_LIST,
    ] {
        let error = service.handle_policy_rpc(method, json!({}), ctx()).await.unwrap_err();
        assert_eq!(aicc_code(error), AiccErrorCode::PolicyDenied, "{method}");
    }
    for method in [
        buckyos_api::policy_methods::POLICY_STATUS,
        buckyos_api::policy_methods::CREDIT_ACCOUNT_GET,
    ] {
        service.handle_policy_rpc(method, json!({}), ctx()).await.unwrap();
    }
    let error = service
        .handle_api_token_rpc(buckyos_api::api_token_methods::API_TOKEN_LIST, json!({}), ctx())
        .await
        .unwrap_err();
    assert_eq!(aicc_code(error), AiccErrorCode::PolicyDenied);
    let error = service
        .handle_usecase_rpc(buckyos_api::routing_methods::ROUTING_USECASES, json!({}), ctx())
        .await
        .unwrap_err();
    assert_eq!(aicc_code(error), AiccErrorCode::PolicyDenied);
    assert!(service.handle_list_providers(ProviderListRequest::new(None), ctx()).await.is_err());
}

#[tokio::test]
async fn z1_provider_view_lists_usable_exact_models_and_never_chained_ones() {
    let (service, _) = external_fixture(Arc::new(ExternalAuthorizer)).await;
    let request = ListModelsRequest {
        view: Some(buckyos_api::AiccListView::Provider),
    };
    let view: buckyos_api::AiccProviderView = serde_json::from_value(
        service.handle_list_models(request.clone(), RPCContext::default()).await.unwrap(),
    )
    .unwrap();
    assert_eq!(view.contract_version, buckyos_api::AICC_CONTRACT_VERSION);
    assert_eq!(view.revision.len(), 32);
    assert_eq!(
        view.models.iter().map(|model| model.exact_model.as_str()).collect::<Vec<_>>(),
        ["gpt-5.1@openai-main"]
    );
    assert_eq!(view.models[0].credit_price.state, buckyos_api::CreditPriceState::Free);
    let again: buckyos_api::AiccProviderView = serde_json::from_value(
        service.handle_list_models(request, RPCContext::default()).await.unwrap(),
    )
    .unwrap();
    assert_eq!(again.revision, view.revision);
    let listed = service
        .handle_list_models(ListModelsRequest::new(), RPCContext::default())
        .await
        .unwrap();
    assert_eq!(
        listed["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|model| model["exact_model"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["gpt-5.1@openai-main"]
    );

    // An account of this Zone still sees the chained model in its own list.
    let local = Arc::new(FakeAuthorizer {
        deny: false,
        tenant: "tenant-a",
        user_type: buckyos_api::UserType::User,
        calls: Mutex::new(Vec::new()),
    });
    let (service, _) = external_fixture(local).await;
    let listed = service
        .handle_list_models(ListModelsRequest::new(), RPCContext::default())
        .await
        .unwrap();
    assert_eq!(listed["models"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn z4_contract_version_is_a_reserved_parameter() {
    let fixture = fixture(false);
    let server = AiccHttpServer::new(fixture.service);
    let mut params = serde_json::to_value(LlmChatInvokeRequest::new("model-a@primary", Vec::new())).unwrap();
    params[buckyos_api::AICC_CONTRACT_VERSION_PARAM] = json!(1);
    server
        .handle_rpc_call(
            RPCRequest {
                method: buckyos_api::ai_methods::CHAT_COMPLETIONS_CREATE.to_string(),
                params: params.clone(),
                seq: 1,
                token: Some("caller-token".to_string()),
                trace_id: None,
            },
            "127.0.0.1".parse().unwrap(),
        )
        .await
        .unwrap();
    params[buckyos_api::AICC_CONTRACT_VERSION_PARAM] = json!("one");
    assert!(server
        .handle_rpc_call(
            RPCRequest {
                method: buckyos_api::ai_methods::CHAT_COMPLETIONS_CREATE.to_string(),
                params,
                seq: 2,
                token: Some("caller-token".to_string()),
                trace_id: None,
            },
            "127.0.0.1".parse().unwrap(),
        )
        .await
        .is_err());
}

fn http_request(method: Method, path: &str, body: Value) -> http::Request<BoxBody<Bytes, ServerError>> {
    http::Request::builder()
        .method(method)
        .uri(path)
        .header(AUTHORIZATION, format!("Bearer bkai_0123456789abcdef_{}", "ab".repeat(32)))
        .header(CONTENT_TYPE, "application/json")
        .body(BoxBody::new(
            http_body_util::Full::new(Bytes::from(serde_json::to_vec(&body).unwrap()))
                .map_err(|never| match never {}),
        ))
        .unwrap()
}

async fn http_json(server: &AiccHttpServer, request: http::Request<BoxBody<Bytes, ServerError>>) -> (StatusCode, Value) {
    let response = server
        .serve_request(request, StreamInfo::new("127.0.0.1:9".to_string()))
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn z2_openai_endpoints_are_served_next_to_krpc() {
    let (service, inference) = external_fixture(Arc::new(ExternalAuthorizer)).await;
    let server = AiccHttpServer::new(service);
    let (status, body) = http_json(
        &server,
        http_request(Method::POST, "/kapi/aicc/openai/v1/chat/completions", json!({
            "model": "gpt-5.1@openai-main",
            "messages": [{"role": "user", "content": "hi"}]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["object"], "chat.completion");
    assert_eq!(body["model"], "gpt-5.1@openai-main");
    assert_eq!(inference.calls.lock().await[0].0, "chat.completions.create");

    let (status, body) = http_json(
        &server,
        http_request(Method::POST, "/kapi/aicc/openai/v1/chat/completions", json!({
            "model": "gpt-5.1@openai-main", "stream": true,
            "messages": [{"role": "user", "content": "hi"}]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["param"], "stream");

    let (status, body) = http_json(&server, http_request(Method::GET, "/kapi/aicc/openai/v1/models", Value::Null)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["data"].as_array().unwrap().iter().map(|model| model["id"].as_str().unwrap()).collect::<Vec<_>>(),
        ["gpt-5.1@openai-main"]
    );
    let (status, _) = http_json(&server, http_request(Method::GET, "/kapi/aicc/openai/v1/responses", Value::Null)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = http_json(&server, http_request(Method::GET, "/kapi/aicc/openai/v1/chat/completions", Value::Null)).await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn z2_anthropic_endpoints_take_x_api_key_and_answer_in_anthropic_form() {
    let (service, inference) = external_fixture(Arc::new(ExternalAuthorizer)).await;
    let server = AiccHttpServer::new(service);
    let anthropic = |method: Method, path: &str, body: Value| {
        let mut request = http_request(method, path, body);
        let key = request.headers_mut().remove(AUTHORIZATION).unwrap();
        let key = key.to_str().unwrap().trim_start_matches("Bearer ").to_string();
        request.headers_mut().insert("x-api-key", key.parse().unwrap());
        request.headers_mut().insert("anthropic-version", "2023-06-01".parse().unwrap());
        request
    };
    let (status, body) = http_json(
        &server,
        anthropic(Method::POST, "/kapi/aicc/anthropic/v1/messages?beta=true", json!({
            "model": "gpt-5.1@openai-main", "max_tokens": 64,
            "messages": [{"role": "user", "content": "hi"}]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["type"], "message");
    assert_eq!(body["model"], "gpt-5.1@openai-main");
    assert_eq!(inference.calls.lock().await[0].0, "chat.completions.create");

    let (status, body) = http_json(
        &server,
        anthropic(Method::POST, "/kapi/aicc/anthropic/v1/messages", json!({
            "model": "gpt-5.1@openai-main", "max_tokens": 64, "stream": true,
            "messages": [{"role": "user", "content": "hi"}]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["type"], "error");
    assert_eq!(body["error"]["type"], "invalid_request_error");

    let (status, body) = http_json(&server, anthropic(Method::GET, "/kapi/aicc/anthropic/v1/models", Value::Null)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["first_id"], "gpt-5.1@openai-main");
    let (status, body) = http_json(
        &server,
        anthropic(Method::POST, "/kapi/aicc/anthropic/v1/messages/count_tokens", Value::Null),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["type"], "not_found_error");
}

#[test]
fn z3_another_aicc_signed_in_across_zones_stays_deletable() {
    let auth = serde_json::from_value::<ProviderAuthSettings>(json!({
        "mode": "dynamic_login", "login_profile": "zone-aicc", "login_endpoint": "https://bob.example"
    }))
    .unwrap();
    let mut request = ProviderAddRequest::new(
        "zone-b",
        ProviderInstanceType::CloudApi,
        ZONE_AICC_PROVIDER_PROFILE_ID,
        "https://bob.example/kapi/aicc",
        BTreeMap::new(),
    );
    request.auth = Some(auth.clone());
    assert!(!provider_from_add(request).unwrap().lifecycle.non_deletable);
    let mut sn = ProviderAddRequest::new(
        "sn",
        ProviderInstanceType::CloudApi,
        "sn",
        "https://sn.buckyos.ai/api/v1/ai",
        BTreeMap::new(),
    );
    sn.auth = Some(auth);
    assert!(provider_from_add(sn).unwrap().lifecycle.non_deletable);
}

/// Z4-2, the upstream half: what `aicc-krpc` of contract version 1 sends
/// (`protocol/testdata/aicc_contract/v1/requests`) is accepted by this AICC
/// with the token it carries in `sys[1]`.
#[tokio::test]
async fn z4_contract_v1_requests_are_accepted_by_this_aicc() {
    let (service, inference) = external_fixture(Arc::new(ExternalAuthorizer)).await;
    let server = AiccHttpServer::new(service);
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/protocol/testdata/aicc_contract/v1/requests");
    let mut methods = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let mut golden: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        golden["sys"][1] = json!(format!("bkai_0123456789abcdef_{}", "ab".repeat(32)));
        let request: RPCRequest = serde_json::from_value(golden).unwrap();
        assert_eq!(request.token.as_deref().map(|token| token.starts_with("bkai_")), Some(true));
        let method = request.method.clone();
        server
            .handle_rpc_call(request, "127.0.0.1".parse().unwrap())
            .await
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        methods.push(method);
    }
    assert_eq!(methods.len(), 20);
    assert_eq!(inference.calls.lock().await.len(), 20);
}

/// Answers like an upstream AICC and records who called it.
struct UpstreamInference {
    calls: Mutex<Vec<(AuthorizedCaller, AiccCall)>>,
}

#[async_trait]
impl InferencePort for UpstreamInference {
    async fn resolve_route(
        &self,
        _caller: &AuthorizedCaller,
        _request: RouteResolveRequest,
    ) -> Result<RouteResolveResponse, RPCErrors> {
        Err(RPCErrors::ReasonError("not used".into()))
    }

    async fn preview_routes(
        &self,
        _caller: &AuthorizedCaller,
        _request: RoutingPreviewRequest,
    ) -> Result<RoutingPreviewResponse, RPCErrors> {
        Err(RPCErrors::ReasonError("not used".into()))
    }

    async fn invoke(&self, caller: &AuthorizedCaller, call: AiccCall) -> Result<Value, RPCErrors> {
        self.calls.lock().await.push((caller.clone(), call));
        Ok(json!({
            "task_id": "upstream-task-1",
            "status": "succeeded",
            "message": {"role": "assistant", "content": [{"type": "text", "text": "pong"}]},
            "finish_reason": "stop",
            "usage": {"input_tokens": 3, "output_tokens": 1, "total_tokens": 4,
                      "cost": {"amount": 0.25, "currency": "CREDIT"}},
            "cost": {"amount": 0.25, "currency": "CREDIT"},
            "event_ref": "event-1"
        }))
    }
}

struct PeersDirectory;

#[async_trait]
impl UserDirectory for PeersDirectory {
    async fn account(&self, _user_id: &str) -> Result<Option<identity::AccountFacts>, RPCErrors> {
        Ok(None)
    }
    async fn agent_owner(&self, _agent_did: &str) -> Result<Option<(String, String)>, RPCErrors> {
        Ok(None)
    }
    async fn accounts(&self) -> Result<Vec<identity::AccountFacts>, RPCErrors> {
        Ok(Vec::new())
    }
    async fn defined_groups(&self) -> Result<BTreeSet<String>, RPCErrors> {
        Ok(BTreeSet::from(["peers".to_string()]))
    }
    async fn user_apps(&self, _user_id: &str) -> Result<BTreeSet<String>, RPCErrors> {
        Ok(BTreeSet::new())
    }
}

/// §8 合同测试: this AICC as the upstream on a real local port (API Token
/// checked for real), and the downstream's `aicc-models` discovery and
/// `aicc-krpc` client talking to it over HTTP.
#[tokio::test]
async fn z3_a_downstream_aicc_lists_and_calls_an_upstream_aicc_over_http() {
    use crate::protocol::{
        CodecContext, CodecInput, CodecLimits, HttpTransport, HttpTransportConfig,
        ProtocolExecution, ResolvedCredential,
    };
    let catalog = crate::settings::MetadataSources {
        builtin: crate::settings::load_builtin_metadata().unwrap(),
        ..Default::default()
    }
    .build_snapshot(
        crate::settings::BUILTIN_CATALOG_REVISION_SEQ,
        &crate::catalog::CatalogBuildOptions::default(),
    )
    .unwrap();
    let (driver, model) = catalog
        .llm_models()
        .map(|(driver, model, _)| (driver.to_string(), model.to_string()))
        .next()
        .unwrap();

    // Upstream: a group token of `peers`, one model of `openai-main`.
    let storage = Arc::new(AiccStorage::open("sqlite::memory:", buckyos_api::RdbBackend::Sqlite).await.unwrap());
    let secret = "cd".repeat(32);
    storage
        .insert_api_token(&crate::storage::ApiTokenRecord {
            policy_required: false,
            token_id: "0123456789abcdef".into(),
            kind: buckyos_api::ApiTokenKind::Group,
            group_id: Some("peers".into()),
            owner_user_id: None,
            name: "zone-a".into(),
            secret_hash: identity::api_token_secret_hash(&secret),
            created_by: "alice".into(),
            created_at_ms: 1,
            expires_at_ms: None,
            revoked_at_ms: None,
            last_used_at_ms: None,
        })
        .await
        .unwrap();
    let api_key = buckyos_api::format_api_token("0123456789abcdef", &secret);
    let runtime = FakeRuntime::new();
    {
        let mut snapshot = runtime.snapshot.lock().await;
        let mut provider = sn_provider("openai-main", json!({"mode": "api_key", "credential_ref": "api_token"}));
        provider.provider_profile_id = "openai".to_string();
        snapshot.providers.push(provider_public_view(&provider));
        let exact = format!("{model}@openai-main");
        snapshot.models = json!({"models": [{"exact_model": exact, "provider_instance_name": "openai-main", "provider_model_id": model}]});
        let mut entry = view_entry(&exact, "openai");
        entry.model_driver_id = driver.clone();
        entry.origin_model_id = model.clone();
        snapshot.provider_view = vec![entry];
    }
    let inference = Arc::new(UpstreamInference { calls: Mutex::new(Vec::new()) });
    let service = AiccService::new(
        Arc::new(RuntimeAuthorizer::new(Arc::new(PeersDirectory)).with_api_tokens(storage)),
        Arc::new(FakeSettingsStore::new()),
        Arc::new(SharedFakeRuntime(runtime)),
        Arc::new(FakeValidator { calls: AtomicUsize::new(0) }),
        Arc::new(FakeUsage { tenant: Mutex::new(None), usage_request: Mutex::new(None) }),
        Arc::new(FreePolicy),
        Arc::new(FakeMetadata),
    )
    .with_inference(inference.clone());
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let runner = Runner::with_addr(std::net::SocketAddr::from(([127, 0, 0, 1], port)));
    runner
        .add_http_server("/kapi/aicc".to_string(), Arc::new(AiccHttpServer::new(service)))
        .unwrap();
    let server = tokio::spawn(async move { runner.run().await });
    let base_url = format!("http://127.0.0.1:{port}/kapi/aicc");
    tokio::time::sleep(Duration::from_millis(200)).await;

    // Downstream discovery: the upstream's Provider view, by original identity.
    let registry = crate::provider::builtin_provider_registry(&catalog).unwrap();
    let binding = registry
        .resolve(crate::provider::BuiltinProviderRequest {
            provider_profile_id: ZONE_AICC_PROVIDER_PROFILE_ID,
            protocol_clients: &[],
            auth_mode: crate::provider::ProviderAuthMode::ApiKey,
            credential_kind: None,
            configured_inventory: None,
        })
        .unwrap();
    let instance = crate::provider::ProviderInstanceConfig {
        provider_instance_name: "zone-b".into(),
        provider_profile_id: ZONE_AICC_PROVIDER_PROFILE_ID.into(),
        protocol_adapter_id: crate::protocol::AICC_KRPC_ADAPTER_ID.into(),
        protocol_clients: Vec::new(),
        base_url: base_url.clone(),
        operation_base_urls: BTreeMap::new(),
        credential: crate::provider::CredentialReference { reference: "secret://zone-b".into() },
        credential_kind: None,
        provider_rules_id: Some(ZONE_AICC_PROVIDER_PROFILE_ID.into()),
        region: None,
        workspace: None,
        account: None,
        request_timeout: Duration::from_secs(60),
        auto_sync_models: true,
        instance_rules: None,
    };
    let credential = ResolvedCredential::bearer("secret://zone-b", &api_key).unwrap();
    let transport = Arc::new(HttpTransport::new(HttpTransportConfig::default()).unwrap());
    let discovery =
        crate::provider::AiccModelsDiscovery::new(HttpTransport::new(HttpTransportConfig::default()).unwrap());
    let snapshot = crate::provider::ProviderDiscovery::discover(
        &discovery,
        &crate::provider::DiscoveryContext {
            profile: &binding.profile,
            instance: &instance,
            credential: &credential,
        },
    )
    .await
    .unwrap();
    let listed = snapshot
        .models
        .iter()
        .find(|item| item.provider_model_id == format!("openai-main/{model}"))
        .unwrap_or_else(|| panic!("{:?}", snapshot.models));
    assert_eq!(listed.identity.as_ref().map(|identity| identity.model_driver_id.as_str()), Some(driver.as_str()));

    // Downstream call: encoded by aicc-krpc, executed upstream, decoded back.
    let codecs = crate::provider::builtin_provider_codecs().unwrap();
    let request = LlmChatInvokeRequest::new(
        format!("openai-main/{model}@zone-b"),
        vec![buckyos_api::AiMessage::text(buckyos_api::AiRole::User, "ping".to_string())],
    );
    let input = CodecInput {
        canonical_request: AiccCall::ChatCompletionsCreate(request),
        resolved_parameters: BTreeMap::from([
            (crate::protocol::AICC_ATTEMPT_KEY_PARAMETER.to_owned(), json!("downstream-task:0:1")),
            (crate::protocol::AICC_UPSTREAM_BASE_URL_PARAMETER.to_owned(), json!(base_url)),
        ]),
    };
    let context = |credential: ResolvedCredential| CodecContext {
        base_url: base_url.clone(),
        state_coordinate: buckyos_api::ProviderStateCoordinate {
            provider_profile_id: ZONE_AICC_PROVIDER_PROFILE_ID.into(),
            adapter_type: crate::protocol::AICC_KRPC_ADAPTER_ID.into(),
            origin_provider: driver.clone(),
            origin_model: model.clone(),
        },
        state_namespace: None,
        credential: Some(credential),
        resources: BTreeMap::new(),
        limits: CodecLimits {
            request_timeout: Duration::from_secs(60),
            max_request_bytes: 32 * 1024 * 1024,
            max_response_bytes: 32 * 1024 * 1024,
        },
    };
    let call = |credential: ResolvedCredential| {
        let codecs = codecs.clone();
        let transport = transport.clone();
        let input = input.clone();
        let context = context(credential);
        async move {
            let method = buckyos_api::ai_methods::CHAT_COMPLETIONS_CREATE;
            let http = codecs.encode(crate::protocol::AICC_KRPC_ADAPTER_ID, method, buckyos_api::ApiType::Llm, &input, &context)?;
            let response = transport.send(http).await?;
            codecs
                .decode_with_input(crate::protocol::AICC_KRPC_ADAPTER_ID, method, buckyos_api::ApiType::Llm, response, &input)
                .await
        }
    };
    let ProtocolExecution::Immediate(output) = call(credential.clone()).await.unwrap() else {
        panic!("aicc-krpc is immediate")
    };
    assert_eq!(output.value["message"]["content"][0]["text"], "pong");
    assert_eq!(output.usage.as_ref().and_then(|usage| usage.reported_cost), Some(0.25));
    {
        let calls = inference.calls.lock().await;
        let (caller, AiccCall::ChatCompletionsCreate(sent)) = &calls[0] else {
            panic!("chat")
        };
        assert_eq!(sent.exact_model, format!("{model}@openai-main"));
        assert_eq!(sent.idempotency_key.as_deref(), Some("downstream-task:0:1"));
        assert_eq!(caller.user_id, "token:0123456789abcdef");
        assert!(matches!(caller.principal, CallerPrincipal::GroupToken { .. }));
    }

    // A wrong key is the upstream refusing the credential.
    let forged = ResolvedCredential::bearer(
        "secret://zone-b",
        &buckyos_api::format_api_token("0123456789abcdef", &"ef".repeat(32)),
    )
    .unwrap();
    let error = call(forged).await.err().expect("refused");
    assert_eq!(error.kind, crate::protocol::ProtocolErrorKind::Authentication, "{error:?}");
    server.abort();
}

#[tokio::test]
async fn a_usecase_profile_is_set_only_in_the_zone_layer() {
    let fixture = fixture(false);
    let set = |params: Value| {
        fixture.service.handle_usecase_rpc(
            buckyos_api::routing_methods::ROUTING_USECASE_SET,
            params,
            RPCContext::default(),
        )
    };
    let profile_of = |settings: &SettingsDocument| {
        settings
            .settings
            .routing
            .as_ref()
            .and_then(|routing| routing.logical_tree.get("llm"))
            .and_then(|node| node.children.get("code"))
            .and_then(|node| node.policy.as_ref())
            .and_then(|policy| policy.profile.clone())
    };
    let response = set(json!({
        "target": "zone",
        "usecase": "llm.code",
        "profile": {"value": "strict_local", "locked": true},
        "revision": 4
    }))
    .await
    .unwrap();
    assert_eq!(response["revision"], 5);
    assert_eq!(
        profile_of(&*fixture.settings.value.lock().await),
        Some(buckyos_api::LockedValue::locked(
            buckyos_api::AiccSchedulerProfile::StrictLocal
        ))
    );

    for (target, params) in [
        ("user", json!({"profile": "local_first"})),
        ("group:rg_1", json!({"clear": ["profile"]})),
    ] {
        let mut params = params;
        params["target"] = json!(target);
        params["usecase"] = json!("llm.code");
        params["revision"] = json!(0);
        let error = set(params).await.unwrap_err();
        assert_eq!(aicc_code(error), AiccErrorCode::InvalidRequest, "{target}");
    }

    set(json!({"target": "zone", "usecase": "llm.code", "clear": ["profile"], "revision": 5}))
        .await
        .unwrap();
    let settings = fixture.settings.value.lock().await.clone();
    assert_eq!(profile_of(&settings), None);
    assert!(settings
        .settings
        .routing
        .as_ref()
        .unwrap()
        .logical_tree
        .is_empty());
}

fn video_record(user_id: &str, method: &str, state: crate::execution::ExecutionState) -> crate::execution::ExecutionRecord {
    crate::execution::ExecutionRecord {
        scope: crate::execution::IdempotencyScope::new("tenant-a", method, "key-1").unwrap(),
        usage_event_id: "usage-1".into(),
        trace_id: None,
        user_id: user_id.into(),
        caller_app_id: None,
        attribution: None,
        principal: None,
        request_model: "sora-2@openai-main".into(),
        body_fingerprint: "fingerprint".into(),
        omit_task_input: false,
        task_id: "task-v1".into(),
        event_ref: "event-1".into(),
        state,
        binding: None,
        output: None,
        error: None,
        created_at_ms: 42_000,
        expires_at_ms: 100_000_000,
    }
}

#[test]
fn video_tasks_are_visible_only_to_their_user_and_only_for_video_methods() {
    use crate::execution::{ExecutionOutput, ExecutionState};
    use crate::protocol_server::VideoTaskState;
    use buckyos_api::ai_methods;

    let mut done = video_record("user-a", ai_methods::VIDEO_EDIT, ExecutionState::Succeeded);
    done.output = Some(ExecutionOutput {
        value: json!({"videos": [{"resource": {"kind": "url", "url": "https://cdn.example/v.mp4"}, "media_type": "video/mp4"}]}),
        usage: Default::default(),
        cost: None,
        artifacts: Vec::new(),
    });
    let task = video_task_from_record(done, "user-a").unwrap().unwrap();
    assert_eq!(task.task_id, "task-v1");
    assert_eq!(task.model, "sora-2@openai-main");
    assert_eq!(task.state, VideoTaskState::Completed);
    assert_eq!(task.created_at_ms, 42_000);
    assert_eq!(task.videos.len(), 1);
    assert_eq!(task.videos[0].media_type.as_deref(), Some("video/mp4"));
    assert_eq!(task.error, None);

    // Another user of the same tenant, or a task that is not a video.
    assert!(video_task_from_record(
        video_record("user-b", ai_methods::VIDEO_GENERATE, ExecutionState::Running),
        "user-a"
    )
    .unwrap()
    .is_none());
    assert!(video_task_from_record(
        video_record("user-a", ai_methods::CHAT_COMPLETIONS_CREATE, ExecutionState::Succeeded),
        "user-a"
    )
    .unwrap()
    .is_none());

    for (state, expected) in [
        (ExecutionState::Submitted, VideoTaskState::Queued),
        (ExecutionState::Queued, VideoTaskState::Queued),
        (ExecutionState::Running, VideoTaskState::InProgress),
        (ExecutionState::Failed, VideoTaskState::Failed),
    ] {
        let task = video_task_from_record(video_record("user-a", ai_methods::VIDEO_GENERATE, state), "user-a")
            .unwrap()
            .unwrap();
        assert_eq!(task.state, expected);
        assert!(task.videos.is_empty());
    }
    let cancelled = video_task_from_record(
        video_record("user-a", ai_methods::VIDEO_EXTEND, ExecutionState::Cancelled),
        "user-a",
    )
    .unwrap()
    .unwrap();
    assert_eq!(cancelled.state, VideoTaskState::Failed);
    assert_eq!(cancelled.error.unwrap().code, AiccErrorCode::Cancelled);
}

#[tokio::test]
async fn protocol_server_replies_carry_bytes_and_streams_as_they_are() {
    use crate::protocol_server::{ReplyBody, ServerReply};
    let response = protocol_server_response(ServerReply::bytes("audio/mpeg", b"ID3".to_vec())).unwrap();
    assert_eq!(response.headers()[CONTENT_TYPE], "audio/mpeg");
    assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
    assert_eq!(response.into_body().collect().await.unwrap().to_bytes(), Bytes::from_static(b"ID3"));

    let chunks: Vec<crate::protocol::ProtocolResultValue<Bytes>> = vec![Ok(Bytes::from_static(b"MP4")), Ok(Bytes::from_static(b"DATA"))];
    let reply = ServerReply {
        status: StatusCode::OK,
        headers: Vec::new(),
        body: ReplyBody::Stream(crate::protocol::ArtifactUrlReader {
            content_type: Some("video/mp4".into()),
            content_length: Some(7),
            body: Box::pin(futures_util::stream::iter(chunks)),
        }),
    };
    let response = protocol_server_response(reply).unwrap();
    assert_eq!(response.headers()[CONTENT_TYPE], "video/mp4");
    assert_eq!(response.headers()[CONTENT_LENGTH], "7");
    assert_eq!(response.into_body().collect().await.unwrap().to_bytes(), Bytes::from_static(b"MP4DATA"));
}
