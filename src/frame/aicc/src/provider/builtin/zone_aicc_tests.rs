use super::*;
use crate::catalog::{CatalogBuildOptions, CatalogSnapshot};
use crate::provider::{
    builtin_provider_registry, BuiltinProviderRequest, CredentialReference, InventoryBuilder,
    ProviderAuthConfig, ProviderAuthMode, ProviderDraftConfig, ProviderDraftValidationStage,
    ProviderInstanceConfig, ProviderInventoryStore, ProviderRuntimeManager,
    StaticCredentialResolver,
};
use crate::settings::{load_builtin_metadata, MetadataSources};
use crate::storage::InventoryLkgsRecord;
use buckyos_api::{AiccProviderViewOperation, ApiType, CreditPriceSource};
use bytes::Bytes;
use reqwest::header::HeaderMap;
use std::sync::atomic::{AtomicUsize, Ordering};

const BASE_URL: &str = "https://Upstream.Example/kapi/aicc";
const TOKEN: &str =
    "bkai_0123456789abcdef_00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

fn catalog() -> Arc<CatalogSnapshot> {
    MetadataSources {
        builtin: load_builtin_metadata().unwrap(),
        ..Default::default()
    }
    .build_snapshot(
        crate::settings::BUILTIN_CATALOG_REVISION_SEQ,
        &CatalogBuildOptions::default(),
    )
    .unwrap()
}

/// An LLM of the catalog with several reasoning presets, and an embedding.
fn known_models(catalog: &CatalogSnapshot) -> ((String, String, Vec<String>), (String, String)) {
    let mut llms = catalog
        .llm_models()
        .filter(|(_, _, llm)| {
            llm.semantics
                .supported_efforts
                .iter()
                .filter(|effort| effort.variant().is_some())
                .count()
                >= 2
        })
        .map(|(driver, model, llm)| {
            (
                driver.to_owned(),
                model.to_owned(),
                llm.semantics
                    .supported_efforts
                    .iter()
                    .filter_map(|effort| effort.variant())
                    .collect::<Vec<_>>(),
            )
        })
        .collect::<Vec<_>>();
    llms.sort();
    let embedding = snapshot_samples(catalog)
        .into_iter()
        .find_map(|model| {
            let identity = model.identity?;
            let semantics = catalog
                .resolve_model(&identity.model_driver_id, &identity.model_id)
                .ok()?
                .semantics;
            semantics
                .api_types?
                .contains("embedding.text")
                .then_some((identity.model_driver_id, identity.model_id))
        })
        .unwrap();
    (llms.remove(0), embedding)
}

fn priced(input: f64, output: f64, coefficient: f64) -> ModelCreditPrice {
    ModelCreditPrice {
        state: CreditPriceState::Priced,
        source: Some(CreditPriceSource::Model),
        entry_key: Some("model:x:y".into()),
        pricing: Some(json!({"currency": "CREDIT", "input_token": input, "output_token": output})),
        provider_cost_currency: None,
        credit_rate: None,
        provider_coefficient: coefficient,
        model_coefficient: 1.0,
    }
}

fn view_model(
    instance: &str,
    model: &str,
    variant: Option<&str>,
    identity: (&str, &str),
    operations: &[(ApiType, &[ProtocolExecutionMode])],
    price: ModelCreditPrice,
) -> AiccProviderViewModel {
    let exact = match variant {
        Some(variant) => format!("{model}:{variant}@{instance}"),
        None => format!("{model}@{instance}"),
    };
    AiccProviderViewModel {
        exact_model: exact,
        provider_instance_name: instance.into(),
        provider_model_id: model.into(),
        variant: variant.map(str::to_owned),
        model_driver_id: identity.0.into(),
        origin_model_id: identity.1.into(),
        api_types: operations.iter().map(|(api_type, _)| *api_type).collect(),
        operations: operations
            .iter()
            .map(|(api_type, modes)| AiccProviderViewOperation {
                api_type: *api_type,
                execution_modes: modes.to_vec(),
            })
            .collect(),
        capabilities: BTreeMap::from([
            ("tool_call".to_owned(), json!(true)),
            ("vision".to_owned(), json!(false)),
            ("max_output_tokens".to_owned(), json!(4096)),
        ]),
        canonical_fields: BTreeMap::new(),
        video: None,
        credit_price: price,
        availability: AiccProviderViewAvailability::Available,
    }
}

