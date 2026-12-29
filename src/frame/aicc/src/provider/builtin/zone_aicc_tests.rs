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

#[tokio::test]
async fn an_address_on_the_desktop_entry_of_a_zone_signs_in_to_that_zone() {
    assert_eq!(login_host("https://sys.buckyos.ai/kapi/aicc").unwrap(), "buckyos.ai");
    assert_eq!(login_host("https://SYS.Zone.Example:8443").unwrap(), "zone.example:8443");
    assert_eq!(login_host("https://system.example").unwrap(), "system.example");
    assert_eq!(login_host("https://aicc.sys.example").unwrap(), "aicc.sys.example");

    let source = sessions(Ok("session-token".into()));
    let resolver = ZoneAiccLoginResolver::with_source(source.clone());
    let mut context = login_context();
    context.login_endpoint = "https://sys.upstream.example/kapi/aicc".into();
    resolver.resolve_dynamic(&context).await.unwrap();
    assert_eq!(source.hosts.lock().unwrap().as_slice(), ["upstream.example"]);
    resolver.invalidate("zone-b").await;
    assert_eq!(source.forgotten.load(Ordering::SeqCst), 1);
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

// An SN added as a Provider says which AICC serves this Zone
// (notepads/sn-aicc-provider-todo.md §3).

use crate::error::{ProtocolError, ProtocolErrorKind};
use crate::provider::builtin::sn::ResolvedSnProviderInstance;
use crate::provider::{
    ProviderRefreshTrigger, SnCredentialBroker, UpstreamBinding, UpstreamRecheck,
};

const SN_URL: &str = "https://sn.example/kapi/aicc";
const AICC_A: &str = "https://aicc-a.example/kapi/aicc";
const AICC_B: &str = "https://aicc-b.example/kapi/aicc";
const SN_INSTANCE: &str = "sn-aicc-provider";
const DEVICE_TOKEN: &str = "device-token";
const TOO_OLD_SN: &str = "Unknown method: provider.profile";

fn krpc(result: Value) -> Value {
    json!({"result": result, "sys": [0]})
}

fn krpc_error(error: &str) -> Value {
    json!({"error": error, "sys": [0]})
}

fn ready(base_url: &str) -> Value {
    krpc(json!({
        "state": "ready",
        "base_url": base_url,
        "recharge_url": "https://sn.example/recharge",
        "manage_url": "https://sn.example/account",
    }))
}

fn not_ready(state: &str) -> Value {
    krpc(json!({"state": state, "message": format!("{state} for now")}))
}

fn http_answer(status: StatusCode, body: &[u8]) -> HttpResponse {
    HttpResponse {
        status,
        headers: HeaderMap::new(),
        body: Bytes::copy_from_slice(body),
        request_id: "req".into(),
        retry_after: None,
    }
}

/// The SN at `SN_URL` and the AICCs it names. Any other address answers
/// `provider.profile` like an ordinary AICC; an address without a model list
/// cannot be reached.
struct Network {
    profile: Mutex<Option<Value>>,
    views: Mutex<BTreeMap<String, Value>>,
    requests: Mutex<Vec<(String, Value)>>,
}

impl Network {
    fn new(profile: Option<Value>, views: &[(&str, &AiccProviderView)]) -> Arc<Self> {
        Arc::new(Self {
            profile: Mutex::new(profile),
            views: Mutex::new(
                views
                    .iter()
                    .map(|(url, view)| ((*url).to_owned(), result(view)))
                    .collect(),
            ),
            requests: Mutex::new(Vec::new()),
        })
    }

    fn set_profile(&self, profile: Option<Value>) {
        *self.profile.lock().unwrap() = profile;
    }

    fn cut_off(&self, url: &str) {
        self.views.lock().unwrap().remove(url);
    }

    /// `(address, sys)` of every request of `method` so far.
    fn asked(&self, method: &str) -> Vec<(String, Value)> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, body)| body["method"] == method)
            .map(|(url, body)| (url.clone(), body["sys"].clone()))
            .collect()
    }
}