fn sample_view(catalog: &CatalogSnapshot) -> AiccProviderView {
    let ((driver, model, efforts), (embedding_driver, embedding_model)) = known_models(catalog);
    let immediate: &[ProtocolExecutionMode] = &[ProtocolExecutionMode::Immediate];
    let native: &[ProtocolExecutionMode] = &[ProtocolExecutionMode::NativeTask];
    let mut models = vec![
        view_model(
            "openai-main",
            &model,
            None,
            (&driver, &model),
            &[(ApiType::Llm, immediate), (ApiType::VisionOcr, native)],
            priced(2.0, 8.0, 1.5),
        ),
        view_model(
            "openai-main",
            &model,
            Some(&efforts[0]),
            (&driver, &model),
            &[(ApiType::Llm, immediate)],
            priced(2.0, 8.0, 1.5),
        ),
        view_model(
            "openai-main",
            &embedding_model,
            None,
            (&embedding_driver, &embedding_model),
            &[(ApiType::EmbeddingText, immediate)],
            ModelCreditPrice {
                state: CreditPriceState::Free,
                source: None,
                entry_key: None,
                pricing: None,
                provider_cost_currency: None,
                credit_rate: None,
                provider_coefficient: 0.0,
                model_coefficient: 1.0,
            },
        ),
        view_model(
            "lab",
            "secret-model",
            None,
            (&driver, "model-this-zone-does-not-know"),
            &[(ApiType::Llm, immediate)],
            priced(1.0, 1.0, 1.0),
        ),
    ];
    let mut unavailable = view_model(
        "backup",
        &model,
        None,
        (&driver, &model),
        &[(ApiType::Llm, immediate)],
        priced(1.0, 1.0, 1.0),
    );
    unavailable.availability = AiccProviderViewAvailability::Unavailable;
    models.push(unavailable);
    AiccProviderView {
        contract_version: 1,
        revision: "rev-7".into(),
        models,
    }
}

struct FakeTransport {
    answer: Value,
    status: StatusCode,
    requests: Mutex<Vec<HttpRequest>>,
}

impl FakeTransport {
    fn new(answer: Value) -> Arc<Self> {
        Arc::new(Self {
            answer,
            status: StatusCode::OK,
            requests: Mutex::new(Vec::new()),
        })
    }
}

#[async_trait]
impl ViewTransport for FakeTransport {
    async fn send(&self, request: HttpRequest) -> ProtocolResultValue<HttpResponse> {
        self.requests.lock().unwrap().push(request);
        Ok(HttpResponse {
            status: self.status,
            headers: HeaderMap::new(),
            body: Bytes::from(serde_json::to_vec(&self.answer).unwrap()),
            request_id: "req".into(),
            retry_after: None,
        })
    }
}

fn result(view: &AiccProviderView) -> Value {
    json!({"result": view, "sys": [0]})
}

fn instance(catalog: &CatalogSnapshot) -> (crate::provider::ProviderProfile, ProviderInstanceConfig) {
    let registry = builtin_provider_registry(catalog).unwrap();
    let binding = registry
        .resolve(BuiltinProviderRequest {
            provider_profile_id: ZONE_AICC_PROVIDER_PROFILE_ID,
            protocol_clients: &[],
            auth_mode: ProviderAuthMode::ApiKey,
            credential_kind: None,
            configured_inventory: None,
        })
        .unwrap();
    (
        binding.profile,
        ProviderInstanceConfig {
            provider_instance_name: "zone-b".into(),
            provider_profile_id: ZONE_AICC_PROVIDER_PROFILE_ID.into(),
            protocol_adapter_id: "aicc-krpc".into(),
            protocol_clients: Vec::new(),
            base_url: BASE_URL.into(),
            operation_base_urls: BTreeMap::new(),
            credential: CredentialReference {
                reference: "secret://zone-b".into(),
            },
            credential_kind: None,
            provider_rules_id: Some(ZONE_AICC_PROVIDER_PROFILE_ID.into()),
            region: None,
            workspace: None,
            account: None,
            request_timeout: Duration::from_secs(600),
            auto_sync_models: true,
            instance_rules: None,
        },
    )
}

#[tokio::test]
async fn discovery_lists_the_upstream_view_by_upstream_instance_and_identity() {
    let catalog = catalog();
    let view = sample_view(&catalog);
    let transport = FakeTransport::new(result(&view));
    let discovery = AiccModelsDiscovery::with_transport(transport.clone());
    let (profile, instance) = instance(&catalog);
    let credential = ResolvedCredential::bearer("secret://zone-b", TOKEN).unwrap();
    let snapshot = discovery
        .discover(&DiscoveryContext {
            profile: &profile,
            instance: &instance,
            credential: &credential,
        })
        .await
        .unwrap();

    let request = &transport.requests.lock().unwrap()[0];
    assert_eq!(request.url, BASE_URL);
    let HttpBody::Json(body) = &request.body else {
        panic!("JSON")
    };
    assert_eq!(body["method"], "models.list");
    assert_eq!(body["params"]["view"], "provider");
    assert_eq!(body["sys"], json!([0, TOKEN]));
    assert_eq!(snapshot.revision.as_deref(), Some("contract-1:rev-7"));
    assert_eq!(
        crate::protocol::aicc_krpc::upstream_contract_version(BASE_URL),
        1
    );

    let ((driver, model, efforts), (_, embedding_model)) = known_models(&catalog);
    let llm = snapshot
        .models
        .iter()
        .find(|item| item.provider_model_id == format!("openai-main/{model}"))
        .unwrap();
    assert_eq!(
        llm.identity,
        Some(ModelIdentity {
            model_driver_id: driver.clone(),
            model_id: model.clone()
        })
    );
    assert_eq!(llm.api_types, Some(vec![ApiType::Llm]), "native-task OCR is left out");
    assert_eq!(
        llm.variants,
        Some(BTreeSet::from([efforts[0].clone()]))
    );
    assert_eq!(
        llm.supported_features,
        Some(BTreeSet::from(["tool_call".to_owned()]))
    );
    let pricing = llm.pricing.as_ref().unwrap();
    assert_eq!(pricing.currency, "credit:upstream.example");
    assert!((pricing.input_token.unwrap() - 3e-6).abs() < 1e-15);
    assert!((pricing.output_token.unwrap() - 12e-6).abs() < 1e-15);
    let embedding = snapshot
        .models
        .iter()
        .find(|item| item.provider_model_id == format!("openai-main/{embedding_model}"))
        .unwrap();
    assert!(crate::policy::pricing::pricing_is_zero(embedding.pricing.as_ref().unwrap()));
    let backup = snapshot
        .models
        .iter()
        .find(|item| item.provider_model_id == format!("backup/{model}"))
        .unwrap();
    assert_eq!(backup.availability, ModelAvailability::Unavailable);

    let inventory = InventoryBuilder::build(
        &profile,
        &instance,
        snapshot,
        &catalog,
        &crate::provider::builtin_provider_codecs().unwrap(),
    )
    .unwrap();
    let llm = inventory
        .models
        .iter()
        .find(|item| item.provider_model_id == format!("openai-main/{model}"))
        .unwrap();
    assert_eq!((llm.model_driver_id.as_str(), llm.origin_model_id.as_str()), (driver.as_str(), model.as_str()));
    assert_eq!(llm.api_types, vec![ApiType::Llm]);
    assert_eq!(
        llm.variants.iter().map(|variant| variant.name.clone()).collect::<Vec<_>>(),
        vec![efforts[0].clone()],
        "only the variants the upstream lists"
    );
    assert!(llm.variant_rules.is_empty());
    assert_eq!(
        llm.operations.get("llm").map(String::as_str),
        Some("aicc-krpc/chat.completions.create")
    );
    assert_eq!(
        llm.pricing.as_ref().unwrap().value.currency,
        "credit:upstream.example"
    );
    assert!(inventory
        .unmatched_models
        .iter()
        .any(|item| item.provider_model_id == "lab/secret-model"));
    assert!(!inventory
        .models
        .iter()
        .any(|item| item.provider_model_id == "lab/secret-model"));
}