#[async_trait]
impl ViewTransport for Network {
    async fn send(&self, request: HttpRequest) -> ProtocolResultValue<HttpResponse> {
        let HttpBody::Json(body) = &request.body else {
            panic!("JSON")
        };
        self.requests
            .lock()
            .unwrap()
            .push((request.url.clone(), body.clone()));
        let answer = if body["method"] == PROVIDER_PROFILE_METHOD {
            if request.url == SN_URL {
                self.profile.lock().unwrap().clone()
            } else {
                Some(krpc_error(TOO_OLD_SN))
            }
        } else {
            self.views.lock().unwrap().get(&request.url).cloned()
        };
        match answer {
            Some(answer) => Ok(http_answer(StatusCode::OK, &serde_json::to_vec(&answer).unwrap())),
            None => Err(ProtocolError::new(
                ProtocolErrorKind::Transport,
                "connection refused",
            )),
        }
    }
}

/// A session per host: `session@<host>`.
#[derive(Default)]
struct HostSessions {
    logins: Mutex<Vec<String>>,
    forgotten: Mutex<Vec<String>>,
}

#[async_trait]
impl ZoneSessionSource for HostSessions {
    async fn session_token(&self, host: &str) -> Result<String, ZoneSessionError> {
        self.logins.lock().unwrap().push(host.to_owned());
        Ok(format!("session@{host}"))
    }

    fn forget(&self, host: &str) {
        self.forgotten.lock().unwrap().push(host.to_owned());
    }
}

#[derive(Default)]
struct MemoryStore(Mutex<BTreeMap<String, InventoryLkgsRecord>>);

#[async_trait]
impl ProviderInventoryStore for MemoryStore {
    async fn load(&self, name: &str) -> ProviderResult<Option<InventoryLkgsRecord>> {
        Ok(self.0.lock().unwrap().get(name).cloned())
    }

    async fn commit(&self, record: &InventoryLkgsRecord) -> ProviderResult<()> {
        self.0
            .lock()
            .unwrap()
            .insert(record.provider_instance_name.clone(), record.clone());
        Ok(())
    }
}

impl MemoryStore {
    fn upstream(&self) -> Option<UpstreamBinding> {
        let record = self.0.lock().unwrap().get(SN_INSTANCE).cloned()?;
        serde_json::from_value(record.snapshot.get("upstream")?.clone()).unwrap()
    }
}

fn zone_identity(zone_sn: Option<&str>) -> ZoneUpstreamIdentity {
    ZoneUpstreamIdentity::new(&DID::new("bns", "alice"), zone_sn, || {
        Ok(DEVICE_TOKEN.to_owned())
    })
}

/// A Zone of `alice` whose SN is `sn.example`, with one instance that signs
/// in as the Zone (mode L) to whatever is configured at `base_url`.
struct Zone {
    network: Arc<Network>,
    sessions: Arc<HostSessions>,
    store: Arc<MemoryStore>,
    manager: ProviderRuntimeManager,
    config: ProviderInstanceConfig,
}