#[test]
fn the_reported_cost_currency_is_the_upstream_hosts_credit() {
    let catalog = catalog();
    let rules = catalog.provider_rules(ZONE_AICC_PROVIDER_PROFILE_ID).unwrap();
    let policy = rules.reported_cost.as_ref().unwrap();
    assert_eq!(
        policy.currency_for(BASE_URL).as_deref(),
        Some("credit:upstream.example")
    );
    assert_eq!(
        upstream_credit_currency(BASE_URL).unwrap(),
        "credit:upstream.example"
    );
    assert!(rules.discovered_variants);
}

#[test]
fn provider_view_failures_name_what_the_upstream_lacks() {
    let catalog = catalog();
    let response = |value: Value| HttpResponse {
        status: StatusCode::OK,
        headers: HeaderMap::new(),
        body: Bytes::from(serde_json::to_vec(&value).unwrap()),
        request_id: "req".into(),
        retry_after: None,
    };
    let too_old = response(json!({
        "error": "Parse Request Error: Failed to parse ListModelsRequest: unknown variant `provider`, expected `use` or `manage`",
        "sys": [0]
    }));
    assert!(matches!(
        parse_provider_view(&too_old),
        Err(ProviderError::IncompatibleProtocol(message)) if message.contains("too old")
    ));
    let plain_list = response(json!({"result": {"models": [], "catalog": {}}, "sys": [0]}));
    assert!(matches!(
        parse_provider_view(&plain_list),
        Err(ProviderError::IncompatibleProtocol(_))
    ));
    let token = response(json!({"error": "Invalid token: API token is revoked", "sys": [0]}));
    assert!(matches!(
        parse_provider_view(&token),
        Err(ProviderError::Credential(_))
    ));
    let mut disabled = buckyos_api::AiccError::new(AiccErrorCode::ResourceNotPermitted, "denied");
    disabled.details = Some(json!({"reason": "provider_access_disabled"}));
    let disabled = response(json!({
        "error": disabled.to_krpc_error().to_string(),
        "code": "resource_not_permitted",
        "data": disabled,
        "sys": [0]
    }));
    assert!(matches!(
        parse_provider_view(&disabled),
        Err(ProviderError::Discovery(message)) if message.contains("provider_access_disabled")
    ));
    let mut empty = sample_view(&catalog);
    empty.models.clear();
    assert!(matches!(
        parse_provider_view(&response(result(&empty))),
        Err(ProviderError::Discovery(message)) if message.contains("not opened any model")
    ));
    let mut unauthorized = response(json!({}));
    unauthorized.status = StatusCode::UNAUTHORIZED;
    assert!(matches!(
        parse_provider_view(&unauthorized),
        Err(ProviderError::Credential(_))
    ));
}

struct FakeSessions {
    answer: Result<String, ZoneSessionError>,
    hosts: Mutex<Vec<String>>,
    forgotten: AtomicUsize,
}

#[async_trait]
impl ZoneSessionSource for FakeSessions {
    async fn session_token(&self, host: &str) -> Result<String, ZoneSessionError> {
        self.hosts.lock().unwrap().push(host.to_owned());
        self.answer.clone()
    }