impl Zone {
    async fn new(network: Arc<Network>, store: Arc<MemoryStore>, base_url: &str) -> Self {
        let catalog = catalog();
        let registry = builtin_provider_registry(&catalog).unwrap();
        let sessions = Arc::new(HostSessions::default());
        let broker = Arc::new(SnCredentialBroker::new(
            Arc::new(StaticCredentialResolver::new(BTreeMap::new())),
            Arc::new(ZoneAiccLoginResolver::with_source(sessions.clone())),
        ));
        let mut config = instance(&catalog).1;
        config.provider_instance_name = SN_INSTANCE.into();
        config.base_url = base_url.into();
        config.credential = CredentialReference {
            reference: format!("sn-dynamic-login://{SN_INSTANCE}"),
        };
        broker
            .register_dynamic_instance(ResolvedSnProviderInstance {
                runtime: config.clone(),
                auth: ProviderAuthConfig::DynamicLogin {
                    login_profile: ZONE_AICC_LOGIN_PROFILE.into(),
                    login_endpoint: Url::parse(base_url).unwrap().origin().ascii_serialization(),
                },
            })
            .await
            .unwrap();
        let manager = ProviderRuntimeManager::new(
            registry.profiles().cloned().collect::<Vec<_>>(),
            broker,
            catalog,
            registry.codecs(),
            store.clone(),
        )
        .unwrap();
        Self {
            network,
            sessions,
            store,
            manager,
            config,
        }
    }

    fn discovery(&self) -> AiccModelsDiscovery {
        AiccModelsDiscovery::with_transport(self.network.clone())
            .with_identity(zone_identity(Some("sn.example")))
    }

    async fn start(&self) -> Arc<crate::provider::ExecutableProviderInstance> {
        self.manager
            .start(self.config.clone(), Arc::new(self.discovery()))
            .await
            .unwrap()
    }

    async fn published(&self) -> Arc<crate::provider::ExecutableProviderInstance> {
        self.manager.registry().await.get(SN_INSTANCE).unwrap()
    }

    /// The refresh the instance does on its own timer.
    async fn scheduled_refresh(&self) -> ProviderResult<()> {
        self.manager
            .runtime(SN_INSTANCE)
            .await
            .unwrap()
            .refresh_once(false, ProviderRefreshTrigger::Scheduled, true)
            .await
            .map(|_| ())
    }

    fn logins(&self) -> Vec<String> {
        self.sessions.logins.lock().unwrap().clone()
    }
}

async fn served_at(instance: &crate::provider::ExecutableProviderInstance) -> String {
    instance
        .current_inventory()
        .await
        .base_url(&instance.config)
        .to_owned()
}

#[test]
fn every_answer_of_the_configured_address_is_told_apart() {
    let parse = |answer: &Value, own_sn| {
        parse_provider_profile(
            &http_answer(StatusCode::OK, &serde_json::to_vec(answer).unwrap()),
            own_sn,
        )
    };
    let UpstreamProfile::Ready(answer) = parse(&ready(AICC_A), true) else {
        panic!("ready")
    };
    assert_eq!(answer.base_url.as_deref(), Some(AICC_A));
    assert_eq!(answer.recharge_url.as_deref(), Some("https://sn.example/recharge"));
    assert_eq!(answer.manage_url.as_deref(), Some("https://sn.example/account"));

    // Only `Unknown method` makes the address an ordinary AICC, and never
    // the Zone's own SN.
    assert_eq!(parse(&krpc_error(TOO_OLD_SN), false), UpstreamProfile::Direct);
    assert_eq!(parse(&krpc_error(TOO_OLD_SN), true), UpstreamProfile::SnTooOld);

    for (name, state) in [
        ("pending", SnProviderState::Pending),
        ("switching", SnProviderState::Switching),
        ("blocked", SnProviderState::Blocked),
        ("ineligible", SnProviderState::Ineligible),
    ] {
        // An address in a state that is not `ready` is never used.
        let mut answer = not_ready(name);
        answer["result"]["base_url"] = json!(AICC_A);
        let UpstreamProfile::NotReady(answer) = parse(&answer, true) else {
            panic!("{name}")
        };
        assert_eq!(answer.state, state);
        assert_eq!(answer.base_url, None);
        assert_eq!(answer.message, Some(format!("{name} for now")));
    }

    for (own_sn, answer) in [
        (true, krpc_error("[SN:1033:aicc_profile_unavailable] cannot read the assignment")),
        (true, krpc_error("[SN:1001:invalid_token] bad device token")),
        (false, krpc_error("Invalid token: revoked")),
        (true, krpc(json!({"state": "moved"}))),
        (true, krpc(json!({"state": "ready"}))),
        (true, krpc(json!({"state": "ready", "base_url": "http://aicc-a.example/kapi/aicc"}))),
        (true, json!({"sys": [0]})),
    ] {
        assert!(
            matches!(parse(&answer, own_sn), UpstreamProfile::Unavailable(_)),
            "{answer}"
        );
    }
    assert!(matches!(
        parse_provider_profile(&http_answer(StatusCode::BAD_GATEWAY, b"<html>502</html>"), true),
        UpstreamProfile::Unavailable(_)
    ));

    // Pages that are not https are not shown.
    let mut pages = ready(AICC_A);
    pages["result"]["recharge_url"] = json!("http://sn.example/recharge");
    pages["result"]["manage_url"] = json!("javascript:alert(1)");
    let UpstreamProfile::Ready(answer) = parse(&pages, true) else {
        panic!("ready")
    };
    assert_eq!((answer.recharge_url, answer.manage_url), (None, None));
}