    fn forget(&self, host: &str) {
        assert_eq!(host, "upstream.example");
        self.forgotten.fetch_add(1, Ordering::SeqCst);
    }
}

fn sessions(answer: Result<String, ZoneSessionError>) -> Arc<FakeSessions> {
    Arc::new(FakeSessions {
        answer,
        hosts: Mutex::new(Vec::new()),
        forgotten: AtomicUsize::new(0),
    })
}

fn login_context() -> DynamicLoginContext {
    DynamicLoginContext::new(
        "zone-b",
        "",
        ZONE_AICC_LOGIN_PROFILE,
        "https://Upstream.Example",
    )
    .unwrap()
}

#[tokio::test]
async fn mode_l_signs_in_as_the_zone_owner_and_logs_in_again_after_a_refusal() {
    let source = sessions(Ok("session-token".into()));
    let resolver = ZoneAiccLoginResolver::with_source(source.clone());
    let credential = resolver.resolve_dynamic(&login_context()).await.unwrap();
    assert_eq!(credential.bearer_token(), Some("session-token"));
    assert_eq!(source.hosts.lock().unwrap().as_slice(), ["upstream.example"]);
    resolver.invalidate("zone-b").await;
    assert_eq!(source.forgotten.load(Ordering::SeqCst), 1);

    let mut wrong = login_context();
    wrong.login_profile = "device_jwt".into();
    assert!(resolver.resolve_dynamic(&wrong).await.is_err());

    for (answer, expected) in [
        (
            ZoneSessionError::NotOpened("account_not_bound".into()),
            "discovery",
        ),
        (ZoneSessionError::Unreachable("no route".into()), "discovery"),
        (ZoneSessionError::Refused("custody_rejected".into()), "credential"),
    ] {
        let resolver = ZoneAiccLoginResolver::with_source(sessions(Err(answer)));
        let error = resolver.resolve_dynamic(&login_context()).await.unwrap_err();
        match (expected, &error) {
            ("discovery", ProviderError::Discovery(_))
            | ("credential", ProviderError::Credential(_)) => {}
            _ => panic!("{expected}: {error:?}"),
        }
    }
}

#[test]
fn refused_cross_zone_logins_are_classified() {
    let auth = |code| CrossZoneError::Auth {
        code: Some(code),
        detail: "refused".into(),
    };
    assert!(matches!(
        zone_session_error(auth(CrossZoneLoginError::AccountNotBound)),
        ZoneSessionError::NotOpened(_)
    ));
    assert!(matches!(
        zone_session_error(auth(CrossZoneLoginError::AccountState)),
        ZoneSessionError::NotOpened(_)
    ));
    assert!(matches!(
        zone_session_error(auth(CrossZoneLoginError::CustodyRejected)),
        ZoneSessionError::Refused(_)
    ));
    assert!(matches!(
        zone_session_error(CrossZoneError::Transport("down".into())),
        ZoneSessionError::Unreachable(_)
    ));
    assert_eq!(login_host("https://Zone.Example:8443").unwrap(), "zone.example:8443");
    assert!(login_host("did:web:zone.example").is_err());
}

#[derive(Default)]
struct NoStore;

#[async_trait]
impl ProviderInventoryStore for NoStore {
    async fn load(&self, _: &str) -> ProviderResult<Option<InventoryLkgsRecord>> {
        Ok(None)
    }

    async fn commit(&self, _: &InventoryLkgsRecord) -> ProviderResult<()> {
        Ok(())
    }
}

/// `provider.validate` for profile `zone-aicc`: the stages the three
/// failure kinds of §4.16 come from (Authentication → `authentication`,
/// Discovery → `models`, Protocol → `protocol`).
#[tokio::test]
async fn validation_failures_land_in_authentication_models_and_protocol() {
    let catalog = catalog();
    let registry = builtin_provider_registry(&catalog).unwrap();
    let manager = ProviderRuntimeManager::new(
        registry.profiles().cloned().collect::<Vec<_>>(),
        Arc::new(StaticCredentialResolver::new(BTreeMap::from([(
            "inline-secret://zone-b/api_key".to_owned(),
            TOKEN.to_owned(),
        )]))),
        catalog.clone(),
        registry.codecs(),
        Arc::new(NoStore),
    )
    .unwrap();
    let binding = |mode| {
        registry
            .resolve(BuiltinProviderRequest {
                provider_profile_id: ZONE_AICC_PROVIDER_PROFILE_ID,
                protocol_clients: &[],
                auth_mode: mode,
                credential_kind: None,
                configured_inventory: None,
            })
            .unwrap()
    };
    let draft = |auth| ProviderDraftConfig {
        instance_rules: None,
        provider_instance_name: "zone-b".into(),
        provider_profile_id: ZONE_AICC_PROVIDER_PROFILE_ID.into(),
        protocol_clients: Vec::new(),
        provider_rules_id: Some(ZONE_AICC_PROVIDER_PROFILE_ID.into()),
        base_url: Some(BASE_URL.into()),
        operation_base_urls: BTreeMap::new(),
        region: None,
        workspace: None,
        account: None,
        auth,
        dynamic_login_user_name: None,
    };
    let api_key = ProviderAuthConfig::ApiKey {
        credential_ref: "inline-secret://zone-b/api_key".into(),
        credential_kind: None,
    };
    let validate = |answer: Value, auth: ProviderAuthConfig, login: Option<Arc<FakeSessions>>| {
        let manager = &manager;
        let binding = binding(auth.mode());
        async move {
            let discovery = AiccModelsDiscovery::with_transport(FakeTransport::new(answer));
            let resolver = login.map(|source| ZoneAiccLoginResolver::with_source(source));
            manager
                .validate_draft(
                    &draft(auth),
                    &binding.connection,
                    &discovery,
                    resolver
                        .as_ref()
                        .map(|resolver| resolver as &dyn DynamicLoginCredentialResolver),
                )
                .await
        }
    };

    let negotiated = validate(result(&sample_view(&catalog)), api_key.clone(), None)
        .await
        .unwrap();
    assert!(!negotiated.inventory.models.is_empty());

    let stage = |result: Result<_, crate::error::ProviderDraftValidationError>| {
        result.map(|_| ()).unwrap_err().stage
    };
    assert_eq!(
        stage(validate(json!({"error": "Invalid token: revoked", "sys": [0]}), api_key.clone(), None).await),
        ProviderDraftValidationStage::Authentication
    );
    let mut empty = sample_view(&catalog);
    empty.models.clear();
    assert_eq!(
        stage(validate(result(&empty), api_key.clone(), None).await),
        ProviderDraftValidationStage::Discovery
    );
    assert_eq!(
        stage(
            validate(
                json!({"error": "Parse Request Error: unknown variant `provider`", "sys": [0]}),
                api_key.clone(),
                None
            )
            .await
        ),
        ProviderDraftValidationStage::Protocol
    );

    let dynamic = ProviderAuthConfig::DynamicLogin {
        login_profile: ZONE_AICC_LOGIN_PROFILE.into(),
        login_endpoint: "https://upstream.example".into(),
    };
    let negotiated = validate(
        result(&sample_view(&catalog)),
        dynamic.clone(),
        Some(sessions(Ok("session-token".into()))),
    )
    .await
    .unwrap();
    assert!(!negotiated.inventory.models.is_empty());
    assert_eq!(
        stage(
            validate(
                result(&sample_view(&catalog)),
                dynamic.clone(),
                Some(sessions(Err(ZoneSessionError::NotOpened("account_not_bound".into()))))
            )
            .await
        ),
        ProviderDraftValidationStage::Discovery
    );
    assert_eq!(
        stage(
            validate(
                result(&sample_view(&catalog)),
                dynamic,
                Some(sessions(Err(ZoneSessionError::Refused("custody_rejected".into()))))
            )
            .await
        ),
        ProviderDraftValidationStage::Authentication
    );
}