#[tokio::test]
async fn the_device_token_goes_to_the_zones_own_sn_only() {
    let view = sample_view(&catalog());
    let ask = |zone_sn: Option<&'static str>, base_url: &'static str| {
        let network = Network::new(Some(ready(AICC_A)), &[(AICC_A, &view)]);
        async move {
            AiccModelsDiscovery::with_transport(network.clone())
                .with_identity(zone_identity(zone_sn))
                .upstream_profile(base_url)
                .await;
            let request = network.requests.lock().unwrap()[0].clone();
            assert_eq!(request.0, base_url);
            assert_eq!(request.1["method"], "provider.profile");
            assert_eq!(request.1["params"], json!({"did": "did:bns:alice"}));
            request.1["sys"].clone()
        }
    };
    let with_token = json!([0, DEVICE_TOKEN]);
    let did_only = json!([0]);
    assert_eq!(ask(Some("sn.example"), SN_URL).await, with_token);
    assert_eq!(ask(Some("SN.Example."), SN_URL).await, with_token);
    assert_eq!(ask(Some("https://sn.example"), SN_URL).await, with_token);
    assert_eq!(
        ask(Some("sn.example:8443"), "https://sn.example:8443/kapi/aicc").await,
        with_token
    );
    // Another host, another port, plain http, a Zone without an SN.
    assert_eq!(ask(Some("sn.example"), AICC_A).await, did_only);
    assert_eq!(ask(Some("sn.example"), "https://sn.example.evil.test/kapi/aicc").await, did_only);
    assert_eq!(ask(Some("sn.example"), "https://sn.example:8443/kapi/aicc").await, did_only);
    assert_eq!(ask(Some("sn.example"), "http://sn.example/kapi/aicc").await, did_only);
    assert_eq!(ask(None, SN_URL).await, did_only);

    // Without the Zone's identity nothing is asked.
    let network = Network::new(Some(ready(AICC_A)), &[]);
    let discovery = AiccModelsDiscovery::with_transport(network.clone());
    if installed_upstream_identity().is_none() {
        assert_eq!(discovery.upstream_profile(SN_URL).await, UpstreamProfile::Direct);
        assert!(network.requests.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn the_sn_names_the_aicc_and_a_new_address_takes_effect_with_its_models() {
    let view = sample_view(&catalog());
    let network = Network::new(Some(ready(AICC_A)), &[(AICC_A, &view), (AICC_B, &view)]);
    let zone = Zone::new(network.clone(), Arc::default(), SN_URL).await;
    let instance = zone.start().await;
    let inventory = instance.current_inventory().await;

    // The SN is only asked; the Zone signs in to and lists the AICC it named.
    assert_eq!(served_at(&instance).await, AICC_A);
    assert!(!inventory.models.is_empty());
    assert_eq!(
        network.asked("provider.profile"),
        [(SN_URL.to_owned(), json!([0, DEVICE_TOKEN]))]
    );
    assert_eq!(zone.logins(), ["aicc-a.example"]);
    assert_eq!(
        network.asked("models.list"),
        [(AICC_A.to_owned(), json!([0, "session@aicc-a.example"]))]
    );
    assert_eq!(
        instance.resolve_credential().await.unwrap().bearer_token(),
        Some("session@aicc-a.example")
    );
    // Costs stay in the SN's Credit, whichever AICC serves.
    let currencies = inventory
        .models
        .iter()
        .filter_map(|model| model.pricing.as_ref())
        .map(|pricing| pricing.value.currency.to_ascii_lowercase())
        .collect::<BTreeSet<_>>();
    assert_eq!(currencies, BTreeSet::from(["credit:sn.example".to_owned()]));
    assert_eq!(
        instance.upstream_status().map(|status| (status.state, status.base_url)),
        Some((SnProviderState::Ready, Some(AICC_A.to_owned())))
    );
    assert_eq!(
        zone.store.upstream(),
        Some(UpstreamBinding {
            asked: SN_URL.into(),
            base_url: AICC_A.into(),
            recharge_url: Some("https://sn.example/recharge".into()),
            manage_url: Some("https://sn.example/account".into()),
        })
    );

    // The SN moves the Zone to B, but B does not answer yet: A stays, with
    // its models.
    network.set_profile(Some(ready(AICC_B)));
    network.cut_off(AICC_B);
    assert!(zone.scheduled_refresh().await.is_err());
    assert_eq!(served_at(&*zone.published().await).await, AICC_A);

    // B lists the very same models: the address alone is a new inventory.
    network
        .views
        .lock()
        .unwrap()
        .insert(AICC_B.into(), result(&view));
    zone.scheduled_refresh().await.unwrap();
    let moved = zone.published().await;
    let moved_inventory = moved.current_inventory().await;
    assert_eq!(served_at(&moved).await, AICC_B);
    assert_eq!(
        moved_inventory.provider_model_list_fingerprint,
        inventory.provider_model_list_fingerprint
    );
    assert_eq!(zone.store.upstream().unwrap().base_url, AICC_B);
    assert_eq!(
        network.asked("models.list").last().unwrap(),
        &(AICC_B.to_owned(), json!([0, "session@aicc-b.example"]))
    );
    // The session of the address the Zone left is forgotten.
    assert_eq!(
        zone.sessions.forgotten.lock().unwrap().as_slice(),
        ["aicc-a.example"]
    );
    assert_eq!(
        moved.resolve_credential().await.unwrap().bearer_token(),
        Some("session@aicc-b.example")
    );
    assert!(!zone.logins().contains(&"sn.example".to_owned()));

    // A changed SN address makes the stored one worthless.
    let mut reconfigured = zone.config.clone();
    reconfigured.base_url = "https://sn2.example/kapi/aicc".into();
    assert_eq!(moved_inventory.base_url(&reconfigured), reconfigured.base_url);
}

#[tokio::test]
async fn an_address_that_is_not_ready_keeps_what_the_instance_has() {
    let view = sample_view(&catalog());
    let network = Network::new(Some(ready(AICC_A)), &[(AICC_A, &view)]);
    let zone = Zone::new(network.clone(), Arc::default(), SN_URL).await;
    let models = zone.start().await.current_inventory().await.models.len();
    let (logins, lists) = (zone.logins().len(), network.asked("models.list").len());

    for (name, state) in [
        ("pending", SnProviderState::Pending),
        ("switching", SnProviderState::Switching),
        ("blocked", SnProviderState::Blocked),
        ("ineligible", SnProviderState::Ineligible),
    ] {
        network.set_profile(Some(not_ready(name)));
        let error = zone.scheduled_refresh().await.unwrap_err();
        assert!(matches!(&error, ProviderError::Discovery(text) if text.contains(name)), "{error}");
        let published = zone.published().await;
        assert_eq!(served_at(&published).await, AICC_A);
        assert_eq!(published.current_inventory().await.models.len(), models);
        let status = published.upstream_status().unwrap();
        assert_eq!((status.state, status.base_url), (state, None));
        assert_eq!(status.message, Some(format!("{name} for now")));
    }
    // The SN not answering, or not able to read the assignment, goes on
    // with the address it gave last.
    for unavailable in [
        None,
        Some(krpc_error("[SN:1033:aicc_profile_unavailable] cannot read the assignment")),
    ] {
        network.set_profile(unavailable);
        zone.scheduled_refresh().await.unwrap();
        assert_eq!(served_at(&*zone.published().await).await, AICC_A);
    }
    assert_eq!(zone.logins().len(), logins + 2);
    assert_eq!(network.asked("models.list").len(), lists + 2);

    // A Zone whose AICC is still being opened has the instance, without
    // models, and says why.
    let network = Network::new(Some(not_ready("pending")), &[]);
    let opening = Zone::new(network.clone(), Arc::default(), SN_URL).await;
    let instance = opening.start().await;
    assert!(instance.current_inventory().await.models.is_empty());
    assert_eq!(
        instance.upstream_status().map(|status| status.state),
        Some(SnProviderState::Pending)
    );
    assert!(opening.logins().is_empty() && network.asked("models.list").is_empty());
}

#[tokio::test]
async fn a_restart_without_the_sn_goes_on_with_the_stored_address() {
    let view = sample_view(&catalog());
    let store = Arc::new(MemoryStore::default());
    let network = Network::new(Some(ready(AICC_A)), &[(AICC_A, &view)]);
    let models = Zone::new(network, store.clone(), SN_URL)
        .await
        .start()
        .await
        .current_inventory()
        .await
        .models
        .len();

    let network = Network::new(None, &[(AICC_A, &view)]);
    let restarted = Zone::new(network.clone(), store.clone(), SN_URL).await;
    let instance = restarted.start().await;
    assert_eq!(served_at(&instance).await, AICC_A);
    assert_eq!(instance.current_inventory().await.models.len(), models);
    assert_eq!(restarted.logins(), ["aicc-a.example"]);
    assert_eq!(
        network.asked("models.list"),
        [(AICC_A.to_owned(), json!([0, "session@aicc-a.example"]))]
    );
    let shown = instance.upstream_status().expect("the stored answer");
    assert_eq!(shown.state, SnProviderState::Ready);
    assert_eq!(shown.base_url.as_deref(), Some(AICC_A));
    assert_eq!(
        shown.recharge_url.as_deref(),
        Some("https://sn.example/recharge")
    );
    assert_eq!(
        shown.manage_url.as_deref(),
        Some("https://sn.example/account")
    );

    // Neither the SN nor the AICC answers: the stored models, at the stored
    // address.
    let network = Network::new(None, &[]);
    let offline = Zone::new(network, store.clone(), SN_URL).await;
    let instance = offline.start().await;
    assert_eq!(served_at(&instance).await, AICC_A);
    assert_eq!(instance.current_inventory().await.models.len(), models);

    // Nothing stored: no models, and the SN is not taken for an AICC.
    let network = Network::new(None, &[(SN_URL, &view)]);
    let fresh = Zone::new(network.clone(), Arc::default(), SN_URL).await;
    let instance = fresh.start().await;
    assert!(instance.current_inventory().await.models.is_empty());
    assert!(fresh.logins().is_empty() && network.asked("models.list").is_empty());
}

#[tokio::test]
async fn an_sn_too_old_to_answer_is_not_signed_in_to_as_an_aicc() {
    let view = sample_view(&catalog());
    let network = Network::new(Some(krpc_error(TOO_OLD_SN)), &[(SN_URL, &view)]);
    let zone = Zone::new(network.clone(), Arc::default(), SN_URL).await;
    let instance = zone.start().await;
    assert!(instance.current_inventory().await.models.is_empty());
    assert!(zone.logins().is_empty() && network.asked("models.list").is_empty());
    let health = instance.health().await;
    assert!(health.last_error.unwrap().contains("too old"));
    assert_eq!(instance.upstream_status(), None);
}

#[tokio::test]
async fn an_ordinary_aicc_is_called_where_it_is_configured() {
    let view = sample_view(&catalog());
    let network = Network::new(Some(ready(AICC_B)), &[(AICC_A, &view)]);
    let zone = Zone::new(network.clone(), Arc::default(), AICC_A).await;
    let instance = zone.start().await;
    let inventory = instance.current_inventory().await;
    assert!(!inventory.models.is_empty());
    assert_eq!(inventory.upstream, None);
    assert_eq!(served_at(&instance).await, AICC_A);
    assert_eq!(instance.upstream_status(), None);
    // It is asked without the device token, and is not the SN.
    assert_eq!(
        network.asked("provider.profile"),
        [(AICC_A.to_owned(), json!([0]))]
    );
    assert_eq!(zone.logins(), ["aicc-a.example"]);
    assert_eq!(
        network.asked("models.list"),
        [(AICC_A.to_owned(), json!([0, "session@aicc-a.example"]))]
    );
    assert_eq!(
        instance.recheck_upstream(AICC_A).await,
        UpstreamRecheck::Unchanged
    );
    assert!(zone.store.0.lock().unwrap()[SN_INSTANCE]
        .snapshot
        .get("upstream")
        .is_none());
}

#[tokio::test]
async fn a_draft_is_validated_at_the_address_the_sn_names() {
    let catalog = catalog();
    let view = sample_view(&catalog);
    let registry = builtin_provider_registry(&catalog).unwrap();
    let binding = registry
        .resolve(BuiltinProviderRequest {
            provider_profile_id: ZONE_AICC_PROVIDER_PROFILE_ID,
            protocol_clients: &[],
            auth_mode: ProviderAuthMode::DynamicLogin,
            credential_kind: None,
            configured_inventory: None,
        })
        .unwrap();
    let draft = ProviderDraftConfig {
        instance_rules: None,
        provider_instance_name: SN_INSTANCE.into(),
        provider_profile_id: ZONE_AICC_PROVIDER_PROFILE_ID.into(),
        protocol_clients: Vec::new(),
        provider_rules_id: Some(ZONE_AICC_PROVIDER_PROFILE_ID.into()),
        base_url: Some(SN_URL.into()),
        operation_base_urls: BTreeMap::new(),
        region: None,
        workspace: None,
        account: None,
        auth: ProviderAuthConfig::DynamicLogin {
            login_profile: ZONE_AICC_LOGIN_PROFILE.into(),
            login_endpoint: "https://sn.example".into(),
        },
        dynamic_login_user_name: None,
    };
    let validate = |profile: Value| {
        let network = Network::new(Some(profile), &[(AICC_A, &view)]);
        let zone = Zone::new(network, Arc::default(), SN_URL);
        let (draft, binding) = (&draft, &binding);
        async move {
            let zone = zone.await;
            let resolver = ZoneAiccLoginResolver::with_source(zone.sessions.clone());
            let outcome = zone
                .manager
                .validate_draft(
                    draft,
                    &binding.connection,
                    &zone.discovery(),
                    Some(&resolver as &dyn DynamicLoginCredentialResolver),
                )
                .await;
            (outcome, zone)
        }
    };

    let (outcome, zone) = validate(ready(AICC_A)).await;
    let outcome = outcome.unwrap();
    assert!(!outcome.inventory.models.is_empty());
    assert_eq!(outcome.inventory.base_url(&zone.config), AICC_A);
    assert_eq!(zone.logins(), ["aicc-a.example"]);
    assert_eq!(
        zone.network.asked("models.list"),
        [(AICC_A.to_owned(), json!([0, "session@aicc-a.example"]))]
    );

    for profile in [not_ready("pending"), krpc_error(TOO_OLD_SN)] {
        let (outcome, zone) = validate(profile).await;
        assert_eq!(
            outcome.map(|_| ()).unwrap_err().stage,
            ProviderDraftValidationStage::Discovery
        );
        assert!(zone.logins().is_empty() && zone.network.asked("models.list").is_empty());
    }
}

/// §3.4: a call refused for Credit or its session asks the SN again before
/// the failure counts.
#[tokio::test]
async fn a_refused_call_asks_the_sn_again_at_most_once_a_minute() {
    let view = sample_view(&catalog());
    let network = Network::new(Some(ready(AICC_A)), &[(AICC_A, &view), (AICC_B, &view)]);
    let zone = Zone::new(network.clone(), Arc::default(), SN_URL).await;
    let instance = zone.start().await;
    let asked = || network.asked("provider.profile").len();
    let next_minute = || instance.age_upstream_recheck(Duration::from_secs(61));

    // The address did not change: the Zone really is out of Credit.
    assert_eq!(instance.recheck_upstream(AICC_A).await, UpstreamRecheck::Unchanged);
    assert_eq!(asked(), 2);

    // Within the minute the answer is the one already given.
    network.set_profile(Some(not_ready("switching")));
    assert_eq!(instance.recheck_upstream(AICC_A).await, UpstreamRecheck::Unchanged);
    assert_eq!(asked(), 2);

    next_minute().await;
    assert_eq!(
        instance.recheck_upstream(AICC_A).await,
        UpstreamRecheck::NotReady(SnProviderState::Switching)
    );
    assert_eq!(asked(), 3);

    next_minute().await;
    network.set_profile(Some(not_ready("pending")));
    assert_eq!(
        instance.recheck_upstream(AICC_A).await,
        UpstreamRecheck::NotReady(SnProviderState::Pending)
    );

    // An account the SN blocked, or an SN that does not answer: the failure
    // stands as the AICC gave it.
    for profile in [Some(not_ready("blocked")), None] {
        next_minute().await;
        network.set_profile(profile);
        assert_eq!(instance.recheck_upstream(AICC_A).await, UpstreamRecheck::Unchanged);
    }
    assert_eq!(served_at(&*zone.published().await).await, AICC_A);

    // The Zone was moved: the instance is refreshed before the call fails.
    next_minute().await;
    network.set_profile(Some(ready(AICC_B)));
    assert_eq!(instance.recheck_upstream(AICC_A).await, UpstreamRecheck::Moved);
    assert_eq!(served_at(&*zone.published().await).await, AICC_B);
    // A call that already went to the new address and is out of Credit
    // there is told so.
    assert_eq!(instance.recheck_upstream(AICC_B).await, UpstreamRecheck::Unchanged);
}

#[tokio::test]
async fn calls_refused_together_share_one_answer() {
    let view = sample_view(&catalog());
    let network = Network::new(Some(ready(AICC_A)), &[(AICC_A, &view), (AICC_B, &view)]);
    let zone = Zone::new(network.clone(), Arc::default(), SN_URL).await;
    let instance = zone.start().await;
    network.set_profile(Some(ready(AICC_B)));
    let answers =
        futures_util::future::join_all((0..8).map(|_| instance.recheck_upstream(AICC_A))).await;
    assert_eq!(answers, vec![UpstreamRecheck::Moved; 8]);
    // Start, the one question of the eight calls, and the refresh it caused.
    assert_eq!(network.asked("provider.profile").len(), 3);
    assert_eq!(network.asked("models.list").len(), 2);
    assert_eq!(served_at(&*zone.published().await).await, AICC_B);
}
